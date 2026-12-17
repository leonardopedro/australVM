// The M3 loop-start fixture: a counted loop whose start is not zero (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 1..=3 {
        total = total + n;
    }
    total
}
