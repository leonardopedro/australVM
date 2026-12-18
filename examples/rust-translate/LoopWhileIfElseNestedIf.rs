// The M3 loop-while-if-else-nested-if fixture: an `if`/`else` nested in the `if` arm of a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 3 {
            if n > 1 {
                let add: i64 = n + 1;
                total = total + add;
            } else {
                total = total + 1;
            }
        } else {
            total = total + n;
        }
        i = i + 1;
    }
    total
}
