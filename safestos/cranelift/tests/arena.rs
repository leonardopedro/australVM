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

/// The arena is the module's heap: `au_alloc`/`au_calloc` hand out addresses
/// inside it, `au_free` accepts them without returning them to the system
/// allocator, and the region the checked load clamps against is the same one.
#[test]
fn the_arena_is_the_module_heap() {
    let base = cps::install_arena(64 * 1024).expect("reserve an arena");
    assert_ne!(base, 0, "an installed arena has a real base");
    assert_eq!(
        cps::arena_size(),
        Some(64 * 1024),
        "the size is rounded to a page, not below the request"
    );

    let before = cps::arena_used().expect("installed");
    let ptr = unsafe { austral_cranelift_bridge::au_alloc(32) };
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
    let zeroed = unsafe { austral_cranelift_bridge::au_calloc(8, 4) };
    assert!(!zeroed.is_null());
    assert!(cps::arena_owns(zeroed as u64));
    let bytes = unsafe { std::slice::from_raw_parts(zeroed, 32) };
    assert!(
        bytes.iter().all(|&b| b == 0),
        "calloc must zero the arena slot it hands out"
    );

    // Freeing arena memory is a no-op, not a crash or a system free.
    unsafe {
        austral_cranelift_bridge::au_free(ptr);
        austral_cranelift_bridge::au_free(zeroed);
    }
    assert!(cps::arena_owns(ptr as u64));
}

/// One arena per process: a second module shares it when it fits, and is
/// refused when it asks for more instead of silently getting less than its
/// manifest says. The size matches the other test's, because tests in one
/// binary share the process's single arena and either may install it first.
#[test]
fn a_second_installation_shares_or_is_refused() {
    let base = cps::install_arena(64 * 1024).expect("reserve");
    assert_eq!(
        cps::install_arena(1024).expect("a smaller request shares"),
        base
    );
    let err = cps::install_arena(4096 * 4096).expect_err("a larger request is refused");
    assert!(
        err.contains("LFI-6001") && err.contains("already installed"),
        "the refusal must name the existing arena, got: {err}"
    );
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
    let ptr = unsafe { austral_cranelift_bridge::au_alloc(1 << 20) };
    panic!("au_alloc returned {ptr:?} past the end of a 4096-byte arena");
}
