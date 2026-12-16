// The MIR fixture for M2's `&mut i64` parameter (§12.6 G12.7).
//
// M2's subset lists `&mut T` as a returned `(T, R)` pair. The Rust function
// takes one `&mut i64` parameter, writes through it, and returns `i64`; the
// reader names the parameter as `&mut i64` and the returned type as the pair
// `(i64, i64)`, with the write and the read through the parameter accepted.
pub fn bump(x: &mut i64, y: i64) -> i64 {
    *x = *x + y;
    *x
}
