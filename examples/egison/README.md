# Egison example callers

These modules are the "caller outside the library" that `PLAN_egison.md`'s E1
requires: each imports one generated rule and returns an `Int64` from a JIT
entry function. The runners do not print and take no arguments, because the
JIT server drives zero-argument entry functions with `call`; `MathedAdapter`
is the exception (its result is a token sequence, so it prints one cell per
line and still returns `Int64`).

| Runner | Rule | What it pins |
| --- | --- | --- |
| `AdjacentRunner` | `AdjacentPair` | exhaustive length 0–5 checksum, BFS, resumed matching, first result, no match, producer hand-off |
| `ListPairsRunner` | `ListPairs` | exhaustive `i < j` pairs, breadth-first order, a BFS prefix closed mid-frontier, producer hand-off, and fair/lexicographic prefixes over an unbounded series |
| `ListSplitsRunner` | `ListSplits` | E0/E2's every-split exit test: a five-element list yields six splits `(0,5)` … `(5,0)`, BFS equality, a resumed walk, the first split, and the six-row count |
| `MultisetRunner` | `MultisetPairs` | exhaustive ordered occurrence pairs, breadth-first order, duplicate values, producer hand-off |
| `MultisetConsRunner` | `MultisetCons` | E0/E2's multiset cons: each occurrence with its ordered remainder, reported by an order-sensitive checksum, BFS equality, a resumed walk, the first row, and the element column the wildcard path is checked against |
| `MultisetHeadRunner` | `MultisetHead` | the same cons with the remainder wildcarded — the fast path reads no remainder cell and reports the remainder's length — checked at runtime against `MultisetConsRunner.mc_elements` |
| `UnorderedRunner` | `UnorderedPair` | both orientations for every pair, with each child-matcher mode, BFS |
| `UserPairRunner` | `UserPairAdjacent` | a consumer-defined matcher (`UserPairMatcher`: target type `MatcherTarget`, constructor `pair(eql, eql)`, two decompositions) with the nested value test `$b @ #(a + 1)`, BFS equality |
| `UserPairFreeRunner` | `UserPairFree` | the same consumer matcher with two free bindings: on `(1, 1)` both orientations survive, so the row appears twice |
| `UserPairFilterRunner` | `UserPairFilterFirst` | the same consumer matcher with a literal first-child value test: on `(1, 2)` only `(2, 1)` survives |
| `SetRunner` | `SetPairs` | the set matcher: ordered pairs over the distinct values, `[1,1,2]` as `{1,2}`, BFS, producer hand-off |
| `SetEvenRunner` | `SetEvenPairs` | `(? even)` on both set binders, BFS equality |
| `TwinPrimeRunner` | `TwinPrime` | the nine-row twin-prime prefix over `3, 5, 7, …` under both strategies, its reach, the stride-1 `Limit(1)`, and the plan's first-50 prefix with its demand and allocation counts |
| `SexyPrimeRunner` | `SexyPrime` | the `(p, p+6)` prefix over the same odd series, its stride-1 `Limit(1)`, and the plan's first-50 and first-128 prefixes with their checksums, demand counts and allocation |
| `AdjacentPairJit` | `AdjacentPair` | the smallest entry: `checksum()` on `[1,3,4,6]` is 4584 |
| `FockOrderRunner` | `ListPairs` | E4: B9b's normal-order scan over `position*64 + 2*mode + 32*op` cells, the cross-mode guard, a later candidate passing it, and the empty string |
| `FockPairsRunner` | `MultisetPairs` | E4: B9b's Wick contractions, poker pairs and `nub`-deduplicated unordered pairs |
| `MathedAdapter` | `Egison.Core` targets | E4: velysterm's five T5/T8 editor rules over pre-sliced bodies, replayed against the committed goldens |

Run everything with:

```sh
examples/egison/run.sh
```

That typechecks all seventeen rules together, typechecks the minimal entry, and
then runs `scripts/egison-conformance`, which computes the ordered results in
Python and compares them with the checksums from seventeen separate JIT processes,
then replays the editor goldens in one more.

The two Fock consumers are the E4 port of B9b's Haskell functions. The
application-level rewrite (swap, delete an equal-mode pair, drop a contracted
occurrence) and `nub` stay in the caller as the plan requires; the matcher
supplies the ordered decompositions. GHC is absent on this host, so the
oracle is the Haskell definitions transcribed into Python, and the pin is
`scripts/egison-conformance` comparing them with the JIT — not a replay of a
runnable Sweet Egison binary, which stays a reported gap. One case covers the
plan's post-match guard requirement: `A1 C2 A3 C3` has its first violation
fail the equal-mode test and its later one pass it, and both are in the
ordered event stream.

`MathedAdapter` is E4's other half: velysterm's authoring-time T5/T8 rules
(`rewrite`, `rewrite/assoc`, `rewrite/distrib`, `select`, `select/pattern`).
It takes the pre-sliced body as target cells and hand-writes the three-to-seven
cell window scans, because the generated rule vocabulary is a two-cell value
pattern or a pair enumeration, not a window; the caller keeps the `{op, body}`
wire format, tokenisation and JSON formatting, as E4 requires. The five
fixtures are copied verbatim from velysterm and pinned by `SHA256SUMS` under
`mathed_goldens/`, with the source revision in `REVISION`; `scripts/mathed-replay`
recompiles the adapter with a generated request module and compares all five
response bodies byte-for-byte. When the sibling checkout is present the replay
also re-checks the copies against it and prints its revision.

## Benchmarks (E5)

`docs/data/egison/benchmark_manifest.json` freezes the E5 workloads before any
optimisation: input, size, strategy, result demand and the expected
order-sensitive checksum of every entry, including the plan's named `comb2`
(1600/3200), `perm2` (200/400) and `primePairs` (50 and 128) shapes and the
five editor rules. `scripts/egison-bench` recomputes each expectation from an
independent Python model (the conformance suite's own models where it has
them), refuses a stale manifest, then compiles each consumer once and times
it on the JIT server:

```sh
scripts/egison-bench --check                                  # correctness only
scripts/egison-bench --write docs/data/egison/<date>-bench.tsv
```

The measured Austral side is `docs/data/egison/2026-12-14-bench.tsv`
(aarch64, 12 CPUs); `2026-12-11-bench.tsv` is kept as the first snapshot (32
rows, before the set stream and its representative-list fix), and later dated
files each record one optimisation round. The bench
consumers live in `examples/egison/bench/`, and the Fock rows time the
already-ported consumers on a fixed six- or eight-operator string.

One limit is reported rather than hidden: `call` takes no arguments, so an
entry rebuilds its input on every call — the manifest's `*_setup_*` rows
measure that construction alone instead of claiming it sits outside the timer.
The six single-result rows (`first_hit_start`, `perm2_duplicate`,
`fock_first_violation`, `twin_first`, `sexy_first`, `set_stream_first`) and
`fock_wick` instead name an `entry_batch` and a `repeat` of 512: the batch
repeats the operation inside one call and the harness records the
per-operation time, so neither the construction nor the JIT `call` round-trip
is counted as the row's cost. The single-call entry stays as the differential
witness, and `expected_batch` is `expected * repeat`, checked by the harness
and by the batch entry's own checksum. Without it a 0.2 µs operation was
reported as its 36 µs call. `fock_wick` joined them on 2026-12-13: its nine
contractions cost 3 µs, less than one `call` round trip (about 11 µs on this
host), so it measured the transport; batched, it is 2.9 µs per operation.
`scripts/egison-batch-threshold` is the regression test on that arrangement:
for every batched row it re-runs the entry, re-checks the checksum and the
`expected_batch` contract, and requires the per-operation time to stay under
2.0x the comparator's. The reference workflow runs it before the 20-pair job,
and a row whose comparator time rounds to 0 µs is reported as a `[gap]`
rather than compared against zero.

The set rule now carries the two-infinite-choice stream cursor the fair-search
family needed: `startStream`/`advanceStream` over `first, first+step, ...`,
with both set binders selecting independently, fair diagonal BFS order
(`x+y`, then `x`) and lexicographic DFS, set semantics (a repeated value is not
a second element), `streamReach` as the demanded input and `streamAllocated`
as zero. `scripts/egison-conformance` pins the first 50 BFS rows, the DFS
prefix, the reach, the singleton set and the allocation count against the
Python model (`ss_*` in `examples/egison/SetRunner.aum`). The frozen manifest
then gained `set_stream_first` and `set_stream_prefix_50` (2026-12-12), timed
in `BenchSet` and implemented in the comparator over the same unbounded
series; both checksums agree with Sweet.

