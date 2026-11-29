# 029 — package totality

`--pkg-totality` is the pass a package module is compiled under so that a
derivation cannot diverge inside the hermetic runner. Its rule 2 admits a
direct self-call only when it is *structurally descending*: for every
parameter position the argument is that parameter or a `case`-bound field
whose type is the parameter's type, and at least one position is a strict
subterm. These fixtures hold the compiler to that rule from the outside, so
the unit decisions in `test/TotalityTest.ml` cannot drift away from what the
real typed AST produces.

- `001-recursive-fold` — `total` consumes `tail`, so the module is accepted
  and C is written. It is a **compile-only** fixture: a by-value recursive
  union has no C representation (gcc rejects the emitted `typedef`, the same
  limit suite 027 records), so gcc would fail for a reason that says nothing
  about totality. `compile-only.txt` makes the runner check the compiler's
  exit status and that the output is non-empty, and it refuses to combine
  with an expected stdout/stderr, so the fixture cannot pretend the program
  ran.
- `002-refuse-same-parameter` — the same fold recursing on `xs`; refused
  before codegen, with the argument position named.
- `003-refuse-mutual` — `ping`/`pong`; mutual recursion is still refused, and
  the message names the cycle.

The rule is checked over the typed tree, so these fixtures also cover what
the unit tests construct by hand: the parser's `let _t = xs; case _t of`
spill, and the branch joins that drop a descent fact when a temporary is
reassigned.
