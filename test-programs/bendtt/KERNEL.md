# BendTT kernel pin (L14.1)

The cross-check corpus in this directory is checked against the BendTT kernel
at one revision. The pin is what makes a recorded verdict a statement about a
particular checker, not about whatever `bend` happens to be installed.

- Bend revision: `9c586f094f4fc88bef440dc8b4d77a2f92c257cc`
  (the revision `docs/LIQUID_BEND_PLAN.md` §5 and §7 cite).
- Kernel source: `bend2/bendtt.lean` at that revision.
- Kernel sha256: `3e9b678d00a754fc6f4281584e470f7c677093b03eccfc244085afdee8e020a6`
  (3861 lines; fetched from `raw.githubusercontent.com/bendlang/bend` at the
  revision above on 2026-12-03).
- Kernel toolchain: Lean v4.34.0. `bend2/safe.ts` builds the kernel with that
  version (`BENDTT` may name a prebuilt binary), and the kernel binary is
  cached by the sha256 prefix of `(LEAN_VERSION, bendtt.lean)`.
- CLI: `bend <file.bend> --verdict` checks the file, then rechecks it with the
  kernel and prints `ALL PROOFS CHECK` or `SOME PROOFS FAIL`;
  `bend <file.bend> -o <file.bendtt>` writes the translation the kernel reads.

## Availability on this host (2026-12-03)

No `bend` executable and no built BendTT binary are on `PATH` or in this
checkout, so **no verdict in this tree was produced by the kernel**. That is
reported as a `[gap]` by `scripts/bendtt-crosscheck`, never as a pass. A host
with the pinned Bend checkout (or `BENDTT` set to a kernel built from the
pinned `bendtt.lean`) can record the verdicts without changing the corpus.
