//! `stdenv.build` — the executor behind a derivation's `builder_symbol`
//! (PLAN_avm_pkg.md §9.12, §9.13).
//!
//! Before this module `builder_symbol` was metadata: it fed the derivation
//! hash, the memo table and the plan graph, but nothing unpacked a source or
//! ran a build. A build here is four steps, each one a fact the caller can
//! check:
//!
//! 1. **fetch** every source by its content address through [`BuildStore`];
//! 2. **unpack** it into a fresh source tree (`tar` for a tar archive — plain,
//!    gzip, bzip2 or xz — and a plain file for anything else);
//! 3. **run** the derivation's stage script with `sh -c`, `$out` naming a
//!    fresh output directory and the derivation's `env_vars` exported, through
//!    [`Runner::run_in`], so the Cedar capability gate and the namespace tier
//!    still apply;
//! 4. **content-address the output tree** by packing it into a *canonical*
//!    ustar archive — entries sorted by path, mtime/uid/gid zeroed, modes
//!    reduced to 0644/0755 — and hashing that archive with BLAKE3. The digest
//!    is the tree's address, and a [`BuildStore`] that accepts the archive can
//!    serve the same bytes back.
//!
//! The canonical form is what makes the address meaningful: the same output
//! built twice, on different hosts or at different times, is the same digest.
//! An archive whose entries kept their mtimes or their host uid would not be.
//!
//! A build runs hermetically when the runner is hermetic *and* the caller
//! named a [`HostToolchain`]: the sysroot and every tool-path directory are
//! bound into the pivot root at their own paths, so `cc`/`make`/`as` from the
//! host still run while `/usr`, `/etc`, the host `/tmp` and all of `/bin` but
//! the bound `/bin/sh` are not in that root. The work tree is bound at
//! [`HERMETIC_WORK_ROOT`] as well as at
//! its host path, and the child's `$out`/`$PWD`/dependency prefixes name the
//! fixed root: a build environment that names the caller's `--work` would make
//! the tree address depend on where the build ran. A host toolchain whose
//! runtime closure is in `/nix/store` needs no separate closure bind — the
//! pivot root already carries the store read-only. Without a declared
//! toolchain the build keeps the namespace tier, and the root it *would* have
//! had is not pretended (§9.12 records the measurement).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::runner::{Runner, RunnerError};

/// The builder symbol this executor implements.
pub const STDENV_BUILD: &str = "stdenv.build";

/// A build that cannot run, or that ran and could not be addressed.
#[derive(Debug)]
pub enum BuildError {
    /// Filesystem failure inside the work directory.
    Io(std::io::Error),
    /// A source digest is missing or unreadable in the store.
    Source { digest: String, message: String },
    /// `tar` could not unpack a source.
    Unpack { source: String, stderr: String },
    /// The derivation names a builder this executor does not implement.
    UnsupportedBuilder(String),
    /// A derivation read from JSON is missing a field or has the wrong shape.
    Spec(String),
    /// A path cannot be represented in a ustar header.
    PathTooLong(String),
    /// The capability gate refused, or the process could not be spawned.
    Runner(RunnerError),
    /// A produced ELF the requested target profile would refuse. The stage is
    /// fail-closed: its tree is reported but never stored as an output.
    Audit { path: String, message: String },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::Io(e) => write!(f, "build i/o: {e}"),
            BuildError::Source { digest, message } => {
                write!(f, "source {digest}: {message}")
            }
            BuildError::Unpack { source, stderr } => {
                write!(f, "cannot unpack source {source}: {stderr}")
            }
            BuildError::UnsupportedBuilder(symbol) => {
                write!(
                    f,
                    "unsupported builder `{symbol}` (expected `{STDENV_BUILD}`)"
                )
            }
            BuildError::Spec(what) => write!(f, "build spec: {what}"),
            BuildError::PathTooLong(path) => {
                write!(f, "path does not fit a ustar header: {path}")
            }
            BuildError::Runner(e) => write!(f, "{e}"),
            BuildError::Audit { path, message } => {
                write!(f, "output ELF {path} fails the target audit: {message}")
            }
        }
    }
}

impl std::error::Error for BuildError {}

impl From<std::io::Error> for BuildError {
    fn from(e: std::io::Error) -> Self {
        BuildError::Io(e)
    }
}

impl From<RunnerError> for BuildError {
    fn from(e: RunnerError) -> Self {
        BuildError::Runner(e)
    }
}

/// Where sources come from and where an output archive can be stored.
///
/// [`avm_cas::ChunkStore`] is the live implementation: sources are root
/// manifests whose payload is the archive, and an output is stored as a new
/// manifest whose identity digest is returned. A `BTreeMap` is enough for
/// tests, and the default [`Self::put_output`] records nothing.
pub trait BuildStore {
    fn read_source(&self, digest: &str) -> Result<Vec<u8>, BuildError>;

    /// Store `archive` as a derivation's output. `drv_hash` is
    /// [`BuildSpec::derivation_hash`], recorded on the manifest so
    /// [`Self::find_output`] can tell whether the same derivation already
    /// ran; return the manifest's identity digest.
    fn put_output(
        &self,
        _name: &str,
        _version: &str,
        _drv_hash: &str,
        _archive: &[u8],
    ) -> Result<Option<String>, BuildError> {
        Ok(None)
    }

    /// The stored output of the derivation whose inputs hash to `drv_hash`,
    /// as `(manifest digest, archive)`. `None` when no such output exists.
    fn find_output(
        &self,
        _name: &str,
        _version: &str,
        _drv_hash: &str,
    ) -> Result<Option<(String, Vec<u8>)>, BuildError> {
        Ok(None)
    }
}

impl BuildStore for avm_cas::ChunkStore {
    fn read_source(&self, digest: &str) -> Result<Vec<u8>, BuildError> {
        let id = avm_cas::engine::unhex(digest).map_err(|e| BuildError::Source {
            digest: digest.to_string(),
            message: e.to_string(),
        })?;
        let manifest = self.get_manifest(&id).map_err(|e| BuildError::Source {
            digest: digest.to_string(),
            message: e.to_string(),
        })?;
        self.read_assembled(&manifest)
            .map_err(|e| BuildError::Source {
                digest: digest.to_string(),
                message: e.to_string(),
            })
    }

    fn put_output(
        &self,
        name: &str,
        version: &str,
        drv_hash: &str,
        archive: &[u8],
    ) -> Result<Option<String>, BuildError> {
        let drv = avm_cas::engine::unhex(drv_hash).map_err(|e| BuildError::Source {
            digest: drv_hash.to_string(),
            message: e.to_string(),
        })?;
        let manifest = self
            .put_buffer(name, version, archive, Some(drv))
            .map_err(|e| BuildError::Io(std::io::Error::other(e.to_string())))?;
        Ok(Some(avm_cas::engine::hex(&manifest.identity_digest())))
    }

    fn find_output(
        &self,
        name: &str,
        version: &str,
        drv_hash: &str,
    ) -> Result<Option<(String, Vec<u8>)>, BuildError> {
        let drv = avm_cas::engine::unhex(drv_hash).map_err(|e| BuildError::Source {
            digest: drv_hash.to_string(),
            message: e.to_string(),
        })?;
        let ids = self
            .list_manifests()
            .map_err(|e| BuildError::Io(std::io::Error::other(e.to_string())))?;
        for id in ids {
            let manifest = self
                .get_manifest(&id)
                .map_err(|e| BuildError::Io(std::io::Error::other(e.to_string())))?;
            if manifest.name != name
                || manifest.version != version
                || manifest.drv_hash != Some(drv)
            {
                continue;
            }
            let archive = self
                .read_assembled(&manifest)
                .map_err(|e| BuildError::Io(std::io::Error::other(e.to_string())))?;
            return Ok(Some((avm_cas::engine::hex(&id), archive)));
        }
        Ok(None)
    }
}

impl BuildStore for BTreeMap<String, Vec<u8>> {
    fn read_source(&self, digest: &str) -> Result<Vec<u8>, BuildError> {
        self.get(digest).cloned().ok_or_else(|| BuildError::Source {
            digest: digest.to_string(),
            message: "not in the store".into(),
        })
    }
}

/// One derivation's build input, plus the stage script the executor runs.
#[derive(Debug, Clone)]
pub struct BuildSpec {
    pub name: String,
    pub version: String,
    pub builder_symbol: String,
    pub sources: Vec<String>,
    /// Dependency output digests. They are part of the derivation's input
    /// hash, but they are not unpacked into the source tree: dependencies
    /// reach a stage through their output directories and the merged sysroot.
    pub dependency_outputs: Vec<String>,
    /// Termux extraction semantics: strip the first source archive's top-level
    /// directory so its contents land at the source root, keeping later
    /// archives in subdirectories.
    pub strip_first_source: bool,
    pub env_vars: Vec<(String, String)>,
    /// Run with `sh -c` in the unpacked source tree; `$out` names the output.
    pub script: String,
    /// Digest of the support files the script can reach (a helper it calls, a
    /// header or patch it copies) when the caller has them. The script text
    /// alone is not its whole input: a stage that runs `complex-census` or
    /// copies `tcc-va.h` depends on those files, and a stricter helper must
    /// not leave a cached output recorded by an older one.
    pub support_digest: Option<String>,
}

impl BuildSpec {
    pub fn new(name: &str, version: &str, script: String) -> Self {
        BuildSpec {
            name: name.to_string(),
            version: version.to_string(),
            builder_symbol: STDENV_BUILD.to_string(),
            sources: Vec::new(),
            dependency_outputs: Vec::new(),
            strip_first_source: false,
            env_vars: Vec::new(),
            script,
            support_digest: None,
        }
    }

    /// The derivation's input hash: BLAKE3 over the builder symbol, name,
    /// version, source addresses (a dependency's stored output is one of
    /// them), environment, stage script, and [`Self::support_digest`] when the
    /// caller set one. It decides the build's output, so it is recorded as the
    /// output manifest's `drv_hash` and a later caller can look the output up
    /// with [`BuildStore::find_output`] instead of running the script again.
    /// The build directory is *not* an input: a hermetic build names every
    /// path under the work tree at [`HERMETIC_WORK_ROOT`] (and the caller
    /// normalizes dependency prefixes there before hashing), so the same
    /// inputs at any `--work` root are the same derivation and hydrate the
    /// same output. Host tools outside the spec (the compiler on `PATH`) are
    /// not part of it, which is the same boundary the store's address has.
    pub fn derivation_hash(&self) -> String {
        fn field(hasher: &mut blake3::Hasher, bytes: &[u8]) {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        let mut hasher = blake3::Hasher::new();
        field(&mut hasher, self.builder_symbol.as_bytes());
        field(&mut hasher, self.name.as_bytes());
        field(&mut hasher, self.version.as_bytes());
        let total_sources = self.dependency_outputs.len() + self.sources.len();
        hasher.update(&(total_sources as u64).to_le_bytes());
        for source in self.dependency_outputs.iter().chain(self.sources.iter()) {
            field(&mut hasher, source.as_bytes());
        }
        hasher.update(&(self.env_vars.len() as u64).to_le_bytes());
        for (key, value) in &self.env_vars {
            field(&mut hasher, key.as_bytes());
            field(&mut hasher, value.as_bytes());
        }
        field(&mut hasher, self.script.as_bytes());
        match &self.support_digest {
            Some(digest) => {
                field(&mut hasher, b"support");
                field(&mut hasher, digest.as_bytes());
            }
            None => field(&mut hasher, b"no-support"),
        }
        hasher.finalize().to_hex().to_string()
    }

    /// Read the fields a derivation JSON carries (`name`, `version`,
    /// `builder_symbol`, `sources`, `env_vars`); the stage script comes from
    /// the caller because the plan's derivation record does not carry one.
    pub fn from_json(value: &serde_json::Value, script: String) -> Result<Self, BuildError> {
        let string = |key: &str| -> Result<String, BuildError> {
            value
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| BuildError::Spec(format!("missing string `{key}`")))
        };
        let string_array = |key: &str| -> Result<Vec<String>, BuildError> {
            match value.get(key) {
                None => Ok(Vec::new()),
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| BuildError::Spec(format!("`{key}` must be strings")))
                    })
                    .collect(),
                Some(_) => Err(BuildError::Spec(format!("`{key}` must be an array"))),
            }
        };
        let sources = string_array("sources")?;
        let dependency_outputs = string_array("dependency_outputs")?;
        let env_vars = match value.get("env_vars") {
            None => Vec::new(),
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .map(|v| match v {
                    serde_json::Value::Array(pair) if pair.len() == 2 => {
                        match (pair[0].as_str(), pair[1].as_str()) {
                            (Some(k), Some(v)) => Ok((k.to_string(), v.to_string())),
                            _ => Err(BuildError::Spec(
                                "`env_vars` entries must be [string, string]".into(),
                            )),
                        }
                    }
                    _ => Err(BuildError::Spec(
                        "`env_vars` must be an array of [key, value] pairs".into(),
                    )),
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(BuildError::Spec("`env_vars` must be an array".into())),
        };
        Ok(BuildSpec {
            name: string("name")?,
            version: string("version")?,
            builder_symbol: string("builder_symbol")?,
            sources,
            dependency_outputs,
            strip_first_source: false,
            env_vars,
            script,
            support_digest: None,
        })
    }
}

