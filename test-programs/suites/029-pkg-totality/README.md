# 029 — package totality

`--pkg-totality` is the pass a package module is compiled under so that a
derivation cannot diverge inside the hermetic runner. Iteration is
**fold-based only** (owner decision 2026-12-06):

- **rule 1**, no `while`: every `while` loop is refused, because its
  termination rests on a mutable variant (a counter) rather than a measure on
  the data — that is a runtime fuel budget, not a totality proof. Iteration
  must be a fold: either rule 2's structural descent (the `Liquid_Fold`
  extension the refinement-level fragment also enforces) or a `for` loop,
  whose bounds are a finite range;
- **rule 2**, structural descent: a direct self-call is admitted when, for
  every parameter position, the argument is that parameter or a `case`-bound
  field whose type is the parameter's type, and at least one position is a
  strict subterm. A two-argument worker can also tail-call on a strict
  first subterm while updating its Int64 accumulator with builtin modular
  addition or subtraction. The first parameter measures every recursive call.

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
- `004-bounded-loop` — the admitted iteration that the runner can also
  execute: a `for` over the finite range `0..9`, and `main` fails unless the
  loop ran ten times, so the fixture measures the emitted loop, not just the
  decision.
- `005-refuse-variable-bound` — a variable-bound counting loop with a step of
  two. It was the step-of-two refusal under the old counting-loop rule; since
  2026-12-06 it is refused like every `while`, with the withdrawal's message.
- `006-variable-bound-loop` — the variable-bound counting loop that used to be
  admitted (step 1, strict guard), now refused; this is the fixture that pins
  the withdrawal on the parser's spilled-guard shape.

The rule is checked over the typed tree, so these fixtures also cover what
the unit tests construct by hand: the parser's `let _t = xs; case _t of`
spill, and the branch joins that drop a descent fact when a temporary is
reassigned.
