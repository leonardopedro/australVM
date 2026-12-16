// The M3 nested-loop fixture: a counted `for` inside another counted `for`.
// `scripts/llm-translate rust-cps` compares its lowering with the compiler's
// CPS body for `NestedLoop.aum` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=9 {
        for j in 0..=2 {
            total = total + n;
        }
    }
    total
}