/// The measured result of a build. A failed script still has a status,
/// captured output and (possibly empty) output tree: the caller decides
/// whether to address it, rather than the executor hiding the failure.
#[derive(Debug)]
pub struct BuildOutcome {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
    /// Regular files in the output tree.
    pub files: usize,
    /// Total bytes of those files.
    pub bytes: u64,
    /// The canonical archive of `$out` (the address's preimage).
    pub archive: Vec<u8>,
    /// BLAKE3 of [`Self::archive`], hex — the output tree's content address.
    pub tree_digest: String,
    /// The store manifest holding the archive, when the store accepted it.
    pub stored_digest: Option<String>,
    /// The output directory; kept alive as long as the outcome.
    pub out_dir: PathBuf,
    /// The temporary work tree, when the builder made one. A caller-chosen
    /// work directory (`Builder::with_work_dir`) belongs to the caller and is
    /// left in place.
    _work: Option<tempfile::TempDir>,
}

impl BuildOutcome {
    pub fn succeeded(&self) -> bool {
        self.status.success()
    }
}

/// The fixed path a hermetic build's work tree is bound at.
///
/// A stage's output records its own prefix (`tcc` embeds `$out/lib`, `musl-gcc`
/// writes `$out/include` into `musl-gcc.specs`, `hello` names `$out/share`),
/// so a build directory taken from the caller would make the tree address
/// depend on where `--work` happened to be. Inside a hermetic root the whole
/// work tree is therefore mounted here and every path the child sees under it
/// is expressed relative to this root; the host directory is an implementation
/// detail, so two `--work` roots produce the same output bytes.
pub const HERMETIC_WORK_ROOT: &str = "/avm/work";

/// The path a hermetic child sees for `path`: a path under `work_root` is
/// expressed at [`HERMETIC_WORK_ROOT`], and anything else keeps its absolute
/// path. A caller that must put a work-tree path into a child's environment
/// (a dependency's `AVM_<NAME>_OUT`) uses this so it agrees with the builder,
/// and so the value — which is part of the derivation's hashed environment —
/// does not depend on the caller's `--work`.
pub fn hermetic_path(work_root: &Path, path: &Path) -> PathBuf {
    match path.strip_prefix(work_root) {
        Ok(rest) => Path::new(HERMETIC_WORK_ROOT).join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// The host toolchain a hermetic build may see: the sysroot to bind at its own
/// path, the directories that go on the child's `PATH`, and explicit
/// source→target binds. Their runtime closure is expected in `/nix/store`,
/// which every hermetic root carries read-only; a tool whose interpreter or
/// libraries live elsewhere needs that directory named in `path` (or bound by
/// the caller) too.
///
/// `binds` carries the one bind a build cannot derive from a directory: the
/// shell at `/bin/sh`. A stage script itself is `sh -c`, but `configure`,
/// `musl-gcc` and anything make invokes through `SHELL=/bin/sh` spawn through
/// their own shebang, so the root needs that exact path. A bootstrap chain
/// binds the host shell for the stages before a userland exists and the
/// userland's own shell afterwards.
#[derive(Debug, Clone, Default)]
pub struct HostToolchain {
    pub sysroot: Option<PathBuf>,
    pub path: Vec<PathBuf>,
    pub binds: Vec<(PathBuf, PathBuf)>,
}

impl HostToolchain {
    /// The `PATH` value for the child: the tool directories, in order.
    pub fn path_value(&self) -> String {
        self.path
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":")
    }

    /// The binds that make the toolchain visible: the sysroot and every tool
    /// directory, each at its own path.
    fn binds(&self) -> Vec<(PathBuf, PathBuf)> {
        let mut binds = Vec::new();
        if let Some(sysroot) = &self.sysroot {
            binds.push((sysroot.clone(), sysroot.clone()));
        }
        for dir in &self.path {
            binds.push((dir.clone(), dir.clone()));
        }
        binds.extend(self.binds.iter().cloned());
        binds
    }
}

/// The programs a stage runs with, instead of the executor's host `sh`/`tar`.
///
/// A bootstrap chain uses this after its own userland exists: stage 3 builds
/// busybox, and stage 4's unpack and script then run with the `sh` and `tar`
/// symlinks in that output tree. A relative path is resolved inside the
/// unpacked source tree, so the program must come from a source or dependency
/// that was unpacked before it is used; when the path does not exist there the
/// host's bare name is the fallback, which keeps the first unpack (the one
/// that carries the program) runnable.
#[derive(Debug, Clone, Default)]
pub struct BuildRuntime {
    pub sh: Option<PathBuf>,
    pub tar: Option<PathBuf>,
}

impl BuildRuntime {
    /// The program for `name`: an absolute path as given, a relative path
    /// joined to the unpacked tree when it is there, and otherwise the host's
    /// bare name.
    fn program(&self, tree: &Path, named: Option<&PathBuf>, fallback: &str) -> OsString {
        match named {
            Some(path) if path.is_absolute() => path.clone().into_os_string(),
            Some(path) => {
                let candidate = tree.join(path);
                if candidate.exists() {
                    candidate.into_os_string()
                } else {
                    OsString::from(fallback)
                }
            }
            None => OsString::from(fallback),
        }
    }

    fn sh(&self, tree: &Path) -> OsString {
        self.program(tree, self.sh.as_ref(), "sh")
    }

    /// The `PATH` a `.tar.*` unpack's child needs: the directories of the
    /// compressor candidates and of `tar` itself, then the defaults.
    ///
    /// Only store directories can be reached inside a hermetic root, and the
    /// child's `PATH` is otherwise the scrubbed default, so leaving this to
    /// the default is what makes an unpack fail with "lbzip2: Cannot exec" (or
    /// "gzip: Cannot exec" for a `.tar.gz`) on a host whose compressor is not
    /// in `/usr/bin`.
    fn unpack_env(tar: &OsStr) -> Option<(String, String)> {
        let mut dirs: Vec<PathBuf> = [
            OsStr::new("lbzip2"),
            OsStr::new("bzip2"),
            OsStr::new("gzip"),
            tar,
        ]
        .into_iter()
        .filter_map(Self::program_dir)
        .collect();
        dirs.sort();
        dirs.dedup();
        if dirs.is_empty() {
            return None;
        }
        let mut path = dirs
            .iter()
            .map(|dir| dir.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        // The runner's own default PATH comes last: it is where `unshare`
        // lives, and the unpack is spawned through it.
        path.push_str(":/usr/bin:/bin:/run/current-system/sw/bin");
        Some(("PATH".to_string(), path))
    }

    /// The directory `program` resolves to on the host `PATH`.
    ///
    /// A child's `PATH` is scrubbed, so a program that spawns a companion by
    /// name — `tar` does for a `.tar.bz2`, where it looks for `lbzip2` and then
    /// `bzip2` — cannot find one in a directory it was never told about. The
    /// devshell keeps those companions beside the program itself.
    fn program_dir(program: &OsStr) -> Option<PathBuf> {
        let path = Path::new(program);
        if path.is_absolute() {
            return path.parent().map(Path::to_path_buf);
        }
        let dirs = std::env::var_os("PATH")?;
        std::env::split_paths(&dirs)
            .map(|dir| dir.join(path))
            .find(|candidate| candidate.is_file())
            .and_then(|found| found.parent().map(Path::to_path_buf))
    }

    fn tar(&self, tree: &Path) -> OsString {
        self.program(tree, self.tar.as_ref(), "tar")
    }
}

/// A stage script whose shebang names `bash` runs under that interpreter.
/// Termux's framework scripts use bash arrays and `[[ ]]`, so the host's
/// POSIX `/bin/sh` cannot run them; a `#!/bin/sh` script keeps the runtime
/// shell the bootstrap chain supplied.
fn stage_shell(script: &str, fallback: OsString) -> (OsString, Vec<OsString>) {
    let Some(rest) = script.strip_prefix("#!") else {
        return (fallback, Vec::new());
    };
    let line = rest.lines().next().unwrap_or("").trim();
    let mut words = line.split_whitespace();
    let Some(program) = words.next() else {
        return (fallback, Vec::new());
    };
    let args: Vec<OsString> = words.map(OsString::from).collect();
    let interpreter = args
        .last()
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.to_string());
    if interpreter.rsplit('/').next() == Some("bash") {
        return (OsString::from(program), args);
    }
    (fallback, Vec::new())
}

/// The executor. It borrows a [`Runner`] (so a build is gated by the same
/// Cedar policy as every other spawn) and a [`BuildStore`].
pub struct Builder<'a> {
    runner: &'a Runner,
    store: &'a dyn BuildStore,
    work_root: PathBuf,
    toolchain: Option<HostToolchain>,
    runtime: BuildRuntime,
    /// The profile every produced ELF is audited against before the output is
    /// stored (Task 2.2's fail-closed check). `None` keeps the executor
    /// profile-agnostic, which a bootstrap stage that predates a userland
    /// needs.
    audit: Option<crate::elf_audit::Target>,
    /// Paths to replace with store placeholders in the output's text files.
    /// The stage's own `$out` becomes `@SELF@`; a dependency's output
    /// becomes `@STORE_ROOT@/<slot>` — the path install projects it to.
    placeholder_rewrites: Vec<(PathBuf, String)>,
    /// A caller-chosen work directory instead of a fresh tempdir, so a stage's
    /// output path is the same on every run. That matters for a tool that
    /// bakes its own prefix into generated files (musl-gcc writes its output
    /// directory into `musl-gcc.specs`): a cached output has to be
    /// materialized at the path it was built at, or the files that name the
    /// old path no longer resolve.
    fixed_work: Option<PathBuf>,
}

impl<'a> Builder<'a> {
    pub fn new(runner: &'a Runner, store: &'a dyn BuildStore, work_root: PathBuf) -> Self {
        Builder {
            runner,
            store,
            work_root,
            toolchain: None,
            runtime: BuildRuntime::default(),
            audit: None,
            placeholder_rewrites: Vec::new(),
            fixed_work: None,
        }
    }

    /// Build in `dir` instead of a fresh tempdir. The directory is cleared
    /// before the build and kept afterwards, which makes `out_dir` stable.
    pub fn with_work_dir(mut self, dir: PathBuf) -> Self {
        self.fixed_work = Some(dir);
        self
    }

