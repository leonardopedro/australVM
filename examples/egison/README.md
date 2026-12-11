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

The measured Austral side is `docs/data/egison/2026-12-11-bench.tsv`
(aarch64, 12 CPUs). The bench consumers live in `examples/egison/bench/`, and
the Fock rows time the already-ported consumers on a fixed six- or
eight-operator string.

Three limits are reported rather than hidden. `call` takes no arguments, so an
entry rebuilds its input on every call — the manifest's `*_setup_*` rows
measure that construction alone instead of claiming it sits outside the timer.
The comparator half needs GHC 9.10.3 and Sweet Egison 0.1.2.1, which this host
does not have, so the plan's AustralVM/Sweet ratio stays a reported gap. The
fair-search family uses the list two-choice stream, because the set rule has no
producer/stream cursor; that set variant is untested.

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
