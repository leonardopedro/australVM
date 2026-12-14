// The reference function for the §12 fixtures (PLAN_avm_pkg.md §12).
//
// It is inside the only fragment the net layer compares: straight-line Int64
// arithmetic, every parameter consumed exactly once, no call, no branch, no
// loop. AddPair.aum is its trusted Austral translation and the pair is what
// `scripts/llm-translate` checks a candidate against.
pub fn add_pair(x: i64, y: i64) -> i64 {
    x + y
}
