//! A Rust object that names a file with its own string literal.
//!
//! `main` receives the capability root **index**. The name `probe.txt` is a
//! `&'static [u8]` literal, which rustc keeps in `.rodata`; referring to it
//! compiles to the `ADRP`/`ADD` pair the cell translator now carries as a data
//! symbol (`Arm64AdrPrelPgHi21` + `Arm64AddAbsLo12Nc`). The pointer handed to
//! `au_cap_read` therefore names bytes **inside the cell's mapped text**, and
//! the worker's range check admits them because they are part of the image —
//! no `--cap-name` argument is involved.
//!
//! `black_box` keeps rustc from turning the call into a tail `b`
//! (`R_AARCH64_JUMP26`), which the cell linker does not apply, and keeps the
//! literal's address live instead of folding the read.

extern "C" {
    fn au_cap_read(handle: i64, name: *const u8, len: i64) -> i64;
}

#[no_mangle]
pub extern "C" fn main(handle: i64) -> i64 {
    let name: &'static [u8] = b"probe.txt";
    let read = unsafe { au_cap_read(handle, name.as_ptr(), name.len() as i64) };
    core::hint::black_box(read)
}
