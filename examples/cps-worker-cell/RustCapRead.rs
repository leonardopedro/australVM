//! A Rust object whose capability import crosses the cell boundary.
//!
//! `main` receives the capability root **index**, and a `(pointer, length)`
//! pair for the name `cps_worker --cap-name` allocated on the host. It calls
//! `au_cap_read`, which the loader resolves to the worker's capability-read
//! thunk (`avm-pkg load --cap-read ADDR`). The host side of that call reads
//! through `capstd_mod::InstanceCaps`, so the root's rights, the owning module
//! and revocation all apply — nothing in this object touches a path or a file
//! descriptor.
//!
//! The name arrives as an argument rather than as a string literal because a
//! literal lives in `.rodata`, and the flat cell format carries function
//! bodies, not data sections. The translator would refuse the ADRP/ADD pair
//! rather than mistranslate the reference.
//!
//! `black_box` keeps rustc from turning the call into a tail `b`
//! (`R_AARCH64_JUMP26`), which the cell linker does not apply.

extern "C" {
    fn au_cap_read(handle: i64, name: *const u8, len: i64) -> i64;
}

#[no_mangle]
pub extern "C" fn main(handle: i64, name: i64, len: i64) -> i64 {
    let read = unsafe { au_cap_read(handle, name as *const u8, len) };
    core::hint::black_box(read)
}
