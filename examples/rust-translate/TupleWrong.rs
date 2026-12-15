// The control for the tuple return (§12.6 G12.7).
//
// The body is inside the fragment — one add, one comparison, one tuple — and
// the return is `(i64, bool)`, which is not the returned `(i64, i64)` pair M2's
// subset names. The reader must refuse it with the element type shown, not
// read a tuple of any types as the pair.
pub fn pair_bad(x: i64, y: i64) -> (i64, bool) {
    (x + y, x < y)
}
