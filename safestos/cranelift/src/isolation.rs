//! PLAN_lfi.md L7: one address space per module.
//!
//! L6 gives every module its own arena, but the arenas of a hosted run still
//! share one page table: a module that *computed* a neighbour's base and stayed
//! inside its own clamp would reach it. This module closes that by running an
//! entry in a child with its own address space:
//!
//! * the arena is installed `MAP_SHARED|MAP_ANONYMOUS` (the isolation compile
//!   path), so the child's heap writes are still visible to the host;
//! * the parent collects every other arena's guard-inclusive span *before*
//!   `fork`, and the child `munmap`s them, so no neighbour's pages are
//!   reachable from the module that is running;
//! * the child starts from the module's real bump pointer and reports the one
//!   it reached, which the parent publishes, so allocation state survives the
//!   boundary;
//! * the child writes `(result, used)` to a pipe and `_exit`s; a parent that
//!   does not get that word back reports the child's signal or exit status,
//!   and a child that outlives the wall-clock budget is SIGKILLed
//!   (`LFI-7002`) instead of holding the host.
//!
//! What this does and does not buy: the child cannot *write* the host's memory
//! (copy-on-write) or another module's arena (unmapped), and a fault in the
//! module kills the child rather than the host. It still inherits a read-only
//! copy-on-write view of the host image until it performs an `exec`, so this is
//! not yet a clean minimal address space; the persistent-worker stage is what
//! removes the remaining read access.
//!
//! The child deliberately takes no lock after `fork`: another thread may have
//! held any of this process's locks at that moment, and the only safe work is
//! what [`crate::cps::enter_child_no_locks`] does — install a local arena,
//! arm fuel, call, `write`, `_exit`.

use std::io;
use std::time::Duration;

use crate::cps;

/// The worker binary's fixed descriptor numbers. The parent `dup2`s the CPS
/// memfd, the arena memfd and the result pipe onto these just before `exec`,
/// so the child needs no path to any of them and inherits nothing else.
pub const WORKER_CPS_FD: libc::c_int = 3;
pub const WORKER_ARENA_FD: libc::c_int = 4;
pub const WORKER_RESULT_FD: libc::c_int = 5;

/// Where the exec'd worker lives: `AUSTRALVM_CPS_WORKER` when set, else a
/// sibling of this executable, else its `../../` (the cargo `deps` layout).
/// Returning `None` makes the call a refusal — an `isolate = "process"`
/// module never silently falls back to running in the host's address space.
pub fn worker_path() -> Option<std::path::PathBuf> {
    const NAME: &str = "cps_worker";
    if let Some(path) = std::env::var_os("AUSTRALVM_CPS_WORKER") {
        let path = std::path::PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let first = exe.parent()?;
    // The repo-root `austral` binary: `make bridge` leaves the worker in the
    // bridge's release directory, next to the `.so` it links.
    let built = first.join("safestos/cranelift/target/release").join(NAME);
    if built.is_file() {
        return Some(built);
    }
    // A cargo test binary lives in `target/debug/deps`; the workers sit two
    // levels up. Plain `cargo run` puts them directly beside the executable.
    let mut dir = first;
    for _ in 0..3 {
        let candidate = dir.join(NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = dir.parent()?;
    }
    None
}

/// Wall-clock budget for one isolated entry. A fuel-meter bug is what this
/// backstop exists for (L2 bounds iterations, not time).
pub const DEFAULT_ISOLATION_BUDGET: Duration = Duration::from_secs(30);

fn describe_status(status: libc::c_int) -> String {
    if libc::WIFSIGNALED(status) {
        format!(
            "LFI-7002: isolated module died with signal {}",
            libc::WTERMSIG(status)
        )
    } else if libc::WIFEXITED(status) {
        format!(
            "LFI-7003: isolated module exited with status {} before returning a result",
            libc::WEXITSTATUS(status)
        )
    } else {
        "LFI-7003: isolated module returned no result".to_string()
    }
}

/// How a worker that produced no result is reported to the caller.
///
/// A process killed by a signal has no `ExitStatus::code()`, and reading that
/// absence as `-1` printed a status no process can exit with: a module that
/// aborted under `isolate = "process"` (SIGABRT from a fuel budget, or a Rust
/// runtime abort) reached the host as "exited with status -1", which reads as
/// an exit code and hides the signal that actually killed it.
fn describe_worker_status(status: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (status.signal(), status.code()) {
        (Some(signal), _) => format!(
            "LFI-7003: the isolated worker was killed by signal {signal} before returning a result"
        ),
        (None, Some(code)) => format!(
            "LFI-7003: the isolated worker exited with status {code} before returning a result"
        ),
        (None, None) => "LFI-7003: the isolated worker returned no result".to_string(),
    }
}

fn wait_for(pid: libc::pid_t) -> libc::c_int {
    let mut status: libc::c_int = 0;
    loop {
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        if rc >= 0 {
            return status;
        }
        if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return status;
        }
    }
}

/// The module image an exec'd worker compiles for itself: its CPS bytes and the
/// entry to run. Both cross by descriptor, so they are one argument — a call
/// site cannot pair one module's CPS with another module's entrypoint.
#[derive(Clone, Copy)]
pub struct WorkerImage<'a> {
    pub cps: &'a [u8],
    pub entry: &'a str,
}

