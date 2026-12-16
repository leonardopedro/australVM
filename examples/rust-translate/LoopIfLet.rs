// The M3 loop-if-let fixture: a `let` local inside an `if` arm inside a counted loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=3 {
        if i > 1 {
            let add: i64 = n + 1;
            total = total + add;
        } else {
            let add: i64 = 1;
            total = total + add;
        }
    }
    total
}
