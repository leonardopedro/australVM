// The Bool-operator fixture: `&&` lowers to the compiler's `(a && b)`.
// `scripts/llm-translate rust-cps` compares it with `BoolOps.aum` (§12 G12.10).
pub fn both(a: bool, b: bool) -> bool {
    a && b
}
