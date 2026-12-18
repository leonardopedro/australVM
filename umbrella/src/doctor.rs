//! `umbrella doctor` (PLAN_umbrella_production U25, item 2).
//!
//! A deployment can fail before any target code runs because one of the
//! checkout-shaped pieces a run needs is absent or in the wrong place: the
//! `austral` front-end, the bridge shared library the front-end links, or the
//! `avm-adapter-rt` rlib the generated wrappers compile against. The errors
//! those produce otherwise arrive deep in a stage ("no avm-adapter-rt rlib
//! under …"), after cargo has been spawned or the front-end has been exec'd.
//!
//! `doctor` asks the same questions the stages ask, in the same order, and
//! stops: it stats paths and reads the ABI constants the binary was compiled
//! with. It does not spawn the front-end, cargo, or any target code — so it is
//! safe on a machine whose toolchain is exactly what is in doubt. Missing
//! pieces that a run *requires* (the front-end and its bridge) decide the exit
//! status; the adapter runtime is reported but is only needed for
//! `--build-wrappers`, so its absence is a warning, not a failure.
//!
//! Two helpers the plan names are reported the same way — `cps_worker`
//! (`plan_lfi.md` L7's exec child) and `cps2cell` (`PLAN_avm_pkg.md`'s CPS
//! converter) — but only by presence: `doctor` never spawns either, because
//! the worker runs target code and `cps2cell` builds a cell.
//!
//! Version identity compares two *crates*, not a file: the scalar ABI this
//! binary writes into descriptors must equal the one the adapter runtime it
//! links encodes with (`avm_adapter_rt::adapters::SCALAR_ABI_VERSION`, through
//! the bridge's re-export), so a binary linked against a different runtime
//! says so instead of writing wrappers the encoder cannot decode. The buffer
//! transport has no runtime counterpart — its version is this binary's.
//!
//! Comparing crates cannot see the file a run will actually load, so the
//! `abi-on-disk` check reads the version marker's *name* out of the on-disk
//! bridge and adapter runtime (`au_scalar_abi_v<n>`, see
//! `avm_adapter_rt::adapters`) without mapping either: an artifact built from
//! another version names it, and one built before the marker existed is
//! reported as needing a rebuild rather than read as agreeing.
//!
//! An on-disk artifact can also be *stale*: `safestos/cranelift/target/release`
//! can hold a `.so` older than the sources beside it, and the run then executes
//! a build the tree no longer describes. `bridge-freshness` and
//! `adapter-freshness` compare the artifact's mtime with the newest file of the
//! crate that should have produced it. In an installed prefix those sources do
//! not exist, and the check says freshness is not comparable instead of
//! claiming it.

//! A staged `.avm` cell is reported the same way: `doctor` reads its `AVMC`
//! magic, version and ML-DSA-65 trailer, and verifies the signature when a
//! signer key is staged, but never maps or executes it.

use std::path::{Path, PathBuf};

use crate::elf;
use crate::interface::{ADAPTER_ABI_VERSION, BUFFER_ABI_VERSION};
use crate::layout::{self, Freshness};

/// The scalar ABI number the *linked* adapter runtime encodes with. Reading it
/// from the crate rather than retyping it is the point of the `abi` check.
const RUNTIME_SCALAR_ABI_VERSION: u32 =
    austral_cranelift_bridge::adapters::SCALAR_ABI_VERSION;

/// One line of the diagnosis. `required` separates a missing piece a run
/// cannot start without from one that only a particular stage needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub required: bool,
    pub ok: bool,
    pub detail: String,
}

/// The whole report. `ok()` is the exit status: every required check passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.checks
            .iter()
            .filter(|check| check.required)
            .all(|check| check.ok)
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The bridge shared library the front-end links, resolved the way
/// `frontend::compile` resolves it: the prefix's `lib/` first, then under
/// `safestos/cranelift/target/release`. That is the layout `make bridge`
/// leaves in a checkout and `scripts/install-umbrella` produces in a prefix.
fn bridge_path(austral: &Path) -> PathBuf {
    let candidates = layout::bridge_candidates(austral);
    candidates
        .iter()
        .find(|candidate| candidate.is_file())
        .cloned()
        .unwrap_or_else(|| candidates.last().cloned().unwrap_or_default())
}

/// A helper binary a run may spawn, reported by presence only.
///
/// `cps_worker` is `plan_lfi.md` L7's exec child: it runs target code.
/// `cps2cell` is `PLAN_avm_pkg.md`'s CPS converter: it builds a cell. A
/// diagnostic that ran either would be the thing it is meant to check before,
/// so this stats and stops — it never spawns them (the module doc's promise).
fn helper_check(name: &'static str, candidates: Vec<PathBuf>, hint: &'static str) -> Check {
    match candidates.iter().find(|candidate| is_executable(candidate)) {
        Some(path) => Check {
            name,
            required: false,
            ok: true,
            detail: path.display().to_string(),
        },
        None => Check {
            name,
            required: false,
            ok: false,
            detail: format!(
                "not found ({}; only needed when this run spawns it)",
                hint
            ),
        },
    }
}

/// A helper found on the caller's `PATH`, the way the spawning stage finds
/// one (`cps2cell`: "flag, `AVM_CPS2CELL`, or `PATH`").
fn on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

/// One on-disk artifact the `abi-on-disk` check reads, and the command that
/// rebuilds it.
struct AbiArtifact<'a> {
    label: &'static str,
    path: &'a Path,
    rebuild: &'static str,
}

