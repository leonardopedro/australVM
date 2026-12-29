//! The capability-checked sandbox (spec §3.1, task 3.1): *integrate Cedar
//! capability queries before spawning builder processes; isolate mount,
//! PID, IPC, and network namespaces; forbid host access, mounting only
//! declared inputs.*
//!
//! Two gates, in order:
//!
//! 1. **Cedar** — the cell's capability table (the `.avm` header's JSON)
//!    is parsed as Cedar entities; a request the policy set does not allow
//!    is refused with a genuine `EPERM` (`io::ErrorKind::PermissionDenied`)
//!    *before any process exists*. No capability ⇒ no phase — this is the
//!    runner half of §5's capability row; the type half is Austral's
//!    linear capability records (`stdlib/pkg/Derivation.au`, compiled by
//!    the totality/type passes).
//! 2. **Namespaces** — the spawn goes through `unshare` with whichever of
//!    `--map-root-user --net --mount --ipc --pid --fork --mount-proc` the
//!    host actually grants. Availability is *probed, not assumed*, and the
//!    report says exactly what was entered — a degraded host degrades to
//!    capability-gating only, recorded in `Isolation`, never silently.
//!
//! A runner can also be **hermetic** ([`Runner::hermetic`]): when the host
//! grants the pivot tier — probed, never assumed — the child is moved into a
//! fresh tmpfs root with `pivot_root`, the old root is detached, and only the
//! declared runtime closure is visible: `/nix/store` read-only, the staging
//! directory at its own path, the program and its `#!` interpreter, the host's
//! `/bin/sh`, `/proc` and `/dev/fd`. `/usr`, `/etc`, `/home` and `/tmp` do not
//! exist in that root, and `/bin` holds only that shell — a script the child
//! spawns names `#!/bin/sh` and the kernel resolves it inside the root, so the
//! entry cannot be left out. That is what makes "forbid /bin,/usr,/tmp" a mount
//! fact rather than a scrubbed environment plus a staging cwd. The tier needs userns,
//! mount, pid and a store `umount`; a host that grants less keeps the
//! non-pivot runner and says so in [`Isolation`].
//!
//! Honest limits (PLAN_avm_pkg.md §4): without the pivot tier the host tree
//! is still *visible* inside the mount namespace, so "forbid /bin,/usr,/tmp"
//! is then enforced by a scrubbed environment + staging cwd, not by
//! unmounting; and an empty netns fails outbound sockets with
//! `ENETUNREACH`, while the *Cedar* refusal is the path that surfaces
//! `EPERM`. seccomp/landlock hardening would require `unsafe` and lives
//! behind the spec's §6.3 restriction — recorded, not faked.
//!
//! Zero `unsafe`: isolation is delegated to the `unshare(1)` binary.

use cedar_policy::{Authorizer, Context, Decision, Entities, EntityUid, PolicySet, Request};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Cedar configuration: the capability entities a cell carries plus the
/// policy set that judges requests against them.
pub struct Sandbox {
    policies: PolicySet,
    entities: Entities,
}

impl Sandbox {
    /// `capability_table` is the `.avm` header's Cedar capability table —
    /// cedar's entities JSON: an array (or single object) of
    /// `{ "uid": {"type": …, "id": …}, "attrs": …, "parents": … }`.
    /// `policy_src` is Cedar policy text.
    pub fn new(capability_table: serde_json::Value, policy_src: &str) -> Result<Self, String> {
        let value = match &capability_table {
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => capability_table,
            other => {
                return Err(format!(
                    "capability table must be a JSON array/object, got {}",
                    other
                ))
            }
        };
        let entities = Entities::from_json_value(value, None)
            .map_err(|e| format!("capability table rejected by cedar: {e}"))?;
        let policies: PolicySet = policy_src
            .parse()
            .map_err(|e| format!("cedar policy set: {e}"))?;
        Ok(Sandbox { policies, entities })
    }

    /// Is `action` (e.g. `Execute`, `Connect`, `Bind`) permitted for the
    /// builder cell? Deny is the default: an empty policy set allows
    /// nothing.
    pub fn check(&self, action: &str) -> bool {
        let (Ok(principal), Ok(action_uid), Ok(resource)) = (
            "Cell::\"builder\"".parse::<EntityUid>(),
            format!("Action::\"{action}\"").parse::<EntityUid>(),
            "Sandbox::\"host\"".parse::<EntityUid>(),
        ) else {
            return false;
        };
        let Ok(req) = Request::new(principal, action_uid, resource, Context::empty(), None) else {
            return false;
        };
        Authorizer::new()
            .is_authorized(&req, &self.policies, &self.entities)
            .decision()
            == Decision::Allow
    }
}

/// What the host actually granted, from probing — never assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Isolation {
    pub unshare_available: bool,
    pub user_net_mount_ipc: bool,
    pub user_net_mount_ipc_pid: bool,
    pub mount_proc: bool,
    /// The host granted the pivot tier: userns, mount and pid namespaces, a
    /// store `umount`, and a real `pivot_root` into a tmpfs. `false` means the
    /// hermetic runner is unavailable and the listener is the non-pivot one.
    pub pivot_root: bool,
}

