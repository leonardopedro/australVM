# 043 — the PCNL `.aui` surface and R15 parity (UL4)

The `.aui` wrappers the ultrafinitist liquid compiler packet **UL4** asks for:
the `pcnl` crate's evidence surface (`../unfer/pcnl/src/`, over
`../unfer/prob_kernel/src/usmk.rs`'s witness layer) crosses the compiler as
`TRL-U` contracts rather than as prose, and the four prohibitions the packet
names are **type errors**, not runtime checks.

## 001 — the contract surface (compile-only)

Four interfaces, with bodies, no entrypoint:

- **`PcnlSupport`** — the pool a transfer stream draws from. N6's disjointness
  is two stated requirements: `testSplit == 0` and `adaptationFrozen == true`.
  Both are ways the evidence can be contaminated, and `usmk::TransferPool`
  refuses each with its own error (`TestSplitLeak`, `AdaptationUnfrozen`).
- **`PcnlSimplex`** — the `ProbVec[K]` sort: a nonnegative numerator vector
  over one common denominator that sums to it, plus the Pinsker consequence
  `2 · tv² ≤ kl` as a requirement. `den > 0` is separate because a zero
  denominator makes the sum vacuous.
- **`PcnlSwa`** — the intra-basin SWA checkpoint. `BasinId` and `Window` are
  *different types*, so an average across basins cannot be spelled by swapping
  arguments — the alignment is held by the type checker, not by a comparison
  someone has to remember (`usmk::swa_mean` refuses it as `MixedBasins`).
- **`PcnlDistill`** — the vector-target spread certificate. `MeanTarget` has a
  dimension and no spread; `SpreadCert` has both. A mean-only target is not a
  certificate by construction (`UsmkError::SpreadCollapsed`).

## 002–005 — the four refusals

Each fixture is an implementation that tries the prohibited move, with the
compiler's captured stderr. They are type errors, so no prover is needed and a
reworded diagnostic is a visible fixture update:

| Fixture | Prohibited move | Diagnostic |
| :--- | :--- | :--- |
| 002 `testSplit` leak | returning the wide pool (with a `testSplit` field) where the evidence pool is declared | *different return types* |
| 003 mean-only distill | certifying from a mean where a `SpreadCert` is declared | *different return types* |
| 004 unaligned SWA | passing a `Window` where a `BasinId` is required | *Expected `BasinId`, got `Window`* |
| 005 canary → DT | handing a `CanaryId` to the DT gate | *Expected `DtId`, got `CanaryId`* |

## The Rust side of the same leg

`../unfer/pcnl/tests/r15_trl_u_parity.rs` states the same figures as `TRL-U`
declarations and requires `why3 prove` to discharge them, so the Rust numbers
and the `TRL-U` predicates are held to each other rather than to two docstrings.
The witness layer itself is `usmk`'s (`ProbVec`, `TransferPool`, `swa_mean`,
`VectorDistillTarget::certify_uncertainty`), and its own suite is
`prob_kernel/tests/usmk_validation.rs`.
