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

## Recorded verdicts (2026-12-03)

`verdicts.tsv` records eleven of the fourteen written cases, measured with Bend
2.0.40 and a kernel built from the pinned `bend2/bendtt.lean` (sha256 verified
above) with Lean v4.34.0; the three L14.3 rows
(`identity-self-instantiated`, `negative-r-consumer`, `negative-r-paradox`)
are written from the guide's measured definitions and are reported as `[gap]`s
naming them until re-recorded. Every recorded `expected` cell matched: seven `accepted`, and the four
`refused` terms — `SOME PROOFS FAIL` for a closure consumed twice
(`self-application-copies`, `branch-duplication-refused`,
`pack-closure-copy`) and for a live match on an erased proof (`live-escape`).
The branch-duplication and pack cases are the boundary shapes L14.2's exit
names; the refused ones all report `f (consumed more than once)`.

No `bend` executable or built BendTT binary is on `PATH` in this checkout, so
the recorded rows cannot be re-checked here. `scripts/bendtt-crosscheck` still
validates the record against the pin and the corpus and reports the missing
re-check as a `[gap]`, never as a pass. CI does not leave it there:
`.github/workflows/bendtt-crosscheck.yml` checks out `bendlang/bend` at the
pinned revision, verifies this kernel's sha256, installs Lean v4.34.0 and Bun,
and caches `~/.elan` plus `safe.ts`'s own kernel cache (`~/.bend/bendtt`, keyed
by Lean version and kernel digest), then runs `bend <source> --verdict` for
every row. A `[gap]` or a changed verdict fails that job. Its last step runs
`--record` on that runner and prints the exact table, with the rows the
committed `verdicts.tsv` lacks named; writing the file remains an owner commit,
so the job never touches the checkout. A host with the pinned Bend checkout (or
`BENDTT` set to a kernel built from the pinned `bendtt.lean`) can re-check and
re-record the same way.
