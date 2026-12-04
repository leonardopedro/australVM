# The live/erased model (L14.2, L14.3)

This is the declarative half of L14.2, extended by L14.3's three separately
checked changes. It states the quantity, capture and consumption rules the
profile needs, in the small core the executable checker
`scripts/live-erased-check` reads. It is deliberately smaller than Austral's
`LinearityCheck`: the point is to say what the restricted dependent
representation must enforce, then check the same rules on terms, so the two
can be related rather than assumed equal.

Nothing here is a proof. The checker decides the terms it is given. The
relation to `LinearityCheck`'s exact-consumption permission is stated and
measured below; runtime erasure is stated here as the model's zero-usage
invariant, with the compiler's byte-identity half measured by
`test/LiquidErasureTest.ml`, not here.

## Judgments

- `q ::= 0 | 1 | +` — a binder is erased (`0`), affine/live (`1`) or
  duplicable first-order data (`+`).
- `x :^q A` — a variable with quantity `q` and type `A`.
- `Γ ⊢ e : A ~ u` — `e` checks at `A` using every variable in `u` at most the
  quantity `u(x)`; the declared quantity is the budget, and `u` never exceeds
  it.
- `dead` — a context that may only be used in erased positions; `live` — one
  that may use live resources.
- `Nat ::= zero | succ Nat` — the one recursive datatype in the core, so that
  structural descent has something to descend on.

The quantity of a *type* is fixed: `U32`, `Bool` and `Nat` are `+`; a function
or a pack is `1`; a proof (`Eq`, `Empty`, a proof pair) is `0`. A binder's
quantity is its type's quantity.

## Rules

```text
                 x :^q A ∈ Γ    q ≠ 0
(var-live)      -----------------------   (x counted once)
                     Γ ⊢ x : A ~ {x:1}

                 x :^0 A ∈ Γ
(var-dead)      --------------------      (erased use is free)
                     Γ ⊢ x : A ~ {}

                 Γ, x :^q A ⊢ e : B ~ u    q = qty(A)    u(x) ≤ q
(lam)           -------------------------------------------------
                     Γ ⊢ (λx. e) : A → B ~ u \ {x}
```

A lambda's free variables are its capture set: the usage of the body *is* the
usage of constructing the closure, so a live capture is consumed once when
the closure is built, and a capture used twice in the body is refused there.
The closure itself is `1`: applying it consumes it.

```text
                 Γ ⊢ f : A → B ~ uf    Γ ⊢ a : A ~ ua
(app)           --------------------------------------
                          Γ ⊢ f a : B ~ uf + ua

                 Γ ⊢ e : A ~ u    Γ, x :^q A ⊢ b : B ~ v    q = qty(A)
(let)           ------------------------------------------------------
                          Γ ⊢ let x = e in b : B ~ u + v

                 Γ ⊢ a : A ~ u
(pack)          ---------------------------
                     Γ ⊢ pack a : Pack A ~ u

                 Γ ⊢ p : Pack A ~ up    Γ, x :^q A ⊢ b : B ~ ub
(unpack)        ---------------------------------------------------
                        Γ ⊢ unpack p as x in b : B ~ up + ub
```

Packs are transparent: unpacking yields the field at the field's own
quantity, so a pack holding a closure is still affine in that closure and a
pack holding `U32` still yields duplicable data.

A recursive definition is a function value; its own name is duplicable code
(`+`-like), because a self-call is a jump, not a use of a resource. What
restricts recursion is not usage but descent, and only for calls that are
live:

```text
              Γ, n:^q Nat, f:^+ (Nat → B) ⊢ e : B ~ ue
(fix)         ---------------------------------------------
              Γ ⊢ (fix f (n:Nat). e) : Nat → B ~ ue \ {f}

```