/// Read up to `buffer.len()` bytes from `fd`, retrying only a read the signal
/// handler interrupted before any byte arrived. The count is what actually
/// arrived; the caller decides whether that is the whole word it needs.
fn read_result(fd: libc::c_int, buffer: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buffer.len() {
        let n = unsafe {
            libc::read(
                fd,
                buffer[got..].as_mut_ptr().cast::<libc::c_void>(),
                buffer.len() - got,
            )
        };
        if n > 0 {
            got += n as usize;
        } else if n == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            break;
        }
    }
    got
}

fn kill_and_reap(pid: libc::pid_t) {
    unsafe { libc::kill(pid, libc::SIGKILL) };
    let _ = wait_for(pid);
}

/// Run one entry in an exec'd worker: a fresh image that maps only the arena's
/// memfd, compiles the module's CPS for itself and writes `(result, used)` back.
///
/// This is the rung [`call`] stops short of. A forked child still holds a
/// copy-on-write *read* view of the host image; a process that `exec`s the
/// worker has no mapping of the host at all, so there is nothing for a module
/// to read, mistime or speculate over except its own arena and code.
///
/// Everything crosses by descriptor: the CPS bytes, the arena memfd and the
/// result pipe are `dup2`ed onto [`WORKER_CPS_FD`], [`WORKER_ARENA_FD`] and
/// [`WORKER_RESULT_FD`] in the child, so the worker needs no filesystem path.
/// An absent worker or an arena that is not shared is refused (`LFI-7003` /
/// `LFI-7004`) rather than silently run in-process.
pub fn call_exec(
    image: WorkerImage<'_>,
    base: u64,
    len: usize,
    used: usize,
    args: &[i64],
    fuel: usize,
    budget: Duration,
) -> Result<(i64, usize), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let (cps, entry) = (image.cps, image.entry);
    let worker = worker_path().ok_or_else(|| {
        "LFI-7003: [limits] isolate = \"process\" needs the exec'd worker (cps_worker); \
         set AUSTRALVM_CPS_WORKER or build it with `cargo build --bins`"
            .to_string()
    })?;
    let (arena_fd, arena_len) = cps::arena_shared_fd(base).ok_or_else(|| {
        format!("LFI-7004: arena {base:#x} is not memfd-backed, so no worker can map it")
    })?;
    if arena_len < len {
        return Err(format!(
            "LFI-7004: arena {base:#x} is {arena_len} bytes but the caller expects {len}"
        ));
    }

    let cps_fd = write_memfd(c"avm-cps", cps)?;
    let mut pipe = [0 as libc::c_int; 2];
    if unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        let error = io::Error::last_os_error();
        unsafe { libc::close(cps_fd) };
        return Err(format!(
            "LFI-7001: cannot create the worker's result pipe: {error}"
        ));
    }
    let (result_r, result_w) = (pipe[0], pipe[1]);

    let mut command = Command::new(&worker);
    command
        .arg("--base")
        .arg(base.to_string())
        .arg("--len")
        .arg(len.to_string())
        .arg("--used")
        .arg(used.to_string())
        .arg("--entry")
        .arg(entry)
        .arg("--fuel")
        .arg(fuel.to_string());
    // Optional OS defense-in-depth: the worker wraps itself in the userns /
    // netns / seccomp / Landlock profile before compiling the CPS. Off by
    // default because the parent's `isolate = "process"` already gives a fresh
    // address space, and an older kernel may not grant the extra layers.
    if std::env::var("AUSTRALVM_CPS_WORKER_OS_SANDBOX")
        .ok()
        .as_deref()
        == Some("1")
    {
        command.arg("--os-sandbox");
    }
    // Optional VM/hypervisor defense-in-depth: the worker runs through the
    // operator's launcher command, which must preserve descriptors 0..5.
    if let Ok(wrapper) = std::env::var("AUSTRALVM_CPS_WORKER_VM_WRAPPER") {
        if !wrapper.is_empty() {
            command.arg("--vm-sandbox").arg(wrapper);
        }
    }
    for arg in args {
        command.arg("--arg").arg(arg.to_string());
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    // Only these three descriptors survive the exec; everything else the host
    // holds stays the host's. All three sources were created `*_CLOEXEC`, so
    // the destination has to be a *copy* to lose that flag; two things make
    // the obvious `dup2` loop wrong. `dup2(from, to)` returns without touching
    // anything when `from == to`, leaving the destination CLOEXEC, so a memfd
    // that already sits on fd 3 (the host had nothing else open) was closed by
    // `execve` and the worker aborted on a descriptor the loader had reused
    // (LFI-7003). And a copy onto 3/4/5 may close a number another source is
    // still waiting on, so the order of a direct loop could not be right for
    // every placement. Stage the three aside first, then place them: the
    // staged copies are never in 3..=5, so no copy can clobber a source.
    const STAGED_FIRST: libc::c_int = 10;
    unsafe {
        command.pre_exec(move || {
            let mut staged = [0 as libc::c_int; 3];
            for (slot, from) in staged.iter_mut().zip([cps_fd, arena_fd, result_w]) {
                let copy = libc::fcntl(from, libc::F_DUPFD, STAGED_FIRST);
                if copy < 0 {
                    return Err(io::Error::last_os_error());
                }
                *slot = copy;
            }
            for (from, to) in
                staged
                    .into_iter()
                    .zip([WORKER_CPS_FD, WORKER_ARENA_FD, WORKER_RESULT_FD])
            {
                if libc::dup2(from, to) < 0 {
                    return Err(io::Error::last_os_error());
                }
                // `dup2` cleared CLOEXEC on `to`; the aside copy has no job.
                libc::close(from);
            }
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            unsafe {
                libc::close(cps_fd);
                libc::close(result_r);
                libc::close(result_w);
            }
            return Err(format!("LFI-7003: cannot start {}: {e}", worker.display()));
        }
    };
    unsafe {
        libc::close(cps_fd);
        libc::close(result_w);
    }

    let timeout = budget.as_millis().min(i32::MAX as u128) as libc::c_int;
    let mut pollfd = libc::pollfd {
        fd: result_r,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = loop {
        let rc = unsafe { libc::poll(&mut pollfd, 1, timeout) };
        if rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        break rc;
    };
    if ready == 0 {
        let _ = child.kill();
        let _ = child.wait();
        unsafe { libc::close(result_r) };
        return Err(format!(
            "LFI-7002: isolated worker exceeded its {} ms wall-clock budget",
            budget.as_millis()
        ));
    }
    if ready < 0 {
        let error = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        unsafe { libc::close(result_r) };
        return Err(format!(
            "LFI-7001: waiting for the isolated worker failed: {error}"
        ));
    }

    let mut buffer = [0u8; 16];
    let got = read_result(result_r, &mut buffer);
    let status = child
        .wait()
        .map_err(|e| format!("LFI-7001: cannot reap the worker: {e}"))?;
    unsafe { libc::close(result_r) };

    if got != buffer.len() {
        return Err(describe_worker_status(&status));
    }
    let result = i64::from_ne_bytes(buffer[..8].try_into().expect("8 bytes"));
    let child_used = u64::from_ne_bytes(buffer[8..].try_into().expect("8 bytes")) as usize;
    cps::set_arena_used(base, child_used);
    Ok((result, child_used))
}

/// A memfd holding `bytes`, for the worker to read its CPS from.
fn write_memfd(name: &std::ffi::CStr, bytes: &[u8]) -> Result<libc::c_int, String> {
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(format!(
            "LFI-7001: cannot create a memfd: {}",
            io::Error::last_os_error()
        ));
    }
    let mut written = 0;
    while written < bytes.len() {
        let n = unsafe {
            libc::write(
                fd,
                bytes[written..].as_ptr().cast::<libc::c_void>(),
                bytes.len() - written,
            )
        };
        if n <= 0 {
            let error = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(format!("LFI-7001: cannot write the CPS memfd: {error}"));
        }
        written += n as usize;
    }
    if unsafe { libc::lseek(fd, 0, libc::SEEK_SET) } != 0 {
        let error = io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(format!("LFI-7001: cannot rewind the CPS memfd: {error}"));
    }
    Ok(fd)
}

/// Run `ptr` with `args` in a fresh address space.
///
/// `base`, `len` and `used` describe the module's installed arena; the caller
/// reads them with [`cps::arena_state`]. Returns the entry's result and the
/// bump pointer the run reached (already published to the parent's arena).
pub fn call(
    ptr: usize,
    base: u64,
    len: usize,
    used: usize,
    args: &[i64],
    fuel: usize,
    budget: Duration,
) -> Result<(i64, usize), String> {
    let mut pipe = [0 as libc::c_int; 2];
    if unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(format!(
            "LFI-7001: cannot create the isolation pipe: {}",
            io::Error::last_os_error()
        ));
    }
    // Every other arena's span, gathered here: `arena_mappings` takes the
    // registry lock, which the child must not need after `fork`.
    let others: Vec<(u64, usize)> = cps::arena_mappings()
        .into_iter()
        .filter(|(start, span)| {
            // Keep the module's own span mapped; drop every other one.
            !(base != 0 && *start <= base && base < *start + *span as u64)
        })
        .collect();

    let pid = unsafe { libc::fork() };
    if pid < 0 {
        let error = io::Error::last_os_error();
        unsafe {
            libc::close(pipe[0]);
            libc::close(pipe[1]);
        }
        return Err(format!("LFI-7001: cannot fork an isolated module: {error}"));
    }
    if pid == 0 {
        // Child: only allocation-free, lock-free work from here on.
        unsafe { libc::close(pipe[0]) };
        for (start, span) in &others {
            unsafe { libc::munmap(*start as *mut libc::c_void, *span) };
        }
        let (result, child_used) = cps::enter_child_no_locks(base, len, used, ptr, args, fuel);
        let payload = [result as u64, child_used as u64];
        let bytes = unsafe {
            std::slice::from_raw_parts(
                payload.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&payload),
            )
        };
        let mut written = 0;
        while written < bytes.len() {
            let n = unsafe {
                libc::write(
                    pipe[1],
                    bytes[written..].as_ptr().cast::<libc::c_void>(),
                    bytes.len() - written,
                )
            };
            if n <= 0 {
                break;
            }
            written += n as usize;
        }
        unsafe { libc::_exit(0) };
    }

    // Parent.
    unsafe { libc::close(pipe[1]) };
    let timeout = budget.as_millis().min(i32::MAX as u128) as libc::c_int;
    let mut pollfd = libc::pollfd {
        fd: pipe[0],
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = loop {
        let rc = unsafe { libc::poll(&mut pollfd, 1, timeout) };
        if rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        break rc;
    };
    if ready == 0 {
        kill_and_reap(pid);
        unsafe { libc::close(pipe[0]) };
        return Err(format!(
            "LFI-7002: isolated module exceeded its {} ms wall-clock budget",
            budget.as_millis()
        ));
    }
    if ready < 0 {
        let error = io::Error::last_os_error();
        kill_and_reap(pid);
        unsafe { libc::close(pipe[0]) };
        return Err(format!(
            "LFI-7001: waiting for the isolated module failed: {error}"
        ));
    }

    let mut buffer = [0u8; 16];
    let got = read_result(pipe[0], &mut buffer);
    let status = wait_for(pid);
    unsafe { libc::close(pipe[0]) };

    if got != buffer.len() {
        return Err(describe_status(status));
    }
    let result = i64::from_ne_bytes(buffer[..8].try_into().expect("8 bytes"));
    let child_used = u64::from_ne_bytes(buffer[8..].try_into().expect("8 bytes")) as usize;
    if base != 0 {
        cps::set_arena_used(base, child_used);
    }
    Ok((result, child_used))
}

