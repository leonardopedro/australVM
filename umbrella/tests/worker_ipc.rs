//! U23 — the worker binary over a real process boundary.
//!
//! The frame unit tests in `src/worker.rs` exercise the codec and the loop
//! in-process. This suite starts `umbrella_worker` as a child in its own
//! process group, speaks the protocol over its stdin/stdout, and measures what
//! only the process boundary can show: a reply arrives, a frame minted for
//! another instance makes the worker exit non-zero instead of answering, an
//! oversized header is refused before its payload, and closing stdin is a clean
//! shutdown (exit 0), not a failure.
//!
//! Every read is bounded by `recv_timeout`; a stuck worker is killed as a
//! process group so the suite cannot hang on it.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use umbrella::worker::{
    call, call_with, decode, encode, Frame, Kind, WorkerError, HEADER_LEN, MAX_PAYLOAD,
};

const INSTANCE: u64 = 0x51ee_7a11;

/// A scratch directory holding one shell script fixture.
fn script(name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let path = dir.join("worker.sh");
    std::fs::write(&path, body).expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod script");
    path
}

fn spawn(instance: u64) -> Child {
    spawn_with(instance, &[])
}

fn spawn_with(instance: u64, extra: &[&std::ffi::OsStr]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_umbrella_worker"))
        .arg("--instance")
        .arg(instance.to_string())
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own group, so a stuck child and anything it spawned die together.
        .process_group(0)
        .spawn()
        .expect("spawn umbrella_worker")
}

fn kill_group(child: &Child) {
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
}

/// Read frames continuously on a thread so every wait can be bounded; the
/// receiver yields `Err` once the stream ends or turns invalid.
fn frame_stream(mut stdout: ChildStdout, instance: u64) -> Receiver<Result<Frame, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        let mut header = [0u8; HEADER_LEN];
        if let Err(e) = stdout.read_exact(&mut header) {
            let _ = tx.send(Err(format!("read header: {e}")));
            return;
        }
        let declared = u32::from_le_bytes([header[16], header[17], header[18], header[19]]) as usize;
        if declared > MAX_PAYLOAD {
            let _ = tx.send(Err("header above the frame limit".to_string()));
            return;
        }
        let mut body = vec![0u8; HEADER_LEN + declared];
        body[..HEADER_LEN].copy_from_slice(&header);
        if let Err(e) = stdout.read_exact(&mut body[HEADER_LEN..]) {
            let _ = tx.send(Err(format!("read payload: {e}")));
            return;
        }
        match decode(&body, instance) {
            Ok((frame, _)) => {
                if tx.send(Ok(frame)).is_err() {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Err(e.to_string()));
                return;
            }
        }
    });
    rx
}

fn send(child: &mut Child, kind: Kind, instance: u64, payload: &[u8]) {
    let stdin = child.stdin.as_mut().expect("child stdin");
    stdin
        .write_all(&encode(kind, instance, payload))
        .expect("write frame");
    stdin.flush().expect("flush frame");
}

fn next(rx: &Receiver<Result<Frame, String>>, what: &str) -> Frame {
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(frame)) => frame,
        Ok(Err(e)) => panic!("{what}: stream failed: {e}"),
        Err(e) => panic!("{what}: no reply within 5 s ({e})"),
    }
}

#[test]
fn the_worker_answers_requests_and_shuts_down_cleanly_when_stdin_closes() {
    let mut child = spawn(INSTANCE);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);

    send(&mut child, Kind::Request, INSTANCE, b"status");
    let status = next(&rx, "status");
    assert_eq!(status.kind, Kind::Response);
    assert_eq!(status.instance, INSTANCE);
    assert_eq!(status.payload, b"ok");

    send(&mut child, Kind::Request, INSTANCE, b"echo:hello");
    assert_eq!(next(&rx, "echo").payload, b"hello");

    send(&mut child, Kind::Heartbeat, INSTANCE, b"");
    let beat = next(&rx, "heartbeat");
    assert_eq!(beat.kind, Kind::Heartbeat);
    assert!(beat.payload.is_empty());

    // A request the handler refuses is still a response; the worker stays up.
    send(&mut child, Kind::Request, INSTANCE, b"nonsense");
    let refused = next(&rx, "refusal");
    assert!(
        refused.payload.starts_with(b"refused: "),
        "{:?}",
        refused.payload
    );
    send(&mut child, Kind::Request, INSTANCE, b"status");
    assert_eq!(next(&rx, "status after refusal").payload, b"ok");

    drop(child.stdin.take());
    let status = child.wait().expect("wait");
    assert!(status.success(), "clean EOF must exit 0, got {status:?}");
}

