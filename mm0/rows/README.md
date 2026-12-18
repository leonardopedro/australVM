# `mm0/rows/` — UL5's produced refinement rows

Each `<stem>.json` here is a build's report of its UL5 rows; each
`<stem>.{mm0,mm1}` beside it is the instance `scripts/refinement-ledger-rows`
generates from that report and `mm0-c` re-checks. `docs/UL5_REFINEMENT.md` §8
explains why the rows exist: MM0 has no induction, so the relation's universal
statements cannot be theorems and the compiler reports figures instead.

## Where a rows file comes from

`HardwareBoundsGate.refinement_rows_json` reads the P3/P6 rows back out of the
placement plan the compiler already built (`plan_json`), so the certificate
cannot disagree with the plan about a tile. `RefinementRows.erasure_rows` reports P4's row from a **pair of builds**: the
serialized CPS a build emits and the serialized CPS the same build emits with
the TRL-U annotations stripped (`CpsGen.serialize_functions`, the artifact the
JIT decodes), so the rows are the erasure measurement per pass, one per function
of the pass's population, rather than a second reading of the types. P5's rows
come from the **Liquid (Why3) leg**:
`LiquidConstraints.declared_ranges` reads the `§6` range goals back as data —
the bound pair is the same `LiquidInfer.int_bounds_of_ty` figure the `.mlw`
states — and `RefinementRows.enclosure_rows` shapes them.
`RefinementRows.release_rows` reports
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
  ./_build/default/test/CpsLoopLoweringTest.exe
