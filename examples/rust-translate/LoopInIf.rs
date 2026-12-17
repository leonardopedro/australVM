// The M3 loop-in-if fixture: a counted `for` inside an `if` arm (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    if n > 0 {
        for i in 0..=2 {
            total = total + n;
        }
    }
    total
}
