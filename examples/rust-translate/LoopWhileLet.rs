// The M3 loop-while-let fixture: a `let` local inside a bounded `while` loop body (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    let mut i: i64 = 0;
    while i <= 5 {
        let add: i64 = n + 1;
        total = total + add;
        i = i + 1;
    }
    total
}
