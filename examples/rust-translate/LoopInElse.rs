// The M3 loop-in-else fixture: a counted loop inside the `else` arm (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    if n > 0 {
        total = 1;
    } else {
        for i in 0..=2 {
            total = total + n;
        }
    }
    total
}
