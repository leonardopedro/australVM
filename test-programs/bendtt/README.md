# BendTT cross-check corpus (L14.1)

`docs/LIQUID_BEND_PLAN.md` §5 L14.1. The corpus records, per case, what the
BendTT kernel is expected to answer, against one pinned kernel, so a future
`bend --verdict` run is a comparison rather than a story.

- `KERNEL.md` pins the Bend revision, the `bend2/bendtt.lean` sha256 and the
  Lean version the kernel is built with. It records the measured run. This
  checkout has **no `bend` or BendTT binary**, so the record is validated here
  but not re-checked; CI builds and caches the pinned kernel and re-checks it
  there.
- `corpus.tsv` is the case definition: `id`, `case`, `axis` (`ghost`/`live`),
  `expected` (`accepted`/`refused`), `source`, `status`
  (`written`/`pending-source`) and a one-line note. The seven card cases are
  dependent case/equality transport, a polymorphic identity at its own type, a
  negative recursive family `R` with a field `R -> Empty`, an unpack-once
  operation, a self-application that copies a closure, an erased-only stress
  case, and an attempted live escape. Four cases added for L14.2's boundary
  measure branch duplication and packs containing a closure: duplication in
  both match arms is accepted, duplication on one path is refused, a pack
  holding a live closure is accepted, and applying the closure from a pack
  twice is refused. Three cases added for L14.3's features take their sources
  from the pinned guide's own measured examples: the polymorphic identity
  instantiated at its own quantified type (`identity-self-instantiated`), the
  negative family `R` with a valid one-use consumer (`negative-r-consumer`),
  and the same family's Curry-paradox consumer (`negative-r-paradox`, refused
  because `f` is used twice).
- All fourteen sources are written against the pinned guide's surface.
- `verdicts.tsv` is the measured record, written by `--record`: Bend 2.0.40 and
  a kernel built from the pinned `bendtt.lean` with Lean v4.34.0. All eleven
  recorded rows matched `expected` — seven `accepted`, and the four refusals
  `self-application-copies`, `live-escape`, `branch-duplication-refused` and
  `pack-closure-copy` (`consumed more than once`, or a live match on a `-`
  scrutinee for the escape). The three L14.3 rows are written but **not
  recorded**: this checkout has no `bend`, so their expected verdicts are the
  guide's measured results for the same definitions, and the checker reports
  each as a `[gap]` naming it until a runner with the pinned kernel re-records
  them. The checker still reads the record back: a row missing from it is a
  `[gap]` naming that row, and a record that contradicts `expected`, names a
  row outside the corpus, or carries a `kernel_sha256` other than the pin is
  refused.

## Running it

```bash
python3 scripts/bendtt-crosscheck            # validate + [gap] when bend is absent
python3 scripts/bendtt-crosscheck --selftest # flip verdicts/statuses and require refusal
python3 scripts/bendtt-crosscheck --kernel path/to/bendtt.lean
python3 scripts/bendtt-crosscheck --record test-programs/bendtt/verdicts.tsv
```

The checker holds the manifest to its own shape, holds the pin to its format,
and compares `--kernel` to the pinned sha256 when given. With `bend` on `PATH`
it runs `bend <source> --verdict` for every `written` row, compares
`ALL PROOFS CHECK`/`SOME PROOFS FAIL` (or a non-zero refusal) with `expected`,
compares the result with any existing record, and records the measured rows on
request. Without the tool it validates the record, names any written row the
record omits, and reports the missing re-check as a `[gap]` (annotated as a
GitHub warning under Actions) with exit 0; a mismatch, an inconclusive run, a
broken manifest, a wrong kernel or a stale record is exit 1. The re-check
`[gap]` is the current state here.

`.github/workflows/bendtt-crosscheck.yml` runs the selftest and the
`--tamper-control` wiring check first, then checks out `bendlang/bend` at the
pinned revision, holds `bend2/bendtt.lean` to the pinned sha256, installs Lean
v4.34.0 and Bun, and caches `~/.elan`, Bun (`~/.bun`) and `safe.ts`'s kernel
cache `~/.bend/bendtt` under keys naming the Lean and Bun versions and the
kernel digest. The install step reports cached vs installed, with its wall
time, in the job summary. It then re-checks every recorded row through
`bend <source> --verdict`; a `[gap]` on that runner fails the job, because the
pinned kernel is present, and a changed verdict fails it too. Its last step
runs `--record` into the runner's temporary directory — recording is an owner
commit, so the job never writes into the checkout — and prints the exact table
in the job summary, naming the rows the committed `verdicts.tsv` is missing.
That is how the three L14.3 rows get a verdict from the pinned kernel rather
than from the corpus author's expectation. The tamper
control flips one `expected` cell in a scratch copy and requires exit 1 naming
that row, so a check that stopped reading the corpus fails the job.

## What is still open in L14.1

The eleven L14.1/L14.2 verdicts are recorded and every expected row matched;
the three L14.3 rows await a runner with the pinned kernel. The card's choice is
made: elaborate the shared **proof-only** subset to the BendTT checker. The
corpus supports it — every ghost case is accepted and the refusals fall exactly
on the live boundary rules `bendtt.lean` states — while Austral's live terms
stay with `LinearityCheck`, because a Bend verdict cannot license copying a
live Austral resource. The elaboration itself is L14.2/L14.3 work; the corpus
is the differential gate on the shared boundary and runs in CI against the
pinned kernel.
