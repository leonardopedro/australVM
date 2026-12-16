// The M3 loop-`if` fixture: an `if` (with no `else`) inside a counted `for`
// body. `scripts/llm-translate rust-cps` compares its lowering with the
// compiler's CPS body for `LoopIf.aum` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=9 {
        if i > 5 {
            total = total + n;
        }
    }
    total
}
