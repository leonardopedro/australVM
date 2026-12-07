A span index on the CPS path.

`sp[i]` used to lower to `__span_index`, a symbol no backend defines, so a
module that indexed a span could not be JIT-compiled at all. The lowering now
emits the address arithmetic (`s.data + k * sizeof(T)`) instead: the parameter
index in `at` multiplies, the literal index in `readThrough` folds to a byte
offset, and the write in `put` stores through the same computed address.

The program is compiled with `--use-cps-jit`, so the suite fails if the
lowering regresses to an unresolvable name (the JIT compile is a hard error, not
an advisory). The *run* is the C backend's: constructing a span goes through
`au_make_span`, which the bridge does not lower yet, so a span value cannot be
built inside JIT-compiled code. That gap is about span construction, not
indexing, and it is what keeps this suite's runtime half on the C path.