/// Compare the version each on-disk artifact names with the one this binary
/// writes. An installed prefix has no sources to compare, but it does have
/// these markers, so freshness is not the only on-disk question answered.
fn on_disk_abi_check(artifacts: &[AbiArtifact<'_>]) -> Check {
    if artifacts.is_empty() {
        return Check {
            name: "abi-on-disk",
            required: false,
            ok: true,
            detail: "no on-disk artifact to read; on-disk ABI not comparable".to_string(),
        };
    }
    let mut compared = Vec::new();
    let mut problems = Vec::new();
    let mut unreadable = Vec::new();
    for artifact in artifacts {
        // The same reader the load-time refusal uses (`elf::on_disk_abi`), so
        // `doctor` and a run cannot classify an artifact differently.
        match elf::scalar_abi_versions(artifact.path) {
            Ok(versions) if versions.is_empty() => problems.push(format!(
                "{} {} carries no versioned scalar ABI symbol ({}<n>); it predates \
                 the marker — rebuild: {}",
                artifact.label,
                artifact.path.display(),
                elf::SCALAR_ABI_SYMBOL_PREFIX,
                artifact.rebuild
            )),
            Ok(versions) => {
                let matches = versions.iter().all(|version| *version == ADAPTER_ABI_VERSION);
                if !matches {
                    problems.push(format!(
                        "{} {} exports scalar ABI {} but this binary writes {ADAPTER_ABI_VERSION}; \
                         wrappers generated here would not match it — rebuild: {}",
                        artifact.label,
                        artifact.path.display(),
                        versions
                            .iter()
                            .map(|version| version.to_string())
                            .collect::<Vec<_>>()
                            .join("/"),
                        artifact.rebuild
                    ));
                }
                compared.push(format!(
                    "{} {} exports scalar ABI {}",
                    artifact.label,
                    artifact.path.display(),
                    versions
                        .iter()
                        .map(|version| version.to_string())
                        .collect::<Vec<_>>()
                        .join("/")
                ));
            }
            Err(reason) => unreadable.push(format!(
                "{} {}: {reason}",
                artifact.label,
                artifact.path.display()
            )),
        }
    }
    if !problems.is_empty() {
        let mut detail = problems.join("; ");
        if !compared.is_empty() {
            detail.push_str(&format!("; read: {}", compared.join("; ")));
        }
        return Check {
            name: "abi-on-disk",
            required: true,
            ok: false,
            detail,
        };
    }
    if compared.is_empty() {
        // No artifact could be read: there is nothing to compare, which is an
        // explained gap and never a claim that the on-disk ABI agrees.
        return Check {
            name: "abi-on-disk",
            required: false,
            ok: true,
            detail: format!(
                "on-disk ABI not comparable: {}",
                unreadable.join("; ")
            ),
        };
    }
    let mut detail = compared.join("; ");
    if !unreadable.is_empty() {
        detail.push_str(&format!("; not comparable: {}", unreadable.join("; ")));
    }
    Check {
        name: "abi-on-disk",
        required: true,
        ok: true,
        detail,
    }
}

/// A staleness check: an on-disk artifact that is older than the sources it
/// should have been built from is the silent failure this diagnosis exists for
/// — the build looks present and runs code that predates the tree. An
/// installed prefix has no sources to compare, which is reported instead of
/// being read as fresh.
fn freshness_check(
    name: &'static str,
    artifact: &Path,
    sources: Option<Vec<PathBuf>>,
    rebuild: &str,
) -> Check {
    match sources {
        None => Check {
            name,
            required: false,
            ok: true,
            detail: format!(
                "{} has no checkout sources beside it (installed prefix); freshness not comparable",
                artifact.display()
            ),
        },
        Some(sources) => match layout::freshness(artifact, &sources) {
            Freshness::NoSources => Check {
                name,
                required: false,
                ok: true,
                detail: format!(
                    "no source files to compare with {}; freshness not comparable",
                    artifact.display()
                ),
            },
            Freshness::Fresh => Check {
                name,
                required: true,
                ok: true,
                detail: format!(
                    "{} is at least as new as its sources",
                    artifact.display()
                ),
            },
            Freshness::Stale { source, modified } => Check {
                name,
                required: true,
                ok: false,
                detail: format!(
                    "{} predates {} ({}); the on-disk artifact is older than the tree it 
                     should have been built from — rebuild: {rebuild}",
                    artifact.display(),
                    source.display(),
                    layout::display_time(modified)
                ),
            },
        },
    }
}

/// Diagnose a layout. `adapter_rt` is `adapters::adapter_rt_rlib()`'s result:
/// taking it as a value rather than resolving it here keeps the report
/// testable without mutating process-wide environment variables.
pub fn diagnose(austral: &Path, adapter_rt: Result<PathBuf, String>) -> Report {
    let mut checks = Vec::new();

    let front_end = if is_executable(austral) {
        Check {
            name: "front-end",
            required: true,
            ok: true,
            detail: austral.display().to_string(),
        }
    } else {
        Check {
            name: "front-end",
            required: true,
            ok: false,
            detail: format!(
                "{} is not an executable file (set --austral or AUSTRAL_BIN, or build it: make all)",
                austral.display()
            ),
        }
    };
    checks.push(front_end);

    let bridge = bridge_path(austral);
    let bridge_present = bridge.is_file();
    checks.push(Check {
        name: "bridge",
        required: true,
        ok: bridge_present,
        detail: if bridge_present {
            bridge.display().to_string()
        } else {
            format!(
                "{} is missing (the front-end links it; rebuild: make bridge)",
                bridge.display()
            )
        },
    });
    if bridge_present {
        checks.push(freshness_check(
            "bridge-freshness",
            &bridge,
            layout::bridge_sources(&bridge),
            "make bridge",
        ));
    }

    checks.push(match &adapter_rt {
        Ok(path) => Check {
            name: "adapter-runtime",
            required: false,
            ok: true,
            detail: path.display().to_string(),
        },
        Err(reason) => Check {
            name: "adapter-runtime",
            required: false,
            ok: false,
            detail: format!("{reason} (only needed for --build-wrappers)"),
        },
    });
    if let Ok(path) = &adapter_rt {
        checks.push(freshness_check(
            "adapter-freshness",
            path,
            layout::adapter_rt_sources(path),
            "cargo build --manifest-path safestos/adapter-rt/Cargo.toml",
        ));
    }

    // U25/U26: the two helpers a run may spawn, resolved in the order the
    // spawning stages resolve them, and reported without being run. The release
    // directory is the bridge's own (`layout::bridge_candidates`), which is
    // where `make bridge` puts both helpers.
    let release = layout::bridge_candidates(austral)
        .last()
        .and_then(|bridge| bridge.parent().map(Path::to_path_buf));
    let mut worker = Vec::new();
    if let Some(bin) = austral.parent() {
        worker.push(bin.join("cps_worker"));
    }
    if let Some(dir) = &release {
        worker.push(dir.join("cps_worker"));
    }
    if let Some(path) = on_path("cps_worker") {
        worker.push(path);
    }
    checks.push(helper_check(
        "cps-worker",
        worker,
        "build it beside the front-end or in safestos/cranelift/target/release",
    ));
    let mut cps2cell = Vec::new();
    if let Some(path) = std::env::var_os("AVM_CPS2CELL") {
        cps2cell.push(PathBuf::from(path));
    }
    if let Some(bin) = austral.parent() {
        cps2cell.push(bin.join("cps2cell"));
    }
    if let Some(path) = on_path("cps2cell") {
        cps2cell.push(path);
    }
    if let Some(dir) = &release {
        cps2cell.push(dir.join("cps2cell"));
    }
    checks.push(helper_check(
        "cps2cell",
        cps2cell,
        "set AVM_CPS2CELL or run make bridge",
    ));
    checks.push(staged_cells_check(austral));

    let abi_agrees = ADAPTER_ABI_VERSION == RUNTIME_SCALAR_ABI_VERSION;
    checks.push(Check {
        name: "abi",
        // A descriptor written with one encoding and encoded with another is a
        // wrong answer, not a degraded one, so a mismatch decides the status.
        required: true,
        ok: abi_agrees,
        detail: if abi_agrees {
            format!(
                "scalar adapter ABI {ADAPTER_ABI_VERSION} (the linked adapter runtime agrees), \
                 buffer ABI {BUFFER_ABI_VERSION}"
            )
        } else {
            format!(
                "descriptors name scalar ABI {ADAPTER_ABI_VERSION} but the linked adapter runtime \
                 encodes {RUNTIME_SCALAR_ABI_VERSION}; wrappers generated here would not match \
                 the encoder (bump both to the same version)"
            )
        },
    });

    let mut artifacts = vec![AbiArtifact {
        label: "bridge",
        path: &bridge,
        rebuild: "make bridge",
    }];
    if let Ok(path) = &adapter_rt {
        artifacts.push(AbiArtifact {
            label: "adapter runtime",
            path,
            rebuild: "cargo build --manifest-path safestos/adapter-rt/Cargo.toml",
        });
    }
    // A missing piece has already been reported above; there is no file whose
    // markers could disagree.
    artifacts.retain(|artifact| artifact.path.is_file());
    checks.push(on_disk_abi_check(&artifacts));

    Report { checks }
}

/// Decode a hex string (no separators) into bytes; `None` on an odd length or
/// a non-hex character.
fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let digit = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    let raw = text.as_bytes();
    let mut out = Vec::with_capacity(raw.len() / 2);
    for pair in raw.chunks_exact(2) {
        out.push((digit(pair[0])? << 4) | digit(pair[1])?);
    }
    Some(out)
}

