# Liquid Austral — TRL and Liquid Typing Rules (stage L0)

**Status**: draft specification, stage **L0** of `PLAN_liquid_types.md`.
Normative for stages L2–L6 (surface syntax, totality gate, constraint
generation, Why3 encoding). Non-normative sections are marked.

**Scope**: LiquidTypes (refinement types with qualifier-based inference) for
the **Total Austral Subset** of the extended Austral used by australVM — the
fragment guaranteed to terminate. Refinements are ghost: checked at compile
time by Why3 (subprocess; the LGPL seam of `../unfer/docs/WHYML_CYCLE.md`),
then erased before monomorphization/CPS lowering. The frozen `uk_*`/`uz_*`
ABI, the `module.toml` grant vocabulary, and the JIT are untouched.

**Normative references**:
- `../unfer/logos/src/austral_codegen/validate.rs` — reference semantics of
  the Total Austral Subset (totality + linearity).
- `../unfer/logos/src/core_ir/types.rs` — `CoreIR` (the subset's IR:
  `Var/Lit/Con/Lam/App/Let/Match/Fold/Prim/Clone/Drop`).
- `lib/Stages.ml` — `Tast` (the AST the liquid pass runs over).
- `PLAN_liquid_types.md` — architecture, stages, decisions.

Key words: **MUST** (soundness-relevant), **MUST NOT**, **SHOULD**, **MAY**.

---

## 1. The Total Austral Subset (normative)

A declaration is in the **total fragment** (admissible to refinement-level
logic) iff all of the following hold. These mirror `validate.rs`, translated
from `CoreIR` to Austral surface/Tast:

