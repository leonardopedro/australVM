# Egison example callers

These modules are the "caller outside the library" that `PLAN_egison.md`'s E1
requires: each imports one generated rule and returns an `Int64` from a JIT
entry function. They do not print, and they take no arguments, because the
JIT server drives zero-argument entry functions with `call`.

| Runner | Rule | What it pins |
| --- | --- | --- |
| `AdjacentRunner` | `AdjacentPair` | exhaustive length 0–5 checksum, BFS, resumed matching, first result, no match, producer hand-off |
| `ListPairsRunner` | `ListPairs` | exhaustive `i < j` pairs, breadth-first order, a BFS prefix closed mid-frontier, producer hand-off, and fair/lexicographic prefixes over an unbounded series |
| `MultisetRunner` | `MultisetPairs` | exhaustive ordered occurrence pairs, breadth-first order, duplicate values, producer hand-off |
| `UnorderedRunner` | `UnorderedPair` | both orientations for every pair, with each child-matcher mode, BFS |
| `AdjacentPairJit` | `AdjacentPair` | the smallest entry: `checksum()` on `[1,3,4,6]` is 4584 |

Run everything with:

```sh
examples/egison/run.sh
```

That typechecks all four rules together, typechecks the minimal entry, and
then runs `scripts/egison-conformance`, which computes the ordered results in
Python and compares them with the checksums from four separate JIT processes.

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