#[cfg(test)]
mod tests {
    use super::describe_worker_status;
    use std::os::unix::process::ExitStatusExt;

    /// A wait status is not an exit code: a process the kernel killed with a
    /// signal has none. Reading that absence as `-1` described a status no
    /// process can exit with, which is how an abort reached the host as
    /// `status -1` instead of `SIGABRT`.
    ///
    /// The status is taken from a child the kernel really killed, not built
    /// with `ExitStatus::from_raw`: a hand-made status is the same guess the
    /// formatter makes, so it agreed with a wrong decoding as readily as a
    /// right one.
    #[test]
    fn a_signalled_worker_names_its_signal_not_a_status() {
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg("kill -ABRT $$")
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn a shell that kills itself");
        let status = child.wait().expect("reap the killed shell");
        let signal = libc::SIGABRT;
        // Guard the premise: a shell that exited normally would make the
        // assertions below measure the exit-code branch instead.
        assert_eq!(
            status.signal(),
            Some(signal),
            "{status:?} was not signalled"
        );
        assert_eq!(status.code(), None, "a signalled status has no code");

        let message = describe_worker_status(&status);
        assert!(
            message.contains(&format!("killed by signal {signal}")),
            "{message}"
        );
        assert!(!message.contains("-1"), "{message}");
    }

    #[test]
    fn a_worker_that_refused_keeps_its_exit_status() {
        let message = describe_worker_status(&std::process::ExitStatus::from_raw(71 << 8));
        assert!(message.contains("exited with status 71"), "{message}");
    }
}
