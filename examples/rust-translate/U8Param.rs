// The MIR parameter control for `scripts/llm-translate mir` (§12.6 G12.7).
//
// The compared fragment admits `i64`, `bool` and one `&mut i64` parameter; a
// `u8` parameter is refused with the header shown, not dropped from the count.
pub fn widened(x: u8) -> i64 {
    1
}