/// The `AVMC` cells staged under `<prefix>/share/umbrella/cells` when the
/// front-end lives at `<prefix>/bin/austral`. A cell is never mapped or
/// executed: `doctor` reads its header and, when a path-anchored trust store
/// exists at `<prefix>/share/umbrella/trust/store`, verifies the trailer
/// signature against the key(s) that store binds to `cells/<name>.avm`. Each
/// store line is `<cells/NAME> <hex-key>`; a key bound to one cell never
/// verifies another, loose `.pub` files grant nothing, and neither the store
/// nor a cell may be a symbolic link. On Unix the trust directory, the prefix
/// directories between `<prefix>` and the trust directory, and the store must
/// also be owned by the effective user and must not be group- or
/// world-writable; a prefix or trust directory that is a symbolic link or not
/// a directory is refused before the store is read. The cells directory and
/// each `.avm` cell file must also be real files owned by the effective user
/// and not group- or world-writable on Unix. With no store
/// entry the shape check is
/// an explained gap, not a verified cell.
fn staged_cells_check(austral: &Path) -> Check {
    let empty = || Check {
        name: "cells",
        required: false,
        ok: true,
        detail: "no `.avm` cells staged".to_string(),
    };
    let prefix = austral
        .parent()
        .filter(|dir| dir.file_name().and_then(|name| name.to_str()) == Some("bin"))
        .and_then(Path::parent);
    let Some(prefix) = prefix else {
        return empty();
    };
    let dir = prefix.join("share/umbrella/cells");
    let trust_dir = prefix.join("share/umbrella/trust");
    let store_path = trust_dir.join("store");
    let mut problems = Vec::new();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut read_store = true;
    let trust_path = [
        (prefix.to_path_buf(), "prefix directory"),
        (prefix.join("share"), "prefix directory"),
        (prefix.join("share/umbrella"), "prefix directory"),
        (trust_dir.clone(), "trust directory"),
    ];
    for (path, what) in &trust_path {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                read_store = false;
                problems.push(format!(
                    "{what} {} is a symbolic link (symbolic links are refused)",
                    path.display()
                ));
                break;
            }
            Ok(meta) if !meta.is_dir() => {
                read_store = false;
                problems.push(format!("{what} {} is not a directory", path.display()));
                break;
            }
            Ok(meta) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{MetadataExt, PermissionsExt};
                    let mode = meta.permissions().mode() & 0o777;
                    if mode & 0o022 != 0 {
                        problems.push(format!(
                            "{what} {} is group- or world-writable (mode {mode:03o})",
                            path.display()
                        ));
                    }
                    // SAFETY: geteuid has no preconditions and reads no memory.
                    let euid = unsafe { libc::geteuid() };
                    if let Some(reason) = trust_owner_problem(what, meta.uid(), euid) {
                        problems.push(format!("{}: {reason}", path.display()));
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                read_store = false;
                break;
            }
            Err(error) => {
                read_store = false;
                problems.push(format!("{}: {error}", path.display()));
                break;
            }
        }
    }
    if problems.is_empty() {
        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if meta.file_type().is_symlink() => {
            return Check {
                name: "cells",
                required: true,
                ok: false,
                detail: format!(
                    "staged cell refused: cells directory {} is a symbolic link (symbolic links are refused)",
                    dir.display()
                ),
            };
        }
        Ok(meta) if !meta.is_dir() => {
            return Check {
                name: "cells",
                required: true,
                ok: false,
                detail: format!(
                    "staged cell refused: cells directory {} is not a directory",
                    dir.display()
                ),
            };
        }
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                let mode = meta.permissions().mode() & 0o777;
                if mode & 0o022 != 0 {
                    problems.push(format!(
                        "cells directory {} is group- or world-writable (mode {mode:03o})",
                        dir.display()
                    ));
                }
                // SAFETY: geteuid has no preconditions and reads no memory.
                let euid = unsafe { libc::geteuid() };
                if let Some(reason) = trust_owner_problem("cells directory", meta.uid(), euid) {
                    problems.push(format!("{}: {reason}", dir.display()));
                }
            }
        }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return empty(),
            Err(error) => {
                return Check {
                    name: "cells",
                    required: true,
                    ok: false,
                    detail: format!("staged cell refused: {}: {error}", dir.display()),
                };
            }
        }
    }
    let mut cells: Vec<PathBuf> = if problems.is_empty() {
        std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.extension().and_then(|ext| ext.to_str()) == Some("avm")
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    cells.sort();
    if cells.is_empty() && problems.is_empty() {
        return empty();
    }
    if read_store {
        match std::fs::symlink_metadata(&store_path) {
            Ok(meta) if !meta.file_type().is_file() => problems.push(format!(
                "trust store {} is not a regular file",
                store_path.display()
            )),
            Ok(meta) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{MetadataExt, PermissionsExt};
                    let mode = meta.permissions().mode() & 0o777;
                    if mode & 0o022 != 0 {
                        problems.push(format!(
                            "trust store {} is group- or world-writable (mode {mode:03o})",
                            store_path.display()
                        ));
                    }
                    // SAFETY: geteuid has no preconditions and reads no memory.
                    let euid = unsafe { libc::geteuid() };
                    if let Some(reason) = trust_store_owner_problem(meta.uid(), euid) {
                        problems.push(format!("{}: {reason}", store_path.display()));
                    }
                }
                match std::fs::read_to_string(&store_path) {
                    Ok(text) => parse_trust_store(&text, &store_path, &mut entries, &mut problems),
                    Err(reason) => problems.push(format!("{}: {reason}", store_path.display())),
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => problems.push(format!("{}: {error}", store_path.display())),
        }
    }
    let checking_signatures = !entries.is_empty();
    let mut names = Vec::new();
    for cell in &cells {
        let name = cell
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let relative = format!("cells/{name}");
        match std::fs::symlink_metadata(cell) {
            Ok(meta) if !meta.file_type().is_file() => {
                problems.push(format!(
                    "{} is not a regular staged cell file (symbolic links are refused)",
                    cell.display()
                ));
                continue;
            }
            Ok(meta) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{MetadataExt, PermissionsExt};
                    let mode = meta.permissions().mode() & 0o777;
                    if mode & 0o022 != 0 {
                        problems.push(format!(
                            "{} is group- or world-writable (mode {mode:03o})",
                            cell.display()
                        ));
                    }
                    // SAFETY: geteuid has no preconditions and reads no memory.
                    let euid = unsafe { libc::geteuid() };
                    if let Some(reason) = trust_owner_problem("staged cell", meta.uid(), euid) {
                        problems.push(format!("{}: {reason}", cell.display()));
                    }
                }
            }
            Err(error) => {
                problems.push(format!("{}: {error}", cell.display()));
                continue;
            }
        }
        match std::fs::read(cell) {
            Ok(bytes) if bytes.len() >= 6 && &bytes[0..4] == b"AVMC" => {
                let version = u16::from_le_bytes([bytes[4], bytes[5]]);
                if version != 2 && version != 3 {
                    problems.push(format!(
                        "{} names AVMC version {version} (known: 2, 3)",
                        cell.display()
                    ));
                    continue;
                }
                if !checking_signatures {
                    names.push(format!("{} (v{version})", cell.display()));
                    continue;
                }
                let keys: Vec<&Vec<u8>> = entries
                    .iter()
                    .filter(|(path, _)| path == &relative)
                    .map(|(_, key)| key)
                    .collect();
                if keys.is_empty() {
                    problems.push(format!(
                        "{} has no trust-store entry for {relative}",
                        cell.display()
                    ));
                    continue;
                }
                let trailer = avm_manifest::ML_DSA_65_SIGNATURE_LEN;
                if bytes.len() < 6 + trailer {
                    problems.push(format!(
                        "{} is too short for a v{version} ML-DSA-65 signature trailer",
                        cell.display()
                    ));
                    continue;
                }
                let split = bytes.len() - trailer;
                let (signed, signature) = bytes.split_at(split);
                if keys
                    .iter()
                    .any(|key| avm_manifest::verify_raw_ml_dsa65(key, signed, signature).is_ok())
                {
                    names.push(format!("{} (v{version}, signature verified)", cell.display()));
                } else {
                    problems.push(format!(
                        "{} signature does not verify under the trust-store signer for {relative}",
                        cell.display()
                    ));
                }
            }
            Ok(bytes) if bytes.len() >= 4 && &bytes[0..4] != b"AVMC" => {
                problems.push(format!("{} has no AVMC magic", cell.display()));
            }
            Ok(_) => problems.push(format!("{} is too short for an AVMC header", cell.display())),
            Err(reason) => problems.push(format!("{}: {reason}", cell.display())),
        }
    }
    if !problems.is_empty() {
        Check {
            name: "cells",
            required: true,
            ok: false,
            detail: format!("staged cell refused: {}", problems.join("; ")),
        }
    } else if !checking_signatures {
        Check {
            name: "cells",
            required: false,
            ok: true,
            detail: format!(
                "{}; signature not checked: no path-anchored trust store at {}",
                names.join(", "),
                store_path.display()
            ),
        }
    } else {
        Check {
            name: "cells",
            required: true,
            ok: true,
            detail: names.join(", "),
        }
    }
}