The set matcher's representative test used to walk the target on every
candidate cell, so a full enumeration was cubic. The cursor now builds the
distinct values once (`reps`/`repCount`) and each pair reads two cells: rows
and order are unchanged, and the measured effect is 5.5 -> 0.65 ms at 100
cells, 40.8 -> 2.4 ms at 200 and 79.6 -> 2.5 ms for the 400-cell/200-distinct
case, with the 2x-n scaling dropping from 7.4x to 3.7x. The readings are in
`docs/data/egison/set-representative-profile.tsv`.

The non-free rows are the largest gap against Sweet (3.6-3.7x on
`unordered_raw`, 2.5-4.1x on `perm2`/`set_pairs`/`set_repeat`), so their
per-row cost is decomposed in `docs/data/egison/non-free-profile.tsv`:
`scripts/egison-profile` writes scratch modules that drive the same generated
cursors with the manifest checksum, with `SumOf`, and with advance only,
interleaved in one JIT server (minima over the rounds, and the manifest
checksum checked first). At 400 cells a stepping row still costs 26-29 ns: the
two `get`s and the loop are 13.3 ns in a plain scan, the checksum's two
divisions 10.9-11.6 ns, and ~13-15 ns is the cursor machinery itself. A
*folded* row is 6.4-6.9 ns cheaper than that cursor round trip, because it
builds no verdict at all. Target construction is under 1%.

The multiset row followed the profile: its DFS advance rebuilt
`(outside, inner)` with `k / count` per candidate and fell through a shared
wrapper that built a `Done` and a loop frame on every call, so it trailed the
division-free BFS by 11 ns/row. The cursor now carries `outer` and increments
it with subtraction, and the body returns its row itself, which takes DFS
to the BFS cost (27.2 vs 28.3 ns of advance) with every checksum unchanged.

The next profile named the row's two allocations: `Verdict.Found` carried a
`Pair`, so the CPS lowering called `__union_new` twice per row and the fold
destructured the inner pair again through `reduce`. `Found` now carries the
two `Int64`s itself and the fold calls `reduceValues(mode, left, right)`, which
is one allocation and one dispatch less per row: same-host A/B over 30
interleaved rounds, the list cursor went 47.1 -> 37.8 ns/row and its checksum
63.3 -> 54.0, the multiset 36.4 -> 28.2 and 52.4 -> 43.4, the set 44.0 -> 34.4
and 59.8 -> 50.9.

That left the verdict itself. The enumeration now lives in `advanceRow`, which
runs the old advance body and writes the row into two cursor fields, returning
a `Bool`; `advance` is the wrapper that rebuilds a `Found` for callers that
want a `Verdict`, and `foldCursor` loops on `advanceRow` and reads the cursor's
`left`/`right`. The enumeration exists once, and a folded row allocates
nothing: the checksum went 54.0 -> 33.2 ns/row on the list, 43.4 -> 32.4 on the
multiset and 50.9 -> 30.6 on the set.

A *stepping* caller that only tests the row avoids the verdict the same way,
through `advanceRow` plus `rowLeft`/`rowRight`. The benchmark's first-hit scan
uses it: `first_hit_end` went 309.9 -> 87.5 ms and `no_hit` 312.0 -> 87.6 ms,
which is 3.7x of Sweet instead of 13.2x. A plain nested loop doing the same two
reads and test is 61 ms, so the cursor is now within 1.4x of what this JIT can
do without one.

The list scan's fold still paid that step once per row: `comb2` folds 5.1M
rows through `foldRows`, so its call, search loop and two cursor stores were
pure overhead over reading the target. `list_pairs` is the one rule whose DFS
rows are exactly the nested `i < j` loop, so its fold now runs that loop
itself and leaves the generic `advanceRow` path for breadth-first, whose order
is a different traversal. `comb2_3200` went 172.0 -> 122.3 ms (33.6 -> 23.7
ns/row) with its checksum unchanged: a plain nested loop over the same target
is 13.3 ns/row and the frozen checksum's divisions are 11.3, so the fold is at
that floor. The remaining `comb2` gap to Sweet is the JIT's reads and the
checksum arithmetic, not the cursor.

That "floor" was the JIT, not the cursor (profiled 2026-12-13). In the bridge,
`+` on `Int64` was not an opcode: it lowered to a call to
`Austral.Pervasive::trappingAdd`, so every loop increment and every fold
addition crossed the JIT boundary. A paired A/B of the same fold in one
process measured 22.4 -> 10.3 ns/row once `trappingAdd` used the `add` opcode.
The opcode is now the *trapping* add — `sadd_overflow` plus an overflow branch
to the same `trappingAdd` symbol, like `-`/`*` already did — so overflow still
aborts and no wrap is possible. `modularAdd`, the wrapping addition, lowers to
a new `__word_add64` intrinsic instead, and four tests in
`safestos/cranelift/tests/cps_tests.rs` pin all of that (the sum, the trap with
SIGABRT, the intrinsic's wrap where the opcode traps, and the intrinsic's
arity). Measured on the entry: `comb2_3200` 121.1 -> 62.6 ms, and
`list_scan` 1.48x -> 0.94x in the paired reference.

The set fold got the same treatment for the same reason: `set_pairs` walked
`advanceRow` once per row, so a 40k-row fold paid a call, its search loop and
four cursor stores per row. Its DFS rows are exactly the `reps x reps` loop
(the read of `position`/`inner` keeps a resumed cursor correct), so the fold
now runs that loop directly and leaves `advanceRow` for breadth-first, whose
order differs. `set_pairs_200` went 1.259 -> 0.570 ms with its checksum
unchanged.

The 2026-12-12 bench/compare reports were re-recorded after all three changes:
`bm_perm2_400` 9.91 -> 5.25 ms, `bm_perm2_200` 2.55 -> 1.35 ms, the perm2 ratio
against Sweet 6.41x/6.82x -> 3.29x/3.61x, `list_scan` 9.09x -> 5.09x, and the
overall geometric mean 4.12x -> 2.86x, with every checksum unchanged. They were
re-recorded again after the fused list fold: `comb2_3200` 3.88x -> 2.76x,
`list_scan` 5.09x -> 4.43x, the overall geometric mean 2.86x -> 2.51x, every
checksum unchanged. They were re-recorded a third time after the batched
one-row entries, again with every checksum unchanged: the six single-result
rows fall from 0.008-0.049 ms per call to 0.00010-0.00117 ms per operation.
The 2026-12-13 reports are the recording of the native `+` opcode, the direct
set fold, the inlined fold row and the batched `fock_wick`: `comb2_3200`
0.121 -> 0.054 ms, `set_pairs_200` 1.259 -> 0.546 ms, `set_pairs_100`
0.320 -> 0.178 ms, and the compare's overall geometric mean 0.95x -> 0.51x,
with all 25 checksums still agreeing.

The 2026-12-14 reports are the recording of the `div` opcode (0x0B):
`set_pairs_100` 0.178 -> 0.122 ms over 21 samples and `set_pairs_200`
0.546 -> 0.501 ms, every checksum unchanged, and the compare's overall
geometric mean 0.51x -> 0.40x over 24 rows.

### E5 release status

`PLAN_egison.md` proposes an overall weighted ratio ≤ 1.25 with no primary case
above 2.0. Measured 2026-12-14 in two ways:

- `docs/data/egison/2026-12-14-compare.tsv` (all 25 checksums agree; each row's
  geometric mean over 5 comparator samples): **0.40x** overall over 24 rows,
  fair_search 0.10x, fock 0.61x, list_scan 0.72x, non_free 0.73x.
- `docs/data/egison/2026-12-14-reference.tsv` (the plan's statistic: 20 paired,
  order-alternating samples, median per case, geometric mean within each
  family, families weighted equally, paired bootstrap): overall **0.43x,
  95% [0.42, 0.47]**, inside the 1.25 target; fair_search 0.13x [0.11, 0.15],
  fock 0.45x [0.42, 0.58], list_scan 0.81x [0.77, 0.84], non_free 0.77x
  [0.75, 0.78].

