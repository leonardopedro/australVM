// The M3 loop-in-else-let fixture: a `let` local inside a counted `for` inside an `else` arm (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    if n > 0 {
        total = total + n;
    } else {
        for i in 0..=2 {
            let add: i64 = n + 1;
            total = total + add;
        }
    }
    total
}
