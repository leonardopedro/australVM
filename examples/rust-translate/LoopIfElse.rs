// The M3 loop-`if`/`else` fixture: both arms of an `if` inside a counted
// `for` body. `scripts/llm-translate rust-cps` compares its lowering with the
// compiler's CPS body for `LoopIfElse.aum` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=9 {
        if i > 5 {
            total = total + n;
        } else {
            total = total + 1;
        }
    }
    total
}