```

The suite states the three P6 ceilings as constants (`65536` bytes of compiler
arena, `StepMax` `1024`, `StackMax` `64`) so a run with no environment
reproduces the committed rows byte for byte. A real compile reads them from
`AUSTRAL_COMPILER_ARENA`, `AUSTRAL_STEP_MAX` and `AUSTRAL_STACK_MAX`
(`HardwareBoundsGate.declared_ceilings`) — the ceilings the fleet profile in
`prob_kernel/fleet_profiles` gives the compiler. None has a default: an absent
ceiling writes `null`, and the script then refuses to state that half of P6
rather than inventing a bound.

## Schema

```json
{
  "module": "Tiles",
  "lane": "emit",
  "spans": [
    {"clause": "P3", "tile": "reg t", "dtype": "f64", "index": 0,
     "size": 8, "off": 0, "extent": 32}
  ],
  "ceilings": [
    {"clause": "P3", "buffer": "reg t", "ceiling": 32}
  ],
  "loops": [
    {"clause": "P1", "loop": "LoopRows.countTen i", "from": 0, "to": 10,
     "iterations": 11, "measure": 12, "step_max": 1024},
    {"clause": "P1", "loop": "Symbolic.upto i", "from": 0, "to": "n",
     "iterations": {"var": "n", "offset": 1},
     "measure": {"var": "n", "offset": 2}, "symbolic": true}
  ],
  "arena": {"clause": "P6", "pass": "emit", "bytes": 1824, "cap": 65536,
            "steps": 19, "step_max": 1024, "depth": 7, "stack_max": 64},
  "releases": [
    {"clause": "P2", "value": "Release.readMaybe __match_scrutinee",
     "release": "rs_maybe__adapter__free", "edges": 1, "settled": true,
     "origin": "outcome", "uses": 1}
  ],
  "erasures": [
    {"clause": "P4", "value": "Erasure.nudge", "pass": "cps",
     "bytes": 57, "ghost_bytes": 57},
    {"clause": "P4", "value": "Erasure.bump", "pass": "cps",
     "bytes": 77, "ghost_bytes": 77},
    {"clause": "P4", "value": "Erasure.step", "pass": "cps",
     "bytes": 173, "ghost_bytes": 173}
  ],
  "enclosures": [
    {"clause": "P5", "value": "Enclosure bump (n + 1)",
     "lo": "-9223372036854775808", "hi": "9223372036854775807",
     "origin": "proved"}
  ],
  "coverage": {
    "loops": {"visited": 2, "rows": 2, "uncountable": 0, "symbolic": 1,
              "mono": 2},
    "releases": {"sites": 1, "rows": 1, "sources": 1},
    "erasures": {"pass": "cps", "functions": 3, "rows": 3},
    "enclosures": {"rows": 1}
  }
}
```

* `spans` — one row per constant index of a `reg` tile (`RegTile` recognized the
  tile; `off = index * size`, `extent = len * size`).
* `ceilings` — one row per buffer with a span, when there is at least one:
  `buffer` is the tile name and `ceiling` is that buffer's `extent`. It is the
  producer's per-buffer figure for UL6's `plan_ceiling_<edge> b`; the script
  refuses a ceiling that disagrees with its span, names no buffer, or omits a
  buffer the spans placed.
* `loops` — one row per `while` whose count has a form. With two literal
  endpoints the row is numeric: `iterations` is `B - A + 1`, `measure` is one
  more (one iteration spends one unit of it, the premise
  `p1_the_iterations_are_within_measure` takes), and `step_max` is the host's
  declared `StepMax` or `null`. A **runtime bound** states a *symbolic* count
  instead: `symbolic: true`, `iterations` = `{"var": n, "offset": k}` and
  `measure` = the same symbol at `k + 1` (`Symbolic.json` is the instance).
  Only nonnegative forms are stated (`n - 3` is negative for small `n`, where
  the loop runs zero times — a different claim), and such a row carries **no**
  `step_max`: comparing a symbolic measure with a constant is the numeric
  check, so the row does not claim it. A loop whose *start* is also symbolic has
  no single-symbol form and produces **no row**; the coverage counts it under
  `uncountable`.
* `arena` — P6's three self-bounds, all read from the plan the walk already
  built. `bytes` is the arena the pass charges (`nodes * arena_per_node`) against
  the host's `CompilerArena` (`cap`); `steps` is the walk's own node count
  against the declared `StepMax` (`step_max`, the same budget a P1 row's measure
  is checked against — the compiler stays inside the bound it imposes); and
  `depth` is the deepest nesting of the declarations the walk recursed into
  against the declared `StackMax` (`stack_max`). Each ceiling is the host's or
  `null`: a `null` means the host declared none, and the script refuses to state
  that half rather than check an invented budget. The figures are the plan's, so
  the certificate and the row cannot disagree about them. `Undeclared.json` is
  the pinned case with no `StepMax` and no `StackMax` — only the arena ceiling is
  declared — so its instance carries `passes_are_within_the_arena` /
  `arena_is_not_negative` and *no* `pass_steps_in_the_step_bound`,
  `step_bound_is_not_negative`, `pass_depth_in_the_stack_bound` or
  `stack_bound_is_not_negative`; the test that writes it also pins that neither
  figure is filled in from a default.
* `releases` — one row per (function, value) the lowering releases. `value` is
  the CPS local the edge frees (the `case` lowering spills its scrutinee into
  `__match_scrutinee` and releases the copy, so that is the name a row can
  carry), `release` is the symbol the edge calls, and `edges` is how many
  release statements the lowering emitted for it. A settled row has one edge —
  the ledger's `p2_a_settled_row_has_one_target_edge` — and the script refuses
  two rather than pairing one consumption with a double release. `origin` is
  the **source** variable the edge consumes, which `Compiler_cps` records at
  the release site (through the copies the monomorphizer hoisted, so it names
  the source's variable and not a temporary), and `uses` is how often
  `LinearityCheck` saw that variable used in its function — recorded for every
  type, because the released value is usually a Free union the linear timeline
  does not cover. `edges == uses` is the pairing; `settled` is the 1-and-1 case.
  A value with no release produces **no row**.
* `erasures` — one row per (module, pass, function) where a stripped build
  exists. The example above is the committed `Erasure` fixture, whose pass
  carries three functions, so the group is three rows with three different
  figures — a one-function pass could not tell this schema from one row per
  pass. `pass` names the stage the two figures are taken at (`cps` is the
  layer where a type-level annotation would have to become a runtime value to
  survive); `value` names the function; `bytes`/`ghost_bytes` are that
  function's share of the serialized artifact (the build's figure minus the
  header both builds share, so the header is counted once in the totals and not
  into every row). The script refuses the row when the two differ: that
  difference *is* an annotation reaching codegen.
* `coverage` — the denominator each producer measured, per clause, taken from
  a traversal *other than* the one that produced the rows. `loops` states
  `visited` (`RefinementRows.count_loops`'s figure: every `while` the shape-only
  walk found — never the producing walk's own counter), `rows` (those whose
  endpoints are literals) and `uncountable` (that walk's figure minus the rows,
  which produce none by design), and `symbolic` (the part of `rows` whose count
  is a form rather than a number); `visited = rows + uncountable` must hold. But
  both of those walks walk the *CPS*, so a lowering that never emitted a loop
  shortens them together with the rows. `mono` is the monomorphic tree's own
  loop count — `HardwareBoundsGate` walks the tree before the lowering — and
  the two must agree: `visited = mono`, or `RefinementRows.merge` and
  `scripts/refinement-ledger-rows` refuse the document rather than state a row
  set that agrees with a walk which missed the loop.
  `releases` states the release `sites` — `count_discards`'s count of the
  lowering's `Discard` statements, refused unless the producing walk saw the
  same number — the `rows` that name them (a value released twice is one row, so
  `rows <= sites`), and `sources`: the number of rows whose source consumption
  was paired, which must equal `rows` so an unpaired edge cannot hide behind a
  complete denominator. `erasures` states `population`'s figure — the pass's
  `functions`, read from the build's function list — and the annotated and
  stripped builds must have the same population (same names, same order) to be
  compared at all, so a function the stripped build dropped is a short row
  denominator rather than a smaller `ghost_bytes` total that reads as an
  annotation reaching codegen. The rows also have to add back up to the build's
  serialized length once the shared header is added, so a function the artifact
  carries but the row set omits is refused too. `enclosures` states the number
  of `§6` range goals the
  Liquid leg *stated* (`LiquidConstraints.generate`'s goal list), not the
  declarations the rows are shaped from, so a declaration the leg never stated
  cannot be reported as a row. The producers raise `RefinementRows.Incomplete`
  when a walk visited fewer subjects than the independent traversal found, and
  `scripts/refinement-ledger-rows` re-derives the arithmetic, so a build that
  emits fewer rows than it accounted for is refused rather than shipped as a
  shorter claim. A non-empty row group with no `coverage` entry is refused, and
  so is a *reported* group the coverage leaves out — including one reported
  empty: `"loops": []` with no loop denominator says nothing about what the
  walk saw, so the script cannot tell "there were none" from "the walk never
  ran".   `spans`/`ceilings`/`arena` carry no denominator (their length is the population,
  and the ceiling list is checked against the spans), which is why a plan-only
  document may still have an empty `coverage`.
* `enclosures` — one row per `§6` range declaration the Liquid leg makes for a
  contracted function's machine-int operation. `lo`/`hi` are the result type's
  declared bounds, written as **decimal strings** because `Int64`'s lower bound
  is `-2^63`, which is not an OCaml `int` (the script parses them exactly).
  `origin` names where the declaration came from — `proved` for a range goal the
  Why3 leg discharges as an integer, `trusted:<edge>` for an enclosure inherited
  from a bridge edge such as `au_f64_add` — so §6.5's condition is written down
  in the row instead of assumed. An operation with no declared range goal
  produces **no row**.

## The edge these rows come from

The figures are the build's, so producing them is a **trusted edge**
(`docs/UL5_REFINEMENT.md` §8) and is written down rather than assumed: see
[`../trusted_edges.json`](../trusted_edges.json), whose `pass_emission` entry
names the three producers above, this directory as its artifact, and the two
halves — what `mm0/refinement_ledger.mm0` checks, and what it cannot (row
completeness). `scripts/check-trusted-edges` gates that file and resolves every
committed P5 row's `origin` against it; `verify-invariants` runs both.

## What is checked, and where

The comparisons are decided by `scripts/refinement-ledger-rows` before it emits
anything: `off + size <= extent`, `off % size == 0`, `off == index * size`,
each buffer's `ceiling` equals its span `extent`,
`bytes <= cap`, `steps <= step_max` and `depth <= stack_max` (each pair only
when its ceiling exists, and a negative figure is refused either way), for a
loop `iterations >= 0`,
`measure == iterations + 1`, `measure <= step_max`, for a release
`edges == 1` with `settled: true`, for an erasure `bytes == ghost_bytes` with an
artifact on both sides, and for an enclosure `lo <= hi` with an `origin` named.
That is the trusted edge §8 names — a row whose
figures do not hold is refused loudly, never certified. The MM0 instance then
re-derives each span's containment through `mm0/refinement_ledger.mm0`'s
`le_sum_bound`, so `mm0-c` checks that the stated instance follows from the
ledger's axioms by the ledger's rules.

What this does **not** give: no comparison is decided by MM0 itself (`Idx` is
uninterpreted — that is the ground edge above). P1's rows state a *form* for a
runtime bound (`iterations = n + k`) but not the numeric step check: a symbolic
measure is never compared with the constant `StepMax`, so such a row carries no
`step_max` and claims nothing about it. P6's `steps`/`depth` figures are the
compiler's own walk, not a re-derivation of its recursion: the walk reports what
it did, and the script checks the arithmetic. P2's row is the target half only: which
source consumption the edge belongs to is the certificate's timeline, not this
  report. P4's rows are taken at the pass a serialization exists for, one per
  function of that pass's population, so they do not claim byte-indifference for
  the AST-only stages. P5's row records the *declared*
range and its arithmetic consequence; the enclosure itself is inherited from the
`origin`, not proved here.

## Refreshing

```sh
AUSTRAL_REFINEMENT_ROWS_DIR=$PWD/mm0/rows \
  ./_build/default/test/CpsLoopLoweringTest.exe      # the tests write the rows
for rows in Tiles LoopRows Release Erasure Enclosure Symbolic Undeclared; do
  scripts/refinement-ledger-rows generate --rows=mm0/rows/$rows.json
  scripts/refinement-ledger-rows verify   --rows=mm0/rows/$rows.json
done
```

`dune build` is not enough to make the rows change: the test binary must be run
with the variable set, which is what the command above does.
