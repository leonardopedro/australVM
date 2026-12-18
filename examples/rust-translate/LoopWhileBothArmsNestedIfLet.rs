// The M3 loop-while-both-arms-nested-if-let fixture: a `let` local in each nested `if` arm of an `if`/`else` inside both arms of an `if`/`else` inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 3 {
            if n > 1 {
                let hi: i64 = n + 1;
                total = total + hi;
            } else {
                total = total + 1;
            }
        } else {
            if n > 2 {
                let lo: i64 = n + 2;
                total = total + lo;
            } else {
                total = total + 3;
            }
        }
        i = i + 1;
    }
    total
}
