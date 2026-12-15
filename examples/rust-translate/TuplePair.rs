// The MIR fixture for M2's tuple return (§12.6 G12.7).
//
// M2's subset lists `&mut T` as a returned `(T, R)` pair. In this tree a Rust
// function that returns `(i64, i64)` reads as the tuple construction
// `_0 = (copy _2, copy _1);` and the reader names that `tuple`. It is named,
// not lowered: the MIR reader checks the shape and the types, nothing here
// builds a net.
pub fn swap_pair(x: i64, y: i64) -> (i64, i64) {
    (y, x)
}