#[test]
fn the_os_sandbox_option_runs_the_worker_under_the_sandbox() {
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!("[gap] --os-sandbox needs unprivileged user namespaces on this host");
        return;
    }
    let mut child = spawn_with(INSTANCE, &[std::ffi::OsStr::new("--os-sandbox")]);
    let stdout = child.stdout.take().expect("stdout");
    let mut stderr = child.stderr.take().expect("stderr");
    let rx = frame_stream(stdout, INSTANCE);

    send(&mut child, Kind::Request, INSTANCE, b"status");
    assert_eq!(next(&rx, "sandboxed status").payload, b"ok");
    send(&mut child, Kind::Request, INSTANCE, b"echo:inside");
    assert_eq!(next(&rx, "sandboxed echo").payload, b"inside");

    drop(child.stdin.take());
    let status = child.wait().expect("wait");
    assert!(status.success(), "clean EOF must exit 0, got {status:?}");
    let mut diagnostics = String::new();
    stderr.read_to_string(&mut diagnostics).expect("read stderr");
    assert!(
        diagnostics.contains("sandbox=os"),
        "stderr was {diagnostics:?}"
    );
}

#[test]
fn the_vm_sandbox_option_refuses_when_the_wrapper_is_missing() {
    let extra: [&std::ffi::OsStr; 2] = [
        std::ffi::OsStr::new("--vm-sandbox"),
        std::ffi::OsStr::new("/definitely/not/a/vm-launcher"),
    ];
    let child = spawn_with(INSTANCE, &extra);
    let output = child.wait_with_output().expect("wait");
    assert!(!output.status.success(), "a missing wrapper must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--vm-sandbox cannot start the hypervisor wrapper"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn the_vm_sandbox_option_runs_the_worker_through_the_wrapper() {
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-vm-wrapper",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let marker = dir.join("marker.txt");
    let body = format!(
        "#!/bin/sh\n{{\n  printf 'active=%s\\n' \"$AVM_VM_SANDBOX_ACTIVE\"\n  for arg in \"$@\"; do printf 'arg=%s\\n' \"$arg\"; done\n}} > '{}'\nexec \"$@\"\n",
        marker.display()
    );
    let wrapper = script(&format!("{}-vm-wrapper", std::process::id()), &body);
    let extra: [&std::ffi::OsStr; 2] = [
        std::ffi::OsStr::new("--vm-sandbox"),
        wrapper.as_os_str(),
    ];
    let mut child = spawn_with(INSTANCE, &extra);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"status");
    assert_eq!(next(&rx, "status").payload, b"ok");
    drop(child.stdin.take());
    let status = child.wait().expect("wait");
    assert!(status.success(), "wrapped worker must exit 0, got {status:?}");

    let recorded = std::fs::read_to_string(&marker).expect("wrapper marker");
    assert!(recorded.contains("active=1"), "wrapper saw: {recorded}");
    assert!(recorded.contains("arg=--instance"), "wrapper saw: {recorded}");
    assert!(!recorded.contains("arg=--vm-sandbox"), "wrapper saw: {recorded}");
}

#[test]
fn a_frame_for_another_instance_makes_the_worker_exit_without_answering() {
    let mut child = spawn(INSTANCE + 1);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE + 1);

    send(&mut child, Kind::Request, INSTANCE, b"status");
    // The worker refuses before dispatch, so the stream ends with no frame.
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Err(_)) | Err(_) => {}
        Ok(Ok(frame)) => panic!("a foreign frame was answered: {frame:?}"),
    }
    let status = child.wait().expect("wait");
    assert!(!status.success(), "foreign frame must not exit 0");
}

#[test]
fn an_oversized_header_is_refused_before_its_payload() {
    let mut child = spawn(INSTANCE);
    // Build a header declaring more than the bound and do not send a payload:
    // the refusal must come from the header alone.
    let mut header = encode(Kind::Request, INSTANCE, b"");
    header[16..20].copy_from_slice(&((MAX_PAYLOAD + 1) as u32).to_le_bytes());
    let stdin = child.stdin.as_mut().expect("stdin");
    stdin.write_all(&header).expect("write header");
    stdin.flush().expect("flush");
    let status = child.wait().expect("wait");
    assert!(!status.success(), "oversized header must not exit 0");
}

