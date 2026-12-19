// The M3 loop-while-else-nested-while-let fixture: a `let` local inside a bounded `while` loop nested inside the `else` arm of a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 2 {
        if i > 0 {
            total = total + n;
        } else {
            let mut j: i64 = 0;
            while j <= 2 {
                let add: i64 = n + 1;
                total = total + add;
                j = j + 1;
            }
        }
        i = i + 1;
    }
    total
}
