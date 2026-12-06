# `mm0/rows/` — UL5's produced refinement rows

Each `<stem>.json` here is a build's report of its UL5 rows; each
`<stem>.{mm0,mm1}` beside it is the instance `scripts/refinement-ledger-rows`
generates from that report and `mm0-c` re-checks. `docs/UL5_REFINEMENT.md` §8
explains why the rows exist: MM0 has no induction, so the relation's universal
statements cannot be theorems and the compiler reports figures instead.

## Where a rows file comes from

`HardwareBoundsGate.refinement_rows_json` reads them back out of the placement
plan the compiler already built (`plan_json`), so the certificate cannot
disagree with the plan about a tile:

```sh
# the producer hook in HardwareBoundsGate.gate
AUSTRAL_REFINEMENT_ROWS=mm0/rows/<stem>.json \
AUSTRAL_COMPILER_ARENA=4096 \
  ./_build/default/test/CpsLoopLoweringTest.exe
```

`AUSTRAL_COMPILER_ARENA` is the host's declared `CompilerArena` (the ceiling the
fleet profile in `prob_kernel/fleet_profiles` gives the compiler). It has no
default: an absent ceiling writes `"cap": null`, and the script then refuses to
state P6 rather than inventing a bound.

## Schema

```json
{
  "module": "Tiles",
  "lane": "emit",
  "spans": [
    {"clause": "P3", "tile": "reg t", "dtype": "f64", "index": 0,
     "size": 8, "off": 0, "extent": 32}
  ],
  "arena": {"clause": "P6", "pass": "emit", "bytes": 1824, "cap": 4096}
}
```

* `spans` — one row per constant index of a `reg` tile (`RegTile` recognized the
  tile; `off = index * size`, `extent = len * size`).
* `arena` — the compiler arena the plan charges (`nodes * arena_per_node`).
  `cap` is the host's ceiling or `null`.

## What is checked, and where

The comparisons are decided by `scripts/refinement-ledger-rows` before it emits
anything: `off + size <= extent`, `off % size == 0`, `off == index * size`,
`bytes <= cap` when a cap exists. That is the trusted edge §8 names — a row whose
figures do not hold is refused loudly, never certified. The MM0 instance then
re-derives each span's containment through `mm0/refinement_ledger.mm0`'s
`le_sum_bound`, so `mm0-c` checks that the stated instance follows from the
ledger's axioms by the ledger's rules.

What this does **not** give: rows for P1, P2, P4 and P5 have no producer yet, and
no comparison is decided by MM0 itself (`Idx` is uninterpreted — that is the
ground edge above).

## Refreshing

```sh
AUSTRAL_REFINEMENT_ROWS=$PWD/mm0/rows/cps_loop_lowering.json \
  ./_build/default/test/CpsLoopLoweringTest.exe      # the test writes the rows
scripts/refinement-ledger-rows generate --rows=mm0/rows/cps_loop_lowering.json
scripts/refinement-ledger-rows verify   --rows=mm0/rows/cps_loop_lowering.json
```

`dune build` is not enough to make the rows change: the test binary must be run
with the variable set, which is what the command above does.
