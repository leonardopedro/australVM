//! L10: the ring page a host hands a module, and the one-byte store the ring's
//! frame writer needs.
//!
//! `au_ring_page` answers the page `ModuleHost::hand_ring_page` recorded against
//! the module's arena, and `au_store8` writes one byte inside it. Both are
//! runtime symbols rather than CPS opcodes: `store` (0x30) is one 8-byte word
//! per call, and `ipc::Message`'s framing is byte-precise.
//!
//! The arithmetic symbols the same lowering needs are measured here too: `rem`
//! has no CPS opcode, and the signed `div` (0x0B) is not the unsigned division
//! a `Nat64` means, so `au_rem`/`au_udiv`/`au_urem` carry those cases.
//!
//! The two ring tests live in their own binary because an install changes
//! process-wide state — the installed arena, the active arena and the sandbox
//! region — so a test that compiles JS-visible memory in the same process would
//! see this one's arena instead of its own. Inside this binary they take one
//! serial lock, because the same state is shared between them.

use std::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_u32(buf: &mut Vec<u8>, value: u32) {
    buf.extend_from_slice(&value.to_le_bytes());
}

fn write_i64(buf: &mut Vec<u8>, value: i64) {
    buf.extend_from_slice(&value.to_le_bytes());
}

fn write_str(buf: &mut Vec<u8>, text: &str) {
    write_u32(buf, text.len() as u32);
    buf.extend_from_slice(text.as_bytes());
}

/// A CPS v1 module whose one zero-argument function returns `f(args…)`: the
/// shape the Austral lowering emits for a call whose arguments are constants.
fn cps_call(fname: &str, f: &str, args: &[i64]) -> Vec<u8> {
    let mut body = vec![0x07, 0x04];
    write_str(&mut body, f);
    write_u32(&mut body, args.len() as u32);
    for arg in args {
        body.push(0x01);
        write_i64(&mut body, *arg);
    }
    let mut buf = Vec::new();
    write_u32(&mut buf, 0x43505331);
    write_u32(&mut buf, 1);
    write_str(&mut buf, fname);
    write_u32(&mut buf, 0); // param_count
    buf.push(0); // ret_type
    write_u32(&mut buf, body.len() as u32);
    buf.extend_from_slice(&body);
    buf
}

fn last_error() -> String {
    let err = austral_cranelift_bridge::cranelift_last_error();
    if err.is_null() {
        return "unknown error".to_string();
    }
    // SAFETY: a non-null error pointer is the bridge's own C string.
    unsafe { std::ffi::CStr::from_ptr(err) }
        .to_string_lossy()
        .to_string()
}

fn compile(cps: &[u8], fname: &str) -> *const std::ffi::c_void {
    austral_cranelift_bridge::auth::set_allow_all();
    let ptr = austral_cranelift_bridge::compile_to_function_named(
        cps.as_ptr(),
        cps.len(),
        std::ptr::null(),
        0,
    );
    assert!(!ptr.is_null(), "{fname}: compile failed: {}", last_error());
    ptr
}

fn execute(ptr: *const std::ffi::c_void) -> i64 {
    let f: fn() -> i64 = unsafe { std::mem::transmute(ptr) };
    f()
}

/// The page a host handed is the page its module's `au_ring_page` answers, and
/// the answer is per arena: a second module has no page of its own.
#[test]
fn au_ring_page_answers_the_page_recorded_for_the_active_arena() {
    use austral_cranelift_bridge::cps;

    let _serial = serial();
    let base = cps::install_arena(4096).expect("arena installs");
    assert!(cps::set_active_arena(base));
    assert_eq!(cps::ring_page(), None, "no page before one is handed");

    let none = cps_call("ring_page_none", "au_ring_page", &[]);
    let ptr = compile(&none, "ring_page_none");
    assert_eq!(execute(ptr), 0, "no page is 0, never a stale base");

    cps::set_ring_page(base, 512).expect("the page is inside the arena");
    assert_eq!(cps::ring_page(), Some((base, 512)));
    let handed = cps_call("ring_page_handed", "au_ring_page", &[]);
    let ptr = compile(&handed, "ring_page_handed");
    assert_eq!(execute(ptr), base as i64);
    assert_eq!(cps::arena_base_containing(base), Some(base));

    // A second arena has none of its own, so making it active hides the first
    // module's page instead of answering with it.
    let other = cps::install_arena(4096).expect("second arena installs");
    assert!(cps::set_active_arena(other));
    assert_eq!(cps::ring_page(), None);
    let other_module = cps_call("ring_page_other", "au_ring_page", &[]);
    let ptr = compile(&other_module, "ring_page_other");
    assert_eq!(execute(ptr), 0);

    // A page in no installed arena is refused rather than recorded.
    assert!(cps::set_ring_page(16, 512).is_err());
}

