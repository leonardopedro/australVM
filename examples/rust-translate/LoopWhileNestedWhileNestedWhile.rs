// The M3 loop-while-nested-while-nested-while fixture: a bounded `while` loop nested inside a bounded `while` loop nested inside a bounded `while` loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 1 {
        let mut j: i64 = 0;
        while j <= 1 {
            let mut k: i64 = 0;
            while k <= 1 {
                total = total + (n + 1);
                k = k + 1;
            }
            j = j + 1;
        }
        i = i + 1;
    }
    total
}
