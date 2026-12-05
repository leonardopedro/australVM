//! U06 (bounded start) — run a child under a deadline, in its own process
//! group, and reap everything this process owns.
//!
//! The prototype spawned the stock front-end with `Command::output()`: no
//! deadline, and no way to stop a child that hangs. `Command::output` also
//! reads the pipes to EOF, which is fine, but a timeout has to come from
//! somewhere — and once there is one, the child must die *with its
//! descendants*, because the compiler and the Cargo build both spawn helpers.
//!
//! What this module guarantees:
//!
//! * stdout and stderr are drained concurrently (two reader threads), so a
//!   noisy child cannot fill a pipe and deadlock;
//! * the child runs in its own process group, so a timeout kills the group
//!   (`kill(-pgid, SIGKILL)`), not just the leader;
//! * every exit is reported distinctly: an exit code and a terminating signal
//!   are different outcomes, and both carry the captured output;
//! * the child is always reaped before `run` returns, timeout or not.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Per-stream capture cap (U06b). A noisy child is drained to the end of the
/// pipe — so it can never block on a full pipe — but only this many bytes are
/// retained. `Outcome` says when a stream was cut, so a truncated failure
/// message can never read as the whole one.
pub const CAPTURE_LIMIT: usize = 8 * 1024 * 1024;
/// How long the parent waits for a pipe to reach EOF after the child exited.
/// A grandchild that inherited the pipe keeps it open; after this grace the
/// process group is killed and the captured prefix is returned instead of
/// blocking `run` forever.
const PIPE_GRACE: Duration = Duration::from_secs(1);

/// Environment variables a build child may inherit (U06b). Everything else is
/// dropped, so a tool cannot be steered by an unrelated variable this process
/// happened to carry. Dynamic-loader variables are deliberately absent: these
/// children consume files, they do not map this process's libraries.
pub const CHILD_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "USER",
    "LOGNAME",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "RUSTC",
    "RUSTDOC",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_TARGET_DIR",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// Whether a child may inherit `name`. Public so the rule can be tested
/// without mutating this process's environment: a loader variable such as
/// `LD_PRELOAD` or `LD_LIBRARY_PATH` is refused here, which is what keeps an
/// ambient preload from reaching `cargo`, the front-end or `rustc`.
pub fn inherited(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .map(|name| CHILD_ENV_ALLOWLIST.contains(&name))
        .unwrap_or(false)
}

/// Replace the child's inherited environment with the allowlist above.
pub fn isolate_env(command: &mut Command) {
    command.env_clear();
    for (name, value) in std::env::vars_os() {
        if inherited(&name) {
            command.env(name, value);
        }
    }
}

/// How a child terminated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
}

/// The child's captured result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub exit: Exit,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The deadline fired and the child's process group was killed.
    pub timed_out: bool,
    /// The stream exceeded [`CAPTURE_LIMIT`]; the retained bytes are a prefix.
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChildError {
    Spawn(String),
    Io(String),
}

impl std::fmt::Display for ChildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChildError::Spawn(e) => write!(f, "cannot spawn child: {e}"),
            ChildError::Io(e) => write!(f, "child I/O failed: {e}"),
        }
    }
}

/// Shared capture for one stream: the retained prefix, whether it was cut, and
/// a completion signal. The reader keeps consuming after the cap so the child
/// never blocks on a full pipe; the bytes past the cap are discarded.
struct Capture {
    bytes: Arc<Mutex<Vec<u8>>>,
    truncated: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
}

fn drain(mut pipe: impl Read + Send + 'static) -> Capture {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let truncated = Arc::new(AtomicBool::new(false));
    let (tx, done) = mpsc::channel();
    let shared = Arc::clone(&bytes);
    let cut = Arc::clone(&truncated);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let mut buf = match shared.lock() {
                        Ok(buf) => buf,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    let room = CAPTURE_LIMIT.saturating_sub(buf.len());
                    let keep = room.min(n);
                    buf.extend_from_slice(&chunk[..keep]);
                    if keep < n {
                        cut.store(true, Ordering::Relaxed);
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(());
    });
    Capture {
        bytes,
        truncated,
        done,
    }
}