/// The remainder symbols answer where `div` has no opinion, and the unsigned
/// pair differs from the signed one exactly above 2^63 — the case that makes
/// sending `Nat64` division to a separate symbol worth a symbol.
#[test]
fn the_unsigned_division_and_remainder_symbols_handle_the_high_bit() {
    let _serial = serial();

    // 2^63 + 1: a `Nat64` above the signed range, `i64::MIN + 1` as a word.
    let above = i64::MIN + 1;
    let unsigned_rem = cps_call("urem_high", "au_urem", &[above, 10]);
    let ptr = compile(&unsigned_rem, "urem_high");
    assert_eq!(
        execute(ptr),
        9,
        "2^63 + 1 is 9 modulo 10 as an unsigned word"
    );
    let signed_rem = cps_call("rem_high", "au_rem", &[above, 10]);
    let ptr = compile(&signed_rem, "rem_high");
    assert_eq!(execute(ptr), -7, "and -7 as a signed one");

    // 2^63 / 2 is 2^62 unsigned; the signed `sdiv` would answer 2^62 - 1.
    let unsigned_div = cps_call("udiv_high", "au_udiv", &[i64::MIN, 2]);
    let ptr = compile(&unsigned_div, "udiv_high");
    assert_eq!((execute(ptr) as u64), 1u64 << 62);

    // A zero divisor answers 0 rather than faulting: every `rem`/`divide`
    // instance checks its divisor before it calls the symbol.
    let zero = cps_call("urem_zero", "au_urem", &[7, 0]);
    let ptr = compile(&zero, "urem_zero");
    assert_eq!(execute(ptr), 0);
}

/// A byte store writes one byte and leaves its neighbours: this is the width
/// the word store (0x30) cannot express.
#[test]
fn au_store8_writes_one_byte_and_refuses_an_address_outside_the_arena() {
    use austral_cranelift_bridge::cps;

    let _serial = serial();
    let base = cps::install_arena(4096).expect("arena installs");
    assert!(cps::set_active_arena(base));

    let write = cps_call("store8_write", "au_store8", &[base as i64, 16, 0x41]);
    let ptr = compile(&write, "store8_write");
    assert_eq!(execute(ptr), 0, "a write inside the arena succeeds");
    // SAFETY: the arena `install_arena` reserved is this process's for the rest
    // of its life, and offsets 15..18 are inside it.
    unsafe {
        assert_eq!(((base + 16) as *const u8).read(), 0x41);
        assert_eq!(((base + 17) as *const u8).read(), 0, "one byte, not eight");
        assert_eq!(
            ((base + 15) as *const u8).read(),
            0,
            "the byte before it too"
        );
    }

    // A negative offset never reaches a mapping.
    let negative = cps_call("store8_negative", "au_store8", &[base as i64, -1, 0x41]);
    let ptr = compile(&negative, "store8_negative");
    assert_eq!(execute(ptr), -1);

    // So is an address in no arena: 16 is below every mapping this process has,
    // and the arena's own guard pages are `PROT_NONE`.
    let outside = cps_call("store8_outside", "au_store8", &[16, 0, 0x41]);
    let ptr = compile(&outside, "store8_outside");
    assert_eq!(execute(ptr), -1);
}
