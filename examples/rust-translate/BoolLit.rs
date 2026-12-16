// The MIR bool-literal check for `scripts/llm-translate mir` (§12 G12.7).
//
// A branch returning `true` and `false` writes `_0 = const true` and
// `_0 = const false`. The reader admits those on a bool place and names them;
// `rust_front` lowers the same literal.
pub fn nonneg(x: i64) -> bool {
    if x >= 0 {
        true
    } else {
        false
    }
}
