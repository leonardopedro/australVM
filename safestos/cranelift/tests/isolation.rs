//! PLAN_lfi.md L7: one address space per module.
//!
//! These tests call the isolation entry directly with ordinary C-ABI functions
//! instead of CPS fixtures, because the boundary they measure is the fork, the
//! shared arena and the error path — the module's own code is the subject of
//! `tests/module_tests.rs`.
//!
//! One binary of its own: installing an arena is process-global (see
//! `tests/arena.rs`), and the crash/timeout cases fork children that share this
//! process's arena mappings.

use std::time::{Duration, Instant};

use austral_cranelift_bridge::{cps, isolation};

fn write_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn write_str(buf: &mut Vec<u8>, s: &str) {
    write_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

/// A v1 CPS image with one function returning a constant — the smallest module
/// the exec'd worker can compile for itself.
fn cps_return_const(value: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07);
    body.push(0x01);
    body.extend_from_slice(&value.to_le_bytes());
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331);
    write_u32(&mut buf, 1);
    write_str(&mut buf, "run");
    write_u32(&mut buf, 0);
    buf.push(0);
    write_u32(&mut buf, body.len() as u32);
    buf.extend_from_slice(&body);
    buf
}

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn arena() -> (u64, usize) {
    let base = cps::install_shared_arena(64 * 1024).expect("install a shared arena");
    let (base, len, _) = cps::arena_state(base).expect("installed");
    (base, len)
}

/// A write from the child lands in the host's mapping: the arena is
/// `MAP_SHARED`, so the module's heap survives the boundary even though its
/// address space does not.
extern "C" fn write_at(addr: i64) -> i64 {
    unsafe { *(addr as *mut i64) = 0x1122_3344_5566_7788 };
    7
}

/// The child runs in its own page table: a fault it causes is reported as a
/// signal by the parent, which is still alive to report anything at all.
#[test]
fn a_fault_in_the_module_does_not_reach_the_host() {
    let _guard = serial();
    let (base, len) = arena();
    let error = isolation::call(
        1, // not code: jumping here faults in the child only
        base,
        len,
        0,
        &[],
        1_000,
        Duration::from_secs(5),
    )
    .expect_err("a faulting entry cannot return a result");
    assert!(
        error.contains("signal") && error.starts_with("LFI-7002"),
        "{error}"
    );
}

/// The child's writes to the arena are visible to the parent, and the result
/// comes back over the pipe.
#[test]
fn the_shared_arena_carries_the_childs_writes_back() {
    let _guard = serial();
    let (base, len) = arena();
    let (result, _used) = isolation::call(
        write_at as *const () as usize,
        base,
        len,
        0,
        &[base as i64],
        1_000,
        Duration::from_secs(5),
    )
    .expect("the child returns its result");
    assert_eq!(result, 7);
    assert_eq!(unsafe { *(base as *const i64) }, 0x1122_3344_5566_7788);
}

extern "C" fn sleep_ms(ms: i64) -> i64 {
    std::thread::sleep(Duration::from_millis(ms as u64));
    0
}