impl Capture {
    /// Wait for EOF, bounded by `grace`. On timeout the caller kills the
    /// process group and the retained prefix is returned, so a grandchild
    /// holding the pipe cannot wedge the parent.
    fn finish(self, grace: Duration) -> (Vec<u8>, bool) {
        let _ = self.done.recv_timeout(grace);
        let bytes = match self.bytes.lock() {
            Ok(buf) => buf.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        (bytes, self.truncated.load(Ordering::Relaxed))
    }
}

/// Run `command` with a deadline, returning its exit and both streams.
///
/// The command is configured here, not by the caller: `process_group(0)` puts
/// it (and its descendants) in a fresh group, and both pipes are captured.
pub fn run(mut command: Command, limit: Duration) -> Result<Outcome, ChildError> {
    use std::os::unix::process::CommandExt;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command
        .spawn()
        .map_err(|e| ChildError::Spawn(e.to_string()))?;
    let pid = child.id() as i32;
    let out_rx = drain(
        child
            .stdout
            .take()
            .ok_or_else(|| ChildError::Io("no stdout pipe".into()))?,
    );
    let err_rx = drain(
        child
            .stderr
            .take()
            .ok_or_else(|| ChildError::Io("no stderr pipe".into()))?,
    );

    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                // Reap rather than leak, even when the wait itself failed.
                let _ = kill_group(pid);
                let _ = child.wait();
                return Err(ChildError::Io(e.to_string()));
            }
        }
        if started.elapsed() >= limit {
            timed_out = true;
            kill_group(pid)?;
            break child.wait().map_err(|e| ChildError::Io(e.to_string()))?;
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    // The child is reaped, but a surviving grandchild can still hold either
    // pipe open. Wait a bounded grace, then kill the group and take the
    // captured prefix; `run` must return even if the pipe never reaches EOF.
    let (stdout, stdout_truncated) = out_rx.finish(PIPE_GRACE);
    let (stderr, stderr_truncated) = err_rx.finish(PIPE_GRACE);
    // Nothing else in this group should outlive the leader. Killing again is
    // harmless when the group is already gone.
    let _ = kill_group(pid);

    use std::os::unix::process::ExitStatusExt;
    let exit = match status.code() {
        Some(code) => Exit::Code(code),
        None => Exit::Signal(status.signal().unwrap_or(0)),
    };
    Ok(Outcome {
        exit,
        stdout,
        stderr,
        timed_out,
        stdout_truncated,
        stderr_truncated,
    })
}

