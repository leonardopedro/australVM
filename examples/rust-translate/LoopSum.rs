// The MIR loop control for `scripts/llm-translate mir` (§12.6 G12.7).
//
// A `while` body has the same comparison and `switchInt` as an `if`, so a
// reader that admits a branch on shape alone would read this as straight-line
// code. The back edge (`goto -> bb1` from bb4) is what separates the two, and
// the reader must name it `loop` instead of accepting the function.
pub fn loop_sum(n: i64) -> i64 {
    let mut i: i64 = 0;
    let mut s: i64 = 0;
    while i < n {
        s = s + i;
        i = i + 1;
    }
    s
}
