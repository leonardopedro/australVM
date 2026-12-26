//! U18 bounded start: a content-addressed cache for the front-end artifact.
//!
//! The front-end is the expensive, non-executing half of a run: the umbrella
//! spawns `austral` in compile-only mode and reads the CPS bundle and adapter
//! document it wrote. Nothing about that product depends on the provider, the
//! manifest or the JIT, so it can be reused when every input that shaped it is
//! unchanged.
//!
//! What the key covers: the schema of this cache and the literal compiler
//! arguments `frontend::compile` passes, the liquid mode, the compiler binary's
//! bytes, and every source file's bytes (which carry the module declarations
//! and import graph) in the derived leaf-first order. An edit to any of those
//! is a different key. What it deliberately does not cover is anything the
//! artifact does not depend on — provider features, cargo profile, grants; those
//! describe the *use* of the artifact, and they are re-evaluated on every run
//! because the cache sits before `trust::verify_*`, `install_auth` and the JIT
//! call gate. A cache entry is bytes plus the facts the compiler reported about
//! them, never an admission decision: a hit still has to pass the project's
//! signature/descriptor pins and the UK-4001 call gate.
//!
//! A corrupted or foreign entry is not silently used: it is reported and
//! rebuilt, so a half-written artifact cannot answer for this run.
//!
//! Two invocations may share one cache directory, so populating an entry takes
//! an exclusive advisory lock on `<cache>/<key>/.lock` for the whole
//! lookup→compile→store sequence. The first process compiles and stores; a
//! second one that started on the same key waits, then reads a hit instead of
//! compiling the same bytes again. The file renames below make each entry
//! internally consistent; the lock is what keeps two processes from
//! interleaving a refusal's `invalidate` with the other's successful store.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cargo::BuildRequest;
use crate::frontend::{self, Artifact, Export, Hardening, Liquid};

/// Bumped whenever the cache layout or the compiler invocation changes shape,
/// so an older entry cannot answer for a build that would now differ.
/// `/2`: the entry records the hardening posture (§2.7), so a sandboxed or
/// totality-checked artifact can never be answered by an unhardened one.
pub const SCHEMA: &str = "umbrella.frontend-cache/2";

/// EX8d: CodeObj cache schema. An AVCE object is what `cps2cell` emitted, so
/// its key is the CPS digest plus the helper bytes and the lowering posture.
/// It is never an admission decision: the cell is rebuilt and signed from the
/// cached AVCE and still goes through every host verification step.
pub const CODE_OBJ_SCHEMA: &str = "umbrella.codeobj-cache/1";

/// The literal arguments `frontend::compile` passes besides the paths. They are
/// part of the key because a changed lowering flag changes the artifact even
/// when the sources do not.
const COMPILER_INPUTS: &str =
    "compile --use-cps-jit --emit-cps-only --emit-cps-bundle --target-type=tc";

/// What a cache lookup did. Reported to the caller and the event stream so a
/// warm run is observable instead of looking like a fast cold one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// No cache directory was requested.
    Disabled,
    /// The entry was found and validated; the compiler did not run.
    Hit(String),
    /// No entry for this key; the compiler ran and the result was stored.
    Miss(String),
    /// An entry exists but could not be trusted; the compiler ran and the
    /// fresh result replaced the reason for the refusal with a valid entry.
    Invalid(String, String),
}

impl Outcome {
    pub fn key(&self) -> Option<&str> {
        match self {
            Outcome::Disabled => None,
            Outcome::Hit(key) | Outcome::Miss(key) | Outcome::Invalid(key, _) => Some(key),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Disabled => "disabled",
            Outcome::Hit(_) => "hit",
            Outcome::Miss(_) => "miss",
            Outcome::Invalid(_, _) => "invalid",
        }
    }

    /// Human text for stderr: the key on a hit/miss, the refusal on an invalid
    /// entry.
    pub fn detail(&self) -> Option<String> {
        match self {
            Outcome::Disabled => None,
            Outcome::Hit(key) => Some(key.clone()),
            Outcome::Miss(key) => Some(key.clone()),
            Outcome::Invalid(_, reason) => Some(reason.clone()),
        }
    }
}

/// The record stored beside the CPS bytes. It repeats the fields
/// `Artifact` carries so a load can rebuild the artifact without the compiler,
/// and the digest and module list are re-checked on every load rather than
/// trusted.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    modules: Vec<PathBuf>,
    module_names: Vec<String>,
    /// `(name, params, returns)` per export, in the order the compiler reported
    /// them after the artifact's deduplication.
    exports: Vec<(String, Vec<String>, String)>,
    functions: usize,
    cps_sha256: String,
    /// EX8d per-module CPS chunks as `(module name, hex bytes)`. Empty for an
    /// older entry or a compiler that wrote no bundle manifest.
    #[serde(default)]
    module_cps: Vec<(String, String)>,
    adapters: String,
    liquid_required: bool,
    liquid_notes: Vec<String>,
    /// The posture that shaped the bytes, repeated so a hit rebuilds the
    /// artifact without the compiler and still reports what it was built
    /// under. An older entry (no field) fails to parse and is rebuilt.
    hardening: Hardening,
}

impl Record {
    fn of(artifact: &Artifact) -> Self {
        Record {
            modules: artifact.modules.clone(),
            module_names: artifact.module_names.clone(),
            exports: artifact
                .exports
                .iter()
                .map(|e| (e.name.clone(), e.params.clone(), e.returns.clone()))
                .collect(),
            functions: artifact.functions,
            cps_sha256: artifact.cps_sha256.clone(),
            module_cps: artifact
                .module_cps
                .iter()
                .map(|(name, bytes)| (name.clone(), hex_encode(bytes)))
                .collect(),
            adapters: artifact.adapters.clone(),
            liquid_required: artifact.liquid == Liquid::Required,
            liquid_notes: artifact.liquid_notes.clone(),
            hardening: artifact.hardening.clone(),
        }
    }
}

/// Everything that shapes the provider build besides the sources: the request
/// and the build-affecting environment. Hashed into the run's key so a changed
/// profile, feature set or flag is a different build.
#[derive(Debug, Clone)]
pub struct ProviderInputs {
    pub request: BuildRequest,
    pub env: Vec<(String, String)>,
    /// Paths not to hash even though they sit under the crate directory — the
    /// cache itself, which a project-relative default puts inside the project.
    pub skip: Vec<PathBuf>,
}

/// The inputs one run's key covers. The provider half is absent when no build
/// is authorized, because then no provider build is cached and the front-end
/// artifact does not depend on one.
pub struct KeyInputs<'a> {
    pub austral: &'a Path,
    pub modules: &'a [PathBuf],
    pub liquid_required: bool,
    /// U25/§2.7: the hardening posture is part of the key. A sandboxed or
    /// totality-checked CPS bundle differs from an unhardened one, and an
    /// audit policy that admits a different set of calls can differ too, so
    /// neither may be answered by an entry that did not carry it.
    pub hardening: &'a Hardening,
    pub provider: Option<&'a ProviderInputs>,
}

