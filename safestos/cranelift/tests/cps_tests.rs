//! Unit tests for the CPS-to-Cranelift JIT compiler (cps.rs).
//!
//! Builds minimal CPS binary IR buffers and runs them through the full
//! 3-pass compilation + JIT execution pipeline.

use std::ptr;

// ── CPS binary helpers ──────────────────────────────────────────────

fn write_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn write_i64(buf: &mut Vec<u8>, v: i64) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn write_str(buf: &mut Vec<u8>, s: &str) {
    write_u32(buf, s.len() as u32);
    buf.extend_from_slice(s.as_bytes());
}

/// Build a CPS v1 binary with one function named "run" whose body is the
/// raw `body_data`. The JIT entry-point lookup requires a function named
/// "run" (or an explicit name via `compile_to_function_named`'s name arg).
fn cps_v1(body_data: &[u8]) -> Vec<u8> {
    cps_v1_named("run", body_data)
}

/// Like [`cps_v1`] but with a caller-chosen function name — the JIT module
/// is process-global and persists across tests, so compiling two functions
/// with the same name in one test process is a `DuplicateDefinition`.
fn cps_v1_named(fname: &str, body_data: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331); // magic v1
    write_u32(&mut buf, 1); // func_count
    write_str(&mut buf, fname);
    write_u32(&mut buf, 0); // param_count
    buf.push(0); // ret_type
    write_u32(&mut buf, body_data.len() as u32);
    buf.extend_from_slice(body_data);
    buf
}

/// Body that returns a constant i64 value using the `0x07 <expr>` pattern.
fn body_return_const(val: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail/return context
    body.push(0x01); // iconst
    write_i64(&mut body, val);
    body
}

/// A v2 module (explicit module name) with two zero-arg functions. Used by
/// the shared tail-call budget test, where the two bodies call each other.
fn cps_v2_two(module: &str, a: &str, body_a: &[u8], b: &str, body_b: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505332); // magic v2
    write_str(&mut buf, module);
    write_u32(&mut buf, 2);
    for (name, body) in [(a, body_a), (b, body_b)] {
        write_str(&mut buf, name);
        write_u32(&mut buf, 0); // param_count
        buf.push(0); // ret_type
        write_u32(&mut buf, body.len() as u32);
        buf.extend_from_slice(body);
    }
    buf
}

/// Body that tail-calls a 0-arg import and returns its result.
fn body_call_import(name: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail context
    body.push(0x04); // App (function call)
    write_str(&mut body, name);
    write_u32(&mut body, 0); // arg_count
    body
}

/// Body that tail-calls a 2-arg import with two i64 constants and returns
/// its result — the shape the Austral compiler emits for `lhs op rhs` on
/// Int64 (lowers to `Austral.Pervasive::trappingAdd` etc.).
fn body_call_import_2args(name: &str, a: i64, b: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail context
    body.push(0x04); // App (function call)
    write_str(&mut body, name);
    write_u32(&mut body, 2); // arg_count
    body.push(0x01); // iconst a
    write_i64(&mut body, a);
    body.push(0x01); // iconst b
    write_i64(&mut body, b);
    body
}

/// Body that constructs a union in *tail* position: `0x07` then an App of
/// `__union_new` with `2 + fields.len()` arguments `(size, tag, field…)`.
/// This is the shape the Austral lowering emits for `return Case(…)`.
fn body_tail_union(size: i64, tag: i64, fields: &[i64]) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail/return context
    body.push(0x04); // App
    write_str(&mut body, "__union_new");
    write_u32(&mut body, 2 + fields.len() as u32);
    body.push(0x01);
    write_i64(&mut body, size);
    body.push(0x01);
    write_i64(&mut body, tag);
    for field in fields {
        body.push(0x01);
        write_i64(&mut body, *field);
    }
    body
}

/// Malformed inputs
fn cps_truncated() -> Vec<u8> {
    vec![0x43, 0x50, 0x53]
}

fn cps_bad_opcode() -> Vec<u8> {
    cps_v1(&[0x07, 0xFF]) // 0xFF = unknown expression opcode
}

// ── Test helpers ────────────────────────────────────────────────────

fn compile(cps: &[u8]) -> *const std::ffi::c_void {
    let _lock = COMPILE_LOCK.lock().unwrap();
    // Allow all by default for execution tests.
    austral_cranelift_bridge::auth::set_allow_all();
    let ptr = austral_cranelift_bridge::compile_to_function_named(
        cps.as_ptr(),
        cps.len(),
        ptr::null(),
        0,
    );
    if ptr.is_null() {
        let err = austral_cranelift_bridge::cranelift_last_error();
        let msg = if !err.is_null() {
            unsafe { std::ffi::CStr::from_ptr(err) }
                .to_string_lossy()
                .to_string()
        } else {
            "unknown error".to_string()
        };
        panic!("JIT compile failed: {msg}");
    }
    ptr
}

fn execute(ptr: *const std::ffi::c_void) -> i64 {
    if ptr.is_null() {
        return -999;
    }
    let f: fn() -> i64 = unsafe { std::mem::transmute(ptr) };
    f()
}

/// Compile a body that must be refused; returns the bridge's error text.
fn compile_error(cps: &[u8]) -> String {
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();
    let ptr = austral_cranelift_bridge::compile_to_function_named(
        cps.as_ptr(),
        cps.len(),
        ptr::null(),
        0,
    );
    if !ptr.is_null() {
        panic!("expected a refusal, got a compiled function");
    }
    let err = austral_cranelift_bridge::cranelift_last_error();
    if err.is_null() {
        "unknown error".to_string()
    } else {
        unsafe { std::ffi::CStr::from_ptr(err) }
            .to_string_lossy()
            .to_string()
    }
}

/// Body `return f(a0, a1, …)` for an intrinsic or import.
fn body_call_args(name: &str, args: &[i64]) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07);
    body.push(0x04);
    write_str(&mut body, name);
    write_u32(&mut body, args.len() as u32);
    for a in args {
        body.push(0x01);
        write_i64(&mut body, *a);
    }
    body
}

// ── Opcode round-trip tests ────────────────────────────────────────

#[test]
fn returns_constant_42() {
    let cps = cps_v1(&body_return_const(42));
    assert_eq!(execute(compile(&cps)), 42);
}

#[test]
fn returns_constant_negative() {
    let cps = cps_v1(&body_return_const(-7));
    assert_eq!(execute(compile(&cps)), -7);
}

#[test]
fn returns_constant_zero() {
    let cps = cps_v1(&body_return_const(0));
    assert_eq!(execute(compile(&cps)), 0);
}

#[test]
fn returns_constant_max_i64() {
    let cps = cps_v1(&body_return_const(i64::MAX));
    assert_eq!(execute(compile(&cps)), i64::MAX);
}

#[test]
fn calls_uk_version() {
    let cps = cps_v1(&body_call_import("uk_version"));
    assert_eq!(execute(compile(&cps)), 1);
}

/// Code generation must bind a cross-cell import, not fail on it: the cell
/// is linked later, so the symbol is an import the loader resolves. Strict
/// mode (JIT execution) keeps the hard failure. The bound thunk is never
/// executed here — reaching it would abort.
#[test]
fn link_time_mode_binds_a_cross_cell_import() {
    let cps = cps_v1_named("cross_cell_probe", &body_call_import("CrossCell::compute"));
    let compile_once = || {
        let _lock = COMPILE_LOCK.lock().unwrap();
        austral_cranelift_bridge::auth::set_allow_all();
        let p = austral_cranelift_bridge::compile_to_function_named(
            cps.as_ptr(),
            cps.len(),
            ptr::null(),
            0,
        );
        let err = austral_cranelift_bridge::cranelift_last_error();
        let msg = if err.is_null() {
            String::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(err) }
                .to_string_lossy()
                .to_string()
        };
        (p, msg)
    };

    let (strict_ptr, strict_err) = compile_once();
    austral_cranelift_bridge::set_link_time_imports(1);
    let (bound_ptr, bound_err) = compile_once();
    austral_cranelift_bridge::set_link_time_imports(0);

    assert!(
        strict_ptr.is_null(),
        "strict mode must not bind a host-less symbol"
    );
    assert!(
        strict_err.contains("resolve symbol"),
        "strict refusal names the symbol: {strict_err}"
    );
    assert!(
        !bound_ptr.is_null(),
        "link-time mode must compile the import: {bound_err}"
    );
}

#[test]
fn calls_uk_init() {
    let cps = cps_v1(&body_call_import("uk_init"));
    assert_eq!(execute(compile(&cps)), 0);
}

// ── Austral.Pervasive::trapping* arithmetic intrinsics ─────────────
// The Austral compiler lowers `+ - * /` on Int64 to calls to these
// typeclass methods; the JIT must resolve them (regression: before they
// were registered, any module using arithmetic panicked at finalize with
// "can't resolve symbol Austral.Pervasive::trappingAdd").

#[test]
fn trapping_add_resolves_and_executes() {
    let cps = cps_v1(&body_call_import_2args(
        "Austral.Pervasive::trappingAdd",
        40,
        2,
    ));
    assert_eq!(execute(compile(&cps)), 42);
}

#[test]
fn trapping_subtract_resolves_and_executes() {
    let cps = cps_v1(&body_call_import_2args(
        "Austral.Pervasive::trappingSubtract",
        44,
        2,
    ));
    assert_eq!(execute(compile(&cps)), 42);
}

#[test]
fn trapping_multiply_resolves_and_executes() {
    let cps = cps_v1(&body_call_import_2args(
        "Austral.Pervasive::trappingMultiply",
        6,
        7,
    ));
    assert_eq!(execute(compile(&cps)), 42);
}

#[test]
fn trapping_divide_resolves_and_executes() {
    let cps = cps_v1(&body_call_import_2args(
        "Austral.Pervasive::trappingDivide",
        84,
        2,
    ));
    assert_eq!(execute(compile(&cps)), 42);
}

