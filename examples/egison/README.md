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

The measured Austral side is `docs/data/egison/2026-12-12-bench.tsv`
(aarch64, 12 CPUs); `2026-12-11-bench.tsv` is kept as the first snapshot (32
rows, before the set stream and its representative-list fix). The bench
consumers live in `examples/egison/bench/`, and the Fock rows time the
already-ported consumers on a fixed six- or eight-operator string.

One limit is reported rather than hidden: `call` takes no arguments, so an
entry rebuilds its input on every call — the manifest's `*_setup_*` rows
measure that construction alone instead of claiming it sits outside the timer.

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

The 2026-12-12 bench/compare reports were re-recorded after all three changes:
`bm_perm2_400` 9.91 -> 5.25 ms, `bm_perm2_200` 2.55 -> 1.35 ms, the perm2 ratio
against Sweet 6.41x/6.82x -> 3.29x/3.61x, `list_scan` 9.09x -> 5.09x, and the
overall geometric mean 4.12x -> 2.86x, with every checksum unchanged.

### E5 release status

`PLAN_egison.md` proposes an overall weighted ratio ≤ 1.25 with no primary case
above 2.0. Measured 2026-12-12 (`docs/data/egison/2026-12-12-compare.tsv`):
overall **2.86x**, fair_search 1.64x, non_free 2.67x, fock 4.97x, list_scan
5.09x. The milestone stays open. The two smallest cases (`first_hit_start`
16.5x, `sexy_first`) are one 0.03-0.1 ms call each, so their ratio is call and
setup cost, not search cost. The list-scan scans are 3.7-3.9x and bounded below
by the JIT's own nested loop (61 ms for `no_hit` against our 87.6 ms), so
closing them means closing that floor, not the cursor alone. E0's pinned
Haskell oracle is a reported gap on this host (no GHC); every other stage's
exit test passes through the release JIT.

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
job that must not pass without it. The measured reference report is
`docs/data/egison/2026-12-12-compare.tsv`: all 25 checksums agree, and the
Austral/Sweet ratio is 5.1× overall — 17.1× on list scans, 4.9× on non-free
collections, 10.5× on Fock and 1.8× on fair search. The overall and non-free
figures are lower than the 2026-12-11 snapshot (6.9× / 11.5×) because that
snapshot's set rows were still paying the cubic representative scan, which
flattered the ratio; the absolute times fell 17–32× (see the profile file).
Fair search is no longer a pure loss: the set-stream rows run 2.2× (50 rows)
and 8.0× (first row), while the prime-prefix rows remain 0.1–0.6× because the
comparator enumerates primes and the rule scans the odd series.

Four caveats travel with those numbers. The Austral time includes the JIT
server `call` round-trip and target construction, which flatters Austral on
sub-millisecond rows. Sweet's fair-search rows enumerate the prime list while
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