Structural descent rule: inside the body, a live self-call `f a` is allowed
only when `a` is a variable known to be structurally smaller than the
recursive parameter. A match on the parameter (`nmatch`) makes its `succ`
binder smaller, and a nested match on an already smaller value makes its
binder smaller by transitivity. Passing the parameter itself, an unrelated
value, or a literal is refused.

```text
                 Γ ⊢ n : Nat ~ un    Γ ⊢ b_zero : B ~ u0    Γ, k:^+ Nat ⊢ b_succ : B ~ u1
(nmatch)        --------------------------------------------------------------------------
         Γ ⊢ (nmatch n { zero → b_zero; succ k → b_succ }) : B ~ un + (u0 ⊔ u1)

```

`u0 ⊔ u1` is the join of the arms, as in `match-data`: the arms are
alternative paths, not two uses. A `0` binder inside an arm contributes
nothing, because nothing in the dead region is a runtime use.

`Nat` and its match are `+`/`1`-side only: an erased (proof) self-call is
never evaluated, so even a call on the parameter itself is allowed there. The
descent rule is about the calls that can actually run.

```text
                 Γ ⊢ s : D ~ us    (Γ ⊢ b_i : B ~ ui)_i
(match-data)    ----------------------------------------- (u = ⋃ ui)
                     Γ ⊢ match s { b_i } : B ~ us + u

                 Γ ⊢ s : P ~ us    P is a proof    is-proof(B)
(match-proof)   ----------------------------------------------
                 Γ ⊢ match s { b_i } : B ~ us ⊎ dead(b_i)
```

The two match rules are the live/erased boundary:

- **`match-data` joins the arms, it does not add them.** The arms are
  alternative paths, so a closure used once in each arm is one use per path.
  This is what makes branch duplication legal; two uses inside one arm add,
  and a live closure measured twice is refused.
- **`match-proof` is a dead region.** A proof may only be eliminated when the
  result is itself a proof, the scrutinee is used dead, and every arm is
  checked dead. So live code cannot inspect a proof and cannot turn one into
  a live result.

## Foreign and legacy models

A foreign or legacy function has no terms this model can inspect, so it is
admitted through a declaration, not assumed. `Ξ` is the separately admitted
table: `Ξ(f) = (q, A, B)` says `f` takes an `A` at declared quantity `q` and
returns a `B`.

```text
       Ξ(f) = (q, A, B)    Γ ⊢ a : A ~ ua    q is admissible for a's binder
(fapp) --------------------------------------------------------------------
                              Γ ⊢ f a : B ~ ua
```

Admissibility is what stops an opaque model from laundering a resource:

- a `1` argument may enter only a `1` parameter (it is consumed once);
- a `+` argument may enter `+` or `1` (data can be moved into a consumed
  position);
- a `1` argument may **not** enter a `+` parameter — the declaration would
  let the foreign function copy an affine value, which is
  `foreign-copy-admission`;
- a `0` argument enters only a `0` parameter, and there it is a dead use, so
  it costs nothing.

A call with no declaration is `foreign-unmodelled`; there is no default
signature for a legacy binding. Nothing about a foreign result is inferred
from the argument: its declared type fixes its quantity like any other.

## L14.3: three features, each behind a declared scope

L14.3 adds features the ordinary profile does not have, so each one is asked
for by the program and checked as a separate change. A case carries
`scope: "impredicative"` to form a type-level `∀`, `type_in_type: true` for
the universe rule, and `datatypes: {R: ...}` to admit the negative family.
Without the declaration the ordinary profile applies unchanged, which is
what keeps the v1 kernel out of this section.

**Impredicative dependent functions and self-instantiation.** Inside the
declared scope, `forall a: Type 0. B` lives where `B` lives (`type_level`),
so the quantified type is itself an inhabitant of `Type 0` and can be passed
as the quantifier's own instantiation:

