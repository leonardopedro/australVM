// The M3 loop-while-if-nested-if-let fixture: a `let` local in the `if` arm of an `if` nested in the `if` arm of a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 3 {
            if n > 1 {
                let hi: i64 = n + 1;
                total = total + hi;
            } else {
                total = total + n;
            }
        } else {
            total = total + 1;
        }
        i = i + 1;
    }
    total
}
