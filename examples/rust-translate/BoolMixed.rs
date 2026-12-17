// The Bool-operator fixture: precedence and nesting (`!` tighter than `||` and
// `&&`), with parentheses written explicitly in the Austral reference.
pub fn mixed(a: bool, b: bool, c: bool) -> bool {
    (!a || b) && !c
}