#[test]
fn the_parent_call_returns_the_reply_and_reaps_the_worker() {
    let reply = call(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        INSTANCE,
        b"echo:hey",
        Duration::from_secs(10),
    )
    .expect("call");
    assert_eq!(reply.kind, Kind::Response);
    assert_eq!(reply.instance, INSTANCE);
    assert_eq!(reply.payload, b"hey");
}

#[test]
fn the_parent_call_times_out_and_kills_a_silent_worker() {
    let silent = script("silent", "#!/bin/sh\nsleep 30\n");
    let start = std::time::Instant::now();
    match call(&silent, INSTANCE, b"status", Duration::from_millis(300)) {
        Err(WorkerError::Timeout { waited, entered }) => {
            assert_eq!(waited, Duration::from_millis(300));
            assert!(!entered, "a worker that never replies never entered a generation");
        }
        other => panic!("a silent worker returned {other:?}"),
    }
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the deadline must not be extended by the killed child: {:?}",
        start.elapsed()
    );
}

#[test]
fn the_parent_call_reports_a_worker_that_exits_without_replying() {
    let crashing = script("crash", "#!/bin/sh\necho boom >&2\nexit 7\n");
    match call(&crashing, INSTANCE, b"status", Duration::from_secs(10)) {
        Err(WorkerError::Exit {
            code,
            entered,
            stderr,
        }) => {
            assert_eq!(code, Some(7));
            assert!(!entered);
            assert!(stderr.contains("boom"), "stderr was {stderr:?}");
        }
        other => panic!("a crashing worker returned {other:?}"),
    }
}

/// The minimal CPS `entry` returning `value` as an Int64 literal, written by
/// hand in the bridge's documented magic-1 layout (the same shape
/// `umbrella/tests/entry.rs` uses for its fake front end).
fn cps_returning(entry: &str, value: i64) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x43505331u32.to_le_bytes()); // magic v1
    buf.extend_from_slice(&1u32.to_le_bytes()); // one function
    buf.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    buf.extend_from_slice(entry.as_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // no parameters
    buf.push(0x01); // Int64 return (the strict entry path's admitted type)
    buf.extend_from_slice(&10u32.to_le_bytes()); // body length
    buf.push(0x07); // Return
    buf.push(0x01); // Int_lit
    buf.extend_from_slice(&value.to_le_bytes());
    buf
}

#[test]
fn the_worker_loads_one_generation_and_serves_invoke() {
    let dir = std::env::temp_dir().join(format!("umbrella-worker-{}-generation", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch");
    let cps = dir.join("module.cps");
    std::fs::write(&cps, cps_returning("compute", 42)).expect("write cps");
    let cps_arg = cps.as_os_str();
    let entry = std::ffi::OsStr::new("compute");
    let mut child = spawn_with(INSTANCE, &[
        std::ffi::OsStr::new("--cps"),
        cps_arg,
        std::ffi::OsStr::new("--entry"),
        entry,
    ]);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);

    send(&mut child, Kind::Request, INSTANCE, b"invoke");
    let reply = next(&rx, "invoke");
    assert_eq!(reply.kind, Kind::Response);
    assert_eq!(reply.payload, b"42", "the JIT entry returned its literal");

    // The generation is loaded once: a second invoke is the same entry, not a
    // reload, and the instance identity is unchanged.
    send(&mut child, Kind::Request, INSTANCE, b"invoke");
    assert_eq!(next(&rx, "second invoke").payload, b"42");

    drop(child.stdin.take());
    let status = child.wait().expect("wait");
    assert!(status.success(), "clean EOF after a loaded generation exits 0");
}

#[test]
fn invoke_without_a_generation_is_refused_and_the_worker_stays_up() {
    let mut child = spawn(INSTANCE);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"invoke");
    let refused = next(&rx, "invoke without cps");
    assert!(
        refused.payload.starts_with(b"refused: ")
            && String::from_utf8_lossy(&refused.payload).contains("no generation loaded"),
        "{:?}",
        refused.payload
    );
    send(&mut child, Kind::Request, INSTANCE, b"status");
    assert_eq!(next(&rx, "status").payload, b"ok");
    drop(child.stdin.take());
    assert!(child.wait().expect("wait").success());
}

