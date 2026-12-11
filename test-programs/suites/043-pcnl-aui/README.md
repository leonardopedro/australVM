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

## 006 — the rest of the module surface (compile-only)

Six more interface/body pairs, one per `pcnl` module the four prohibitions do
not cover. They state the invariant each Rust module actually enforces, in the
same integer-stated form as `PcnlSimplex`:

- **`PcnlSatisficing`** — `Φ_{τ,κ,α}`'s parameters (`τ > 0`, `κ > 0`,
  `0 ≤ α < κ`, `δ > 0`), the plateau identity `Φ = α·L` inside `{L ≤ τ}` for
  the flat/huberized hinges (the `Softplus` family is deliberately not claimed),
  and the gradient factor's floor `κ·ψ′ + α ≥ α`.
- **`PcnlEnsembleDiag`** — the five axes as ratios: in-region fraction ≤ 1,
  `2·tv ≤ 1` (R15's S2 pair is `tv = 1/4`), Jensen–Shannon nonnegativity, and
  `ECE ≤ MCE`.
- **`PcnlRlTrack`** — the offline corpus (`transitions/classes/features > 0`,
  `β ≥ 0`), the loss' nonnegativity, KL to the uniform reference, and the
  schedule's `horizon ≥ 1`, `γ ∈ [0, 1]`.
- **`PcnlCertificate`** — prior mass `a ∈ (0, 1]`, `Ψ ≤ b`, `ω ∈ (0, 1]`,
  `Z_lo > 0`, the mixture coefficient `ω·Z_lo`, and the D0 separation: changing
  only the proposal leaves the target hash alone.
- **`PcnlManifest`** — the FNV-1a offset basis (`0xcbf29ce484222325`, the
  hash of the empty input) and the flat key order
  `code < model < data < target < sampler < phases < metric < work`.
- **`PcnlContinual`** — at least one particle, the standard-deviation floor,
  `1 ≤ rank ≤ dim` for the low-rank summary, and a nonnegative sequential
  exponent weight.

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
