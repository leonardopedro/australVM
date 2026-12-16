// The behavioural Bool fixture: a bool parameter selects the branch and the
// return is a Bool. Two Int64 parameters give each branch its own comparison,
// so no value is used twice. The gate's inputs use `true`/`false` tokens.
pub fn pick(flag: bool, x: i64, y: i64) -> bool {
    if flag {
        return x > 0;
    } else {
        return y < 0;
    }
}
