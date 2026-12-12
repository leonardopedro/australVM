# UL6 backend transfer: `SourceSafe ∧ Refines ⇒ TargetSafe`

This is the transfer half of `UL6`. Its sibling is the layout half —
`../timepiece/Layout.lean`'s ten `rfl` certificates, re-emitted as
`mm0/layout_certificate.{mm0,mm1}` — which settles the *index* law a lowering's
tiles are placed under. This half settles what happens to the *safety predicate*
when the lowering carries a state from its source to its target.

The specification is `mm0/proof_chain/transfer.mm0`; the checked proofs are
`mm0/proof_chain/transfer.mm1`; `scripts/ul6-transfer` assembles and checks
them, and `scripts/verify-invariants` runs that script.

## Assembly, not import

MM0 has no import form, so this layer reuses PC02 **and** PC03 by **assembly**:
`scripts/ul6-transfer` concatenates `word.mm0` + `relation.mm0` + `transfer.mm0`
(and the three `.mm1`s) and checks the concatenation with `mm0-c`. The fragment
declares no `sort`, `axiom`, `delimiter` or `provable sort` of its own — the
script refuses it if one appears — so the word carrier, `ule`/`ueq`/`ule_trans`,
`uzero`, `u100`, `Mem`/`mget`, `source_clamp` and `clamp_upper` can only come
from PC02, and the chain's first hop (`edge_src_ir`, `edge1_bound`) only from
PC03. The assembled theory is `3 sorts, 28 term/def, 50 ax/thm`, and the 22 new
theorems are UL6's.

## States, not words

The passes carry a **state**, not a word: the ISA model's `St` is a register
file plus memory, and a tile is a block of words. PC02 already has the right
carrier — `Mem` is one word per index — so a state here is a `Mem` and the
certificate's unit is a **cell**. Every state theorem is quantified over the
state and the index, which is what makes it a statement about every word the
state carries: no cell is exempt, and there is no "representative word".

| Vocabulary | Meaning |
|---|---|
| `cpu_admit_state`, `gpu_admit_state` | the lowering as a map on whole states |
| `refines_cpu_cell m i` | the admitted state's cell `i` is the lowering's image of the source's cell `i` |
| `frames_cpu_cell m j` | cell `j` was not rewritten by the lowering |

The same two halves as a word-level edge: `refines_*_cell` transfers the bound
*to* the image, `frames_*_cell` carries the bound of every cell the lowering did
not touch. A lowering is safe on a state only if both hold — which is exactly
the shape the multi-word case needs and the one-word case could not state.

## The bound comes from a placement plan

The bound law is not one bare inequality. It is the two facts a placement plan
is, kept apart on purpose:

```text
plan_places x         =  ule x plan_ceiling   -- the plan placed this word
ule plan_ceiling u100                          -- and its ceiling is in bounds
        ⊢  ule x u100                          -- plan_ceiling_bound
```

The step between them is PC02's `ule_trans`. Keeping them separate matters: a
ceiling inside the model says nothing about a word no plan placed, and a word
the plan placed is only in bounds because the ceiling is. `scripts/ul6-transfer`
refuses both weakenings (a ceiling turned into an equality, a ceiling raised
past the model) and the third mistake that separation catches — taking
`plan_places` at the lowering's **source** word instead of its image.

`plan_ceiling` and `plan_places` are uninterpreted here; the figure comes from
the pass (`HardwareBoundsGate`'s rows, `off + size <= extent` — the same rows
`mm0/refinement_ledger.mm0` checks arithmetic over through `ul5.pass_emission`),
and `mm0/trusted_edges.json` names it as the producer. This file makes the
premise auditable, not self-certifying.

## The two residual lowerings

| Edge | Id in `trusted_edges.json` | Vocabulary |
|---|---|---|
| CPU: CLIF → ISA | `ul6.cpu_clif_isa` | `cpu_admit`, `cpu_admit_state`, `refines_cpu`, `refines_cpu_cell`, `frames_cpu_cell` |
| GPU: MLIR → target | `ul6.gpu_mlir_target` | `gpu_admit`, `gpu_admit_state`, `refines_gpu`, `refines_gpu_cell`, `frames_gpu_cell` |

A lowering is a **term**, not an axiom: what it does to a word is what the pass
measured. Its edge is a definition, written image-first because that is the
direction PC02's order law composes (`ueq_sub_le` rewrites the left argument of
`ule`, so the target is what the bound travels *to*):

```text
safe_hi  x  =  ule x u100                      -- under the admitted bound
safe_lo  x  =  ule uzero x                     -- over the carrier's least element
refines_cpu src tgt  =  ueq (cpu_admit src) tgt
refines_cpu_cell m i =  ueq (cpu_admit (mget m i)) (mget (cpu_admit_state m) i)
frames_cpu_cell  m j =  ueq (mget m j) (mget (cpu_admit_state m) j)
```