/// The pivot tier's own probe: a throwaway tmpfs root, a fresh `/proc`, a
/// real `pivot_root` and the old root detached. It is deliberately the same
/// operations the hermetic prelude performs, so `true` here means the prelude
/// can run rather than that userns exists. The throwaway directory is left
/// behind (the tools that could remove it live in the root that was just
/// detached); that is a few empty dirs per process, cheaper than trusting a
/// mount namespace that was never exercised.
fn pivot_probe() -> bool {
    let script = "set -e\n\
        test -d /nix/store\n\
        umount_bin=$(ls -d /nix/store/*-util-linux-*/bin/umount 2>/dev/null | head -n 1)\n\
        [ -n \"$umount_bin\" ]\n\
        root=$(mktemp -d)\n\
        mount -t tmpfs tmpfs \"$root\"\n\
        mkdir -p \"$root/nix/store\" \"$root/proc\" \"$root/oldroot\"\n\
        mount --bind /nix/store \"$root/nix/store\"\n\
        mount -t proc proc \"$root/proc\"\n\
        pivot_root \"$root\" \"$root/oldroot\"\n\
        \"$umount_bin\" -l /oldroot\n";
    Command::new("unshare")
        .args([
            "--map-root-user",
            "--net",
            "--mount",
            "--ipc",
            "--pid",
            "--fork",
            "--",
        ])
        .args(["/bin/sh", "-c", script])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

impl Isolation {
    /// Probe by *trying*, one throwaway child per tier. A child that
    /// fails to start (no `unshare` on PATH) marks everything false.
    ///
    /// Cached process-wide (Sprint 6.4): the host's namespace grants cannot
    /// change under us, and `Runner::new` runs on every builder spawn, so
    /// probing each time cost up to three throwaway `unshare` children per
    /// build step.
    pub fn probe() -> Self {
        static PROBE: std::sync::OnceLock<Isolation> = std::sync::OnceLock::new();
        *PROBE.get_or_init(Self::probe_uncached)
    }

    fn probe_uncached() -> Self {
        let base = ["--map-root-user"];
        let tier1 = ["--net", "--mount", "--ipc"];
        let tier2 = ["--pid", "--fork"];
        let has = |flags: &[&str]| -> bool {
            Command::new("unshare")
                .args(base)
                .args(flags)
                .arg("--")
                .arg("true")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        let user_net_mount_ipc = has(&tier1);
        if !user_net_mount_ipc {
            // Distinguish "no unshare at all" from "host blocks userns".
            let present = Command::new("unshare").arg("--help").output().is_ok();
            return Isolation {
                unshare_available: present,
                user_net_mount_ipc: false,
                user_net_mount_ipc_pid: false,
                mount_proc: false,
                pivot_root: false,
            };
        }
        let full = has(&[&tier1[..], &tier2[..]].concat());
        let mount_proc = full && has(&[&tier1[..], &tier2[..], &["--mount-proc"]].concat());
        Isolation {
            unshare_available: true,
            user_net_mount_ipc: true,
            user_net_mount_ipc_pid: full,
            mount_proc,
            pivot_root: full && pivot_probe(),
        }
    }

    pub fn any_ns(&self) -> bool {
        self.user_net_mount_ipc
    }
}

/// Runner failures. `Denied` is the capability refusal — and it *is* an
/// EPERM: [`RunnerError::as_io_error`] surfaces
/// `io::ErrorKind::PermissionDenied`, the same errno class the OS raises
/// for a forbidden operation.
#[derive(Debug)]
pub enum RunnerError {
    /// Cedar refused the requested capability.
    Denied(String),
    Cedar(String),
    Io(std::io::Error),
}

impl RunnerError {
    pub fn as_io_error(&self) -> std::io::Error {
        match self {
            RunnerError::Denied(_) => std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            RunnerError::Cedar(_) => {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, self.to_string())
            }
            RunnerError::Io(e) => std::io::Error::new(e.kind(), e.to_string()),
        }
    }
}

impl std::fmt::Display for RunnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunnerError::Denied(a) => write!(f, "EPERM: capability denied for action {a:?}"),
            RunnerError::Cedar(m) => write!(f, "cedar: {m}"),
            RunnerError::Io(e) => write!(f, "runner i/o: {e}"),
        }
    }
}

impl std::error::Error for RunnerError {}

impl From<std::io::Error> for RunnerError {
    fn from(e: std::io::Error) -> Self {
        RunnerError::Io(e)
    }
}

pub struct Runner {
    sandbox: Sandbox,
    isolation: Isolation,
    hermetic: bool,
}

impl Runner {
    pub fn new(sandbox: Sandbox) -> Self {
        Runner {
            sandbox,
            isolation: Isolation::probe(),
            hermetic: false,
        }
    }

    /// Run children in the pivot tier when the host grants it, and stay on the
    /// plain namespace path when it does not. Opt-in because a hermetic root
    /// contains only the runtime closure the caller binds: the executed-cell
    /// path binds its program, and a build binds its work tree, sysroot and
    /// tool directories ([`Self::run_in_with`], `avm_exec::HostToolchain`).
    pub fn hermetic(mut self, on: bool) -> Self {
        self.hermetic = on && self.isolation.pivot_root;
        self
    }

    /// Whether this runner actually pivots (it may have been asked and
    /// refused by the host).
    pub fn hermetic_active(&self) -> bool {
        self.hermetic
    }

    pub fn sandbox(&self) -> &Sandbox {
        &self.sandbox
    }

    pub fn isolation(&self) -> Isolation {
        self.isolation
    }

