# 031 — liquid dependent application and equalities (L12.2)

The second half of the dependent profile (`docs/LIQUID_BEND_PLAN.md` §L12.2),
over the family fragment L12.1 landed.

- `Liquid_Indexed(Index => "xs n, ys m")` binds one index per family
  parameter. The declaration's `Ensures "result : List[<term>]"` is the
  dependent result index, and a call site substitutes each actual's index for
  the binder at that parameter's position. The substitution is over resolved
  binder ids allocated once per module, so a caller-side local with the same
  name cannot be captured.
- `Liquid_Eq(Index => "<lhs> = <rhs>")` is an explicit equality the shared
  `LiquidIndex.convert` decides. A pair that needs symbolic arithmetic
  (`n + 1 = 1 + n`) is refused: that is a proof rule or a lemma, not a
  definitional equality.
- `Liquid_Assume(Index => "<name> = <term>")` is a non-definitional equality
  written as a **labelled abbreviation**: the name is replaced by the term in
  the declaration's result index, and only in that direction. The evidence
  records it as `assume: <fn> <name> = <term> [trusted: unfolds in the result
  index]`. An abbreviation the result index does not mention is refused, so a
  stated equality always changes something.

Fixtures:

- `001-dependent-call` (compile-only): `prepend` declares `List[1 + n]` and
  `cons_zero` gets that index from the call; `second`/`pick` carry two
  binders; `widen` transports `List[n + 0]` to `List[n]` and states the
  equality it used; `pad` uses the labelled abbreviation.
- `002-refuse-eq-commute`: `Liquid_Eq` on a pair the conversion cannot relate.
- `003-refuse-orientation`: `Liquid_Assume` written with the term on the left
  — an equality in that direction has no orientation this checker reads.
- `004-refuse-no-motive`: an equality on a declaration with no
  `Liquid_Indexed` binder, so it has no index to transport.

`test/LiquidDependentTest.ml` pins the same acceptances and every refusal the
card names (including the capture of a value binder and evidence from a closed
branch), and checks the pragmas erase: the program compiled with and without
them emits identical CPS bytes.