fn hash_field(hasher: &mut Sha256, label: &str, bytes: &[u8]) {
    hasher.update((label.len() as u64).to_le_bytes());
    hasher.update(label.as_bytes());
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err("odd-length hex string".into());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.as_bytes().chunks(2) {
        let digit = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        };
        let hi = digit(pair[0]).ok_or_else(|| "bad hex digit".to_string())?;
        let lo = digit(pair[1]).ok_or_else(|| "bad hex digit".to_string())?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

/// The key over everything that shapes the run's derived artifacts: the
/// compiler invocation and binary, every module source in the derived order,
/// and — when a provider build is authorized — the crate tree, the build
/// request, the recorded build environment and the toolchain. `modules` is the
/// derived leaf-first list, whose entries may be `interface,body` pairs exactly
/// as the compiler takes them, so each part is read.
///
/// The provider half is a *content* digest of what umbrella can see: the crate
/// directory's files, the explicit request, the build-affecting variables,
/// every path dependency the manifests reach (workspace inheritance included),
/// the workspace lockfile, and the files a build script names with
/// `cargo:rerun-if-changed` (and the variables it names with
/// `cargo:rerun-if-env-changed`). The registry is still outside: its bytes are
/// not in the tree and cargo's checksums pin them. A project that pins
/// `library_sha256` still refuses stale bytes before the provider is mapped, and
/// the cache says so in its event rather than claiming more than it can.
pub fn key(inputs: &KeyInputs<'_>) -> Result<String, String> {
    let KeyInputs {
        austral,
        modules,
        liquid_required,
        hardening,
        provider,
    } = inputs;
    let mut h = Sha256::new();
    hash_field(&mut h, "schema", SCHEMA.as_bytes());
    hash_field(&mut h, "compiler-inputs", COMPILER_INPUTS.as_bytes());
    hash_field(
        &mut h,
        "liquid",
        if *liquid_required {
            b"required"
        } else {
            b"optional"
        },
    );
    // The switches, then the audit policy as a presence-tagged pair, so
    // "unset" and "set to the empty string" are different keys (the compiler
    // treats them differently: an empty allowlist admits nothing).
    hash_field(
        &mut h,
        "sandbox",
        if hardening.sandbox { b"on" } else { b"off" },
    );
    hash_field(
        &mut h,
        "totality",
        if hardening.totality { b"on" } else { b"off" },
    );
    for (label, value) in [
        ("lfi-allow", hardening.allow.as_deref()),
        ("lfi-deny", hardening.deny.as_deref()),
    ] {
        match value {
            Some(value) => {
                hash_field(&mut h, label, b"set");
                hash_field(&mut h, label, value.as_bytes());
            }
            None => hash_field(&mut h, label, b"unset"),
        }
    }
    let compiler = std::fs::read(austral)
        .map_err(|e| format!("front-end cache: read compiler {}: {e}", austral.display()))?;
    hash_field(&mut h, "austral", &compiler);
    hash_field(&mut h, "module-count", &(modules.len() as u64).to_le_bytes());
    for module in modules.iter() {
        let label = module.to_string_lossy();
        hash_field(&mut h, "module", label.as_bytes());
        for part in label.split(',') {
            let path = PathBuf::from(part);
            // A source that does not exist is the compiler's error to report
            // (the ordering check already tolerates it), so the key records
            // absence rather than failing before the front-end runs.
            match std::fs::read(&path) {
                Ok(bytes) => hash_field(&mut h, "source", &bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    hash_field(&mut h, "source-absent", part.as_bytes())
                }
                Err(e) => {
                    return Err(format!(
                        "front-end cache: read module {}: {e}",
                        path.display()
                    ))
                }
            }
        }
    }
    if let Some(provider) = provider {
        hash_provider(&mut h, provider)?;
    }
    Ok(sha256_hex(h.finalize().as_slice()))
}

/// Hash the provider build's inputs: request, environment, toolchain, the
/// crate tree, every path dependency the manifests reach (including
/// `workspace = true` inheritance), the workspace `Cargo.lock`, and the files a
/// build script declares with `cargo:rerun-if-changed`. Sorted worklists make
/// the key independent of directory iteration order.
///
/// Registry crates are still not digested: their bytes are not in the tree and
/// cargo's checksums pin them by version. A build-script input the script
/// computes at run time (a `format!`/environment expression) cannot be found
/// without running it, so that residue remains; the artifact's own digest and a
/// project's `library_sha256` remain the authority for it.
fn hash_provider(h: &mut Sha256, provider: &ProviderInputs) -> Result<(), String> {
    let request = &provider.request;
    hash_field(h, "crate-root", request.crate_dir.to_string_lossy().as_bytes());
    hash_field(h, "crate-package", request.package.as_deref().unwrap_or("").as_bytes());
    hash_field(
        h,
        "crate-target-dir",
        request
            .target_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
            .as_bytes(),
    );
    hash_field(h, "crate-profile", request.profile.as_str().as_bytes());
    hash_field(h, "crate-locked", &[request.locked as u8]);
    hash_field(h, "crate-offline", &[request.offline as u8]);
    hash_field(h, "crate-features", &(request.features.len() as u64).to_le_bytes());
    for feature in &request.features {
        hash_field(h, "crate-feature", feature.as_bytes());
    }
    hash_field(h, "crate-env", &(provider.env.len() as u64).to_le_bytes());
    for (name, value) in &provider.env {
        hash_field(h, "crate-env-name", name.as_bytes());
        hash_field(h, "crate-env-value", value.as_bytes());
    }
    let toolchain = toolchain_probe();
    hash_field(h, "toolchain", toolchain.as_bytes());

    let skip: Vec<PathBuf> = provider
        .skip
        .iter()
        .map(|p| canonical_or_absolute(p))
        .collect();

    // The workspace manifest (when `crate_dir` is a member) supplies the paths
    // a `{ workspace = true }` dependency inherits, and its `Cargo.lock` may sit
    // above the crate directory.
    let workspace = workspace_manifest(&request.crate_dir);
    let workspace_deps = workspace
        .as_ref()
        .map(|(manifest, value)| {
            let base = manifest.parent().unwrap_or_else(|| Path::new("."));
            workspace_path_dependencies(value, base)
        })
        .unwrap_or_default();

    let mut visited: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let mut manifests: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let mut env_names: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut roots: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    roots.insert(request.crate_dir.clone());

    if let Some((manifest, _)) = &workspace {
        let lock = manifest.with_file_name("Cargo.lock");
        if lock.is_file() && !inside_tree(&lock, &request.crate_dir) {
            roots.insert(lock);
        }
    }

    let mut processed: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    loop {
        let batch: Vec<PathBuf> = roots.iter().cloned().collect();
        roots.clear();
        for root in batch {
            hash_root(h, "crate", &root, &skip, &mut manifests, &mut visited)?;
        }
        let pending: Vec<PathBuf> = manifests.difference(&processed).cloned().collect();
        for manifest in pending {
            processed.insert(manifest.clone());
            let Some(value) = read_manifest(&manifest) else {
                // The bytes are already in the key; a manifest cargo cannot
                // parse is the build's error to report, not the key's.
                continue;
            };
            let dir = manifest
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            for path in dependency_paths(&value, &workspace_deps) {
                let path = if path.is_absolute() {
                    path
                } else {
                    dir.join(path)
                };
                if !inside_tree(&path, &request.crate_dir) {
                    roots.insert(path);
                }
            }
            // A workspace root's inherited dependencies are declared in its own
            // `[workspace.dependencies]`, which no package table names.
            for path in workspace_path_dependencies(&value, &dir).values() {
                if !inside_tree(path, &request.crate_dir) {
                    roots.insert(path.clone());
                }
            }
            if let Some(script) = build_script(&value, &dir) {
                if let Ok(text) = std::fs::read_to_string(&script) {
                    let (changed, env) = rerun_directives(&text);
                    for relative in changed {
                        let path = if Path::new(&relative).is_absolute() {
                            PathBuf::from(&relative)
                        } else {
                            dir.join(&relative)
                        };
                        if !inside_tree(&path, &request.crate_dir) {
                            roots.insert(path);
                        }
                    }
                    env_names.extend(env);
                }
            }
        }
        if roots.is_empty() {
            break;
        }
    }

    // A value the build script asked cargo to watch, so changing it is a
    // different build even though neither bytes nor argv moved.
    for name in env_names {
        hash_field(h, "build-env-name", name.as_bytes());
        match std::env::var_os(&name) {
            Some(value) => {
                hash_field(h, "build-env-set", &[1]);
                hash_field(h, "build-env-value", value.to_string_lossy().as_bytes());
            }
            None => hash_field(h, "build-env-set", &[0]),
        }
    }
    Ok(())
}

/// One file, directory or absent path that shapes a build, hashed under
/// `label`. Missing entries are recorded as absent (so creating one is a new
/// key), and symlinks are hashed as links, never followed.
fn hash_root(
    h: &mut Sha256,
    label: &str,
    root: &Path,
    skip: &[PathBuf],
    manifests: &mut std::collections::BTreeSet<PathBuf>,
    visited: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<(), String> {
    let canonical = canonical_or_absolute(root);
    if !visited.insert(canonical.clone()) || skip.iter().any(|s| canonical.starts_with(s)) {
        return Ok(());
    }
    let meta = match std::fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            hash_field(
                h,
                &format!("{label}-absent"),
                canonical.to_string_lossy().as_bytes(),
            );
            return Ok(());
        }
        Err(error) => {
            return Err(format!(
                "front-end cache: stat build input {}: {error}",
                root.display()
            ))
        }
    };
    hash_field(
        h,
        &format!("{label}-root"),
        canonical.to_string_lossy().as_bytes(),
    );
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(root)
            .map_err(|e| format!("front-end cache: read build link {}: {e}", root.display()))?;
        hash_field(
            h,
            &format!("{label}-link"),
            target.to_string_lossy().as_bytes(),
        );
        return Ok(());
    }
    if meta.is_file() {
        let bytes = std::fs::read(root)
            .map_err(|e| format!("front-end cache: read build input {}: {e}", root.display()))?;
        hash_field(h, &format!("{label}-bytes"), &bytes);
        if root.file_name() == Some(std::ffi::OsStr::new("Cargo.toml")) {
            manifests.insert(root.to_path_buf());
        }
        return Ok(());
    }
    if !meta.is_dir() {
        return Ok(());
    }
    let mut files = Vec::new();
    collect_crate_files(root, &mut files)?;
    files.sort();
    for path in files {
        let file_canonical = canonical_or_absolute(&path);
        if skip.iter().any(|s| file_canonical.starts_with(s)) {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        hash_field(h, &format!("{label}-path"), relative.as_bytes());
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("front-end cache: stat build input {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            // Do not follow: a symlinked directory can cycle, and the link's
            // target is part of what the build sees.
            let target = std::fs::read_link(&path)
                .map_err(|e| format!("front-end cache: read build link {}: {e}", path.display()))?;
            hash_field(
                h,
                &format!("{label}-link"),
                target.to_string_lossy().as_bytes(),
            );
        } else {
            let bytes = std::fs::read(&path).map_err(|e| {
                format!("front-end cache: read build input {}: {e}", path.display())
            })?;
            hash_field(h, &format!("{label}-bytes"), &bytes);
        }
        if path.file_name() == Some(std::ffi::OsStr::new("Cargo.toml")) {
            manifests.insert(path);
        }
    }
    Ok(())
}