/// A module that outlives its wall-clock budget is SIGKILLed and reported;
/// the parent does not block past the budget.
#[test]
fn a_module_that_outlives_its_budget_is_killed() {
    let _guard = serial();
    let (base, len) = arena();
    let started = Instant::now();
    let error = isolation::call(
        sleep_ms as *const () as usize,
        base,
        len,
        0,
        &[10_000],
        1_000,
        Duration::from_millis(150),
    )
    .expect_err("a sleeping entry cannot return a result");
    assert!(error.starts_with("LFI-7002"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the budget, not the module, decides when the call ends"
    );
}

/// L7's exec'd worker: the module runs in a process that inherited nothing of
/// this one, re-compiles its own CPS and maps the same arena memfd.
#[test]
fn an_exec_worker_runs_in_a_fresh_image() {
    let _guard = serial();
    // The worker is a sibling cargo binary; without this the call would fail
    // closed (LFI-7003), which the next test covers.
    std::env::set_var("AUSTRALVM_CPS_WORKER", env!("CARGO_BIN_EXE_cps_worker"));
    let base = cps::install_shared_arena(64 * 1024).expect("install a shared arena");
    let (base, len, used) = cps::arena_state(base).expect("installed");
    // A guest pointer stored in the arena before the call: the worker must see
    // it, which is what makes the memfd handoff worth its cost.
    unsafe { *(base as *mut i64) = 0x5151 };
    let cps = cps_return_const(42);
    let (result, reached) = isolation::call_exec(
        isolation::WorkerImage {
            cps: &cps,
            entry: "run",
        },
        base,
        len,
        used,
        &[],
        10_000,
        Duration::from_secs(20),
    )
    .unwrap_or_else(|e| panic!("the worker must return a result: {e}"));
    assert_eq!(result, 42);
    assert_eq!(reached, used, "this entry allocates nothing");
    assert_eq!(unsafe { *(base as *const i64) }, 0x5151);
    std::env::remove_var("AUSTRALVM_CPS_WORKER");
}

/// The optional OS sandbox is additive to L7: the worker re-execs itself under
/// the userns/netns/seccomp/Landlock profile and still maps the shared arena
/// memfd, reads the CPS memfd and writes the result pipe across the exec.
#[test]
fn an_exec_worker_can_run_through_the_os_sandbox() {
    let _guard = serial();
    if !austral_cranelift_bridge::sandbox::supported() {
        eprintln!(
            "SKIP (explained gap, not a pass): this host grants no unprivileged user namespace"
        );
        return;
    }
    std::env::set_var("AUSTRALVM_CPS_WORKER", env!("CARGO_BIN_EXE_cps_worker"));
    std::env::set_var("AUSTRALVM_CPS_WORKER_OS_SANDBOX", "1");
    let base = cps::install_shared_arena(64 * 1024).expect("install a shared arena");
    let (base, len, used) = cps::arena_state(base).expect("installed");
    let cps = cps_return_const(77);
    let (result, reached) = isolation::call_exec(
        isolation::WorkerImage {
            cps: &cps,
            entry: "run",
        },
        base,
        len,
        used,
        &[],
        10_000,
        Duration::from_secs(20),
    )
    .unwrap_or_else(|e| panic!("the OS-sandboxed worker must return a result: {e}"));
    assert_eq!(result, 77);
    assert_eq!(reached, used, "this entry allocates nothing");
    std::env::remove_var("AUSTRALVM_CPS_WORKER");
    std::env::remove_var("AUSTRALVM_CPS_WORKER_OS_SANDBOX");
}

/// The optional VM/hypervisor wrapper is additive to L7: `call_exec` passes
/// `--vm-sandbox WRAPPER` and the worker runs through the wrapper while the
/// shared arena memfd, CPS memfd and result pipe survive the handoff.
#[test]
fn an_exec_worker_can_run_through_the_vm_wrapper() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = serial();
    let wrapper = std::env::temp_dir().join(format!("avm-vm-wrap-{}.sh", std::process::id()));
    std::fs::write(&wrapper, "#!/bin/sh\nexec \"$@\"\n").expect("write wrapper");
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
        .expect("chmod wrapper");
    std::env::set_var("AUSTRALVM_CPS_WORKER", env!("CARGO_BIN_EXE_cps_worker"));
    std::env::set_var("AUSTRALVM_CPS_WORKER_VM_WRAPPER", &wrapper);
    let base = cps::install_shared_arena(64 * 1024).expect("install a shared arena");
    let (base, len, used) = cps::arena_state(base).expect("installed");
    let cps = cps_return_const(78);
    let (result, reached) = isolation::call_exec(
        isolation::WorkerImage {
            cps: &cps,
            entry: "run",
        },
        base,
        len,
        used,
        &[],
        10_000,
        Duration::from_secs(20),
    )
    .unwrap_or_else(|e| panic!("the VM-wrapped worker must return a result: {e}"));
    assert_eq!(result, 78);
    assert_eq!(reached, used, "this entry allocates nothing");
    std::env::remove_var("AUSTRALVM_CPS_WORKER");
    std::env::remove_var("AUSTRALVM_CPS_WORKER_VM_WRAPPER");
    let _ = std::fs::remove_file(&wrapper);
}

/// Without a worker binary the isolated mode refuses instead of quietly running
/// the module in the host's address space.
#[test]
fn an_exec_worker_that_is_missing_is_refused() {
    let _guard = serial();
    std::env::set_var("AUSTRALVM_CPS_WORKER", "/nonexistent/cps_worker");
    let base = cps::install_shared_arena(64 * 1024).expect("install a shared arena");
    let (base, len, used) = cps::arena_state(base).expect("installed");
    let error = isolation::call_exec(
        isolation::WorkerImage {
            cps: &cps_return_const(1),
            entry: "run",
        },
        base,
        len,
        used,
        &[],
        1_000,
        Duration::from_secs(5),
    )
    .expect_err("a missing worker cannot run anything");
    assert!(error.starts_with("LFI-7003"), "{error}");
    std::env::remove_var("AUSTRALVM_CPS_WORKER");
}

/// Neighbour modules are not reachable from the running module: the child
/// unmaps every other arena's span before the entry runs. A neighbour's arena
/// written after the unmapping stays untouched by the call's address space.
#[test]
fn a_neighbour_arena_is_unmapped_in_the_child() {
    extern "C" fn read_at(addr: i64) -> i64 {
        // Reading a guard or unmapped page faults in the child; the host's
        // copy of the neighbour arena is what must survive.
        unsafe { *(addr as *const i64) }
    }

    let _guard = serial();
    let (base, len) = arena();
    let neighbour = cps::install_shared_arena(64 * 1024).expect("second module arena");
    unsafe { *(neighbour as *mut i64) = 99 };
    // Make the first arena active again for the isolation child's own span.
    assert!(cps::set_active_arena(base));

    // Reading the neighbour from the child's address space faults there.
    let error = isolation::call(
        read_at as *const () as usize,
        base,
        len,
        0,
        &[neighbour as i64],
        1_000,
        Duration::from_secs(5),
    )
    .expect_err("the neighbour's pages are not mapped in the child");
    assert!(error.starts_with("LFI-7002"), "{error}");
    // The host's own mapping was never touched.
    assert_eq!(unsafe { *(neighbour as *const i64) }, 99);
}