// ── The sub/mul instructions (0x06/0x18) ───────────────────────────
//
// Since 2026-11-14 `Compiler_cps.trapping_arith_op` emits these for `-`/`*`
// instead of an `App` to the Pervasive methods, so they are no longer decodable
// IR with no producer — and no longer exercised only through the call path.
// The tests above still cover the call form (older binaries still emit it);
// these cover what the compiler produces now.

/// Body that returns `a <opcode> b`, the shape the CPS emitter writes for a
/// two-operand arithmetic expression.
fn body_not(opcode: u8, a: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail/return context
    body.push(opcode);
    body.push(0x01); // iconst a
    write_i64(&mut body, a);
    body
}

fn body_binop(opcode: u8, a: i64, b: i64) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x07); // tail/return context
    body.push(opcode);
    body.push(0x01); // iconst a
    write_i64(&mut body, a);
    body.push(0x01); // iconst b
    write_i64(&mut body, b);
    body
}

#[test]
fn add_opcode_computes_the_sum() {
    let cps = cps_v1_named("op_add", &body_binop(0x05, 40, 2));
    assert_eq!(execute(compile(&cps)), 42);
    let cps = cps_v1_named("op_add_negative", &body_binop(0x05, -40, -2));
    assert_eq!(execute(compile(&cps)), -42);
}

#[test]
fn sub_opcode_computes_the_difference() {
    let cps = cps_v1_named("op_sub", &body_binop(0x06, 44, 2));
    assert_eq!(execute(compile(&cps)), 42);
    // Operand order is not commutative: the same operands the other way round
    // must be the negated result, or `a - b` was lowered as `b - a`.
    let cps = cps_v1_named("op_sub_swapped", &body_binop(0x06, 2, 44));
    assert_eq!(execute(compile(&cps)), -42);
}

#[test]
fn float_helpers_bitcast_and_compute() {
    // Float64 travels as its IEEE bit pattern in the CPS one-word ABI
    // (`CpsGen`'s literal encoding), so these helpers must bitcast, compute in
    // f64 and bitcast back. A rounding literal or an integer add at the call
    // site is exactly what these assertions rule out.
    let bits = |f: f64| f.to_bits() as i64;
    let f = |b: i64| f64::from_bits(b as u64);
    assert_eq!(
        f(austral_cranelift_bridge::au_fadd(bits(1.5), bits(2.25))),
        3.75
    );
    assert_eq!(
        f(austral_cranelift_bridge::au_fsub(bits(1.5), bits(2.25))),
        -0.75
    );
    assert_eq!(
        f(austral_cranelift_bridge::au_fmul(bits(1.5), bits(2.25))),
        1.5 * 2.25
    );
    assert_eq!(
        f(austral_cranelift_bridge::au_fdiv(bits(1.5), bits(2.25))),
        1.5 / 2.25
    );
    // Negative constants are bit patterns too, not sign-magnitude integers.
    assert_eq!(
        f(austral_cranelift_bridge::au_fadd(bits(-0.5), bits(0.25))),
        -0.25
    );
}

#[test]
fn not_opcode_complements_zero_and_one() {
    // 0x19 is the compiler's `not` on a 0/1 Bool. A bitwise complement would
    // return -2 for `not 1`, so this pins the 0/1 contract rather than the
    // instruction the JIT happens to emit.
    assert_eq!(
        execute(compile(&cps_v1_named("op_not_true", &body_not(0x19, 1)))),
        0
    );
    assert_eq!(
        execute(compile(&cps_v1_named("op_not_false", &body_not(0x19, 0)))),
        1
    );
}

#[test]
fn div_opcode_computes_the_quotient() {
    let cps = cps_v1_named("op_div", &body_binop(0x0B, 84, 2));
    assert_eq!(execute(compile(&cps)), 42);
    // Operand order is not commutative: `2 / 84` is 0 and `-84 / 2` is -42, so
    // a lowered `b / a` or an unsigned divide shows up here.
    let cps = cps_v1_named("op_div_swapped", &body_binop(0x0B, 2, 84));
    assert_eq!(execute(compile(&cps)), 0);
    let cps = cps_v1_named("op_div_negative", &body_binop(0x0B, -84, 2));
    assert_eq!(execute(compile(&cps)), -42);
}

/// The trap half of 0x0B. `sdiv` itself faults on a zero divisor and on
/// `i64::MIN / -1` (SIGFPE, which a JIT caller cannot catch), so the opcode
/// branches to `trappingDivide`'s abort first; without that branch the child
/// would die of the signal instead of printing the contract's message.
#[test]
fn div_opcode_traps_on_zero_and_overflow() {
    let out = run_trap_child("div", "zero");
    assert_trapped(
        &out,
        "Overflow or division by zero in trappingDivide (Int64)",
    );
    let out = run_trap_child("div", "over");
    assert_trapped(
        &out,
        "Overflow or division by zero in trappingDivide (Int64)",
    );
}

#[test]
fn mul_opcode_computes_the_product() {
    let cps = cps_v1_named("op_mul", &body_binop(0x18, 6, 7));
    assert_eq!(execute(compile(&cps)), 42);
    let cps = cps_v1_named("op_mul_negative", &body_binop(0x18, -6, 7));
    assert_eq!(execute(compile(&cps)), -42);
}

/// The trap half of the contract: `-`/`*` abort on overflow
/// (`BuiltInModules.ml`), so the instruction must not wrap. The abort is
/// `std::process::abort` — uncatchable in-process — so the assertion is made in
/// a child process running this same binary, which is also the only way to
/// observe the message a user sees.
///
/// Without the `brif` in `emit_trapping_arith`, both cases would return a
/// wrapped i64 and exit 0; this test is what makes that a failure rather than
/// a silently wrong number.
fn run_trap_child(opcode: &str, kind: &str) -> std::process::Output {
    std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "arith_trap_child_exit",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_ARITH_TRAP", format!("{opcode}:{kind}"))
        .output()
        .expect("re-exec the test binary")
}

/// Re-execute one of the `#[ignore]`d fuel children with a budget from the
/// environment. The budget is read at emission time, and an exhausted budget
/// aborts (SIGABRT), which is uncatchable in-process.
fn run_fuel_child(child: &str, budget: &str) -> std::process::Output {
    std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            child,
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_FUEL_BUDGET", budget)
        .output()
        .expect("re-exec the test binary")
}

/// Re-execute `const_charge_child_exit` with a budget and the name of the
/// intrinsic to call. Same re-exec pattern as `run_fuel_child`; the budget is
/// armed directly, because the intrinsic — not a compiled module — is the unit
/// under test.
fn run_const_charge_child(op: &str, budget: &str) -> std::process::Output {
    std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "const_charge_child_exit",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_FUEL_BUDGET", budget)
        .env("AVM_CONST_CHARGE", op)
        .output()
        .expect("re-exec the test binary")
}

fn assert_trapped(out: &std::process::Output, expected: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "overflow must abort, not return a wrapped value (stderr: {stderr})"
    );
    assert!(
        stderr.contains(expected),
        "expected {expected:?} on stderr, got: {stderr}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            out.status.signal(),
            Some(6),
            "the trap path must abort (SIGABRT), not exit with a code: {stderr}"
        );
    }
}

#[test]
fn sub_opcode_traps_on_overflow() {
    let out = run_trap_child("sub", "over");
    assert_trapped(&out, "Overflow in trappingSubtract (Int64)");
}

#[test]
fn mul_opcode_traps_on_overflow() {
    let out = run_trap_child("mul", "over");
    assert_trapped(&out, "Overflow in trappingMultiply (Int64)");
}

/// `+` is the same contract as `-`/`*`: the compiler lowers Int64 addition to
/// this opcode since the fold loops showed every `+` in a hot loop was a call
/// to `Austral.Pervasive::trappingAdd` (measured 2026-12-13: the list fold's
/// 5.1M-row scan went 22.4 -> 10.3 ns/row, and Sweet is 8.7). The overflow
/// branch is what keeps that from being a silent wrap.
#[test]
fn add_opcode_traps_on_overflow() {
    let out = run_trap_child("add", "over");
    assert_trapped(&out, "Overflow in trappingAdd (Int64)");
}

/// `modularAdd` is the *wrapping* addition (BuiltInModules' `ModularArithmetic`
/// instance), so it must not share the trapping opcode. It lowers to the
/// `__word_add64` intrinsic, which is a plain `iadd`.
#[test]
fn word_add64_wraps_where_the_add_opcode_traps() {
    let cps = cps_v1_named(
        "word_add64_wrap",
        &body_call_import_2args("__word_add64", i64::MAX, 1),
    );
    assert_eq!(execute(compile(&cps)), i64::MIN);
}

// ── L3: checked memory ─────────────────────────────────────────────

