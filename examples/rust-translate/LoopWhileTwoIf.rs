// The M3 loop-while-two-if fixture: two `if` statements in sequence inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 2 {
            total = total + n;
        }
        if i < 4 {
            total = total + 1;
        }
        i = i + 1;
    }
    total
}