fn cps_module(entry: &str, body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&0x43505331u32.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    buf.extend_from_slice(entry.as_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.push(0x01); // Int64
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(body);
    buf
}

fn lit(value: i64) -> Vec<u8> {
    let mut out = vec![0x01];
    out.extend_from_slice(&value.to_le_bytes());
    out
}

/// `while (1) {}` then `return 0`: a native infinite loop with no calls.
fn infinite_loop_body() -> Vec<u8> {
    let mut body = vec![0x09];
    body.extend(lit(1)); // condition is the constant 1
    body.extend_from_slice(&0u32.to_le_bytes()); // empty body
    body.push(0x07);
    body.extend(lit(0));
    body
}

/// `return i64::MIN - 1`: the trapping subtract must abort, not wrap.
fn overflow_body() -> Vec<u8> {
    let mut body = vec![0x07, 0x06];
    body.extend(lit(i64::MIN));
    body.extend(lit(1));
    body
}

/// `return *0`: a null dereference, which is a SIGSEGV in the worker.
fn null_deref_body() -> Vec<u8> {
    let mut body = vec![0x07, 0x20];
    body.extend(lit(0));
    body
}

fn staged(cps: &[u8], name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let path = dir.join("module.cps");
    std::fs::write(&path, cps).expect("write cps");
    path
}

fn invoke(program: &std::path::Path, cps: &std::path::Path, deadline: Duration) -> Result<Frame, WorkerError> {
    call_with(
        program,
        INSTANCE,
        &[
            std::ffi::OsString::from("--cps"),
            cps.as_os_str().to_owned(),
            std::ffi::OsString::from("--entry"),
            std::ffi::OsString::from("compute"),
        ],
        b"invoke",
        deadline,
    )
}

#[test]
fn a_native_infinite_loop_is_a_deadline_not_a_hang() {
    let cps = staged(&cps_module("compute", &infinite_loop_body()), "loop");
    let start = std::time::Instant::now();
    match invoke(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        &cps,
        Duration::from_millis(300),
    ) {
        Err(WorkerError::Timeout { waited, entered }) => {
            assert_eq!(waited, Duration::from_millis(300));
            assert!(entered, "the loop was running native code when the deadline fired");
        }
        other => panic!("an infinite loop returned {other:?}"),
    }
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the parent must not wait on the loop: {:?}",
        start.elapsed()
    );
}

#[test]
fn a_trapping_subtract_aborts_the_worker_without_a_reply() {
    let cps = staged(&cps_module("compute", &overflow_body()), "overflow");
    let start = std::time::Instant::now();
    match invoke(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        &cps,
        Duration::from_secs(10),
    ) {
        Err(WorkerError::Exit { code, entered, .. }) => {
            assert_eq!(code, None, "an abort is a signal, not an exit code");
            assert!(entered, "the abort happened inside the generation");
        }
        other => panic!("an overflow returned {other:?}"),
    }
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_null_dereference_is_a_worker_fault_not_a_result() {
    let cps = staged(&cps_module("compute", &null_deref_body()), "null");
    match invoke(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        &cps,
        Duration::from_secs(10),
    ) {
        Err(WorkerError::Exit { code, entered, .. }) => {
            assert_eq!(code, None, "a SIGSEGV is a signal, not an exit code");
            assert!(entered, "the fault happened inside the generation");
        }
        other => panic!("a null dereference returned {other:?}"),
    }
}

#[test]
fn the_worker_reports_the_generation_identity_it_loaded() {
    let bytes = cps_returning("compute", 7);
    let cps = staged(&bytes, "identity");
    let mut child = spawn_with(INSTANCE, &[
        std::ffi::OsStr::new("--cps"),
        cps.as_os_str(),
        std::ffi::OsStr::new("--entry"),
        std::ffi::OsStr::new("compute"),
    ]);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"generation");
    let reply = next(&rx, "generation");
    let text = String::from_utf8(reply.payload.clone()).expect("utf8");
    let expected = bridge_fingerprint(&bytes);
    assert_eq!(expected.len(), 64, "the bridge digest is sha256 hex");
    assert_eq!(
        text,
        format!("entry=compute cps={expected} provider=none adapters=none"),
        "the worker must name the generation the bridge compiled"
    );
    // A second module has a different digest, so the identity is about the
    // bytes and not merely about having loaded something.
    assert_ne!(expected, bridge_fingerprint(&cps_returning("compute", 8)));
    drop(child.stdin.take());
    assert!(child.wait().expect("wait").success());

    // Without a generation the worker says so, rather than reporting a stale
    // identity.
    let mut child = spawn(INSTANCE);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"generation");
    assert_eq!(next(&rx, "generation without cps").payload, b"none");
    drop(child.stdin.take());
    assert!(child.wait().expect("wait").success());
}

