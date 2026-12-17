// The M3 sequential-loop fixture: two counted `for` loops one after the other.
// `scripts/llm-translate rust-cps` compares its lowering with the compiler's
// CPS body for `SequentialLoop.aum` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=2 {
        total = total + n;
    }
    for j in 0..=4 {
        total = total + 1;
    }
    total
}
