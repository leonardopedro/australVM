// The control for the `&mut i64` parameter (§12.6 G12.7).
//
// M2's convention returns one `(T, R)` pair, so only one `&mut` parameter
// fits. This body is otherwise inside the fragment, and the second `&mut`
// parameter must be refused as `parameter` rather than counted as zero `i64`
// parameters and passed.
pub fn pair_mut(x: &mut i64, y: &mut i64) -> i64 {
    *x = *x + *y;
    *x
}