    /// Cedar gate by itself (also what tests assert EPERM through).
    pub fn authorize(&self, action: &str) -> Result<(), RunnerError> {
        if self.sandbox.check(action) {
            Ok(())
        } else {
            Err(RunnerError::Denied(action.to_string()))
        }
    }

    /// Run `program` for a builder that requested `action`:
    /// capability check first (EPERM before any process), then spawn
    /// inside every namespace the host grants, with `staged` inputs
    /// written to a fresh staging directory that becomes the cwd, and a
    /// scrubbed environment (no inherited PATH/HOME/host variables).
    pub fn run<P: AsRef<OsStr>>(
        &self,
        action: &str,
        program: P,
        args: &[OsString],
        staged: &[(&str, &[u8])],
    ) -> Result<Output, RunnerError> {
        self.run_with_env(action, program, args, staged, &[])
    }

    /// Run `program` with `cwd` as its working directory, under the same
    /// capability gate and namespace tier as [`Self::run`], but **without**
    /// staging: the caller already owns the directory (a builder's unpacked
    /// source tree).
    ///
    /// When the runner is hermetic, `cwd` is bound into the pivot root at its
    /// own path (read-write, so a build can write beside its sources) and
    /// [`Self::run_in_with`] is used for any additional paths.
    pub fn run_in<P: AsRef<OsStr>>(
        &self,
        action: &str,
        program: P,
        args: &[OsString],
        cwd: &Path,
        extra_env: &[(String, String)],
    ) -> Result<Output, RunnerError> {
        self.run_in_with(action, program, args, cwd, extra_env, &[])
    }

    /// [`Self::run_in`] plus extra paths to bind into a hermetic root at their
    /// own absolute paths. A host toolchain build passes its sysroot and tool
    /// closure here: the pivot root already carries `/nix/store` read-only,
    /// which covers a store-built tool's libraries and its `#!` interpreter,
    /// but a sysroot lives wherever the caller put it and a tool path may be a
    /// host directory outside the store. Each bind is created and mounted the
    /// same way the staging directory is; a bind whose source is missing is a
    /// child-side failure, not a silently absent path.
    pub fn run_in_with<P: AsRef<OsStr>>(
        &self,
        action: &str,
        program: P,
        args: &[OsString],
        cwd: &Path,
        extra_env: &[(String, String)],
        binds: &[(PathBuf, PathBuf)],
    ) -> Result<Output, RunnerError> {
        self.authorize(action)?;
        let exe: &OsStr = program.as_ref();
        if self.hermetic {
            return self.run_in_hermetic(exe, args, cwd, extra_env, binds);
        }
        let mut cmd = if self.isolation.user_net_mount_ipc {
            let mut c = Command::new("unshare");
            c.args(["--map-root-user", "--net", "--mount", "--ipc"]);
            if self.isolation.user_net_mount_ipc_pid {
                c.args(["--pid", "--fork"]);
                if self.isolation.mount_proc {
                    c.arg("--mount-proc");
                }
            }
            c.arg("--");
            c.arg(exe);
            c
        } else {
            Command::new(exe)
        };
        cmd.args(args);
        cmd.current_dir(cwd);
        cmd.env_clear();
        cmd.env("PATH", HERMETIC_PATH);
        cmd.env("HOME", cwd);
        cmd.env("TMPDIR", cwd);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        Ok(cmd.output()?)
    }

    /// The hermetic form of [`Self::run_in_with`]: a pivot root whose binds are
    /// the program (and its `#!` interpreter), the caller's `cwd`, and the
    /// caller's extra paths, with `cwd` as the working directory and the
    /// scrubbed environment of the non-pivot path.
    fn run_in_hermetic(
        &self,
        exe: &OsStr,
        args: &[OsString],
        cwd: &Path,
        extra_env: &[(String, String)],
        binds: &[(PathBuf, PathBuf)],
    ) -> Result<Output, RunnerError> {
        // A hermetic root has no host PATH: `sh` and `tar` arrive as bare
        // names from the non-pivot path, so resolve them here and bind the
        // absolute path the pivot root will actually hold.
        let exe = resolve_program(exe)?;
        // Resolved before the child environment replaces PATH: std resolves
        // the program to spawn through the command's own environment when one
        // was set, and a toolchain PATH has no `unshare` on it.
        let unshare = resolve_program(OsStr::new("unshare"))?;
        let root = tempfile::tempdir()?;
        let mut mount = hermetic_binds(exe.as_os_str())?;
        mount.push(format!("{}\n{}", cwd.display(), cwd.display()));
        for (source, target) in binds {
            mount.push(format!("{}\n{}", source.display(), target.display()));
        }

        let mut cmd = Command::new(unshare);
        cmd.args([
            "--map-root-user",
            "--net",
            "--mount",
            "--ipc",
            "--pid",
            "--fork",
            "--",
        ]);
        cmd.args(["/bin/sh", "-c", HERMETIC_PRELUDE, "avm-hermetic"]);
        cmd.args(args);
        cmd.current_dir(cwd);
        cmd.env_clear();
        cmd.env("PATH", HERMETIC_PATH);
        cmd.env("HOME", cwd);
        cmd.env("TMPDIR", cwd);
        cmd.env("AVM_HERMETIC_ROOT", root.path());
        cmd.env("AVM_HERMETIC_CWD", cwd);
        cmd.env("AVM_HERMETIC_PROGRAM", &exe);
        cmd.env("AVM_HERMETIC_BINDS", mount.join("\n"));
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        Ok(cmd.output()?)
    }