fn canonical_or_absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|dir| dir.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

fn inside_tree(path: &Path, root: &Path) -> bool {
    canonical_or_absolute(path).starts_with(canonical_or_absolute(root))
}

fn read_manifest(path: &Path) -> Option<toml::Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
}

/// The nearest ancestor manifest with a `[workspace]` table, which is the one
/// cargo resolves members and `workspace = true` dependencies against.
fn workspace_manifest(crate_dir: &Path) -> Option<(PathBuf, toml::Value)> {
    let mut dir = Some(crate_dir);
    while let Some(current) = dir {
        let manifest = current.join("Cargo.toml");
        if let Some(value) = read_manifest(&manifest) {
            if value.get("workspace").is_some() {
                return Some((manifest, value));
            }
        }
        dir = current.parent();
    }
    None
}

/// `[workspace.dependencies]` entries that resolve to a directory, by name.
/// The paths are made absolute against the workspace manifest's directory so a
/// member can inherit one without knowing where its workspace root sits.
fn workspace_path_dependencies(
    value: &toml::Value,
    base: &Path,
) -> std::collections::BTreeMap<String, PathBuf> {
    let Some(table) = value
        .get("workspace")
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(|deps| deps.as_table())
    else {
        return std::collections::BTreeMap::new();
    };
    table
        .iter()
        .filter_map(|(name, spec)| {
            spec.get("path").and_then(|path| path.as_str()).map(|path| {
                let path = Path::new(path);
                let path = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    base.join(path)
                };
                (name.clone(), path)
            })
        })
        .collect()
}