    /// Audit every produced ELF against `target` before the output archive is
    /// stored. A refused image makes [`Self::build`] fail, so a package that
    /// would not start on the target is never addressable (Task 2.2).
    pub fn with_elf_audit(mut self, target: crate::elf_audit::Target) -> Self {
        self.audit = Some(target);
        self
    }

    /// Bind `toolchain` into a hermetic root, and put its directories on the
    /// child's `PATH`. Without a hermetic runner this changes nothing: the
    /// build keeps the namespace tier, where the host tree is visible.
    pub fn with_host_toolchain(mut self, toolchain: HostToolchain) -> Self {
        self.toolchain = Some(toolchain);
        self
    }

    /// Run the stage's unpacks and script with `runtime` instead of the
    /// executor's own `sh`/`tar`. The caller binds their directory; inside a
    /// hermetic root an unbound absolute path is not reachable.
    pub fn with_runtime(mut self, runtime: BuildRuntime) -> Self {
        self.runtime = runtime;
        self
    }

    /// Rewrite build-time paths in the output's text files to store
    /// placeholders before the tree is archived and stored.
    pub fn with_placeholder_rewrites(mut self, rewrites: Vec<(PathBuf, String)>) -> Self {
        self.placeholder_rewrites = rewrites;
        self
    }

    pub fn build(&self, spec: &BuildSpec) -> Result<BuildOutcome, BuildError> {
        if spec.builder_symbol != STDENV_BUILD {
            return Err(BuildError::UnsupportedBuilder(spec.builder_symbol.clone()));
        }
        std::fs::create_dir_all(&self.work_root)?;
        let (work_path, keep) = match &self.fixed_work {
            Some(dir) => {
                // A rebuild starts from an empty tree: a stage script that
                // reuses the directory must not see a previous run's output.
                if dir.exists() {
                    std::fs::remove_dir_all(dir)?;
                }
                std::fs::create_dir_all(dir)?;
                (dir.clone(), None)
            }
            None => {
                let work = tempfile::Builder::new()
                    .prefix("avm-build-")
                    .tempdir_in(&self.work_root)?;
                (work.path().to_path_buf(), Some(work))
            }
        };
        let work = work_path.as_path();
        let src = work.join("src");
        let inputs = work.join("inputs");
        std::fs::create_dir_all(&src)?;
        std::fs::create_dir_all(&inputs)?;

        for (index, digest) in spec.sources.iter().enumerate() {
            let bytes = self.store.read_source(digest)?;
            let strip = spec.strip_first_source && index == 0;
            self.unpack(work, &inputs, &src, index, digest, &bytes, strip)?;
        }

        let out_dir = work.join("out");
        std::fs::create_dir_all(&out_dir)?;
        let mut env = spec.env_vars.clone();
        env.push(("out".to_string(), out_dir.display().to_string()));
        env.push(("name".to_string(), spec.name.clone()));
        env.push(("version".to_string(), spec.version.clone()));
        let binds = self.hermetic_binds(work);
        if let Some(toolchain) = &self.toolchain {
            if self.runner.hermetic_active() {
                // Applied by the pivot prelude after it has finished using the
                // host PATH; setting PATH here would leave the prelude itself
                // unable to find `mount`/`umount`/`mkdir`.
                env.push(("AVM_HERMETIC_PATH".to_string(), toolchain.path_value()));
            } else {
                env.push(("PATH".to_string(), toolchain.path_value()));
            }
        }
        if self.relocates() {
            // The child sees the work tree at [`HERMETIC_WORK_ROOT`]: a value
            // that names a path in it (the `$out` prefix, a dependency's
            // `AVM_<NAME>_OUT`, a colon-separated PATH) is rewritten so the
            // generated files name the fixed root, not the caller's `--work`.
            for (_, value) in env.iter_mut() {
                *value = self.guest_env_value(value);
            }
            // The prelude starts in the host path it bound; move the shell to
            // the relocated tree so `$PWD`, `pwd` and relative includes use it.
            let guest_src = self.guest(&src).display().to_string();
            env.push(("AVM_HERMETIC_CHDIR".to_string(), guest_src.clone()));
            // The runner defaults these to the host cwd; a generated file that
            // records them must record the same path at every `--work` root.
            env.push(("HOME".to_string(), guest_src.clone()));
            env.push(("TMPDIR".to_string(), guest_src));
        }
        let (program, mut arguments) = stage_shell(&spec.script, self.runtime.sh(&src));
        arguments.push(OsString::from("-c"));
        arguments.push(OsString::from(spec.script.clone()));
        let output = self.runner.run_in_with(
            "Execute",
            program,
            &arguments,
            &src,
            &env,
            &binds,
        )?;

        if output.status.success() {
            if !self.placeholder_rewrites.is_empty() {
                let mut rewrites = Vec::new();
                for (path, placeholder) in &self.placeholder_rewrites {
                    rewrites.push((path.clone(), placeholder.clone()));
                    if self.relocates() {
                        let guest = self.guest(path);
                        if guest != *path {
                            rewrites.push((guest, placeholder.clone()));
                        }
                    }
                }
                rewrite_text_paths(&out_dir, &rewrites)?;
            }
            if let Some(target) = self.audit {
                self.audit_output(&out_dir, target)?;
            }
        }

        let (archive, files, bytes) = canonical_archive(&out_dir)?;
        let tree_digest = archive_digest(&archive);
        // A failed script leaves a partial tree: it is reported and hashed so
        // the caller can see it, but it is not stored as the derivation's
        // output. Only a successful stage is addressable.
        let stored_digest = if output.status.success() {
            let drv_hash = spec.derivation_hash();
            self.store
                .put_output(&spec.name, &spec.version, &drv_hash, &archive)?
        } else {
            None
        };
        Ok(BuildOutcome {
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            files,
            bytes,
            archive,
            tree_digest,
            stored_digest,
            out_dir,
            _work: keep,
        })
    }

    /// Judge every ELF in the output tree by `target`. A single refusal fails
    /// the stage before [`BuildStore::put_output`], so a tree the profile
    /// would not start is reported but never addressable.
    fn audit_output(
        &self,
        dir: &Path,
        target: crate::elf_audit::Target,
    ) -> Result<(), BuildError> {
        let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
        collect(dir, dir, &mut entries)?;
        for (relative, entry) in &entries {
            let Entry::File { path: on_disk, .. } = entry else {
                continue;
            };
            let mut magic = [0u8; 4];
            let mut file = std::fs::File::open(on_disk)?;
            if std::io::Read::read_exact(&mut file, &mut magic).is_err()
                || magic != *b"\x7fELF"
            {
                continue;
            }
            drop(file);
            let bytes = std::fs::read(on_disk)?;
            crate::elf_audit::check_auto(&bytes, target).map_err(|error| {
                BuildError::Audit {
                    path: relative.clone(),
                    message: error.to_string(),
                }
            })?;
        }
        Ok(())
    }

