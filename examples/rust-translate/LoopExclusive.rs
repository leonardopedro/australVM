// The M3 exclusive-range fixture: `0..10` is ten iterations (0 through 9),
// the same fold `LoopSum.aum` writes as `for i from 0 to 9` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..10 {
        total = total + n;
    }
    total
}
