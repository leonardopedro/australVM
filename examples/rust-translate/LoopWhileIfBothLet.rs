// The M3 loop-while-if-both-let fixture: a `let` local in both arms of an `if`/`else` inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 3 {
            let hi: i64 = n + 1;
            total = total + hi;
        } else {
            let lo: i64 = n + 2;
            total = total + lo;
        }
        i = i + 1;
    }
    total
}