/// Every dependency table a manifest can carry: the plain three, each
/// `[target.<cfg>]` copy, and (for a workspace root) the inherited list. Entries
/// with an explicit `path` and entries that inherit one are yielded; a registry
/// dependency carries nothing this cache can see.
fn dependency_paths(
    value: &toml::Value,
    workspace_deps: &std::collections::BTreeMap<String, PathBuf>,
) -> Vec<PathBuf> {
    let mut tables: Vec<&toml::Table> = Vec::new();
    fn collect<'a>(value: &'a toml::Value, out: &mut Vec<&'a toml::Table>) {
        for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(table) = value.get(key).and_then(|deps| deps.as_table()) {
                out.push(table);
            }
        }
        if let Some(targets) = value.get("target").and_then(|target| target.as_table()) {
            for target in targets.values() {
                collect(target, out);
            }
        }
    }
    collect(value, &mut tables);
    let mut paths = Vec::new();
    for table in tables {
        for (name, spec) in table {
            if let Some(path) = spec.get("path").and_then(|path| path.as_str()) {
                paths.push(PathBuf::from(path));
            } else if spec
                .get("workspace")
                .and_then(|flag| flag.as_bool())
                .unwrap_or(false)
            {
                if let Some(path) = workspace_deps.get(name) {
                    paths.push(path.clone());
                }
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

/// The package's build script: an explicit `[package] build` path, or `build.rs`
/// when the table does not override it. `build = false` means none.
fn build_script(value: &toml::Value, dir: &Path) -> Option<PathBuf> {
    match value
        .get("package")
        .and_then(|package| package.get("build"))
    {
        Some(toml::Value::String(path)) => Some(dir.join(path)),
        Some(_) => None,
        None => {
            let script = dir.join("build.rs");
            script.is_file().then_some(script)
        }
    }
}

/// The literal `cargo:rerun-if-changed=` / `cargo:rerun-if-env-changed=` values
/// a build script prints. This reads the script's source instead of running it;
/// a value composed at run time (`{...}` interpolation, escapes) is skipped,
/// which is the documented residue rather than a silently wrong input.
fn rerun_directives(script: &str) -> (Vec<String>, Vec<String>) {
    let mut changed = Vec::new();
    let mut env = Vec::new();
    for (marker, out) in [
        ("rerun-if-changed=", &mut changed),
        ("rerun-if-env-changed=", &mut env),
    ] {
        let mut from = 0;
        while let Some(found) = script[from..].find(marker) {
            let start = from + found + marker.len();
            let mut end = start;
            for (offset, ch) in script[start..].char_indices() {
                if ch == '"' || ch == '\n' || ch == '\\' {
                    break;
                }
                end = start + offset + ch.len_utf8();
            }
            let value = script[start..end].trim();
            if !value.is_empty() && !value.contains('{') && !value.contains('}') {
                out.push(value.to_string());
            }
            from = end.max(from + found + marker.len());
        }
        out.sort();
        out.dedup();
    }
    (changed, env)
}

/// Every regular file and symlink under `root`, without descending into build
/// output, version control or the cache itself.
fn collect_crate_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(root)
        .map_err(|e| format!("front-end cache: read crate directory {}: {e}", root.display()))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| format!("front-end cache: read crate directory {}: {e}", root.display()))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("front-end cache: stat crate entry {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            out.push(path);
            continue;
        }
        if meta.is_dir() {
            let name = entry.file_name();
            if name == "target" || name == ".git" || name == ".umbrella-cache" {
                continue;
            }
            collect_crate_files(&path, out)?;
        } else if meta.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// The toolchain's own version report. A cache hit skips cargo, so the compiler
/// that would have produced the artifact is an input; a missing tool processes
/// to an `unavailable` marker (the build fails later with its own message).
fn toolchain_probe() -> String {
    let mut out = String::new();
    // U06b: the probe is a supervised child with a short deadline and the
    // build-child environment, so a wedged toolchain cannot hang a cache key.
    for (program, args) in [("cargo", vec!["--version"]), ("rustc", vec!["-vV"])] {
        let mut command = std::process::Command::new(program);
        command.args(&args);
        crate::process::isolate_env(&mut command);
        match crate::process::run(command, std::time::Duration::from_secs(30)) {
            Ok(output) => {
                out.push_str(program);
                out.push('\n');
                out.push_str(&String::from_utf8_lossy(&output.stdout));
                out.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            Err(e) => out.push_str(&format!("{program}: unavailable: {e}\n")),
        }
    }
    out
}

/// Read and validate the entry for `key`. `Ok(None)` means there is no entry —
/// including a half-written one (the record is renamed into place last) — and
/// `Err` means an entry exists but must not answer for this run (a truncated
/// CPS, a digest mismatch, a different module list). The caller rebuilds in
/// both cases, and only an `Err` is reported as a corrupt entry, which is why
/// the distinction matters to a concurrent writer.
pub fn load(root: &Path, key: &str, modules: &[PathBuf]) -> Result<Option<Artifact>, String> {
    let dir = root.join(key);
    if !dir.exists() {
        return Ok(None);
    }
    let record_path = dir.join("artifact.json");
    let text = match std::fs::read_to_string(&record_path) {
        Ok(text) => text,
        // `store` writes `module.cps` first and the record last, so a missing
        // record is a half-written entry (or one another process just
        // invalidated), not a corrupt one. It must read as "no entry": the
        // caller then rebuilds, whereas an `Err` here would also delete the
        // `module.cps` a concurrent writer is about to pair with its record.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "front-end cache entry {} has no readable record ({e}); rebuilding",
                dir.display()
            ))
        }
    };
    let record: Record = serde_json::from_str(&text).map_err(|e| {
        format!(
            "front-end cache record {} does not parse ({e}); rebuilding",
            record_path.display()
        )
    })?;
    if record.modules != modules {
        return Err(format!(
            "front-end cache entry {} records a different module list; rebuilding",
            dir.display()
        ));
    }
    let cps_path = dir.join("module.cps");
    let cps = std::fs::read(&cps_path)
        .map_err(|e| format!("front-end cache entry has no {} ({e}); rebuilding", cps_path.display()))?;
    if cps.is_empty() {
        return Err(format!(
            "front-end cache entry {} holds an empty CPS artifact; rebuilding",
            cps_path.display()
        ));
    }
    let actual = sha256_hex(&cps);
    if actual != record.cps_sha256 {
        return Err(format!(
            "front-end cache entry {} records cps sha256 {} but holds {}; rebuilding",
            dir.display(),
            record.cps_sha256,
            actual
        ));
    }
    if record.functions == 0 || record.exports.is_empty() {
        return Err(format!(
            "front-end cache entry {} recorded no functions or no exports; rebuilding",
            dir.display()
        ));
    }
    let mut module_cps = Vec::with_capacity(record.module_cps.len());
    for (name, hex) in &record.module_cps {
        let bytes = hex_decode(hex).map_err(|e| {
            format!(
                "front-end cache entry {} has a bad module_cps digest ({e}); rebuilding",
                dir.display()
            )
        })?;
        module_cps.push((name.clone(), bytes));
    }
    let mut exports: Vec<Export> = record
        .exports
        .into_iter()
        .map(|(name, params, returns)| Export {
            name,
            params,
            returns,
        })
        .collect();
    exports.sort();
    Ok(Some(Artifact {
        modules: record.modules,
        module_names: record.module_names,
        exports,
        cps,
        cps_sha256: actual,
        module_cps,
        functions: record.functions,
        adapters: record.adapters,
        liquid: if record.liquid_required {
            Liquid::Required
        } else {
            Liquid::Optional
        },
        liquid_notes: record.liquid_notes,
        hardening: record.hardening,
    }))
}

/// An exclusive advisory lock on one key's cache directory, held across the
/// whole lookup→compile→store sequence. `std::fs::File::lock` is `flock` on
/// Unix: it is advisory, so it orders umbrella invocations that cooperate
/// (all of them do) and is a no-op on filesystems that do not carry locks,
/// which is why the atomic renames remain the corruption defense rather than
/// the lock.
struct EntryLock {
    file: std::fs::File,
}

impl EntryLock {
    /// Create the entry directory if needed and block until this process is
    /// the only one populating it.
    fn acquire(root: &Path, key: &str) -> Result<EntryLock, String> {
        let dir = root.join(key);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("front-end cache: create {}: {e}", dir.display()))?;
        let path = dir.join(".lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| format!("front-end cache: open lock {}: {e}", path.display()))?;
        file.lock()
            .map_err(|e| format!("front-end cache: lock {}: {e}", path.display()))?;
        Ok(EntryLock { file })
    }
}

