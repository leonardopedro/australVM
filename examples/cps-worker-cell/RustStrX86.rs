//! The `x86_64` half of the string-literal example: a literal reached through
//! a PC-relative `lea`.
//!
//! On x86_64 rustc does not use `ADRP`/`ADD`; it materialises the address with
//! `lea reg, [rip + .Llit]`, whose displacement is `R_X86_64_PC32` against the
//! `.rodata` section (addend `-4`, because RIP already points past the
//! instruction). The translator carries the literal as a data symbol, the cell
//! records `X86PCRel4`, and the linker patches `S + A - P` into the disp32 —
//! the same data path the aarch64 `RustStr.rs` exercises through
//! `Arm64AdrPrelPgHi21`/`Arm64AddAbsLo12Nc`, with a different instruction.
//!
//! No libc and no foreign symbol: `main` reads its own literal and returns
//! `probe.txt[0]` (`'p'` = 112). `black_box` keeps the pointer live and the
//! index opaque, as in the other cell examples. The object is compiled for
//! `x86_64-linux-android` only because that is the `x86_64` core the local
//! toolchain has installed; it is a plain SysV `ET_REL` object, and the cell
//! carries nothing from that target's C library.

static NAME: &str = "probe.txt";

#[no_mangle]
pub extern "C" fn main() -> i64 {
    let s = core::hint::black_box(NAME);
    let i = core::hint::black_box(0usize);
    let b = unsafe { *s.as_bytes().get_unchecked(i) };
    core::hint::black_box(b as i64)
}