#[test]
fn the_generation_identity_names_adapter_digests_and_invoke_if_refuses_a_mismatch() {
    let adapter = adapter_fixture(
        "identity",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_adapter_probe() -> i64 { 7 }\n",
    );
    let adapter_sha = umbrella::trust::sha256_file(&adapter).expect("hash adapter");
    let bytes = cps_module("compute", &call_body("rs_adapter_probe"));
    let cps = staged(&bytes, "identity-adapter");
    let manifest = grant_manifest(&cps, &["rs_adapter_probe"]);
    let mut child = spawn_with(
        INSTANCE,
        &[
            std::ffi::OsStr::new("--cps"),
            cps.as_os_str(),
            std::ffi::OsStr::new("--entry"),
            std::ffi::OsStr::new("compute"),
            std::ffi::OsStr::new("--manifest"),
            manifest.as_os_str(),
            std::ffi::OsStr::new("--adapter"),
            adapter.as_os_str(),
            std::ffi::OsStr::new("--adapter-exports"),
            std::ffi::OsStr::new("rs_adapter_probe"),
        ],
    );
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"generation");
    let identity = String::from_utf8(next(&rx, "generation").payload).expect("utf8");
    let expected = format!(
        "entry=compute cps={} provider=none adapters={adapter_sha}",
        bridge_fingerprint(&bytes)
    );
    assert_eq!(
        identity, expected,
        "the identity must name the mapped adapter's digest"
    );

    // A request for a different identity is refused before native code runs.
    let wrong = format!(
        "invoke-if entry=compute cps={} provider=none adapters={adapter_sha}",
        "0".repeat(64)
    );
    send(&mut child, Kind::Request, INSTANCE, wrong.as_bytes());
    let refused = next(&rx, "mismatched invoke-if");
    assert!(
        refused.payload.starts_with(b"refused: ")
            && String::from_utf8_lossy(&refused.payload)
                .contains("generation identity mismatch"),
        "{:?}",
        refused.payload
    );

    // The admitted identity runs, and only it entered the generation.
    let right = umbrella::worker::invoke_if_request(&identity);
    send(&mut child, Kind::Request, INSTANCE, &right);
    assert_eq!(next(&rx, "matching invoke-if").payload, b"7");

    drop(child.stdin.take());
    let status = child.wait().expect("wait");
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    assert!(status.success(), "clean EOF should exit 0: {stderr}");
    assert_eq!(
        stderr
            .lines()
            .filter(|line| *line == umbrella::worker::ENTERED_MARKER)
            .count(),
        1,
        "only the matching request may enter the generation: {stderr}"
    );
}

fn bridge_fingerprint(bytes: &[u8]) -> String {
    use std::ffi::CStr;
    let ptr = unsafe {
        austral_cranelift_bridge::fingerprint::austral_cps_fingerprint(
            bytes.as_ptr(),
            bytes.len(),
        )
    };
    assert!(!ptr.is_null(), "the bridge refused to hash the fixture");
    let hex = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    austral_cranelift_bridge::cranelift_free_string(ptr);
    hex
}

#[test]
fn a_generation_that_never_loads_is_a_failure_before_any_effect() {
    // The worker exits while loading, so the parent can tell this from a fault
    // inside the generation: `entered` is false, and a caller may retry.
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-missing",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let missing = dir.join("does-not-exist.cps");
    match invoke(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        &missing,
        Duration::from_secs(10),
    ) {
        Err(WorkerError::Exit {
            code,
            entered,
            stderr,
        }) => {
            assert_eq!(code, Some(1), "a load failure is an exit code");
            assert!(!entered, "nothing was executed, so no effect was applied");
            assert!(stderr.contains("does-not-exist.cps"), "stderr was {stderr:?}");
        }
        other => panic!("a missing generation returned {other:?}"),
    }
}