impl Drop for EntryLock {
    fn drop(&mut self) {
        // Closing the file releases the lock; unlocking explicitly keeps the
        // release tied to this value rather than to the descriptor's lifetime.
        let _ = self.file.unlock();
    }
}

/// Remove an entry that failed validation. A refusal is a statement about the
/// bytes on disk, so it must not survive the rebuild that replaces them:
/// otherwise every later run would report the same corrupt entry and recompile.
pub fn invalidate(root: &Path, key: &str) -> Result<(), String> {
    let dir = root.join(key);
    // Only the front-end half: the same key can hold a valid provider build
    // and adapter crate, and a truncated CPS says nothing about those.
    for file in ["module.cps", "artifact.json"] {
        let path = dir.join(file);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(_) if !path.exists() => {}
            Err(e) => {
                return Err(format!(
                    "front-end cache: remove corrupt entry {}: {e}",
                    path.display()
                ))
            }
        }
    }
    Ok(())
}

/// Store `artifact` under `key`, each file renamed into place, record last: a
/// concurrent reader sees a miss until the record lands (never a corrupt entry,
/// which `load` reserves for an entry that does exist). An entry that already
/// exists is left alone — every writer of one key computed the same inputs, so
/// the second result is not more current than the first.
pub fn store(root: &Path, key: &str, artifact: &Artifact) -> Result<(), String> {
    let final_dir = root.join(key);
    if final_dir.join("artifact.json").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&final_dir)
        .map_err(|e| format!("front-end cache: create {}: {e}", final_dir.display()))?;
    // The key directory can already exist for the provider/adapter halves, so
    // each file is written aside and renamed into place rather than moving a
    // whole temporary directory onto a non-empty one.
    let tmp_cps = final_dir.join(format!(".tmp-cps-{}", std::process::id()));
    std::fs::write(&tmp_cps, &artifact.cps)
        .map_err(|e| format!("front-end cache: write CPS: {e}"))?;
    std::fs::rename(&tmp_cps, final_dir.join("module.cps"))
        .map_err(|e| format!("front-end cache: move CPS into place: {e}"))?;
    let record = serde_json::to_string(&Record::of(artifact))
        .map_err(|e| format!("front-end cache: render record: {e}"))?;
    let tmp_record = final_dir.join(format!(".tmp-record-{}", std::process::id()));
    std::fs::write(&tmp_record, record)
        .map_err(|e| format!("front-end cache: write record: {e}"))?;
    std::fs::rename(&tmp_record, final_dir.join("artifact.json"))
        .map_err(|e| format!("front-end cache: move record into place: {e}"))?;
    Ok(())
}

/// The provider build's cache record. The copy is what a hit maps, so the
/// digest is re-checked on load and the recorded source path is diagnostic.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProviderRecord {
    source: PathBuf,
    file: String,
    sha256: String,
}

/// The cached provider library this key's cargo build produced, if the entry
/// is present and intact. The returned path is the cache's own copy: adapter
/// crates link it and the provider is mapped from it, so one path is shared by
/// every consumer in the run.
pub fn load_provider(root: &Path, key: &str) -> Result<Option<PathBuf>, String> {
    let dir = root.join(key).join("provider");
    let record_path = dir.join("provider.json");
    if !record_path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&record_path).map_err(|e| {
        format!(
            "provider cache entry {} has no readable record ({e}); rebuilding",
            dir.display()
        )
    })?;
    let record: ProviderRecord = serde_json::from_str(&text).map_err(|e| {
        format!(
            "provider cache record {} does not parse ({e}); rebuilding",
            record_path.display()
        )
    })?;
    let path = dir.join(&record.file);
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("provider cache entry has no {} ({e}); rebuilding", path.display()))?;
    if bytes.is_empty() {
        return Err(format!(
            "provider cache entry {} is empty; rebuilding",
            path.display()
        ));
    }
    let actual = sha256_hex(&bytes);
    if actual != record.sha256 {
        return Err(format!(
            "provider cache entry {} records sha256 {} but holds {}; rebuilding",
            path.display(),
            record.sha256,
            actual
        ));
    }
    Ok(Some(path))
}

/// Copy a built provider into the key's entry and return the cache path. An
/// existing copy is replaced: the key changed or the old entry was refused, so
/// the fresh bytes are the ones this run built.
pub fn store_provider(root: &Path, key: &str, source: &Path) -> Result<PathBuf, String> {
    let dir = root.join(key).join("provider");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("provider cache: create {}: {e}", dir.display()))?;
    let file = source
        .file_name()
        .ok_or_else(|| format!("provider cache: {} has no file name", source.display()))?
        .to_owned();
    let bytes = std::fs::read(source)
        .map_err(|e| format!("provider cache: read {}: {e}", source.display()))?;
    let final_path = dir.join(&file);
    let tmp = dir.join(format!(".tmp-{}-{}", std::process::id(), file.to_string_lossy()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("provider cache: write copy: {e}"))?;
    std::fs::rename(&tmp, &final_path)
        .map_err(|e| format!("provider cache: move copy into place: {e}"))?;
    let record = ProviderRecord {
        source: source.to_path_buf(),
        file: file.to_string_lossy().into_owned(),
        sha256: sha256_hex(&bytes),
    };
    let text = serde_json::to_string(&record)
        .map_err(|e| format!("provider cache: render record: {e}"))?;
    let tmp_record = dir.join(format!(".tmp-record-{}", std::process::id()));
    std::fs::write(&tmp_record, text)
        .map_err(|e| format!("provider cache: write record: {e}"))?;
    std::fs::rename(&tmp_record, dir.join("provider.json"))
        .map_err(|e| format!("provider cache: move record into place: {e}"))?;
    Ok(final_path)
}

