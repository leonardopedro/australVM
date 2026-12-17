// The M3 loop-two-let fixture: a second `let` local that uses the first inside a counted loop (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=3 {
        let add: i64 = n + 1;
        let extra: i64 = add + n;
        total = total + extra;
    }
    total
}
