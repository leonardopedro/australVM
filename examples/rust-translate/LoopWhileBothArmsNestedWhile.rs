// The M3 loop-while-both-arms-nested-while fixture: a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 2 {
        if i > 0 {
            let mut j: i64 = 0;
            while j <= 2 {
                total = total + n;
                j = j + 1;
            }
        } else {
            let mut j: i64 = 0;
            while j <= 2 {
                total = total + 1;
                j = j + 1;
            }
        }
        i = i + 1;
    }
    total
}
