//! PLAN_lfi.md L6: the hosted arena.
//!
//! One binary of its own, because installing an arena is a process-global
//! fact: it sets the sandbox region and reroutes `au_alloc`, so a test that
//! installs one would change what every other test in the same binary sees
//! (and `cps_tests` asserts that *no* region refuses the checked intrinsics).
//! Here the whole binary is about the arena, so that is the subject, not a
//! side effect.
//!
//! The end-to-end shape — a checked hosted module whose spans land inside the
//! arena — is `tests/distributed_io.rs`: it loads a CPS compiled with
//! `--lfi-sandbox` and asserts the file content the capability wrote, which a
//! clamped-out-of-region span could not produce.

use austral_cranelift_bridge::cps;

/// Installing an arena makes it the calling thread's active one. The arena
/// registry and the sandbox region are still process-wide, so tests that
/// install or allocate take turns; a thread's active choice is its own.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The arena is the module's heap: `au_alloc`/`au_calloc` hand out addresses
/// inside it, `au_free` accepts them without returning them to the system
/// allocator, and the region the checked load clamps against is the same one.
#[test]
fn the_arena_is_the_module_heap() {
    let _guard = serial();
    let base = cps::install_arena(64 * 1024).expect("reserve an arena");
    assert_ne!(base, 0, "an installed arena has a real base");
    assert_eq!(
        cps::arena_size(),
        Some(64 * 1024),
        "the size is rounded to a page, not below the request"
    );

    let before = cps::arena_used().expect("installed");
    let ptr = austral_cranelift_bridge::au_alloc(32);
    assert!(!ptr.is_null());
    assert!(
        cps::arena_owns(ptr as u64),
        "an allocation with an arena installed must be inside it: {ptr:?}"
    );
    let after = cps::arena_used().expect("installed");
    assert!(
        after >= before + 32 && after <= before + 32 + 15,
        "a 32-byte allocation advances the bump pointer by 32 plus alignment ({before} -> {after})"
    );

    // `au_calloc` keeps its zeroing contract on arena memory.
    let zeroed = austral_cranelift_bridge::au_calloc(8, 4);
    assert!(!zeroed.is_null());
    assert!(cps::arena_owns(zeroed as u64));
    let bytes = unsafe { std::slice::from_raw_parts(zeroed, 32) };
    assert!(
        bytes.iter().all(|&b| b == 0),
        "calloc must zero the arena slot it hands out"
    );

    // Freeing arena memory is a no-op, not a crash or a system free.
    austral_cranelift_bridge::au_free(ptr);
    austral_cranelift_bridge::au_free(zeroed);
    assert!(cps::arena_owns(ptr as u64));
}

/// L6: one arena per module. A second install reserves a *different* region —
/// never the first module's, and never a smaller one than its own manifest
/// asked for — and `au_alloc` follows the active arena, so each module's heap
/// lies in its own region and a neighbour's addresses are outside it.
#[test]
fn each_module_gets_its_own_region() {
    let _guard = serial();
    let a = cps::install_arena(64 * 1024).expect("first module arena");
    let b = cps::install_arena(128 * 1024).expect("second module arena");
    assert_ne!(
        a, b,
        "a second module gets its own region, not the first one"
    );
    assert_eq!(
        cps::arena_size(),
        Some(128 * 1024),
        "the newer install is active"
    );

    assert!(
        cps::set_active_arena(a),
        "the first region is still installed"
    );
    let from_a = austral_cranelift_bridge::au_alloc(16) as u64;
    assert!(
        cps::arena_contains(a, from_a) && !cps::arena_contains(b, from_a),
        "an allocation for module a lands in a, not in b"
    );

    assert!(cps::set_active_arena(b));
    let from_b = austral_cranelift_bridge::au_alloc(16) as u64;
    assert!(
        cps::arena_contains(b, from_b) && !cps::arena_contains(a, from_b),
        "an allocation for module b lands in b, not in a"
    );

    // A base nothing was installed at is refused, never silently adopted.
    assert!(!cps::set_active_arena(0xdead_0000));
    assert!(!cps::set_active_arena(0));
    assert!(
        cps::arena_contains(b, from_b),
        "a refused switch changes nothing"
    );
}

