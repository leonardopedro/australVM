// The M3 loop-while-both-arms-nested-while-let fixture: a `let` local inside a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 2 {
        if i > 1 {
            let mut j: i64 = 0;
            while j <= 2 {
                let add: i64 = n + 1;
                total = total + add;
                j = j + 1;
            }
        } else {
            let mut k: i64 = 0;
            while k <= 2 {
                let add: i64 = n + 2;
                total = total + add;
                k = k + 1;
            }
        }
        i = i + 1;
    }
    total
}
