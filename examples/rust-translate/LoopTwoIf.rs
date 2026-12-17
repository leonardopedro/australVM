// The M3 loop-two-if fixture: two `if` statements in sequence inside a counted loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=2 {
        if n > 0 {
            total = total + n;
        }
        if n > 1 {
            total = total + 1;
        }
    }
    total
}
