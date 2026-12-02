# 029 — package totality

`--pkg-totality` is the pass a package module is compiled under so that a
derivation cannot diverge inside the hermetic runner. Two rules have an
admitted shape:

- **rule 2**, structural descent: a direct self-call is admitted when, for
  every parameter position, the argument is that parameter or a `case`-bound
  field whose type is the parameter's type, and at least one position is a
  strict subterm. A two-argument worker can also tail-call on a strict
  first subterm while updating its Int64 accumulator with builtin modular
  addition or subtraction. The first parameter measures every recursive call;
- **rule 1**, a counting loop: `while v < N` (or `v <= N`) whose body
  increments `v` by a positive literal without a branch, stores nothing, and
  ends by recomputing the guard. A literal `N` admits any positive step within
  the type's range; a variable `N` is admitted only with a strict `<` and a
  step of exactly 1, where `v < N` at the last iteration makes `v + 1`
  unwrappable whatever `N` is.

These fixtures hold the compiler to both from the outside, so the unit
decisions in `test/TotalityTest.ml` cannot drift away from what the real typed
AST produces (the parser spills a `case` scrutinee and a loop guard into
temporaries, which is exactly the shape the pass has to recognise).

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
- `004-bounded-loop` — the admitted counting loop, and unlike the recursive
  union this one is *compiled and run*: `main` fails unless the fold of 0..9 is
  45, so the fixture measures the emitted loop, not just the decision.
- `005-refuse-variable-bound` — the variable-bound loop with a step of two;
  the wrap argument needs a step of exactly one, so it is refused.
- `006-variable-bound-loop` — the admitted variable-bound loop, compiled and
  *run*: `main` fails unless `sumTo(10)` folds 0..9 to 45, so the emitted loop
  is measured, not only the decision.

The rule is checked over the typed tree, so these fixtures also cover what
the unit tests construct by hand: the parser's `let _t = xs; case _t of`
spill, and the branch joins that drop a descent fact when a temporary is
reassigned.