```text
     Γ, a:Type 0 ⊢ e : B ~ u        (Type 0 is erased)
(tlam) -----------------------------------------
         Γ ⊢ (Λa. e) : ∀a:Type 0. B ~ u

     Γ ⊢ f : ∀a:A. B ~ uf    type-level(T) ≤ A    B[T/a] = C ~ u
(tapp) -----------------------------------------------------------------
                        Γ ⊢ (f T) : C ~ uf
```

The suite's positive case instantiates the polymorphic identity at its own
quantified type (`ID = ∀a:Type 0. a → a`), and the refused case applies that
identity twice: impredicativity makes self-instantiation well-typed, it does
not make a `1` closure duplicable. Forming a `∀` outside a declared scope is
`impredicative-outside-scope`; a quantified type whose body climbs above the
quantified universe is `impredicative-level`.

**`Type : Type` for that scope, with a conversion budget.** The universe rule
is declared separately (`type_in_type`): with it `Type 0` inhabits itself,
without it the same term is `universe-stratification`. Conversion through an
erased index is a deterministic step count: `conv n t` normalises to `t` in
`n` erased rewrite steps, the budget is spent across the whole comparison, and
a type that needs more is `conversion-budget-exhausted`. The suite accepts a
2-step index against a 4-step budget and refuses a 9-step one; a control
removes the budget and requires both to convert, then restores it.

**Negative recursive datatypes.** A declared family `R` has the field type
`R → Empty`, and elimination is the only way to reach the field:

```text
     Γ ⊢ s : R ~ us    Γ, f:^1 (R → Empty) ⊢ b : B ~ ub    ub(f) ≤ 1
(rmatch) -----------------------------------------------------------------
                  Γ ⊢ (rmatch s as f in b) : B ~ us + ub
```

The field closure is affine, so a valid one-use consumer is accepted
(`negative-r-consumer`, field applied once), a consumer that applies it twice
is `closure-copied`, and eliminating it at a live result — the live witness of
`Empty` — is `live-match-on-erased` (`absurd` rule). A `data` type no
`datatypes` declaration admits is `negative-unadmitted`, which is how the
ordinary profile stays closed.

Together these are also the exit's refusals: repeated closure use
(`impredicative-id-copied`, `negative-r-copied`), a live `Empty` witness
(`empty-live-witness`), an unsupported opaque model (`foreign-unmodelled`),
and a conversion that runs out of budget (`conversion-budget-exhausted`).

## Errors the checker distinguishes

| rule | refused when |
| --- | --- |
| `live-use-of-erased` | a `0` binder is used where a live value is needed. In the typed core a proof position is always dead, so this is a defence on ill-typed trees; the reachable proof eliminations are the `match-proof` rule below |
| `live-match-on-erased` | a proof scrutinee is matched at a live result type |
| `closure-copied` | an affine closure is used twice on one path |
| `quantity-exceeded` | any other binder exceeds its declared quantity |
| `pack-escapes` | a pack is unpacked for a field whose quantity the context cannot pay |
| `live-call-without-descent` | a live self-call passes an argument that is not known to be structurally smaller than the recursive parameter |
| `foreign-unmodelled` | a foreign or legacy function is called without a separately admitted declaration |
| `foreign-copy-admission` | an affine value is passed to a parameter the foreign model declares duplicable |
| `branch-inconsistent` | exact-consumption mode only: the arms of a match leave a live binder in different states |
| `unconsumed-live` | exact-consumption mode only: a live binder is not consumed on the path |
| `impredicative-outside-scope` | a type-level `∀` is formed without a declared impredicative scope |
| `impredicative-level` / `impredicative-domain` | a `∀`'s body climbs above its quantified universe, or its domain is not a universe |
| `universe-stratification` | a universe is used at itself without the scope's declared `Type : Type` rule |
| `conversion-budget-exhausted` | comparing dependent types needs more erased rewrite steps than the declared budget |
| `negative-unadmitted` | a recursive family is used without an admitted declaration |

