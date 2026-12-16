// The Bool-operator fixture: `||` lowers to the compiler's `(a || b)`.
pub fn either(a: bool, b: bool) -> bool {
    a || b
}
