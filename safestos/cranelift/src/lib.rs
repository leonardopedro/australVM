use cranelift_jit::{ArenaMemoryProvider, JITBuilder, JITModule};
use std::cell::RefCell;
use std::ffi::{c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};

pub use cps::CpsModule;

fn cps_debug(msg: &str) {
    if std::env::var("CPS_DEBUG").is_ok() {
        eprintln!("CPS: {}", msg);
    }
}

/// U10b: the pure adapter runtime lives in `avm-adapter-rt` so a generated
/// adapter cdylib can link it without this crate's dependency graph. The
/// re-exports keep every `austral_cranelift_bridge::<module>` path valid.
pub use avm_adapter_rt::{adapters, callbacks, handles};
#[cfg(feature = "arctic-auth")]
pub mod arctic_auth;
pub mod auth;
pub mod capstd_mod;
pub mod capture;
pub mod channel_contracts;
pub mod cps;
pub mod distributed;
#[cfg(feature = "ecmascript")]
pub mod ecma;
pub mod federation;
pub mod fingerprint;
#[cfg(feature = "gpu-batch")]
pub mod gpu_batch;
#[cfg(feature = "hardware-gate")]
pub mod hardware_gate;
pub mod ipc;
pub mod isa;
pub mod isolation;
pub mod liquid_attest;
pub mod module;
pub mod netstd_mod;
#[cfg(feature = "cedar")]
pub mod policy;
pub mod sandbox;
pub mod tick;
pub mod tidepool_mod;
pub mod ui;
pub mod verification;

#[cfg(feature = "cedar")]
use policy::CEDAR_ENGINE;
#[cfg(feature = "cedar")]
use std::ffi::CStr;

/// When set, a symbol the JIT cannot resolve is bound to
/// [`unresolved_import_thunk`] instead of failing the compile. The caller
/// sets this for *code generation* (`--target-type=c`), where the cell is
/// linked and resolved later: a cross-cell import is an import, not an
/// error, and the emitted CPS is unaffected either way. The thunk aborts if
/// it is ever called, so nothing can run with a symbol that was never
/// resolved. JIT execution targets leave this off and keep the hard failure.
static LINK_TIME_IMPORTS: AtomicBool = AtomicBool::new(false);

/// Bind unresolved imports to a thunk (see [`LINK_TIME_IMPORTS`]).
#[no_mangle]
pub extern "C" fn set_link_time_imports(on: i32) {
    LINK_TIME_IMPORTS.store(on != 0, Ordering::Relaxed);
}

/// The address an unresolved import is bound to in link-time mode. It must
/// never execute: reaching it would mean running a call whose target was
/// never resolved, so it aborts rather than returning a made-up value.
extern "C" fn unresolved_import_thunk() -> ! {
    eprintln!(
        "australVM: called an unresolved import (compiled link-time; the cell's loader must \
         resolve it)"
    );
    std::process::abort()
}

thread_local! {
    static JIT: RefCell<Option<JITModule>> = const { RefCell::new(None) };
    static CURRENT_MODULE: RefCell<Option<CpsModule>> = const { RefCell::new(None) };
    /// X4a: export names this thread's engine has already defined.
    ///
    /// The engine is per-thread and persists for the life of the thread, so two
    /// compiles in one thread that both export `run` collide in the engine's
    /// single symbol namespace. That is what made `JitTest` fail for reasons that
    /// had nothing to do with the code under test, and it is why the test helpers
    /// had to invent distinct function names just to get a green run -- a rename
    /// that hides the defect rather than fixing it.
    ///
    /// Cross-module linking resolves imports by name, so the *first* definition of
    /// a name must keep winning or a library module's symbols stop being
    /// reachable. Hence this is a set of names already taken, not a map to the
    /// owning module: a colliding re-export gets a fresh symbol name and its own
    /// `FuncId`, and imports still resolve to the original.
    static DEFINED_EXPORTS: RefCell<std::collections::HashSet<String>> =
        RefCell::new(std::collections::HashSet::new());
}

/// X4a: drop this thread's JIT engine, discarding every compiled module and the
/// names they claimed.
///
/// This is the "reset the symbol table between tests" half of X4. It exists
/// because the engine is a thread-local: dropping it is the only way to reclaim a
/// symbol name, and a test that wants a pristine namespace should not have to
/// know that internals to get one.
///
/// [`crate::cps::compile_cps_to_clif`] keeps working without calling this -- the
/// namespacing there handles collisions on its own -- so this is for tests and
/// for callers that want the memory back, not a correctness requirement.
pub fn reset_jit() {
    JIT.with(|c| *c.borrow_mut() = None);
    CURRENT_MODULE.with(|m| *m.borrow_mut() = None);
    DEFINED_EXPORTS.with(|s| s.borrow_mut().clear());
}

/// X4a: claim `name` for this thread's engine, returning the symbol name to
/// actually declare under.
///
/// The common case returns `name` untouched. A repeat of an already-defined
/// export gets a unique suffix, so the second module can define and call its own
/// entry point instead of failing to compile. The caller keeps using the
/// *original* name for lookup, so nothing above this needs to know.
pub(crate) fn claim_export_symbol(name: &str) -> String {
    DEFINED_EXPORTS.with(|set| {
        let mut set = set.borrow_mut();
        if set.insert(name.to_string()) {
            return name.to_string();
        }
        // Deterministic suffix: no clock and no RNG, because a JIT symbol table
        // that varied run to run would make "it compiled" untestable.
        let mut n = 2usize;
        loop {
            let candidate = format!("{name}#{n}");
            if set.insert(candidate.clone()) {
                return candidate;
            }
            n += 1;
        }
    })
}

/// X4a: how many export names this thread's engine has claimed.
///
/// Exposed so a test can assert that [`reset_jit`] actually released them,
/// rather than inferring it from a compile that happens to succeed.
pub fn claimed_export_symbol_count() -> usize {
    DEFINED_EXPORTS.with(|s| s.borrow().len())
}

/// The error channel belongs to `avm-adapter-rt` (U10b), so the scalar adapter
/// entry points and the bridge record into the same per-thread slot.
pub(crate) use avm_adapter_rt::set_last_error;

/// Returns a pointer to the last error string (valid until next call), or null if no error.
#[no_mangle]
pub extern "C" fn cranelift_last_error() -> *const std::ffi::c_char {
    avm_adapter_rt::last_error_ptr()
}

/// Clear the last error.
#[no_mangle]
pub extern "C" fn cranelift_clear_error() {
    avm_adapter_rt::clear_last_error();
}

extern "C" {
    fn cell_swap(old_id: u64, new_desc: *const c_void) -> bool;
    fn cell_can_replace(old: *const c_void, new: *const c_void) -> bool;
    fn cell_set_jit_fn_ptr(desc: *mut u8, ptr: *const std::ffi::c_void);
}

// The `au_*` runtime primitives the JIT registers for compiled Austral
// code. They are defined HERE (not extern) so the bridge `.so` is
// self-contained — no undefined symbols for host binaries to supply (which
// otherwise breaks linking on binutils configs that enforce shared-library
// symbol resolution). The OCaml side's `rust_bridge.c` provides identical
// definitions for its own CAMLprims; ELF interposition makes the
// executable's copies win at runtime, so the behavior is unchanged.
/// L2: printing is host work proportional to the text it emits, so a metered
/// guest cannot hand the host a megabyte span to format under a 100-step
/// budget. The call step is already paid at the call site, so this charges only
/// the bytes beyond the first `HOST_BYTES_PER_STEP`: `au_print_int(1)` writes
/// 2 bytes and costs nothing extra, while a 30 KiB byte span costs 117 steps.
fn charge_print_bytes(bytes: usize) {
    crate::cps::global_fuel_charge((bytes as i64) / crate::cps::HOST_BYTES_PER_STEP);
}

#[no_mangle]
pub extern "C" fn au_print_int(i: i64) {
    use std::io::Write;
    let text = i.to_string();
    // The newline `println!` appends is part of what this call writes.
    charge_print_bytes(text.len() + 1);
    println!("{text}");
    let _ = std::io::stdout().flush();
}