/// One test for all the sandbox shapes: the region is process-global, so
/// splitting them would let two tests swap the arena under each other. The
/// address arithmetic is the point — an in-bounds address reads the buffer,
/// an out-of-bounds address is redirected to the base (never dereferenced),
/// and a store through an out-of-bounds address lands at the base instead.
#[test]
fn sandbox_intrinsics_clamp_to_the_configured_region() {
    use austral_cranelift_bridge::cps::{clear_sandbox_region, set_sandbox_region};

    let buf: &'static mut [i64] = Box::leak(vec![11i64, 22, 33, 44].into_boxed_slice());
    let base = buf.as_ptr() as u64;

    // No region: the intrinsics fail closed, they do not degrade to a raw
    // load/store.
    let refused = compile_error(&cps_v1_named(
        "sandbox_no_region",
        &body_call_args("__sandbox_load", &[base as i64]),
    ));
    assert!(
        refused.contains("LFI-3001"),
        "an unconfigured sandbox must refuse with LFI-3001, got: {refused}"
    );
    let refused_addr = compile_error(&cps_v1_named(
        "sandbox_addr_no_region",
        &body_call_args("__sandbox_addr", &[base as i64]),
    ));
    assert!(
        refused_addr.contains("LFI-3001"),
        "an unconfigured __sandbox_addr must refuse with LFI-3001, got: {refused_addr}"
    );

    set_sandbox_region(base, 32);

    // L3: the address-producing intrinsic. `__sandbox_addr` is the checked form
    // of `__ptr_slot_get`; it hands back the address itself (not a load), so an
    // in-arena address is unchanged and an out-of-arena one is redirected to
    // the base, exactly as the load's clamp does.
    let addr_in = compile(&cps_v1_named(
        "sandbox_addr_in",
        &body_call_args("__sandbox_addr", &[base as i64 + 8]),
    ));
    assert_eq!(
        execute(addr_in),
        base as i64 + 8,
        "an in-arena address passes through unchanged"
    );
    let addr_oob = compile(&cps_v1_named(
        "sandbox_addr_oob",
        &body_call_args("__sandbox_addr", &[base as i64 + 1024]),
    ));
    assert_eq!(
        execute(addr_oob),
        base as i64,
        "an out-of-arena address must be clamped to the arena base"
    );

    let in_bounds = compile(&cps_v1_named(
        "sandbox_load_in",
        &body_call_args("__sandbox_load", &[base as i64 + 8]),
    ));
    assert_eq!(execute(in_bounds), 22, "an in-arena load reads the cell");

    let out_of_bounds = compile(&cps_v1_named(
        "sandbox_load_oob",
        &body_call_args("__sandbox_load", &[base as i64 + 1024]),
    ));
    assert_eq!(
        execute(out_of_bounds),
        11,
        "an out-of-arena load must be clamped to the arena base"
    );

    let store_oob = compile(&cps_v1_named(
        "sandbox_store_oob",
        &body_call_args("__sandbox_store", &[base as i64 + 1024, 99]),
    ));
    let _ = execute(store_oob);
    assert_eq!(
        buf[0], 99,
        "an out-of-arena store must land at the arena base, not past the limit"
    );

    // L5: the two boundary shapes the software clamp exists for, chosen because
    // they are exactly what an `[x21, wN, uxtw]` address form would let
    // through. That form masks the offset to 32 bits, so `base + 2^32 + 8` is
    // the *legal* offset 8 to it — it would read `buf[1]` from outside a
    // 32-byte region. The clamp has no such arm: it compares the full 64-bit
    // difference, so the address is redirected to the base instead. Taken
    // together with the address below the base (whose difference wraps to
    // ~2^64 and only an *unsigned* compare catches), these are the reasons the
    // limit compare stays even once the base comes from x21.
    let at_the_limit = compile(&cps_v1_named(
        "sandbox_load_at_limit",
        &body_call_args("__sandbox_load", &[base as i64 + 32]),
    ));
    assert_eq!(
        execute(at_the_limit),
        99,
        "the limit is exclusive: the byte at base+limit is the first one outside"
    );

    let above_2_32 = compile(&cps_v1_named(
        "sandbox_load_above_2_32",
        &body_call_args("__sandbox_load", &[base as i64 + (1 << 32) + 8]),
    ));
    assert_eq!(
        execute(above_2_32),
        99,
        "an address a 32-bit offset would truncate back into the arena must be clamped, \
         not read as its low 32 bits"
    );

    let below_base = compile(&cps_v1_named(
        "sandbox_load_below_base",
        &body_call_args("__sandbox_load", &[base as i64 - 8]),
    ));
    assert_eq!(
        execute(below_base),
        99,
        "an address below the base has a huge unsigned offset and must be clamped too"
    );

    clear_sandbox_region();
}

// ── L2: fuel metering ──────────────────────────────────────────────

/// A body that can only terminate by exhausting its budget: `while (1) {}`
/// followed by an unreachable `return 0`. Without metering this spins
/// forever, so it is only ever run in a child process.
fn body_forever_loop() -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x09); // While
    body.push(0x01); // condition: IntLit 1
    write_i64(&mut body, 1);
    write_u32(&mut body, 0); // empty body
    body.push(0x07); // unreachable return 0 after the loop
    body.push(0x01);
    write_i64(&mut body, 0);
    body
}

/// The child re-exec for the fuel test. `AVM_FUEL_BUDGET` is inherited from
/// the parent (`run_fuel_child`), because `cps::fuel_budget` reads it at
/// emission time.
#[test]
fn loop_traps_when_fuel_is_exhausted() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "fuel_trap_child_exit",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_FUEL_BUDGET", "5")
        .output()
        .expect("re-exec the test binary");
    assert_trapped(&out, "Fuel budget exhausted");
}

/// L2: with the budget off (`0`), the lowering emits nothing extra, and that
/// is measured on the *object bytes* rather than inferred from the `if`
/// around `emit_fuel_step`. The object digest is defined for the first
/// compilation in a fresh process, so each side re-execs the test binary (the
/// caveat on `austral_object_fingerprint`); the same run prints the capture's
/// imports, which is where "nothing extra" is visible without a digest.
///
/// The pinned digest is this architecture's codegen, exactly as W5's
/// certificate is arch-scoped, so it is asserted only on aarch64; the
/// import-set and off-vs-on checks are the same everywhere.
#[test]
fn fuel_off_capture_matches_the_pinned_object_digest() {
    let off = fuel_capture(None);
    let on = fuel_capture(Some("5"));
    assert!(
        !off.imports.iter().any(|name| name.starts_with("au_fuel")),
        "an unmetered module imported {:?}",
        off.imports
    );
    assert!(
        on.imports.iter().any(|name| name == "au_fuel_step"),
        "a metered loop imported {:?}",
        on.imports
    );
    assert_ne!(
        off.digest, on.digest,
        "metering must change the object bytes; equal digests mean the budget emission is not in them"
    );
    #[cfg(target_arch = "aarch64")]
    assert_eq!(
        off.digest, "d506239b66ec2bfa0d7524f5b49fce32fc583bd8a171b68c0f6990e5dd19faf6",
        "the unmetered capture moved; re-capture only with a deliberate lowering change"
    );
}

struct FuelCapture {
    digest: String,
    imports: Vec<String>,
}

/// Run [`fuel_capture_child`] with `budget` in `AVM_FUEL_BUDGET` (or removed
/// for the unmetered side) and read what it printed.
fn fuel_capture(budget: Option<&str>) -> FuelCapture {
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("test binary path"));
    command.args([
        "--exact",
        "fuel_capture_child",
        "--nocapture",
        "--ignored",
        "--test-threads=1",
    ]);
    match budget {
        Some(value) => command.env("AVM_FUEL_BUDGET", value),
        None => command.env_remove("AVM_FUEL_BUDGET"),
    };
    let out = command.output().expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "fuel capture child failed for budget {budget:?}: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    // With `--nocapture` the harness writes `test <name> ... ` without a
    // newline before the test's own stdout, so the field is a whitespace
    // token, not a whole line.
    let field = |key: &str| -> String {
        let needle = format!("{key}=");
        stdout
            .split_whitespace()
            .find_map(|word| word.strip_prefix(&needle))
            .unwrap_or_else(|| panic!("child printed no {key}:\n{stdout}"))
            .to_string()
    };
    FuelCapture {
        digest: field("digest"),
        imports: field("imports")
            .split(',')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
    }
}

/// Child half of `fuel_off_capture_matches_the_pinned_object_digest`: the
/// fingerprint first, because it is defined for the first compilation in a
/// fresh process, then a second capture for the import list.
#[test]
#[ignore]
fn fuel_capture_child() {
    let cps = cps_v1_named("fuel_capture", &body_forever_loop());
    let ptr = unsafe {
        austral_cranelift_bridge::fingerprint::austral_object_fingerprint(cps.as_ptr(), cps.len())
    };
    assert!(!ptr.is_null(), "the fuel fixture did not compile");
    let digest = unsafe { std::ffi::CString::from_raw(ptr) }
        .into_string()
        .expect("ascii digest");
    let mut capture =
        austral_cranelift_bridge::capture::CaptureModule::new().expect("capture module");
    austral_cranelift_bridge::cps::compile_cps_to_clif(&mut capture, &cps)
        .expect("the fuel fixture compiles");
    println!("digest={digest}");
    println!("imports={}", capture.imports().join(","));
}

/// `au_fuel_step` spends one shared budget on every call, so five calls into
/// a mutual recursion must abort rather than recurse until the stack dies.
#[test]
fn tail_calls_are_bounded_by_the_shared_budget() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "fuel_tail_child_exit",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_FUEL_BUDGET", "5")
        .output()
        .expect("re-exec the test binary");
    assert_trapped(&out, "Fuel budget exhausted");
}

/// Body `if p0 == 0 { return <next>(turns) } else { return <self>(p0 - 1) }`:
/// `turns` loop turns (a self-tail restart each) and then one hand-over.
/// `next == None` returns `0` instead, so the pair terminates.
fn body_turns_then_call(self_name: &str, next: Option<&str>, turns: i64) -> Vec<u8> {
    let mut then = Vec::new();
    then.push(0x07); // return
    match next {
        Some(name) => {
            then.push(0x04); // App
            write_str(&mut then, name);
            write_u32(&mut then, 1);
            then.push(0x01);
            write_i64(&mut then, turns);
        }
        None => {
            then.push(0x01);
            write_i64(&mut then, 0);
        }
    }

    let mut otherwise = Vec::new();
    otherwise.push(0x07); // return
    otherwise.push(0x04); // App of the function itself
    write_str(&mut otherwise, self_name);
    write_u32(&mut otherwise, 1);
    otherwise.push(0x06); // Sub p0 - 1
    otherwise.push(0x02);
    write_str(&mut otherwise, "p0");
    otherwise.push(0x01);
    write_i64(&mut otherwise, 1);

    let mut body = Vec::new();
    body.push(0x08); // if
    body.push(0x14); // CmpEq p0 0
    body.push(0x02);
    write_str(&mut body, "p0");
    body.push(0x01);
    write_i64(&mut body, 0);
    write_u32(&mut body, then.len() as u32);
    body.extend(then);
    write_u32(&mut body, otherwise.len() as u32);
    body.extend(otherwise);
    body
}