- **T1 — No recursion.** The call graph of refinement-level functions
  **MUST NOT** contain a cycle, direct or mutual (cf. `check_cycles`:
  "a function may call another defined function, but never itself,
  directly or transitively").
- **T2 — Iteration is `fold` only.** The only iteration construct is the
  designated `fold` combinator (§4.4) plus structural `match`/`case`.
  `while` and `for` statements (`TWhile`, `TFor`) are **MUST NOT** appear in
  the fragment (cf. ENG_PLAN: "No general recursion. No `while` loops. No
  self-referential `Let`").
- **T3 — Structural patterns only.** `case` arms use constructor patterns
  with variable binders (`Pattern::Tag(tag, binders)` analogue). No guards
  with side effects; no fallthrough.
- **T4 — Purity.** Refinement-level functions **MUST NOT** call foreign
  functions, `@embed`, `@embed`-based wrappers, or any `uk_*` symbol, and
  **MUST NOT** allocate/free or mutate state.
- **T5 — Immutability of refined variables.** A variable carrying a
  refinement (appearing in Γ with a non-`true` refinement) **MUST NOT** be
  the target of `TAssign`/`TAssignVar`/`TInitialAssign` (see §5.8 for
  borrows).

Linearity (each binder used exactly once) is **not** re-checked here: on the
compiler side it is already enforced by `check_module_linearity` over the
typed module; `validate.rs`'s linearity rules (`clone`/`drop` discipline) are
the logos-side analogue. The liquid layer never weakens linearity: it only
adds facts.

Anything outside the fragment is **unchecked**, not rejected — unless the
module manifest sets `[verify] liquid = "required"`, in which case
refinement-level violations (T1–T5) are compile errors.

### 1.1 The ultrafinitist profile (UL1, normative)

A module may declare

```
pragma Liquid_Profile(Ultrafinitist);
```

which states that its refinement obligations claim the finite-carrier profile
`U-SMK_{D,M,R,B}` of `../unfer/docs/ULTRAFINITIST_LIQUID_COMPILER.md` §1. The
profile is **orthogonal to the lowering lane**: the same pragma names the lane
(`emit`/`standalone`/`sirk`/`pcnl`) and the profile, and a module may declare
one of each (`Sirk` + `Ultrafinitist`) without either being a conflict. A
`typed_pass` sees per-declaration pragmas only, so the module-level ones reach
the liquid pass through `Compiler_plugin.set_module_pragmas`.

Under the profile, `lib/liquid/UltrafinitistGate.ml` refuses `E6040` two
shapes that have no horizon:

- **UF1 (A1)** — an unbounded carrier: the TRL sort `List[T]`, or any type of
the module that reaches itself through its own slots. The rule is structural,
not a name test, so a recursive `Chain` is refused exactly as a recursive
`List` is. A fixed extent is admitted: `Span[T, N]`, a record of spans, a
scalar.
- **UF2 (A3/N1)** — an unrestricted product, `x * y` with both factors
  unknown. One literal factor is a fixed scaling (`2 * n`) and stays in the
  fragment; two unknown factors range over a Diophantine set, which is the
  undecidable shape `U-SMK` excludes.

The gate runs first among `LiquidCheck`'s pre-emission gates, ahead of `dump m`
and of the contract pass: a refinement over a carrier the profile cannot state
must not reach a `.mlw`, and that refusal must not depend on the prover.

A module that declared no profile is untouched: the gate never rejects code
that did not opt in. Loops are deliberately out of its scope — iteration is
budgeted by the P1 ledger rows (`../unfer/docs/UL5_REFINEMENT.md` §8), and
refusing every `while` here would refuse the SIRK/PCNL kernels the profile
exists for. Acceptance: `test/ultrafinitist_gate/` (6 cases, through the real
compiler).

---

## 2. TRL — the Total Refinement Logic (normative)

TRL is the language refinements are written in. By design it is *exactly* the
total fragment's expression language plus logical connectives: every TRL term
denotes a total, strongly normalizing computation, so the logic is consistent
by construction and SMT encodings cannot diverge on our definitions.

### 2.1 Sorts

| Sort | Meaning | Why3 model |
|------|---------|------------|
| `Int` | mathematical integers (results of machine ints) | `int.Int` |
| `Nat` | `{ν: Int \| 0 ≤ ν}` (subsort of `Int`) | `int.Int` + hypothesis |
| `Bool` | formulas / booleans | `bool` |
| `Real` | reals, for probability values | `real.Real` |
| `Prob` | `{ν: Real \| 0.0 ≤ ν ≤ 1.0}` (subsort of `Real`) | `real.Real` + hypothesis |
| `List[T]` | lists of a sort | Why3 `list` + measures |
| ADT sorts | records/unions of the module | algebraic datatypes |

Austral machine types map to `Int` **with range obligations** (§6):
`Int64 ↦ Int`, `Nat64 ↦ Nat`, etc. The i64-centric CPS convention means most
values are `Int64`; the width only changes the obligation side condition.

### 2.2 Grammar

Lexical: identifiers are Austral identifiers; `ν` (ASCII `result` in pragma
strings) is the refinement variable of the current binding's type; integer
literals **MUST** lie in `[-2^62, 2^62)`.

```
trl-term    ::= int-lit | real-lit | "true" | "false"
              | var                                   -- program vars, params, result
              | trl-term "+" trl-term | trl-term "-" trl-term
              | trl-term "*" trl-term                 -- Int/Nat only; Real only via measures
              | "-" trl-term
              | "(" trl-term ")"                     -- grouping
              | "if" trl-term "then" trl-term "else" trl-term
              | fun-name "(" [trl-term ("," trl-term)*] ")"   -- measures, total fns

trl-formula ::= trl-term relop trl-term
              | trl-term ":" trl-ty                   -- L9: type annotation
              | "!" trl-formula
              | trl-formula ("&&" | "||" | "==>") trl-formula
              | "(" trl-formula ")"
              | "true" | "false"

trl-ty      ::= ty-sort | ty-name "[" [trl-arg ("," trl-arg)*] "]"
trl-arg     ::= trl-ty | trl-term
ty-sort     ::= "Nat" | "Nat8" | "Int" | "Int32" | "Int64"
              | "Bool" | "Real" | "Float64" | "Prob"

relop       ::= "==" | "!=" | "<" | "<=" | ">" | ">="
var         ::= identifier | "result"
```

### 2.2.1 Index-carrying types (L9)

`trl-term ":" trl-ty` is a **type annotation**: the claim is that the program
variable inhabits the type. It is a distinct production from `trl-term relop
trl-term` on purpose — a relation is arithmetic over values, an annotation is a
type-level fact about one — so the two can never be confused downstream.

A `trl-ty` may take **indices**, and an index is a `trl-term`:
`Span[Nat8, 8]`, `Span[Nat8, n]`. That is the point of the layer: an index
fixed at type-check time cannot be related to a program variable, so nothing
could be said about two spans of the same element type and different lengths.

**A type is not a value.** `ty` is a separate type from `term` precisely so that
`Span[Nat8, n]` cannot be added to an integer, and so that erasure is structural
rather than a pass to remember: there is no function from `ty` to `term`, so an
index has no path to codegen. `LiquidErasureTest` checks the consequence
empirically by compiling a module with and without annotations and comparing
the emitted CPS bytes.

**Index well-formedness is conservative.** An index must be a non-negative
literal or a variable declared `Nat`; everything else is refused, *including an
unannotated variable*. Guessing there would let `Span[Nat8, x]` through on the
chance that `x` happens to be an integer, and a non-integer extent is not an
extent. Under-claiming leaves an obligation someone can discharge; over-claiming
invents one.

**Two limitations, both now closed — recorded rather than papered over while they were open.**

- ~~An argument that is a recognised sort is a type; anything else is an index
  term.~~ **Resolved.** `Vector[T, n]` and `Vector[n]` are the same token stream
  up to the comma, so the grammar alone cannot separate them — but a *declared*
  type can be recognised from the module's own declarations. The parser is
  therefore given the type names in scope
  (`LiquidCheck.declared_type_names`) and reads a bracketed argument as a type
  when it is a primitive sort **or** a declared type; otherwise an index term.

  Scope-sensitivity is the same discipline as WF1, and it gives the fallback a
  useful meaning: a name not in scope reads as an index, so a typo in a type
  argument is not silently accepted as a type — `ty_wf` then has something to say
  about it.
- ~~An index is currently a literal or a variable~~ — **fixed.** See below.

**The additive level L9 exposed, now implemented.** §2.2's grammar has always
listed `trl-term "+" trl-term`, `trl-term "-" trl-term` and
`trl-term "*" trl-term`, but the parser had **no** arithmetic level:
`parse_term` handled literals, variables, calls, unary minus and `if`, and
nothing folded `+`, `-` or `*`. So `x + 1 == y` did not parse at all — not a
weakness, a failure. L9 surfaced it because an *index* is meant to be a term and a
term could only be a literal or a variable, so `Span[Nat8, n + 1]` was
unwritable.

`parse_term` is now the additive level over `parse_multiplicative`, which is over
`parse_unary_term` (primary, unary minus, `if`). Two properties are pinned by
test because a wrong answer here is *not* a parse error — it is a valid parse of
the wrong obligation, which is the dangerous kind:

- `*` binds tighter than `+`, so `a + b * c` is `a + (b * c)`;
- `+`/`-` are left-associative, so `a - b - c` is `(a - b) - c`.

Unary minus stays a prefix at the tighter level, so `-a + b` and `a - b` are
both unambiguous without a whitespace convention.

This extends the syntax. The current `ty_wf` helper still admits only
nonnegative literals and explicitly `Nat` variables as indices. The existing
erasure test compares CPS bytes for its fixture. Checking indexed annotations
against an actual buffer length at a call site is proposed under L11 in the
[Liquid plan](../PLAN_liquid_types.md#10-bend-2-and-the-next-liquid-index-layer).

There are **no quantifiers** in v1 (`forall`/`exists` are MUST NOT).
`fun-name` **MUST** resolve to a measure (§4.3) or a total-fragment function
(§4.2). Stage L3 checks that for functions which carry a contract themselves;
stage L11a checks it for every function a contract *applies*, by walking that
function's reachable typed closure (`lib/liquid/LiquidIndexClosure.ml`).

### 2.3 Well-formedness (WF)

- **WF1** — every free variable of a contract is a parameter of the
  declaration, the `result` variable, or a module-level constant of total
  fragment type.
- **WF2** — sorts check (§2.1); `result` has the declaration's return sort.
- **WF3** — every function symbol applied is total-fragment-admissible. T1–T4
  are checked at the symbol's definition site (L3); L11a additionally walks the
  symbol's transitive closure, so an *unannotated* helper cannot smuggle a
  loop, a borrow, an `@embed`, a foreign call, a recursive call or an import
  into an index expression. L11a's admitted fragment is narrower than T1–T4 by
  design: single-initialization locals, no re-assignment, and a closed allowlist
  of standard primitives (`trappingAdd`, `trappingSubtract`,
  `trappingMultiply` — `trappingDivide` is excluded because it traps on a zero
  divisor and the fragment has no partial operations). A refusal names the
  rule, the typed call path, and the offending statement's source location.

Index expressions themselves are elaborated by the sorted index language of
`lib/liquid/LiquidIndex.ml` (L11b): names resolve to binder ids (so shadowing
cannot collapse two binders), every term carries its source element width even
though all four widths lower to one Why3 sort, and conversion is limited to a
closed set of syntax-directed rules (`n + 0`, literal addition, `n - 0`,
saturated subtraction, `n mod 1`). Anything beyond them — commutativity, for
instance — is reported as *different* rather than proved, and must be carried
as an explicit equality obligation with checked evidence; a comparison whose
budget runs out is *unknown* and never counts as agreement.

For one pilot wrapper (`PLAN_liquid_types.md` L11c) those indices are checked at
*call sites and branches*, not only inside a declaration. A module declares a
range record (`base`/`off`/`len`), grounded measures that read those slots, and
a `split`; the checker verifies the split's own body (`left.off = offset(w)`,
`left.len = k`, `right.off = offset(w) + k`, `right.len = length(w) - k`, a
common base), then requires every caller to prove the callee's `Requires` by
conversion, literal arithmetic or a fact it already assumes, and hands the
two-span branch the halves' lengths, origins and disjointness. An obligation
the facts do not settle is refused rather than deferred, because the pilot has
no prover: an unknown never justifies a split.
- **WF4** — formulas in `Liquid_Ensures` are over the post-state value only
  via `result` and the parameters (no hidden state; v1 has no state
  refinements).

---

## 3. Surface syntax (normative; the `pragma` seam)

Contracts ride the existing pragma machinery. Real syntax precedent
(`examples/kernel/UnferKernel.aum`):

```austral
pragma Foreign_Import(External_Name => "uk_version");
function kernelVersion(): Int64 is end;
```

`lib/Lexer.mll` lexes `pragma`; `lib/Parser.mly` builds
`make_pragma name args` (`ConcreteNamedArgs`/`ConcretePositionalArgs`);
pragmas are threaded as `pragma list` through `Cst`/`Stages` to
`LFunction … * pragma list`. New pragma forms (stage L2):

| Pragma | Args | Meaning |
|--------|------|---------|
| `Liquid_Requires` | `Contract => "<trl-formula>"` | precondition over params |
| `Liquid_Ensures` | `Contract => "<trl-formula>"` | postcondition over `result` + params |
| `Liquid_Invariant` | `Contract => "<trl-formula>"` | fold/accumulator invariant (§4.4) |
| `Liquid_Measure` | (none) | mark a total-fragment function as a measure (§4.3) |
| `Liquid_Fold` | (none) | mark the designated `fold` combinator (§4.4) |
| `Liquid_Trusted` | `Contract => "<trl-formula>"` | **assumed**, not checked (§7) |
| `Liquid_Family` | `Index => "<element> <index>"` | declare one indexed family's element slot and index sort (§4.5) |
| `Liquid_Indexed` | `Index => "<parameter> <index-name>[, ...]"` | the result index is written over these parameters' index names, which are in scope for the declaration's contracts (§4.5, §4.6) |
| `Liquid_Eq` | `Index => "<lhs> = <rhs>"` | an explicit equality the shared index conversion must decide (§4.6) |
| `Liquid_Assume` | `Index => "<name> = <term>"` | a labelled abbreviation for a non-definitional equality (§4.6) |
| `Liquid_Law` | `Index => "<lhs> = <rhs>"` | one inductive law over the declaration's index binders, checked per constructor branch (§4.7) |
| `Liquid_Rule` | `Index => "<lhs> = <rhs>"` | an additional rewrite rule the law's derivation may apply, stated before use (§4.7) |

Rules:

- Pragmas appear **before** the declaration, after its docstring (grammar:
  `docstringopt pragma* interface_decl_inner` / `body_decl_inner`).
- Contracts **SHOULD** live in the interface (`.aui`) — that is the contract
  surface; body pragmas are for body-local annotations (fold invariants).
- Multiple `Liquid_*` pragmas may combine with each other and with
  `Foreign_Import`; `TypingPass`'s pragma match is extended accordingly (it
  partitions the list: `find_map` for the foreign pragmas, filter for the
  liquid ones, and rejects anything else).
- DSL strings are parsed by `LiquidParse` with span-accurate errors pointing
  into the pragma string.

### 3.1 Interface/body merge (decided at L2)

The interface is the contract surface. `CombiningPass.merge_liquid_pragmas`
combines the two lists when a `.aui` declaration meets its `.aum` definition:

- **A kind declared on both sides must agree exactly.** The contract strings
  must be equal, or the compilation fails with `liquid_contract_mismatch`.
  Equality — rather than "the body implies the interface" — is deliberate:
  L6 infers a semantic implication order for qualifiers, and until then the
  compiler cannot *prove* one contract implies another, so any weaker check
  would be an unsound guess. When L6 lands this is the place to relax it.
- **A kind on only one side is fine.** The interface's contracts survive even
  when the body says nothing; a body may add body-local obligations (a fold
  invariant, say) that the interface does not mention.
- **Marker pragmas** (`Liquid_Measure`, `Liquid_Fold`) carry no contract and
  merge by presence, never compared.
- **Foreign pragmas** (`Foreign_Import`, `Foreign_Export`) come from the body,
  as before: an interface declaration cannot name an external symbol.

The merged list is the body's non-liquid pragmas, followed by the interface's
liquid pragmas in interface order, skipping kinds the body already restated.

Example (interface):

```austral
module UnferKernel is

    """
    Evolve a model. Returns the kernel status code.
    """
    pragma Liquid_Requires(Contract => "0 <= len");
    pragma Liquid_Ensures(Contract => "result >= 0 || result == -code");
    function kernelInit(cfg: Address[Nat8], len: Int64): Int64;

end module;
```

---

## 4. Definitions: contracts, total functions, measures, fold

### 4.1 Function contracts

For `function f(x1: T1, …, xn: Tn): R` with `Liquid_Requires P` and
`Liquid_Ensures Q`:

- the parameter environment at entry is `xi : {ν: Ti | P[xi := ν]}`;
- every `return e` **MUST** check `e : {ν: R | Q[result := ν]}` (§5.10);
- call sites instantiate `P`/`Q` by capture-avoiding substitution of actuals
  for formals (§5.6).

A function with no `Liquid_Ensures` gets `Q = true` (the trivial contract);
under `[verify] liquid = "required"` every refinement-relevant function
**MUST** carry a non-trivial `ensures` (policy choice; configurable).

### 4.2 Total refinement functions

A refinement-level function is any function whose body passes T1–T5. Its
**definition** may be used two ways:

1. *Opinionated*: its contract is used at call sites (§5.6).
2. *Logical*: it appears inside TRL terms (measures, §4.3) — then its
   body is emitted as a Why3 `function` definition (Cycle A, §8.3).

Because T1 forbids call cycles and T2 restricts iteration to `fold`, every
such function denotes a total computation; its Why3 translation is a
**conservative definitional extension** (no well-foundedness proof required
beyond the structural `fold` translation, §8.3).

### 4.3 Measures

A function marked `pragma Liquid_Measure` **MUST**:
- have sort-correct signature ending in `Int`/`Nat`/`Bool`/`Real`/`Prob`;
- be a total refinement function (T1–T5);
- be **purely structural**: defined by `fold` over a list, by record/union
  projection, by primitive operations, or by calls to other measures.

Measures are emitted as Why3 `function`s. At every `case` arm on a
constructor `C`, the VC carries the constructor's **unfolding equations** as
explicit hypotheses (e.g. for `length` on `Cons(h, t)`:
`length(Cons(h,t)) == 1 + length(t)`), so provers never rely on recursive
unfolding heuristics.

Trusted measures (`Liquid_Trusted` with an equation contract, e.g. a buffer
length recovered via `@embed`) are axiomatized instead of defined; the
attestation (stage L8) counts them.

### 4.4 The `fold` combinator

One declaration per module (typically from the total-subset prelude) is
marked `pragma Liquid_Fold`. Its shape follows the `CoreIR::Fold` reduction
order (`Fold(f, init, cons(h,t)) → App(App(f, h), Fold(f, init, t))`):

```austral
pragma Liquid_Fold;
generic [A: Type, E: Type]
function fold(f: (E, A) -> A, init: A, xs: List[E]): A is … end;
```

The step function takes **element first, accumulator second**. Typing rule in
§5.9.

**Status (2026-10-25).** The signature above is written with an arrow, and
the arrow is still not surface syntax: `Cst.typespec` is a named type, a read
borrow, a write borrow, a span or a span write, and `Parser.mly`'s `typespec`
rule adds no arrow. A function *value* is nevertheless writable, because
`Fn[...]` **is** a named type — `TypeParser` turns `Fn[E, A, A]` into
`FnPtr` — and a named function used in argument position denotes one (it
becomes a `TFunVar`). So §4.4's shape is expressible, and what the
implementation designates is:

- `pragma Liquid_Fold;` on a declaration: the marker is live. It is parsed
  (`CstUtil` requires no arguments), merges by presence across interface and
  body (`CombiningPass`), and is honoured by the measure pass
  (`LiquidSubset.is_fold_marked`) — a marked declaration is ranked as a fold
  whatever it is called, which is what makes the pragma more than a comment.
- A fold whose step is passed as a **named** function of element then
  accumulator:

  ```austral
  pragma Liquid_Fold;
  function fold2(f: Fn[E, A, A], init: A, xs: List[E]): A is … end;
  ```

  called as `fold2(step, init, xs)`. `List[E]` as a *built-in* is still not
  surface syntax (list-shaped types are user types); §5.9's premises do not
  depend on the shape of the element type.

With that shape, §5.9 states all three of its halves — see §5.9's
implementation status.

---

### 4.5 Indexed families (L12.1)

One immutable positive family may be declared explicitly, and the length of a
value of that family checked at its constructors and its call sites.

- `pragma Liquid_Family(Index => "<element> <index>")` on the family's
  **measure**. The measure's one parameter is a union of that name; the union
  has exactly one constructor with no recursive field and one with one
  element slot of the declared primitive width plus one or more slots of the
  family's own type. The measure **MUST** be a `case` on its parameter whose
  base arm returns `0` and whose step arm returns
  `1 + <sum of measure(slot) over every recursive slot>`, in either
  association: `1 + measure(tail)` for a one-slot family, or
  `1 + (measure(left) + measure(right))` for a binary one. A measure that
  reads only some of the recursive slots is refused. `<index>` is `Nat`; it is
  the only index sort this fragment reads.
- `pragma Liquid_Indexed(Index => "<parameter> <index-name>")` on a function.
  The declaration's result has the same family type as `<parameter>`, and
  `<index-name>` is the binder its `Requires`/`Ensures` use for that index:

  ```austral
  pragma Liquid_Indexed(Index => "xs n");
  pragma Liquid_Requires(Contract => "xs : List[n]");
  pragma Liquid_Ensures(Contract => "result : List[n]");
  ```

  The name is in scope for WF1 at that declaration and nowhere else.

Checking (`LiquidFamily`):

- annotations are parsed by `LiquidParse` and elaborated by
  `LiquidIndex.contract_term`; the family table is the closed builtin list
  plus the module's declared family, so the arity of `List[n]` is checked;
- the `case` scrutinee resolves to the declared parameter (through the
  temporaries typing introduces), the base arm refines the index to `0`, and
  the step arm binds every recursive binder to its own fresh index `m1, …`
  with the fact `n = 1 + (m1 + …)`;
- a self-call **MUST** pass one of those binders; a rebound or rebuilt
  argument is refused, and every `return` is compared with the declared index
  by `LiquidIndex.convert`;
- branch facts live only inside their arm. A later check that would need one
  is refused as outside its scope, naming the branch.

Refused: a wrong element width for the declared family, a wrong index arity,
annotation terms that are out of scope (a constructor binder at declaration
level is the branch case), and any index the fragment cannot read. Unknown is
a refusal, never an acceptance. The pragmas are annotations: they change no
runtime behaviour and erase to identical code.

### 4.6 Dependent application and explicit equalities (L12.2)

- **Several index binders.** `Liquid_Indexed` may name one pair per family
  parameter (`"xs n, ys m"`). The declaration's
  `Ensures "result : <family>[<term>]"` is its result index and may mention
  any of them; a call site substitutes each actual's index for the binder at
  that parameter's position. The substitution is over resolved binder ids,
  allocated once per module, so a caller-side local with the same name is a
  different binder and cannot be captured.
- **Checked equality.** `Liquid_Eq(Index => "<lhs> = <rhs>")` states an
  equality that the shared `LiquidIndex` conversion must decide. A
  definitional pair (`n + 0 = n`) is accepted in either orientation because
  conversion is symmetric; a pair that needs symbolic arithmetic
  (`n + 1 = 1 + n`) is refused — a fix for symbolic arithmetic is a proof
  rule or a lemma, not a definitional equality.
- **Assumed equality.** `Liquid_Assume(Index => "<name> = <term>")` is a
  non-definitional equality written as an abbreviation. The name is a fresh
  index binder, replaced by the term in the declaration's result index and
  **only** in that direction; the evidence records it as trusted
  (`assume: <fn> <name> = <term> [trusted: unfolds in the result index]`).
  An abbreviation the result index does not mention is refused, so a stated
  equality always changes something.
- **Refused.** An equality that is not definitional; an assumption written
  with the term on the left (no orientation this checker reads); an equality
  with no motive (no `Liquid_Indexed` binder); a term naming a value
  parameter (an index cannot capture a runtime value — the ghost read of a
  value that may have moved); and any index naming a constructor binder
  (branch evidence outside its `case`).

None of these pragmas is a proof argument, so the runtime calling convention
is unchanged, and the forms erase: the fixture set compares the emitted CPS
bytes with and without them.

### 4.7 An inductive law at source level (L12.3)

- **The statement.** `Liquid_Law(Index => "<lhs> = <rhs>")` states one law
  over a declaration's `Liquid_Indexed` binders. It must mention the binder the
  declaration's `case` inducts on, and it must not be a definitional equality:
  one of those has nothing to prove and is §4.6's `Liquid_Eq`.
- **Per-branch obligations.** The law is checked **separately in each
  constructor branch** of the `case` on the inducted parameter. The branch's own
  fact (`n = 0`, `n = 1 + t`, `n = 1 + (l + r)`) instantiates it, so the
  obligation is the law at that constructor's index.
- **The induction hypothesis.** The branch's structural self-call states the
  law at the subterm's index (`n := t`). A constructor with several recursive
  slots states one hypothesis per slot, labelled `IH` for a single slot and
  `IH:<slot>` otherwise. A step branch with no self-call has no hypothesis and
  is refused; a step branch that closes without using any of its stated
  hypotheses is refused too, so the induction is load-bearing rather than
  decorative. The requirement is per branch, not per slot: a binary tree's
  derivation may need only one subtree's hypothesis, and the evidence records
  every hypothesis the branch states. The conversion explains why: the step
  fact is right-nested (`n = 1 + (l + r)`), so a hypothesis matches as a
  subterm only where its slot index heads a suffix of that sum; the last
  slot's does, and an earlier one would need a reassociation that
  `LiquidIndex.normalize` immediately undoes. Requiring every stated
  hypothesis to be used would refuse a valid tree proof. L11e reads the self-call at the
  *inducted parameter's* position, so a two-argument dependent definition
  (`app(xs, ys)`) recurses on `tail` while carrying the second argument
  through.
- **Stated rules.** `Liquid_Rule(Index => "<lhs> = <rhs>")` is a rewrite rule,
  schematic over its own variables and oriented left-to-right (the checker may
  also apply it backwards when a forward step would not close, and records
  which direction it used). A rule the definitional conversion already decides
  is a decoration and is refused; so is a rule no branch applies. The
  derivation tries the hypothesis and the stated rules in turn: forward on both
  sides before backward, never revisiting a goal, and it stops when the two
  sides convert.
- **Cited rules.** A rule is an instance of a theorem of the audited Peano
  theory `mm0/pairing/full2.mm0` — the artifact `mm0-c` re-checks — when its two
  sides match that theorem's, schematic variables and either orientation
  included. The evidence then reads `[cited
  mm0/pairing/full2.mm0#<theorem>, <n> use]` instead of `[stated, <n> use]`, so
  a reader can tell which steps rest on arithmetic the theory proved and which
  rest on the declaration's own assertion. A rule that matches no theorem is
  still legal and stays labelled `stated`. `scripts/check-index-law-citations`
  holds the citation table to the artifact (the theorem exists, is `pub`, and
  carries the statement the table writes), so a citation cannot drift onto a
  neighbour.
- **The derivation.** The evidence records each branch's goal, its
  hypotheses (one per recursive slot), and every step with its before/after
  terms; the checker re-applies the whole derivation from the recorded goal
  before it accepts, so the record is a proof rather than a transcript.
- **Refused.** A law the branches cannot close, a definitional law, a law about
  a binder the induction does not move, a step case with no self-call, a step
  case that ignores its hypothesis, an unused rule, and a law or rule on a
  declaration with no `Liquid_Indexed` binder.

No `Liquid_Law` or `Liquid_Rule` is an argument, so the calling convention is
unchanged, and the forms erase: the fixture set compares the emitted CPS bytes
with and without them.

## 5. The liquid judgment (normative)

### 5.1 Judgments

- `Γ ⊢ e : {ν: T | Q}` — expression: if `e` evaluates to `v`, then `Q[ν := v]`.
- `Γ ⊢ s ▷ Q` — statement: if `s` completes *normally* (falls through), then
  `Q` holds. (Austral is statement-oriented; `return` exits — §5.10.)
- `Γ ⊢ {ν:T|p} <: {ν:T|q}` — subtyping; emits the VC `Γ ∧ p ⇒ q` (with `ν`
  fresh).
- `Γ ⊢ ok` — pure side-condition (overflow, WF); emits a VC over Γ.

### 5.2 Environments

Γ maps variables to refinement types and accumulates path facts. Because of
linearity, every binder is consumed exactly once — refinements are *ghost
facts* and may persist in Γ after consumption (e.g. `freed(m)` after
`freeModel(m)` in v2; v1 keeps facts about immutable values only, T5).
Weakening holds: facts are never dropped except by the borrow rule (§5.8).

### 5.3 Literals, variables, primitives

```
(LIT)  ─────────────────────────────────────────  Γ ⊢ lit : {ν: T | ν == lit}

(VAR)  x : {ν: T | p} ∈ Γ ──────────────────────  Γ ⊢ x : {ν: T | p}

(PRIM) Γ ⊢ ei : {ν: Ti | pi}   Γ ⊢ range(op(e…)) ok
       ─────────────────────────────────────────
       Γ ⊢ op(e1,…,en) : {ν: T | ν == op(e1,…,en)}
```

`range` obligations are §6. Primitive comparisons yield
`{ν: Bool | ν == (e1 < e2)}`.

### 5.4 Let / destructure

```
(LET)  Γ ⊢ e : {ν: T | Q}    Γ, x: {ν: T | Q} ⊢ s ▷ R
       ─────────────────────────────────────────────────  Γ ⊢ let x: T := e; s ▷ R
```

`TDestructure` binds each pattern variable with the constructor's measure
equations folded into its refinement (§4.3).

### 5.5 Conditionals

```
(IF)   Γ, [[c]] ⊢ s1 ▷ Q      Γ, ![[c]] ⊢ s2 ▷ Q
       ──────────────────────────────────────────  Γ ⊢ if c then s1 else s2 ▷ Q
```

`[[c]]` is the TRL translation of the Boolean expression `c`. The
expression-form `TIfExpression` gets the analogous join:
`{ν: T | (c ⇒ Q1) && (!c ⇒ Q2)}`.

### 5.6 Application (user functions)

For `f` with contract `(P, Qf)`, actuals `a1…an`, and fresh `r`:

```
(APP)  Γ ⊢ P[a̅/x̅] ok                    -- caller proves precondition
       Γ ⊢ ai : {ν: Ti | true}
       ──────────────────────────────────────────────────────
       Γ ⊢ f(a1…an) : {ν: R | Qf[result := ν][a̅/x̅]}
```

The precondition obligation is discharged as `Γ ⇒ P[a̅/x̅]`; the result
refinement substitutes actuals for formals (syntactic; inlined as TRL terms —
termination is guaranteed by T1 at the *definition* level, and substitution
of terms never introduces recursion into the logic).

Method calls (`TMethodCall`/`TVarMethodCall`) follow the instance method's
contract; **v1 SHOULD** treat unrefined typeclass methods as `true`/`true`.

### 5.7 Case / match

```
(CASE)  for each arm C(p̅) ⇒ s:   Γ, ctor-facts(C, p̅), [[p̅]] ⊢ s ▷ Q
        ─────────────────────────────────────────────────────────────  Γ ⊢ case e of … ▷ Q
```

`ctor-facts(C, p̅)` are the measure unfolding equations of `C` (§4.3) plus
the scrutinee equation `e == C(p̅)`. Exhaustiveness is Austral's own
(`TCase` on unions is checked upstream); refinements never weaken it.

### 5.8 Borrows

- Read borrow (`TBorrow`, read mode): refinement facts about the borrowed
  variable persist through the body (v1: values are immutable within).
- Mutable borrow: the borrowed variable's non-`true` refinements are
  **invalidated** inside the body and after (conservative); facts about other
  variables persist. v2 may restore them via frame conditions.

### 5.9 Fold (the invariant rule)

With `fold` per §4.4 and invariant `I(a)` from `Liquid_Invariant` (or
inferred, §9):

```
(FOLD) Γ ⊢ init : {ν: A | I(ν)}
       Γ ⊢ f     : (e: {ν: E | true}, a: {ν: A | I(ν)}) -> {ν: A | I(ν)}
       Γ ⊢ xs    : {ν: List[E] | true}
       ─────────────────────────────────────────────────────────────────
       Γ ⊢ fold(f, init, xs) : {ν: A | I(ν)}
```

Side facts: the step's postcondition **MUST** imply `I` (VC:
`I(a) ⇒ I(f(e,a))`); the result additionally carries measure facts, e.g.
`length(result) == length(xs)` when `A` is a list. Optional length-decrease
refinements (`len` on nested folds) are v2.