/// `au_printf(fmt, value)` — the target of `Austral.Pervasive`'s `Printable`
/// embeds (`au_printf("%li", $1)`).
///
/// The C runtime's `au_printf` is variadic, which a Cranelift i64 call cannot
/// express, so `Compiler_cps` rewrites every embed to this fixed two-word
/// shape: the format string as a CPS string constant (a `{data@0, size@8}`
/// span, the same shape opcode 0x21 builds) and the one argument — or 0 for a
/// format with no conversion (`nil`, `true`, `"\n"`). The format language is
/// the subset the standard library uses: `%i`/`%d`/`%li`, `%u`/`%zu`, `%f`
/// and `%c`, with every other byte copied through. `%f` keeps C's six
/// decimals, so printing a Float64 produces the same text the C backend did.
#[no_mangle]
pub extern "C" fn au_printf(fmt: *const u8, value: i64) -> i64 {
    use std::io::Write;
    if fmt.is_null() {
        return 0;
    }
    let (data, len) = unsafe {
        let words = fmt as *const i64;
        (
            words.read() as *const u8,
            words.add(1).read().max(0) as usize,
        )
    };
    if data.is_null() {
        return 0;
    }
    let format = unsafe { std::slice::from_raw_parts(data, len) };
    // Built before anything is written so the output's byte count (which is
    // what the charge prices) is known, and so an exhausted budget aborts
    // before a partial line reaches stdout. A `Vec<u8>` rather than a `String`
    // keeps literal bytes that are not valid UTF-8 byte-for-byte.
    let mut out_bytes: Vec<u8> = Vec::with_capacity(len);
    let mut i = 0;
    while i < len {
        if format[i] == b'%' && i + 1 < len {
            // Skip the length modifiers `printf` accepts before the conversion
            // (`%li`, `%zu`); the value is one 64-bit word either way.
            let mut j = i + 1;
            while j < len && matches!(format[j], b'l' | b'h' | b'z') {
                j += 1;
            }
            let text = if j < len {
                match format[j] {
                    b'i' | b'd' => Some(value.to_string()),
                    b'u' => Some((value as u64).to_string()),
                    b'f' => Some(format!("{:.6}", f64::from_bits(value as u64))),
                    b'c' => Some(((value as u8) as char).to_string()),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(text) = text {
                out_bytes.extend_from_slice(text.as_bytes());
                i = j + 1;
                continue;
            }
        }
        out_bytes.push(format[i]);
        i += 1;
    }
    charge_print_bytes(out_bytes.len());
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(&out_bytes);
    let _ = out.flush();
    0
}

/// `au_print_bool(value)` — `Printable(Bool).print`'s body branches on the
/// value and prints one of two literals; the CPS lowering folds that branch
/// into this one call (a `%i` conversion would print 1/0 instead of
/// true/false).
#[no_mangle]
pub extern "C" fn au_print_bool(value: i64) {
    use std::io::Write;
    let text = if value != 0 { "true" } else { "false" };
    charge_print_bytes(text.len());
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

/// `au_print_span(span, kind)` — `Printable(Span[B, R]).print` folded into one
/// call. The span is the `{data@0, size@8}` box opcode 0x21 builds (and
/// `au_make_span` allocates); `kind` names the element instance the loop would
/// have called, because a Cranelift call has no dynamic dispatch. The text is
/// what `printSpan`'s body produces: elements separated by one space, each
/// printed by its own `Printable` instance (`Nat32`/`Nat64`/`Index` unsigned,
/// `Int8`–`Int64` signed, floats with C's six decimals, `Bool` as
/// true/false). `Unit` and a span of spans print nothing, matching their
/// `printSpan` bodies.
#[no_mangle]
pub extern "C" fn au_print_span(span: *const u8, kind: i64) {
    use std::io::Write;
    if span.is_null() || !(0..=13).contains(&kind) {
        return;
    }
    let (data, len) = unsafe {
        let words = span as *const i64;
        (
            words.read() as *const u8,
            words.add(1).read().max(0) as usize,
        )
    };
    if data.is_null() {
        return;
    }
    // The element's width, as the lowering's load/store moves it: the kind
    // names the instance, and that instance's memory width follows from it
    // (`Bool` is the C `au_bool_t` byte, `Nat8`/`Int8` one byte, `Nat16`/
    // `Int16` two, `Nat32`/`Int32`/`Float32` four, the rest a word).
    let width = match kind {
        1..=3 => 1,
        4 | 5 => 2,
        6 | 7 | 12 => 4,
        _ => 8,
    };
    // As in `au_printf`, the text is built before it is written so the charge
    // prices exactly the bytes this call emits and an exhausted budget aborts
    // with nothing on stdout.
    let mut out_bytes: Vec<u8> = Vec::with_capacity(len * width);
    for i in 0..len {
        let at = unsafe { data.add(i * width) };
        // `Printable(Nat8).printSpan` prints a byte span as text — one raw
        // byte, no separator — because a `Span[Nat8]` is the string type.
        // Every other element prints with one space between elements, the
        // separator `printSpanElements` writes.
        if kind == 2 {
            let byte = unsafe { std::ptr::read_unaligned(at) };
            out_bytes.push(byte);
            continue;
        }
        if i > 0 {
            out_bytes.push(b' ');
        }
        let text = match kind {
            1 => {
                let v = unsafe { std::ptr::read_unaligned(at) };
                if v != 0 {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            3 => unsafe { std::ptr::read_unaligned(at as *const i8) }.to_string(),
            4 => unsafe { std::ptr::read_unaligned(at as *const u16) }.to_string(),
            5 => unsafe { std::ptr::read_unaligned(at as *const i16) }.to_string(),
            6 => unsafe { std::ptr::read_unaligned(at as *const u32) }.to_string(),
            7 => unsafe { std::ptr::read_unaligned(at as *const i32) }.to_string(),
            8 | 10 | 11 => unsafe { std::ptr::read_unaligned(at as *const u64) }.to_string(),
            9 => unsafe { std::ptr::read_unaligned(at as *const i64) }.to_string(),
            12 => {
                let bits = unsafe { std::ptr::read_unaligned(at as *const u32) };
                format!("{:.6}", f64::from(f32::from_bits(bits)))
            }
            _ => {
                let bits = unsafe { std::ptr::read_unaligned(at as *const u64) };
                format!("{:.6}", f64::from_bits(bits))
            }
        };
        out_bytes.extend_from_slice(text.as_bytes());
    }
    charge_print_bytes(out_bytes.len());
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(&out_bytes);
    let _ = out.flush();
}

/// L2: ending a metered module is host work — one formatted diagnostic and the
/// write that carries it — so it costs one step, charged before the text is
/// built. Constant rather than proportional to the code: the argument is a
/// value, not a byte count.
#[no_mangle]
pub extern "C" fn au_exit(code: i64) {
    crate::cps::global_fuel_charge(1);
    eprintln!("Austral: Exit with code {code}");
}

/// PLAN_lfi.md L2: the metered path's terminal. A module that exhausts its
/// fuel is not allowed to continue, and the abort is deliberate: it is the
/// same uncatchable failure the arithmetic traps use, so a guest cannot
/// turn a budget into a recoverable branch and spin on it.
#[no_mangle]
pub extern "C" fn au_fuel_exhausted() {
    eprintln!("Austral: Fuel budget exhausted");
    std::process::abort();
}

/// PLAN_lfi.md L2: the shared tail-call budget's runtime step.
#[no_mangle]
pub extern "C" fn au_fuel_step() {
    crate::cps::global_fuel_step();
}

/// PLAN_lfi.md L2: the host-work half of the same budget. A kernel call spends
/// the bytes its last argument declares *before* it runs, and the allocators
/// spend the bytes they hand out, so a long host call is not free.
#[no_mangle]
pub extern "C" fn au_fuel_charge(steps: i64) {
    crate::cps::global_fuel_charge(steps);
}

/// PLAN_lfi.md L2: re-arm the shared call budget at an entry point. A host
/// that invokes an entry more than once calls this before each invocation;
/// `budget <= 0` disarms it (the compiler's own path).
#[no_mangle]
pub extern "C" fn austral_reset_fuel(budget: i64) {
    crate::cps::set_global_fuel(if budget > 0 { Some(budget) } else { None });
}

/// PLAN_lfi.md L3: install the arena `__sandbox_load`/`__sandbox_store`
/// clamp against. `limit` is a byte count; zero clears the region and makes
/// the intrinsics refuse to compile.
#[no_mangle]
pub extern "C" fn austral_set_sandbox_region(base: u64, limit: u64) {
    crate::cps::set_sandbox_region(base, limit);
}

/// EX7c: C-stub entry points so the executable's interposed `au_alloc`/`au_free`
/// use the same active-arena path as the bridge's own definitions (rather than
/// bypassing it with `malloc`/`free`). With no arena installed this is the
/// same libc allocation as before.
#[no_mangle]
pub extern "C" fn austral_runtime_alloc(size: i64) -> *mut u8 {
    au_alloc(size)
}

#[no_mangle]
pub extern "C" fn austral_runtime_free(ptr: *mut u8) {
    au_free(ptr)
}

/// EX7c: reserve a fresh module arena and make it active, returning its base
/// (0 on refusal) so the differential oracle can measure the real allocation
/// high-water mark (`austral_arena_used`) after executing a module.
#[no_mangle]
pub extern "C" fn austral_install_arena(size: i64) -> u64 {
    if size <= 0 {
        return 0;
    }
    match crate::cps::install_arena(size as usize) {
        Ok(base) => {
            crate::cps::set_active_arena(base);
            base
        }
        Err(_) => 0,
    }
}

/// EX7c: bytes handed out from the active arena so far (the bump arena never
/// frees, so this is the high-water mark of executed allocations).
#[no_mangle]
pub extern "C" fn austral_arena_used() -> u64 {
    crate::cps::arena_used().unwrap_or(0) as u64
}

/// PLAN_lfi.md L6: the module heap.
///
/// Every record, union and span a CPS module allocates comes through here, so
/// when a hosted compile has installed an arena this is what makes those
/// pointers live inside the region `__sandbox_load`/`__sandbox_store` clamp
/// against. With no arena (the compiler's own path, every unit test) is it the
/// same `malloc` it always was, so nothing that never asked for checked memory
/// changes behaviour.
#[no_mangle]
pub extern "C" fn au_alloc(size: i64) -> *mut u8 {
    if size <= 0 {
        return std::ptr::null_mut();
    }
    // L2: handing out `size` bytes is host work proportional to `size`, so it
    // is charged before the allocation: a metered guest cannot ask the host for
    // more memory than its remaining budget pays for. Unmetered runs have no
    // armed counter and this is a no-op.
    crate::cps::global_fuel_charge(1 + size / crate::cps::HOST_BYTES_PER_STEP);
    match crate::cps::arena_alloc(size as usize) {
        crate::cps::ArenaAlloc::NotInstalled => unsafe { libc::malloc(size as usize) as *mut u8 },
        crate::cps::ArenaAlloc::Ok(ptr) => ptr,
        crate::cps::ArenaAlloc::Exhausted => arena_exhausted(size as usize),
    }
}

/// The arena is a hard budget, so exhaustion is a visible refusal rather than
/// a null pointer the lowering would store through. A module cannot catch
/// this: the CPS lowering has no null check after `__record_new`, and a
/// half-written record is worse than a stopped process.
fn arena_exhausted(size: usize) -> ! {
    let total = crate::cps::arena_size().unwrap_or(0);
    let used = crate::cps::arena_used().unwrap_or(0);
    eprintln!(
        "Austral: LFI-6001: arena exhausted ({used} of {total} bytes used); a module \
         cannot allocate {size} more bytes"
    );
    std::process::abort();
}

/// `au_calloc(element_size, count)` — the target of the `allocateBuffer`
/// intrinsic (`@embed(…, "au_calloc($1, $2)", sizeof(T), count)`). Zeroed, and
/// a zero or overflowing size yields null, which `nullCheck` reports rather
/// than an allocation the caller would go on to write through.
#[no_mangle]
pub extern "C" fn au_calloc(elem_size: i64, count: i64) -> *mut u8 {
    if elem_size <= 0 || count <= 0 {
        return std::ptr::null_mut();
    }
    let total = match elem_size.checked_mul(count) {
        Some(total) if total > 0 => total,
        _ => return std::ptr::null_mut(),
    };
    // L2: same rule as `au_alloc` — zeroing `total` bytes is host work.
    crate::cps::global_fuel_charge(1 + total / crate::cps::HOST_BYTES_PER_STEP);
    match crate::cps::arena_alloc(total as usize) {
        crate::cps::ArenaAlloc::NotInstalled => unsafe {
            libc::calloc(1, total as usize) as *mut u8
        },
        crate::cps::ArenaAlloc::Ok(ptr) => {
            // Arena pages are zeroed only on first touch, and a slot reused after
            // a free would hand back stale bytes: `calloc`'s contract is grown
            // here rather than assumed.
            unsafe { std::ptr::write_bytes(ptr, 0, total as usize) };
            ptr
        }
        crate::cps::ArenaAlloc::Exhausted => arena_exhausted(total as usize),
    }
}

/// `au_make_span(data, size)` — the target of `Memory.span`/`spanWrite`'s
/// `@embed(…, "au_make_span($1, $2)", …)`.
///
/// The C back end returns the 16-byte `au_span_t` by value, which the
/// i64-centric JIT cannot pass; the CPS representation of a span is instead a
/// pointer to a heap `{data@0, size@8}` struct (the same shape opcode 0x21
/// builds for a string literal, and the shape the span index lowering reads
/// slot 0 of). So this allocates that struct through `au_alloc` — the module
/// arena, when one is installed — and writes both words into it.
#[no_mangle]
pub extern "C" fn au_make_span(data: i64, size: i64) -> *mut u8 {
    let span = au_alloc(16);
    if span.is_null() {
        return span;
    }
    unsafe {
        let words = span as *mut i64;
        words.write(data);
        words.add(1).write(size);
    }
    span
}

/// `au_ring_page()` — the base of the ring control page the host handed this
/// module (`ModuleHost::hand_ring_page`, PLAN_lfi.md L9).
///
/// L10's entry argument is not enough on its own: an `.aum` entrypoint takes a
/// `RootCapability` or nothing (`lib/Entrypoint.ml`), so the four words
/// `modhost --ring-page` appends reach a synthesized CPS module only. This
/// symbol is how a module written in the source language names the page it was
/// given: `hand_ring_page` records the page against the arena it was allocated
/// in, and this answers for the *active* arena, so two hosted modules cannot see
/// each other's page. `0` means "no page", never "page at zero": the arena's
/// guards are `PROT_NONE` and no page is ever mapped at address 0.
#[no_mangle]
pub extern "C" fn au_ring_page() -> i64 {
    match crate::cps::ring_page() {
        Some((page, _)) => page as i64,
        None => 0,
    }
}

/// `au_store8(base, at, value)` — write the low byte of `value` at `base + at`.
///
/// The CPS `store` (opcode 0x30) is one 8-byte word per call, which is why a
/// byte-precise writer (the ring's `ipc::Message` framing) cannot be expressed
/// with it. This is that store at one-byte width, and it is bounded exactly as
/// the word store is: the address must land inside an installed arena, so a
/// module can write its own sealed region and nothing else. It grants no
/// capability the word store did not — a module already writes words there.
///
/// Returns `0` on a write and `-1` without writing when the address is negative,
/// overflows, or lies outside every installed arena.
#[no_mangle]
pub extern "C" fn au_store8(base: i64, at: i64, value: i64) -> i64 {
    if at < 0 {
        return -1;
    }
    let addr = match (base as u64).checked_add(at as u64) {
        Some(addr) => addr,
        None => return -1,
    };
    if !crate::cps::arena_owns(addr) {
        return -1;
    }
    // SAFETY: `arena_owns` says `addr` is inside a mapping this process owns for
    // the rest of its life, so one byte at it is writable; the module's arena has
    // no `PROT_NONE` page inside it, only the two guards outside its range.
    unsafe { (addr as *mut u8).write(value as u8) };
    0
}

/// `au_rem(a, b)` — the remainder `a % b`, the dual of opcode 0x0B (`div`).
///
/// The ISA has a division opcode and no remainder one (the opcode table is
/// closed and `scripts/isa-census` pins it, so adding one is a larger change
/// than this needs), and `Austral.Pervasive`'s `rem` instances are the embed
/// `($1 % $2)`, which used to fall to an `__embed` the JIT cannot resolve. A
/// zero divisor answers `0` rather than faulting: every `rem` instance checks
/// its divisor first, and the write path that needs this one divides by a
/// constant. `wrapping_rem` also makes `i64::MIN % -1` defined, which `rem`
/// itself is not.
#[no_mangle]
pub extern "C" fn au_rem(a: i64, b: i64) -> i64 {
    if b == 0 {
        0
    } else {
        a.wrapping_rem(b)
    }
}

/// `au_udiv(a, b)` — the unsigned division the `Nat*`/`Index`/`ByteSize`
/// instances of `trappingDivide` mean. Opcode 0x0B is `sdiv`, which is exact
/// for `Int*` and differs above 2^63 for the unsigned types, so the lowering
/// sends those here instead: the words are reinterpreted, divided and handed
/// back, which is what the C backend renders for the same embed. A zero divisor
/// answers `0` — the instance checks it and aborts before this call.
#[no_mangle]
pub extern "C" fn au_udiv(a: i64, b: i64) -> i64 {
    if b == 0 {
        0
    } else {
        (a as u64).wrapping_div(b as u64) as i64
    }
}

/// `au_urem(a, b)` — the unsigned twin of [`au_rem`], for the same reason: `%`
/// on a `Nat64` with the high bit set is not the signed remainder.
#[no_mangle]
pub extern "C" fn au_urem(a: i64, b: i64) -> i64 {
    if b == 0 {
        0
    } else {
        (a as u64).wrapping_rem(b as u64) as i64
    }
}

/// Arena memory is never returned to the allocator (a bump arena has no free
/// list); a pointer outside the arena is still the system allocator's, which is
/// what keeps the compiler path and the unit tests' `au_free` correct.
#[no_mangle]
pub extern "C" fn au_free(ptr: *mut u8) {
    if ptr.is_null() || crate::cps::arena_owns(ptr as u64) {
        return;
    }
    // L2: returning system memory is host work, and a constant amount of it:
    // one step, charged before the allocator call. Nothing is charged for the
    // two cases above, where this call hands nothing back.
    crate::cps::global_fuel_charge(1);
    unsafe { libc::free(ptr as *mut libc::c_void) }
}

// The `Austral.Pervasive::trapping*` arithmetic intrinsics. The CPS compiler
// lowers `+`/`-`/`*`/`/` on Int64 to calls to these typeclass methods (the
// OCaml native compiler implements them via `__builtin_*_overflow` + `abort`);
// the JIT must provide the same symbols or any module using arithmetic fails
// to finalize with "can't resolve symbol Austral.Pervasive::trappingAdd".
// Semantics mirror BuiltInModules.ml: abort on overflow / divide by zero.
//
// L2: each one is constant charge — one step for the one host operation,
// charged at entry, whether or not it aborts. The `+`/`-`/`*` CPS opcodes
// reach their `trapping*` symbol only on the overflow branch (a call step is
// paid at the call site), and the `/` call form pays its own call step, so the
// charge prices the intrinsic's own work and not the caller's.
fn trapping_abort(what: &str) -> ! {
    eprintln!("Austral: {what}");
    std::process::abort();
}

#[no_mangle]
pub extern "C" fn au_trapping_add(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    match lhs.checked_add(rhs) {
        Some(v) => v,
        None => trapping_abort("Overflow in trappingAdd (Int64)"),
    }
}

#[no_mangle]
pub extern "C" fn au_trapping_subtract(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    match lhs.checked_sub(rhs) {
        Some(v) => v,
        None => trapping_abort("Overflow in trappingSubtract (Int64)"),
    }
}

#[no_mangle]
pub extern "C" fn au_trapping_multiply(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    match lhs.checked_mul(rhs) {
        Some(v) => v,
        None => trapping_abort("Overflow in trappingMultiply (Int64)"),
    }
}

/// The trappingDivide decision, as a pure function so the abort path is
/// unit-testable: `Some(v)` when the division is defined, `None` for both
/// division by zero and the `i64::MIN / -1` overflow case. The extern symbol
/// aborts on `None`; keep the two in lockstep.
fn trapping_divide_checked(lhs: i64, rhs: i64) -> Option<i64> {
    lhs.checked_div(rhs)
}

#[no_mangle]
pub extern "C" fn au_trapping_divide(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    match trapping_divide_checked(lhs, rhs) {
        // `checked_div` returns None for BOTH division by zero AND overflow
        // (`i64::MIN / -1`). The raw `lhs / rhs` form silently wrapped to
        // `i64::MIN` in release builds and — worse — panicked in debug
        // builds, unwinding through the JIT-compiled caller's frame (which
        // has no unwind tables) on its way out. Both must abort per the
        // trapping contract (mirrors BuiltInModules.ml), so we funnel them
        // through the same `trapping_abort` path.
        Some(v) => v,
        None => trapping_abort("Overflow or division by zero in trappingDivide (Int64)"),
    }
}

// The `Float64` instance of `TrappingArithmetic`. CPS-lowered `+ - * /` on
// Float64 call these by name (`Compiler_cps.float_arith_symbol`): the integer
// intrinsics above would add the IEEE bit patterns as integers. Values are the
// f64 bits in a 64-bit word, in and out, which is the only float transport this
// JIT has. Semantics mirror `BuiltInModules.ml`'s `instance
// TrappingArithmetic(Float64)`: IEEE arithmetic for `+ - *`, and a division by
// zero aborts, exactly as the native compiler's `if (rhs == 0.0) abort` does.
//
// L2: every function in this group — arithmetic, comparison, width conversion —
// is one host operation on its two words, so each charges one step at entry,
// before the work. The CPS call that reached it paid its own call step; this
// is the cost of the intrinsic, so a float-heavy guest cannot do unbounded
// host work through a chain of free calls.
fn f64_div_checked(lhs: u64, rhs: u64) -> Option<u64> {
    let rhs = f64::from_bits(rhs);
    if rhs == 0.0 {
        None
    } else {
        Some((f64::from_bits(lhs) / rhs).to_bits())
    }
}

#[no_mangle]
pub extern "C" fn au_f64_add(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) + f64::from_bits(rhs)).to_bits()
}

#[no_mangle]
pub extern "C" fn au_f64_subtract(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) - f64::from_bits(rhs)).to_bits()
}

#[no_mangle]
pub extern "C" fn au_f64_multiply(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) * f64::from_bits(rhs)).to_bits()
}

#[no_mangle]
pub extern "C" fn au_f64_divide(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    match f64_div_checked(lhs, rhs) {
        Some(v) => v,
        None => trapping_abort("Division by zero in trappingDivide (Float64)"),
    }
}

// The `MComparison` half of the same story. The CPS comparison opcodes are
// `icmp` on the 64-bit word, which orders an f64's *bit pattern*: right for
// positive values, reversed between two negatives (`-2.0` = 0xC000… sorts
// below `-1.0` = 0xBFF0… as an unsigned word, but as a *signed* word above it),
// and `Eq` on bits calls `-0.0` unequal to `0.0` and a NaN equal to itself. CPS-lowered comparisons on a float operand call these instead; each
// returns the same one-word boolean the opcodes do (0 or 1), so nothing above
// knows the difference. IEEE semantics, NaN included: every comparison with a
// NaN is false except `!=`.
#[no_mangle]
pub extern "C" fn au_f64_lt(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) < f64::from_bits(rhs)) as u64
}

#[no_mangle]
pub extern "C" fn au_f64_le(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) <= f64::from_bits(rhs)) as u64
}

#[no_mangle]
pub extern "C" fn au_f64_gt(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) > f64::from_bits(rhs)) as u64
}

#[no_mangle]
pub extern "C" fn au_f64_ge(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) >= f64::from_bits(rhs)) as u64
}

#[no_mangle]
pub extern "C" fn au_f64_eq(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) == f64::from_bits(rhs)) as u64
}

#[no_mangle]
pub extern "C" fn au_f64_ne(lhs: u64, rhs: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(lhs) != f64::from_bits(rhs)) as u64
}

/// Widen a Float32 word to an f64 word. A Float32 word is the f32 bits
/// zero-extended (the adapter ABI refuses a word with bits above 31), so the
/// low 32 bits are decoded and the upper half is ignored rather than trusted.
#[no_mangle]
pub extern "C" fn au_f32_to_f64(bits: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    f64::to_bits(f32::from_bits((bits & 0xffff_ffff) as u32) as f64)
}

/// Narrow an f64 word to a Float32 word: f32 bits zero-extended, the ABI's
/// `F32` decode shape. The cast rounds to nearest-even, like C.
#[no_mangle]
pub extern "C" fn au_f64_to_f32(bits: u64) -> u64 {
    crate::cps::global_fuel_charge(1);
    (f64::from_bits(bits) as f32).to_bits() as u64
}

