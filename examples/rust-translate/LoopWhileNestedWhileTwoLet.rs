// The M3 loop-while-nested-while-two-let fixture: two `let` locals inside a bounded `while` loop nested in another bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 2 {
        let mut j: i64 = 0;
        while j <= 2 {
            let add: i64 = n + 1;
            let twice: i64 = add + add;
            total = total + twice;
            j = j + 1;
        }
        i = i + 1;
    }
    total
}
