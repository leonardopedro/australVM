// The M3 variable-bound fixture: an inclusive range whose end is a parameter.
// The Austral reference `LoopBound.aum` takes that bound as `Index`, so the
// behavioural gate needs an `Index` parameter (§12.4 M3).
pub fn sum_to(n: i64, m: i64) -> i64 {
    let mut total: i64 = 0;
    for i in 0..=m {
        total = total + n;
    }
    total
}
