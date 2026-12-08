# 041 — the Tent2M `.aui` contract surface (UL3)

The `.aui` wrappers the ultrafinitist liquid compiler packet **UL3** asks for:
`fock_sirk`, `ode_sirk` and `sirk_core_model` each expose their `f64` figures
through a `[lo, hi]` `Enclosure` whose only constructor requires `lo <= hi`.
No function in any of the three interfaces returns a bare `Float64`.

The packet's second half is the `2M`-dimensional `±1`-commutator tent algebra
(`../unfer/prob_kernel/src/usmk.rs`, and `ChapterUltrafinitistSirk` §8 in
`../timepiece`): the wrapper states its hypotheses rather than inheriting them.
`M >= 8` is what the §8 order theorem needs, and the order `⌊log₂ M⌋ + 3` has
to stay inside the physical `+1` sector — so `tentDimension` carries
`result == 2 * m` and `krylovOrder` carries `result <= m`.

001 compiles the three interfaces with their bodies. 002 is the refusal that
makes the wrapper mean something: an interface declaring `Enclosure` cannot be
implemented by a body that hands back the bare `Float64`.
