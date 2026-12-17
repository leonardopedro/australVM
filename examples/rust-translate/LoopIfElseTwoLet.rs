// The M3 loop-if-else-two-let fixture: two `let` locals inside an `else` arm inside a counted loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=3 {
        if i > 1 {
            total = total + n;
        } else {
            let add: i64 = n + 1;
            let extra: i64 = add + n;
            total = total + extra;
        }
    }
    total
}
