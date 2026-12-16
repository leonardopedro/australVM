// The Rust side of the `let` fragment for the CPS differential (§12).
pub fn double(x: i64, y: i64) -> i64 {
    let s = x + y;
    s * 2
}