fn kill_group(pid: i32) -> Result<(), ChildError> {
    // Negative pid = the whole process group the child leads. `kill` returns
    // ESRCH when the group is already gone, which is not an error here.
    let rc = unsafe { libc::kill(-pid, libc::SIGKILL) };
    if rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(ChildError::Io(format!(
            "cannot kill process group {pid}: {}",
            std::io::Error::last_os_error()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::process::Command;

    /// The tampering variables U25's item 3 names never reach a child. This is
    /// a predicate test rather than an environment mutation, so it cannot race
    /// another test in the same process.
    #[test]
    fn loader_and_run_variables_are_not_inherited_but_build_inputs_are() {
        for refused in [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "LD_AUDIT",
            "AUSTRAL_BIN",
            "UMBRELLA_ADAPTER_RT_RLIB",
            "CARGO_BUILD_TARGET",
            "RUSTC_WRAPPER",
        ] {
            assert!(!inherited(OsStr::new(refused)), "{refused} must be dropped");
        }
        for allowed in ["PATH", "HOME", "TMPDIR", "RUSTFLAGS", "CARGO_HOME"] {
            assert!(inherited(OsStr::new(allowed)), "{allowed} must be inherited");
        }
    }

    /// Write straight to a file descriptor: libtest's output capture sits in
    /// `print!`, so a helper that used it would be buffered until its test
    /// ended — and these helpers are killed before they end.
    fn write_fd(fd: i32, bytes: &[u8]) {
        let mut written = 0;
        while written < bytes.len() {
            let rc = unsafe {
                libc::write(
                    fd,
                    bytes[written..].as_ptr() as *const libc::c_void,
                    bytes.len() - written,
                )
            };
            if rc <= 0 {
                return;
            }
            written += rc as usize;
        }
    }

    /// Re-exec this test binary as a helper. `AVM_CHILD_MODE` selects behavior;
    /// without it the helper runs one selected test and exits.
    #[test]
    fn child_helper() {
        let Ok(mode) = std::env::var("AVM_CHILD_MODE") else {
            return;
        };
        match mode.as_str() {
            "noisy" => {
                let chunk = "x".repeat(4096);
                for _ in 0..256 {
                    write_fd(1, chunk.as_bytes());
                    write_fd(2, chunk.as_bytes());
                }
            }
            "hang" => std::thread::sleep(Duration::from_secs(60)),
            "grandchild" => {
                let gc = Command::new("sleep")
                    .arg("60")
                    .spawn()
                    .expect("spawn grandchild");
                write_fd(1, format!("grandchild={}\n", gc.id()).as_bytes());
                std::thread::sleep(Duration::from_secs(60));
            }
            // Exit immediately, leaving a grandchild that inherited both pipes:
            // the leader is reaped while the pipe stays open.
            "pipe_orphan" => {
                let gc = Command::new("sleep")
                    .arg("60")
                    .spawn()
                    .expect("spawn orphan");
                write_fd(1, format!("orphan={}\n", gc.id()).as_bytes());
            }
            "flood" => {
                let chunk = "y".repeat(16 * 1024);
                let total = CAPTURE_LIMIT + 16 * 1024;
                let mut written = 0;
                while written < total {
                    write_fd(1, chunk.as_bytes());
                    written += chunk.len();
                }
            }
            "exit3" => std::process::exit(3),
            "abort" => std::process::abort(),
            other => panic!("unknown helper mode {other}"),
        }
    }

    fn helper(mode: &str) -> Command {
        let mut cmd = Command::new(std::env::current_exe().expect("current exe"));
        cmd.arg("--exact")
            .arg("process::tests::child_helper")
            .arg("--nocapture")
            .env("AVM_CHILD_MODE", mode)
            // Keep the helper's own harness quiet.
            .env("RUST_TEST_THREADS", "1");
        cmd
    }

    #[test]
    fn a_noisy_child_cannot_deadlock_the_pipes() {
        let outcome = run(helper("noisy"), Duration::from_secs(30)).expect("run");
        assert_eq!(outcome.exit, Exit::Code(0));
        assert!(!outcome.timed_out);
        // The helper's own test harness writes its banner first; everything it
        // wrote itself is on top of that, and nothing may be truncated.
        assert!(outcome.stdout.len() >= 4096 * 256, "stdout truncated");
        assert!(outcome.stderr.len() >= 4096 * 256, "stderr truncated");
    }

    #[test]
    fn a_hanging_child_is_killed_at_the_deadline_and_reaped() {
        let started = Instant::now();
        let outcome = run(helper("hang"), Duration::from_millis(300)).expect("run");
        let elapsed = started.elapsed();
        assert!(outcome.timed_out, "the deadline must fire");
        assert_eq!(outcome.exit, Exit::Signal(libc::SIGKILL));
        assert!(
            elapsed < Duration::from_secs(10),
            "the deadline is parent-controlled, took {elapsed:?}"
        );
    }

    #[test]
    fn the_whole_process_group_dies_with_the_leader() {
        let outcome = run(helper("grandchild"), Duration::from_millis(500)).expect("run");
        assert!(outcome.timed_out);
        let text = String::from_utf8_lossy(&outcome.stdout);
        // The helper's harness writes the test name without a newline before
        // the test runs, so the marker is not at a line start.
        let pid: i32 = text
            .split("grandchild=")
            .nth(1)
            .unwrap_or_else(|| panic!("helper must print its grandchild pid; stdout: {text:?}"))
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("")
            .parse()
            .unwrap_or_else(|_| panic!("unreadable grandchild pid; stdout: {text:?}"));
        // The grandchild was killed with the group, so its /proc entry is gone
        // (or at worst a zombie owned by init, not a live sleeper).
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit(')')
            .next()
            .and_then(|s| s.trim().chars().next());
        assert!(
            state.is_none() || state == Some('Z'),
            "grandchild {pid} is still running: {stat}"
        );
        let _ = std::fs::read_to_string(format!("/proc/{pid}/stat"));
    }

    #[test]
    fn exit_codes_and_signals_are_distinct_outcomes() {
        let code = run(helper("exit3"), Duration::from_secs(30)).expect("run");
        assert_eq!(code.exit, Exit::Code(3));
        assert!(!code.timed_out);
        let signalled = run(helper("abort"), Duration::from_secs(30)).expect("run");
        assert_eq!(signalled.exit, Exit::Signal(libc::SIGABRT));
        assert_ne!(code.exit, signalled.exit);
    }

    #[test]
    fn an_orphan_holding_the_pipe_cannot_wedge_the_parent() {
        let started = Instant::now();
        let outcome = run(helper("pipe_orphan"), Duration::from_secs(30)).expect("run");
        assert_eq!(outcome.exit, Exit::Code(0));
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "a surviving grandchild must not hold `run` past the grace, took {:?}",
            started.elapsed()
        );
        let text = String::from_utf8_lossy(&outcome.stdout);
        let pid: i32 = text
            .split("orphan=")
            .nth(1)
            .unwrap_or_else(|| panic!("helper must print its orphan pid; stdout: {text:?}"))
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("")
            .parse()
            .unwrap_or_else(|_| panic!("unreadable orphan pid; stdout: {text:?}"));
        // The group was killed rather than left running behind the parent. A
        // SIGKILL is delivered asynchronously, so poll briefly for the process
        // to leave the run queue instead of sampling once.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let state = stat
                .rsplit(')')
                .next()
                .and_then(|s| s.trim().chars().next());
            if state.is_none() || state == Some('Z') {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the orphan is still running after the kill: {stat}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_flooding_child_is_cut_at_the_capture_limit() {
        let outcome = run(helper("flood"), Duration::from_secs(30)).expect("run");
        assert_eq!(outcome.exit, Exit::Code(0));
        assert!(outcome.stdout_truncated, "the cap must be reported");
        assert_eq!(outcome.stdout.len(), CAPTURE_LIMIT, "capture must be bounded");
        assert!(!outcome.stderr_truncated);
    }

    #[test]
    fn a_missing_program_is_a_spawn_error() {
        let mut cmd = Command::new("/nonexistent/definitely-not-a-program");
        cmd.arg("x");
        let err = run(cmd, Duration::from_secs(1)).unwrap_err();
        assert!(matches!(err, ChildError::Spawn(_)), "{err}");
    }
}