/// A v2 module of two one-parameter functions, `run` and `partner`, each of
/// which runs `turns` self-tail turns before `run` hands over once.
fn entry_bound_module(turns: i64) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505332); // magic v2
    write_str(&mut buf, "entrybound");
    write_u32(&mut buf, 2);
    for (name, body) in [
        ("run", body_turns_then_call("run", Some("partner"), turns)),
        ("partner", body_turns_then_call("partner", None, turns)),
    ] {
        write_str(&mut buf, name);
        write_u32(&mut buf, 1);
        write_str(&mut buf, "p0");
        buf.push(0x01); // i64 return
        write_u32(&mut buf, body.len() as u32);
        buf.extend_from_slice(&body);
    }
    buf
}

/// L2: one budget bounds one entry's *work* — loop turns and calls out of the
/// same counter — rather than `calls × per-function budget`. The fixture runs
/// 100 turns in `run`, hands over once, and runs 100 in `partner`: 201 metered
/// steps. The per-function SSA counter this replaced gave each function its
/// own budget, so at 150 the same fixture returned 0; the shared counter makes
/// it abort inside `partner`'s loop. The second half shows the bound is not
/// refusing the work itself: at 1000 the same module returns.
#[test]
fn one_entry_spends_one_budget_on_loops_and_calls() {
    let run = |child: &str, budget: &str| {
        std::process::Command::new(std::env::current_exe().expect("test binary path"))
            .args([
                "--exact",
                child,
                "--nocapture",
                "--ignored",
                "--test-threads=1",
            ])
            .env("AVM_FUEL_BUDGET", budget)
            .output()
            .expect("re-exec the test binary")
    };
    let trapped = run("fuel_entry_bound_child_exit", "150");
    assert_trapped(&trapped, "Fuel budget exhausted");

    let fits = run("fuel_entry_bound_fits_child_exit", "1000");
    assert!(
        fits.status.success(),
        "201 metered steps must fit in a budget of 1000: status {:?}\nstderr: {}",
        fits.status,
        String::from_utf8_lossy(&fits.stderr)
    );
}

/// L2: host work is charged too. A kernel call declares the bytes it is asked
/// to handle in its last argument (the unfer ABI's `(…, ptr, len)` and
/// `(…, buf, cap)` shapes), and the charge is spent *before* the call runs:
/// 100 000 bytes at `HOST_BYTES_PER_STEP` (256) is 390 steps, so a budget of
/// 100 must abort without entering the kernel, while 10 000 lets the same call
/// return its argument. Without the charge both halves return, because one
/// call is one step however much host work it declares.
#[test]
fn a_kernel_call_pays_for_the_bytes_it_declares() {
    let trapped = run_fuel_child("fuel_host_charge_child_exit", "100");
    assert_trapped(&trapped, "Fuel budget exhausted");

    let fits = run_fuel_child("fuel_host_charge_fits_child_exit", "10000");
    assert!(
        fits.status.success(),
        "a 390-step host work charge must fit in a budget of 10000: status {:?}\nstderr: {}",
        fits.status,
        String::from_utf8_lossy(&fits.stderr)
    );
}

/// L2: the allocator charges its bytes the same way — 1 MiB is 4097 steps — so
/// a budget of 100 aborts before the memory is handed out, while 10 000 lets
/// the same record construction return a pointer. Without the charge both
/// halves allocate, because the special-cased record opcode never pays a call
/// step.
#[test]
fn an_allocation_pays_for_the_bytes_it_asks_for() {
    let trapped = run_fuel_child("fuel_alloc_charge_child_exit", "100");
    assert_trapped(&trapped, "Fuel budget exhausted");

    let fits = run_fuel_child("fuel_alloc_charge_fits_child_exit", "10000");
    assert!(
        fits.status.success(),
        "a 4097-step allocation charge must fit in a budget of 10000: status {:?}\nstderr: {}",
        fits.status,
        String::from_utf8_lossy(&fits.stderr)
    );
}

/// L2: the print intrinsics are charged by the bytes they write, not by their
/// value — `au_print_int(1)` writes two bytes and is free beyond its call
/// step, while a 30 000-byte `Span[Nat8]` writes 30 000 bytes, 117 steps at
/// `HOST_BYTES_PER_STEP` (256). A budget of 100 must abort inside the intrinsic
/// before any text reaches stdout; 10 000 must let the same span out. Without
/// the charge both halves print, because a call step alone does not price the
/// output a guest asks the host to format.
#[test]
fn a_print_pays_for_the_bytes_it_writes() {
    let trapped = run_fuel_child("fuel_print_charge_child_exit", "100");
    assert_trapped(&trapped, "Fuel budget exhausted");

    let fits = run_fuel_child("fuel_print_charge_fits_child_exit", "10000");
    assert!(
        fits.status.success(),
        "a 117-step print charge must fit in a budget of 10000: status {:?}\nstderr: {}",
        fits.status,
        String::from_utf8_lossy(&fits.stderr)
    );
}

/// L2: the intrinsics whose work does not scale with an argument are constant
/// charge — one step each. `au_exit` writes one diagnostic, `au_free` returns
/// a system allocation, and `au_make_span` allocates its 16-byte box through
/// `au_alloc` (the charge is that allocator's). A budget of 0 must abort
/// before the intrinsic's own work runs; a budget of 1 must let it finish.
/// Since the charge is an integer, those two bounds pin it at exactly one: a
/// missing charge lets the first half return, and a charge of two aborts the
/// second.
#[test]
fn a_constant_charge_intrinsic_pays_exactly_one_step() {
    for op in ["exit", "free", "make_span"] {
        let trapped = run_const_charge_child(op, "0");
        assert_trapped(&trapped, "Fuel budget exhausted");

        let fits = run_const_charge_child(op, "1");
        assert!(
            fits.status.success(),
            "{op}: a one-step charge must fit in a budget of 1: status {:?}\nstderr: {}",
            fits.status,
            String::from_utf8_lossy(&fits.stderr)
        );
    }
}

/// L2: the arithmetic intrinsics are constant charge too — the trapping
/// `Int64` quartet, the `Float64` arithmetic/comparison/conversion group, and
/// the remote-named `au_f*` helpers are each one host operation on their
/// words, so each spends exactly one step. Measured the same way as the host
/// intrinsics above: a child at a budget of 0 must abort before the operation
/// returns, and at 1 it must finish, which pins an integer charge at one from
/// both sides.
#[test]
fn arithmetic_intrinsics_pay_exactly_one_step() {
    for op in [
        "trapping_add",
        "trapping_subtract",
        "trapping_multiply",
        "trapping_divide",
        "f64_add",
        "f64_subtract",
        "f64_multiply",
        "f64_divide",
        "f64_lt",
        "f64_le",
        "f64_gt",
        "f64_ge",
        "f64_eq",
        "f64_ne",
        "f32_to_f64",
        "f64_to_f32",
        "fadd",
        "fsub",
        "fmul",
        "fdiv",
    ] {
        let trapped = run_const_charge_child(op, "0");
        assert_trapped(&trapped, "Fuel budget exhausted");

        let fits = run_const_charge_child(op, "1");
        assert!(
            fits.status.success(),
            "{op}: a one-step charge must fit in a budget of 1: status {:?}\nstderr: {}",
            fits.status,
            String::from_utf8_lossy(&fits.stderr)
        );
    }
}

/// L2: the D17/D19 host authority verbs are constant charge as well.
/// `au_dist_*` all funnel through `distributed::dispatch` and the channel
/// verbs through `au_channel_acquire`/`with_contract`/`au_channel_release`,
/// so each verb spends exactly one step before the transport or the registry
/// is touched. Measured the same way as the intrinsics above: a budget of 0
/// must abort, a budget of 1 must finish.
#[test]
fn host_authority_intrinsics_pay_exactly_one_step() {
    for op in ["dist_reset", "channel_acquire"] {
        let trapped = run_const_charge_child(op, "0");
        assert_trapped(&trapped, "Fuel budget exhausted");

        let fits = run_const_charge_child(op, "1");
        assert!(
            fits.status.success(),
            "{op}: a one-step charge must fit in a budget of 1: status {:?}\nstderr: {}",
            fits.status,
            String::from_utf8_lossy(&fits.stderr)
        );
    }
}

/// L4: `AVM_LFI_BTI=1` puts a `bti` landing pad at function entry. Since
/// cranelift-codegen 0.138 the setting exists (as an ISA setting), so a
/// successful compile without a pad is the case this test forbids; an older
/// pinned Cranelift that lacks the setting refuses the compile instead, and
/// that refusal is reported with the child's own message. A fresh child is
/// required because the JIT is process-global and initialized once.
#[cfg(target_arch = "aarch64")]
#[test]
fn bti_opt_in_emits_a_landing_pad() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "bti_child_pad",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_LFI_BTI", "1")
        .output()
        .expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "bti child failed: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore]
fn bti_child_pad() {
    let cps = cps_v1_named("bti_pad", &body_return_const(7));
    let ptr = compile(&cps);
    // `bti c` is 0xD503245F, little-endian: 5F 24 03 D5.
    let code = unsafe { std::slice::from_raw_parts(ptr as *const u8, 32) };
    let pad = code.windows(4).any(|w| w == [0x5f, 0x24, 0x03, 0xd5]);
    assert!(pad, "no bti landing pad in {code:02x?}");
}

/// L5: the reservation is a shared setting, so it must be set where every JIT
/// builder's flags are made — `IsaBuilder::set` rejects it with
/// `BadName("enable_pinned_reg")`, which would leave x21 allocatable again.
#[cfg(target_arch = "aarch64")]
#[test]
fn pinned_reg_opt_in_compiles_and_runs() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "pinned_reg_child_runs",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_LFI_PINNED_REG", "1")
        .output()
        .expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "pinned-reg child failed: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore]