**Implementation status (2026-10-25).** All three halves of the rule are
emitted as goals:

- the *result* half: a `Liquid_Invariant` produces
  `Γ ∧ Requires ∧ (result = e) ⇒ I(result)`, tagged `§5.9 FOLD (result half)`
  in the `.mlw` — `e` being the expression the body returns, so the goal is
  §5.10's subtyping judgment (`I` over the actual value) rather than a demand
  that *every* value satisfy `I`. When `e` cannot be rendered (a branching
  body, an actual that `term_of` skips), the goal falls back to the un-linked
  `Γ ∧ Requires ⇒ I(result)` shape: emitted, and honestly unprovable, rather
  than dropped;
- the *init* half, at each call of the §4.4 combinator: `Γ ∧ Requires ⇒ I(init)`,
  tagged `§5.9 FOLD (init half)` — the actual seed substituted for `result`;
- the *step* half, at the same call site: `Γ ∧ Requires ⇒ I(a) ⇒ I(f(e, a))`,
  tagged `§5.9 FOLD (step half)` — `e` and `a` bound by the goal itself as
  `__elem`/`__acc` (nothing in the source introduces them), and `f` the named
  step actual, applied flat (`step (__elem) (__acc)`).

Gates, all in the under-claiming direction (a skipped premise is a missing
obligation, never a wrong one): the combinator must be the `pragma Liquid_Fold`
declaration of arity 3, called with three actuals; the step actual must
resolve to a *named* function (`TFunVar`, or a local bound to one — the
call-site environment carries `let s := step` — through a transparent
`TCast`) that carries an `Ensures` and two parameters — that `Ensures` is the
theory `f` the goal applies, so without one there is no `f` to appeal to — and
every substituted formula must be free only of the caller's parameters plus
the goal's own binders, or it is not emitted. A step that arrives as a
*parameter* of the caller is **deferred, not dropped**: the premise follows
the parameter along the call graph — through wrappers, to a fixpoint — and is
emitted at each call site whose actual is concrete (a named function, or a
local bound to one), stated in *that* caller's Γ (`pending_steps`). A step
through a record field, or one supplied only by uncontracted code, still
contributes no premise.

