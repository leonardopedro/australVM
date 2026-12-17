// The M3 loop-while-else-nested-if-two-let fixture: two `let` locals inside an `if` nested in an `else` arm inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 1 {
            total = total + n;
        } else {
            if n > 1 {
                let add: i64 = n + 1;
                let extra: i64 = add + n;
                total = total + extra;
            } else {
                total = total + 1;
            }
        }
        i = i + 1;
    }
    total
}