/// Register the `au_f64_*` float primitives and the two width conversions on a
/// JIT builder. Every builder that can host CPS code needs them: `austral`'s
/// initial one and its hotswap one in this file, and the module host's in
/// `module.rs`. The Float32 lowering is a chain over these: widen, `au_f64_*`,
/// narrow.
pub(crate) fn register_float_symbols(builder: &mut JITBuilder) {
    builder.symbol("au_f64_add", au_f64_add as *const u8);
    builder.symbol("au_f64_subtract", au_f64_subtract as *const u8);
    builder.symbol("au_f64_multiply", au_f64_multiply as *const u8);
    builder.symbol("au_f64_divide", au_f64_divide as *const u8);
    builder.symbol("au_f64_lt", au_f64_lt as *const u8);
    builder.symbol("au_f64_le", au_f64_le as *const u8);
    builder.symbol("au_f64_gt", au_f64_gt as *const u8);
    builder.symbol("au_f64_ge", au_f64_ge as *const u8);
    builder.symbol("au_f64_eq", au_f64_eq as *const u8);
    builder.symbol("au_f64_ne", au_f64_ne as *const u8);
    builder.symbol("au_f32_to_f64", au_f32_to_f64 as *const u8);
    builder.symbol("au_f64_to_f32", au_f64_to_f32 as *const u8);
}

/// Float64 arithmetic over the CPS one-word representation (remote naming).
/// L2: one host operation each, so each charges one step at entry.
fn float_bits(lhs: i64, rhs: i64) -> (f64, f64) {
    (f64::from_bits(lhs as u64), f64::from_bits(rhs as u64))
}

#[no_mangle]
pub extern "C" fn au_fadd(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    let (a, b) = float_bits(lhs, rhs);
    (a + b).to_bits() as i64
}

#[no_mangle]
pub extern "C" fn au_fsub(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    let (a, b) = float_bits(lhs, rhs);
    (a - b).to_bits() as i64
}

#[no_mangle]
pub extern "C" fn au_fmul(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    let (a, b) = float_bits(lhs, rhs);
    (a * b).to_bits() as i64
}

#[no_mangle]
pub extern "C" fn au_fdiv(lhs: i64, rhs: i64) -> i64 {
    crate::cps::global_fuel_charge(1);
    let (a, b) = float_bits(lhs, rhs);
    (a / b).to_bits() as i64
}