The overall target is met. 21 of the 25 measured cases are under 2.0x, and the
four that are not are named by the reference job itself (see "Per-case
bound" below): `fock_normal_order` 3.02x, `first_hit_end` 2.06x, `no_hit`
2.05x and `set_stream_prefix_50` 2.05x. Those are the recorded ratios of that
run; `fock_normal_order`'s own work has since fallen from 25.4 µs to 6.7 µs
(see "Where the normal ordering's 25 µs goes").

A reference run on 2026-12-15 (`docs/data/egison/2026-12-15-reference.tsv`,
tree 1106e0021, 20 pairs, comparator built with `nix build
.#egison-comparator`) measured overall **0.52x, 95% [0.49, 0.57]** — inside
the 1.25 target — with fair_search 0.25x, fock 0.44x, list_scan 0.84x and
non_free 0.81x. On the per-case bound, 20 of 25 are under 2.0x and five are
over: `set_stream_prefix_50` 7.11x, `fock_normal_order` 2.38x [1.75, 4.65],
`set_pairs_100` 2.34x, `first_hit_end` 2.05x and `no_hit` 2.05x. So the
overall target stays met and the milestone stays open on the per-case bound.
The run's Austral samples carry the cold first call recorded below, which is
part of why `set_stream_prefix_50` and `fock_normal_order` read high.

A rerun after the cursor-advance and single-reduction changes below
(`docs/data/egison/2026-12-15-reference-2.tsv`, tree 9d6f4d42d, 20 pairs)
measured overall **0.41x, 95% [0.37, 0.44]** — fair_search 0.16x, fock 0.47x,
list_scan 0.59x and non_free 0.63x — with **23 of 25 cases under 2.0x**:
`first_hit_end` and `no_hit` 1.67x, `set_pairs_100` 1.45x, `set_pairs_200`
0.98x, `perm2_200` 1.30x and `comb2_1600`/`comb2_3200` 0.66x. The two still
over are `set_stream_prefix_50` 4.34x [1.82, 6.95] and `fock_normal_order`
3.66x [1.94, 4.85]; both are small cases whose single-call sample is the JIT
`call` round trip (own work 1.2 µs and 6.7 µs against Sweet's 5 µs and 21 µs).
A quiet-host unpinned rerun (`-3.tsv`, 0.44x, 23 of 25) kept the same two over:
each pair's sample falls into a ~9 µs and a ~35 µs band because the two
processes of the pipe round trip migrate between CPUs.

**E5 met.** `scripts/egison-reference` now pins both implementations to one
CPU for every pair, as the plan's "one pinned reference CPU" requires (the
report header records the CPU; transport remains inside the timer). The
20-pair run on tree f3beda47d (`docs/data/egison/2026-12-15-reference-4.tsv`)
measures overall **0.27x, 95% [0.27, 0.28]** — fair_search 0.09x, fock 0.22x,
list_scan 0.53x and non_free 0.53x — with **25 of 25 cases within 2.0x**:
`first_hit_end` and `no_hit` 1.66x, `set_stream_prefix_50` 1.50x,
`perm2_200` 1.10x, `perm2_400` 1.03x, `set_pairs_100` 0.91x,
`set_pairs_200` 0.85x, `fock_normal_order` 0.83x, `comb2_3200`/`comb2_1600`
0.66x/0.65x. The report was produced with the pinning change uncommitted on
tree f3beda47d; the committed `scripts/egison-reference` adds only that
pinning on top of it.

Every case this round targeted is now under the bound: `set_pairs_100` 1.82x
[1.64, 2.00], `set_pairs_200` 1.46x, `comb2_1600` and `comb2_3200` 1.11x,
`fock_wick` 0.26x.

`set_pairs_100` closed at 1.82x, and the cause was the one the previous round
named: `total / 1000000007` twice per row was a call to
`Austral.Pervasive::trappingDivide` because the CPS instruction set had no
division. It has one now. `Compiler_cps.trapping_arith_op` maps that callee to
a `Div` node (opcode 0x0B); the JIT emits `sdiv`, but `sdiv` faults on a zero
divisor and on `i64::MIN / -1` with a hardware exception instead of the
`abort` the method promises, so `emit_trapping_div` branches to the method's
own abort first (`safestos/cranelift/src/cps.rs`). The opcode carries its
`ISA_REGISTRY` entry, its `-- op 0x0B div` line and `encdec_div` proof in
`mm0/isa.mm0` (now 24 opcodes, 27 theorems), and its census entry:
`examples/div-op` divides one runtime `Int64` by another and it joined
`scripts/cps-corpus` on 2026-12-14, so the census reads 0x0B (24 of 24) and
`mm0/clif.mm0` measures its `sdiv` form (27 forms). The rule side did not
change this round. The
representative construction is still O(n²) (27 µs of the 100-cell case) and
cannot become a hash index: `Index` and `Int64` do not convert, so a hash
position has no way back into `get`/`put`.

### What the two small over-bound cases are made of

`scripts/egison-call-split` separates the JIT `call` round trip from the
rule's own work, because a one-call row's recorded time includes both and a
batched row's does not. It times a single entry and its batched twin (the same
operation repeated 512 times inside one call), so `overhead` and `work` can be
solved for instead of assumed, and it prints two independent witnesses of the
overhead (`fo_empty`, `bs_setup_200` — they build the input and call the rule
with nothing to match).

Measured 2026-12-14 (100 warm calls per entry, median); the Fock rows were
measured again after the normal ordering's changes, which are described below:

| entry | µs | what it is |
| --- | --- | --- |
| `fo_empty` | 7.4-10.1 | call + a rule pass with 0 codes |
| `fo_bench_first` | 7.4-10.0 | one first-violation scan of 8 cells |
| `fo_bench_first_batch` | 0.06 | the same scan, 512x in one call |
| `fo_bench_order` | 13.1-17.1 | the full normal ordering of 8 codes |
| `fo_bench_order_batch` | 7.1-7.2 | the same ordering, 512x in one call |
| `bs_stream_first` | 9.3-9.8 | `streamPrefix(1)` |
| `bs_stream_prefix_50` | 10.7-11.1 | `streamPrefix(50)`, 50 rows |

So the round trip is **7.4-10.1 µs** on this host, and the two cases split very
differently:

- `set_stream_prefix_50` (11.1 µs) = 9.9 µs round trip + **1.2 µs of own
  work**. Its 2.05x is the fixed cost, not the matcher: the comparator answers
  the same 50-row prefix in 5 µs with no process boundary in the measurement.
  The 2026-12-15 unpinned rerun read 4.34x [1.82, 6.95] with the own work
  unchanged; the pinned reference-4 run reads 1.50x, still including the
  ~6 µs round trip.
