// The M3 loop-else-nested-if-let fixture: a `let` local inside an `if` nested in an `else` arm inside a counted loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=3 {
        if i > 1 {
            total = total + n;
        } else {
            if n > 1 {
                let add: i64 = n + 1;
                total = total + add;
            } else {
                total = total + 1;
            }
        }
    }
    total
}