/// Register the `Austral.Pervasive::trapping*` arithmetic intrinsics on a
/// JIT builder (both the initial and the hotswap builders must carry them).
fn register_trapping_symbols(builder: &mut JITBuilder) {
    builder.symbol(
        "Austral.Pervasive::trappingAdd",
        au_trapping_add as *const u8,
    );
    builder.symbol(
        "Austral.Pervasive::trappingSubtract",
        au_trapping_subtract as *const u8,
    );
    builder.symbol(
        "Austral.Pervasive::trappingMultiply",
        au_trapping_multiply as *const u8,
    );
    builder.symbol(
        "Austral.Pervasive::trappingDivide",
        au_trapping_divide as *const u8,
    );
    // `au_` names are free in `check_call_permission` and are what
    // `Compiler_cps.float_arith_helper` emits for Float64 operands.
    builder.symbol("au_fadd", au_fadd as *const u8);
    builder.symbol("au_fsub", au_fsub as *const u8);
    builder.symbol("au_fmul", au_fmul as *const u8);
    builder.symbol("au_fdiv", au_fdiv as *const u8);
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn __au_swap_module(old_id: u64, new_desc: *const c_void) -> i64 {
    unsafe {
        if cell_swap(old_id, new_desc) {
            1
        } else {
            0
        }
    }
}

/// Virtual-address bytes reserved up front for the JIT's code, rodata and
/// writable data (installed by [use_arena_memory]).
///
/// Why an arena at all: cranelift-jit's default `SystemMemoryProvider`
/// allocates executable buffers from `malloc` — i.e. the process `[heap]` —
/// and on hosts where SELinux is enforcing, `execheap` denies the RW→RX
/// `mprotect` over heap pages (`EACCES`), so *every* JIT finalization fails
/// with `unable to make memory readable+executable` (this is what made all
/// of JitTest fail on such hosts, while a fresh `mmap` region transitions
/// fine under ordinary `execmem` permission). `ArenaMemoryProvider` reserves
/// one anonymous `PROT_NONE` mapping instead (region → `mmap`), commits it
/// page by page, and hands out code/data slices from it.
///
/// The reservation is virtual-only until touched, spans code + rodata +
/// writable data alike, and exhaustion surfaces as the ordinary backend
/// error "pre-allocated jit memory region exhausted" — a normal `Err`, not
/// undefined behavior.
const JIT_ARENA_SIZE: usize = 1 << 32; // 4 GiB of address space, committed on demand

/// Install the arena memory provider on [builder] (rationale: [JIT_ARENA_SIZE]).
/// Every `JITModule::new` in this crate must be preceded by this call.
pub(crate) fn use_arena_memory(builder: &mut JITBuilder) -> Result<(), String> {
    builder.memory_provider(Box::new(
        ArenaMemoryProvider::new_with_size(JIT_ARENA_SIZE)
            .map_err(|e| format!("JIT arena reservation failed: {e}"))?,
    ));
    Ok(())
}

/// PLAN_lfi.md L4: `AVM_LFI_BTI=1` asks for AArch64 branch-target
/// identification (a `bti c` landing pad at every function entry).
pub fn bti_requested() -> bool {
    std::env::var("AVM_LFI_BTI").as_deref() == Ok("1")
}

/// PLAN_lfi.md L5: `AVM_LFI_PINNED_REG=1` reserves the AArch64 sandbox base
/// register instead of asking `regalloc2` to avoid it.
///
/// L5's decided route is **neither** a vendored Cranelift nor a post-codegen
/// rewriter: cranelift-codegen 0.138 already exposes the two seams the
/// adaptation needs. `enable_pinned_reg` removes x21 from register allocation
/// (`create_reg_env`), and x18 is not allocatable at all in the AArch64 machine
/// environment ("x18 could be used by the platform to carry inter-procedural
/// state"). What is left is to *use* x21 as the arena base through
/// `set_pinned_reg`/`get_pinned_reg`, which the L3 checked-memory lowering can
/// reach without touching regalloc. This function starts the ABI work at its
/// safe end: reserve x21 so no compiled function can allocate, spill or clobber
/// it. Until the host sets x21 at entry, the base still comes from a CLIF
/// constant, so enabling this reserves the register without changing the code
/// the unpinned path emits.
pub fn pinned_reg_requested() -> bool {
    std::env::var("AVM_LFI_PINNED_REG").as_deref() == Ok("1")
}

/// PLAN_lfi.md L5: the arena base a JIT entry puts in x21.
///
/// `None` when no region is configured; the entry then leaves 0 in x21, which
/// is a value no checked access can reach because the L3 intrinsics refuse to
/// compile without a region.
pub fn pinned_reg_entry_base() -> i64 {
    crate::cps::sandbox_arena_base().unwrap_or(0)
}

/// PLAN_lfi.md L5: enter compiled code at `ptr` with the sandbox base in x21.
///
/// This is what makes reserving x21 useful: the sandbox base stops being a
/// per-compile constant and becomes a value the host supplies at entry, so one
/// compiled cell can serve any arena the host maps. The call is a trampoline
/// in inline assembly because x21 has to be set *after* the last Rust-emitted
/// instruction and before the first compiled one — LLVM does not know x21 is
/// reserved and may use it as an ordinary register anywhere in between.
///
/// Without `AVM_LFI_PINNED_REG=1` this is the ordinary dispatch, untouched, so
/// the pinned CPS/obj digests do not move.
///
/// # Safety
///
/// `ptr` must be the entry of a finalized cell from this process's JIT
/// (`compile_cps_to_clif` keeps those alive by leaking the module), and `args`
/// must match that entry's declared parameter list. Calling through a pointer
/// from a module that has been dropped, or with the wrong arity, is undefined
/// behaviour: the callee reads registers the caller never set.
pub unsafe fn enter_jit(ptr: usize, args: &[i64]) -> i64 {
    unsafe { enter_jit_in(pinned_reg_entry_base() as u64, ptr, args) }
}

/// Enter compiled code with `base` as the module's arena (L6).
///
/// `base` is the region [`crate::cps::install_arena`] reserved for *this*
/// module's compile, so two hosted modules never run against one heap: x21 (and
/// the unpinned immediate, which was compiled from the same base) is this
/// module's region, and `au_alloc` allocates from it because it is made active
/// here. A `base` of 0 means "no arena" and leaves the active one alone.
///
/// # Safety
///
/// All of [`enter_jit`]'s obligations hold for `ptr` and `args`. In addition,
/// a non-zero `base` must be a region this process reserved through
/// [`crate::cps::install_arena`], of the size the compiled cell was built for,
/// and it must stay mapped and exclusively this cell's for the whole call —
/// every allocation the cell makes comes out of it, and a region that is
/// freed or shared underneath the callee is undefined behaviour.
pub unsafe fn enter_jit_in(base: u64, ptr: usize, args: &[i64]) -> i64 {
    if base != 0 {
        crate::cps::set_active_arena(base);
    }
    #[cfg(target_arch = "aarch64")]
    {
        if pinned_reg_requested() {
            return unsafe { pinned_entry_call(base as i64, ptr, args) };
        }
    }
    unsafe { crate::module::raw_call_jit_function(ptr, args) }
}

/// Set x21 to `base`, call, restore the caller's x21.
///
/// The arity ladder mirrors the plain dispatch: AArch64 passes i64 arguments
/// in x0…x3, which are exactly the registers named here. `clobber_abi("C")`
/// covers everything else the callee may use, so LLVM cannot keep a live value
/// in a register the compiled function overwrites. The host's own x21 is held
/// on the stack rather than in a register, so the trampoline needs no scratch
/// register.
///
/// The operands are pinned to x9/x10 and x21 is declared written, because
/// LLVM does not know x21 is reserved: with a generic `reg` operand the
/// allocator may put the call target in x21, and `mov x21, {base}` would
/// clobber it before `blr`. Restoring x21 afterwards is also what keeps the
/// trampoline correct while treating x21 as clobbered.
#[cfg(target_arch = "aarch64")]
pub(crate) unsafe fn pinned_entry_call(base: i64, ptr: usize, args: &[i64]) -> i64 {
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    match args.len() {
        0 => {
            let ret: i64;
            unsafe {
                core::arch::asm!(
                    "str x21, [sp, #-16]!",
                    "mov x21, x9",
                    "blr x10",
                    "ldr x21, [sp], #16",
                    in("x9") base,
                    in("x10") ptr,
                    lateout("x0") ret,
                    lateout("x21") _,
                    clobber_abi("C"),
                )
            };
            ret
        }
        1 => {
            let ret: i64;
            unsafe {
                core::arch::asm!(
                    "str x21, [sp, #-16]!",
                    "mov x21, x9",
                    "blr x10",
                    "ldr x21, [sp], #16",
                    in("x9") base,
                    in("x10") ptr,
                    inout("x0") a(0) => ret,
                    lateout("x21") _,
                    clobber_abi("C"),
                )
            };
            ret
        }
        2 => {
            let ret: i64;
            unsafe {
                core::arch::asm!(
                    "str x21, [sp, #-16]!",
                    "mov x21, x9",
                    "blr x10",
                    "ldr x21, [sp], #16",
                    in("x9") base,
                    in("x10") ptr,
                    inout("x0") a(0) => ret,
                    in("x1") a(1),
                    lateout("x21") _,
                    clobber_abi("C"),
                )
            };
            ret
        }
        _ => {
            let ret: i64;
            unsafe {
                core::arch::asm!(
                    "str x21, [sp, #-16]!",
                    "mov x21, x9",
                    "blr x10",
                    "ldr x21, [sp], #16",
                    in("x9") base,
                    in("x10") ptr,
                    inout("x0") a(0) => ret,
                    in("x1") a(1),
                    in("x2") a(2),
                    in("x3") a(3),
                    lateout("x21") _,
                    clobber_abi("C"),
                )
            };
            ret
        }
    }
}

/// PLAN_lfi.md L4/L5: apply the ISA-level settings before `finish`.
///
/// Since cranelift-codegen 0.138 `use_bti` belongs to the *ISA* settings
/// group, not the shared one: `settings::builder()` is target-agnostic and
/// rejects it (`BadName("use_bti")`), so it has to be set on the target's own
/// `IsaBuilder`. `bti_applies` is the caller's statement that this ISA has the
/// setting (it is only meaningful for AArch64), which keeps the opt-in
/// fail-closed instead of silently compiling without pads.
///
/// `enable_pinned_reg` is a *shared* setting, so it goes through the same
/// `Configurable` seam; it is only meaningful for AArch64, and asking for it
/// on any other ISA is refused rather than silently ignored.
///
/// `use_csdb` is set unconditionally on AArch64 because the checked memory
/// lowering exists on every AArch64 compile, whether or not the module turns
/// out to need it. Measured (`cell_capture`'s
/// `aarch64_spectre_guard_clamp_carries_a_csdb_barrier`): with the setting off
/// — its default — `select_spectre_guard` lowers to a bare `csel`, which is a
/// select but not a speculation barrier. The setting only changes code that
/// contains a spectre guard, so it does not move the bytes of a module that has
/// none. A Cranelift without the setting is refused rather than allowed to
/// compile the clamp without the barrier.
pub fn apply_isa_hardening<T>(
    builder: &mut cranelift_codegen::isa::IsaBuilder<T>,
    bti_applies: bool,
) -> Result<(), String> {
    if pinned_reg_requested() && !bti_applies {
        return Err(
            "AVM_LFI_PINNED_REG=1 is only defined for AArch64; refusing to \
                    reserve x21 on a non-AArch64 target"
                .to_string(),
        );
    }
    if bti_applies {
        cranelift_codegen::settings::Configurable::set(builder, "use_csdb", "true").map_err(
            |e| {
                format!(
                    "this Cranelift build has no use_csdb ISA setting ({e:?}); refusing to \
                     lower select_spectre_guard without a speculation barrier"
                )
            },
        )?;
    }
    if !(bti_applies && bti_requested()) {
        return Ok(());
    }
    cranelift_codegen::settings::Configurable::set(builder, "use_bti", "true").map_err(|e| {
        format!(
            "AVM_LFI_BTI=1 is set but this Cranelift build has no use_bti ISA setting \
             ({e:?}); refuse rather than run without landing pads"
        )
    })
}

/// PLAN_lfi.md L4/L5: the shared flags every JIT builder uses.
///
/// The pinned-register reservation lives here, not on the ISA builder:
/// `enable_pinned_reg` is a *shared* setting, so `IsaBuilder::set` rejects
/// it with `BadName("enable_pinned_reg")` and silently building the flags
/// would drop the reservation. Setting it before `Flags::new` is what makes
/// the refusal an error rather than a no-op.
pub fn hardened_flags() -> Result<cranelift_codegen::settings::Flags, String> {
    let mut builder = cranelift_codegen::settings::builder();
    if pinned_reg_requested() {
        cranelift_codegen::settings::Configurable::set(&mut builder, "enable_pinned_reg", "true")
            .map_err(|e| {
            format!(
                "AVM_LFI_PINNED_REG=1 is set but this Cranelift build cannot reserve \
                 the pinned register ({e:?}); refuse rather than promise it"
            )
        })?;
    }
    Ok(cranelift_codegen::settings::Flags::new(builder))
}

#[no_mangle]
pub extern "C" fn cranelift_init() -> i64 {
    JIT.with(|cell| {
        if cell.borrow().is_some() {
            return 1;
        }

        match (|| -> Result<JITModule, String> {
            let mut target_builder =
                cranelift_native::builder().map_err(|e| format!("Native builder failed: {}", e))?;
            apply_isa_hardening(&mut target_builder, cfg!(target_arch = "aarch64"))?;
            let isa = target_builder
                .finish(hardened_flags()?)
                .map_err(|e| format!("ISA finish failed: {}", e))?;
            let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
            use_arena_memory(&mut builder)?;

            // Cross-cell imports: in link-time mode bind an unknown symbol to
            // a trap thunk instead of letting the backend panic. The flag is
            // read per lookup, so the same JIT module serves strict execution
            // and link-time code generation.
            builder.symbol_lookup_fn(Box::new(|_name| {
                if LINK_TIME_IMPORTS.load(Ordering::Relaxed) {
                    Some(unresolved_import_thunk as *const u8)
                } else {
                    None
                }
            }));

            // Register runtime primitives
            builder.symbol("au_print_int", au_print_int as *const u8);
            builder.symbol("au_printf", au_printf as *const u8);
            builder.symbol("au_print_bool", au_print_bool as *const u8);
            builder.symbol("au_print_span", au_print_span as *const u8);
            builder.symbol("au_exit", au_exit as *const u8);
            builder.symbol("au_fuel_exhausted", au_fuel_exhausted as *const u8);
            builder.symbol("au_fuel_step", au_fuel_step as *const u8);
            builder.symbol("au_fuel_charge", au_fuel_charge as *const u8);
            builder.symbol("au_alloc", au_alloc as *const u8);
            builder.symbol("au_calloc", au_calloc as *const u8);
            builder.symbol("au_free", au_free as *const u8);
            builder.symbol("au_make_span", au_make_span as *const u8);
            // L10: the ring page `hand_ring_page` handed, and a one-byte store
            // for a frame the word store (0x30) cannot frame.
            builder.symbol("au_ring_page", au_ring_page as *const u8);
            builder.symbol("au_store8", au_store8 as *const u8);
            // The signed and unsigned division and remainder the `$1 / $2` and
            // `($1 % $2)` embeds lower to; `div` (0x0B) covers signed only.
            builder.symbol("au_rem", au_rem as *const u8);
            builder.symbol("au_udiv", au_udiv as *const u8);
            builder.symbol("au_urem", au_urem as *const u8);

            // Register CPS-level intrinsics (handled inline in cps.rs, but
            // need entries in the symbol table so Cranelift JIT finalization
            // can find them via dlsym when a function body references them).
            // These are no-ops — the inline compiler never emits a real call
            // to them; they're only needed to satisfy the symbol resolver.
            builder.symbol("__union_new", au_exit as *const u8);
            builder.symbol("__record_new", au_exit as *const u8);
            builder.symbol("__slot_get", au_exit as *const u8);

            // D17: the host authority behind the linear `Distributed` wrappers.
            // These are `au_*` runtime symbols: the manifest gate leaves them
            // free (they are the runtime, not a kernel capability), but the
            // module still has to declare each import it uses.
            register_distributed_symbols(&mut builder);

            // Register the Austral.Pervasive::trapping* arithmetic intrinsics
            // (see au_trapping_* above): CPS-lowered `+ - * /` on Int64 call
            // these by name, and a module using arithmetic cannot finalize
            // without them.
            register_trapping_symbols(&mut builder);
            register_float_symbols(&mut builder);

            // L12 stage B: the module's batch submission. Registered only
            // under `gpu-batch`, because without the GPU crate there is no
            // inbox to submit into and a module that calls it must fail to
            // resolve rather than reach a silent no-op.
            #[cfg(feature = "gpu-batch")]
            builder.symbol(
                "au_gpu_submit",
                crate::gpu_batch::au_gpu_submit as *const u8,
            );

            // Register unfer kernel symbols (uk_*) for JIT-compiled modules.
            // Access is gated by the manifest auth engine — uk_ is NOT in the
            // check_call_permission whitelist, so modules need explicit grants.
            #[cfg(feature = "unfer-kernel")]
            register_unfer_symbols(&mut builder);

            // Register Zenodo-Loro storage symbols (uz_*) for modules that
            // persist Loro CRDT documents on Zenodo with incremental deltas.
            // Access is gated by the manifest auth engine — modules need
            // explicit "zenodo" grants in their module.toml.
            #[cfg(feature = "zenodo-store")]
            register_zenodo_symbols(&mut builder);

            // Register tier-1 extern rust symbols (rs_*, PLAN_valen §4) from
            // the reference crate. Access is gated by the manifest auth
            // engine — rs_ is NOT in the check_call_permission whitelist, so
            // modules need explicit grants, and a uk_* grant does not carry.
            #[cfg(feature = "tier1-rs")]
            register_rs_symbols(&mut builder);

            // Task 8.6 static import seam (docs/spectrum_plan.md §8.4,
            // option 1): symbols a statically linked image registered
            // before the first compile on this thread (the dlopen-free
            // path for hosts like Hermit) join the JIT symbol table.
            // Resolution is not permission: the manifest gate is by name
            // (cps::check_call_permission) and still applies.
            for (name, addr) in registered_static_symbols() {
                builder.symbol(&name, addr as *const u8);
            }

            Ok(JITModule::new(builder))
        })() {
            Ok(jit) => {
                cell.replace(Some(jit));
                1
            }
            Err(e) => {
                let msg = format!("JIT init failed: {}", e);
                set_last_error(&msg);
                cps_debug(&msg);
                0
            }
        }
    })
}

// ── Data-driven unfer symbol tables ─────────────────────────────────
//
// These tables enumerate every uk_*/uz_* symbol the bridge registers.
// Tests iterate them to auto-sync against unfer's EXPECTED_SYMBOLS.txt.

/// A kernel symbol entry: the name Cranelift JIT modules use (e.g. `uk_evolve`)
/// and an opaque pointer to the corresponding `pub extern "C" fn` in `unfer_ffi`.
/// Pointers are stored as `*const u8` because the function signatures differ;
/// `JITBuilder::symbol()` only needs the address for linking.
pub(crate) struct KernelSymbol {
    pub(crate) name: &'static str,
    pub(crate) addr: *const u8,
}

// Function pointers are cast to `*const u8` for `JITBuilder::symbol()`.
// On all Cranelift targets (x86-64, aarch64) function and data pointers
// have the same size, so the cast is valid.

/// Auto-generated: call `cargo test` to verify this matches
/// `unfer_ffi/EXPECTED_SYMBOLS.txt`. Adding a new `uk_*` function to unfer
/// requires adding it here and in the expected-symbols file.
#[cfg(feature = "unfer-kernel")]
pub(crate) const UNFER_SYMBOLS: &[KernelSymbol] = &[
    // E6: the engram ABI. The 84-byte ENGM key is an opaque buffer over this
    // boundary — deriving one is `logos`' job, so the JIT side only has to
    // hand the bytes across.
    KernelSymbol {
        name: "uk_engram_store",
        addr: unfer_ffi::uk_engram_store as *const u8,
    },
    KernelSymbol {
        name: "uk_engram_lookup",
        addr: unfer_ffi::uk_engram_lookup as *const u8,
    },
    KernelSymbol {
        name: "uk_summarize",
        addr: unfer_ffi::uk_summarize as *const u8,
    },
    KernelSymbol {
        name: "uk_version",
        addr: unfer_ffi::uk_version as *const u8,
    },
    KernelSymbol {
        name: "uk_init",
        addr: unfer_ffi::uk_init as *const u8,
    },
    KernelSymbol {
        name: "uk_memory_append",
        addr: unfer_ffi::uk_memory_append as *const u8,
    },
    KernelSymbol {
        name: "uk_memory_read",
        addr: unfer_ffi::uk_memory_read as *const u8,
    },
    KernelSymbol {
        name: "uk_model_create",
        addr: unfer_ffi::uk_model_create as *const u8,
    },
    KernelSymbol {
        name: "uk_model_free",
        addr: unfer_ffi::uk_model_free as *const u8,
    },
    KernelSymbol {
        name: "uk_set_prior",
        addr: unfer_ffi::uk_set_prior as *const u8,
    },
    KernelSymbol {
        name: "uk_set_hamiltonian",
        addr: unfer_ffi::uk_set_hamiltonian as *const u8,
    },
    KernelSymbol {
        name: "uk_evolve",
        addr: unfer_ffi::uk_evolve as *const u8,
    },
    KernelSymbol {
        name: "uk_condition",
        addr: unfer_ffi::uk_condition as *const u8,
    },
    KernelSymbol {
        name: "uk_event_probability",
        addr: unfer_ffi::uk_event_probability as *const u8,
    },
    KernelSymbol {
        name: "uk_events_poll",
        addr: unfer_ffi::uk_events_poll as *const u8,
    },
    KernelSymbol {
        name: "uk_observe",
        addr: unfer_ffi::uk_observe as *const u8,
    },
    KernelSymbol {
        name: "uk_get_result",
        addr: unfer_ffi::uk_get_result as *const u8,
    },
    KernelSymbol {
        name: "uk_last_error",
        addr: unfer_ffi::uk_last_error as *const u8,
    },
    // Logos CNL->UNF compilation (unique-normal-form via interaction-net reduction).
    KernelSymbol {
        name: "uk_logos_compile",
        addr: unfer_ffi::uk_logos_compile as *const u8,
    },
    // Austral->deltanet UNF translation (the austral/australVM-language side
    // of the unique-normal-form pipeline, used by the Deltanet_plugin pass).
    KernelSymbol {
        name: "uk_austral_unf",
        addr: unfer_ffi::uk_austral_unf as *const u8,
    },
    // Conversion check (definitional equality) between two Austral sources:
    // both sides reduced to their UNF and compared, with the isomorphism
    // witness as certificate (lean4mm0 plan, Module 3).
    KernelSymbol {
        name: "uk_austral_defeq",
        addr: unfer_ffi::uk_austral_defeq as *const u8,
    },
    KernelSymbol {
        name: "uk_snapshot",
        addr: unfer_ffi::uk_snapshot as *const u8,
    },
    KernelSymbol {
        name: "uk_restore",
        addr: unfer_ffi::uk_restore as *const u8,
    },
    KernelSymbol {
        name: "uk_subscribe",
        addr: unfer_ffi::uk_subscribe as *const u8,
    },
    KernelSymbol {
        name: "uk_poll",
        addr: unfer_ffi::uk_poll as *const u8,
    },
    // H9: deployment security posture (S22 admin seam).
    KernelSymbol {
        name: "uk_posture_get",
        addr: unfer_ffi::uk_posture_get as *const u8,
    },
    KernelSymbol {
        name: "uk_posture_set",
        addr: unfer_ffi::uk_posture_set as *const u8,
    },
    // S29: Lean4 proof verification (nanoda_lib external type checker).
    KernelSymbol {
        name: "uk_proof_verify",
        addr: unfer_ffi::uk_proof_verify as *const u8,
    },
    // S30: Cadabra2 symbolic coupling (external CAS subprocess).
    KernelSymbol {
        name: "uk_symbolic_simplify",
        addr: unfer_ffi::uk_symbolic_simplify as *const u8,
    },
    // S36: WhyML codegen for the compiler-extension cycle (external Why3 toolchain).
    KernelSymbol {
        name: "uk_whyml_emit",
        addr: unfer_ffi::uk_whyml_emit as *const u8,
    },
    KernelSymbol {
        name: "uk_bayesian_update",
        addr: unfer_ffi::uk_bayesian_update as *const u8,
    },
    KernelSymbol {
        name: "uk_belief_propagation",
        addr: unfer_ffi::uk_belief_propagation as *const u8,
    },
    KernelSymbol {
        name: "uk_buf_free",
        addr: unfer_ffi::uk_buf_free as *const u8,
    },
    KernelSymbol {
        name: "uk_ode_analyze",
        addr: unfer_ffi::uk_ode_analyze as *const u8,
    },
    KernelSymbol {
        name: "uk_ode_measure_original",
        addr: unfer_ffi::uk_ode_measure_original as *const u8,
    },
    // S4: deferred approval + local simulation (effects grant namespace).
    KernelSymbol {
        name: "uk_action_submit",
        addr: unfer_ffi::uk_action_submit as *const u8,
    },
    KernelSymbol {
        name: "uk_action_apply",
        addr: unfer_ffi::uk_action_apply as *const u8,
    },
    KernelSymbol {
        name: "uk_action_reject",
        addr: unfer_ffi::uk_action_reject as *const u8,
    },
    KernelSymbol {
        name: "uk_action_revert",
        addr: unfer_ffi::uk_action_revert as *const u8,
    },
    KernelSymbol {
        name: "uk_action_get",
        addr: unfer_ffi::uk_action_get as *const u8,
    },
    KernelSymbol {
        name: "uk_action_list",
        addr: unfer_ffi::uk_action_list as *const u8,
    },
    // S5: .cell blueprint archives (instance isolation + blueprints).
    KernelSymbol {
        name: "uk_blueprint_export",
        addr: unfer_ffi::uk_blueprint_export as *const u8,
    },
    KernelSymbol {
        name: "uk_blueprint_instantiate",
        addr: unfer_ffi::uk_blueprint_instantiate as *const u8,
    },
    // S6: agent accountability + audit (GatekeeperCaller tags, audit trail, AgentSpawner).
    KernelSymbol {
        name: "uk_audit_list",
        addr: unfer_ffi::uk_audit_list as *const u8,
    },
    KernelSymbol {
        name: "uk_audit_clear",
        addr: unfer_ffi::uk_audit_clear as *const u8,
    },
    KernelSymbol {
        name: "uk_agent_spawn",
        addr: unfer_ffi::uk_agent_spawn as *const u8,
    },
    KernelSymbol {
        name: "uk_agent_list",
        addr: unfer_ffi::uk_agent_list as *const u8,
    },
    KernelSymbol {
        name: "uk_agent_kill",
        addr: unfer_ffi::uk_agent_kill as *const u8,
    },
    KernelSymbol {
        name: "uk_agent_grants",
        addr: unfer_ffi::uk_agent_grants as *const u8,
    },
    // S5: .cell blueprint archives — remaining blueprint surface.
    KernelSymbol {
        name: "uk_blueprint_cell",
        addr: unfer_ffi::uk_blueprint_cell as *const u8,
    },
    KernelSymbol {
        name: "uk_blueprint_export_gadget",
        addr: unfer_ffi::uk_blueprint_export_gadget as *const u8,
    },
    KernelSymbol {
        name: "uk_blueprint_get_by_id",
        addr: unfer_ffi::uk_blueprint_get_by_id as *const u8,
    },
    KernelSymbol {
        name: "uk_blueprint_import",
        addr: unfer_ffi::uk_blueprint_import as *const u8,
    },
    KernelSymbol {
        name: "uk_blueprint_list",
        addr: unfer_ffi::uk_blueprint_list as *const u8,
    },
    // S7: observability + issue reporting.
    KernelSymbol {
        name: "uk_observability",
        addr: unfer_ffi::uk_observability as *const u8,
    },
    KernelSymbol {
        name: "uk_report_issue",
        addr: unfer_ffi::uk_report_issue as *const u8,
    },
    // S22: owner-scoped owner log (operator console).
    KernelSymbol {
        name: "uk_owner_clear",
        addr: unfer_ffi::uk_owner_clear as *const u8,
    },
    KernelSymbol {
        name: "uk_owner_list",
        addr: unfer_ffi::uk_owner_list as *const u8,
    },
    KernelSymbol {
        name: "uk_owner_log",
        addr: unfer_ffi::uk_owner_log as *const u8,
    },
    // S21: vetted identity registry (console-only).
    KernelSymbol {
        name: "uk_registry_vetted",
        addr: unfer_ffi::uk_registry_vetted as *const u8,
    },
    // S25: read-only metering status + S27 credential vault.
    KernelSymbol {
        name: "uk_meter_status",
        addr: unfer_ffi::uk_meter_status as *const u8,
    },
    KernelSymbol {
        name: "uk_secret_put",
        addr: unfer_ffi::uk_secret_put as *const u8,
    },
    KernelSymbol {
        name: "uk_secret_get",
        addr: unfer_ffi::uk_secret_get as *const u8,
    },
    KernelSymbol {
        name: "uk_secret_revoke",
        addr: unfer_ffi::uk_secret_revoke as *const u8,
    },
    // S18: resource introductions + caps + forfeit.
    KernelSymbol {
        name: "uk_request_resource",
        addr: unfer_ffi::uk_request_resource as *const u8,
    },
    KernelSymbol {
        name: "uk_resource_introduce",
        addr: unfer_ffi::uk_resource_introduce as *const u8,
    },
    KernelSymbol {
        name: "uk_resource_pending",
        addr: unfer_ffi::uk_resource_pending as *const u8,
    },
    KernelSymbol {
        name: "uk_resource_use",
        addr: unfer_ffi::uk_resource_use as *const u8,
    },
    KernelSymbol {
        name: "uk_resource_forfeit",
        addr: unfer_ffi::uk_resource_forfeit as *const u8,
    },
    // Plan R: certificate ledger ops (ReFi exchange).
    KernelSymbol {
        name: "uk_cert_set_authority",
        addr: unfer_ffi::uk_cert_set_authority as *const u8,
    },
    KernelSymbol {
        name: "uk_cert_mint",
        addr: unfer_ffi::uk_cert_mint as *const u8,
    },
    KernelSymbol {
        name: "uk_cert_mint_request",
        addr: unfer_ffi::uk_cert_mint_request as *const u8,
    },
    KernelSymbol {
        name: "uk_cert_transfer",
        addr: unfer_ffi::uk_cert_transfer as *const u8,
    },
    KernelSymbol {
        name: "uk_cert_burn",
        addr: unfer_ffi::uk_cert_burn as *const u8,
    },
    KernelSymbol {
        name: "uk_cert_status",
        addr: unfer_ffi::uk_cert_status as *const u8,
    },
    KernelSymbol {
        name: "uk_cert_root",
        addr: unfer_ffi::uk_cert_root as *const u8,
    },
    // Plan R: unified auction (Prebid-model, carbon credits + publicity inventory).
    KernelSymbol {
        name: "uk_auction_open",
        addr: unfer_ffi::uk_auction_open as *const u8,
    },
    KernelSymbol {
        name: "uk_auction_bid",
        addr: unfer_ffi::uk_auction_bid as *const u8,
    },
    KernelSymbol {
        name: "uk_auction_close",
        addr: unfer_ffi::uk_auction_close as *const u8,
    },
    KernelSymbol {
        name: "uk_auction_report",
        addr: unfer_ffi::uk_auction_report as *const u8,
    },
    // Plan R: gate approval surface (secondary market settlement).
    KernelSymbol {
        name: "uk_gate_list_pending",
        addr: unfer_ffi::uk_gate_list_pending as *const u8,
    },
    KernelSymbol {
        name: "uk_gate_approve",
        addr: unfer_ffi::uk_gate_approve as *const u8,
    },
    KernelSymbol {
        name: "uk_gate_reject",
        addr: unfer_ffi::uk_gate_reject as *const u8,
    },
    // H3: event-sourced session fork + compaction.
    KernelSymbol {
        name: "uk_session_fork",
        addr: unfer_ffi::uk_session_fork as *const u8,
    },
    KernelSymbol {
        name: "uk_session_compact",
        addr: unfer_ffi::uk_session_compact as *const u8,
    },
    // H13: skills registry (discovery/sharing over the module path).
    KernelSymbol {
        name: "uk_skill_get",
        addr: unfer_ffi::uk_skill_get as *const u8,
    },
    KernelSymbol {
        name: "uk_skill_list",
        addr: unfer_ffi::uk_skill_list as *const u8,
    },
    KernelSymbol {
        name: "uk_skill_pack_import",
        addr: unfer_ffi::uk_skill_pack_import as *const u8,
    },
    KernelSymbol {
        name: "uk_skill_register",
        addr: unfer_ffi::uk_skill_register as *const u8,
    },
    // H4: durable store live status, corrupt-snapshot recovery report, and
    // the certificate audit trail (operator-facing consults + records).
    KernelSymbol {
        name: "uk_durable_status",
        addr: unfer_ffi::uk_durable_status as *const u8,
    },
    KernelSymbol {
        name: "uk_durable_snapshot_error",
        addr: unfer_ffi::uk_durable_snapshot_error as *const u8,
    },
    KernelSymbol {
        name: "uk_certificate_issued",
        addr: unfer_ffi::uk_certificate_issued as *const u8,
    },
];

#[cfg(feature = "unfer-kernel")]
fn register_unfer_symbols(builder: &mut JITBuilder) {
    for sym in UNFER_SYMBOLS {
        builder.symbol(sym.name, sym.addr);
    }
}

/// Return the set of uk_* symbol names registered in the bridge.
#[cfg(feature = "unfer-kernel")]
pub fn registered_unfer_symbols() -> Vec<&'static str> {
    UNFER_SYMBOLS.iter().map(|s| s.name).collect()
}

