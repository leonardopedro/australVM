// The Rust side of the expression-`if` fragment for the CPS differential (§12).
pub fn choose(n: i64, one: i64, two: i64) -> i64 {
    if n < 2 {
        one
    } else {
        two
    }
}