All of it discharges: `why3 prove -P z3` over the pinned golden
`lib/liquid/golden/vc-fold-premises.mlw` reports **Valid** for every goal —
result, init and step, at both the direct and the local-bound call site —
and `scripts/verify-invariants` gates exactly that (all-Valid under z3), so
an over-strong premise fails the suite even though it parses.

**Invariant rule of thumb**: `I` is exactly the qualifier vocabulary
instantiated over the accumulator type — the reason `fold` needs no
termination metric is that the fold itself is structural (T2).

### 5.10 Return; statements without postconditions

```
(RET)  Γ ⊢ e : {ν: R | Q}      (subtyping against the declared ensures)
```

Every exit path **MUST** satisfy the declared `ensures`; `check_ends_in_return`
already guarantees there is no fall-off-end. `TSkip`, `TDiscarding`, `TWhile`,
`TFor`, `TEmbed`, `TDeref`, `TSizeOf`, `TFptrCall`:
- `TSkip`/`TDiscarding e`: `Q = true` (plus e's own obligations).
- `TWhile`/`TFor`: **outside the fragment** (T2) — under `required`, reject;
  otherwise unchecked (no facts in, `true` out).
- `TEmbed`: opaque. Result refinement `true` unless the binding is covered by
  a `Liquid_Trusted` contract.
- `TFptrCall`: like a foreign call without contract: `true`/`true`
  (error under `required`).
- `TCast`: `{ν: T' | range(T', ν)}` (§6), preserving source facts when
  widening is provable.

### 5.11 Foreign calls

For `TForeignFunction` with `Liquid_Requires P` / `Liquid_Ensures Q`:
call sites behave as (APP) with `P`/`Q`. Without contracts: `P = Q = true`;
under `required`, any call to a `uk_*`/`uz_*` symbol **MUST** have a
contract. The contract is the *only* fact about the C ABI — soundness depends
on it matching the kernel (see §11 TCB; contracts for `UnferKernel.aui` are
written against `unfer_ffi` in stage L7).

---

## 6. Overflow discipline (normative)

TRL models machine ints as mathematical ints (Why3 `int`). Every machine-int
operation `e` generates a **range obligation** `Γ ⊢ min(T) ≤ e ≤ max(T) ok`
for its result sort `T`. Concretely, for `Int64`:

- literals **MUST** be in `[-2^62, 2^62)` (the native-OCaml-int extraction
  precedent of `unfer_ocaml.drv`);
- `+`, `-`, `*` each emit `result`-range VCs;
- comparisons and `==` operate on mathematical values (no wraparound
  semantics);
- casts emit the target range (§5.10).

Rationale (plan §1.4): alt-ergo discharges linear integer arithmetic well;
bitvectors are the documented fallback (`bv63` theory) if obligation noise
becomes unmanageable. Reals: `Prob` bounds are hypotheses at ABI boundaries;
`*` on `Real` is restricted to measures (non-linear real arithmetic is
prover-dependent; keep products rare).

**Implementation status (2026-10-25).** `+`, `-` and `*` emit the range VC,
for operations in a refinement-level body:

```
g_… — §6 RANGE (the result stays inside its machine type's range)
forall n: int. ((n >= 1 /\ (min <= n /\ max >= n))) -> (min <= n - 1 /\ max >= n - 1)
```

Three pieces make that statement *provable* rather than merely emitted:

- **The sort environment.** `LiquidInfer.env_of_function` reads each
  variable's type off the typed AST, `int_bounds_of_ty` turns `Integer
  (signedness, width)` into exact bounds, and `LiquidInfer.sort_of_ty` gives
  the TRL sort for the rest. A width the host ABI decides (`WidthByteSize`,
  `WidthIndex`) yields `None` — no bound, no obligation.
- **The type facts.** `LiquidInfer.range_facts` adds `min ≤ x ∧ x ≤ max` to the
  antecedent for every integer parameter. Without them `n - 1` is unprovable
  for every `n`; with them the obligation says what §6 means: *the operation*,
  not the operand, must stay in range. A goal may assume what the type checker
  already promised, so this can only make an obligation easier to prove.
- **The rendering.** The operation is a `Austral.Pervasive` intrinsic
  (`trappingAdd`/`trappingSubtract`/`trappingMultiply`), resolved to a TRL
  term by `LiquidInfer.arithmetic_term` through the same borrow/temporary
  environment §5.6 uses.

Deliberately not emitted yet, each with its reason:

- **Casts** (the rule above). Every argument carries a `TCast`, so the naive
  reading emits one VC per call argument; the useful case is a *narrowing*
  cast, which needs the operand type compared against the target first.
- **Literals.** A literal outside range is rejected by the type checker's own
  well-formedness; restating it as a VC would emit a goal that can only fail
  on a program that never compiled.
- **`/`.** TRL has no division term, and machine division truncates —
  rendering it as a mathematical division would be a different claim rather
  than a translation.

---

## 7. Trusted contracts (`Liquid_Trusted`) (normative)

`Liquid_Trusted` **assumes** a contract without checking it. It is the escape
hatch for `@embed` glue and C-ABI facts the fragment cannot express (T4).
Rules:

- A trusted contract **MUST** be flagged in the module's attestation (stage
  L8: count + names in `liquid.ok`), and **SHOULD** carry a comment naming
  its external justification (e.g. the `unfer_ffi` function it mirrors).
- Trusted contracts are **not** transitive soundness: they enter the TCB
  (§11).
- Refinement-level code (T1–T5) **MUST NOT** use `Liquid_Trusted` results in
  measure *definitions* that are emitted as Why3 functions unless the measure
  itself is marked trusted (§4.3).

---

## 8. VC generation and Why3 encoding

### 8.1 One `.mlw` per module

`LiquidConstraints` collects obligations; `LiquidWhy3` emits a single module
`Liquid_<ModuleName>.mlw` containing:

- the TRL prelude (`int.Int`, `real.Real`, `list` theory, `unfer_ocaml.drv`
  mapping — native ints, the driver reused instead of adding a `liquid.drv`);
- measure definitions and total-function definitions (Cycle A, §8.3);
- one `goal g_<span-hash>` per obligation, named by the Austral source span
  of the construct that generated it (blame mapping, stage L5).

Sketch:

```why3
module Liquid_DemoHosted
  use int.Int
  use list.List
  use list.Length

  function length_int (l: list int) : int = ...
  goal g_demo_aum_42_7 :
    forall xs: list int. length_int xs >= 0
end
```

### 8.2 Discharge

Every goal body is translated from TRL surface spelling to Why3 surface
spelling first (`==`→`=`, `!=`→`<>`, `&&`→`/\`, `||`→`\/`, `!`→`not`,
`==>`→`->`) — `LiquidConstraints.why3_ops`. Without it a contract using any of
those parses in Why3 (as an infix symbol) and then fails the type checker with
`unbound function or predicate symbol`, which exits 1 and is indistinguishable
from a prover refusal at the driver's end. The `--type-only` gate in
`scripts/verify-invariants` covers this class without needing a prover.

`why3 prove -P alt-ergo Liquid_<M>.mlw` runs as a **subprocess**
(`WHY3_CLI` override, then PATH — the Cadabra2 engine-missing pattern).
Verdicts map back through `g_<span-hash>` to Austral spans; any `Unknown` or
`Timeout` is a failure (no "probably fine"). Absent engine: structured
warning + skip, or hard error under `liquid = "required"`.

### 8.3 Cycle A — total Austral extends Why3

TRL definitions are emitted as Why3 `function`s. The **only** recursive
definitions generated are the translations of `fold` uses — structural
recursion over the list argument, justified by T2 (the fold terminates). No
other definition is recursive (T1), so the emitted theory is a conservative
defitional extension of the prelude. This is what allows the subset to extend
Why3's environment (measures, lemmas, grant-lattice predicates) and, via
`why3 extract -D unfer_ocaml.drv`, to extend the checker itself (Cycle B) — see
`PLAN_liquid_types.md` §3.

### 8.4 Golden pinning

Generated `.mlw` files are pinned under `lib/liquid/golden/` and byte-diffed
in CI (the `authorize_gate.mlw` discipline of WHYML_CYCLE). Extraction output
is pinned the same way when Cycle B is exercised.

### 8.5 UL2 — the `TRL-U` sort obligations, and the decided Gram certificate

`PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`'s `TRL-U` section adds four sorts whose
obligations are stated in integer arithmetic, because Why3 has no rational
sort: `Rat` (`carrier_ok num den` — A1's carrier, `den > 0` and
`|num| < 2⁶²·den`), `Enclosure` (`enclosure_ok` — an ordered pair, i.e. two
positive denominators and `lo ≤ hi`), `ProbVec` (one identity: every numerator
nonnegative and their sum equal to the common denominator) and
`GramCert[m, R]` (`psd` over the `decideGram` pivots, plus `rank ≤ R`).

`LiquidConstraints.trl_u_goals` renders those four and `trl_u_mlw` emits them in
a module that declares the two predicates and the four interval lemmas — the
theory `prob_kernel::whyml::trl_u_emit` fixes. The bodies are byte-identical to
that leg's rendering: `lib/liquid/golden/trl-u-goals.txt` **is** the Rust
emission (`cargo run -p prob_kernel --example trl_u_goals`, re-pinned only by
`scripts/regen-goal-golden trl_u`), and `test/LiquidVCTest.ml` compares the two
goal for goal.

The `Gram` arm is not a transcription. `lib/liquid/GramDecide.ml` decides the
matrix locally — exact `ℚ`, LDLᵀ, the same order of checks and the same
refusal texts as `usmk::decide_gram` (empty / non-square / non-symmetric /
`NotPsd` at an index / `RankExceeded`) — and only the witness it derived is
stated, so the emitter cannot emit a `psd` goal about a matrix that is not PSD.
Two deliberate departures from the plan's wording, both stated:

- **Not an extraction.** `lib/why3_plugin/unfer_ocaml.drv` maps Why3 `int` to a
  native OCaml `int`; `decideGram`'s internals are products of three carrier
  entries, and the Rust leg stays sound only because every operation is
  `checked_*`. Extracted into native `int` those products wrap silently, and a
  wrapped intermediate is a *wrong decision* rather than an error. `GramDecide`
  uses `Z` (already an `austral_liquid` dependency) and re-checks the A1 carrier
  explicitly, so it refuses the same matrices the Rust leg refuses instead of
  deciding them at another scale.
- **Not behind a `Compiler_plugin` ref.** The decider is an emitter component of
  the same library as the goals it feeds; `austral_core` cannot depend on
  `austral_liquid` (nor on Zarith), so a plugin hook would have had to erase the
  rational type at the seam. The seam is for passes, and this is not one.

---

## 9. Inference (non-normative sketch; stage L6)

- **Qualifier vocabulary**: templates over Γ's variables and measures
  (e.g. `0 <= x`, `x <= y`, `result >= x`, `length(xs) == …`), plus user
  qualifiers via `[verify] qualifiers = [...]` in `module.toml`.
- **Algorithm**: generate Horn constraints (L4) and run Houdini-style
  elimination — start with all candidate qualifiers per binder, drop those
  falsified by counterexamples, iterate to a fixed point. No recursion in the
  fragment ⇒ the fixed point is over a finite lattice of qualifier sets and
  converges without widening.
- **Fold invariants** (§5.9) are qualifiers over the accumulator type; the
  `Liquid_Invariant` pragma overrides inference when present.
- **Default measures**: `length` on lists, field projections on records, and
  `Prob` bounds on the kernel's probability surface.

---

## 10. Erasure semantics (normative)

- Refinement content exists only in `pragma` payloads and measure/function
  declarations; nothing refinement-derived reaches `Mtast`, the CPS IR, or
  the JIT.
- Erasure point: after the liquid pass on `Tast`, the existing body-extraction
  and monomorphization pipeline runs unchanged (`pragma list` is already
  ignored by `Compiler_cps.ml`/`CpsGen`).
- **Guarantee (proof-by-test, stage L9)**: `--emit-cps` output is
  byte-identical for a module compiled with and without refinement
  annotations.

---

## 11. Soundness sketch and TCB (non-normative)

Soundness claim: if the liquid pass accepts a module **and its obligations are
discharged** (`liquid = "required"` with the prover armed), then at every call
inside the fragment the actual arguments satisfy the callee's `requires`, and
every return value satisfies the declared `ensures` and `invariant`, *relative
to* the trusted contracts and to the assumptions listed below.

What the emitted VC set does **not** cover, stated so the claim cannot be read
as broader than it is:

- **Range obligations (§6)** — emitted for `+`, `-` and `*` in
  refinement-level bodies (§6's implementation status says what that covers
  and what it does not). **Casts** do not emit their target range, and
  `WidthByteSize`/`WidthIndex` operations are skipped: no bound, no
  obligation. TRL's integers are mathematical throughout.
- **Fold step conditions (§5.9)** — discharged where the step is *concrete*:
  a named function (through a cast, through a local) at the fold's own call
  site, or — when the step is a caller parameter — at the call sites that
  supply the function, propagated along the call graph. A step through a
  record field, or one supplied only by uncontracted code, still contributes
  no premise — only the result half is a goal for it.
- **Call sites outside the fragment** — only bodies that are themselves
  refinement-level are walked; an uncontracted function calling a contracted
  one is unchecked, by definition of the fragment.
- **Call sites whose actuals the term bridge cannot render** (`LiquidInfer.term_of`
  covers literals, variables, temporaries bound by `TLetTmp`, read-borrow
  renames (so `r.X` resolves to its parameter), casts, `+`/`-`/`*` over
  `Austral.Pervasive` intrinsics, record/union **projections** (`__slot_X(r)`)
  and array/span indexing (`__index`) — each of the last two declared as an
  uninterpreted symbol in the `.mlw`, or Why3 exits 1 on an unbound symbol and
  that exit reads as a refusal) — skipped rather than approximated, and visible
  as a missing goal rather than a false pass. Still in the skipped set:
  **division** (no TRL term), **comparisons in term position** (`f(a < b)`
  would need a `predicate` symbol, so it is refused rather than rendered in a
  spelling Why3 rejects), and **unions/records passed as whole values through
  a local** (only parameters and resolved temporaries are in scope).
- **Projection contracts** — `__slot_X(r)` can appear in a *goal*, but TRL has
  no projection syntax, so a `Requires` cannot yet say `r.X >= 0`. The
  obligation is therefore emitted and may fail until the parser grows the
  syntax; that is the direction a real obligation should take, not a reason to
  drop it.
- **Measure unfolding (§4.3)** — measures are emitted as functions plus
  contract axioms, not as per-constructor equations.

TCB: Why3 + alt-ergo + the Why3 extractor; `LiquidConstraints`/`LiquidWhy3`/
`TotalityCheck` (the VC generator is trusted — mitigated by golden pinning
and differential testing); every `Liquid_Trusted` contract (§7); the C ABI
correspondence of foreign contracts. Not in the TCB: the JIT, the CPS
lowering, `module.rs`/`modhost` (they consume the attestation, not the
proofs). Optional cross-check of hard lemmas via Lean4
(`prob_kernel::verify`, unfer S29) — Cycle-adjacent, later.

---

## 12. Non-goals (v1) / v2 pointers

- Quantifiers in contracts (`forall` over lists) — v2 (measure-based
  workarounds first).
- State refinements and linear ghost state (`alive`/`freed` on `Model`) —
  v2 (§5.8 frame conditions first).
- Dependent index types (`Span[Nat8, n]`, `Vector[T, n]`) — Cycle C, stage
  L9; indices are TRL terms (totality ⇒ typechecking normalizes).
- Bitvector overflow modeling — fallback per §6.
- `while`/`for` invariants — out of scope (the fragment is the point).

---

## 13. Conformance checklist

vs. `validate.rs` (logos):

| validate.rs | This spec |
|-------------|-----------|
| `check_cycles` (no call cycles) | T1, stage L3 `TotalityCheck` |
| `Fold` only iteration; no `while`/self-ref `Let` | T2, §4.4 |
| `Pattern::Tag` structural patterns | **T3, by construction at `Tast`** — `typed_when` carries a constructor tag and binders and has no guard field, so a guarded or non-constructor `case` arm cannot exist by the time the gate runs (`TypingPass` rejects non-exhaustive matches first) |
| exactly-once use / `clone` / `drop` | already enforced by `check_module_linearity`; liquid never weakens it |
| refined bindings are immutable (T5) | **`TypingPass` first** — assigning to a parameter and mutably borrowing one are both rejected (`TypeErrors.cannot_assign_to_parameter`, `TypeErrors.cannot_borrow_param_mutably`); **`TotalityCheck` second** — it re-states T5 over contract-named parameters, so a loosening upstream fails as a T5 diagnostic rather than as an unsound goal |
| errors at the violating node | span-accurate diagnostics via `LiquidParse`/blame mapping (goal→span mapping still blocked on spans in `Tast`; goals are named from the contract or call site they denote plus the judgment kind — never the declaration id, which is a global parse counter: adding a builtin shifted it and renamed every goal, churning all five pinned goldens on 2026-11-26. `to_mlw` refuses two goals sharing a name) |

vs. stages (`PLAN_liquid_types.md`):

| Spec section | Stage |
|--------------|-------|
| this document | L0 |
| §3 surface syntax | L2 |
| §1 totality gate | L3 |
| §5 judgment, §8.1 VC gen | L4 |
| §8.2 discharge, blame | L5 |
| §9 inference | L6 |
| §5.11, §7 foreign contracts | L7 |
| §7 attestation counts | L8 |
| §10 erasure guarantee | L9 |
| §8.3 Cycles A/B | L10 |