    /// Extract a stored output archive at `dest` with the same runtime `tar`
    /// a build uses, returning the archive bytes. A caller that found the
    /// derivation's output with [`BuildStore::find_output`] hydrates it this
    /// way instead of running the stage script. `bind_root` is the directory
    /// the hermetic root must carry so `dest` and the temporary archive file
    /// are reachable; the caller passes the work directory containing it.
    pub fn materialize(
        &self,
        digest: &str,
        dest: &Path,
        bind_root: &Path,
    ) -> Result<Vec<u8>, BuildError> {
        let bytes = self.store.read_source(digest)?;
        std::fs::create_dir_all(dest)?;
        let archive_path = bind_root.join(format!(".materialize-{digest}.tar"));
        std::fs::write(&archive_path, &bytes)?;
        let binds = self.hermetic_binds(bind_root);
        // `tar` runs inside the pivot root, where the work tree is bound at
        // the fixed root; the archive and its destination are arguments, so
        // they are relocated here rather than relying on the host paths.
        let archive_arg = self.guest(&archive_path);
        let dest_arg = self.guest(dest);
        let output = self.runner.run_in_with(
            "Execute",
            self.runtime.tar(bind_root),
            &[
                OsString::from("-x"),
                OsString::from("-o"),
                OsString::from("-f"),
                archive_arg.into_os_string(),
                OsString::from("-C"),
                dest_arg.into_os_string(),
            ],
            bind_root,
            &[],
            &binds,
        )?;
        let _ = std::fs::remove_file(&archive_path);
        if !output.status.success() {
            return Err(BuildError::Unpack {
                source: digest.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(bytes)
    }

    /// The binds a hermetic root needs for a build: the work tree at its own
    /// path (read-write, so both the sources and `$out` are reachable) and at
    /// [`HERMETIC_WORK_ROOT`], plus the declared toolchain. Empty on the
    /// non-pivot path.
    fn hermetic_binds(&self, work: &Path) -> Vec<(PathBuf, PathBuf)> {
        if !self.runner.hermetic_active() {
            return Vec::new();
        }
        let mut binds = vec![(work.to_path_buf(), work.to_path_buf())];
        if let Some(toolchain) = &self.toolchain {
            binds.extend(toolchain.binds());
        }
        if self.relocates() {
            // The whole chain work tree is mounted once at the guest root, so
            // a dependency's output resolves at the prefix it was built with.
            binds.push((self.work_root.clone(), PathBuf::from(HERMETIC_WORK_ROOT)));
            // A toolchain path under the work tree (a dependency's `out`) is
            // reached through the guest root; everything else keeps its own
            // absolute path.
            binds = binds
                .into_iter()
                .map(|(source, target)| (source, self.guest(&target)))
                .collect();
        }
        binds
    }

    /// Whether child-visible paths under the work tree are being relocated.
    /// Only a hermetic run has a bind to relocate them through.
    fn relocates(&self) -> bool {
        self.runner.hermetic_active()
    }

    /// The path the child sees for `path`: a path under the chain work tree is
    /// expressed at [`HERMETIC_WORK_ROOT`], and anything else (the sysroot,
    /// the scripts directory, `/nix/store`) keeps its absolute path.
    fn guest(&self, path: &Path) -> PathBuf {
        if !self.relocates() {
            return path.to_path_buf();
        }
        hermetic_path(&self.work_root, path)
    }

    /// An environment value with every path under the work tree relocated.
    /// A single path and a colon-separated list (`PATH`) are both handled;
    /// values that are not paths, or name a path outside the tree, are kept.
    fn guest_env_value(&self, value: &str) -> String {
        if !self.relocates() {
            return value.to_string();
        }
        value
            .split(':')
            .map(|part| {
                let path = Path::new(part);
                if path.starts_with(&self.work_root) {
                    self.guest(path).display().to_string()
                } else {
                    part.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(":")
    }

    fn unpack(
        &self,
        work: &Path,
        inputs: &Path,
        src: &Path,
        index: usize,
        digest: &str,
        bytes: &[u8],
        strip_root: bool,
    ) -> Result<(), BuildError> {
        if !is_archive(bytes) {
            // A plain source keeps its bytes under a stable, digest-derived
            // name: a derivation record carries addresses, not file names.
            std::fs::write(src.join(format!("source-{index}")), bytes)?;
            return Ok(());
        }
        let extension = archive_extension(bytes);
        let path = inputs.join(format!("{index}.{extension}"));
        std::fs::write(&path, bytes)?;
        let binds = self.hermetic_binds(work);
        // The archive and destination are arguments, so a relocating build
        // passes the guest paths the child can reach, not the host ones.
        let archive_arg = self.guest(&path);
        let src_arg = self.guest(src);
        let tar = self.runtime.tar(src);
        // `tar` decompresses a `.tar.bz2` with a companion program it looks up
        // on the child's `PATH`, which is the scrubbed default — and a
        // devshell keeps `tar`, `lbzip2` and `bzip2` in three different store
        // directories, none of them `/usr/bin`. `/nix/store` is bound into
        // every hermetic root, so naming those directories is what makes the
        // lookup land somewhere the child can reach. Without it a host that
        // has `tar` but no compressor on the scrubbed path fails the unpack
        // with "lbzip2: Cannot exec", which reads as a broken source rather
        // than a missing tool.
        // A scrubbed child gets `PATH` after the pivot through
        // `AVM_HERMETIC_PATH`; overriding `PATH` instead would also replace the
        // prelude's own, which is what finds `mount`/`mkdir` before the pivot.
        let env: Vec<(String, String)> = match BuildRuntime::unpack_env(&tar) {
            Some((_, path)) if self.runner.hermetic_active() => {
                vec![("AVM_HERMETIC_PATH".to_string(), path)]
            }
            Some((key, path)) => vec![(key, path)],
            None => Vec::new(),
        };
        let mut args = vec![
            // `-o` (no-same-owner): the child is userns root, whose id
            // map does not contain the tarball's uid/gid, so restoring
            // ownership fails with EINVAL. Busybox tar spells the same
            // option `-o`, which matters for the stage that unpacks with
            // its own userland.
            OsString::from("-x"),
            OsString::from("-o"),
        ];
        if strip_root {
            args.push(OsString::from("--strip-components=1"));
        }
        args.push(OsString::from("-f"));
        args.push(archive_arg.into_os_string());
        args.push(OsString::from("-C"));
        args.push(src_arg.into_os_string());
        let output = self.runner.run_in_with("Execute", tar, &args, work, &env, &binds)?;
        if !output.status.success() {
            return Err(BuildError::Unpack {
                source: digest.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(())
    }
}

/// The tree address of a canonical archive: BLAKE3 of the archive bytes, the
/// digest [`Builder::build`] reports for an output tree. A caller that
/// materialized a stored output reports the same address without walking the
/// tree it just extracted.
pub fn archive_digest(archive: &[u8]) -> String {
    blake3::hash(archive).to_hex().to_string()
}

fn starts_with(bytes: &[u8], magic: &[u8]) -> bool {
    bytes.len() >= magic.len() && &bytes[..magic.len()] == magic
}

/// A tar archive, plain or compressed. The bootstrap sources are all
/// `tar.{gz,bz2,xz}`, and `tar -xf` decompresses them itself, so the executor
/// does not carry its own decompressor.
fn is_archive(bytes: &[u8]) -> bool {
    starts_with(bytes, &[0x1f, 0x8b])
        || starts_with(bytes, b"BZh")
        || starts_with(bytes, &[0xfd, b'7', b'z', b'X', b'Z', 0x00])
        || (bytes.len() > 262 && &bytes[257..262] == b"ustar")
}

fn archive_extension(bytes: &[u8]) -> &'static str {
    if starts_with(bytes, &[0x1f, 0x8b]) {
        "tar.gz"
    } else if starts_with(bytes, b"BZh") {
        "tar.bz2"
    } else if starts_with(bytes, &[0xfd, b'7', b'z', b'X', b'Z', 0x00]) {
        "tar.xz"
    } else {
        "tar"
    }
}

/// A tree's canonical address preimage: ustar entries sorted by path, with
/// mtime, uid and gid zeroed and modes reduced to 0644/0755 (0777 for a
/// symlink). Returns `(archive, regular file count, total file bytes)`.
pub fn canonical_archive(root: &Path) -> Result<(Vec<u8>, usize, u64), BuildError> {
    let mut archive = Vec::new();
    let (files, bytes) = write_canonical_archive(root, &mut archive)?;
    Ok((archive, files, bytes))
}

/// The same archive, written to `out` as each file is read. A package tree is
/// tens of gigabytes at the top of the tier list, so the archive is a stream:
/// file content is copied through a 64 KiB buffer and never held whole, and
/// the per-file digest is computed on the bytes that were actually written.
/// Returns `(regular file count, total file bytes)`.
pub fn write_canonical_archive<W: Write>(
    root: &Path,
    out: &mut W,
) -> Result<(usize, u64), BuildError> {
    write_canonical_archive_with(root, &BTreeMap::new(), out)
}

/// The same writer with entries that are not files on disk (today: the package
/// metadata), so a generated entry sorts into the tree's own order and the
/// archive stays one byte string per tree.
fn write_canonical_archive_with<W: Write>(
    root: &Path,
    generated: &BTreeMap<String, Vec<u8>>,
    out: &mut W,
) -> Result<(usize, u64), BuildError> {
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    collect(root, root, &mut entries)?;
    for (name, data) in generated {
        entries.insert(
            name.clone(),
            Entry::Inline {
                data: data.clone(),
                executable: false,
            },
        );
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (path, entry) in &entries {
        match entry {
            Entry::Dir => {
                push_entry(out, &format!("{path}/"), 0o755, 0, b'5', "")?;
            }
            Entry::Symlink(target) => {
                let link = target.to_string_lossy();
                push_entry(out, path, 0o777, 0, b'2', &link)?;
            }
            Entry::File {
                path: on_disk,
                len,
                executable,
            } => {
                let mode = if *executable { 0o755 } else { 0o644 };
                push_entry(out, path, mode, *len, b'0', "")?;
                let copied = copy_padded(out, on_disk, *len)?;
                files += 1;
                bytes += copied;
            }
            Entry::Inline { data, executable } => {
                let mode = if *executable { 0o755 } else { 0o644 };
                push_entry(out, path, mode, data.len() as u64, b'0', "")?;
                out.write_all(data)?;
                let pad = (512 - data.len() % 512) % 512;
                out.write_all(&vec![0u8; pad])?;
                files += 1;
                bytes += data.len() as u64;
            }
        }
    }
    out.write_all(&[0u8; 1024])?;
    Ok((files, bytes))
}

/// Copies one file into the archive and pads it to the next 512-byte block,
/// failing if the file changed size under the walk (an archive whose header
/// disagrees with its content is not a function of the tree).
/// The reserved entry every package archive carries its §3.1 metadata in. It
/// is written into the archive and excluded from `files` (it describes the
/// tree, so it cannot be part of the tree's own inventory), and extraction
/// skips it — `avm-pkg` saves it under `<prefix>/share/avm/<dir>/meta.json`.
pub const PKG_META_ENTRY: &str = ".avm-pkg-meta.json";

/// One regular file, as the metadata records it: the path the archive names,
/// the mode it will be projected at, and the digest of the stored bytes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PkgFile {
    pub path: String,
    pub mode: u32,
    pub size: u64,
    pub blake3: String,
}

/// §3.1's `.avm-pkg-meta.json`. The field order is the serialized order, so a
/// tree built twice has one metadata byte string.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PkgMeta {
    pub schema: u32,
    pub upstream_pkg: String,
    pub upstream_ver: String,
    /// `relocatable` (no `/data/data/` string in the tree) or `pinned` (the
    /// tree names the store root it was built for; gate G3).
    pub prefix_mode: String,
    /// The `<26-char-b32>-<name>` slot the package occupies (§3.2).
    pub store_dirname: String,
    /// Direct dependencies, by the same directory names, matching the `$ORIGIN`
    /// hops the package's `DT_RUNPATH` entries take.
    pub dep_dirs: Vec<String>,
    /// Allowlisted declarative post-install/remove actions (§3.3).
    pub hooks: Vec<String>,
    pub copyright_relpath: Option<String>,
    pub files: Vec<PkgFile>,
}

/// §3.2's `<26-char-b32>-<name>` slot name: base32 (lowercase, RFC 4648) of
/// the first 16 digest bytes, the same 26 characters `build-chain` uses for a
/// dependency's `$ORIGIN/../../<slot>/lib` hop. One function so the packager
/// and the build wrapper cannot name the same tree differently.
pub fn slot_dirname(tree_digest: &str, name: &str) -> Result<String, BuildError> {
    let digest = tree_digest.as_bytes();
    if digest.len() != 64 || !digest.iter().all(u8::is_ascii_hexdigit) {
        return Err(BuildError::Spec(format!(
            "`{tree_digest}` is not a 32-byte hex tree digest"
        )));
    }
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(BuildError::Spec(format!(
            "`{name}` is not a single package name"
        )));
    }
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::with_capacity(26);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for index in 0..16 {
        let byte = u8::from_str_radix(&tree_digest[index * 2..index * 2 + 2], 16)
            .map_err(|e| BuildError::Spec(format!("tree digest: {e}")))?;
        buffer = (buffer << 8) | byte as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
    }
    Ok(format!("{out}-{name}"))
}

/// The digest of a tree exactly as `build-chain` addresses an output: the
/// canonical archive's BLAKE3, before any package metadata is added.
pub fn tree_digest(root: &Path) -> Result<String, BuildError> {
    let (archive, _, _) = canonical_archive(root)?;
    Ok(archive_digest(&archive))
}

/// The canonical slot name for `root`, under `name` (the package's name).
pub fn store_dirname(root: &Path, name: &str) -> Result<String, BuildError> {
    slot_dirname(&tree_digest(root)?, name)
}

impl PkgMeta {
    /// Fills `store_dirname` from the tree when the caller left it empty, and
    /// leaves an explicit one alone: an archive staged before the slot scheme
    /// existed keeps the name it was published under. A package built by this
    /// crate starts with `store_dirname: String::new()` and gets the canonical
    /// `<26-char-b32>-<name>` slot, the one the build wrappers target.
    pub fn derive_store_slot(&mut self, root: &Path) -> Result<(), BuildError> {
        if self.store_dirname.is_empty() {
            self.store_dirname = store_dirname(root, &self.upstream_pkg)?;
        }
        Ok(())
    }

    /// A metadata record with the fields a tree can be measured for filled in:
    /// `files` sorted by path with each digest computed from the bytes on
    /// disk. `prefix_mode` is the tree's own answer (any `/data/data/` string
    /// makes it `pinned`), not a caller's claim. An empty `store_dirname` is
    /// filled with the canonical slot (see [`Self::derive_store_slot`]).
    pub fn measure(root: &Path, mut meta: PkgMeta) -> Result<PkgMeta, BuildError> {
        let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
        collect(root, root, &mut entries)?;
        let mut files = Vec::new();
        let mut pinned = false;
        for (path, entry) in &entries {
            if let Entry::File {
                path: on_disk,
                len,
                executable,
            } = entry
            {
                let (digest, names_a_root) = digest_file(on_disk)?;
                if names_a_root {
                    pinned = true;
                }
                files.push(PkgFile {
                    path: path.clone(),
                    mode: if *executable { 0o755 } else { 0o644 },
                    size: *len,
                    blake3: digest,
                });
            }
        }
        meta.prefix_mode = if pinned { "pinned" } else { "relocatable" }.to_string();
        meta.files = files;
        meta.derive_store_slot(root)?;
        Ok(meta)
    }
}

/// BLAKE3 of a file and whether its bytes name an app-private Android root.
/// Both come from one pass over a fixed buffer, because `pinned` is a fact
/// about the *content* (a compiled-in path in `.rodata`, a generated config),
/// not about where the file sits in the tree. The needle can straddle a buffer
/// edge, so the scan keeps the last few bytes of each block.
fn digest_file(path: &Path) -> Result<(String, bool), BuildError> {
    const NEEDLE: &[u8] = b"/data/data/";
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut pinned = false;
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let read = std::io::Read::read(&mut file, &mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        if !pinned {
            let mut window = std::mem::take(&mut carry);
            window.extend_from_slice(&buffer[..read]);
            pinned = window.windows(NEEDLE.len()).any(|w| w == NEEDLE);
            let keep = NEEDLE.len() - 1;
            carry = window[window.len().saturating_sub(keep)..].to_vec();
        }
    }
    Ok((hasher.finalize().to_hex().to_string(), pinned))
}

/// A canonical archive that also carries `meta` as its reserved entry, so the
/// package's inventory travels with the bytes it describes.
pub fn canonical_package(root: &Path, meta: &PkgMeta) -> Result<(Vec<u8>, usize, u64), BuildError> {
    let mut meta = meta.clone();
    meta.derive_store_slot(root)?;
    let json = serde_json::to_vec_pretty(&meta)
        .map_err(|e| BuildError::Spec(format!("package metadata: {e}")))?;
    let mut generated = BTreeMap::new();
    generated.insert(PKG_META_ENTRY.to_string(), json);
    let mut archive = Vec::new();
    let (files, bytes) = write_canonical_archive_with(root, &generated, &mut archive)?;
    Ok((archive, files, bytes))
}

/// Reads the reserved entry back out of an archive. Refuses an archive that
/// does not carry one rather than returning a default: a package without an
/// inventory is not a package this format describes.
pub fn read_package_meta(archive: &[u8]) -> Result<PkgMeta, BuildError> {
    let mut at = 0usize;
    while at + 512 <= archive.len() {
        let header = &archive[at..at + 512];
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let name = header_name(header);
        let size = header_size(header)
            .ok_or_else(|| BuildError::Spec(format!("archive entry `{name}` has no size field")))?;
        let start = at + 512;
        let end = start
            .checked_add(size as usize)
            .ok_or_else(|| BuildError::Spec(format!("archive entry `{name}` overflows")))?;
        let body = archive.get(start..end).ok_or_else(|| {
            BuildError::Spec(format!("archive entry `{name}` ends before it is complete"))
        })?;
        if name.trim_end_matches('/') == PKG_META_ENTRY {
            return serde_json::from_slice(body)
                .map_err(|e| BuildError::Spec(format!("{PKG_META_ENTRY}: {e}")));
        }
        at = end + (512 - size as usize % 512) % 512;
    }
    Err(BuildError::Spec(format!("archive has no {PKG_META_ENTRY}")))
}

/// The name field of a ustar header, plus its prefix when it has one.
fn header_name(header: &[u8]) -> String {
    let field = |range: std::ops::Range<usize>| {
        let raw = &header[range];
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        String::from_utf8_lossy(&raw[..end]).into_owned()
    };
    let name = field(0..100);
    let prefix = field(345..500);
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

fn header_size(header: &[u8]) -> Option<u64> {
    let raw = &header[124..136];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    let text = std::str::from_utf8(&raw[..end]).ok()?;
    u64::from_str_radix(text.trim(), 8).ok()
}

fn copy_padded<W: Write>(out: &mut W, path: &Path, len: u64) -> Result<u64, BuildError> {
    let mut file = std::fs::File::open(path)?;
    let copied = std::io::copy(&mut file, out)?;
    if copied != len {
        return Err(BuildError::Io(std::io::Error::other(format!(
            "{} changed size while it was archived ({} -> {copied})",
            path.display(),
            len
        ))));
    }
    let pad = (512 - copied % 512) % 512;
    out.write_all(&vec![0u8; pad as usize])?;
    Ok(copied)
}

/// What an extraction found: the package metadata when the archive carried
/// it, plus how much was written.
#[derive(Debug)]
pub struct Extracted {
    pub meta: Option<PkgMeta>,
    pub files: usize,
    pub bytes: u64,
}

/// Unpacks a canonical archive into `dest` as a stream, with no `tar` child
/// process: the whole point is a phone, where `tar` is another package that
/// has to be installed first. Entries are read one header at a time and file
/// bodies are copied through a fixed buffer, so the archive never has to fit
/// in memory. PAX headers are honoured (that is how an isolated store's long
/// paths arrive), the reserved [`PKG_META_ENTRY`] is returned instead of
/// written, and anything that would leave `dest` is refused.
///
/// Modes are tightened to the isolated store's own rule (§3.2): `0700` for
/// anything executable, `0600` otherwise, directories `0700`.
pub fn extract_canonical<R: Read>(archive: &mut R, dest: &Path) -> Result<Extracted, BuildError> {
    let mut out = Extracted {
        meta: None,
        files: 0,
        bytes: 0,
    };
    let mut pending: BTreeMap<String, String> = BTreeMap::new();
    loop {
        let mut header = [0u8; 512];
        match read_full(archive, &mut header)? {
            0 => break,
            512 => {}
            n => {
                return Err(BuildError::Spec(format!(
                    "archive ends {n} bytes into a header"
                )))
            }
        }
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let raw_name = header_name(&header);
        let size = header_size(&header).ok_or_else(|| {
            BuildError::Spec(format!("archive entry `{raw_name}` has no size field"))
        })?;
        let typeflag = header[156];
        let mode = header_mode(&header);

        // A PAX header describes the entry that follows it; the entry itself
        // then carries a short placeholder name.
        if typeflag == b'x' {
            let mut body = vec![0u8; size as usize];
            read_exact_or(archive, &mut body, "a PAX header")?;
            skip_padding(archive, size)?;
            for (key, value) in pax_entries(&body) {
                pending.insert(key, value);
            }
            continue;
        }

        let name = pending.remove("path").unwrap_or(raw_name);
        let link = pending
            .remove("linkpath")
            .unwrap_or_else(|| header_link(&header));
        pending.clear();
        let relative = safe_relative(&name)?;

        match typeflag {
            b'5' => {
                let dir = dest.join(&relative);
                std::fs::create_dir_all(&dir)?;
                set_mode(&dir, 0o700)?;
                skip_padding(archive, size)?;
            }
            b'2' => {
                let path = dest.join(&relative);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let _ = std::fs::remove_file(&path);
                #[cfg(unix)]
                std::os::unix::fs::symlink(&link, &path)?;
                #[cfg(not(unix))]
                return Err(BuildError::Spec(
                    "a symlink entry needs a unix host to extract".into(),
                ));
                skip_padding(archive, size)?;
            }
            b'0' | 0 | b'7' => {
                let path = dest.join(&relative);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut body = Vec::new();
                if relative == Path::new(PKG_META_ENTRY) {
                    body.resize(size as usize, 0);
                    read_exact_or(archive, &mut body, PKG_META_ENTRY)?;
                    out.meta = Some(
                        serde_json::from_slice(&body)
                            .map_err(|e| BuildError::Spec(format!("{PKG_META_ENTRY}: {e}")))?,
                    );
                } else {
                    let mut file = std::fs::File::create(&path)?;
                    let copied = std::io::copy(&mut archive.take(size), &mut file)?;
                    if copied != size {
                        return Err(BuildError::Spec(format!(
                            "archive entry `{name}` ends {} bytes early",
                            size - copied
                        )));
                    }
                    set_mode(&path, if mode & 0o111 != 0 { 0o700 } else { 0o600 })?;
                    out.files += 1;
                    out.bytes += copied;
                }
                skip_padding(archive, size)?;
            }
            other => {
                return Err(BuildError::Spec(format!(
                    "archive entry `{name}` has typeflag `{}`, which a package cannot contain",
                    other as char
                )))
            }
        }
    }
    Ok(out)
}

fn read_full<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize, BuildError> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

fn read_exact_or<R: Read>(reader: &mut R, buf: &mut [u8], what: &str) -> Result<(), BuildError> {
    if read_full(reader, buf)? != buf.len() {
        return Err(BuildError::Spec(format!(
            "{what} ends before it is complete"
        )));
    }
    Ok(())
}

/// Consumes a body's zero padding so the next header starts on a block.
fn skip_padding<R: Read>(reader: &mut R, size: u64) -> Result<(), BuildError> {
    let pad = (512 - size % 512) % 512;
    if pad > 0 {
        let mut sink = vec![0u8; pad as usize];
        read_exact_or(reader, &mut sink, "padding")?;
    }
    Ok(())
}

fn set_mode(path: &Path, mode: u32) -> Result<(), BuildError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// A name that stays inside the destination. An archive is remote input, so `..`
/// or an absolute path is a refusal, not something to normalise.
fn safe_relative(name: &str) -> Result<PathBuf, BuildError> {
    use std::path::Component;
    let path = Path::new(name.trim_end_matches('/'));
    if path.as_os_str().is_empty() {
        return Err(BuildError::Spec("archive entry has an empty name".into()));
    }
    if path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(BuildError::Spec(format!(
            "archive entry `{name}` is not a relative path"
        )));
    }
    Ok(path.to_path_buf())
}

fn header_mode(header: &[u8]) -> u32 {
    let raw = &header[100..108];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    std::str::from_utf8(&raw[..end])
        .ok()
        .and_then(|text| u32::from_str_radix(text.trim(), 8).ok())
        .unwrap_or(0o644)
}

fn header_link(header: &[u8]) -> String {
    let raw = &header[157..257];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).into_owned()
}

/// `key=value` pairs from a PAX body, whose records are `<len> <key>=<value>\n`.
fn pax_entries(body: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(body);
    let mut out = Vec::new();
    let mut rest = text.as_ref();
    while let Some((record, tail)) = split_pax_record(rest) {
        rest = tail;
        if let Some((key, value)) = record.split_once('=') {
            out.push((key.to_string(), value.to_string()));
        }
    }
    out
}

/// Splits one record off a PAX body: the leading decimal length counts the
/// whole record, terminator included.
fn split_pax_record(text: &str) -> Option<(&str, &str)> {
    let space = text.find(' ')?;
    let len: usize = text[..space].parse().ok()?;
    if len > text.len() || len <= space + 1 {
        return None;
    }
    let record = &text[space + 1..len];
    Some((record.trim_end_matches('\n'), &text[len..]))
}

/// Replace build-time path prefixes with placeholders in text files. ELF
/// images and files with NUL bytes are left alone: changing bytes inside a
/// binary can corrupt its layout, and a compiled image should never embed a
/// staging prefix in the first place.
fn rewrite_text_paths(
    dest: &Path,
    mappings: &[(PathBuf, String)],
) -> Result<(), BuildError> {
    let mut mapped: Vec<(Vec<u8>, Vec<u8>)> = mappings
        .iter()
        .filter(|(path, _)| !path.as_os_str().is_empty())
        .map(|(path, placeholder)| {
            (
                path.to_string_lossy().as_bytes().to_vec(),
                placeholder.as_bytes().to_vec(),
            )
        })
        .collect();
    // A dependency's path can share a prefix with the stage's own `out`.
    mapped.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    let mut stack = vec![dest.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if bytes.starts_with(b"\x7fELF") || bytes.contains(&0) {
                continue;
            }
            let mut out = bytes.clone();
            let mut changed = false;
            for (needle, replacement) in &mapped {
                let replaced = replace_path_bytes(&out, needle, replacement);
                if replaced != out {
                    out = replaced;
                    changed = true;
                }
            }
            if changed {
                std::fs::write(&path, out)?;
            }
        }
    }
    Ok(())
}

/// Replace `needle` where it stands as a whole path prefix: the next byte must
/// not continue a path component (`/` is fine, it separates components).
fn replace_path_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    let boundary = |byte: u8| {
        !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    };
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(needle) {
            // A build system writes a search path joined to its flag
            // (`-L/prefix/lib`, `-isystem/prefix/include`). The letter before
            // the path is an option prefix, not a path component, so allow
            // it when the option starts with `-`.
            let before_ok = at == 0 || boundary(haystack[at - 1]) || {
                let mut start = at;
                while start > 0 && haystack[start - 1].is_ascii_alphabetic() {
                    start -= 1;
                }
                start > 0 && haystack[start - 1] == b'-'
            };
            let end = at + needle.len();
            let after_ok = end >= haystack.len() || boundary(haystack[end]);
            if before_ok && after_ok {
                out.extend_from_slice(replacement);
                at = end;
                continue;
            }
        }
        out.push(haystack[at]);
        at += 1;
    }
    out
}

/// Rewrites `@STORE_ROOT@` and `@SELF@` in every extracted file that names
/// them (§3.2 rule 2). The stored bytes keep the placeholders — that is what
/// makes one artifact installable at two roots — so expansion happens here,
/// on the projected copy, and the file's recorded digest still describes what
/// was stored. Returns the paths that changed.
pub fn expand_placeholders(
    dest: &Path,
    store_root: &Path,
    self_dir: &Path,
) -> Result<Vec<String>, BuildError> {
    const STORE_ROOT: &[u8] = b"@STORE_ROOT@";
    const SELF: &[u8] = b"@SELF@";
    let root = store_root.to_string_lossy().into_owned();
    let self_text = self_dir.to_string_lossy().into_owned();
    let mut changed = Vec::new();
    let mut stack = vec![dest.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if !bytes.windows(SELF.len()).any(|w| w == SELF)
                && !bytes.windows(STORE_ROOT.len()).any(|w| w == STORE_ROOT)
            {
                continue;
            }
            let expanded = replace_bytes(
                &replace_bytes(&bytes, STORE_ROOT, root.as_bytes()),
                SELF,
                self_text.as_bytes(),
            );
            std::fs::write(&path, &expanded)?;
            changed.push(
                path.strip_prefix(dest)
                    .unwrap_or(&path)
                    .display()
                    .to_string(),
            );
        }
    }
    changed.sort();
    Ok(changed)
}

fn replace_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(needle) {
            out.extend_from_slice(replacement);
            at += needle.len();
        } else {
            out.push(haystack[at]);
            at += 1;
        }
    }
    out
}

