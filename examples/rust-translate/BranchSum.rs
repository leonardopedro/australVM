// The MIR control for `scripts/llm-translate mir` (§12.6 G12.7).
//
// The body is one `if`, so its MIR is a comparison plus a `switchInt`: outside
// the straight-line fragment the loop compares, and the reader must say so with
// the constructs named rather than accept the function because it type-checks.
pub fn branch_sum(x: i64, y: i64) -> i64 {
    if x > y {
        x - y
    } else {
        y - x
    }
}
