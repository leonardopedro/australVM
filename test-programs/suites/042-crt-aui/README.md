# 042 — the CRT precision-carrier `.aui` surface (UL3b)

The `.aui` wrappers the ultrafinitist liquid compiler packet **UL3b** asks for:
the SIRK kernels' CRT precision carrier is exposed as `CrtFrame[k, P, S]` and
`ExactCrtRat[q, S, P]`, and the two integer hypotheses of
`crtRound_exact_of_dvd` / `crtQuantInt_range_of_bound` are *stated on the
interface* rather than inherited from prose.

`CrtFrame` is `k` pairwise-coprime residue channels (`k >= 2`), the dynamic
range `P` they reconstruct, and the scale `S > 0`. `P` outgrows the carrier by
design — it is tracked in `i128` in `../unfer/prob_kernel/src/usmk.rs` and never
materialized in one machine word — so it crosses here as its own field instead
of as a promise about `k` buffers.

`ExactCrtRat` carries the centered integer `v = q · S` and the two hypotheses
that make it exact: `q.den | S`, named by the quotient it has to be
(`den * quotient == scale`), and the wraparound margin, cross-multiplied to
`2 * scale * v + den < range * den` because Why3 has no rational sort. The rank
budget `m <= F₀ · S` rides on `crtRankBudget` as a requirement: at a fixed `S` a
larger rank cannot be paid for, which is the fixed-precision floor **N12.1**
refuses to promote to asymptotic convergence.

001 compiles the interface with its bodies. 002 is the refusal that makes the
tag mean something: an interface declaring `ExactCrtRat` cannot be implemented
by a body that hands back the bare `Int64` the kernel computed — dropping the
tag drops both hypotheses with it.

The Rust side of the same leg is `crt_frame_parity_and_n12_controls` and the
`rns_*` tile admissions in [hardware_bounds_validation.rs](../../../../unfer/prob_kernel/tests/hardware_bounds_validation.rs);
the Why3 goals and their OCaml parity golden are pinned in
[LiquidConstraints.ml](../../../lib/liquid/LiquidConstraints.ml) (`crt_goals`)
against [crt-goals.txt](../../../lib/liquid/golden/crt-goals.txt).