/// Compile a cdylib fixture with `rustc`. Its `.init_array` constructor runs
/// at `dlopen`, which is what makes an initializer observable through the
/// worker's own load path rather than through a test-only shortcut.
fn adapter_fixture(name: &str, source: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-adapter-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let src = dir.join("lib.rs");
    std::fs::write(&src, source).expect("write adapter source");
    let out = dir.join(format!("lib{name}.so"));
    let output = Command::new("rustc")
        .arg("--crate-type=cdylib")
        .arg("--edition=2021")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("spawn rustc for the adapter fixture");
    assert!(
        output.status.success(),
        "adapter rustc: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

#[test]
fn an_adapter_initializer_runs_in_the_worker_before_serving() {
    // The positive control for `--adapter`: the marker can only exist if the
    // worker itself mapped the library and ran its constructor.
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-adapter-marker",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let marker = dir.join("initializer.marker");
    let _ = std::fs::remove_file(&marker);
    let source = format!(
        r#"
use std::io::Write;

extern "C" fn init() {{
    let mut file = std::fs::File::create(r"{}").expect("marker file");
    let _ = file.write_all(b"adapter initializer ran");
}}

#[used]
#[link_section = ".init_array"]
static INIT: extern "C" fn() = init;

#[no_mangle]
pub extern "C" fn rs_adapter_probe() -> i64 {{ 1 }}
"#,
        marker.display()
    );
    let adapter = adapter_fixture("marker", &source);
    let mut child = spawn_with(
        INSTANCE,
        &[
            std::ffi::OsStr::new("--adapter"),
            adapter.as_os_str(),
        ],
    );
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"status");
    assert_eq!(next(&rx, "status after adapter load").payload, b"ok");
    assert!(
        marker.exists(),
        "the worker must run the adapter's .init_array initializer when it maps it"
    );
    drop(child.stdin.take());
    assert!(child.wait().expect("wait").success());
}

#[test]
fn a_blocking_adapter_initializer_is_a_bounded_timeout_before_any_effect() {
    // A cdylib whose constructor never returns hangs inside `dlopen`, before
    // the generation is loaded: the marker was never written, so this is a
    // failure *before* any effect rather than a stuck generation.
    let source = r#"
extern "C" fn init() {
    loop {
        std::hint::spin_loop();
    }
}

#[used]
#[link_section = ".init_array"]
static INIT: extern "C" fn() = init;

#[no_mangle]
pub extern "C" fn rs_adapter_probe() -> i64 { 1 }
"#;
    let adapter = adapter_fixture("hang", source);
    let start = std::time::Instant::now();
    match call_with(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        INSTANCE,
        &[
            std::ffi::OsString::from("--adapter"),
            adapter.as_os_str().to_owned(),
        ],
        b"status",
        Duration::from_millis(300),
    ) {
        Err(WorkerError::Timeout { waited, entered }) => {
            assert_eq!(waited, Duration::from_millis(300));
            assert!(
                !entered,
                "the initializer hung before a generation existed, so no effect was applied"
            );
        }
        other => panic!("a blocking initializer returned {other:?}"),
    }
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the parent must not wait on a blocking initializer: {:?}",
        start.elapsed()
    );
}

