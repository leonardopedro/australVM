// The behavioural Bool fixture: a bool parameter selects the branch and the
// return is a Bool. The gate's inputs use `true`/`false` tokens for it.
pub fn pick(flag: bool, x: i64) -> bool {
    if flag {
        return x > 0;
    } else {
        return x < 0;
    }
}
