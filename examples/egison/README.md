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
| `MultisetRunner` | `MultisetPairs` | exhaustive ordered occurrence pairs, breadth-first order, duplicate values, producer hand-off |
| `UnorderedRunner` | `UnorderedPair` | both orientations for every pair, with each child-matcher mode, BFS |
| `SetRunner` | `SetPairs` | the set matcher: ordered pairs over the distinct values, `[1,1,2]` as `{1,2}`, BFS, producer hand-off |
| `SetEvenRunner` | `SetEvenPairs` | `(? even)` on both set binders, BFS equality |
| `TwinPrimeRunner` | `TwinPrime` | the nine-row twin-prime prefix over `3, 5, 7, …` under both strategies, its reach, the stride-1 `Limit(1)`, and the plan's first-50 prefix with its demand and allocation counts |
| `SexyPrimeRunner` | `SexyPrime` | the `(p, p+6)` prefix over the same odd series, its stride-1 `Limit(1)`, and the plan's first-50 and first-128 prefixes with their checksums, demand counts and allocation |
| `AdjacentPairJit` | `AdjacentPair` | the smallest entry: `checksum()` on `[1,3,4,6]` is 4584 |
| `FockOrderRunner` | `ListPairs` | E4: B9b's normal-order scan over `position*64 + mode*2 + op` cells, the cross-mode guard, a later candidate passing it, and the empty string |
| `FockPairsRunner` | `MultisetPairs` | E4: B9b's Wick contractions, poker pairs and `nub`-deduplicated unordered pairs |
| `MathedAdapter` | `Egison.Core` targets | E4: velysterm's five T5/T8 editor rules over pre-sliced bodies, replayed against the committed goldens |

Run everything with:

```sh
examples/egison/run.sh
```

That typechecks all eight rules together, typechecks the minimal entry, and
then runs `scripts/egison-conformance`, which computes the ordered results in
Python and compares them with the checksums from ten separate JIT processes,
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
2.05x and `set_stream_prefix_50` 2.05x.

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
`div` is declared and modelled but no module in `scripts/cps-corpus` divides,
so it is the one row in `scripts/isa-census`'s `UNREACHABLE_OPCODES`, with
that reason written there. The rule side did not change this round. The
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

Measured 2026-12-14 (100 warm calls per entry, median):

| entry | µs | what it is |
| --- | --- | --- |
| `fo_empty` | 7.8 | call + a rule pass with 0 codes |
| `fo_bench_first` | 7.9 | one first-violation scan of 8 cells |
| `fo_bench_first_batch` | 0.07 | the same scan, 512x in one call |
| `fo_bench_order` | 33.3 | the full normal ordering of 8 codes |
| `bs_stream_first` | 7.5 | `streamPrefix(1)` |
| `bs_stream_prefix_50` | 8.8 | `streamPrefix(50)`, 50 rows |

So the round trip is **7.5-7.9 µs**, and the two cases split very differently:

- `set_stream_prefix_50` (8.8 µs) = 7.5 µs round trip + **1.2 µs of own work**.
  Its 2.05x is the fixed cost, not the matcher: the comparator answers the
  same 50-row prefix in 5 µs with no process boundary in the measurement.
- `fock_normal_order` (33.3 µs) = 7.9 µs round trip + **25.4 µs of own work**.
  Its 3.02x is a real gap in the 16-term normal ordering (Sweet's whole case
  is 20 µs), not transport. Batching it would remove the transport from the
  number but not the 25 µs.

A cold first call in a fresh server costs much more (52-120 µs here, and the
first entry asked for pays the most), which is page-in and symbol binding, not
the rule; the reference job's per-pair samples include some of it. Neither
decomposition changes a threshold: the recommit is `--enforce-bound`'s, and it
needs `fock_normal_order`'s own 25 µs to come down.

### Per-case bound

The reference job names the cases that miss the bound, so a red or warning run
says *which* case failed without reading the table. `scripts/egison-reference`
prints a per-case table sorted worst-first (`id`, family, ratio, bound,
verdict) and, with `--annotations`, one `::warning` per case over `--bound`
(default 2.0). `.github/workflows/egison-reference.yml` passes it, puts the
table in the job summary on its own, and keeps `--enforce-bound` behind a
`workflow_dispatch` input: the milestone is still open, so the scheduled run
reports the over-bound cases as warnings rather than failing every week.
Dispatching with `enforce_bound` turns the same table into exit 1, which is
what closing the milestone should look like. The report's own `# Per-case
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
`docs/data/egison/2026-12-12-reference.tsv`; `--require` makes a missing
comparator exit 2 where the job must not pass without one.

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