    /// [`Self::run`] plus explicit extra environment entries — the only
    /// way a caller passes controlled values into the scrubbed child
    /// (the host environment itself is never forwarded wholesale).
    pub fn run_with_env<P: AsRef<OsStr>>(
        &self,
        action: &str,
        program: P,
        args: &[OsString],
        staged: &[(&str, &[u8])],
        extra_env: &[(String, String)],
    ) -> Result<Output, RunnerError> {
        self.run_with_env_and_binds(action, program, args, staged, extra_env, &[])
    }

    /// [`Self::run_with_env`] plus host directories bound into a hermetic root
    /// at their own absolute paths. The executor half uses this to make a
    /// capability root the caller named visible to the child without staging a
    /// copy of it. A non-hermetic run already sees the host tree, so the binds
    /// are not applied there; the caller is responsible for naming paths the
    /// child is meant to see.
    pub fn run_with_env_and_binds<P: AsRef<OsStr>>(
        &self,
        action: &str,
        program: P,
        args: &[OsString],
        staged: &[(&str, &[u8])],
        extra_env: &[(String, String)],
        extra_binds: &[(std::path::PathBuf, std::path::PathBuf)],
    ) -> Result<Output, RunnerError> {
        self.authorize(action)?;

        let stage = tempfile::tempdir()?;
        for (name, bytes) in staged {
            let p = stage.path().join(name);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(p, bytes)?;
        }

        let exe: &OsStr = program.as_ref();
        // Held until `output()` returns: the prelude mount-binds this
        // directory into the new root, and a dropped tempdir would take the
        // staging files away from the child.
        let root = if self.hermetic {
            Some(tempfile::tempdir()?)
        } else {
            None
        };
        // A hermetic root has no host PATH, so a bare name (`sh`, `tar`) is
        // resolved here and the absolute path is what gets bound and `exec`ed;
        // handing the bare name to the bind layer would open it relative to
        // this process and fail with ENOENT.
        let exe: OsString = match &root {
            Some(_) => resolve_program(exe)?.into_os_string(),
            None => exe.to_os_string(),
        };
        let mut binds = match &root {
            Some(_) => hermetic_binds(&exe)?,
            None => Vec::new(),
        };
        if root.is_some() {
            for (source, target) in extra_binds {
                binds.push(format!("{}\n{}", source.display(), target.display()));
            }
        }

        let mut cmd = if root.is_some() {
            let mut c = Command::new(resolve_program(OsStr::new("unshare"))?);
            c.args([
                "--map-root-user",
                "--net",
                "--mount",
                "--ipc",
                "--pid",
                "--fork",
                "--",
            ]);
            c.args(["/bin/sh", "-c", HERMETIC_PRELUDE, "avm-hermetic"]);
            c
        } else if self.isolation.user_net_mount_ipc {
            let mut c = Command::new("unshare");
            c.args(["--map-root-user"]);
            if self.isolation.user_net_mount_ipc {
                c.args(["--net", "--mount", "--ipc"]);
            }
            if self.isolation.user_net_mount_ipc_pid {
                c.args(["--pid", "--fork"]);
                if self.isolation.mount_proc {
                    c.arg("--mount-proc");
                }
            }
            c.arg("--");
            c.arg(&exe);
            c
        } else {
            Command::new(&exe)
        };
        cmd.args(args);
        cmd.current_dir(stage.path());
        cmd.env_clear();
        cmd.env("PATH", HERMETIC_PATH);
        cmd.env("HOME", stage.path());
        cmd.env("TMPDIR", stage.path());
        if let Some(root) = &root {
            cmd.env("AVM_HERMETIC_ROOT", root.path());
            cmd.env("AVM_HERMETIC_CWD", stage.path());
            cmd.env("AVM_HERMETIC_PROGRAM", &exe);
            cmd.env("AVM_HERMETIC_BINDS", binds.join("\n"));
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        Ok(cmd.output()?)
    }
}

/// The absolute path of `program`: a bare name is looked up on the host
/// `PATH`, because the pivot root's own `PATH` is not the one that resolved
/// it. A name that cannot be found is an I/O error rather than a child that
/// fails after the root already exists.
fn resolve_program(program: &OsStr) -> Result<PathBuf, RunnerError> {
    let path = Path::new(program);
    if path.is_absolute() {
        // Keep the invoked name: a busybox applet is a symlink to `busybox`,
        // and canonicalizing it would make argv[0] the multiplexer, so
        // `bin/tar` would be read as the applet name instead of selecting it.
        return if path.exists() {
            Ok(path.to_path_buf())
        } else {
            Err(RunnerError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("hermetic: {program:?} does not exist"),
            )))
        };
    }
    if path.components().count() > 1 {
        return std::fs::canonicalize(path).map_err(RunnerError::Io);
    }
    let dirs = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&dirs) {
        let candidate = dir.join(path);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(RunnerError::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("hermetic: cannot resolve {program:?} on the host PATH"),
    )))
}