enum Entry {
    Dir,
    Symlink(PathBuf),
    File {
        path: PathBuf,
        len: u64,
        executable: bool,
    },
    /// Content the archive carries but the tree does not (package metadata).
    Inline {
        data: Vec<u8>,
        executable: bool,
    },
}

fn collect(root: &Path, dir: &Path, out: &mut BTreeMap<String, Entry>) -> Result<(), BuildError> {
    let mut children = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    children.sort_by_key(|e| e.file_name());
    for child in children {
        let path = child.path();
        // The archive names a tree by UTF-8 paths. A lossy conversion could
        // map two different file names onto one archive entry, and with it two
        // different trees onto one address, so a non-UTF-8 name is an error.
        let relative = match path
            .strip_prefix(root)
            .expect("walked path is under its root")
            .to_str()
        {
            Some(relative) => relative,
            None => {
                return Err(BuildError::PathTooLong(format!(
                    "non-UTF-8 path under {}",
                    root.display()
                )))
            }
        };
        let relative = relative.to_string();
        let kind = child.file_type()?;
        if kind.is_dir() {
            out.insert(relative, Entry::Dir);
            collect(root, &path, out)?;
        } else if kind.is_symlink() {
            let target = std::fs::read_link(&path)?;
            if target.to_str().is_none() {
                return Err(BuildError::PathTooLong(format!(
                    "non-UTF-8 symlink target under {}",
                    root.display()
                )));
            }
            out.insert(relative, Entry::Symlink(target));
        } else if kind.is_file() {
            #[cfg(unix)]
            let executable = {
                use std::os::unix::fs::PermissionsExt;
                child.metadata()?.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let executable = false;
            let len = child.metadata()?.len();
            out.insert(
                relative,
                Entry::File {
                    path,
                    len,
                    executable,
                },
            );
        }
        // Sockets, fifos and device nodes have no place in a build output;
        // skipping them keeps the archive a function of regular content.
    }
    Ok(())
}

/// A header plus the PAX extended header it needs, if any.
///
/// ustar's own fields are small (100 bytes of name, 155 of prefix, 100 of link
/// target) and an isolated store's paths spend them on purpose (§3.2):
/// `/data/data/app.suzuri/files/s/<26-char-b32>-<name>/lib/libssl.so` does not
/// fit, and neither does an `$ORIGIN` runpath resolved into one. A PAX header
/// (`typeflag = b'x'`) carries the real value in a `path=`/`linkpath=` record
/// while the following header keeps a short placeholder, which is what every
/// extraction path in the plan reads. The records are emitted in sorted key
/// order with no mtime or pid, so the archive stays a function of the tree.
fn push_entry<W: Write>(
    out: &mut W,
    name: &str,
    mode: u32,
    size: u64,
    typeflag: u8,
    link: &str,
) -> Result<(), BuildError> {
    let name_fits = split_ustar_name(name).is_ok();
    let link_fits = link.len() <= 100;
    if name_fits && link_fits {
        return push_header(out, name, mode, size, typeflag, link);
    }
    let mut records: Vec<(&str, String)> = Vec::new();
    if !link_fits {
        records.push(("linkpath", link.to_string()));
    }
    if !name_fits {
        records.push(("path", name.to_string()));
    }
    push_pax(out, name, &records)?;
    let placeholder = pax_placeholder_name(name);
    push_header(
        out,
        &placeholder,
        mode,
        size,
        typeflag,
        if link_fits { link } else { "" },
    )
}

/// The short name the header after a PAX block carries. Extraction replaces it
/// with the `path=` record, so it only has to be deterministic and legal: the
/// entry's own basename, cut to fit.
fn pax_placeholder_name(name: &str) -> String {
    let trimmed = name.trim_end_matches('/');
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let mut short: String = base.chars().take(80).collect();
    if name.ends_with('/') {
        short.push('/');
    }
    if short.is_empty() {
        short.push_str("entry");
    }
    short
}

/// One PAX record: `<length> <key>=<value>\n`, where `length` counts itself.
/// The length is a decimal prefix whose own digit count is part of the number,
/// so it is iterated to its fixed point (`9 → 10` moves one record from one
/// digit to two).
fn pax_record(key: &str, value: &str) -> Vec<u8> {
    let body = format!(" {key}={value}\n");
    let mut len = body.len() + 1;
    loop {
        let total = len.to_string().len() + body.len();
        if total == len {
            break;
        }
        len = total;
    }
    format!("{len}{body}").into_bytes()
}

fn push_pax<W: Write>(
    out: &mut W,
    name: &str,
    records: &[(&str, String)],
) -> Result<(), BuildError> {
    let mut data = Vec::new();
    for (key, value) in records {
        data.extend_from_slice(&pax_record(key, value));
    }
    let header_name = format!("PaxHeaders.0/{}", pax_placeholder_name(name));
    push_header(out, &header_name, 0o644, data.len() as u64, b'x', "")?;
    out.write_all(&data)?;
    let pad = (512 - data.len() % 512) % 512;
    out.write_all(&vec![0u8; pad])?;
    Ok(())
}

fn push_header<W: Write>(
    out: &mut W,
    name: &str,
    mode: u32,
    size: u64,
    typeflag: u8,
    link: &str,
) -> Result<(), BuildError> {
    let (prefix, name) = split_ustar_name(name)?;
    if link.len() > 100 {
        return Err(BuildError::PathTooLong(format!("symlink target {link}")));
    }
    let mut header = [0u8; 512];
    put(&mut header[0..100], name.as_bytes());
    octal(&mut header[100..108], mode as u64);
    octal(&mut header[108..116], 0);
    octal(&mut header[116..124], 0);
    octal(&mut header[124..136], size);
    octal(&mut header[136..148], 0);
    header[148..156].fill(b' ');
    header[156] = typeflag;
    put(&mut header[157..257], link.as_bytes());
    put(&mut header[257..263], b"ustar\0");
    put(&mut header[263..265], b"00");
    put(&mut header[345..500], prefix.as_bytes());
    let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
    let checksum = format!("{sum:06o}\0 ");
    debug_assert_eq!(checksum.len(), 8);
    header[148..156].copy_from_slice(checksum.as_bytes());
    out.write_all(&header)?;
    Ok(())
}

fn split_ustar_name(name: &str) -> Result<(&str, &str), BuildError> {
    if name.len() <= 100 {
        return Ok(("", name));
    }
    let bytes = name.as_bytes();
    for i in (0..bytes.len().min(156)).rev() {
        if bytes[i] == b'/' && bytes.len() - i - 1 <= 100 {
            return Ok((&name[..i], &name[i + 1..]));
        }
    }
    Err(BuildError::PathTooLong(name.to_string()))
}

fn put(field: &mut [u8], bytes: &[u8]) {
    let n = field.len().min(bytes.len());
    field[..n].copy_from_slice(&bytes[..n]);
}

fn octal(field: &mut [u8], value: u64) {
    let text = format!("{:0width$o}\0", value, width = field.len() - 1);
    assert!(text.len() <= field.len(), "tar field overflow");
    field[..text.len()].copy_from_slice(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{Runner, Sandbox};

    fn runner() -> Runner {
        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        Runner::new(sandbox)
    }

    /// A source archive written by the canonical writer, so the test also
    /// exercises GNU `tar` reading our ustar output.
    fn tar_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        canonical_archive(dir.path()).unwrap().0
    }

    /// A `.tar.*` unpack makes `tar` spawn a compressor by name, and the
    /// child's `PATH` is otherwise the scrubbed default — which names no
    /// directory a devshell's `lbzip2`/`bzip2`/`gzip` live in. The unpacked
    /// `PATH` must name each of them, or a host whose compressor is outside
    /// `/usr/bin` fails the unpack with "lbzip2: Cannot exec" (respectively
    /// "gzip: Cannot exec").
    #[test]
    fn unpack_path_names_the_tar_and_compressor_directories() {
        let tar = OsStr::new("tar");
        let tar_dir = BuildRuntime::program_dir(tar).expect("tar resolves on the host PATH");
        let (key, path) = BuildRuntime::unpack_env(tar).expect("the host has tar");
        assert_eq!(key, "PATH");
        let entries: Vec<&Path> = path.split(':').map(Path::new).collect();
        assert!(
            entries.contains(&tar_dir.as_path()),
            "the unpack PATH {path:?} does not name tar's directory {tar_dir:?}"
        );
        for name in ["lbzip2", "bzip2", "gzip"] {
            if let Some(dir) = BuildRuntime::program_dir(OsStr::new(name)) {
                assert!(
                    entries.contains(&dir.as_path()),
                    "the unpack PATH {path:?} does not name {name}'s directory {dir:?}"
                );
            }
        }
        assert!(path.ends_with(":/usr/bin:/bin:/run/current-system/sw/bin"));
    }

    fn store_with(digest: &str, bytes: Vec<u8>) -> BTreeMap<String, Vec<u8>> {
        let mut store = BTreeMap::new();
        store.insert(digest.to_string(), bytes);
        store
    }

    fn build_spec(script: &str) -> BuildSpec {
        let mut spec = BuildSpec::new("demo", "1", script.to_string());
        spec.sources.push("src-1".to_string());
        spec.env_vars.push(("GREETING".into(), "hi".into()));
        spec
    }

    /// The `drv_hash` an output manifest carries is what makes a later run's
    /// [`BuildStore::find_output`] hit: the same inputs find it, and a changed
    /// script or a different version each miss. The build directory is not an
    /// input, so two work roots with the same environment share the key (the
    /// environment carries an `AVM_<NAME>_OUT` at [`HERMETIC_WORK_ROOT`] when
    /// the build is hermetic, which the caller normalizes).
    #[test]
    fn an_output_is_found_only_by_its_derivation_hash() {
        let dir = tempfile::tempdir().unwrap();
        let store = avm_cas::ChunkStore::open(dir.path().join("store")).unwrap();
        let spec = build_spec(": > \"$out/hello\"\n");
        let drv = spec.derivation_hash();
        let manifest = store
            .put_output("demo", "1", &drv, b"archive")
            .unwrap()
            .unwrap();

        let (found, bytes) = store.find_output("demo", "1", &drv).unwrap().unwrap();
        assert_eq!(found, manifest);
        assert_eq!(bytes, b"archive");

        let edited = build_spec(": > \"$out/other\"\n");
        assert!(store
            .find_output("demo", "1", &edited.derivation_hash())
            .unwrap()
            .is_none());
        assert!(store.find_output("demo", "2", &drv).unwrap().is_none());
    }

    #[test]
    fn sources_are_unpacked_and_the_output_is_content_addressed() {
        let store = store_with("src-1", tar_of(&[("hello.txt", b"from the source")]));
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let builder = Builder::new(&runner, &store, work.path().to_path_buf());
        let outcome = builder
            .build(&build_spec(
                "mkdir -p \"$out/sub\"\n\
                 cat hello.txt > \"$out/result\"\n\
                 printf '%s' \"$GREETING\" > \"$out/sub/marker\"\n",
            ))
            .expect("build");
        assert!(outcome.succeeded(), "stderr={}", outcome.stderr);
        assert_eq!(outcome.files, 2, "result and sub/marker");
        assert_eq!(outcome.bytes, "from the source".len() as u64 + 2);
        assert_eq!(outcome.tree_digest.len(), 64);
        assert!(outcome.tree_digest.chars().all(|c| c.is_ascii_hexdigit()));
        // The archive names both outputs, so a reader can serve them back.
        let text = String::from_utf8_lossy(&outcome.archive);
        assert!(text.contains("result"), "archive lacks `result`");
        assert!(text.contains("sub/marker"), "archive lacks `sub/marker`");
        assert!(std::fs::read_to_string(outcome.out_dir.join("result"))
            .unwrap()
            .contains("from the source"));
    }

    #[test]
    fn the_address_is_deterministic_and_content_sensitive() {
        let script = "printf 'same' > \"$out/value\"\n";
        let store = store_with("src-1", tar_of(&[("hello.txt", b"hi")]));
        let runner = runner();
        let run = |script: &str| {
            let work = tempfile::tempdir().unwrap();
            let builder = Builder::new(&runner, &store, work.path().to_path_buf());
            builder.build(&build_spec(script)).expect("build")
        };
        let first = run(script);
        let second = run(script);
        assert_eq!(
            first.tree_digest, second.tree_digest,
            "two builds of the same bytes must share an address"
        );
        let different = run("printf 'other' > \"$out/value\"\n");
        assert_ne!(
            first.tree_digest, different.tree_digest,
            "a different output must not keep the address"
        );
    }

    #[test]
    fn a_failing_script_reports_its_status_and_output() {
        let store = store_with("src-1", tar_of(&[("hello.txt", b"hi")]));
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let builder = Builder::new(&runner, &store, work.path().to_path_buf());
        let outcome = builder
            .build(&build_spec("echo nope >&2\nexit 3\n"))
            .expect("the executor reports a failed script, it does not hide it");
        assert!(!outcome.succeeded());
        assert_eq!(outcome.status.code(), Some(3));
        assert!(outcome.stderr.contains("nope"), "{}", outcome.stderr);
        assert_eq!(outcome.files, 0);
    }

    #[test]
    fn a_missing_source_is_an_error_naming_the_digest() {
        let store: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let builder = Builder::new(&runner, &store, work.path().to_path_buf());
        let err = builder
            .build(&build_spec("true\n"))
            .expect_err("absent source");
        let text = err.to_string();
        assert!(text.contains("src-1"), "{text}");
    }

    #[test]
    fn only_stdenv_build_is_implemented() {
        let store: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let builder = Builder::new(&runner, &store, work.path().to_path_buf());
        let mut spec = build_spec("true\n");
        spec.builder_symbol = "other.builder".into();
        assert!(matches!(
            builder.build(&spec).unwrap_err(),
            BuildError::UnsupportedBuilder(_)
        ));
    }

    /// A hermetic build sees its sysroot and tool directory bound at their own
    /// paths, while the host's `/usr` and `/etc` are absent from the root. On
    /// a host that grants no pivot tier this records the degradation instead
    /// of asserting it away.
    #[test]
    fn a_hermetic_build_binds_its_toolchain() {
        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        let runner = Runner::new(sandbox).hermetic(true);
        if !runner.hermetic_active() {
            eprintln!(
                "host grants no pivot tier ({:?}); hermetic build not demonstrated here",
                runner.isolation()
            );
            return;
        }
        let sysroot = tempfile::tempdir().unwrap();
        std::fs::write(sysroot.path().join("marker"), b"from-the-sysroot").unwrap();
        let tools = tempfile::tempdir().unwrap();
        let store = store_with("src-1", tar_of(&[("hello.txt", b"hi")]));
        let work = tempfile::tempdir().unwrap();
        let builder = Builder::new(&runner, &store, work.path().to_path_buf()).with_host_toolchain(
            HostToolchain {
                sysroot: Some(sysroot.path().to_path_buf()),
                path: vec![tools.path().to_path_buf()],
                binds: Vec::new(),
            },
        );
        let script = format!(
            "read -r found < {}/marker\n\
             printf '%s' \"$found\" > \"$out/marker\"\n\
             test ! -e /usr && test ! -e /etc && test -d /nix/store \\\n\
               && printf ok > \"$out/probe\"\n",
            sysroot.path().display()
        );
        let outcome = builder.build(&build_spec(&script)).expect("build");
        assert!(outcome.succeeded(), "stderr={}", outcome.stderr);
        assert_eq!(outcome.files, 2, "marker and probe");
        assert_eq!(
            std::fs::read_to_string(outcome.out_dir.join("marker")).unwrap(),
            "from-the-sysroot"
        );
        assert_eq!(
            std::fs::read_to_string(outcome.out_dir.join("probe")).unwrap(),
            "ok"
        );
    }

    /// The work tree is bound at [`HERMETIC_WORK_ROOT`], so the paths a stage
    /// writes into its output (its `$out` prefix, its `$PWD`) are the same at
    /// every `--work` root. Two builds with identical inputs therefore have
    /// identical tree addresses, not just identical file names.
    #[test]
    fn a_hermetic_build_is_addressed_independently_of_its_work_root() {
        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        let runner = Runner::new(sandbox).hermetic(true);
        if !runner.hermetic_active() {
            eprintln!(
                "host grants no pivot tier ({:?}); work-root independence not demonstrated here",
                runner.isolation()
            );
            return;
        }
        let store = store_with("src-1", tar_of(&[("hello.txt", b"hi")]));
        let script = "printf '%s\\n' \"$out\" > \"$out/out-path\"\n\
                      printf '%s\\n' \"$PWD\" > \"$out/pwd\"\n";
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        // The chain builds each stage in `stages/<name>`, which is the part of
        // the path that is the same at every root (a fresh tempdir name is
        // not, and would make the guest path differ by construction).
        let first = Builder::new(&runner, &store, one.path().to_path_buf())
            .with_work_dir(one.path().join("stages/demo"))
            .build(&build_spec(script))
            .expect("build");
        let second = Builder::new(&runner, &store, two.path().to_path_buf())
            .with_work_dir(two.path().join("stages/demo"))
            .build(&build_spec(script))
            .expect("build");
        assert!(first.succeeded(), "stderr={}", first.stderr);
        assert!(second.succeeded(), "stderr={}", second.stderr);
        assert_eq!(
            first.tree_digest, second.tree_digest,
            "the work root reached the output bytes"
        );
        let out_path = std::fs::read_to_string(first.out_dir.join("out-path")).unwrap();
        assert!(
            out_path.trim().starts_with(HERMETIC_WORK_ROOT),
            "`$out` was not relocated: {out_path}"
        );
    }

    /// A stage can run with a shell from its own unpacked tree: the runtime
    /// shell must be the one that executes the script, not the host's, and a
    /// tree without one still falls back to the host shell.
    #[test]
    fn a_runtime_shell_from_the_tree_runs_the_stage() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        let sh = dir.path().join("bin/sh");
        std::fs::write(
            &sh,
            "#!/bin/sh\nprintf used > \"$out/used-shell\"\nexec /bin/sh \"$@\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let archive = canonical_archive(dir.path()).unwrap().0;
        let store = store_with("src-1", archive);
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let builder =
            Builder::new(&runner, &store, work.path().to_path_buf()).with_runtime(BuildRuntime {
                sh: Some(PathBuf::from("bin/sh")),
                tar: None,
            });
        let outcome = builder
            .build(&build_spec("printf ok > \"$out/marker\"\n"))
            .expect("build");
        assert!(outcome.succeeded(), "stderr={}", outcome.stderr);
        assert!(
            outcome.out_dir.join("used-shell").exists(),
            "the tree's shell did not run the stage: {}",
            outcome.stderr
        );
        assert_eq!(
            std::fs::read_to_string(outcome.out_dir.join("marker")).unwrap(),
            "ok"
        );
    }

    #[test]
    fn a_plain_non_archive_source_is_written_into_the_tree() {
        let store = store_with("src-1", b"just bytes".to_vec());
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let builder = Builder::new(&runner, &store, work.path().to_path_buf());
        let outcome = builder
            .build(&build_spec("cp source-0 \"$out/copy\"\n"))
            .expect("build");
        assert!(outcome.succeeded(), "stderr={}", outcome.stderr);
        assert_eq!(
            std::fs::read(outcome.out_dir.join("copy")).unwrap(),
            b"just bytes"
        );
    }

    /// The archive's first entry name, read the way the format says: ustar's
    /// name plus prefix, or the `path=` record of a preceding PAX header.
    fn first_entry_name(archive: &[u8]) -> String {
        let name = header_name(&archive[0..512]);
        if archive[156] != b'x' {
            return name;
        }
        let size = header_size(&archive[0..512]).unwrap() as usize;
        let body = &archive[512..512 + size];
        let text = String::from_utf8_lossy(body);
        for record in text.split_terminator('\n') {
            if let Some(rest) = record.split(" path=").nth(1) {
                return rest.to_string();
            }
        }
        name
    }

    #[test]
    fn a_tree_with_a_path_past_ustar_limits_is_still_a_function_of_its_content() {
        let dir = tempfile::tempdir().unwrap();
        // 300 bytes of path: past ustar's 255-byte name+prefix budget and past
        // the 100-byte link target a symlink would need.
        let deep = "d".repeat(90);
        let relative = format!("{deep}/{deep}/{deep}/libssl.so.3");
        let file = dir.path().join(&relative);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"library bytes").unwrap();
        let long_target = "t".repeat(140);
        std::os::unix::fs::symlink(&long_target, dir.path().join("link")).unwrap();

        let (archive, files, bytes) = canonical_archive(dir.path()).unwrap();
        assert_eq!(files, 1);
        assert_eq!(bytes, 13);
        let text = String::from_utf8_lossy(&archive);
        assert!(
            text.contains(&format!(" path={relative}\n")),
            "the long path is not carried in a PAX record"
        );
        assert!(
            text.contains(&format!(" linkpath={long_target}\n")),
            "the long symlink target is not carried in a PAX record"
        );
        // Deterministic: same tree, same bytes — the reason a PAX header is
        // allowed here at all.
        assert_eq!(canonical_archive(dir.path()).unwrap().0, archive);
    }

    #[test]
    fn streaming_the_archive_writes_the_same_bytes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::create_dir_all(dir.path().join("share")).unwrap();
        std::fs::write(dir.path().join("bin/tool"), b"#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("share/doc"), b"doc\n").unwrap();
        let (in_memory, files, bytes) = canonical_archive(dir.path()).unwrap();
        let mut streamed = Vec::new();
        let (stream_files, stream_bytes) =
            write_canonical_archive(dir.path(), &mut streamed).unwrap();
        assert_eq!((stream_files, stream_bytes), (files, bytes));
        assert_eq!(streamed, in_memory);
    }

    #[test]
    fn package_metadata_is_measured_written_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin/git"), b"executable").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                dir.path().join("bin/git"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        std::fs::write(dir.path().join("README"), b"relocatable text").unwrap();
        let meta = PkgMeta::measure(
            dir.path(),
            PkgMeta {
                schema: 1,
                upstream_pkg: "git".to_string(),
                upstream_ver: "2.47.1".to_string(),
                prefix_mode: String::new(),
                store_dirname: "9m1x3v8b-git".to_string(),
                dep_dirs: vec!["4k7z9q2a-openssl".to_string()],
                hooks: vec!["ca_bundle_refresh".to_string()],
                copyright_relpath: Some("share/doc/git/copyright".to_string()),
                files: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(meta.prefix_mode, "relocatable");
        assert_eq!(meta.files.len(), 2);
        assert_eq!(meta.files[0].path, "README");
        assert_eq!(meta.files[0].mode, 0o644);
        assert_eq!(meta.files[0].size, 16);
        // The walk reduces a set execute bit to 0755 and everything else to
        // 0644, so the mode is a function of the tree rather than of umask.
        assert_eq!(meta.files[1].mode, if cfg!(unix) { 0o755 } else { 0o644 });
        assert_eq!(
            meta.files[0].blake3,
            blake3::hash(b"relocatable text").to_hex().to_string()
        );

        let (archive, files, _) = canonical_package(dir.path(), &meta).unwrap();
        // The metadata entry sorts first ('.' precedes every name) and is one
        // of the counted entries.
        assert_eq!(first_entry_name(&archive), PKG_META_ENTRY);
        assert_eq!(files, 3);
        assert_eq!(read_package_meta(&archive).unwrap(), meta);
    }

    #[test]
    fn a_tree_that_names_an_app_private_root_is_pinned() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("python-config"),
            b"prefix=/data/data/app.suzuri/files/s/9m1x-python\n",
        )
        .unwrap();
        let meta = PkgMeta::measure(dir.path(), blank_meta()).unwrap();
        assert_eq!(meta.prefix_mode, "pinned");

        // The needle straddles the read buffer's edge, which a whole-buffer
        // scan would miss.
        let straddling = tempfile::tempdir().unwrap();
        let mut bytes = vec![b'x'; 64 * 1024 - 4];
        bytes.extend_from_slice(b"/data/data/app.suzuri/files/s/x\n");
        std::fs::write(straddling.path().join("big"), bytes).unwrap();
        let meta = PkgMeta::measure(straddling.path(), blank_meta()).unwrap();
        assert_eq!(meta.prefix_mode, "pinned");
    }

    #[test]
    fn a_package_extracts_without_tar_and_hides_its_inventory() {
        let src = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(src.path().join("bin")).unwrap();
        std::fs::write(src.path().join("bin/tool"), b"#!/bin/sh\necho @SELF@/lib\n").unwrap();
        std::fs::write(src.path().join("config"), b"root=@STORE_ROOT@\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                src.path().join("bin/tool"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        let meta = PkgMeta::measure(src.path(), blank_meta()).unwrap();
        let (archive, _, _) = canonical_package(src.path(), &meta).unwrap();

        let dest = tempfile::tempdir().unwrap();
        let extracted = extract_canonical(&mut &archive[..], dest.path()).unwrap();
        assert_eq!(extracted.meta.as_ref(), Some(&meta));
        assert_eq!(extracted.files, 2);
        // The metadata entry describes the tree, so it is not part of it.
        assert!(!dest.path().join(PKG_META_ENTRY).exists());
        // The stored bytes still say `@SELF@`; expansion is the caller's.
        assert_eq!(
            std::fs::read_to_string(dest.path().join("bin/tool")).unwrap(),
            "#!/bin/sh\necho @SELF@/lib\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| {
                std::fs::metadata(dest.path().join(p))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777
            };
            // The isolated store's own rule, not the archive's 0755/0644.
            assert_eq!(mode("bin/tool"), 0o700);
            assert_eq!(mode("config"), 0o600);
        }
    }

    #[test]
    fn a_pax_path_extracts_to_its_real_name() {
        let src = tempfile::tempdir().unwrap();
        let deep = "d".repeat(90);
        let relative = format!("{deep}/{deep}/{deep}/libssl.so.3");
        let path = src.path().join(&relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"library").unwrap();
        let meta = PkgMeta::measure(src.path(), blank_meta()).unwrap();
        let (archive, _, _) = canonical_package(src.path(), &meta).unwrap();

        let dest = tempfile::tempdir().unwrap();
        extract_canonical(&mut &archive[..], dest.path()).unwrap();
        assert_eq!(
            std::fs::read(dest.path().join(&relative)).unwrap(),
            b"library"
        );
    }

    #[test]
    fn extraction_refuses_an_entry_that_leaves_the_destination() {
        // A header the archive format could carry and the extractor must not
        // honour: an archive is remote input.
        let mut archive = Vec::new();
        push_entry(&mut archive, "../escape", 0o644, 1, b'0', "").unwrap();
        archive.extend_from_slice(b"x");
        archive.extend(std::iter::repeat_n(0u8, 511));
        archive.extend(std::iter::repeat_n(0u8, 1024));
        let dest = tempfile::tempdir().unwrap();
        let error = extract_canonical(&mut &archive[..], dest.path()).unwrap_err();
        assert!(
            format!("{error}").contains("not a relative path"),
            "{error}"
        );
        assert!(!dest.path().parent().unwrap().join("escape").exists());
        assert!(safe_relative("/etc/passwd").is_err());
    }

    #[test]
    fn rewrite_text_paths_maps_joined_search_paths() {
        let out = tempfile::tempdir().unwrap();
        let prefix = out.path().join("out");
        std::fs::create_dir_all(&prefix).unwrap();
        let la = prefix.join("libdemo.la");
        std::fs::write(
            &la,
            format!(
                "dependency_libs=' -L{}/lib'\nlibdir='{}/lib'\nkeep=../out/lib\n",
                prefix.display(),
                prefix.display()
            ),
        )
        .unwrap();
        rewrite_text_paths(
            &prefix,
            &[(prefix.clone(), "@SELF@".to_string())],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&la).unwrap(),
            "dependency_libs=' -L@SELF@/lib'\nlibdir='@SELF@/lib'\nkeep=../out/lib\n"
        );
    }

    #[test]
    fn placeholders_expand_on_the_projected_copy_only() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("run"), b"#!/bin/sh\nexec @SELF@/bin/app\n").unwrap();
        std::fs::write(src.path().join("conf"), b"lib=@STORE_ROOT@/x/lib\n").unwrap();
        std::fs::write(src.path().join("plain"), b"nothing to expand\n").unwrap();
        let meta = PkgMeta::measure(src.path(), blank_meta()).unwrap();
        let (archive, _, _) = canonical_package(src.path(), &meta).unwrap();

        let dest = tempfile::tempdir().unwrap();
        extract_canonical(&mut &archive[..], dest.path()).unwrap();
        let root = Path::new("/data/data/app.suzuri/files/s");
        let self_dir = root.join("9m1x-git");
        let changed = expand_placeholders(dest.path(), root, &self_dir).unwrap();
        assert_eq!(changed, vec!["conf".to_string(), "run".to_string()]);
        assert_eq!(
            std::fs::read_to_string(dest.path().join("run")).unwrap(),
            "#!/bin/sh\nexec /data/data/app.suzuri/files/s/9m1x-git/bin/app\n"
        );
        assert_eq!(
            std::fs::read_to_string(dest.path().join("conf")).unwrap(),
            "lib=/data/data/app.suzuri/files/s/x/lib\n"
        );
        assert_eq!(
            std::fs::read_to_string(dest.path().join("plain")).unwrap(),
            "nothing to expand\n"
        );
        // The archive's own bytes are untouched: expansion is a projection.
        let (again, _, _) = canonical_package(src.path(), &meta).unwrap();
        assert_eq!(again, archive);
    }

    /// §3.2: the packager names a tree's slot from the same digest and
    /// base32 alphabet `build-chain` uses for its `$ORIGIN` hop, so the two
    /// can never disagree about where a dependency lives.
    #[test]
    fn the_store_slot_is_derived_from_the_same_tree_digest_as_the_build_wrapper() {
        assert_eq!(
            slot_dirname(&"00".repeat(32), "openssl").unwrap(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaa-openssl"
        );
        assert_eq!(
            slot_dirname(&"ff".repeat(32), "x").unwrap(),
            format!("{}-x", "7".repeat(25) + "4")
        );
        assert_ne!(
            slot_dirname(&"01".repeat(32), "x").unwrap(),
            slot_dirname(&"02".repeat(32), "x").unwrap()
        );
        assert!(slot_dirname("not-a-digest", "x").is_err());
        assert!(slot_dirname(&"00".repeat(32), "a/b").is_err());

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), b"payload").unwrap();
        let digest = tree_digest(dir.path()).unwrap();
        assert_eq!(
            store_dirname(dir.path(), "demo").unwrap(),
            slot_dirname(&digest, "demo").unwrap()
        );

        // A package built with an empty slot gets the canonical one, and the
        // archive carries it; an explicit slot (a legacy archive) is kept.
        let mut meta = blank_meta();
        meta.store_dirname = String::new();
        let measured = PkgMeta::measure(dir.path(), meta).unwrap();
        assert_eq!(measured.store_dirname, store_dirname(dir.path(), "x").unwrap());
        let (archive, _, _) = canonical_package(dir.path(), &measured).unwrap();
        assert_eq!(
            read_package_meta(&archive).unwrap().store_dirname,
            measured.store_dirname
        );
        assert_eq!(PkgMeta::measure(dir.path(), blank_meta()).unwrap().store_dirname, "dir-x");
    }

    /// Task 2.2: a produced ELF the profile would refuse fails the stage
    /// before its output is stored; a tree with no ELF is unaffected.
    #[test]
    fn an_elf_the_profile_refuses_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let store = avm_cas::ChunkStore::open(dir.path().join("store")).unwrap();
        let work = tempfile::tempdir().unwrap();
        let runner = runner();
        let script = "mkdir -p \"$out/bin\"\nprintf '\\177ELFnot-an-elf' > \"$out/bin/bad\"\n";
        let spec = BuildSpec::new("demo", "1", script.to_string());
        let builder = Builder::new(&runner, &store, work.path().to_path_buf())
            .with_elf_audit(crate::elf_audit::Target::PosixGeneric);
        let error = builder.build(&spec).expect_err("a refused ELF is an error");
        let text = error.to_string();
        assert!(text.contains("bin/bad"), "{text}");
        assert!(text.contains("target audit"), "{text}");
        assert!(
            store
                .find_output("demo", "1", &spec.derivation_hash())
                .unwrap()
                .is_none(),
            "a refused tree must not be addressable"
        );

        let plain = BuildSpec::new(
            "demo",
            "1",
            "printf 'text' > \"$out/readme\"\n".to_string(),
        );
        let builder = Builder::new(&runner, &store, work.path().to_path_buf())
            .with_elf_audit(crate::elf_audit::Target::PosixGeneric);
        assert!(
            builder.build(&plain).unwrap().succeeded(),
            "a non-ELF tree still builds"
        );
    }

    fn blank_meta() -> PkgMeta {
        PkgMeta {
            schema: 1,
            upstream_pkg: "x".to_string(),
            upstream_ver: "1".to_string(),
            prefix_mode: String::new(),
            store_dirname: "dir-x".to_string(),
            dep_dirs: Vec::new(),
            hooks: Vec::new(),
            copyright_relpath: None,
            files: Vec::new(),
        }
    }

    #[test]
    fn an_archive_without_metadata_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f"), b"x").unwrap();
        let archive = canonical_archive(dir.path()).unwrap().0;
        assert!(matches!(
            read_package_meta(&archive).unwrap_err(),
            BuildError::Spec(_)
        ));
    }
}