`+` binders never trip these: data may be copied as often as a program likes,
which is the permitted-copy half of the card. A recursive name is `+` for the
same reason; its restriction is descent, above, not quantity.

## What the executable checker covers

`scripts/live-erased-check` implements exactly the rules above over a small
core (`U32`, `Bool`, `Nat`, `A → B`, `Pack A`, `Eq`/`Empty`/proof pairs;
application whose callee is a variable; `let`, `pack`/`unpack`, matches, and
`fix` with `nmatch`, admitted foreign calls, and L14.3's `∀`/`tapp`, `ty`,
`rmatch`/`mkneg`/`absurd`). Its built-in suite has thirty-six cases,
accepted and refused on both sides of every boundary it exercises — branch
duplication, packs containing a closure, capture, erased reuse, a live proof
match, structural descent on live self-calls, foreign admission, and L14.3's
three features — and each refusal is asserted to fail *for the named rule*.

It carries eight falsification controls, one per way the model says "no":
re-deciding with `close` made permissive must flip exactly the five
affine-copy refusals and leave `live-escape` refused, with descent made
permissive exactly the two descent refusals, with the impredicative scope
granted exactly the outside-scope refusal (and not the universe rule), with
`Type : Type` granted exactly the stratification refusal, with the conversion
budget removed both conversions, with a dead use counted the erasure
invariant, and with foreign admission permissive exactly the copy-admission
refusal while an unmodelled call stays refused. The eighth is the lowering:
`erase_with` must remove every dead binder and every dead argument, and
keeping a dead argument's binding or its value must each be refuted — by the
runtime binder count and by a leaked `tyarg`, respectively — on
`erased-argument-applied`, while a term with no dead binder must be lowered
the same either way. Each control restores the rule and requires the original
verdicts again. Without them a checker that accepted everything would pass the
accepted cases and could pass the refusals by accident.

## Relation to `LinearityCheck`'s exact-consumption permission

The model is a measured weakening, not an assertion of agreement. Deciding
the same cases with `exact=True` gives `LinearityCheck`'s permission: every
`1` binder is consumed exactly once on the path, and the arms of a match
must leave a live binder in the same state. The model says only at most
once, and joins the arms rather than comparing them.

So the model accepts **every** case exact consumption accepts, and accepts
more in exactly two shapes:

- `branch-one-sided-use` — a live closure used on one match path and not
the other. The model's join measures one use; exact consumption refuses,
because `LinearityCheck` requires the arms' states to agree.
- `live-drop` — a live binder never used. The model's `1` is at most once;
exact consumption refuses at the scope's end.

`scripts/live-erased-check` prints that as a verdict table in `RELATION`,
re-decides every case under both modes, and fails when the divergent set is
not exactly those two names, when a row is missing for a case, or when the
model refuses something exact accepts — the direction the claim does not
make.

## Runtime erasure

A `0` binder contributes exactly **zero** usage: `check` records no use for
it, so closing it never sees a positive count, and a lowering that drops it
is the identity on the live program. That is all "runtime erasure" can mean
inside this model — the model says the erased position is free, not that the
compiler is correct.

The compiler side is measured separately: `test/LiquidErasureTest.ml` compiles
the same module with and without its dependent and index annotations and
requires byte-identical CPS, which is the only way to test that those
positions do not reach codegen. The two checks are independent and neither
implies the other: the model says a dead position has no *usage*, the byte
comparison says the *emitted code* does not contain it.

`scripts/live-erased-check` carries this as a third control: it captures
the body's usage map in every case and fails if a `0` binder has a
non-zero count, then makes a dead use count as one and requires that check
to fail — otherwise "dropping erased binders is safe" would be an
unchecked assumption. A counted dead use can surface either as a leaked
count or as a refusal, and the control accepts both as the same finding.

Out of scope here, and tracked in the card rather than claimed: proving the
model itself (the rules are decided, not derived), and mechanizing the
correspondence to `LinearityCheck` beyond the verdict table above.