/// L3/L6: two modules entered on two threads each allocate from their own
/// arena. A process-wide active pointer would let the second entry steal the
/// first thread's allocation, which is what the barrier makes visible.
#[test]
fn each_thread_has_its_own_active_arena() {
    let _guard = serial();
    let a = cps::install_arena(64 * 1024).expect("first thread arena");
    let b = cps::install_arena(128 * 1024).expect("second thread arena");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let run = |base: u64, other: u64, len: usize, barrier: std::sync::Arc<std::sync::Barrier>| {
        std::thread::spawn(move || {
            assert!(cps::set_active_arena(base), "select this thread's arena");
            barrier.wait();
            let ptr = austral_cranelift_bridge::au_alloc(32) as u64;
            assert!(
                cps::arena_contains(base, ptr),
                "the allocation lands in this thread's arena, not a neighbour's"
            );
            assert!(
                !cps::arena_contains(other, ptr),
                "the other thread's arena is untouched"
            );
            assert_eq!(cps::arena_size(), Some(len));
            barrier.wait();
        })
    };
    let first = run(a, b, 64 * 1024, barrier.clone());
    let second = run(b, a, 128 * 1024, barrier.clone());
    first.join().expect("first thread");
    second.join().expect("second thread");
}

/// L7: the region's own bounds are unreadable. The mapping is
/// `guard | arena | guard`, so the first address outside the arena on either
/// side is a `PROT_NONE` page rather than whatever mapping the kernel placed
/// next to it.
#[test]
fn the_arena_is_flanked_by_prot_none_guards() {
    let _guard = serial();
    let base = cps::install_arena(4096).expect("reserve an arena");
    let (before, after) = cps::arena_guards(base).expect("an installed arena has guards");
    assert_eq!(after - base, 4096, "the arena is its own page here");

    let maps = std::fs::read_to_string("/proc/self/maps").expect("/proc/self/maps");
    let perms = |addr: u64| -> String {
        maps.lines()
            .find_map(|line| {
                let (range, rest) = line.split_once(' ')?;
                let (start, end) = range.split_once('-')?;
                let start = u64::from_str_radix(start, 16).ok()?;
                let end = u64::from_str_radix(end, 16).ok()?;
                (start <= addr && addr < end)
                    .then(|| rest.split_whitespace().next().unwrap_or("").to_string())
            })
            .unwrap_or_else(|| panic!("no mapping covers {addr:#x}"))
    };
    assert_eq!(
        perms(before),
        "---p",
        "the page before the arena is a guard"
    );
    assert_eq!(perms(after), "---p", "the page after the arena is a guard");
    assert_eq!(perms(base), "rw-p", "the arena itself is writable");

    // The guard starts exactly one byte past the end: the last arena address is
    // still usable, so the guards bound the region rather than shrink it.
    unsafe { ((base + 4095) as *mut u8).write_volatile(0x5a) };
    assert_eq!(cps::arena_size(), Some(4096));
}

/// A store outside the arena faults instead of reaching whatever the kernel
/// mapped next — the page-table half of what the clamp bounds in software.
/// SIGSEGV is uncatchable from inside the test process, so each side re-execs
/// the binary as a child and checks the signal.
#[test]
fn a_store_outside_the_arena_faults() {
    for side in ["before", "after"] {
        let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
            .args([
                "--exact",
                "guard_fault_child",
                "--nocapture",
                "--ignored",
                "--test-threads=1",
            ])
            .env("AVM_GUARD_SIDE", side)
            .output()
            .expect("re-exec the test binary");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "a store {side} the arena must not return normally (stderr: {stderr})"
        );
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(
                out.status.signal(),
                Some(11),
                "a store {side} the arena must fault (SIGSEGV), not exit {:?}: {stderr}",
                out.status
            );
        }
    }
}

#[test]
#[ignore]
fn guard_fault_child() {
    let base = cps::install_arena(4096).expect("reserve");
    let (before, after) = cps::arena_guards(base).expect("an installed arena has guards");
    let side = std::env::var("AVM_GUARD_SIDE").expect("AVM_GUARD_SIDE");
    let addr = if side == "before" { before } else { after };
    unsafe { (addr as *mut u8).write_volatile(0x5a) };
    panic!("a store at {addr:#x} ({side} the arena) returned instead of faulting");
}

/// A full arena stops the process with a visible reason. It replaces "null
/// pointer the lowering stores through" because the CPS has no null check
/// after `__record_new`, and a half-written record is worse than a stop.
#[test]
fn arena_exhaustion_is_a_visible_refusal() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "arena_exhausts_child",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .output()
        .expect("re-exec the test binary");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "a full arena must not return normally (stderr: {stderr})"
    );
    assert!(
        stderr.contains("LFI-6001: arena exhausted")
            && stderr.contains("cannot allocate 1048576 more bytes"),
        "expected the arena refusal, got: {stderr}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            out.status.signal(),
            Some(6),
            "exhaustion aborts (SIGABRT) rather than unwinding: {stderr}"
        );
    }
}

#[test]
#[ignore]
fn arena_exhausts_child() {
    cps::install_arena(4096).expect("reserve");
    // Larger than the whole arena.
    let ptr = austral_cranelift_bridge::au_alloc(1 << 20);
    panic!("au_alloc returned {ptr:?} past the end of a 4096-byte arena");
}