#[test]
fn an_unmappable_adapter_fails_before_serving() {
    let dir = std::env::temp_dir().join(format!(
        "umbrella-worker-{}-adapter-missing",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let missing = dir.join("libabsent.so");
    match call_with(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        INSTANCE,
        &[
            std::ffi::OsString::from("--adapter"),
            missing.as_os_str().to_owned(),
        ],
        b"status",
        Duration::from_secs(10),
    ) {
        Err(WorkerError::Exit {
            code,
            entered,
            stderr,
        }) => {
            assert_eq!(code, Some(1), "a load failure is an exit code");
            assert!(!entered, "nothing was executed, so no effect was applied");
            assert!(
                stderr.contains("mapping adapter") && stderr.contains("libabsent.so"),
                "stderr was {stderr:?}"
            );
        }
        other => panic!("an unmappable adapter returned {other:?}"),
    }
}

/// `return <callee>()`: a tail call with no arguments, which is how a lowered
/// module names `rs_<name>__adapter` or a word-native `rs_*` export.
fn call_body(callee: &str) -> Vec<u8> {
    let mut body = vec![0x07, 0x04]; // Return, App
    body.extend_from_slice(&(callee.len() as u32).to_le_bytes());
    body.extend_from_slice(callee.as_bytes());
    body.extend_from_slice(&0u32.to_le_bytes());
    body
}

/// A grant manifest beside `cps`, naming `grants` under a fixed module name.
fn grant_manifest(cps: &std::path::Path, grants: &[&str]) -> std::path::PathBuf {
    let path = cps.with_file_name("module.toml");
    let list: Vec<String> = grants.iter().map(|g| format!("\"{g}\"")).collect();
    std::fs::write(
        &path,
        format!(
            "[module]\nname = \"WorkerExact\"\n\n[grants]\nkernel = [{}]\n",
            list.join(", ")
        ),
    )
    .expect("write manifest");
    path
}

/// The exact-address half of `--adapter`. Both fixtures export the same name;
/// the decoy is mapped first, so an unregistered import resolves to it through
/// global scope. With `--adapter-exports` the worker must bind the generation to
/// the real image's address instead, which is a different answer from the same
/// CPS and the same mappings.
#[test]
fn adapter_exports_are_registered_by_exact_address_not_global_scope() {
    let decoy = adapter_fixture(
        "decoy",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_adapter_probe() -> i64 { 99 }\n",
    );
    let real = adapter_fixture(
        "real",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_adapter_probe() -> i64 { 7 }\n",
    );
    let cps = staged(
        &cps_module("compute", &call_body("rs_adapter_probe")),
        "exact-address",
    );
    let manifest = grant_manifest(&cps, &["rs_adapter_probe"]);
    let run = |exports: bool| -> Vec<u8> {
        let mut args = vec![
            std::ffi::OsString::from("--cps"),
            cps.as_os_str().to_owned(),
            std::ffi::OsString::from("--entry"),
            std::ffi::OsString::from("compute"),
            std::ffi::OsString::from("--manifest"),
            manifest.as_os_str().to_owned(),
            std::ffi::OsString::from("--adapter"),
            decoy.as_os_str().to_owned(),
            std::ffi::OsString::from("--adapter"),
            real.as_os_str().to_owned(),
        ];
        if exports {
            args.push(std::ffi::OsString::from("--adapter-exports"));
            args.push(std::ffi::OsString::from("rs_adapter_probe"));
        }
        let refs: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_os_str()).collect();
        let mut child = spawn_with(INSTANCE, &refs);
        let stdout = child.stdout.take().expect("stdout");
        let rx = frame_stream(stdout, INSTANCE);
        send(&mut child, Kind::Request, INSTANCE, b"invoke");
        let payload = next(&rx, "invoke with adapters").payload;
        drop(child.stdin.take());
        let status = child.wait().expect("wait");
        assert!(status.success(), "a mapped export must still serve: {status:?}");
        payload
    };
    assert_eq!(
        run(false),
        b"99",
        "without registration the first global mapping answers, so the control is real"
    );
    assert_eq!(
        run(true),
        b"7",
        "`--adapter-exports` must bind the JIT import to the named image's address"
    );
}

#[test]
fn an_adapter_export_the_image_does_not_export_fails_before_serving() {
    let adapter = adapter_fixture(
        "absent",
        "#[no_mangle]\n\
         pub extern \"C\" fn rs_present() -> i64 { 1 }\n",
    );
    match call_with(
        std::path::Path::new(env!("CARGO_BIN_EXE_umbrella_worker")),
        INSTANCE,
        &[
            std::ffi::OsString::from("--adapter"),
            adapter.as_os_str().to_owned(),
            std::ffi::OsString::from("--adapter-exports"),
            std::ffi::OsString::from("rs_absent"),
        ],
        b"status",
        Duration::from_secs(10),
    ) {
        Err(WorkerError::Exit {
            code,
            entered,
            stderr,
        }) => {
            assert_eq!(code, Some(1), "a missing export is an exit code");
            assert!(!entered, "nothing was executed, so no effect was applied");
            assert!(
                stderr.contains("does not export `rs_absent`"),
                "stderr was {stderr:?}"
            );
        }
        other => panic!("an absent export returned {other:?}"),
    }
}

#[test]
fn stop_helpers_do_not_leak_a_worker() {
    // A worker that never receives stdin EOF is killed by the suite's own
    // group kill; this case keeps that path exercised rather than assumed.
    let mut child = spawn(INSTANCE);
    let stdout = child.stdout.take().expect("stdout");
    let rx = frame_stream(stdout, INSTANCE);
    send(&mut child, Kind::Request, INSTANCE, b"status");
    assert_eq!(next(&rx, "status").payload, b"ok");
    kill_group(&child);
    let _ = child.wait();
}
