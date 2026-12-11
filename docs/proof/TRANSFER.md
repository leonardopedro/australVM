# UL6 backend transfer: `SourceSafe ∧ Refines ⇒ TargetSafe`

This is the transfer half of `UL6`. Its sibling is the layout half —
`../timepiece/Layout.lean`'s twelve `rfl` certificates, re-emitted as
`mm0/layout_certificate.{mm0,mm1}` — which settles the *index* law a lowering's
tiles are placed under. This half settles what happens to the *safety predicate*
when the lowering carries a word from its source to its target.

The specification is `mm0/proof_chain/transfer.mm0`; the checked proofs are
`mm0/proof_chain/transfer.mm1`; `scripts/ul6-transfer` assembles and checks
them, and `scripts/verify-invariants` runs that script.

## Assembly, not import

MM0 has no import form, so this layer reuses PC02 **and** PC03 by **assembly**:
`scripts/ul6-transfer` concatenates `word.mm0` + `relation.mm0` + `transfer.mm0`
(and the three `.mm1`s) and checks the concatenation with `mm0-c`. The fragment
declares no `sort`, `axiom`, `delimiter` or `provable sort` of its own — the
script refuses it if one appears — so the word carrier, `ule`/`ueq`, `uzero`,
`u100`, `source_clamp` and `clamp_upper` can only come from PC02, and the
chain's first hop (`edge_src_ir`, `edge1_bound`) only from PC03. The assembled
theory is `3 sorts, 20 term/def, 39 ax/thm`, and the 12 new theorems are UL6's.

## The two residual lowerings

| Edge | Id in `trusted_edges.json` | Vocabulary |
|---|---|---|
| CPU: CLIF → ISA | `ul6.cpu_clif_isa` | `cpu_admit`, `refines_cpu` |
| GPU: MLIR → target | `ul6.gpu_mlir_target` | `gpu_admit`, `refines_gpu` |

A lowering is a **term**, not an axiom: what it does to a word is what the pass
measured. Its edge is a definition, written source-first because that is the
direction PC02's order law composes:

```text
safe_hi  x  =  ule x u100          -- under the admitted bound
safe_lo  x  =  ule uzero x         -- over the carrier's least element
refines_cpu src tgt = ueq (cpu_admit src) tgt
refines_gpu src tgt = ueq (gpu_admit src) tgt
```

`refines_*_word` unfolds those definitions once (a `def`-typed hypothesis is
transparent in a goal, not in argument position), so each transfer is one
application of `ueq_sub_le` to the lowering's bound premise.

## What is proved

| Theorem | Claim |
|---|---|
| `safe_lo_any` | `safe_lo x` for every word — the lower end is a carrier law |
| `source_safe_hi`, `source_safe_lo` | PC02's clamp meets both ends |
| `refines_cpu_word`, `refines_gpu_word` | the edge equations, unfolded |
| `cpu_transfer_hi`, `gpu_transfer_hi` | bound law + edge ⊢ `safe_hi` target |
| `cpu_gpu_transfer_hi` | the composed pairing: GPU edge from the CPU image |
| `cpu_transfer_from_clamp` | `SourceSafe ∧ Refines ⇒ TargetSafe` at `source_clamp` |
| `clamp_ir_bound` | PC03's `edge_src_ir` ⇒ `ule i u100` (its `edge1_bound`, consumed here) |
| `clamp_chain_cpu_hi`, `clamp_chain_gpu_hi` | the whole pipeline: clamp (PC03) → lowering → `safe_hi` target |

The chain theorems are the point of assembling PC03's relation in: the first
hop is the edge PC03 already proves is the clamp's, so the certificate covers
`source_clamp → cpu_admit/gpu_admit → target` instead of two unrelated edges.
The only premise they add is the lowering's measured bound law.

Only the **upper** end transfers. The lower end is `ule uzero x`, which the
carrier's least-element law already gives for every word; a transfer theorem
for it would be a premise that earns nothing, and `safe_lo_any` says so once
rather than dressing it as an edge obligation.

## Trust boundary

The fragment adds **no axioms**. What it does not claim:

- that a lowering's image is inside the bound — that is the premise `hlaw`, and
  it is what `mm0/trusted_edges.json` records as unchecked, with the producer
  that owes it (`safestos/cranelift/src/{isa,hardware_gate}.rs` for the CPU
  edge, `lib/gpu/Gpu_mlir.ml` for the GPU edge);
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

1. the bound premise replaced by an unrelated `ueq` — the step stops being a
   bound;
2. the bound raised to `u101`, past the admitted model — the premise the proof
   consumes is no longer the premise the statement states;
3. the proof consuming the GPU edge where the CPU edge is stated;
4. the edge equation flipped (`refines_cpu = ueq tgt (cpu_admit src)`) — the
   order law rewrites the target, so the flipped relation no longer composes;
5. the chain theorem instantiated with PC03's clamp edge where the lowering's
   edge belongs — the two hops are different relations, not interchangeable.

A finite control then exhibits why the premise is load-bearing: `x = 101`
satisfies `target = admit source` and lies outside `u100`, and a lowering that
rounds `100` up to `101` is exactly what the premise refuses.

## Reproduce

```sh
python3 scripts/ul6-transfer
python3 scripts/check-trusted-edges check
python3 scripts/check-trusted-edges selftest
```

## Still open

- The transfer is stated for one word per state. A state that carries several
  words needs a per-word instance and a state-level composition; the current
  vocabulary has no tuples, and inventing one here would be a new rule.
- The CPU edge's bound law is trusted, not read from `mm0/isa.mm0`: the ISA
  model states the memory opcodes, not a numeric ceiling. Reading a ceiling out
  of a placement plan and feeding it to `hlaw` is the next refinement, and it
  belongs to the pass that computes it (`HardwareBoundsGate`), not to this file.