## The mechanized usage core (L14.4 step 1)

The rules above are executable, not derived. L14.4 starts by mechanizing the
half of the model that the refusals actually rest on — the **usage** rule —
in `mm0/live_erased/Boundary.lean`, checked by `scripts/check-live-erased-lean`
(Lean 4.30, no Mathlib). Each claim in this document now has an evidence label:

- **mechanized** — the usage core: `uses` (live occurrences, with a `tapp`
  argument counted as the dead position it is), `accepts` (the quantity rule:
  `dead` binds zero live uses, `live` at most one, `many` unbound; `rmatch`
  binds the negative family's field as `live`), `erase` (drop dead arguments),
  and the two named refusals:
  - `curry_refused` — `match r { Fold f => f(Fold f) }` is refused, and
    `curry_copies_the_field` says the refusal is the two occurrences of `f`;
  - `capture_refused` — the same count through an inner binder;
  - `id_at_own_type_accepted` — L14.3's self-instantiated identity is accepted;
  - `erase_preserves_live_uses` and `erase_preserves_acceptance` — the erasure
    step is the correspondence it owes the usage core;
  - `many_binder_may_copy` and `erased_binder_may_not_be_used_live` — the two
    sides of the quantity rule the model splits on.

  Eleven theorems, all pinned by name.
- **mechanized** — the typed core's operational half (L14.4 step 2): a
  first-order type language (`data`, `fn q A B`, `proof`), De Bruijn terms, the
  judgment `Has`, values, call-by-value `Step`, and the substitution machinery
  the theorems need — `get_append_left`/`get_append_right`, `ren`/`lift`,
  `has_append_shift`, `substAt` and `subst_has`, then `value_of_fn_type`,
  `progress` and `preservation`, with the identity's instances (`id_has`,
  `id_applied_has`, `id_progress`, `id_preservation`). Terms are De Bruijn
  indexed so capture cannot happen by construction, which is why `subst_has`
  needs no freshness side condition.
- **executable, not derived** — the thirty-six cases and eight controls of
  `scripts/live-erased-check`. They decide the *whole* model (descent, packs,
  foreign calls, impredicative scope, `Type : Type`, conversion budget), which
  the Lean file does not cover, and the wrong-erasure control measures the
  lowering the erasure rule owes: `erase_with` must drop every dead binder and
  every dead argument. A lowering that keeps only a dead argument's *binding*
  leaves one runtime binder too many; one that keeps only its *value* hands
  live code a `tyarg`. The two wrong lowerings are refuted by different
  measures on `erased-argument-applied` (one dead binder, one live one), and
  agree with the correct lowering on a term with no dead binder, so the
  difference is the dead argument and not lowering in general.
- **trusted imports, stated and not claimed** — composing the two cores (a
  judgment carrying both `Has` and `accepts`), termination of live
  definitions, the consistency statement that rules out a live `Empty`
  inhabitant beyond the Curry refusal, the parser, the foreign `Ξ(f)` models,
  and the CPS/Cranelift lowering. The Lean file's header names them; nothing
  in this document upgrades them.

Twenty-three theorems are pinned in total; `#print axioms` holds each to Lean's
standard axioms (`propext` appears only through induction, `Quot.sound` through
`Option` equality) and the gate's `--selftest` requires a dropped audit line and
an injected `sorry` to be refused, so the pin cannot pass by not reading the
file.

This is where the card's exit stands: the usage core, the operational half and
the lowering's negative cases are measured, and the corpus carries all three
shapes the exit names — the paradox (`negative-r-copied`, and
`negative-r-paradox` in the BendTT corpus), the capture error (`capture-twice`)
and the wrong erased layout (`erased-argument-applied` plus the wrong-erasure
control). What remains is composing typing with usage, live termination, the
consistency statement, and recording the three BendTT rows on a runner with the
pinned kernel.
