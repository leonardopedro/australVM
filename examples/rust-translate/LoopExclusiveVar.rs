// The M3 exclusive-range control: a variable end cannot be folded into the
// inclusive bound without an extra subtraction, so the lowering refuses it
// instead of treating `0..n` as `0..=n` (§12.4 M3).
pub fn sum_to(n: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..n {
        total = total + 1;
    }
    total
}