#[cfg(unix)]
fn trust_owner_problem(what: &str, owner: u32, euid: u32) -> Option<String> {
    if owner == euid {
        None
    } else {
        Some(format!(
            "{what} is owned by uid {owner}, not the effective user uid {euid}"
        ))
    }
}

#[cfg(unix)]
fn trust_store_owner_problem(owner: u32, euid: u32) -> Option<String> {
    trust_owner_problem("trust store", owner, euid)
}

/// Parse the path-anchored trust store: comments (`#`) and blank lines are
/// ignored, every other line is `<cells/NAME> <hex-key>` with exactly one
/// path component under `cells/`. Any other shape is a named problem.
fn parse_trust_store(
    text: &str,
    store_path: &Path,
    entries: &mut Vec<(String, Vec<u8>)>,
    problems: &mut Vec<String>,
) {
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(cell), Some(key), None) = (fields.next(), fields.next(), fields.next()) else {
            problems.push(format!(
                "{}:{} expects `<cells/NAME> <hex-key>`",
                store_path.display(),
                index + 1
            ));
            continue;
        };
        let valid_path = cell.strip_prefix("cells/").is_some_and(|name| {
            !name.is_empty()
                && name != "."
                && name != ".."
                && !name.contains('/')
                && !name.contains('\\')
                && name.ends_with(".avm")
        });
        if !valid_path {
            problems.push(format!(
                "{}:{} names `{cell}`, not a cell path `cells/<name>.avm`",
                store_path.display(),
                index + 1
            ));
            continue;
        }
        match decode_hex(key) {
            Some(bytes) if bytes.len() == avm_manifest::ML_DSA_65_VERIFYING_KEY_LEN => {
                entries.push((cell.to_string(), bytes))
            }
            Some(bytes) => problems.push(format!(
                "{}:{} holds {} bytes for {cell}, not a {}-byte ML-DSA-65 verifying key",
                store_path.display(),
                index + 1,
                bytes.len(),
                avm_manifest::ML_DSA_65_VERIFYING_KEY_LEN
            )),
            None => problems.push(format!(
                "{}:{} holds a non-hex key for {cell}",
                store_path.display(),
                index + 1
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A scratch checkout with the three pieces under their documented paths.
    struct Scratch {
        dir: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "umbrella-doctor-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(dir.join("safestos/cranelift/target/release")).unwrap();
            std::fs::write(dir.join("austral"), "#!/bin/sh\nexit 0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(dir.join("austral")).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(dir.join("austral"), perms).unwrap();
            }
            std::fs::write(
                dir.join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so"),
                b"not really an ELF, but a file at the path the front-end links",
            )
            .unwrap();
            std::fs::write(dir.join("libavm_adapter_rt.rlib"), b"rlib").unwrap();
            Scratch { dir }
        }

        fn austral(&self) -> PathBuf {
            self.dir.join("austral")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_complete_layout_is_ok_and_reports_every_piece() {
        let scratch = Scratch::new();
        let rlib = scratch.dir.join("libavm_adapter_rt.rlib");
        let report = diagnose(&scratch.austral(), Ok(rlib.clone()));
        assert!(report.ok(), "{report:?}");
        let names: Vec<_> = report.checks.iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            vec![
                "front-end",
                "bridge",
                "bridge-freshness",
                "adapter-runtime",
                "adapter-freshness",
                "cps-worker",
                "cps2cell",
                "cells",
                "abi",
                "abi-on-disk"
            ]
        );
        // The scratch bridge is not an image the symbol tables can be read
        // from, so the on-disk comparison is an explained gap here.
        let on_disk = report
            .checks
            .iter()
            .find(|c| c.name == "abi-on-disk")
            .unwrap();
        assert!(on_disk.ok && !on_disk.required, "{on_disk:?}");
        assert!(on_disk.detail.contains("not comparable"), "{}", on_disk.detail);
        assert!(report
            .checks
            .iter()
            .any(|c| c.name == "adapter-runtime" && c.detail.contains("libavm_adapter_rt.rlib")));
        // Neither helper is in the scratch layout, so both are reported as
        // absent without deciding the status, and neither is ever run.
        for name in ["cps-worker", "cps2cell"] {
            let check = report.checks.iter().find(|c| c.name == name).unwrap();
            assert!(!check.required, "{name}: {check:?}");
            assert!(
                !check.detail.is_empty(),
                "{name} must say where it looked"
            );
        }
        // No checkout sources beside the scratch artifacts, so freshness is
        // explained rather than claimed.
        for name in ["bridge-freshness", "adapter-freshness"] {
            let check = report.checks.iter().find(|c| c.name == name).unwrap();
            assert!(check.ok && !check.required, "{name}: {check:?}");
            assert!(check.detail.contains("not comparable"), "{}", check.detail);
        }
    }

    #[test]
    fn a_present_helper_is_reported_by_path_and_a_missing_one_by_absence() {
        let scratch = Scratch::new();
        let helper = scratch.dir.join("cps_worker");
        std::fs::write(&helper, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&helper).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&helper, perms).unwrap();
        }

        let found = helper_check(
            "cps-worker",
            vec![scratch.dir.join("absent"), helper.clone()],
            "hint",
        );
        assert!(found.ok && !found.required, "{found:?}");
        assert_eq!(found.detail, helper.display().to_string());

        let absent = helper_check("cps-worker", vec![scratch.dir.join("absent")], "build it");
        assert!(!absent.ok && !absent.required, "{absent:?}");
        assert!(absent.detail.contains("not found"), "{}", absent.detail);
        assert!(absent.detail.contains("build it"), "{}", absent.detail);
    }

    /// The one-on-disk failure this check exists for: the bridge predates the
    /// sources beside it, so the run would execute a build the tree no longer
    /// describes.
    #[test]
    fn a_bridge_older_than_its_sources_fails_the_report() {
        let scratch = Scratch::new();
        let source = scratch.dir.join("safestos/cranelift/src/lib.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"fn main() {}").unwrap();
        let bridge = scratch
            .dir
            .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let file = std::fs::File::options().write(true).open(&bridge).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        drop(file);

        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(!report.ok(), "a stale bridge must decide the status");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "bridge-freshness")
            .unwrap();
        assert!(check.required && !check.ok, "{check:?}");
        assert!(check.detail.contains("safestos/cranelift/src/lib.rs"), "{}", check.detail);
        assert!(check.detail.contains("make bridge"), "{}", check.detail);
    }

    #[test]
    fn a_bridge_newer_than_its_sources_is_fresh() {
        let scratch = Scratch::new();
        let source = scratch.dir.join("safestos/cranelift/src/lib.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"fn main() {}").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let file = std::fs::File::options().write(true).open(&source).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        drop(file);

        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(report.ok(), "{report:?}");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "bridge-freshness")
            .unwrap();
        assert!(check.ok && check.required, "{check:?}");
        assert!(check.detail.contains("at least as new"), "{}", check.detail);
    }

    #[test]
    fn an_adapter_runtime_older_than_its_sources_is_stale() {
        let scratch = Scratch::new();
        let rlib = scratch.dir.join("libavm_adapter_rt.rlib");
        let source = scratch.dir.join("safestos/adapter-rt/src/lib.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"pub fn a() {}").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let file = std::fs::File::options().write(true).open(&rlib).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        drop(file);

        let report = diagnose(&scratch.austral(), Ok(rlib));
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "adapter-freshness")
            .unwrap();
        assert!(!check.ok && check.required, "{check:?}");
        assert!(
            check.detail.contains("safestos/adapter-rt/src/lib.rs"),
            "{}",
            check.detail
        );
    }

    #[test]
    fn a_missing_front_end_fails_the_report_and_names_the_path() {
        let scratch = Scratch::new();
        let missing = scratch.dir.join("nope/austral");
        let report = diagnose(&missing, Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(!report.ok());
        let check = report.checks.iter().find(|c| c.name == "front-end").unwrap();
        assert!(!check.ok);
        assert!(check.detail.contains("nope/austral"), "{}", check.detail);
    }

    #[test]
    fn a_missing_bridge_fails_a_present_front_end() {
        let scratch = Scratch::new();
        std::fs::remove_file(
            scratch
                .dir
                .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so"),
        )
        .unwrap();
        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(!report.ok());
        let check = report.checks.iter().find(|c| c.name == "bridge").unwrap();
        assert!(!check.ok);
        assert!(check.detail.contains("make bridge"), "{}", check.detail);
    }

    fn write_artifact(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// The check the marker exists for: an on-disk artifact that names another
    /// scalar ABI is refused before anything maps it.
    #[test]
    fn an_on_disk_artifact_naming_another_abi_fails_the_report() {
        let scratch = Scratch::new();
        let bridge = scratch
            .dir
            .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so");
        write_artifact(
            &bridge,
            &crate::elf::fixture::elf_with_symbols(&["au_scalar_abi_v9"]),
        );
        let rlib = scratch.dir.join("libavm_adapter_rt.rlib");
        write_artifact(
            &rlib,
            &crate::elf::fixture::ar_with(&crate::elf::fixture::elf_with_symbols(&[
                "au_scalar_abi_v1",
            ])),
        );

        let report = diagnose(&scratch.austral(), Ok(rlib));
        assert!(!report.ok(), "a disagreeing on-disk ABI must decide the status");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "abi-on-disk")
            .unwrap();
        assert!(check.required && !check.ok, "{check:?}");
        assert!(check.detail.contains("exports scalar ABI 9"), "{}", check.detail);
        assert!(
            check.detail.contains(&format!("this binary writes {ADAPTER_ABI_VERSION}")),
            "{}",
            check.detail
        );
        assert!(check.detail.contains("adapter runtime"), "{}", check.detail);
        assert!(check.detail.contains("exports scalar ABI 1"), "{}", check.detail);
    }

    #[test]
    fn agreeing_on_disk_markers_are_reported_as_read() {
        let scratch = Scratch::new();
        let bridge = scratch
            .dir
            .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so");
        write_artifact(
            &bridge,
            &crate::elf::fixture::elf_with_symbols(&["au_scalar_abi_v1", "cranelift_init"]),
        );
        let rlib = scratch.dir.join("libavm_adapter_rt.rlib");
        write_artifact(
            &rlib,
            &crate::elf::fixture::ar_with(&crate::elf::fixture::elf_with_symbols(&[
                "au_scalar_abi_v1",
            ])),
        );
        let report = diagnose(&scratch.austral(), Ok(rlib));
        assert!(report.ok(), "{report:?}");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "abi-on-disk")
            .unwrap();
        assert!(check.ok && check.required, "{check:?}");
        assert!(check.detail.contains("bridge"), "{}", check.detail);
        assert!(check.detail.contains("adapter runtime"), "{}", check.detail);
    }

    /// An artifact that predates the marker cannot be read as agreeing: it is a
    /// required failure naming the rebuild, not a silent pass.
    #[test]
    fn an_on_disk_artifact_without_the_marker_is_reported_for_rebuild() {
        let scratch = Scratch::new();
        let bridge = scratch
            .dir
            .join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so");
        write_artifact(
            &bridge,
            &crate::elf::fixture::elf_with_symbols(&["cranelift_init"]),
        );
        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        assert!(!report.ok(), "an unmarked bridge must decide the status");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "abi-on-disk")
            .unwrap();
        assert!(check.required && !check.ok, "{check:?}");
        assert!(check.detail.contains("carries no versioned scalar ABI symbol"));
        assert!(check.detail.contains("au_scalar_abi_v<n>"), "{}", check.detail);
        assert!(check.detail.contains("make bridge"), "{}", check.detail);
    }

    #[test]
    fn a_missing_adapter_runtime_is_reported_but_not_required() {
        let scratch = Scratch::new();
        let report = diagnose(
            &scratch.austral(),
            Err("no avm-adapter-rt rlib under /nowhere".to_string()),
        );
        assert!(report.ok(), "only --build-wrappers needs it");
        let check = report
            .checks
            .iter()
            .find(|c| c.name == "adapter-runtime")
            .unwrap();
        assert!(!check.ok);
        assert!(check.detail.contains("--build-wrappers"));
    }

    #[test]
    fn a_staged_avmc_cell_is_reported_and_a_bad_one_decides_the_status() {
        let scratch = Scratch::new();
        let austral = scratch.dir.join("bin/austral");
        std::fs::create_dir_all(austral.parent().unwrap()).unwrap();
        std::fs::write(&austral, "#!/bin/sh\nexit 0\n").unwrap();
        let cells = scratch.dir.join("share/umbrella/cells");
        // No cells staged yet: the check is an optional absence, not a failure.
        let absent = staged_cells_check(&austral);
        assert!(absent.ok && !absent.required, "{absent:?}");
        assert!(absent.detail.contains("no `.avm` cells staged"));

        std::fs::create_dir_all(&cells).unwrap();
        let good = cells.join("constant.avm");
        std::fs::write(&good, b"AVMC\x03\x00rest").unwrap();
        // With no signer key staged, only the shape is checked: an explained
        // gap, never a verified cell.
        let staged = staged_cells_check(&austral);
        assert!(staged.ok && !staged.required, "{staged:?}");
        assert!(staged.detail.contains("constant.avm (v3)"), "{}", staged.detail);
        assert!(staged.detail.contains(&scratch.dir.display().to_string()));
        assert!(staged.detail.contains("signature not checked"), "{}", staged.detail);

        // With a signer key staged, a real ML-DSA-65 trailer is verified.
        let seed = [7u8; 32];
        let key = avm_manifest::verifying_key_bytes(&avm_manifest::signing_key_from_seed(&seed));
        let trust = scratch.dir.join("share/umbrella/trust");
        std::fs::create_dir_all(&trust).unwrap();
        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        }
        let key_hex = hex(&key);
        let payload = b"AVMC\x03\x00rest".to_vec();
        let signature = avm_manifest::sign_raw_ml_dsa65(&seed, &payload);
        let mut signed_cell = payload.clone();
        signed_cell.extend_from_slice(&signature);
        std::fs::write(&good, &signed_cell).unwrap();

        // A loose `.pub` file grants no trust: only the path-anchored store does.
        std::fs::write(trust.join("demo.pub"), &key_hex).unwrap();
        let loose = staged_cells_check(&austral);
        assert!(loose.ok && !loose.required, "{loose:?}");
        assert!(loose.detail.contains("signature not checked"), "{}", loose.detail);

        // A store entry naming another cell does not vouch for this one.
        let store = trust.join("store");
        std::fs::write(&store, format!("# trust store\ncells/other.avm {key_hex}\n")).unwrap();
        let wrong_path = staged_cells_check(&austral);
        assert!(wrong_path.required && !wrong_path.ok, "{wrong_path:?}");
        assert!(
            wrong_path.detail.contains("has no trust-store entry for cells/constant.avm"),
            "{}",
            wrong_path.detail
        );

        // Bound to this cell's path, the real ML-DSA-65 trailer verifies.
        std::fs::write(&store, format!("cells/constant.avm {key_hex}\n")).unwrap();
        let verified = staged_cells_check(&austral);
        assert!(verified.ok && verified.required, "{verified:?}");
        assert!(verified.detail.contains("constant.avm (v3, signature verified)"), "{}", verified.detail);

        // One changed byte in the signed payload breaks the signature, and a
        // broken signature decides the status.
        let mut tampered = signed_cell.clone();
        tampered[6] ^= 0x01;
        std::fs::write(&good, &tampered).unwrap();
        let refused = staged_cells_check(&austral);
        assert!(refused.required && !refused.ok, "{refused:?}");
        assert!(refused.detail.contains("signature does not verify"), "{}", refused.detail);
        std::fs::write(&good, &signed_cell).unwrap();

        // A malformed store line or a path outside `cells/` is refused by line.
        std::fs::write(&store, "../escape.avm deadbeef\n").unwrap();
        let escape = staged_cells_check(&austral);
        assert!(escape.required && !escape.ok, "{escape:?}");
        assert!(escape.detail.contains("store:1 names `../escape.avm`"), "{}", escape.detail);
        std::fs::write(&store, format!("cells/constant.avm {key_hex} extra\n")).unwrap();
        let shape = staged_cells_check(&austral);
        assert!(shape.required && !shape.ok, "{shape:?}");
        assert!(shape.detail.contains("store:1 expects `<cells/NAME> <hex-key>`"), "{}", shape.detail);

        // A group- or world-writable trust store is refused, and the same
        // mode restored to 0644 verifies again.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&store, format!("cells/constant.avm {key_hex}\n")).unwrap();
            std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o666)).unwrap();
            let writable = staged_cells_check(&austral);
            assert!(writable.required && !writable.ok, "{writable:?}");
            assert!(
                writable.detail.contains("is group- or world-writable (mode 666)"),
                "{}",
                writable.detail
            );
            assert!(!writable.detail.contains("signature verified"), "{}", writable.detail);
            std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        // A trust store owned by another user is refused.
        #[cfg(unix)]
        {
            let reason = trust_store_owner_problem(1234, 5678).unwrap();
            assert_eq!(
                reason,
                "trust store is owned by uid 1234, not the effective user uid 5678"
            );
            assert!(trust_store_owner_problem(1234, 1234).is_none());
        }

        // A group- or world-writable trust directory is refused, and a
        // symlinked trust directory is refused before the store is read.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&store, format!("cells/constant.avm {key_hex}\n")).unwrap();
            std::fs::set_permissions(&trust, std::fs::Permissions::from_mode(0o777)).unwrap();
            let writable_dir = staged_cells_check(&austral);
            assert!(writable_dir.required && !writable_dir.ok, "{writable_dir:?}");
            assert!(
                writable_dir.detail.contains("trust directory")
                    && writable_dir
                        .detail
                        .contains("is group- or world-writable (mode 777)"),
                "{}",
                writable_dir.detail
            );
            assert!(!writable_dir.detail.contains("signature verified"), "{}", writable_dir.detail);
            std::fs::set_permissions(&trust, std::fs::Permissions::from_mode(0o755)).unwrap();

            let real_trust = scratch.dir.join("share/umbrella/trust-real");
            std::fs::rename(&trust, &real_trust).unwrap();
            std::os::unix::fs::symlink(&real_trust, &trust).unwrap();
            let linked_dir = staged_cells_check(&austral);
            assert!(linked_dir.required && !linked_dir.ok, "{linked_dir:?}");
            assert!(
                linked_dir.detail.contains("trust directory")
                    && linked_dir.detail.contains("is a symbolic link"),
                "{}",
                linked_dir.detail
            );
            std::fs::remove_file(&trust).unwrap();
            std::fs::rename(&real_trust, &trust).unwrap();
            let restored = staged_cells_check(&austral);
            assert!(restored.ok && restored.required, "{restored:?}");
            assert!(restored.detail.contains("signature verified"), "{}", restored.detail);
        }

        // A writable or symlinked prefix directory above the trust directory
        // is refused too.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&store, format!("cells/constant.avm {key_hex}\n")).unwrap();
            let umbrella_dir = scratch.dir.join("share/umbrella");
            std::fs::set_permissions(&umbrella_dir, std::fs::Permissions::from_mode(0o777)).unwrap();
            let writable_component = staged_cells_check(&austral);
            assert!(writable_component.required && !writable_component.ok, "{writable_component:?}");
            assert!(
                writable_component.detail.contains("prefix directory")
                    && writable_component
                        .detail
                        .contains("is group- or world-writable (mode 777)"),
                "{}",
                writable_component.detail
            );
            std::fs::set_permissions(&umbrella_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

            let real_share = scratch.dir.join("share-real");
            std::fs::rename(scratch.dir.join("share"), &real_share).unwrap();
            std::os::unix::fs::symlink(&real_share, scratch.dir.join("share")).unwrap();
            let linked_component = staged_cells_check(&austral);
            assert!(linked_component.required && !linked_component.ok, "{linked_component:?}");
            assert!(
                linked_component.detail.contains("prefix directory")
                    && linked_component.detail.contains("is a symbolic link"),
                "{}",
                linked_component.detail
            );
            std::fs::remove_file(scratch.dir.join("share")).unwrap();
            std::fs::rename(&real_share, scratch.dir.join("share")).unwrap();
            let restored_component = staged_cells_check(&austral);
            assert!(restored_component.ok && restored_component.required, "{restored_component:?}");
            assert!(restored_component.detail.contains("signature verified"), "{}", restored_component.detail);

            let reason = trust_owner_problem("prefix directory", 1234, 5678).unwrap();
            assert_eq!(
                reason,
                "prefix directory is owned by uid 1234, not the effective user uid 5678"
            );
        }

        // A symlinked cell is not a staged regular file.
        #[cfg(unix)]
        {
            std::fs::write(&store, format!("cells/constant.avm {key_hex}\n")).unwrap();
            let link = cells.join("link.avm");
            std::os::unix::fs::symlink(&good, &link).unwrap();
            let linked = staged_cells_check(&austral);
            assert!(linked.required && !linked.ok, "{linked:?}");
            assert!(
                linked.detail.contains("link.avm is not a regular staged cell file"),
                "{}",
                linked.detail
            );
            std::fs::remove_file(&link).unwrap();
        }

        // The cells directory and a cell file are refused when group- or
        // world-writable, or when the cells directory is a symbolic link.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&store, format!("cells/constant.avm {key_hex}\n")).unwrap();
            std::fs::set_permissions(&cells, std::fs::Permissions::from_mode(0o777)).unwrap();
            let writable_cells = staged_cells_check(&austral);
            assert!(writable_cells.required && !writable_cells.ok, "{writable_cells:?}");
            assert!(
                writable_cells.detail.contains("cells directory")
                    && writable_cells
                        .detail
                        .contains("is group- or world-writable (mode 777)"),
                "{}",
                writable_cells.detail
            );
            std::fs::set_permissions(&cells, std::fs::Permissions::from_mode(0o755)).unwrap();

            std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o666)).unwrap();
            let writable_cell = staged_cells_check(&austral);
            assert!(writable_cell.required && !writable_cell.ok, "{writable_cell:?}");
            assert!(
                writable_cell
                    .detail
                    .contains("constant.avm is group- or world-writable (mode 666)"),
                "{}",
                writable_cell.detail
            );
            std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o644)).unwrap();
            let restored_cell = staged_cells_check(&austral);
            assert!(restored_cell.ok && restored_cell.required, "{restored_cell:?}");

            let real_cells = scratch.dir.join("share/umbrella/cells-real");
            std::fs::rename(&cells, &real_cells).unwrap();
            std::os::unix::fs::symlink(&real_cells, &cells).unwrap();
            let linked_cells = staged_cells_check(&austral);
            assert!(linked_cells.required && !linked_cells.ok, "{linked_cells:?}");
            assert!(
                linked_cells.detail.contains("cells directory")
                    && linked_cells.detail.contains("is a symbolic link"),
                "{}",
                linked_cells.detail
            );
            std::fs::remove_file(&cells).unwrap();
            std::fs::rename(&real_cells, &cells).unwrap();
            let restored_cells = staged_cells_check(&austral);
            assert!(restored_cells.ok && restored_cells.required, "{restored_cells:?}");

            let reason = trust_owner_problem("staged cell", 1234, 5678).unwrap();
            assert_eq!(
                reason,
                "staged cell is owned by uid 1234, not the effective user uid 5678"
            );
        }

        std::fs::write(cells.join("broken.avm"), b"NOPE\x03\x00").unwrap();
        let broken = staged_cells_check(&austral);
        assert!(broken.required && !broken.ok, "{broken:?}");
        assert!(broken.detail.contains("broken.avm has no AVMC magic"), "{}", broken.detail);
    }

    #[test]
    fn the_abi_check_compares_the_descriptor_with_the_linked_encoder() {
        let scratch = Scratch::new();
        let report = diagnose(&scratch.austral(), Ok(scratch.dir.join("libavm_adapter_rt.rlib")));
        let check = report.checks.iter().find(|c| c.name == "abi").unwrap();
        assert!(check.required, "a wrong encoding decides the status");
        assert!(check.ok);
        assert_eq!(ADAPTER_ABI_VERSION, RUNTIME_SCALAR_ABI_VERSION);
        assert!(
            check
                .detail
                .contains(&format!("scalar adapter ABI {ADAPTER_ABI_VERSION}")),
            "{}",
            check.detail
        );
        assert!(check.detail.contains("linked adapter runtime agrees"));
        assert!(
            check
                .detail
                .contains(&format!("buffer ABI {BUFFER_ABI_VERSION}")),
            "{}",
            check.detail
        );
    }
}
