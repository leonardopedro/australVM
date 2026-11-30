// The provider identity `run_project.sh` pins. The capability workflow does
// not call it: `rs_cap_*` is provided by the runtime, not by a library. It
// exists so the project document has a real library to admit, which is what
// makes `ProviderSet` and the library digest part of the measured run rather
// than a code path the demo skips.
#[no_mangle]
pub extern "C" fn rs_cap_fs_provider() -> i64 {
    1
}
