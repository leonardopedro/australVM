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
//! named a [`HostToolchain`]: the work tree (sources and `$out`), the sysroot
//! and every tool-path directory are bound into the pivot root at their own
//! paths, so `cc`/`make`/`as` from the host still run while `/usr`, `/bin`,
//! `/etc` and the host `/tmp` are not in that root. A host toolchain whose
//! runtime closure is in `/nix/store` needs no separate closure bind — the
//! pivot root already carries the store read-only. Without a declared
//! toolchain the build keeps the namespace tier, and the root it *would* have
//! had is not pretended (§9.12 records the measurement).

use std::collections::BTreeMap;
use std::ffi::OsString;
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

    fn put_output(
        &self,
        _name: &str,
        _version: &str,
        _archive: &[u8],
    ) -> Result<Option<String>, BuildError> {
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
        archive: &[u8],
    ) -> Result<Option<String>, BuildError> {
        let manifest = self
            .put_buffer(name, version, archive, None)
            .map_err(|e| BuildError::Io(std::io::Error::other(e.to_string())))?;
        Ok(Some(avm_cas::engine::hex(&manifest.identity_digest())))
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
        }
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
    _work: tempfile::TempDir,
}

impl BuildOutcome {
    pub fn succeeded(&self) -> bool {
        self.status.success()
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
}

impl<'a> Builder<'a> {
    pub fn new(runner: &'a Runner, store: &'a dyn BuildStore, work_root: PathBuf) -> Self {
        Builder {
            runner,
            store,
            work_root,
            toolchain: None,
            runtime: BuildRuntime::default(),
        }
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
        let work = tempfile::Builder::new()
            .prefix("avm-build-")
            .tempdir_in(&self.work_root)?;
        let src = work.path().join("src");
        let inputs = work.path().join("inputs");
        std::fs::create_dir_all(&src)?;
        std::fs::create_dir_all(&inputs)?;

        for (index, digest) in spec.sources.iter().enumerate() {
            let bytes = self.store.read_source(digest)?;
            self.unpack(work.path(), &inputs, &src, index, digest, &bytes)?;
        }

        let out_dir = work.path().join("out");
        std::fs::create_dir_all(&out_dir)?;
        let mut env = spec.env_vars.clone();
        env.push(("out".to_string(), out_dir.display().to_string()));
        env.push(("name".to_string(), spec.name.clone()));
        env.push(("version".to_string(), spec.version.clone()));
        let binds = self.hermetic_binds(work.path());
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
        let output = self.runner.run_in_with(
            "Execute",
            self.runtime.sh(&src),
            &[OsString::from("-c"), OsString::from(spec.script.clone())],
            &src,
            &env,
            &binds,
        )?;

        let (archive, files, bytes) = canonical_archive(&out_dir)?;
        let tree_digest = blake3::hash(&archive).to_hex().to_string();
        // A failed script leaves a partial tree: it is reported and hashed so
        // the caller can see it, but it is not stored as the derivation's
        // output. Only a successful stage is addressable.
        let stored_digest = if output.status.success() {
            self.store.put_output(&spec.name, &spec.version, &archive)?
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
            _work: work,
        })
    }

    /// The binds a hermetic root needs for a build: the work tree at its own
    /// path (read-write, so both the sources and `$out` are reachable), plus
    /// the declared toolchain. Empty on the non-pivot path.
    fn hermetic_binds(&self, work: &Path) -> Vec<(PathBuf, PathBuf)> {
        if !self.runner.hermetic_active() {
            return Vec::new();
        }
        let mut binds = vec![(work.to_path_buf(), work.to_path_buf())];
        if let Some(toolchain) = &self.toolchain {
            binds.extend(toolchain.binds());
        }
        binds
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
        let output = self.runner.run_in_with(
            "Execute",
            self.runtime.tar(src),
            &[
                // `-o` (no-same-owner): the child is userns root, whose id
                // map does not contain the tarball's uid/gid, so restoring
                // ownership fails with EINVAL. Busybox tar spells the same
                // option `-o`, which matters for the stage that unpacks with
                // its own userland.
                OsString::from("-x"),
                OsString::from("-o"),
                OsString::from("-f"),
                path.clone().into_os_string(),
                OsString::from("-C"),
                src.as_os_str().to_os_string(),
            ],
            work,
            &[],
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
