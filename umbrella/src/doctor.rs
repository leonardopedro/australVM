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

//! A staged `.avm` cell is reported the same way: `doctor` reads only the
//! file's `AVMC` magic and version, never maps or executes it.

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

/// The `AVMC` cells staged under `<prefix>/share/umbrella/cells` when the
/// front-end lives at `<prefix>/bin/austral`. Only the header is read: a cell
/// is signed and executed elsewhere, so `doctor` checks its shape and stops.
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
    let Some(dir) = prefix.map(|prefix| prefix.join("share/umbrella/cells")) else {
        return empty();
    };
    if !dir.is_dir() {
        return empty();
    }
    let mut cells: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("avm"))
                .collect()
        })
        .unwrap_or_default();
    cells.sort();
    if cells.is_empty() {
        return empty();
    }
    let mut problems = Vec::new();
    let mut names = Vec::new();
    for cell in &cells {
        match std::fs::read(cell) {
            Ok(bytes) if bytes.len() >= 6 && &bytes[0..4] == b"AVMC" => {
                let version = u16::from_le_bytes([bytes[4], bytes[5]]);
                if version == 2 || version == 3 {
                    names.push(format!("{} (v{version})", cell.display()));
                } else {
                    problems.push(format!(
                        "{} names AVMC version {version} (known: 2, 3)",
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
    if problems.is_empty() {
        Check {
            name: "cells",
            required: true,
            ok: true,
            detail: names.join(", "),
        }
    } else {
        Check {
            name: "cells",
            required: true,
            ok: false,
            detail: format!("staged cell refused: {}", problems.join("; ")),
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
        let staged = staged_cells_check(&austral);
        assert!(staged.ok && staged.required, "{staged:?}");
        assert!(staged.detail.contains("constant.avm (v3)"), "{}", staged.detail);
        assert!(staged.detail.contains(&scratch.dir.display().to_string()));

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