#[cfg(feature = "zenodo-store")]
pub(crate) const ZENODO_SYMBOLS: &[KernelSymbol] = &[
    KernelSymbol {
        name: "uz_init",
        addr: unfer_ffi::zenodo::uz_init as *const u8,
    },
    KernelSymbol {
        name: "uz_push",
        addr: unfer_ffi::zenodo::uz_push as *const u8,
    },
    KernelSymbol {
        name: "uz_pull",
        addr: unfer_ffi::zenodo::uz_pull as *const u8,
    },
    KernelSymbol {
        name: "uz_manifest_json",
        addr: unfer_ffi::zenodo::uz_manifest_json as *const u8,
    },
    KernelSymbol {
        name: "uz_last_error",
        addr: unfer_ffi::zenodo::uz_last_error as *const u8,
    },
];

#[cfg(feature = "zenodo-store")]
fn register_zenodo_symbols(builder: &mut JITBuilder) {
    for sym in ZENODO_SYMBOLS {
        builder.symbol(sym.name, sym.addr);
    }
}

/// Return the set of uz_* symbol names registered in the bridge.
#[cfg(feature = "zenodo-store")]
pub fn registered_zenodo_symbols() -> Vec<&'static str> {
    ZENODO_SYMBOLS.iter().map(|s| s.name).collect()
}

// ── Tier-1 extern rust symbol table (PLAN_valen §4) ─────────────────────
//
// The reference `extern rust` crate's symbols, in the rs_ namespace. Same
// data-driven shape as UNFER_SYMBOLS: the table IS the registry, tests
// iterate it, and the manifest grant list gates every call by name.

/// A tier-1 extern rust symbol entry: the name Cranelift JIT modules use
/// (e.g. `rs_checksum`) and an opaque pointer to the corresponding
/// `pub extern "C" fn` in the reference crate `rsffi`.
#[cfg(feature = "tier1-rs")]
pub(crate) const RS_FFI_SYMBOLS: &[KernelSymbol] = &[
    KernelSymbol {
        name: "rs_checksum",
        addr: rsffi::rs_checksum as *const u8,
    },
    KernelSymbol {
        name: "rs_version",
        addr: rsffi::rs_version as *const u8,
    },
    KernelSymbol {
        // The measurement primitive: first 8 bytes of sha256 over a
        // canonical svcmux-bundle-v1 preimage (see rsffi's docs). The
        // isolation model calls it so an Austral module's tags are produced
        // by the same digest the guest's supervisor publishes.
        name: "rs_bundle_tag",
        addr: rsffi::rs_bundle_tag as *const u8,
    },
    // D09/U19: the capability boundary. The host issues handles; these verbs
    // are the only way a module reaches an approved root or its one configured
    // peer, and each is gated by name like any other `rs_*` call.
    KernelSymbol {
        name: "rs_cap_dir_open",
        addr: crate::capstd_mod::rs_cap_dir_open as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_net_open",
        addr: crate::capstd_mod::rs_cap_net_open as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_close",
        addr: crate::capstd_mod::rs_cap_close as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_write",
        addr: crate::capstd_mod::rs_cap_write as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_read",
        addr: crate::capstd_mod::rs_cap_read as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_send",
        addr: crate::capstd_mod::rs_cap_send as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_query",
        addr: crate::capstd_mod::rs_cap_query as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_cancel",
        addr: crate::capstd_mod::rs_cap_cancel as *const u8,
    },
    // U19: the right-scoped filesystem verbs. `open_root` names an approved
    // root by index (never a path); `list`/`delete`/`rename` each need the
    // right of the same name on the handle; `revoke` withdraws a handle.
    KernelSymbol {
        name: "rs_cap_open_root",
        addr: crate::capstd_mod::rs_cap_open_root as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_list",
        addr: crate::capstd_mod::rs_cap_list as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_delete",
        addr: crate::capstd_mod::rs_cap_delete as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_rename",
        addr: crate::capstd_mod::rs_cap_rename as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_revoke",
        addr: crate::capstd_mod::rs_cap_revoke as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_revoke_all",
        addr: crate::capstd_mod::rs_cap_revoke_all as *const u8,
    },
    // U20: bounded network capabilities. A module dials through a `Net` handle
    // and the host's policy; it never receives a socket, a name or an address
    // it can reuse under a different authority.
    KernelSymbol {
        name: "rs_cap_net_dial",
        addr: crate::capstd_mod::rs_cap_net_dial as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_net_read",
        addr: crate::capstd_mod::rs_cap_net_read as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_net_write",
        addr: crate::capstd_mod::rs_cap_net_write as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_net_shutdown",
        addr: crate::capstd_mod::rs_cap_net_shutdown as *const u8,
    },
    KernelSymbol {
        name: "rs_cap_net_unsupported",
        addr: crate::capstd_mod::rs_cap_net_unsupported as *const u8,
    },
];

fn register_distributed_symbols(builder: &mut JITBuilder) {
    for sym in DISTRIBUTED_SYMBOLS {
        builder.symbol(sym.name, sym.addr);
    }
}

pub(crate) const DISTRIBUTED_SYMBOLS: &[KernelSymbol] = &[
    KernelSymbol {
        name: "au_dist_reset",
        addr: distributed::au_dist_reset as *const u8,
    },
    KernelSymbol {
        name: "au_dist_introduce",
        addr: distributed::au_dist_introduce as *const u8,
    },
    KernelSymbol {
        name: "au_dist_retire",
        addr: distributed::au_dist_retire as *const u8,
    },
    KernelSymbol {
        name: "au_dist_issue_token",
        addr: distributed::au_dist_issue_token as *const u8,
    },
    KernelSymbol {
        name: "au_dist_token_wire",
        addr: distributed::au_dist_token_wire as *const u8,
    },
    KernelSymbol {
        name: "au_dist_adopt_wire",
        addr: distributed::au_dist_adopt_wire as *const u8,
    },
    KernelSymbol {
        name: "au_dist_open_request",
        addr: distributed::au_dist_open_request as *const u8,
    },
    KernelSymbol {
        name: "au_dist_submit",
        addr: distributed::au_dist_submit as *const u8,
    },
    KernelSymbol {
        name: "au_dist_retry",
        addr: distributed::au_dist_retry as *const u8,
    },
    KernelSymbol {
        name: "au_dist_wait",
        addr: distributed::au_dist_wait as *const u8,
    },
    KernelSymbol {
        name: "au_dist_cancel_wait",
        addr: distributed::au_dist_cancel_wait as *const u8,
    },
    KernelSymbol {
        name: "au_dist_release_request",
        addr: distributed::au_dist_release_request as *const u8,
    },
    KernelSymbol {
        name: "au_dist_respond",
        addr: distributed::au_dist_respond as *const u8,
    },
    KernelSymbol {
        name: "au_dist_receipt_code",
        addr: distributed::au_dist_receipt_code as *const u8,
    },
    KernelSymbol {
        name: "au_dist_receipt_release",
        addr: distributed::au_dist_receipt_release as *const u8,
    },
    KernelSymbol {
        name: "au_dist_authorize",
        addr: distributed::au_dist_authorize as *const u8,
    },
    KernelSymbol {
        name: "au_dist_release_token",
        addr: distributed::au_dist_release_token as *const u8,
    },
    KernelSymbol {
        name: "au_dist_release_resource",
        addr: distributed::au_dist_release_resource as *const u8,
    },
    KernelSymbol {
        name: "au_channel_acquire",
        addr: channel_contracts::au_channel_acquire as *const u8,
    },
    KernelSymbol {
        name: "au_channel_ordered",
        addr: channel_contracts::au_channel_ordered as *const u8,
    },
    KernelSymbol {
        name: "au_channel_exactly_once",
        addr: channel_contracts::au_channel_exactly_once as *const u8,
    },
    KernelSymbol {
        name: "au_channel_release",
        addr: channel_contracts::au_channel_release as *const u8,
    },
];

#[cfg(feature = "tier1-rs")]
fn register_rs_symbols(builder: &mut JITBuilder) {
    for sym in RS_FFI_SYMBOLS {
        builder.symbol(sym.name, sym.addr);
    }
}

/// Return the set of rs_* symbol names registered in the bridge.
#[cfg(feature = "tier1-rs")]
pub fn registered_rs_symbols() -> Vec<&'static str> {
    RS_FFI_SYMBOLS.iter().map(|s| s.name).collect()
}

// ── Static import seam (Task 8.6, docs/spectrum_plan.md §8.4 option 1) ──
//
// The umbrella feeds `rs_*` symbols to the JIT by dlopening the crate
// (RTLD_GLOBAL) and letting cranelift-jit's default lookup fall back to
// `dlsym(RTLD_DEFAULT)`. Hosts without `dlopen` — a Hermit unikernel
// guest, a statically linked image — cannot do that, so this registry is
// the seam: a static image registers its symbols at startup (before the
// first compile on the thread), and every JIT builder consults the
// registry while resolving imports. Like `dlsym`, registration resolves
// imports but never *grants* them: the manifest gate in
// `cps::check_call_permission` is by name and applies unchanged.

fn static_symbol_registry() -> &'static std::sync::Mutex<Vec<(String, usize)>> {
    static REGISTRY: std::sync::OnceLock<std::sync::Mutex<Vec<(String, usize)>>> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Register a symbol for JIT import resolution without `dlopen`.
///
/// Must be called before the first compile **on the calling thread**
/// (the JIT is thread-local and consumes its symbol table at
/// initialization): registering later is refused rather than silently
/// ineffective. Re-registering an existing name overwrites its address.
pub fn register_static_symbol(name: &str, addr: *const u8) -> Result<(), String> {
    if name.is_empty() {
        return Err("static symbol: empty name".to_string());
    }
    if addr.is_null() {
        return Err(format!("static symbol {name}: null address"));
    }
    let initialized = JIT.with(|cell| cell.borrow().is_some());
    if initialized {
        return Err(format!(
            "static symbol {name}: this thread's JIT is already initialized \
             (register before the first compile)"
        ));
    }
    let mut reg = static_symbol_registry()
        .lock()
        .map_err(|e| format!("static symbol registry poisoned: {e}"))?;
    match reg.iter_mut().find(|(n, _)| n == name) {
        Some(slot) => slot.1 = addr as usize,
        None => reg.push((name.to_string(), addr as usize)),
    }
    Ok(())
}

/// C-ABI registrar for statically linked images (what a Hermit-side
/// image calls in place of dlopen). Returns 1 on success, 0 on invalid
/// arguments (null pointer, empty or non-UTF-8 name), -1 when refused
/// (the calling thread's JIT is already initialized).
//
// The caller is a linked-in image, not OCaml, so the justification is
// the one that actually holds here rather than the sibling functions'
// wording: the pointer is C-ABI input, this function null-checks before
// dereferencing, and it copies the bytes out (`CStr::to_str` ->
// `to_string`) so no aliasing of the caller's buffer survives the call.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: null-checked, then copied out; sound by contract
#[no_mangle]
pub extern "C" fn austral_register_static_symbol(
    name: *const std::ffi::c_char,
    addr: *const u8,
) -> i64 {
    if name.is_null() {
        return 0;
    }
    let Ok(name) = (unsafe { std::ffi::CStr::from_ptr(name) }).to_str() else {
        return 0;
    };
    match register_static_symbol(name, addr) {
        Ok(()) => 1,
        Err(_) => -1,
    }
}

/// The current static-import registry (tests iterate it; a Hermit-side
/// image can log it before compiling).
pub fn registered_static_symbols() -> Vec<(String, usize)> {
    static_symbol_registry()
        .lock()
        .expect("static symbol registry poisoned")
        .clone()
}

/// Compile a CPS IR buffer behind a panic guard.
///
/// The compiler consumes caller-supplied bytes. The reader bounds-checks
/// cleanly (truncation is a normal `Err`), but the *codegen* is not fully
/// defensive: e.g. a call to `__slot_get`/`__record_new` with zero arguments
/// indexes `args[0]` unconditionally and panics. A panic must never unwind
/// across the `extern "C"` boundary — same UB class as [`run_guarded`] — so
/// the whole compile is wrapped: on panic the function records the reason on
/// the last-error channel and returns null (the compile path's existing
/// failure contract), never unwinding into the OCaml host.
///
/// `label` names the entry point (e.g. "compile" vs "swap") so the report
/// identifies the actual path; the panic payload is downcast and included so
/// the diagnostic carries the real reason, not a guess.
fn compile_guarded(label: &str, f: impl FnOnce() -> *const c_void) -> *const c_void {
    // The default panic hook prints the payload (with a thread id and an
    // absolute registry path) *before* `catch_unwind` runs, so the same
    // failure reported below also landed on stderr in a form no caller can
    // compare or parse. The reason is already carried by `set_last_error`, so
    // silence the hook for the duration of the guarded compile. Serialised so
    // two concurrent compiles cannot leave a hook installed: `f` does not
    // spawn threads, and the lock is released on the unwind path too.
    static HOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _hook_guard = HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    std::panic::set_hook(previous_hook);
    match guarded {
        Ok(ptr) => ptr,
        Err(payload) => {
            let reason = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload (no message)".to_string()
            };
            set_last_error(&format!(
                "{}: JIT panicked: {}; result is null (JIT module state undefined)",
                label, reason
            ));
            std::ptr::null()
        }
    }
}

