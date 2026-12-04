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
        hasher.update(&(self.sources.len() as u64).to_le_bytes());
        for source in &self.sources {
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
        let sources = match value.get("sources") {
            None => Vec::new(),
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| BuildError::Spec("`sources` must be strings".into()))
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(BuildError::Spec("`sources` must be an array".into())),
        };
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

/// The executor. It borrows a [`Runner`] (so a build is gated by the same
/// Cedar policy as every other spawn) and a [`BuildStore`].
pub struct Builder<'a> {
    runner: &'a Runner,
    store: &'a dyn BuildStore,
    work_root: PathBuf,
    toolchain: Option<HostToolchain>,
    runtime: BuildRuntime,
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
            fixed_work: None,
        }
    }

    /// Build in `dir` instead of a fresh tempdir. The directory is cleared
    /// before the build and kept afterwards, which makes `out_dir` stable.
    pub fn with_work_dir(mut self, dir: PathBuf) -> Self {
        self.fixed_work = Some(dir);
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
            self.unpack(work, &inputs, &src, index, digest, &bytes)?;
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
        let output = self.runner.run_in_with(
            "Execute",
            self.runtime.sh(&src),
            &[OsString::from("-c"), OsString::from(spec.script.clone())],
            &src,
            &env,
            &binds,
        )?;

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
        let output = self.runner.run_in_with(
            "Execute",
            tar,
            &[
                // `-o` (no-same-owner): the child is userns root, whose id
                // map does not contain the tarball's uid/gid, so restoring
                // ownership fails with EINVAL. Busybox tar spells the same
                // option `-o`, which matters for the stage that unpacks with
                // its own userland.
                OsString::from("-x"),
                OsString::from("-o"),
                OsString::from("-f"),
                archive_arg.into_os_string(),
                OsString::from("-C"),
                src_arg.into_os_string(),
            ],
            work,
            &env,
            &binds,
        )?;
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
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    collect(root, root, &mut entries)?;
    let mut archive = Vec::new();
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (path, entry) in &entries {
        match entry {
            Entry::Dir => {
                push_header(&mut archive, &format!("{path}/"), 0o755, 0, b'5', "")?;
            }
            Entry::Symlink(target) => {
                let link = target.to_string_lossy();
                push_header(&mut archive, path, 0o777, 0, b'2', &link)?;
            }
            Entry::File { data, executable } => {
                let mode = if *executable { 0o755 } else { 0o644 };
                push_header(&mut archive, path, mode, data.len() as u64, b'0', "")?;
                archive.extend_from_slice(data);
                let pad = (512 - data.len() % 512) % 512;
                archive.extend(std::iter::repeat_n(0u8, pad));
                files += 1;
                bytes += data.len() as u64;
            }
        }
    }
    archive.extend(std::iter::repeat_n(0u8, 1024));
    Ok((archive, files, bytes))
}

enum Entry {
    Dir,
    Symlink(PathBuf),
    File { data: Vec<u8>, executable: bool },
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
            out.insert(
                relative,
                Entry::File {
                    data: std::fs::read(&path)?,
                    executable,
                },
            );
        }
        // Sockets, fifos and device nodes have no place in a build output;
        // skipping them keeps the archive a function of regular content.
    }
    Ok(())
}

fn push_header(
    out: &mut Vec<u8>,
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
    out.extend_from_slice(&header);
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
}