- `fock_normal_order` (33.3 µs when the reference job measured it) = 7.9 µs
  round trip + **25.4 µs of own work**. Its 3.02x was a real gap in the
  16-term normal ordering (Sweet's whole case is 20 µs), not transport, which
  is why the changes below target the ordering rather than the transport. The
  ordering's own work is now 6.7 µs. The 2026-12-15 unpinned rerun measured
  its median paired ratio at 3.66x [1.94, 4.85] while its paired samples
  alternate between 18-63 µs and ~105 µs for the same 6.7 µs call: the spread
  was CPU migration in the client/server `call` round trip, not the ordering.
  The pinned reference-4 run reads 0.83x.

### Where the normal ordering's 25 µs goes

The model of the same case (`normal_order_events([2,3,4,5,6,7,8,9])`, the one
`scripts/egison-conformance` checks) counts the work: **48** recursive
`normalFold` calls, each starting with one `firstViolation` (a cursor scan of
the target), **47** of them building a child (`without` for the delta term,
`swapped` for the main one), and **16** terminal terms.

`scripts/egison-call-split` times one of each piece, 512 times in one call
(2026-12-14, on the build before the changes below):

| probe | µs | what it is |
| --- | --- | --- |
| `fo_bench_copy_batch` | 0.13 | one 8-cell copy: allocate, 8 gets, 8 puts, release (the scan no longer pays this) |
| `fo_bench_scan_batch` | 1.60 | one full cursor scan of 8 cells (28 pair comparisons) |
| `fo_bench_fold_batch` | 0.12 | one terminal checksum fold (9 `foldEvent` calls) |
| `fo_bench_allocate_batch` | 0.11 | one `allocate(8)` and its `release` |
| `fo_bench_order_batch` | 25.0 (min) / 40.2 (median) | the whole ordering 512x in one call |

Multiplying that out over the 25 µs of own work (the state before the next six
sections' changes):

| part | count | µs |
| --- | --- | --- |
| the 48 scans' copies | 48 x 0.13 | 6.2 |
| the 47 `without`/`swapped` children | 47 x ~0.13 | 6.1 |
| the scans themselves | 153 pair comparisons x 0.057 | 8.7 |
| the terminal folds | 96 `foldEvent` x 0.013 | 1.3 |
| remainder (cursor records, `release`, loop) | | ~2.7 |

So the cost is not one hot spot: **half of it is building whole arrays**
(47 arrays of 6-8 cells each, because every recursion node builds its
children), and a third is the matcher reading pairs (the DFS `advance` reads
153 pairs over the 16 terms, against 28 for a scan with no violation). The
checksum fold is 5%. Sweet runs the same algorithm in 20 µs total, so the gap
is per-element array work, not a different shape.

The batched ordering reads 40 µs as a median and 25.0 as a minimum: repeating
it 512 times in one call holds more live memory than the single call, so the
per-call figure is taken from `fo_bench_order` minus the round trip, not from
the batch.

A cold first call in a fresh server costs much more (52-120 µs here, and the
first entry asked for pays the most), which is page-in and symbol binding, not
the rule; the reference job's per-pair samples include some of it. Neither
decomposition changes a threshold: the recommit is `--enforce-bound`'s. Its
blocker was `fock_normal_order`'s own work, and the eleven changes below took
that from 25.4 µs to 6.7 µs. The pinned 2026-12-15 reference-4 run reads
0.83x for `fock_normal_order`, 25 of 25 cases within bound and overall 0.27x
[0.27, 0.28] inside the 1.25 target; the earlier unpinned rerun read 3.66x
for the same ordering because its samples carried the cross-core round trip.

### The 2026-12-15 cursor and checksum changes

Two hand changes in `scripts/egison-gen` closed the remaining code gaps. The
list-pairs cursor stores its `breadth` flag in `startWith`/`rewind` and emits a
straight-line DFS `advanceRow` instead of calling `isBreadthFirst` on the
strategy union and running a one-step `searching` loop per row; a 5.1M-row
`first_hit_end`/`no_hit` scan fell from 48.2 to 40.7 ms (warm 21-sample bench,
48.2 to 48.3 ms before). The row checksum of `foldRows` (every generated rule)
now reduces once per row — `total*131 + row`, then one division — because
`total` is already under the modulus when a row starts and the result is the
manifest's own formula; the earlier two-step form paid a second division per
row. Measured on the same warm bench with all 34 frozen checksums and the
conformance suite unchanged: `comb2_3200` 49.8 -> 29.5 ms, `comb2_1600` 12.6
-> 7.7 ms, `set_pairs_100` 0.122 -> 0.080 ms, `set_pairs_200` 0.500 -> 0.298
ms, `set_repeat_400` 0.563 -> 0.363 ms, `unordered_raw_400` 0.78 -> 0.505 ms
and `perm2_400` 1.87 -> 1.65 ms.

### The scan stopped copying the string

`firstViolation` copied the target because `finish` releases the buffer a
cursor consumes. The generated rules also export `finishKeeping`, which gives
the target back, and the scan only reads, so the scan runs over the caller's
own cells now (`examples/egison/FockOrderRunner.aum`). The 48 scans a normal
ordering makes no longer each allocate, fill and release an 8-cell array.

Measured on the same day, 100 warm calls per entry:

| entry | before | after the copy | after the code test | after the strategy | after the stop | after the child builds | after the row test | after the in-place children | after the narrowed passes | after the one-pass delta |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `fo_empty` (round trip) | 7.8 | 10.0 | 7.3-7.7 | 7.7-10.1 | 9.8-10.1 | 8.1-10.1 | 9.5-10.2 | 9.4-10.0 | 7.7-10.1 | 7.4-7.7 |
| `fo_bench_order` | 33.3 | 32.1 | 26.9-27.0 | 21.5-23.9 | 21.8-22.1 | 18.6-20.6 | 17.0-19.7 | 17.6-17.9 | 15.4-17.9 | 13.1-14.8 |
| `fo_bench_order` own work | 25.4 | 22.0 | 19.4-19.5 | 13.9-14.4 | 12.0 | 10.9 | 9.5 | 8.2 | 7.8 | 7.1 |
| `fo_bench_order_batch` (min) | 25.0 | 22.0 | 19.1 | 13.8-14.0 | 12.2 | 11.0-11.1 | 9.4-9.5 | 8.1-8.2 | 7.7-7.8 | 7.1-7.2 |

The round trip is host-load dependent (7.3-10.1 µs across five runs of the
same binary), so the figures to compare between runs are the own work and the
batch minimum. Removing the copies is **about 3 µs of the 25** (22.0 against
25.0), not the 6.2 the isolated copy row multiplies out to: that probe pays a
hot allocator that returns the same block each time, while the recursion keeps
several arrays live at once, so 0.13 µs over-states one copy's cost there.
`copyCells` stays in the runner as the probe for both.

### The code test ran on every cursor row

`firstViolation` asked for the first adjacent Annihilate-then-Create pair with
`(rightPos = leftPos + 1) and (opOf(left) = 0) and (opOf(right) = 1)`. `and`
lowers to opcode 0x16, which reads both sides, so `opOf` ran on every row the
cursor yields, not only on the adjacent rows. The DFS cursor yields n(n-1)/2
rows per scan and only n-1 of those are adjacent, so most of that decoding was
thrown away. Nested `if`s test the position first and decode only the adjacent
rows. The events and the checksum do not change.

That is **another 3 µs of the ordering's own work** (19.1-19.5 against 22.0),
so that change and the copy together take 5.9 µs off the original 25.

### The scan asks the rule for breadth-first

The rule's default order is depth-first, which visits `(0,1)`, then `(0,2)`
through `(0,n-1)`, then `(1,2)` and so on. The scan accepts only adjacent rows,
so most of the 153 rows a normal ordering reads were read and thrown away.
Breadth-first visits every adjacent row first (`(0,1)`, `(1,2)`, ...,
`(n-2,n-1)`) and only then the wider rows, so a scan that finds a violation
stops before it reads a non-adjacent row. Both orders visit the adjacent rows
in position order, so both return the same pair; only the work differs. The
scan names the strategy with `startWith(cells, count, BreadthFirst())`; the
rule file is unchanged.

That is **5.3 µs more** (13.8-14.4 against 19.1-19.5).

### The scan stops when every adjacent row has been read

Breadth-first alone leaves the scans that find nothing walking to `Done` over
all n(n-1)/2 rows, and 16 of the 48 scans a normal ordering makes are terminal
ones. A string of `count` cells has `count - 1` adjacent pairs, so once the
scan has read that many adjacent rows and none of them is a violation, the
answer is -1 and the wider rows cannot change it. The scan counts them and
stops there. The saving depends on breadth-first's order; if the rule yielded
the adjacent rows in another order the count would not be reached and the scan
would run to `Done`, as before, so a change of order costs speed and never a
wrong answer.

That is **1.8 µs more** (12.0 against 13.9-14.4). The four changes together
take 13.4 µs off the original 25.4. At that point the ordering's own work was
below one JIT round trip, and at 21.8-22.1 µs for the one call the 3.02x would
read about 2.0x, which is at the bound rather than clear of it.

### The child builds stopped decoding

`without` and `swapped` rebuilt every cell with `(newPos * 64) + codeOf(cell)`,
which decodes with a division and re-encodes with a multiply, per cell, for the
47 children a normal ordering builds. Neither step is needed:

* a survivor in `swapped` keeps its code and its position, so its cell is
  unchanged; the two exchanged cells read their neighbour's cell and correct
  the position part by 64, one way or the other;
* a survivor in `without` keeps its code and moves two positions down, so its
  new cell is its old cell minus `2 * 64`.

Both functions now copy cells and adjust the ones that move, with no division
and no multiply by the position. The cells are the same cells as before.

That is **1.1 µs more** (11.0-11.1 against 12.2). The terminal fold had the same
pattern (`codeOf` per cell, where the position is the loop index), and turning
it into `cell - index * 64` did **not** measure: 11.08 against 11.13 on the
batch minimum is inside the run-to-run spread, so it is kept as a
simplification and not counted as a saving.

### The scan stopped building a value per row

`advance` reports each row as a `Verdict`, and a `Found` value is an allocation,
so the scan paid one allocation per row it read. The rule also exports
`advanceRow` (`true` or `false`, with the row left in the cursor) and
`rowLeft`/`rowRight`, which its own docstring describes as saving exactly that
allocation. `firstViolation` uses those now; the loop ends when `advanceRow`
reports `false`, so the `Done` and `Limit` arms are gone too.

That is **1.6 µs more** (9.4-9.5 against 11.0-11.1).

### The child builds stopped allocating

Every child of the fold was a fresh `allocate`: 47 of them for 8 codes, and one
`allocate(8)` with its `release` measured 0.10 µs, so about 4.6 µs of the
ordering was memory that a recursive step threw away again. The children are
now built **inside the caller's own cells** and undone after the recursion:

* `swapPair` exchanges the two cells of the violation in place and returns the
  code it took from `pos`; `unswapPair` puts it back;
* `dropPair` compacts the tail two positions down in place (the same pass the
  old `without` did into a new buffer), and `restorePair` puts the two dropped
  codes back and moves the tail up again.

One detail decided the shape of the code: the violation's position is an
`Int64` (`violation / 100`) and a cell index is an `Index`, so a pass cannot
start at `pos`. `toIndex` would convert it, but the JIT has no symbol for
`Austral.Pervasive::toIndex`, so the conversion aborts the compile. Each pass
instead walks the cells from 0 with an `Int64` mirror of the position, which is
what `swapped` and `without` already did.

That is **1.3 µs more** (8.1-8.2 against 9.4-9.5), less than the 4.6 µs the
allocation count suggested: the swap and its undo are two passes over the
string where the old `swapped` was one, and a delta child reads its two dropped
cells with `cellAt` first (the next section removes that). `fo_bench_copy_batch` and
`fo_bench_allocate_batch` stay as probes of what nothing pays now.

### The passes stopped at the pair, and the fold stopped dividing twice

Three smaller costs were left from those changes:

* `swapPair` and `unswapPair` wrote two cells but walked the whole string to
  find them. Only the pair changes, so each pass now stops once the cell at
  `pos + 1` is written. `dropPair` and `restorePair` still walk the string,
  because they move the tail.
* `foldEvent` reduced modulo 1000000007 twice per event. The second reduction
  only needs to add a value below 101 to a number below the modulus, so one
  subtraction replaces it; the first reduction keeps its division, because
  `acc * 131` needs one.
* a delta child read its two dropped cells with `cellAt` (a pass each) before
  `dropPair` walked the string again. `dropPair` now returns the two codes,
  packed as `first * 64 + second` (a code is below 64 by the cell encoding), so
  each cell is read once; `restorePair` unpacks them. Both passes count the
  cells before `pos` instead of copying them, because the head does not move,
  and `cellAt` is gone.

That is **0.9 µs more** (7.1-7.2 against 8.1-8.2). The fold probe alone falls
from 0.12 to 0.10 µs, which is the second change's share.

Those ten changes together take 17.9 µs off the original 25.0 µs, and the
ordering's own work is now about one JIT round trip. The 2026-12-15 unpinned
reference run, with the cursor reuse included, read 2.38x [1.75, 4.65], down
from 3.02x and still over the 2.0 bound; the pinned reference-4 run reads
0.83x.

All 34 frozen checksums still reproduce (`python3 scripts/egison-bench
--check`), and `scripts/egison-conformance` still agrees with its Python
oracle.

### Where the 7.1 µs went, and the cursor reuse

A second decomposition of the batched ordering (`fo_bench_order_batch`
7.119 µs minimum, on a host with a load average of 9.9 — the batch minima
were unchanged from the idle runs, so load moved the single-call medians, not
these):

| part | measured probe | count | µs | share |
| --- | --- | --- | --- | --- |
| the 48 cursor scans | `fo_bench_first_batch` 0.059 | 48 | 2.8 | 40% |
| the 16 terminal folds | `fo_bench_fold_batch` 0.097 | 16 | 1.6 | 22% |
| the 47 child passes and the loop | remainder | | 2.7 | 38% |

Read the scan row as a floor. `fo_bench_first_batch` times one
`firstViolation` on a prebuilt string that fails early, so a scan that walks
further costs more: a scan all the way to `Done` over 8 cells is
`fo_bench_scan_batch` 0.581 µs. The ordering's scans sit in between — the
deepest ones read few rows because a violation is near the front — so the
48 scans cost at least 2.8 µs and the two rows above bound the remainder from
the other side. The fold row is not a bound: 16 terminals of 9 `foldEvent`
calls each is the count the model gives, and `fo_bench_fold_batch` times
exactly one of them.

That scan row split again, because most of a scan was not a pair read. A
scratch probe (`fo_bench_setup_batch`, 512 iterations of `startWith`,
`rowLeft`, `rowRight`, `finishKeeping` and one `get` over the same prebuilt
string, measured the same way as the rows above and then removed) reads
0.0394 µs against 0.0641 for `fo_bench_first_batch` and 0.0526 for
`fo_bench_allocate_batch` on that run. So about three fifths of each scan was
the cursor's own allocation and hand-back: the 48 cursors carried roughly
1.9 µs and the per-row work about 1.2 µs. That was the largest single item
left.

#### The scan reuses one cursor

The generated list rule now exports `rewind(cursor: &![Cursor, R], count: Index,
strategy: SearchStrategy)`, which puts the count, the strategy, the position,
the inner index and the two row fields back to `startWith`'s values in place.
It is emitted to `ListPairs` only, from `scripts/egison-gen`. `FockOrderRunner`
creates one cursor per normal ordering and threads it by borrow through
`normalFold` and `firstViolation`; each scan rewinds it, so an ordering
allocates one cursor instead of 48.

Measured 2026-12-15, two runs of `scripts/egison-call-split --cold 0` (100 and
200 warm calls per entry):

| entry | before | after |
| --- | --- | --- |
| `fo_bench_first_batch` (min) | 0.059 | 0.05 |
| `fo_bench_order_batch` (min) | 7.1-7.2 | 6.67-6.68 |
| `fo_bench_order_batch` (median) | | 6.73-6.74 |
| `fo_bench_order` single call | 13.1-14.8 | 14.22 |
| `fo_bench_order` own work (call-split) | 7.1 | 6.39-6.68 |

That is about **0.45 µs**, not the 1.9 µs the setup probe suggested: the
allocation is gone, but `rewind` is still a generic call that writes six fields
through the borrow. Forty-eight scans at 0.05 µs are 2.4 µs of the remaining
6.67 µs; the 16 terminal folds are 1.6 µs and the 47 child passes and the loop
are about 2.7 µs, as before.

The borrow threading needed a compiler bug fixed first. A region-polymorphic
function that calls itself was refused with `No binding for this parameter: R`.
A region parameter never needed an inference binding, because `make_substs`
erases every region to the static region; `check_bindings` in
`lib/TypeCheckExpr.ml` required one anyway. A recursive call matches the
callee's region parameter against the caller's own variable, and
`match_type_var` deliberately adds no binding when the two sides are the same
variable, so every self-recursive region-polymorphic function was refused. The
check now skips a `RegionUniverse` parameter; a recursive `generic [T: Type]`
call is still refused the same way, which is a separate limitation that is not
fixed.

All 34 frozen checksums still reproduce (`python3 scripts/egison-bench --check`)
and `scripts/egison-conformance` still agrees with its oracle after the change.

So the matcher's own pair reads are now the largest single part, and the
terminal fold is a fifth. Neither is in the runner: the scans are
`startWith`/`rewind`/`advanceRow` calls from `stdlib/egison/rules/ListPairs.aum`,
which `scripts/egison-gen` generates, and the fold is one division per event,
the floor for `acc * 131 mod 1000000007` with the opcodes the JIT has. A
further cut of the scans means changing the generated rule or its pattern, not
this file.

### E6: worker/wrapper specialization of the generated accessors

The current profile's largest row in generated code is the cursor scans (2.4 µs,
36% of the normal ordering's 6.7 µs) in `ListPairs.aum`. The matching technique
row is worker/wrapper specialization: `rowLeft`, `rowRight`, `streamRowLeft`,
`streamRowRight` and `streamReach` are one-expression field reads on a borrowed
cursor, and the cursor record's fields are private to the rule module, so a
caller pays a call for each read.

`--egison-specialize` is a compiler flag (off by default; the Egison scripts
forward it when `EGISON_SPECIALIZE=1`). It runs an AST-to-AST pass on the typed
module and replaces a call to one of those generated helpers with the helper's
own typed field read, already type-checked and linearity-checked in the rule
module. Only a function declared in an `Egison.Rules.*` module with one
region-polymorphic value parameter and a single `return cursor->field;` is a
candidate; every other function is left alone, and the default path is
unchanged.

Both modes pass the whole E2/E3 corpus (`scripts/egison-conformance`) and all 34
frozen checksums (`scripts/egison-bench --check`), and the hardware gate admits
all eight rule modules and their consumers in both modes. The pass adds no
opcode or CLIF form: `scripts/isa-census` reports the emitted opcodes covered
in both modes (full corpus: 24 distinct, 24 declared) and `scripts/clif2mm0
--write` rewrites `mm0/clif.mm0` identically (27 forms, 1110 instructions).

The named probe is `fo_bench_order_batch`. Pinned to CPU 0 with `taskset -c 0
scripts/egison-call-split --iterations 30 --cold 0` on 2026-12-15, its batch
minimum falls from **6.53 µs to 6.42 µs** (median 6.55 to 6.45 µs); an
alternated 25-round A/B in one process agrees (`fo_bench_order_batch` minimum
6.554 to 6.414 µs, `fo_bench_first_batch` 0.0492 to 0.0479 µs).

### Fold-loop changes after the pinned reference (2026-12-16/17)

The set representative build in `scripts/egison-gen` (`SET_BUILD_REPRESENTATIVES`)
now uses direct pointer reads and a running-maximum fast path, so a strictly
increasing target skips the seen-scan. Measured alone, the build falls from
43.6 to 7.0 µs minimum. The same generated set rules then got the direct DFS
fold loop and the delayed checksum reduction described in the code comments.
On `bs_pairs_200` the batch median over 64 repeats falls from 228.77 to
197.54 µs (minimum 227.09 to 196.22 µs), with the checksum `0x47ecc0d00`
unchanged.

The list-pairs fold loop (`LIST_PAIRS_FOLD_LOOP`) now delays the checksum
reduction for small non-negative target cells in the same way: `total` stays
congruent modulo 1000000007 and is divided only when it exceeds 5e15, with a
final reduction after the nested loop. A target with any value below 0 or
above 1000000000 keeps the old per-row path. Measured on `bl_comb2_1600` in
two alternating server runs: median 7.3862 to 6.2561 ms (minimum 7.3319 to
6.1901 ms), checksum `950140535` unchanged.

The multiset-pairs fold loop (`MULTISET_PAIRS_FOLD_LOOP`) now walks the DFS
`count x count` product directly with `i = j` skipped, and delays the checksum
reduction in the same way. Breadth-first and cells outside the small
non-negative range keep the old `advanceRow` path. In two alternating server
runs on CPU 0, `bm_perm2_200` median fell from 0.406-0.407 to 0.214 ms and
`bm_perm2_400` from 1.610-1.611 to 0.833-0.837 ms, with checksums `629924559`
and `91252626` unchanged.

`BenchDedup`'s `dedup` loop now uses `advanceRow`/`rowLeft`/`rowRight` instead
of `advance`, so the list-pairs cursor no longer builds a `Found` verdict per
row. In two alternating server runs on CPU 0, `bd_dedup_200` median fell from
0.383-0.387 to 0.2676-0.2678 ms and `bd_dedup_400` from 1.518-1.528 to
0.971-1.047 ms, with checksums `97261527` and `404013163` unchanged.

`BenchDedup.dedup` now reads and writes the `seen` marker table through one
`Pointer[Int64]` and one `Address[Int64]` taken from `addressOf(seen)`,
instead of calling `get`/`put` twice per row in the inner loop. In one
alternating server run on CPU 0 (40 calls each), `bd_dedup_200` median fell
from 0.2340 to 0.1967 ms (minimum 0.2309 to 0.1948 ms) and `bd_dedup_400`
from 0.8964 to 0.7480 ms (minimum 0.8902 to 0.7392 ms), with checksums
`97261527` and `404013163` unchanged.
`python3 scripts/egison-gen --check` passes, and these changes keep all 34
frozen checksums and the conformance oracle unchanged.

`BenchDedup` now inlines its `firstSeen` helper into the `dedup` loop, so it
no longer calls a helper once per row. In one alternating server run on CPU 0
(40 calls each), `bd_dedup_200` median fell from 0.2482 to 0.2323 ms (minimum
0.2432 to 0.2283 ms) and `bd_dedup_400` from 0.9539 to 0.8931 ms (minimum
0.9436 to 0.8838 ms), with checksums `97261527` and `404013163` unchanged.

`BenchSet.streamPrefix` now delays its stream checksum reduction in the same
way instead of dividing twice per row. It accumulates
`total*131 + left*31 + right`, reduces only above 5e15 and reduces once after
the loop. In two alternating server runs on CPU 0, `bs_stream_prefix_50`
median fell from 6.719/6.771 to 6.563/6.667 µs (minimum 6.614/6.562 to
6.406/6.562 µs), and `bs_stream_first_batch` (512 repeats) fell from
21.8-22.0 to 21.1-21.2 µs, with checksum `745447649` unchanged.

`FockPairsRunner.wick` now uses `advanceRow`/`rowLeft`/`rowRight` instead of
`advance`, so the multiset cursor no longer builds a `Verdict` per row on that
path. In two alternating server runs on CPU 0, `fp_bench_wick_batch` (512
operations) median fell from 861.572/862.978 to 763.992/761.935 µs (minimum
850.739/851.363 to 749.070/749.487 µs, about 11.6% lower), and
`fp_bench_wick` from 7.864/7.813 to 7.500/7.552 µs, with checksums
`19802807808` and `38677359` unchanged.

`TwinPrimeRunner.TwinPrefix`/`tp_first` and `SexyPrimeRunner.sp_first` now use
`advanceStreamRow`/`streamRowLeft`/`streamRowRight` instead of `advanceStream`.
This removes the per-row `Verdict` allocation. In two alternating server runs on
CPU 0, `tp_first_batch` (512 operations) median fell from 35.885/35.937 to
30.365/30.417 µs, `sp_first_batch` from 52.293/51.876 to 47.188/47.136 µs, and
`tp_scale` from 48.907/48.907 to 48.125/47.813 µs. `sp_scale_50`/`sp_scale_128`
already used the row path and stayed the same (about 20.9 and 71.2 µs).
Checksums `50176`, `281225786`, `84992`, `756875008` and `622269045` were
unchanged.

`LIST_PAIRS_FOLD_LOOP` now reads target cells through one `Pointer[Int64]`
embedded from `addressOf(c.target)` instead of calling `get` in the pre-scan
and the nested loop. In two alternating server runs on CPU 0, `bl_comb2_1600`
median fell from 6.2432/6.2146 to 5.3169/5.2876 ms, `bl_comb2_3200` from
24.8781/24.8119 to 21.2213/21.1585 ms, and `bl_unordered_raw_400` from
0.3956/0.3964 to 0.3355/0.3357 ms, with checksums `950140535`, `757650442`
and `673844846` unchanged.

The same pointer read now serves `MULTISET_PAIRS_FOLD_LOOP`, with the
`Unsafe_Module` pragma and `Austral.Memory` import on that template. In two
alternating server runs on CPU 0, `bm_perm2_200` median fell from
0.2139/0.2139 to 0.1720/0.1717 ms, `bm_perm2_400` from 0.8327/0.8327 to
0.6709/0.6707 ms, and `bm_perm2_duplicate_batch` from 0.2601/0.2597 to
0.2568/0.2564 ms, with checksums `629924559`, `91252626` and `239051665920`
unchanged.

The generated set stream breadth-first loop now updates its `sum`/`index`
state in local variables and stores them once, drops the unreachable
`i > sum` guard, and stores `seriesReach` directly. In two alternating
server runs on CPU 0, `bs_stream_prefix_50` median was 6.8/6.7 µs before and
6.7/6.7 µs after, and `bs_stream_first_batch` median fell from 21.1/21.2 to
20.8/20.9 µs, with checksums `745447649` and `0` unchanged.

The generated list-pairs cursor now keeps the embedded `Pointer[Int64]` of its
target, built once in `startWith`, so `advanceRow` (both orders) and the DFS
fold loop read `cursor->base` instead of calling `addressOf` and `@embed` per
row. On CPU 0, three alternating server runs kept `bl_first_end` at median
30.279-30.357 ms before and 28.862 ms after (minimum 30.181-30.236 to
28.775 ms), and `bl_none` at median 30.279-30.357 ms before and 28.933 ms after,
with values `102337` and `-1` unchanged.

The generated set stream's ascending loop now skips the retry loop when both
representative conditions are always true (the `set_pairs` rule), drops the
zero left-index multiply and returns directly. In a scratch 512-repeat
`streamPrefix(50)` probe on CPU 0 with alternating servers, the median fell
from 273.024 to 257.008 µs (5.9% lower), with checksum `745447649` unchanged.

`normalFold`'s inlined adjacent scan now reads one right cell each step and
checks `leftCode < 16 and rightCode >= 16` in one branch, with no separate
reload after a Create left cell. In two alternating server runs on CPU 0,
`fo_bench_order_batch` (512 repeats) median fell from 589.7 to 580.6 µs
(minimum 583.5 to 575.3 µs), with checksum `425776518656` unchanged.

`FockOrderRunner.firstViolation` now uses one `while i < last` loop condition
and returns on the first violation instead of carrying a `running` flag and a
per-iteration bounds check. In two alternating server runs on CPU 0 (25 calls
each), `fo_bench_first_batch` median fell from 14.896 to 14.583 µs (minimum
11.302 to 10.625 µs) and `fo_bench_first` from 6.875 to 6.771 µs (minimum
6.302 to 6.303 µs), with values `5632` and `11` unchanged.

`normalFold`'s inlined terminal fold now handles 4-cell and 6-cell terms
directly, skipping the loop setup and remainder branch that the general path
pays for every terminal. In one alternating server run on CPU 0 (30 calls
each), `fo_bench_order_batch` median fell from 584.36 to 570.14 µs (minimum
575.79 to 557.87 µs), with checksum `425776518656` unchanged.

`FockOrderRunner` now encodes its cells as `position * 64 + 2 * mode +
32 * op`, so the Create test is still one comparison and the event code is the
code itself (Annihilate) or the code minus 31 (Create), with no multiply per
code. In one alternating server run on CPU 0 (30 calls each),
`fo_bench_order_batch` median fell from 567.7 to 560.9 µs (minimum 559.7 to
551.6 µs), `fo_bench_fold_batch` from 25.4 to 22.0 µs (minimum 21.1 to
19.8 µs), and `fo_bench_first_batch` from 14.8 to 13.8 µs (minimum 10.6 to
11.0 µs), with checksums `425776518656`, `418082585088` and `5632` unchanged.

`normalFold` now also computes a two-cell equal-mode pair directly: its delta
term is empty and the swapped pair has no violation, so both appends are built
without two recursive scans or array shifts. In one alternating server run on
CPU 0 (30 calls each), `fo_bench_order_batch` median fell from 561.5 to
553.3 µs (minimum 551.5 to 544.3 µs), with checksum `425776518656` unchanged.

`normalFold`'s inlined adjacent scan no longer keeps a separate position
counter or adds 64 to the base inside each subtraction: every caller passes
the same number for `fromIndex` and `fromPos`, so the position is the index
itself, and `baseCell` is the right cell's base. In one alternating server run
on CPU 0 (30 calls each), `fo_bench_order_batch` median fell from 550.4 to
533.8 µs (minimum 540.4 to 521.9 µs), with checksum `425776518656` unchanged.

`normalFold` now reads plain codes (`2 * mode + 32 * op`) instead of
position-encoded cells. Its callers (`fo_hamiltonian`, `fo_guard`,
`fo_guard_later`, `fo_bench_order`, `fo_bench_order_batch`) put the codes
directly, so the scan needs no `baseCell` subtraction, the terminal fold
subtracts no `index * 64`, and the in-place shift and swap passes move cells
without ±128. The probes that read position-encoded cells through the cursor
(`fo_bench_first`, `fo_bench_scan_batch`, `fo_bench_copy_batch`) keep their
targets unchanged. On CPU 0, `taskset -c 0 python3 scripts/egison-call-split
--iterations 100 --cold 0` reads `fo_bench_order_batch` 1.03 µs before and
0.83 µs after (minimum 1.01 to 0.83 µs), with checksum `425776518656`
unchanged; `python3 scripts/egison-bench --check` reproduces all 34 frozen
checksums and `scripts/egison-conformance` still agrees with its oracle.

The generated set rules now export `foldStreamPrefix`, which runs the stream
loop inside the rule module and accumulates `SumOf`/`ChecksumOf` without one
cursor step and two field reads per row. `BenchSet.streamPrefix` calls it.
In one alternating server run on CPU 0 (200 calls each),
`bs_stream_prefix_50` median fell from 12.396 to 10.469 µs (minimum 9.219 to
9.062 µs) and `bs_stream_first_batch` median from 25.626 to 24.376 µs (minimum
23.386 to 21.719 µs). The pinned `scripts/egison-call-split --iterations 100
--cold 0` run reads `bs_stream_prefix_50` own work 0.30 µs from 0.40 µs, with
all 34 frozen checksums unchanged and `scripts/egison-conformance` still green.

The generated `foldStreamPrefix` now omits its unused `reach` updates and the
descending loop's no-op `sum := sum`/`i := i` assignments. In a scratch
512-repeat `streamPrefix(50)` probe on CPU 0 with alternating servers, the
median fell from 165.835 to 158.205 µs (minimum 158.127 to 156.981 µs). The
pinned `scripts/egison-call-split --iterations 100 --cold 0` run reads
`bs_stream_prefix_50` own work 0.20 µs from 0.30 µs, and `scripts/egison-gen
--check`, all 34 frozen checksums and `scripts/egison-conformance` still pass.

`normalFold`'s terminal count chain now tests the common even counts first
(4, 6, 2, 0, 1). In a scratch `fo_bench_order_batch` probe on CPU 0 with
alternating servers, the median fell from 433.026 to 429.067 µs (minimum
427.609 to 421.983 µs). The pinned `scripts/egison-call-split --iterations
100 --cold 0` run reads `fo_bench_order_batch` 0.82 µs (minimum 0.82) from
0.83 µs (minimum 0.83); that whole-binary reading is within noise. All 34
frozen checksums and `scripts/egison-conformance` still pass.

The generated `ListPairs` rule now exports a `Row` record and
`advanceRowInto(cursor, row)`, which writes the next row's values into
caller-owned storage and saves the `rowLeft`/`rowRight` calls per row.
`BenchList.firstWithSum` uses it. In one alternating server run on CPU 0
(15 calls each, full 5,118,400-row scans), `bl_first_end` median fell from
28.85 to 22.74 ms (minimum 28.67 to 22.62 ms) and `bl_none` from 28.80 to
22.79 ms (minimum 28.65 to 22.64 ms), with values `102337` and `-1`
unchanged. All 34 frozen checksums and `scripts/egison-conformance` pass.

The generated `foldStreamPrefix` now branches on the fold mode once and runs a
SumOf or ChecksumOf copy of each ascending loop, so no row tests the mode
union. In a scratch 512-repeat `streamPrefix(50)` probe on CPU 0 with
alternating servers, the median fell from 0.1593 to 0.1504 ms (minimum 0.1550
to 0.1465 ms). The pinned `scripts/egison-call-split --iterations 100 --cold
0` run reads `bs_stream_prefix_50` own work 0.25 µs from 0.30 µs. All 34 frozen
checksums and `scripts/egison-conformance` still pass.

`normalFold` now keeps the found violation position as an `Index` instead of
converting it through `Int64` and back, and clamps the next scan start with an
`Index` comparison. In one alternating server run on CPU 0 (25 calls each) of
`fo_bench_order_batch`, the median fell from 0.4356 to 0.3993 ms (minimum
0.4278 to 0.3923 ms); the pinned `scripts/egison-call-split --iterations 100
--cold 0` run reads 0.76 µs (minimum 0.76) from 0.82 µs (minimum 0.82). All 34
frozen checksums and `scripts/egison-conformance` still pass.

The generated `set_pairs` DFS fold now reads its representative list through
a direct pointer instead of `get(c.reps, ...)` calls per row. In one
alternating server run on CPU 0 (21 calls each), `bs_pairs_100` median fell
from 0.0614 to 0.0528 ms (minimum 0.0577 to 0.0486 ms), `bs_pairs_200` from
0.2098 to 0.1766 ms (minimum 0.2030 to 0.1729 ms) and `bs_repeat_400` from
0.2561 to 0.2255 ms (minimum 0.2492 to 0.2206 ms), with values `74159473`,
`301674548` and `301674548` unchanged. All 34 frozen checksums and
`scripts/egison-conformance` still pass.

The generated `set_pairs` and `multiset_pairs` DFS folds now branch on the
fold mode once and run a SumOf or ChecksumOf copy of the nested loops, so no
row tests the mode union. In one alternating server run on CPU 0 (21 calls
each), `bs_pairs_100` median fell from 0.0529 to 0.0456 ms (minimum 0.0489 to
0.0417 ms), `bs_pairs_200` from 0.1805 to 0.1479 ms (minimum 0.1730 to 0.1441
ms), `bs_repeat_400` from 0.2264 to 0.1947 ms (minimum 0.2193 to 0.1905 ms),
`bm_perm2_200` from 0.1759 to 0.1595 ms (minimum 0.1719 to 0.1550 ms),
`bm_perm2_400` from 0.6763 to 0.6014 ms (minimum 0.6659 to 0.5936 ms) and
`bm_perm2_duplicate` from 0.0111 to 0.0103 ms (minimum 0.0068 to 0.0064 ms),
with all values unchanged; `bm_perm2_duplicate_batch` read 0.2638 to 0.2680
ms (1.6% higher, near the noise). All 34 frozen checksums and
`scripts/egison-conformance` still pass.

The generated `list_pairs` DFS fold now branches on the fold mode once and
runs a SumOf or ChecksumOf copy of its nested loops. In one alternating
server run on CPU 0 (11 calls each), `bl_comb2_1600` median fell from 5.2828
to 4.3193 ms (minimum 5.2654 to 4.3094 ms) and `bl_comb2_3200` from 21.0562
to 17.2031 ms (minimum 21.0170 to 17.1654 ms), with values `950140535` and
`757650442` unchanged. All 34 frozen checksums and
`scripts/egison-conformance` still pass.

The three generated DFS fold loops now check one threshold instead of
`(not small) or (total > limit)` per row: the threshold is `5000000000000001`
for small cells and the `Int64` minimum for the fallback, where `total >=
threshold` is always true (exact for every `Int64`). In a 25-call alternating
server run on CPU 0, medians fell on all tested entries: `bl_comb2_3200`
17.2677 to 17.1993 ms, `bs_pairs_200` 0.0800 to 0.0794 ms, `bs_repeat_400`
0.2856 to 0.2847 ms, `bm_perm2_400` 0.2859 to 0.2847 ms, `bm_perm2_duplicate`
0.0104 to 0.0102 ms, and `bm_perm2_duplicate_batch` 0.2668 to 0.2628 ms, with
all values unchanged. All 34 frozen checksums and
`scripts/egison-conformance` still pass.

The generated `multiset_pairs` DFS fold now splits its inner loop around the
diagonal (`j < i` and `j > i`) instead of testing `j /= i` per row. In a
19-call alternating server run on CPU 0, `bm_perm2_200` median fell from
0.1586 to 0.1469 ms (minimum 0.1545 to 0.1428 ms), `bm_perm2_400` from 0.5987
to 0.5511 ms (minimum 0.5920 to 0.5452 ms), and `bm_perm2_duplicate` from
0.0109 to 0.0103 ms; `bm_perm2_duplicate_batch` stayed flat (0.2638 to
0.2641 ms, near noise). All values were unchanged, all 34 frozen checksums
reproduce, and `scripts/egison-conformance` still passes.

### Per-case bound

The reference job names the cases that miss the bound, so a red or warning run
says *which* case failed without reading the table. `scripts/egison-reference`
prints a per-case table sorted worst-first (`id`, family, ratio, bound,
verdict) and, with `--annotations`, one `::warning` per case over `--bound`
(default 2.0). `.github/workflows/egison-reference.yml` passes it, puts the
table in the job summary on its own, and keeps `--enforce-bound` behind a
`workflow_dispatch` input: the scheduled run reports over-bound cases as
warnings rather than failing every week, and dispatching with `enforce_bound`
turns the same table into exit 1. With reference-4's 25 of 25 within bound,
E5 is met; the report's own `# Per-case
threshold` section carries the same verdicts, so a committed recording states
them too.

`scripts/egison-batch-threshold` is the regression test on the batched rows:
it re-measures every `entry_batch` row (checking the checksum and
`expected_batch = expected * repeat`), runs the comparator once per sample, and
requires the per-operation time to stay under 2.0x. The workflow runs it before
the 20-pair job, so a batch entry that drifts fails in minutes, not after an
hour. A row whose comparator time rounds to 0 µs (measured on `fock_wick`'s
single pair, 1 µs) is reported as a `[gap]` instead of being divided by zero.

When 2026-12-13's batched rows were measured this way they were all within the
bound: `fock_wick` 0.41x, the six single-result rows 0.03x-1.16x.

The pinned comparator is available through `nix build .#egison-comparator`;
where it is not built, its absence is a reported gap, never a pass. Every
other stage's exit test passes through the release JIT.

### Sweet Egison comparator

`examples/egison/comparator/EgisonComparator.hs` is the reference half: the same
25 rule-side workloads expressed with sweet-egison's `List`, `Multiset` and
`Set` matchers and `dfs`/`bfs`. `flake.nix` builds it as
`packages.egison-comparator` on the pinned toolchain (sweet-egison 0.1.2.1, GHC
9.10.3, `-O2`), and `devShells.egison` carries it next to the harness:

```sh
nix build .#egison-comparator
nix develop .#egison -c scripts/egison-compare \
  --austral docs/data/egison/2026-12-12-bench.tsv
```

`scripts/egison-compare` fails when a checksum disagrees with the frozen
manifest (the differential), samples each workload in a fresh process (the
timing), and with an Austral-side report prints the per-row ratio and its
geometric mean per family. `--require` makes a missing comparator exit 2, for a
job that must not pass without it. The measured report is
`docs/data/egison/2026-12-12-compare.tsv`: all 25 checksums agree, and the
Austral/Sweet ratio is 0.95× overall — 1.48× on list scans, 1.74× on non-free
collections, 4.25× on Fock and 0.19× on fair search. The overall is lower than
the 2026-12-11 snapshot (6.9×) because the set rows stopped paying the cubic
representative scan and the list fold stopped stepping; the absolute times
fell (see the profile file). The one-row batching then moved the whole
fair-search family below 1×, so treat the family figure as "the operations are
sub-microsecond", not as a search advantage: the 50-row set stream is still
5.2×, and the prime-prefix rows remain 0.1–0.8× because the comparator
enumerates primes and the rule scans the odd series.

`scripts/egison-reference` is the plan's reference job. It alternates the
comparator and the Austral measurement over 20 pairs (a fresh process per
sample), verifies the comparator's checksums on every run, keeps the raw
pairs, and publishes the per-case median ratios with paired bootstrap 95%
intervals (10 000 resamples, recorded seed). Its report is
`docs/data/egison/2026-12-15-reference-4.tsv`; `--require` makes a missing
comparator exit 2 where the job must not pass without one. Both sides of each
pair are pinned to one CPU (`--cpu N`, default the first allowed CPU), as the
plan's "one pinned reference CPU" requires: unpinned, the JIT client/server
pipe round trip alternates between a ~6 µs same-core switch and a ~35 µs
cross-core wake-up, which hides the small rows' own work (see the quiet
unpinned `-3.tsv` run against the pinned `-4.tsv` run). The CPU is recorded in
the report header.

Four caveats travel with those numbers. The Austral time includes the JIT
server `call` round-trip and, for rows without an `entry_batch`, target
construction; on a sub-millisecond operation that overhead is the whole
number, which is why the six single-result rows are batched. Sweet's fair-search rows enumerate the prime list while
the rule scans the odd series with primality tests: the matched rows and order
agree, the internal work does not. Sweet's `Set` treats equal values at
different positions as distinct, so `set_repeat_400` supplies the 200 distinct
values, matching the rule's dedup at construction. The editor rows are not
Egison and are excluded, and miniEgison remains absent, so that secondary data
point is still a gap.

## Calling one runner by hand

Only one rule may be linked per process: the generated modules export the same
names (`start`, `advance`, `finish`, `foldRows`) and the JIT symbol table is
process-global.

```sh
printf 'call adj_exhaustive\nexit\n' |
  LD_LIBRARY_PATH=.:safestos/cranelift/target/release \
  ./austral compile \
    stdlib/egison/Core.aui,stdlib/egison/Core.aum \
    stdlib/egison/Producer.aui,stdlib/egison/Producer.aum \
    stdlib/egison/rules/AdjacentPair.aui,stdlib/egison/rules/AdjacentPair.aum \
    examples/egison/AdjacentRunner.aui,examples/egison/AdjacentRunner.aum \
    --target-type=tc --jit-server --allow-all
```

Expected output: `RESULT 658051546`.

The C backend is not exercised here: `Address` indexing from ordinary source
is miscompiled there, and `Standard.Buffer` is not resolvable on the JIT. See
`stdlib/egison/README.md` for the measured backend limits.
