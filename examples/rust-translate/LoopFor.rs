// The M3 loop fixture: a counted `for` over an inclusive finite range.
// `scripts/llm-translate rust-cps` compares its lowering with the compiler's
// CPS body for `LoopSum.aum` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=9 {
        total = total + n;
    }
    total
}