fn pinned_reg_child_runs() {
    let cps = cps_v1_named("pinned_run", &body_return_const(42));
    let ptr = compile(&cps);
    let f: unsafe extern "C" fn() -> i64 = unsafe { std::mem::transmute(ptr) };
    assert_eq!(unsafe { f() }, 42);
}

/// L5 wiring: the sandbox base is no longer a compile-time immediate. With
/// `AVM_LFI_PINNED_REG=1` the lowering reads x21, and the entry trampoline is
/// what puts the arena base there — so this is the end-to-end shape of the
/// ABI: host maps an arena, entry sets x21, checked access clamps from it.
/// A raw call would leave x21 holding whatever the host last used, and the
/// result would not be the cell.
#[cfg(target_arch = "aarch64")]
#[test]
fn pinned_reg_entry_installs_the_arena_base() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "pinned_reg_child_reads_the_arena_base",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_LFI_PINNED_REG", "1")
        .output()
        .expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "pinned-entry child failed: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore]
fn pinned_reg_child_reads_the_arena_base() {
    use austral_cranelift_bridge::cps::{clear_sandbox_region, set_sandbox_region};
    use austral_cranelift_bridge::enter_jit;

    let buf: &'static mut [i64] = Box::leak(vec![11i64, 22, 33, 44].into_boxed_slice());
    let base = buf.as_ptr() as u64;
    set_sandbox_region(base, 32);

    let cps = cps_v1_named(
        "pinned_sandbox_load",
        &body_call_args("__sandbox_load", &[base as i64 + 8]),
    );
    let ptr = compile(&cps);
    let got = unsafe { enter_jit(ptr as usize, &[]) };
    assert_eq!(
        got, 22,
        "the clamp must read the base the entry installed in x21, not a stale register"
    );

    // L5's remaining half, measured in the one combination it is about: the base
    // in x21 with an offset that a `[x21, wN, uxtw]` address form would mask to
    // 32 bits. The immediate-base test (`sandbox_intrinsics_clamp_to_the_
    // configured_region`) runs the same addresses through `compile` + `execute`,
    // which never installs x21; these enter through `enter_jit`, so the base is
    // the register the entry set. A clamp that read a stale register, or one
    // that trusted a 32-bit offset, would read `buf[1]` (22) instead of the
    // clamped base cell (11).
    let oob = |name: &str, addr: i64| {
        let ptr = compile(&cps_v1_named(
            name,
            &body_call_args("__sandbox_load", &[addr]),
        ));
        unsafe { enter_jit(ptr as usize, &[]) }
    };
    assert_eq!(
        oob("pinned_load_at_limit", base as i64 + 32),
        11,
        "the limit stays exclusive when the base comes from x21"
    );
    assert_eq!(
        oob("pinned_load_above_2_32", base as i64 + (1 << 32) + 8),
        11,
        "a 32-bit offset would truncate this to +8 and read buf[1]; it must clamp"
    );
    assert_eq!(
        oob("pinned_load_below_base", base as i64 - 8),
        11,
        "a difference below the base wraps to ~2^64 and only the unsigned compare catches it"
    );
    let store = compile(&cps_v1_named(
        "pinned_store_oob",
        &body_call_args("__sandbox_store", &[base as i64 + 1024, 99]),
    ));
    unsafe { enter_jit(store as usize, &[]) };
    assert_eq!(
        buf[0], 99,
        "an out-of-region store still lands at the x21 base, not past the limit"
    );
    clear_sandbox_region();
}

/// L4 enforcement: pads in the code are only *enforced* when the page they
/// live on was mapped with `PROT_BTI`. cranelift-jit 0.138 does that from the
/// same `use_bti` ISA flag (its `finalize_definitions` passes
/// `BranchProtection::BTI`), so the assurance is checkable: the kernel reports
/// the flag as `bt` in `/proc/self/smaps` VmFlags. Without this, the previous
/// test would show pads that the CPU is still free to skip over.
#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
#[test]
fn bti_opt_in_marks_the_jit_code_page_bti() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "bti_child_page_flags",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_LFI_BTI", "1")
        .output()
        .expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "bti page child failed: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `/proc/self/smaps` VmFlags for the mapping containing `addr`.
#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
fn vm_flags_for(addr: usize) -> Option<String> {
    let smaps = std::fs::read_to_string("/proc/self/smaps").ok()?;
    let mut range: Option<(usize, usize)> = None;
    for line in smaps.lines() {
        let is_header = line
            .split_once(' ')
            .and_then(|(r, _)| r.split_once('-'))
            .and_then(|(a, b)| {
                Some((
                    usize::from_str_radix(a, 16).ok()?,
                    usize::from_str_radix(b, 16).ok()?,
                ))
            });
        if let Some((a, b)) = is_header {
            range = Some((a, b));
        } else if let Some(flags) = line.strip_prefix("VmFlags:") {
            if let Some((a, b)) = range {
                if (a..b).contains(&addr) {
                    return Some(flags.trim().to_string());
                }
            }
        }
    }
    None
}

#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
#[test]
#[ignore]
fn bti_child_page_flags() {
    // A CPU without BTI cannot enforce anything; cranelift-jit then skips
    // PROT_BTI by design, so the assertion below would be the wrong claim.
    if !std::arch::is_aarch64_feature_detected!("bti") {
        eprintln!("this CPU does not advertise BTI; nothing to enforce");
        return;
    }
    let cps = cps_v1_named("bti_page", &body_return_const(9));
    let ptr = compile(&cps);
    let flags = vm_flags_for(ptr as usize).expect("the JIT code page must be in smaps");
    eprintln!("JIT code page VmFlags: {flags}");
    assert!(
        flags.split(' ').any(|f| f == "bt"),
        "JIT code page is not BTI-enabled (VmFlags: {flags})"
    );
    assert!(
        flags.split(' ').any(|f| f == "ex"),
        "expected an executable mapping, got VmFlags: {flags}"
    );
}

