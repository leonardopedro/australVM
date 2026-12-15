// The MIR bool-parameter check for `scripts/llm-translate mir` (§12.6 G12.7).
//
// Counting the `: i64` in the function header dropped this parameter and
// reported `0 i64 parameter(s)`; the reader must count it as a bool parameter.
pub fn widened(x: bool) -> i64 {
    1
}
