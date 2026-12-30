# Native Egison pattern matching for AustralVM

**Status — v1 complete (E0–E6 met, 2026-12-15; v1 follow-ups completed 2026-12-19); E7 complete (2026-12-22: E7.1, E7.2 and E7.3 met; E7.1 has a module-level admission gate and a push-gated rewritten-mode run, E7.3 met by audit).** Deliver an importable Austral library for Egison-style matching against data that can be decomposed in several ways. A caller supplies a matcher, a pattern and a search strategy, and can consume one result, a prefix or the whole stream. The performance reference is **Sweet Egison 0.1.2.1, GHC 9.10.3, `-O2`**. Competitive performance is a release criterion to measure.

- **Shipped core (`E1`–`E4`):** `E1` to `E4` are implemented and green (`scripts/egison-bench --check` reproduces all 34 frozen checksums, `scripts/egison-conformance` agrees with its oracle and its pinned counts, `scripts/mathed-replay` replays the five editor goldens).
- **Performance parity (`E5` met, 2026-12-15, tree `f3beda47d`):** `E5` is met on tree `f3beda47d` with `scripts/egison-reference` pinning both sides to CPU 0 as the plan's "one pinned reference CPU" requires (`docs/data/egison/2026-12-15-reference-4.tsv`, 20 paired samples): overall **0.27x** (95% [0.27, 0.28]), inside the 1.25 target, and **25 of 25** measured cases within the 2.0x per-case bound — worst `first_hit_end`/`no_hit` 1.66x, `set_stream_prefix_50` 1.50x and `perm2_200` 1.10x, with `fock_normal_order` 0.83x. Earlier unpinned runs on this host (`2026-12-15-reference.tsv` 0.52x, `-2.tsv` 0.41x, `-3.tsv` 0.44x) put the two small cases over the bound because the JIT client/server pipe round trip alternated between a ~6 µs same-core switch and a ~35 µs cross-core wake-up; the harness now pins, and the transport stays inside the timer. The Fock normal ordering's own work fell from 25.4 to 6.7 µs (`examples/egison/README.md` keeps the per-change record). `## Optimizer work the measurements justify` replaces a general list of GHC-style passes with the ones this tree can actually carry.
- **Measured pass (`E6` met, 2026-12-15):** `E6` is met by the opt-in `--egison-specialize` pass (off by default): it specializes the generated rule modules' trivial field accessors at their call sites. Both modes agree on the whole E2/E3 conformance corpus and the 34 frozen checksums, the hardware gate (`HardwareBoundsGate.ml`) admits the rule and consumer modules in both modes, and the named `fo_bench_order_batch` probe's batch minimum falls from 6.53 to 6.42 µs (`examples/egison/README.md`).
- **v1 follow-ups completed (2026-12-19):**
  - Predicate operators: the rule language now accepts `!`, `&&` and `||` over the `? even`/`? odd`/`? prime` atoms (`stdlib/egison/rules/rules.egison`'s `set_logic_pairs` fixture, checked by `scripts/egison-conformance`).
  - Nonlinear `Multiset Eql`: a repeated binder name (`$x : $x : _`, rule `multiset_eql_pairs`) requires equal values, and `[3+4, 8, 7]` yields `(7, 7)` twice while `[7, 8, 9]` yields no rows, checked by `scripts/egison-conformance`. Runtime matcher values and non-`Int64` elements remain outside v1.
  - Pinned E2 negative fixtures: `scripts/egison-gen --selftest` (run by `scripts/egison-conformance`) requires a build-time refusal for a scalar target under the multiset matcher (`06-target-type-mismatch.egi`) and for a bound integer used as a value pattern for the whole list tail (`31-nonlinear-target-type.egi`).
  - Set value matching: set binders accept a literal `@ #K` or a value test against the earlier binding `@ #(x + K)` (rule `set_value_pairs`, pattern `$x @ #1 : $y @ #(x + 1) : _`, checked by `scripts/egison-conformance`), and the generator refuses a value pattern that names an unbound earlier binder.
  - Extensibility contract: rule `user_pair_adjacent` resolves the consumer-defined `Example.UserPairMatcher` module statically by target type `MatcherTarget` and constructor `pair(eql, eql)`, enumerates its two decompositions through the matcher's indexed functions, and applies the nested value test `$b @ #(a + 1)`; `scripts/egison-conformance` checks it against the Python oracle, and the generator refuses a value test on a non-`eql` child (`--selftest`). Both `user_pair_free` (`(1, 1)` twice) and `user_pair_filter_first` (`(2, 1)` on `(1, 2)` under `$a @ #2`) are checked by `scripts/egison-conformance`.
  - Collection join candidates: multiset and set join fixtures from pinned upstream `test/lib/core/collection.egi` are kept in `docs/data/egison/collection-join-candidates.tsv` as candidates beyond v1 (which has list join only); `scripts/egison-conformance` checks every recorded row against its family's join law, and `scripts/egison-gen` names that record when a rule asks for either join (`--selftest`).
  - List-split exit test: rule `list_splits` (`$xs ++ $ys`) enumerates every split of a list, both empty ends included, as the lengths of its two parts (`(0, 5)` to `(5, 0)` for five elements), because a v1 row holds two `Int64` values; `scripts/egison-conformance` checks the exhaustive checksum, breadth-first equality, a resumed walk, the first split and the six-row count.
  - Multiset cons with its ordered remainder: rule `multiset_cons` (`$x : $xs`) gives one row per occurrence — the element and the ordered remainder, reported by the checksum `acc*131 + (value + 1)` over the remaining cells in target order, because a v1 row holds two `Int64` values and the remainder is a list — and rule `multiset_head` (`$x : _`) is the wildcard fast path on the same cons: it reads no remainder cell and reports the remainder's length. `scripts/egison-conformance` checks both against the Python oracle (the fast path's expectation derives from the general path's own remainder), and compares the two paths' element columns at runtime across their two JIT processes, since one process links one rule module.

## Starting point

| Existing work | What this plan takes from it |
|---|---|
| B9b compiled Sweet Egison's Template Haskell patterns and ran a native GHC binary. Its recorded speedup compares Sweet Egison with miniEgison. | Retain the working Haskell source as the executable oracle. The new execution path starts with an Austral caller and ends in a Cranelift-compiled match. It has no dependency on completing Tidepool extraction. [B9b](PLAN_parallel_australvm.md#stage-b9b--egison-pattern-matching-as-a-haskell-library-for-tidepool-modules-m-), [demo driver](examples/modules/fock_match/run_demo.sh) |
| Austral's typed `case` arms contain a tag, bindings and a body. The earlier guard proposal would require a language change. | Express value tests, failure and resumption with ordinary Austral functions, conditionals and loops. Library users can write patterns without modifying the Austral parser, `typed_when` or exhaustiveness rules. [CAS §2.1](docs/cas.md#21-egison-pattern-matching--no-austral-port-deliberate) |
| velysterm T5/T8 runs an optional authoring-time tool. The implemented wire format is `{op, body}` in and `{markup}` out. Rust supplies the pre-sliced body. | Use the five goldens under `../velysterm/tools/mathed_rules/tests/` and the Haskell rule bodies as downstream compatibility tests. A future adapter can use the existing `MATHED_RULES_BIN` seam. This plan needs no editor rollout or Haskell dependency in its hot path. |

## Reference implementation in `../egison-haskell`

The sibling checkout declares **mini-egison 1.0.0** at revision `d72c4eeb39bda8fe19d81e90fb31871fc48a3582`. Use it as an executable specification for shared features and as a source of benchmark workloads. Its deep embedding makes individual search steps visible. B9b's **Sweet Egison** remains the release comparator and decides observable result order for the Austral API. Both packages export `Control.Egison`. Build their drivers in separate package environments and record the package ID for each. The sibling's `stack.yaml` selects `lts-15.1`. [Pinned package](https://github.com/egison/egison-haskell/blob/d72c4eeb39bda8fe19d81e90fb31871fc48a3582/mini-egison.cabal)

| Stage | What to take from the checkout | How to use it |
|---|---|---|
| E0/E2 — Bindings and decomposition | Under `src/Control/Egison/`, `Core.hs` models a search state as bindings plus pending pattern/matcher/target triples. `Matcher.hs` shows how each constructor decomposes its target. | Turn these into generator tests. Bind the first component of a pair and reference it in the second. Enumerate all six splits of a five-element list, including both empty ends. For multiset cons, verify the element **and** its ordered remainder for each occurrence. Check the wildcard fast path against the general path. |
| E2 — Public matcher interface | In `sample/unordered-pair.hs`, the parameterized `upair` emits the two orientations and delegates both components to the supplied element matcher. | Port it as the external user matcher. On target `(1,2)`, filtering the first component to 2 must yield the second value 1. With two free bindings on `(1,1)`, both orientations must survive. This tests child matchers and multiplicity through the public API. |
| E3 — Search order | `Match.hs` implements breadth-first `matchAll` and depth-first `matchAllDFS`. `test/Spec.hs` pins ten results for infinite multiset BFS, set BFS and set DFS. Set cons passes its original target to the next selection. | Translate each with an explicit strategy in Sweet Egison and Austral. Save each Haskell implementation's ordered prefix. If the two differ, keep both fixtures labeled and gate Austral on Sweet's sequence. Check fairness independently by requiring an answer from a later outer branch within a fixed prefix. |

Use the sibling's coverage boundaries when selecting fixtures. In this revision multiset join, set join and set value matching are `undefined`. Keep those outside the shared oracle corpus. The suite also exercises predicates, conjunction, disjunction and negation. Record those as follow-up operators alongside the first-release feature table. In particular, its `uniq` and `diff` examples require negation and cannot establish v1 conformance. [Matcher definitions](https://github.com/egison/egison-haskell/blob/d72c4eeb39bda8fe19d81e90fb31871fc48a3582/src/Control/Egison/Matcher.hs), [upstream expectations](https://github.com/egison/egison-haskell/blob/d72c4eeb39bda8fe19d81e90fb31871fc48a3582/test/Spec.hs)

The sibling README's `egison` timing measures the original language interpreter. Its first 50 `(p,p+6)` prime pairs took 5.066 s in that interpreter and 2.415 ms in miniEgison. Sweet Egison's own head-to-head table reports workload-specific speedups over miniEgison of about 43× on `comb2`, 8.3× on `perm2`, and 10.6× on CDCL. The prime-pair comparison between the two libraries remains an E0 measurement on the reference host. [miniEgison benchmark](https://github.com/egison/egison-haskell/blob/d72c4eeb39bda8fe19d81e90fb31871fc48a3582/README.md#benchmark), [Sweet Egison benchmark table](https://hackage-content.haskell.org/package/sweet-egison)

## Language reference in `../egison`

Pin the **Egison 5.1.0 interpreter** at `92798dd0503693291a4ab34fd08898a25165ffa9`. It supplies matcher definitions in Egison itself, expected match results, and examples the type checker must reject. E0 should record the source path, matcher, search strategy and expected output or diagnostic for each translated fixture. Use Sweet Egison's order for the public Austral cursor whenever the references enumerate equivalent choices differently. [Pinned interpreter](https://github.com/egison/egison/blob/92798dd0503693291a4ab34fd08898a25165ffa9/egison.cabal)

| Stage | Fixture and decision |
|---|---|
| E0 — Establish the shared subset | Reuse the repository's own Egison/Sweet comparison. Run `cabal test paper-artifact` from the Egison root and `cabal test` from `test/sweet-egison-comparison/` in their respective reference environments. The latter pins Sweet Egison 0.1.2.1. Port its single `unconsWith` rule: on `[1,2,3]`, the list matcher yields one head/tail and the multiset matcher yields three element/remainder pairs. Both reject cons under `Something`. Egison also accepts a runtime choice between list and multiset matchers that the Sweet test rejects. Document that distinction and specialize the two matcher types separately in v1. [Egison tests](https://github.com/egison/egison/blob/92798dd0503693291a4ab34fd08898a25165ffa9/test/PaperArtifact.hs), [Sweet tests](https://github.com/egison/egison/blob/92798dd0503693291a4ab34fd08898a25165ffa9/test/sweet-egison-comparison/Main.hs) |
| E2 — Check bindings on real alternatives | Translate the nonlinear multiset fixture over `[3+4,8,7]` using `Multiset Eql` in the Austral and Sweet drivers. Binding an element, matching an equal second occurrence and returning the remainder must yield `[(7,[8]),(7,[8])]`. Changing the last input to 9 yields no rows. Port the negative fixtures `test/type-error/06-target-type-mismatch.egi` and `31-nonlinear-target-type.egi`: reject a scalar target for a multiset matcher, and reject a bound integer used as a value pattern for the entire list tail. Require a build-time failure at the offending expression. [Positive fixtures](https://github.com/egison/egison/blob/92798dd0503693291a4ab34fd08898a25165ffa9/test/type-pm-evaluation.egi), [negative fixtures](https://github.com/egison/egison/tree/92798dd0503693291a4ab34fd08898a25165ffa9/test/type-error) |
| E2 — Check collection semantics | Use `lib/core/collection.egi` with its paired tests. Multiset cons removes one occurrence. Set cons pairs each choice with the original target, allowing the same position to be chosen again. Egison also defines multiset join, set join and set value matching. Record its examples as candidate fixtures for those extensions beyond v1's list join. [Matcher definitions](https://github.com/egison/egison/blob/92798dd0503693291a4ab34fd08898a25165ffa9/lib/core/collection.egi), [collection fixtures](https://github.com/egison/egison/blob/92798dd0503693291a4ab34fd08898a25165ffa9/test/lib/core/collection.egi) |

For the finite-input prime comparison, reuse the literal input from `benchmark/prime-pairs-2.egi`. Its sibling `prime-pairs-6.egi` enumerates **triplets** with a middle prime at offset 2 or 4. The miniEgison +6 workload enumerates **pairs** with a second list join. Timing the same pair query across implementations requires translating the miniEgison rule onto the shared fixture and checking the output before timing. Label any interpreter timing with this revision. The historical README measured an older interpreter. [Egison benchmark inputs and rules](https://github.com/egison/egison/tree/92798dd0503693291a4ab34fd08898a25165ffa9/benchmark)

## Library design

Ship two pieces together. Put reusable collection decomposition, search state and cursor operations in the shipped `stdlib/egison/` modules. Ship a small build-time pattern generator with them. It reads a declarative clause file, resolves constructors and bindings, and emits ordinary, inspectable `.aui/.aum` modules to import alongside the library. Generate monomorphic code per rule and matcher type so that a list scan, for example, reaches the JIT as a loop with direct calls. Sweet Egison likewise specializes patterns before execution and optimizes wildcard remainders and join-cons. [Sweet Egison implementation and optimizations](https://www.egison.org/egison-book/html/en/sweet.html)

For example, a rule over `List Eql` with pattern `_ ++ $p : #(p + 2) : _` scans adjacent values, remembers the first in a typed slot, and yields the pair if the second equals the computed value. The next request resumes at the following position, including after a successful match. Use this rule to demonstrate overlapping matches, an empty result and early close from a separately compiled Austral caller.

| Contract | Implementation decision |
|---|---|
| Public surface | Generate typed `open`, `next` and `close` functions for each rule. A linear cursor owns the search state. A mutable borrow advances it and yields a typed row, exhaustion, or a resource error. Provide first-result and fold helpers over the same enumeration. First-result returns an option for an empty search. |
| Matcher vocabulary | Start with wildcard, bind, value pattern, pair, nil, cons and list join over `Something`, `Eql`, pairs, `List`, `Multiset` and `Set`. A value expression may refer to earlier bindings. Support literals and typed, named Austral functions for computed values and projections. Diagnose unbound names, incompatible matcher/target types and unsupported constructors at build time. |
| Extensibility | Specify a statically resolved user matcher by target type, supported constructors, child matcher types, and a resumable enumerator of decompositions. A consumer-defined matcher with two decompositions and a nested value test must work through the public generator and library. This keeps domain matchers out of a central opcode table. |
| Search semantics | Preserve clause order, multiplicity and strategy-specific result order from the pinned library. DFS keeps a stack of alternatives. For BFS, suspend both a branch and the production of its siblings after a finite step. An eager queue expansion would hang on an infinite choice. Pin the exact interleaving against the executable oracle. [Sweet Egison search strategies](https://hackage-content.haskell.org/package/sweet-egison) |
| Ownership | Begin with free scalar values, indices and immutable target storage. The cursor owns the backing storage or receives a region-checked borrow valid through close. Resume frames store offsets and binding slots. An emitted row owns its values or refers to stable caller-owned storage. Backtracking must never duplicate a linear element or retain a pointer into movable scratch storage. Check these choices against the existing buffer API. [Standard.Buffer](standard/src/Buffer.aui) |
| Remainders and bounds | Use slices for lists and occurrence indices for multisets. DFS can undo a choice on pop. Suspended BFS siblings need independent remainder and binding state. For sets, take the element/remainder behavior from the Haskell oracle, including repeated selection. A bounded lazy producer supplies input on demand. Report frontier or allocation limits explicitly, release frames on early close, and distinguish a limit from a completed search with zero results. |

The first release targets these matching features. Track broader Egison compatibility separately, including loop patterns, general user-defined search strategies, unrestricted embedded expressions and the language's tensor and symbolic algebra facilities.

## Optimizer work the measurements justify

The Fock normal ordering was the first workload to miss the per-case bound, so it was profiled and rewritten by hand under E4/E5. Its own work is now 6.7 µs (batched minimum), from 25.4 µs. The pieces were measured again after the changes, and they, not a general theory, decide which optimizer passes are worth building:

| part | share of the 6.7 µs | where the code lives |
|---|---|---|
| the 48 cursor scans | at least 2.4 µs (36%) | `rewind`/`advanceRow` in `stdlib/egison/rules/ListPairs.aum`, which `scripts/egison-gen` emits |
| the 16 terminal folds | 1.6 µs (24%) | the runner's `foldEvent`; one division per event, which is the floor for `acc * 131 mod 1000000007` with the opcodes the JIT has |
| the 47 child passes and the loop | at most 2.7 µs (40%) | the runner |

The scan row is a floor because the probe that measures one stops at an early violation, while a scan to `Done` costs more; the third row is therefore an upper bound. The first two rows come from batched probes the runner already exports, so a pass that claims one of them must move that same probe.

The scan row split again. A scratch measurement of the fixed part of a scan without reuse (setup, two field reads and the hand-back, with no row read) was 0.0394 µs against 0.0641 for the whole scan and 0.0526 for an allocate/release pair, all on one run: about three fifths of each scan was the cursor's own allocation. That was the largest single item left, and it is now removed by hand under E5: `scripts/egison-gen` emits `rewind(cursor: &![Cursor, R], count, strategy)` to `ListPairs` only, and `FockOrderRunner` threads one cursor by borrow through the recursive rewrite, so an ordering allocates one cursor instead of 48. The measured result is 7.1 to 6.7 µs (batched minimum; `fo_bench_first_batch` 0.059 to 0.05 µs), not the 1.9 µs the setup probe suggested, because `rewind` is still a generic call that writes six fields through the borrow. The borrow threading needed a compiler bug fixed in `lib/TypeCheckExpr.ml`: a region parameter needs no inference binding, because `make_substs` erases every region to the static region, so `check_bindings` now skips a `RegionUniverse` parameter. The same refusal for a recursive *type* parameter is unchanged. No pass is scheduled for the remaining rows; each is still gated on the named probe it must move.

Two more hand changes went in under E5, both generated by `scripts/egison-gen`: the list-pairs cursor stores its `breadth` flag and emits a straight-line DFS `advanceRow` instead of calling `isBreadthFirst` and running a one-step search loop per row, which took the 5.1M-row `first_hit_end`/`no_hit` scan from 48.2 to 40.7 ms; and the row checksum reduces once per row (`total*131 + row` then one division, the manifest's own formula) instead of twice, which took `comb2_3200` 49.8 to 29.5 ms, `set_pairs_100` 0.122 to 0.080 ms and `set_pairs_200` 0.500 to 0.298 ms on the same warm 21-sample bench, with all 34 checksums and the conformance suite unchanged.

Each row below is a technique the Haskell side of the comparison relies on. The second column says what it becomes here, the third what it may not become. **No pass in this table is scheduled.** A pass is written only when a workload's profile names one of the three rows above, and it is removed if it cannot show a measured win on that workload.

| Technique in GHC | What it is here | The condition that keeps it honest |
|---|---|---|
| Stream and fold/build fusion | The consumer already fuses by hand: it scans the caller's cells, keeps its children in place and folds once, and that removed about 3 µs of copies. A pass would automate the same rewrite over the modules `scripts/egison-gen` emits, where an intermediate target is built and immediately consumed. | It runs in an AST-to-AST pass on generated modules only, and the unoptimized mode E3 asks for stays, so the two modes can be differ-tested on every finite result. |
| Worker/wrapper and unboxing | There are no heap thunks or boxes to remove: every binding is strict and every value is already a register or a slot. What costs is a monomorphic call into a shared helper, and `scripts/egison-gen` already emits one function per rule and matcher type. The useful form is specialization of the library helpers at their call sites. | The pass must be measured per call site with the batch probe for that call, not by a claimed absence of boxing. |
| In-place reuse (FBIP) | The uniqueness comes free: linear types prove at compile time that a destructured constructor has no other owner, so no reference count is tested. The hand rewrite reused the children's storage for 1.3 µs. | The hazard is not aliasing but the hardware build gate: a reuse must keep the placement plan's live intervals true, and `lib/HardwareBoundsGate.ml` already computes them, so the gate is the check, not a comment. |
| Constructor specialization (SpecConstr) | Unions such as `Pair` and `Verdict` are row state here. The runner deleted `Verdict` and passed the row's own fields instead, for 1.6 µs. A pass would do that for a match loop whose scrutinee is built in the same function. | Only unions whose tags are all known at the loop's construction site; a scrutinee that escapes the function is out of scope. |
| Let-floating | A subexpression that takes no capability cannot read or write through one, so hoisting it out of a loop cannot change what the loop observes. Capability absence decides purity; the totality pass already decides totality. | **Not sinking.** Hoisting can bring a trap forward and sinking can remove one, and `emit_trapping_arith` makes an overflow trap observable (it aborts). So only a total expression may be moved, and only up. |
| Thunk updating, blackholing, demand and strictness analysis | Nothing to do. Austral is call-by-value and every binding is strict, so the pass has no work. | Not scheduled, ever. |
| Selective laziness as heap thunks | Rejected in that form. A thunk that captures a linear value needs proof that it is forced exactly once on every path, which no pass here establishes, and a thunk over `Free` values only saves a computation that the profile does not name. The one laziness in scope is already E3's: a pull step that advances only when the consumer asks, with no allocation. | A producer stays a step function over caller-owned state. No runtime thunk enters the CPS lowering. |

**How a pass is proven here.** Stateful linear-cursor passes (`--egison-specialize` and any future profiled optimizer pass) are not proven by Δ-net normalization; they use this repo's execution-and-IR equivalence discipline: the same ordered conformance sequences in both modes, all 34 frozen checksums unchanged, `scripts/isa-census` covering every opcode the pass newly emits and `scripts/clif2mm0 --write` measuring the CLIF form it adds in `mm0/clif.mm0` (so a new form is a measured row, not an assumption), the hardware gate admitting every example module with the pass on and off, and the named probe measured before and after. A semantics-preserving change that moves a frozen checksum is a bug in the pass, not a re-pin: the checksums are the workload's own strict fold, so they are the result of the rewrite, not of the representation. Pure-functional algebraic rewrite rules added in `E7` / [`extended.md`](extended.md) (`EX4`), by contrast, can opt into the sibling `../unfer/logos` CoreIR/Δ-net UNF/TED checker (under A1 no-wrap bounds, `UL7b` pattern) or Why3/MM0.

## Implementation sequence

| Stage | Deliverable | Exit test |
|---|---|---|
| E0 — Freeze the reference | Pin the Haskell source, package closure, compiler flags and fixture provenance. Respect `GHC_ENV` and supply a reproducible Nix derivation for just the comparator. Verify the package database with `ghc-pkg find-module Control.Egison` and `ghc-pkg field sweet-egison version`, then build and execute an oracle importing the B9b functions. The current sibling `unfer/flake.nix` explicitly lists the pattern-source packages and Template Haskell. B9b's hardcoded store path is absent on the planning host. | Produce ordered, machine-readable outputs for the fixtures and a first Haskell timing run. Test `wickContractions` directly since the demo main does not call it. Exercise `Set` directly since the demo source uses lists and multisets. A missing comparator is a reported gap. |
| E1 — Prove the native route | Before building the generator, hand-write the proposed output for the adjacent-pair example. Exercise a real `.aui/.aum` import, a buffer, a linear cursor, and a resumed match across calls. Compile all source modules together with the existing CPS bundle path and run the entry in the Umbrella worker. | A caller outside the library returns the expected value-dependent checksum. Tests cover no match, overlapping matches and early close. Invalid double close and use after close fail typechecking. Capture the CPS and entry result with hardware admission enabled. If a buffer or borrow operation fails on this path, isolate the smallest failing compiler example and resolve it before expanding the API. [Bundle frontend](umbrella/src/frontend.rs), [worker](umbrella/src/bin/umbrella_worker.rs) |
| E2 — Compile the finite DFS subset | Implement pattern parsing, typed binding slots, clause selection and generator output for lists, pairs and equality. Add multiset and set decomposition, result folding and the public user matcher interface. Run generated modules through the same checks as hand-authored Austral. | Differentially compare complete ordered result lists for all targets of length 0–5 over a three-value alphabet on a fixed corpus of patterns. Include failed value tests after a binding, overlapping clauses, duplicate values, distinct occurrences, empty remainders and a consumer-defined matcher. A new pattern must compile without editing the runtime. |
| E3 — Stream and interleave | Add resumable producers and BFS. Apply wildcard remainder elimination, fused join-cons scans and first-result short-circuiting where the result sequence is identical. Keep an unoptimized mode for differential tests. | Compare exact prefixes on an unbounded input with two infinite choices, on the twin-prime rule, and on an empty finite source. Count demanded input and peak live frames: the twin-prime rule's first-50 `(p, p+2)` prefix demands 743 odd-series cells and materialises 0 target cells, the `(p, p+6)` rule's first 50 rows demand 283 odd-series cells and its first 128 rows demand 998 odd-series cells with 0 materialised at both sizes, and `scripts/egison-conformance` fails if any of these counts and its own measurement differ. Exercise a search limit and early cancellation with several queued siblings. Optimized and unoptimized builds must agree on every finite result and tested prefix. |
| E4 — Port the consumers as examples | Port B9b's normal-order scan, Wick pair enumeration, twin-prime prefix, poker pair enumeration and unordered pairs. Port the five T5/T8 operations to a test adapter using the existing request format. Keep application-level transformations such as `nub`, rewrites and formatting in the caller. The normal ordering is the workload `## Optimizer work the measurements justify` profiles: eleven changes (ten in `examples/egison/FockOrderRunner.aum`, plus one `rewind` emitted by `scripts/egison-gen` for `ListPairs`) took its own work from 25.4 to 6.7 µs. | Compare ordered Fock terms and coefficients, residual operator strings and deltas, and raw pairs before deduplication. Replay all five editor goldens byte-for-byte, plus a case where the first candidate fails the Haskell post-match guard and a later one would pass. Record the velysterm revision with any copied fixtures. [B9b functions](examples/modules/fock_match/haskell/FockMatch.hs) |
| E5 — Measure and release | Run the comparison below. Profile the largest losses first using emitted CLIF, time per candidate, allocation and frontier size. Favor removing copied remainders and unused projections before adding runtime primitives. Publish the library interface, one independent caller, the supported-feature table and the benchmark report. | All conformance tests pass through the release JIT. Publish reproducible samples meeting the agreed performance threshold. If a workload misses, record its ratio and profile and keep the performance milestone open. **Recorded (2026-12-15):** the reference job on tree f3beda47d (`docs/data/egison/2026-12-15-reference-4.tsv`, comparator built with `nix build .#egison-comparator`, both sides pinned to CPU 0 per the plan) measures overall **0.27x** [0.27, 0.28], inside the 1.25 target, with **25 of 25** cases within the 2.0x per-case bound — worst `first_hit_end`/`no_hit` 1.66x, `set_stream_prefix_50` 1.50x, `perm2_200` 1.10x, `fock_normal_order` 0.83x. The normal ordering's own work is 6.7 µs from 25.4 µs. Earlier unpinned runs on the same host are kept as `docs/data/egison/2026-12-15-reference.tsv` (tree 1106e0021, 0.52x; `set_stream_prefix_50` 7.11x, `fock_normal_order` 2.38x, `set_pairs_100` 2.34x, `first_hit_end`/`no_hit` 2.05x), `-2.tsv` (tree 9d6f4d42d, 0.41x [0.37, 0.44], 23 of 25 within bound, `set_stream_prefix_50` 4.34x and `fock_normal_order` 3.66x over) and `-3.tsv` (0.44x, quiet host, still 23 of 25 because the unpinned JIT pipe round trip divides into a ~6 µs and a ~35 µs band). Pinning both implementations to one CPU removes that band without excluding the round trip from the timer. The profile that produced those changes is in `examples/egison/README.md`, and the pieces it left are the three rows of the section above. |
| E6 — Automate one measured optimization | Pick the row of `## Optimizer work the measurements justify` that the current profile makes largest, and implement exactly one pass for it, over the modules `scripts/egison-gen` emits, behind a flag. The flag is not a negotiation: the unoptimized path stays buildable and tested. | Both modes produce the same ordered results on the whole E2/E3 corpus and the same 34 frozen checksums; `scripts/isa-census` covers every opcode the pass newly emits and `scripts/clif2mm0 --write` measures the CLIF form it adds; the hardware gate admits every example module in both modes; and the probe the pass names improves, measured with the batch minimum and recorded in `examples/egison/README.md`. A pass with no measured win on its named workload is removed rather than kept behind its flag. **Recorded (2026-12-15):** `--egison-specialize` inlines the generated `Egison.Rules.*` modules' trivial field-accessor helpers (`rowLeft`/`rowRight`/`streamRowLeft`/`streamRowRight`/`streamReach`) at their call sites, where the cursor record's private fields force a call. Default and specialized modes both pass `scripts/egison-conformance` and `scripts/egison-bench --check` (all 34 checksums), the hardware gate admits the eight rule modules in both modes, `scripts/isa-census` covers the emitted opcodes in both modes, and the pass adds no opcode or CLIF form (`scripts/clif2mm0 --write` rewrites `mm0/clif.mm0` identically: 27 forms, 1110 instructions). The named probe `fo_bench_order_batch` (pinned CPU 0, `scripts/egison-call-split --iterations 30 --cold 0`) drops from 6.53 to 6.42 µs minimum (6.55 to 6.45 µs median). |

## What counts as competitive

Freeze the benchmark manifest in E0, before optimizing. Use the same input seeds, element widths, equality, overflow domain, search strategy and result demand on both sides. For finite workloads include at least two sizes large enough to expose scaling. For unbounded workloads pin the prefix length and producer algorithm. Use real ordered outputs to establish correctness, then force equivalent work into a strict count and order-sensitive checksum for timing. Haskell's lazy result spine alone is insufficient.

| Workload family | Timed operation |
|---|---|
| List scan | First hit near the start, first hit near the end and no hit on a long target. Include full enumeration of overlapping pairs. |
| Non-free collections | Select two occurrences from a multiset with distinct and repeated values, then select pairs from a set. Force all pairs. Measure caller-side deduplication separately. |
| Fair search | Time to first result and time for fixed prefixes of twin primes and the two-infinite-choice set example. Also run a shared finite prime fixture to isolate matcher cost from sieve cost. |
| Fock | Time the first adjacent violation, exhaustive Wick contractions, and full normal ordering on fixed operator strings. Keep output multiplicities and coefficients. |
| Editor rules | Time the rule functions on identical pre-sliced inputs for all five operations. Report JSON parsing, formatting and one-shot process startup separately for the authoring tool. |

Include three named workloads from `../egison-haskell/benchmark/` in those families. Port each to Sweet Egison and native Austral, and retain a miniEgison measurement as a secondary data point. The sizes below come from the upstream benchmark inputs. [Pinned benchmark sources](https://github.com/egison/egison-haskell/tree/d72c4eeb39bda8fe19d81e90fb31871fc48a3582/benchmark)

| Source | Initial cases | Correctness check before timing |
|---|---|---|
| `comb2.hs` → list scan | DFS over two list joins, at 1,600 and 3,200 distinct elements | Each pair of positions with the second after the first appears once, for `n(n−1)/2` rows. Check enumeration order as well as count. |
| `perm2.hs` → non-free collections | DFS over two multiset cons operations, at 200 and 400 distinct elements | Each ordered pair of distinct positions appears once, for `n(n−1)` rows. Add a small duplicate-valued target to catch accidental deduplication. |
| `primePairs.hs` → fair search | First 50 adjacent `(p,p+2)` results and first 50 and 128 `(p,p+6)` results | The +6 rule has a second list join, so it must find pairs with intervening primes. Check each ordered prefix and bound input demand; E3 pins the demand and allocation counts at all three sizes, for both rules. |

Use the same strict result fold for the three timing drivers. The original Criterion scripts force miniEgison result lists with `nf`, and some also time the Egison interpreter with `whnfIO`. Keep original-script reproductions labeled with their evaluation mode, GHC flags and RTS settings. Compute the release ratios from the matched Austral and Sweet drivers.

Build Haskell with `-O2` and the Austral bridge/worker in release mode. For warm measurements, load each program once, build equivalent inputs outside the timer, and time inside each process. Include match setup, enumeration, demanded result consumption and cursor cleanup. Vary inputs between iterations and force a fresh Haskell search each time. Calibrate batches above timer noise. On one pinned reference CPU, alternate implementation order over at least 20 paired samples and retain the raw data, host details, package and repo revisions, flags and result digests. Report warm ratios, peak resident memory, allocator statistics where comparable, and cold source-to-first-result and prebuilt-start-to-first-result timings separately.

**Release threshold (met in E5).** Compute each case's median paired warm-time ratio (AustralVM / Sweet Egison), take the geometric mean within each family, then weight the five families equally. Target an overall ratio **≤ 1.25** with **no individual primary case above 2.0**. Publish paired bootstrap 95% intervals and repeat borderline cases on the reference host before declaring parity. Cold timings and memory are reported independently. Ordinary CI runs deterministic conformance fixtures without GHC. The reference job rebuilds both implementations and runs differential and timing tests. Skipping that job leaves the performance claim unverified.

**First implementation checkpoint (completed in E1):** a single adjacent-pair rule, one separately compiled Austral caller, identical ordered outputs from the pinned Haskell executable and the JIT worker, and a paired timing for first hit and full consumption. This measures the cost of the public interface while its design is still inexpensive to change.

## Stage E7 (complete) — Certified Symbolic Rewriting & Cross-Plan Cell Integration

- **E7.1 — Certified Symbolic Rewrite Rules (`@certified_rewrite`, aligned with [`extended.md`](extended.md) `EX4`):**
  Extend [`stdlib/egison/`](stdlib/egison/README.md), [`scripts/egison-gen`](scripts/egison-gen), and `examples/egison/FockOrderRunner.aum` directly (do **not** write a duplicate `Egison.aum`). Pure operator/algebraic rewrite rules — such as `2M` `±1`-commutator `Tent2M` Fock/Mehler normalizations for `../unfer` — may be declared as opt-in canonicalization hooks, provided each rule is proved sound once via `../unfer/logos` UNF/TED equivalence (under A1 no-wrap bounds, `UL7b` pattern) or Why3/MM0 and recorded in [`mm0/trusted_edges.json`](mm0/trusted_edges.json) before simplified goals reach `LiquidWhy3`. Unverified pre-SMT rewrites are out of scope.
  **Started (2026-12-19):** `stdlib/egison/rules/rules.egison` declares
  `@certified_rewrite fock_not_found_literal` (`0 - 1` → `-1`, site
  `examples/egison/FockOrderRunner.aum`), and `scripts/egison-gen` proves every
  declaration with `../unfer/logos` `iso` and refuses an unproved rule, a site
  without the left-hand side, or a declaration that disagrees with
  `stdlib/egison/rules/certified_rewrites.egison`; its `--selftest` pins the
  three refusals. `scripts/egison-certified-rewrites check` certifies the
  `egison.certified_rewrites` edge and the 34 frozen checksums. The opt-in mode
  (`EGISON_CERTIFIED_REWRITES=1`) rewrites the three `0 - 1` sites in a scratch
  copy of `FockOrderRunner.aum` and reproduces every conformance result
  (measured 2026-12-19: 3 occurrences, 117 `ok`, no `FAIL`), so the two modes
  agree case by case; `examples/egison/run.sh` runs both.
  **Module-level admission (2026-12-20):** `pragma Certified_Rewrite(<rule>)`
  parses (`lib/CstUtil.ml`) and carries only the claim; `lib/CertifiedRewrite.ml`
  refuses the build (`E6041`) for a rule the committed rule file does not hold
  and for a set whose anchoring edge `egison.certified_rewrites` the ledger no
  longer declares, and (`E6042`) when either file cannot be read. There is no
  second registry: the compiler reads the same
  `stdlib/egison/rules/certified_rewrites.egison` that `scripts/egison-gen` and
  `scripts/egison-certified-rewrites` prove. Measured on this host:
  `scripts/egison-certified-rewrites check` certifies its one rule and finds the
  edge (exit 0), its `selftest` refuses a drifted rule (exit 0), and
  `test/certified_rewrite/CertifiedRewriteTest.ml` drives the real compiler for
  7 cases, 7 OK (no-pragma module admitted; `fock_not_found_literal` admitted;
  an unlisted name refused by name; a listed rule refused when the ledger drops
  the edge; missing rule file, missing ledger and malformed pragma refused).
  **Shipped site declares it (2026-12-20):** `examples/egison/FockOrderRunner.aum`
  — the rule's only site — now carries `pragma Certified_Rewrite(fock_not_found_literal)`,
  so a module in the tree exercises the admission gate instead of only fixtures.
  Measured on this host after `make all`: `scripts/egison-conformance` passes in
  both modes (exit 0, 117 `ok`, the four `fo_*` checksums unchanged) — the plain
  mode compiles the declaring module, and `EGISON_CERTIFIED_REWRITES=1` compiles
  the rewritten scratch copy, which keeps the pragma.
  **The application reads the declaration (2026-12-20):**
  `scripts/egison-certified-rewrites apply` now refuses a module that does not
  carry `pragma Certified_Rewrite(<rule>)`, so the rule the compiler admits and
  the rule the script applies cannot diverge; its `selftest` pins both halves
  (the declared trivially site applies, an undeclared copy is refused with the
  pragma named). Both halves run in `scripts/verify-invariants` as
  `check_py_gap_ok` lines, so a host without `logos` reports an explained gap
  instead of a pass. Measured here: `selftest` exit 0 (two `[ok]` lines), `check`
  exit 0, the undeclared copy refused with
  `examples/egison/FockOrderRunner.aum does not declare \`fock_not_found_literal\``,
  the declared site applying 3 occurrences, and `EGISON_CERTIFIED_REWRITES=1`
  conformance exit 0 with 117 `ok` after the change.
  **The rule is held to its site (2026-12-20):** `scripts/egison-certified-rewrites
  check` now refuses a rule whose `site` no longer carries `pragma
  Certified_Rewrite(<rule>)` (a certified rule no module asks for) and a rule
  whose `lhs` no longer appears at that site (a rule with no site left), so the
  gate line that proves the rules also measures the tree. Measured on this
  host: `check` exit 0; with the pragma removed from
  `examples/egison/FockOrderRunner.aum`, exit 1 naming the missing declaration;
  with `0 - 1` edited to `0 - 2`, exit 1 naming the rule; tree restored and
  `check` exit 0 again (`git diff` empty for the file). `selftest` drives both
  refusals over a scratch site and prints three `[ok]` lines, one per half.
  **Both modes are a push gate (2026-12-20):** the claim that the plain and the
  certified-rewritten run agree was measured by hand, because the plain
  conformance step in `.github/workflows/build-and-test.yml` runs before
  `logos` exists. That job now builds `logos` and then runs
  `EGISON_CERTIFIED_REWRITES=1 python3 scripts/egison-conformance` as its own
  step, with the same failure annotation, so a case that moves under the
  rewrite is red on the push that moves it. Measured on this host (dev shell,
  `UNFER_LOGOS_BIN=../unfer/target/release/logos`): plain 3m7s and rewritten
  3m7s, each `117 ok` and 0 `FAIL`, both exit 0.
  Logs: `/tmp/conf-plain2.log`, `/tmp/conf-rw3.log`.
  **Met (2026-12-22).** Re-measured after the bridge/compiler rebuild:
  `scripts/egison-certified-rewrites check` exits 0 (`5 rule(s) certified,
  edge egison.certified_rewrites present`), its `selftest` exits 0 with three
  `[ok]` lines, and `scripts/egison-gen --check` exits 0. `test/certified_rewrite`
  passes 7/7 and `test/liquid_canon` 3/3. `scripts/egison-conformance` exits 0
  in both modes, each `117 ok`, 0 `FAIL`; `scripts/egison-bench --check` exits
  0 with all 34 frozen checksums, and names the absent Sweet Egison comparator
  as a `[gap]`. The rule declarations, site pragmas and ledger edge are all
  present and checked by the commands above.
- **E7.2 — LFI `.avm` v3 Cell Packaging & L6 Bump-Arena Cursor Reuse:**
  **Started (2026-12-19):** `scripts/egison-cell` bundles `Egison.Core`, `Egison.Producer`, one generated `Egison.Rules.*` module and a scratch entry through `--emit-cps-only --emit-cps-bundle`, builds a signed ML-DSA-65 `.avm` cell with `cps2cell` + `avm-pkg build`, admits it through `lfi-verify` (`LFI-4003`) with `--lfi-sandbox`/`AVM_LFI_PINNED_REG=1`, refuses a tampered cell by signature, and runs the entry inside `cps_worker --image`; each cell's `x0` must equal the CPS/JIT reference for the same entry. `scripts/egison-cell all` covers all 17 generated rule modules (target, unordered, user-pair, stream and a `ListPairs` entry that reuses one cursor across two scans through `rewind`), and the default `Egison.Rules.MultisetHead` slice is pinned to `x0=217`. It also compiles each bundle with `--egison-specialize` and requires the `__sandbox_load`/`__sandbox_store` counts to stay unchanged (L3/L5 non-elision); `make egison-cell` runs the full sweep.
  Measured 2026-12-19 on both slices: `MultisetHead` (23 611 B, 32 functions,
  49 `__sandbox_load` / 5 `__sandbox_store` in the bundled CPS) and
  `MultisetCons` (24 124 B, 32 functions, 51/5) are admitted and return
  `x0=217`, and the tampered cell exits 1 on its signature. The same bundle
  compiled with `--egison-specialize` is byte-identical, so the sandbox calls
  are not elided (L3/L5). The JIT side pins `rewind` itself: `lp_rewind`
  in `scripts/egison-conformance` scans six cells under breadth-first order,
  rewinds the same cursor and scans again, and must return the oracle
  checksum 948 499 900; a `rewind` at count 5 returns `-1` instead, so the case
  bites (measured 2026-12-19). All 17 slices pass, both one invocation at a time
  and in one `all` invocation (17/17 `[ok]`, the `ListPairs` rewind cell among
  them, `x0` equal to its JIT reference). The work directory lives under
  `$AVM_EGISON_CELL_WORK` (default `target/egison-cell`) with its own `tmp`
  exported as `TMPDIR`, and each rule's hardware certificate is written under
  `$dir/hwjit` (about 2.8 GB per 10 rules).
  **Met (2026-12-22).** `scripts/egison-cell all` exits 0 with 17/17 slices
  `[ok]`: each builds the signed cell, is admitted by `lfi-verify`, refuses its
  tampered copy by signature verification, keeps the `--egison-specialize`
  `__sandbox_load`/`__sandbox_store` counts unchanged, and returns the JIT
  reference value in `cps_worker --image`. `scripts/mathed-rules-cell` also
  exits 0 (`x0=808828499` for the five mathed-replay goldens), with its tampered
  copy refused by signature. The conformance run pins `rewind`
  (`ListPairsRunner.lp_rewind = 948499900`). On non-AArch64 targets the cell
  scripts now default `AVM_LFI_PINNED_REG` to 0 (the bridge refuses the pin on
  x86_64), and the tamper controls flip the last signature byte so the refusal
  is a signature check, not a structure parse error.
  Package `stdlib/egison/` and generated `Egison.Rules.*` modules as signed `.avm` **v3** cells (`avm-manifest` `FORMAT_V4`/`FORMAT_V5` ML-DSA-65, `cps2cell` → `avm-exec` `linker.rs`) admitted by `lfi-verify` (`LFI-4003`), `load_with_bti` (`LFI-4002`), and `audit_sandbox_addresses` (`LFI-5001`), and runnable inside `cps_worker --image`.
  - **L6 bump-arena invariant:** because [`plan_lfi.md`](plan_lfi.md) L6's `PROT_NONE`-guarded bump arena treats `au_free` as a no-op (`LFI-6001` on exhaustion), E5's borrow-threaded `rewind(cursor: &![Cursor, R], count, strategy)` reuse is mandatory for bounded-memory iterative matching/rewriting inside LFI cells.
  - **L3/L5 Non-Elision Invariant:** `--egison-specialize` and Liquid bounds proofs must **never** elide `--lfi-sandbox` `__sandbox_load`/`__sandbox_store` + `select_spectre_guard`/`csdb` (`plan_lfi.md` L3) or bypass `LFI-5001` on untrusted/hosted cells.
- **E7.3 — Hard Stop & Anti-Bloat Discipline:**
  Keep the E5/E6 bar intact: add no speculative GHC-style optimizer passes without a named-probe measurement; keep `multiset join`, `set join`, runtime matcher values, and non-`Int64` elements parked in `docs/data/egison/collection-join-candidates.tsv` outside v1 unless a concrete consumer requires them.
  **Met (2026-12-20), audited rather than changed.** The rule has two halves and
  both already have an enforcement path, so E7.3 adds no code and no new gate
  check (the census stays at its measured counts).
  *Parked vocabulary stays refused.* `scripts/egison-gen --selftest` is the
  refusal, and `scripts/egison-conformance` runs it on every invocation
  (`scripts/egison-conformance:1074`), so it is inside the gate chain and not a
  one-time note. Measured on this host (exit 0, `python3 scripts/egison-gen
  --selftest`): `ok   egison-gen selftest multiset-join-beyond-v1 refused` and
  `ok   egison-gen selftest set-join-beyond-v1 refused`, so the two joins are
  still named as beyond v1 rather than half-built. The record they point at is
  itself checked: `ok   join-candidates: 7 recorded rows hold their join law`
  in both conformance modes (plain and `EGISON_CERTIFIED_REWRITES=1`).
  *No speculative pass exists.* The compiler carries exactly one Egison
  optimizer flag, `--egison-specialize` (`lib/CliParser.ml`, `lib/CliEngine.ml`,
  `lib/EgisonSpecialize.ml`), and it is the E6 pass with a measured named probe
  (`fo_bench_order_batch`, 6.53 to 6.42 µs minimum). A search of `lib/*.ml` for
  optimize/pass flags finds no second Egison rewriting pass, and the rows left
  in `## Optimizer work the measurements justify` stay unbuilt, each gated on
  the probe it must move. A future pass is admitted by the same bar, not by
  this note.
  *What would reopen it.* A concrete consumer that needs one of the parked
  rows: a rule naming `multiset_join`/`set_join`, a matcher value built at
  runtime, or a non-`Int64` element. Until then the refusal is the answer, and
  its message names `docs/data/egison/collection-join-candidates.tsv`.
  *Gate measurement.* The whole gate was run after this record and the site
  check landed, under `nix develop git+file://$PWD#ocaml`: `315 passed, 21
  explained gap(s), 0 failed`, exit 0. An earlier run in a plain
  `nix-shell -p python3` failed one U25 selftest because `cargo` is not on that
  PATH; it is a shell artefact, not a tree finding — the same run passed every
  other U25 line and the devshell run is green.

## Cross-plan compatibility (2026-12-29)

1. **[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md):** Generated rules compile through `umbrella/src/frontend.rs` (`frontend::Hardening` + `cache::SCHEMA = "umbrella.frontend-cache/2"`) and execute either in `umbrella_worker` (E1 `trusted-native`) or `cps_worker --image` (untrusted `.avm` v3 cells calling host `cap-std` verbs). **Cache-key rule:** if `--egison-specialize` is ever exposed through `umbrella/src/frontend.rs`, it must be added to `frontend::Hardening` and hashed in `umbrella/src/cache.rs` so default and specialized CPS artifacts never collide.
2. **[`plan_lfi.md`](plan_lfi.md):** Preserves the **L3/L5 Non-Elision Invariant** (no stripping `--lfi-sandbox` `select_spectre_guard`/`csdb` or `LFI-5001`), **L6 bump-arena survival** via E5 borrow-threaded `rewind`, and L4 `load_with_bti` (`LFI-4002`) + `lfi-verify` (`LFI-4003`) admission.
3. **[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md):** `stdlib/egison/` and `Egison.Rules.*` distribute as signed `.avm` **v3** cells (`cps2cell` + `avm-manifest` `FORMAT_V4`/`FORMAT_V5` ML-DSA-65). **Totality boundary:** finite v1 templates (`list_pairs`, `multiset_pairs`, `set_pairs`, `unordered_pair`, `user_matcher`) align with `lib/Totality.ml` / `--pkg-totality=true` (`fold`-only), whereas unbounded lazy streams (`stream_adjacent`: `twin_prime`, `sexy_prime`) are explicitly demand-bounded pull cursors with frontier/allocation limits rather than finite `fold`s.
4. **[`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md):** All eight generated rule modules and consumers already pass `HardwareBoundsGate` (`UL4b`, `LratBvCheck.ml`) in both default and `--egison-specialize` modes; `FockOrderRunner` connects directly to `UL3` `Tent2M` `±1`-commutator symbolic normalization and `E7.1`/`EX4` certified rewrites; `UL1` `UltrafinitistGate` (`E6040`) separates finite-carrier `Span`/fixed-horizon matchers from unbounded stream producers.
5. **[`extended.md`](extended.md) (`EX1`–`EX8` implemented), [`plan_js.md`](plan_js.md), & read-only references (`` `../rattle/` ``, `` `../blood/` ``, `` `../Vx/` ``):** `PLAN_egison.md` is the sole authoritative base for certified symbolic rewriting (`EX4b`/`E7` landed 2026-12-20: `lib/CertifiedRewrite.ml`, `LiquidCanon.ml`, 5 `logos iso` rules, `scripts/egison-cell`, `scripts/mathed-rules-cell`, superseding `extended.md`'s original duplicate `Egison.aum` sketch). Generated rules and cells also align with `EX6` `Liquid_Sku` capacity admission (`E6009`–`E6052`), implemented `EX7`–`EX8` hardening and incremental rebuilds, and guaranteed TCO (`extended.md §2.8b`). [`plan_js.md`](plan_js.md) (`crates/dnx-js`) uses the shared `dnx` Δ-Net engine for JS/TS without duplicating `PLAN_egison.md`'s native Austral Egison matcher/rewriter. `` `../rattle/` ``, `` `../blood/` ``, and `` `../Vx/` `` remain strictly read-only references, and all Bend-language plans remain paused and untouched.
6. **[`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md) & [`../suzuri/composer.md`](../suzuri/composer.md) (`app.suzuri` Android `mathed` & Composer consumer):** Suzuri ships the GPUI + RaTeX `mathed` editor/terminal (`mathed_code_tree`, `markdown_live_preview`, `terminal_view`, zero Typst/GHC, `G11`–`G19`) and renders Composer L10 `math` nodes via RaTeX with zero solver/GHC linkage; it consumes `PLAN_egison.md`'s native `mathed_rules` (`MATHED_RULES_BIN`, `{op, body}` → `{markup}`) and `E7.1`/`EX4b` certified rules as compact `.avm` **v3** cells inside [`plan_lfi.md`](plan_lfi.md) L7 (`OpenShellSandboxService` / `cps_worker` with L6 borrow-threaded `rewind`) rather than bundling GHC on Android. **CG3 resolved (2026-12-29):** `scripts/egison-cell MultisetHead` now completes in 79 s, including compile, L3/L5 guard-count, JIT, signed `.avm` cell build, LFI admission (`lfi-verify` admits the 33-function aarch64 cell) and `cps_worker --image` returning `x0=217`. The old >37-minute stall was over-tainting from non-link `ret` edges; `safestos/pkg/avm-exec/src/verify.rs` now classifies call/return edges.