#[no_mangle]
pub extern "C" fn compile_to_function_named(
    ir_ptr: *const u8,
    ir_len: usize,
    name_ptr: *const u8,
    name_len: usize,
) -> *const c_void {
    compile_guarded("compile", || {
        compile_to_function_named_impl(ir_ptr, ir_len, name_ptr, name_len)
    })
}

fn compile_to_function_named_impl(
    ir_ptr: *const u8,
    ir_len: usize,
    name_ptr: *const u8,
    name_len: usize,
) -> *const c_void {
    cranelift_clear_error();

    if JIT.with(|c| c.borrow().is_none()) && cranelift_init() == 0 {
        return std::ptr::null();
    }

    if ir_ptr.is_null() || ir_len == 0 {
        set_last_error("Empty IR passed to compiler");
        return std::ptr::null();
    }

    let ir_slice = unsafe { std::slice::from_raw_parts(ir_ptr, ir_len) };

    let name_str: &str = if name_ptr.is_null() || name_len == 0 {
        ""
    } else {
        let slice = unsafe { std::slice::from_raw_parts(name_ptr, name_len) };
        match std::str::from_utf8(slice) {
            Ok(s) => s.trim_end_matches('\0'),
            Err(_) => {
                set_last_error("Invalid UTF-8 in function name");
                return std::ptr::null();
            }
        }
    };

    JIT.with(|cell| {
        let mut opt = cell.borrow_mut();
        let jit = opt.as_mut().unwrap();

        match cps::compile_cps_to_clif(jit, ir_slice) {
            Ok(module) => {
                match jit.finalize_definitions() {
                    Err(e) => {
                        let msg = format!("Finalize failed: {}", e);
                        set_last_error(&msg);
                        cps_debug(&msg);
                        std::ptr::null()
                    }
                    Ok(_) => {
                        // Save module handle for re-lookup via lookup_function().
                        let name_map = module.name_map.clone();
                        CURRENT_MODULE.with(|m| *m.borrow_mut() = Some(module));

                        // Entry selection. With an explicit name, resolve it. With
                        // no name (the per-module compile path), execute only the
                        // conventional `run` entry point if present -- never a
                        // random function from the module's table. Library modules
                        // (e.g. UnferKernel) have no `run`: their functions are
                        // still defined for cross-module linking, but executing one
                        // with garbage arguments could dereference a non-pointer and
                        // crash. Returning null here makes the caller skip execution.
                        let (func_id, quiet_skip) = if name_str.is_empty() {
                            // Try "run" first (conventional), then "main"
                            // (entry-point from the Austral compiler), then
                            // fall back to the first function in the module.
                            let found = name_map
                                .get("run")
                                .or_else(|| name_map.get("main"))
                                .or_else(|| name_map.values().next())
                                .copied();
                            match found {
                                Some(fid) => (Some(fid), false),
                                None => (None, true),
                            }
                        } else {
                            (name_map.get(name_str).copied(), false)
                        };

                        if let Some(fid) = func_id {
                            let ptr = jit.get_finalized_function(fid) as *const c_void;
                            cps_debug(&format!("SUCCESS compiled at {:?}", ptr));
                            ptr
                        } else if quiet_skip {
                            // No entry point to run in this (library) module.
                            std::ptr::null()
                        } else {
                            let avail: Vec<&String> = name_map.keys().collect();
                            let msg = format!(
                                "Function '{}' not found. Available: [{}]",
                                name_str,
                                avail
                                    .iter()
                                    .map(|s| s.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            );
                            set_last_error(&msg);
                            cps_debug(&msg);
                            std::ptr::null()
                        }
                    }
                }
            }
            Err(e) => {
                let msg = format!("Compilation error: {}", e);
                set_last_error(&msg);
                cps_debug(&format!("compile_to_function_named failed: {}", e));
                std::ptr::null()
            }
        }
    })
}

/// Compile first function (alternative API — name resolved automatically).
#[no_mangle]
pub extern "C" fn compile_to_function(ir_ptr: *const u8, ir_len: usize) -> *const c_void {
    compile_to_function_named(ir_ptr, ir_len, std::ptr::null(), 0)
}

/// The return-type byte the CPS header declares for `I64` (see
/// `CpsGen.serialize_function_def`).
const CPS_RET_I64: u8 = 0x01;

fn cps_ret_name(byte: u8) -> &'static str {
    match byte {
        0x00 => "Unit",
        0x01 => "Int64",
        0x02 => "Bool",
        0x03 => "Int32",
        0x04 => "String",
        0x05 => "Float64",
        _ => "unknown",
    }
}

/// U04: the strict entry path.
///
/// The transport this bridge offers a caller is **host-native 64-bit words
/// in, one i64 out** (`execute_function` casts to `fn() -> i64`). Everything
/// else in the CPS header is metadata, so the strict path admits an entry
/// only when it can call it correctly:
///
/// 1. the host must be 64-bit (the transport is words, not a portable ABI);
/// 2. `name` must be explicit and non-empty — the `run`/`main`/first-function
///    fallback of [`compile_to_function`] is *not* used here;
/// 3. the function must be exported by the module;
/// 4. its declared parameter count must equal `expected_params` (the number
///    of arguments the caller will pass);
/// 5. its declared return type must be `Int64`.
///
/// Any refusal returns null with the reason on the last-error channel, so no
/// pointer ever reaches the caller to invoke. The legacy named path keeps its
/// documented behavior.
#[no_mangle]
pub extern "C" fn compile_entry_i64(
    ir_ptr: *const u8,
    ir_len: usize,
    name_ptr: *const u8,
    name_len: usize,
    expected_params: u32,
) -> *const c_void {
    compile_guarded("compile-entry", || {
        compile_entry_i64_impl(ir_ptr, ir_len, name_ptr, name_len, expected_params)
    })
}

fn compile_entry_i64_impl(
    ir_ptr: *const u8,
    ir_len: usize,
    name_ptr: *const u8,
    name_len: usize,
    expected_params: u32,
) -> *const c_void {
    cranelift_clear_error();

    if std::mem::size_of::<usize>() != 8 {
        set_last_error(
            "strict entry refuses this host: the CPS transport is 64-bit words \
             in and one i64 out, and a 32-bit host cannot carry it",
        );
        return std::ptr::null();
    }

    let name = if name_ptr.is_null() || name_len == 0 {
        ""
    } else {
        let slice = unsafe { std::slice::from_raw_parts(name_ptr, name_len) };
        match std::str::from_utf8(slice) {
            Ok(s) => s.trim_end_matches('\0'),
            Err(_) => {
                set_last_error("Invalid UTF-8 in function name");
                return std::ptr::null();
            }
        }
    };
    if name.is_empty() {
        set_last_error(
            "strict entry requires an explicit exported name; \
             refusing to fall back to `run`/`main`/the first function",
        );
        return std::ptr::null();
    }

    // Compile and resolve the exact name; a missing function already reports
    // the available names on the last-error channel.
    let ptr = compile_to_function_named_impl(ir_ptr, ir_len, name_ptr, name_len);
    if ptr.is_null() {
        return ptr;
    }

    let declared = CURRENT_MODULE.with(|m| {
        m.borrow()
            .as_ref()
            .and_then(|module| module.signatures.get(name).copied())
    });
    let (params, ret) = match declared {
        Some(sig) => sig,
        None => {
            set_last_error(&format!(
                "entry '{name}' was compiled but declares no signature in the CPS header"
            ));
            return std::ptr::null();
        }
    };
    if params != expected_params {
        set_last_error(&format!(
            "entry '{name}' declares {params} parameter(s) but this caller passes \
             {expected_params}; refusing to invoke it"
        ));
        return std::ptr::null();
    }
    if ret != CPS_RET_I64 {
        set_last_error(&format!(
            "entry '{name}' declares return type {}; the strict path only admits \
             Int64 because its result is read as one i64",
            cps_ret_name(ret)
        ));
        return std::ptr::null();
    }

    cps_debug(&format!(
        "strict entry '{name}' admitted (0x{ret:02x} return)"
    ));
    ptr
}

#[no_mangle]
pub extern "C" fn cranelift_version() -> u32 {
    0x0083000
}
#[no_mangle]
pub extern "C" fn cranelift_is_ready() -> i64 {
    JIT.with(|c| if c.borrow().is_some() { 1 } else { 0 })
}
#[no_mangle]
pub extern "C" fn cranelift_shutdown() {
    JIT.with(|c| *c.borrow_mut() = None);
    CURRENT_MODULE.with(|m| *m.borrow_mut() = None);
}

/// Hot-swap: replace the entire JIT module with one compiled from the given
/// IR binary. All previous function pointers become invalid. Returns the
/// new `CpsModule` entry function pointer (or null if compilation fails),
/// and sets `CURRENT_MODULE` to the new module.
#[no_mangle]
pub extern "C" fn cranelift_swap_binary(ir_ptr: *const u8, ir_len: usize) -> *const c_void {
    compile_guarded("swap", || cranelift_swap_binary_impl(ir_ptr, ir_len))
}

fn cranelift_swap_binary_impl(ir_ptr: *const u8, ir_len: usize) -> *const c_void {
    cranelift_clear_error();
    if ir_ptr.is_null() || ir_len == 0 {
        set_last_error("Empty IR passed to swap");
        return std::ptr::null();
    }
    let ir_slice = unsafe { std::slice::from_raw_parts(ir_ptr, ir_len) };

    // Build a fresh JIT — same as cranelift_init() but forced.
    let mut new_jit = match (|| -> Result<JITModule, String> {
        let mut target_builder =
            cranelift_native::builder().map_err(|e| format!("Native builder failed: {}", e))?;
        apply_isa_hardening(&mut target_builder, cfg!(target_arch = "aarch64"))?;
        let isa = target_builder
            .finish(hardened_flags()?)
            .map_err(|e| format!("ISA finish failed: {}", e))?;
        let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
        use_arena_memory(&mut builder)?;
        builder.symbol("au_print_int", au_print_int as *const u8);
        builder.symbol("au_printf", au_printf as *const u8);
        builder.symbol("au_print_bool", au_print_bool as *const u8);
        builder.symbol("au_print_span", au_print_span as *const u8);
        builder.symbol("au_exit", au_exit as *const u8);
        builder.symbol("au_fuel_exhausted", au_fuel_exhausted as *const u8);
        builder.symbol("au_fuel_step", au_fuel_step as *const u8);
        builder.symbol("au_fuel_charge", au_fuel_charge as *const u8);
        builder.symbol("au_alloc", au_alloc as *const u8);
        builder.symbol("au_free", au_free as *const u8);
        builder.symbol("au_make_span", au_make_span as *const u8);
        builder.symbol("au_ring_page", au_ring_page as *const u8);
        builder.symbol("au_store8", au_store8 as *const u8);
        builder.symbol("au_rem", au_rem as *const u8);
        builder.symbol("au_udiv", au_udiv as *const u8);
        builder.symbol("au_urem", au_urem as *const u8);
        builder.symbol("__union_new", au_exit as *const u8);
        builder.symbol("__record_new", au_exit as *const u8);
        builder.symbol("__slot_get", au_exit as *const u8);
        register_distributed_symbols(&mut builder);
        register_trapping_symbols(&mut builder);
        register_float_symbols(&mut builder);
        #[cfg(feature = "gpu-batch")]
        builder.symbol(
            "au_gpu_submit",
            crate::gpu_batch::au_gpu_submit as *const u8,
        );
        #[cfg(feature = "unfer-kernel")]
        register_unfer_symbols(&mut builder);
        #[cfg(feature = "zenodo-store")]
        register_zenodo_symbols(&mut builder);
        Ok(JITModule::new(builder))
    })() {
        Ok(jit) => jit,
        Err(e) => {
            let msg = format!("Swap JIT init failed: {}", e);
            set_last_error(&msg);
            cps_debug(&msg);
            return std::ptr::null();
        }
    };

    // Compile the new binary into the fresh JIT
    let (module, entry_ptr) = match cps::compile_cps_to_clif(&mut new_jit, ir_slice) {
        Ok(module) => {
            match new_jit.finalize_definitions() {
                Err(e) => {
                    let msg = format!("Swap finalize failed: {}", e);
                    set_last_error(&msg);
                    cps_debug(&msg);
                    return std::ptr::null();
                }
                Ok(_) => {
                    let name_map = module.name_map.clone();
                    // Determine which function to return as entry
                    let entry_name = name_map
                        .get("run")
                        .or_else(|| name_map.get("main"))
                        .or_else(|| name_map.values().next())
                        .copied();
                    let ptr = entry_name
                        .map(|fid| new_jit.get_finalized_function(fid) as *const c_void)
                        .unwrap_or(std::ptr::null());
                    (module, ptr)
                }
            }
        }
        Err(e) => {
            let msg = format!("Swap compilation error: {}", e);
            set_last_error(&msg);
            cps_debug(&msg);
            return std::ptr::null();
        }
    };

    // Replace global state
    let name_map_len = module.name_map.len();
    JIT.with(|c| *c.borrow_mut() = Some(new_jit));
    CURRENT_MODULE.with(|m| *m.borrow_mut() = Some(module));

    cps_debug(&format!(
        "Swap complete: {} functions, entry at {:?}",
        name_map_len, entry_ptr
    ));
    entry_ptr
}

/// Look up a previously compiled function by name. Returns a function pointer
/// that can be called via `execute_function`, or null if not found.
/// This does NOT recompile — the function must have been compiled by an earlier
/// call to `compile_to_function_named` (or `compile_to_function`).
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn lookup_function(name_ptr: *const u8, name_len: usize) -> *const c_void {
    if name_ptr.is_null() || name_len == 0 {
        return std::ptr::null();
    }
    let slice = unsafe { std::slice::from_raw_parts(name_ptr, name_len) };
    let name = match std::str::from_utf8(slice) {
        Ok(s) => s.trim_end_matches('\0'),
        Err(_) => return std::ptr::null(),
    };

    JIT.with(|jit_cell| {
        CURRENT_MODULE
            .with(|mod_cell| {
                let jit = jit_cell.borrow();
                let jit = jit.as_ref()?;
                let module = mod_cell.borrow();
                let module = module.as_ref()?;
                let fid = module.name_map.get(name)?;
                let ptr = jit.get_finalized_function(*fid) as *const c_void;
                Some(ptr)
            })
            .unwrap_or(std::ptr::null())
    })
}

/// Return the names of all compiled functions as a JSON array string
/// (e.g. `["run","main"]`). The caller must free the returned string via
/// `cranelift_free_string`.
#[no_mangle]
pub extern "C" fn list_compiled_function_names() -> *mut std::ffi::c_char {
    CURRENT_MODULE.with(|mod_cell| {
        let module = mod_cell.borrow();
        let names: Vec<&String> = match module.as_ref() {
            Some(m) => m.name_map.keys().collect(),
            None => vec![],
        };
        let json = format!(
            "[{}]",
            names
                .iter()
                .map(|n| format!("\"{}\"", n))
                .collect::<Vec<_>>()
                .join(",")
        );
        CString::new(json).unwrap_or_default().into_raw()
    })
}

/// Free a string previously returned by `list_compiled_function_names`.
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn cranelift_free_string(s: *mut std::ffi::c_char) {
    if !s.is_null() {
        unsafe {
            let _ = CString::from_raw(s);
        }
    }
}

/// The process-global kernel model handle shared by the Austral→deltanet
/// bridges (UNF translation and conversion check): one session, so both
/// reports and events land on the same handle. Created lazily with a
/// minimal QFM-free model spec (mirrors the FFI test spec).
#[cfg(feature = "unfer-kernel")]
fn deltanet_bridge_model() -> i64 {
    use std::sync::OnceLock;
    static MODEL: OnceLock<i64> = OnceLock::new();
    *MODEL.get_or_init(|| {
        let spec = br#"{"hamiltonian":{"kind":"builtin","name":"harmonic_chain","params":{"n_modes":2,"omega":1.0}},"prior":{"kind":"vacuum"},"solver":{"krylov_dim":4,"prune_eps":1e-12,"max_components":50000,"restarts":1,"device":{"kind":"cpu"}}}"#;
        unfer_ffi::uk_model_create(spec.as_ptr(), spec.len() as i64)
    })
}

