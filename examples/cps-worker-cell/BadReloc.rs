//! An object the cell translator must refuse by name.
//!
//! Reading an `extern static` goes through the GOT: rustc emits
//! `R_AARCH64_ADR_GOT_PAGE` + `R_AARCH64_LD64_GOT_LO12_NC`. A cell now carries
//! read-only data (so an `ADRP`/`ADD` pair to `.rodata` links), but it has no
//! writable data and no GOT, so the loader cannot give the slot an address.
//! The translator refuses the type instead of writing a relocation that would
//! point nowhere. `run-rust.sh` exercises that refusal end to end.

extern "C" {
    static HOST_VALUE: i32;
}

#[no_mangle]
pub extern "C" fn main() -> i64 {
    unsafe { HOST_VALUE as i64 }
}
