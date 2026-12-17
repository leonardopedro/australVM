// The M3 loop-while-if fixture: an `if`/`else` inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 7 {
        if i > 5 {
            total = total + n;
        } else {
            total = total + 1;
        }
        i = i + 1;
    }
    total
}