/// Austral→deltanet UNF translation bridge for the OCaml compiler plugin.
///
/// Runs the Austral source fragment through the kernel's `uk_austral_unf`
/// symbol on a lazily-created model and returns the `AustralReport` JSON as
/// a malloc'd NUL-terminated string (freed by [`cranelift_free_string`]), or
/// NULL on failure (see `cranelift_last_error`). This is the "call the
/// kernel from the compiler" direction of the S36 cycle: the OCaml
/// `Deltanet_plugin` pass recomputes top-level constant expressions through
/// the kernel's unique-normal-form (interaction-net) reducer and rejects the
/// module when the values disagree.
#[cfg(feature = "unfer-kernel")]
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn austral_unf_translate(src: *const std::ffi::c_char) -> *mut std::ffi::c_char {
    use std::ffi::CStr;

    // Fresh error channel per call (same discipline as the other extern
    // entry points): a caller probing `cranelift_last_error` after this call
    // must never see a stale failure from an earlier compile/translate.
    cranelift_clear_error();

    if src.is_null() {
        set_last_error("austral_unf_translate: null source");
        return std::ptr::null_mut();
    }
    let src_str = match unsafe { CStr::from_ptr(src) }.to_str() {
        Ok(s) => s.to_string(),
        Err(e) => {
            set_last_error(&format!("austral_unf_translate: invalid UTF-8: {e}"));
            return std::ptr::null_mut();
        }
    };
    let model = deltanet_bridge_model();
    if model <= 0 {
        set_last_error("austral_unf_translate: kernel model creation failed");
        return std::ptr::null_mut();
    }
    let code = unfer_ffi::uk_austral_unf(model, src_str.as_ptr(), src_str.len() as i64);
    if code != 0 {
        set_last_error(&format!(
            "austral_unf_translate: uk_austral_unf failed with {code}"
        ));
        return std::ptr::null_mut();
    }
    // Probe-then-copy result retrieval.
    let needed = unfer_ffi::uk_get_result(model, std::ptr::null_mut(), 0);
    if needed <= 0 {
        set_last_error("austral_unf_translate: uk_get_result probe failed");
        return std::ptr::null_mut();
    }
    let mut buf = vec![0u8; needed as usize + 1];
    let written = unfer_ffi::uk_get_result(model, buf.as_mut_ptr(), buf.len() as i64);
    if written != needed {
        set_last_error("austral_unf_translate: uk_get_result copy mismatch");
        return std::ptr::null_mut();
    }
    buf.truncate(needed as usize);
    match CString::new(buf) {
        Ok(cs) => cs.into_raw(),
        Err(_) => {
            set_last_error("austral_unf_translate: result contains NUL");
            std::ptr::null_mut()
        }
    }
}

/// Conversion check (definitional equality) bridge for the OCaml compiler
/// plugin.
///
/// Runs two Austral source fragments through the kernel's `uk_austral_defeq`
/// symbol on the same lazily-created model as [`austral_unf_translate`] and
/// returns the `AustralDefeqReport` JSON as a malloc'd NUL-terminated string
/// (freed by [`cranelift_free_string`]), or NULL on failure (see
/// `cranelift_last_error`). The report carries the verdict, both UNF/TED
/// digests, and — when the normal forms are isomorphic — the isomorphism
/// witness π. This is how `Deltanet_plugin` asks the *conversion* question
/// (lean4mm0 plan): a module constant's initializer and the compiler's own
/// evaluated literal must reduce to the same net, certificate included.
#[cfg(feature = "unfer-kernel")]
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointers are OCaml-supplied and sound by contract
pub extern "C" fn austral_defeq_translate(
    src_a: *const std::ffi::c_char,
    src_b: *const std::ffi::c_char,
) -> *mut std::ffi::c_char {
    use std::ffi::CStr;

    // Fresh error channel per call (same discipline as austral_unf_translate).
    cranelift_clear_error();

    if src_a.is_null() || src_b.is_null() {
        set_last_error("austral_defeq_translate: null source");
        return std::ptr::null_mut();
    }
    let str_a = match unsafe { CStr::from_ptr(src_a) }.to_str() {
        Ok(s) => s.to_string(),
        Err(e) => {
            set_last_error(&format!(
                "austral_defeq_translate: side A invalid UTF-8: {e}"
            ));
            return std::ptr::null_mut();
        }
    };
    let str_b = match unsafe { CStr::from_ptr(src_b) }.to_str() {
        Ok(s) => s.to_string(),
        Err(e) => {
            set_last_error(&format!(
                "austral_defeq_translate: side B invalid UTF-8: {e}"
            ));
            return std::ptr::null_mut();
        }
    };
    let model = deltanet_bridge_model();
    if model <= 0 {
        set_last_error("austral_defeq_translate: kernel model creation failed");
        return std::ptr::null_mut();
    }
    let code = unfer_ffi::uk_austral_defeq(
        model,
        str_a.as_ptr(),
        str_a.len() as i64,
        str_b.as_ptr(),
        str_b.len() as i64,
    );
    if code != 0 {
        set_last_error(&format!(
            "austral_defeq_translate: uk_austral_defeq failed with {code}"
        ));
        return std::ptr::null_mut();
    }
    // Probe-then-copy result retrieval (same contract as the UNF bridge).
    let needed = unfer_ffi::uk_get_result(model, std::ptr::null_mut(), 0);
    if needed <= 0 {
        set_last_error("austral_defeq_translate: uk_get_result probe failed");
        return std::ptr::null_mut();
    }
    let mut buf = vec![0u8; needed as usize + 1];
    let written = unfer_ffi::uk_get_result(model, buf.as_mut_ptr(), buf.len() as i64);
    if written != needed {
        set_last_error("austral_defeq_translate: uk_get_result copy mismatch");
        return std::ptr::null_mut();
    }
    buf.truncate(needed as usize);
    match CString::new(buf) {
        Ok(cs) => cs.into_raw(),
        Err(_) => {
            set_last_error("austral_defeq_translate: result contains NUL");
            std::ptr::null_mut()
        }
    }
}

/// Install AllowAll authorizer (disables all authorization checks).
#[no_mangle]
pub extern "C" fn set_allow_all() {
    crate::auth::set_allow_all();
}

/// Sentinel returned by [`execute_function`] and friends when the
/// JIT-compiled function panicked. `i64::MIN` is chosen because no real
/// program result can plausibly collide with it, and the last-error channel
/// (`cranelift_last_error`) disambiguates the rare true `i64::MIN` result.
pub const JIT_PANIC: i64 = i64::MIN;

