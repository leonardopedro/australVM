# 033 — liquid tree law (L12.3)

The binary-tree half of the family model (`docs/LIQUID_BEND_PLAN.md` §L12.3).
A step constructor may carry more than one recursive slot, so its index is one
plus the sum of those slots and the step branch states one induction
hypothesis per slot.

- `Liquid_Family(Index => "Int64 Nat")` on `size` ties the tree's index to its
  constructors: `Leaf` is `0`, `Node` is `1 + (size(left) + size(right))`. A
  measure that reads only some of the recursive slots is refused.
- `Liquid_Indexed(Index => "t n")` on `copy` plus the law `n + 1 = 1 + n`
  checks the law separately in each branch. `Leaf` closes by conversion; the
  `Node` branch states `IH:left` and `IH:right`, uses the right slot's
  hypothesis, and applies the cited `x + (1 + y) = 1 + (x + y)`.

Fixtures:

- `001-tree-copy-law` (compile-only): the accepted tree; `copy` recurses on
  both slots and preserves the index, and the `Node` law derivation is
  `IH:right` followed by the cited rule.
- `002-refuse-measure-skips-slot`: `size` returns `1 + size(left)`, ignoring
  `right`, so the index is not tied to the constructors.

`test/LiquidLawTest.ml` pins the tree evidence: the two-slot constructor and
measure lines, both stated hypotheses, the two replayed steps, and the rule's
citation. A by-value recursive union has no C representation, so the accepted
fixture stops at codegen.
