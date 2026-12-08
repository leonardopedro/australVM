//! An object the cell translator must refuse by name.
//!
//! Reading an `extern static` goes through the GOT: rustc emits
//! `R_AARCH64_ADR_GOT_PAGE` + `R_AARCH64_LD64_GOT_LO12_NC`, neither of which a
//! flat cell's symbol table can express (there is no data segment or GOT). The
//! translator refuses the type instead of writing a relocation that would
//! point nowhere. `run-rust.sh` exercises that refusal end to end.

extern "C" {
    static HOST_VALUE: i32;
}

#[no_mangle]
pub extern "C" fn main() -> i64 {
    unsafe { HOST_VALUE as i64 }
}