/// L4 end to end: the JIT test above only sees the first function's entry.
/// The *capture* path is what `.avm` cells are built from (`cps2cell`), so a
/// pad on one function would still leave every other cell entry unguarded.
/// This re-execs with the opt-in on and requires every captured body to open
/// with a BTI hint — checked on more than one function, because a single
/// function would not distinguish "all entries" from "the first entry".
#[cfg(target_arch = "aarch64")]
#[test]
fn bti_opt_in_puts_a_pad_at_every_captured_entry() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "bti_child_every_entry",
            "--nocapture",
            "--ignored",
            "--test-threads=1",
        ])
        .env("AVM_LFI_BTI", "1")
        .output()
        .expect("re-exec the test binary");
    assert!(
        out.status.success(),
        "bti capture child failed: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore]
fn bti_child_every_entry() {
    let cps = cps_v2_two(
        "bti_capture",
        "alpha",
        &body_return_const(1),
        "beta",
        &body_return_const(2),
    );
    let mut cap = austral_cranelift_bridge::capture::CaptureModule::new()
        .expect("capture module with the opt-in on");
    austral_cranelift_bridge::cps::compile_cps_to_clif(&mut cap, &cps)
        .expect("compile the two-function module");
    let defined = cap.defined();
    assert_eq!(defined.len(), 2, "expected both functions defined");
    // BTI hint encodings, little-endian u32: `bti`, `bti c`, `bti j`, `bti jc`.
    const PADS: [u32; 4] = [0xD503_241F, 0xD503_245F, 0xD503_249F, 0xD503_24DF];
    for (name, body) in &defined {
        assert!(
            body.bytes.len() >= 4,
            "{name}: captured body shorter than one instruction"
        );
        let entry = u32::from_le_bytes(body.bytes[..4].try_into().unwrap());
        assert!(
            PADS.contains(&entry),
            "{name}: entry is {entry:08x}, not a bti pad ({:02x?})",
            &body.bytes[..body.bytes.len().min(16)]
        );
    }
}

/// Child half of the tail-call budget test.
#[test]
#[ignore]
fn fuel_tail_child_exit() {
    let cps = cps_v2_two(
        "tailfuel",
        "run",
        &body_call_import("fuel_ping"),
        "fuel_ping",
        &body_call_import("run"),
    );
    let _ = execute(compile(&cps));
    panic!("the mutual recursion escaped its shared budget");
}

/// Not a test of its own: the child half of the fuel test. The budget is in
/// the environment; this process is expected to abort after five back edges.
#[test]
#[ignore]
fn fuel_trap_child_exit() {
    let cps = cps_v1_named("child_fuel_loop", &body_forever_loop());
    let _ = execute(compile(&cps));
    panic!("the child left the metered loop instead of exhausting its budget");
}

/// Not a test of its own: the child half of
/// `one_entry_spends_one_budget_on_loops_and_calls`. Expected to abort inside
/// `partner`'s loop when the shared budget runs out.
#[test]
#[ignore]
fn fuel_entry_bound_child_exit() {
    let ptr = compile(&entry_bound_module(100));
    let run: fn(i64) -> i64 = unsafe { std::mem::transmute(ptr) };
    let _ = run(100);
    panic!("the entry escaped its shared budget");
}

/// Not a test of its own: the same fixture under a budget the work fits in, so
/// the parent can show the bound refuses the overrun rather than the module.
#[test]
#[ignore]
fn fuel_entry_bound_fits_child_exit() {
    let ptr = compile(&entry_bound_module(100));
    let run: fn(i64) -> i64 = unsafe { std::mem::transmute(ptr) };
    assert_eq!(run(100), 0);
    println!("entry-bound=returned");
}

/// The kernel symbol the host-work charge is measured against. It returns the
/// byte count it was handed, so the fitting half proves the call really ran.
extern "C" fn uk_test_charge(_handle: i64, bytes: i64) -> i64 {
    bytes
}

/// Not a test of its own: the aborting half of
/// `a_kernel_call_pays_for_the_bytes_it_declares`. The test symbol is
/// registered before this thread's first compile, which is when the JIT builds
/// its symbol table.
#[test]
#[ignore]
fn fuel_host_charge_child_exit() {
    austral_cranelift_bridge::register_static_symbol("uk_test_charge", uk_test_charge as *const u8)
        .expect("register the test kernel symbol");
    let cps = cps_v1_named(
        "child_host_charge",
        &body_call_import_2args("uk_test_charge", 0, 100_000),
    );
    let _ = execute(compile(&cps));
    panic!("the kernel call was granted more host work than the budget holds");
}

/// Not a test of its own: the same call under a budget the declared host work
/// fits in, so the parent can show the charge refuses the overrun rather than
/// the module.
#[test]
#[ignore]
fn fuel_host_charge_fits_child_exit() {
    austral_cranelift_bridge::register_static_symbol("uk_test_charge", uk_test_charge as *const u8)
        .expect("register the test kernel symbol");
    let cps = cps_v1_named(
        "child_host_charge_fits",
        &body_call_import_2args("uk_test_charge", 0, 100_000),
    );
    assert_eq!(execute(compile(&cps)), 100_000);
    println!("host-charge=returned");
}

/// Not a test of its own: the aborting half of
/// `an_allocation_pays_for_the_bytes_it_asks_for` — a 1 MiB record under a
/// budget of 100 must abort inside `au_alloc`, before the memory is handed out.
#[test]
#[ignore]
fn fuel_alloc_charge_child_exit() {
    let cps = cps_v1_named("child_alloc_charge", &body_tail_union(1 << 20, 0, &[]));
    let _ = execute(compile(&cps));
    panic!("the allocation was granted more bytes than the budget pays for");
}

/// Not a test of its own: the same allocation under a budget its bytes fit in.
#[test]
#[ignore]
fn fuel_alloc_charge_fits_child_exit() {
    let cps = cps_v1_named("child_alloc_charge_fits", &body_tail_union(1 << 20, 0, &[]));
    assert_ne!(execute(compile(&cps)), 0, "the record was allocated");
    println!("alloc-charge=allocated");
}

/// The span the print-charge children hand `au_print_span`: 30 000 `Nat8`
/// elements, which print as 30 000 raw bytes (117 steps), so the parent can
/// tell a budget that prices the output from one that does not.
fn print_charge_data() -> Vec<u8> {
    vec![b'x'; 30_000]
}

/// Not a test of its own: the aborting half of
/// `a_print_pays_for_the_bytes_it_writes`. The budget is armed directly rather
/// than by a compile, because the intrinsic is the unit under test.
#[test]
#[ignore]
fn fuel_print_charge_child_exit() {
    let budget: i64 = std::env::var("AVM_FUEL_BUDGET")
        .expect("the parent passes the budget")
        .parse()
        .expect("a numeric budget");
    austral_cranelift_bridge::cps::set_global_fuel(Some(budget));
    let data = print_charge_data();
    let span = [data.as_ptr() as i64, data.len() as i64];
    austral_cranelift_bridge::au_print_span(span.as_ptr() as *const u8, 2);
    panic!("the print was granted more bytes than the budget pays for");
}

/// Not a test of its own: the same span under a budget its bytes fit in.
#[test]
#[ignore]
fn fuel_print_charge_fits_child_exit() {
    let budget: i64 = std::env::var("AVM_FUEL_BUDGET")
        .expect("the parent passes the budget")
        .parse()
        .expect("a numeric budget");
    austral_cranelift_bridge::cps::set_global_fuel(Some(budget));
    let data = print_charge_data();
    let span = [data.as_ptr() as i64, data.len() as i64];
    austral_cranelift_bridge::au_print_span(span.as_ptr() as *const u8, 2);
    println!("print-charge=printed");
}

/// Not a test of its own: the child half of
/// `a_constant_charge_intrinsic_pays_exactly_one_step`. `AVM_CONST_CHARGE`
/// names the intrinsic to call, because a free needs a pointer that exists
/// before the budget is armed and a span must allocate under it.
#[test]
#[ignore]
fn const_charge_child_exit() {
    let op = std::env::var("AVM_CONST_CHARGE").expect("the parent names the intrinsic");
    let budget: i64 = std::env::var("AVM_FUEL_BUDGET")
        .expect("the parent passes the budget")
        .parse()
        .expect("a numeric budget");
    // Allocated unmetered so the `free` case measures only its own charge;
    // `make_span` allocates under the armed budget on purpose.
    let ptr = if op == "free" {
        austral_cranelift_bridge::au_alloc(8)
    } else {
        std::ptr::null_mut()
    };
    austral_cranelift_bridge::cps::set_global_fuel(Some(budget));
    let b64 = |f: f64| f.to_bits();
    match op.as_str() {
        "exit" => austral_cranelift_bridge::au_exit(0),
        "free" => austral_cranelift_bridge::au_free(ptr),
        "make_span" => {
            let span = austral_cranelift_bridge::au_make_span(0, 0);
            assert!(!span.is_null(), "the span box was allocated");
        }
        // The trapping arithmetic intrinsics: defined operands, so the arm is
        // the returning path and not `trapping_abort`.
        "trapping_add" => {
            assert_eq!(austral_cranelift_bridge::au_trapping_add(1, 2), 3);
        }
        "trapping_subtract" => {
            assert_eq!(austral_cranelift_bridge::au_trapping_subtract(1, 2), -1);
        }
        "trapping_multiply" => {
            assert_eq!(austral_cranelift_bridge::au_trapping_multiply(6, 7), 42);
        }
        "trapping_divide" => {
            assert_eq!(austral_cranelift_bridge::au_trapping_divide(6, 3), 2);
        }
        // The Float64 instance of `TrappingArithmetic`.
        "f64_add" => {
            assert_eq!(
                austral_cranelift_bridge::au_f64_add(b64(1.5), b64(2.25)),
                b64(3.75)
            );
        }
        "f64_subtract" => {
            assert_eq!(
                austral_cranelift_bridge::au_f64_subtract(b64(1.5), b64(2.25)),
                b64(-0.75)
            );
        }
        "f64_multiply" => {
            assert_eq!(
                austral_cranelift_bridge::au_f64_multiply(b64(1.5), b64(2.25)),
                b64(1.5 * 2.25)
            );
        }
        "f64_divide" => {
            assert_eq!(
                austral_cranelift_bridge::au_f64_divide(b64(1.5), b64(2.25)),
                b64(1.5 / 2.25)
            );
        }
        // The comparison half; each must return the one-word boolean, so a
        // body that spent its charge and then forgot the result is caught.
        "f64_lt" => assert_eq!(austral_cranelift_bridge::au_f64_lt(b64(1.0), b64(2.0)), 1),
        "f64_le" => assert_eq!(austral_cranelift_bridge::au_f64_le(b64(2.0), b64(2.0)), 1),
        "f64_gt" => assert_eq!(austral_cranelift_bridge::au_f64_gt(b64(2.0), b64(1.0)), 1),
        "f64_ge" => assert_eq!(austral_cranelift_bridge::au_f64_ge(b64(2.0), b64(2.0)), 1),
        "f64_eq" => assert_eq!(austral_cranelift_bridge::au_f64_eq(b64(2.0), b64(2.0)), 1),
        "f64_ne" => assert_eq!(austral_cranelift_bridge::au_f64_ne(b64(1.0), b64(2.0)), 1),
        // Width conversions.
        "f32_to_f64" => {
            assert_eq!(
                austral_cranelift_bridge::au_f32_to_f64(1.5f32.to_bits() as u64),
                b64(1.5)
            );
        }
        "f64_to_f32" => {
            assert_eq!(
                austral_cranelift_bridge::au_f64_to_f32(b64(1.5)),
                1.5f32.to_bits() as u64
            );
        }
        // The remote-named Float64 helpers, which take the bits as i64.
        "fadd" => {
            assert_eq!(
                austral_cranelift_bridge::au_fadd(
                    1.5f64.to_bits() as i64,
                    2.25f64.to_bits() as i64
                ),
                3.75f64.to_bits() as i64
            );
        }
        "fsub" => {
            assert_eq!(
                austral_cranelift_bridge::au_fsub(
                    1.5f64.to_bits() as i64,
                    2.25f64.to_bits() as i64
                ),
                (-0.75f64).to_bits() as i64
            );
        }
        "fmul" => {
            assert_eq!(
                austral_cranelift_bridge::au_fmul(
                    1.5f64.to_bits() as i64,
                    2.25f64.to_bits() as i64
                ),
                (1.5f64 * 2.25).to_bits() as i64
            );
        }
        "fdiv" => {
            assert_eq!(
                austral_cranelift_bridge::au_fdiv(
                    1.5f64.to_bits() as i64,
                    2.25f64.to_bits() as i64
                ),
                (1.5f64 / 2.25).to_bits() as i64
            );
        }
        // The D17/D19 host authority. `dist_reset` is the one Distributed verb
        // with no argument, and it must still spend a step (the transport or
        // the local authority is host work). The channel acquire builds a
        // contract, so at a budget of 1 it must return a live handle; the
        // handle is left in the child's table, which is freed at exit.
        "dist_reset" => {
            assert_eq!(austral_cranelift_bridge::distributed::au_dist_reset(), 0);
        }
        "channel_acquire" => {
            let handle = austral_cranelift_bridge::channel_contracts::au_channel_acquire();
            assert!(
                handle > 0,
                "a live submission contract must yield a handle, got {handle}"
            );
        }
        other => panic!("unknown intrinsic {other:?}"),
    }
    println!("constant-charge={op}");
}

/// Not a test of its own: the child half of the two tests above. Ignored so it
/// only runs when re-executed with `AVM_ARITH_TRAP` set; the values are the
/// overflow operands, so this process is expected to abort.
#[test]
#[ignore]
fn arith_trap_child_exit() {
    let spec = std::env::var("AVM_ARITH_TRAP").expect("only meaningful as a child process");
    let (opcode, kind) = spec.split_once(':').expect("op:kind");
    let (op, name, a, b) = match (opcode, kind) {
        ("add", "over") => (0x05, "child_add_over", i64::MAX, 1),
        ("sub", "over") => (0x06, "child_sub_over", i64::MIN, 1),
        ("mul", "over") => (0x18, "child_mul_over", i64::MAX, 2),
        ("div", "zero") => (0x0B, "child_div_zero", 42, 0),
        ("div", "over") => (0x0B, "child_div_over", i64::MIN, -1),
        other => panic!("unknown child spec {other:?}"),
    };
    let cps = cps_v1_named(name, &body_binop(op, a, b));
    let _ = execute(compile(&cps));
    panic!("the child reached the wrap-free result instead of aborting");
}

/// X4a: two modules exporting the same name in one thread.
#[test]
fn two_run_exports_in_one_thread_both_compile_and_keep_their_own_body() {
    // This is the `JitTest` failure, reproduced deliberately.
    //
    // The engine is a per-thread singleton that lives as long as the thread, and
    // it has one symbol namespace. Two compiles in the same thread that both
    // export `run` used to collide, and the only workaround was to invent a
    // different function name per compile -- which hid the defect instead of
    // fixing it and made every test that needed two modules carry a rename.
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();

    let first = cps_v1(&body_return_const(11));
    let a = austral_cranelift_bridge::compile_to_function_named(
        first.as_ptr(),
        first.len(),
        ptr::null(),
        0,
    );
    assert!(!a.is_null(), "first run export must compile");
    assert_eq!(execute(a), 11);

    // Same name, different body. Before X4a this was a DuplicateDefinition.
    let second = cps_v1(&body_return_const(22));
    let b = austral_cranelift_bridge::compile_to_function_named(
        second.as_ptr(),
        second.len(),
        ptr::null(),
        0,
    );
    assert!(!b.is_null(), "second run export must compile");
    assert_eq!(execute(b), 22);

    // The point of namespacing rather than resetting: the first definition is
    // still reachable, and each module executes its own body rather than
    // whichever one happened to be declared last.
    assert_ne!(a, b);
}

/// X4a: a reset gives the name back.
#[test]
fn reset_jit_returns_a_claimed_export_name() {
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();
    let before = austral_cranelift_bridge::claimed_export_symbol_count();
    let m = cps_v1(&body_return_const(7));
    let p =
        austral_cranelift_bridge::compile_to_function_named(m.as_ptr(), m.len(), ptr::null(), 0);
    assert!(!p.is_null());
    assert!(
        austral_cranelift_bridge::claimed_export_symbol_count() > before,
        "the compile should have claimed a symbol"
    );
    austral_cranelift_bridge::reset_jit();
    assert_eq!(
        austral_cranelift_bridge::claimed_export_symbol_count(),
        0,
        "a reset must release every claimed name"
    );
}

/// The packed return shape of `durable_status_module`'s `run()`:
/// `(statusN * 65536) + snapN` with both operands small — the exact
/// arithmetic the module does through the JIT.
///
/// Both halves are named `run`, which is what the real module uses. Before X4a
/// this test had to call them `pack_mul` / `pack_add` and carry a comment
/// explaining that the rename was mandatory; the collision it worked around is
/// now namespaced, so the test exercises the shape it is actually about.
#[test]
fn trapping_packed_return_matches_durable_status_module() {
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();
    let mul = cps_v1(&body_call_import_2args(
        "Austral.Pervasive::trappingMultiply",
        400,
        65536,
    ));
    // Direct FFI call — `compile` would re-lock the mutex (deadlock).
    let hi = execute(austral_cranelift_bridge::compile_to_function_named(
        mul.as_ptr(),
        mul.len(),
        ptr::null(),
        0,
    ));
    // (statusN << 16) — high 16 bits of the packed return.
    assert_eq!(hi, 400 * 65536);

    let add = cps_v1(&body_call_import_2args(
        "Austral.Pervasive::trappingAdd",
        hi,
        3,
    ));
    let ptr = austral_cranelift_bridge::compile_to_function_named(
        add.as_ptr(),
        add.len(),
        ptr::null(),
        0,
    );
    // ... + snapN — low 16 bits.
    assert_eq!(execute(ptr), 400 * 65536 + 3);
}

/// Global auth is mutable global state; all compile paths must be serialized.
use std::sync::Mutex;
static COMPILE_LOCK: Mutex<()> = Mutex::new(());

/// Like `compile()` but allows null return (for malformed/truncated input tests).
fn compile_null_ok(cps: &[u8]) -> *const std::ffi::c_void {
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();
    austral_cranelift_bridge::compile_to_function_named(cps.as_ptr(), cps.len(), ptr::null(), 0)
}

// ── Malformed input tests ──────────────────────────────────────────

#[test]
fn truncated_input_returns_null() {
    assert!(compile_null_ok(&cps_truncated()).is_null());
}

#[test]
fn bad_opcode_returns_null() {
    assert!(compile_null_ok(&cps_bad_opcode()).is_null());
}

#[test]
fn empty_input_returns_null() {
    assert!(compile_null_ok(&[]).is_null());
}

#[test]
fn null_input_returns_null() {
    assert!(compile_null_ok(&[]).is_null());
}

#[test]
fn bad_magic_returns_null() {
    let bad = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x00, 0x00, 0x01];
    assert!(compile_null_ok(&bad).is_null());
}

