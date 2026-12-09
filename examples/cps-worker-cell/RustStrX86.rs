//! The `x86_64` half of the string-literal example: two literals, each
//! reached through its own PC-relative `lea`.
//!
//! On x86_64 rustc does not use `ADRP`/`ADD`; it materialises the address with
//! `lea reg, [rip + .Llit]`, whose displacement is `R_X86_64_PC32` against the
//! `.rodata` section (addend `-4`, because RIP already points past the
//! instruction). The translator carries each literal as a data symbol, the
//! cell records one `X86PCRel4` per reference, and the linker patches
//! `S + A - P` into each disp32 — the same data path the aarch64 `RustStr.rs`
//! exercises through `Arm64AdrPrelPgHi21`/`Arm64AddAbsLo12Nc`, with a
//! different instruction and, here, more than one data symbol.
//!
//! No libc and no foreign symbol: `main` reads the first byte of both literals
//! and returns their sum (`'p' + '.'` = 158). Two references rather than one
//! is the point — a cell that carried only the first literal would link, but
//! the second `lea` would name an address the data region does not hold.
//! `black_box` keeps the pointers live and the indices opaque, as in the other
//! cell examples. The object is compiled for `x86_64-linux-android` only
//! because that is the `x86_64` core the local toolchain has installed; it is
//! a plain SysV `ET_REL` object, and the cell carries nothing from that
//! target's C library.

static NAME: &str = "probe.txt";
static SUFFIX: &str = ".lock";

#[no_mangle]
pub extern "C" fn main() -> i64 {
    let a = core::hint::black_box(NAME);
    let b = core::hint::black_box(SUFFIX);
    let i = core::hint::black_box(0usize);
    let x = unsafe { *a.as_bytes().get_unchecked(i) } as i64;
    let y = unsafe { *b.as_bytes().get_unchecked(i) } as i64;
    core::hint::black_box(x + y)
}
