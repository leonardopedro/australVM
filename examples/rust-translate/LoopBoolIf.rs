// The M3 loop-bool-if fixture: a Bool `&&` condition in an `if`/`else`
// inside a counted loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=2 {
        if n > 0 && n < 10 {
            total = total + n;
        } else {
            total = total + 1;
        }
    }
    total
}