#[test]
fn truncated_body_returns_null() {
    // Valid header, valid body length, but body is truncated
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331);
    write_u32(&mut buf, 1);
    write_str(&mut buf, "run");
    write_u32(&mut buf, 0);
    buf.push(0);
    write_u32(&mut buf, 100); // claims 100 bytes but none follow
    assert!(compile_null_ok(&buf).is_null());
}

// ── Permission-gate tests ──────────────────────────────────────────

/// Acquire the compile lock, set up auth, then compile.
fn with_auth<F>(setup: F, cps: &[u8]) -> *const std::ffi::c_void
where
    F: FnOnce(),
{
    let _lock = COMPILE_LOCK.lock().unwrap();
    setup();
    austral_cranelift_bridge::compile_to_function_named(cps.as_ptr(), cps.len(), ptr::null(), 0)
}

#[test]
fn self_call_allowed_under_deny_all() {
    let cps = cps_v1(&body_call_import("run"));
    let ptr = with_auth(austral_cranelift_bridge::auth::set_deny_all, &cps);
    assert!(!ptr.is_null(), "self-call should be allowed under DenyAll");
}

#[test]
fn au_call_allowed_under_deny_all() {
    let cps = cps_v1(&body_call_import("au_alloc"));
    let ptr = with_auth(austral_cranelift_bridge::auth::set_deny_all, &cps);
    assert!(!ptr.is_null(), "au_* call should be allowed under DenyAll");
}

#[test]
fn au_print_int_allowed_under_deny_all() {
    let cps = cps_v1(&body_call_import("au_print_int"));
    let ptr = with_auth(austral_cranelift_bridge::auth::set_deny_all, &cps);
    assert!(!ptr.is_null(), "au_* call should be allowed under DenyAll");
}

#[test]
fn uk_call_denied_under_deny_all() {
    let cps = cps_v1(&body_call_import("uk_version"));
    let ptr = with_auth(austral_cranelift_bridge::auth::set_deny_all, &cps);
    assert!(ptr.is_null(), "uk_* call should be denied under DenyAll");
}

#[test]
fn uk_call_allowed_under_grant() {
    use austral_cranelift_bridge::auth::{set_auth_engine, ManifestAuthEngine};
    let manifest = ManifestAuthEngine::from_toml_str(
        r#"
[module]
name = "run"

[grants]
kernel = ["uk_version"]
"#,
    )
    .unwrap();
    let cps = cps_v1(&body_call_import("uk_version"));
    let ptr = with_auth(|| set_auth_engine(Box::new(manifest)), &cps);
    assert!(
        !ptr.is_null(),
        "uk_* call should be allowed when grant is present"
    );
    assert_eq!(execute(ptr), 1, "uk_version() should return 1");
}

#[test]
fn uk_call_denied_when_grant_missing() {
    use austral_cranelift_bridge::auth::{set_auth_engine, ManifestAuthEngine};
    let manifest = ManifestAuthEngine::from_toml_str(
        r#"
[module]
name = "run"

[grants]
kernel = ["uk_version"]
"#,
    )
    .unwrap();
    let cps = cps_v1(&body_call_import("uk_evolve")); // not in grants
    let ptr = with_auth(|| set_auth_engine(Box::new(manifest)), &cps);
    assert!(
        ptr.is_null(),
        "uk_evolve should be denied when not in grants"
    );
}

// ── U04: strict entry admission (compile_entry_i64) ─────────────────
// The strict path admits an entry only when the transport can call it:
// 64-bit host, explicit non-empty name, exported function, declared arity
// equal to the caller's, and an Int64 return. Every refusal must return
// null so no pointer reaches the caller — a non-null pointer here *is* the
// invocation permission.

/// Like [`cps_v1_named`] but declares `params` parameters and a return-type
/// byte, so an entry's declared signature can be made to disagree with the
/// caller's contract.
fn cps_v1_sig(fname: &str, params: u32, ret: u8, body_data: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331); // magic v1
    write_u32(&mut buf, 1); // func_count
    write_str(&mut buf, fname);
    write_u32(&mut buf, params);
    for i in 0..params {
        write_str(&mut buf, &format!("p{i}"));
    }
    buf.push(ret);
    write_u32(&mut buf, body_data.len() as u32);
    buf.extend_from_slice(body_data);
    buf
}

fn checked(cps: &[u8], name: &str, expected_params: u32) -> *const std::ffi::c_void {
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();
    austral_cranelift_bridge::compile_entry_i64(
        cps.as_ptr(),
        cps.len(),
        name.as_ptr(),
        name.len(),
        expected_params,
    )
}

