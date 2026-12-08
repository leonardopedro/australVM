// The Rust+cap-std cell path's smallest slice (U26): one `extern "C"` entry
// with no imports and no data, so the example measures the *packaging* step
// (object → AVCE → signed cell → executor), not Rust's runtime.
//
// `main` is the name `cps_worker --image` calls, and the CPS one-word ABI is
// an `i64` in `x0`. A constant needs no allocator, no panic runtime and no
// host symbol, which is what keeps the object a single function body with no
// relocations — the shape `avce-from-object` translates.
#[no_mangle]
pub extern "C" fn main() -> i64 {
    42
}
