// The M3 nested-loop-if fixture: a counted `for` whose body holds an `if`
// inside the inner counted `for` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=1 {
        for j in 0..=2 {
            if n > 0 {
                total = total + n;
            }
        }
    }
    total
}
