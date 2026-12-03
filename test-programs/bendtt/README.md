# BendTT cross-check corpus (L14.1)

`docs/LIQUID_BEND_PLAN.md` §5 L14.1. The corpus records, per case, what the
BendTT kernel is expected to answer, against one pinned kernel, so a future
`bend --verdict` run is a comparison rather than a story.

- `KERNEL.md` pins the Bend revision, the `bend2/bendtt.lean` sha256 and the
  Lean version the kernel is built with. It records the measured run and the
  fact that **no `bend` or BendTT binary is available in this checkout**, so
  the record can be validated here but not re-checked.
- `corpus.tsv` is the case definition: `id`, `case`, `axis` (`ghost`/`live`),
  `expected` (`accepted`/`refused`), `source`, `status`
  (`written`/`pending-source`) and a one-line note. The seven cases are the
  ones the card names: dependent case/equality transport, a polymorphic
  identity at its own type, a negative recursive family `R` with a field
  `R -> Empty`, an unpack-once operation, a self-application that copies a
  closure, an erased-only stress case, and an attempted live escape.
- All seven sources are written against the pinned guide's surface.
- `verdicts.tsv` is the measured record, written by `--record`: Bend 2.0.40 and
  a kernel built from the pinned `bendtt.lean` with Lean v4.34.0. All seven
  rows matched `expected` — five `accepted`, and `self-application-copies`
  (`consumed more than once`) plus `live-escape` (a live match on a `-`
  scrutinee) refused. The checker still reads the record back: a row missing
  from it is a `[gap]` naming that row, and a record that contradicts
  `expected`, names a row outside the corpus, or carries a `kernel_sha256`
  other than the pin is refused.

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

`.github/workflows/bendtt-crosscheck.yml` runs the selftest and the checker on
every change to the corpus, the script or the pin. Its runner has no kernel, so
the recorded rows are validated but not re-checked, and the step summary shows
the single re-check `[gap]` rather than letting the job look like a measured
pass.

## What is still open in L14.1

The verdicts are now recorded and every expected row matched. The card's
remaining exit is the decision between elaborating the shared proof-only
subset to the existing BendTT checker and extending the L12 core with a
mechanically checked model. That choice is not made here, and the recorded
rows are not re-checkable in this checkout because no `bend` is installed —
`scripts/bendtt-crosscheck` reports that as a `[gap]`.