/// Run a raw JIT function call behind a panic guard.
///
/// A Rust panic raised inside JIT-compiled code (typically from a runtime
/// helper the compiled function calls) must never unwind across an
/// `extern "C"` boundary — that is undefined behavior and usually aborts the
/// whole process. `catch_unwind` converts it into a fail-visible contract:
/// the result is [`JIT_PANIC`], the reason is recorded on the last-error
/// channel, and the caller decides how to surface it.
fn run_guarded(f: impl FnOnce() -> i64) -> i64 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => {
            set_last_error(
                "execute_function: JIT-compiled function panicked; result is unknown \
                 (JIT_PANIC i64::MIN) — check the runtime helper that call invoked",
            );
            JIT_PANIC
        }
    }
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn execute_function(ptr: *const c_void) -> i64 {
    if ptr.is_null() {
        return -1;
    }
    // L5: enter through the trampoline so a pinned build sees the arena base.
    run_guarded(|| unsafe { enter_jit(ptr as usize, &[]) })
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn execute_function_1(ptr: *const c_void, arg1: i64) -> i64 {
    if ptr.is_null() {
        return -1;
    }
    run_guarded(|| unsafe { enter_jit(ptr as usize, &[arg1]) })
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn execute_function_2(ptr: *const c_void, arg1: i64, arg2: i64) -> i64 {
    if ptr.is_null() {
        return -1;
    }
    run_guarded(|| unsafe { enter_jit(ptr as usize, &[arg1, arg2]) })
}

#[cfg(feature = "cedar")]
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn au_cedar_load_policy(policy_str: *const std::ffi::c_char) -> i64 {
    if policy_str.is_null() {
        set_last_error("Null pointer passed to au_cedar_load_policy");
        return 0;
    }
    let c_str = unsafe { CStr::from_ptr(policy_str) };
    let policy = match c_str.to_str() {
        Ok(s) => s,
        Err(_) => {
            set_last_error("Invalid UTF-8 in policy string");
            return 0;
        }
    };

    CEDAR_ENGINE.with(|engine| match engine.borrow_mut().load_policy(policy) {
        Ok(_) => 1,
        Err(e) => {
            set_last_error(&e);
            0
        }
    })
}

#[cfg(feature = "cedar")]
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn au_cedar_check_runtime(
    principal_ptr: *const std::ffi::c_char,
    action_ptr: *const std::ffi::c_char,
    resource_ptr: *const std::ffi::c_char,
) -> i64 {
    if principal_ptr.is_null() || action_ptr.is_null() || resource_ptr.is_null() {
        return 0; // Deny by default on null
    }
    let principal = unsafe { CStr::from_ptr(principal_ptr) }.to_string_lossy();
    let action = unsafe { CStr::from_ptr(action_ptr) }.to_string_lossy();
    let resource = unsafe { CStr::from_ptr(resource_ptr) }.to_string_lossy();

    CEDAR_ENGINE.with(|engine| {
        match engine
            .borrow()
            .is_authorized(&principal, &action, &resource)
        {
            Ok(true) => 1, // Allowed
            _ => 0,        // Denied or error
        }
    })
}
// When Cedar is compiled out, the OCaml bridge still links against these
// symbols (it declares `external ... = "ocaml_cedar_load_policy"`). Provide
// no-op stubs so `--no-default-features` builds remain link-compatible; the
// active authorizer in that configuration is the `auth.rs` engine (ManifestAuth
// or the fail-closed DenyAll), not Cedar, so policy loads are intentionally
// ignored and runtime checks defer to `auth::check`. `auth::check` denies by
// default (it installs DenyAll when no engine is set); AllowAll is reachable
// only through the explicit `--allow-all` CLI flag / `set_allow_all()`.
// Do not "fix" these stubs to return Allow: the no-cedar build must stay
// fail-closed.
#[cfg(not(feature = "cedar"))]
#[no_mangle]
pub extern "C" fn au_cedar_load_policy(_policy_str: *const std::ffi::c_char) -> i64 {
    1
}

#[cfg(not(feature = "cedar"))]
#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn au_cedar_check_runtime(
    principal_ptr: *const std::ffi::c_char,
    action_ptr: *const std::ffi::c_char,
    resource_ptr: *const std::ffi::c_char,
) -> i64 {
    if principal_ptr.is_null() || action_ptr.is_null() || resource_ptr.is_null() {
        return 0;
    }
    let principal = unsafe { std::ffi::CStr::from_ptr(principal_ptr) }.to_string_lossy();
    let action = unsafe { std::ffi::CStr::from_ptr(action_ptr) }.to_string_lossy();
    let resource = unsafe { std::ffi::CStr::from_ptr(resource_ptr) }.to_string_lossy();
    match crate::auth::check(&principal, &action, &resource) {
        Ok(()) => 1,
        Err(_) => 0,
    }
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn au_set_cell_jit_ptr(desc_ptr: *mut u8, jit_ptr: *const std::ffi::c_void) {
    if desc_ptr.is_null() {
        return;
    }
    unsafe {
        cell_set_jit_fn_ptr(desc_ptr, jit_ptr);
    }
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub extern "C" fn au_cell_swap(old_id: u64, new_desc: *mut std::ffi::c_void) -> bool {
    unsafe { cell_swap(old_id, new_desc) }
}

/// Rust wrapper for the C `cell_can_replace` compatibility gate
/// (cell_loader.c:63). Returns `true` when the new descriptor is a valid
/// replacement for the old one: same `type_hash` AND new caps ⊆ old caps.
/// Used by the hot-swap positive-path test (P5 #32).
#[allow(clippy::not_unsafe_ptr_arg_deref)] // C ABI: the pointer is OCaml-supplied and sound by contract
pub fn au_cell_can_replace(old: *const std::ffi::c_void, new: *const std::ffi::c_void) -> bool {
    unsafe { cell_can_replace(old, new) }
}

// The `au_*` runtime primitives are now defined in this crate (see the
// `#[no_mangle]` definitions above) so the bridge `.so` is self-contained.
// The `test-stubs` feature is retained as a no-op for compatibility with
// existing `--features test-stubs` invocations.

#[cfg(all(test, feature = "unfer-kernel"))]
mod tests {
    #[test]
    fn uk_version_linkage() {
        assert_eq!(unfer_ffi::uk_version(), 1);
    }

    #[test]
    fn uk_init_linkage() {
        assert_eq!(unfer_ffi::uk_init(std::ptr::null(), 0), 0);
    }
}

#[cfg(test)]
mod panic_guard_tests {
    use super::*;

    /// The panic guard must convert a Rust panic inside "JIT" code into the
    /// [`JIT_PANIC`] sentinel + a last-error explanation — never unwind
    /// across the extern "C" boundary (UB / process abort). Regression for
    /// the raw `transmute`-and-call path.
    #[test]
    fn execute_function_panic_returns_sentinel_not_ub() {
        fn panicky() -> i64 {
            panic!("JIT_PANIC_TEST_MARKER");
        }
        cranelift_clear_error();
        let ptr = panicky as *const () as *const std::ffi::c_void;
        let res = execute_function(ptr);
        assert_eq!(
            res, JIT_PANIC,
            "panic must surface the sentinel, not unwind"
        );
        let msg = unsafe { std::ffi::CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .to_string();
        assert!(
            msg.contains("panicked") && msg.contains("JIT_PANIC"),
            "last_error must explain the panic, got: {msg}"
        );
    }

    #[test]
    fn execute_function_1_panic_returns_sentinel() {
        fn panicky(_x: i64) -> i64 {
            panic!("JIT_PANIC_TEST_MARKER_1");
        }
        cranelift_clear_error();
        let ptr = panicky as *const () as *const std::ffi::c_void;
        assert_eq!(execute_function_1(ptr, 7), JIT_PANIC);
        assert!(unsafe { std::ffi::CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .contains("panicked"));
    }

    #[test]
    fn execute_function_2_panic_returns_sentinel() {
        fn panicky(_a: i64, _b: i64) -> i64 {
            panic!("JIT_PANIC_TEST_MARKER_2");
        }
        cranelift_clear_error();
        let ptr = panicky as *const () as *const std::ffi::c_void;
        assert_eq!(execute_function_2(ptr, 1, 2), JIT_PANIC);
        assert!(unsafe { std::ffi::CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .contains("panicked"));
    }

    /// The guard must not interfere with healthy calls.
    #[test]
    fn execute_function_happy_path_still_returns_value() {
        fn add(a: i64, b: i64) -> i64 {
            a + b
        }
        cranelift_clear_error();
        let ptr = add as *const () as *const std::ffi::c_void;
        assert_eq!(execute_function_2(ptr, 40, 2), 42);
        assert!(
            cranelift_last_error().is_null(),
            "no error must be recorded on success"
        );
    }

    /// Null pointers still report a bad-handle failure, not the panic sentinel.
    #[test]
    fn execute_function_null_ptr_returns_minus_one() {
        assert_eq!(execute_function(std::ptr::null()), -1);
        assert_eq!(execute_function_1(std::ptr::null(), 0), -1);
        assert_eq!(execute_function_2(std::ptr::null(), 0, 0), -1);
    }

    // --- compile_guarded (compile + hot-swap paths) ---

    fn read_error() -> String {
        unsafe {
            let p = cranelift_last_error();
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    /// `compile_guarded` must never unwind into the OCaml host, and the
    /// report on the last-error channel must carry the *real* panic payload
    /// and the entry-point label — not a guessed message. Pre-fix the guard
    /// dropped the payload and hardcoded a "compile:" guess that was also
    /// wrong for the swap path (which shares the same guard).
    #[test]
    fn compile_guard_preserves_swap_panic_payload() {
        cranelift_clear_error();
        let res = compile_guarded("swap", || panic!("boom: corrupted IR at offset 42"));
        assert!(
            res.is_null(),
            "panic must yield a null result, never unwind"
        );
        let msg = read_error();
        assert!(
            msg.contains("swap"),
            "report must identify the entry point, got: {msg}"
        );
        assert!(
            msg.contains("boom: corrupted IR at offset 42"),
            "panic payload must be preserved, got: {msg}"
        );
        assert!(msg.contains("result is null"), "got: {msg}");
    }

    #[test]
    fn compile_guard_reports_non_string_payload() {
        cranelift_clear_error();
        let res = compile_guarded("compile", || std::panic::panic_any(42i32));
        assert!(res.is_null());
        let msg = read_error();
        assert!(
            msg.contains("non-string panic payload"),
            "non-string payloads must be flagged, not dropped, got: {msg}"
        );
    }

    #[test]
    fn compile_guard_passes_through_success() {
        cranelift_clear_error();
        let dummy: u8 = 7;
        let ptr = &dummy as *const u8 as *const std::ffi::c_void;
        let res = compile_guarded("swap", || ptr);
        assert_eq!(res, ptr, "success must pass the pointer through unchanged");
        assert!(read_error().is_empty(), "no spurious error on success");
    }

    /// The swap path's own real error message must win over any guard guess.
    #[test]
    fn swap_empty_ir_reports_real_message() {
        cranelift_clear_error();
        let res = cranelift_swap_binary(std::ptr::null(), 0);
        assert!(res.is_null());
        let msg = read_error();
        assert!(
            msg.contains("Empty IR passed to swap"),
            "the real failure reason must win, got: {msg}"
        );
    }
}

#[cfg(test)]
mod compile_guard_tests {
    use super::*;

    /// A minimal but VALID v2 CPS IR module: magic, module name, one
    /// function `f0` returning the constant 42. Building a healthy module
    /// first lets the swap test prove a failed recompile preserves it.
    fn healthy_module_ir() -> Vec<u8> {
        let mut ir: Vec<u8> = Vec::new();
        ir.extend_from_slice(&0x43505332u32.to_le_bytes()); // magic v2
        let name = "m0";
        ir.extend_from_slice(&(name.len() as u32).to_le_bytes());
        ir.extend_from_slice(name.as_bytes());
        ir.extend_from_slice(&1u32.to_le_bytes()); // func count
        let fname = "f0";
        ir.extend_from_slice(&(fname.len() as u32).to_le_bytes());
        ir.extend_from_slice(fname.as_bytes());
        ir.extend_from_slice(&0u32.to_le_bytes()); // param count
        ir.push(0); // ret type i64
                    // Body: statement 0x07 (return expr) + expression 0x01 (iconst) +
                    // the 8-byte constant 42. A minimal function that merely returns.
        let mut body: Vec<u8> = vec![0x07u8, 0x01];
        body.extend_from_slice(&42i64.to_le_bytes());
        ir.extend_from_slice(&(body.len() as u32).to_le_bytes());
        ir.extend_from_slice(&body);
        ir
    }

    /// IR that is structurally parseable but semantically malformed: a call
    /// to `__slot_get` (or `__record_new`) with ZERO arguments. The codegen
    /// reads `args[0]` / `args[1]` unconditionally for these primitives, so
    /// before CPS05 the empty arg list was an index-out-of-bounds panic — not
    /// a clean `Err`. `check_intrinsic_arity` now refuses this shape up front,
    /// which is the better outcome; the IR is kept because it is still the
    /// shortest malformed body that reaches the intrinsic lowering.
    fn zero_arg_slot_get_ir() -> Vec<u8> {
        let mut ir: Vec<u8> = Vec::new();
        ir.extend_from_slice(&0x43505332u32.to_le_bytes()); // magic v2
        let name = "m0";
        ir.extend_from_slice(&(name.len() as u32).to_le_bytes());
        ir.extend_from_slice(name.as_bytes());
        ir.extend_from_slice(&1u32.to_le_bytes()); // func count
        let fname = "f0";
        ir.extend_from_slice(&(fname.len() as u32).to_le_bytes());
        ir.extend_from_slice(fname.as_bytes());
        ir.extend_from_slice(&0u32.to_le_bytes()); // param count
        ir.push(0); // ret type i64
                    // Body: App statement 0x07 0x04, callee "__slot_get", 0 args.
        let mut body: Vec<u8> = vec![0x07u8, 0x04];
        let callee = "__slot_get";
        body.extend_from_slice(&(callee.len() as u32).to_le_bytes());
        body.extend_from_slice(callee.as_bytes());
        body.extend_from_slice(&0u32.to_le_bytes()); // arg count 0 → args[0] panics
        ir.extend_from_slice(&(body.len() as u32).to_le_bytes());
        ir.extend_from_slice(&body);
        ir
    }

    /// REGRESSION (fails on pre-fix code): malformed IR must never escape as a
    /// pointer, and the reason must reach the caller on the last-error channel.
    ///
    /// The layer that refuses it has moved: it used to be the panic guard
    /// (`catch_unwind` around a codegen index-out-of-bounds), and since CPS05
    /// it is `check_intrinsic_arity`, which names the offending intrinsic. The
    /// contract asserted here is the outcome both layers owe the OCaml host —
    /// null plus an explanation, never a crash — not which layer produced it;
    /// pinning "panicked" here would fail the moment a malformed shape is
    /// refused earlier, which is exactly what CPS05 did.
    #[test]
    fn malformed_intrinsic_arity_fails_closed_with_explanation() {
        cranelift_clear_error();
        let ir = zero_arg_slot_get_ir();
        let ptr = compile_to_function_named(ir.as_ptr(), ir.len(), std::ptr::null(), 0);
        assert!(
            ptr.is_null(),
            "panic-inducing IR must fail closed, got {:p}",
            ptr
        );
        let msg = unsafe { std::ffi::CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .to_string();
        assert!(
            msg.contains("__slot_get needs at least 2"),
            "last_error must name the malformed intrinsic, got: {msg}"
        );
    }

    /// The panic guard itself: any panic raised inside the compile — the arity
    /// check above now prevents this IR from causing one, but a future codegen
    /// path can still raise — must leave a null result and carry its reason on
    /// the last-error channel instead of unwinding across the `extern "C"`
    /// boundary. Driven through `compile_guarded` directly so the guard keeps a
    /// real panic to convert now that no known IR shape reaches one.
    #[test]
    fn compile_guard_converts_a_panic_into_a_null_with_its_reason() {
        cranelift_clear_error();
        let ptr = compile_guarded("unit-test", || panic!("boom from codegen"));
        assert!(ptr.is_null(), "a panicking compile must fail closed");
        let msg = unsafe { std::ffi::CStr::from_ptr(cranelift_last_error()) }
            .to_string_lossy()
            .to_string();
        assert!(
            msg.contains("unit-test: JIT panicked: boom from codegen"),
            "the guard must record the panic and its entry point, got: {msg}"
        );
    }

    /// `compile_to_function` delegates to the guarded named variant, so it
    /// inherits the same fail-closed contract.
    #[test]
    fn delegate_compile_is_guarded_too() {
        cranelift_clear_error();
        let ir = zero_arg_slot_get_ir();
        let ptr = compile_to_function(ir.as_ptr(), ir.len());
        assert!(ptr.is_null());
        assert!(
            !cranelift_last_error().is_null(),
            "delegate must record the codegen panic on the error channel"
        );
    }

    /// The hot-swap path compiles with the same codegen; a panic-inducing
    /// IR must fail closed there too, leaving the CURRENT module untouched.
    #[test]
    fn swap_panic_inducing_ir_fails_closed_and_preserves_current() {
        let ir = healthy_module_ir();
        let healthy = cranelift_swap_binary(ir.as_ptr(), ir.len());
        assert!(!healthy.is_null(), "healthy module must compile");

        cranelift_clear_error();
        let bad = zero_arg_slot_get_ir();
        let res = cranelift_swap_binary(bad.as_ptr(), bad.len());
        assert!(res.is_null(), "swap of panic-inducing IR must fail closed");
        assert!(
            !cranelift_last_error().is_null(),
            "swap codegen panic must be recorded on the error channel"
        );
        // The live module must be untouched: the entry still resolves.
        let fname = "f0";
        let ptr = lookup_function(fname.as_ptr(), fname.len());
        assert!(!ptr.is_null(), "live module survives a failed swap");
    }

    /// REGRESSION (fails on pre-fix code): the error channel must describe
    /// the MOST RECENT call. Before `austral_unf_translate` cleared the
    /// channel at entry, a failed compile left a stale error that a
    /// subsequent SUCCESSFUL translate never removed — the OCaml
    /// Deltanet_plugin could misattribute the old failure to the new
    /// translation. Now the stale text is gone after a healthy call.
    #[cfg(feature = "unfer-kernel")]
    #[test]
    fn successful_unf_translate_clears_stale_compile_error() {
        use std::ffi::CStr;

        // 1. A failing compile populates the channel (panic-inducing IR).
        cranelift_clear_error();
        let bad = zero_arg_slot_get_ir();
        let ptr = compile_to_function_named(bad.as_ptr(), bad.len(), std::ptr::null(), 0);
        assert!(ptr.is_null());
        assert!(
            !cranelift_last_error().is_null(),
            "a failed compile must record its error"
        );

        // 2. A successful translate must refresh the channel.
        let src = c"(x + 3)";
        let out = austral_unf_translate(src.as_ptr());
        assert!(
            !out.is_null(),
            "translate must succeed: {:?}",
            unsafe { CStr::from_ptr(cranelift_last_error()) }.to_string_lossy()
        );
        unsafe {
            let _ = CString::from_raw(out);
        }

        // 3. The channel is now fresh: no stale failure text remains.
        assert!(
            cranelift_last_error().is_null(),
            "a successful call must clear the stale error channel"
        );
    }

    /// The trappingDivide decision: the abort contract covers BOTH division
    /// by zero and `i64::MIN / -1` overflow. The extern symbol aborts on
    /// None; this pins the decision itself (fail-closed on both).
    #[test]
    fn trapping_divide_fails_closed_on_zero_and_overflow() {
        assert_eq!(trapping_divide_checked(10, 2), Some(5));
        assert_eq!(
            trapping_divide_checked(1, 0),
            None,
            "divide by zero must abort per the trapping contract"
        );
        assert_eq!(
            trapping_divide_checked(i64::MIN, -1),
            None,
            "i64::MIN / -1 overflow must abort, not silently wrap"
        );
        assert_eq!(trapping_divide_checked(i64::MIN, 1), Some(i64::MIN));
        assert_eq!(
            trapping_divide_checked(i64::MAX, -1),
            Some(i64::MAX.wrapping_neg())
        );
    }
}

#[cfg(test)]
mod hotswap_tests {
    use super::au_cell_swap;

    /// P5 #32: verify the hot-swap gate is callable and guards invalid IDs.
    ///
    /// `au_cell_swap` wraps `cell_swap` (cell_loader.c:82) which bounds-checks
    /// `old_id` against the live `cell_table` (size `cell_count`, starts at 0).
    /// ID 0 is always out of range; U64::MAX is always out of range. The C
    /// function therefore returns `false` without touching the table.
    ///
    /// Full end-to-end hot-swap (load cell V1 → run → swap to V2 → run again)
    /// is tested at the shell level via `make hotswap-test` in `safestos/`
    /// (builds `cells/counter_v1.so` + `cells/counter_v2.so`, runs
    /// `test/hotswap_e2e` which loads V1, steps, swaps to V2 with state
    /// migration, steps again, and asserts the counter was preserved).
    /// This Rust test verifies the Rust→C linkage and the guard path
    /// without the C scheduler.
    #[test]
    fn hotswap_rejects_invalid_cell_id() {
        assert!(
            !au_cell_swap(0, std::ptr::null_mut()),
            "cell_id 0 is below the 1-indexed table"
        );
        assert!(
            !au_cell_swap(u64::MAX, std::ptr::null_mut()),
            "cell_id u64::MAX exceeds cell_count (0 at test time)"
        );
    }

    /// P5 #32: verify the hot-swap **compatibility gate** (`cell_can_replace`).
    ///
    /// This is the decision function called by `cell_swap` before replacing a
    /// cell in the live table. It checks: (1) both pointers non-NULL, (2)
    /// `type_hash` strings match exactly, (3) `new->required_caps` ⊆
    /// `old->required_caps`. We construct minimal `#[repr(C)]` structs matching
    /// the first two fields of the C `CellDescriptor` (vm.h:65) — the only
    /// fields `cell_can_replace` reads — and exercise all four decision paths.
    use std::ffi::CString;
    use std::os::raw::c_char;

    #[repr(C)]
    struct TestCellDesc {
        type_hash: *const c_char,
        required_caps: u64,
    }

    fn desc(hash: &str, caps: u64) -> TestCellDesc {
        TestCellDesc {
            type_hash: CString::new(hash).unwrap().into_raw(),
            required_caps: caps,
        }
    }

    fn reclaim(d: &TestCellDesc) {
        unsafe {
            let _ = CString::from_raw(d.type_hash as *mut c_char);
        }
    }

    #[test]
    fn hotswap_gate_accepts_compatible() {
        let old = desc("abc123", 0b111);
        let new = desc("abc123", 0b101);
        assert!(
            super::au_cell_can_replace(
                &old as *const _ as *const std::ffi::c_void,
                &new as *const _ as *const std::ffi::c_void,
            ),
            "same type_hash + subset caps → compatible"
        );
        reclaim(&old);
        reclaim(&new);
    }

    #[test]
    fn hotswap_gate_rejects_null() {
        assert!(
            !super::au_cell_can_replace(std::ptr::null(), std::ptr::null()),
            "NULL descriptors → incompatible"
        );
    }

    #[test]
    fn hotswap_gate_rejects_type_mismatch() {
        let old = desc("abc123", 0b111);
        let new = desc("xyz789", 0b111);
        assert!(
            !super::au_cell_can_replace(
                &old as *const _ as *const std::ffi::c_void,
                &new as *const _ as *const std::ffi::c_void,
            ),
            "different type_hash → incompatible"
        );
        reclaim(&old);
        reclaim(&new);
    }

    #[test]
    fn hotswap_gate_rejects_caps_escalation() {
        let old = desc("abc123", 0b101);
        let new = desc("abc123", 0b111);
        assert!(
            !super::au_cell_can_replace(
                &old as *const _ as *const std::ffi::c_void,
                &new as *const _ as *const std::ffi::c_void,
            ),
            "new caps ⊃ old caps → incompatible (capability escalation)"
        );
        reclaim(&old);
        reclaim(&new);
    }
}

/// PLAN_lfi.md L5: the pinned-register seam itself.
///
/// L5 chose *no* vendored Cranelift and *no* post-codegen rewriter: the
/// `enable_pinned_reg` setting already removes x21 from register allocation,
/// and `get_pinned_reg` reads it explicitly. The verifier refuses the read
/// without the setting
/// (`GetPinnedReg/SetPinnedReg cannot be used without enable_pinned_reg`),
/// which is what makes the reservation fail-closed rather than advisory.
#[cfg(all(test, target_arch = "aarch64"))]
mod pinned_reg_tests {
    use cranelift_codegen::ir::{types, AbiParam, InstBuilder};
    use cranelift_codegen::settings::{Configurable, Flags};
    use cranelift_codegen::Context;
    use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};

    /// Compile a CLIF function that reads the pinned register, with the
    /// setting either on or off.
    fn compile_reading_pinned_reg(enable: bool) -> Result<(), String> {
        let target_builder =
            cranelift_native::builder().map_err(|e| format!("native builder: {e}"))?;
        let mut flags = cranelift_codegen::settings::builder();
        if enable {
            Configurable::set(&mut flags, "enable_pinned_reg", "true")
                .map_err(|e| format!("set enable_pinned_reg: {e:?}"))?;
        }
        let isa = target_builder
            .finish(Flags::new(flags))
            .map_err(|e| format!("isa finish: {e}"))?;

        let mut ctx = Context::new();
        ctx.func.signature.returns.push(AbiParam::new(types::I64));
        {
            let mut fctx = FunctionBuilderContext::new();
            let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fctx);
            let entry = builder.create_block();
            builder.append_block_params_for_function_params(entry);
            builder.switch_to_block(entry);
            let base = builder.ins().get_pinned_reg(types::I64);
            builder.ins().return_(&[base]);
            builder.seal_block(entry);
            builder.finalize(isa.frontend_config());
        }
        ctx.verify(&*isa).map_err(|e| format!("{e:?}"))?;
        let mut ctrl = cranelift_control::ControlPlane::default();
        ctx.compile(&*isa, &mut ctrl)
            .map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    #[test]
    fn pinned_reg_read_needs_the_reservation() {
        let refused = compile_reading_pinned_reg(false)
            .expect_err("reading x21 without enable_pinned_reg must be refused");
        assert!(
            refused.contains("enable_pinned_reg"),
            "the refusal must name the setting, got: {refused}"
        );
        compile_reading_pinned_reg(true).expect("reading x21 is valid once x21 is reserved");
    }

    /// The env opt-in is the seam the JIT builders call, and it is
    /// fail-closed off by default (the setting is not silently enabled).
    #[test]
    fn pinned_reg_opt_in_is_the_environment_witness() {
        assert!(!super::pinned_reg_requested());
    }
}
