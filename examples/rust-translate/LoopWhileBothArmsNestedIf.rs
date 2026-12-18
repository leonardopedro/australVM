// The M3 loop-while-both-arms-nested-if fixture: an `if`/`else` nested in both arms of an `if`/`else` inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        if i > 3 {
            if n > 1 {
                total = total + n;
            } else {
                total = total + 1;
            }
        } else {
            if n > 2 {
                total = total + 2;
            } else {
                total = total + 3;
            }
        }
        i = i + 1;
    }
    total
}
