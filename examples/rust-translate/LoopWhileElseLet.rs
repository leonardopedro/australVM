// The M3 loop-while-else-let fixture: a `let` local inside an `else` arm inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 2 {
            total = total + n;
        } else {
            let add: i64 = n + 1;
            total = total + add;
        }
        i = i + 1;
    }
    total
}