/// The mount script the hermetic runner runs *before* `exec`ing the child.
///
/// It is the only place these operations live: a fresh `tmpfs` root, the
/// runtime closure (`/nix/store`, the staging directory at its own path, the
/// program and its `#!` interpreter), `/proc` and `/dev/fd`, then
/// `pivot_root` into it, the old root detached, and the child `exec`ed from
/// the staging directory. Everything else the host has — `/usr`, `/etc`,
/// `/home`, `/tmp`, and all of `/bin` but the shell a `#!` line names — is
/// simply not in the new root.
/// The `PATH` every spawned child (hermetic or not) receives. It must cover
/// every tool the hermetic prelude runs, `pivot_root` included: that one is
/// `/usr/sbin` on the hosts this runs on, and the probe inherits the caller's
/// `PATH`, so a prelude `PATH` without the sbin entries probed true and then
/// died 127 in `run_with_env`.
const HERMETIC_PATH: &str = "/usr/sbin:/sbin:/usr/bin:/bin:/run/current-system/sw/bin";

const HERMETIC_PRELUDE: &str = r#"set -e
root=$AVM_HERMETIC_ROOT
stage=$AVM_HERMETIC_CWD
program=$AVM_HERMETIC_PROGRAM
binds=$AVM_HERMETIC_BINDS
chdir=${AVM_HERMETIC_CHDIR:-}
unset AVM_HERMETIC_ROOT AVM_HERMETIC_CWD AVM_HERMETIC_PROGRAM AVM_HERMETIC_BINDS AVM_HERMETIC_CHDIR
umount_bin=$(ls -d /nix/store/*-util-linux-*/bin/umount 2>/dev/null | head -n 1)
[ -n "$umount_bin" ] || { echo "hermetic: no util-linux umount in /nix/store" >&2; exit 3; }
mkdir -p "$root"
mount -t tmpfs tmpfs "$root"
mkdir -p "$root/nix/store" "$root/proc" "$root/dev" "$root/oldroot" "$root$(dirname "$program")"
mount --bind /nix/store "$root/nix/store"
mount -t proc proc "$root/proc"
ln -s /proc/self/fd "$root/dev/fd"
# configure/make redirect to /dev/null; a bare tmpfs root has no device nodes,
# and mknod in a userns is not portable, so bind the host's over a placeholder.
for dev in null zero; do
  if [ ! -e "$root/dev/$dev" ]; then
    touch "$root/dev/$dev"
    mount --bind "/dev/$dev" "$root/dev/$dev"
  fi
done
mkdir -p "$root$stage"
mount --bind "$stage" "$root$stage"
while IFS= read -r src && IFS= read -r dst; do
  [ -n "$src" ] || continue
  # A target inside an already-bound tree (/nix/store is mounted first) or
  # the root's own /proc exists already; touch'ing it would fail on a
  # read-only store, so only create what is missing.
  if [ ! -e "$root$dst" ]; then
    mkdir -p "$root$(dirname "$dst")"
    if [ -d "$src" ]; then mkdir -p "$root$dst"; else touch "$root$dst"; fi
  fi
  mount --bind "$src" "$root$dst"
done <<EOF
$binds
EOF
pivot_root "$root" "$root/oldroot"
"$umount_bin" -l /oldroot
cd "${chdir:-$stage}"
# The prelude itself needs the host's PATH (mount, umount, mkdir); a build's
# toolchain PATH is only for the child, so it is applied here, after the
# pivot, instead of replacing the PATH the prelude ran with.
if [ -n "${AVM_HERMETIC_PATH:-}" ]; then
  PATH=$AVM_HERMETIC_PATH
  export PATH
fi
unset AVM_HERMETIC_PATH
exec "$program" "$@"
"#;

/// The paths the hermetic root binds besides `/nix/store`, as pairs of lines
/// (`src`, `dst`) the prelude reads back: the program itself, and — when it
/// is a `#!` script — its interpreter resolved to the store path, so a script
/// still runs after the host `/bin` is gone. A resolution failure is an
/// error, not a silently degraded root.
fn hermetic_binds(program: &OsStr) -> Result<Vec<String>, RunnerError> {
    let program = Path::new(program);
    let mut binds = vec![format!("{}\n{}", program.display(), program.display())];
    let mut elf_targets: Vec<PathBuf> = vec![program.to_path_buf()];
    let mut head = [0u8; 2];
    let mut file = std::fs::File::open(program)?;
    if file.read_exact(&mut head).is_ok() && &head == b"#!" {
        let mut first = String::new();
        std::io::BufReader::new(std::fs::File::open(program)?).read_line(&mut first)?;
        if let Some(interp) = first.trim_start_matches("#!").split_whitespace().next() {
            let resolved = std::fs::canonicalize(interp)?;
            binds.push(format!("{}\n{}", resolved.display(), interp));
            elf_targets.push(resolved);
        }
    }
    if let Some(shell) = host_shell_bind() {
        if !binds.iter().any(|bind| bind == &shell) {
            binds.push(shell);
        }
    }
    if let Some(shell) = host_shell() {
        elf_targets.push(shell);
    }
    // A host-linked program (a cargo-built `cps_worker`, the host's bash) has
    // its loader and shared libraries outside `/nix/store`; bind those too, or
    // the kernel reports the missing loader as "required file not found".
    for target in elf_targets {
        elf_runtime_binds(&target, &mut binds);
    }
    Ok(binds)
}

/// The ELF facts the hermetic root needs: the `PT_INTERP` loader path and the
/// `DT_NEEDED` library names of a 64-bit little-endian executable or library.
struct Elf {
    interp: Option<String>,
    needed: Vec<String>,
}

