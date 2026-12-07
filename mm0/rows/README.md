# `mm0/rows/` — UL5's produced refinement rows

Each `<stem>.json` here is a build's report of its UL5 rows; each
`<stem>.{mm0,mm1}` beside it is the instance `scripts/refinement-ledger-rows`
generates from that report and `mm0-c` re-checks. `docs/UL5_REFINEMENT.md` §8
explains why the rows exist: MM0 has no induction, so the relation's universal
statements cannot be theorems and the compiler reports figures instead.

## Where a rows file comes from

`HardwareBoundsGate.refinement_rows_json` reads the P3/P6 rows back out of the
placement plan the compiler already built (`plan_json`), so the certificate
cannot disagree with the plan about a tile. `RefinementRows.release_rows` reports
P2's rows from the **CPS lowering**: a release is a statement there
(`Discard (App ("<symbol>__free", [Var value]))`, the two sites
`Compiler_cps` emits), so the target edge count is a walk of the CPS rather than
a second reading of the types. `RefinementRows.loop_rows` reports
P1's rows from the **CPS lowering** too, because the mono stage has no `MFor` left
(the frontend lifts `for` to a `while` whose guard is a spilled temporary) while
the CPS keeps the comparison: `for i from A to B` lowers to `CmpLte`, so the
count is `B - A + 1` when both endpoints are literals. Two variables, because
P1's and P2's producers report from the lowered code while P3/P6's report from
the plan: `AUSTRAL_REFINEMENT_ROWS` names **one file**
(the hook in `HardwareBoundsGate.gate`, so a real compile can report its plan's
rows), while `AUSTRAL_REFINEMENT_ROWS_DIR` names a **directory** for the suite —
each module writes its own `<module>.json`, so one run refreshes every rows file
instead of the last test overwriting the others:

```sh
# the placement plan's rows come from the gate, the loop and release rows from
# the test
AUSTRAL_REFINEMENT_ROWS=$PWD/mm0/rows/Tiles.json \
AUSTRAL_REFINEMENT_ROWS_DIR=$PWD/mm0/rows \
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
  "loops": [
    {"clause": "P1", "loop": "LoopRows.countTen i", "from": 0, "to": 10,
     "iterations": 11, "measure": 12, "step_max": 1024}
  ],
  "arena": {"clause": "P6", "pass": "emit", "bytes": 1824, "cap": 4096},
  "releases": [
    {"clause": "P2", "value": "Release.readMaybe __match_scrutinee",
     "release": "rs_maybe__adapter__free", "edges": 1, "settled": true}
  ]
}
```

* `spans` — one row per constant index of a `reg` tile (`RegTile` recognized the
  tile; `off = index * size`, `extent = len * size`).
* `loops` — one row per `while` whose comparison has two literal endpoints. The
  measure is `iterations + 1` (one iteration spends one unit of it, which is the
  premise `p1_the_iterations_are_within_measure` takes); `step_max` is the host's
  declared `StepMax` or `null`. A loop with a runtime bound produces **no row**,
  deliberately: rounding it to the type's range would certify a claim nobody
  made.
* `arena` — the compiler arena the plan charges (`nodes * arena_per_node`).
  `cap` is the host's ceiling or `null`.
* `releases` — one row per (function, value) the lowering releases. `value` is
  the CPS local the edge frees (the `case` lowering spills its scrutinee into
  `__match_scrutinee` and releases the copy, so that is the name a row can
  carry), `release` is the symbol the edge calls, and `edges` is how many
  release statements the lowering emitted for it. A settled row has one edge —
  the ledger's `p2_a_settled_row_has_one_target_edge` — and the script refuses
  two rather than pairing one consumption with a double release. The source
  half (`uses`) is `linearity_certificate.mm0`'s timeline, not this file. A
  value with no release produces **no row**.

## What is checked, and where

The comparisons are decided by `scripts/refinement-ledger-rows` before it emits
anything: `off + size <= extent`, `off % size == 0`, `off == index * size`,
`bytes <= cap` when a cap exists, for a loop `iterations >= 0`,
`measure == iterations + 1`, `measure <= step_max`, and for a release
`edges == 1` with `settled: true`. That is the trusted edge §8 names — a row whose
figures do not hold is refused loudly, never certified. The MM0 instance then
re-derives each span's containment through `mm0/refinement_ledger.mm0`'s
`le_sum_bound`, so `mm0-c` checks that the stated instance follows from the
ledger's axioms by the ledger's rules.

What this does **not** give: rows for P4 and P5 have no producer yet, and no
comparison is decided by MM0 itself (`Idx` is uninterpreted — that is the ground
edge above). P1's rows cover the literal-endpoint case only: a loop toward a
runtime bound is `Totality` rule 1's shape, and its count is not a number. P2's
row is the target half only: which source consumption the edge belongs to is the
certificate's timeline, not this report.

## Refreshing

```sh
AUSTRAL_REFINEMENT_ROWS_DIR=$PWD/mm0/rows \
  ./_build/default/test/CpsLoopLoweringTest.exe      # the tests write the rows
for rows in Tiles LoopRows Release; do
  scripts/refinement-ledger-rows generate --rows=mm0/rows/$rows.json
  scripts/refinement-ledger-rows verify   --rows=mm0/rows/$rows.json
done
```

`dune build` is not enough to make the rows change: the test binary must be run
with the variable set, which is what the command above does.
