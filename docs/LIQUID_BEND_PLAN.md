# Extending AustralVM toward Bend capabilities

**Proposed, 2026-11-19.** Start at L11d.1 below. This plan continues
[Liquid Austral §10](../PLAN_liquid_types.md#10-bend-2-and-the-next-liquid-index-layer)
from the checked split pilot. It develops a practical dependent programming
profile first, then a separately checked profile for the three BendTT type
features. The CPU and accelerator work continues through the existing runtime
and GPU plans.

## 1. Outcomes and baseline

The target is one Austral application that can state and prove a pure
algorithm's laws, run admitted computation on CPU or GPU, and hold explicit
resource and completion tokens at its native boundaries. Richer source types,
backend execution and service progress have separate acceptance milestones.

| Existing work | Reuse it for | Boundary at the start of this plan |
|---|---|---|
| `LiquidCheck`, `LiquidIndexClosure`, `LiquidIndex`, `LiquidSplitPilot` | Typed admission, scoped finite conversion, branch-local facts and erasure | L11a–L11c work for a bounded index language and one audited span split. L11d's held-out proof and L11e's direct structural descent are open. |
| Why3 and `LiquidSubset`/`LiquidMeasure` | Existing VC and measure extraction integration | Why3 results identify the obligation and trust assumptions of that route. MM0 replay needs its own derivation. |
| unfer Logos, `deltanet_unf`, `netcert`, `au2mm0` | Graph normalization, explicit witnesses, proof-producing arithmetic and independent controls | The compiler's DeltaNet check is opt-in, with legacy fallback. The reducer's numeric input rejected the recorded Lean dependent substitution obligations. The checked MM0 arithmetic theories have specific domains. |
| `docs/cic_typing.mm0`, `lean-typing-proof`, the MM0 proof chain | Named typing/conversion premises and proof composition | Typing experiments still carry assumptions. The executable WGSL path and the reflected clamp bound exist. PC05's complete scalar WGSL edge and PC07's bundle composition remain open. |
| CPS/JIT, Rust adapters, `Jobs`, WGSL/wgpu | Existing CPU execution, foreign calls, explicit heap ownership and device completion | The GPU tests record physical execution and a local job lifecycle. G15a hardening, one-process two-adapter placement, and optional MLIR are future tasks. |

[Liquid implementation record](../PLAN_liquid_types.md#10-bend-2-and-the-next-liquid-index-layer),
[conversion probe](lean4mm0.md#138-the-toolchains-build-again-the-certificate-path-stops-at-the-front-end),
[GPU execution record](gpu/EXECUTION.md), [proof-chain tracker](lean4mm0.md#15-compositional-proof-producing-compilation-in-mm0-pc00pc15).

Use BendTT's explicit equality, expected-type-driven matches, affine closure
discipline and structural descent as design references. Its result about the
executable `Book.check` concerns the accepted BendTT book. A new Austral
elaborator, live resource interface and compiler each need a correspondence
argument. Use the published checker as an optional comparison oracle. The
reviewed Bend revision `9c586f094f4fc88bef440dc8b4d77a2f92c257cc` is Apache-2.0.
Create original Austral fixtures. Record the source and license of any later
reuse, including any integration of a separately licensed component.
[BendTT, §§2–8](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/paper/BendTT.pdf),
[executable checker and proofs](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/bend2/bendtt.lean),
[pinned license](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/LICENSE).

### Long-term mathematical target

The long-term target is to cover as much mathematics as practical, especially
engineering problems, through the effective Solovay–Kopperman–Mehler
fragment described in `timepiece/Book`. MM0 is the final verifier. AustralVM
is one authoring and execution interface. An Austral contract, a Logos
controlled sentence, a numerical problem description, a Bend law or a Lean
formalization can supply the same mathematical claim. Develop richer Austral
types where the engineering proofs need them. Native support for the BendTT
trio is independent of entry into the common MM0 proof path.

The Book distinguishes the completed Hilbert/measure model from the effective
language that can ask questions about it. Solovay, Arthan and Harrison provide
decidability for specified pure two-sorted real inner-product/Hilbert-space
languages by reduction to scalar algebra. The Book also establishes
finite-head integral reductions and Gaussian finite-marginal uniqueness in
the analytic model. An effective engineering profile still needs finite
syntax, effective coefficients and a verified decision or certificate
procedure for its actual signature. Even `tensor_language_decidable` in the
Book is an integral identity. Arbitrary head laws and operators retain their
own computability and approximation obligations.
[Decidability and tensor models](../../timepiece/Book/SolovayTensor.lean),
[completion and effective presentation](../../timepiece/Book/PaFreeHilbert.lean),
[Book proof plans](../../timepiece/Book/ProofPlans.lean),
[Solovay–Arthan–Harrison, §6](https://arxiv.org/pdf/0904.3482).

| Boundary | How to use it |
|---|---|
| **Authoring interfaces** | Let each frontend elaborate to an exact, typed claim with named hypotheses and a theory/profile identity. Start from the existing Logos claim language for its admitted equations and the proof-chain subject format for executable artifacts. Add a shared representation only where an additional frontend needs it. |
| **Effective solving** | Start with finite supported algebraic data and selected pure inner-product claims. Use exact Gram constraints, real-algebraic reasoning where needed, and separately specified Gaussian/Hermite moment queries. A solver can supply a proof, a certified refutation or a visible refusal. A bounded search failure leaves the claim open. |
| **Relation to the full theory** | For each shared signature, define the interpretation into the broader analytic or logical theory. Prove the translation of statements and the required satisfaction or proof-transfer direction. A conservativity claim needs the appropriate reverse direction as well. Route goals outside the effective fragment to submitted proof terms or checked imports in a named theory. This route still works when validity in the full language is undecidable. Keep original assumptions visible when changing theories. |
| **Common MM0 replay** | Reuse `mm0-rs`, `mm0-c` and the held-out comparator for exact statements and dependencies. Check the translation to the theorem the user asked for as well as the derivation. Record any trusted import. Keep model truth, a solver verdict, a statement export, and a replayed proof at their actual evidence levels. |

There is a running starting point in unfer. `logos mm0 claims` already produces
and replays arithmetic and selected Hilbert-space equation certificates.
The Kopperman overlay models finite heads. The optional Mehler overlay adds
coordinate and tail-determination laws to bounded proof search. It can close
some coordinate goals that the base overlay leaves open. General vector
equality and the Book's full quantified Gram-matrix route are further tasks.
Keep the overlay corpus as a regression gate when adding an exact solver or
another interface. [Logos MM0 and its overlays](../../unfer/docs/LOGOS_MM0.md),
[existing cross-repository MM0 gate](../scripts/logos2mm0),
[artifact proof contract](PROOF_CHAIN.md).

The first mathematical integration test should state the same overlap query
through a Logos sentence and a typed engineering input. Can two unit vectors
in the reviewed infinite-dimensional real Hilbert model have inner product
`r`? For `r = 3/5`, an
orthonormal pair gives an exact witness with coefficients `3/5` and `4/5`.
For `r = 6/5`, the required Gram matrix has determinant `-11/25`, so the
model refutes the claim. Require each interface to expose its exact statement,
dimension hypotheses, and coefficient domain. Replay the proof or refutation
in MM0, then prove the corresponding result in the Book model through the
shared interpretation. Extend next to one exact finite moment query and one
finite engineering approximation with a certified error bound. Track how
many problems in a representative engineering corpus the effective route
discharges, and what evidence is needed for the remaining claims.

## 2. Execution order

| Milestone | Cards | Deliverable |
|---|---|---|
| Checked split law | L11d.1 → L11d.2 | One reflected source split and an independently replayed conditional MM0 proof |
| Useful dependent programming | L11e → L12.1 → L12.2 → L12.3 | Indexed arguments and results, branch refinement, explicit equality transport and one proof by induction |
| Certificate-producing conversion | L13.1 → L13.2 | One DeltaNet-assisted index equality and one checked scoped substitution |
| BendTT-style expressiveness | L14.1 → L14.2 → L14.3 → L14.4 | An opt-in dependent profile with all three features and a checked live-soundness and erasure boundary |
| Runtime ergonomics | R1 → R2, R3 independently | Explicit shared immutable values, optional automatic release, and checked structured parallel operations |
| Bend interoperability | B1 and B2 independently → B3 | One Bend law checked in MM0 and one Bend component called through the existing host adapter |

L11d.1 is the first patch. The Rust shared-value pilot R1 and the existing
GPU/MLIR work can progress independently. L14.1's external checker probe can
also run while the practical profile is being built. L14.2 starts from the
small elaboration and binder representation delivered by L12. R3 can use the
current split pilot and a scalar kernel. Bend interoperability can start from
the existing Lean translator and host adapter as soon as those toolchains are
available. Later cards reuse earlier proof artifacts after their actual
compiler subjects have been checked.

The L12 profile preserves the bounded first-order TRL as the ordinary path.
New dependent syntax enters behind a profile with its own grammar, bounds,
and diagnostics. Rich terms are elaborated to an explicit checked
representation. Proof values and ghost measurements can erase after checking.
Live ownership stays with Austral's resource checker. Callable proof-only
definitions get their own audit of admissible operations and termination.
An optional tool may supply candidates for expensive conversion or proving.
Qualification for strict deployment comes from checked evidence tied to the
exact implementation and assumptions.

## 3. Finish the existing proof and add the useful dependent features

### L11d.1 — Reflect the actual split and hold out one theorem

**Files.** `lib/liquid/LiquidSplitPilot.ml`, its focused tests and one existing
`024-liquid-split` fixture. Extend the current checker to return structured
evidence for the recognized implementation, including resolved function and
field IDs, scoped binders, measured operands, numeric interpretation and the
span pair it actually constructs. Reuse the existing `LiquidCheck` entry
point. Retain source locations for diagnostics and use canonical binder
identities for proof subjects.

State a reviewed theorem independently of generated output. For one base
allocation and natural element units `off`, `n`, `k`, assume `k ≤ n` and
that the original half-open extent `[off, off+n)` fits the validated domain.
Relate element ranges to byte addresses with checked multiplication by element
width. Successful construction returns `[off, off+k)` and `[off+k, off+n)`.
Their lengths add
to `n`, and no valid element belongs to both. Preserve the relation between
unbounded index arithmetic and checked machine offsets. Separate the layout
and allocation premises supplied by the host.

**Exit.** One admitted source module produces the structured obligations.
`off=10`, `n=8`, `k=3` gives the expected ranges. Endpoint splits `k=0` and
`k=n` produce the appropriate empty half. Reversing a field, using another
base, or retaining a branch fact after its scope ends refuses the same
held-out theorem. The existing CPS erasure fixture still passes.

### L11d.2 — Discharge the split law in the supported proof lanes

**Depends on L11d.1.** Reuse `LiquidConstraints`/`LiquidWhy3` for the scoped
split VCs. For MM0, start with the exact signed/unbounded arithmetic
projection already covered by `scripts/au2mm0` and `scripts/mm0_ring.py`. For
example, under `k ≤ n`, relate natural subtraction to integer `n-k`, then use
the ring proof for `k + (n-k) = n`. Derive the guarded natural and order facts
from a reviewed theory with direct proofs or an explicitly declared residual.
The ring normalizer handles polynomial equality. Replay the conditional
source theorem with its declared premises. A strict deployment profile must
separately discharge each premise required for its actual layout and bindings.

Use the existing proof-chain obligation interface and statement comparator.
Stage new statements through the owner workflow in a scratch directory.
Record whether each claim is Why3-valid, replayed in MM0, externally trusted
or still open. The same source theorem must be usable by two launch plans
without regenerating its proof when only a lower-level binding changes.

**Exit.** `mm0-rs` and `mm0-c` replay the exact held-out derivation with its
assumptions visible. A wrong offset, missing guard, stale subject digest and
extra assumption each fail an appropriate check. A missing prover is visible
in the requested evidence lane. A Why3 verdict carries no MM0 discharge by
itself.

**Landed (L11d.2, 2026-11-20).** The split law is emitted from
`examples/verified-kernel/liquid-split/split.obligations.json`, whose variables
are the law's own (`off`, `n`, `k`, `width`): a launch plan binds them; the
artifact never names a module. `scripts/liquid-split-mm0 emit` writes
`mm0/liquid_split.{mm0,mm1}` (file sha256 `d0d91b2e…` / `4286b6a0…`), reusing
`scripts/au2mm0`'s reflection/decision and `scripts/mm0_ring.py`'s proof chains,
and records `12` certificates, `14` structural steps, `2` grounded coefficient
facts, `3` premises (guard, domain, layout) and `1` residual (half-open-range
disjointness). `check` re-emits byte-identically, replays with `mm0-rs 0.1.0`
and `mm0-c` (both exit 0), and exercises nine drift controls (plus the
artifact's own re-emit/replay): wrong offset, missing guard, extra premise, a
subject digest that moves with the law but not with a binding, two different
launch plans conforming to the one artifact, one plan with a one-element-late
right half refused, and a stale recorded subject digest refused. `check --evidence <dump>`
compares a compiler-produced evidence dump against the artifact's canonical
variables.

Evidence levels, kept separate by design: the `12` ring identities are
**MM0-replayed** (`-- trust-split: structural=14 grounded=2 certificates=12`);
the guard `k ≤ n` and the domain/layout premises are **declared and checked for
presence**, not re-derived inside the ring theory; the order fact that touching
half-open element ranges are disjoint is an **explicit residual**; the
connection from an Austral module's spans to the law is **compiler evidence**,
checked by `check --evidence` rather than folded into the artifact. The Why3
lane emits scoped VCs from `LiquidConstraints` through the opt-in
`AUSTRAL_LIQUID_SPLIT_VERIFY` / `AUSTRAL_LIQUID_SPLIT_DUMP` knobs and records
`lane: why3 …` in the evidence. With why3 1.8.2 and alt-ergo 2.6.3 installed
from this flake (`nix profile install "git+file://$PWD#why3"` and `#alt-ergo`,
then `why3 config detect`), all `8` VCs are **Why3-valid** for the fixture;
the `001-accept-split` evidence says `lane: why3 valid (8 goal(s))`. A missing
engine is still a structured `[gap]` (the suite asserts it with a fake
`WHY3_CLI`), and a Why3 `Proved` line never upgrades the MM0 artifact. Two
latent bugs surfaced once the engine was real and are fixed in `LiquidWhy3`:
`Util.run_command` gives the child only `PATH`, so why3 could not find
`~/.why3.conf` and a prover-lookup failure read as a refusal; and `goals_in`
looked for `"  goal"` after trimming, so a fully proved file reported
`Proved 0`.

The staged statements (`91`, sha256 `65214b34…`) are registered in §W3 as
`[gap]`, awaiting an owner commit under `mm0/approved/`; nothing here approves
them.

Commands: `nix profile install "git+file://$PWD#why3"` / `#alt-ergo` / `#z3`
(the last added as a flake package so the z3-backed golden check is
installable without the devShell), then `why3 config detect`;
`python3 scripts/liquid-split-mm0 selftest` (exit 0),
`python3 scripts/liquid-split-mm0 check --evidence <dump>` (exit 0),
`nix develop "git+file://$PWD#ocaml" -c dune runtest` (18 cases in
`LiquidSplitPilot`, all passing; with why3 configured, the positive lane test
asserts `lane: why3 valid (8 goal(s))` and the fake-`WHY3_CLI` test asserts the
gap).

### L11e — Check direct structural descent against the existing fold

**Depends on the scoped L11d interface.** Follow the existing L11e card.
Use `LiquidIndexClosure` and the typed call graph to recognize direct recursion
on one proper constructor subterm. Compare one list length or tree measure
with the existing structural `fold`. Reuse the measure and closure checker
before broadening it. Check the erased result against the existing CPU path.

**Exit.** The proper-subterm definition and fold agree on representative
inputs, with a stated structural correspondence. Self-calls on the same value,
on a rebuilt value without a decrease proof, and mutual or effectful recursion
refuse. Record the evaluator's fuel and worst observed cost separately from
the proof of termination. Lexicographic descent can follow after this rule is
measured and proved for its stated fragment.

**Landed (L11e, 2026-11-20).** The fragment is opt-in: `pragma Liquid_Descent`
on a function promises one immutable inductive argument consumed as a proper
constructor subterm in every self-call. `lib/liquid/LiquidDescent.ml` reads the
typed tree (following the temporaries typing creates for a `case` scrutinee),
resolves the recursive binder, and refuses a self-call on the original value,
on a rebuilt value, outside such a case, or in a body with an effect
(assignment, loop, mutable borrow). Mutual recursion remains L3's T1: the
carve-out removes only the marked function's *self* edge from a body-local copy
of the call graph. Fixing this exposed a latent bug in `LiquidCheck.totality`,
which returned after the first contracted function and never checked the rest.

`AUSTRAL_LIQUID_DESCENT_EVIDENCE=<path>` records the extracted rank sanity
(`fuel([])=0`, `fuel([1;2;3])=3`, `weight([2;3])=5`), the index evaluator's
`256`-step budget, the module's marked fold, and per-function self-call count
and deepest case nesting. Those are **measurements**; the decreasingness proof
stays in `lib/liquid/subset/liquid_measure.mlw` (`fuel_decreases_on_tail`), and
the checker does not claim termination from syntax alone.

Measured: `test/LiquidDescentTest.ml` (6 cases, all passing) admits the proper
descent with evidence `descent: length arg=tail self-calls=1 case-depth=1
verdict=held`, refuses original/rebuilt/effectful/mutual variants, and checks
that the marker erases to identical CPS bytes. `test-programs/suites/027-liquid-descent`
adds the CPU-path case (`001-agrees-with-fold`, fold and descent print the same
measure) and two refusal fixtures. The recursive-union checker fixture cannot
be emitted as C (its by-value tail is an incomplete C type), so its
proper-subterm cases are checked at `--target-type=tc` and the executable
correspondence uses the Int64 measure the fold combinator already uses.
Lexicographic descent and a range-tree measure are **not** admitted yet.
Rebuilding the compiler for this card moved the W5 code fingerprint in
`mm0/flux1d_certificate.mm0`; re-emitting it required re-pinning the flux cite
in `mm0/isa.mm0`/`mm0/clif.mm0` and, in turn, the isa/clif/store_projection
cite digests. Those are generated header updates, not approvals.

### L12.1 — Generalize the split to explicit indexed families

**Depends on L11d.1.** Improve `LiquidTypes`, `LiquidParse`, `LiquidIndex`
and the existing branch checker. Declare the index sorts of one indexed
family explicitly. Use the same measures and representation relation as the
split pilot to bind its indices to actual typed fields. Avoid a second
normalizer or an additional syntax path for the same first-order index terms.
Use checking against the expected family/constructor type and synthesis for
variables, annotations and calls. A successful constructor match refines the
expected result with branch-specific binders. Scope the initial extension to
one immutable positive family such as a length-indexed list. Keep the split
fixture as the resource-bearing example.

**Exit.** A checked length-preserving map has one type-level length tied to
its constructors and call sites. Refuse wrong element widths, wrong index
arity, using a branch equality outside its scope and shadowing that changes
the resolved binder. Preserve existing source diagnostics and byte erasure
when evidence annotations are added. Where indices affect runtime layout,
check the representation bridge separately.

**Landed (L12.1, 2026-12-02).** One immutable positive family is declared and
checked end to end. Two pragmas carry the declaration, both read from the
typed tree: `pragma Liquid_Family(Index => "<element> <index>")` on the
measure (`Int64 Nat` here — `Nat` is the only index sort this fragment reads),
and `pragma Liquid_Indexed(Index => "<parameter> <index-name>")` on a function
whose result keeps that parameter's index. `lib/liquid/LiquidFamily.ml`
recognises the family from the constructors, reads the measure, and checks
every marked function; `LiquidCheck.check` runs it after L11e and before the
contract and totality passes, and `check_decl` validates each pragma's
argument by span. WF1's per-declaration scope gains the declared index name,
so `Requires "xs : List[n]"` is not "not a parameter".

The declarations the checker accepts are structural: exactly one constructor
with no recursive field and one with one element slot of the declared
primitive width plus one or more slots of the family's own type; the measure
must be a `case` on its parameter returning `0` on the base arm and
`1 + <sum of measure(slot) over every recursive slot>` on the step arm, in
either association (`let one: Int64 := 1;` on the arm's spine is read as the
literal). A one-slot family keeps the original `1 + measure(tail)` shape; a
two-slot family writes `1 + (measure(left) + measure(right))`, and a measure
that reads only some of the slots is refused. That is what ties the
type-level length to the constructors rather than to a naming convention. Nothing here is a second reducer: annotations are
parsed by `LiquidParse` and elaborated by `LiquidIndex.contract_term`, and
every obligation is decided by the existing `LiquidIndex.convert`. The family
table is the closed builtin list with this module's declared family added
(`family_of_ty ?families`), so an undeclared family name is still an error.

The walk follows the tree typing builds: the `case` scrutinee is resolved
through the `TLetTmp` aliases, the step arm binds every recursive binder to
its own fresh index, a self-call must pass one of those binders (a rebound or
rebuilt argument is refused), and each `return` is compared with the declared
index. Branch facts (`n = 0` in the base arm, `n = 1 + (m1 + …)` in the step
arm) live only inside the arm; a later check that would need one is refused as
outside its scope, naming the branch.

Evidence is written when `AUSTRAL_LIQUID_FAMILY_EVIDENCE=<path>` is set: the
family, its two constructors with their indices, both measured arms, and one
line per indexed declaration with the numbers of checked returns, self-calls
and indexed calls. Those are measurements of the checker, not a proof.

Measured: `test/LiquidFamilyTest.ml` (9 cases) admits the length-preserving
`map` and the call-site `copy` through a non-recursive `id`, writes the
evidence above, refuses a wrong element width (`Int32` family, `Int64` slot),
a wrong index arity (`List[n, n]`), a branch binder at declaration level
(`result : List[tail]`), a branch equality used after its `case` (the `Nil`
fact on a trailing return), a non-preserving return (`tail => xs`) and a
measure that does not read the constructors, and pins the preserved
`push_var: var with the name xs already exists` diagnostic for a source-level
shadowing attempt. `test-programs/suites/030-liquid-family` carries the four
fixtures (one accepted compile-only case plus the three refusals).

Erasure: the accepted module compiled with and without every pragma emits
identical CPS bytes (asserted, and the capture must be non-empty). Both runs
stop at the same C limit — a by-value recursive union has no C representation
— which is why the fixture is `--target-type=c --no-entrypoint` and
compile-only, and why the card's "where indices affect runtime layout" half
stays with the representation bridge instead of this check.

Commands: `nix develop "git+file://$PWD#ocaml" -c dune build lib/ bin/ test/`,
`LD_LIBRARY_PATH=$PWD ./_build/default/test/LiquidFamilyTest.exe`,
`python3 test-programs/runner.py 030-liquid-family`, and a forced
`dune runtest --force` (measured 2026-12-02: `365 tests` across `35 suites`, all
`OK` — the previous record of 356/34 predates this suite).

Trust boundary: the family's shape, the measure's two arms and each
function's preservation are read syntactically; there is no prover, and an
unknown index is a refusal rather than an acceptance. Termination is L11e's,
not this card's. Two limitations are measured rather than papered over: a
contracted function that calls a *recursive* marked function is still rejected
by L3's T1 (the carve-out removes only the marked function's own self edge),
so the external call site is exercised through the non-recursive `id`; and
shadowing a family binder is refused by the front end's scope rule before this
check sees a tree, so the checker's binder-id resolution is a defence on a
tree source cannot currently produce. Dependent application, explicit
equality and transport are L12.2.

### L12.2 — Add explicit equality and dependent application

**Depends on L12.1.** Start with a small explicit core over inherited sorted
terms. A dependent function's result type may mention the argument. A
dependent pair's second component may mention the first. Start with closed
definitions and explicit binder annotations, then check one form of each
against its expected type. Use resolved binders and capture-avoiding
substitution. Add `Eq A x y`, reflexivity after successful conversion, and
transport along a checked equality with an explicit motive. Reuse the
`LiquidIndex` comparison for first-order indices. Let unsupported, distinct
normal forms and exhausted conversion carry their existing well-defined
outcomes. A fix for symbolic arithmetic belongs in a proof rule or lemma.

**Exit.** A typed client transports a span or list from `n + 0` to `n` and
uses an independently checked equality for a non-definitional case. Refuse
the wrong equality orientation or motive, capture under a binder, evidence
from a closed branch, and use of a ghost measurement to read a moved buffer.
No proof-only argument changes the runtime calling convention.

**Landed (L12.2, 2026-12-02).** The dependent core sits on L12.1's family
fragment and reuses its terms: no binder, lambda or second normalizer was
added, and the contract surface is still Austral's pragma seam.

Three pieces:

- `Liquid_Indexed` now takes one pair per family parameter
  (`"xs n, ys m"`). The declaration's `Ensures "result : <family>[<term>]"`
  is its result index, which may mention any of those binders; that is the
  dependent result. A single-binder declaration still defaults to its own
  index, and a several-binder declaration must write the index down.
- A call site substitutes each actual's index for the callee's binder at that
  parameter's position. Binder ids are allocated once for the whole module, so
  the substitution is capture-free by construction: a caller local with the
  same name is a different id, and a branch binder allocated through the
  declaration's env cannot collide with a declared one.
- `Liquid_Eq(Index => "<lhs> = <rhs>")` is the explicit equality the shared
  `LiquidIndex.convert` decides — reflexivity after successful conversion.
  A pair that is not definitional (`n + 1 = 1 + n`) is refused with the
  direction a fix belongs in: a proof rule or a lemma, not a definitional
  equality.
- `Liquid_Assume(Index => "<name> = <term>")` is the non-definitional case:
  an abbreviation, oriented name-to-term, unfolded only in the declaration's
  result index. The evidence records it as trusted
  (`assume: pad m = (+ 1 v7) [trusted: unfolds in the result index]`), and an
  abbreviation the result index does not mention is refused so a stated
  equality cannot be decorative.

Measured: `test/LiquidDependentTest.ml` (9 cases) accepts `prepend`
(`List[1 + n]`), `cons_zero` (the call site substitutes `n`), `second`/`pick`
(two binders), `widen` (declared `List[n + 0]`, returns `xs`, with
`Liquid_Eq "n + 0 = n"`), and `pad` (the labelled abbreviation), and pins the
refusals the card names: a non-definitional `Eq`, an assumption written with
the term on the left (orientation), an equality with no motive, a term naming
a value parameter (capture — the ghost read of a value that may have moved), an
assumption nothing uses, and an index naming a constructor binder (branch
evidence outside its case). `test-programs/suites/031-liquid-dependent`
carries the accepted compile-only fixture and three of those refusals, and
`030-liquid-family`'s branch-equality fixture was re-recorded because the
diagnostic's binder id moved (ids are module-wide now: that message reads
`v1 = 0` where it read `v0 = 0`).

Erasure: the accepted program compiled with and without every pragma emits
identical CPS bytes (asserted, capture non-empty); both runs reach the same C
limit, since a by-value recursive union has no C representation.

Commands: `nix develop "git+file://$PWD#ocaml" -c dune build lib/ bin/ test/`,
`LD_LIBRARY_PATH=$PWD ./_build/default/test/LiquidDependentTest.exe`, and
`python3 test-programs/runner.py 031-liquid-dependent`. Measured
2026-12-02: a forced `dune runtest --force` passes `374 tests` across
`36 suites` (the L12.1 block's 365/35 predates this suite), and
`scripts/verify-invariants` stays green.

Trust boundary: `Liquid_Eq` is checked only by definitional conversion, so an
equality outside that fragment is a refusal rather than a proof; a
`Liquid_Assume` is an unproved, explicitly labelled abbreviation, and only its
*uses* are checked. There is no lambda, Π, Σ or proof term yet — a dependent
pair's second component mentioning the first, and a real equality proof, are
L12.3/L13.2. No pragma is an argument, so the calling convention is unchanged.
Two measured limits: L11e refused a two-argument self-call at the time of
this block, so a recursive dependent `append` (`List[n + m]`) could not carry
its marker and the dependent fixtures were non-recursive — L12.3 extends the
descent reader to the inducted parameter's position, which is what makes
today's `app` legal; and capture is refused in its only reachable form (a
value parameter in a term), the representation making the abstract capture
case impossible.

### L12.3 — Prove one inductive law at source level

**Depends on L11e and L12.2.** Pick list append length or a pure tree map law.
Check the expected type separately in each constructor branch. Use the
structural self-call as an induction hypothesis and an explicit equality
rewrite like BendTT's addition example. Reuse the MM0 relation and induction
rules of an audited theory where applicable. State additional rules before
using them. Keep qualifier inference separate from checking an explicit proof.

**Exit.** A stated symbolic law has a replayable derivation and the linear and
erasure regressions stay green. A mutated recursive call or modified
implementation must break its held-out proof. Time the old fold path and the
new source proof path on the same members of the corpus.

**Landed (L12.3, 2026-12-02).** The first source-level induction: list
append's index law, proved over the fragment L12.1 and L12.2 built, with the
structural self-call as the hypothesis.

Two pragmas carry it, both on a `Liquid_Indexed` declaration:

- `Liquid_Law(Index => "<lhs> = <rhs>")` states one law over the
declaration's index binders. It must mention the binder the declaration's
`case` inducts on, and must **not** be a definitional equality (that is
L12.2's `Liquid_Eq` and needs no induction). The law is checked *separately in
each constructor branch*: the branch's fact (`n = 0` / `n = 1 + t`)
instantiates it, so each arm carries its own goal.
- `Liquid_Rule(Index => "<lhs> = <rhs>")` is an additional rewrite rule,
schematic over its own variables and oriented left-to-right (the search may
use it backwards if no forward step closes, and the step records which
direction). A rule the definitional conversion already decides, and a rule no
branch applies, are refused: a rule is stated *before* its use.

The step branch's structural self-call states the induction hypothesis
(`n := t`; a constructor with several recursive slots states one hypothesis
per slot, labelled `IH` for a single slot and `IH:<slot>` otherwise). A step
branch with no self-call is refused, as is one that closes without using any
of the stated hypotheses, so the induction is load-bearing. The check is
per branch, not per slot: a tree derivation may need only one subtree's
hypothesis, and the evidence still records every hypothesis the branch
states. The search is
deterministic: hypothesis and stated rules, forward on both sides before
backward, never revisiting a goal, stopping when `LiquidIndex.convert` says
the sides agree. The derivation (goal, hypothesis, each step's before/after)
is re-applied by `replay_branch` before the branch is accepted, so the record
the evidence prints is a proof rather than a transcript, and it is what a
refusal quotes when a step does not apply.

L12.2's two measured limits are now one: L11e's reader fixed the recursive
argument's position at the first `case` on a parameter, so a two-argument
dependent definition recurses on the inducted parameter (`app(tail, ys)`) and
carries the rest through. That extension is what lets `append`/`List[n + m]`
carry the marker at all; a *second* decreasing argument is still not admitted.
Fixing it exposed a latent L12.2 bug: the call-site substitution folded
`subst_var` per binder, so substituting `m := n` and then `n := t` rewrote the
replacement too. It is now one simultaneous pass (`subst_all`), which is what
the two-binder cases always meant.

Measured: `test/LiquidLawTest.ml` (11 cases) accepts `app` — and, below, the
binary tree — and pins its evidence — `law: app (+ v0 v1) = (+ v1 v0) [induction on n over xs]`, the
`Nil` branch closing by conversion (`v1 = v1`), and the `Cons` branch
`(+ 1 (+ v4 v1)) = (+ v1 (+ 1 v4))` with hypothesis `(+ v4 v1) = (+ v1 v4)`
and two steps (`IH`, then the stated rule). It refuses a mutated recursive
call (`app(xs, ys)`, L11e's original-argument finding), a modified
implementation (`return ys`, the L12.2 result index), a law the step case
cannot close, a step case with no stated rule, a definitional law, a law about
an index the induction does not move, a stated rule no branch uses, and a
rule stated with no law for it to take part in.
`test-programs/suites/032-liquid-law` carries the accepted compile-only
fixture and three of the refusals.

**Tree extension (2026-12-02).** The family model is not limited to one
recursive slot: a step constructor may carry several, its index is one plus
the sum of their indices, and each slot contributes a branch fact and an
induction hypothesis. `test/LiquidLawTest.ml` adds a binary
`Tree` — `Leaf` and `Node(value, left, right)` measuring
`1 + (size(left) + size(right))` — whose `copy` recurses on both slots and
whose law `n + 1 = 1 + n` is checked in both branches. The `Leaf` branch
closes by conversion; the `Node` branch states `IH:left` and `IH:right`, uses
the right slot's hypothesis (the two-slot goal is `(+ 1 (+ v3 (+ v4 1))) =
(+ 2 (+ v3 v4))`), and applies the cited
`mm0/pairing/full2.mm0#logos_index_shift` rule. The evidence records the
two-slot constructor and measure
(`constructor: Node index=1+(left+right) … recursive=left,right`,
`measure: size Node => 1+(size(left) + size(right))`).
`test-programs/suites/033-liquid-tree-law` carries the accepted compile-only
fixture and a refusal whose measure reads only the left slot
(`size` returns `1 + size(left)`), so the multi-slot coverage is measured
rather than assumed. `scripts/tree-law-drift-control` is that gate's negative
control: the accepted fixture must print both hypotheses and the cited rule,
and two scratch drifts — a measure that skips `right`, and a law false at
`Leaf` — must each be refused by name.

Both hypotheses are stated and pinned, while this law's derivation uses
`IH:right` only. That is the shape of the conversion, not a missing check: the
step fact is right-nested (`n = 1 + (l + r)`), so a hypothesis can match as a
subterm only where its slot index heads a suffix of that sum — `r + 1 = 1 + r`
does, and `l + 1 = 1 + l` would need the siblings reassociated, which
`LiquidIndex.normalize` right-associates again after every rewrite. The
checker therefore requires a branch to use *at least one* stated hypothesis;
requiring both would refuse a valid tree proof. The one-slot `app` fixture and
its evidence are unchanged.

Erasure: the accepted program compiled with and without every pragma emits
identical CPS bytes (asserted, capture non-empty); both runs stop at the same
C limit (a by-value recursive union has no C representation).

Commands: `nix develop "git+file://$PWD#ocaml" -c dune build lib/ bin/ test/`,
`LD_LIBRARY_PATH=$PWD ./_build/default/test/LiquidLawTest.exe` (through the
shell, since the erasure half needs the shell's `cc`), and
`python3 test-programs/runner.py 032-liquid-law`. Every other liquid suite and
suite 031 stayed green.

Timing (the card's last sentence), 5 runs each of
`./austral compile <src> --target-type=c --no-entrypoint`, median wall clock:
the old fold path (`test-programs/suites/029-pkg-totality/001-recursive-fold`)
**93.1 ms**, the new source proof path
(`test-programs/suites/032-liquid-law/001-append-law`) **96.9 ms**, and the
same law fixture with only `Liquid_Law`/`Liquid_Rule` removed **96.4 ms**. The
proof path costs about **0.5 ms (0.5 %)** over the same module without it; the
remaining 3.3 ms against the fold fixture is a different module, not the
proof. These are compile-time measurements on this host, not a proof of a
runtime property.

Trust boundary, and its MM0 connection. A `Liquid_Rule` is **stated, not
proved by this card** — the derivation is relative to the rules the declaration
lists, exactly as `Liquid_Assume` is relative to its abbreviation — and the law
itself is checked only by the shared conversion after those rewrites, so an
obligation outside that fragment is a refusal.

The stated rules are connected to an audited theory rather than left as prose:
`mm0/pairing/full2.mm0` is the Peano pairing artifact whose proof file `mm0-c`
re-checks, and a rule that is an instance of one of its theorems is labelled
`cited` in the evidence — `law-rule: app (+ v2 (+ 1 v3)) = (+ 1 (+ v2 v3))
[cited mm0/pairing/full2.mm0#logos_index_shift, 1 use]` — while a rule that
matches none stays `[stated]`. `logos_index_shift`
(`teq (tadd (ts tz) (tadd v_a v_b)) (tadd v_a (tadd (ts tz) v_b))`) is the one
theorem this card added to that artifact, and it is a composition of the
theory's own `addS1`/`add11`/`addS` lemmas rather than a new induction; both
sides are `suc (a + b)`. The match is the same schematic matcher the derivation
uses, over either orientation, so the citation is an instance check and not a
second normalizer. `scripts/check-index-law-citations` binds the table in
`LiquidFamily` to the artifact (the theorem exists, is `pub`, and carries the
exact statement the table writes) and re-runs the proof pair with
`mm0-rs`/`mm0-c`; `verify-invariants` runs it, reporting absent tooling as a
gap. The table carries three theorems — `logos_index_shift`, `logos_cnl_addcom`
and `logos_cnl_addS1` — and `scripts/index-law-citation-drift-control` perturbs
one statement in a scratch copy of the table (read through
`AUSTRALVM_FAMILY`): the drifted citation must be refused by name while the
other two stay `[ok]`, so a gate that broke wholesale cannot pass as a control.

What is still *not* claimed: `mm0/isa.mm0`'s ring laws are about the JIT's
machine arithmetic, a different object from a source-level `Nat` index, and
this card does not cite them; the pairing theory's own premises (`peano5`
induction, `ax_*`, `add0`/`addS`) remain that theory's axioms; and a rule that
is not an instance of a cited theorem is labelled `stated` rather than refused,
because a declaration may legitimately need arithmetic the artifact does not
carry. The linear and erasure regressions are the checks this card does make.

## 4. Reuse DeltaNet conversion without widening trust

### Review of the total Austral → DeltaNet → Austral path (2026-12-01)

The most urgent defect is a false witness. With the pre-change Logos CLI,
`logos iso 'f(x)' 'g(x)'` reports equality. The symbolic readbacks still show
the different callees. The canonical walk visits the application's auxiliary
ports, but the callee is wired to port zero. A second example uses two
declarations with bodies `return (x - y);`. Give the first parameters
`(x: Int64, y: Int64)` and the second `(y: Int64, x: Int64)`. On inputs
`(5,2)` they return 3 and −3. The declaration path strips both binders,
and the CLI certifies the identical strings left behind. A third reproducer
is `logos iso '(3 <= 3)' false`. These defects precede proof search.
[Translation](../../unfer/logos/src/translate.rs),
[net encoding](../../unfer/logos/src/deltanet/unf.rs),
[subset parser](../../unfer/logos/src/austral_codegen/parser.rs).

Before the repair, the emitter printed `fold(step, seed, list)` and the
subset parser built three applications of a free variable. With `Tag100()`
(Nil), seed 3 and an unknown step, `logos iso` printed `(((fold step) 3) Tag100)` and found no witness for 3.
The generic CoreIR lowering puts the list on auxiliary port 3, while the
reducer's Nil/Cons clauses expect a principal interaction. On the Austral
side, package totality already admits a structurally decreasing list sum.
Its recursive union fixture is compile-only. The C renderer knows
`CReturnTail`, but the tail-analysis integration hook returns its input
declarations and no producer of that return node appeared in the compiler
search. Backend tail-call elimination needs a generated-code or stack-use
test. Termination requires a decreasing measure, and accumulator
conversion requires a value-preservation argument for the chosen fold order.
[Fold lowering](../../unfer/logos/src/deltanet/compiler.rs),
[reduction rules](../../unfer/logos/src/deltanet/reducer.rs),
[Austral fixture](../test-programs/suites/029-pkg-totality/001-recursive-fold/Test.aum),
[tail-call analysis hook](../lib/TailCallAnalysis.ml).

Define the intended theorem as equality of observable results for every
input in a named typed domain. For a total value-returning profile, admit a
trapping operation only after discharging its range or safety obligation.
Logos word polynomials use arithmetic modulo 2⁶⁴. Austral trapping addition
and U-SMK checked addition each need their own embedding. A net witness can
explain a conversion. A different normal form leaves extensional equality
open. Bounded exhaustive evaluation can decide a genuinely finite instance
when the domain coverage and every evaluation can be replayed. A larger
search or proof that runs out of budget returns unknown. There is a reason
to put the bound in the theorem. If an unbounded list fold can simulate
one machine step per element, the total Boolean function “halted within
this list's length” equals constant false on every list exactly when the
machine never halts. A complete equality decision procedure for that
fragment would decide nonhalting.

The existing MM0 developments offer different premises. Logos's Kopperman
and Mehler overlays give coordinate laws. Timepiece's tensor conversion
explicitly imports analytic facts as axioms. Its finite Mehler feasibility
chapter gives exact in-range arithmetic and bounds on approximate chains.
The U-SMK work in the unfer checkout supplies bounded carriers and enclosures.
Choose and pin the permitted axioms and their interpretation for each
theorem. An enclosure or a nonzero error bound can certify an approximate
claim. Exact equality needs an exact conclusion under the requested profile.
[Logos overlay](../../unfer/logos/mm0/mehler.mm0),
[timepiece MM0](../../timepiece/converted/mm0/kopperman_mehler.mm0),
[finite feasibility](../../timepiece/BookProof/Ultrafinitism/ChapterMehlerFeasibility.lean).

For the Why3-style interface, keep an executable definition beside its
verification conditions. This lets a caller supply an algorithm, search
for proofs using several backends, and extract Austral from the same
definition. A proof of an existence claim in an approximate theory supplies
executable code only when it also gives a realizable witness and a checked
translation for the requested arithmetic profile.

### Implementation sequence and acceptance criteria

1. Repair the conversion boundary. Preserve the positional context of a
   declaration, distinguish callee and destination ports in the witness, and
   preserve non-strict comparison semantics. Exercise both orientations,
   equality at a boundary, alpha-renaming, swapped arguments, and an existing
   open arithmetic conversion through the public comparison path.
2. Connect one bounded list fold. Specify `foldr(step, z, Cons(h,t)) =
   step(h, foldr(step,z,t))`. Test Nil, a noncommutative step on two cells,
   an open seed, and a changed element. Keep parser support, net evaluation,
   source typechecking and replay separately observable. Lift this fragment
   from the compiler's resolved typed tree with constructor identities and
   a size bound. Admit an accumulator loop only with the corresponding
   invariant. Start with `go(acc, Nil) = acc` and
   `go(acc, Cons(h,t)) = go(step(acc,h), t)`. Use simultaneous parameter
   updates at the loop back-edge. Check the accumulator and remaining suffix
   at every step on a bounded list, inspect the generated back-edge, and
   execute a long input with a fixed stack budget. A right-fold conversion
   also needs a reversed traversal or a proved algebraic law. Subtraction
   is a negative control for accidental reassociation.
3. Replay one bounded source equality in MM0. Bind the source pair, ordered
   typed inputs, bound, arithmetic profile, and result to the statement.
   Prove the source-to-core interpretation and the two reduction paths, or
   list each outstanding premise explicitly. Compile the proof with
   `mm0-rs`, check it with `mm0-c` against the independently held statement,
   and require a changed operand, bound or axiom profile to fail. Reuse
   L13.1 for open scalar arithmetic and share the finite theory with unfer.
4. Export one verified definition as a compilable `.aui`/`.aum` pair.
   Use one typed definition for VC generation and extraction. Keep Why3,
   Lean and approximate methods available for finding proofs and bounds.
   Compile with the real Austral frontend, run the result against the finite
   reference semantics, then replay an MM0 theorem about that particular
   output. The pre-existing Logos round trip extracts the text of one
   function body from its own emitter. Compiling a whole exported module adds a
   separate acceptance test. [Existing round trip](../../unfer/logos/src/translate.rs).

### Review and plan for typed reflection

The initial singleton replay recognizes the printer's exact parameter names
and call spelling. This couples a mathematical claim to formatting and omits
the compiler's resolution of the primitive. The checked frontend already
exposes the typed module used by the backends. Reuse that boundary before
extending the proof to more operations or recursive programs.

1. Typecheck the exported interface and body together. Reflect a public
   function returning one resolved Int64 modular addition of its two
   positional parameters. Require the exact signature and body shape.
2. Derive the MM1 operands from this reflection and keep the external MM0
   statement fixed. Compare the direct swapped Austral source with its export.
3. Exercise parameter renaming, operation substitution, and an operand
   mutation in real Austral. Replay the range and equality theorems and run
   the executable fold smoke check.
4. For this same two-operand fragment, expose the typed lowering as an input
   to Logos. Emit a canonical positional declaration, run it through word
   extraction, and compare the rechecked Austral export to the original typed
   function. Austral infix addition dispatches to trapping arithmetic. The
   Logos word dialect admits modular primitives, so resolving the source
   operation before translation matters at the overflow boundary.

### Review and plan for a recursive Austral source

The hand-written Logos fold bypasses the compiler's case analysis. A real
two-parameter Austral fold also exposes a gap in package totality. The typed
self-call on the tail carries an identity Int64 cast around the unchanged
seed. Rule 2 loses its provenance through that cast. Preserve the existing
per-position descent rule and recognize same-type integer casts.

1. Exercise an unchanged seed and a changed seed through the package frontend.
2. Lower a private structural right fold called by a public Int64
   function on a finite constructor spine. Check the scrutinee, cases, field
   bindings, recursive declaration identity, primitive and seed in the typed
   module. Derive the bound from the actual constructor expression.
3. Use this lowered input in the singleton MM0 replay. Exercise the empty
   spine, two-cell subtraction, renamed fields and rejected changes to the
   recursion. Report the scope of source correspondence and stack evidence.

### Review and plan for a tail-recursive accumulator

The C tail-analysis hook is inert, but the CPS JIT already evaluates the
arguments of a direct self-tail call, updates the parameters and jumps to a
restart block. Its countdown test starts at hand-built CPS. Compiling a real
accumulator worker exposed two earlier gaps. Package totality rejects the
changed seed, and the standalone CPS artifact calls an unresolved
`Austral.Pervasive::modularSubtract`. Reuse the JIT back-edge and compare
the dynamic worker with the statically specialized net on the same inputs.

1. Admit a direct tail call on a proven strict subterm of argument zero
   with an Int64 arithmetic method update in argument one. Check every
   argument expression and every other self-call by the existing rules.
2. Recognize accumulator-first and element-first modular steps in the typed
   translator. Encode left folds as right folds over the reversed finite
   spine, preserving the operand order of the step. Subtraction makes both
   mistakes observable.
3. Lower the two resolved Int64 word operations through CPS with wrapping
   semantics. Compile and execute the source worker with a long runtime list
   and a fixed stack limit. Check empty, two-cell, wraparound and invalid
   descent cases, and replay the singleton addition statement with MM0.

The singleton equality cannot detect a reversed traversal. For a second
certificate, fix two symbolic cells and the update `acc := head + acc`.
Define the expected result in MM0 by two applications of that update. Read
the nested additions and binder positions from the recompiled export, replay
their equality by definitional unfolding, and reverse the source cells as a
negative control. The U-SMK bounded-integer axioms give reflexivity and
commutativity. This case needs neither associativity nor an extra axiom.

### Measured implementation (2026-12-02)

| Boundary | Evidence and scope |
| --- | --- |
| Source comparison | `logos iso` and `uk_austral_defeq` use the same source comparison. Alpha-renamed subtraction agrees, swapped parameters and different callees lose their witnesses, and incompatible declaration signatures return a context error. A successful witness is checked against the root and every mapped port endpoint. Recompute old identities for graphs containing affected wiring before reusing them. |
| Right fold | In the Logos source dialect, `fold(step, s, Tag101(10, Tag101(4, Tag100)))` with `step(h,a) = h-a` agrees with `10-(4-s)`. Changing the element, list order or association breaks the witness. The finite constructor spine sets the bound. Current specialization accepts a closed binary primitive on the two step parameters, in either operand order. Open spines can remain symbolic. A recursive reference through a fold step is rejected. |
| Executable output | `logos extract-word` emits the body of `Extracted.evaluate`. With `--interface` it emits the matching interface. Its input is a reduced Int64 word function. Addition, subtraction and multiplication use explicit Austral modular primitives. The smoke check reimports the complete generated body into Logos, checks its witness against the fold, typechecks the package with Austral, and executes the C target on seeds 3, −10 and Int64.max. The expected outputs are 9, −4 and −9223372036854775803. [Executable check](../scripts/check-deltanet-word-export) |
| Checked Austral input | The reflector compiles an interface and body with `Compiler.prepare_module` and package totality. For a module containing one public two-Int64 function, it recognizes a single return of the builtin `ModularArithmetic(Int64).modularAdd` by its resolved instance method ID. It maps parameter references to declaration positions. In `logos` mode it emits a declaration that `logos extract-word` accepts. The direct swapped function and its recompiled export agree on both positions. [Typed reflector](../bin/deltanet_reflect_add.ml) |
| Recursive Austral input | In `fold` mode the entry calls a private worker on a finite constructor spine and a scalar seed. The worker matches its list, returns the seed for the empty case, and applies builtin modular addition or subtraction to the head and the result of recurring on the tail. Either operand order is supported. Each entry parameter supplies exactly one element or the seed, satisfying the Logos input validator. Package totality accepts the compiler's identity cast on the seed and rejects recursion on the original list or a computed seed. Empty, singleton and two-cell instances pass. On three independent inputs the two-cell subtraction graph agrees with `x - (y - z)`; comparing it with `(x - y) - z` yields no witness. The executable smoke now starts from that recursive definition and runs its extracted straight-line body. [Source fixture](../examples/deltanet/FoldSource.aum), [fold translation](../bin/deltanet_fold.ml) |
| Tail-recursive Austral input | The worker can recur on the case-bound tail with a modular Int64 accumulator update. For a finite constructor spine the translator reverses the cells before emitting the Logos right fold. For the source update `seed := head - seed`, the exported result on `[x,y]` is `y - (x - seed)`. Reversing the traversal loses the graph witness. [Source fixture](../examples/deltanet/Accumulator.aum), [translator](../bin/deltanet_fold.ml) |
| CPS JIT execution | The compiled subtraction worker contains an `isub` and jumps, with no CLIF call instruction. Its runtime-list traversal agrees with an independent word calculation for lengths 0 through 32 and 100,000, in a child with a 256 KiB stack limit. Source and extracted Austral agree on five two-cell input vectors including overflow. The bridge's existing direct self-tail back-edge handles this worker. [Runtime and CLIF check](../scripts/check-deltanet-tail-fold) |
| MM0 replay | On one cell, the right fold and accumulator use opposite addition operand orders. The U-SMK proof checks commutativity and derives each result's range from its checked-sum premise. On two cells, `acc_two_export` checks the recompiled export against two successive source updates by unfolding definitions and using `beq_refl`. It adds no axiom. Compiling a proof for reversed traversal, then checking it against the original statement, fails. Changing a singleton operand or removing a range premise also fails. [Replay and artifact generator](../scripts/check-deltanet-fold-mm0) |

To reproduce from the australVM checkout with a sibling unfer checkout,
build the debug Logos CLI, the reflector and the Austral compiler. The export smoke uses the
built Austral compiler and the devshell C compiler. The MM0 check requires
`mm0-rs` and `mm0-c`. Its optional `--out NEW_DIRECTORY` retains the Austral
sources and exports, lowered Logos inputs and both sets of MM0 artifacts
(`singleton` and `two_cells`).

```sh
nix develop "git+file://$PWD#ocaml" -c bash -c 'cd ../unfer && cargo build --locked -p logos --bin logos'
nix develop "git+file://$PWD#ocaml" -c make bridge
nix develop "git+file://$PWD#ocaml" -c make all
nix develop "git+file://$PWD#ocaml" -c dune build bin/deltanet_reflect_add.exe
nix develop "git+file://$PWD#ocaml" -c scripts/check-deltanet-word-export
scripts/check-deltanet-fold-mm0
scripts/check-deltanet-tail-fold
```

To lower another function in this fragment, run
`LD_LIBRARY_PATH="$PWD" _build/default/bin/deltanet_reflect_add.exe logos Module.aui Module.aum entry`
and pass its stdout to `logos extract-word`. To translate the recursive
example, use `fold examples/deltanet/FoldSource.aui examples/deltanet/FoldSource.aum evaluate`
as the arguments to the same reflector.

The shared checkout built with `make all` in the OCaml devshell. A forced
`dune runtest` passed 356 tests across 34 suites. The six package-totality
fixtures and all three fold checks passed.
The exported subtraction body ran on the C backend for seeds 3, −10 and
Int64.max. Its source list has two cells at translation time, so that run
measures specialization to a straight-line expression. The stack measurement
above exercises the original worker on the CPS JIT with a runtime-built list.

The MM0 conclusion is about the bounded-arithmetic interpretation of the
exported addition terms. The two-cell reference defines precisely two
successive updates with symbolic inputs. The checked frontend, recognition of
the source fold equations, typed reflection, and the connection between
in-range modular execution and U-SMK addition remain trusted. The range proofs
consume checked-sum premises supplied by a caller. The subtraction tests cover
wraparound outside this bounded profile. An MM0 proof for arbitrary list
length, a certified stack bound and the full source-to-output theorem
remain open. The timepiece tensor theory and U-SMK base each independently
replayed with `mm0-rs` and `mm0-c`; this pilot uses the U-SMK base.

### L13.1 — Replay an admitted graph-assisted arithmetic conversion

**Depends on L11d.1.** Reuse the existing `unfer/logos` reducer and its
canonical walk. Start with one admitted, open sorted term whose ground
arithmetic subexpression can contract, such as `n + (2 + 3)` versus `n + 5`.
Use a typed view of `LiquidIndex` with resolved binders to select the existing
front end or lower directly into the supported CoreIR constructors. A wire
format, if needed across the bridge, carries the context and numeric profile.
Use the existing `netcert` command as a differential probe for the legacy
surface. For the first natural-number fixture, cap `n` at 1,024 and check the
embedding into the reducer's `Int64` arithmetic. The strict adapter accepts
neither a legacy float value fallback nor a bare digest as evidence of equality.

Record a replayable path from each original term to its reduced form under
the same semantics. Recheck the node mapping against the actual graph labels
and ports when an isomorphism is used. For the first case, emit exact
arithmetic and congruence steps into MM0 using the existing rules. Report any
remaining translation/graph relation as a premise. Do not treat polynomial
TED equality as definitional equality or `tcert_witness` as a proof of an
unchecked certificate. A mismatch in signedness, width, `Nat` versus modular
arithmetic, or scope refuses before proof reuse.

**Exit.** The positive fixture agrees with the local index checker on the
supported input, and an independently replayed derivation checks the actual
term pair. Change one binder, literal, wire, or arithmetic profile and check
the intended refusal. Budget exhaustion stays unknown. The existing opt-in
constant check keeps its compatibility behavior.

**Landed (L13.1, 2026-12-01).** The subject is a real Austral contract,
`n <= 1024 && n + (2 + 3) == n + 5` on one `Int64` parameter.
`bin/deltanet_reflect_conversion.ml view` compiles it with
`Compiler.prepare_module` (package totality included), reads the typed pragma,
and resolves every variable to the binder id `LiquidIndex.bind` assigned — the
reflected subject is `canonical`, not the pragma's spelling. `LiquidIndex`
gained `contract_term`, the typed view of one contract term: literals, natural
variables and `+` only, with subtraction, products, conditionals, calls,
negative or oversized literals and unbound names refused. The reflection
prints the binder/cap, both typed terms and their Logos spelling, the
largest value each side takes under the cap (`1029` on the fixture, the
Int64-embedding premise), the profile, and the local verdict.

The contract grammar had no grouping production, so `n + (2 + 3)` had no
spelling at all; `LiquidParse` now reads `( trl-term )` as a primary (and
`docs/LIQUID.md` §2.2 records it). This is the existing parser, not a second
syntax path: the same `LiquidTypes.term` reaches the same normalizer.

`scripts/check-deltanet-conversion` runs the whole lane. It reflects the
fixture (`binder 0 n 1024`, `(+ v0 (+ 2 3))` vs `(+ v0 5)`, `1029`/`1029`,
`convertible`), requires `logos iso` to agree with a normal form `(Add64 n 5)`
and a witness that is injective and covers endpoints `{0,1,5}`, then asks
`logos mm0 ask` for the open sentence and replays the written `.mm0`/`.mm1`
itself with `mm0-rs compile` and `mm0-c` (both exit 0). A missing witness and
a non-injective one are refused, so a bare digest is never evidence.

Drift controls, each a real source change: a second parameter `m` instead of
`n` (`different`; `logos iso` exit 2), the literal `2 + 4` (`different`), a
subtraction on the right (`outside the natural-addition profile`), a cap of
`2048` (`exceeds this profile's cap 1024`), a `Nat64` parameter (`not an Int64
parameter`), and `--max-steps 2` (`unknown: budget exhausted: steps`, exit 5 —
not a pass and not a difference). Changing the held statement to `n + 6` while
keeping the compiled proof makes `mm0-c` reject it.

The card's `netcert` differential probe is `logos iso`: that binary no longer
exists in `unfer`, and `iso` is the same public source comparison §4 repaired,
so the legacy surface is exercised by the command a user actually has.

Commands: `nix develop "git+file://$PWD#ocaml" -c dune build
bin/deltanet_reflect_conversion.exe` and `scripts/check-deltanet-conversion`
(sibling `unfer` with `target/debug/logos`, plus `mm0-rs`/`mm0-c`).

Trust boundary: the checked Austral front end and totality, LiquidIndex's
binder resolution and conversion, the Logos reducer's `iso` relation (its
witness is checked for cover and injectivity, not proved), and the Peano
reading of `+` in `logos_math.mm0` are still trusted steps. The `1024` cap is
what licenses reading the reducer's modular `Add64` and the theory's Peano `+`
as the same operation here; a term outside that profile is refused before any
proof is reused. General offsets, folds and a full source-to-output theorem
remain open. No opt-in compiler path changed; `LiquidIndexTest` and
`LiquidIndexTypesTest` stay green.

### L13.2 — Close one real scoped substitution obligation

**Depends on L12.2 and L13.1.** Read the existing `lean-net-cert`/`netcert`
diagnostics and `docs/cic_typing.mm0`. Choose one source dependent application
with an explicit λ or Π and an open argument. Use the existing `CoreIR` binder
nodes if a typed lowering can preserve scope and substitution. The simpler
reference case may perform capture-avoiding substitution in the core and use
the graph to compare only its admitted scalar subterms. Require a checked
bridge lemma for any new graph encoding. Keep general Lean export, types with
unknown primitives, and arbitrary λΠ conversion outside this card.

**Exit.** One real `tdefeq (tsubst …) …`-shaped obligation, or its typed Liquid
equivalent, is discharged by replay under its actual context. Export the
input, checked steps, exact residual premises and proof dependency. A
same-spelling variable from a different context, capture in a negative
fixture, or an incorrect β result fails. Add no second generic reducer.

**Landed (2026-12-02).** `bin/subst_obligation.ml` closes the obligation in the
card's simpler reference shape: a small typed core over `Nat` and `->`, with
binders carried by identity (name **and** a fresh id), a stated context, and
the obligation `tdefeq (tsubst body x) expected` over a redex. It performs
capture-avoiding substitution, records one `beta` step (the redex) and one
`alpha` step per binder it must rename, and **replays** the record — the
substitution is re-run and its step list compared — before it reports a
discharge; a record that does not replay is a failure, not a note.

The scalar half is the graph's: when the substituted body and the expected term
are both in the arithmetic profile, `netcert` (the kernel's `uk_austral_defeq`
face) decides the pair and the export carries the kernel's own report, witness
included, as the proof dependency. Outside that profile the terms are compared
structurally (alpha-equivalence) and a mismatch is a refutation — the tool
never calls a skip a discharge. `--json` emits the input (context and term),
the checked steps, the residual premises and the dependency.

The cases are `positive` ((\x. x + 1) 2 = 3, discharged with the netcert
witness), `open` (an outer `n`), `capture` (a binder that shares the
argument's spelling, discharged with the scope kept), and the three negative
fixtures: `capture-claimed` (the capturing result), `wrong-beta` (an incorrect
result, refused by the graph's verdict) and `shadow --naive` (substitution by
spelling rewrites the inner binder of the same name; the scoped path is what
discharges). `scripts/check-subst-obligation` pins all six, the export's four
required pieces, and the witness; `verify-invariants` runs it, reporting a
missing `netcert` as a `[gap]`. `scripts/subst-obligation-drift-control` is the
gate's negative control: it mutates the checker's identity comparison to a
spelling comparison (and stops it honouring a shadowing binder) in place,
rebuilds, and requires the gate to refuse the `shadow` case by name while the
positive case still passes; the source is restored and re-verified, and
`make drift-controls` runs it serially beside `obj-drift-control`, since it
edits the tree and rebuilds.

This is not a conversion decision procedure: there is no second normalizer,
and general Lean export, unknown primitive types and arbitrary λΠ conversion
stay outside the card. Trusted here: the front end's typing of the core (the
tool's own `infer`), alpha-equivalence as term identity, and `netcert`'s
normal-form comparison — its witness is recorded, not proved.

## 5. Optional direct support for the BendTT trio

Keep this profile independently selectable from ordinary Liquid. The project
can deliver useful L12 features before opening the richer profile to
production modules. Full parity means Austral-authored definitions can
express and check the three features under a stated semantics. Support in an
external proof assistant is useful earlier and has a separate evidence label.

### L14.1 — Build a small cross-check corpus and choose the reused core

Write original fixtures for dependent case/equality transport, a polymorphic
identity at its own type, a negative recursive family `R` with a field
`R → Empty`, an unpack operation that returns the field once, and a
self-application that copies it. Include an erased-only stress case and an
attempted live escape. Pin the kernel and record the source-to-core translation.
Use `bend --verdict` or its exported `.bendtt` book and Lean executable
checker in an optional job. Compare actual accepted and refused terms.

**Exit.** The corpus records the verdicts and their exact kernel version. A
changed export that flips the intended live result gets caught. Decide from
this corpus whether to elaborate the shared proof-only subset to the existing
BendTT checker or extend the L12 core with a mechanically checked model.
Prefer a faithful elaboration to the existing proven core where it covers
the admissible terms. Keep either path off the default build.

**Started (2026-12-03).** The corpus and its kernel pin are defined in
`test-programs/bendtt/`. `KERNEL.md` pins Bend revision
`9c586f094f4fc88bef440dc8b4d77a2f92c257cc`, the sha256 of `bend2/bendtt.lean`
at that revision (`3e9b678d…`), and the kernel's Lean v4.34.0; `corpus.tsv`
defines the card's cases with their intended `accepted`/`refused` and
`ghost`/`live` outcomes; `scripts/bendtt-crosscheck` validates the manifest and
pin, compares `--kernel` to the pinned sha256, and runs
`bend <src> --verdict` for each written row when the tool exists. All
sources are written (the five added on 2026-12-03 are
`dependent-case-transport.bend`, `negative-recursive-r.bend`,
`unpack-once.bend`, `erased-only-stress.bend` and `live-escape.bend`). On
2026-12-03 the corpus was **measured**: Bend 2.0.40 and a kernel built from
the pinned `bendtt.lean` (sha256 verified) with Lean v4.34.0 matched every
`expected` cell — the five ghost cases accepted, and
`self-application-copies` (`consumed more than once`) and `live-escape` (a
live match on a `-` scrutinee) refused. `verdicts.tsv` holds the record. A
recorded verdict is held to the pin: a written row missing from the record
is a `[gap]` naming that row, and a record that contradicts `expected`,
names a row outside the corpus or carries a different `kernel_sha256` is
refused. This checkout has no `bend`, so the record is validated but not
re-checked here, and the checker reports that as one `[gap]` (exit 0). Its
`--selftest` (19 checks) flips an expected verdict, an unknown status, a
missing source, an unpinned kernel and a stale record, and requires each to
be refused. `.github/workflows/bendtt-crosscheck.yml` runs that selftest and
a `--tamper-control` step that copies the corpus, flips one written row's
`expected` cell and requires the comparator to exit 1 naming that row, so a
check that stopped reading its files fails the job. It also checks out the
pinned Bend, holds `bend2/bendtt.lean` to the pinned sha256, installs Lean
v4.34.0 and Bun, and caches `~/.elan`, Bun (`~/.bun`, keyed by its version)
and safe.ts's own kernel cache (`~/.bend/bendtt`, keyed by Lean version and
kernel digest); the install step reports whether Bun came from the cache and
how long it took in the job summary (measured on this host: 19 s cold, 4 ms
cached). It then re-checks every recorded row, so a `[gap]` there is a
failure rather than the expected result.

**Extended for L14.2's boundary (2026-12-03).** Four more written cases
measure the shapes L14.2's exit names. `branch-duplication-allowed` (one
live closure used once in each match arm) is accepted: the arms are
alternative paths, and `bend2` joins their usage rather than adding it
(`pmap_union … quant_join`), so `Lone` on both sides stays `Lone`.
`branch-duplication-refused` (`f(f(x))` in one arm) is refused as
`f (consumed more than once)`. `pack-closure` (a pack holding a live closure
beside a copyable `U32`, unpacked once and applied once) is accepted, and
`pack-closure-copy` (the closure from the pack applied twice) is refused — a
pack does not launder affinity. All four were measured against the pinned
kernel and recorded, so `verdicts.tsv` now holds all eleven rows and the
checker re-checks every one.

**Decision (2026-12-03): elaborate the shared proof-only subset to BendTT.**
The corpus points this way on the evidence the exit asks for. Every ghost
case is accepted by the pinned kernel — dependent case/equality transport,
the identity at its own type, the negative recursive family, the one-use
unpack and erased reuse — so the proof-only subset is inside BendTT's
calculus, and none of the intended ghost restrictions is refused there. The
refusals fall exactly on the live boundary, and they are rules
`bendtt.lean` itself states (a `q=1` variable used at most once, a `q=0` one
never; the case tree must descend on live self-calls), so the checker's
semantics agree with L14.2's `live`/`ghost` split across the whole corpus in
both directions. The card prefers a faithful elaboration of the existing
proven core where it covers the admissible terms, and no measured ghost case
falls outside it.

The scope is the **proof-only** subset. Austral's live terms are not
elaborated to Bend and stay with `LinearityCheck`: BendTT can confirm the
ghost half, but a Bend verdict cannot license copying a live Austral
resource, so L14.2's live rules (closure capture information, case
quantities, no live elimination of a proof) are stated and checked on the
L12 side and related to `LinearityCheck`, not inferred from BendTT. The
corpus is the differential gate on the shared boundary, the elaboration
stays off the default build as the card requires, and the CI job above is
where it is measured. This choice would be revisited if a required ghost
term needed something BendTT cannot express (a foreign or effectful live
definition, an opaque model): such a term is outside the shared subset and
stays on the L12 path; it does not move the checker.

### L14.2 — Establish the live/erased and reuse model first

**Depends on L12.2 and L14.1.** Write the declarative rules and an executable
checker or checked elaboration for the admitted profile. Distinguish erased
uses, at-most-once affine uses and duplicable first-order data. Keep Austral's
exact-consumption permission for live resources under `LinearityCheck` and
relate that check to the restricted dependent representation. A resource or
closure's absence from a ghost term cannot by itself prove that the live value
can be copied. Enforce closure capture information, case quantities, no
live elimination from erased proofs, and structural descent on live calls.
Bind legacy and foreign functions to separately admitted checked models.

**Exit.** Confirm that an erased proof cannot be inspected by a live match or
grant a live resource, copies of live closures are refused, and a permitted
data value can be copied. Exercise branch duplication and packs containing a
closure. Show expected runtime erasure and agreement on the small positive
L12 corpus.

**Started (2026-12-03).** The declarative half is `docs/LIVE_ERASED.md`: the
quantity judgment (`0`, `1`, `+`), a lambda's capture set, packs transparent
to the field's quantity, match arms **joined** rather than added, and a proof
match that is a dead region. `scripts/live-erased-check` decides those rules
over a small core (`U32`, `Bool`, `A → B`, `Pack A`, proofs; application whose
callee is a variable; `let`, `pack`/`unpack`, matches) with a twelve-case
suite. It accepts the permitted copies the corpus records — a closure used
once in each match arm, a pack holding a closure unpacked and applied once, a
`+` data value read twice, erased reuse, one capture — and refuses the same
two uses on one path, the same closure through a pack, a captured affine
value used twice, and a proof scrutinee matched at a live result, each by its
named rule. Its control makes `close` permissive and requires exactly the
three affine-copy refusals to flip (the live escape must not), then restores
the rule and requires them refused again, so the suite is not a checker that
accepts or refuses everything.

This is the L12-side executable model, not a second Bend checker: the Bend
side of the same shapes is already measured in `test-programs/bendtt/`
(`branch-duplication-*`, `pack-closure*`, `live-escape`), and the model here
is what the relation to `LinearityCheck` is stated against.

**Extended (2026-12-03) with descent and the relation.** The core now has
`Nat`, `fix` and `nmatch`: a live self-call may only pass a variable the
match made structurally smaller (nested matches by transitivity), while an
erased self-call on the parameter itself needs no descent, because it is
never evaluated. The suite grew to nineteen cases, each refusal by its named
rule, plus a consenting control that makes descent permissive and requires
exactly the two descent refusals to flip and then be refused again.

The relation to `LinearityCheck`'s exact-consumption permission is stated
and measured, not claimed: `decide(case, exact=True)` enforces exactly one
use of every `1` binder on the path and equal arm states for live binders,
every case has a row in the `RELATION` verdict table, and the gate requires
the divergent set to be exactly `branch-one-sided-use` and `live-drop`. The
model accepts every case exact consumption accepts — the reverse direction
is a failure, so the weakening only goes one way.

**Runtime erasure (2026-12-03).** The model's erasure claim is executable:
a `0` binder contributes exactly zero usage, so closing it is free and a
lowering that drops it is the identity on the live program. The gate
captures the body usage of every case and fails if any erased binder is
counted, then makes a dead use count as one and requires that check to
fail; a counted dead use surfacing as a leaked count or as a refusal is
the same finding. That is the model's half only — the compiler half is
already `test/LiquidErasureTest.ml`, which compiles the same module with
and without its dependent/index annotations and requires byte-identical
CPS, and neither check implies the other.

**Foreign models (2026-12-03).** A foreign or legacy function is admitted
through a declared quantity signature (`Ξ(f) = (q, A, B)`), never assumed:
an unmodelled call is `foreign-unmodelled`, an affine value passed to a
declared duplicable parameter is `foreign-copy-admission`, and a declared
`0` parameter is a dead position. The suite has five such cases, including
an affine foreign result that cannot be used twice, and a control makes
admission permissive and requires exactly the copy-admission refusal to flip
while an unmodelled call stays refused. `python3
scripts/live-erased-check` runs the suite, the controls (seven since L14.3)
and the relation, and `make test-drift` depends on it (`make test` is the
suite alone since 2026-12-07).

**Agreement with the small positive L12 corpus (2026-12-03, measured).** The
model's accepted shapes are the ones the compiler's dependent/index suites
take, and those suites pass against the built binary here:
`_build/default/test/LiquidDependentTest.exe` (9 tests, OK),
`LiquidFamilyTest.exe` (9, OK), `LiquidIndexTypesTest.exe` (25, OK),
`LiquidErasureTest.exe` (2, OK — the byte-identical CPS probe) and
`LiquidDescentTest.exe` (6, OK), all `LD_LIBRARY_PATH=$HOME/.local/lib`.
This is a correspondence of the exercised shapes and a green positive
corpus, not a proof that the model and the compiler implement one rule:
the model decides its own terms, `make test` runs the compiler's suites, and
neither derives the other. The exit's three confirmations are the cases and
controls above (erased proof not live-inspectable, copied live closures
refused, permitted data copyable, branch duplication, packs with a closure),
with runtime erasure stated as the zero-usage invariant and the compiler's
half measured by the erasure probe.

What remains after this card is L14.3, which depends on this model.

### L14.3 — Add the three features as separately checked changes

**Depends on L14.2.** First check explicitly typed impredicative dependent
functions in a declared scope and add self-instantiation. Then introduce the
`Type : Type` rule for that scope and a deterministic budget for conversion
through erased expressions. Finally admit negative recursive datatypes and
the constrained one-use closures that inhabit their fields. Reuse the
existing reference checker where its semantics match. Each change needs a
new positive program and a refusal whose success would break a live rule.
Record the accepted combined semantics even if the initial implementation
uses a small separate checked book as its internal representation.

**Exit.** The suite admits the self-instantiated polymorphic identity, a
type inhabiting its own universe as specified, and `R` with a valid one-use
consumer. It refuses repeated closure use, a live witness of `Empty`, an
unsupported opaque model and a required conversion that runs out of budget.
The ordinary Liquid/v1 kernel build exercises the unchanged profile.

**Started and measured (2026-12-03).** The three changes are in
`scripts/live-erased-check`'s model, each admitted only by a declaration on
the case, so the ordinary profile is the absence of those declarations:
`scope: "impredicative"` forms the type-level `∀`, `type_in_type` adds the
`Type : Type` rule to that scope, and `datatypes: {R: …}` admits the negative
family whose field is `R → Empty`. Eleven cases were added (thirty-five in
total, before L14.4's case below): `impredicative-id-self-instantiated` instantiates the polymorphic
identity `∀a:Type 0. a → a` at its own quantified type and is accepted,
`impredicative-id-copied` applies it twice and is `closure-copied`,
`impredicative-outside-scope` forms the `∀` without the declaration and is
refused, `universe-in-own-universe` is accepted under the declared rule while
`universe-stratified` is refused without it, `conversion-within-budget`
converts a 2-step erased index against the 4-step budget while
`conversion-budget-exhausted` refuses a 9-step one, `negative-r-consumer`
applies the family's field closure once and is accepted, `negative-r-copied`
applies it twice (`closure-copied`), `empty-live-witness` eliminates a proof
at a live result (`live-match-on-erased`), and `negative-r-unadmitted` uses
the family with no declaration. Three more controls join the four: granting
the scope must flip exactly the outside-scope refusal and not the universe
rule, granting `Type : Type` must flip exactly the stratification refusal,
and removing the budget must accept both conversions; each restores the
rule. `python3 scripts/live-erased-check` exits 0 with `36 case(s) held, no
refusal escaped` (the 36th is L14.4's wrong-erasure case, below), and each new
case carries a `RELATION` row with its
exact-consumption verdict, which agrees with the model's (so the divergent set
stays the two named shapes).

This is the L12-side model, not new BendTT coverage: L14.1's decision
elaborates only the shared proof-only subset, and nothing here claims the
pinned kernel checks these terms. What the conversion rule models is a
*deterministic step count* through erased indices — not a normalizer, not a
proof of conversion — and `rmatch` models the negative family's elimination
rule, not a compiled constructor layout.

**The BendTT corpus took the same two features (2026-12-03).** Three sources
join `test-programs/bendtt/`, copied from the pinned guide's own measured
examples rather than retyped: `identity-self-instantiated.bend` (the guide's
`idid`, `id` applied at `@-A: Type -> @_: A -> A`), `negative-r-consumer.bend`
(the family's field applied exactly once) and `negative-r-paradox.bend` (the
guide's Curry `app`, refused because `f` is called and also used to rebuild its
argument). `python3 scripts/bendtt-crosscheck` now reports 14 cases, 14 written,
11 recorded, and `[gap]`s naming the three new rows: this checkout has no
`bend`, so their expected verdicts are the guide's measured results for the
same definitions and are not recorded here. The selftest (19 checks) and
tamper control still hold, and `verdicts.tsv` is unchanged — recording stays a
`--record` on a runner with the pinned kernel, never a hand edit. That runner
now produces the record instead of only re-checking one: the workflow's last
step runs `--record` into `$RUNNER_TEMP` and prints the exact table in the job
summary with the rows the committed table lacks named, because writing
`verdicts.tsv` is still an owner commit.

**The ordinary profile was re-measured unchanged on 2026-12-03**, after these
additions: `LiquidDependentTest` 9 OK, `LiquidErasureTest` 2 OK (the
byte-identical CPS probe) and `LiquidDescentTest` 6 OK, each built before this
card and unaffected by it. That is the kernel-side half of the exit's last
sentence; L14.4 is where any of it becomes a guarantee.

### L14.4 — Prove the checker boundary before making the profile a guarantee

**Depends on L14.3.** Either prove source elaboration preserves typing,
live-use judgments and erasure into the pinned certified core, or mechanize
the analogous facts for Austral's admitted core. Check the executable
acceptance path against that model. Cover substitution, preservation,
progress for the pure live core, live termination and the consistency
statement used to rule out empty-type inhabitants. If conversion is supplied
by a different evaluator, establish its soundness on the terms it accepts.
Make parser, foreign models and backend lowering boundaries inspectable.
Where MM0 is the consumer, emit an actual supported derivation or record the
precise still-trusted import. A Lean prototype, a stored statement, and an
MM0-replayed theorem get distinct evidence labels.

**Exit.** The accepted profile has a mechanized soundness argument covering
its combined rules, and a checked erasure/lowering correspondence for the
executable subset it advertises. The corpus includes a minimal paradox-style
live escape, one capture error and a wrong erased layout check. The retained
proof does not claim host progress or native semantics that are outside its
model. Longer compiler proof chains proceed through PC05–PC15 as applicable.

**Started and measured (2026-12-03).** Step 1 mechanizes the half the refusals
rest on — the usage rule — in `mm0/live_erased/Boundary.lean` (Lean 4.30, no
Mathlib): `uses` counts live occurrences with a `tapp` argument as the dead
position it is, `accepts` states the quantity rule (`dead` = zero live uses,
`live` ≤ 1, `many` unbound; `rmatch` binds the negative family's field as
`live`), and `erase` drops dead arguments. Eleven theorems are pinned:
`curry_refused` and `curry_copies_the_field` (the field occurs twice in
`match r { Fold f => f(Fold f) }`), `capture_refused`, `id_at_own_type_accepted`,
`erase_preserves_live_uses`, `erase_preserves_acceptance` (the erasure
correspondence for this core), `dead_argument_is_uncounted`,
`many_binder_may_copy`, `erased_binder_may_not_be_used_live`, `id_accepted` and
`erased_id_at_own_type`. `scripts/check-live-erased-lean` runs the file, holds
every theorem to `#print axioms` (only `propext`, reached through structural
induction), and its `--selftest` requires a dropped audit line and an injected
`sorry` to be refused; absent lean and nix it is a `[gap]`. `make live-erased`
(and so `make test-drift`) now runs it after the model.

**Step 2 (2026-12-03)** adds the typed core's operational half in the same
file, `namespace Typed`: a first-order type language (`data`, `fn q A B`,
`proof`), De Bruijn terms, the judgment `Has`, `Value`, call-by-value `Step`,
and the substitution machinery the two theorems need — `get_append_left` /
`get_append_right`, `ren`/`lift`, `has_append_shift` (weakening), `substAt` and
`subst_has` — then `value_of_fn_type`, `progress` and `preservation`, with the
identity's `id_has` / `id_applied_has` / `id_progress` / `id_preservation`.
Terms are De Bruijn indexed, so substitution is capture-free by construction
and `subst_has` needs no freshness side condition; `#print axioms` shows only
`propext`/`Quot.sound`. The gate pins **twenty-three** theorems (eleven usage,
twelve typed). The two halves are not composed: `Has` carries no quantity, so
nothing here says an `accepts` term is typable.

**The wrong-erasure case (2026-12-03)** is the lowering half of the exit, in
`scripts/live-erased-check`: `erase_with` drops every type binder (`tlam`),
type argument (`tapp`) and proof-typed `lam`/`let`, so the lowered term's
runtime binder count equals the source's non-`0` binders and no `tyarg`
reaches live code. A lowering that keeps only a dead argument's *binding* is
refuted by the first measure, one that keeps only its *value* by the second,
and both agree with the correct lowering on a term with no dead binder. The
new accepted case is `erased-argument-applied` (one dead binder, one live
one): the suite is now **36 cases and 8 controls**. **Not claimed:** the
composition of typed and usage judgments; no live termination; no consistency
statement beyond the Curry refusal; and no statement about the parser, the
foreign models or CPS/Cranelift. The corpus now carries the exit's three
shapes — the paradox (`negative-r-copied`, `negative-r-paradox`), the capture
error (`capture-twice`) and the wrong erased layout — and the remaining
recording work is the three BendTT rows on a runner with the pinned kernel.

## 6. Runtime features that can reuse AustralVM's host

### R1 — Implement explicit shared ownership for immutable host data

Use the existing `extern rust`/umbrella manifest path. Start with one flat
immutable byte or word buffer. Keep `Arc` inside Rust, following the existing
GPU host's `Arc` use. Expose an opaque Austral `Linear` handle and private
constructor. A `share` function borrows a live handle and returns one new
owning handle for the same immutable payload. `release` consumes exactly one
handle. Issue distinct host-side ownership handles and check identity and
generation. Remove each handle once at the release linearization point and
let `Arc` reclaim the payload after its last owner drops. Use scoped reads or
checked copying across the boundary. Match the failure API to ownership, so a
refusal that preserves a resource can
return it to the caller. Reuse the existing native symbol and grant machinery.
[Rust `Arc`](https://doc.rust-lang.org/std/sync/struct.Arc.html),
[GPU registry precedent](../safestos/gpu/src/service.rs),
[existing adapter plan](../PLAN_umbrella_production.md).

**Exit.** In a small example, two owners read an immutable payload, release in
either order, and reclaim it exactly once after the last release. A held
async worker owns a lease even if the caller stops waiting. Use-after-release,
duplicate `release`, stale generation and manifest refusal have explicit
tests. Keep actual device aliases and arbitrary cyclic data out of this pilot.

### R2 — Add automatic retain/release for one opt-in shared wrapper

**Depends on R1.** Start with function-local held handles, branch joins and
returns. Elaborate each new owning copy into a distinct retain operation and
each cleanup path into a release. A move transfers an existing owner. Check
the expanded code at the normal `LinearityCheck` and typed lowering seams.
Treat a solver-only or ghost use as erased. Require an explicit
cancellation/teardown rule for any async worker that owns a lease. Document
the compiler-generated operations and syntax before allowing nested records,
captures or multi-threaded owners.

**Exit.** The automatically lowered fixture matches the explicit R1 code
through normal, early return and refusal paths, with the same last-owner
counter. Use negative controls that remove a release or retain at a join.
Compare allocation count and retain/release overhead. Extend coverage only
where the comparison supports the convenience. Keep a device lease until
validated completion or teardown authorized by the device contract.
[BendRT memory model](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/paper/BendRT.pdf),
[Austral job ownership contract](gpu/G15_DESIGN.md).

### R3 — Use the existing fork/join candidates and GPU roadmap

Begin with one bounded CPU map over an admitted split, using two independent
jobs through a Rust worker adapter and a sequential oracle. Use the held-out
split law at admission when that evidence is available. Reuse the existing
WGSL pointwise emitter for the same pure kernel, and G22 for a specified
integer workgroup join. Use the existing optional MLIR work for the second
GPU path. Keep language-level fork/join small until one task representation
and its effect, ownership and scheduling semantics have been justified.

**Exit.** Serial and parallel results agree for the same integer inputs.
Measure CPU progress with one held worker, saturation, and disjoint output
paths. Keep GPU hardware outcomes separately scoped. G15a and G23 retain
authority over local multi-GPU placement and completion hardening. A named
NPU operator with explicit layout/DMA premises is a later backend cut.
Cross-host retries and publication follow the existing distributed plan with
fences, durable identities and bounded work. Cover service responsiveness and
hardware overlap with separate tests from the pure proof.
[GPU implementation continuation](gpu/NEXT_STEPS.md),
[distributed security roadmap](../PLAN_distributed_security.md),
[proof-chain tasks](lean4mm0.md#15-compositional-proof-producing-compilation-in-mm0-pc00pc15).

## 7. Bend as a source of proofs and libraries

Integrate Bend through two independent paths. The proof path uses the
Lean-to-MM0 translator already under development in AustralVM. The runtime
path uses the manifest-gated Rust adapter seam that already carries external
components. Both paths can start before AustralVM implements the BendTT trio.

### B1 — Take one Bend law through the existing Lean-to-MM0 path

There are two proof objects to account for. Bend's `law` and matching `def`
give an application proof in Bend. `bend --verdict` checks the elaborated
BendTT book. BendTT's Lean source separately proves checker soundness and
related results such as `adequate`. A theorem about that checker becomes
evidence for an application law by applying it to the concrete accepted book
and term and discharging the stated hypotheses.
[BendTT paper, §§2 and 8](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/paper/BendTT.pdf),
[BendTT checker and theorems](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/bend2/bendtt.lean).

Start with an original closed law for a bounded successor function, for
example `step(4) = 5`. Preserve its `.bendtt` export and exact statement.
Use `lean4export` on a small Lean declaration about that concrete checked
book and, where feasible, its specialization of the relevant BendTT theorem.
Begin with the closed validation and statement lanes. The selected Bend
revision pins Lean 4.34.0. Pair its exporter with that toolchain in an isolated
profile and keep AustralVM's existing Lean pin for its other fixtures.

Use AustralVM's `scripts/lean2mm0-stmts` to record the precise declaration
and dependencies, `scripts/lean2mm0` for supported closed certificate shapes,
and `scripts/lean-typing-proof` for the derivation lane under development.
Use unfer's Nanoda verifier as a separate source-export check where the
export is supported. Keep any remaining conversion or foundation premise in
the evidence. Extend the existing translator only for the first missing
construct that the real fixture identifies. An accepted boolean about a
book can be useful evidence, while the mathematical equality requires its
own checked proof transfer. [Existing Lean-to-MM0 translator and scope](lean4mm0.md),
[unfer's Lean export verification](../../unfer/prob_kernel/src/verify.rs),
[Bend export path and Lean version](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/bend2/safe.ts).

**Exit.** Record the actual law exported by Bend, the Lean/Nanoda result
where available, and the deepest check achieved in MM0. Close this card's
proof milestone only when `mm0-c` replays a derivation of the held-out
application law under its named assumptions. A statement export, checker
exit code, unresolved conversion, or assertion of the desired conclusion
leaves proof transfer open. Changing the law, proof, or book must invalidate
the relevant check.

### B2 — Import one pure Bend component through the current host

Use the existing U10/U11 adapter descriptor, typed scalar lowering and
manifest checks. Compile the same pure CPU successor component with the
pinned Bend toolchain. The reviewed compiler emits a C program with a
`main` and does not advertise separate native compilation. Use one bounded
worker executable behind a Rust provider first, reusing the bounded-child
path where it fits. If a minimal stable C entry point can be established,
add direct loading later through the same adapter contract. Keep the
Bend runtime's internal object layout out of the public ABI.
[Existing adapter execution record](umbrella/EXECUTION.md),
[Bend targets and current compilation limits](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/README.md#limitations).

Start with an explicitly encoded `u32` argument and result under the bound
`0 ≤ n ≤ 1,024`. Check the embedding into Bend's `Nat` computation and the
result width. Then try one immutable buffer transfer. A typed adapter must
spell out whether a resource is borrowed, moved or returned. Bend's affine
rule permits a value to be dropped. Austral's linear handle needs a defined
consumption or return on every outcome, including refusal or worker failure.
Preserve allocator ownership, region lifetime and cleanup on each side.
Resolve actual device completion before releasing any device lease. Manifest
grants cover the exposed operation. Reuse `cap-std` for host-mediated
filesystem and network access where applicable, and record the isolation
boundary selected for the foreign executable or library.

**Exit.** An Austral module calls the Bend provider through the ordinary
host path, and the typed result agrees with a direct call on the same guarded
inputs. A missing grant, invalid range, unexpected result width and failed
worker each produce a distinct refusal. No raw Bend heap pointer crosses the
interface. A GPU integration can follow after the CPU boundary has evidence.

### B3 — Bind the checked law to the implementation the host calls

**Depends on B1 and B2.** Reuse the existing proof-chain subject and
dependency model. Associate the exact Bend law and elaborated term with
the compiled component, its toolchain, the ABI adapter and the numeric
profile. Establish the needed runtime correspondence for the admitted
observable operation. The artifact hash identifies the compiled bytes.
The proof transfer establishes what those bytes are allowed to return.
Treat any still-trusted compiler or foreign model as an explicit boundary.

**Exit.** Load the same certified component through the manifest gate and
require the exact checked law and ABI premises in its strict profile. A law
about `step(4)` certifies that case. Extending the guarantee to other inputs
requires a law over the guarded domain. Changing the artifact or wrapper
invalidates the binding. Keep the component optional and preserve the pinned
Bend license and notices where applicable.
[Proof-chain contract](PROOF_CHAIN.md),
[Bend license at the inspected revision](https://github.com/bendlang/bend/blob/9c586f094f4fc88bef440dc8b4d77a2f92c257cc/LICENSE).

## 8. Executor handoff

Read root `AGENTS.md` and the instructions in the destination subtree before
editing. Keep each patch to one card or one of its verifier/lowering steps.
Prefer changes in current files and fixture families. Record positive and
refusal cases, exact commands, exit codes, tool versions, profile and the
remaining trust boundary. Cross-repository edits need the applicable sync
scope. Preserve unrelated work and use the existing owner approval flow for
MM0 statements. Run tests against the normal compiler or host entry point.

Existing verification entry points include:

```sh
nix develop "git+file://$PWD#ocaml" -c make all
nix develop "git+file://$PWD#ocaml" -c dune runtest
python3 test-programs/runner.py 024-liquid-split
python3 scripts/lean2mm0 check
python3 scripts/lean2mm0 selftest
```

Use the repo's proving shell for Why3 and its configured MM0 toolchain for
proof replay. A scratch replay is `mm0-rs compile <artifact.mm1> <scratch.mmb>`
followed by `mm0-c <scratch.mmb> < <artifact.mm0>`. Use the existing emitter and
staged comparator once a new approved artifact is needed. Record unavailable
provers, dependency builds and hardware as gaps in their own lanes. Continue
independent patches using the executors and configurations already supported.

> Start with L11d.1. Read the source of `LiquidSplitPilot` and its tests.
> Find one real accepted split and one mutated implementation. Reuse the
> checked constructor and call-site evidence to emit a structured obligation
> for the held-out law. Run the focused test through the ordinary Liquid
> compiler path and record the preconditions and any proposed proof premises.
> Leave L11d.2, GPU lowering, shared memory and the new dependent syntax to
> their own cards.