`refines_*_word` / `refines_*_cell_word` / `frames_*_cell_word` unfold those
definitions once (a `def`-typed hypothesis is transparent in a goal, not in
argument position), so each transfer is one application of `ueq_sub_le` to the
plan's bound.

## What is proved

| Theorem | Claim |
|---|---|
| `safe_lo_any` | `safe_lo x` for every word — the lower end is a carrier law |
| `source_safe_hi`, `source_safe_lo` | PC02's clamp meets both ends |
| `plan_places_bound`, `plan_ceiling_bound` | the plan placed the word and the ceiling is in bounds ⊢ the word is |
| `refines_cpu_word`, `refines_gpu_word` | the word-level edge equations, unfolded |
| `refines_*_cell_word`, `frames_*_cell_word` | the per-cell edge and frame, unfolded |
| `cpu_transfer_hi`, `gpu_transfer_hi` | plan + edge ⊢ `safe_hi` target |
| `cpu_state_cell_hi`, `gpu_state_cell_hi` | the same transfer for one cell of a state |
| `state_frame_cpu_hi`, `state_frame_gpu_hi` | a cell the lowering left alone keeps its bound |
| `cpu_gpu_transfer_hi` | the composed pairing: GPU edge from the CPU image |
| `cpu_transfer_from_clamp` | `SourceSafe ∧ Refines ⇒ TargetSafe` at `source_clamp` |
| `clamp_ir_bound` | PC03's `edge_src_ir` ⇒ `ule i u100` (its `edge1_bound`, consumed here) |
| `clamp_chain_cpu_hi`, `clamp_chain_gpu_hi` | the whole pipeline: clamp (PC03) → lowering → `safe_hi` target |

The chain theorems are the point of assembling PC03's relation in: the first
hop is the edge PC03 already proves is the clamp's, so the certificate covers
`source_clamp → cpu_admit/gpu_admit → target` instead of two unrelated edges.
The premises they add are the plan's two facts about the lowering's image.

Only the **upper** end transfers. The lower end is `ule uzero x`, which the
carrier's least-element law already gives for every word; a transfer theorem
for it would be a premise that earns nothing, and `safe_lo_any` says so once
rather than dressing it as an edge obligation.

## Trust boundary

The fragment adds **no axioms**. What it does not claim:

- that the plan placed the words it says it placed, or that its ceiling is the
  highest it placed — `plan_places` is an uninterpreted predicate over an
  uninterpreted `plan_ceiling`, and `mm0/trusted_edges.json` records that as
  unchecked with the producer that owes it (`HardwareBoundsGate`'s rows);
- that the pass measured the word it says it measured: `cpu_admit`/`gpu_admit`
  are uninterpreted terms, so a lowering that admitted an out-of-bounds word
  would still satisfy every proof here;
- any safety property beyond the single upper bound — no progress, no
  aliasing, no capacity;
- that a trace is more than a finite chain: there is no induction here.

`scripts/check-trusted-edges` closes the loop between the two files: every
`lowering` edge declared in `trusted_edges.json` must be named by a
`-- edge: <id> theorem: <name>` line in `transfer.mm0`, that theorem must be
stated and proved, and no marker may name an edge the file does not declare.
An edge nobody certified and a certificate leaning on nothing are both refused.

## What the controls refuse

`scripts/ul6-transfer` mutates the artifacts and requires refusal:

1. the plan's ceiling premise replaced by an unrelated equality — the step stops
   being a bound;
2. the ceiling raised to `u101`, past the admitted model — the premise the proof
   consumes is no longer the premise the statement states;
3. the plan premise taken at the lowering's source word instead of its image —
   a plan that placed the source says nothing about the word that was emitted;
4. the proof consuming the GPU edge where the CPU edge is stated;
5. the edge equation flipped (`refines_cpu = ueq tgt (cpu_admit src)`) — the
   order law rewrites the target, so the flipped relation no longer composes;
6. the chain theorem instantiated with PC03's clamp edge where the lowering's
   edge belongs — the two hops are different relations, not interchangeable.

A finite control then exhibits why the premise is load-bearing: `x = 101`
satisfies `target = admit source` and lies outside `u100`, and a lowering that
rounds `100` up to `101` is exactly what the bound premise refuses.

## Reproduce

```sh
python3 scripts/ul6-transfer
python3 scripts/check-trusted-edges check
python3 scripts/check-trusted-edges selftest
```

## Still open

- The state is a `Mem` — one word per index — because that is the carrier PC02
  owns. A state whose *live* cells are a subset (the slot set a placement plan
  records) needs a domain predicate, and a predicate this layer invented would
  be a claim about the pass rather than about the transfer. The plan's rows are
  where that lives today.
- `plan_ceiling` is read as a single number for both edges. The real layout pass
  has one ceiling per buffer and per edge; splitting it is a change to the plan
  vocabulary (`plan_ceiling_<edge>`), not to the transfer step, and belongs with
  the producer that computes it.
