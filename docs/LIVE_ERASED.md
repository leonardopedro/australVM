# The live/erased model (L14.2)

This is the declarative half of L14.2. It states the quantity, capture and
consumption rules the profile needs, in the small core the executable checker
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

`+` binders never trip these: data may be copied as often as a program likes,
which is the permitted-copy half of the card. A recursive name is `+` for the
same reason; its restriction is descent, above, not quantity.

## What the executable checker covers

`scripts/live-erased-check` implements exactly the rules above over a small
core (`U32`, `Bool`, `Nat`, `A → B`, `Pack A`, `Eq`/`Empty`/proof pairs;
application whose callee is a variable; `let`, `pack`/`unpack`, matches, and
`fix` with `nmatch`, and admitted foreign calls). Its built-in suite has
twenty-four cases, accepted and refused on both sides of every boundary it
exercises — branch duplication, packs containing a closure, capture, erased
reuse, a live proof match, structural descent on live self-calls, and foreign
admission — and each refusal is asserted to fail *for the named rule*.

It carries four falsification controls, one per way the model says "no":
re-deciding with `close` made permissive must flip exactly the three
affine-copy refusals and leave `live-escape` refused, re-deciding with
descent made permissive must flip exactly the two descent refusals, counting
a dead use must break the erasure invariant, and a permissive foreign
admission must flip exactly the copy-admission refusal while an unmodelled
call stays refused. Each restores the rule and requires the original
verdicts again. Without them a checker that accepted everything would pass
the accepted cases and could pass the refusals by accident.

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