fn last_error() -> String {
    let err = austral_cranelift_bridge::cranelift_last_error();
    if err.is_null() {
        String::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(err) }
            .to_string_lossy()
            .into_owned()
    }
}

/// Boundary values of the advertised transport, each compiled and executed
/// through the strict path. Independent of the refusal cases: these must
/// actually run and return the exact bit pattern.
#[test]
fn strict_entry_returns_every_i64_boundary_value() {
    for (i, value) in [
        0i64,
        1,
        -1,
        i64::MIN,
        i64::MIN + 1,
        i64::MAX,
        i64::MAX - 1,
        i64::MIN / 2,
        -(1 << 32),
        (1 << 32) - 1,
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("boundary_{i}");
        let cps = cps_v1_sig(&name, 0, 0x01, &body_return_const(value));
        let ptr = checked(&cps, &name, 0);
        assert!(!ptr.is_null(), "value {value}: {}", last_error());
        assert_eq!(execute(ptr), value, "value {value} must round-trip");
    }
}

/// The legitimate case: declared arity matches the caller and the return is
/// Int64, so the pointer is handed back and executes.
#[test]
fn strict_entry_admits_a_matching_signature() {
    let cps = cps_v1_sig("strict_ok", 0, 0x01, &body_return_const(7));
    let ptr = checked(&cps, "strict_ok", 0);
    assert!(!ptr.is_null(), "{}", last_error());
    assert_eq!(execute(ptr), 7);
}

#[test]
fn strict_entry_refuses_an_empty_name() {
    let cps = cps_v1_sig("strict_empty", 0, 0x01, &body_return_const(1));
    let ptr = checked(&cps, "", 0);
    assert!(ptr.is_null(), "an unnamed entry must not be invocable");
    assert!(
        last_error().contains("explicit exported name"),
        "{}",
        last_error()
    );
}

/// The control for every mutable fixture: the module itself is executable,
/// so a refusal below is the signature gate and not a broken buffer.
#[test]
fn strict_entry_refuses_a_missing_name() {
    let cps = cps_v1_sig("strict_present", 0, 0x01, &body_return_const(3));
    let ptr = checked(&cps, "strict_absent", 0);
    assert!(ptr.is_null());
    assert!(
        last_error().contains("strict_absent") && last_error().contains("strict_present"),
        "the diagnostic must name the missing entry and the available one: {}",
        last_error()
    );
}

#[test]
fn strict_entry_refuses_a_wrong_arity() {
    let cps = cps_v1_sig("strict_arity", 1, 0x01, &body_return_const(9));
    let ptr = checked(&cps, "strict_arity", 0);
    assert!(
        ptr.is_null(),
        "a 1-parameter entry must not be called as ()"
    );
    assert!(
        last_error().contains("declares 1 parameter") && last_error().contains("passes 0"),
        "{}",
        last_error()
    );

    // Control: the same buffer through the legacy path compiles and runs, so
    // the refusal above was the declared signature, not the fixture.
    let _lock = COMPILE_LOCK.lock().unwrap();
    austral_cranelift_bridge::auth::set_allow_all();
    let legacy = austral_cranelift_bridge::compile_to_function_named(
        cps.as_ptr(),
        cps.len(),
        "strict_arity".as_ptr(),
        "strict_arity".len(),
    );
    assert!(!legacy.is_null(), "{}", last_error());
}

#[test]
fn strict_entry_refuses_a_non_i64_return() {
    for (byte, named) in [
        (0x00u8, "Unit"),
        (0x02, "Bool"),
        (0x03, "Int32"),
        (0x04, "String"),
        (0x05, "Float64"),
    ] {
        let name = format!("strict_ret_{byte:02x}");
        let cps = cps_v1_sig(&name, 0, byte, &body_return_const(1));
        let ptr = checked(&cps, &name, 0);
        assert!(ptr.is_null(), "return {named} must not be admitted");
        assert!(
            last_error().contains(named),
            "the diagnostic must name {named}: {}",
            last_error()
        );
    }
}

/// A caller expecting one argument cannot be handed a 0-parameter entry.
#[test]
fn strict_entry_refuses_when_the_caller_expects_arguments() {
    let cps = cps_v1_sig("strict_caller_args", 0, 0x01, &body_return_const(1));
    assert!(checked(&cps, "strict_caller_args", 2).is_null());
    assert!(last_error().contains("passes 2"), "{}", last_error());
}

/// A union constructed in tail position is lowered inline, not as an import.
///
/// The Austral lowering emits `return Case(…)` as `0x07` followed by an App of
/// `__union_new`. The tail-call path used to fall through to `declare_import`,
/// so a module returning a one-field union and then a two-field union declared
/// `__union_new` twice with different arities and failed to compile. This test
/// compiles those two shapes in one thread (the engine is process-global, so
/// the declarations persist) and reads the fields back to prove the allocation
/// layout as well.
#[test]
fn tail_position_union_constructions_of_different_arity_compile() {
    let empty = cps_v1_named("tail_union_zero_fields", &body_tail_union(16, 0, &[]));
    let no_fields = compile(&empty);

    let two = cps_v1_named("tail_union_two_fields", &body_tail_union(24, 1, &[7, 9]));
    let with_fields = compile(&two);

    // `__union_new` returns a pointer: tag at offset 0, fields from offset 8.
    let read = |ptr: *const std::ffi::c_void, slot: isize| -> i64 {
        let base = execute(ptr) as *const i64;
        unsafe { *base.offset(slot) }
    };
    assert_eq!(read(no_fields, 0), 0, "tag of the zero-field case");
    assert_eq!(read(with_fields, 0), 1, "tag of the two-field case");
    assert_eq!(read(with_fields, 1), 7, "first field");
    assert_eq!(read(with_fields, 2), 9, "second field");
}

/// A tail self call jumps to the function's restart block instead of
/// recursing. The linear job wrappers await completion with exactly this
/// shape (`poll -> Pending token -> poll again`), and a machine whose device
/// work takes longer than the recursion budget used to overflow the stack.
fn body_tail_self_countdown(fname: &str) -> Vec<u8> {
    let mut then = Vec::new();
    then.push(0x07); // return
    then.push(0x01); // iconst 0
    write_i64(&mut then, 0);

    let mut otherwise = Vec::new();
    otherwise.push(0x07); // return
    otherwise.push(0x04); // App of the function itself
    write_str(&mut otherwise, fname);
    write_u32(&mut otherwise, 1);
    otherwise.push(0x06); // Sub p0 - 1
    otherwise.push(0x02);
    write_str(&mut otherwise, "p0");
    otherwise.push(0x01);
    write_i64(&mut otherwise, 1);

    let mut body = Vec::new();
    body.push(0x08); // if
    body.push(0x14); // CmpEq
    body.push(0x02);
    write_str(&mut body, "p0");
    body.push(0x01);
    write_i64(&mut body, 0);
    write_u32(&mut body, then.len() as u32);
    body.extend(then);
    write_u32(&mut body, otherwise.len() as u32);
    body.extend(otherwise);
    body
}

#[test]
fn a_tail_self_call_does_not_grow_the_stack() {
    let name = "tail_self_countdown";
    let cps = cps_v1_sig(name, 1, 0x01, &body_tail_self_countdown(name));
    let ptr = compile(&cps);
    let countdown: fn(i64) -> i64 = unsafe { std::mem::transmute(ptr) };
    assert_eq!(countdown(5), 0);
    // 1_000_000 frames would overflow an 8 MiB stack; the loop returns.
    assert_eq!(countdown(1_000_000), 0);
}

#[test]
fn modular_subtract_requires_two_operands() {
    let name = "modular_subtract_arity";
    let cps = cps_v1_sig(name, 0, 0x01, &body_call_import("__word_sub64"));
    assert!(checked(&cps, name, 0).is_null());
    assert!(last_error().contains("__word_sub64 needs exactly 2 operands"));
}

#[test]
fn modular_add_requires_two_operands() {
    let name = "modular_add_arity";
    let cps = cps_v1_sig(name, 0, 0x01, &body_call_import("__word_add64"));
    assert!(checked(&cps, name, 0).is_null());
    assert!(last_error().contains("__word_add64 needs exactly 2 operands"));
}

// ── Function values ────────────────────────────────────────────────

/// A CPS v1 module with two functions: `cb` and `entry`, both returning an
/// i64 and taking no parameters. `Var` in `entry` can then name `cb`, which is
/// the shape an Austral function used as a value lowers to.
fn cps_v1_two_functions(cb: &str, cb_body: &[u8], entry: &str, entry_body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331); // magic v1
    write_u32(&mut buf, 2); // func_count
    for (name, body) in [(cb, cb_body), (entry, entry_body)] {
        write_str(&mut buf, name);
        write_u32(&mut buf, 0); // param_count
        buf.push(0x01); // ret_type: Int64
        write_u32(&mut buf, body.len() as u32);
        buf.extend_from_slice(body);
    }
    buf
}

/// Body that returns the value of a bare name (`0x02`), the expression an
/// Austral function used as a value lowers to.
fn body_return_var(name: &str) -> Vec<u8> {
    let mut body = vec![0x07, 0x02];
    write_str(&mut body, name);
    body
}

#[test]
fn a_function_used_as_a_value_resolves_to_its_code_address() {
    let cb = "fnvalue_cb_address";
    let entry = "fnvalue_entry_address";
    let cps = cps_v1_two_functions(cb, &body_return_const(7), entry, &body_return_var(cb));
    let ptr = checked(&cps, entry, 0);
    assert!(!ptr.is_null(), "compile failed: {}", last_error());
    let addr = execute(ptr);
    // The callback's body returns 7; a resolved function *value* is its code
    // address, so 7 (called, not taken) or 0 (unresolved) both fail here.
    assert_ne!(addr, 0, "function value resolved to null");
    assert_ne!(addr, 7, "function value was called, not taken");
}
