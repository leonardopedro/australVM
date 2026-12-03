# BendTT cross-check corpus (L14.1)

`docs/LIQUID_BEND_PLAN.md` §5 L14.1. The corpus records, per case, what the
BendTT kernel is expected to answer, against one pinned kernel, so a future
`bend --verdict` run is a comparison rather than a story.

- `KERNEL.md` pins the Bend revision, the `bend2/bendtt.lean` sha256 and the
  Lean version the kernel is built with. It also records that **no `bend` or
  BendTT binary is available in this checkout**, so no verdict here was
  produced by the kernel.
- `corpus.tsv` is the case definition: `id`, `case`, `axis` (`ghost`/`live`),
  `expected` (`accepted`/`refused`), `source`, `status`
  (`written`/`pending-source`) and a one-line note. The seven cases are the
  ones the card names: dependent case/equality transport, a polymorphic
  identity at its own type, a negative recursive family `R` with a field
  `R -> Empty`, an unpack-once operation, a self-application that copies a
  closure, an erased-only stress case, and an attempted live escape.
- `identity.bend` and `self-application.bend` are written against the pinned
  guide's surface. The remaining five rows are `pending-source`: the case and
  its expected verdict are defined, the source is not yet written, so nothing
  claims a verdict for them.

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
and records the measured rows on request. A missing tool is a `[gap]` with exit
0; a mismatch, an inconclusive run, a broken manifest or a wrong kernel is exit
1. The `[gap]` is the current state here.

## What is still open in L14.1

The card's exit needs actual recorded verdicts and then the decision between
elaborating the shared proof-only subset to the existing BendTT checker and
extending the L12 core with a mechanically checked model. Neither is claimed
here: five sources are pending, and no verdict was recorded because the pinned
kernel is not available on this host.
