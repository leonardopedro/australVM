// The M3 bounded `while` fixture: a mutable counter declared before the loop,
// guard `i <= 9`, and the increment as the last body statement. It lowers to
// the same finite-range fold as `for` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 9 {
        total = total + n;
        i = i + 1;
    }
    total
}
