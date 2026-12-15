// The MIR parameter control for `scripts/llm-translate mir` (§12.6 G12.7).
//
// The compared fragment is `i64` parameters only. Counting the `: i64` in the
// function header dropped every other parameter, so this body used to pass with
// `0 i64 parameter(s)`; the reader must refuse it and name the header instead.
pub fn widened(x: bool) -> i64 {
    1
}