impl Elf {
    fn parse(bytes: &[u8]) -> Option<Elf> {
        if bytes.len() < 64 || &bytes[0..4] != b"\x7fELF" || bytes[4] != 2 || bytes[5] != 1 {
            return None;
        }
        let u16_at = |o: usize| {
            bytes
                .get(o..o + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
        };
        let u32_at = |o: usize| {
            bytes
                .get(o..o + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let u64_at = |o: usize| {
            bytes
                .get(o..o + 8)
                .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
        };
        let phoff = u64_at(0x20)? as usize;
        let phentsize = u16_at(0x36)? as usize;
        let phnum = u16_at(0x38)? as usize;
        let mut interp = None;
        let mut dynamic = None;
        let mut loads: Vec<(u64, u64, u64)> = Vec::new();
        for i in 0..phnum {
            let off = phoff.checked_add(i.checked_mul(phentsize)?)?;
            let p_type = u32_at(off)?;
            let p_offset = u64_at(off + 8)?;
            let p_vaddr = u64_at(off + 16)?;
            let p_filesz = u64_at(off + 32)?;
            match p_type {
                1 => loads.push((p_vaddr, p_offset, p_filesz)),
                2 => dynamic = Some((p_offset as usize, p_filesz as usize)),
                3 => {
                    let s = bytes.get(p_offset as usize..(p_offset + p_filesz) as usize)?;
                    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                    interp = Some(String::from_utf8_lossy(&s[..end]).into_owned());
                }
                _ => {}
            }
        }
        let mut needed = Vec::new();
        if let Some((doff, dsize)) = dynamic {
            let mut strtab = None;
            let mut n = 0usize;
            while n + 16 <= dsize {
                let tag = i64::from_le_bytes(bytes[doff + n..doff + n + 8].try_into().ok()?);
                let val = u64_at(doff + n + 8)?;
                if tag == 0 {
                    break;
                }
                if tag == 5 {
                    strtab = Some(val);
                }
                n += 16;
            }
            let vaddr_to_off = |addr: u64| -> Option<usize> {
                loads.iter().find_map(|&(v, o, sz)| {
                    (addr >= v && addr < v.checked_add(sz)?).then(|| (o + (addr - v)) as usize)
                })
            };
            if let Some(strtab) = strtab.and_then(vaddr_to_off) {
                let mut n = 0usize;
                while n + 16 <= dsize {
                    let tag = i64::from_le_bytes(bytes[doff + n..doff + n + 8].try_into().ok()?);
                    let val = u64_at(doff + n + 8)?;
                    if tag == 0 {
                        break;
                    }
                    if tag == 1 {
                        let s = bytes.get(strtab + val as usize..)?;
                        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                        needed.push(String::from_utf8_lossy(&s[..end]).into_owned());
                    }
                    n += 16;
                }
            }
        }
        Some(Elf { interp, needed })
    }
}

/// Bind `program`'s ELF loader (`PT_INTERP`) and the transitive closure of its
/// `DT_NEEDED` libraries that live outside `/nix/store` (which the root already
/// carries whole). The loader keeps its own requested path so the kernel finds
/// it, and a library is bound at `/lib64/<soname>`, a directory glibc's loader
/// searches on both x86_64 and aarch64.
fn elf_runtime_binds(program: &Path, binds: &mut Vec<String>) {
    let mut dirs: Vec<PathBuf> = [
        "/lib64",
        "/usr/lib64",
        "/lib",
        "/usr/lib",
        "/lib/aarch64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/lib/x86_64-linux-gnu",
        "/usr/lib/x86_64-linux-gnu",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let mut queue: Vec<PathBuf> = vec![program.to_path_buf()];
    let mut parsed: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    while let Some(path) = queue.pop() {
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !parsed.insert(key.clone()) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&key) else {
            continue;
        };
        let Some(elf) = Elf::parse(&bytes) else {
            continue;
        };
        if let Some(interp) = elf.interp {
            if !interp.starts_with("/nix/store/") {
                if let Ok(resolved) = std::fs::canonicalize(&interp) {
                    if let Some(parent) = resolved.parent() {
                        dirs.push(parent.to_path_buf());
                    }
                    push_bind(binds, &resolved, Path::new(&interp));
                    queue.push(resolved);
                }
            }
        }
        for name in elf.needed {
            if name.contains('/') {
                let p = Path::new(&name);
                if !name.starts_with("/nix/store/") && p.is_file() {
                    if let Ok(resolved) = std::fs::canonicalize(p) {
                        push_bind(binds, &resolved, p);
                        queue.push(resolved);
                    }
                }
                continue;
            }
            let Some(found) = dirs.iter().map(|d| d.join(&name)).find(|c| c.is_file()) else {
                continue;
            };
            let Ok(resolved) = std::fs::canonicalize(&found) else {
                continue;
            };
            if resolved.starts_with("/nix/store") {
                continue;
            }
            push_bind(binds, &resolved, &Path::new("/lib64").join(&name));
            queue.push(resolved);
        }
    }
}

fn push_bind(binds: &mut Vec<String>, src: &Path, dst: &Path) {
    let line = format!("{}\n{}", src.display(), dst.display());
    if !binds.contains(&line) {
        binds.push(line);
    }
}

/// The host's `/bin/sh` bound at `/bin/sh`.
///
/// The program's own `#!` line is not the only one resolved inside the root: a
/// build is a shell running `./configure`, and the *kernel* resolves that
/// script's `#!/bin/sh` while the child is already in the pivot root, where the
/// only shell is whatever this function binds. The path stays `/bin/sh` because
/// that is what the line says; the binary is the resolved target.
///
/// Absence is not an error: the prelude itself is started as `/bin/sh`, so a
/// host without one has already failed before any root exists.
fn host_shell_bind() -> Option<String> {
    let resolved = host_shell()?;
    Some(format!("{}\n/bin/sh", resolved.display()))
}

/// The shell a hermetic root should carry at `/bin/sh`, resolved.
///
/// `sh` on the caller's `PATH` wins over `/bin/sh`, because a distribution's
/// `/bin/sh` is a dynamically linked `dash` whose loader lives in `/lib` — a
/// root that carries only `/nix/store` cannot run it, and the kernel reports
/// the missing loader as "bad interpreter: No such file or directory". The
/// shell the caller's environment names is the one the caller's `cc`, `make`
/// and `tar` were reached through, and inside a Nix shell that is a store bash
/// whose closure the root already carries. `/bin/sh` is the fallback for a
/// caller whose `PATH` has no `sh` at all.
pub fn host_shell() -> Option<PathBuf> {
    let from_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|dirs| std::env::split_paths(&dirs).collect::<Vec<_>>())
        .map(|dir| dir.join("sh"))
        .find(|candidate| candidate.is_file())
        .and_then(|found| std::fs::canonicalize(found).ok());
    from_path.or_else(|| std::fs::canonicalize("/bin/sh").ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn find_on(path: &str, name: &str) -> Option<PathBuf> {
        std::env::split_paths(OsStr::new(path))
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    }

    /// The hermetic prelude is a shell script, and a tool it names but the
    /// child `PATH` cannot find aborts the run with 127 — the status this
    /// check was added for. Every tool the prelude invokes must resolve on
    /// [`HERMETIC_PATH`] whenever the host itself has it.
    #[test]
    fn the_child_path_can_find_every_prelude_tool_the_host_has() {
        let host = std::env::var("PATH").unwrap_or_default();
        let mut checked = 0;
        for tool in ["mount", "mkdir", "ls", "pivot_root", "umount"] {
            if find_on(&host, tool).is_none() {
                continue;
            }
            checked += 1;
            assert!(
                find_on(HERMETIC_PATH, tool).is_some(),
                "the host has {tool} but HERMETIC_PATH ({HERMETIC_PATH}) cannot find it; \
                 the hermetic prelude would abort with 127"
            );
        }
        if checked == 0 {
            eprintln!(
                "SKIP (explained gap, not a pass): the host PATH holds none of the prelude tools"
            );
        }
    }

    /// The `Connect` action from §5's capability row: with no permitting
    /// policy, a builder that *has* a NetworkCap entity still cannot act
    /// — and the refusal is a genuine EPERM, before any process exists.
    #[test]
    fn missing_network_cap_connect_is_ephem() {
        // Policy grants only Execute. NetworkCap entity present — but the
        // policy does not permit Connect, so connect is denied (a
        // capability nobody granted is not a capability).
        let caps = serde_json::json!([
            { "uid": { "type": "ExecCap", "id": "exec" }, "attrs": {}, "parents": [] },
            { "uid": { "type": "NetworkCap", "id": "net" }, "attrs": {}, "parents": [] }
        ]);
        let sandbox = Sandbox::new(
            caps,
            r#"permit(principal, action, resource) when { action == Action::"Execute" };"#,
        )
        .unwrap();
        let runner = Runner::new(sandbox);

        let err = runner.authorize("Connect").unwrap_err();
        assert!(matches!(err, RunnerError::Denied(_)), "denied: {err}");
        let io = err.as_io_error();
        assert_eq!(
            io.kind(),
            std::io::ErrorKind::PermissionDenied,
            "denial must surface as EPERM"
        );
        // Bind likewise.
        assert!(matches!(
            runner.authorize("Bind").unwrap_err(),
            RunnerError::Denied(_)
        ));
        // The granted action passes.
        runner.authorize("Execute").unwrap();

        // And `run` refuses before spawning: program never executes.
        let out = runner.run(
            "Connect",
            "sh",
            &["-c".into(), "echo SHOULD_NOT_RUN".into()],
            &[],
        );
        assert!(out.is_err(), "run must refuse at the capability gate");
        let io = out.unwrap_err().as_io_error();
        assert_eq!(io.kind(), std::io::ErrorKind::PermissionDenied);
    }

    /// A permissive policy + staged inputs: the builder sees the staged
    /// file as its cwd content, with a scrubbed environment.
    #[test]
    fn permitted_builder_sees_staged_inputs() {
        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        let runner = Runner::new(sandbox);
        let out = runner
            .run(
                "Execute",
                "sh",
                &["-c".into(), "cat input.txt && printf ' CWD_OK'".into()],
                &[("input.txt", b"staged-bytes".as_slice())],
            )
            .expect("permitted builder must run");
        assert!(out.status.success(), "builder failed: {out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("staged-bytes CWD_OK"), "stdout: {stdout:?}");
    }

    /// The OS half of §5's row: a builder running in the isolated tier
    /// finds no route off-host. The child is *this test binary* running
    /// the probe test below, spawned through the runner.
    #[test]
    fn sandboxed_child_cannot_reach_outside() {
        if std::env::var_os("AVM_CHILD_NET_PROBE").is_some() {
            // ── child side: attempt an outbound connect ──
            let addr: std::net::SocketAddr = "192.0.2.1:80".parse().unwrap();
            let res = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(400));
            match res {
                Ok(_) => println!("CHILD_NET_RESULT=connected"),
                Err(e) => println!("CHILD_NET_RESULT={e}"),
            }
            std::process::exit(0);
        }

        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        let runner = Runner::new(sandbox);
        if !runner.isolation().user_net_mount_ipc {
            // Honest degradation: record it, do not fake the assertion.
            eprintln!(
                "host grants no unshare namespaces ({:?}); OS-level network \
                 isolation not demonstrated here",
                runner.isolation()
            );
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = runner
            .run_with_env(
                "Execute",
                &exe,
                &[
                    "runner::tests::sandboxed_child_cannot_reach_outside".into(),
                    "--exact".into(),
                    "--nocapture".into(),
                ],
                &[],
                &[("AVM_CHILD_NET_PROBE".to_string(), "1".to_string())],
            )
            .expect("child spawn");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "child failed: {out:?} stderr={:?}",
            out.stderr
        );
        let result = stdout
            .lines()
            .find_map(|l| l.strip_prefix("CHILD_NET_RESULT="))
            .unwrap_or_else(|| panic!("no CHILD_NET_RESULT in child stdout:\n{stdout}"));
        assert!(
            result.contains("unreachable") || result.contains("refused"),
            "in an empty netns an outbound connect must find no route, got: {result}"
        );
    }

    /// The pivot tier, measured: a hermetic child runs with `/nix/store`, its
    /// staged cwd and shell builtins, while the host's `/usr`, `/etc`, `/home`
    /// and `/tmp` are not in its root at all and `/bin` holds only the bound
    /// `/bin/sh`. On a host that grants no pivot tier this records the
    /// degradation instead of asserting it away.
    #[test]
    fn a_hermetic_child_sees_no_host_tree() {
        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        let runner = Runner::new(sandbox).hermetic(true);
        if !runner.hermetic_active() {
            eprintln!(
                "host grants no pivot tier ({:?}); hermetic root isolation not \
                 demonstrated here",
                runner.isolation()
            );
            return;
        }
        // A file in the host's /tmp: it must be invisible in the new root,
        // while the staging directory (which happens to live under /tmp) is
        // mounted there by its own path and must be visible.
        let marker =
            std::env::temp_dir().join(format!("avm-hermetic-marker-{}", std::process::id()));
        std::fs::write(&marker, b"host").unwrap();
        let script = format!(
            "for p in /usr /etc /home; do echo \"$p=[$(echo \"$p\"/*)]\"; done; \
             echo \"bin=[$(echo /bin/*)]\"; \
             echo \"marker=$(test -e {} && echo visible || echo absent)\"; \
             echo \"store=$(test -d /nix/store && echo yes)\"; \
             echo \"cwd=$(pwd)\"; \
             read -r line < input.txt; echo \"input=$line\"",
            marker.display()
        );
        let out = runner
            .run(
                "Execute",
                "/bin/sh",
                &["-c".into(), script.into()],
                &[("input.txt", b"staged-bytes".as_slice())],
            )
            .expect("permitted builder must run");
        let _ = std::fs::remove_file(&marker);
        assert!(out.status.success(), "child failed: {out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        for absent in ["/usr", "/etc", "/home"] {
            assert!(
                stdout.contains(&format!("{absent}=[{absent}/*]")),
                "{absent} must not exist in a hermetic root: {stdout}"
            );
        }
        assert!(
            stdout.contains("bin=[/bin/sh]"),
            "only the bound interpreter may live under /bin: {stdout}"
        );
        assert!(
            stdout.contains("marker=absent"),
            "the host's /tmp contents must not be visible: {stdout}"
        );
        assert!(stdout.contains("store=yes"), "{stdout}");
        assert!(stdout.contains("input=staged-bytes"), "{stdout}");
    }

    /// A `#!/bin/sh` script the child spawns must run inside the root.
    ///
    /// The program here is a bare `sh`, so the root carries the resolved
    /// store bash and nothing else that answers `/bin/sh`: without that bind
    /// the kernel cannot find the interpreter for the script the child runs and
    /// the spawn fails with "bad interpreter", which is what a host whose
    /// `/bin/sh` is not in `/nix/store` exposed in CI.
    #[test]
    fn a_hermetic_child_can_run_a_bin_sh_script() {
        let sandbox = Sandbox::new(
            serde_json::json!([]),
            "permit(principal, action, resource);",
        )
        .unwrap();
        let runner = Runner::new(sandbox).hermetic(true);
        if !runner.hermetic_active() {
            eprintln!(
                "host grants no pivot tier ({:?}); the `/bin/sh` bind is not \
                 demonstrated here",
                runner.isolation()
            );
            return;
        }
        // The script is executable before the run and *spawned by path*, so the
        // kernel, not the shell, resolves the `#!` line: the root carries no
        // `chmod` to set that bit once it exists.
        let tree = tempfile::tempdir().unwrap();
        let script = tree.path().join("greet");
        std::fs::write(&script, b"#!/bin/sh\nprintf 'SCRIPT_OK\\n'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = runner
            .run_in(
                "Execute",
                "sh",
                &["-c".into(), "./greet".into()],
                tree.path(),
                &[],
            )
            .expect("permitted builder must run");
        assert!(
            out.status.success(),
            "a `#!/bin/sh` script must run in the root: {out:?}"
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("SCRIPT_OK"), "stdout: {stdout:?}");
    }
}