/// EX8d: key for the CodeObj/AVCE cache. `helper` is the `cps2cell` binary
/// that emits the bytes; its digest is the Cranelift stage identity, so a
/// changed bridge cannot reuse an object compiled by an older one.
pub fn codeobj_key(cps: &[u8], helper: &Path) -> Result<String, String> {
    let mut h = Sha256::new();
    hash_field(&mut h, "schema", CODE_OBJ_SCHEMA.as_bytes());
    hash_field(&mut h, "cps", cps);
    let helper_bytes = std::fs::read(helper)
        .map_err(|e| format!("codeobj cache: read helper {}: {e}", helper.display()))?;
    if helper_bytes.is_empty() {
        return Err("codeobj cache: helper is empty".into());
    }
    hash_field(&mut h, "helper", &helper_bytes);
    hash_field(
        &mut h,
        "target-triple",
        std::env::var("AVM_TARGET_TRIPLE")
            .unwrap_or_else(|_| format!("{}-word{}", std::env::consts::OS, std::mem::size_of::<usize>() * 8))
            .as_bytes(),
    );
    for name in [
        "AVM_LFI_BTI",
        "AVM_LFI_PINNED_REG",
        "AVM_LFI_SANDBOX",
        "AVM_LFI_ALLOW",
        "AVM_LFI_DENY",
    ] {
        match std::env::var(name) {
            Ok(value) => {
                hash_field(&mut h, name, b"set");
                hash_field(&mut h, name, value.as_bytes());
            }
            Err(_) => hash_field(&mut h, name, b"unset"),
        }
    }
    Ok(sha256_hex(h.finalize().as_slice()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CodeObjRecord {
    sha256: String,
    bytes: u64,
}

/// Load a cached AVCE object. A missing record is a miss; a record whose bytes
/// do not match its digest is an error, and the caller must rebuild instead of
/// trusting it.
pub fn load_codeobj(root: &Path, key: &str) -> Result<Option<Vec<u8>>, String> {
    let dir = root.join("codeobj").join(key);
    let record_path = dir.join("object.json");
    if !record_path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&record_path).map_err(|e| {
        format!(
            "codeobj cache entry {} has no readable record ({e}); rebuilding",
            dir.display()
        )
    })?;
    let record: CodeObjRecord = serde_json::from_str(&text).map_err(|e| {
        format!(
            "codeobj cache record {} does not parse ({e}); rebuilding",
            record_path.display()
        )
    })?;
    let object_path = dir.join("object.avce");
    let bytes = std::fs::read(&object_path).map_err(|e| {
        format!(
            "codeobj cache entry has no {} ({e}); rebuilding",
            object_path.display()
        )
    })?;
    if bytes.is_empty() || bytes.len() as u64 != record.bytes {
        return Err(format!(
            "codeobj cache entry {} records {} bytes but holds {}; rebuilding",
            dir.display(),
            record.bytes,
            bytes.len()
        ));
    }
    let actual = sha256_hex(&bytes);
    if actual != record.sha256 {
        return Err(format!(
            "codeobj cache entry {} records sha256 {} but holds {}; rebuilding",
            dir.display(),
            record.sha256,
            actual
        ));
    }
    Ok(Some(bytes))
}

/// Store AVCE bytes under the CodeObj key, atomically replacing any previous
/// object so a corrupt entry cannot survive its rebuild.
pub fn store_codeobj(root: &Path, key: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("codeobj cache: refusing to store an empty object".into());
    }
    let base = root.join("codeobj");
    let _lock = EntryLock::acquire(&base, key)?;
    let dir = base.join(key);
    let tmp = dir.join(format!(".tmp-object-{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("codeobj cache: write object: {e}"))?;
    std::fs::rename(&tmp, dir.join("object.avce"))
        .map_err(|e| format!("codeobj cache: move object into place: {e}"))?;
    let record = CodeObjRecord {
        sha256: sha256_hex(bytes),
        bytes: bytes.len() as u64,
    };
    let text = serde_json::to_string(&record)
        .map_err(|e| format!("codeobj cache: render record: {e}"))?;
    let tmp_record = dir.join(format!(".tmp-record-{}", std::process::id()));
    std::fs::write(&tmp_record, text).map_err(|e| format!("codeobj cache: write record: {e}"))?;
    std::fs::rename(&tmp_record, dir.join("object.json"))
        .map_err(|e| format!("codeobj cache: move record into place: {e}"))?;
    Ok(())
}

/// Remove a provider copy that failed validation, leaving the front-end half of
/// the entry in place.
pub fn invalidate_provider(root: &Path, key: &str) -> Result<(), String> {
    let dir = root.join(key).join("provider");
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(_) if !dir.exists() => Ok(()),
        Err(e) => Err(format!(
            "provider cache: remove corrupt entry {}: {e}",
            dir.display()
        )),
    }
}

/// The digest an adapter crate is stored under. It covers the rendered wrapper
/// source, the generation its tables name, the provider image it links and the
/// adapter runtime rlib it compiles against — the provider path as well as its
/// bytes, because that path is what the artifact records as `DT_NEEDED`.
pub fn adapter_digest(
    source: &str,
    generation: u32,
    provider: &Path,
    adapter_rlib: &Path,
) -> Result<String, String> {
    let mut h = Sha256::new();
    hash_field(&mut h, "schema", SCHEMA.as_bytes());
    hash_field(&mut h, "adapter-source", source.as_bytes());
    hash_field(&mut h, "generation", &generation.to_le_bytes());
    hash_field(
        &mut h,
        "provider-path",
        provider.to_string_lossy().as_bytes(),
    );
    let provider_bytes = std::fs::read(provider)
        .map_err(|e| format!("adapter cache: read provider {}: {e}", provider.display()))?;
    hash_field(&mut h, "provider", &provider_bytes);
    let rlib = std::fs::read(adapter_rlib)
        .map_err(|e| format!("adapter cache: read adapter rt {}: {e}", adapter_rlib.display()))?;
    hash_field(&mut h, "adapter-rt", &rlib);
    Ok(sha256_hex(h.finalize().as_slice()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AdapterRecord {
    file: String,
    sha256: String,
    generation: u32,
}

/// A validated cached adapter crate: the image to map and the generation its
/// handle tables were rendered at.
pub fn load_adapter(
    root: &Path,
    key: &str,
    digest: &str,
) -> Result<Option<(PathBuf, u32)>, String> {
    let dir = root.join(key).join("adapters").join(digest);
    let record_path = dir.join("adapters.json");
    if !record_path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&record_path).map_err(|e| {
        format!(
            "adapter cache entry {} has no readable record ({e}); rebuilding",
            dir.display()
        )
    })?;
    let record: AdapterRecord = serde_json::from_str(&text).map_err(|e| {
        format!(
            "adapter cache record {} does not parse ({e}); rebuilding",
            record_path.display()
        )
    })?;
    let path = dir.join(&record.file);
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("adapter cache entry has no {} ({e}); rebuilding", path.display()))?;
    if bytes.is_empty() {
        return Err(format!(
            "adapter cache entry {} is empty; rebuilding",
            path.display()
        ));
    }
    let actual = sha256_hex(&bytes);
    if actual != record.sha256 {
        return Err(format!(
            "adapter cache entry {} records sha256 {} but holds {}; rebuilding",
            path.display(),
            record.sha256,
            actual
        ));
    }
    Ok(Some((path, record.generation)))
}

/// Copy a built adapter crate into its digest's entry and return the cache
/// path. The copy — not the scratch build — is what the process maps, so a
/// warm run reuses exactly the bytes this run would have built.
pub fn store_adapter(
    root: &Path,
    key: &str,
    digest: &str,
    built: &Path,
    generation: u32,
) -> Result<PathBuf, String> {
    let dir = root.join(key).join("adapters").join(digest);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("adapter cache: create {}: {e}", dir.display()))?;
    let file = built
        .file_name()
        .ok_or_else(|| format!("adapter cache: {} has no file name", built.display()))?
        .to_owned();
    let bytes = std::fs::read(built)
        .map_err(|e| format!("adapter cache: read {}: {e}", built.display()))?;
    let final_path = dir.join(&file);
    let tmp = dir.join(format!(".tmp-{}-{}", std::process::id(), file.to_string_lossy()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("adapter cache: write copy: {e}"))?;
    std::fs::rename(&tmp, &final_path)
        .map_err(|e| format!("adapter cache: move copy into place: {e}"))?;
    let record = AdapterRecord {
        file: file.to_string_lossy().into_owned(),
        sha256: sha256_hex(&bytes),
        generation,
    };
    let text = serde_json::to_string(&record)
        .map_err(|e| format!("adapter cache: render record: {e}"))?;
    let tmp_record = dir.join(format!(".tmp-record-{}", std::process::id()));
    std::fs::write(&tmp_record, text)
        .map_err(|e| format!("adapter cache: write record: {e}"))?;
    std::fs::rename(&tmp_record, dir.join("adapters.json"))
        .map_err(|e| format!("adapter cache: move record into place: {e}"))?;
    Ok(final_path)
}

/// Compile `modules` in `austral`, reusing a validated entry when `root` is
/// set and the key matches. The returned [`Outcome`] says which path ran; the
/// artifact is the same shape either way, so every admission check the caller
/// performs afterwards is unchanged and unskippable.
pub fn compile_cached(
    austral: &Path,
    modules: &[PathBuf],
    liquid_required: bool,
    hardening: &Hardening,
    root: Option<&Path>,
) -> Result<(Artifact, Outcome), String> {
    let Some(root) = root else {
        let artifact = frontend::compile_with(austral, modules, liquid_required, hardening.clone())?;
        return Ok((artifact, Outcome::Disabled));
    };
    let key = key(&KeyInputs {
        austral,
        modules,
        liquid_required,
        hardening,
        provider: None,
    })?;
    compile_cached_keyed(austral, modules, liquid_required, hardening, root, &key)
}

/// The same lookup with the key already derived, so one run's front-end,
/// provider and adapter artifacts all live under one key.
pub fn compile_cached_keyed(
    austral: &Path,
    modules: &[PathBuf],
    liquid_required: bool,
    hardening: &Hardening,
    root: &Path,
    key: &str,
) -> Result<(Artifact, Outcome), String> {
    let key = key.to_string();
    // U18/RUN08: one key is populated by one process at a time, so a second
    // invocation that computes the same inputs waits here and then reads the
    // first one's entry. Held through the store (and through a refusal's
    // `invalidate`), because the invalidate→store window is exactly where a
    // concurrent writer's bytes could be deleted.
    let _entry = EntryLock::acquire(root, &key)?;
    match load(root, &key, modules) {
        Ok(Some(artifact)) => return Ok((artifact, Outcome::Hit(key))),
        Ok(None) => {}
        Err(reason) => {
            let artifact =
                frontend::compile_with(austral, modules, liquid_required, hardening.clone())?;
            invalidate(root, &key)?;
            store(root, &key, &artifact)?;
            return Ok((artifact, Outcome::Invalid(key, reason)));
        }
    }
    let artifact = frontend::compile_with(austral, modules, liquid_required, hardening.clone())?;
    store(root, &key, &artifact)?;
    Ok((artifact, Outcome::Miss(key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-cache-unit-{}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn artifact(cps: &[u8], modules: &[PathBuf]) -> Artifact {
        Artifact {
            modules: modules.to_vec(),
            module_names: vec!["M".to_string()],
            exports: vec![Export {
                name: "compute".to_string(),
                params: Vec::new(),
                returns: "Int64".to_string(),
            }],
            cps: cps.to_vec(),
            cps_sha256: sha256_hex(cps),
            module_cps: Vec::new(),
            functions: 1,
            adapters: String::new(),
            liquid: Liquid::Optional,
            liquid_notes: Vec::new(),
            hardening: Hardening::default(),
        }
    }

    #[test]
    fn a_stored_artifact_round_trips_and_a_shortened_cps_is_refused() {
        let dir = scratch("roundtrip");
        let modules = vec![dir.join("M.aum")];
        let source = artifact(b"CPS1", &modules);
        let root = dir.join("cache");
        store(&root, "k", &source).unwrap();
        let loaded = load(&root, "k", &modules).unwrap().expect("entry");
        assert_eq!(loaded, source);
        // An entry whose bytes no longer match its recorded digest is not used.
        std::fs::write(root.join("k/module.cps"), b"CPS").unwrap();
        let err = load(&root, "k", &modules).unwrap_err();
        assert!(err.contains("rebuilding"), "{err}");
        assert!(err.contains("sha256"), "{err}");
    }

    #[test]
    fn a_different_module_list_is_not_answered_by_another_entry() {
        let dir = scratch("modules");
        let stored_modules = vec![dir.join("M.aum")];
        let root = dir.join("cache");
        store(&root, "k", &artifact(b"CPS1", &stored_modules)).unwrap();
        let asked = vec![dir.join("Other.aum")];
        let err = load(&root, "k", &asked).unwrap_err();
        assert!(err.contains("different module list"), "{err}");
    }

    #[test]
    fn a_missing_entry_is_a_miss_not_an_error() {
        let dir = scratch("missing");
        assert!(load(&dir.join("cache"), "nope", &[]).unwrap().is_none());
    }

    #[test]
    fn a_provider_copy_round_trips_and_a_corrupt_copy_is_refused() {
        let dir = scratch("provider");
        let source = dir.join("libprovider.so");
        std::fs::write(&source, b"ELF-ish").unwrap();
        let root = dir.join("cache");
        let cached = store_provider(&root, "k", &source).unwrap();
        assert_eq!(std::fs::read(&cached).unwrap(), b"ELF-ish");
        assert_eq!(load_provider(&root, "k").unwrap(), Some(cached.clone()));

        // A copy whose bytes no longer match its record is not mapped.
        std::fs::write(&cached, b"truncated").unwrap();
        let err = load_provider(&root, "k").unwrap_err();
        assert!(err.contains("rebuilding") && err.contains("sha256"), "{err}");
        invalidate_provider(&root, "k").unwrap();
        assert!(load_provider(&root, "k").unwrap().is_none());
    }

    fn key_for(
        compiler: &Path,
        module: &Path,
        provider: Option<&ProviderInputs>,
    ) -> String {
        key(&KeyInputs {
            austral: compiler,
            modules: std::slice::from_ref(&module.to_path_buf()),
            liquid_required: false,
            hardening: &Hardening::default(),
            provider,
        })
        .expect("derive key")
    }

    #[test]
    fn the_hardening_posture_and_its_audit_policy_are_part_of_the_key() {
        let dir = scratch("key-hardening");
        let compiler = dir.join("austral");
        std::fs::write(&compiler, b"compiler").unwrap();
        let module = dir.join("M.aum");
        std::fs::write(&module, b"module M;\n").unwrap();
        let modules = vec![module.clone()];
        let derive = |hardening: &Hardening| {
            key(&KeyInputs {
                austral: &compiler,
                modules: &modules,
                liquid_required: false,
                hardening,
                provider: None,
            })
            .expect("derive key")
        };
        let plain = derive(&Hardening::default());
        assert_ne!(
            plain,
            derive(&Hardening {
                sandbox: true,
                ..Hardening::default()
            }),
            "a checked-memory artifact must not answer for an unchecked one"
        );
        assert_ne!(
            plain,
            derive(&Hardening {
                totality: true,
                ..Hardening::default()
            }),
            "a totality-checked artifact is a different compile"
        );
        assert_ne!(
            plain,
            derive(&Hardening {
                deny: Some("uk_write".to_string()),
                ..Hardening::default()
            }),
            "a narrowed audit policy can change what the compiler admits"
        );
        assert_ne!(
            derive(&Hardening {
                allow: Some(String::new()),
                ..Hardening::default()
            }),
            derive(&Hardening {
                allow: None,
                ..Hardening::default()
            }),
            "an empty allowlist admits nothing and is not the same as no allowlist"
        );
    }

    #[test]
    fn the_key_covers_the_provider_crate_and_request() {
        let dir = scratch("key-provider");
        let compiler = dir.join("austral");
        std::fs::write(&compiler, b"compiler").unwrap();
        let module = dir.join("M.aum");
        std::fs::write(&module, b"module M;\n").unwrap();
        let crate_dir = dir.join("crate");
        std::fs::create_dir_all(crate_dir.join("src")).unwrap();
        std::fs::write(crate_dir.join("Cargo.toml"), b"[package]\nname=\"p\"\n").unwrap();
        std::fs::write(crate_dir.join("src/lib.rs"), b"pub fn a() {}\n").unwrap();

        let request = BuildRequest::new(crate_dir.clone());
        let provider = ProviderInputs {
            request: request.clone(),
            env: Vec::new(),
            skip: Vec::new(),
        };
        let front_end_only = key_for(&compiler, &module, None);
        let with_provider = key_for(&compiler, &module, Some(&provider));
        assert_ne!(
            front_end_only, with_provider,
            "a cached provider build must not answer for a run that has none"
        );

        std::fs::write(crate_dir.join("src/lib.rs"), b"pub fn b() {}\n").unwrap();
        assert_ne!(
            with_provider,
            key_for(&compiler, &module, Some(&provider)),
            "an edited crate is a different key"
        );

        let mut featured = request.clone();
        featured.features.push("extra".to_string());
        let featured_provider = ProviderInputs {
            request: featured,
            env: Vec::new(),
            skip: Vec::new(),
        };
        assert_ne!(
            with_provider,
            key_for(&compiler, &module, Some(&featured_provider)),
            "the build request is part of the key"
        );
    }

    /// U18: a path dependency outside the crate directory is part of the build,
    /// so its bytes are part of the key — and a sibling that is not a
    /// dependency is not.
    #[test]
    fn the_key_covers_a_path_dependency_outside_the_crate_dir() {
        let dir = scratch("key-path-dep");
        let compiler = dir.join("austral");
        std::fs::write(&compiler, b"compiler").unwrap();
        let module = dir.join("M.aum");
        std::fs::write(&module, b"module M;\n").unwrap();

        let crate_dir = dir.join("crate");
        std::fs::create_dir_all(crate_dir.join("src")).unwrap();
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ndep = { path = \"../dep\" }\n",
        )
        .unwrap();
        std::fs::write(crate_dir.join("src/lib.rs"), b"pub fn a() {}\n").unwrap();
        let dep = dir.join("dep");
        std::fs::create_dir_all(dep.join("src")).unwrap();
        std::fs::write(
            dep.join("Cargo.toml"),
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dep.join("src/lib.rs"), b"pub fn dep() -> i64 { 1 }\n").unwrap();

        let provider = ProviderInputs {
            request: BuildRequest::new(crate_dir.clone()),
            env: Vec::new(),
            skip: Vec::new(),
        };
        let first = key_for(&compiler, &module, Some(&provider));
        std::fs::write(dep.join("src/lib.rs"), b"pub fn dep() -> i64 { 2 }\n").unwrap();
        let edited = key_for(&compiler, &module, Some(&provider));
        assert_ne!(
            first, edited,
            "a path dependency outside the crate directory is part of the build"
        );

        std::fs::write(dir.join("unrelated.txt"), b"not an input").unwrap();
        assert_eq!(
            edited,
            key_for(&compiler, &module, Some(&provider)),
            "a file beside the dependency is not part of the build"
        );
    }

    /// U18: a build script's `cargo:rerun-if-changed` file is an input even
    /// though it sits outside the crate directory. A sibling it does not name
    /// is not, so the key follows the directive instead of the whole parent.
    #[test]
    fn the_key_covers_a_build_scripts_rerun_inputs() {
        let dir = scratch("key-rerun");
        let compiler = dir.join("austral");
        std::fs::write(&compiler, b"compiler").unwrap();
        let module = dir.join("M.aum");
        std::fs::write(&module, b"module M;\n").unwrap();

        let crate_dir = dir.join("crate");
        std::fs::create_dir_all(crate_dir.join("src")).unwrap();
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(crate_dir.join("src/lib.rs"), b"pub fn a() {}\n").unwrap();
        std::fs::write(
            crate_dir.join("build.rs"),
            br#"fn main() { println!("cargo:rerun-if-changed=../shared/asset.txt"); }"#,
        )
        .unwrap();
        let shared = dir.join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("asset.txt"), b"one").unwrap();

        let provider = ProviderInputs {
            request: BuildRequest::new(crate_dir.clone()),
            env: Vec::new(),
            skip: Vec::new(),
        };
        let first = key_for(&compiler, &module, Some(&provider));
        std::fs::write(shared.join("asset.txt"), b"two").unwrap();
        let edited = key_for(&compiler, &module, Some(&provider));
        assert_ne!(
            first, edited,
            "a rerun-if-changed input outside the crate is part of the build"
        );

        std::fs::write(shared.join("other.txt"), b"not named").unwrap();
        assert_eq!(
            edited,
            key_for(&compiler, &module, Some(&provider)),
            "a file the build script did not name is not part of the build"
        );

        std::fs::remove_file(shared.join("asset.txt")).unwrap();
        assert_ne!(
            edited,
            key_for(&compiler, &module, Some(&provider)),
            "a watched file disappearing is a different build"
        );
    }

    #[test]
    fn an_adapter_entry_is_keyed_by_source_generation_and_provider() {
        let dir = scratch("adapter");
        let provider = dir.join("libprovider.so");
        std::fs::write(&provider, b"provider").unwrap();
        let rlib = dir.join("libbridge.rlib");
        std::fs::write(&rlib, b"bridge").unwrap();

        let digest = adapter_digest("generated", 1, &provider, &rlib).unwrap();
        assert_eq!(
            digest,
            adapter_digest("generated", 1, &provider, &rlib).unwrap()
        );
        assert_ne!(
            digest,
            adapter_digest("generated", 2, &provider, &rlib).unwrap(),
            "a generation's tables are part of the artifact"
        );

        let built = dir.join("libadapters_1.so");
        std::fs::write(&built, b"adapter image").unwrap();
        let root = dir.join("cache");
        let cached = store_adapter(&root, "k", &digest, &built, 1).unwrap();
        assert_eq!(
            load_adapter(&root, "k", &digest).unwrap(),
            Some((cached, 1))
        );
        assert_eq!(load_adapter(&root, "k", "other").unwrap(), None);
    }
}
