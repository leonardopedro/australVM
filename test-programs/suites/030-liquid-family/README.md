# 030 — liquid indexed family (L12.1)

The opt-in fragment from `docs/LIQUID_BEND_PLAN.md` §L12.1: one immutable
positive union whose index is declared explicitly, with the type-level length
tied to its constructors and to its call sites.

`pragma Liquid_Family(Index => "Int64 Nat")` on the measure declares that the
measure's parameter is a union indexed by `Nat` whose one element slot is
`Int64`. `pragma Liquid_Indexed(Index => "xs n")` on a function declares that
its result carries parameter `xs`'s index, and that `n` names that index in the
declaration's contracts. The check reads the typed tree, so the `case`
temporaries typing introduces, the resolved binder of each constructor slot,
and the elaborated index terms are the same ones the rest of the liquid layer
sees.

- `001-length-map` is the positive case at `--target-type=tc`: `length`'s two
  arms tie the index to the constructors (`0` and `1 + length(tail)`), `map`
  checks its `Cons` arm against the branch-local successor index and reads its
  self-call as the induction hypothesis, and `copy` preserves the parameter's
  index through a call to `id`. A by-value recursive union has no C
  representation, so the fixture is `compile-only`.
- `002-refuse-width` declares the family's element slot as `Int32` while the
  `Cons` constructor's `head` is `Int64`.
- `003-refuse-branch-index` writes `result : List[tail]` at declaration level,
  where `tail` is only in scope inside the `Cons` branch.
- `004-refuse-branch-equality` needs the `Nil` branch's index equality
  (`n = 0`) for a return *after* the `case`, where the branch fact no longer
  holds.

`AUSTRAL_LIQUID_FAMILY_EVIDENCE=<path>` makes the compiler write a
line-oriented evidence record: the declared family, its two constructors with
their indices, the two measure arms, and one line per `Liquid_Indexed`
declaration with the number of checked returns, self-calls and indexed calls.
Those numbers are measurements of the checker, not a proof. The shared
`LiquidIndex.convert` decides each obligation; `test/LiquidFamilyTest.ml` pins
the evidence and the diagnostics, including that the pragmas erase: the same
program compiled with and without them emits identical CPS bytes.

Shadowing a family binder is refused by the front end's own scope rule
(`push_var: var with the name <n> already exists`), and that diagnostic is
preserved; the family checker additionally resolves every binder to its id, so
a tree that rebound one is reported as a different binder rather than silently
reused.
