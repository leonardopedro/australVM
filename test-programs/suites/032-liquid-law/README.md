# 032 — liquid inductive law (L12.3)

The first source-level inductive proof (`docs/LIQUID_BEND_PLAN.md` §L12.3),
over the family fragment L12.1 declared and the dependent application L12.2
added.

- `Liquid_Law(Index => "<lhs> = <rhs>")` states one law over a declaration's
  index binders. The law is checked **separately in each constructor branch**
  of a `case` on the inducted parameter, with the branch's own fact
  (`n = 0`, `n = 1 + t`) substituted into it.
- The structural self-call is the **induction hypothesis** (`n := t`). A step
  branch with no self-call has no hypothesis, and a step branch that closes
  without using it is refused.
- `Liquid_Rule(Index => "<lhs> = <rhs>")` is an additional rewrite rule,
  schematic over its own variables and oriented left-to-right. It is stated
  before it is used: a rule the definitional conversion already decides, and a
  rule no branch applies, are both refused.
- The derivation — the branch goal, the hypothesis, and each rewrite step with
  its before/after terms — is what `AUSTRAL_LIQUID_FAMILY_EVIDENCE` records,
  and the checker re-applies every step before accepting it.

Fixtures:

- `001-append-law` (compile-only): `app` declares `List[n + m]` (L12.2) and the
  law `n + m = m + n`. `Nil` closes by conversion; `Cons` rewrites with the
  induction hypothesis and the stated `x + (1 + y) = 1 + (x + y)`.
- `002-refuse-mutated-call`: the self-call passes `xs`, the original argument,
  so L11e refuses it as not a structural descent.
- `003-refuse-unused-rule`: a second rule that no branch applies.
- `004-refuse-definitional-law`: `n + 0 = n` is already decided by the
  conversion, so there is nothing to prove by induction.

`test/LiquidLawTest.ml` pins the evidence (both branches, the hypothesis, both
steps, the rule's use count) and every refusal the card names, and checks the
pragmas erase: the same program compiled with and without them emits identical
CPS bytes.
