//! A Rust object whose `.rodata` holds a pointer table.
//!
//! `NAMES` is an array of `&str`. rustc lays the two string literals in
//! `.rodata` and the array in a second `.rodata` section whose entries are
//! `R_AARCH64_PREL32` offsets (`Arm64Prel32`, `S + A - P`). The translator now
//! carries that table *with* its own relocations, so the pointer at index 0
//! names the string by relative offset inside the cell; the entry reads the
//! first byte back (`'a'` = 97).
//!
//! `get_unchecked` keeps `core::panicking::panic_bounds_check` out of the
//! object: a cell has no runtime to call it with, and the point here is the
//! table, not the check. `black_box` keeps the index and the read live.

static NAMES: [&str; 2] = ["abc", "de"];

#[no_mangle]
pub extern "C" fn main() -> i64 {
    let i = core::hint::black_box(0usize);
    let s = unsafe { *NAMES.get_unchecked(i) };
    core::hint::black_box(s.as_bytes()[0] as i64)
}
