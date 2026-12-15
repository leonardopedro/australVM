// The Rust side of the `if` fragment `scripts/llm-translate run` compares at the
// CPS lowering (§12.6 G12.9).
//
// `choose` is the function `IfSame.aum` translates, so the run has a Rust
// reference to read (G12.7) for a body the net layer refuses. The comparison it
// is gated on is the two modules' CPS lowering, not this file: this is the
// specification the prompt carries, and the reader names its `cmp_lt` and `if`
// rather than lowering it (M2 is unbuilt).
pub fn choose(n: i64) -> i64 {
    if n < 2 {
        1
    } else {
        2
    }
}
