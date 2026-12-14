# Lean 4 → DeltaNets → MM0 — Adapted Plan

> **Adapted 2026-10-23; re-grounded 2026-10-25** against the tree. The
> original generic plan proposed *building* four modules (a Nanoda↔AustralVM
> flat-AST C ABI, an Austral-language DeltaNets engine, a `cic.mm0`, and an
> mm0-rs synthesizer). Three of the four already existed here in
> better-integrated form, and Phases C and D have since landed — so this plan
> **reweights toward improving the existing implementation**, per the standing
> rule:
>
> **Improving an existing feature outranks adding a new one. There is
> exactly one DeltaNets implementation in this project
> (`unfer/logos/src/deltanet`), driven from AustralVM through
> `lib/deltanet_plugin.ml` and `prob_kernel` — it is improved here, never
> duplicated.**
>
> **State at 2026-10-25:** Phases A–D landed and green. Measured here:
> `cargo test -p logos --lib` clean (303 passed, 1 ignored, including the five
> reducer tests §9.1 adds), `scripts/lean2mm0 check` byte-identical, `selftest`
> refusing both tampered anchors, and `mm0-rs` + `mm0-c` accepting both
> certificates — the `phase-d` CI job runs the same three. §9 is what changed
> in this iteration: the reducer correctness pass, the trust-split budget, the
> coverage label, and the emitter self-test — all *inside* the existing
> pipeline, no new module.
>
> Numbers deliberately absent: `prob_kernel`'s test count is not quoted here
> because this host cannot rebuild that crate (its `gemm-f16` dependency
> assembles `+fullfp16` instructions and the host is `aarch64` without the
> feature), so any figure would be second-hand. The kernel path this document
> is about — `logos::deltanet` — is built and tested here.
>
> **Active execution plan (2026-11-27):** This document is the single
> unified MM0 proof plan, with two active lanes:
> - **§14** — scaling the progressive Lean 4 → MM0 translator
>   (`scripts/lean-typing-proof`, `scripts/lean-proof-scan`, `scripts/lean2mm0`,
>   and direct `.mmb` synthesis via `scripts/mmb_emit.py`) and closing the 104
>   remaining `ConLeche.Model` resource failures while keeping `docs/cic.mm0`,
>   `docs/cic_typing.mm0`, the 3,871-row ledger, and
>   `scripts/check-lean-typing-proof` invariant.
> - **§15** — compositional proof-producing compilation in MM0 (`PC00`–`PC15`,
>   consolidated from the former `PLAN_proof_chain.md`) across Austral →
>   KernelIR → WGSL / MLIR / CPU / GPU / NPU representations, sharing the same
>   frozen `mm0-c` root of trust, W3 approval discipline, and §14's
>   scaling/caching infrastructure (`PC08`, `PC15`).

---

## 1. Architecture: generic plan → concrete project

```text
  [ Lean 4 ]
      │  lean4export 3.1.0 (official leanprover/lean4export, NDJSON)
      ▼
  ┌────────────────────────────────────────────────────────────────────────┐
  │ 1. Nanoda verification (EXISTS — unfer/prob_kernel/src/verify.rs, S29) │
  │    • `verify_export` type-checks the NDJSON payload with nanoda_lib    │
  │      (linked in-process — no flat-AST C ABI needed; the generic        │
  │      plan's Module 1 FFI was superseded by this direct linkage).       │
  │    • Verdict: `ProofReport.verified`; hard-fail mode UK-4801.          │
  │    • Pinned fixtures: confluence.ndjson, layout_bijective.ndjson, …    │
  └───────────────────────────────────┬────────────────────────────────────┘
                                      │ conversion goals (defeq t₁ t₂)
                                      ▼
  ┌────────────────────────────────────────────────────────────────────────┐
  │ 2. DeltaNets normalization & canonicalization (EXISTS, IMPROVED —     │
  │    unfer/logos/src/deltanet, Rust, inside the unfer kernel)            │
  │    • `compile_to_net` → `reducer::reduce` (≤1M iters, free-list slot  │
  │      recycling, native Prim evaluation = the "graph-to-native trap"). │
  │    • Canonicalization: root-directed canonical serialization          │
  │      (`unf::canonical_serialize`) → `unf_hash` (SHA-256) — the        │
  │      content-addressed UNF identity. Algebraic layer: `ted` over      │
  │      ℤ/2⁶⁴ for the Int64 fragment.                                    │
  │    • **NEW this iteration**: `unf::isomorphism_witness` — the         │
  │      conversion certificate π : V(G₁) → V(G₂) the generic plan's      │
  │      Module 2.3 promised, derived from the *same* canonical walk      │
  │      (no second traversal scheme, no new hash — docs/ENGRAM.md        │
  │      discipline) and re-checkable via `IsomorphismWitness::verifies`. │
  └───────────────────────────────────┬────────────────────────────────────┘
                                      │ equal UNF digests + witness π
                                      ▼
  ┌────────────────────────────────────────────────────────────────────────┐
  │ 3. Conversion-check seam (EXISTS — this iteration)                     │
  │    • `prob_kernel::logos::austral_defeq(a, b)` — in-process kernel    │
  │      API: reduce both sides, report `equivalent`, both UNF and TED    │
  │      digests, and the witness.                                         │
  │    • `uk_austral_defeq` — the C ABI symbol (S29-registered: registry  │
  │      row, EXPECTED_SYMBOLS.txt, generated header, UNFER_SYMBOLS,      │
  │      ProverRunner preset, UK-4805 failure code, `austral_defeq` event).│
  │    • `logos iso <a> <b> [--json]` — the same check as a CLI          │
  │      subprocess (exit 0 equivalent / 2 not equivalent / 1 failed),    │
  │      the shape `formalize`/`Deltanet_plugin`-style callers parse.     │
  │    • `Deltanet_plugin` now asks the *conversion* question: the       │
  │      initializer and the compiler's evaluated literal must reduce to  │
  │      the same net, certificate included (`austral_defeq_translate`    │
  │      bridge). Equal nets ⇒ equal values, so this subsumes the legacy  │
  │      float-comparison gate (kept as fallback; it was lossy above 2^53 │
  │      and never equal for NaN).                                         │
  │    • `deltanet::unf` remains the sole hash authority; nothing here    │
  │      introduces a second net representation.                           │
  └───────────────────────────────────┬────────────────────────────────────┘
                                      │ Phase D: .mmb emission (toolchain
                                      │ provisioned, see §5) →
                                      ▼
  ┌────────────────────────────────────────────────────────────────────────┐
  │ 4. MM0 target theory (SPEC EXISTS — docs/cic.mm0, adapted)             │
  │    • Rewritten from generic CIC to the *actual* agent signature:      │
  │      tapp/tabs/tcon/tfold/tdup/tera/tprim/lits/tentity + teq + the     │
  │      certificate rule `net_isomorphism_step`.                          │
  │    • Emission (mm0-rs) and the mm0-c root of trust: Phase D, §5.       │
  └────────────────────────────────────────────────────────────────────────┘
```

### Mapping table

| Generic plan module | Concrete component | Status |
|---|---|---|
| §1 Nanoda flat-AST C ABI (`bridge.h`) | `prob_kernel::verify::verify_export` (nanoda_lib linked in-process, S29) | **Exists** — FFI superseded; no new ABI surface needed |
| §2 Austral-language `DeltaNet.Core/Parallel/Canonicalize` | `unfer/logos/src/deltanet` (Rust: `compiler`, `reducer`, `readback`, `symbolic`, `ted`, `unf`) | **Exists** — improved, not duplicated |
| §2.1 linear node pool / slot recycling | `Net::free_list` + `freed` forwarding stubs in `deltanet::types` | Exists (single-threaded) |
| §2.2 multicore work-stealing CAS loop | — | Deferred → `PLAN_parallel_australvm.md` (§5); correctness pass landed, §9 |
| §2.3 WL canonicalization + isomorphism witness π | `unf::canonical_serialize` (root-directed DFS, backrefs for cycles) + **`unf::isomorphism_witness`** | **Exists + improved (this iteration)** |
| §1/§4 conversion-check C ABI `reduce_and_check_isomorphism` | **`prob_kernel::logos::austral_defeq` + `uk_austral_defeq` + `logos iso`** | **Exists + S29-registered (this iteration)** |
| §3 `cic.mm0` (generic CIC) | `docs/cic.mm0` (agent-signature theory + `net_isomorphism_step`) | **Spec adapted (this iteration)** |
| §4 mm0-rs `.mmb` synthesizer | `scripts/lean2mm0` → `mm0/*.mm1` → `mm0-rs compile` | **Exists** — Phase D, §7 |
| §4 mm0-c root of trust | `mm0-c <stem>.mmb < <stem>.mm0` | **Exists** — Phase D, §7, gated in CI |
| AustralVM compiler-side gate | `lib/deltanet_plugin.ml` (`deltanet_unf` pass, via `CamlCompiler_rust_bridge.austral_unf_json` + `austral_defeq_json`) + `lib/formalize_plugin.ml` (`logos unf` subprocess) | Exists — conversion-gated (this iteration) |

The Austral→DeltaNets compiler cycle (S36/S37 in `unfer/docs/LOGOS.md`):
`Deltanet_plugin` serializes every top-level constant to the Austral subset,
calls the kernel's `uk_austral_unf` through the cranelift bridge, and rejects
the module when the kernel's UNF value disagrees with the compiler's own
evaluation. The kernel's unique normal form is the independent arbiter —
exactly the "call the kernel from the compiler" direction this plan needs for
conversion checking, so Phase C only has to *extend* that seam with the
witness, not build a new one.

---

## 2. Design rules this adaptation follows

1. **Improve, don't duplicate.** The witness (Module 2.3's missing piece) is
   ~200 lines *inside the existing `unf.rs`*, derived from the canonical
   serializer's own visit order. A second traversal scheme would be a second
   thing to trust.
2. **No new hash, no second net representation** (`docs/ENGRAM.md`
   discipline). The witness adds bytes to no digest; `unf_hash` and
   `ted_hash` values are unchanged, so every pinned fixture
   (`prob_kernel/tests/fixtures/*.ndjson`, engram keys, `uk_austral_unf`
   reports) stays valid.
3. **Hash stability is a contract.** `unf.rs` tags are load-bearing: the
   five legacy tag bytes and the `prim_tag` discriminant mapping must not
   change; the witness rides on the same serialization.
4. **One dispatch seam.** Source-shape dispatch (module body / function /
   statement list / expression) was duplicated in `prob_kernel` and now
   lives once in `logos::translate::translate_austral_any`, shared by the
   kernel op, the CLI `iso` command, and any future `uk_*` symbol.
5. **Certificates are re-checkable.** A witness is only as good as the
   traversal that produced it, so `IsomorphismWitness::verifies`
   re-walks both nets, requires the pairing to be exactly the canonical zip,
   and checks kind- and wiring-preservation under π. Emitters must call it.
6. **New `uk_*` symbols stay behind the S29 checklist** (EXPECTED_SYMBOLS
   txt, generated C header, australVM `UNFER_SYMBOLS`, `GrantSet.kernel`).
   Applied in full for `uk_austral_defeq` (Phase C, executed — see §3).

---

## 3. Executed this iteration (2026-10-23)

All items below are landed and tested.

* **Isomorphism witness** — `unfer/logos/src/deltanet/unf.rs`:
  `IsomorphismWitness` + `isomorphism_witness(g1, g2)` + `canonical_walk` +
  `verifies`. Handles freed-node forwarding stubs, sharing, cycles
  (back-references), unwired aux ports; refuses (`None`) on unequal
  serializations; errors propagate the depth guard. Tests: allocation-order
  permutation, tamper rejection, sharing, cycles, end-to-end over reduced
  translations.
* **Reduced nets carried on the translation** —
  `logos::translate::UnfTranslation.net`, so conversion checks reuse the
  nets the pipeline already reduced instead of re-compiling.
* **Shared ingestion dispatch** — `logos::translate::translate_austral_any`;
  `prob_kernel::logos` now delegates to it (dedup, same semantics).
* **Conversion-check kernel API** — `prob_kernel::logos::austral_defeq` +
  `AustralDefeqReport` (equivalence verdict, both UNF digests, both TED
  digests, witness). Tests pin the net-vs-algebraic distinction:
  `(x + x)` vs `(2 * x)` are *not* net-equal but share a `ted_hash`.
* **CLI conversion check** — `logos iso <a> <b> [--json]` with the
  `unf`-style exit-code contract (0/2/1) and tab-separated or JSON output.
* **Adapted target theory** — `australVM/docs/cic.mm0`: MM0 spec over the
  real agent signature, with `valid_iso` + `net_isomorphism_step` as the
  certificate rule. **Validated 2026-10-23 with the real toolchain**:
  `mm0-rs compile` elaborates it and `mm0-c` verifies the emitted `.mmb`
  back against it (both exit 0) — two syntax fixes the validator forced
  (`provable sort Prop`, a declared `infixr` implication, and a
  `delimiter` declaration for parentheses in math strings).
* **This document** — the plan rewritten against the concrete project.

### Executed this iteration (2026-10-23, continuation — Phase C + toolchain)

* **mm0 toolchain provisioned** — `mm0-rs` (Rust elaborator/compiler) and
  `mm0-c` (the C root-of-trust verifier) built from
  `github.com/digama0/mm0` and installed to `~/.local/bin` on this host;
  system-wide: `sudo install -m755 mm0-rs mm0-c /usr/local/bin/`. Requires
  rustc + gcc only — no sudo needed to build.
* **`cic.mm0` validated end-to-end** — `mm0-rs compile cic.mm0 -> cic.mmb`
  (3 sorts, 20 terms, 11 axioms, exit 0), then `mm0-c cic.mmb < cic.mm0`
  (exit 0): the emitted binary checks back against the source with the
  frozen verifier. The validator forced three fixes (declared `infixr`
  implication, `provable sort Prop`, a `delimiter` declaration for parens).
* **`uk_austral_defeq` registered (S29, complete)** — one registry row
  (`Observe`-kind) in `unfer_protocol::symbols`; `scripts/gen_symbol_artifacts`
  regenerated `EXPECTED_SYMBOLS.txt` (92 uk_) and `unfer_kernel.h`; new
  `KernelEvent::AustralDefeq` with its `handles.rs` matcher; UK-4805
  (`AUSTRAL_DEFEQ_FAILED`, consts + names table); `GrantSet` ProverRunner
  preset extended; australVM `UNFER_SYMBOLS` row; FFI tests for the
  witness-carrying report, the not-equivalent-yet-success verdict, the
  UK-4805 path and result-channel freshness (S46).
* **`Deltanet_plugin` conversion gate** — the pass now asks the *conversion*
  question: initializer `src` vs the compiler's evaluated literal as source
  (`uk_austral_defeq` via the new `austral_defeq_translate` bridge),
  certificate included. Equal nets ⇒ equal values, so the witness check
  subsumes the legacy float comparison — which was lossy for Int64
  magnitudes above 2^53 and never equal for NaN. The legacy comparison is
  kept as the fallback (bridge without the defeq surface, malformed report),
  and the "error must not pass silently" doctrine carries over. The bridge
  UNF/defeq now share one kernel model (`deltanet_bridge_model`).

Verification: `cargo test -p logos` (298 lib tests + integration suites,
all green), `cargo test -p prob_kernel --lib logos`, `cargo test
-p unfer_protocol`, `cargo test -p unfer_ffi --test ffi austral_defeq`,
australVM `make bridge` + `make test` (incl. `DeltanetPluginTest`) —
commands re-runnable; counts recorded by the runner, not trusted
from prose.

---

## 4. What the generic plan got right (kept)

* **Unique normal forms as identity.** Confluence is the backbone: formal
  in `unfer/logos/lean/Confluence.lean` (kernel-computed `rfl`, exported via
  lean4export 3.1.0, re-verified in nanoda) and cheap-checked at runtime by
  the fixed-point self-check in `translate_coreir`.
* **Proof-irrelevance analogue.** `ProofReport.verified` (nanoda) and the
  UNF digest (DeltaNets) are the same pattern: external engine → boolean +
  content-addressed certificate.
* **The mm0-c root of trust.** A small, frozen, auditable verifier outside
  the TCB of Lean/nanoda/AustralVM remains the end goal of Phase D.
* **Decoupling.** The reduction engine can be optimized (Phase E) without
  touching proof soundness, because certificates are *checked*
  (`verifies`), not trusted.

## 5. Deferred phases (not executed — prerequisites named)

* **Phase C — kernel symbol for the conversion check.** ✅ **Done
  (2026-10-23, iteration 2)** — `uk_austral_defeq` is S29-registered end to
  end and `Deltanet_plugin` gates on conversion with the witness; see §3.
* **Phase D — `.mmb` emission + mm0-c.** ✅ **Done (2026-10-23, iteration
  3)** — see §7: `australVM/scripts/lean2mm0` transpiles the pinned
  nanoda-verified lean4export of `timepiece/GapCertificate.lean` into
  `mm0/gap_certificate.{mm0,mm1}` over `docs/cic.mm0`, mm0-rs elaborates
  the proofs, and mm0-c re-verifies the `.mmb` (both exit 0); the round trip
  is gated in `scripts/verify-invariants`. (The earlier Phase-D note —
  toolchain provisioned, `cic.mm0` round trip green, theorem side
  remaining — is superseded by §7.)
* **Phase E — parallel reduction.** Lock-free multicore active-pair
  reduction stays *out* of this plan; when pursued it follows
  `PLAN_parallel_australvm.md` and must keep `unf_hash`/witness outputs
  bit-identical to the single-threaded reducer (same canonical walk, same
  digests) — that identity is the regression test.

---

## 7. Executed this iteration (2026-10-23, continuation — Phase D)

Phase D's remaining piece — the *theorem* side — is landed:

* **`cic.mm0` rule form fixed for applicability.** The structural rules
  stated their premises `->`-inside-formula; MM0 has no internal modus
  ponens, so such an axiom only proves an *implication term* is derivable
  and can never be *applied*. Restated with `>` hypothesis binders
  (`teq_symm`, `teq_trans`, `teq_app`, `teq_subst`, `tsubst_beta`,
  `fold_nil`, `fold_cons`, `net_isomorphism_step`), which is the form the
  generated proofs consume. `cic.mm0` revalidates (mm0-rs + mm0-c, exit 0).
* **The emitter — `australVM/scripts/lean2mm0`** (stdlib-only Python,
  ~1k lines). Input: the pinned lean4export NDJSON of
  `../timepiece/GapCertificate.lean` (sha256 in the artifact header), the
  same fixture nanoda re-verifies in unfer's prob_kernel suite. Output:
  `mm0/gap_certificate.{mm0,mm1}` — the two streams line-identical except
  `pub` and the proof tail (self-checked), with `docs/cic.mm0` embedded
  verbatim so either file stands alone for audit.
  * **Encoding**: each Lean def's unfolded body becomes a `Term` in the
    agent signature — `tint`/`ttrue`/`tfalse` literals, `tprim <prim_tag>`
    at the *exact* `unf.rs` byte tags, `tentity` for symbol-level
    applications (Nat.div → `idiv`). Lean-level recursion (pow10's brecOn)
    is *evaluated*, not encoded — the signature has no recursion agent,
    exactly what cic.mm0 prescribes for `teval`.
  * **Proofs**: congruence lifting (`teq_app`) to ground redexes, then
    `prim_eval` + a grounded `teval` bridge axiom per (op, a, b), or a
    direct grounding axiom for bool-valued prims / `not` / `idiv`
    (outside `prim_eval`'s tint codomain). Every grounding axiom is a
    trivially checkable decimal fact — the auditing stance.
  * **Self-verification before emitting**: every redex is evaluated by an
    independent evaluator pass and must equal the encoded literal.
* **Root of trust green**: `mm0-rs compile gap_certificate.mm1` (3 sorts,
  46 term/def, 39 ax/thm, no warnings — a warning is a proof hole here)
  and `mm0-c gap_certificate.mmb < gap_certificate.mm0` both exit 0. Nine
  certificates: read_gap/read_width, gap/width aggregates, lower/upper,
  lower_pos, upper_gt_lower, strong_coupling_consistency.
* **Modes**: `generate` (regenerate), `check` (drift gate, no toolchain
  needed), `verify` (check + mm0-rs + mm0-c; toolchain absence is a
  distinct exit 2, never a silent pass).
* **Gated**: `scripts/verify-invariants` Phase-D section runs the drift
  check always (python3) and the full verify when mm0-rs/mm0-c are on
  PATH, else records an explained gap — mirroring the why3 gates' stance.
  23 passed / 2 explained gaps (why3 absent) / 0 failed.
* **Second source — `layout_certificate` (follow-up iteration)**: the same
  emitter now drives a second pinned nanoda-verified export,
  `../timepiece/Layout.lean` → `mm0/layout_certificate.{mm0,mm1}` — ten
  rfl certificates over shapes gap never exercised: a source-defined
  inductive (`OuterState`), list constructors/recursors (`List.rec`/
  `casesOn` machinery), `Nat.mod`, `HMod`, and Bool chains over `&&`/`||`/`!`.
  The evaluator grew a generic ADT layer (constructor/recursor dispatch
  registered from the export's own `inductive` blocks) and demand-driven
  IHs — thunks forced only where the kernel would reduce them, which turns
  the 32×32-grid `eraseDup` scan from quadratic to linear (2.3 s, not 20+
  min). mm0-rs + mm0-c accept it (3 sorts, 39 term/def, 29 ax/thm; the two
  surviving `swizzle_*` certificates were added later — see below).

  The rework of 2026-12-11 replaced the two per-shape image certificates
  (`swizzle_row_images_verified`, `swizzle_grid_images_verified`) with
  general theorems over every `(a, b, m)` with `0 < m` — `row_image_eq` and
  `grid_image_eq`. Those cannot be certificates here: the emitter re-derives a
  *closed Bool* reduction, and `cic.mm0`'s `teq` layer has no induction, so a
  quantified statement has no finite spine to reduce. They stay in the export
  (nanoda type-checks them) and the artifact names them on a
  `-- not-certified:` line generated from `SOURCES`, which is exactly what
  the shrinking certificate set 12 → 10 must not do silently.
* **Trust split — pinned per def, not prose**: the emitter tags every
  `<x>_checked` in the artifact itself and counts the classes in the file
  header, so the trust story cannot rot away from the code. The split:
  * `layout_certificate`: **5 structural / 5 grounded**. Structural:
    `conflict_pair`, `image_too_small`, `grid_image_small` — scalar prim
    spines (and/or/not, eq, lt) whose reduction mm0-c checks step by step
    via congruence, `prim_eval` bridges and grounded instances — plus the
    two remaining `swizzle_*` certificates (rotation, rotation composition),
    whose `Nat.mod`/eq spines are structural too.
    Grounded:
    `bijective`, `lookup_inverse`, `insert_existing`, `insert_new`,
    `row_even` — list computations (`nodup`/`all`/`map` over
    `brecOn` machinery) with no agent in the signature, evaluated to
    `ttrue`; their anchor is nanoda's kernel-verified rfl plus the
    emitter's two independent paths (evaluator vs net reduction), and
    mm0-c verifies only the resulting tautology.
  * `gap_certificate`: **9 structural / 0 grounded** — the aggregates keep
    their full net spine even where subterms (pow10) were evaluated.
  * Structural ≠ fully checked by mm0-c alone: literal leaves inside a
    structural spine (`rowImage.length → 16`) are emitter-evaluated too —
    covered by the dual-path cross-check (evaluator value vs net reduction)
    that generation runs before anything is emitted.
  * **Why the grounded class cannot simply be encoded structurally.** The
    signature has `tnil`/`tcons`/`tfold`/`tabs`/`tapp`/`tsubst`, and `tfold`
    does reduce (`fold_nil`, `fold_cons`). What it cannot do is *compute*: MM0
    has no beta rule for `tapp (tabs b) a` — the theory gives
    `teq (tapp (tabs b) a) (tsubst b a)` with `tsubst` **opaque**, so a fold
    whose step function is a Lean lambda reaches `tsubst b a` and stops. A
    `row_even`-shaped def is `List.all` over a 32-element row: its normal form
    is a tower of `tsubst` applications, not `ttrue`. Encoding it structurally
    would produce a goal no axiom can close, so the emitter evaluates it and
    says so. Making those five structural would require a substitution
    calculus in the theory (a `tsubst` congruence with per-constructor rules) —
    a different, much larger theory, not an emitter fix.
* **CI**: `.github/workflows/ci.yml` has a `phase-d` job that rebuilds the
  frozen mm0 toolchain from digama0/mm0 at the host's pinned commit and
  runs `scripts/lean2mm0 verify` — both certificates re-checked by mm0-c on
  every push.

---

---

## 9. Executed this iteration (2026-10-25)

All inside the existing pipeline: no new module, no second reducer, no new
hash. Every item below is a property the document previously *stated* and now
*checks*.

### 9.1 Reducer correctness — the Phase-E prerequisite

The single-threaded reducer had four defects that surfaced as invalid reads
(`no port at node 3 slot 2`) or silently wrong readbacks, all in
`unfer/logos`:

* `deltanet/types.rs` — `alloc_node` recycled freed ids. A freed node is a
  *forwarding stub* that live ports legitimately point into, so recycling
  rewired walks to an unrelated node. Ids are no longer recycled (the free list
  is gone); `wire`/`get_aux`/`resolve_port` are bounds-guarded, as is the
  freed-node branch of `readback`/`symbolic`.
* `deltanet/reducer.rs` — `commute_dup_through` created one fresh Dup per aux
  port but wired each original port twice and left one of the Dup's outputs
  dangling. Both outputs now terminate on the copies' principals.
* `core_ir/linearity.rs` — the duplication insertion (ΔI/ΔA) wrapped the body
  in extra `Lam`s and left uses pointing at the same wire; multi-use binders
  now keep their name and get a `rename_uses` pass, and `insert_clone_chain`'s
  terminal Dup erases its surplus output instead of leaving an unconnected
  port.

Tests added in `linearity.rs`: `dup_in_lam_reduces_to_a_pair`,
`…_under_application`, `dup_and_let_alias_share_a_normal_form` (UNF-hash
equality), `drop_in_lam_inserts_an_eraser_and_reduces`,
`triple_use_fans_out_through_a_dup_chain`. This is what Phase E (parallel
reduction) must keep bit-identical, so it had to be right first.

### 9.2 Trust split is a budget, not a paragraph

`scripts/lean2mm0` now pins, per certificate, how many definitions are
structurally checked by `mm0-c` and how many are emitter-evaluated, and
**fails generation** when the grounded set widens or the certificate set
changes:

```
gap_certificate      structural=9 grounded=0 certificates=9
layout_certificate   structural=5 grounded=5 certificates=10
```

The reasoning: a regression inside the encoder (an unfold that stops firing, a
prim table entry that stops matching) would quietly move a definition from
*checked* to *evaluated* — the proof would still verify, because a grounded
definition's proof is the tautology `teq ttrue ttrue`. The artifact's header
already counted the split in prose; a prose count cannot fail. The count is now
in `BUDGETS` in the emitter, is emitted as a machine-readable
`-- trust-split: structural=N grounded=M certificates=K` line, and is gated by
`scripts/verify-invariants`.

Widening the budget is still allowed — deliberately, by editing the table in
the same commit that widens it, so the diff shows a human decided. That is the
same posture as the pinned lean4export fixtures.

### 9.3 Both trust anchors are tested by mutation

The document's load-bearing claim is the *dual-path cross-check*: the emitter
re-derives each checked def twice (Lean-side evaluation, and the net encoding's
reduction) and refuses to emit when they disagree. Until now nothing tested
that the refusal happens — a cross-check that never fires is
indistinguishable from one that cannot.

`scripts/lean2mm0 selftest` mutates one value on each path and requires the
emitter to raise:

| Mutation | Anchor it must trip |
|---|---|
| evaluator returns a flipped boolean | `Lean-side evaluation is … not \`true\`` — the kernel-rfl anchor |
| encoder's node value is flipped after encoding | `net reduction is … not \`true\`` — the evaluator-vs-net anchor |

Both run against the real pinned exports, so the mutation is applied to a
computation the emitter has already been shown to accept. Unmutated generation
is asserted clean in the same run. Gated by `scripts/verify-invariants` and by
the `phase-d` CI job (no mm0 toolchain needed: the mutation is caught before
any `.mmb` is produced).

### 9.4 Theory substrate is labelled, not implied

`docs/cic.mm0` declares more of the agent signature than the two certificates
exercise. Rather than describe that in prose (which goes stale the moment the
encoder changes), each artifact now carries the answer it was generated from:

```
-- theory coverage: used=tapp,tint,ttrue,tfalse,tprim,tentity,teval
--   unused=tvar,tabs,tf64,tcon,tnil,tcons,tfold,tdup,tera,tsubst
```

(`gap_certificate`; `layout_certificate` differs only in that it never emits
`tfalse`.) The line is scanned from the *generated* declarations only — the
`.mm0` embeds `cic.mm0` verbatim for audit, so scanning the whole file would
mark everything used — and it is part of the drift gate, so a change in what
the encoder emits shows up as a diff.

What the unused set means, precisely:

- `tcon`/`tnil`/`tcons`/`tfold` are the constructor spine and the structural
  fold. The encoder *can* emit them (`const_node` on a surviving constructor
  application), but every list-shaped computation in these two sources is
  grounded, for the reason §7 gives: without a `tsubst` calculus a fold over a
  lambda normalizes to a tower of opaque `tsubst` applications, never to
  `ttrue`. So the spine support is exercised by construction, not by these
  certificates.
- `tabs`/`tvar` are the binder and the De Bruijn index: the two sources have
  no open terms (every certificate is a closed `Bool` computation), and
  `pow10`'s `brecOn` machinery is evaluated rather than encoded.
- `tf64` is the F64 literal. Neither source computes on floats.
- `tdup`/`tera` are the duplication and erasure agents. Ground `Bool`
  computations never need them; they appear in the *net* side of the pipeline
  (`deltanet::reducer`), which is not what this theory certifies.
- `tsubst` is the opaque substitution term of `tsubst_beta`. It is declared
  because the beta rule needs it; it is unused because nothing here reasons
  about a beta redex it cannot evaluate.

A later reader can therefore tell a checked rule from a reserved one without
trusting a paragraph: the paragraph is generated from the same pass. The drift
gate keeps it honest in one direction (artifact vs regeneration);
`scripts/verify-invariants` keeps it honest in the other, by requiring every
`used=` name to be a `term` the theory declares — a name invented by the
encoder would otherwise produce a coverage line that reads complete and a
certificate `mm0-rs` rejects at the next gate.

---

## 10. Resource note (revised)

The generic plan estimated ~2,500 LOC for a new DeltaNets engine, ~1,200 for
Nanoda instrumentation and ~1,800 for an mm0 synthesizer against a 2–3
engineer team over 10 months. Measured in this tree: the engine is ~2.5k lines
of Rust that already existed, `scripts/lean2mm0` is ~1.5k lines of stdlib-only
Python, `docs/cic.mm0` is 122 lines, and this iteration's delta is the
reducer-fix set (§9.1) plus ~120 lines of emitter/gate code (§9.2–9.3). The
remaining genuinely-new work is the substitution calculus §7 names — sized in
weeks, and independently verifiable at each step.

---

## 11. Wave 3 — the statement of record over set.mm (2026-10-29)

§7's certificates prove closed Boolean reductions over an *embedded*
`cic.mm0`. This layer carries the **statement itself** — the quasi-Riemann
hypothesis at 7/8 — into the real Metamath corpus, importing set.mm instead
of re-axiomatizing it:

* **Artifact.** `mm0/quasi_rh_7_8.{mm0,mm1}` (51 lines) is generated from
  the same pinned export as `quasi_rh_certificate` (the `STATEMENTS` table
  in `scripts/lean2mm0`). The whole statement is one axiom:

  ```
  import "metamath/set.mm0";   (the .mm1 imports "metamath/set.mmu")
  delimiter $ ( $ $ ) $;
  axiom riemannZeta_ne_zero_of_seven_eighths_lt_re (s: class):
    $ wcel s cc $ > $ wbr (co c7 cdiv c8) (cfv s cre) clt $ > $ wne (cfv s czeta) cc0 $;
  ```

  which reads `s ∈ CC → ( 7 / 8 ) < ( Re ` s ) → ( ζ ` s ) ≠ 0` — exactly
  the source-of-record statement in `timepiece/QuasiRiemannCertificate.lean`.
  The two files are line-identical except the import line (self-checked):
  mm0-rs reads imported *proofs* from an imported `.mm1`/`.mmu`, never from
  a spec, hence `.mm0` imports `set.mm0` and `.mm1` imports `set.mmu`.

* **Argument order — the trap in this layer.** MM0 parameters are in
  set.mm's `$f` declaration order, not the surface-text order of the
  Metamath math string: `wbr(A,B,R)` is `A R B`, `co(a,b,F)` is `( a F b )`,
  `cfv(point,F)` is `( F ` point )`. Grounded by reading `term` lines and
  real theorems (`reval`, `df_zeta`) in `set.mm0`; the artifact header
  records the resulting mapping table.

* **Three anchors, all mutation-tested by `selftest`:**
  1. *shape* — the export's value must parse as
     `∀ s : Complex, boundScaled < complexReScaled s → riemannZeta s ≠ complexZero`
     with every atom resolved by name (Complex / LT.lt / Ne / …), so a
     fixture whose statement changed is refused, not reinterpreted;
  2. *bound* — `boundScaled`/`denom`/`boundMantissa`/`boundExp` are
     *evaluated* from the pinned export (8750/10000/8750/4) and tied to
     seven-eighths by cross-multiplication (`8·8750 = 7·10000`) before
     `( 7 / 8 )` is emitted — the numeral is the Lean def's value, not a
     comment. A flipped numerator must be refused;
  3. *label contract* — the 13 set.mm labels the axiom may name, with the
     sorts set.mm declares them at, are pinned in `SETMM_LABELS` and
     grounded against `metamath/set.mm0` by `verify` (existence + sort).

* **Verify chain.** Same three gates as the certificate path, but the
  streams are written under a tempdir whose `metamath/` symlink lets
  `import` resolve: `mm0-rs compile` elaborates the `.mm1` (pulling in
  `set.mmu`, whose proofs it checks), `mm0-rs join` inlines `set.mm0` into
  one spec stream, and `mm0-c` checks the `.mmb` against the joined spec —
  so the root of trust re-verifies all 50,030 imported set.mm statements
  alongside the new axiom (50,031 after ours). Full `verify` (check +
  selftest + four artifacts) runs in ~16 s.

* **Negative anchor — a corrupted `set.mmu` proof must be refused.**
  Acceptance alone is satisfied by a chain that never reads the imported
  proofs at all, so `verify` then streams a copy of the real 548 MB corpus
  with one line flipped — `idi`'s proof (set.mm's *first* theorem, so the
  refusal costs ~1 s, not a re-read) becomes `ax_1`, which proves something
  else — and requires `mm0-rs compile` to fail **on that line**
  (`set.mmu:8:7: error: unknown subproof`, rc≠0). Three ways to fail, all
  loud: the compile accepting it (the proofs are not being checked), the
  error not naming the corruption (refused for the wrong reason), or the
  sed not matching (the corpus moved — the anchor re-pins itself instead
  of corrupting nothing).

* **Provisioning (untracked toolchain state).** `mm0/metamath/{set.mm,
  set.mm0, set.mmu}` is not committed — `set.mmu` is 548 MB. Provision with:

  ```
  mm0-from-mm from-mm mm0/metamath/set.mm -o mm0/metamath/set.mm0 mm0/metamath/set.mmu
  sed -i 's/^(pub /( /' mm0/metamath/set.mmu   # mm0-rs's reader takes no `pub ` keyword
  ```

  The substitution keeps the parenthesis: a theorem line in the generated
  `.mmu` reads `(pub theorem idi …)`, and stripping the whole `(pub ` marker
  leaves `theorem idi …`, which the reader rejects with `expected '(' or EOF`
  at the first one — the theory then contributes no declaration at all, and
  the statement layer fails much later with `term 'wne' not declared`.

  (`from-mm`'s spec output is deterministic — regeneration is
  byte-identical — and `set.mm0` is ~21 MB, should committing it ever be
  wanted.) When the theory is absent, both gates print a `[gap]` *with
  these commands* and still verify the certificate stems — a gap, never a
  silent pass, the same idiom as the missing-toolchain gaps in
  `scripts/verify-invariants`.

* **CI provisions it (phase-d), so the gap cannot hide there.** The job
  fetches `metamath/set.mm` from a pinned rev and sha256-checks it against
  the host's byte-identical copy, restores the generated `set.mm0`/`set.mmu`
  from `actions/cache` (keyed on that rev + the from-mm compat patch +
  `flake.lock`), and on a miss runs the cold path: `nix build
  .#mm0-from-mm` (the flake's pinned GHC closure) → `from-mm` → the `pub `
  strip. Two guards keep the wiring honest: a step asserts the theory files
  exist *before* verify, and the verify step greps its own log for
  `label contract grounded` and `negative anchor OK` — both print only on
  the provisioned branch, so an un-provisioned run fails CI instead of
  passing with an explained gap.

* **Gates.** `scripts/verify-invariants` Phase D now honours the
  `-- theory source:` line an imported-theory artifact carries: every
  `used=` label must be a `term` declared in that file (gap when it is not
  provisioned). The artifact's `-- trust-split: structural=0 grounded=0
  statements=1` is pinned by `BUDGETS` like every other artifact: the
  statement's *truth* is asserted (proof of record: the Mathlib
  DirichletL development cited in the header), and what mm0-c checks is
  everything else — well-formedness against set.mm's grammar, and via the
  import, the whole imported corpus.

## 12. The corpus pipeline — any Lean module → MM0 statements (2026-11-04)

§5–§11 converted *chosen* theorems into MM0 certificates (`mm0/*_certificate.mm0`,
proofs included). This section is the other half: turning **any** Lean module's
declarations into MM0 *statements*, mechanically, and verifying that the encoding
is well-formed — the substrate on which later certificates are stated.

```
Lean module ──lean4export──▶ NDJSON ──lean2mm0-stmts──▶ <Mod>.{mm0,mm1} ──mm0-rs──▶ .mmb ──mm0-c──▶ exit 0
             (narrowed)      (cic.mm0 embedded)         (elaborates)                  (re-checks)
```

One command does all four steps for each module of a project:

```sh
scripts/lean-corpus-mm0                 # every top-level *.lean of $LEAN_PROJECT
scripts/lean-corpus-mm0 Layout Journal  # or only the named modules
LEAN_PROJECT=../timepiece scripts/lean-corpus-mm0
```

Artifacts land in `mm0/statements/<Mod>.mm0` (+`.mm1`); the NDJSON exports in
`mm0/exports/` and the compiled `.mmb` are regenerable and git-ignored.

Only statements up to 5 MB are tracked, and the pipeline enforces that itself:
`scripts/corpus-size-gate`, called by `lean-corpus-mm0` as soon as `mm0-c` has
accepted a module, leaves an oversized statement on disk (it is still a verified
artefact) and adds its path to the managed block of `.gitignore`, so no later
`git add -A` can stage it. A single Mathlib-importing chapter reaches 900 MB
(`BookProof.Ns.ChapterNavierStokesDiffHashimoto.mm0`), far past GitHub's 100 MB
per-file limit — which is why the limit is applied at the point of writing
rather than by auditing the index. `mm0/statements/LARGE.tsv` records size and
SHA-256 of everything kept out, so a regenerated file can be checked against the
published run; a rerun that shrinks a statement under the limit removes its
entry again, and `scripts/corpus-size-gate --audit` re-derives the whole block
from what is on disk (for statements produced before the gate existed). Each
module is reported as converted+verified, skipped (exports nothing of its own,
or is not a lake target) or failed (build/export/emit/elaborate/mm0-c), and the
exit status is non-zero if anything failed — no silent passes.

### What "converted to mm0" does and does not mean

The statement of each declaration is `axiom decl_<name>: $ teq <type-code> ttrue $;`
with the type encoded in `docs/cic.mm0`'s term language (`tapp`/`tabs`/`tentity`
/`tint`/`tvar`). mm0-rs elaborates the encoding against the embedded theory and
mm0-c re-checks the compiled file, so the *shape* of every declaration is
machine-checked against the same grammar the certificates use. The *truth* of
the statement is not: that is the Lean kernel's verdict on the export (re-checked
by nanoda in `../unfer/prob_kernel`). A theorem the corpus wants **proved** in MM0
still needs a certificate from `scripts/lean2mm0` — statements are the interface,
certificates are the proofs.

### Two traps this pipeline exists to encode

* **`lean4export Mod -- roots` exports the roots *plus their dependency
  closure*.** The `--` argument list narrows the ROOTS, not the payload: for a
  Mathlib-importing module the closure is ~50 000 declarations / ~300-390 MB
  (measured on `BookProof.ChapterA4`: 24 own declarations → 54 053 exported,
  369 MiB; a *single* Mathlib lemma alone → 6 760 declarations / 29 MiB). That
  is not exporter waste — nanoda re-checks that closure, so it has to be there.
  `lean2mm0-stmts` therefore emits statements for the roots only (`--only`), and
  `MAX_DECLS` bounds *those*; a module that declares nothing of its own still
  cannot produce a degenerate file. Modules with no Mathlib imports export
  exactly their own declarations (~800 KB), so nothing changes for them.
* **mm0-rs has no numeral literals.** `(tentity 0)` is a parse error
  (`expected '$'` at the `(`): `0` is not a token of any declared notation. Each
  value used is therefore declared once, ahead of the statements —

  ```
  term n0: nat; prefix n0: $0$ prec max;
  ```

  — exactly as `mm0/gap_certificate.mm0` already did for its own numerals. The
  generator emits this block automatically; forgetting it makes every statement
  in the file unparseable from the first payload onwards.

### Status on this host (timepiece, Lean 4.28.0 + Mathlib)

`GapCertificate` (36 declarations → 792 lines) and `Layout` (89 → 1 528 lines)
convert and pass mm0-c, as do `QuasiRiemannCertificate`, `extract_sketch_info`,
and — through the nanoda leg with the budget lifted — Mathlib-importing chapters:
`BookProof.ChapterA4` (24 → 484 lines, closure re-checked in ~400 s) and
`BookProof.ChapterAbelianDiagonal` (11 → 339 lines, inside the default budget). Modules whose `.lean` file is a script rather than a
lake target (`minitest`, `axiom_gate`) and umbrella modules that only re-export
sub-libraries (`PnpProof`, `BayesianTransformer`, `Book`) are reported as
skipped, which is the honest status: there is nothing of their own to encode.
The nested sub-libraries (`Book.*`, `BayesianTransformer.*`, ~14 600 files)
convert with the same command by module name but are not part of the default
corpus — one module per invocation, as their builds are the expensive part.

### The nanoda leg (added 2026-11-04)

mm0-c checks that the *encoding* is well-formed against the theory; it says
nothing about whether the export was a real derivation. That is nanoda's job, and
the corpus driver now runs it **between the export and the emission**:

```
lean4export ──▶ NDJSON ──▶ nanoda (unfer/prob_kernel) ──▶ lean2mm0-stmts ──▶ mm0-rs ──▶ mm0-c
```

```sh
# one-time build of the checker (same code path as the pinned-fixture tests)
(cd ../unfer && cargo build -p prob_kernel --example verify_export)
```

`prob_kernel/examples/verify_export.rs` exposes `verify_export()` as a command —
before it, the independent kernel was only reachable from `#[test]`s hard-wired
to the vendored fixtures, so a fresh export could not be re-checked without
overwriting a fixture. Exit 0 = nanoda accepted every declaration; 1 = rejected
(failing declaration printed); 2 = usage/IO error. The driver treats a rejection
as a failure of that module (`<mod> (nanoda)`) and writes no statements.

**Size cap, not a kernel verdict.** `LeanVerifySpec::max_export_bytes` defaults to
16 MiB because the *service* accepts payloads over the wire; a local audit of a
module that quotes large syntax trees easily exceeds that (`extract_sketch_info`
exports 35 MB). The CLI therefore defaults to 256 MiB and takes an explicit
`[max-bytes]` argument. Hitting the cap is a verification *gap* to report, never
"unproved".

**The driver's own budget (`NANODA_MAX_BYTES`, default 256 MiB).** It exists
because a Mathlib-importing module's export is far past that, and the cost is
real: on this host (14 GB RAM) `BookProof.ChapterA4`'s 369 MiB export took
**399–443 s and ~840 MiB peak RSS** to re-check (the larger figure is the run
that also writes the trusted-name manifest), and an earlier attempt against
several such exports **triggered the OOM killer**. So over-budget exports are
reported as `GAP` — statements are still emitted and mm0-c still checks the
encoding, but the summary says `NOT kernel-backed` and the module is *not*
counted as converted+verified. Measured, not guessed: the nanoda leg of a
single module peaks under 1 GB, so `NANODA_MAX_BYTES=0` (unbounded) is safe for a
serial run on a machine with ≥3 GB free; leave the default in place when
batching, where several kinds of heavy process overlap.

**What that 1 GB figure does *not* cover (`CORPUS_STATEMENT_SAFETY`, default
64 MiB).** The export check is not the memory peak. Sampling the pipeline on
2026-11-07 (30 GB host) gave `mm0-rs` **10 GB** for a 50 MB statement and the
emitter **6.6 GB** for a 454 MB export, i.e. mm0-rs needs roughly two hundred
heap bytes per statement byte. Two chapters crossed that line and took the whole
run with them, twice: `BookProof.Qg.ChapterQgAssembledFlatTransfer` (446 MB
export) and `BookProof.Ns.ChapterNavierStokesEsaConsolidation` (472 MB export →
**968 MB statement**) both exhausted the host, and the kill left a sparse
multi-hundred-megabyte `.mm0` behind to be cleaned up by hand. The driver now
measures the emitted statement and, past the ceiling, records the module as
`skipped` and stops before `mm0-rs`: such statements are two orders of magnitude
past the 5 MB publication limit, so the mm0-c verdict they would earn could not
be published either. Raise the ceiling only on a host with the memory to match.

### Checking the shared closure once (added 2026-11-04)

The closure cannot be dropped from a module's export: nanoda type-checks each
declaration against the others, so the dependencies must be present in the file.
Nor can two exports be concatenated into a shared base — the NDJSON ids are
file-local (`{"in":1,…}`, `"pre":0`), so a second file's ids, level ids and
expression references would all have to be renumbered consistently. What *can* be
dropped is the **re-check**: `verify_export --trusted NAMES` parses the whole
export, leaves every declaration in the environment (their types are needed), and
type-checks only the names the manifest does not already cover.

```sh
scripts/lean-corpus-trust BookProof.ChapterA4             # once: full check → manifest
NANODA_TRUSTED=mm0/exports/trusted.names \
  scripts/lean-corpus-mm0 BookProof.ChapterA5             # delta only
scripts/lean-corpus-trust --update BookProof.ChapterA5    # widen the base
```

Measured on this host (14 GB RAM), same binary, same inputs:

| run | export | decls checked | wall | peak RSS |
|---|---|---|---|---|
| full check (writes the manifest) | `ChapterA4`, 369.7 MiB | 53 954 | 443 s | 837 MiB |
| trusted, same file | `ChapterA4`, 369.7 MiB | 0 | 35 s | 736 MiB |
| full check | `ChapterA4b`, 318.5 MiB | 51 028 | 331 s | 717 MiB |
| trusted | `ChapterA4b`, 318.5 MiB | 5 470 | 103 s | 659 MiB |

The closure re-check was 92 % of the wall time on a chapter the manifest already
covered; 35 s — parse and load — is the floor trust cannot remove. `ChapterA4b`
still pays 103 s because 5 470 of its declarations were not in a manifest built
from `ChapterA4` alone, so `--update` after a few chapters converges it toward the
floor.

Trust is **by name**, so the manifest is only as good as the run behind it:
`mm0/exports/trusted.names.meta` records which export it came from (SHA-256, size,
checker, elapsed). Rebuild it when the Lean toolchain, Mathlib, or the project's
imports change — otherwise a declaration whose statement was edited since the
manifest was written would be skipped. The pipeline regenerates it from a full
verdict on an export of this environment rather than accepting one from anywhere
else.

### Memory: one chapter is 6–8 GiB, and `lake build` multiplies it

The OOM events that killed sweeps had a specific cause, not a general "Lean is
hungry". Per step of one Mathlib-importing chapter
(`BookProof.ChapterEsaFarisLavineIndex`, measured with a process-tree sampler on
a 14 GiB host):

| step | peak RSS | wall |
|---|---|---|
| elaborate the module (`lake env lean -o`) | 6 335 MiB | 29 s |
| declaration walk (`lake env lean --run lean-module-decls.lean`) | 8 375 MiB | 5 s |
| export (`lake env lean4export`) | ~7 053 MiB | 17 s |
| nanoda, 370 MiB export, trusted base | 736 MiB | 35 s |

Every step is fine on its own — the sweep runs them one module at a time. What
was not fine is that the driver used to start with `lake build <module>`, which
Lake resolves against the whole `BookProof` **library**: it plans all 8 144
artifacts (a five-declaration chapter included) and compiles stale ones with one
job per core. One stale file is a 6.3 GiB `lean`; a stale cluster is twelve of
them at once, and the kernel OOM killer then picks whatever it likes — often the
sweep itself, which is how a run can die mid-module without writing a state row.

The driver no longer calls `lake build` at all: it checks whether the module's
own olean (`.lake/build/lib/lean/<Mod>.olean`) is newer than its source and,
when it is not, elaborates that single file with `lean -o` into `mm0/olean/`.
When an import has no olean it says so (`imports unbuilt`) instead of building
the project behind your back. To build the project itself, run `lake build` once
by hand — on an idle machine, because that fan-out wants far more memory than
this box has.

`scripts/lean-corpus-sweep` adds the guard: while a module runs it samples
`MemAvailable` once a second and, below `SWEEP_MEM_FLOOR_MIB` (default 1024 MiB),
kills that module's own process group and records it as `failed` with the reason —
instead of the kernel choosing a victim. It also records each module's peak RSS
in the state file, since the peak, not the average, decides whether the next
module fits: `ok  36s  peak  8375 MiB  17 decls → 435 lines, mm0-c OK`. After
three memory stops in a row it stops, telling you to free memory and re-run.

### Sweeping the corpus

`scripts/lean-corpus-sweep` converts a whole directory, one module per driver
invocation, and remembers what it did:

```sh
scripts/lean-corpus-sweep                  # every *.lean under timepiece/BookProof
scripts/lean-corpus-sweep BookProof/Bell   # or one subdirectory
SWEEP_RETRY=1 scripts/lean-corpus-sweep    # re-attempt whatever is not `ok`
```

State is one tab-separated line per module in `mm0/sweep-state.tsv`
(`status · module · seconds · detail · oversize`, the detail carrying the
module's peak RSS), with a per-module transcript in
`mm0/sweep-logs/<module>.log` and an append-only `mm0/sweep-logs/sweep.log` that
a `tail -f` can follow. A module that already has a line is never attempted again,
so an interrupted sweep resumes where it stopped and loses at most the module that
was in flight. Statuses: `ok` (nanoda verified, mm0-c re-checked), `gap`
(converted and mm0-c verified, statements *not* kernel-backed), `timeout`
(`SWEEP_TIMEOUT`, default 3600 s per module), `failed` (build/export/nanoda/
mm0-rs/mm0-c), `empty` (no declarations of its own). The exit status is non-zero
while anything in the state file is not `ok`.

`oversize` is `-` when a module's statements all fit, and otherwise
`<n> files, <mb> MB`: those artefacts are on disk and hashed in
`mm0/statements/LARGE.tsv` but kept out of git (`scripts/corpus-size-gate`), and
the sweep's summary names the modules. It is not a status — the conversion and
the `mm0-c` re-check did pass, so the row stays `ok`/`gap` — and it exists
because the only other trace is one warning line inside that module's log.

The sweep defaults to `NANODA_MAX_BYTES=0` and picks up
`mm0/exports/trusted.names` automatically, which is what makes an unbudgeted run
affordable: chapters whose closure the manifest covers cost about 40 s each
end-to-end including `lake build` (`BookProof.Bell.ChapterBell`: 15 declarations →
293 lines in 39 s; `BookProof.Bell.ChapterTsirelson`: 34 → 580 lines in 28 s),
versus ~6 min when every chapter re-checks 54 000 shared Mathlib declarations.

### Files that are not lake targets

Not every `*.lean` file is a `[[lean_lib]]` root: `QuasiRiemannCertificate` is a
module of the `RiemannProof` library, `axiom_gate` is a script. `lake build <mod>`
answers `unknown target` for those, so the driver falls back to elaborating the
file directly into `mm0/olean/<mod>.olean` and prepending that directory to
`LEAN_PATH` for the export. Three outcomes result, and they are reported
separately: *converted*, *skipped* (does not elaborate as a standalone file, or
exports no declarations of its own), *failed* (build error, nanoda rejection,
mm0-rs error, mm0-c refusal).

### A third trap: sanitised names collide

MM0 identifiers are `[A-Za-z0-9_]`, so a Lean name is sanitised (`get_elem?` →
`get_elem_`). The map is **lossy**: `get_elem?`, `get_elem'` and `get_elem_` all
land on the same identifier, and a module that declares several variants then
emits the same axiom name twice — mm0-rs rejects the whole file with
`theorem 'decl_X' redeclared`, which reads like a theory problem but is purely a
naming bug. `fresh_name` therefore indexes the *whole* declaration set first: a
base nobody else claims keeps the readable identifier (no churn in existing
artifacts — `Layout` regenerates byte-identically), while every member of an
ambiguous base gets the first 8 hex digits of `SHA-256(original name)`. The
result is injective AND independent of declaration order, so regeneration of the
same export is byte-identical. Found on `timepiece/extract_sketch_info.lean`
(31 declarations, 15 359 emitted lines at the time — now 31 → 368, because the
closure is no longer restated; see the `--only` note above).

### A fourth trap: `pre` is a name id, not a prefix length

`Name.str` / `Name.num` records carry `{"pre": <id>, "str": <component>}`, and
`pre` is the id of the **parent Name** (`Export.lean` writes `("pre", ← dumpName n)`).
Reading it as a character count still produces plausible strings, because the
parent's own text is already interned under that id — but the components end up
**flattened**: `BookProof.conjugateₗᵢ` becomes `BookProofconjugateₗᵢ`, and the
symbol tables in every artifact carried that damage unnoticed (it is a comment
line, and mm0-c does not care what a symbol is *called*). What broke it was
`--only`: a root list written as real Lean names matched *nothing* against the
export, and the driver reported "none of the 24 requested declarations appear"
while the names were plainly in the file. Components are now re-joined with `.`,
so symbols read like Lean names again and root filtering works. Regenerating the
four pre-existing artifacts changed their symbol tables and axiom identifiers
(`decl_OfNatofNat` → `decl_OfNat_ofNat`) but not their statement structure; all
four were re-emitted and re-checked by mm0-rs and mm0-c afterwards.

### Why the corpus sweep was getting OOM-killed

The first full sweep died at module 146 of 883, with no state row for it. The
journal had the reason:

    app-ghostty-surface-transient-….scope: The kernel OOM killer killed some
    processes in this unit.
    … Consumed 6min 3.640s CPU time …, 11.2G memory peak, 12.7G memory swap peak.

Three separate things had to be untangled.

**1. `lake build <module>` is not a per-module operation.** Lake resolves a
module target against the whole library — `BookProof.ChapterErrorNorms`, five
declarations, plans 8,144 jobs — and compiles whatever is stale with one job per
core. Every one of those is a full Mathlib environment, so a stale cluster turns
into a dozen concurrent environments. `scripts/lean-corpus-mm0` now checks
whether the module's own olean is current and, if it is not, elaborates that one
file with `lean -o` into `mm0/exports/olean`. It never asks Lake for a target set.

**2. The first per-module numbers were inflated fourfold.** Summing `ps -o rss`
over the process tree counts the Mathlib oleans once per process that maps them:
`lake env`, `lean` and `lean4export` all map the same pages. The same run reads
8,203 MiB summed and 2.1 GiB as charged by the kernel
(`BookProof.Bell.ChapterBell`; `ChapterTsirelson` 2.4 GiB). The state file and the
progress line now report `RssAnon + RssShmem`, which counts a shared page once.

**3. Neither memory ceiling that looks obvious works on this host.**

| Attempt | What happens |
|---|---|
| `ulimit -v` | Lean mmaps its oleans, so the cap surfaces as a corrupt import: `failed to read file '…/Mathlib/…/AlgebraicClosure.olean'` |
| `systemd-run --user --scope -p MemoryMax=800M` | The property is accepted and reads back (`memory.max` = 838860800), and a 1.5 GiB allocation still succeeds — the global OOM killer fires instead. The memory controller is not delegated far enough down the user tree to be enforced |
| `lean -M/--memory` | Works, and fails with `lean::memory_exception` — but `lean4export` has its own CLI and ignores it |

So the sweep bounds the *blast radius* rather than the peak: it runs one module
at a time, waits for headroom before starting one, samples `MemAvailable` every
second while it runs, and kills that module's own process group (job control
gives it one) when the machine runs dry. The module is recorded as `failed` with
the reason, and three such stops in a row end the sweep instead of burning
through the rest of the corpus.

| Variable | Default | Meaning |
|---|---|---|
| `SWEEP_MEM_NEED_MIB` | 4000 | wait for this much available before starting a module |
| `SWEEP_MEM_WAIT` | 1200 s | how long to wait for it before starting anyway |
| `SWEEP_MEM_FLOOR_MIB` | 1024 | kill the module's process group below this |

Running the sweep beside a `lake build`, or two sweeps at once, still runs out of
memory: the guard protects the machine from one module's growth, not from two
mechanisms each asking for a few gigabytes.

**Carrying on when the host cannot fit a module.** A module that trips the floor
is recorded as `deferred`, not `failed`: that is a statement about the host, and
one chapter needing 10 GiB must not end a corpus run (it did, at module 466 of
884). The sweep continues with the rest of the corpus and reports how many it
deferred. `SWEEP_RETRY_ROUNDS` (default 1) then re-attempts the `failed`, `gap`
and `timeout` rows at the end of the same invocation, so a transient cause —
imports not yet built, a timeout, a busy machine — is retried without a second
command; `empty` and `deferred` are left alone unless `SWEEP_RETRY_DEFERRED=1`.
The state file keeps exactly one row per module, so a resumed or re-attempted run
replaces that module's verdict instead of counting it twice.

## 13. The first proof, not just the statement (2026-11-08)

Everything above this section translates *statements*. A statement of record is
an axiom with a Lean-shaped name; nothing in the corpus says why it is true, and
§9.2 measured the consequence (0 of 593 artefacts certificate-backed). This
section is the first artefact that closes that gap: one real `BookProof`
declaration whose proof term is *typed* in MM0 and judged by both checkers.

**The theory.** `docs/cic_typing.mm0` extends `docs/cic.mm0` with the judgment
`tty (ctx: Term) (term: Term) (type: Term)` and its rules — `ty_var0`, `ty_varS`
(weakening), `ty_pi`, `ty_abs`, `ty_app`, plus `tdefeq` with `refl`/`symm`/
`trans` and the conversion rule `ty_deq`. Size: **5,661 B / 102 lines**, 26
term/def, 21 axiom/theorem; `mm0-c` accepts it on its own (exit 0). It is the
"Π/λ/App typing + conversion" theory the translator needs, separate from
`cic.mm0` so the statement-of-record theory stays frozen.

**The artefact.** `scripts/lean-typing-proof` (prototype) reads the same
`lean4export` NDJSON the statement translator reads — it *imports* `lean2mm0`
rather than copying the parser — and emits `mm0/proto/_simp_1_1_typing.{mm0,mm1}`
for `BookProof.ChapterNoBestPrior.distinct_priors_each_preferred._simp_1_1`:

| measurement | value |
| --- | --- |
| Π binders in the declaration | 2 |
| derived type vs declared type | equal, syntactically |
| rule applications in the proof | 3 (2 × `ty_abs`, 1 axiom leaf) |
| statement text | 2,594 B (1,433 B excluding the generator header) |
| proof term text | 23 B — `ty_abs (ty_abs ax_body)` |
| verified binary (`.mmb`) | 7,240 B |
| assumptions (body typing) | 1 |
| wall clock | 1.8 s |

`mm0-rs compile` reports no `sorry` and `mm0-c` exits 0 on the concatenation
(`cic.mm0` + extension + statement), which is the same two-checker standard the
statement corpus is held to.

**What a full translator still has to discharge.** The proof above is honest
about its one leaf: the body's typing is assumed, and each `tapp` in a real
proof needs a `tdefeq (tsubst B x) r` premise that only a definitional-equality
checker can produce — `tdefeq_iso` in the extension is where the deltanet enters
(`unfer/logos/src/mm0/dk.rs` refuses to fake it, which is why the existing
emitter declines these theorems by name). So the remaining work is not syntax:
it is one β/conversion obligation per application node.

**Four traps worth not rediscovering.** (1) A proof-carrying theorem must be
declared `pub`: a private theorem's proof commands are dropped from the `.mmb`,
and `mm0-c` then reports `expecting a theorem` at a declaration whose command
stream has already reached `End`. (2) `mm0-c` re-checks the binary against the
*statement* file (`X.mm0`), not the `X.mm1` the binary was compiled from; handed
the `.mm1` it fails at the `=` after the statement. (3) Numerals are not
accepted inside `$…$` — every universe/level/symbol id becomes a declared
constant. (4) Rule parameters are solved by unification (`'(addcom)` style), so
term arguments are *not* written into the proof; writing them is a syntax error.

### 13.1 The body's derivation, not an assumption (2026-11-08)

The artifact above assumes the body's typing: one axiom closes the statement, and
that axiom is exactly what "translate the proof" means to remove. `--spine` on
the same declaration derives it instead, and the difference is the translator's
worklist in numbers:

| | body assumed | `--spine` derivation |
| --- | --- | --- |
| rules applied | 3 | 22 (`ty_app` 10, `ty_var` 5, `ty_abs` 3, `ty_deq` 3, const-type 5, type-as-term 1) |
| assumptions | 1 | 19 (5 constant types, 10 substitution, 3 conversion, 1 type-as-term) |
| statement | 2,594 B | 9,641 B |
| proof term | 23 B | 414 B (18 nested rule applications) |
| verified binary | 7,240 B | 11,160 B |

Both modes derive the *declared* type — the spine mode checks
`derived == declared` on the encoded forms, and `mm0-rs` reports no `sorry` with
`mm0-c` at exit 0. The 5 constant types are Mathlib's declarations (an axiom per
constant is the honest form: a rule would hide the count). The interesting
entries are the other 14:

* **10 substitution obligations.** `ty_app` concludes at `r` from the premise
  `tdefeq (tsubst b x) r`. `tsubst` is a term constructor, not a rewrite MM0 can
  perform, so every application (β-redex) is one premise. These are the deltanet's
  workload: discharging one means emitting a `valid_iso` witness for the two
  concrete net encodings (`tdefeq_iso`), and *that* checker — deltanet normal
  forms for cic-encoded terms — is the piece of the full translator that does not
  exist yet. Everything upstream of it (export parsing, encoding, the derivation
  itself) now runs.
* **3 conversion obligations** from `ty_deq`, where the inferred type is
  β-equivalent but not syntactically equal to the expected one.
* **1 type-as-term.** A Π or a sort passed as an implicit argument needs
  `ty_pi`'s universe, and universes are not stratified in this fragment; it is
  assumed and counted rather than papered over.

Two encoding facts this cost, worth stating because they are silent when wrong:
the derivation must name variables the way the theory does — `tvar (tsucc tzero)`,
not a flat index constant, or `ty_varS` cannot unify — and substituting under a
binder must lift the argument and lower the indices above it, or `ty_app` fails
with `t1 != tsucc` deep inside a nested application.

There is also a cheaper shape available, recorded rather than taken: concluding
each `ty_app` at `r := (tsubst b x)` makes every substitution premise
`tdefeq_refl`, at the price of one *deferred* substitution nest, so 10 obligations
become 1 large one at the boundary. That trades many small deltanet checks for a
single big one, and is the natural knob once the checker exists.

### 13.2 One chapter, measured end to end (2026-11-08)

`scripts/lean-proof-scan` runs the emitter per declaration, assembles each
artifact against `docs/cic.mm0` + `docs/cic_typing.mm0`, and asks both checkers
whether the derivation closes — so what it reports is *verified* closures, not
emitted files. On `BookProof.ChapterNoBestPrior` (the 6 declarations the module
itself contributes; the export's other 10,593 belong to its dependencies):

| declaration | kind | rules | assumptions | verdict |
| --- | --- | --- | --- | --- |
| `distinct_priors_each_preferred` | thm | 27 | 19 | verified |
| `distinct_priors_each_preferred._simp_1_1` | thm | 27 | 19 | verified |
| `distinct_priors_each_preferred._simp_1_2` | thm | 78 | 50 | verified |
| `expectedUtility` | def | 48 | 32 | verified |
| `not_uniformly_better` | thm | 7 | 1 | verified (body assumed) |
| `eq_of_expectedUtility_ge_all` | thm | — | — | **not verified** |

5 of 6, 187 rule applications, 121 assumptions, 14 s total. Four of the closures
are structural (the derivation follows the proof term); `not_uniformly_better` is
not: its type's tail is a reducible abbreviation, so the body's applications have
no Π to decompose, and the whole body is one counted assumption. That distinction
is visible in the artifact rather than buried in it — the assumption is named
`ax_leaf_0` and the rule list says `assumed (unfolded Π)`.

The one failure is a 3.7 MB derivation (2,672 assumptions, 1,430 applications)
whose elaboration `mm0-rs` rejects with a term/type form disagreement
(`tapp != tabs`, `tvar != tpi`) inside a nested conversion. It is a real open
bug in the emitter, not a theory gap: the same shapes verify in the other five.
It is recorded here rather than hidden by lowering the scope.

Two rule gaps the scan closed on the way, both of which had been *silent*
guesses before they were classes: a λ whose expected type is a Π only after
unfolding now gets its domain from the export, infers its body, and pays one
conversion (it used to raise); a Π/sort used as a term is one counted axiom (it
used to be an unstated shortcut). A `natVal` node is an opaque constant per
numeral, and `Nat.rec`/`Eq.rec`/constructor types are read from the export's
inductive records (`recs`/`ctors`) instead of being reported missing.

### 13.3 Deferred substitution: measured, and not taken

`--defer-subst` concludes each *tail* application at `(tsubst b x)` itself, so
the `ty_app` premise becomes `tdefeq_refl` and the redex is left for one
normalisation obligation at the boundary. Measured against the eager shape on
the same chapter:

| declaration | eager | deferred |
| --- | --- | --- |
| `distinct_priors_each_preferred` | 27 rules, 19 assumptions | 28, 19 |
| `…._simp_1_1` | 27, 19 | 28, 19 |
| `…._simp_1_2` | 78, 50 | 79, 50 |
| `expectedUtility` | 48, 32 | 49, 32 |
| `not_uniformly_better` | 7, 1 | 7, 1 |

One extra rule and **the same number of assumptions** per declaration. The
reason is structural: only a tail application can be deferred (a deferred type
has no Π structure, so anything applied to it must be converted back first), and
a proof term's spine has exactly one tail application — so deferral swaps one
substitution obligation for one normalisation obligation, and the normalisation
one is the *bigger* of the two. The eager shape is therefore kept as the
default; the flag stays because the trade flips if a whole spine ever sits in
tail position (a term whose head is applied once, deeply), which is a shape to
look for rather than assume.

### 13.4 The certificate interface (blocked on the toolchain here)

Discharging a substitution obligation means convincing something *outside* MM0:
`tcert (b a r w)` and `tcert_witness` now give that certificate a form in
`docs/cic_typing.mm0` — the two terms and the kernel's isomorphism-witness
digest — and `scripts/lean-typing-proof` writes every obligation structurally to
`<stem>_obligations.jsonl` (10 lines / 8,813 B for `_simp_1_1`), which is the
input a checker consumes. `safestos/cranelift/src/bin/netcert.rs` is the
front-end: two fragments in, the kernel's own `AustralDefeqReport` out
(`uk_austral_defeq`), exit 0/1/2 for equivalent / not / could-not-run.

It could not be *run* in this environment, so no obligation has been discharged
yet and none is claimed:

* `nix develop` (the OCaml shell, and the only place `cargo` was on `PATH`)
  fails to build — `alt-ergo-2.6.3.tbz` is unavailable (`curl: 22 … 504`), twice,
  so `dune` cannot be invoked;
* `cargo` outside that shell cannot resolve the bridge crate at all:
  `arctic = { path = "../../../dynamic-arctic" }` and that directory does not
  exist in this checkout (`.cargo` and a 401-crate registry cache are present,
  so this is a missing sibling repo, not a registry problem);
* there is no prebuilt `safestos/cranelift/target/` and no
  `libaustral_cranelift_bridge.so`, so the check cannot be reached by linking a
  prebuilt bridge either.

The next step on this path is environmental: restore `dynamic-arctic` (or build
with that feature's dependency removed) and the alt-ergo mirror, then run
`netcert` on the dumped pairs and teach the emitter to prefer a certified
`tdefeq_iso` over the counted axiom.

### 13.5 A second chapter, and what the remaining failure class is

`BookProof.BalabanRG` (scan of the first 12 declarations in the namespace, via
`BookProof.BalabanRG.BlockOperator.ndjson` — a module's declarations land in the
shared namespace, not under the file's name, so the prefix is the namespace):

| | before | after |
| --- | --- | --- |
| verified closures | 4/12 | **8/12** |
| failures on "expression form outside the fragment" | 7 | 0 |
| failures on elaboration (`sorry`) | 1 | 4 |

The seven closed at once when `infer` gained a λ case: the export carries each
λ's domain, so a λ in an *inference* position is typed exactly like one under an
unfolded Π (`lam_type`) instead of raising. The four that remain all fail the
same way, and it is now one class rather than a mystery:

```
terms do not match: tapp != tabs
terms do not match: tapp != tentity
```

MM0 unifies **types syntactically**, so a type written `(tapp (tabs …) v)` (the
encoding of a `let`) and the same type written in its unfolded form are different
terms to the elaborator — even though the theory has `tdefeq` precisely to bridge
them. The emitter does not yet know where to insert that step, so a derivation
that is correct about *what* converts still loses the elaboration. This is the
same signature as §13.2's `eq_of_expectedUtility_ge_all` (`tapp != tabs`,
`tvar != tpi`), now reproduced on four independent declarations, so the next fix
is a single one: canonicalise the encoding (β-reduce `letE` when encoding) and/or
insert a `ty_deq` at each place a type form changes shape across a binder.

A related diagnosis worth keeping: the two attempts at that fix which *looked*
right both made artifacts weaker or broke them, and the measurements said so —
lifting context entries (the context is spine-relative: `ty_abs` forces `tcons`'s
head to be the Π's domain, so an entry is used exactly as declared, and shifting
it broke `_simp_1_1`, which had verified), and treating a scope mismatch as an
assumption (it cost two structural steps on `_simp_1_1`, so a conversion that the
elaborator accepts is better than a leaf assumption that hides it). Both were
reverted. `max_free` stays as an origin check inside `lam_type`.

### 13.6 The value is a term in the context, not a λ spine (model fix)

Everything before this section treated a declaration's value as abstracting over
the type's Π spine, so the artifact was always the *closed* judgment
`tty tnil value type`, with one `ty_abs` per binder. That is wrong in general:
Lean exports `theorem foo (x : α) : P x := proof` with `proof` referring to `x`
and to the section hypotheses by **fvar**, not by a λ. A value that happens to
carry the λs (`_simp_1_1` does) can be closed; one that does not can only be
stated as the open judgment `tty ctx value body_type`. Emitting the closed form
anyway is not a rule gap, it is a misreading of the export — and it showed up as
`KeyError: 'lam'` where the peel ran out of λs.

So the shape is now measured per declaration and the statement follows it:

| chapter (scan) | closures | rules | assumptions |
| --- | --- | --- | --- |
| `BookProof.ChapterNoBestPrior` (6 decls) | 5/6 | 182 | 121 |
| `BookProof.BalabanRG` (first 12) | 8/12 | 17,068 | 4,317 |
| `BookProof.OSReconstruction` (first 8) | 8/8 | 166 | 106 |

The OSReconstruction closures are mostly *shallow* — several are a single
assumed leaf, because a definition whose body is a projection (`toFun`) or whose
application goes through an unfolding has no rule here. That is worth stating
plainly: "verified" means the artifact passes both checkers, not that the
derivation is deep. The `rules` column is the honest measure of depth, and it is
the one to watch as the fragment grows.

The remaining failure class is unchanged and is one fix, not many: MM0 unifies
types syntactically, so a `let`-encoded type and its unfolded form are different
terms, and the emitter does not yet insert the `ty_deq` step where a type changes
shape (four cases in BalabanRG, one in ChapterNoBestPrior, both with the same
`tapp != tabs` signature).

### 13.7 What "insert a `ty_deq`" cannot fix (measured)

The plan for the residual failures was to insert a conversion step where a type
changes shape. That plan is wrong, and the measurement is worth recording so it
is not tried a fourth time.

`ty_deq` is already applied everywhere a term's type and the expected type
differ: 2,072 uses in `eq_of_expectedUtility_ge_all`, 4,292 `ty_app` steps. The
failures are elsewhere. MM0 reports them **on the context**, not on a term:

```
tty (tcons (tvar 6) (tcons (tvar 5) ...))
 =?=
tty (tcons (tpi ... ) (tcons ...))
terms do not match: tvar != tpi
```

The `tcons` head is the Π's domain, and `ty_var0`/`ty_varS` read entries
verbatim, so the theory has **no rule that converts a context entry into the
type it denotes**. A conversion on the term (`ty_deq p ax`) does not help: the
proof of the *function* is fine, the context the rule is handed is not. Closing
this class needs a theory change (context conversion, or a congruence rule on
`tcons` plus a way to justify it) — a design decision, not an emitter patch.

Three consequences, each measured:

1. **Universe levels were the unattributed cause of a large share.** `Sort` is
   encoded as an opaque symbol per level, assigned by first sight, so
   `tsort t_lev0` and `tsort t_lev9` are never the same term and the theory has
   no level algebra. 1,468 conversions in `eq_of_expectedUtility_ge_all` are of
   this kind. They are now their own counted class (`ax_lev_*`,
   "universe level"), because collapsing them silently would be asserting
   `Type : Type`. Closures did not change (5/6) — the artifact now names the gap
   instead of hiding it inside `ax_deq`.
2. **Resolving references to the Π they denote never fires.** A `bvar` type
   was resolved through the context and a `const` through its declared type,
   with a conversion step inserted when either yielded a Π. Across 26
   declarations in three chapters (`ChapterNoBestPrior`, `BalabanRG`,
   `OSReconstruction`) the branch fired zero times, because the resolved value
   is a *type* while the mismatch is on the context head as above. It was
   removed rather than left in place as a plausible-looking path.
3. **Deepening the shallow closures is a rule gap, not emitter work.**
   `OSReconstruction` stays 8/8 with 166 rules and 106 assumptions. Its shallow
   cases are `proj` (no `ty_proj` in the theory, and the export carries no
   per-node structure type to state one) and applications that need the type of
   an unfolded definition. Both need new rules; the emitter cannot derive them.

So the honest state of the translator: it emits a derivation for every
declaration it accepts, the derivations compile, and the two gaps it cannot
cross — context conversion and projections — are stated in the theory's own
vocabulary rather than papered over.

### 13.8 The toolchains build again; the certificate path stops at the front-end

For a stretch this repo could not be built here: `nix develop` died fetching
`alt-ergo-2.6.3.tbz` (a mirror 504) and `cargo` outside it could not resolve the
bridge crate. Both are gone, and the steps that fixed them are worth recording
because none of them is discoverable from the build error:

- `nix develop` fetches cleanly again (dune 3.23.1, cargo 1.97.1). Nothing in
  the tree changed — it was the mirror.
- The bridge crate path-depends on `arctic`, which lives in `../dynamic-arctic`
  and was absent. The fix is the one CI already performs
  (`.github/workflows/build-and-test.yml`): `git clone --depth 1 --branch main
  https://github.com/leonardopedro/dynamic-arctic.git ../dynamic-arctic`.
- `lib/BuiltInModules.ml` is **generated** by the `Makefile` rule
  `lib/BuiltInModules.ml: lib/builtin/*.aui …  → python3 concat_builtins.py`.
  A bare `dune build lib/` therefore fails with *"Some modules don't have an
  implementation"* on `BuiltInModules`, which reads like a code defect and is
  not one: the Makefile prereq is what creates the module. Use `make bridge` (or
  `make all`), which builds it, the Rust library, the `.so` and the `austral`
  binary in one step. Adding `modules_without_implementation BuiltInModules` to
  `lib/dune` "fixes" the bare-dune error and then breaks `make bridge`, which
  reports the opposite complaint once the generated file exists.

With both halves building, `netcert` (the CLI over `uk_austral_defeq`) runs and
answers well on the kernel's own language:

| pair | verdict | report |
| --- | --- | --- |
| `(x + (2 + 3))` vs `(x + 5)` | equivalent | witness `[[0,0],[1,1],[5,2]]`, equal `unf_hash` |
| `(x + 1)` vs `(x + 2)` | not equivalent | exit 1, `witness: null` |
| `(tsubst (tsort t_lev1) …)` vs `(tsort t_lev1)` | refused | UK-4805, exit 2 |

The third row is the whole story of §13.2's certificate interface, now measured.
The kernel's conversion front-end parses **AustralVM CoreIR programs** — numeric
expressions, let-bound `Int64` arithmetic — lowered to interaction nets by
`deltanet_unf`. It has no λ, no Π and no substitution node, so it cannot be
handed a CIC term at all; every refused side is one of those. `scripts/
lean-net-cert` drives this per dumped obligation and reports the verdicts
verbatim: on `_simp_1_1`'s ten substitution obligations, **0/10 decided, 10
refused**. The bridge is real and the certificate is real; what is missing is the
*encoding* between the two languages — either λ in the deltanet front-end, or a
term-to-program encoding whose normal forms agree with β. Until one exists, the
`tdefeq` premises in these derivations stay assumptions, and no artifact claims
otherwise.

### 13.9 Projections derive; context conversion is stated but unused

Two rules the fragment lacked are now in `docs/cic_typing.mm0` (theory: 34
term/defs, 28 ax/thm, elaborates clean).

**Projections.** `proj` nodes carry their structure's *type name* (`{"idx",
"struct", "typeName"}`), so the field type is recoverable from the inductive's
constructor type — `Π params. Π fields. S params`, peel `idx` binders, read the
domain. The rule is `ty_proj`: type the structure, name the fact `tfield A i F`,
conclude `tty c (tproj s i) F`. The `tfield` instance is emitted once per
(structure type, index) *from the declaration*, so it records a structure's field
layout rather than assuming a use site's typing.

**Correction (the numbers first reported here were wrong).** The rule as
originally written could never fire: `Export.decls` stores an inductive's record
*itself*, not a wrapper around it, so the lookup `decl[1].get("inductive")` was
always `None` and every projection fell back to the counted leaf. The "171 rules
(was 166)" below was therefore not about projections at all. Two further defects
kept them dead once the lookup was fixed, and both are now fixed and measured:

- the field type of a *parameterised* structure (`Setoid p`, `PProd p q`) needs
  the arguments of the structure type substituted for the constructor's parameter
  binders, innermost first (`subst0`), read off the applied type's spine;
- the emitter's `Enc` had no case for a string literal (`strVal`), which aborted
  the declarations that use one (`AEMeasurable`).

Measured after the fixes (`--spine`, both checkers): `BookProof.OSReconstruction`
**8/8 closures, 1390 rules, 811 assumptions**; `BookProof.Textbook.ChapterF8`
**8/8, 1023 rules**; `BookProof.ChapterNoBestPrior` **6/6, 967 rules**;
`BookProof.Sirk.ChapterKrylovShiftSpan` **6/6, 102 rules**. A single parameterised
projection now derives and checks end to end — `Setoid.r` emits
`tfield (Setoid α) 0 (α → α → Prop)` from the constructor type and its artifact is
accepted by `mm0-rs` and `mm0-c`.

**Context conversion.** `tctx_deq` with `tctx_deq_nil`/`tctx_deq_cons` and
`ty_ctx` now state that entrywise-convertible contexts are interchangeable —
the precondition for the `tvar != tpi` class, which is otherwise unstatable.
It is deliberately **not wired** into the emitter: the emitter builds exactly one
context per proof, so a `ty_ctx` wrapper would relate nothing. The mismatch MM0
reports is between the context a *rule* instantiates and the one the proof was
built in, and §13.12 is the tool that now attributes it.

**On the liquid-types route** (asked as an alternative): `PLAN_liquid_types.md`
says the status is "Done so far: this plan, `docs/LIQUID.md` (L0 spec), and the
`LiquidPragma` carrier in `lib/Common.ml`. Not done: everything else." — so
Lean4 → Austral-with-liquid-types → MM0 would first require building L0
(refinement inference, Why3 discharge, erasure before CPS lowering). It is a
superset of this translator's work rather than a shorter path to the same
obligations, and it would not touch the netcert front-end language gap in §13.8.

### 13.10 The term-to-CoreIR encoding: the front-end has no application node

**Superseded by §13.13.** The conclusion below — that beta is inexpressible — was
reached with the *statement-list* dialect, whose parser has no definitions at all.
The module dialect does have application (`CoreIR::App` plus `link_functions`),
and once its linking was made capture-avoiding and beta-reducing, `netcert`
decides a real beta obligation. The negative result stands only for the dialect the
emitter writes, which is why the encoding below is still circular there.

The plan for §13.8's gap was to encode a CIC term as a CoreIR program so the
deltanet could reduce a substitution for real. The front-end does accept more
than arithmetic — a function declaration translates:

```
netcert 'function f(x: Int64): Int64 is return (x + 1); end;' <same>
  → equivalent, sym_expr (Add64 x 1), witness [[0,0],[1,1],[2,2]]
```

but it has **no application**: a call in the same fragment is not inlined, it is
dropped, and the body comes back instead of the reduct.

```
netcert 'function f(x: Int64): Int64 is return (x + 1); end; return f(3);' 'return (3 + 1);'
  → sym_expr_a (Add64 x 1)   (the `return f(3)` vanished), sym_expr_b 4
  → equivalent: false
```

So the encoding cannot express β at all: `(λx.b) x` has no image under a language
whose only binding form is a named, non-applicable definition. A Gödel-style
structural encoding would be injective and decidable — but it would decide
*syntactic* equality, and the obligations were produced by a substitution pass,
so certifying them that way is circular (it would "prove" `tsubst b x = r` by
checking `r = r`). The honest options remain: λ (or an application node) in the
deltanet front-end, or an encoder whose nets implement substitution — neither
exists, so `netcert` still decides 0 of these obligations and the artifacts keep
the premises as assumptions.

### 13.11 Closure rate against size

Scanned with an empty namespace prefix (`--limit` per chapter), which is what
reaches the declarations this module owns when the namespace differs from the
file stem:

| chapter | closures | rules | assumptions |
| --- | --- | --- | --- |
| `BookProof.Sirk.ChapterKrylovShiftSpan` | 6/6 | 95 | 50 |
| `BookProof.Textbook.ChapterF8` | 1/4 | 349 | 155 |
| `BookProof.ChapterNoBestPrior` | 5/6 | 182 | 121 |
| `BookProof.OSReconstruction` (first 8) | 8/8 | 171 | 106 |
| `BookProof.BalabanRG` (first 12) | 8/12 | 17,068 | 4,317 |

The rate tracks **proof size, not chapter**: small chapters close completely,
`ChapterF8`'s single closing declaration is a 349-rule derivation with 155
assumptions, and the failures concentrate in the largest terms — where one
context-class mismatch (§13.7) is enough to sink the whole declaration, since a
single unproven premise leaves the theorem `sorry`. A closure rate quoted without
the rules column would therefore be misleading at both ends.

### 13.12 A miniature elaborator that attributes the failure

MM0 checks a derivation by unification, so a failure reports the *first* place two
terms differ — with `file:line:col` into a single-line megabyte artifact, no rule
name and no premise. `tvar != tpi` was exactly that: a true message that says
nothing about where the derivation went wrong. `scripts/lean-typing-check` is the
elaborator that attributes it.

It reads the rules **from `docs/cic_typing.mm0` itself** (so theory and checker
cannot drift), parses a proof term out of an emitted artifact, and walks it
bottom-up: unify each rule's conclusion with the goal, then check every premise
against its subproof — MM0 does the same work, but here a failure is *reported*.

```
lean-typing-check <artifact.mm1> [--theory <file>] [--first]
```

Two pieces make it an elaborator rather than a pretty-printer. Rule variables are
alpha-renamed per application (`?7_a`), because two instances of `ty_abs` in one
derivation both use `?a` while the substitution is shared across the whole
theorem. And the substitution *must* be shared: `ty_deq`'s first premise
`tty c t a` has a variable the conclusion never mentions, so its value can only be
read off the subproof (`ty_varS`'s `b` is the same shape) — unification is
therefore symmetric over unknowns on both sides.

A premise discharged by a local `axiom` (a leaf the emitter assumed, a constant's
type, a conversion, a field fact) is reported as **assumed** and counted: the
checker proves the derivation sound *given* those, it does not invent them.

Attribution, on a deliberately broken derivation (leaf used at the wrong context
head — the shape of the `tvar != tpi` class):

```
FAIL  thm_bad
      at      thm_bad
      differs /tty[1]/tcons[1]:tentity
      reason  ax_leaf_0 proves a different statement
      class   tentity != tpi
```

That is the attribution MM0 does not give: the path into the two terms, and the
first pair of symbols that disagree. On real artifacts it re-derives what both
checkers accept (`thm_add_le_`: 9 rule steps, 2 assumed premises, exit 0) and
exits 1 with the same shape of report when one does not.

It also found that the artifacts for primed declarations (`AbsoluteValue.add_le'`)
never reached their proof at all: MM0's lexer rejects a trailing prime, so
`pub theorem thm_add_le':` was a *parse* error and the run was being counted as a
failed derivation. The emitter now sanitises the theorem name.

### 13.13 A real beta obligation, decided

The application node already existed in the conversion front-end (`CoreIR::App`,
`link_functions`); what did not work was the linking. Two defects in
`unfer/logos/src/translate.rs`:

- **capture.** Every function's parameters were used verbatim, so inlining
  `f(x) = x + 1` into `main(x) = f(x)` captured the caller's `x`. Functions are
  now alpha-renamed to unique parameter names before linking, and substitution is
  capture-avoiding (it renames a binder when the argument has that variable free).
- **no beta under a binder.** `rewrite_calls` left the redex for the net reducer,
  which does not reduce under a λ, so the call survived to readback as a lambda
  applied inside its body (the *printed* form of that readback was also wrong, for
  the printer reason given below). The linker now beta-reduces the application
  itself (`subst` + `beta_apply`).

With that, `netcert` decides a genuine beta obligation — the whole point of the
exercise, since a substitution obligation is exactly `(λx.b) a ≡ b[a:=x]`:

```
# main(x) is return f(x);  where  f(x) is return (x + 1);
netcert <that module> <module with main(x) is return (x + 1);>
  → equivalent: true, witness present
netcert <that module> <module with main(x) is return (x + 2);>
  → equivalent: false
```

That decision first rested on a rendering bug, now fixed. Aux slot 1 of an `Abs`
agent *is* its bound variable (`compile_to_net` binds the parameter to
`Port::new(node, 1)`), but the symbolic readback only special-cased the body on
slot 2, so an occurrence of the variable was read as the abstraction itself and
then tripped the cycle guard: `main(x) is return (x + 1)` printed
`(lam x0 (Add64 (lam x0 <cycle>) 1))`. Reading slot 1 as a variable makes the
printed term the term, so the same comparison now reports
`(lam x0 (Add64 x0 1))` on both sides — the verdict was unaffected (it uses
`unf_hash` plus `isomorphism_witness`, not the string), but the string was, and
is no longer, a term the reader has to discount.

`cargo test -p logos --lib` passes (342 tests, including three added for
capture-free linking and for a bound variable reading back as one); the bridge and
its `.so` were rebuilt with `make bridge`, and `dune build test/` passes against it.
Both fixes are committed in the `unfer` repository (`77f2a15`, `fd3c933`).

### 13.14 The sweep: every chapter export, and what it found

A chapter's numbers say nothing about the corpus, and picking the chapters by
hand says less. `scripts/lean-typing-sweep` runs the whole pipeline over every
export: emit (spine derivation), verify with `mm0-rs compile` **and** `mm0-c`,
then re-derive each artifact rule by rule with `scripts/lean-typing-check`.

Two methodological points, because the naive form of this measurement lies:

- **sample across the scope, not the head.** An export lists its dependencies
  first and alphabetically, so `scope[:n]` samples `AbsoluteValue.abs` and
  `Acc.inv` in every chapter. `lean-proof-scan --stride` takes a sample spread
  over the whole scope instead.
- **count declarations, not chapter rows.** The same library declaration arrives
  through dozens of exports. The sweep de-duplicates by name, so the population
  is distinct proofs; without that, a corpus of 26 chapters reported "104
  declarations" that were 9.

Measured over `mm0/exports` (329 exports; the 194 at or below 200 MB covered, the
135 larger ones skipped as out of budget, 3 declarations each):

```
declarations seen  : 582 (176 distinct; 122 theorems and 44 definitions among
                     those MM0 accepted)
closed by mm0      : 166/176 distinct, 49515 rules applied, 16402 assumptions
re-derived         : 165 of those, 0 disagreements with MM0
non-closures       : 7 × emit KeyError: 'type',  3 × emit to_tree: unhandled proj
```

**No disagreement is the result that matters**: wherever MM0 accepted a
derivation, the independent elaborator re-derived it from the same rules. The 10
non-closures were two emitter gaps, and both were real:

- `letE` was expanded to `(λx. b) v` with a synthetic λ that had **no domain**,
  so when the body's type was needed `lam_type` indexed a key the export does
  carry (`letE` has `type`,`value`,`body`) but the synthetic node did not. 7
  declarations died on that `KeyError`; the fix passes the declared type through.
  `lift`, `subst0`, `max_free` and `to_tree` also had no `letE` branch at all,
  which surfaced one layer lower once the domain was supplied.
- `to_tree` had no `proj` branch (the encoder `enc` did, the tree builder did
  not), so a projection in a leaf position raised `unhandled expression
  ['ie','proj']`. 3 declarations.

With both fixed, all 10 emit, elaborate under `mm0-rs`, are accepted by `mm0-c`,
and re-derive — so the corrected census is **176/176 closed and 176/176
re-derived**. The TSV (`chapter, decl, kind, status, rules, assumptions,
selfcheck, detail`) is written by the sweep; the run above took 62 minutes.

The 135 skipped exports are the >200 MB ones; each needs a full export parse, so
covering them is a question of budget rather than of the pipeline, and the
remaining risk is the same two classes, not a new one.

### 13.15 What that sample was actually sampling

The 176 declarations above were not the chapters' own proofs. A chapter export
carries its whole dependency closure — `ChapterSmDiracYukawa` lists 22 079
declarations for 71 of its own — so a stride over the export is a stride over
Mathlib. Measured against each chapter's roots list (the `mm0/statements/<stem>.roots`
files that record which declarations a module itself defines, generated by
`scripts/lean-module-decls.lean`, not guessed from the namespace):

```
rows 582 · distinct 176 · rows naming a chapter-own declaration: 0
```

Zero. Every one of the 176 was a shared dependency, and the ratio explains why
sampling could not have found otherwise: the dependency closure outnumbers the
own declarations by roughly 600:1 in the worst chapter.

Aiming the sample is therefore a change to the sampler, not to the pipeline:

- `scripts/lean-proof-scan --only=FILE` restricts the scope to listed names
  before the stride and limit are applied, so the sample cannot fall outside the
  set;
- `scripts/lean-typing-sweep --own` passes those names (the chapter's roots) and
  skips exports that carry no roots file, instead of silently sampling their
  closure. `--roots-dir` adds further places to look for a roots file, which is
  what the 55 deferred exports need: their statement sets were never converted,
  so they have no `mm0/statements` roots, and they are exactly the >200 MB
  exports. Regenerating those 55 with the same Lean generator took 8 s each
  (`~/.local/state/australVM-lean/mk-roots.sh`) and covered 329/329 exports;
- every row now carries a provenance column (`own` / `dep` / `unknown`) and the
  run prints the split, so a later run cannot report a dependency sample as if
  it were the corpus.

Two sizes had to be bounded, both measured rather than assumed: the emitter's
proof term for a single declaration reached **157 MB** (the checker spent
minutes and 7.7 GB on it, so artifacts over `--check-max-mb` are reported as
over the cap, not as agreement), and `mm0-rs compile` on a 10⁵-rule term ran
**>12 minutes at 13 GB** without finishing (now bounded by `MM0_RS_TIMEOUT`,
240 s in the corpus run, and reported as `mm0-rs: over 240 s`). Neither is a
disagreement; both are limits of the checkers on proof terms that big, and the
sweep reports them as their own classes.

### 13.16 The whole corpus, own declarations only

The sweep that §13.15 argued for was then run to completion — all **329
exports**, no export skipped for size (`--max-mb 10000`), no export without
roots (`coverage gap: 0`):

```bash
SWEEP_SCAN_TIMEOUT=1200 python3 scripts/lean-typing-sweep \
  mm0/exports ~/.local/state/australVM-lean/sweep-own.tsv \
  --limit 2 --max-mb 10000 --own --resume \
  --roots-dir ~/.local/state/australVM-lean/roots
```

```
exports            : 329 covered, 0 skipped (larger than 10000 MB)
sample             : the chapter's own declarations (roots), 0 export(s) had none recorded
declarations seen  : 493 (489 distinct)
provenance         : 489 the chapter's own declaration(s), 0 from its dependency closure
closed by mm0      : 448/489 distinct
rules / assumptions: 7856144 / 1719842
re-derived         : 404 (0 disagreed, 42 over the 32 MB self-check cap, 6 not yet re-checked, 0 timed out)
rules shared with MM0: 1472874/1472874 rule application(s) in the proof terms the check re-derived
non-closures by stage:
     20  emit
     20  mm0-rs
      1  mm0-c
```

The `emit` rows here are the merged outcome of this sweep and the retry of §13.17
(34 of them closed, 13 moved on to the checkers); §13.17 also says why the
`mm0-rs` count grew from 8 to 27 while the `emit` count fell by 57, and §13.17
plus §13.18 account for the 12 further rows the larger-budget passes closed (five
of the eight 88–558 MB artifacts, six `mm0-rs`-bound rows, and one row that the
final whole-corpus retry of §13.17 settled).

So the dependency problem of §13.15 is gone (0 of 489 declarations came from a
closure), and on what is left the pipeline closes **448 of 489** declaration
names and re-derives **404 rows (400 distinct names: a name rooted in two
chapters is re-checked once per artifact)**, with **every one of the 1 472 874
rule
applications in those terms present in MM0** — still 100%, and still with **no
`disagreed` row**. The shared-rule total is only 12.5% above the
176-declaration sample's 1 309 544 despite covering 2.8× the declaration names
and 2.3× the re-derivations (404 against 176): the chapter-own terms average
3 646 rule applications against the sampled dependency terms' 7 441, i.e.
roughly half the size. The 493 rows exceed the 489
distinct names because four declarations are rooted in two chapters each; the
closure and re-derivation counts are per name, the rule totals per row.

This is the census of *that* pass, at a 32 MB self-check cap and a 10 GiB
`mm0-rs` cap; §13.18–§13.20 lift both and end with all 452 closed rows
re-derived and 8 750 509/8 750 509 applications shared (§13.20).

**Does the failure class change with export size?** Yes, and in one direction
only. Splitting the 493 rows at 200 MB (194 exports below, 135 above):

| outcome | ≤200 MB (357 rows) | >200 MB (136 rows) |
| --- | ---: | ---: |
| verified, term re-derived | 299 | 105 |
| closed, term over the self-check cap, not yet re-checked | 36 | 12 |
| `emit`: over 10 GiB (memory bound) | 5 | 12 |
| `emit`: over 900 s (time bound) | 3 | 0 |
| `mm0-rs`: over 10 GiB (memory bound) | 14 | 5 |
| `mm0-rs` artifact, itself over the budget | 0 | 1 |
| `mm0-c` artifact (100 MB) | 0 | 1 |

The `emit`/`mm0-rs` split in this table is the one these budgets measured; §13.21
re-asks both questions at the host's ceiling and moves one row from each side.

The `forallE`/`ie` class of the first pass is gone from this table entirely: all
four declarations close (8–76 s each) once `infer` has a sort branch, and their
`ie` nodes are Π types rather than an inference gap of the encoding.

**The remaining classes are not size-driven the way the old ones were.** Below
200 MB the open rows are `emit` time (3), `emit` memory (5) and `mm0-rs` memory
(14): the elaborator, not the emitter. Above 200 MB the emitter's **remaining**
memory bound is the largest class — 12 of 136 rows (9%, against 53 of 136 = 39%
before the two fixes of §13.17) — followed by `mm0-rs` memory (5) and the two
checker artifacts.

And the class is size-driven after all, just at a much bigger constant: the rows
`mm0-rs` bounds carry artifacts of **300, 338, 345, 349, 360, 380, 382, 386, 474,
506, 552, 557, 558, 586, 607 and 1 024 MB**, plus three that failed before a size
was recorded. The class begins at 300 MB and no row in it is smaller, so the
elaborator's bound is a threshold on length, not on shape, and the constant that
sets it is what §13.19 measures.

So the fixes did change the failure
profile in the direction §13.15 predicted, but they did not remove the >200 MB
class: what they removed is the *overhead* half of it, and what is left is
derivation size on both sides of the pipeline.

**The 15 exports that first reported nothing.** In the first pass these showed
`0/0 closed` — not because they had no own declarations, but because the sweep
only recognised the scanner's failure lines (`✗ name: reason`) and silently
dropped its cap lines (`⏱ name: over 240 s`). Every declaration in those 15
exports had hit a bound, so no row was written and the export looked empty. The
sweep now matches `⏱` as a `CAPPED` row, and the 15 were retried at
`--limit 2` and `SWEEP_SCAN_TIMEOUT=1200`:

```
30 declarations · 6 verified · 2 closed over the self-check cap
13 emit: over 240 s · 2 emit: over 8 GiB · 7 mm0-rs artifact (88–425 MB)
```

In the first pass all 30 of those declarations ended on the emitter cap, so
nothing was recorded at all; at the larger budget 15 still hit that cap, while
the other 15 get a proof term out and then meet the next bound — 7 of them at
`mm0-rs`, which writes an 88–425 MB artifact. That class is counted separately
from disagreement: at the sweep's 240 s budget the checker has not returned a
verdict either way, so there is nothing to agree or disagree with — and §13.17
measures what happens when it is given the time.

### 13.17 Where the 8 GiB went, and what the `mm0-rs` artifacts were

Three follow-ups to §13.16: the 65 declarations whose emission exceeded 8 GiB,
the 4 that died on `['forallE','ie']`, and the 8 artifacts `mm0-rs` never
returned a verdict on.

**The emitter's memory had two causes, and neither was the derivation.**

1. *An eager parse.* `Export.__init__` decoded every NDJSON record into a dict
   before the first declaration was emitted — 3.79 GB for a 248 MB export, held
   for the whole run. `LazyExprs` now keeps a dense `array('q')` of record
   offsets and decodes on demand (`CACHE_MAX` 200 000 records), and the id of an
   expression record is found by `rfind` + `IE_RE` because `"ie"` is last on most
   records but first on `sort` and `lam`.
2. *Unmemoised DAG rebuilds.* `Deriver.lift`/`subst0` rebuilt a shared subterm
   once per occurrence, so one spine derivation synthesised **7.9 M nodes**
   (6.7 GB peak) on a term whose DAG is orders of magnitude smaller. Both are
   now memoised on `(eid, delta, cutoff)` and `(eid, arg, depth)` with
   `MEMO_MAX = 1_000_000` entries, and `Enc.enc` is memoised by eid under a
   64 MB budget — a root string too big to cache stops caching instead of
   pinning the table.

Measured on `BookProof.Textbook.ChapterH1.duhamel_phiOp1`: derivation peak
573 MB, artifact write 679 MB, 8.0 s end to end, and the `.mm0`, `.mm1` and the
obligations file are byte-identical (`cmp`) to the copy the instrumented build
wrote before the sampler was removed.

**What the retry converted.** The 78 rows that were `emit`-bound or
`['forallE','ie']` were re-run at the same 8 GiB / 240 s budgets:

| first-pass class | closed | still memory-bound | still time-bound | reached the checkers |
| --- | ---: | ---: | ---: | ---: |
| `emit`: over 8 GiB (65) | 34 | 18 | 0 | 13 |
| `emit`: over 240 s (13) | 0 | 0 | 7 | 6 |
| `emit`: `['forallE','ie']` (4) | 4 | 0 | 0 | 0 |

so `emit` fell from 82 rows to 25, closed names from 398 to **436**, re-derived
from 371 to **404**, and the emitted rule total from 4 153 375 to **5 616 666**
(assumptions 900 051 → 1 216 576, shared rules 1 368 541 → 1 472 874, still 100%
and still zero disagreements). The 19 rows that now reach the checkers instead of
failing in the emitter are why `mm0-rs` grew from 8 rows to 27: **the memory fix
moved the boundary downstream rather than removing it.** What is left of the
>200 MB class is real derivation size — 18 declarations still exceed 8 GiB, and
the largest of them (a 1.36 M-rule term) builds ~1.4 GB of obligations alone.

**The `forallE`/`ie` gap.** `infer()` had no Π/sort branch, so an `ie` node in a
type position raised `unhandled expression`; the encoding was fine and the
inference was missing. It now raises `Unfoldable(eid)`, which `check`'s
`assume_leaf` records as a *counted* assumption, so the declaration closes with
its assumptions itemised instead of failing outright. All four close and
re-derive: `ChapterB4.pure_state_satisfies_P2` (71 716 rules / 14 026
assumptions), `YangMillsFormClosureND.magCutoffOp_eq_sum_cre` (148 808 / 31 837),
`YangMillsFormClosureND.occProj_comp_magCutoffOp_comp_occProj` (137 463 / 30 009)
and `BrstLongitudinalExact.brstCharge` (38 066 / 8 105).

**The 8 `mm0-rs` artifacts were not malformed: the checker ran out of budget.**
Re-run with `SCAN_MM0_RS_TIMEOUT` raised from the sweep's 240 s:

| artifact | rules | `mm0-rs` | `mm0-c` | verdict |
| --- | ---: | ---: | ---: | --- |
| 34.9 MB | 71 716 | 17.4 s | <1 s | accepted |
| 52 MB | 148 808 | 31 s | <1 s | accepted |
| 88 MB (`WeylHamiltonian.selfAdjoint_sq_isPositive`) | 37 773 | 513 s (with emit) | in that 513 s | closed, 8 742 assumptions |
| 102 MB (`ChapterSirkTruncation.adjoint_reconstruction_eq`) | 37 441 | 828 s (with emit) | in that 828 s | closed, 9 168 assumptions |
| 102 MB, checked by hand | 37 441 | 819 s | 0.82 s / 113 MB | `9195 ax/thm`, no `sorry` |
| 135 MB (`ChapterStoneResolvent.UnboundedSelfAdjoint.approxU_cauchy`) | 50 799 | 343 s (with emit) | in that 343 s | closed, 13 328 assumptions |
| 137 MB (`FriedrichsFormGap.formSpace_norm_bound`) | 101 026 | 293 s (with emit) | in that 293 s | closed |

Four of the eight closed **through the pipeline** (`lean-proof-scan` +
`mm0-rs` + `mm0-c`) at the larger budget, so the class is closed rather than
merely out of time — and not monotonically in size: the 137 MB artifact needed
293 s and the 135 MB one 343 s where the 102 MB one needed 828 s, because what
`mm0-rs` pays for is the length of the longest proof term, not the bytes of the
file. Nothing in those runs is an error: the 102 MB artifact
elaborates in **66 s**
with `-n` (proof checking off) and takes 819 s with it, so ~92% of the cost is
`mm0-rs` checking the proof — and `mm0-c`, the kernel that actually has to
agree, re-verifies the compiled `.mmb` in under a second. The cost tracks *term*
size rather than file size: that artifact is 18 822 lines averaging 5 709
characters (longest 2.57 M) where a 49 MB artifact averages 809, i.e. one huge
proof term instead of many small ones. mm0-rs has no progress or verbosity flag,
so a row that is still elaborating prints nothing at all — which is why the
first pass could not tell the two classes apart from its own output.

Both budgets are therefore budgets, not verdicts, and both are now overridable
(`SCAN_MM0_RS_TIMEOUT`, `SCAN_MM0_RS_MEM_GB`) so a row can be re-measured rather
than only classified; the sweep also stopped overwriting the checker's reason
with the artifact size, which is what made the original 8 rows unclassifiable:

```bash
# one declaration, generous checker budget
SCAN_MM0_RS_TIMEOUT=2700 SCAN_MM0_RS_MEM_GB=12 \
python3 scripts/lean-proof-scan mm0/exports/<chapter>.ndjson "" <work> \
  --only=<one-name-per-line>
```

The retry now re-measures the whole open set in one pass, and it converted one
more row (a 500 KB artifact that the earlier budget had cut off at the wrong
stage), so what remains open is 20 `emit` (17 memory, 3 time), 20 `mm0-rs` (all
of them memory) and 1 `mm0-c` — 41 of 489 declarations, all of them bounded
rather than wrong.

**Five of the eight artifacts closed, and size is not what decides it.** Re-run
through the pipeline itself at a 2700 s `mm0-rs` budget: 88 MB in 513 s, 102 MB
in 828 s, 135 MB in 343 s, 137 MB in 293 s, 240 MB in 1 839 s. The three that
did not (360, 425, 558 MB) died on `mm0-rs`'s **memory**, not its clock, each
within 341–431 s of starting — `over 12 GiB`. So the class splits: a 137 MB
artifact with 101 026 rule applications needs 293 s, while a 102 MB one needs
828 s, because what `mm0-rs` pays for is not the bytes of the file. Six further
`mm0-rs`-bound rows closed in the same pass, the largest a 666 943-rule term
(`QuantumGravity3DGauge.ccr_poly`, 467 s) — which is the useful part of the
answer: **the largest derivations are not the hardest ones to check.**

The whole-corpus retry measured the remaining 41 rows once more at the widest
budgets this machine can hold (900 s / 10 GiB for `emit`, 1 200 s / 10 GiB for
`mm0-rs`): nothing else converted, and every row's `detail` now names the bound
it hit, so "still open" is a measurement rather than an unfinished run.

The self-check had a third bound of its own, and it was a bug rather than a
cap — see §13.18.

### 13.18 The self-check's bound was a bug, and the retry passes are one flag

**The checker, not the cap.** `--check-max-mb 32` was read as a conservative
budget for an expensive check; it was hiding a defect. `scripts/lean-typing-check`
died with `MemoryError` on the 88 MB term at a 9 GiB cap after 147 s, and the
whole of the resident set was in one function:

```python
def instantiate(t, subst):          # before
    if isinstance(t, str):
        return subst.get(t, t)
    return (t[0], *(instantiate(a, subst) for a in t[1:]))
```

A term here is a **DAG** — the same context subtree sits at many positions — and
that rebuild turns every sharing level back into a tree, so the cost is
exponential in the sharing depth rather than linear in the term. `check` calls
it once per proof node (`goal = instantiate(goal, self.subst)` and once per
premise), which is 37 773 times on that artifact.

Three guards, and they are each measurable:

1. A term that mentions no variable at all cannot be changed by any
   substitution, so it is returned unchanged. That answer is cached by identity
   (`_VARLESS`, bounded at 4 096 entries — *unbounded*, the cache retained every
   goal the derivation built and cost 6 GiB in 108 s, more than the rebuild it
   replaced).
2. A term whose only variables are free in the current substitution is returned
   unchanged too (`_bound_by`), which is what stops the rebuild from
   materialising terms it would then throw away.
3. What does get rebuilt is memoised on `id`, so a shared subtree is built once
   and the result is shared — the rebuild is linear in the DAG again.

Measured: the same 88 MB artifact now runs in **1.2–1.4 GB** instead of dying at
9 GiB, and the verdict is unchanged. Semantics were A/B'd against the committed
checker on a 1 MB artifact (1 940 rules, 4 777 proof nodes): old and new print
the same three lines, `4777/4777 rule application(s) shared with MM0 (100%)`,
`1 re-derived, 0 broken`.

**One flag for both retry passes.** §13.17 and the classification above were run
by two ad-hoc scripts (`retry-emit.py`, `classify8.sh`) that each re-implemented
the sweep's loop — which is why one of them wrote its verdict into the wrong
column and could not be folded back without hand-editing. Both are now
`lean-typing-sweep --retry`:

```bash
S=~/.local/state/australVM-lean
scripts/lean-typing-sweep mm0/exports $S/sweep-own.merged.tsv \
  --retry $S/sweep-own.merged.tsv --stages emit,mm0-rs \
  --emit-timeout 900 --emit-mem-gb 10 \
  --mm0rs-timeout 1200 --mm0rs-mem-gb 10 \
  --scan-timeout 5400 --check-max-mb 200 --check-timeout 900
```

`--retry` re-asks each open row's question — was the declaration too large, or
only over the bound the first pass gave it? — aims the scan at exactly those
names, and rewrites the TSV in place, so the TSV *is* the state and re-running
the same command resumes. `--stages` selects which half to re-measure (`emit`,
`mm0-rs`, `mm0-c`, or `selfcheck` for rows that closed but were never
re-derived). Every budget is a flag, and whatever a row hits is written into its
`detail` with the budget in brackets, so "still open" names the bound instead of
suggesting malformed output. `SCAN_EMIT_TIMEOUT` / `SCAN_EMIT_MEM_GB` joined the
`mm0-rs` overrides in `scripts/lean-proof-scan`, so the emitter's bounds are
overridable the same way.

**Three rows that were neither bound.** Re-running the corpus surfaced three
`emit` rows whose `detail` read `OSError: [Errno 122] Disk quota exceeded`. That
is not a budget: `/tmp` on this host is a 16 GB tmpfs, the emitter keeps its own
`TemporaryDirectory` there, and a 541 MB proof term plus the elaborator's copy
fills it — so a disk full surfaced as a pipeline failure under a memory budget.
The retry pass now points its children's `TMPDIR` at `--work-dir`'s disk, and
re-running those three with that scratch changed all three verdicts: they emit
(607, 552 and 1 024 MB) and then hit `mm0-rs`'s memory bound like the rest. It is
worth keeping in mind as a general lesson about this corpus — *the failure text
names the bound only if the harness is told where to put its files*.

**What the self-check costs, per rule.** The remaining `over cap` rows are the
ones whose artifacts were too big to try, so the question is what a check of one
costs and therefore what cap is a budget rather than a guess. Two artifacts,
timed end to end with `/usr/bin/time -v`, both re-deriving at 100% shared:

| artifact | applications shared | wall | peak RSS | per application |
| --- | ---: | ---: | ---: | ---: |
| 82 MB (`physForm_evol_self_le`) | 173 945 | 322.7 s | 1.34 GiB | 1.86 ms / 7.7 KB |
| 137 MB (`formSpace_norm_bound`) | 281 805 | 442.0 s | 2.50 GiB | 1.57 ms / 8.9 KB |

So the cost is linear in **rule applications**, about 1.7 ms and 8 KB each, and
only incidentally in bytes: 82 and 137 MB differ by 1.7× in size and only 1.4×
in time while differing by 1.6× in applications.

The tempting next step — predict each row's check from the `rules` column the
sweep already records — does not work, and the measurements say so directly. A
row's `rules` and the applications its check replays are *different counts and not
proportional*: `physForm_evol_self_le` records 259 533 rules and replays 173 945
applications (0.67×), `formSpace_norm_bound` records 101 026 and replays 281 805
(2.8×). Predictions made from the TSV therefore say nothing about the check —
the column measures emission, the checker measures replay — and the budget has to
come from a measurement of the artifact, not from a column of the table.

The per-application rate also moves with the term: `brst_leakage_bound` replays
803 650 applications in ~2 760 s, 3.4 ms each, twice the table's average. So a
fixed time cap can only ever report "over the cap" for the slow end of the
corpus; it cannot distinguish "nearly done" from "a quarter done".

### 13.19 `mm0-rs`'s memory, measured per node

**The `--mm0rs-mem-gb` cap bounds address space, not RSS.** `cap_mem()` applies
`RLIMIT_AS`, and a growing arena's address space runs ahead of its resident
pages, so a row can sit on the boundary and land on either side of the same cap.
`brst_leakage_bound` is that row: 240.7 MB, 55 532 axioms, and byte-identical
(`md5 519c6f32…`) across every attempt, so nothing about the input differs. Run
without a cap it closes in 1 839 s end to end; run under `--mm0rs-mem-gb 10` the
same bytes stop at `over 10 GiB` after peaking around 9.7 GiB of RSS. "97% of the
cap" is therefore not "nearly passing" — what the row needs is a cap above its
*arena*, and any comparison of rows by cap has to be read as a VM limit. This is
what made the 448 → 447 movement above look like a measurement when it was an
artefact of where the limit was drawn.

Raised to 12 GiB the same row closes and re-derives (803 650/803 650 applications
shared, ~2 760 s), which pins the error to the cap rather than to the corpus: the
10 GiB setting had classified as open four rows — `canH_coe_velH`, `ccr_poly`,
`brst_leakage_bound`, `cauchySeq_of_dense_of_isometry` — whose RSS peaks sit
between 9.7 and 11 GiB. Their reported outcome was therefore a property of the
harness, and the census left by a 10 GiB cap (444 names) is not the census of the
corpus (448).

The class left over from §13.17 is now the largest one, and it was not obvious
what it is a function of. Two measurements settle it, both with
`/usr/bin/time -v` on artifacts the pipeline had already emitted:

| artifact | nodes (`(`) | peak RSS | `mm0-rs compile` |
| --- | ---: | ---: | ---: |
| 1.07 MB (`multiShiftSeq_succ`) | 111 985 | 60.1 MiB | 0.27 s |
| 82 MB (`selfAdjoint_sq_isPositive`) | 9 490 023 | 3.49 GiB | 505 s |

That is one line, not two: **RSS ≈ 19 MB + 385 bytes per node**, and **≈ 53 µs
per node**. The fit is what predicts the failures. The smallest artifact the
10 GiB cap rejects is 315 MB (`trial_cubic_quartic_bounded_below_general`), which
carries 24 796 581 opens: 385 B × 24.8 M ≈ 9.0 GiB of RSS and more than 10 GiB of
address space, so the cap fires after ~400 s — which is exactly when and how it
died. Nothing under 300 MB is in the class because 300 MB is where the line
crosses 10 GiB; the 1 024 MB artifact (`essentiallySelfAdjointOn_add_bounded`)
would need ≈ 30 GiB.

So the bound is the elaborator's constant per node, not the shape of the term,
and the correction matters: §13.17's paragraph guessed "shape, not length" from
artifact sizes that a truncated `report.py` class key had mangled into
`artifact 10`/`artifact 30`. What the sizes actually are is in that table now.

**Duplicate axioms are not the lever.** The 315 MB artifact holds 187 632 `axiom`
statements for only 2 858 distinct bodies — one body is repeated 33 801 times —
which looks like an obvious 98.5% saving. Hashing the bodies shows it is not:
those repeats are the *small* substitution axioms, so deduplicating them removes
14.7% of the text (296.6 MB of axiom text, 253.0 MB distinct) and leaves the node
count where it is. The bytes — and the memory — are in the handful of genuinely
large terms, one of them a single 21.5 MB axiom.

What would move this class is therefore the elaborator itself: 385 B/node is
Rust AST overhead that a shared/DAG representation would cut, and `mm0-rs` reads
the same text as a tree. Until then the honest statement for the translator's
own correctness is the one §13.16 makes: these rows' *emitted* terms are checked
by `mm0-c` (that is what "closed" means), and what `mm0-rs` adds is elaboration,
which is where the 20 rows stop.

**The three `emit: over 900 s` rows are the same knee, later.** The question was
whether the rows that outlast the emitter's 900 s cap are nearly done or are
growing without bound, so one of them was re-run with that cap alone lifted
(5 400 s) and the memory cap left at 10 GiB. `selfAdjointExtension_eq_adjoint`
kept emitting for **1 158.9 s** — only 29% past the cap, which is why "nearly
done" was the tempting reading — and then printed `emit ✗ … over 10 GiB`. It is
not a slow row; it is a row whose term is still growing when the memory bound
stops it, and the time cap happened to fire first only because 900 s is below
where 10 GiB is reached. The remaining two rows of that class are unmeasured at this point:
their probe was lost mid-run (next paragraph), and they are listed as open with
their bound rather than classified — §13.21 measures both.

**`RLIMIT_AS` is per child, not per box.** The re-derivation pass and that probe
ran concurrently, each with every child capped at 10 GiB — a cap that says
nothing about the *sum*, on a 30 GB host already running a `lean` elaboration at
3.1 GiB, a rustc LTO build and a 4.4 GB `/tmp` tmpfs. At 09:32:29 the kernel
reported a **global** OOM (`constraint=CONSTRAINT_NONE`) and killed one of our
`mm0-rs` children — 9.38 GiB resident, i.e. its own cap, `oom_score_adj 200` —
and both driver jobs died with it; the unrelated processes survived. No state
was lost, because the TSV is the resume state (493 rows intact, 421 re-derived,
sharing still 2 939 445/2 939 445), and the pass resumed from its 31 open rows.
The harness fix is procedural rather than a flag: **one sweep at a time**, with
the budgets left where the census above was measured. Lowering them is not the
safe default it looks like — re-running the same pass with the caps at 8 GiB
flipped `brst_leakage_bound` (240.7 MB, closes uncapped in 1 839 s) from `closed`
to `mm0-rs: over 8 GiB`, which moved 234 390 rules out of the closed column and
the closed count from 448 to 447 without the machine or the term changing at
all. A budget is part of the measurement, so tightening it to save memory buys a
*different* result rather than a cheaper one. A per-child limit is a bound on
one process's damage, never on the pipeline's — the same lesson §13.18's
`TMPDIR` finding made for disk.

### 13.20 The corpus re-derives in full: 452 rows, every rule shared

§13.19 ended on four rows that had closed at a larger budget and failed at 10
GiB. The open question was whether the 10 GiB census was the corpus's or the
cap's. It was the cap's. Those four rows, re-run alone at
`--mm0rs-mem-gb 12` with everything else unchanged (their own 4-row TSV, so
only they were visited), all emit, compile and **re-derive**:

| row | rules | applications shared | check |
| --- | ---: | ---: | --- |
| `canH_coe_velH` | 341 811 | 228 909 / 228 909 | re-derived |
| `ccr_poly` | 666 943 | 644 813 / 644 813 | re-derived |
| `brst_leakage_bound` | 234 390 | 803 650 / 803 650 | re-derived, ~2 760 s |
| `cauchySeq_of_dense_of_isometry` | 122 304 | 483 167 / 483 167 | re-derived |

Their `mm0-rs` peak RSS was observed between 9.7 and 11.9 GiB, so the 10 GiB
`RLIMIT_AS` cut them off mid-arena: the earlier classification
(`mm0-rs: over 10 GiB`, four rows and 2 160 539 applications) described the
harness, not the terms. Splice those four verdicts back into the 493-row TSV and the
census is complete — every row that closes is now re-derived:

```
rows 493 · distinct 489 · closed names 448
rules 7856144 assumptions 1719842
selfcheck {'re-derived': 452}
shared 8750509 / 8750509
non-closure: {'emit': 20, 'mm0-rs': 20, 'mm0-c': 1}
```

So **448 of 489** declaration names close in MM0 and **all 452 closed rows
re-derive**, sharing **8 750 509 of 8 750 509 rule applications (100%)** — 1.11×
applications per emitted rule, and no row whose proof term disagrees with its
MM0 proof. The 41 remaining rows are all bounded: 20 `emit` (17 memory, 3 time),
20 `mm0-rs` memory and 1 `mm0-c`, each recorded with the bound it hit.

Two corrections came out of this pass, both about counting:

- **`rules` and *rule applications* are different columns and not
  proportional.** A row's `rules` is what the emitter produced; the number the
  checker replays (and the number `shared`/`nodes` hold) is the applications in
  the proof term. They differ by 0.67× in one direction and 2.8× in the other,
  so the "budget from the TSV" prediction §13.18 drew from them was invalid and
  a row it called a 1 134 s check (`ccr_poly`) really needs about a factor more.
  The per-application cost, measured, is 1.6–3.4 ms.
- **A 452-row re-derivation count against 448 names is not a contradiction.**
  A name rooted in two chapters is emitted into two artifacts and re-checked
  once per artifact, so rows exceed names by exactly those duplicates — the same
  reason §13.16 reported 404 rows for 400 names.

Nothing in the corpus is now left in the state §13.16's census described (closed
but never re-derived). What remains open is not a question about the types: it
is the 41 rows whose term does not fit the machine's budgets, and every one of
them says which budget in its `detail`. That count is final, but the split
between stages is not: §13.21 re-ran the 20 `mm0-rs` rows and the 3 time-bounded
`emit` rows, and one row from each side changed class. The current split is the
one in §13.21.

### 13.21 Both remaining budgets, probed to the host's ceiling (2026-11-11)

§13.20 left exactly two questions about the 41 bounded rows: do the 20 `mm0-rs`
rows close at a larger cap, and do the 3 `emit: over 900 s` rows finish given
more clock? Each was asked in its own TSV — 20 rows across 16 exports, and the 3
rows across their 3 exports — so that no other row was revisited and only one
sweep ran at a time (§13.19).

**The `mm0-rs` answer is 0 of 20, and 12 GiB is as far as this host can ask.**
Re-run at `--mm0rs-mem-gb 12` with the emit budget left at 1 800 s / 10 GiB:

| verdict at 12 GiB | rows |
| --- | ---: |
| still `over 12 GiB` | 19 |
| `over 3600 s` (clock, not memory) | 1 |
| closed and re-derived | **0** |

12 GiB is not an arbitrary stopping point: `MemAvailable` was ~13 GB for the
whole run and `/proc/meminfo` reported `SwapFree: 196 kB`, so a larger
`RLIMIT_AS` would have had the kernel's global OOM killer (§13.19) decide the
outcome instead of the budget. The children grew into it exactly as §13.19's fit
predicts — the largest were observed between **10.6 and 12.3 GiB RSS over 13 to
32 min**, all of them ending well inside their 3 600 s clock. The cap, not the
clock, is what stops these rows.

Nor is the class a little above it. Spending the fit on the cap: 12 GiB of arena
is ~33 M nodes, which is 290–420 MB of artifact text at the 8.6–12.7 B/node the
§13.19 artifacts measure. The class's census sizes are **300–1 024 MB**, so the
cap sits at the class's floor; only its very smallest member could fit, and the
1 024 MB row would need ≈ 30 GiB. Per row, what each one needs is therefore "an
`mm0-rs` arena above 12 GiB", up to ~30 GiB at the top, and the latter is not a
budget this box can offer at all:

| declaration (chapter) | artifact | at 12 GiB |
| --- | ---: | --- |
| `sirk_error_bound_of_crouzeix` (ChapterH2) | 345 MB | over 12 GiB |
| `norm_physEvol_sub_sq_le` (SemigroupContinuity) | 506 MB | over 12 GiB |
| `tendsto_physEvolCompletion_right` (SemigroupContinuity) | 607 MB | over 12 GiB |
| `tendsto_physEvolCompletionRightFun` (TransferSemigroupRight) | 586 MB | over 12 GiB |
| `whiteningEquiv_left_inverse` (ChapterSirkWhitening) | 558 MB | over 12 GiB |
| `hashimoto_multishift_selects_esa` (ChapterEsaClosure) | — | over 12 GiB |
| `compress_isSelfAdjoint` (ChapterCrouzeixSelfAdjoint) | 474 MB | over 12 GiB |
| `Df_lyapCut` (ChapterKvnKatoEsa) | 386 MB | over 12 GiB |
| `apply_sum_of_diagonal` (ChapterHermiteRelativeBound) | — | over 12 GiB |
| `isPosCol_shiftCol_opCol_of_form_gap` (ChapterYangMillsFockGapChain) | 382 MB | over 12 GiB |
| `apply_sum_of_shift` (ChapterHermiteLadderShift) | — | over 12 GiB |
| `commForm_square_comparison` (ChapterFarisLavineDenseCore) | 557 MB | over 12 GiB |
| `symmetricOn_square_comparison` (ChapterFarisLavineDenseCore) | 552 MB | over 12 GiB |
| `deficiencyTrivialAt_of_dense` (ChapterKatoRellichDeficiency) | 360 MB | over 12 GiB |
| `essentiallySelfAdjointOn_add_bounded` (ChapterKatoRellichDeficiency) | 1 024 MB | over 12 GiB |
| `fock_gap_of_bounded_interaction` (ChapterFockInteractionStability) | 380 MB | over 12 GiB |
| `reduceGenerator_isHermitian` (ChapterH7) | 349 MB | over 12 GiB |
| `trial_cubic_quartic_bounded_below_general` (ChapterFockCubicQuarticStability) | 300 MB | **over 3600 s** |
| `compress_sub_const` (ChapterSirkCrouzeixNumericalRange) | 338 MB | over 12 GiB |
| `sirk_error_bound_numericalRange_decay` (ChapterSirkCrouzeixNumericalRange) | 425 MB | over 12 GiB |

Seventeen of the twenty carry a census artifact size; the other three recorded
their bound without one. The single row that swapped memory for time is the
smallest artifact in the class, which is the fit working in the other direction:
at ~24.8 M opens it is the one member whose arena can sit near 10–12 GiB, so it
is slow rather than oversized: 3 600 s was not enough to elaborate it at 12 GiB.
Its verdict is a clock bound reached inside a memory budget that the rest of the
class blows through, so it is the one row here a larger clock alone could move.

**The `emit` answer splits two ways, and only one of the clock's three tries paid.**
The same three rows at `--emit-timeout 5400`, everything else at the budgets
above, then the still-open one again at `--emit-timeout 21600`:

| declaration | at 900 s | at 5 400 s | at 21 600 s | what it needs |
| --- | --- | --- | --- | --- |
| `selfAdjointExtension_eq_adjoint` | over 900 s | emit `over 10 GiB` | — | an emitter arena above 10 GiB — it reaches the bound at ~1 159 s and would keep growing |
| `comm_map_id` | over 900 s | **emitted**; then `mm0-rs` `over 12 GiB` | — | an elaborator arena above 12 GiB; the clock was the only thing blocking the emit |
| `adjoint_aeval` | over 900 s | still emitting at 5 400 s, ~4.2 GB RSS | emit `over 10 GiB` at 8 889 s | an emitter arena above 10 GiB; the clock was never the binding constraint |

`adjoint_aeval` was the one row that looked open-ended: at 5 400 s it was still
emitting with RSS flat at ~4.2 GB, which is what a slow-but-finite elaboration
looks like. The 6-hour clock says otherwise. It does not finish, and it does not
reach the clock either — between 5 400 s and 8 889 s (2 h 28 min of emitting) its
arena grows past 10 GiB and the emitter dies on the bound. So the flat RSS was a
plateau, not a ceiling: the node count keeps climbing and the flat allocation is
just the reused working set.

**That closes the class.** No row is left open in the emit stage because of the
clock: two of the three are the emitter's 10 GiB arena, and the third converted
to a 12 GiB elaborator arena and got further than either. What remains on time is
the single `mm0-rs` row §13.22 already identified — `trial_cubic_…` at
`over 3600 s` — and that is the smallest term in the memory class, i.e. it is
slow *because* it is the one member that does fit its arena, so it is the same
memory story read backwards. Raising clocks converts nothing further; 39 of the
41 open rows are arena size (the 41st is the lone `mm0-c` artifact), which is
what §13.22 sizes.

**One harness bug came out of this, and it cost three hours before it was seen.**
A check verdict was allowed to land on the first row whose declaration matched,
whether or not that row had closed, so a row that failed `mm0-rs` could read
`over 12 GiB; check: over 3600 s` — two stages, one of which never ran on that
artifact. It does now: `scripts/lean-typing-sweep` mutates a check verdict only
on a closed row and skips the stage otherwise, and a killed checker is recorded
as `timeout` instead of aborting the sweep. The price of the fix is that a row
which fails the elaborator no longer re-records its artifact size — which is why
three rows above have no size.

Splicing both probes back in moves one row from each side and no row out of the
open set:

```
rows 493 · distinct 489 · closed names 448
rules 7856144 assumptions 1719842
selfcheck {'re-derived': 452}
shared 8750509 / 8750509
non-closure: {'emit': 19, 'mm0-rs': 21, 'mm0-c': 1}

452  verified
 20  mm0-rs: over 12 GiB
 19  emit: over 10 GiB
  1  mm0-rs: over 3600 s
  1  mm0-c artifact
```

`selfAdjointExtension_eq_adjoint` moves from `emit` time to `emit` memory (it was
counted as time only because 900 s fired before 10 GiB did), `comm_map_id` moves
from `emit` to `mm0-rs`, and `adjoint_aeval` moves from a 5 400 s clock to the
same 10 GiB emit arena at 8 889 s. The totals that matter are unchanged: 448 of 489
names close, all 452 closed rows re-derive, 8 750 509 of 8 750 509 applications
are shared, and every one of the 41 open rows names the budget it hit.

The census and both probes' TSVs and logs are in
[`data/lean4mm0/`](data/lean4mm0/README.md), so these numbers can be re-read
without re-running a sweep.

### 13.22 What the arena would have to be, per node

§13.21 says the 21 memory-bound rows need "an arena above 12 GiB". That is a
true but useless answer, because 12 GiB is where this box stops and the rows are
not all equally far past it. The actionable question is how far `mm0-rs`'s
cost per node has to fall for them to fit the machine it is already on. Both
halves of it are measurable from artifacts that already exist.

**Node counts, counted rather than inferred.** Seventeen of the twenty-one
artifacts survived under `classify-work/` and `emit-long/`; counting `(` in each
gives the nodes `mm0-rs` elaborates, and the census's size-based guesses were far
too low — a 764 MB artifact holds **91.0 M nodes**, not the ~24 M its bytes
suggested at the 315 MB point. Four artifacts were cleaned up and are marked
estimated: their sizes (506, 586, 607, 1 024 MB) times the class's median
9.36 B/node.

The working directories behind the counts — `classify-work/` here and `round3/`
from §13.28 — have since been reclaimed. Before they were deleted every count
above was re-derived from the artifacts: all 17 measured rows reproduce the
nodes in this table exactly, so the table is the record now. `emit-long/`, which
still holds `comm_map_id`, was left in place, and `arena-probe.txt`'s two paths
are transcripts of files that were inside the reclamation.

At §13.19's measured 385 B/node, fitting 12 GiB is a per-node budget:

| declaration | nodes | arena at 385 B/node | fits 12 GiB at | shrink |
| --- | ---: | ---: | ---: | ---: |
| `essentiallySelfAdjointOn_add_bounded` (est.) | 114 760 260 | 41.1 GiB | 112 B | **3.43×** |
| `apply_sum_of_diagonal` | 91 051 484 | 32.6 GiB | 142 B | 2.72× |
| `apply_sum_of_shift` | 86 331 453 | 31.0 GiB | 149 B | 2.58× |
| `hashimoto_multishift_selects_esa` | 85 486 260 | 30.7 GiB | 151 B | 2.55× |
| `comm_map_id` | 82 212 229 | 29.5 GiB | 157 B | 2.46× |
| `tendsto_physEvolCompletion_right` (est.) | 68 026 833 | 24.4 GiB | 189 B | 2.03× |
| `tendsto_physEvolCompletionRightFun` (est.) | 65 673 351 | 23.5 GiB | 196 B | 1.96× |
| `whiteningEquiv_left_inverse` | 64 500 413 | 23.1 GiB | 200 B | 1.93× |
| `commForm_square_comparison` | 62 171 099 | 22.3 GiB | 207 B | 1.86× |
| `symmetricOn_square_comparison` | 61 930 195 | 22.2 GiB | 208 B | 1.85× |
| `norm_physEvol_sub_sq_le` (est.) | 56 707 706 | 20.3 GiB | 227 B | 1.69× |
| `sirk_error_bound_numericalRange_decay` | 52 722 249 | 18.9 GiB | 244 B | 1.58× |
| `compress_isSelfAdjoint` | 51 274 982 | 18.4 GiB | 251 B | 1.53× |
| `isPosCol_shiftCol_opCol_of_form_gap` | 42 143 625 | 15.1 GiB | 306 B | 1.26× |
| `deficiencyTrivialAt_of_dense` | 41 434 610 | 14.9 GiB | 311 B | 1.24× |
| `sirk_error_bound_of_crouzeix` | 40 248 496 | 14.4 GiB | 320 B | 1.20× |
| `compress_sub_const` | 37 646 935 | 13.5 GiB | 342 B | 1.12× |
| `reduceGenerator_isHermitian` | 37 597 740 | 13.5 GiB | 343 B | 1.12× |
| `Df_lyapCut` | 35 568 621 | 12.8 GiB | 362 B | 1.06× |
| `fock_gap_of_bounded_interaction` | 33 887 707 | 12.2 GiB | 380 B | 1.01× |
| `trial_cubic_quartic_bounded_below_general` | 24 796 432 | 8.9 GiB | 520 B | — fits |

So the harness needs **1.0–3.4× less per node**, and the distribution is not
flat: six of the twenty-one rows would fit at half the current cost (≤ 192 B),
while the four biggest need 2.5–3.4×.

Two of the probe's own verdicts are checked by this table, which is why it is
worth writing down. `trial_cubic_quartic_bounded_below_general` is the one row
§13.21 found clock-bound rather than memory-bound, and at 24.8 M nodes it is the
one row whose arena fits 12 GiB (8.9 GiB) — the table says it should fail on
time, and it did. `fock_gap_of_bounded_interaction` (12.2 GiB) and `Df_lyapCut`
(12.8 GiB) are the two rows the same table puts nearest the cap from above, and
both are recorded `over 12 GiB`. Neither was tuned to agree: the fit comes from
§13.19's two spot measurements and the nodes were counted from the artifacts
that failed.

**A shared AST would be far more than enough — and the text-level repetition is
not where it comes from.** Hash-consing sampled statements (every 17th `axiom`)
from each artifact gives the number of *distinct* subtrees:

| ratio distinct/total nodes | artifacts |
| --- | --- |
| 0.1–0.3% | `whiteningEquiv_left_inverse`, `hashimoto_multishift_selects_esa`, `apply_sum_of_diagonal`, `apply_sum_of_shift`, `commForm_square_comparison`, `symmetricOn_square_comparison`, `deficiencyTrivialAt_of_dense`, `fock_gap_of_bounded_interaction`, `reduceGenerator_isHermitian`, `sirk_error_bound_numericalRange_decay` |
| 0.3–0.6% | `sirk_error_bound_of_crouzeix`, `compress_isSelfAdjoint`, `Df_lyapCut`, `isPosCol_shiftCol_opCol_of_form_gap`, `trial_cubic_quartic_bounded_below_general`, `compress_sub_const` |

A hash-consed term keeps **1 node in 170–1 000** of what the current
representation allocates. At 385 B per *distinct* node the largest **measured**
artifact (`apply_sum_of_diagonal`, 91.0 M nodes at 0.2%) would hold ~182 000
nodes, ~70 MB — a hundredth of the 12 GiB it needs now. The shrink required is
3.4×, so interning does not merely cover it; it makes the question disappear,
and the top rows stop needing a bigger box at all.

That is worth separating from §13.19's dedup finding, which went the other way.
Deduplicating *statements* saves 14.7% of the text, and counting nodes per
statement confirms it: only **0.1–2.4%** of an artifact's nodes sit in repeated
statements (99.7% of `sirk_error_bound_of_crouzeix`'s 40.2 M nodes are in lines
that occur once). The saving is not in the statements; it is in the subterm
tree, where the same `tapp`/`tabs` spine appears again and again inside
different axioms. A fix aimed at repeated axiom *text* would therefore miss it,
and §13.19's conclusion that "what would move this class is the elaborator" is
now quantified: **385 B/node → ≤ 112 B/node**, or share the subtrees and get
~0.4–2 B/node, which is the same sentence as "stop allocating a tree per
statement".

### 13.23 What a shared arena actually costs, measured in mm0-rs

§13.22's "~0.4–2 B/node" was arithmetic: the measured distinct ratio times the
measured 385 B/node. This is the other half — a prototype that builds the two
representations and counts the bytes they hold, using mm0-rs's own parser
(`mm1_parser`) on the artifacts that failed. It lives at
[`data/lean4mm0/arena_proto.rs`](data/lean4mm0/arena_proto.rs), runs as
`cargo run --release --bin arena_proto -- <file.mm1> [stride]` in an mm0-rs
checkout, and its transcripts are in
[`data/lean4mm0/arena-probe.txt`](data/lean4mm0/arena-probe.txt).

A node here is a node of the **math expression**, which is where the text's
parentheses actually live. The lisp parser does not expand `$ … $`: a `Formula`
is a span, and the tree that grows during elaboration is the `QExpr` tree the
math parser builds per statement. So the prototype rebuilds those trees from the
same spans, in two shapes:

- **tree**: `span` + kind + `Box<[child]>` per node — the shape `QExpr` has
  (`IdentApp`/`App` carry a `Span`, a `TermId` and a boxed child slice);
- **arena**: a hash-consed node store keyed on kind plus child ids, with the
  children in one shared pool.

Both are measured by a counting global allocator (bytes requested, not
`size_of` arithmetic), on the two largest artifacts that survived on disk:

| artifact | text | formulas | tree nodes measured | tree B/node | distinct | arena B/distinct | arena B/node |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `apply_sum_of_diagonal` | 800.9 MB | 71 649 | 98 326 003 (half, stride 2) | 40 | 15 523 (0.02%) | 69 | 0.011 |
| `physForm_evol_self_le` | 86.1 MB | 59 135 | 14 758 422 (all) | 40 | 6 627 (0.04%) | 60 | 0.027 |

Two things follow, and the second one corrects §13.22.

**The shared arena is cheap by four orders of magnitude.** 0.011–0.027 B per
node occurrence, against 385 B — because the distinct ratio on math nodes is
0.02–0.04%, not the 0.1–0.6% the statement-level sample gave. The whole
`apply_sum_of_diagonal` formula set interns to 15 523 distinct nodes, 1.08 MB
for half the file. Interning is not a compromise here; it is free.

**The tree is not the 385 B.** At 40 B per tree node, and ~2.2 tree nodes per
parenthesis (each `(` opens one group, and every atom is a node too), the
QExpr-shaped representation is ~88 B per parenthesised node — about a quarter of
what the elaborator actually spends. The full `apply_sum_of_diagonal` set is
~197 M tree nodes ≈ 7.9 GB, which is a large share of a 12 GiB budget but not
all of it, and mm0-rs elaborates statement by statement, so it does not hold all
of them at once: its largest single formula is 2.8 M nodes, 112 MB. So sharing
the formula tree removes a real quarter and leaves the other three quarters
unexplained. §13.22's "385 B/node → ≤ 112 B/node" stands as the requirement; the
answer to *where the 112 B would come from* is now partly measured and partly
open.

The prototype's own bugs are worth one line, because both would have produced a
wrong conclusion quietly: counting only `SExpr` nodes misses every formula (the
lisp parse of the 800 MB artifact is 2.8 M nodes against 87.6 M parens inside
`$ … $`), and a tokenizer that advances one byte per node instead of one atom
inflated the tree by 6.4× — 40 B/node looks the same either way, but the *node
count* and therefore every total did not.

### 13.24 The mm0-rs work, ordered by how many rows it unblocks

§13.22 sized the requirement and §13.23 measured two of its parts. What is left
is a work list, and the ordering that matters is not "biggest win" but "how many
of the 20 memory-bound rows stop failing". Two of the 41 open rows do not appear
here at all: `trial_cubic_quartic_bounded_below_general` is clock-bound at
`mm0-rs` (§13.22), and the 19 `emit` rows are the emitter's arena (§13.21), a
different program.

The ladder below is §13.22's table inverted into a work list: at a per-node
cost of B bytes, the rows that fit are the ones whose need is at least B. The
counts are cumulative, and the last row is the whole class.

| # | change | cost reached | rows unblocked | nearest row it adds |
| ---: | --- | ---: | ---: | --- |
| 1 | Per-phase heap accounting in the elaborator (`--features memory` exists; nothing reports per phase) | — | 0 | §13.23: the formula tree is ~88 B of the 385 B/node, so 3/4 of the cost has no measurement yet |
| 2 | Hash-cons the formula tree (`QExpr`) | −88 | 0 (adds headroom) | §13.23: 0.011–0.027 B/occurrence at 0.02–0.04% distinct |
| 3 | Drop one word per node (385 → 380 B) | 380 | 1 | `fock_gap_of_bounded_interaction` |
| 4 | → 362 B | 362 | 2 | `Df_lyapCut` |
| 5 | → 343 B | 343 | 3 | `reduceGenerator_isHermitian` |
| 6 | → 342 B | 342 | 4 | `compress_sub_const` |
| 7 | → 320 B | 320 | 5 | `sirk_error_bound_of_crouzeix` |
| 8 | → 311 B | 311 | 6 | `deficiencyTrivialAt_of_dense` |
| 9 | → 306 B | 306 | 7 | `isPosCol_shiftCol_opCol_of_form_gap` |
| 10 | → 251 B | 251 | 8 | `compress_isSelfAdjoint` |
| 11 | → 244 B | 244 | 9 | `sirk_error_bound_numericalRange_decay` |
| 12 | → 227 B | 227 | 10 | `norm_physEvol_sub_sq_le` |
| 13 | → 208 B | 208 | 11 | `symmetricOn_square_comparison` |
| 14 | → 200 B | 200 | 13 | `whiteningEquiv_left_inverse` |
| 15 | → 189 B | 189 | 15 | `tendsto_physEvolCompletion_right` |
| 16 | → 157 B | 157 | 16 | `comm_map_id` |
| 17 | → 149 B | 149 | 18 | `apply_sum_of_shift` |
| 18 | → 142 B | 142 | 19 | `apply_sum_of_diagonal` |
| 19 | → 112 B (3.43×) | 112 | 20 | `essentiallySelfAdjointOn_add_bounded` |

The shape of that table is the finding: shaving buys rows one at a time all the
way down — 1.3% of the cost buys the first row, 3.43× is needed for the last —
and the only step that skips the queue is sharing, because sharing is the one
change whose cost per node is already measured at four orders below the budget.
So the ordering is not "shave bytes", it is:

1. **Measure the split** (§13.23 leaves 3/4 of 385 B unaccounted). Any of the
   later steps taken without it is a guess, and §13.19 already paid for one
   guessed cause (the 10 GiB cap looked like the corpus's limit for two rounds).
2. **Intern the formula tree.** Measured, cheap, and it must happen whatever the
   split says, because 88 B/node of it is text-shaped by construction.
3. **Only then** decide between sharing the elaborated structures and shaving
   the per-node layout. The ladder says shaving alone needs 3.43× to clear all
   20 rows and 1.01× to clear one; sharing is the only step that plausibly
   clears them all at once.

The emitter's side of this list is smaller and better understood: §13.21's trace
is measuring what grows there now, and the answer decides whether the 19 `emit`
rows are a memory fix or a representation fix.

### 13.25 The emitter's 10 GiB is accumulated obligation trees, built three times over

§13.24 ended on the question the 19 `emit` rows turn on: is the emitter's 10 GiB
an accumulation of nodes or a representation cost? `adjoint_aeval` was traced
from inside the emitter — a sampler thread appends a TSV row every ~5 s from the
emitter's own state, alongside `tracemalloc`'s totals, `mallinfo2`'s live/free
split and a node count walked over the pending obligation trees. Four readings
were wrong at the start, and each was retired by measuring rather than arguing.

**`exprs` is not a node count.** The column that looked like growth
(1 925 961 → 1 982 337) is the export's expression *index*, plus nodes
synthesised into `extra`; it is flat from t=80 s on. The export is indexed once
and never re-materialised.

**The proof string is not the consumer.** Proofs are assembled as nested
f-strings, so an O(n²) text build was the first hypothesis. Measured `proofb` —
the largest returned proof string — is **1.17 MB at 1.55 GB RSS**. Dead.

**The representation is not the consumer either.** The same loader and `Enc` on
the same declaration with no derivation at all reach **193 MB in 2.0 s**: 80 MB
for the index, 16.7 MB for the value's encoding, 73.1 MB for the encoder memo's
1 724 entries (`enc-probe.py`). Everything above 193 MB is the derivation.

**The terminal outcome is unchanged, and it is the clock that was never
binding.** The 10 GiB run ends at **8 111.9 s of emit** with no output, i.e.
`over 10 GiB` well inside the 21 600 s the row was given (§13.21).

**What the derivation holds.** `obnodes` counts the dicts in
`Deriver.oblig_tree`, the payload the obligation JSONL is written from at the
end: 544 438 at t=80 s, 1.26 M at t=419 s, 1.38 M at t=2 576 s — and flat for
the next 1 282 s. `to_tree` has no cache: it rebuilds `{"bvar":…}`,
`{"const":…}` and `{"app":[…]}` per obligation and the trees stay resident
until the file is written.

The split, one run at a 4 GiB cap (`uord` is glibc's `uordblks`, `free` its
`fordblks`, `mmap` `hblkhd`):

| t (s) | rss | peak | traced | uord | free | mmap | obnodes | obligations | msubst |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10.2 | 211 | 265 | 32 | 133 | 47 | 30 | 0 | 0 | 0 |
| 80.8 | 561 | 562 | 216 | 342 | 4 | 64 | 544 438 | 5 607 | 41 880 |
| 419.1 | 1 103 | 1 111 | 522 | 678 | 9 | 97 | 1 255 850 | 11 018 | 51 891 |
| 846.3 | 1 205 | 1 251 | 553 | 711 | 9 | 164 | 1 280 946 | 11 306 | 55 346 |
| 1 219.8 | 1 397 | 2 084 | 635 | 797 | 391 | 164 | 1 308 146 | 11 597 | 59 602 |
| 2 576.1 | 1 546 | 2 084 | 779 | 950 | 378 | 164 | 1 378 422 | 12 478 | 63 926 |
| 3 160.4 | 1 546 | 2 084 | 779 | 950 | 380 | 164 | 1 378 422 | 12 478 | 63 926 |
| 3 858.3 | 1 548 | 2 084 | 779 | 950 | 381 | 164 | 1 378 422 | 12 478 | 63 926 |

That table measures *composition*, not level, and it has to be read that way:
`tracemalloc` plus a walk of 1.4 M dicts every sample slows the emitter by
roughly an order of magnitude, so this run reaches 12 478 obligations at
t=2 576 s where the terminal run reached the same count at t≈60 s. Two things in
it still hold independent of the slowdown. The ratio `uord`/traced/RSS is stable,
so the shares below are usable. And `free` reaches **381 MB**: a quarter of this
run's RSS is arena the allocator holds but no longer uses, interleaved with live
blocks so `malloc_trim` cannot return it — a real but secondary term, not the
one that reaches the cap. (The last three rows are flat only because they all
fall inside one obligation: the obligation, lift and msubst counters are
identical across them.)

**The terminal run's own curve is the level measurement.** Its 795 samples,
sampled every 10 s with no `tracemalloc` in the process:

| t (s) | rss | obligations | msubst | kB of RSS per obligation |
| ---: | ---: | ---: | ---: | ---: |
| 502 | 1 374 | 24 996 | 90 161 | 55.0 |
| 1 004 | 1 434 | 39 911 | 92 147 | 35.9 |
| 1 506 | 1 750 | 55 068 | 97 098 | 31.8 |
| 2 008 | 1 841 | 70 962 | 99 099 | 25.9 |
| 2 500 | 2 090 | 85 849 | 105 468 | 24.3 |
| 3 505 | 2 278 | 117 327 | 110 284 | 19.4 |
| 4 509 | 2 634 | 152 465 | 119 519 | 17.3 |
| 5 004 | 3 285 | 170 484 | 181 665 | 19.3 |
| 6 006 | 4 304 | 204 511 | 229 828 | 21.0 |
| 7 002 | 5 268 | 237 168 | 252 698 | 22.2 |
| 7 503 | 5 710 | 252 556 | 289 621 | 22.6 |
| 8 020 | **10 013** | 409 586 | 470 584 | 24.4 |

Two regimes, and the ratio between them is the finding. RSS sits **flat for
minutes** while obligations keep arriving — 6 333→6 334 MB from t=7 824 to
7 944, over 3 612 new obligations — and then steps. The step that ends the run
is +3 679 MB in 60 s (t=7 960.7→8 019.6) while obligations go 265 948 → 409 586:
**143 638 obligations at 25.6 kB each**. Cumulative RSS per obligation is
19–24 kB from t=2 008 to the cap. Flat stretches are arena being reused; the
steps are new pages for retirement-age payload. Either way the level is set by
how many obligations have been accumulated, not by how deep the derivation is.

**Where the live heap goes** — snapshot at t=1 099.3 s (RSS 1 383 MB, 620 MB
traced), lines resolved against the revision that produced it:

| line | allocation | MB | objects | B/object |
| ---: | --- | ---: | ---: | ---: |
| 750 | `{"app": [fn, arg]}` in `to_tree` | 165.1 | 2 579 573 | 64 |
| 740 | `{"const": name}` in `to_tree` | 76.6 | 832 162 | 92 |
| 929 | `(tcons …)` type encoding | 70.1 | 189 | 371 kB |
| 1041 | axiom text | 69.5 | 188 | 370 kB |
| 1118 | per-obligation text | 61.6 | 573 | 107 kB |
| 738 | `{"bvar": n}` in `to_tree` | 42.9 | 466 603 | 92 |
| 119 | `(tapp …)` | 34.7 | 305 | 114 kB |
| 121 | `(tpi …)` | 25.4 | 830 | 31 kB |
| 862 | `subst0` app node | 15.5 | 168 814 | 92 |
| 1126 | `(tsubst …)` | 13.8 | 573 | 24 kB |

Structural copies are **284.6 MB in 3 878 338 dicts, 73.4 B per node**; the same
population as text is the ~270 MB of the four string lines, at 24–371 kB per
obligation rather than per node. So the emitter is not node-expensive: at 73 B
a retained node it is already **5.2× below `mm0-rs`'s 385 B/node** (§13.22). It
is *redundant*, in two measured ways. There are 3.0 structural dicts in the heap
for every one node `obnodes` finds in `oblig_tree` (3.88 M vs 1.31 M), so each
obligation's tree is materialised about three times — once for the text, once
into the stored tree, and once more in a representation that does not survive
the obligation's turn. And the population is
large per obligation: 3 878 338 dicts over 11 597 obligations is **334 nodes and
24.5 kB of tree per obligation** — which is the same 24.4 kB per obligation the
terminal run's cap divides out to (§13.21: 10 GiB at 8 111.9 s). Two independent
measurements, one at 1.4 GB and one at 10 GiB, give the same per-obligation
cost. **The emitter's 10 GiB *is* the accumulated obligation trees.**

That answers §13.24's closing question. The 19 `emit` rows are **not** a node
representation problem and not a proof-string problem; they are an accumulation
problem with a measurable redundancy factor, and the fix order follows from the
table rather than from taste:

1. **Cache `to_tree`.** Measured 3× redundancy over 284.6 MB at the 1.4 GB
   point; a cache keyed on the expression id would make it 1×.
2. **Stream the obligation JSONL.** `oblig_tree` exists only to be written
   once at the end, so writing each obligation as it is created removes the
   retained trees entirely instead of shrinking them.
3. **Only then** the arena and the allocator: 381 MB of `free` says the process
   is also holding pages it cannot return, but trimming cannot compact around
   live blocks, so this is the last lever and the smallest.

Steps 1 and 2 are independent: (1) divides the 24.5 kB per obligation by the
measured redundancy factor, (2) removes it from the resident set altogether by
writing each obligation out and dropping it. Neither needs a larger arena.
Both are implemented and measured in §13.26 (7.8× less RSS per obligation,
peak 2 084 → 1 164 MB).

The trace, both snapshots and `enc-probe.py` with its transcript are in
[`data/lean4mm0/`](data/lean4mm0/README.md).

### 13.26 Streaming the obligations is worth 7×, and the axiom text is next

Steps 1 and 2 of §13.25 are implemented in `scripts/lean-typing-proof` and
measured here.

*Streaming.* `Deriver` takes an `oblig_sink`; `emit_obligation()` writes
`json.dumps(obj, sort_keys=True)` and the object is never referenced again, so
`oblig_tree` holds nothing. `main()` opens the `.jsonl` before the derivation
(the target is known by then: the file is `{target}_typing_obligations.jsonl`)
and closes it after `check` returns. The old end-of-run `write_text("\n".join(…))`
also had to hold the whole serialised file as one string; that peak is gone too.

*Memo.* `to_tree` takes a `memo` keyed on the stripped expression id, and the
three sides of one obligation (`b`, `x`, `r`) share one memo. It is the caller's
memo, not the deriver's: a deriver-wide cache would trade duplicate dicts for an
equally large retained one.

**The output is byte-identical.** On
`_private.Init.Prelude.0.Nat.div_rec_lemma.match_1_1` (ChapterA3e, 20
substitution obligations) the old and new versions produce the same `.mm0`
(47 306 B), the same `.mm1` (48 359 B) and the same `.jsonl` (37 340 B), byte for
byte. The streamed 930-record file from the run below parses with zero bad lines.

**Measured on `adjoint_aeval`**, same command, 4 GiB address-space cap, 2 400 s
budget, trace on, no `tracemalloc`; both runs are directly comparable because
the derivation is deterministic (`msubst` reaches 90 161 at the same point in
both):

| obligations | before, RSS | after, RSS | saved |
| ---: | ---: | ---: | ---: |
| 24 867 | 1 374 | 895 | 479 |
| 49 805 | 1 459 | 928 | 531 |
| 85 034 | 1 949 | 1 055 | 894 |
| 100 025 | 2 110 | 1 104 | 1 006 |
| 115 842 | 2 277 | 1 145 | 1 132 |

Peak RSS 2 084 → **1 164 MB**. The marginal cost over the last third of each run
is the number that matters, because it is what a longer budget multiplies:
**24.8 kB per obligation before, 3.2 kB after** — 7.8× less.

**Two things the change did not do.**

First, the run ends at its 2 400 s budget with **210 MB of obligations on disk**
and `obnodes` at 0 for every row. That is the whole point of streaming: the
10 GiB run produced no artifact at all, and the same kill now leaves 930
complete records. The trade is that a budget-killed run leaves a *partial*
`.jsonl`, so a consumer must treat a truncated last line as "discard this file"
— `lean-net-cert` reads it line by line and stops there.

Second, the remaining growth has a different owner. At 116 874 obligations the
largest single accumulator is **axiom text at 444 MB, 39% of RSS** — the
`ax_subst_N` lines themselves, ~12 kB each early on, ~3 kB by the end. Those
bytes are in the `.mm0`/`.mm1` artifacts by design, so they can only be removed
by writing the artifacts incrementally too, which is the same streaming move one
level up. The obligation trees, by contrast, are now bounded by what actually
got written: 4 641 584 printed nodes over 930 records, 45.4 B of JSON per node
against the 73.4 B each node cost as a dict — streaming halves the byte cost of
the same structure on top of not retaining it.

**What this does not establish.** The 1 132 MB saving at 115 842 obligations is
measured as a total; splitting it into "no longer retained" and "no longer
rebuilt" is not. The retained share is *bounded* by the tree population —
4.64 M nodes at 73.4 B is 341 MB at this point — and the rest is build churn and
the arena it left behind, which is the same mechanism §13.25's `free` column
showed. Nor is the end of the run seen: extrapolating the last-third rate,
409 586 obligations would land near 2.1 GB, under the 4 GiB cap and far under
the 10 GiB that stopped the earlier run — so on this declaration the binding
constraint would move from memory back to the clock. That is arithmetic on a
measured rate, not a run that reached 21 600 s.

The two traces are
[`emit-trace-aeval-terminal.tsv`](data/lean4mm0/emit-trace-aeval-terminal.tsv)
(the 10 GiB run, before) and
[`emit-trace-aeval-stream.tsv`](data/lean4mm0/emit-trace-aeval-stream.tsv)
(after).

### 13.27 `adjoint_aeval` finishes: 1 519 MB at the point that used to stop it

§13.26 left one accumulator standing: the axiom text, 444 MB and 39% of RSS at
116 874 obligations, which is in the artifact by design. The artifact is where
it now goes, as it is built.

`Deriver.add_axiom()` writes each assumption to a spool file
(`{stem}_axioms.tmp`) instead of a list. The header that precedes the
assumptions is only known once the derivation returns (it counts the rules), so
the two artifacts are assembled afterwards — prefix, then the spool copied
through `shutil.copyfileobj`, then the derivation — and the spool is unlinked.
The bytes are again identical, not merely equivalent: on the ChapterA3e sample
`.mm0` (47 306 B), `.mm1` (48 359 B) and `.jsonl` (37 340 B) all match the
previous revision exactly.

Rules are counted rather than retained: `self.rules` was one pointer per applied
rule — **1 845 001** of them on this declaration — for a header summary that
needs the count and the order of first appearance.

**The full 21 600 s budget**, same command and declaration as §13.25's terminal
run, 10 GiB address-space cap, trace on:

| obligations | before, RSS | after, RSS |
| ---: | ---: | ---: |
| 99 879 | 2 110 | 582 |
| 200 176 | 4 233 | 775 |
| 314 803 | 6 850 | 1 016 |
| 409 586 | 10 013 | 1 519 |

Where the old run stopped: the before column ends at t=8 019.6 s with 10 013 MB
at 409 586 obligations, killed by the cap. **This run ends at t=5 752.4 s because
the declaration finished**, with peak RSS 1 662 MB — of 21 600 s available, so
the clock had 74% left. What it wrote: a `.mm0` of 1 297 596 934 B (1.21 GiB), a
`.mm1` of 1 351 567 314 B, and 2 139 obligation records totalling
1 290 539 598 B — about 3.8 GiB that used to be resident, or would have been
resident had the run lived that long. 410 137 assumptions (548 constant types,
2 139 substitution obligations) and 1 845 001 rule applications.

**Growth is no longer the story; the two remaining humps are.** From 39 322
obligations at t=626 s (539 MB) to 409 589 at t=5 747 s (1 519 MB) the RSS rises
~2.4 kB per obligation, and the shape is not a staircase: 557 MB at t=1 242 s and
582 MB at t=1 890 s are within noise of each other, because the text leaves the
process as it is made. The one real step is at the end — 920 MB at t=5 676 s to
1 519 MB 72 s later — where the proof string itself is built and wrapped
(`proofb` 53 970 316 B) and both artifacts are copied out.

**The other 18 `emit` rows.** Each was re-run on its own under the budget its
census row records (900 s and 10 GiB for seventeen of them, 5 400 s for
`EsaClosure`), one at a time, artifacts deleted after each row was measured:

| declaration | budget | elapsed | peak | outcome |
| --- | ---: | ---: | ---: | --- |
| `FockPairPerturbation.abs_re_inner_pairVec_le` | 900 s | 189 s | 1 159 MB | emitted 1.04 GiB |
| `EsaClosure.selfAdjointExtension_eq_adjoint` | 5 400 s | 1 158 s | 3 154 MB | emitted 2.73 GiB |
| `SmFarisLavine.CoreData.esa_core` | 900 s | 558 s | 3 105 MB | emitted 2.50 GiB |
| `FullQuadratic.fqOp.eq_1` | 900 s | 56 s | 832 MB | emitted 0.87 GiB |
| `QgOuterFock.qgSectorHam.eq_1` | 900 s | 98 s | 1 319 MB | emitted 1.19 GiB |
| `YmOuterFockFL.abs_levi_le_one` | 900 s | 61 s | 1 506 MB | emitted 0.76 GiB |
| `SmComparisonEsa.equiv_pgLp` | 900 s | 301 s | 3 513 MB | emitted 4.06 GiB |
| `YangMillsHermite.CoreRep._sizeOf_1` | 900 s | 900 s | 8 793 MB | timeout |
| `QgAssembledFlatTransfer.deficiencyTrivialAt_total_of_flat` | 900 s | 853 s | 9 993 MB | `MemoryError` |
| `YmAbelianFock.coreRep_op_add` | 900 s | 901 s | 8 665 MB | timeout |
| `NsOuterFock.nsOuterFock_farisLavine_timeIndependent_singleTime` | 900 s | 167 s | 9 962 MB | `MemoryError` |
| `SirkPerSystem.diagKR_sirk_crouzeix_domain` | 900 s | 900 s | 3 376 MB | timeout |
| `SmHamiltonian.smField.eq_1` | 900 s | 96 s | 1 240 MB | emitted 1.28 GiB |
| `SirkTruncation.transfer_defect_le_of_leakage` | 900 s | 329 s | 2 294 MB | emitted 1.93 GiB |
| `KatoRellich.dense_range_add_relBounded` | 900 s | 901 s | 3 721 MB | timeout |
| `FockFieldPerturbation.abs_re_inner_fieldVec_le` | 900 s | 182 s | 862 MB | emitted 0.83 GiB |
| `ChapterH7.compress_isSelfAdjoint` | 900 s | 802 s | 1 499 MB | emitted 1.10 GiB |
| `FockCubicQuarticStability.cubic_form_eq` | 900 s | 435 s | 1 355 MB | emitted 1.38 GiB |

Fourteen of nineteen emit, thirteen of them inside their old 900 s clock
(`equiv_pgLp` produces 4.06 GiB in 301 s). The bound moved, it did not vanish:

- **Four rows now spend the whole budget under the cap and do not finish.**
  Their peak RSS is 3.4–8.8 GB, so the 10 GiB cap was masking unfinished
  derivations rather than a leak; at 900 s the clock, not memory, ends them.
  Whether they need 2 000 s or 20 000 s is not measured here.
- **Two rows still die at ~10 GiB, but somewhere new.** Both exit with
  `MemoryError` from `emit_obligation`, one at t=167 s and one at t=853 s, in the
  f-string that builds the assumption line and in the `json.dumps` of the
  obligation record. That is one obligation's tree plus its serialization — the
  retained state is gone, and what is left is the size of a single obligation.
  Streaming the record per node instead of building one string would be the next
  thing to try; it is not measured.

**What is not established.** All nineteen are `emit` measurements. None of them
has been through `mm0-rs`, `mm0-c` or the self-check — the census rows stopped at
`emit` and still do — so "the artifact is judged" is open for every one of them,
and a 4.06 GiB `.mm0` is a far larger input to those stages than anything they
have been given. A row that emits is not a closed row.

The full-budget trace is
[`emit-trace-aeval-full.tsv`](data/lean4mm0/emit-trace-aeval-full.tsv), the run's
own report is
[`emit-run-aeval-full.log`](data/lean4mm0/emit-run-aeval-full.log), and the row
table is [`reemit.tsv`](data/lean4mm0/reemit.tsv).

### 13.28 Three copies out of the assumption path; the wall moves into the encoder

§13.27 ended with two rows dying inside `emit_obligation` and described the next
step: stream each obligation's record per node instead of building one JSON
string. That is done, and this section reports what it bought and what it did
not.

**Three copies removed, all of them in the per-obligation path.**

- The obligation record is written **node by node**. `Deriver.emit_obligation`
  used to hand a dict tree to `json.dumps`, which built the whole record as one
  string beside the tree it encoded; now `tree_json` walks the expression graph
  and writes each node as it reaches it — `{"bvar": 3}`, `{"const": ["x", []]}`,
  `{"app": [` … `]}` — and a module-level `_json_write_str` escapes long strings
  in 64 KiB chunks (a chunk edge is moved off a high surrogate, so no pair is
  split), so the two term fields never exist as one string either. Key order and
  separators are `sort_keys=True` and the defaults: `b, id, kind, lhs, r, rhs,
  x`, `", "` and `": "`.
- The assumption line is written in **pieces**. On a β-reduction the line is
  `tdefeq (tsubst {b} {x}) {r}` — three term texts, and joining them into a
  fourth string was the copy that failed at 10 GiB. `add_axiom(*chunks)` writes
  the pieces to the spool in order and then a newline; the retain path still
  joins once, because the in-process callers have the memory.
- The reduct is encoded **once**. The axiom line and the `rhs` field of the
  obligation both need `enc.enc(strip(res))`; the call site computed it twice
  before, holding two multi-GB copies.

**The artifacts are byte-identical, not merely equivalent.** On the ChapterA3e
sample (`.mm0` 47 306 B, `.mm1` 48 359 B, `.jsonl` 37 340 B) and on a
932 584 058 B `FullQuadratic.fqOp.eq_1` artifact (63 MB of obligations), every
file `cmp`s equal to the previous revision's.

**The two `MemoryError` rows, re-run at 1 200 s and 10 GiB.** One still dies, one
does not:

| declaration | before | after |
| --- | --- | --- |
| `NsOuterFock.…singleTime` | `MemoryError` at 167 s, 9 962 MB, in the assumption f-string | `MemoryError` at 277 s, 9 988 MB, in **`Enc._enc`** |
| `QgAssembledFlatTransfer.deficiencyTrivialAt_total_of_flat` | `MemoryError` at 853 s, 9 993 MB, in `json.dumps` of the record | **timeout at 1 201 s**, 9 789 MB — no `MemoryError` |

So the record streaming and the axiom chunking did what they were for: the row
that died in serialization now runs out its clock instead. The other row's wall
is not in the obligation path at all — it is the **term text**: `Enc._enc` builds
`(tapp …)` by recursing into `self.enc(fn)` and `self.enc(arg)` and formats the
results into a new string, so one term is a string the size of its whole tree,
and this declaration's is larger than the memory left after everything else.
That is the next wall, and it is a different change (encoding into a spool,
not into a string); it is not attempted here.

**Where that row's bytes are, measured rather than inferred.** The same row was
re-run with `LTP_TRACE_SNAP=120` (a `tracemalloc` snapshot at t≥120 s, 5-deep
tracebacks). At t=120.7 s RSS is 6 859 MB, peak 7 698 MB, and traced Python
memory is 1 018.8 MB — so four fifths of it is *not* Python objects. Of the
traced part, **1 067.8 MB sits in 20 allocations on one line**, `Enc._enc`'s
`f"(tapp {self.enc(fn)} {self.enc(arg)})"` (line 120): twenty live term strings
of roughly 53 MB each. The export index that dominates the rest is
**8 078 904 expressions** — this chapter's export is simply huge, and the lazy
index is built before the derivation starts. So the row is over the cap for two
independent reasons: an 8 M-expression index (~5.8 GB, not in the traced part)
and a handful of 53 MB term strings on top of it. A streamed encoder would
remove the second, not the first. The snapshot is
[`emit-snapshot-ns-tm120.txt`](data/lean4mm0/emit-snapshot-ns-tm120.txt) (the
`tracemalloc` run itself was cut short by the harness after 787 s, so the row's
outcome is the one in the table above, measured without `tracemalloc`).

**The four 900 s timeouts, given 5 400 s.** Three of them do not need a bigger
clock at all — they need less memory, and the old 900 s timeout was reporting a
clock bound for a memory wall:

| declaration | new clock | outcome | peak |
| --- | ---: | --- | ---: |
| `YangMillsHermite.CoreRep._sizeOf_1` | 5 400 s | `MemoryError` at t=3 618 s | 9 837 MB |
| `YmAbelianFock.coreRep_op_add` | 5 400 s | `MemoryError` at t=24 447 s | 10 111 MB |
| `SirkPerSystem.diagKR_sirk_crouzeix_domain` | 5 400 s | `MemoryError` at t=3 277 s | 9 989 MB |
| `KatoRellich.dense_range_add_relBounded` | 5 400 s | **still unfinished at t=5 401 s** | 7 845 MB |

`dense_range_add_relBounded` is the one genuinely clock-bound row: RSS climbs
steadily (4 668 MB at t=2 000 s with 229 051 obligations, 6 134 MB at 438 541,
7 768 MB at 522 000 at t=5 005 s) and it was killed with memory still 2.4 GB
under the cap. How much time it needs is not measured; a 5 400 s clock is not
enough.

**One caveat on `coreRep_op_add`, reported as measured.** Its row asked for a
5 400 s clock and the row ran 24 447 s before the allocator gave out, so the
clock did not bound it. `timeout` does kill this script when tried on its own
(rc=124 on a 1 s clock applied to a 72 s row), and nothing in the emitter
installs a signal handler, so the cause is in the harness and not in what is
being measured; the row's *outcome* — 2 222 090 obligations, `MemoryError` at
10 111 MB — stands either way.

**`mm0-rs` on the 1.21 GiB artifact: it does not compile within 10 GiB.** Two
runs, because the first was the wrong command:

- `mm0-rs compile adjoint_aeval_typing.mm1` **as emitted** fails in 9 s with
  `error: sort not found` on `term t_lev0: nat;` (line 10). That is not a defect
  of the artifact: the emitter writes a *fragment*, and `scripts/lean-proof-scan`
  prepends the two theories (`docs/cic.mm0`, `docs/cic_typing.mm0`, minus their
  `import` lines) before any stage sees it. Fed the bare file, `mm0-rs` has no
  sorts at all and rejects the first declaration.
- With the theory prepended (1 351 582 571 B, 14 199 B of theory), `mm0-rs`
  starts elaborating and **aborts after ~190 s** with `memory allocation of 112
  bytes failed` (SIGABRT), peak RSS 10 457 MB, no `.mmb` written. So the answer to
  "where does it stop" is: inside `elab`, at the 10 GiB cap, before the proof is
  checked. Whether a larger cap would finish is not measured.

**What is not established.** The 19 `emit` rows are still emit-only measurements.
`mm0-rs` has now been given one artifact — the largest `emit` row there is, 410 137
assumptions — and it does not fit in 10 GiB, so nothing in that table has been
*judged* by a proof checker. The four clock rows are still four, and one of them
(`dense_range_add_relBounded`) has no measured finishing time. The `nsOuterFock`
row needs the term encoder to stream, which is not done.

The measurements of this round are
[`round3.tsv`](data/lean4mm0/round3.tsv).

### 13.29 The encoder streams its term text; the copies were per level, not per term

§13.28 left one row unfinished in `Enc._enc` and named the line: the
`f"(tapp {self.enc(fn)} {self.enc(arg)})"` f-string. That f-string builds a
*finished string at every level of the spine*, so while the outermost term is
being built each level's string is still alive — on
`nsOuterFock…singleTime` the `tracemalloc` snapshot showed twenty of them, about
53 MB each (§13.28). The fix is not to spool the term but to never build the
intermediate strings: `_enc(eid, out)` now **appends tokens** to one list in emit
order, and `enc(eid)` joins that list once at the top. The token sequence is
unchanged, so the bytes are unchanged by construction.

One thing had to be kept, and the first attempt did not: `enc` used to memoise
*every* child encoding within a 64 MB budget, which is what keeps shared subtrees
from being re-encoded. Appending to a list dropped that, and the effect of
dropping it is not subtle — the row that takes 200 s ran 12 minutes without
finishing before the run was killed. So `_enc` now memoises the **small**
encodings (≤ 64 tokens, joined and cached, which covers the shared types and
short spines the budget was actually holding) and deliberately leaves multi-
megabyte terms streamed, which is the point of the change.

**Byte identity, re-measured, not assumed:**

| artifact | bytes | `cmp` |
| --- | ---: | --- |
| `ChapterSirkMultiShift.multiShiftSeq_succ` `.mm0` / `.mm1` / `.jsonl` | 1 012 315 / 1 074 760 / 893 654 | equal |
| `FockPairPerturbation.abs_re_inner_pairVec_le` `.mm0` / `.mm1` / `.jsonl` | 1 041 771 375 / 1 075 343 397 / 1 012 915 095 | equal |

The 1.04 GiB row is the same one §13.27 timed at 189 s, so it doubles as the
speed check: **200.4 s / 1 646 732 kB peak before, 187.6 s / 1 599 224 kB after**
(both runs on this host with the six-hour `dense_range` run of §13.30 in flight,
so the two numbers share their contention).

**What this does not fix.** §13.28 measured where the `nsOuterFock` row's bytes
actually are: about 1.1 GB in those live term strings, and ~5.8 GB in the export
index of 8 078 904 expressions, which is built before the derivation starts.
Removing the strings removes the smaller half. Whether the row now fits under
10 GiB is a measurement this change has made possible, not one it has produced;
it is recorded as §13.30 when the run comes back.

### 13.30 The statement was 3.9 GB before the derivation began

§13.29 ended with the encoder streaming and the `nsOuterFock` row untested. It
was tested, and it failed sooner: `MemoryError` at **t=30.5 s, 8 510 MB**, in
`enc`'s `"".join(parts)`. The instrumented run names the number that decided
everything:

```
ENC-MEMORY eid=8130165 parts=67574067 peak_mb=9391
```

Sixty-seven and a half million tokens for *one* term. Appending tokens removed
the per-level strings but made each token its own Python string, ~57 B of header
and pointer apiece: **~3.8 GB of objects for a few hundred MB of text**. So the
encoder change of §13.29 is necessary and not sufficient, and the fix is at the
level below it: `EncBuf` now coalesces tokens into 64 KiB chunks, and `_enc`
re-encodes a subtree into a buffer of its own when it is memoised instead of
splicing tokens out of the parent's half-built chunk list.

That reached t=50 s. `LTP_STATS` then answered where the rest of the baseline
was, and the answer is not the derivation at all:

```
[stats] export indexed: peak 215 MB
[stats] type encoded (1943238865 B): peak 3986 MB
[stats] value encoded (1943238432 B): peak 5840 MB
```

**The type text is 1.94 GB and the value text is 1.94 GB**, both encoded before
the derivation starts and both then retained, because the statement line `theorem …: $ tty tnil <value> <type> $` is built with an
f-string, and that one f-string was kept twice, once in the `.mm0` tail and once
in the `.mm1` tail. Three copies of 1.94 GB, held from startup: that is the
whole 10 GiB budget, and the derivation's own growth is what actually killed
each run.

The fix is the spool the row needed all along, applied where the bytes are:

- `Enc.spool(eid, path)` writes an encoding straight to a file, so the type and
  value texts exist on disk and never in memory.
- `Enc.write(eid, sink)` and `Enc.head(eid, n)` let a line that is made of
  several term texts be written in pieces — the largest substitution axiom on
  this row is **2 244 970 499 B**, three term texts joined, and all three were
  strings before this.
- The statement is written as pieces (head, term, space, type, `$`) into both
  artifacts instead of being a string that both tails embed.
- A closed value is stated by its own text, so the stripped body is no longer
  encoded when it is not the statement's term: 740 MB of encoding that no line
  of this row ever read.

**Text equality had to survive the streaming.** The substitution memo was keyed
by `(b_text, x_text)`. Keying it by `(b_eid, x_eid)` is cheaper and *wrong*: two
distinct ids can encode to the same text, and the difference showed up as
143 substitution axioms against 141 for the same declaration. The key is now the
sha256 of each streamed text (`Enc.digest`), which has the equality the strings
had and holds 32 B per expression.

**Byte identity, `cmp` against the committed emitter, on the row that exercises
substitution axioms and both artifacts:**

| artifact | bytes | `cmp` |
| --- | ---: | --- |
| `ChapterSirkMultiShift.multiShiftSeq_succ` `.mm0` / `.mm1` / `.jsonl` | 1 012 315 / 1 074 760 / 893 654 | equal |

**The row, measured at every stage** (`LTP_TRACE`, 10 GiB cap, 1 200 s clock,
one run at a time; [`round4.tsv`](data/lean4mm0/round4.tsv)):

| stage | outcome | at | peak |
| --- | --- | ---: | ---: |
| §13.29 encoder (token list) | `MemoryError` in `join`, 67.5 M tokens | 31 s | 8 798 MB |
| + chunked buffer | `MemoryError` writing an axiom; 3.9 GB of statements resident | 50 s | 9 545 MB |
| + statement spooled | `MemoryError`; largest axiom line 2.24 GB as strings | 970 s | 9 749 MB |
| + substitution lines streamed | **runs out its clock**, 9 262 axioms · 44 816 rules, 2 189 MB resident | 1 201 s | **3 985 MB** |

The row now sits at 2.2 GB for the whole derivation, with the 10 GiB cap never
approached, and it does not finish within 1 200 s — which is a different problem
from the one it had, and the one a longer clock tests.

**The 2-hour run found the last joined string.** It died at t=1 673.7 s with
3 722 MB resident and a `MemoryError` in `add_axiom`, not in the encoder: six
axiom sites (`ax_field`, `ax_const` for a constant and for a literal,
`ax_leaf`, `ax_type`, and `ax_deq`) still built their line by putting two full
term texts into one f-string. At that point the two texts were large enough that
the single allocation for their join, with the copies the f-string makes, was
about 4.5 GB — the cap was 7 GB away and the allocation still did not fit. All
six now hand `add_axiom` pieces, so no axiom line on this row is a string:
the largest is **8 254 713 455 B** and it streams.

Byte identity was re-checked after this change on both rows already in the table
and on a third that exercises the converted sites heavily —
`FockPairPerturbation.abs_re_inner_pairVec_le`, `.mm0` 1 041 771 375 B /
`.mm1` 1 075 343 397 B / `.jsonl` 1 012 915 095 B — every file `cmp`-equal to
the previous emitter's output.

**With pieces everywhere, the row runs out a 7 200 s clock instead of dying:**
2 082 MB resident at the end (peak 3 985 MB, which is the startup of the export
index, not the derivation), **125 408 rules · 24 388 assumptions · 24 035
obligations**, 8.1 GB of artifacts on disk. It is not close to finishing at two
hours: past t≈3 170 s the derivation is deep in a subtree where it adds a
handful of rules a minute, so the honest statement is that this row's *memory*
problem is solved (2.1 GB under a 10 GiB cap, from a row that used to die in the
first 31 s) and its *time* problem is now visible for the first time, at a scale
the two-hour clock does not bound.

**`dense_range_add_relBounded` does not need a clock, it needs memory.** §13.28
left it unfinished at its 5 400 s clock (7 845 MB, 522 000 obligations), which
left open whether it was slow or merely outlived its clock. With a 21 600 s
clock it dies anyway — `MemoryError` at **t=5 916.1 s, 10 107 MB**, in
`add_axiom`, with 2 966 164 expressions and **609 298 obligations** written. Six
times the clock changed the outcome not at all: that row's cost is per-obligation
retention, and it reaches the cap before any clock in that range would stop it.

### 13.31 `dense_range_add_relBounded` finishes in 307 s: the context was rebuilt at every leaf

The last paragraph of §13.30 is wrong, and the trace rows that contradict it were
already in the file. At the 10 GiB cap `dense` held **177 MB** in the deriver's
own containers (`accb`), its trimmed RSS was within 17 MB of its RSS, and
`axmax` had not moved for hours: nothing was retained. The row was *slow*, and
the 21 600 s clock was measuring the wrong thing about it.

The cost is one function. Every assumption line that mentions the context —
`ax_const`, `ax_type`, `ax_deq`, `ax_leaf`, the substitution lines — calls
`ctx_str(env)`, which writes one `tcons` around each binder, so a context of *n*
entries is O(n²) characters. A typing derivation stands in a context and walks
every leaf beneath it, so each leaf asks for the same context again; on
`dense`'s sixteen binders the run makes **648 307 lookups for 163 distinct
contexts**, 648 144 of them hits, 48 entries hashed per lookup. The text is now
memoised by the environment itself — a tuple of expression ids, which is already
immutable and already shared — and the memo returns the very string the rebuild
produced, so no output byte changes.

| | before (§13.30) | after |
| --- | --- | --- |
| outcome | `MemoryError` | **finishes** |
| wall clock | 5 916.1 s to the cap | **307.6 s** |
| peak RSS | 10 107 MB (cap) | **2 007 MB** (cap 8 GiB) |
| obligations | 609 298 written | 619 976 written |
| rules · assumptions | — (killed at 2 966 164 expressions) | 2 708 694 · 624 425 |

The artifacts are the ones that row always wanted: `.mm0` 13 396 035 927 B,
`.mm1` 13 623 937 462 B, `.jsonl` 7 546 051 022 B. The last obligation line is
`ax_subst_9696` (538 kB, the exact seven keys `sort_keys` orders), which matches
the 9 697 substitution axioms in the report — the streamed file is complete, not
truncated at the clock.

**Byte identity, on the largest row both emitters finish.** The memo returns the
string the rebuild produced, so the artifacts of a memoised run must be
the committed emitter's byte for byte, and on
`FockPairPerturbation.abs_re_inner_pairVec_le` they are:

| artifact | bytes | `cmp` |
| --- | ---: | --- |
| `.mm0` | 1 041 771 375 | equal |
| `.mm1` | 1 075 343 397 | equal |
| `.jsonl` | 1 012 915 095 | equal |

Same row, same machine, same hour: **73 s with the memo against 258 s
without** — 3.5× on a term of a gigabyte, with the `.mm0` unchanged.
`multiShiftSeq_succ` (§13.30) stays `cmp`-equal as well.

**What the memo costs where it does not pay.** On `nsOuterFock…singleTime` the
contexts are long and the reuse is small: 7 521 lookups, 7 451 hits, 14 entries
hashed per lookup. Measured against the committed emitter on the same row, the
same work takes **334.2 s** (committed) and **335.7 s** (memoised) — the hit path
is cheaper than the rebuild and the miss path is a tuple copy, so the memo is
neutral there rather than harmful. Its retention is 190 MB of context text in
163 strings at `dense`'s peak, inside an 8 GiB cap.

**Three instruments, all env-gated, none of them touching an artifact byte:**

- `LTP_OBTRACE=<path>` writes one line per assumption — `idx`, the seconds
  since the previous one (`gap`), the seconds it took to write (`took`), its
  bytes, and the term the emitter was standing in. This is the instrument that
  separated "the emitter is slow" into "its texts are slow" and "the walk to
  the next text is slow" (below).
- `LTP_STACK=<n>` dumps every thread's stack into `$LTP_TRACE.stack` on every
  n-th trace sample, from the tracing thread itself. A `faulthandler` watchdog
  armed to dump on a timer wrote its first dump straight into the process's
  death — a run vanished at exactly t=120 s, the moment of its first dump — so
  the dump now happens on the thread that is already awake.
- `LTP_CENSUS=1` prints the byte split (export parse table, synthetic nodes,
  encoding memo, context memo, obligation list, memo dicts, const/beta/leaf
  axioms, largest proof, peak RSS) at the end of a run and on a `MemoryError`.

The trace grew `ctxby`, `ctxn`, `ctxcall`, `ctxhit` and `ctxscan` for this
section; every earlier column is unchanged.

#### Where the `nsOuterFock…singleTime` row's time actually goes

§13.30 ended this row at "a handful of rules a minute" and left the cause open.
`LTP_OBTRACE` splits every second of it into two numbers, and the split is not
the one the artifact sizes suggest. Over the 3-hour run's 24 383 assumptions:

| | seconds | share |
| --- | ---: | ---: |
| writing the assumption lines (`took`), 47.8 GB of text | 570 | 12.5 % |
| walking from one assumption to the next (`gap`) | 3 916 | 87.5 % |
| startup (export index, 1.94 GB + 1.94 GB statement spools) | ~640 | rest |

The 38 GB of axiom text §13.30 saw accreting in the tail is written at 60 MB/s
when it is written at all; what takes the minutes is the `infer` that precedes
it. And the gaps are extremely concentrated: **eleven** gaps exceed 200 s and
they sum to 6 324 s of the 8 282 s run — 76 % of the wall clock is eleven
single calls.

| assumption | `gap` s | `took` s | bytes | what it is |
| ---: | ---: | ---: | ---: | --- |
| 9 280 | 1 134 | 0.0 | 2 268 | one `infer` over a shared subtree, output two kilobytes |
| 9 279 | 429 | 85.4 | 5 798 976 831 | the gap is 5× the write of a 5.8 GB line |
| 24 380 | 1 908 | 13.1 | 1 799 569 526 | the longest single call of the run, 32 minutes |
| 24 382 | 523 | 71.8 | 3 857 649 407 | 9 minutes of walk, then 3.9 GB written |
| 24 379 | 81 | 147.1 | 8 254 713 455 | the largest line, 8.25 GB |

The stack samples agree with the split rather than the intuition: in the flat
regions they land in `Deriver.infer`/`_check` recursion, and in the writing
ones in `tree_json` → `Enc._enc_tokens`, never in a container or a memo.

**Can it finish?** Memory is not the limit and never was: RSS sits at
**2 250 MB** with the cap at 10 GiB, and `axmax` freezes at 8 254 713 455 B after
t=2 700 s. The two long runs agreed to within 7 rules and 5 obligations at
**125 408 rules · 24 035 obligations** (`ns-long2` reaches the rule count at
t=6 965 s, this run was short when it was stopped by hand at t=8 282 s, short of
its 3-hour clock) — but §13.32 measures what that agreement actually was: not a
terminal state the walk converges on, but two runs stopped at comparable elapsed
times. A 14 400 s run passed 125 408 and was still draining at roughly one rule
per 400 s when its clock killed it. What it cannot do is finish inside a clock that has
been tried so far, and the reason is now named: a handful of individual `infer`
calls of 300–1 900 s each, which emit kilobytes apiece. The row's price is
~48 GB of axiom text and a **124 GB** obligation file, and its wall clock is
three to four hours on this host — twice what §13.30 assumed, and *time on
repeated inference*, not memory, not text. The 14 400 s run in §13.32 settles
that estimate in the other direction: the first three hours buy 125 417 of the
rules at a rate that keeps falling.

What that leaves, in order: (1) the walk itself — `infer` is re-entered under
the same context for the same expression across those long gaps, and the `ctx`
memo's key (the environment tuple) is already the right key for a per-`(eid,
ctx)` result memo; (2) the row's clock, which should be **14 400 s** once (1)
lands — raising it before that just buys another unfinished run, which is what
§13.30's 7 200 s and this section's 10 800 s both measured; (3) the 124 GB
obligation file, which no consumer of this row needs in one piece.

### 13.32 A readable obligation stream, and a `check` result memo that pays only where it is measured to

Two changes, one to what the emitter writes and one to how much it walks. The
first is a format addition with an exact equality to the old artifact; the second
is a memo whose safety condition took one wrong attempt to find.

#### The 124 GB obligation file, in bounded parts

`_obligations.jsonl` was already written streaming — the writer never holds one —
but the reader is the side that cannot cope. On `nsOuterFock…singleTime` it is
124 GB, so it cannot be opened, grepped, transferred, or indexed by a consumer
that wants obligation 17 000 near the end.

`LTP_OBLIG_CHUNK=<bytes>` rolls the stream into `part-NNN.jsonl` files, always on
a line boundary, and adds two small files beside them:

- `_obligations.manifest.json` — the part list with each part's byte size, line
  count, and first/last obligation id, plus the total.
- `_obligations.index.jsonl` — one line per obligation: `id`, `part`, `off`,
  `len`. For a row this size that is a few megabytes, and it is what turns "scan
  90 GB" into one `seek`.

The line format is untouched, so the parts are not a new encoding — they are the
old file, cut. Measured on `multiShiftSeq_succ` at a 200 kB limit: four parts,
`cat *.part-*.jsonl | cmp` equal to the single-file artifact byte for byte, 141
manifest lines and index entries matching, and 21 sampled index records read back
by `seek`+`read` parse and carry the id the index promised.

A final part that rolling leaves empty is removed rather than published. Unset,
the emitter writes the historical single file exactly as before, which is why
every earlier artifact in this document still `cmp`s.

That first version rolled only at record boundaries, which made the bound the
part's limit plus the whole certificate — 25 GB on the ns row. The sections
below measure the fix (a part now closes mid-certificate) and the run that
motivated both.

#### The `check` memo, and the header it broke

The proposal §13.31 left was a memo keyed by `(eid, expected type, context)`,
which is the same environment tuple the context memo already uses. The hazard is
not the key, it is the *side effects*: `check` allocates axiom names in call
order, so a memo that skips a call would renumber every axiom after it.

So only an **axiom-free** result is stored — one that emitted neither an axiom nor
an obligation. Such a call consumed no name, and replaying its string is
indistinguishable from recomputing it… except for one thing the first attempt
missed: the rule counters. The `.mm0` header prints `-- Rules applied : …` in
first-appearance order, so skipping 60 000 `ty_var` applications changed the
artifact:

```
< -- Rules applied : 1891430 (const type ×592727, …, ty_var ×71, …)
> -- Rules applied : 1929299 (const type ×620796, …, ty_var ×8974, …)
```

The two artifacts diverge at line 6, in that header. Each entry therefore keeps
the exact **sequence** of
rule names its call applied, and a hit replays it through `_apply_rules` — counts,
first-appearance order, and the enclosing call's own recording. With the replay,
on `FockPairPerturbation.abs_re_inner_pairVec_le` (833 184 lookups, 36 075 hits,
384 results kept in 11 583 B of proof text):

| artifact | bytes | `cmp` against the committed emitter |
| --- | ---: | --- |
| `.mm0` | 1 041 771 375 | equal |
| `.mm1` | 1 075 343 397 | equal |
| `.jsonl` | 1 012 915 095 | equal |

And the timing is neutral on that row: **73.2 s with the memo, 70.9 s without**
— inside the run-to-run spread, because the 4.3 % of lookups that hit are tiny
proof strings (a third run, under the trace instruments, took 75.3 s at a 520 MB
peak).

#### The 14 400 s run: the row does not complete

`nsOuterFock…singleTime` was then run with both changes, a 14 400 s clock,
`LTP_CHK_MEMO=1`, `LTP_OBLIG_CHUNK=2147483648`, and the trace and census
instruments. It was killed by its clock with **no artifact finished**:

| at the kill | value |
| --- | ---: |
| active wall clock | 14 305 s (28 298 s of host suspend aside) |
| rules · assumptions · obligations | 125 417 · 24 394 · 24 041 |
| axiom text spooled | 76 673 521 917 B (76.7 GB) |
| obligation stream written | 199 715 045 782 B (199.7 GB), 21 parts |
| peak RSS | 3 992 MB (cap 10 GiB) |
| `.mm0` / `.mm1` | none — never reached the write phase |

The clock accounting is worth stating because the trace does not show it: the
host suspended for 28 298 s mid-run, `time.monotonic` counts that and
`timeout`'s `ITIMER_REAL` does not, so the emitter outlived its nominal clock by
exactly the suspend and was killed at t=42 603.8 of trace time = 14 305 s of
active time (cross-checked against 10 913 s of CPU over 39 213 s elapsed).

**What §13.31 got wrong.** Its "endpoint" of 125 408 rules · 24 035 obligations
is not terminal. This run passed it at t=38 895 and was still producing when it
died: 125 408 → 125 417 rules in the last 3 100 s, three of them in the last
1 300 s. The drain rate at the end is ~1 rule per 400 s, and neither the
assumption count nor the obligation count is closing either. Two runs agreeing to
within 7 rules was two runs stopped at comparable elapsed time, not convergence.

**What the memo did, on the row it was written for.** 51 631 lookups, **17 493
hits (33.9 %)**, and **5 481 B of proof text replayed** over 14 305 s. A hit rate
of a third sounds like a win and is not one: the walk reliably re-checks cheap
terms like the bound variable of a spine, and the minutes are spent inside single
`infer` calls building certificates of tens of gigabytes, which the memo cannot
touch because they emit obligations and are therefore never stored. At comparable
elapsed time there is no difference from §13.31's run either (this one had 125 395
rules at t=6 808 s; `ns-long2` reached 125 408 at t=6 965 s). So `LTP_CHK_MEMO` ships
**off by default**: byte-neutral, measured neutral, and 512 MB of ceiling not
paid for.

#### Chunking measured on the real row, and why parts were not uniform

The first version of this rolled the stream at record boundaries only, so the row
measured 21 parts and no part smaller than the 2 GiB limit — but this
distribution (bytes):

| min | median | max |
| ---: | ---: | ---: |
| 2 152 844 168 | 11 773 636 045 | 25 252 047 487 |

A part was `limit` **plus one certificate**, and on this row certificates reach
tens of gigabytes, so the parts were bounded by a number consumers cannot
predict: 25 GB is not a chunk anyone can read either. Splitting a *line* would
break the format; leaving certificates whole leaves the chunks unbounded.

So the roll moved **inside** the certificate. A part now closes wherever it
reaches its limit, and the index names a certificate as the list of segments it
occupies:

```
{"id": "ax_subst_1", "part": 0, "off": 523, "len": 9633,
 "segs": [[0, 523, 477], [1, 0, 1000], ..., [10, 0, 156]]}
```

The line format, the concatenation and the byte-for-byte equality with the single
file are unchanged — a reader that ignores `segs` and reads `part`/`off`/`len`
still works for the 99 % of records that fit in one part, and the manifest's
`fragmented` says whether any record does not. Measured on `multiShiftSeq_succ`,
where every record can be made to span several parts by asking for small ones:

| `LTP_OBLIG_CHUNK` | parts | spanning records | largest part | concat == single | reassembly |
| ---: | ---: | ---: | ---: | --- | --- |
| 1 000 | 437 | 119 of 141 | 1 000 + 41 280 | yes | 141 of 141 records exact |
| 20 000 | 38 | 29 of 141 | 20 000 + 25 388 | yes | 141 of 141 records exact |
| 10 000 000 | 1 | 0 | 893 654 | yes | the part *is* the file |

The overshoot is bounded and named: a part closes when the exact size (one
`fstat`) first crosses the limit, so it can exceed it by at most **one write piece,
which is at most `ENC_CHUNK` = 64 KiB** — 0.003 % of a 2 GiB part, and not the
25 GB of the record-boundary design. On a 1 GB obligation stream the accounting
costs 74.4 s → 78.1 s (**+3.8 s, 5 %**), and nothing at all on the default path
(74.4 s against the committed emitter's 73.0 s in the same session).

One failure mode showed up only because the run was killed rather than finished:
the manifest is written by `close()`, so a clock-killed run has parts and no
manifest, and the index was buffered, so it was lost with the process. The index
is line-buffered now, and the contract is measured twice by killing a 72 s row
with `SIGKILL` mid-walk — once without fragmentation (**562 index entries, 6
parts, every entry resolving to a complete certificate, 0 bad**) and once with
it (**396 entries, 9 parts, 6 spanning, 0 bad**). The casualty is only the
certificate being written: its last part ends anywhere, and no index entry names
it, so a consumer that iterates the index never sees a truncated record.

Reading a chunked stream — the index, the `segs` of a spanning record, the
manifest, and what a stopped or killed run leaves — is written for consumers in
[obligation-stream.md](obligation-stream.md).

A killed run still has no manifest, so `scripts/oblig-manifest <stem>` rebuilds
one: from the index when it survived (records, first/last ids per part, and the
`fragmented` flag — `stat` per part plus one pass over the index), and from a
line scan of the parts when there is no index, refusing rather than guessing when
a part ends mid-record and the boundaries are unrecoverable. Measured on the
killed 396-record directory it reproduces 396 records, 250 718 534 B, 9 parts,
`fragmented: true`.

What that leaves for this row, in order: (1) the drain — §13.33 measures it at
95 % of the wall clock inside calls that move no counter in 30 s, so a
"finished" run needs either a much larger clock or a reason to stop; (2) the
walk's rule rate, which the memo did not move; (3) `LTP_CHK_MEMO`, correct, cheap
and measured neutral: it stays available and off.

### 13.33 Where the `nsOuterFock…singleTime` tail actually goes

§13.31 found the row's cost in eleven single calls of 200–1 900 s and §13.32
found that the row does not complete. This section asks the next question: of the
14 204 s of active time in the 14 400 s run, what is the machine *doing*. The
answer is not the artifact writing, and it is not the walk.

**Method.** The run's own trace (`LTP_TRACE`, 1 398 samples, one every 30 s) and
nothing else — the per-obligation trace was not enabled on that run, so each
interval is classified by which counters moved:

| class | rule | active time | share |
| --- | --- | ---: | ---: |
| writing | `axb` grew | 544 s | 3.8 % |
| rule progress | `rules` or `oblig` grew | 125 s | 0.9 % |
| **inside one call** | none of them grew | **13 535 s** | **95.3 %** |

The suspend interval (28 298 s) is excluded; without excluding it, 98 % of the
run looks like silence, which is true and useless.

**The silence is calls, not stalls.** It comes in 46 stretches, and each ends
with the counters jumping once — one returned call. The tail is a machine, not
noise:

| stretch | duration | what the return added |
| --- | ---: | --- |
| t=41 015…42 078 | 1 063 s | +3 rules, +1 axiom, +1 obligation |
| t=39 960…40 881 | 921 s | +3 rules, +1 axiom, +1 obligation |
| t=39 018…39 826 | 808 s | +3 rules, +1 axiom, +1 obligation |
| t=38 475…38 885 | 410 s | +3 rules, +1 axiom, +1 obligation |
| t=6 605…7 125 | 520 s | +2 rules, nothing else |
| t=8 572…9 138 | 566 s | +2 rules, nothing else |

Every step of the drain is the same shape: hundreds to a thousand seconds to
produce **three rules and one certificate**. That is the "roughly one rule per
400 s" of §13.32 measured directly, and it explains why the memo could not help —
there is nothing repeated to cache, there is one expensive call.

**The expensive calls are not where the rules are.** The single longest stretch,
t=3 349…4 516 (1 167 s), ends with a burst: **+27 584 rules, +5 278 axioms,
+5 185 obligations in one 30 s sample**. So the shape of this row is a few
deliberations whose *results* are cheap: the time is not distributed over the
125 417 rules, it is concentrated in the tens of calls that decide what those
rules apply to. Writing behaves the same way — 76.7 GB in 544 s is 141 MB/s, and
there is no long writing stretch at all: every episode is 10–11 s and 2–4 GB,
because the certificate is assembled as it is written.

**What that leaves.** The row's price is ~10 calls of 400–1 200 s each, each of
which is a single `infer` over a term whose certificate is 12–25 GB. The budget
for the next attempt is therefore not a bigger clock (three hours bought 125 401
rules of 125 417 and the last few cost hours) and not a memo (33.9 % hits, 5.5 kB
replayed). It is one of two things: make one 1 000 s call cheaper — a stack
sample every 10 s inside t=41 015…42 078 would say which recursion it is, which
is one instrumented 17-minute run rather than a 4-hour one — or decide that a
125 417-rule row is the finished state of this declaration and emit it from
there, which needs the emitter to have a stopping condition other than "the walk
returns".

### 13.34 The 1 000 s call is certificate emission, not a recursion in the checker

§13.33 left one question open: which recursion is the machine inside during a
stretch of hundreds of seconds that produces one `infer`. This section answers
it with stacks rather than counters.

**Method.** `LTP_STACK=1` dumps the worker thread's stack (`sys._current_frames`,
100 frames) into `<trace>.stack` at every trace sample, so each dump is the same
30 s cadence as the trace and can be matched to its `rules` count. One run of the
ns row: `timeout 4 800`, 462 dumps over t=0…4 715.9 s, rules 42 046 → 125 392.

Two limits stated up front. The run did **not** reproduce a 1 000 s window: its
longest stretch with no new rule is 113 s (t=918…1 031), because the dumps cost
wall time and the row's pacing is sensitive to that. And 135 dumps (29.2 %) hit
the 100-frame window, so any recursion deeper than 100 frames is visible only as
"still going". Neither limit hides the answer, because the answer is not deep.

**Where the samples are.** 361 dumps (78.1 %) have `infer` on the stack. Of
those, **346 — 95.8 % — are inside `emit_obligation`**, the certificate writer
that `infer`'s `tsubst` branch calls; only 15 dumps catch `infer` checking
anything. Grouped by top frame:

| top of the dump | dumps | share |
| --- | ---: | ---: |
| the obligation sink's file `write` | 144 | 31.2 % |
| `json` encoder (`iterencode`/`encode`) | 84 | 18.2 % |
| export-table lookup (`ex.exprs[eid]`) | 70 | 15.2 % |
| `EncBuf._flush`/`append` | 54 | 11.7 % |
| `tree_json` walking the node tree | 35 | 7.6 % |
| `sha256` update (`_Hasher.write`) | 24 | 5.2 % |
| `json.dumps` escaping one chunk | 21 | 4.5 % |
| `strip` | 16 | 3.5 % |
| term re-encode (`_enc`/`_enc_tokens`) | 4 | 0.9 % |
| other | 10 | 2.2 % |

The recursion is the one the top frames hide. Inside `emit_obligation`,
`tree_json` re-walks the expression DAG node by node — median 51 `tree_json`
frames per dump, max 95 — and every node costs one `ex.exprs[eid]` lookup, one
`json.dumps` per string piece, and writes that reach the sink. That is what the
first four rows are: the certificate's bytes being produced, not type terms being
compared.

**Why the certificate is that big.** `tree_json` has no memo, deliberately: JSON
has no references, so a shared subtree must be written once per path
(§13.32 — one `tsubst` certificate is 12–25 GB). The walk is therefore not
revisiting work it could cache; the artifact's *size* is the expanded DAG, and
the walk is one visit per expanded node.

**This corrects §13.33's writing share.** §13.33 counted 544 s of writing (3.8 %)
from the axiom spool growing. Certificate emission is charged to "inside one
call" instead, because `emit_obligation` is called *from* `infer`: the run is
writing 200 GB of obligation stream for 95.8 % of the samples it spends inside a
type inference. The 95.3 % "inside one call" bucket is not a recursion in the
checker, it is the certificate walk and the sink.

**What that leaves.** The lever the stacks point at is the certificate, not the
inference: the two `digest` keys (`_Hasher`, 5.2 % + 0.9 % re-encode) are cheap
next to the walk, and the memo of §13.32 could not help because there is nothing
repeated to cache. A cheaper certificate — sharing instead of expanding, or a
binary node table with indices — would cut the 4 715 s run at its dominant cost,
which is bytes, not decisions.

### 13.35 Sharing the certificate, stopping the walk, and which sample shares are time

§13.34 closed with the lever it had found — "a cheaper certificate, sharing instead
of expanding, or a binary node table with indices" — and with three costs read off
stack samples (escaping 4.5 %, export-table lookup 15.2 %, `json.dumps` inside the
encoder 18.2 %). This section builds that certificate, adds the stopping condition
§13.33 asked for, and re-measures the costs against controls rather than samples.
One sample share survives as a time share, one does not, and the section ends on a
ceiling that is no longer time.

**1. A certificate that references instead of repeating.** The expanded stream has
no references because JSON has none: `tree_json` walks the DAG and writes each node
once per *path*, which is why one `tsubst` certificate is 12–25 GB (§13.32). The
shared form gives each certificate a node table and points into it by row index.
Everything is behind `LTP_OBLIG_SHARE=1`, so the default artifact is untouched:

- one table per certificate, in post-order, so a row's children are already numbered;
- interned by the *stripped* expression id, so the DAG's sharing survives into the
  table (a `dict` from id to index, plus an `array('i')` for the rows);
- only the ids the certificate actually touched are reset between certificates,
  not the whole map;
- record key order `id, kind, lhs, rhs, n, b, x, r`, with `n` holding the indices;
- `scripts/oblig-expand` turns a shared stream back into expanded records.

One case is refused instead of mangled: a `lam` whose `type` is absent would have to
refer to the term that contains it, and a table cannot contain itself.

**Measured.** On `abs_re_inner_pairVec_le` (BookProof.Toolbox.ChapterFockPairPerturbation):

| | unexpanded (default) | shared | |
| --- | ---: | ---: | ---: |
| obligation stream | 1 012 915 095 B | 294 407 782 B | 29.1 % |
| wall clock | 72.7 s | 41.9 s | 57.6 % |
| `.mm0` | 1 041 771 375 B | 1 041 771 375 B | byte-identical |
| `.mm1` | 1 075 343 397 B | 1 075 343 397 B | byte-identical |

On the ns row at the 44 700-rule budget (9 230 axioms, 357 obligations):

| | unexpanded (default) | shared | |
| --- | ---: | ---: | ---: |
| obligation stream | 9 299 651 546 B | 3 508 283 563 B | 37.7 % |
| wall clock | 657.1 s | 336.4 s | 51.2 % |
| axiom spool | 3 544 713 174 B | 3 544 713 174 B | byte-identical |

The spool being identical is the point: sharing changes the *check record* and
nothing else — same rules, same assumptions, same theory. The saving is larger on
the small row (3.4×) than on the ns row (2.7×) because a `tsubst` certificate
repeats the same substitution at every path and a table collapses exactly that
repetition, while the ns row's stream also carries deep, irregular terms that share
less.

**Verified by decoding, not by trusting the writer.** `scripts/oblig-expand` reads a
shared stream and writes expanded records; on the FockPair run its output `cmp`s
equal to the unexpanded stream, and the `.mm0`/`.mm1` above are byte-identical in
both modes, so the triple round-trips exactly — nothing is lost, only referenced.
Expansion read 294 407 782 B and wrote 1 012 915 095 B in 37.3 s.

**2. A stopping condition, and what the stopped artifact is a prefix of.** With
`LTP_STOP_RULES` and `LTP_STOP_EMIT=1`, a budget stop writes `<stem>_stopped.mm0`
(header, payload constants, the full axiom spool, then the goal stated and not
derived) and `<stem>_stopped.json`, whose `header_bytes` is the byte offset where the
spool begins. The header's counts are state-dependent, so the claim is about the
payload — everything after the header — not about the whole file.

The test is against the walk continuing past the stop. Same declaration, same flags,
no budget: the continued run reached 566 obligations and an 84 222 056 725 B spool
before it died (§ below). The stopped theory at 125 417 rules (24 393 axioms,
563 obligations, 76 568 956 912 B, `header_bytes` 6 145) is byte-identical to that
spool for its whole **72 682 473 339 B**, and the first differing byte is payload byte
72 682 473 340 — the first byte after the spool, where the stopped theory appends its
goal statement (3 886 477 428 B). So the stopped artifact *is* the spool of the same
walk, byte for byte, with the goal written on top of it. The same check passed at
44 700 rules (3 544 713 174 B), which is where the earlier "not a prefix" reports came
from a comparison loop, not from the bytes.

The stopped run's own numbers: 125 417 rules, 24 393 axioms, 563 obligations,
76 568 956 912 B of theory, and 66 786 861 380 B of certificate stream in 32 parts,
whose index lengths sum to exactly the files' bytes — 563 records, no overlapping
segment, so a stopped run reads like any other (§13.32).

**3. Which sample shares were time.** §13.34's shares are where the sampler *caught*
the walk, and a short frame is caught often without costing much. Three-way A/B on
the ns row at the 44 700-rule budget, one process each, same `nix develop`:

| run | real | user | sys |
| --- | ---: | ---: | ---: |
| default | 11m22.98s | 8m53.11s | 2m28.42s |
| `LTP_ENC_FASTESC=1` (single-regex escape) | 11m27.40s | 8m58.78s | 2m26.86s |
| `LTP_EXPRS_CACHE=4000000` (20× the export cache) | 11m26.31s | 8m55.20s | 2m29.40s |

Flat within 5 s of ~682 s CPU. So the per-chunk escaping of §13.34's 4.5 % costs
nothing measurable, and a deeper export cache changes nothing — because misses are
0.05 % of lookups (450 792 `json.loads` against 977 900 280 lookups at this budget).
Neither row of that table is a time share, and the A/B is the measurement that says so.

**The lookup itself is not free, and there the samples were right.**
`LTP_PROBE_LOOKUP=1` times `LazyExprs.__getitem__` directly: **977 900 280 calls,
147.9 s inside, 16.4 %** of a 900.2 s run. The timer's own cost is 0.166 µs per call
(measured: 0.207 µs wrapped against 0.042 µs bare over 2 000 000 calls), so it added
~162 s and the walk itself would have taken ~738 s — the lookup is ~20 % of it. That
is 151 ns per call, 21 877 calls per rule, and §13.34's 15.2 % sample share was
indeed a time share. It is also the cost that sharing addresses: a table row is
looked up once per certificate, not once per path.

**What stopped the continued run was memory, not the clock.** Between 5 494 MiB peak
RSS and the 10 GiB address-space cap, in its 74th minute, three obligations past the
125 417-rule state, the walk raised `MemoryError` in `out.write` of a *short* string
piece — the axiom line's own header text, not a term. So the address space was
already spent when the last small allocation failed: §13.30 streamed the axiom's three
term texts precisely to avoid holding them, and what remains is the fragmentation of
repeatedly materialising multi-GB texts. With sharing the row now reaches and passes
its finished rule state in ~62 min; the next obstacle to a *complete* artifact is
10 GiB of address space, which is a question about the host, not the declaration
(untested: this host is 30 GB shared with a Waydroid session, and the previous
two-at-once attempt at these runs was killed outright).

### 13.36 A complete theory for the ns row, and what actually bounded it

§13.35 ended on a ceiling that was "a question about the host": the walk reached 566
obligations and then raised `MemoryError` under a 10 GiB address-space cap. That
question has an answer, and the answer came with the thing the section could not
produce — a complete `.mm0`/`.mm1` for the row.

**1. The completing run.** One change of substance from §13.35's attempt: the cap
(`ulimit -v 12582912`, 12 GiB) — plus the export cache bounded at 20 000 records, a
knob §13.35's A/B had shown flat. Nothing else moved: `LTP_OBLIG_SHARE=1`,
`LTP_OBLIG_CHUNK=2147483648`, the same export and declaration, one process.

| | |
| --- | ---: |
| wall clock | 5 172.8 s (86.2 min) |
| rules | 125 469 |
| assumptions | 24 419 (354 constant types, 580 substitution) |
| obligation stream | 580 records, 90 676 132 250 B, 43 parts |
| `.mm0` | 102 543 367 789 B (payload starts at byte 6 100) |
| `.mm1` | 102 547 674 107 B (+4 306 318 B of proof) |
| peak RSS / VmSize sampled | 5 756 / 5 779 MiB |

The artifact is checked as far as an artifact can be without a checker that can hold
it: the 580 index records' segments tile all 43 parts with no gap or overlap, every
record's `len` equals its segments' sum, the parts' bytes equal the manifest's
`bytes`, and both files end at `$;` — the `.mm0` after the goal's statement, the
`.mm1` after `ax_subst_579`. No `mm0-c` run: 102 GB of text is not something this
host can verify, so the claim here is structural consistency and a clean census, not
acceptance by the root of trust.

**2. The stop, restated against a complete theory.** §13.35 verified the stopped
theory against a run that later *died*, which left open whether the full walk keeps
the same bytes to the end. It does. The stop was re-emitted at the same rule budget
(`LTP_STOP_RULES=125417`, `LTP_STOP_EMIT=1`, 3 708.3 s) and its whole axiom spool
compared with the complete `.mm0`'s payload:

- stopped theory 76 568 956 912 B, header 6 145 B, payload 76 568 950 767 B;
- `cmp -i 6100:6145 -n 76568950767` over the two payloads: **equal for
  72 682 473 339 B**, first difference at payload byte 72 682 473 340 — the first
  byte of the stop's 3 886 477 428 B goal statement, exactly where the stopped file
  stops being a theory fragment and becomes a statement;
- the re-emitted stopped theory is byte-for-byte the same size as the earlier one,
  with the same census (125 417 rules, 24 393 axioms, 563 obligations).

So the two artifacts agree on the entire 72.68 GB the stop claims, and the stop's
own trailing goal is the only thing the complete file does not have there. The
earlier claim was about a walk that had been continued 11.5 GB past the stop; this
one is about the walk that finished.

**3. What bounded it, and a hypothesis that did not survive.** §13.35 said the
`MemoryError` was "the fragmentation of repeatedly materialising multi-GB texts".
That was wrong in an instructive way. Sampled every 30 s, VmSize in the completing
run never exceeded 5 779 MiB and tracked RSS to within 23 MiB — there is no
address-space leak and no growing fragmentation. But the 10 GiB cap failed at the
same obligation (566) under *both* cache settings, 200 000 and 20 000 records, so the
export cache was not what decided the outcome either; and 12 GiB of cap carried the
same walk to completion. The bounding quantity is therefore a *short-lived* multi-GB
allocation, large enough that 10.2 GiB of address space could not hold it and small
enough that 12.3 GiB could, and too brief to be caught by a 30 s sample: the peaks in
both tables are lower bounds, not peaks. That is the honest reading of the
measurement, and it is why the fix is a cap and not a change of algorithm.

What this leaves for a reader who wants the row verified rather than emitted: a
checker that streams (the theory is 102 GB of text and the proof is 4 MB on top of
it), and a host with more room than this one — 30 GB shared with a Waydroid session
whose swap was already full, which is why the cap was the only dial available. §13.37
revises both halves of this: the allocation is a write, not a cap, and the row fits
inside 10 GiB once it is streamed.

### 13.37 The allocation that bounded the walk, and the row inside 10 GiB

§13.36 concluded that a short-lived multi-GB allocation set the cap, and that "the
fix is a cap and not a change of algorithm". The allocation is now located, and the
conclusion was premature: the row runs inside the original 10 GiB, and the artifacts
do not move a byte.

**1. Sampling at 1 s instead of 30 s.** §13.36's peaks were lower bounds because the
sampler only looked every 30 s. Sampling every second changes what can be seen: the
same failing walk shows VmSize climbing to **7 490 MiB** (RSS 6 583 MiB) before dying,
so the peak was never the ~5.8 GB of the sampled record, and the difference between
"died at 10 GiB" and "passed at 12 GiB" was a real few-GB allocation rather than an
invisible one.

**2. What was allocating it.** The traceback was always the same and always ended in
a `str`: `MemoryError` at `out.write(piece)` in `_put_piece`, called from `add_axiom`.
A sink is a text stream, and a text stream encodes its whole argument before it
returns, so writing a piece of *N* bytes needs *2N* bytes: on the largest obligation
the piece is the λ's domain — 2.2 GB of text, spelled out in the substitution axiom's
comment — and both copies were alive at once. Two places fed that:

- the comment line `f"-- (λ{self.enc.enc(dom)}. _) …"` built the domain as a string
  and then wrote it, instead of passing it as a piece the encoder streams;
- `_put_piece` handed a `str` piece to `out.write` whole, whatever its size.

The fix is the one this file already uses everywhere else: stream, or write in
bounded windows. `_put_piece` now writes a string piece through `_write_str`, which
slices at 8 MiB (adjusting by one character so a window never splits a surrogate
pair), and the substitution comment passes `("enc", dom)` as its own piece. Nothing
else changed — no markup, no ordering, no naming.

A second change landed in the same attempt and is worth separating, because the two
were not applied together: the axiom memos had been keyed by *text*
(`(ctx, enc.enc(eid))` in the three constant leaves, `(enc.enc(sty), st["idx"])` for
fields, and `enc.enc(...) == enc.enc(...)` in `check`) — each a full materialisation,
and for `const_ax` a multi-GB string retained in a dict key. They are keyed by
`enc.digest` now, which streams through a 64 KiB-chunked hash, exactly as `beta_ax`
has been since §13.30. This one is **not** what unblocked the run: with the digest
keys in place and nothing else, the walk still died at obligation 566 under 10 GiB
with the 7 490 MiB peak above. It is a real removal of work (FockPair: 74.04 s →
67.60 s default, 41.77 s → 35.49 s shared, artifacts identical) but the binding
allocation was the write.

**3. The retry, under the cap that used to fail.** Same command, same knobs, one
process, `ulimit -v 10485760` — 10 GiB, the value that produced `MemoryError` on both
earlier attempts — with 1 s sampling:

| | |
| --- | ---: |
| wall clock | 5 648.7 s (94.1 min) |
| exit | 0 |
| `.mm0` | 102 543 367 789 B |
| `.mm1` | 102 547 674 107 B |
| obligation stream | 580 records, 90 676 132 250 B, 43 parts |
| peak VmSize / RSS sampled | 6 749 / 5 187 MiB |

So the peak is now a measured 6.7 GB against a 10 GiB cap, with about 3.6 GB of
headroom, and the earlier requirement of "somewhere in (10.2, 12.3) GiB" is gone.
The census is the one §13.36 reported (125 469 rules, the same seven-line rule
summary, 24 419 assumptions, 277 nats, 261 symbols).

**4. Byte-neutrality, at three scales.** A change that only removes copies should
not be able to move a byte, and it did not:

- FockPair, default mode: `.mm0` 1 041 771 375 B and `.mm1` 1 075 343 397 B and the
  1 012 915 095 B expanded stream, each `cmp`-identical to the script at HEAD;
- FockPair, `LTP_OBLIG_SHARE=1`: the same two files and the 294 407 782 B shared
  stream, identical;
- the ns row: both 102 GB artifacts `cmp`-identical to the ones §13.36 produced under
  the 12 GiB cap (105 s and 81 s of reads), all 43 stream parts identical, the index
  identical, and the manifest's `records`/`bytes`/`parts` unchanged.

The row took 9.2 % longer than the 12 GiB run (5 648.7 s vs 5 172.8 s). Both numbers
are single runs on a shared host, so this is reported as observed and not attributed:
the extra encoding passes the digest keys cost are per constant and per field, and
the write path is shorter, not longer.

What is left of §13.36's "ceiling" is nothing but the artifact: a complete theory for
the row that a streaming checker has yet to read.

### 13.38 Carrying the record: 68 % of the lookups, 6.7 % of a prefix

§13.35 timed the export table's lookup at 147.9 s of a 738 s walk (20 %) and §13.36
left it as a candidate costing "16.4 %". This section asks where those lookups come
from, tries the obvious answer, measures that it is the wrong one, and finds the one
that holds.

**1. Which caller is the 20 %.** A profile of the shared walk on FockPair splits its
32.3 M lookups cleanly: `_enc_tokens` 20.6 M (64 %), `strip` 6.6 M (20 %), `infer`
1.9 M, `_chk` 1.0 M, the shared certificate walk's own fetch 0.93 M (3 %). So
carrying a record through the walk reaches 3 % of the cost; the encoder is where the
repeats live, and it repeats them for a structural reason: a shared subtree is
expanded once per *path*, so a 2.2 GB text of 67.5 M tokens is a few million distinct
nodes asked for again and again.

**2. The answer that did not hold.** A front table — one `dict` of resolved records
shared by the encoder, the stripper and the walk for the whole run — makes a hit one
`dict` lookup instead of a method call and two `dict.get`s, and it does cut the
counts: 32.8 M → 4.0 M with the probe on, and it looked like a 15 % win (44.3 s →
37.6 s). The probe was doing the convincing: its wrapper costs ~0.25 µs per call, so
a change that removes calls also removes the instrument's overhead. Without the
probe: default 68.8 s → 67.7 s, shared **36.2 s → 38.3 s** — slower, because a miss
now pays a third lookup before reaching the table. A cache that outlives the encode
holds the whole export's working set and buys nothing for it.

**3. The answer that holds.** The repeats are *within* one encode, so the cache is too:
`_top` installs a record dict for the outermost `write`/`digest`/`head`, every nested
`_enc` shares it, and it is dropped when the encode ends (`REC_CACHE_MAX`, 2 M
records, cleared if exceeded). Alongside it, two callers stop asking twice for what
they already hold: `strip` carries the record through an `mdata` chain instead of
re-reading it per level, and `tree_share`'s walker resolves a node once and writes it
from that record.

Measured, back to back, on the ns row's 20 000-rule prefix with the probe on:

| | HEAD | now |
| --- | ---: | ---: |
| `LazyExprs.__getitem__` calls | 55 350 083 | 17 428 417 (−68.5 %) |
| time inside the lookups | 8.6 s (8.9 %) | 2.7 s (3.3 %) |
| wall clock, probe on | 95.9 s | 81.3 s |
| wall clock, probe off | 82.6 s | 77.0 s (−6.7 %) |

FockPair, probe off: default 71.5 s → 69.3 s (−3.1 %), shared 36.7 s → 36.4 s
(−0.7 %). The shared mode gains least there because its certificates are small enough
that the encoder's repeats are few; the row whose walk the probe costed is the one
that gains.

**4. Byte-neutrality and the full row.** Nothing here changes what is written, and
the artifacts say so: on the 20 000-rule prefix the 1 943 238 865 B type text, the
1 943 238 432 B value text, the 79 156 920 B axiom spool and the 67 713 619 B
obligation stream are all `cmp`-identical; only `_stopped.json`, which carries the
elapsed time, differs. On FockPair both modes are identical in `.mm0`, `.mm1` and the
stream. And the whole row, under the same 10 GiB cap, one process:

| | §13.37 | now |
| --- | ---: | ---: |
| exit | 0 | 0 |
| `.mm0` | 102 543 367 789 B | same, `cmp`-identical |
| `.mm1` | 102 547 674 107 B | same, `cmp`-identical |
| obligations | 580 | 580 |
| wall clock | 5 648.7 s | 5 395.9 s |
| peak VmSize sampled (5 s) | 6 749 MiB | 6 068 MiB |

The wall clock is **not** claimed as a speedup: single runs on this host scatter by
±5 % (§13.37's 12 GiB run was 5 172.8 s on the same code as the 5 648.7 s one), and
the 4.5 % here is smaller than that. What the run does show is that the change holds
at scale — byte-identical artifacts, and a peak 680 MiB lower, which is what a
per-encode record cache should do if it is doing anything at all.

What is left of the lookup is the encoder's structural repeat: it expands a shared
node once per path because the artifact has no references in it. The only way to
remove the rest is to stop expanding — which the shared certificate already does for
the node table, and which `lhs`/`rhs` could do too if the stream format changed.

### 13.39 The byte-identity claim as a gate

Every rewrite since §13.30 ends with the same sentence — "the artifacts do not
move" — and every proof of it was a hand-run `cmp` against a copy, described in prose
and unrepeatable outside the machine that ran it. `scripts/check-lean-typing-proof`
turns that into a check:

- it runs the emitter on the FockPair export in its three modes — **expanded**
  (default), **shared** (`LTP_OBLIG_SHARE=1`) and **stopped**
  (`LTP_STOP_RULES=120000 LTP_STOP_EMIT=1`, which exits 3 by design) — into a
  scratch directory, one mode at a time;
- it compares every artifact it produced with a recorded size and sha256 in
  `scripts/lean-typing-proof.golden.tsv` (11 artifacts: `.mm0`, `.mm1` and the
  obligation stream per mode, plus the stopped theory, its spool and the two spooled
  texts) and fails on a missing, extra or moved artifact;
- `--record` (or `make check-typing-proof RECORD=1`) writes the golden file. A
  recorded value is not a truth about the format: it is a promise that the bytes did
  not change, and re-recording belongs in the same commit as the change that moved
  them, so the golden diff says what moved.

`_stopped.json` is excluded from the comparison because it records elapsed time; it
is the one artifact in the set that cannot be byte-stable.

The gate runs in ~2 min. On one point it is honest rather than useful: the export is
corpus and `mm0/exports/` is gitignored, so a checkout without the corpus cannot run
it. It prints an explained gap and exits 0 — it never reports a pass it did not
make — and the CI step that calls it exists so that any tree which does have the
corpus (a developer's, a corpus job's) enforces the guarantee on every run. A
corpus-less pull request is therefore *not* covered; covering it needs a small
committed export fixture, which does not exist yet.

### 13.40 The shared stream without its texts: 96.5 % of the stream was `lhs`/`rhs`

§13.35 built the shared certificate and left the statement texts in it, and §13.38
ended by naming the remaining cost: "`lhs`/`rhs` could reference the table too if the
stream format changed". Measured before changing anything, those two keys on FockPair
are **199 673 205 B + 84 357 010 B of a 294 407 782 B stream (96.5 %)** — the node
table is 3.5 % of the format that was built to avoid repetition. On the ns row, whose
shared stream is 90 676 132 250 B, that is the difference between 90.7 GB and ~3.2 GB
(measured in §13.42: 9 154 545 B — the FockPair ratio does not transfer).

**1. What a shared record carries now.** Nothing is lost, because `lhs` was never a
third term: the record's `lhs` is `(tsubst b x)` and its `rhs` is the encoding of node
`r`. So the line drops both and keeps `id`, `kind`, `n`, `b`, `x`, `r`.

**2. Why a sidecar, not the table.** Rendering the text back is the encoder read
backwards, and the table cannot carry one part of it: a constant becomes
`(tentity t_sym7)` where `7` is its first appearance *in encoding order*, and a
universe `(tsort t_lev2)` likewise. So the emitter writes `*_naming.json` once per
run — `symbols`, `levels`, and whether indices are `tsucc` towers or flat — and
`scripts/oblig-expand` reads it beside the stream. A consumer that only wants `b`,
`x`, `r` never opens it.

**3. Is it lossless?** `oblig-expand` is the check, and it is the same check §13.35
used: expand the shared stream and compare with the expanded one.

| FockPair | bytes |
| --- | ---: |
| expanded stream (default mode) | 1 012 915 095 |
| shared stream, §13.35 form | 294 407 782 |
| shared stream, now | **10 349 935** |
| `oblig-expand` of it, `cmp` against the expanded stream | identical |
| `.mm0` shared vs expanded | identical |

The renderer mirrors `_enc_tokens` shape for shape, including the two places where
the format loses something on purpose: a `λ` is `(tabs body)` with no domain, and a
`let` is the application it means. The naming file is 16 063 B.

**4. What this is not.** The default artifact is untouched — this is the
`LTP_OBLIG_SHARE=1` format, and the expanded stream, the `.mm0` and the `.mm1` are
byte-identical to what §13.38 produced (the byte-identity gate of §13.39 compares
all three modes and records the new shared size deliberately). The ns row was not
re-run in shared mode for this section: its projection (~3.2 GB instead of 90.7 GB)
follows from the same 96.5 % measured on FockPair and from the record format, which
has no other difference, and §13.39's goldens are the guard against that changing
quietly.

### 13.41 The ns row under 6 GiB: peak 6 068 MiB, at the last obligation

§13.36 bounded the write path at a 10 GiB cap (6 068 MiB peak) and left the natural
question: how much of 10 GiB does the row actually need? The answer, measured, is
almost all of 6 GiB.

The full row (`LTP_OBLIG_SHARE=1`, `LTP_OBLIG_CHUNK=2147483648`,
`LTP_EXPRS_CACHE=20000`, `--spine`) under `ulimit -v 6291456` (6 GiB), sampled every
second:

| | |
| --- | ---: |
| exit | 0 |
| elapsed | 5 392.0 s |
| peak VmSize | **6 068 MiB** (at t = 5 241 s) |
| peak VmRSS | 5 999 MiB |
| headroom under the cap | 76 MiB |
| obligations / parts / stream | 580 / 43 / 90 676 132 250 B |
| `.mm0` vs the 10 GiB run | `cmp`: identical (102 543 367 789 B) |

Two things this settles.

**The cap was never the constraint — the single write was.** Every sample from the
2.3 GiB plateau on is below the 10 GiB peak, and the peak arrives at the *last*
obligation, 151 s before the run ends: it is the goal statement, whose λ domain is the
2.2 GB term §13.36 made streamable. Before that fix the same run raised `MemoryError`
at 10 GiB, because one piece held the string and its encoding at once; 6 GiB now
survives where 10 GiB did not, which is the difference between a bounded write and a
bigger ceiling.

**That is not a margin to tighten.** 76 MiB of 6 144 is what is left, and it is left
because the peak is a single term, not a slow accumulation: a 5.5 GiB cap would not
degrade gracefully, it would fail at obligation 580 — after 5 000 s of work. The
10 GiB cap stays the documented recommendation; 6 GiB is the measured floor, and it is
a floor with no cushion.

The row's artifacts were verified before the space was reclaimed: `.mm0` (and the
205 GB of shared parts) were `cmp`'d against the 10 GiB run's copies, then deleted,
leaving the logs, `rss.tsv`, manifest and index (9.7 GB of ZFS-compressed parts
included in `du`; the stream is 90.7 GB before compression).

> Superseded by §13.42. "No cushion" turned out to be exactly right, and the
> conclusion wrong: the 6 068 MiB peak *was* the goal-type wrap's three-string
> allocation, not the row's requirement. A retry of this same run died there with
> `MemoryError`, and with that allocation removed the row peaks at 4 895 MiB.

### 13.42 The same row, twice failed and then measured: 2 291 s, peak 4 895 MiB

§13.41 left the row at 6 068 MiB with 76 MiB to spare, and called that a floor. It
was not a floor; it was a coincidence, and the next two attempts at a 6 GiB run are
what showed it. Both failures are recorded here because the second one is the more
useful of the two: it fails **after all of the work is done**.

**1. The one that was not the run's fault.** The first retry died at 09:13:58 with no
Python exception and no output file, because the kernel killed it:

    oom-kill:constraint=CONSTRAINT_NONE,...,global_oom,... task=python3,pid=1639590
    Out of memory: Killed process 1639590 (python3) total-vm:3052520kB,
      anon-rss:3017332kB, ... oom_score_adj:200

`global_oom`, not a cgroup limit, and the victim was 3.0 GB into a 6 GiB cap — half
the allowance it had been given. A `ulimit -v` bounds a process; it reserves nothing.
The host had 30 GB and the desktop session had the rest (the oom report's process
table is too truncated in the journal to attribute it reliably, so no per-process
figure is claimed here), and the kernel picked the largest `oom_score_adj:200` task.
Nothing about the emitter changed for this one; the run simply cannot be trusted to
complete while other work is resident, which is why the measurement below ran on a
quiet host.

**2. The one that was.** The next retry stayed up and ran ~5 000 s, wrote all **580 of
580** obligations, and then raised `MemoryError` at the goal-type wrap — exit 1, no
`.mm0`, no `.mm1`. The site was the per-binder f-string loop:

```python
for k in range(len(binders)):
    ty = f"(tpi {binders[k]} {ty})"      # line 1477: new string + old string + its encoding
```

Each step builds a new ~1.94 GB string while the previous one and its encode buffer
are still alive, so the wrap asks for about three times the term (~5.8 GB) in one
allocation, on top of the ~2.3 GiB plateau. §13.41's 6 068 MiB peak is exactly this
construct seen from outside — it fit by 76 MiB, which is a measurement of luck, not of
requirement. The fix is one allocation instead of *n*:

```python
prefix = "".join(f"(tpi {b} " for b in binders)
ty = "".join((prefix, body_ty, ")" * len(binders)))
del ty                                        # before the tuple below is built
```

**3. The rerun, measured.** Same target, same environment, same 6 GiB cap, quiet host,
sampled every second:

| | |
| --- | ---: |
| exit | 0 |
| elapsed | **2 290.3 s** (wall 2 290 s) |
| peak VmSize | **4 895 MiB** (at t = 2 133 s, 157 s before the end) |
| peak VmRSS | 4 870 MiB |
| headroom under the cap | **1 249 MiB** |
| obligations / parts / shared stream | 580 / **1** / **9 154 545 B** |
| naming sidecar | 10 968 B |
| `.mm0` / `.mm1` | 102 543 367 789 / 102 547 674 107 B, both `cmp` identical to the 10 GiB reference run (§13.41's own copies were already deleted, and its `.mm0` was identical to that reference) |

The peak still lands on the goal statement, as §13.41 said — the wrap is genuinely the
row's largest single term — but 1.2 GiB lower. What remains is one bounded string of
~1.94 GB plus its encoding, which is the floor now; getting below it means making the
goal statement itself streamable, the §13.36 problem one step later in the pipeline.

> **Done in §13.43.** There was no floor to reach: the wrapped type does not have to
exist as a string at all, because the artifact writes the spooled declared type and
the wrap only has to be *compared* with it. Compared piecewise, the row peaks at
2 350 MiB.

**4. Three numbers from earlier sections that this changes.**

- §13.40 projected the ns shared stream at ~3.2 GB from FockPair's 96.5 %; measured,
  it is **9 154 545 B**, a ratio of 1 : 9 905 against the 90.7 GB expanded stream
  rather than 1 : 98. The projection was wrong because the ratio does not transfer: ns
  is 580 records of very large terms, so its texts are ~156 MB per record and the node
  indices are a rounding error, where FockPair's stream is already dominated by the
  table. §13.39's goldens guard the format, not the ratio.
- §13.41's "6 GiB is the measured floor, and it is a floor with no cushion" held for
  the build it measured, not for the row: with the wrap fixed the same run needs
  4 895 MiB, and 6 GiB now has 1.2 GiB of cushion — though it is still a single-term
  peak, so it is a wall, not a slope.
- The elapsed time is not a speedup claim. The two runs differ in the stream they
  write — 90.7 GB then, 9.15 MB now — and nothing else; the `.mm0` and `.mm1` they
  emit are byte-identical. The 3 102 s difference is what writing 90.7 GB of
  certificate costs; it says nothing about the emitter's own work.

With this the shared format is measured end to end on the row it was built for: one
part instead of 43, 9 MB instead of 90.7 GB, no OOM and no `MemoryError`.

### 13.43 The wrap never exists: peak 2 350 MiB, artifacts unmoved

§13.42 ended with "one bounded string of ~1.94 GB plus its encoding, which is the
floor now". That was still a description of the *implementation*, not of the row. The
wrapped type was never needed: the artifact writes `(tpi tnil <value> <declared
type>)` from the **spool on disk** (`goal_ty = ty_path`), and the joined string existed
for one purpose — the `--spine` check that the derivation's wrapping reproduces the
declared type. A 1.9 GB string was being built, compared, and freed.

The check now compares without joining. `_pieces()` yields 1 MiB chunks of a sequence
of pieces (a `Path` read through like `_put` copies it, a `str` sliced), and
`_spool_eq(path, parts)` walks the file's chunks against those with a carry, so the two
sides may split at different offsets:

```python
prefix, closing = "".join(f"(tpi {b} " for b in binders), ")" * len(binders)
if spine and not _spool_eq(ty_path, (prefix, body_ty, closing)):
    raise SystemExit(...)                     # no `ty` is ever built
```

`body_ty` is dropped right after (`del body_ty`), so the wrap costs a few hundred bytes
of prefix and 1 MiB of read buffer. The emitter's artifacts are unchanged, and the
byte-identity gate says so rather than this paragraph: `scripts/check-lean-typing-proof`
is `OK — 12 artifact(s) across 3 modes match` with no re-record.

**The rerun, measured.** Same target, same `LTP_OBLIG_SHARE=1` / 2 GiB chunk / 20 000
cache / `--spine`, same `ulimit -v 6291456`, sampled every 10 s:

| | §13.42 | §13.43 |
| --- | ---: | ---: |
| exit | 0 | 0 |
| elapsed | 2 290.3 s | 3 583 s |
| peak VmSize sampled (10 s) | 4 895 MiB (t = 2 133 s) | 2 350 MiB (t = 3 313 s) |
| peak VmRSS sampled (10 s) | 4 870 MiB | 2 321 MiB |
| obligations / parts / shared stream | 580 / 1 / 9 154 545 B | 580 / 1 / 9 154 545 B |
| naming sidecar | 10 968 B | 10 968 B |
| `.mm0` / `.mm1` | 102 543 367 789 / 102 547 674 107 B | same sizes, both `cmp` identical to the 10 GiB reference |

The peak is no longer a function of how the wrap is written — but **2 350 MiB is not
the row's peak**, and the number was wrong for a reason worth keeping: this run sampled
every 10 s, where §13.41 and §13.42 sampled every second. The wrap stopped allocating,
and the ~1.94 GB `body_ty` the derivation produces was still joined out of its encode
buffer at t = 73 s — a `take()` that holds the chunks *and* the joined string, so ~3.9 GB
for under a second. A 10-second sampler walks past it; the 4 096 MiB probe in §13.44
fails or passes on exactly that allocation, and at 1 s resolution it reads **4 015 MiB**.
So the wrap fix bought 4 895 → 4 015 MiB (880 MiB), not 2 545 MiB, and it moved the
ceiling from the wrap to `EncBuf.take()`. §13.44 measures what that ceiling allows.

**The elapsed time is not a claim in either direction.** 3 583 s against 2 290 s is
56 % slower, on the same command and byte-identical output, and the change removes a
single 1.9 GB `memcpy` that is nowhere near a second of a 3 583 s run. The difference
is host contention — this run shared the machine, and its RSS samples show it sitting
at a 2.37 GB plateau from t = 600 s, with the extra wall time spent in the artifact
write (`wrote … in 3574.7 s`). Timing across runs on this host is not comparable unless
the host is quiet; memory peaks are, which is the only quantity this section claims —
and only if the sampler is fast enough to see them, which at 10 s it was not.

### 13.44 The row's floor is 4 032 MiB, and it is one `join`

§13.43 left the wrap allocating nothing, so the question became what the row still
needs. Answering it is cheap in one direction: a cap below the floor dies at the
`EncBuf.take()` join at t ≈ 73 s, so every failing probe costs ~80 s instead of an hour.
Same target, same environment, `ulimit -v` in MiB, 1 s sampling:

| cap | outcome | peak VmSize | notes |
| ---: | --- | ---: | --- |
| 2 560 | exit 1 at 80 s | 1 897 MiB | `MemoryError` in `take()`, 1.9 GB of chunks alive, join needs a second copy |
| 3 584 | exit 1 at 74 s | 2 139 MiB | same site |
| 3 840 | exit 1 at 73 s | 2 161 MiB | same site |
| 3 968 | exit 1 at 73 s | 2 128 MiB | same site |
| **4 032** | **exit 0, 3 385 s** | **4 015 MiB** (t = 73 s) | peak RSS 3 244 MiB; artifacts 102 543 367 789 / 102 547 674 107 B |
| 4 096 | exit 0, 3 327 s | 4 015 MiB (t = 73 s) | peak RSS 2 622 MiB |
| 6 144 | exit 0, 3 583 s | 4 015 MiB at 1 s; 2 350 MiB at 10 s (§13.43) | the cap was never the constraint |

Superseded by §13.45: `enc()` now hands out pieces, the join is gone, and the floor is
2 400 MiB.

**4 032 MiB** is the smallest cap the row completes under, with 17 MiB of slack over a
peak of 4 015 MiB; 4 000 MiB cannot pass, since the peak it must accommodate is larger
than that. The floor is the same allocation at every cap: `Enc.enc` builds the body type
into an `EncBuf` as 1 MiB chunks and `take()` does `"".join(self.chunks)` — the chunks
stay referenced by the buffer, so the join needs the whole term twice, ~3.9 GB, plus the
~150 MiB the interpreter holds. That is why 6 GiB was never binding and why 2.5 GiB was
never reachable: the wall sits between them and has nothing to do with the statement
path §13.41–§13.43 were looking at.

Both passing runs wrote artifacts of exactly the recorded sizes, and the patch itself was
`cmp`-verified byte-identical at 6 GiB before either probe; the cap changes what the
allocator may reserve, not what the emitter writes. A lower floor is a different change,
not a smaller cap: `Enc.write(eid, sink)` already encodes a term into a sink without
building a string (§13.30), so the join disappears if `enc()`'s callers accept pieces
instead of a `str`. That is measured in §13.45.

### 13.45 `enc()` hands out pieces: the floor is 2 400 MiB

§13.44 named the ceiling and the change that removes it: `Enc.enc` builds a term into an
`EncBuf` as 1 MiB chunks, then `take()` does `"".join(self.chunks)` — chunks *and* result
alive at once, ~3.9 GB for the row's 1.94 GB body type. The join existed for one call
site. It is gone:

```python
body_ty = enc.enc_parts(cur)          # the same bytes, as their chunks
...
_spool_eq(ty_path, (prefix, body_ty, closing))
```

`EncBuf.take_parts()` returns the chunk list, `Enc.enc_parts(eid)` fills a buffer the way
`enc` does (memo hit → one-element list, so small terms still cost one chunk), and the two
consumers take either: `_put` writes a `list`/`tuple` chunk by chunk, `_pieces` recurses
into one. Nothing concatenates the body type any more. The one place that still needs a
string is the **open** judgment's axiom line (`axiom ax_body: …`), which joins its pieces
there and only there — that path is never the closed goal statement.

**Byte identity first, as always for an emitter change.** `scripts/check-lean-typing-proof`
is `OK — 12 artifact(s) across 3 modes match lean-typing-proof.golden.tsv`, no re-record:
the pieces are the same bytes in the same order, so the goldens are untouched.

**The rerun under the old floor's replacement.** Same target, same `LTP_OBLIG_SHARE=1` /
2 GiB chunk / 20 000 cache / `--spine`, `ulimit -v` in MiB, sampled every second:

| cap | outcome | peak VmSize | notes |
| ---: | --- | ---: | --- |
| **2 400** | **exit 0, 3 323 s** | **2 358 MiB** (t = 3 150 s) | peak RSS 2 335 MiB; artifacts 102 543 367 789 / 102 547 674 107 B |
| 2 352 | exit 1 at 3 945 s | 2 351 MiB | with the scalar proof wrap; `MemoryError` at `proof = f"(ty_abs {proof})"`, past the walk, no artifact — §13.46 passes this cap |

So the floor moves **4 032 → 2 400 MiB** and the peak **4 015 → 2 358 MiB**: 1 632 MiB
less cap for the same row, and the join that §13.44 measured at t = 73 s is simply not in
the trace — at 189 s the run sits at 2 236 MiB where it used to touch 4 015 MiB. The
2 352 MiB probe is the failing side of the floor, and it fails somewhere else entirely
(§13.46 then removes that failure and passes at 2 352).

**Where 2 352 MiB died is not where the memory is.** The traceback pins the failure at
`proof = f"(ty_abs {proof})"` (`scripts/lean-typing-proof:1538`), and this section first
read that as the new ceiling. The artifacts say otherwise: `.mm1 − .mm0 = 4 306 318 B`, so
the whole proof is ~4.3 MB and twelve copies of it are ~48 MB — the wrap is the allocation
that hit the wall, not the wall. The wall is `body_ty` itself. `enc_parts(cur)` runs
*before* the derivation (`:1400`) and its ~1.94 GB of chunks stay referenced for the whole
walk, until `del body_ty` (`:1560`): every sample from t = 189 s on is that 1.94 GB plus
the deriver's slowly growing state, with no drop anywhere — 2 236 MiB at 189 s, 2 320 at
1 948 s, 2 358 at 3 150 s. So 2 352 MiB left ~0.5 MiB above what the process had already
reached by t = 3 038 s, and the next allocation of any size was fatal. §13.46 measures the
wrap as pieces anyway (the copies were O(n²) bytes for nothing) and reports what that does
and does not buy.

**What did not move.** The artifacts: sizes exactly as recorded, and the shared stream
(9 154 545 B), naming (10 968 B), index (36 292 B) and manifest (359 B) are `cmp`-identical
to the `sha6` reference copies. The 1.9 GB `.mm0`/`.mm1` from this run were compared by
size against the recorded reference and by the run's own piecewise derived-vs-declared
check; the full reference copies themselves were deleted in the earlier space reclaim, so
no `cmp` of the big files is offered for this run.

**The elapsed time is not a claim.** 3 323 s against §13.44's 3 385 s at 4 032 MiB is
inside this host's variance (§13.43 saw 2 290 s and 3 583 s on identical output), and the
patch removes an allocation, not work. Memory is the quantity measured here.

### 13.46 The proof wrap is pieces too: the floor is 2 352 MiB

§13.45's 2 352 MiB failure pointed at `proof = f"(ty_abs {proof})"`: each of the 12
binders copied the whole proof, and the twelfth copy ran with `body_ty`'s 1.94 GB still
resident. The copies are avoidable, so they are gone:

```python
proof = ["(ty_abs "] * len(binders) + [proof] + [")"] * len(binders)
```

`proof` is a piece list from the derivation on, and the only two consumers already iterate
pieces — `_put` streams them into `type.tmp`, and the `.mm1` write emits ` =\n  '`,
`_put(fh, proof)`, `;\n`. No join, no `''.join` of the wrapped form, so the 12 copies are
never materialized.

**Byte identity.** `scripts/check-lean-typing-proof` green, 12 artifacts across 3 modes,
goldens not re-recorded.

**The rerun.** Same row, same environment, `ulimit -v` in MiB, sampled every second:

| cap | outcome | peak VmSize | notes |
| ---: | --- | ---: | --- |
| **2 352** | **exit 0, 4 144 s** | **2 351 MiB** (t = 3 078 s) | peak RSS 2 325 MiB; same six artifacts |
| 2 304 | exit 1 at 2 054 s | 2 303 MiB (t = 902 s) | `MemoryError` inside the walk at `f"(ty_app …)"` (`:2760`), no artifact |

The cap that failed with the scalar wrap (§13.45, `MemoryError` at 3 945 s) now passes at
the same value, so the ns row's floor is **2 400 → ≤ 2 352 MiB**, a 48 MiB drop. That is
the size of the thing removed — twelve copies of a 4 306 318 B proof ≈ 48 MB — so the
change is real and small, exactly as §13.45's correction predicted. All six artifacts of
the passing run come out at the recorded sizes: `.mm0` 102 543 367 789 B, `.mm1`
102 547 674 107 B, stream 9 154 545 B, naming 10 968 B, index 36 292 B, manifest 359 B.

One step lower brackets the gain: at 2 304 MiB the run dies at 2 054 s in the derivation
itself, at `res, f"(ty_app {fproof} {aproof} {self.beta_ax[key]})"` (`:2760`) — not at the
wrap and not at the write — so the floor is somewhere in **(2 304, 2 352] MiB**, and the
failure has moved from after the walk back into it, next to the `body_ty` residency.

**What still sets the floor.** `body_ty` is ~1.94 GB of chunks, built at `:1400` and held
until `:1560`; at 2 352 MiB the run lives within ~1 MiB of the cap for the last third of
the walk. Spooling `body_ty` to disk like the declared type (compare it there, then free
it) is the next lever — §13.48 measures it.

### 13.47 Running the ns row: the documented recipe

The row every measurement from §13.36 on uses, written out so it need not be
reconstructed from prose. Environment first, then the address-space cap in MiB
(`ulimit -v` takes KiB; the probes above all used `cap * 1024`), then the command:

```bash
export LTP_OBLIG_SHARE=1 LTP_OBLIG_CHUNK=2147483648 LTP_EXPRS_CACHE=20000
ulimit -v $(( 768 * 1024 ))           # 768 MiB of address space
mkdir -p /some/out/dir
python3 scripts/lean-typing-proof \
  mm0/exports/BookProof.Ns.ChapterNsOuterFockSingleTime.ndjson \
  nsOuterFock_farisLavine_timeIndependent_singleTime \
  /some/out/dir --spine
```

**Why 768 MiB.** It is twice the tightest cap now measured to pass — 512 MiB,
peak 496 MiB (§13.48) — and less than a third of the 2 400 MiB this recipe
carried before `body_ty` was spooled (§13.47's own measured run, taken with the
floor at 2 352 MiB). 768 is not itself a probed cap: it sits between the 1 024
MiB run that passed at the new emitter and the floor §13.48 brackets at
(480, 512] MiB, and an address-space cap is monotone, so a run that fits 512
fits 768 with 256 MiB to spare.

**The recipe measured, not inherited.** This exact command, at the 2 400 MiB it
carried before §13.48, was run with the wrapped emitter of §13.46 and 1 s
sampling: **exit 0 in
2 293 s**, peak VmSize **2 347 MiB** (at t = 1 996 s), peak RSS 2 324 MiB, 53 MiB of
cap unused at the peak. All six artifacts came out at the recorded sizes and are
byte-identical (`cmp`) to the 2 352 MiB run's: `.mm0` 102 543 367 789 B, `.mm1`
102 547 674 107 B, stream 9 154 545 B, naming 10 968 B, index 36 292 B, manifest
359 B. So that cap was measured headroom rather than an extrapolation from 2 352 —
and the same command with the same environment is what §13.48 then re-measured at
1 024, 512 and 480 MiB, with the six artifacts again byte-identical to that run's.
The recipe above just takes the headroom the spool bought.

This is the row every probe from §13.36 on runs, but not the only row this document
follows. §13.49 gives the same treatment — measured peak, probed cap, copy-pastable
block — to the other five rows the sections below cite.

**What it costs.** 2 293 s in the 2 400 MiB run, against 3 323 s (§13.45, pre-wrap)
and 4 144 s (§13.46, 2 352 MiB) for the same artifacts, and 2 320–2 408 s for
§13.48's runs at 1 024, 576 and 512 MiB — the spread is host and I/O variance, not
a code difference, and the fastest run is not evidence of a speedup.
Output is ~205 GB: `.mm0` and `.mm1` at 102 543 367 789 / 102 547 674 107 B. On this
host's compressed pool the finished directory measured **6.9 GB on disk** against
its 205 GB apparent size; while the run is in flight it also holds `type.tmp`,
`value.tmp` and `bodytype.tmp` (1.94 GB each, §13.48) plus the ~98.6 GB
`axioms.tmp` spool, the four deleted before the run returns. Peak RSS on the
passing runs is ~475 MiB (§13.48), so the cap is address space, not
RAM-monitoring.

**What it produces.** Six artifacts — `.mm0`, `.mm1`, the obligations stream,
its index and manifest, and the naming file — at the sizes §13.46 records. The
`--spine` derivation is what makes the `.mm1` nontrivial; without it the run writes
the body assumed and is not the row this document is about.

### 13.48 Spooling the body type: the floor is 512 MiB

§13.46 ended with the body type as the thing setting the floor: `body_ty` was the
goal's type, built in memory at `:1400` as ~1.94 GB of chunks and held until the
artifacts were written. The declared type had already stopped living in memory —
`enc.spool(cur, ty_path)` writes it to `type.tmp` and the derivation compares the
two from disk (`_spool_eq`, §13.43). The body type is consumed the same way, so it
is spooled the same way:

```python
bt_path = _bodyty_path(stem)                 # <stem>_bodytype.tmp
bt_bytes = enc.spool(cur, bt_path)
stats(f"body type spooled ({bt_bytes} B)")
body_ty = bt_path
```

Nothing downstream joins it: `_put` streams `Path` pieces into the `.mm0` goal line
and the `.mm1` write, and `_pieces` iterates them for `_spool_eq`. The one join left
is the open-judgment axiom line of the body-assumed mode, which is a single axiom
line either way. `_pieces` now accepts a bare `Path` where it expected a list,
because a spooled term is exactly one piece. `bt_path` is unlinked beside `ty_path`
and `val_path`, and on both stopped-run paths, so the files a run leaves behind are
still the twelve the gate records — `_bodytype.tmp` is a temp, not a new artifact.

**Byte identity.** `scripts/check-lean-typing-proof` green: 12 artifacts across 3
modes, goldens not re-recorded. The gate does not cover the body-assumed mode, so
that mode was checked separately: `HEAD`'s script and this one were run on
`abs_re_inner_pairVec_le` from
`mm0/exports/BookProof.Toolbox.ChapterFockPairPerturbation.ndjson` without `--spine`,
and the two output directories are identical file for file (`diff -r` clean).

**The probes.** Same row, same environment, same 1 s sampling, `ulimit -v` in MiB:

| cap | outcome | peak VmSize | notes |
| ---: | --- | ---: | --- |
| 1 024 | exit 0, 2 408 s | 502 MiB (t = 2 092 s) | peak RSS 475 MiB |
| 576 | exit 0, 2 401 s | 502 MiB (t = 2 089 s) | peak RSS 475 MiB |
| **512** | **exit 0, 2 320 s** | **496 MiB** (t = 1 998 s) | peak RSS 469 MiB; 16 MiB spare |
| 480 | exit 1 at 1 819 s | 479 MiB (t = 1 652 s) | `MemoryError` in `subst0`'s memo (`:2482`), no artifact |

The floor is now **(416, 432] MiB** — §13.51 found the encoding memo's cap to be the
remaining spendable table and measured the bracket down from the (480, 512] MiB this
section established — against **(2 304, 2 352] MiB** before: the ns
row needs at most 512 MiB of address space where it needed 2 400, a drop of ~1 840
MiB, about 78 %. All six artifacts of the passing runs are byte-identical (`cmp`) to
the 2 400 MiB reference run's: `.mm0` 102 543 367 789 B, `.mm1` 102 547 674 107 B,
stream 9 154 545 B, naming 10 968 B, index 36 292 B, manifest 359 B.

**The peak stopped depending on the cap.** 1 024 and 576 MiB peak at the same
502 MiB, so what is resident is ~500 MiB of working set, not a limit the allocator is
pressing against; the caps above 512 only add unused room. What remains resident is
the export and the walk's own memo tables, and that is also where 480 MiB dies: the
failure is no longer at the write or next to a giga-byte term but inside the
derivation's substitution memo (`self._subst_memo[key] = out`), which `MEMO_MAX`
bounds. That looked like the next lever if a lower floor was wanted; §13.50 measured
it and found it null — the memos are 2.6 MB of the 469 MiB peak, and the bracket
(480, 512] MiB stood at either memo size — and §13.51 moved the floor with the
encoding memo instead, to (416, 432] MiB.

**The cost of that.** The run needs ~3.9 GB more disk while it is in flight — a third
1.94 GB spool beside `type.tmp` and `value.tmp`, all removed before a passing run
returns. A failing run is unchanged in kind and worse in size: it has always left its
spools behind (`type.tmp`, `value.tmp`, the partial `axioms.tmp`), and now leaves
`bodytype.tmp` with them — 1.94 GB more on the crash path, which is 2 % of the ~89 GB
that path already strands. A probe that fails is cleaned up by hand.

### 13.49 The other rows this document follows, with their commands

§13.47 wrote the `nsOuterFock…singleTime` row out because every probe from §13.36 on
runs it. It is not the only row the document follows, and the recipe does not carry
over verbatim: the environment is the same, but each row's cap and mode are its own.
Each row below was run on this host with §13.47's environment, one-second sampling of
`VmSize`/`VmRSS`, `LTP_CENSUS=1` for the split, once uncapped (8 GiB, to read the peak)
and then at the cap written in its block. **Every cap below is a run that finished**,
not an arithmetic headroom on the peak, and the peak column is what that uncapped run
reached:

| row | file under `mm0/exports/` | peak VmSize at 8 GiB | cap probed | wall clock at the cap | `.mm0` bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| `dense_range_add_relBounded` | `BookProof.Toolbox.ChapterKatoRellichRelative.ndjson` | 1 812 MiB | 2 048 MiB | 126 s | 13 396 035 927 |
| `equiv_pgLp` | `BookProof.Sm.ChapterSmComparisonEsa.ndjson` | 825 MiB | 1 024 MiB | 149 s | 4 354 934 901 |
| `abs_re_inner_pairVec_le` | `BookProof.Toolbox.ChapterFockPairPerturbation.ndjson` | 532 MiB | 768 MiB | 29 s | 1 041 771 375 |
| `brst_leakage_bound` | `BookProof.Sirk.ChapterSirkRestart.ndjson` | 219 MiB | 384 MiB | 6 s | 242 162 576 |
| `multiShiftSeq_succ` | `BookProof.Sirk.ChapterSirkMultiShift.ndjson` | 19 MiB | 128 MiB | 1 s | 1 012 315 |

The environment trio, unchanged across all five:

```bash
export LTP_OBLIG_SHARE=1 LTP_OBLIG_CHUNK=2147483648 LTP_EXPRS_CACHE=20000
```

`dense_range_add_relBounded` — the §13.31 row, the largest of these at 13.4 GB, and the
one whose cost was the context rebuild at every leaf:

```bash
ulimit -v $(( 2048 * 1024 ))
mkdir -p /some/out/dense
python3 scripts/lean-typing-proof \
  mm0/exports/BookProof.Toolbox.ChapterKatoRellichRelative.ndjson \
  dense_range_add_relBounded /some/out/dense --spine
```

`equiv_pgLp` — 4.35 GB of `.mm0`, the row §13.28's clock table names:

```bash
ulimit -v $(( 1024 * 1024 ))
mkdir -p /some/out/equiv
python3 scripts/lean-typing-proof \
  mm0/exports/BookProof.Sm.ChapterSmComparisonEsa.ndjson \
  equiv_pgLp /some/out/equiv --spine
```

`abs_re_inner_pairVec_le` — the row `scripts/check-lean-typing-proof` uses for byte
identity, and §13.31's gigabyte-scale `cmp`:

```bash
ulimit -v $(( 768 * 1024 ))
mkdir -p /some/out/smoke
python3 scripts/lean-typing-proof \
  mm0/exports/BookProof.Toolbox.ChapterFockPairPerturbation.ndjson \
  abs_re_inner_pairVec_le /some/out/smoke --spine
```

`brst_leakage_bound` — 242 MB of `.mm0`, and the row whose uncapped emitter time §13.29
records:

```bash
ulimit -v $(( 384 * 1024 ))
mkdir -p /some/out/brst
python3 scripts/lean-typing-proof \
  mm0/exports/BookProof.Sirk.ChapterSirkRestart.ndjson \
  brst_leakage_bound /some/out/brst --spine
```

`multiShiftSeq_succ` — 1 MB, the smallest row the document follows; it is here because
§13.30 and §13.31 use it for `cmp` checks, not because it is expensive:

```bash
ulimit -v $(( 128 * 1024 ))
mkdir -p /some/out/multishift
python3 scripts/lean-typing-proof \
  mm0/exports/BookProof.Sirk.ChapterSirkMultiShift.ndjson \
  multiShiftSeq_succ /some/out/multishift --spine
```

**Why these caps and not tighter ones.** Only the `nsOuterFock…singleTime` row has a
probed floor (§13.48 brackets it at (480, 512] MiB). For these five rows the cap is a
single passing measurement with the peak quoted beside it, so the slack is visible:
`dense` peaks 186 MiB under its cap, `equiv` 182, the smoke row 237, `brst` 178,
`multiShiftSeq_succ` 108. Dropping them closer to the peak is exactly the §13.48
procedure, row by row; nothing here claims a floor.

**What the split says about them.** The census's synthetic-node table dominates every
one of these rows — 868 MB of it on `dense`, 220 MB on `equiv`, 77 MB on the smoke row —
because each node of the export becomes a synthetic term before any proof is built. The
two rewrite memos are small on all five (63 MB together on `dense`, 42 MB of that the
substitution memo), and the context memo is 190 MB on `dense` only, which is the row
where §13.31 measured 648 307 lookups for 163 distinct contexts. So the memos bound by
`MEMO_MAX` are not what these rows need room for — that is the lever §13.50 measures on
the row that does hit them.

**What was checked and what was not.** Sizes are `ls -l` on the artifacts of the passing
runs; wall clocks were taken while the §13.50 probe was also running, so they read slow
rather than fast, and the peaks are the measurement that matters. Byte identity against
the artifacts the document quotes was not re-established here: the `.mm0` byte counts in
the table are this host's, and they match the numbers §13.31 and §13.30 record for
`dense_range_add_relBounded` and `abs_re_inner_pairVec_le` exactly.

### 13.50 The substitution memo is not the floor: `MEMO_MAX` measured

§13.48 ended by naming the substitution memo as the next lever, since the 480 MiB
failure was inside `subst0`'s memo write rather than in any of the spooled buffers.
That lever was then measured instead of assumed. `MEMO_MAX` (the bound on both the
substitution and the lift memo, default 1 000 000) is now overridable per run —
`LTP_MEMO_MAX=…` — so the probe does not need an edit and every recorded artifact
keeps the default's behaviour. Two runs at the ns row's bracket:

| cap | `LTP_MEMO_MAX` | outcome | peak VmSize | wall clock |
| ---: | ---: | --- | ---: | ---: |
| 384 | 100 000 | exit 1 at 435 s | — | `MemoryError` in `infer`, the `ty_app` f-string (`:2786`) |
| **512** | **100 000** | **exit 0, 2 344 s** | **497 MiB** (t = 2 025 s) | peak RSS 469 MiB |
| 512 | default | exit 0, 2 320 s | 496 MiB (t = 1 998 s) | peak RSS 469 MiB (§13.48) |

**The lever is null.** Ten times less memo does not buy the floor: 384 MiB still dies,
now inside `infer` instead of `subst0`, and at 512 MiB the peak is the same 496–497 MiB
byte for byte within one MiB — while the run costs 24 s (1.0 %) more, because the memo
misses are recomputed. The bracket stays **(480, 512] MiB** at either memo size, and
`MEMO_MAX` is left as a probe knob, not a lever.

**Why nothing was left to win.** The 512 MiB census (memo at 100 000, so the memos are
at their smallest) accounts for the peak:

| component | MB |
| --- | ---: |
| export parse table | 71.6 |
| synthetic nodes | 102.7 |
| encoding memo | 67.1 |
| context memo | 29.3 |
| lift memo | 1.3 |
| substitution memo | 1.3 |
| largest proof | 4.3 |
| peak RSS | 469 |

The two rewrite memos together are 2.6 MB of 469 — 0.6 % of the footprint. The three
tables that matter (export 71.6, synthetic nodes 102.7, encoding memo 67.1) are 241 MB
and none of them is what `MEMO_MAX` bounds; the context memo, 29.3 MB, is the one that
moves with the cap at all (190 MB on the `dense` row, §13.49). Shrinking the rewrite
memo past 100 000 would trade more recomputation for no measurable peak, which is
exactly what the 512 MiB pair shows.

**What this costs in artifacts.** `.mm0`, `.mm1`, and the naming table are byte-identical
between the two 512 MiB runs (`cmp`), so the emitted proof does not depend on the memo
size. The obligation sidecar does: its index/manifest/part differ, 6 of the 580
substitution records change (e.g. `ax_subst_574` is 70 731 characters with the memo at
its default and 88 357 at 100 000 — the record re-inlines a subterm the memo was
sharing), and the manifest's `bytes` field moves 9 154 545 → 9 381 765. So the knob is
safe for the artifacts the document's checks compare, and *not* safe for a
sidecar-level comparison against a recorded run — which is why it stays an environment
variable that no default path sets.

**What is still open.** The floor is now set by the export's own tables, so the next
candidate levers are the synthetic-node table (102.7 MB) and the encoding memo
(67.1 MB), neither of which has been probed. Nothing here claims a lower bracket.

(Census caveat, added with §13.51: the 102.7 / 29.3 lines above come from the
`LTP_MEMO_MAX=100 000` run, not from a default-memo run, so they are not comparable
with a default census. The default-memo census on the same row reads 93.7 synthetic
nodes and 18.5 context memo.)

### 13.51 The encoding memo is the floor: `ENC_MEMO_BYTES` measured, bracket (416, 432]

§13.50 left two candidates. Both were probed. One is a lever and moves the floor by
**80 MiB**; the other has no knob at all, and the probe says why.

**The encoding memo is the lever.** `ENC_MEMO_BYTES` (default `64 << 20`) bounds the
cache of encoded strings keyed by expression id. A miss re-encodes the term — it costs
time and changes nothing, because the encoding of a node is a pure function of the
node. That is the property the substitution memo lacks: shrinking *that* memo changed
6 of the 580 substitution records in the sidecar (§13.50), while this one cannot change
any emitted byte. It is now overridable as `LTP_ENC_MAX`, the default untouched, so
recorded artifacts keep the behaviour they were produced with.

| cap | `LTP_ENC_MAX` | outcome | peak VmSize | peak RSS | wall clock |
| ---: | ---: | --- | ---: | ---: | ---: |
| 400 | 2 MB | exit 1 at 1 706 s | 399 MiB (t = 1 613 s) | 373 MiB | `MemoryError` in `mk` → `LazyExprs.__setitem__`, `extra[eid] = d` (`lean2mm0:351`) |
| 416 | 2 MB | exit 1 at 2 244 s | 415 MiB (t = 1 794 s) | 388 MiB | `MemoryError` in `subst0`'s memo write (`:2499`) |
| **432** | **2 MB** | **exit 0, 2 879 s** | **431 MiB** (t = 2 088 s) | 405 MiB | |
| 448 | 2 MB | exit 0, 2 567 s | 440 MiB (t = 2 237 s) | 412 MiB | |
| 480 | 2 MB | exit 0, 2 590 s | 442 MiB (t = 2 252 s) | 414 MiB | |
| 480 | default | exit 1 at 1 819 s | 479 MiB (t = 1 652 s) | — | `MemoryError` in `subst0`'s memo write (`:2482`, §13.48) |
| 512 | default | exit 0, 2 320 s | 496 MiB (t = 1 998 s) | 469 MiB | §13.48 |

**The bracket moves from (480, 512] to (416, 432] MiB** — 80 MiB off the top of the
bracket, 64 MiB off the bottom, for a 32× smaller encoding cap. It costs wall clock:
2 590 s at 480 MiB against 2 320 s at
512 MiB with the default, +270 s (+11.6 %), all of it re-encoding. The 432 MiB pass is
slower still (2 879 s) because at that cap the run spends its peak phase pinned to its
ceiling; compare wall clocks only within one cap, and treat the tight-cap ones as noisy.
The 416 and 400 rows were run concurrently on the same host, so their clocks are not
comparable to the rest — their peaks and failure sites are.

**Artifacts are byte-identical, all six.** At 480, 448 and 432 MiB, `cmp` reports
`.mm0`, `.mm1`, the naming table, and the three obligation-sidecar files identical to
the 512 MiB default reference. The substitution-memo knob changed the sidecar; this one
does not touch it, because a re-encoded string is the same string. So `LTP_ENC_MAX` is
a safe probe knob — and still not a default change: the 11.6 % wall clock is real, and
the default is what every recorded artifact was produced with.

**The census, measured with the lever on** (identical at 432, 448 and 480): export parse
table 71.6 MB, synthetic nodes 93.7, encoding memo 2.3, context memo 18.5, obligation
list 0.3, lift memo 1.3, substitution memo 10.5, largest proof 4.3, 20 478 context
lookups (20 392 hits), peak RSS 404–414. The encoding memo's 67.1 → 2.3 MB is the whole
win; nothing else moves, which is why the floor lands where the cap stops being spent
on cached strings. (A smoke row, `abs_re_inner_pairVec_le`, shows the same shape at
small scale: peak 540 → 511 MiB, encoding memo 67.5 → 2.2 MB, synthetic nodes 76.7 and
context memo 27.8 on either side of the change — the lever is exactly its own table and
nothing else.)

**The synthetic-node table has no knob, and the probe says so.** Two things were
measured, and neither is an assumption:

1. *It cannot be reduced from outside.* `ex.exprs.extra` is consulted by
   `LazyExprs.__getitem__` before the export's own `_off` array, keyed by the id the
   emitter mints for each synthesized node, and nothing ever deletes from it. Unlike
   the encoding memo (a cache whose loss only costs time) and the rewrite memos (whose
   bound only costs recomputation), dropping an entry here hands later readers a
   different node — so no environment variable can bound it. At 400 MiB the failing
   write is literally `extra[eid] = d` (`lean2mm0:351`), i.e. below 416 MiB this table
   is what the run dies on.
2. *Content deduplication is the only candidate, and the census understates it by ~2.4×.*
   `LTP_CENSUS_DUPS` now reports distinct-by-content against minted entries. On the smoke
   row (`abs_re_inner_pairVec_le`, 76.7 MB table): 170 592 minted, 119 643 distinct —
   30 % of the table is the same node re-minted, one content 5 293 times. Scaling that
   share to the ns row's 93.7 MB gives ~28 MB, and that is an arithmetic estimate, not a
   measurement. It is also wrong in the safe direction: the census keys on
   `hash(repr(rec))`, and a record's `repr` carries the **ids** of its children, so two
   equal subtrees reached through different ids count as distinct. Real interning on that
   same row merges the 170 592 mintings into **12 761** nodes, not 119 643 (§13.52), and
   on the ns row it takes the table 93.7 → 26.4 MB. The estimate is kept here as the
   record of what a census can and cannot see; the measurement is §13.52.

**What is next.** The floor at (416, 432] MiB is now set by three live, id-addressed
tables that the emitter never evicts (export 71.6 + synthetic 93.7 + encoding memo 2.3,
plus the context memo at 18.5). Moving it further needs a change to how nodes are
represented or retained, not another environment variable — and §13.52 does move it, to
368 MiB (the floor brackets at (360, 368]), by interning the synthetic table.

### 13.52 Interning the synthetic table: measured, neutral for the proof, not for the sidecar

§13.51 called the synthetic-node table the part of the floor no environment variable
could reach, and estimated content deduplication at ~28 MB. That estimate came from
`LTP_CENSUS_DUPS`, whose key is `hash(repr(rec))` — and a node's `repr` carries the ids
of its children, so the census counts equal subtrees reached through different ids as
different nodes. Interning is transitive by construction: once the children have one id,
the parents compare equal, and duplication collapses level by level. So the census was
not a measurement of what deduplication can recover, and the probe below is.

**The knob.** `LTP_DEDUP_NODES=1` makes `Deriver.mk` intern synthetic nodes by content:
`repr(d)` is the key, an existing id is returned on a hit, otherwise the id is minted as
before. Default off, so every default-mode artifact and the golden file stay what they
were. The interning index is live memory and is inside every peak below; it is small here
(tens of thousands of keys against a 90 MB table), unlike an index over *all* expressions.

**The ns row.** Same command and env trio as §13.51, `LTP_ENC_MAX=2 MB`, with
`LTP_DEDUP_NODES=1` added:

| run | cap | exit | peak VmSize | peak RSS | synthetic nodes | context memo | subst memo | wall clock |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| §13.51, no dedup | 432 MiB | 0 | 431 MiB | 404 MB | 93.7 MB | 18.5 MB | 10.5 MB | 2 879 s |
| dedup | 432 MiB | 0 | 361 MiB | 333 MB | 26.4 MB | 8.5 MB | 5.2 MB | 2 617 s* |
| dedup | 416 MiB | 0 | 362 MiB | 331 MB | 26.4 MB | 8.5 MB | 5.2 MB | 2 617 s* |
| dedup | 384 MiB | 0 | 363 MiB | 333 MB | 26.5 MB | 8.5 MB | 5.2 MB | 3 742 s† |
| dedup | 368 MiB | 0 | 363 MiB | 334 MB | 26.5 MB | 8.5 MB | 5.2 MB | 3 761 s† |
| dedup | 360 MiB | 1 | 357 MiB | 328 MB | — | — | — | 3 611 s† |
| dedup | 352 MiB | 1 | 351 MiB | 323 MB | — | — | — | 4 524 s† |
| dedup | 320 MiB | 1 | 319 MiB | 291 MB | — | — | — | 943 s† |

†Not comparable to the others: these ran under host memory pressure and contention (see
the clock note under the 384 MiB run). The 360 MiB row has no census because the census
prints after the copy that failed.

\*The two dedup runs ran concurrently, two cores, so their clocks are comparable to
each other (2 615.1 s and 2 615.9 s of emitter time) and not to the single 2 879 s run;
the probe measures memory, and does not claim a speedup. What it does measure is that
416 MiB — the cap §13.51 recorded as a `subst0` memo failure — now completes, with 362 MiB
of reservation at the peak instead of 431. So the bracket (416, 432] from §13.51 becomes
*at most 416* on the passing side; the failing side below it is untested, and a 384 MiB
probe is the next step rather than an assumption. That probe was then run, and it passes, together with the two caps below it.

**384 MiB.** A third dedup run at a 384 MiB cap completes too: exit 0, peak 363 MiB
`VmSize` at 3 582 s of 3 742 s, peak RSS 333 MB, and the same six files. Their spelling and
their content are identical to the 416 MiB run — `cmp` reports `.mm0` (102 543 367 789 B),
`.mm1` (102 547 674 107 B), naming, index and manifest identical, so the sidecar is again
5 645 247 B with the same 580 records, `ax_subst_0` … `ax_subst_579`. 363 MiB is the highest
peak of the four runs (416 and 432 both peaked at 361–362), which is the expected shape
when the cap is close: the emitter's peak grows into the room it is given, by a few MiB,
before it is refused.

The clock is not comparable to the table: the run shared the host with a build, the kernel
ran out of memory at 21:06 (swap fully consumed; it killed three Firefox content processes
and an `ld.gold`), and this run's 3 742 s is 43 % longer than the 2 617 s dedup runs above
at an unchanged emitter workload. The run's own peak stayed at ~330 MB throughout, so the
memory the host ran out of was not this probe's; the sample series and the summary were
written to completion, and the run was not what was killed. Operationally the lesson is
only about scheduling: a memory probe and a build should not share a machine, because the
probe's cap does not bound the rest of it.

**The failing side: 368 passes, 360 dies.** (This paragraph records the state *before*
§13.55 removed the tail's last megabyte-sized allocation; there, 360 passes.) Two more
probes, the same command and env trio, ran concurrently at caps 368 and 360 MiB. 368 completes: exit 0, peak 363 MiB
`VmSize` at 3 609 s of 3 761 s, peak RSS 334 MB. 360 does not: exit 1 at 3 611 s, peak
357 MiB `VmSize`, peak RSS 328 MB. Both spent the same time in the derivation (3 609 s),
so nothing earlier in the run changed — the difference is in the tail, and it is not a
table.

The traceback names where the room ran out:

```
File "scripts/lean-typing-proof", line 1660, in main
  shutil.copyfileobj(spool, fh, 1 << 20)
MemoryError
```

That is the final copy of the spooled axioms into the artifact, and the `1 << 20` is the
copy buffer: under a 360 MiB address-space ceiling, a derivation that has already reached
357 MiB cannot allocate one more MiB. So the floor of this row at the current emitter is
set by the size of the last allocation, not by any of the live tables — with 368 MiB it
fits with 5 MiB to spare.

**352 and 320 MiB fail, and earlier in the run.** Two further probes at 352 and 320 MiB
confirm the descending side, and they show it is not one wall:

| cap | exit | peak VmSize | peak RSS | elapsed | where it ran out |
| ---: | ---: | ---: | ---: | ---: | --- |
| 352 MiB | 1 | 351 MiB | 323 MB | 4 524 s | `_spool_eq`, `yield block` (the tail comparison) |
| 320 MiB | 1 | 319 MiB | 291 MB | 943 s | `infer`, building a `(ty_app …)` proof string |

At 352 MiB the derivation completes and the run dies in its equality spool, as the 360 MiB
run does in the artifact copy; at 320 MiB it dies in the derivation itself, at the
fifteenth minute. Each failure is an allocation of a proof string or a copy block that no
longer fits, so the last few MiB of this bracket are not about how many nodes are retained
— 320 and 368 hold the same tables — but about how much room the tail's transient
allocations need once the ceiling is close. The 352 MiB elapsed time is not a performance
measurement: the process sat at its ceiling for its last twenty minutes, so the run is a
slow failure, not a slow success.

**The bracket.** The smallest cap that completes the row is 368 MiB, and 360 MiB fails, so
the floor at the current emitter is **(360, 368] MiB**, down from §13.51's (416, 432] — a
48 MiB reduction, with 363 MiB of reservation at the peak instead of 431. Below 360 the
failure moves earlier in the run, which is what makes 368 rather than, say, 344 the
interesting number: the tables are the same at both ends; only the transient room differs.

Two tables move besides the one the knob names: context memo 18.5 → 8.5 MB and
substitution memo 10.5 → 5.2 MB. Neither is interned — their entries are keyed by ids and
values, and fewer distinct ids means fewer distinct keys to hold. Export parse 71.6,
encoding memo 2.3, obligation list 0.3 and the largest proof are unchanged.

**Byte identity, for the proof.** `cmp` reports `.mm0` (102 543 367 789 B), `.mm1`
(102 547 674 107 B) and the naming table identical to `cap-432-enc2` — the no-dedup
reference of §13.51 — and the 416 MiB run identical to the 432 MiB run in all six files.
So for the proof artifacts, interning is neutral at the 432 MiB cap.

**Not neutral for the obligation sidecar.** Its three files differ: `part-000.jsonl`
9 154 545 → 5 645 247 B, `index.jsonl` 36 292 → 36 076 B, `manifest.json`'s byte counts
with it. The difference is spelling, not content, and that was checked rather than
asserted: both runs carry the same 580 substitution obligations, in the same order, with
the same ids and kinds; expanding each record's node table and comparing the three terms
`(b, x, r)` after expansion gives 580 of 580 identical triples, and 580 distinct triples
on either side (no obligation was merged away). What shrinks is the node table the
records are spelled against — 469 589 entries → 278 281 — and which index names an equal
node: with interning, the redex `r` of a substitution obligation *is* the node the
conclusion already used, where before it was a fresh copy of it.

That matters because `scripts/lean-typing-proof.golden.tsv` records
`shared/…_obligations.jsonl`: defaulting interning on would re-baseline the byte-identity
gate for a spelling change, so the knob stays an env-gated probe like `LTP_ENC_MAX`, and
the sidecar is the one place the two differ. §13.53 moves the sharing to the writer,
where the difference disappears.

**The smoke row, and why its ratio does not transfer.** `abs_re_inner_pairVec_le` at its
768 MiB cap, with and without the knob (same env trio, `LTP_CENSUS` on): synthetic nodes
76.8 → 6.2 MB, peak RSS 573 → 493 MB, wall 32.2 → 31.1 s, 170 592 mintings → 12 761
nodes (92.5 % of the table was re-minting). The ns row recovers 72 %. Node-level
duplication is a property of the derivation being replayed, not of the emitter, so the
smoke ratio is not a scale factor — which is the same lesson the ~28 MB estimate carried,
one level down.

### 13.53 Sharing by content in the writer: the sidecar stops depending on interning

§13.52 left one loose end: interning is neutral for the proof and changes the sidecar, and
the sidecar is what `scripts/lean-typing-proof.golden.tsv` records, so the memory win
could only be had by re-baselining the byte-identity gate on a spelling change. The
spelling was never the point — the sharing table is keyed by *expression id*, so two ids
holding structurally equal nodes are written twice, and whether interning collapsed those
ids was the deriver's business leaking into a certificate.

**The knob, and where it lives.** `LTP_SHARE_DEDUP=1` keys the shared table on the
rendered entry instead of the id. Each entry is built only after its children's indices
exist and those indices are already canonical, so the entry string *is* the node's
content: equal subtrees reach the same index and the later id simply points at the
earlier one. The cost is one dict lookup per node — no `repr` of a subtree, no second
pass — and one dict per certificate, cleared in `_sh_reset` because a record's numbering
restarts there. It is now the default (§13.53's last paragraph is that decision);
`LTP_SHARE_DEDUP=0` still produces the pre-13.53 bytes, which is how the measurement
below was taken and how the old line can be reproduced.

**Measured on the smoke row** (`abs_re_inner_pairVec_le`, shared mode, the record the
golden file pins):

| run | sidecar | sha256 | `.mm0` | `.mm1` |
| --- | ---: | --- | ---: | ---: |
| control (`LTP_OBLIG_SHARE=1` only) | 10 349 935 B | `bf627caf…` | 1 041 771 375 B | 1 075 343 397 B |
| `LTP_SHARE_DEDUP=1` | 4 258 753 B | `97d7337a…` | same | same |
| `LTP_SHARE_DEDUP=1 LTP_DEDUP_NODES=1` | 4 258 753 B | `97d7337a…` | same | same |

The control reproduces the golden line exactly, so the knob is off by default in the
artifact and in the gate. Rows two and three are byte-identical to each other: that is
the property §13.52 could not get — once the writer owns the spelling, id interning no
longer moves this artifact at all, so the deriver can own its memory without owning the
certificate.

**More than interning recovered, and that is the diagnosis.** Interning alone gave
5 289 891 B on this row (§13.52); keying on content gives 4 258 753 B, because an export's
own ids can hold structurally equal nodes that `Deriver.mk` never mints and so never
interned. It is the same duplication one level up, found by looking at the writer rather
than the allocator.

**Neutral, checked rather than asserted.** `scripts/oblig-expand` expands both the control
and the content-shared stream to the historical record form: 1 012 915 095 B each, `cmp`
identical — the same obligations, the same `(b, x, r)` terms, spelled against fewer table
entries. (That expanded size is also `default/…_obligations.jsonl` in the golden file: the
shared encoding expands to the unshared artifact, which is what makes the two modes one
format.)

**What the re-record cost: one line.** `check-lean-typing-proof --record` after flipping the
default changed exactly one entry of `scripts/lean-typing-proof.golden.tsv` —
`shared/abs_re_inner_pairVec_le_typing_obligations.jsonl`, 10 349 935 B `bf627caf…` →
4 258 753 B `97d7337a…` — and nothing else in any mode, since `default` and `stop` write the
expanded record and never reach `tree_share`. The eleven other artifacts, including both
large `.mm0`/`.mm1` pairs, are unchanged, so the byte-identity gate is still pinning the
proof itself: what moved is one sidecar's table bookkeeping, in the smaller direction, and
the `[run]` lines show the same 1 041 771 375 / 1 075 343 397 B outputs as before. With
this in place `LTP_DEDUP_NODES` can be defaulted on with no further byte change — the whole
of §13.52's memory win on the ns row, for free.

**Defaulted on.** It is now the default in the script, and the claim above was checked
rather than assumed on the way: unset, `scripts/check-lean-typing-proof` still reports
12 artifacts across 3 modes matching the golden, so interning moves no byte in `shared`,
`default` *or* `stop` — a broader neutrality than §13.52 could show, because the modes
that never reach `tree_share` are exactly the ones where an id-keyed structure could have
leaked a change. `LTP_DEDUP_NODES=0` still reproduces the pre-13.53 deriver, which is the
432 MiB configuration §13.51 measured and the control §13.55 quotes.

### 13.54 Sharing repeated subterms as MM0 `def`s: 2.94×, and 3.12× with interning on

The certificates of §13.51–13.53 are repetitive rather than deep: the smoke row's
467 710 assumptions carry only 2 690 distinct bodies, and its largest axioms repeat the
same subterm on one line. So the encoder can pay a term once and name it. Under
`LTP_DEF_SHARE=<min bytes>` a subterm whose expansion is at least that many bytes becomes
a nullary `def sdK: Term = $ … $;`, written before any use of it, and every use site is
three tokens instead of tens of kilobytes. Unset, the emitter takes the byte-identical
default path and the golden gate confirms it.

**The rules, because each one is a way this could be wrong.** Interning is decided at a
node's *first* use by expanded size alone, so the same expression always encodes to the
same text. Bodies are emitted in reverse first-use order against a `live` set of names
already written, so no body refers forward. `digest()` — the hash deciding when two types
share a `ty_deq` obligation — keeps hashing the expanded text: hashing the name instead
turned 7 923 identical conversions into extra `ty_deq` assumptions (measured while
building this). And `Enc.spool` does not intern at all, because the declared type on disk
is compared byte for byte with a wrap the run reconstructs (§13.42), and a reconstruction
can never carry the name of the whole type.

**Measured on the smoke row** (shared mode, `BookProof.Toolbox.ChapterFockPairPerturbation`,
`abs_re_inner_pairVec_le`, `--spine`):

| run | `.mm0` | `.mm1` | defs | sidecar |
| --- | ---: | ---: | ---: | ---: |
| default | 1 041 771 375 B | 1 075 343 397 B | — | 1 012 915 095 B |
| `LTP_DEF_SHARE=1024`, interning off | 354 580 487 B (2.94×) | 388 152 509 B (2.77×) | 1 694 | 4 258 753 B |
| `LTP_DEF_SHARE=1024`, interning on (default) | 334 175 929 B (3.12×) | 367 747 951 B (2.92×) | 1 560 | 4 258 753 B |

The last row is the one the current script produces for this command, and the middle row
is the same command with `LTP_DEDUP_NODES=0`: it reproduces 354 580 487 B and 1 694 defs
exactly, so the 20 MB between them is interning, not noise. The two layers compose
because interning hands the encoder fewer distinct ids to reach a first use — 1 560
defs instead of 1 694 — and their bodies are then written against a smaller node table.
Neither layer shrinks the sidecar here: the obligations are the same 467 710 assumptions,
of which 1 279 constant types and 1 256 substitutions, and sharing compresses the *text*
of a derivation, not its obligations.

**Content is unchanged, checked outside this script.** Expanding every `sdK` back into
its uses and dropping the `def` block gives 980 180 332 B of non-comment text on both
sides, `cmp` clean; and a slice of the shared artifact — both theories with their
`import` lines stripped, the header, the payload declarations, the def block and the
first 2 000 axioms (215 219 297 B) — compiles with `mm0-rs` (`3 sorts, 2146 term/def,
2026 ax/thm`, 1 887 232 B `.mmb`) and re-checks in `mm0-c` in 1.6 s. The full artifact
was not elaborated: 2 000 axioms cost 140 s, so the run reports a slice rather than an
extrapolation. `docs/mm0-setmm-coverage.md` §9.2 records both checks and the trap that
looks like a defect and is not (`mm0-rs compile` takes its output second positional;
`-o` is accepted silently and writes nothing).

**Across the book, sampled by size.** The full book cannot be measured as one number: 19
authored rows are marked `emit` in the sweep precisely because each exceeds the emitter's own
10 GiB / 5 400 s budget, and those were not re-emitted. What was measured is a six-row sample
spanning 7 → 666 943 rule applications, each row emitted twice — everything else held equal,
`--spine`, the same env trio — and each pair re-elaborated (`mm0-rs compile`) and re-checked
(`mm0-c` against the artifacts' own statements, theory in front of both):

| rules | row | `.mm0` default | `.mm0` shared | cut | defs | re-checked |
| ---: | --- | ---: | ---: | ---: | ---: | --- |
| 7 | `ChapterSirkTrotterKato.StrongResolventConvergence` | 48 388 B | 48 531 B | 1.00× | 1 | both, `mm0-c` exit 0 |
| 27 | `YangMillsHermite.idxD.eq_1` | 17 219 B | 17 269 B | 1.00× | 0 | both, `mm0-c` exit 0 |
| 321 | `ChapterA3o.projAnti` | 83 807 B | 83 857 B | 1.00× | 0 | both, `mm0-c` exit 0 |
| 4 777 | `ChapterSirkMultiShift.multiShiftSeq_succ` | 1 012 315 B | 1 013 710 B | 1.00× | 48 | both, `mm0-c` exit 0 |
| 6 860 | `FarisLavine.essentiallySelfAdjointOn_of_farisLavine` | 67 199 500 B | 53 831 176 B | **1.25×** | 309 | both, `mm0-c` exit 0 |
| 666 943 | `QuantumGravity3DGauge.ccr_poly` | 222 469 921 B | 167 243 432 B | **1.33×** | 2 262 | both (`135 856` ax/thm), `mm0-c` exit 0 |

The cut is not monotone in anything the header states: below ~5 000 rules the `def` block
costs 50–144 B and buys nothing, because a small row has no repeated large subterm — the
threshold is a *floor* on body size, not a decision that sharing pays. Making it pay would
take a second pass over a spool that is 100 GB at the ns row, which is why the knob is left
honest about the small-row cost. The two rows that do pay are the ones the smoke row predicted:
309 defs at 6 860 rules (1.25×) and 2 262 at 666 943 (1.33×), against 1 560 defs and 3.12× on
the smoke row's 467 710 assumptions — the ratio tracks how much of a derivation's text is the
same subterm repeated, not the row's rule count. The `.mm1` moves with the `.mm0` in every row
(e.g. 67 340 212 → 53 971 888 B), never by a different factor.

**Two defects the sweep found, both in shared mode only.** (1) `derived type is not the
declared type`: the Π-spine peel joined binder domains into a wrap that is compared byte for
byte with the spool, and a spool never interns (§13.54's third constraint) — so an interned
domain put `sdK` in the wrap against its expansion on disk. `Enc.expanded()` now encodes the
domain with `_ds_off` set. (2) `def sd2: Term = $ sd2 $;` (`mm0-rs`: `variables {sd2}
missing from dependencies`): `Enc.enc` memoised every return value including a name, and
`write_defs` read the body back out of that memo. A shared name is no longer memoised; the
cached text is always the encoding. Both were invisible in the smoke row — its first-use
order never repeats a binder domain and its def bodies were large enough that the memo was
full — and both are now covered by the sample above. The fixes do not move the smoke row's
bytes (re-measured after them: 334 175 929 B / 367 747 951 B, the golden values), which is
the check that they changed a defect and not the format.

**It is the default now, at a 1024 B threshold.** The artifact format is a contract and
the golden file pins its bytes, so this was a re-record rather than a side effect:
`LTP_DEF_SHARE=0` reproduces the pre-13.54 bytes exactly, any other value sets the
threshold, and an empty value still reads as off. Six of the gate's twelve artifacts moved
and six did not:

| artifact | before | after |
| --- | ---: | ---: |
| `default/…_typing.mm0` | 1 041 771 375 B | 334 175 929 B |
| `default/…_typing.mm1` | 1 075 343 397 B | 367 747 951 B |
| `shared/…_typing.mm0` | 1 041 771 375 B | 334 175 929 B |
| `shared/…_typing.mm1` | 1 075 343 397 B | 367 747 951 B |
| `stop/…_axioms.tmp` | 119 011 463 B | 9 825 150 B |
| `stop/…_stopped.mm0` | 154 877 865 B | 49 197 303 B |

The `.mm0` and `.mm1` move together because both carry the same `def` block (a pair that
disagreed about `sdK` would not elaborate), and the two sidecars in `default` and `stop`
keep their bytes *and* their hashes — that is the check below, not a coincidence.

**The sidecar had to be taught to expand.** The first re-record moved eight artifacts
instead of six: the obligation JSON went 1 012 915 095 → 741 570 001 B because its `lhs`
and `rhs` fields are the same term text the artifact spells, and the emitter shared them
too — one line carried `"rhs": "sd5"` with no `def` block anywhere in a `.jsonl` that
`scripts/lean-net-cert` reads on its own. A dangling name in the one file meant to be
consumed standalone is not a compression, it is a defect, so `_put_json` now writes
through `Enc.write_expanded` (the same rule `spool` already followed, §13.54's third
constraint). With that the sidecar is byte-identical to its pre-13.54 self:
sha256 `999d2bec…` for `default`, and the `stop` file back at 34 248 473 B. What the
default now states is: the artifact carries `def`s, the sidecar carries none, and
anything read outside the artifact is expanded.

### 13.55 The tail's last megabyte: 360 MiB completes, and the floor lands at 357 MiB

§13.52 left the floor of the ns row pinned to the *size of the tail's allocation*: the
final copy of the spooled axioms into the artifact ran through
`shutil.copyfileobj(spool, fh, 1 << 20)`, so a derivation that had already reached 357 MiB
under a 360 MiB ceiling could not allocate one more MiB and the run died there — at the
last step, with the whole proof already derived.

**The change, and why it is the allocation and not the copy.** The three spool copies
(`_put`'s spool-to-artifact, the axioms concat, and the stopped path) now go through one
helper, `_copy_spool`, which flushes the destination and then loops `os.sendfile` in 1 MiB
steps with no user-space buffer at all, falling back to a 64 KiB `copyfileobj` where
`sendfile` is unavailable or refuses (non-regular files). A 1 MiB *step* is not a 1 MiB
*allocation*: the kernel copies page-cache to page-cache, so the last allocation the
emitter asks of its own address space is gone rather than merely made smaller.

**Measured at 364 and 360 MiB** (same driver, same env trio
`LTP_OBLIG_SHARE=1 LTP_OBLIG_CHUNK=2147483648 LTP_EXPRS_CACHE=20000 LTP_ENC_MAX=2MB
LTP_CENSUS=1 LTP_DEDUP_NODES=1`, two cores, concurrent with each other):

| cap | exit | peak VmSize | peak RSS | elapsed | outcome |
| ---: | ---: | ---: | ---: | ---: | --- |
| 364 MiB | 0 | 356 MiB @3 411 s | 329 MB | 3 802 s | completes |
| 360 MiB | 0 | 356 MiB @3 425 s | 329 MB | 3 802 s | completes |
| 356 MiB | 0 | 355 MiB @2 907 s | 326 MB | 3 636 s | completes |
| 352 MiB | 1 | 351 MiB @3 204 s | 323 MB | 3 713 s | `MemoryError`, `self.oblig.append(ax)` |
| 344 MiB | 1 | 343 MiB @2 008 s | 316 MB | 7 304 s | `MemoryError`, `self._ds_off` |

360 MiB is the cap §13.52 recorded as failing at the last copy, and it now completes with
4 MiB to spare, so the byte-identity question was asked again at full scale rather than
assumed: `cmp` reports `.mm0` (102 543 367 789 B), `.mm1` (102 547 674 107 B) and the
naming table identical to `cap-432-dedup` (§13.52's 432 MiB reference), and the manifest
differs only in the sidecar's own byte counts. With §13.53's default on, that sidecar is
smaller at this scale too — `part-000.jsonl` 5 645 247 → 5 288 097 B (−6.3 %),
`index.jsonl` 36 076 → 36 034 B — the smoke row's 59 % not transferring, as §13.52 said it
would not. The proof artifacts themselves are untouched by either change.

**The failing side moved down by one probe.** 352 MiB still dies, now in the axiom list
(`infer`'s `self.oblig.append(ax)`) rather than in the old copy, and 344 MiB never leaves
its ceiling: its `VmSize` sat flat at 352 084 kB — 172 KiB under a 352 256 kB limit — from
2 008 s to 7 303 s, then raised `MemoryError` in `_ds_off`. That is a thrash at the
boundary, not a computation, so its 7 304 s is a slow failure and not a timing.

**The 356 MiB bisection, run afterwards.** 356 MiB completes too: exit 0, peak VmSize
355 MiB at 2 907 s (RSS 326 MB), 3 636 s — the same ~2 MiB of headroom over the peak that
360 had, and both samplers agree on the peak. Its `.mm0` and `.mm1` are `cmp`-identical to
`cap-432-dedup`, the same two byte counts as the 360 MiB run, so a 4 MiB narrower ceiling
changes nothing about what is emitted. So the bracket is **(352, 356] MiB**, down from
§13.52's (360, 368], with both former failing caps now passing — and the probes that
follow close it to a single quotable number, though not to a single byte.

**The 354 MiB probe, and the bracket at (352, 354].** It completes: exit 0, peak VmSize
353 MiB at 2 813 s (RSS 325 MB), 3 564 s, host OOM kills during the run 0 — the same
~1 MiB of headroom over the peak that the passing caps above had. Its `.mm0`
(102 543 367 789 B) and `.mm1` (102 547 674 107 B) are `cmp`-identical to
`cap-432-dedup`, so the 2 MiB narrower ceiling changes nothing about what is emitted,
and 3 564 s sits inside the 3 347–3 667 s band of the passing caps above, so nothing about
this run is anomalous. With 352 still failing in
`infer`'s `self.oblig.append(ax)` (§13.52's floor), the bracket at this point is
**2 MiB: (352, 354]** — but read the next paragraph before quoting it, because the same
cap run again in a batch shape fails.

353 MiB is not a bisection point of its own: its single run belongs to the batch below,
where it fails in `beta_ax` at a 351 MiB peak, the same shape as 354 and 355 there.

**The bisection that says there is no megabyte to close.** Four caps were then run
*concurrently* — 353, 354, 355, 356 MiB — under the same env as the table above, and
**all four failed**: 353/354/355 in `beta_ax[key] = ax` (the `beta_ax` dict's growth) at
peaks of 351 MiB, 3 469–3 491 s; 356 later and elsewhere, in `_spool_eq` at 5 334 s. The
four runs of the *next* batch — 357, 358, 359 MiB and a 360 MiB re-run to hold the
config — all completed: exit 0, peaks 356/357/358/359 MiB (cap − 1 every time), 3 667 /
3 583 / 3 347 / 3 348 s, `.mm1` `cmp`-identical across them and `.mm0` at the same
102 543 367 789 B.

So 354 MiB and 356 MiB have each now both passed and failed under the same cap and the
same env (§13.55's two single probes, above, versus this batch), and the bracket cannot
be closed by more runs: what separates pass from fail at these caps is not a byte count
but *when* a resizable structure's next growth lands relative to the ceiling. A passing
run grows to cap − 1 and finishes; a failing one dies at the first jump it cannot place —
2 MiB of contiguous dict entries for `beta_ax`, or the two ≤1 MiB slices that
`_spool_eq`'s `a[:n] != b[:n]` copies to compare the spool (the same class of transient
this section fixed in the copy path, one layer up). Adding a megabyte of ceiling moves the jump
below the limit but does not remove the jump.

**The quotable number is therefore 357 MiB**, stated as *the lowest ceiling under which
this row has never been observed to fail* (4 for 4, artifacts byte-identical to
`cap-432-dedup`), not as a threshold above which it is guaranteed to fit: **≤356 MiB is
"sometimes fails"**. Quoting a floor of 354 would be quoting the luckiest run of a band;
quoting 357 is the strongest claim the data support, and it is 3 MiB below the (352, 360]
this section started from. A caller that needs determinism rather than a floor should cap
at 384 MiB (§13.51), where the jump has 27 MiB of room.

**The spool comparison, made piecewise — probed at 356 MiB with the shipped
environment.** The paragraph above names `_spool_eq` as one of the jumps, and it is the one
with no reason to exist: the function streams two chunk sequences with a carry offset, and
the carry was a sliced *string* — `a[:n] != b[:n]` copied up to 1 MiB per side and
`a[n:]` copied the remainder again, so a comparison of the spooled tail asked its address
space for ~3 MiB at the moment it was nearest the ceiling. It now compares over offsets in
`_EQ_WINDOW = 1 << 16` windows (`scripts/lean-typing-proof:1665`), so the largest
allocation a comparison makes is 128 KiB regardless of how the two sides are chunked. The
carry stays an offset, so the two streams may still split at different places — the
algorithm is unchanged, only the copy is bounded.

Probed at **356 MiB with the defaults** — `LTP_DEF_SHARE=1024 LTP_DEDUP_NODES=1` plus the
same trio as the table above (`LTP_OBLIG_SHARE=1 LTP_OBLIG_CHUNK=2147483648
LTP_EXPRS_CACHE=20000 LTP_ENC_MAX=2 MiB`): **exit 0**, peak VmSize **351 MiB at 1 895 s**
(RSS 322 MB), 4 078 s. That is where this cap has failed twice before — in `beta_ax` at a
351 MiB peak in the batch, and in `_spool_eq` at 5 334 s — so the comparison is no longer
a failure mode at 356. A second run under the identical cap, env and recipe repeats it:
**exit 0**, peak VmSize **354 MiB at 2 271 s** (RSS 324 MiB), 3 643 s, and both artifacts
`cmp`-identical to the first pair (exit 0 on the 56 000 443 775 B `.mm0` and the
56 004 750 096 B `.mm1`). Two consecutive passes still do not move the quotable floor — the
cap has been observed to fail at 353–356 and pass at 357–360, so 357 remains the lowest
ceiling never observed to fail, and what these two runs establish is narrower: with the
shipped defaults and this environment, 356 MiB is reachable, repeatably, and the race that
defeats it there is not `_spool_eq`. Two things the runs add:

- **Sharing lowers the peak, not just the bytes.** 351 MiB against the 356 MiB peaks of the
  share-off passes at 357–360 MiB, with the same env otherwise; the artifacts are
  56 000 443 775 B (`.mm0`) and 56 004 750 096 B (`.mm1`) against 102 543 367 789 /
  102 547 674 107 B — 1.83×, with 1 020 defs from a 1 KiB floor. So §13.54's cut is not only
  disk: the text it stops writing also stops being held.
- **The 4 078 s is not a timing.** The host had swap fully consumed and other work running
  throughout (an OOM kill took a streaming `awk` during it), so the elapsed time is not
  comparable to the 3 347–3 667 s band and no speedup or slowdown is claimed either way.
  The repeat ran on a quiet host and took 3 643 s, which is inside that band — consistent
  with the reading that the first run's extra 400 s came from memory pressure, not from the
  encoder, but two runs on different host states are not a timing either.

This is the first ns-row artifact emitted with sharing on at full size, and it has **not**
been elaborated by `mm0-rs` — the toolchain checks of §13.54 and §13.56 are on rows up to
2 GB, and a 56 GB elaboration is hours, not a gate. What is measured here is the cap and
the bytes, not a re-check of the proof.

**One control worth keeping.** The first attempt at these two caps was launched without
`LTP_DEDUP_NODES=1`, and both runs died at 921 s and 938 s with `MemoryError` inside
`infer` at peaks of 358 and 363 MiB. That is not a regression from `_copy_spool`: without
interning the deriver is the 432 MiB configuration of §13.51, and it fails early. It is
recorded because the env trio *is* part of the measurement — every cap in the table above
holds the same tables, and only the room around them differs.

### 13.56 The `emit` rows, re-measured; and def-sharing decided by repetition

§13.54's sample is honest about what it excludes: 19 authored rows are marked `emit` in
`docs/data/lean4mm0/census-own.tsv` because the sweep's runner capped them at 10 GiB and
timed them out, and those were not re-emitted. This section re-emits the three smallest of
them — smallest by export file, the only size a row that never finished has (22–24 MB of
`mm0/exports/*.ndjson`) — with explicit budgets, and each is emitted twice:

- `RLIMIT_AS` 23 GiB (the host has 30 GiB; the sweep's cap was 10), `RLIMIT_FSIZE` 60 GiB,
  wall clock 5 400 s. A run killed by either limit is a result, recorded as the limit that
  killed it. Peak RSS is `/usr/bin/time -v`'s maximum resident set size.

| row | `.mm0` default | `.mm0` shared (1024 B) | cut | peak RSS | seconds |
| --- | ---: | ---: | ---: | ---: | ---: |
| `ChapterSirkTruncation.transfer_defect_le_of_leakage` | 2 072 181 724 B | 517 138 880 B | **4.01×** | 362 MiB | 23 |
| `KatoRellich.dense_range_add_relBounded` | 13 396 035 927 B | 4 763 834 183 B | **2.81×** | 1 048 MiB | 150 |
| `EsaClosure.selfAdjointExtension_eq_adjoint` | 2 931 086 276 B | 627 173 071 B | **4.67×** | 413 MiB | 27 |

**None of the three needed the raised budget.** Peaks of 362–1 048 MiB and 17–150 s are a
tenth of the 10 GiB the census note names and a sixth of its 900 s, so what the
census recorded is a property of the emitter *at the time of the sweep*, not of the row:
§13.41–§13.54 removed the residency that exceeded it (the statement is spooled rather than
held, comparisons are piecewise, the memo is bounded). Which of those changes moved each row
under the cap is not separable from here — no run of the old emitter was kept per change —
so what this section claims is only what it measured: today these rows fit in a fraction of
the budget that once excluded them. The other 16 `emit` rows are **not** measured here; the
budget above is the one to start from for them, and the runner is
`~/.local/state/australVM-lean/emit-rows/run.sh`.

**With def-sharing on, the same rows are where sharing finally pays.** 2.8–4.7× at 2–13 GB
is the regime §13.54's sample could not reach: its two profitable rows were 1.25× and 1.33×
at 67 MB and 222 MB, and the cut now grows with the row because the repeated subterms do.
`mm0-rs` re-elaborates and `mm0-c` re-checks the `ChapterSirkTruncation` pair below; the
other two rows are recorded as sizes only.

**Def-sharing decided by repetition (`LTP_DEF_SHARE=profit`).** The 1024 B floor is a proxy:
it asks how big a subterm is, when the question that decides the bytes is how often the
artifact's text writes it. `profit` asks that question directly, in two runs. The first is
this same program as a subprocess with `LTP_COUNT_ONLY=<table>`: sharing off, so every
`_enc` call is one occurrence in the text, and every visited node records its expanded size.
The table has one line per repeated expression — id, bytes, uses — and the second run interns
exactly the nodes where `size × (uses − 1)` beats the `def` block they cost (a name plus
`def ` / `: Term = $ ` / ` $;`, 32 B by default). Both knobs are environment variables
(`LTP_DEF_SHARE_OVERHEAD`, `LTP_DEF_SHARE_USES`) because both are numbers, not arguments.

| rules | row | `LTP_DEF_SHARE=0` | floor 1024 B | `profit` | defs | re-checked |
| ---: | --- | ---: | ---: | ---: | ---: | --- |
| 7 | `ChapterSirkTrotterKato.StrongResolventConvergence` | 48 388 B | 48 531 B | 48 438 B | 0 | `mm0-c` exit 0 |
| 27 | `YangMillsHermite.idxD.eq_1` | 17 219 B | 17 269 B | 17 537 B | 8 | `mm0-c` exit 0 |
| 321 | `ChapterA3o.projAnti` | 83 807 B | 83 857 B | **81 150 B** | 115 | `mm0-c` exit 0 |
| 4 777 | `ChapterSirkMultiShift.multiShiftSeq_succ` | 1 012 315 B | 1 013 710 B | **930 760 B** | 249 | `mm0-c` exit 0 |

That is 1.03× and 1.09× where the floor mode was 1.00×, and it is reached without the floor's
`def` block: the same two rows pay 115 and 249 defs where the floor mode picked 0 and 48.

**Three defects the mode found in itself, all before it produced a valid artifact.** (1)
*Phantom repetition.* The counting pass first counted every `_enc` call, including the ones
that are not the artifact's text — `digest`'s type comparisons, `expanded`'s binder domains,
the obligation sidecar — so a type compared five times looked five times written. On
`YangMillsHermite.idxD.eq_1` that picked 14 defs and came out 416 B *worse* than unshared;
the counts now exclude every path that sets `_ds_off` or runs inside `head`. (2) *Nesting.*
Two uses of a small subterm can both sit inside one parent; once the parent is interned the
second occurrence is a name in the parent's body, not text, so a two-use rule picks defs that
are named once. With `LTP_DEF_SHARE_USES=2` that row's 11 defs cost a net 385 B; at 3 uses it
picks 8 and costs 318 B, and only `size × (uses − 1) > overhead` keeps it from being worse.
The floor is therefore still the default and `profit` is opt-in: it wins where the row
repeats, and on a row with no large repeated body it is within 0.3 KB of doing nothing. (3)
*A `def` body registering a payload constant after the header.* Profit mode decides from a
table instead of measuring the node inline, and the measurement is what used to register
every `t_symN` a body mentions; the artifact then failed with `mm0-rs`: `variables {t_sym21}
missing from dependencies`. The def block is now written to a spool *before* the header is
built and copied through by both artifacts, which is also one fewer encoder pass than the
two direct writes it replaced.

The floor stays the default — the golden file pins its bytes, and `profit` costs a second
derivation — and `LTP_DEF_SHARE=0` still reproduces the pre-§13.54 bytes exactly. The gate
was re-run after these changes: 12 artifacts across 3 modes match
`scripts/lean-typing-proof.golden.tsv`.

### 13.57 The 56 GB artifact under the real toolchain: its axioms check, its `def` block does not

§13.55's 56 GB artifact was recorded as *not* `mm0-rs`-elaborated, and the reason is
structural rather than voluminous. Its layout, measured on the 56 000 443 775 B `.mm0`:

| region | lines | bytes | share |
| --- | ---: | ---: | ---: |
| header + `term t_symN: nat;` payload | 278 | 6 221 | 0.00 % |
| `def sdK: Term = $ … $;` block | 1 020 | 52 093 369 268 | 93.02 % |
| axioms | 24 423 | 16 986 384 | 0.03 % |
| blank/comment lines around them | — | 3 604 525 | 0.01 % |
| the row's `theorem` line | 1 | 3 886 477 377 | 6.94 % |

(The five rows sum to the file exactly.) So the file is 52 GB of shared subterm bodies — mean
51 MB per `def`, the largest line 1 943 236 784 B, the largest axiom 223 425 B — and every
axiom together is 17 MB. That is sharing doing exactly what §13.54
asked of it, and it is also why a slice cannot be a prefix: `def` bodies may only name defs
already emitted, so any prefix is closed, but the *first* `def` line alone is 1.94 GB. The
smallest self-contained whole-line slice is header + payload + that one def, 1 943 261 107 B,
and `mm0-rs` does not elaborate it here: the kernel killed it three times during the attempts
(2026-11-22 21:03, 21:14, 21:42 CET, total-vm 18.6, 11.2 and 19.9 GB, `global_oom`), and a
retry under `ulimit -v 20 GB` aborted with exit 134 after 50.5 s at a 19 989 504 kB peak, no
`.mmb`. Those kills are measurements, not incidents: the host has 30 GiB and the elaborator
needs more than 20 of them for 1.9 GB of `def` text.

**What does elaborate: the axioms plus the defs they name.** A 378 205 914 B slice — both
theories with their `import` lines stripped, the artifact's header and payload, the 916 `def`s
the axioms reference (361 217 450 B) and 24 364 of the 24 423 axioms (16 964 141 B of the
16 986 384), all in source order. The slice is built by `scripts/mm0-slice`, which takes the
artifact, the output path and the per-axiom budget, and reproduces the file below byte for
byte (`sha256 16097230…`, checked after the fact):

| step | result |
| --- | --- |
| `mm0-rs compile slice.mm0 slice.mmb` | **OK**, exit 0, 3 m 55.6 s, peak RSS 13 799 368 kB, `3 sorts, 1223 term/def, 24385 ax/thm`, `.mmb` 6 230 976 B |
| `mm0-c slice.mmb < slice.mm0` | **OK**, exit 0, 2.9 s, no output |

That is 99.8 % of the artifact's axioms and 90 % of its defs re-elaborated and re-checked by
the C verifier, on a row whose full artifact never enters either tool. The 59 axioms left out
are the ones whose own closure of defs exceeds the 40 MB budget; the 104 defs left out
are unreachable from any kept axiom; and the row's `theorem` is 3.9 GB on a single line, so
it is skipped by line size before anything reads it. What is checked is therefore the axiom
and definition layer of the row, not its final proof — the same scope §9.2 records for the
2 000-axiom smoke slice.

**The ratio is the number worth keeping.** 378 MB cost 13.8 GB of resident memory, ~36× the
file; at that rate the 1.94 GB prefix slice wants ~70 GB and the whole artifact ~2 TB, which
is arithmetic on the measured ratio, not a measurement. So the 56 GB artifact's status is
unchanged — no host in this project can hand it to `mm0-rs` whole — and the thing that would
change it is not a bigger machine but a wider sharing threshold (§13.54's floor is a byte
threshold on *nodes*, not a cap on the biggest one: one def of 1.9 GB is many nodes' worth of
text). That was a hypothesis this section did not test, because testing it means re-emitting
the row; §13.58 does, and the answer is no.

### 13.58 A smaller sharing floor does not split the biggest body: measured, twice

The hypothesis §13.57 left open is that the sharing floor, a byte threshold on a node's
expanded size, could be lowered until the 1.9 GB body broke apart and the `def` block became
something `mm0-rs` could hold. It cannot, and the reason is one line of the writer: the floor
decides *whether* a subterm is given a name, and a subterm whose expansion happens once is
never a candidate. "Smaller floor" therefore means "more names for things that already
repeated", never "split the unrepeated".

**The row with the resolution to see it: 270 MB, five floors.** §13.46's
`BookProof.ChapterSirkTruncation` row, re-emitted at floors 1024, 256, 64, 16 and 0 (0 = no
sharing at all), same trio and `--spine`:

| `LTP_DEF_SHARE` | file bytes | `def` lines | `def` bytes | largest `def` line |
| ---: | ---: | ---: | ---: | ---: |
| 1024 | 270 780 117 | 2 012 | 190 627 989 | 12 198 961 |
| 256 | 262 741 067 | 2 589 | 190 817 642 | 12 198 961 |
| 64 | 252 517 183 | 3 120 | 187 806 774 | 12 198 961 |
| 16 | 251 555 911 | 3 240 | 187 808 910 | 12 198 961 |
| 0 | 2 072 181 724 | 0 | 0 | — |

Two invariants. The `def` block's byte total moves 190.6 → 187.8 MB (1.5 % for a 64× floor
change, and not monotonically: floor 256 is *larger* than floor 1024, because 577 extra
headers buy back nothing). And the largest `def` line is 12 198 961 B at every floor — the
same body, whole, because none of its subterms repeats. The file still shrinks 7.1 %, all of
it in the axioms and the theorem, which name defs and so get shorter as names replace text.
(The row's longest line at every floor is not a `def` at all but its 28 064 112 B `theorem`.)

**The 56 GB row at floor 1024 and floor 64.** The ns row re-emitted with
`LTP_DEF_SHARE=64` in the unit's environment, `LTP_DEDUP_NODES=1`, cap 4 096 MiB, exit 0,
3 148 s, peak 351 MiB (the floor-1024 run: 3 226 s, peak 351 MiB):

| floor | file bytes | `def` lines | `def` block bytes | largest `def` line | 40 MB slice | slice `mm0-rs` peak |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1024 | 56 000 443 775 | 1 020 | 52 093 369 268 | 1 943 236 784 | 378 205 914 | 13 799 368 kB |
| 64 | 55 544 970 829 | 1 345 | 51 645 395 466 | 3 999 411 320 | 371 994 145 | 13 695 160 kB |

The file comes down 0.81 %, the block 0.86 %, the defs go up a third — and the largest body
*grows* 2.06×, to 3 999 411 320 B. That is not noise. The writer emits bodies in reverse
first-use order, so the first body it writes has nothing live to name and is fully expanded:
which node that is depends on the naming, so the floor changes *which* unstripped body the
file opens with, not how unstripped it is. The biggest single term in the row's proof is at
least 4 GB, and the smallest closed slice is still header + payload + that first body, now
1 943 261 107 B and unchanged — the same slice `mm0-rs` aborted on under a 20 GB cap in
§13.57, so re-emitting at floor 64 changes nothing about whether the `def` block fits.

**And the checkable part does not grow either.** `scripts/mm0-slice` on the floor-64
artifact, 40 MB budget: 371 994 145 B, 1 235 defs (361 269 970 B), 24 365 axioms
(10 699 854 B — down from 16 964 141, because with more names the axioms are shorter), 59
skipped by cost. `mm0-rs compile` on it: exit 0, 3 m 53.6 s, 13 695 160 kB, `3 sorts, 1542
term/def, 24386 ax/thm`, `.mmb` 5 310 544 B. The slice is 1.6 % smaller and costs the same
13.7 GB. Sharing the axiom layer harder shrinks its text without shrinking what elaborating
it costs.

**One more run of the emitter, for free.** The first attempt at this re-emission was launched
without the variable in the unit's environment and so ran at the driver's default 1024: it
produced exactly 56 000 443 775 B again. That is a third run at the same settings with the
same byte count, and it confirms what §13.55 recorded from `cmp` — the emitter is
deterministic at a fixed floor and cap.

**Why `mm0-rs` wants ~36× the bytes, and what bounds it.** Measured on four inputs:

| input | bytes | `mm0-rs` peak RSS | ratio | wall clock |
| --- | ---: | ---: | ---: | ---: |
| 40 MB-budget slice, floor 1024 | 378 205 914 | 13 799 368 kB | 36.5× | 3 m 55.6 s |
| 4 MB-budget slice, floor 1024 | 68 979 345 | 2 489 800 kB | 36.1× | 37.8 s |
| same slice, `-n/--no-proofs` | 68 979 345 | 2 490 084 kB | 36.1× | 37.6 s |
| 40 MB-budget slice, floor 64 | 371 994 145 | 13 695 160 kB | 36.8× | 3 m 53.6 s |

The ratio is flat across a 5.5× input range, so the cost is not a phase spike: sampling
`/proc/<pid>/status` every second through the 68 979 345 B run shows RSS climbing monotonically,
562 MiB at 3 s to 2 406 MiB at 36 s, i.e. state accumulating over the whole file and still
held at exit. It is not bytes as such either: the same theories padded with `--` comment
lines to 90 018 102 B elaborate in 0.15 s at 119 448 kB (1.3×). What the 36× is a multiple of is
the elaborated term text, which is exactly what def-sharing hides from the file and makes the
elaborator pay back: the two-floor table above shows a 1.6 % smaller slice costing the same
memory, and the ratio is a property of this artifact's mix, not of the tool's appetite.

**The constant, one def at a time.** The ratio was also measured with the *use count*
under control, because "36× of the file" could have been a one-off property of how the
artifact happens to mix big and small statements. Appending N renamed copies of the
largest statement in the 68 979 345 B slice (223 425 B, one `axiom` line) to the
unchanged file and compiling gives:

| copies | file bytes | peak RSS | kB added per copy |
| ---: | ---: | ---: | ---: |
| 0 | 68 979 345 | 2 490 772 kB | — |
| 8 | 70 766 673 | 2 567 228 kB | 9 557 |
| 32 | 76 128 679 | 2 762 072 kB | 8 119 (8 → 32) |

The slope is 8.1–9.6 MB of resident state per 223 425 B statement, i.e. **37–39× the
statement's own bytes per use**, and a straight line through the three points
(8 395 kB per copy, 38.5×) fits them to within the run-to-run noise: every extra
mention of the same def costs the same again, which is what "re-expanded, not
shared" means. The 36.1× on the whole slice is the same number averaged over
statements of very different sizes; nothing in it is a threshold or a fixed overhead.

No flag bounds it. `mm0-rs compile --help` offers `-n/--no-proofs`, `-s/--strip`,
`--cache[=…]`, `-q`, `-W` and `-o/--output`; on this artifact `-n` is a no-op, because these
are axioms, not theorems — no proof body exists to skip, and on the 68 979 345 B slice the
`.mmb` it writes is byte-identical (6 079 192 B both ways) for 284 kB more peak. `-s` strips data from the output
file, `--cache` writes sibling `.mm1`s, and `-q`/`-W`/`-o` are diagnostics and output naming:
none of them touches the per-term state. The only lever is smaller input, which is why
§13.57's slice exists and why the floor is the wrong knob for it.

### 13.59 Splitting a body from the inside: `LTP_DEF_BODY_MAX`, 4.0 GB → 1.8 GB

§13.58 showed the floor cannot help: it names subterms that repeat, and a body that is one
long spine of unrepeated applications has nothing to repeat. The writer's own comment names
the gap — "a body is written with `_ds_assign` off, so the walk that writes it cannot introduce
a name: everything inside a body is spelled out." Splitting therefore has to be decided
*inside* the body, not by the table that decides which bodies exist.

**The mechanism.** `Enc._split_bodies()`, called at the top of `_write_def_bodies`, walks the
worklist `_ds_order` and, for every node whose measured expansion is at least
`LTP_DEF_BODY_MAX` (default 1 GiB; `0` disables the pass), re-expands that node with
`_ds_assign` on and `_ds_size`-sizing on, so the pass's `_pick` interns the node's own
children. New names are appended to `_ds_order`; `_write_def_bodies` reverses that list, so a
child found inside body *B* is written before *B*. The worklist is a `while` over the growing
list, so nesting is followed as far as the sizes allow. Two details made the first three
attempts no-ops and are worth the record: the node's own entry has to be popped from `_ds_all`
(a name answers a walk at once — "a name is not an encoding"), and its `_memo` entry has to be
popped too, because `_enc` checks the memo *before* the table, and that entry held the node's
name.

Floor mode only. Profit mode decides from a table that counts uses in text where bodies were
fully expanded; a second rule there would make the two disagree silently.

**Off by default, in the exact sense.** `LTP_DEF_BODY_MAX=0` on the Sirk row reproduces the
pre-change artifact byte for byte (`cmp`), and at the default 1 GiB the row's output is
byte-identical to the pre-change script: no body in it reaches 1 GiB, so nothing is visited.
The pass costs one extra expansion per oversized body and nothing else.

**Measured, with the threshold low enough to see it.** `BookProof.ChapterSirkTruncation` /
`transfer_defect_le_of_leakage`, three settings:

| `LTP_DEF_BODY_MAX` | file bytes | `def` lines | largest `def` |
| ---: | ---: | ---: | ---: |
| 0 (pass off) | 270 780 117 | 2 012 | 12 198 961 |
| 8 | 98 573 436 | 14 652 | 519 725 |
| 1 GiB (default) | 270 780 117 | 2 012 | 12 198 961 |

At a threshold of 8 B the file falls 2.75× and the largest body 23.5×, so the mechanism does
split bodies the floor cannot reach. `scripts/mm0-slice` on that artifact: 48 653 292 B, and
`mm0-rs compile` on it exits 0 with `3 sorts, 14924 term/def, 245932 ax/thm` in 11.3 s — the
split artifact is a well-formed theory, not just smaller text.

**On the 56 GB row.** Re-emitted at floor 64 with `LTP_DEF_SHARE=64`, `LTP_DEDUP_NODES=1`,
`LTP_DEF_BODY_MAX=1073741824`, cap 4 096 MiB: exit 0, 2 996 s (the floor-64 run without the
pass: 3 148 s), peak RSS 329 MiB.

| | file bytes | `def` lines | largest `def` line | `def`s over 4 GiB | over 1 GiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| floor 64, no pass | 55 544 970 829 | 1 345 | 3 999 411 320 | 0 | 1 |
| floor 64 + split | 48 835 924 012 | 1 727 | 1 799 565 507 | 0 | 1 |

The request was a largest body under 4 GB: 3 999 411 320 → 1 799 565 507 B, and the file comes
down 12.1 % as a side effect, because naming a subtree once is the same trade the floor makes.
`scripts/mm0-slice` on it keeps all 1 727 defs (`skipped_big=0`) in 371 968 196 B, and
`mm0-rs compile` on that slice exits 0 in 4 m 18.6 s with `3 sorts, 1563 term/def, 24386
ax/thm` — the split points are where `mm0-rs` accepts them.

**What the pass does not do: recurse past its own first split.** The one body still over 1 GiB
(`sd1610`, 1 799 565 507 B) contains **zero** `(Term …)` references, so the pass named nothing
inside it, and at `LTP_DEF_BODY_MAX=8` the Sirk row's largest body still lands at 519 725 B
rather than near 8. The cause is in `_ds_bytes`: sizes recorded with `setdefault` are measured
during a walk that is *also* assigning names, so a node's recorded size is its text with
whatever children were already named at that moment, not its fully expanded text — and a
child whose recorded size comes out below the threshold is never a candidate. A correct
recursion needs sizes from a no-naming pass (new names discovered during a naming pass are
untrustworthy by construction), or token spans recorded during one probe expansion so that a
body's whole subtree is sized in linear time. That is the next change, not this one; the
pass as it stands is monotone (it only ever makes bodies smaller), off by default, and
sufficient for the 4 GB bound it was asked for.

### 13.60 A body could not name what was already interned: the `def` block's order

§13.59 ended on a measured anomaly: at a threshold of 8 B the Sirk row's largest body was
still 519 725 B, and the pass that was supposed to split it had named nothing inside it. The
diagnosis written there — `_ds_bytes` recording sizes with `setdefault` during a walk that was
*also* naming — was half the story, and the wrong half to act on first. Re-measured one body
at a time, the split walk turned out to be doing exactly what it was told; the body could not
use the names it was given. **The `def` block was written in an order that forbade it.**

**The trace, on `sd5167` (519 726 B).** Instrumented copy at `LTP_DEF_BODY_MAX=8`:

| what | value |
| --- | ---: |
| measured size of the body (`_ds_size`) | 1 254 413 |
| its argument's `_ds_size` | 1 254 388 |
| the argument's name | `sd1956` |
| that name's index in `_ds_order` | 1 956 |
| `sd5167`'s index | 5 167 |
| was `sd1956` declared when `sd5167` was written? | **no** |

`_write_def_bodies` walked `_ds_order` in reverse first-use order: a subtree interned *while a
later body was written* has a higher index and so lands earlier in the file, which is why the
order works at all. But a subtree the **main text** had already interned — the parts of a
declared type, say — keeps its low index and is therefore written *after* the body that wants
it. `sd1956` is 1 254 388 B of `Term` that `sd5167` was spelling out in full, and the writer
had no choice: a `def` may only name what is already declared. Every body in the block was
paying this, and the split pass could not fix it by naming more — the names were already
there.

**The fix is the order, not the splitting.** `Enc._def_order()` walks the naming DAG
(`_named_children`: the nearest interned expressions under a node, found through everything
that is not interned) depth-first and emits each node after its children, so every body is
written after everything it may reference. New names the split pass appends are ordinary nodes
in that DAG and need no special case. `_write_def_bodies` iterates that order instead of
`reversed(_ds_order)`. The rest of §13.59's machinery stays: `_ds_walk` keeps `_enc` from
answering a split walk out of the text memo (still load-bearing — see the table), and
`_ds_bytes` sizes every node the walk passes.

**Sirk row, `BookProof.ChapterSirkTruncation` / `transfer_defect_le_of_leakage`,** with
`LTP_DEF_SHARE=1024 LTP_DEDUP_NODES=1 LTP_OBLIG_SHARE=1 LTP_OBLIG_CHUNK=2147483648
LTP_EXPRS_CACHE=20000 LTP_ENC_MAX=2097152`:

| emitter | file bytes | `def` lines | `def` bytes | largest `def` | wall |
| --- | ---: | ---: | ---: | ---: | ---: |
| before §13.59 (HEAD) | 270 780 117 | 2 012 | 190 627 999 | 12 198 961 | 16.9 s |
| §13.59 pass, `LTP_DEF_BODY_MAX=8` | 98 124 028 | 14 851 | 17 971 909 | 519 726 | 14.0 s |
| ordered writer, pass at default 1 GiB | 129 051 148 | 2 012 | 48 899 030 | 1 443 664 | 14.5 s |
| ordered writer, `LTP_DEF_BODY_MAX=0` | 129 051 148 | 2 012 | 48 899 030 | 1 443 664 | 14.5 s |
| ordered writer, `LTP_DEF_BODY_MAX=8` | 84 722 867 | 14 851 | 4 570 748 | **2 007** | 13.9 s |

The `def` block falls 190.6 → 48.9 MB and the file 52 % with no extra names and no time
cost — the same artifacts, without the duplicated text. At an 8 B floor the largest body is
2 007 B, not 519 726 B: the pass now reaches the floor. 2 007 B is not 8 B because a body made
of `(tvar (tsucc (tsucc …)))` indices is a leaf chain — its subterms are not expressions, so
naming cannot cut it. That is the floor's limit, and the row bottoms out there.

**Two of the three candidate causes, measured and dismissed.**

| variant | file bytes | `def` lines | largest `def` |
| --- | ---: | ---: | ---: |
| ordered writer, `_def_order` only | 129 051 148 | 2 012 | 1 443 664 |
| … plus names before the memo in a body write | 129 051 148 | 2 012 | 1 443 664 |
| … plus `_ds_walk`, floor 8 | 84 722 867 | 14 851 | **2 007** |
| `_ds_walk` removed, floor 8 | 85 141 098 | 14 652 | 117 968 |

The name-before-memo lookup in `_enc` is byte-neutral on this row (kept as a guard: it can
still matter for a node whose text was memoised before it was interned), and dropping
`_ds_walk` costs a 59× larger body and 199 fewer names, so §13.59's memo bypass is what makes
the recursion descend.

**No forward references.** A scan of the artifact's 2 012 `def` lines, in file order,
collecting every `sdN` a body mentions: **0** references to a name not yet declared. The
ordering is a valid topological order, not just a permutation.

**The byte-identity gate now pins the inert case.** `scripts/check-lean-typing-proof` has a
fourth mode, `body-off` (`LTP_DEF_BODY_MAX=0`), compared *directly* against `default` rather
than through the golden file, so a failure names the property. On
`BookProof.Toolbox.ChapterFockPairPerturbation` / `abs_re_inner_pairVec_le` the two modes are
identical, and the golden file's artifacts were re-recorded for the ordering change in the
same commit:

| artifact | before | after |
| --- | ---: | ---: |
| `…_typing.mm0` | 334 175 929 | 181 124 846 |
| `…_typing.mm1` | 367 747 951 | 214 696 868 |
| `…_typing_obligations.jsonl` (default) | 1 012 915 095 | 1 012 915 095, same sha256 |
| `…_typing_stopped.mm0` (stop mode) | 49 197 303 | 47 951 039 |

The obligations' sha256 is unchanged, and so is the `naming.json`: the proof and the naming
decisions are the same, only the spelling of the `def` block moved. `scripts/mm0-slice`'s
docstring said bodies come in reverse first-use order — it now says dependency order, since
that is the property it relies on ("a def body names only defs emitted before it").

### 13.61 The 56 GB row re-emitted, and the checker that could not read its own artifact

§13.60 changed the order of the `def` block, which changes every artifact. Two things were
left open there: what the change does to the only row that actually reaches the `def`-body
floor, and whether the artifacts still *check*. The second turned up a defect — not in the
emitter, in the tool that re-derives a derivation rule by rule.

**The `nsOuterFock…singleTime` row, at the floor it was split at.** `BookProof.Ns.ChapterNsOuterFockSingleTime`,
cap 4 096 MiB, `LTP_OBLIG_SHARE=1 LTP_OBLIG_CHUNK=2147483648 LTP_EXPRS_CACHE=20000
LTP_ENC_MAX=2097152 LTP_DEDUP_NODES=1`:

| emitter, `LTP_DEF_BODY_MAX` | `LTP_DEF_SHARE` | file bytes | `def` lines | `def` bytes | largest `def` | wall | peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| before §13.60, 1 GiB | 64 | 48 835 924 012 | 1 727 | — | 1 799 565 507 | 2 996 s | 329 MiB |
| ordered writer, 1 GiB | 64 | **44 539 075 751** | 1 734 | 40 639 498 654 | **1 067 870 716** | 3 259 s | 329 MiB |
| ordered writer, 1 GiB | 1024 | 44 539 075 751 | 1 734 | 40 639 498 654 | 1 067 870 716 | 3 266 s | 325 MiB |
| ordered writer, 64 MiB | 64 | **9 007 611 844** | 3 505 | 5 108 036 494 | **56 033 412** | 2 443 s | 287 MiB |

Three things to read off it. The file falls 8.8 % and the largest body 41 %, at the same floor
and the same number of names — the ordering fix, with nothing else changed. `LTP_DEF_SHARE`
64 and 1024 now produce **byte-identical** output at this floor (both 44 539 075 751 B), which
was not true before: the old writer's duplication made the body's own text depend on what the
floor had interned elsewhere. And at a 64 MiB floor the row's bodies are all under it —
56 033 412 B is the largest, 3 505 names — for 9.0 GB, 5× smaller than at 1 GiB and *faster*
(2 443 s), because writing one name instead of 40 GB of repeated text is the same trade the
floor makes.

The wall time is 8.8 % *up* on the row (2 996 s → 3 259 s): `_def_order` walks the naming DAG
and caches its edges (`_dcache`, cleared before the write), and that walk is over the same
2 000 000-odd interned nodes the block holds. §13.60's Sirk row shows the same walk at 14.5 s
against 16.9 s before — a *saving* there, because the block itself got smaller. Both are the
same substitution: the row that names a lot pays more for the walk than it saves in text.

**No forward references, again, at both floors.** The same file-order scan as §13.60 on the
44.5 GB artifact (1 734 `def` lines) and on the 9.0 GB one (3 505): **0** references to a name
not yet declared, both.

**What `mm0-rs` can take of it.** `scripts/mm0-slice` on the 44.5 GB artifact, two budgets:

| budget | slice bytes | `def`s kept | axioms kept | `mm0-rs compile` |
| ---: | ---: | ---: | ---: | --- |
| 40 MB | 2 718 604 | 0 | 6 209 | exit 0, 0.48 s, 105 256 kB |
| 400 MB | 5 853 127 | 163 | 15 143 | exit 0, 1.01 s, 220 916 kB |
| 400 MB, on the 9.0 GB artifact | 4 479 096 | 156 | 10 832 | exit 0, 0.74 s, 169 948 kB |

So the ordered `def` block is a well-formed theory that `mm0-rs` accepts wherever a slice can
reach it — but a slice above 400 MB is where the budget stops paying: the axioms left out are
the ones whose closure contains a body of hundreds of megabytes, and a body that size is
outside this host however it is spelled (§13.57's 36× ratio). The whole artifact was offered to
`mm0-rs` twice and is still not takable:

| artifact given to `mm0-rs` | outcome |
| --- | --- |
| 129 MB ordering-fixed `.mm0` + theory (167 MB `.mm1`, 2 012 `def`s) | OOM-killed by the kernel after **64 min 51 s**, 16.6 GB RSS + 4.1 GB swap, still in `elab` |
| the same row at an 8 B floor (123 MB `.mm1`, 14 851 `def`s) | OOM-killed at the 24 GB cgroup cap after **2 min 43 s**, still in `elab` |

The second row is the interesting one and it is not a retraction of §13.60: the deeper split
made the *file* smaller and made `mm0-rs` blow up 24× sooner. What `mm0-rs` pays for is the
elaborated term text, and a `def` is expanded at each of its uses — naming a subtree moves the
bytes from the file to the elaborator's state, which is where §13.57's ratio lives. Def-sharing
is worth it for the file, not for the checker; the two budgets are different and this is the
measurement that separates them.

**The defect: `scripts/lean-typing-check` could not read a def-shared artifact.** Handed the
ordering-fixed Sirk derivation it reported:

```
FAIL  thm_transfer_defect_le_of_leakage
  at      … .ty_app premise 1.ty_abs premise 1
  reason  ax_const_0 proves a different statement
  class   sd5 != ?15_a
checked 1 theorem(s): 0 re-derived, 1 broken
rules shared with MM0: 20/2705414 rule application(s) (0.0%)
```

`ax_const_0`'s statement is `tty (tcons sd5 (tcons sd4 …)) …` and `def sd5: Term = $ (tapp (tapp
(tapp (tentity t_sym19) …` — the axiom is right and the checker was reading a `def` name as an
atom. MM0 *unfolds* a `def` during unification; the tool parsed `def`s not at all, so every
premise that wanted a structure met a name and the re-derivation died at its first premise.
That made the tool unusable on the emitter's own default output (`LTP_DEF_SHARE` has been on
since §13.54) — the artifacts it was written to attribute were exactly the ones it could not
read.

The fix reads the `def` block as a table (`def sdK: Term = $ … $;`, one line each) and unfolds
a name only where the two sides already disagree, so the common case is still one comparison.
Measured on `BookProof.Sirk.ChapterSirkMultiShift` / `multiShiftSeq_succ` (788 KB `.mm0`,
850 KB `.mm1`, 92 nat/symbol and 70 symbols, 604 axioms):

| checker | verdict | rules shared with MM0 |
| --- | --- | --- |
| before | 0 re-derived, **1 broken** (`sd0 != (tpi ?33_a ?33_b)`) | 33/4 777 (0.7 %) |
| after | **1 re-derived, 0 broken** | **4 777/4 777 (100 %)** |

1 440 premises are reported assumed, which is the number the artifact's own leaves give: the
re-derivation is sound given them, and it now actually shares the whole proof instead of a
prefix. On the 167 MB Sirk derivation the fixed checker runs past a 10-minute timeout — it used
to exit in seconds by failing at node 40, so this is the tool meeting the whole proof for the
first time, not a regression in it. That cost is the honest state of it: the attribution is
complete at hundreds of kilobytes and unfinished at 167 MB.

### 13.62 A second corpus: the con-leche capstone, exported and verified in MM0

Every corpus row so far was a `BookProof.*` chapter. The translation was asked for on a
different project — the consistency proof of a checker in `../con-leche` — and it turned out
to need nothing new from the toolchain beyond a toolchain: the export was the only thing
missing.

**The declaration.** `ConLeche.Model.no_proof_of_Empty_pure`
(`../con-leche/ConLeche/Model/Fold.lean:548`, the capstone frozen in
`Model/Capstone.lean`'s docstring): *the checker, running in a validating mode, never accepts
a declaration stream in which some stored constant has type `Empty`.* Ten binders, hypotheses
input-level only (the accepted run, the stored constant, its type), plus the `SetTheory V`
parametricity. Its proof term is the λ that hands off to `no_proof_of_Empty_pure_of`.

**The export did not exist, and could not be made with what the host had.** No `lean`, `lake`
or `elan` on `PATH`; nixpkgs carries Lean **4.35.0** (`nix eval nixpkgs#lean4.version`) and no
`lean4export` attribute at all, while the project pins `leanprover/lean4:v4.36.0`. So the
toolchain went into the project's own gitignored state, not into `$HOME`: `elan`'s
`elan-init` under `../con-leche/_out/elan`, toolchain `v4.36.0` installed there, and
`lean4export` built from source at tag `v4.36.0-rc1` (the only 4.36 tag; it writes the same
`3.1.0` NDJSON format the corpus fixtures use) against that toolchain. `lake` reports
`5.0.0-src+611c117`, and `lake build ConLeche.Model.Fold:olean` completed all **1 106
modules** of the package's dependency cone — the package has no dependencies of its own
(`lakefile.lean`: "NO DEPENDENCIES"), so this is 311 k lines of Lean and nothing else.

**The export.** `lake env lean4export ConLeche.Model.Fold -- ConLeche.Model.no_proof_of_Empty_pure`:

| quantity | measured |
| --- | ---: |
| NDJSON | 507 370 115 B |
| wall / peak RSS | 25.8 s / 1.80 GiB |
| declarations in the closure | 27 748 |
| of which `thm` / `def` / `induct` / `axiom` | 16 287 / 11 449 / 796 / 3 |

The root narrows nothing about the payload, exactly as the `lean4export Mod -- roots` trap
says: 27 747 of those declarations are the capstone's dependency closure (Lean core, the
`Kernel`/`SetTheory` base, and the whole `Model` tier). The capstone is the *last* row.

**The translation.** `scripts/lean-proof-scan` in spine mode — every application derived by
`ty_app`, every λ by `ty_abs`, leaf typings assumed and counted — then both checkers:

| declaration | rules applied | assumptions | verdict |
| --- | ---: | ---: | --- |
| `ConLeche.Model.no_proof_of_Empty_pure` | 35 | 15 | 2/2 verified |
| `ConLeche.Model.no_proof_of_Empty_pure_of` | 65 | 36 | (same run) |

The assembled artifact (`docs/cic.mm0` + `docs/cic_typing.mm0` prepended to the derivation —
`lean-proof-scan` is what does that, the emitter writes the derivation alone):

| file | bytes | checker verdict |
| --- | ---: | --- |
| `full.mm0` | 46 654 | `mm0-rs compile full.mm1` → 3 sorts, 66 term/def, 37 ax/thm, exit 0 |
| `full.mm1` | 47 568 | elaborated without `sorry` |
| `full.mmb` | 21 560 | `mm0-c full.mmb < full.mm0` → exit 0 |

**The emitter defect the capstone found.** The root is named on the command line, and
`scripts/lean-typing-proof` resolved that argument as a *substring* in declaration order. The
capstone's name is a prefix of its own milestone (`…_pure` vs `…_pure_of`), and the milestone
is exported first, so `…_pure` silently emitted the milestone's derivation (11 rules, body
typing assumed) instead of the capstone's (35 rules, spine). An exact name now wins over a
substring and anything else resolves as before — `scripts/check-lean-typing-proof` re-ran to
all 12 golden artifacts across 4 modes, unchanged.

**What this is and is not.** What `mm0-c` accepted is the *typing derivation* of the proof
term in `cic_typing.mm0`'s judgment `tty ctx term type`: the proof term was taken apart into
λ-abstractions and applications and each step rebuilt as a rule application. It is not a
term-level proof of the theorem's mathematical content, and the 15 leaf assumptions are the
typings of the constants and binders the term reaches, because the theory has no
definitional-equality checker. The closure's other 27 746 declarations are not translated —
only the corollary's own spine was; a namespace-wide scan is the next measurement, not a
claim here.

```sh
# toolchain, in the target project's gitignored state
ELAN_HOME=../con-leche/_out/elan PATH=$PWD/_out/elan/bin:$PATH
lake build ConLeche.Model.Fold:olean
lake env _out/l4e/.lake/build/bin/lean4export ConLeche.Model.Fold -- \
  ConLeche.Model.no_proof_of_Empty_pure > _out/capstone.ndjson
# translation + both checkers
python3 scripts/lean-proof-scan ../con-leche/_out/capstone.ndjson \
  ConLeche.Model.no_proof_of_Empty_pure <work-dir>
```

**What a verified declaration leaves behind is a statement, not a proof (§13.62a).** A
derivation is dozens of megabytes that say one thing — this statement has a proof both
checkers accept — so `lean-proof-scan` now keeps that thing and drops the rest. On a pass it
writes the statement (`<work>.memo/stmt/<export-sha12>/<name>.mm0`: the theory prefix, the
payload numerals and the goal, with the assumptions and the derivation removed), appends the
verdict to `<work>.memo/index.tsv`, and deletes `.mm1`, `.mmb`, the emitter's own copies and
the obligation stream. Measured on the two capstone declarations: `scan/` went from
46 654 + 47 568 + 21 560 B per declaration plus the emitter's 28 552 + 29 466 + 41 756 B to
the 46 654 B `full.mm0` alone, and the ledger costs 21 393 + 22 165 B of statement text and a
12-column row per declaration.

An entry is keyed on the export's sha256, the theory's bytes and the derivation mode — those
three are what the verdict was about (§13.62b makes the statement's bytes the key that
survives a re-export, keeping the export key as the free first lookup): the same export
rescanned — an interrupted sweep, a
`--only` subset followed by a whole-namespace one — is a hit, while a re-export, an edited
`docs/cic*.mm0`, or a different mode is a miss by construction rather than by a guess at what
"the same theorem" means. On a hit the scan emits nothing and runs neither checker; the rerun
above reports both declarations as proved at 0.0 s of scan against 17.0 s emitting them, with
the remaining 8.3 s being the export's index. `--no-memo` turns it off and `--keep-proofs`
keeps the derivation for reading. The statement file is a bare `.mm0` statement, so `mm0-rs`
reports it as `sorry` — that is the honest reading of a proof that is not in the file, and the
ledger row is what says the statement was derived.

### 13.62b The ledger keyed on the statement, and adoption of a finished scan's artifacts

§13.62a's key was the export's sha256, so a re-export of the same module invalidated every
row: the theorems had not changed, the file had. The verdict was never about the file. It is
about the *statement* — the goal band `theorem thm_X: $ tty ctx value type $` — so that is
what the ledger now keys on, and the export key is kept only as the free first lookup.

**Getting the statement without the proof.** The band is written by the emitter after the
derivation, so hashing it from a fresh artifact means doing the work being avoided.
`scripts/lean-typing-proof --digest` stops before the walk: it spools the type and value,
builds the goal band's bytes in chunks, prints `sha256` and returns. It reproduces the
artifact exactly — `--digest` on `ConLeche.Model.no_proof_of_Empty_pure` gives
`b5df30c6d561…ef87e8d2`, byte-for-byte the sha256 of that artifact's band after its
`-- ── the derivation ──` marker — and `scripts/check-lean-typing-proof` still reports all
**12 artifacts across 4 modes unchanged**, so the new flag is inert for every existing output.

**The lookup.** A scan tries the export key first (0.0 s, as before), and only if that misses
*and* the declaration's name appears somewhere in the ledger does it spend a `--digest` run on
the declaration. So a plain rerun of one export never pays for the mechanism, and a re-export
pays for it once per declaration. Statements are reused only when their bytes are equal;
nothing is inferred from the name. The theory's sha256 stays in the key — the same bytes mean
different things in a different theory — while the *mode* no longer is, because whether a
statement is true does not depend on how its proof was spelled; the row still records the mode
that produced it.

Measured on a re-export (the capstone export with one blank line prepended, so its sha256
changes and every declaration's statement does not):

| declaration | fresh derivation + both checkers | same statement, re-export |
| --- | ---: | ---: |
| `no_proof_of_Empty_pure` (35 rules) | 18.8 s scan / 27.9 s wall | 17.2 s scan / 26.5 s wall |
| `CtxOkP.extend` (18 602 rules, 6 204 assumptions) | 45.1 s scan / 54.1 s wall | **8.9 s scan / 18.3 s wall** |

The small pair barely moves: both sides are 8.3 s of export index per invocation, and at 35
rules the derivation is not the cost. The 18 602-rule theorem is where the mechanism is worth
its salt — 5.1× less scan time, with the remaining 8.9 s being that same index. That is the
shape of the trade the user asked for: the lookup is paid per declaration, the derivation is
saved per declaration, and only the second grows with the proof.

**`--adopt=DIR`.** A ledger is more useful than the directory that produced it, and a
finished scan's directory is not one: `full.mm0` is a statement with no proof. So `--adopt`
re-checks each `full.mm0`/`full.mm1` pair under DIR with both checkers, registers the ones
that still close under the statement digest (export column `-`: no export claims them), keeps
the statement file, and discards the derivation exactly as a fresh pass does. Idempotent, and
honest about what it cannot do: rerunning it on an already-discarded directory reports
`0 registered, 0 already in the ledger, 2 skipped — no .mm1: its proof was discarded already`.
Measured on the two capstone declarations: `2 registered … in 0.0 s` (both checkers on a
35-rule artifact are sub-second), the directory left with `full.mm0` and the emitter's
statement copy, and the scan that followed hit both declarations by statement digest with no
emit and no checker run.

Statement files are now content-addressed (`<work>.memo/stmt/<statement-sha12>/<name>.mm0`),
so the same statement proved for two exports is one file. A retained statement still compiles
as an `.mm0` (`mm0-rs`: 3 sorts, 66 term/def, 22 ax/thm, `sorry` warning, exit 0) — it is a
statement that the ledger, not the file, says is proved.

**The two failures the sweep attributed to "other".** The whole-namespace scan's only
rejections were `ConLeche.Model.BlockData.Φ` and `.DynCtx.hΔ0`, both reported as
`mm0-rs` failing with nothing but an elaboration summary. Re-running one shows the message the
scan's last-line rule hid: `error: type or value expected` at the theorem head, because the
emitter's name sanitiser kept `Φ` — Python calls it alphanumeric, MM0 wants ASCII. `mm0_ident`
now keeps ASCII alphanumerics and `_` only, which is the class §13.62 fixed for the trailing
prime; both declarations then verify (5 and 14 rules, 2 assumptions each), and
`check-lean-typing-proof` is still 12 artifacts across 4 modes unchanged.

**What a hit does not re-check.** A statement hit runs neither checker: it reuses a verdict
about bytes that are equal. The row carries the derivation's sha256 and size, so the claim can
be re-checked by hand, and the assumptions are not part of the key — a statement that was
proved is proved. What the key cannot see is a change in the emitter that would spell the same
theorem differently; that produces a different band, hence a miss, which is the conservative
direction.

### 13.62c `renameCore` at twenty gigabytes: over budget at 10 GiB, and closing at 20 G

`§13.62b`'s sweep stopped at `.EnvModelM.renameCore` with `over 10 GiB`, which is a statement
about the bound it was given, not about the derivation. A budget only classifies a declaration
as *large* if a bigger bound closes it, so the row was re-measured alone: `--only` on that one
declaration, `--keep-proofs`, `SCAN_MM0_RS_MEM_GB=20`, `SCAN_MM0_RS_TIMEOUT=1200`, in a cgroup
of its own (`MemoryMax=20G`, `MemorySwapMax=4G`) so that a runaway child could not take the
sweep down with it. The second measurement did not re-emit anything: it took the `full.mm1`
the sweep left behind and ran `mm0-rs compile` on it in the same 20 G cgroup, which is also how
the probe table below re-measures every bound row (`probe-10gib.sh`).

The emitter is not the problem and does not come close to the bound: it spends about two
minutes and produces a 251 444 344-byte `full.mm1` (243 508 810 bytes of `.mm0` statement,
631 633 116 bytes of conversion obligations), peaking at 0.95 GB before `mm0-rs` started
(46.7 s and 955 MB of `maxrss`, re-measured 2026-11-27). `mm0-rs compile` on that artifact
peaks at **17.1 GB** and finishes in **6 min 12 s**, writing a 29 966 736-byte `.mmb` —
measured twice in a 20 G cgroup
(`MemoryMax=20G`, `MemorySwapMax=4G`): 373 s and 372 s, both `Finished with result: success`,
swap untouched, peak read from both the cgroup's `Memory peak` and the child's `maxrss`. So
`renameCore` is **over the 10 GiB budget it was recorded under, not out of reach**: a 20 G
sweep closes it, and the artifact-size expectation that a 251 MB term needs more than this
machine has spare was wrong. The 102 MB / 37 441-rule artifact that needed 819 s of `mm0-rs`
(`§13.62`) scales to this: at 251 MB the compile is superlinear in time and costs 17.1 GB,
which is why a 10 GiB bound could never close it.

That reverses what this section concluded when it was written, and the reversal is kept rather
than overwritten. A first attempt at the same artifact in the same cgroup grew past 19.9 GB —
15.2 GB at about seven minutes, 17.3 GB at eleven, 19.9 GB at fourteen — and the kernel
OOM-killer ended the unit at 15 min 44 s with no `.mmb` and so no `mm0-c` run. The inputs
that attempt and this one shared have since been compared one at a time, and none of them is
the difference:

- **The artifact.** Re-emitting `renameCore` twice reproduces `renameCore_typing.mm1` at
  `sha256 951dff1e…`, byte-identical to the copy the sweep left behind, so both attempts
  compiled the same 251 444 344 bytes.
- **The checker.** `mm0-rs` 0.1.0 (`sha256 c04e7e8c…`, dated 2026-11-07) is the binary both
  attempts ran.
- **The driver.** The first attempt drove `lean-proof-scan --only`, which differs from the
  probe in two ways and neither is the difference. Its `SCAN_MM0_RS_MEM_GB` is an
  `RLIMIT_AS 20 GiB` on the child rather than the cgroup's bound — and the same artifact under
  exactly that limit (`ulimit -v 20971520`, in a 24 G cgroup that cannot be the limit) closes
  in 370 s at 17.1 GB. Its emitter and the checker share one cgroup — and the same scan form
  run today on a row that *does* close, `.blk_ctorFit`, opened 10.7 GB against the bare
  compile's 10.6 GB, with the group's file cache at 7.7 MB, so the emitter's artifacts are not
  carried into the peak.

What the first attempt's unit records and today's do not is swapping: 20 G memory peak *and*
4 G swap peak, 24 min of CPU over 15 min 44 s of wall — about 65 % of a core, the signature of
pages being moved. Today's four measurements — 373 s and 372 s in a 20 G cgroup, 370 s with the
20 GiB `RLIMIT_AS` on the child, 366 s at an 18 G cgroup — all peak at 17.1 GB with swap
untouched. So the difference the record can still show is the state of the host, not the
measurement's inputs, and the number it leaves is the headroom: a 251 MB artifact that charges
17.1 GB clears 20 G by 2.9 GB. That is a margin the group can lose to its own swap, which is
what the earlier attempt recorded and this section cannot reproduce. The row is `over budget`
on the reproducible measurement; the kill is why the probe table below asks every other bound
row the same question instead of trusting one reading.

The non-passes the paused log carried have since been decided one way or the other —
`renameCore` is the measurement above, the `Φ` and `hΔ0` rejections became verdicts with
`§13.62b`'s `mm0_ident` fix, and `.EnvModelM.swapP`/`.swapTyP` have `§13.62f`. Two later runs
were OOM-killed at the same declaration, `.TgtNodePres.kit` the last line of each log; `§13.62h`
reproduces the kill alone, `§13.62j` fixes its cause in the checker and closes the declaration,
and `§13.62k` fixes the reason reader that was recording derivations as verdicts. What the reader
then read on `.declQuotPB_at` — `at sd1254: store overflow` — is `§13.62l`: a second checker
constant that is 31 % short, not a rejection.

<!-- 13.62c-sweep:begin -->
**Where the namespace sweep stands.** The sweep reached its own end at
`2026-11-26T21:45` with
**verified closures 3870/3975**:
`21527472` rules applied and `5895963` assumptions (1523.5 per declaration),
2474 declarations replayed as memo hits rather than re-emitted. The ledger
holds **3896 rows**, **3871 of them passes** and **25
recorded failures**: a row is appended for a declaration `mm0-c` accepted, or
with `--record-failures` to say how a failed one was measured. The post-exit
`--rekey` returned rc=0 and the statement audit over the finished namespace
rc=0; `sweep-exit-report.md` carries both logs, and the sweep's own summary
is quoted there verbatim.

The histogram it exited with, 105 failed rows of 3975:

| class | rows |
| --- | ---: |
| `mm0-rs ✗ over 10 GiB` | 55 |
| `mm0-rs ✗ over 6 GiB` | 24 |
| `mm0-rs ⏱ over 240 s` | 13 |
| `emit ⏱ over 240 s` | 12 |
| `mm0-c ✗ at sd1254: store overflow` | 1 |

**The memory-bound rows re-measured alone at 20 G.** A sweep bound is not a
verdict, so each of these rows — whichever bound it was recorded under — was
compiled on its own: the artifact the sweep left behind, `mm0-rs compile` in a
cgroup of `MemoryMax=20G` + `MemorySwapMax=4G`, a 1260 s cap (`probe-10gib.sh`):

| declaration | bound it hit | `.mm1` bytes | verdict | wall | peak |
| --- | ---: | ---: | --- | ---: | ---: |
| `ConLeche.Model.admVal_kid` | 10 GiB | 383,463,584 | OOM-killed — **out of reach** | 532 s | — |
| `ConLeche.Model.blk_ctorFit` | 10 GiB | 291,416,385 | closes at 20 G — **over budget** | 258 s | 10.6 GB |
| `ConLeche.Model.blockFormerFacts_of` | 10 GiB | 583,185,590 | closes at 20 G — **over budget** | 482 s | 18.2 GB |
| `ConLeche.Model.blockHoleCtx_canon` | 10 GiB | 408,633,662 | closes at 20 G — **over budget** | 370 s | 13.6 GB |
| `ConLeche.Model.blockRunLink` | 10 GiB | 588,639,908 | closes at 20 G — **over budget** | 437 s | 19.8 GB |
| `ConLeche.Model.blockTablesStage_of` | 10 GiB | 1,072,592,261 | OOM-killed — **out of reach** | 388 s | — |
| `ConLeche.Model.callWalkSyn` | 10 GiB | 486,066,952 | OOM-killed — **out of reach** | 408 s | — |
| `ConLeche.Model.divModClausesV_congr` | 10 GiB | 824,779,967 | OOM-killed — **out of reach** | 580 s | — |
| `ConLeche.Model.dyn_ctorFit` | 10 GiB | 254,028,240 | closes at 20 G — **over budget** | 386 s | 15.4 GB |
| `ConLeche.Model.dyn_nodeBlock` | 10 GiB | 325,514,105 | closes at 20 G — **over budget** | 259 s | 12.0 GB |
| `ConLeche.Model.eqRecFit` | 10 GiB | 414,826,898 | closes at 20 G — **over budget** | 353 s | 17.6 GB |
| `ConLeche.Model.eqRecLaw` | 10 GiB | 263,379,100 | closes at 20 G — **over budget** | 250 s | 13.9 GB |
| `ConLeche.Model.frameAccOut_of` | 10 GiB | 296,725,774 | closes at 20 G — **over budget** | 259 s | 10.8 GB |
| `ConLeche.Model.frameCtor_acc` | 10 GiB | 571,349,814 | closes at 20 G — **over budget** | 601 s | 20.0 GB |
| `ConLeche.Model.genArgs_graded` | 10 GiB | 230,388,792 | OOM-killed — **out of reach** | 436 s | — |
| `ConLeche.Model.genCall_data` | 10 GiB | 479,451,600 | OOM-killed — **out of reach** | 289 s | — |
| `ConLeche.Model.genClsRd_mem` | 10 GiB | 319,177,221 | closes at 20 G — **over budget** | 442 s | 16.8 GB |
| `ConLeche.Model.genCls_coreI` | 10 GiB | 301,079,647 | closes at 20 G — **over budget** | 404 s | 12.5 GB |
| `ConLeche.Model.genCls_coreII` | 10 GiB | 325,432,092 | closes at 20 G — **over budget** | 278 s | 10.9 GB |
| `ConLeche.Model.genCls_dec` | 10 GiB | 359,498,675 | closes at 20 G — **over budget** | 284 s | 14.0 GB |
| `ConLeche.Model.genCls_open` | 10 GiB | 271,554,105 | closes at 20 G — **over budget** | 368 s | 16.7 GB |
| `ConLeche.Model.genFit1_core` | 10 GiB | 521,400,891 | OOM-killed — **out of reach** | 323 s | — |
| `ConLeche.Model.genFit2_core` | 10 GiB | 536,769,956 | OOM-killed — **out of reach** | 898 s | — |
| `ConLeche.Model.genHstepG` | 10 GiB | 620,300,164 | OOM-killed — **out of reach** | 570 s | — |
| `ConLeche.Model.genIhFree_run` | 10 GiB | 371,506,700 | OOM-killed — **out of reach** | 374 s | — |
| `ConLeche.Model.genIhMot` | 10 GiB | 324,351,423 | OOM-killed — **out of reach** | 537 s | — |
| `ConLeche.Model.genIhUnder` | 10 GiB | 309,565,468 | OOM-killed — **out of reach** | 347 s | — |
| `ConLeche.Model.genMem_K` | 10 GiB | 295,935,565 | closes at 20 G — **over budget** | 259 s | 10.2 GB |
| `ConLeche.Model.genMinorSetup` | 10 GiB | 450,403,739 | OOM-killed — **out of reach** | 438 s | — |
| `ConLeche.Model.genMinorTower` | 10 GiB | 315,445,978 | OOM-killed — **out of reach** | 450 s | — |
| `ConLeche.Model.genMinor_pt` | 10 GiB | 399,637,082 | OOM-killed — **out of reach** | 550 s | — |
| `ConLeche.Model.genMotRds` | 10 GiB | 376,439,737 | OOM-killed — **out of reach** | 299 s | — |
| `ConLeche.Model.genNodeFrameTie` | 10 GiB | 309,482,723 | closes at 20 G — **over budget** | 176 s | 10.3 GB |
| `ConLeche.Model.genOutCtorFit` | 10 GiB | 275,284,370 | closes at 20 G — **over budget** | 195 s | 10.6 GB |
| `ConLeche.Model.genOutCtorOwn` | 10 GiB | 405,288,612 | closes at 20 G — **over budget** | 493 s | 15.6 GB |
| `ConLeche.Model.genOutCtorRefit` | 10 GiB | 302,866,798 | closes at 20 G — **over budget** | 259 s | 10.7 GB |
| `ConLeche.Model.genOutExtra` | 10 GiB | 398,773,647 | closes at 20 G — **over budget** | 396 s | 14.2 GB |
| `ConLeche.Model.genOut_T` | 10 GiB | 333,107,907 | closes at 20 G — **over budget** | 490 s | 17.6 GB |
| `ConLeche.Model.genOut_pin` | 10 GiB | 287,417,628 | closes at 20 G — **over budget** | 415 s | 11.9 GB |
| `ConLeche.Model.genOutsideClass_reachedNode` | 10 GiB | 360,408,186 | closes at 20 G — **over budget** | 242 s | 12.3 GB |
| `ConLeche.Model.genParams_fit_run` | 10 GiB | 293,757,863 | closes at 20 G — **over budget** | 388 s | 11.8 GB |
| `ConLeche.Model.genRecCtx_nodes` | 10 GiB | 652,076,512 | OOM-killed — **out of reach** | 320 s | — |
| `ConLeche.Model.genRecEqs_wd` | 10 GiB | 641,893,590 | OOM-killed — **out of reach** | 565 s | — |
| `ConLeche.Model.genRecHdataS` | 10 GiB | 279,953,982 | closes at 20 G — **over budget** | 1256 s | 19.3 GB |
| `ConLeche.Model.genRecStage` | 10 GiB | 334,868,155 | closes at 20 G — **over budget** | 439 s | 15.7 GB |
| `ConLeche.Model.genRhs` | 10 GiB | 270,499,536 | closes at 20 G — **over budget** | 205 s | 10.1 GB |
| `ConLeche.Model.genRowParams` | 10 GiB | 246,347,141 | OOM-killed — **out of reach** | 389 s | — |
| `ConLeche.Model.genRow_hstep` | 10 GiB | 304,069,804 | closes at 20 G — **over budget** | 1069 s | 11.2 GB |
| `ConLeche.Model.genRows3_mem` | 10 GiB | 456,518,686 | OOM-killed — **out of reach** | 956 s | — |
| `ConLeche.Model.genRows3_out` | 10 GiB | 325,249,613 | closes at 20 G — **over budget** | 488 s | 13.0 GB |
| `ConLeche.Model.genRuleRaZ` | 10 GiB | 239,485,910 | closes at 20 G — **over budget** | 375 s | 15.4 GB |
| `ConLeche.Model.genRule_shapeD` | 10 GiB | 317,691,865 | closes at 20 G — **over budget** | 171 s | 10.4 GB |
| `ConLeche.Model.genRun_below` | 10 GiB | 328,100,716 | closes at 20 G — **over budget** | 554 s | 18.1 GB |
| `ConLeche.Model.genRun_frame` | 10 GiB | 226,547,420 | closes at 20 G — **over budget** | 275 s | 11.8 GB |
| `ConLeche.Model.harvestDefn` | 6 GiB | 208,396,756 | closes at 20 G — **over budget** | 125 s | 7.2 GB |
| `ConLeche.Model.instCtor_read` | 6 GiB | 189,219,435 | closes at 20 G — **over budget** | 138 s | 6.9 GB |
| `ConLeche.Model.natOpRow_of` | 6 GiB | 227,243,171 | closes at 20 G — **over budget** | 109 s | 7.2 GB |
| `ConLeche.Model.natOpV_beq` | 6 GiB | 146,544,525 | closes at 20 G — **over budget** | 151 s | 6.4 GB |
| `ConLeche.Model.natOps_install` | 6 GiB | 559,949,512 | OOM-killed — **out of reach** | 375 s | — |
| `ConLeche.Model.param_read_eq` | 6 GiB | 188,472,028 | closes at 20 G — **over budget** | 204 s | 6.6 GB |
| `ConLeche.Model.pinnedStructT_congr` | 6 GiB | 228,404,668 | closes at 20 G — **over budget** | 120 s | 7.3 GB |
| `ConLeche.Model.quotIndFit` | 6 GiB | 370,601,760 | closes at 20 G — **over budget** | 343 s | 18.3 GB |
| `ConLeche.Model.quotIndLaw` | 6 GiB | 213,097,820 | closes at 20 G — **over budget** | 180 s | 8.9 GB |
| `ConLeche.Model.quotLiftExtra` | 6 GiB | 208,726,809 | closes at 20 G — **over budget** | 138 s | 6.6 GB |
| `ConLeche.Model.quotLiftFit` | 6 GiB | 434,534,448 | OOM-killed — **out of reach** | 420 s | — |
| `ConLeche.Model.quotLiftLaw` | 6 GiB | 406,847,186 | OOM-killed — **out of reach** | 378 s | — |
| `ConLeche.Model.recRuleLaw_stored` | 6 GiB | 183,950,588 | closes at 20 G — **over budget** | 285 s | 13.0 GB |
| `ConLeche.Model.recStagePinsOk` | 6 GiB | 355,864,053 | closes at 20 G — **over budget** | 418 s | 12.3 GB |
| `ConLeche.Model.recStage_of_gen` | 6 GiB | 266,832,042 | closes at 20 G — **over budget** | 236 s | 11.2 GB |
| `ConLeche.Model.stageBlockCtorsAt` | 6 GiB | 174,176,882 | closes at 20 G — **over budget** | 179 s | 7.4 GB |
| `ConLeche.Model.stageFixTable` | 6 GiB | 861,539,946 | OOM-killed — **out of reach** | 487 s | — |
| `ConLeche.Model.storedFieldShapes_of_walk` | 6 GiB | 632,311,653 | OOM-killed — **out of reach** | 497 s | — |
| `ConLeche.Model.storedMajorSub_ctx` | 6 GiB | 186,486,411 | closes at 20 G — **over budget** | 130 s | 6.8 GB |
| `ConLeche.Model.storedSwap_sem` | 6 GiB | 244,347,950 | closes at 20 G — **over budget** | 166 s | 8.9 GB |
| `ConLeche.Model.sumCtorData_of` | 6 GiB | 624,832,026 | OOM-killed — **out of reach** | 336 s | — |
| `ConLeche.Model.tgtNodePres_of_list` | 6 GiB | 482,280,778 | closes at 20 G — **over budget** | 493 s | 16.9 GB |
| `ConLeche.Model.trueVal_frameApp` | 6 GiB | 226,473,087 | closes at 20 G — **over budget** | 211 s | 8.1 GB |
| `ConLeche.Model.EnvModelM.renameCore` | 10 GiB | 251,444,344 | closes at 20 G — **over budget** | 373 s | 17.1 GB |
| `ConLeche.Model.targetAbs_read._f` | 6 GiB | 199,175,683 | closes at 20 G — **over budget** | 96 s | 8.2 GB |

79 re-measured; **53 close** at 20 G, so for them the `10 GiB`, `6 GiB` bound was the limit: those rows are over that budget, not out of reach; **26 are killed** by the cgroup at 20 G + 4 G of swap, which is the whole margin on this 30 GB host, so no bound below its ceiling closes them: out of reach.
<!-- 13.62c-sweep:end -->

**The rows that did not close at 20 G, asked at the host's own ceiling.** A 24 G probe cannot
be answered on this machine, and that is measured rather than assumed: a ballast in a 24 G
cgroup with `MemorySwapMax=0` touched 21.4 GiB, was killed there, and left `Memory peak:
21.4G` in the unit's record. So the 20 over-10-GiB rows the 20 G probe had recorded as
out of reach were re-run at **21 G, swap 0**, one at a time (`PROBE_MEM_GB=21
PROBE_SWAP_GB=0`, the same script, its own `probe-21gib.log`):

| verdict | rows | what it means |
| --- | ---: | --- |
| closes | 1 | `genMinorTower`, 421 s, 20.5 GB peak, 33 995 024-byte `.mmb` — over budget, not out of reach |
| host-bound | 2 | killed at 20.70 GB (`genFit1_core`) and 19.2 GB (`genFit2_core`) of a 21 G cap: the charge never reached the unit's bound, so the host ended them |
| at the 21 G cap | 17 | still out of reach, and still below the 24 G that was asked for |

Two things follow. The 20 G class was *mostly* budget-limited but not entirely: one of its rows
needs 21 G, which is the only verdict here that a bigger bound changed. And a kill below the
unit's own cap is not a verdict at all — `Memory peak` is the group's charge, so a peak that
stops short of `MemoryMax` says the machine ran out first, which is why the probe now labels
those rows `host-bound` instead of folding them into `out of reach`.

**Six runs, joined by declaration.** The block above is a union, not one run. The sweep that
started at 12:30 was ended by the kernel's OOM killer at 15:39 with 1 510 of 3 975 declarations
left (`systemctl` recorded `oom-kill`; the unit peaked at 10.3 GB, with a test scan of mine
running beside it and taking the host past 30 GB). Two shards ran from 15:45 over disjoint
*interleaved* halves of what remained — interleaved because the tail is not uniform and a
contiguous split would hand one shard every `genIh*` monster — each in a 12 G cgroup with the
sweep's own 10 GiB bounds, so a row's verdict did not depend on its measurer. They decided 162
declarations in 45 minutes (97 of them substantive, the rest memo hits), at peaks of 11.16 GB and
11.02 GB: the tail is memory-saturated, and three shards at that bound would need 33 GB on a
30.8 GB host, which is the overcommit that caused the kill in the first place.

So from 16:45 the remaining 1 348 declarations ran as **three** shards in 8 G cgroups with both
per-row bounds lowered to 6 GiB. That is a *different measurement*, not a smaller version of the
same one: its rows are recorded as their own class (`mm0-rs ✗ over 6 GiB`), and the probe table
re-measures them at 20 G exactly like the 10 GiB ones, with the bound each row was recorded under
as a column — the two classes are never folded into each other. Two details make a bound
attributable rather than a guess: each shard sets `OOMPolicy=continue`, so a cgroup kill takes the
child and not the unit, and a SIGKILL is classified as the bound it hit (`returncode in (-6, -9)`,
labelled with `min(cap, cgroup)` read from `/proc/self/cgroup`) instead of being reported as a
checker's rejection. All six runs write into the same ledger, and `merge-logs.py` joins them by
declaration, last write wins: no declaration is counted twice, so the closures and histogram
above are what one run over the whole namespace would have produced.

**Failures, the ledger, and which bound measured them.** The ledger now has a `verdict` column
(`pass`/`failed`) and a `reason`, appended after the existing twelve so a row written before them
still lines up and reads as a pass; `proved()` gates both memo paths — the exact
`(export, theory, mode, declaration)` row and the statement-digest index over
`statement_sha256` — so a recorded failure is measured again next run instead of becoming a hit
that skips the declaration. `--record-failures` writes those rows (`rules=0`, the checker's own
words as the reason), off by default because a 10 GiB row costs minutes. Until it existed a
failed declaration left no row at all, which is why the runs up to the OOM kill wrote only
passes; the two shards that finished the tail ran with `--record-failures`, so their failures
are rows too, with the bound in the reason.

What the ledger still cannot express is *which bound* measured a failure. A row's identity is the
export, the theory, the mode and the declaration; the sweep's 10 GiB is in none of them, so a
`failed: mm0-rs: over 10 GiB` row and the 20 G re-measurement of the same declaration would land
under one key with two different caps, and the last one written would describe the other. That is
why the 20 G verdicts stay in `probe-10gib.log`, the exit report and the block above, where the
cap is a column: entering them needs the bound in the key, not just the verdict in the row.

Every finished row survives in the ledger, so a resume replays the finished set as `memo` hits —
minutes, not the hours the real work took — which is why the run was restarted once per defect
(the recursion limit, the reader, the checker's heap) instead of exiting on a histogram that
counts a fixed defect's output. The block above is *rendered*, not transcribed:
`_build/conleche/fold-sweep.py` reads `model-scan.log` for the closures, the rules applied and the
per-row verdicts, the ledger for its row count, and `probe-10gib.log` for the 20 G verdicts, and
rewrites everything between the two markers. The chain that runs it (`chain-after-sweep.sh`) is
one unit: wait for the sweep, `--rekey` and audit (`sweep-exit-report.md`), probe, fold. The
histogram is also stamped across the `STORE_SIZE` rebuild `§13.62l` describes (14:20), the one
checker change made mid-run: rows decided before it met a 2^26 store, rows after it 2^27.

### 13.62d `swapP` and `swapTyP`: the 240 s emit bound was the limit, the checker is the wall

`§13.62c` left two rows with `emit: over 240 s`, which is a statement about the default
`SCAN_EMIT_TIMEOUT`, not about the declarations. Re-measured the same way `renameCore` was —
`--only` on the two names, `--no-memo` and a work directory of their own, `SCAN_EMIT_TIMEOUT=1800`,
`SCAN_EMIT_MEM_GB=12`, in a cgroup of its own (`MemoryMax=14G`, `MemorySwapMax=4G`) so that a
runaway emitter could not take the sweep down with it.

Both emits finish. The unit ran 20 min 8.6 s and ended with `mm0-rs ✗` on both declarations —
`over 10 GiB`, the checker's default `SCAN_MM0_RS_MEM_GB`, not a timeout anywhere. Timing the
emitter alone, `/usr/bin/time` on each declaration: **`swapP` 274.9 s wall** (the unit consumed
4 min 34.9 s over a 4 min 34.9 s wall, 1.2 G peak) and **`swapTyP` 877.6 s wall at 1 380 044 KiB
peak RSS**. The artifacts `swapP` leaves are 938 390 099 bytes of `.mm0`, 1 002 097 670 of
`.mm1` and 3 588 229 678 of conversion obligations; the emitter is a 1.3 GB process producing a
5.5 GB artifact in five to fifteen minutes, not a process that fails to finish.

So the answer is the opposite of the row's: 240 s was the limit, at 1.1× for `swapP` and 3.7× for
`swapTyP`, and the declarations are *large but emittable*. What stops them is the second bound —
`mm0-rs` at 10 GiB — which this pass did not raise; `§13.62f` raises it and answers that question
(it does not close them). The sweep keeps them as failures, but the reason belongs to the checker's
memory, and the `over 240 s` class it currently records is a default rather than a size.

### 13.62e The statement key did not line up: `--digest` and the ledger disagreed

Re-running the sweep did not need to *add* statement digests: every one of its 768 rows already
carries a 64-hex `statement_sha256`, and the retained statements live under `stmt/<digest>/`. What
the re-run exposed is that the key never matched. A same-export re-run replays rows by name (475
`memo` hits and counting), so the statement-digest path — `digest_of()`, which exists to recognise
a statement under a *different* export — fired zero times in every run so far. Forcing it with a
ledger copy whose export column was replaced by a synthetic id, over ten declarations, matched
none of them: all ten were emitted and re-verified from scratch.

Two defects, both measured rather than inferred:

1. **`lean-typing-proof --digest` hashed a different goal than `--spine` writes.** For an open goal
   the artifact's band is `theorem thm_X: $ tty <ctx> <value> <type> $;` with the value the
   emitter holds, while `--digest` read the declared type's spool. The two are byte-identical for
   most declarations and differ for `ConLeche.Model.GenClsRd.hds`, `.GenClsRd.hψ` and
   `.GenPreSem.live` — deterministically: two `--spine` runs of `.hds` produce the same band
   (sha256 `0ed1fc23…`, 2 494 bytes) while `--digest` reported `40c53d6d…`. The pieces are now
   selected the way the artifact selects them — `(val_path, ty_path)` when the value is closed
   `(body, body_ty)` when it is open — and all five sampled declarations (`.hds`, `.hψ`, `.live`,
   `.split`, the closed `.fvsP`) now reproduce their band exactly.
2. **The first content ledger hashed the wrong span.** `.BlockCtorPick.fvsP`'s row records
   `c62f65fe…`, which is the sha256 of the *whole retained file* — header, payload constants,
   assumptions and the state prose — not of its goal band; that band hashes `23589abc…`, which is
   what `--digest` now prints. No digest could ever have matched such a row. `lean-proof-scan
   --rekey --memo=DIR` recomputes each row's key from the band of the statement it retained
   (`STATED_MARK`) and deposits that band under `stmt/<digest>/`; it re-verifies nothing, because
   the statement is not changing, only the way it is identified. On this ledger: **475 of 768 rows
   recomputed**, a second run recomputes 0, and 0 rows were missing their statement.

With both fixed, the same forced re-export probe returns **10 of 10 `same statement as` in 84.7 s**
— no emitter, no `mm0-rs`, no `mm0-c`, about 8.5 s per declaration, which is the export index and
not the proof. That is the path `§13.62b` keyed the ledger for, exercised for the first time.

That left the whole namespace unasked, and the serial estimate — 3 975 declarations at ~8.5 s, ≈9.4 h
— made it look like a second sweep. It is `§13.62g`: ten at a time, the same 8.5 s per declaration
is 1 h 28 min of wall clock. The `--rekey` of the live ledger is the part that still waits for the
sweep, because that ledger is being appended to and `--rekey` rewrites it in one pass.

### 13.62f The checker's budget raised to 24 GiB: `swapP` and `swapTyP` still do not close

`§13.62d` left the two declarations failing on `mm0-rs: over 10 GiB` without moving that bound, so
the next question is the obvious one: is 10 GiB the wall, or merely the first budget that happened
to be set? Re-measured at three higher bounds, each in a cgroup of its own and with
`SCAN_MM0_RS_TIMEOUT`/`--spine` unchanged unless stated.

**16 GiB, full scan path** (`SCAN_EMIT_TIMEOUT=1800`, `SCAN_EMIT_MEM_GB=12`,
`SCAN_MM0_RS_MEM_GB=16`, `SCAN_MM0_RS_TIMEOUT=1800`, `--only` + `--no-memo`): `swapP` rc=1 after
339.5 s wall (peak RSS 16 753 120 KiB) and `swapTyP` after 863.3 s (peak 16 717 476 KiB), both
`mm0-rs ✗ … over 16 GiB`. The emit is unchanged at ~275 s for `swapP`, so the checker spends about
a minute climbing to the cap and then dies there — not a timeout at any bound.

**24 GiB, checker only**, on the artifact pair the 16 GiB pass left behind (so the emit is not paid
again): `full.mm1` 1 002 115 772 bytes for `swapP`, 1 470 648 668 for `swapTyP`. Both abort in
`elab full.mm1` with "memory allocation of 112 bytes failed" (rc 134 = SIGABRT, the signal the scan
already classifies) after **74 s at 23.1 GiB peak RSS** (`swapP`) and **56 s at 24.0 GiB**
(`swapTyP`). More than doubling the default budget moves the failure by nothing except the number in
the message.

**26 GiB** was attempted and the cgroup OOM-killed it at 23.3 GB RSS + 1.4 GB swap peak (1 min
16.7 s wall); on this 30 GB host the flag cannot be furnished, so the requirement itself is past
what this machine can measure. The scaling is what the artifacts make obvious: 954 105 rules applied
(`swapP`, 152 104 assumptions) and 1 536 069 (`swapTyP`, 229 859) against ~1.0 and ~1.5 GB of
`.mm1` — the checker wants >24 GiB, more than 20× the bytes it reads, so neither the artifact nor
the derivation is the problem, `mm0-rs`'s elaboration memory is.

Conclusion: raising `SCAN_MM0_RS_MEM_GB` does **not** close these two. They stay in the sweep as
memory-limited failures — now with a measured floor (`>24 GiB` at a 10^6-rule term) instead of a
default — and the honest next step is not a bigger budget but a checker that does not need one
(`mm0-c` reads the same derivation from a `.mmb`, and the `.mmb` cannot be built without `mm0-rs`).

### 13.62g The re-export question over the whole namespace: 1 203 of 3 975 match by statement

`§13.62e` keyed the ledger on the statement and proved the key on ten declarations. Asking it of the
3 975 could not be done through the sweep: the scan reaches the statement path only by falling
through to an emit and both checkers when the name lookup misses, so every miss would have cost a
proof. `--audit-statements` asks the question directly — for each declaration it runs
`lean-typing-proof --spine --digest` (the export index and the encodes, no walk) and looks the
sha256 up in the ledger's statement index. Nothing is emitted, neither checker runs, the ledger is
only read, and the digests land in `<work>/statements.tsv`.

Run over the full namespace against a copy of the live ledger `--rekey`ed first, so that the 475
legacy rows carry band digests (1 196 rows, 1 172 distinct statements, 0 missing their retained
statement), ten declarations at a time in a 16 GB cgroup: **1 h 27 min 38 s wall, 13 h 12 min 57 s
CPU, 2.0 GB peak**. The 8.5 s per declaration of `§13.62e` is CPU, so the serial estimate of 9.4 h
was the shape of the work rather than its wall clock. The second run below took **74 min 32 s wall
for 12 h 8 min CPU**.

| verdict | ledger at 1 196 rows (15:20) | ledger at 1 389 rows (16:36) |
| --- | --- | --- |
| same statement, under the declaration's own name | **1 172** | **1 365** |
| same statement, under another declaration | **31** | **33** |
| digest the ledger has no row for | 2 762 | 2 567 |
| no digest produced | 10 | 10 |
| row exists, statement differs | **0** | **0** |

**1 203 of 3 975 (30.3 %) match by statement** at the snapshot, and **1 398 (35.2 %)** on the
ledger the sweep stopped with. The first row is the ledger's *distinct* statement count, not its
row count — 1 172 of 1 196 and 1 365 of 1 389 — because 24 rows are byte-identical to a twin's
statement and the audit reports the first index entry for a digest (last paragraph below). The
second row is the re-export path doing what it was keyed for — a statement carried over because
the bytes agree, not the names: 31 and 33 rows, of which 24 are those twins and 7 and 9 are
genuine cross-name matches (9 in the later run rather than 7 because the ledger had grown). They
are the `_auto_1`/`_sparseCasesOn_1`/`match_1`/`_f` helpers, and they collapse onto five
statements: `.coverTo_addLfp._auto_1` and `.denote_pinned_const._auto_1` both match
`EnvModel.acval_pinned._auto_1`; `.openLamsM._sparseCasesOn_1`, `.piCount._sparseCasesOn_1` and
`.piTail._sparseCasesOn_1` all match `PiConcl._sparseCasesOn_1`; `.piCount.match_1` and
`.piTail.match_1` both match `Rules.PiChain.match_1`; `.WellDenoted_mkAppN_head._f` matches
`Rules.mkAppN_head._f`, and `.ctxInstAtAV.match_1` matches `TeleEq.match_1`. Not one row is
contradicted by the export it
came from, in either run (0 of 1 196, 0 of 1 389), which is the result the two `§13.62e` fixes were
for.

The 2 762 and 2 567 are the sweep's unverified remainder, not disagreements — the namespace was
still being swept when the first run went out, and the second column is the ledger it stopped with.
That stop was not a clean one: at 16:35:04, after 3 h 51 min, the kernel OOM killer took processes
in the sweep's own cgroup, `.TgtNodePres.kit` the last declaration on its log. `§13.62h` reproduces
that kill on the declaration after it with nothing else on the host, and finds the memory in the
driver rather than in the audit (whose own peak was 2.0 GB); the sweep was restarted under a 22 GB
`MemoryMax` and 4 GB of swap, resumed from the 1 389-row ledger as `memo` hits, and killed again at
19:52 on the same declaration before the buffer was fixed. The `--rekey` that preceded the second
audit recomputed the same 475 legacy keys over those 1 389 rows (1 365 distinct statements, 0
missing their retained statement).

The 10 with no digest are not budget-limited. A second run of just those at
`SCAN_EMIT_TIMEOUT=1800` — 7.5× the bound that reported them — fails identically in under two
minutes each, in the export's JSON decode:
`RecursionError: maximum recursion depth exceeded while decoding a JSON object`, for the deeply
nested bodies of `.eqRecFit`, `.eqRecLaw`, `.genFit1_core`, `.genIhFree_run`, `.genNodeCalls`,
`.genRule_residue`, `.quotIndFit`, `.quotIndLaw`, `.quotLiftFit` and `.quotLiftLaw`. That is depth,
not time or memory, and `§13.62i` is the depth: one recursion limit, raised, after which all ten
digest and none of them is a parse failure.

One more number to keep straight: the ledger's rows outnumber its distinct statements — 1 196 against
1 172 at the snapshot, 1 389 against 1 365 later — because 24 rows are byte-identical to another
row's statement (`.CtxOkP.forallE_body` and `.CtxOkS.forallE_body`, their `_ty` companions, …). That
is also why the per-declaration log lists a few of a declaration's own rows under a twin's name:
the index keeps a list per digest and the audit reports the first entry.

### 13.62h The sweep's OOM was the driver holding the checker's 4.5 GB rejection trace

`§13.62c` and `§13.62g` both ended at the same line, `.TgtNodePres.kit`, with the kernel OOM killer
named and no process to blame. The declaration after it settles the question: run alone
(`--only`, its own cgroup at `MemoryMax=20G` and `MemorySwapMax=2G`, nothing else on the host) it
still takes the unit down. The kill is not a proof tool's: the driver holds **20.5 GB** (VmHWM
20 662 696 kB, 18 GB of it anonymous heap) while its only child, `mm0-c`, sits at 186 MB.

The memory was in the pipe. On this declaration `mm0-c` rejects the emitted `.mmb` (17 602 560
bytes, from a 170 564 417-byte `.mm1` and 416 916 314 bytes of conversion obligations) with
`at thm__proof_1: heap overflow`, and then prints the derivation it rejected: **4.5 GB of stderr in
about eleven minutes**. `lean-proof-scan` ran both checkers with `capture_output=True`, so every
byte of that dump had to be resident in the driver before the verdict could be read — at the 22 GB
`MemoryMax` the cgroup killed the unit by the time the trace reached 20 GB. The audit sharing the
host at 16:35 was not a factor; the 19:52 kill happened with no audit running at all.

The fix is to stop reading a transcript into memory: the checker's two streams go to files in the
work directory, only the verdict is read back — the last line before the `── the derivation ──`
banner, since the *last* line of the file is a fragment of the dump — and the files are deleted once
the reason is out. Re-measured after the fix, same declaration, same cgroup: **847 s wall, 9.0 GB
peak (the `mm0-rs` bound, not the driver's), clean exit**, reporting `mm0-c: at thm__proof_1: heap
overflow`. The 4.5 GB went to disk and was discarded.

The rejection itself is not a budget. `mm0-c` takes no heap argument (`Incorrect args; use
'mm0-c MMB-FILE < MM0-FILE'`), so its heap is a buffer fixed at compile time in the verifier: a
derivation this wide does not fit it, which is a capacity fact about the checker and is now its own
failure class (`over the checker's own heap`) instead of being reported as "out of memory".
`§13.62j` measures that capacity: the buffer is compile-time constant, the shortfall is 6 % of it,
and at twice the size the same artifact verifies in 1.9 s. It also
got a time budget for the first time (`SCAN_MM0_C_TIMEOUT`, 900 s): it never needed one while every
rejection was small, and now a rejected giant cannot hold the sweep for as long as its trace takes
to write.

### 13.62i The ten undigested statements were a recursion limit, not a parse failure

`§13.62g` left ten declarations with `no digest produced` even at `SCAN_EMIT_TIMEOUT=1800`, and the
row could be read as an export those declarations defeat. Run alone with the traceback kept, it is
not the decode: the frames go `Deriver._enc` → `_enc_tokens` → `self.exprs[eid]` → `json.loads`, and
the scanner raises `RecursionError: maximum recursion depth exceeded while decoding a JSON object`
because *it* is called a thousand frames down, not because the record is deep. The records are four
braces deep at most — measured by scanning every one of the export's 9 361 371 lines for its
per-line nesting, which peaks at 4 — so the depth belongs to the derivation walk. A limit one
frame from the top is a limit, and the statements were never the problem.

The fix is one line in `scripts/lean2mm0` (which both the emitter and `lean-proof-scan` import):
raise the interpreter's limit to at least 20 000. Four thousand already decodes `.eqRecFit` and
returns digest `253ff17f…` in **10.0 s / 470 MB**, the same digest `20 000` and `60 000` return in
10.0 s / 486 MB, so the margin above what this export needs costs nothing measurable.

Re-audited with `--only` on the ten names against the live ledger: `digest unavailable: 0` (from
10), `statement differs: 0`, `no ledger row: 10` — the ten fall in the sweep's unproved remainder,
which is the verdict their neighbours get and not a gap in the digest path. **All 3 975 declarations
now have a statement digest.**

The same limit was behind 24 of the sweep's `emit ✗` rows, in five wordings — "in comparison",
"getting the repr of an object", "getting the str of an object", "decoding a JSON object" and the
bare message — because the limit is reached through whichever C entry point runs deep in the walk.
`.eqRecFit` re-emitted after the fix: **139.5 s, 414 754 840 B `.mm0`, 414 808 796 B `.mm1`,
2 800 990 631 B of conversion obligations**, so what those rows needed was the limit and not a
smaller term. Whether they close is now the `mm0-rs` budget question of `§13.62c`, not a crash in
the decoder. The sweep was restarted on the fix (its 2 472 ledger rows replay as `memo` hits) so the
failure histogram it exits with counts this class at its real size rather than as its own.

### 13.62j The checker's heap was 6 % short: `.TgtNodePres.kit._proof_1` verifies at twice the size

`§13.62h` called the `mm0-c` rejection a capacity fact, which is a claim one can check, because the
capacity is a compile-time constant. In the checker's `verifier_types.c` the proof heap is
`HEAP_SIZE 65536` `u32` entries — 256 KB, beside `STORE_SIZE` 2^26 bytes, `UNIFY_HEAP_SIZE` 65 536
and a 65 536-entry stack. `mm0-c` takes no argument for it, but it is a `#define`: the seven checker
sources were copied to `_build/mm0-c-big` and `_build/mm0-c-2x` (with `-DHIGHWATER` on the second)
and built with `gcc -O2`, leaving `../mm0-rs/mm0-c` and the installed `~/.local/bin/mm0-c`
untouched.

The artifact is the one the previous sweep left behind, kept under `_build/conleche/mm0c-heap/`
(`full.mmb` 17 602 560 B against a 165 512 236-byte `full.mm0`). At the default heap it reproduces
`§13.62h`'s `heap overflow`. At `HEAP_SIZE (1 << 17)` — twice the default, 512 KB — it **verifies:
exit 0 in 1.9 s wall, 195 MB peak RSS**, and the highwater counters say how close it was:

| buffer | highwater | size | used |
| --- | --- | --- | --- |
| proof heap | **69 478** | 65 536 → 131 072 | 106 % of the default, 53 % of 2× |
| store | 12 737 020 | 67 108 864 | 19 % |
| unify heap | 4 846 | 65 536 | 7 % |
| stack | 200 | 65 536 | 0.3 % |
| unify stack | 44 | 256 | 17 % |

Exit 0 is past the checker's own `not all sorts / terms / theorems proved` checks and its sorry
check, so the derivation is accepted, not merely un-rejected. The shortfall was **6.0 % of one
buffer** — 3 942 entries — and no other buffer was within a factor of five. The repair is a
one-line change upstream in `mm0-c`, and it is applied: `HEAP_SIZE (1 << 17)` now sits in
`../mm0-rs/mm0-c/verifier_types.c` (committed there as `4bbd4fe`), the normal build
(`gcc main.c -O2`, no `-D` flags) was installed as `~/.local/bin/mm0-c`, and *that* binary
re-verifies the same artifact in **1.78 s / 195 632 KB peak, exit 0**. The `-DHIGHWATER` copies
under `_build/mm0-c-*` stay as the measurement build; the default build prints no counters. The
sweep was restarted on the installed checker, so `over the checker's own heap` is no longer a
class the run can produce unless a larger derivation outgrows 2^17 — the class meant "this
checker's constant", not "this derivation is wrong".

That restart also needed the driver to stop resolving the checker by name. Inside `nix develop` the
name resolves two ways, measured both: `nix develop -c bash -c 'command -v mm0-c'` gives the nixpkgs
package (`/nix/store/…-mm0-0.1.0-unstable-2026-09-30/bin/mm0-c`), while `nix develop -c bash -lc
'command -v mm0-c'` gives `/home/leo/.local/bin/mm0-c` — the login shell puts `~/.local/bin` ahead
of the store paths. The sweep's own shape is the second one (`bash -lc` outside, `nix develop -c
python3` inside), so it already resolved the installed rebuild; that is consistent with the part-6
log, where `.TgtNodePres.kit._proof_1` is no longer a non-pass but `pass ✓` — 65 334 rules, a
170 564 417-byte derivation, reachable only by a checker that exits 0 on it. The stock copy, run on
the preserved artifact with its dump discarded, was still running at 120 s (it spends the time
producing the rejection dump `§13.62k` describes); the installed build exits 0 in 1.78 s. Because
the resolution depends on the shape of the shell, the driver takes the path from `SCAN_MM0_C`
(default `mm0-c`, overridable like the other bounds) and the sweep runs with
`SCAN_MM0_C=/home/leo/.local/bin/mm0-c`, visible in the unit's environment. Checked both ways: one
declaration through the override (`.declBasisPB_emptyK`, 8 447 rules, **17.0 s, pass**) and the same
run pointed at a path that does not exist, which stops with `FileNotFoundError` instead of falling
back to the package.

No second row in the run hit *that* class, and none can while the heap is 2^17: the next `mm0-c`
non-pass, `.declQuotPB_at`, is a capacity fact about a different buffer — `§13.62k` finds the reader
that was hiding its verdict, and `§13.62l` measures the shortfall.

### 13.62k The reason reader read the wrong end of the dump: `.declQuotPB_at`'s verdict

The row above is a *reason* that is not one: `mm0-c ✗ .declQuotPB_at: mm0-c: ucc (tsucc (tsucc …`
is a piece of the statement, cut mid-token. The reader
(`mm0_c_reason()` in `scripts/lean-proof-scan`) took the last non-empty line before the
`── the derivation ──` banner in the first 8 KiB of stderr, on the reading that the checker prints
its verdict, then the banner, then the statement it rejected.

Reproduced from `mm0-c`'s own `fail()` (`verifier.c`), which prints in this order: `stmt:
<offset>`, the command dump, a blank line, the verdict (`at <name>: <reason>`, or the reason alone
when it has no name), and only then `debug_print_input()`, which echoes the input line it was
reading. The old reader therefore depended on the banner being inside its 8 KiB prefix, and for a
`URef` command the dump is not a banner but *the expression being unified, on one line* —
`debug_print_cmd` prints it with `debug_print_expr`. On `.declQuotPB_at` that line ran past the
prefix, so the split found no banner, `last_meaningful()` returned the tail of the dump line, and
the row recorded a fragment of `tsucc` arithmetic as the checker's decision.

The reader now parses the layout instead of a prefix: it reads the stream in 1 MiB chunks, drops
everything before the blank line that ends the command dump, and returns the line after it — a
`\n\n` straddling a chunk boundary is carried one byte. Without a `stmt:` header the verdict is
the first line, which covers the checker's standalone messages (`at %lX: 'thm' uses sorry`,
`error: some theorems used sorry`) and parser failures before the first statement. Nothing after
the verdict is read, which is what matters: the echo is up to 4.5 GB on
`.TgtNodePres.kit._proof_1`. A 256 MiB cap on the scan bounds a pathological dump; on overflow
the reason is the checker's stdout (empty in every rejection measured), not a dump fragment.

Verified against measured output, not only constructed cases: the real dump `mm0-c` produced on
`_proof_1` before it was killed (10 705 709 B of `heap overflow` dump, captured at
`_build/conleche/mm0c-heap/real.err`) yields `at thm__proof_1: heap overflow`; a 1 107 819-byte
synthetic `URef` line — the shape that defeated the old reader — yields its verdict; the
boundary at 64 KiB, at 64 KiB + 1 MiB − 1, + 1 MiB, and the same two offsets one chunk later all
yield the verdict; the no-header and empty-stream cases yield their line and `(no output)`. The
sweep was restarted on this reader as well, so the failure histogram it exits with names
classes instead of quoting derivations — the reason `§13.62c`'s closures could not be folded from
the part-4 log.

In the sweep it does read the checker's line. `§13.62j`'s fragment is now

```
mm0-c ✗ .declQuotPB_at: mm0-c: at sd1254: store overflow
```

— a named statement, the checker's own reason, and a class the histogram can count. What that
verdict means is `§13.62l`.

### 13.62l The second buffer: `.declQuotPB_at`'s store was 31 % short

`§13.62k`'s verdict is a capacity fact of the same family as `§13.62j`'s heap, on a different
buffer: the derivation is 10 570 rules and 3 838 assumptions, a 6 051 136-byte `full.mmb` against
a 118 588 845-byte `full.mm0`, and what it runs out of is the checker's expression arena,
`STORE_SIZE (1 << 26)` bytes — 64 MB. `§13.62j`'s `_proof_1` used 19 % of that arena; this one
needs more than all of it. The `-2x` measurement build doubled only the heap, so a copy with
`STORE_SIZE (1 << 27)` and `-DHIGHWATER` was built from the same sources (`_build/mm0-c-store2x`,
`gcc -O2`, nothing else changed) and the artifact the sweep kept for the failed declaration — a
non-pass leaves its work directory behind — checks at that size:

**exit 0, 2.54 s wall, 208 892 KB peak**, and the counters say which buffer was binding:

| buffer | highwater | size | used |
| --- | --- | --- | --- |
| store | **87 780 488** | 67 108 864 → 134 217 728 | 131 % of the default, 65 % of 2× |
| proof heap | 5 433 | 131 072 | 4 % |
| unify heap | 3 653 | 65 536 | 6 % |
| stack | 423 | 65 536 | 0.6 % |
| unify stack | 91 | 256 | 36 % |
| hypothesis stack | 3 | 256 | 1 % |

The shortfall is 20 671 624 bytes — 31 % of one buffer — and no other buffer reaches 6 % of its
size (the 36 % is 91 entries of a 256-entry stack). So the row is *large*, not *wrong*: `store
overflow` names the checker's constant, exactly as `heap overflow` did in `§13.62h`. Raising
`STORE_SIZE` upstream is the same one-line question the heap answered, and the answer is the same:
`STORE_SIZE (1 << 27)` now sits in `../mm0-rs/mm0-c/verifier_types.c` (committed there as
`445757e`), and the normal build (`gcc -O2`, no `-D` flags) was installed over
`~/.local/bin/mm0-c`. The installed binary re-verifies both artifacts: `.declQuotPB_at` **exit 0
in 1.59 s, 208 900 KB peak**, and `§13.62j`'s `_proof_1` still **exit 0 in 1.97 s, 195 644 KB**, so
the wider arena costs 64 MB more of static array (64 → 128 MB) and no time worth reporting.

The whole pipeline was then re-run on that one declaration rather than trusting the checker stage
alone: `--only` on `ConLeche.Model.declQuotPB_at`, a ledger of its own, `SCAN_MM0_C` on the
installed build, in a transient unit capped at 12 G — **`pass ✓ .declQuotPB_at [thm] rules=10570
assumptions=3838`, 87.1 s elapsed, 1/1 verified closures**. Its row is now in the live ledger
(2 476 entries): the sweep is that file's only writer until it exits, so the row and its retained
`stmt/` file were appended exactly as `ledger_append` writes them — one atomic append — instead of
pointing a second scan at the same ledger.

One consequence has to be stated where the fold reads it: the checker was replaced *while the
sweep was running* (installed by `mv`, so the running process kept its old inode and no
`ETXTBSY`), which means the rows it checked before 14:20 met `STORE_SIZE 2^26` and the rows after
it meet 2^27. The exit histogram is therefore stamped across one checker rebuild — the only such
boundary in it, and the reason a `store overflow` row can only come from the early part. Had it
been left alone, the run would have been homogeneous; it was repaired on request, and the mixed
histogram is cheaper than replaying 2 100 rows to recover a property that is now known.

---

## 14. Next plan: closing the 104 `ConLeche.Model` rows and scaling the progressive translator (2026-11-27)

Section 13 left the `ConLeche.Model` namespace sweep at **3 871 / 3 975** verified declarations
(`§13.62c`, `§13.62j`, `§13.62l`) with **0** logic rejections and **104** resource failures.
Re-probing those rows at 20–21 GiB (`§13.62c`, `§13.62d`, `§13.62f`) established that the
bottleneck is not Lean soundness or `mm0-c` verification, but `mm0-rs` elaboration memory and
emitter redundancy/startup overhead. This section records the empirical review on
`../con-leche/_out/capstone.ndjson` and sets out a single, step-by-step five-phase plan to
resolve those failures and harden the progressive generate-verify-discard pipeline.

### 14.1 Empirical review on `ConLeche.Model` (five measured root causes)

Using `../con-leche/_out/capstone.ndjson` (484 MiB / 507,370,115 B, 8,954,878 expressions,
27,748 declarations in closure, 3,975 `ConLeche.Model` declarations with values) as the
diagnostic benchmark, profiling and artifact inspection exposed five concrete root causes:

1. **The primary wall (all 104 remaining failures): `mm0-rs` elaboration memory (20–36× file size).**
   - Every non-passing `ConLeche.Model` row fails on `mm0-rs` memory/time or `emit` time—none is
     rejected for soundness (`§13.62c`, `§13.62d`, `§13.62f`).
   - Measured on `ConLeche.Model.EnvModelM.renameCore` (`full.mm0` 243.5 MB, `full.mm1` 251.4 MB):
     - `mm0-rs compile`: **373 s, 17.1 GB peak RSS**, producing a **29,966,736 B** `.mmb`
       (`_build/conleche/as-check.mmb`).
     - `mm0-c` (`_build/mm0-c-store2x/mm0-c-store2x`) verifying that exact `.mmb` against
       `full.mm0`: **2.74 s, 313 MB peak RSS** (store 41,130,568 / 134,217,728 B, proof heap
       87,616 / 131,072, stack 850 / 65,536, unify stack 126 / 256, unify heap 14,635 / 65,536).
   - On larger rows (`admVal_kid`, `genArgs_graded`, `blockTablesStage_of`, `swapP`, `swapTyP`),
     `mm0-rs` OOM-kills past the host's 21 GiB ceiling because it re-expands `def sdK` at every
     use during elaboration (`§13.57`, `§13.61`).
   - **Implication:** Direct `.mmb` synthesis from the derivation (still checked end-to-end by
     the frozen `mm0-c` C verifier against `full.mm0`, adding **zero** to the trusted computing
     base) completely bypasses `mm0-rs`'s 36× RAM wall.

2. **Massive redundancy in generated `.mm0` files (pushing large rows past `mm0-c`'s 512 MiB `INPUT_SIZE`).**
   Measured on existing failing `ConLeche.Model` artifacts:

   | Artifact | Total `.mm0` | `def sdK` | `axiom ax_*` | Repeated `ctx` inside axioms | `thm` |
   | --- | ---: | ---: | ---: | ---: | ---: |
   | `EnvModelM.renameCore` | 243.5 MB | 92.0 MB (8,600 defs, max 14.5 MB) | 119.9 MB (39,763 axioms) | **77.0 MB** | 27.2 MB |
   | `admVal_kid` | 356.6 MB | 158.0 MB (14,071 defs) | 147.5 MB (44,543 axioms) | **105.2 MB** | 44.8 MB |
   | `blockTablesStage_of` | 1,048.5 MB | 655.8 MB (27,344 defs, max 19.9 MB) | 356.1 MB (78,858 axioms) | **313.3 MB** | 30.2 MB |

   Three specific emitter bugs/omissions drive this bloat:
   - **Undeduplicated axioms (`scripts/lean-typing-proof:3543-3750`):** `const_ax`, `beta_ax`, and
     `field_ax` are deduplicated, but `deq_ax` (`ax_lev`/`ax_deq`), `ax_type`, and `ax_leaf` are
     **never deduplicated**. Measured on `EnvModelM.renameCore`:
     - `ax_lev`: **13,919 emitted → 27 unique (99.8% duplicates)**
     - `ax_deq`: **9,625 emitted → 1,034 unique (89.3% duplicates, 6.18 MB wasted)**
     - `ax_type`: **1,581 emitted → 413 unique (73.9% duplicates, 19.79 MB wasted)**
     - `ax_leaf`: **103 emitted → 36 unique (65.0% duplicates, 0.93 MB wasted)**
     - Total axioms on `renameCore`: **39,763 → 16,045 (−59.6%)**.
   - **Unshared context spines (`Deriver.ctx_str`, `scripts/lean-typing-proof:3278-3301`):**
     `renameCore`'s 5,733 `ax_const` axioms reference only **23 distinct constants** across
     **694 distinct contexts**, repeating `(tcons ... tnil)` for **64.75 MB** (7.21 MB if each
     distinct context is written once, and **313.3 MB** across all axioms on `blockTablesStage_of`).
     Sharing contexts as incremental nullary defs (`def cxK: Term = $ (tcons <dom> cxParent) $;`)
     collapses context repetition to <1 MB.
   - **Unsplit `def` bodies:** `LTP_DEF_BODY_MAX` defaults to `1 GiB`
     (`scripts/lean-typing-proof:511`), so 14–20 MB `def` bodies are never split (contributing to
     655.8 MB of `def`s on `blockTablesStage_of`).

3. **Emitter CPU hotspots (`cProfile` on `ConLeche.Model.declQuotPB_at`, 74.8 s total).**
   - `Export.__init__` re-indexing every subprocess: **26.44 s (35.3%)** — `scripts/lean-proof-scan`
     spawns a fresh `lean-typing-proof` process per declaration, re-hashing 507 MB with SHA-256
     (0.80 s, unused by `lean-typing-proof`) and re-scanning 9,361,371 lines (calling `fh.tell()`
     9.36M times = 3.12 s). Plus `Deriver.ind_type` / `ind_decl` re-scan all 507 MB again (1.73 s)
     even though `Export.__init__` already read every `"inductive"` record.
   - Writing unused `_obligations.jsonl`: **23.33 s (31.2%)** + 200 MB–3.6 GB disk I/O —
     `lean-proof-scan` never disables obligation output even though it immediately `unlink()`s
     `*_obligations.jsonl` on every pass.
   - Tree-walking `Enc._ds_bytes` (`scripts/lean-typing-proof:587-615`): **11.45 s (15.3%)** —
     walks the expanded tree with `_ds_walk=True` without consulting `self._ds_size` on children,
     doing redundant work on DAGs instead of O(|V|) bottom-up DP.
   - Tree-walking `Enc.digest` (`scripts/lean-typing-proof:821-847`): **4.65 s (6.2%)** —
     streams the full expanded string into SHA-256 on every miss instead of computing a cached
     O(|V|) structural DAG Merkle hash.
   - Quadratic proof-string concatenation in `Deriver.infer` / `_chk` (`f"(ty_app {fproof} ...)"`)
     and O(N) list membership scans in `nat_name` (`scripts/lean-typing-proof:106-110`).

4. **Correctness bug in de Bruijn substitution/lifting for projections.**
   - In `Deriver._lift` (`scripts/lean-typing-proof:3161-3163`), `Deriver._subst0`
     (`scripts/lean-typing-proof:3214-3216`), and `Deriver.max_free`
     (`scripts/lean-typing-proof:3250-3276`), `"proj"` is treated as a closed leaf and returned
     unchanged instead of recursing into `e["proj"]["struct"]`. Any dependent structure projection
     referencing a `bvar` gets silently corrupted under `lift`/`subst0`.

5. **Progressive generate → verify → discard & disk-space defects in `scripts/lean-proof-scan`.**
   - **4× disk + 2× Python RAM during assembly (`lines 890–893`):** reads entire
     `*_typing.mm0`/`.mm1` into RAM via `.read_text()` to prepend `prefix_text`, keeping both
     `*_typing.*` and `full.*` simultaneously, then reads `full.mm0` and `full.mm1` into RAM
     **again** at `lines 947–949` for `ledger_append`.
   - **Leaked `full.mm0` on pass & multi-GB debris on fail:** `discard_proofs()` leaves
     `work/<decl>/full.mm0` on disk even though the stripped statement is already saved in
     `memo/stmt/<sha12>/`, and failures leave all 5 files (`*_typing.mm0/.mm1`, `full.mm0/.mm1`,
     multi-GB `*_obligations.jsonl`) behind (~17 GB across `_build/conleche/model*`).
   - **Non-progressive failure logging & concurrent write race:** `--record-failures` only flushes
     at process exit (`lines 962–968`), so an interrupted sweep loses failure rows; `index.tsv`
     appends are unlocked (`fcntl.flock` missing).
   - **Minor driver bugs:** directory name collision on `short` (`line 844`) and
     `"sorry" in (c.stdout + c.stderr)` false-positive if a declaration name contains `"sorry"`
     (`lines 501, 908`).

---

### 14.2 Global invariants (non-negotiable constraints)

1. **Do not modify `docs/cic.mm0` or `docs/cic_typing.mm0`.** Keeping `theory_sha` unchanged
   preserves all 3,871 verified rows in `_build/conleche/model.memo/index.tsv` and adds zero axioms
   to the TCB.
2. **Keep the goal band (`theorem thm_X: $ tty ... $;\n`) byte-identical** so `statement_sha256`
   matches the existing `ConLeche.Model` ledger across every optimization.
3. **Keep `scripts/check-lean-typing-proof` green** (0 moved artifacts in
   `scripts/lean-typing-proof.golden.tsv`). Every format-changing optimization (`--no-obligations`,
   `--compact`, `--emit-mmb`) must be opt-in on `scripts/lean-typing-proof` and enabled by
   `scripts/lean-proof-scan`.
4. **Always run `mm0-c` as the verification oracle** (`SCAN_MM0_C=/home/leo/.local/bin/mm0-c`).
   Never accept a proof without `mm0-c` exit code 0 and zero `sorry`.

---

### 14.3 Phase 1 — Byte-identical emitter speedups, `proj` bugfix, and progressive disk hygiene

**Goal:** Cut per-declaration emit time by ~3–5×, fix the `proj` de Bruijn bug, and bound
`scripts/lean-proof-scan` disk usage to O(1 declaration), with zero changes to default golden
output.

1. **`scripts/lean2mm0` (`Export.__init__`, lines 380–451):**
   - Add parameter `compute_sha: bool = True`; only run `file_sha256(path)` when `compute_sha` is
     `True` (set `self.sha256 = ""` otherwise).
   - Replace `off = fh.tell()` inside the `readline()` loop with an integer accumulator
     `off = 0; ...; off += len(raw)` (exact in binary mode; removes 9.36M calls).
   - While processing `self._pending_inductives` in `_register_inductive` (or immediately after the
     loop), populate two dicts on `Export`:
     - `self.ind_decls: dict[str, dict]` mapping each inductive type's qualified name
       `self.name(t["name"])` to `ind`.
     - `self.ind_types: dict[str, int]` mapping each inductive type, ctor, and rec qualified name
       to its `"type"` eid.

2. **`scripts/lean-typing-proof`:**
   - Call `l2m.Export(export_path, lazy=True, compute_sha=False)` in `main()`.
   - In `Deriver.ind_decl` (`line 3008`) and `Deriver.ind_type` (`line 3033`): read directly from
     `self.ex.ind_decls` / `self.ex.ind_types` if present (keep file-scan fallback only if
     attribute absent).
   - Add `NATS_SET: set[str] = set()` beside `NATS` in `nat_name` for O(1) dedup.
   - Replace `Enc._ds_bytes(eid)` with an iterative/memoized O(|V|) DAG byte-length DP over
     `self._ds_size`, matching `_enc_tokens` exactly:
     - `bvar k`: `len(f"(tvar {nat_name('idx' + str(k))})")` if `not succ_idx` else `12 + 7 * k`
       (`"(tvar tzero)"` is 12, each `(tsucc ...)` adds 7).
     - `sort`: `len(self.sort(e))` (still registers level in `self.levels`).
     - `const`: `len(self.sym(self.ex.name(e["const"]["name"])))` (still registers sym in `SYMS`).
     - `natVal` / `strVal` / `sym`: `len(self.sym(...))`.
     - `mdata`: `size(expr)`.
     - `app`: `8 + size(fn) + size(arg)`.
     - `forallE`: `7 + size(type) + size(body)`.
     - `lam`: `7 + size(body)`.
     - `letE`: `15 + size(body) + size(value)`.
     - `proj`: `14 + 7 * idx + size(struct)` (`"(tproj "` 7 + `" "` 1 + `tzero` 5 + `")"` 1 = 14,
       plus `7 * idx`).
     - `tsubst`: `10 + size(b) + size(x)`.
     - *Pitfall:* Symbol/level registration order must stay identical to `_enc_tokens`. Walk children
       in `_enc_tokens` order (and verify `scripts/check-lean-typing-proof` stays 100%
       byte-identical).
   - Replace `Enc.digest(eid)` with a cached O(|V|) structural DAG Merkle hash (e.g.,
     `hashlib.blake2b(digest_size=16)` or `sha256` per node, memoized in `self._digest` with no
     tree expansion):
     - Strip `mdata` transparently.
     - Hash `letE(body, value)` using the **exact same tag and structure** as `app(lam(body), value)`
       (`H("app", H("lam", digest(body)), digest(value))`), because `_enc_tokens` encodes both to
       identical text `(tapp (tabs body) value)`.
     - Hash `const`, `natVal`, `strVal`, `sym` using their canonical symbol key (same string passed
       to `self.sym(...)`), and `sort` using `str(e["sort"])`, so two nodes have equal Merkle
       digest iff their expanded MM0 encodings are byte-identical.
   - Fix `proj` handling in `Deriver._lift`, `Deriver._subst0`, and `Deriver.max_free`:
     - Remove `"proj"` from the leaf shortcut in `_lift` and `_subst0`; instead copy
       `d = dict(e["proj"])`, rewrite `d["struct"] = self.lift/subst0(d["struct"], ...)`, and
       return `self.mk({"proj": d})` (or `eid` if `struct` is unchanged).
     - In `max_free`, handle `"proj"` by returning `self.max_free(e["proj"]["struct"], depth)`.
   - Add `--no-obligations` CLI flag: when passed, pass a no-op `ObligationSink` (creates no file;
     `begin`/`write`/`end_line`/`close` do nothing, and `emit_obligation` returns immediately).

3. **`scripts/lean-proof-scan`:**
   - Pass `--no-obligations` to `EMITTER` unless `--keep-proofs` is set.
   - Replace `full0.write_text(prefix_text + stem.with_suffix(".mm0").read_text())` (and `full1`)
     with a streaming helper `prepend_file(prefix_text, src, dst)` using `shutil.copyfileobj` (1 MiB
     buffer), then immediately `src.unlink(missing_ok=True)` unless `--keep-proofs`.
   - Stream-hash `full1` (1 MiB chunks) and stream-extract `statement_digest` / `statement_of_text`
     from `full0` by seeking/scanning markers in chunks instead of `.read_text()` / `.read_bytes()`.
   - On **pass** (when ledger is enabled and `not keep_proofs`): after `ledger_append` writes
     `memo/stmt/<sha12>/<name>.mm0`, delete `out` (`shutil.rmtree(out, ignore_errors=True)`) so
     `work/` stays near 0 bytes.
   - On **fail** (unless `--keep-failed` is passed): delete `out` after recording the failure
     reason so failed sweeps do not accumulate gigabytes.
   - Flush `--record-failures` rows immediately on each failure (instead of after the loop), and
     wrap `index.tsv` appends in `fcntl.flock(fh, fcntl.LOCK_EX)` for safe concurrent sharding.
   - Fix `out` directory naming collision
     (`work / f"{slug(short)}_{hashlib.sha1(nm.encode()).hexdigest()[:8]}"`) and fix sorry detection
     to `re.search(r"\b(contains|uses) sorry\b", c.stdout + c.stderr)`.

**Verification for Phase 1:**

```bash
python3 scripts/check-lean-typing-proof
# Must print: OK — 12 artifact(s) across 4 modes match lean-typing-proof.golden.tsv

printf '%s\n' \
  ConLeche.Model.no_proof_of_Empty_pure \
  ConLeche.Model.CtxOkP.extend \
  ConLeche.Model.declQuotPB_at > /tmp/p1_only.txt
SCAN_MM0_C=/home/leo/.local/bin/mm0-c python3 scripts/lean-proof-scan \
  ../con-leche/_out/capstone.ndjson ConLeche.Model /tmp/p1_work \
  --only=/tmp/p1_only.txt --memo=/tmp/p1_memo
# Expect: 3/3 verified closures, `du -sh /tmp/p1_work` < 100 KB,
# and statement_sha256 for all 3 rows matches `_build/conleche/model.memo/index.tsv`.
```

*Re-plan if:* `scripts/check-lean-typing-proof` reports any moved byte on Phase 1 (most likely
cause: symbol registration order in `_ds_bytes` or `letE` Merkle tag mismatch in `digest` — debug
before moving to Phase 2).

---

### 14.4 Phase 2 — Fork-after-index execution (eliminate ~8 s per-declaration startup)

**Goal:** Index `capstone.ndjson` **once** per scan instead of 3,975 times (~9.4 CPU-hours →
~7 seconds).

1. **Extract a clean per-declaration entry point in `scripts/lean-typing-proof`:**
   - Factor the body of `main()` after `ex = l2m.Export(...)` into
     `run_one(ex, export_path, want, out_dir, *, spine=True, defer=False, digest=False, no_obligations=False, compact=False, emit_mmb=False) -> int`.
   - Reset module-level `NATS.clear(); NATS_SET.clear(); SYMS.clear()` at the top of `run_one()`.
2. **Use `os.fork()` per declaration in `scripts/lean-proof-scan`:**
   - `lean-proof-scan` already loads `ex = l2m.Export(export_path, lazy=True)` at startup.
   - Close `ex.exprs._fh` before forking (`if ex.exprs._fh: ex.exprs._fh.close(); ex.exprs._fh = None`)
     so no child shares a file descriptor seek offset.
   - Implement `run_emit_forked(ex, ...)` (for both `digest_of` and emit):
     - Redirect child stdout/stderr to small temp files in `out`, then `os.fork()`.
     - In child: set `resource.setrlimit(RLIMIT_AS, ...)`, call `ltp.run_one(...)`, flush, and
       `os._exit(rc)`.
     - In parent: poll `os.waitpid(pid, os.WNOHANG)` (or `pidfd_open` + `select.select`) up to
       `EMIT_TIMEOUT`; on timeout send `SIGKILL` and reap.
   - Keep a `--subprocess-emit` fallback flag for debugging.

**Verification for Phase 2:**

```bash
python3 scripts/lean-proof-scan ../con-leche/_out/capstone.ndjson ConLeche.Model \
  /tmp/p2_audit --memo=_build/conleche/model.memo --audit-statements
# Expect: finishes in < 2 minutes, `same statement: 3871/3975`, `statement differs: 0`,
# `digest unavailable: 0`, matching `_build/conleche/audit-final/statements.tsv`.
```

*Re-plan if:* Any child sees corrupted JSON lines (symptom of forgetting to close `ex.exprs._fh`
before `fork()`).

---

### 14.5 Phase 3 — `--compact` mode (axiom dedup + context `def cxK`s + split `def`s + linear proof serialization)

**Goal:** Shrink `full.mm0` by **5–15×** (bringing `blockTablesStage_of` from 1,048 MB to <120 MB
— well under `mm0-c`'s 512 MiB `INPUT_SIZE`) and eliminate quadratic proof-string concatenation,
while keeping the goal band byte-identical.

1. **Add `--compact` flag to `scripts/lean-typing-proof`** (enabled by default in
   `scripts/lean-proof-scan`, off by default in standalone `scripts/lean-typing-proof` so the
   golden gate stays untouched):
   - **Axiom deduplication:**
     - `deq_ax`: add `self.deq_ax_map: dict[tuple[bytes, bytes], str] = {}` keyed on
       `(enc.digest(got), enc.digest(want))`; reuse existing `ax_lev_*` / `ax_deq_*` instead of
       emitting duplicates (cuts 99.8% of `ax_lev` and 89.3% of `ax_deq`).
     - `ax_type` (`_chk`): add `self.type_ax: dict[tuple[str, bytes, bytes], str]` keyed on
       `(ctx, enc.digest(eid), enc.digest(expected))`.
     - `ax_leaf` (`assume_leaf`): add `self.leaf_ax_map: dict[tuple[str, bytes, bytes], str]` keyed
       on `(ctx, enc.digest(eid), enc.digest(expected))`.
   - **Context-chain `def cxK`s:**
     - In `Deriver.ctx_str(env)` when `compact=True`: instead of formatting `(tcons <dom> ... tnil)`
       inline, intern each context prefix `(dom_digest, parent_cx_name)` into
       `self.ctx_defs: list[tuple[str, int, str]]` (`(cx_name, dom_eid, parent_name)`), returning
       `"tnil"` for empty `env` and `"cx{k}"` otherwise.
     - Write `def cx{k}: Term = $ (tcons <enc(dom_eid)> <parent>) $;` right after the `sdK` def
       block (before `-- ── assumptions ──`). Because `def cxK` is emitted in parent-before-child
       order after all `sdK`s, there are zero forward references, and `enc(dom_eid)` reuses `sdK`s.
   - **Split large `def sdK` bodies:**
     - When `compact=True` and `LTP_DEF_BODY_MAX` is unset, default `enc.ds_body_max = 65536`
       (64 KiB) instead of `1 GiB`.
   - **Linear-time proof tree (no O(N²) string copying):**
     - Represent proofs in `Deriver` as lightweight tuples (e.g., `("app", fproof, aproof, ax)`,
       `("abs", inner)`, `("deq", inner, ax)`, `("proj", sproof, ax)`, `("var", k)`, or leaf
       `str`), and stream them directly to `.mm1` via an iterative stack writer
       (`_write_proof(fh, proof)`) — zero quadratic copies, and the exact AST needed by Phase 4's
       `.mmb` emitter. (Verify `scripts/check-lean-typing-proof` still matches `.mm1` verbatim.)

**Verification for Phase 3:**

```bash
python3 scripts/check-lean-typing-proof   # must still be 100% green (compact off by default)

python3 scripts/lean-typing-proof ../con-leche/_out/capstone.ndjson \
  ConLeche.Model.EnvModelM.renameCore /tmp/p3_rc --spine --compact --no-obligations
python3 scripts/lean-typing-proof ../con-leche/_out/capstone.ndjson \
  ConLeche.Model.blockTablesStage_of /tmp/p3_bt --spine --compact --no-obligations
# Expect: renameCore .mm0 drops 243 MB -> ~35–50 MB; blockTablesStage_of .mm0 drops 1048 MB -> <150 MB.
# Verify statement digest still matches ledger, and mm0-rs + mm0-c accept small/medium --compact artifacts.
```

---

### 14.6 Phase 4 — Direct `.mmb` synthesis (`scripts/mmb_emit.py`) verified by frozen `mm0-c`

**Goal:** Bypass `mm0-rs compile` entirely during `scripts/lean-proof-scan` by emitting `.mmb`
directly from the derivation AST + term DAG, so `mm0-c` verifies even the previously OOM-killed
`ConLeche.Model` declarations in seconds and <1 GiB RAM.

Create a new, self-contained module `scripts/mmb_emit.py` following the exact binary layout in
`../mm0-rs/mm0-c/types.c`, `../mm0-rs/mm0-c/verifier.c`, `../mm0-rs/mm0-c/parser.c`, and
`../mm0-rs/mm0-c/index.c`:

1. **Binary layout & low-level helpers:**
   - Command packer `pack_cmd(op, data)`: 1-byte (`data==0`), 2-byte (`<=0xff`), 3-byte
     (`<=0xffff`), 5-byte (`<=0xffffffff`) using `CMD_DATA_{0,8,16,32}`.
   - Header (40 bytes + 3 sort bytes + 5 bytes padding to 8-byte alignment):
     - Sorts: `0: Prop (SORT_PROVABLE=4)`, `1: Term (0)`, `2: nat (0)`.
   - Fixed theory prefix (`docs/cic.mm0` + `docs/cic_typing.mm0`, verified against `mm0-rs`'s `.mmb`
     on `no_proof_of_Empty_pure`):
     - Terms `0..29` in exact declaration order (`tvar`, `tapp`, `tabs`, `tint`, `tf64`, `ttrue`,
       `tfalse`, `tcon`, `tnil`, `tcons`, `tfold`, `tdup`, `tera`, `tprim`, `tentity`, `tsubst`,
       `teval`, `teq`, `timp`, `valid_iso`, `tpi`, `tsort`, `tsucc`, `tzero`, `tty`, `def tdefeq`,
       `tcert`, `tproj`, `tfield`, `def tctx_deq`).
     - Axioms `0..20` in exact declaration order (`teq_refl` .. `ty_ctx`), with exact `UThm` unify
       streams.
     - *Critical:* In `mm0-c`, `CMD_UNIFY_HYP` pops hypotheses in **reverse order of the `.mm0`
       signature** (`parser.c:467` prepends to `p_hyps`). Write a small inspection script on
       `mm0-rs`-compiled `cic_typing.mm0` first to lock down the exact unify bytes for all 21
       theory axioms.
   - Generated declarations (in the **exact** order written to `full.mm0`):
     - `term t_*: nat` (`num_args=0`, `sort=2`).
     - `def sdK: Term = $ ... $` (`num_args=0`, `sort=1|0x80`), with both a proof stream
       (`CMD_PROOF_TERM`/`TERM_SAVE`/`REF`) and a unify stream (`CMD_UNIFY_TERM`/`TERM_SAVE`/`REF`).
     - `def cxK: Term = $ (tcons <dom> <parent>) $` (`num_args=0`, `sort=1|0x80`).
     - `axiom ax_*: $ ... $` (`num_args=0`), with proof stream building the statement expression and
       matching `UThm` unify stream.
     - `theorem thm_*: $ tty <goal_ctx> <goal_term> <goal_ty> $` (`num_args=0`), with proof stream +
       `UThm` unify stream.
   - Always append `CMD_END` (`0x00`) + 4 bytes zero padding (required by `CMD_MAX_SIZE=5` check in
     `verifier.c:704`), and emit a minimal `"Name"` index table (`index.c:41`) so any `mm0-c` error
     names the exact `sdK`/`ax_*/thm_*`.

2. **Proof-stream builder (`MmbProofBuilder`):**
   - Maintain a hash-consed expression table `expr_heap: dict[node, int]` mapping each
     `(termid, arg_node_ids)` to its `mm0-c` heap slot.
     - When building a term node: if already in `expr_heap`, emit `CMD_PROOF_REF(slot)`; otherwise
       build args, emit `CMD_PROOF_TERM_SAVE(termid)` (only saving nodes that appear ≥2 times via a
       pre-count pass, bounded below `HEAP_SIZE` = `1 << 17`, else `CMD_PROOF_TERM` without saving)
       and record the slot. `mm0-c` resets `g_heap` and `g_store` between every `def`/`axiom`/`thm`,
       and saving only ≥2-use nodes keeps heap usage tiny even on 1M-rule proofs.
   - **Convertibility & `def` unfolding (`prove_conv(e_have, e_want)`):**
     - `e_have` and `e_want` are internal DAG nodes (which may contain `sdK` / `cxK` defs on one side
       and expanded terms on the other).
     - Cache proved conversions `(e_have, e_want) -> heap_slot` using `CMD_PROOF_CONV_CUT` +
       `CMD_PROOF_CONV_SAVE` so each `sdK`/`cxK` unfolding is emitted **at most once** per proof.
     - Algorithm for `e_have =?= e_want`:
       1. If `e_have == e_want`: emit `CMD_PROOF_REFL`.
       2. If `(e_have, e_want)` in `conv_heap`: emit `CMD_PROOF_REF(slot)`.
       3. If `(e_want, e_have)` in `conv_heap`: emit `CMD_PROOF_SYMM`, `CMD_PROOF_REF(slot)`.
       4. If `e_have` is a `def` (`sdK`, `cxK`, `tdefeq`, `tctx_deq`): emit `body_node`,
          `CMD_PROOF_UNFOLD`, recurse on `(body_node, e_want)`.
       5. If `e_want` is a `def`: emit `CMD_PROOF_SYMM`, `body_node`, `CMD_PROOF_UNFOLD`,
          `CMD_PROOF_SYMM`, recurse on `(e_have, body_node)`.
       6. Same head `termid`: emit `CMD_PROOF_CONG`, recurse left-to-right on each pair of arguments
          `(a_i, b_i)`.
   - Wrap each rule application (`ty_var0`, `ty_varS`, `ty_abs`, `ty_app`, `ty_deq`, `ty_proj`,
     `ax_*`):
     - Emit premise subproofs (converting any premise whose proven formula differs in `sdK`/`cxK`
       folding via `CMD_PROOF_CONV` + `prove_conv`), push the rule's term arguments, push the
       conclusion expression, and emit `CMD_PROOF_THM(rule_id)`.
     - At the top level of `thm_*`, apply one final `CMD_PROOF_CONV` + `prove_conv` from the
       derived `tty` formula (with `sdK`/`cxK`) to the theorem's expanded statement in `full.mm0`.

3. **Wire into `scripts/lean-typing-proof --emit-mmb` and `scripts/lean-proof-scan`:**
   - When `lean-proof-scan` runs in direct-MMB mode (new default; keep `--use-mm0-rs` flag as
     fallback/crosscheck):
     - Emit `full.mm0` + `full.mmb` directly (no `.mm1` written at all).
     - Run `mm0-c full.mmb < full.mm0`.
     - On exit 0: record in ledger (`statement_sha256`, `derivation_sha256` = sha256 of `full.mmb`,
       retained statement in `memo/stmt/`), then delete `full.mm0` and `full.mmb`.

**Verification ladder for Phase 4 (strictly in order; do not jump ahead until each step exits 0 in `mm0-c`):**

1. **Step 4a (Theory prefix check):** Emit an empty `.mmb` with just `docs/cic.mm0` +
   `docs/cic_typing.mm0` (no generated decls) and verify `mm0-c prefix.mmb < prefix.mm0` exits 0.
2. **Step 4b (Capstone smoke test):** `ConLeche.Model.no_proof_of_Empty_pure` (35 rules) →
   `mm0-c full.mmb < full.mm0` exits 0. Also mutate 1 byte of the proof in a test and verify
   `mm0-c` exits non-zero.
3. **Step 4c (Medium `ConLeche.Model` decls):** `CtxOkP.extend` (18,602 rules), `declQuotPB_at`
   (10,570 rules), `TgtNodePres.kit._proof_1` (65,334 rules) → all exit 0 in `mm0-c`.
4. **Step 4d (Previously 17.1 GB `mm0-rs` row):** `EnvModelM.renameCore` → must exit 0 in `mm0-c`
   in **< 20 s and < 1 GiB RAM**.
5. **Step 4e (Previously >21 GiB OOM rows):** `genArgs_graded`, `admVal_kid`,
   `blockTablesStage_of`, `EnvModelM.swapP`, `EnvModelM.swapTyP` → check `mm0-c` exit code and
   highwater counters (`_build/mm0-c-store2x/mm0-c-store2x`).
6. **Step 4f (All 104 previously failed `ConLeche.Model` rows):** Run `scripts/lean-proof-scan` with
   `--only` over the 104 missing rows from `_build/conleche/model.memo`, and measure new verified
   count out of 3,975, total wall clock, peak RSS, and peak disk.

*Re-plan if:* On Step 4e (`swapP`/`swapTyP`/`blockTablesStage_of`), `mm0-c` itself hits
`HEAP_SIZE` (`1 << 17`), `STORE_SIZE` (`1 << 27`), or `INPUT_SIZE` (`1 << 29`). Measure the exact
highwater counters with `_build/mm0-c-store2x/mm0-c-store2x` and decide whether to: (a) emit local
intermediate helper theorems (`CMD_STMT_LOCAL_THM`, which reset `mm0-c`'s store & heap per
chunked subproof — keeping `mm0-c` memory O(chunk) with zero changes to `mm0-c`), or (b) add
sliding-window buffer refill in `mm0-c/parser.c`.

---

### 14.7 Phase 5 — Regression tests and closing the record

1. Run `python3 scripts/check-lean-typing-proof` (confirm 12/12 golden artifacts unchanged).
2. Add a self-test (`python3 scripts/mmb_emit.py --selftest`) covering: theory prefix, valid proof
   passes `mm0-c`, corrupted proof rejected by `mm0-c`, `def` unfolding with `sdK`/`cxK`, and
   `proj` with free `bvar` under `lift`/`subst0`.
3. Run `nix-shell -p python3 --run "bash scripts/verify-invariants"` to confirm no repo gate
   regressed.
4. Append a measured closing subsection (`§14.8`) here recording the before/after `ConLeche.Model`
   numbers (verified closures out of 3,975, wall time, peak RSS, and peak disk usage).

---

### 14.8 Measured closing numbers for Phases 1–3 (2026-11-28)

Every number below was measured on this host (30 GB RAM, 12 cores) against
`../con-leche/_out/capstone.ndjson` (export tag `f862588e…`) with the theory tag `ef597f98…`
unchanged, so the goal band and every `statement_sha256` in the existing ledger are untouched.
Nothing here is an estimate: rows that could not be made to verify are reported as such.

**Invariants.** `python3 scripts/check-lean-typing-proof` → `OK — 12 artifact(s) across 4 modes
match lean-typing-proof.golden.tsv, and the split pass is byte-inert when its floor is off`.
`docs/cic.mm0` and `docs/cic_typing.mm0` were not modified, and `--compact` stayed off in the
emitter's default, so the golden artifacts are byte-identical; `--no-compact` reproduces the
pre-§14.5 artifact for a diff, and `cmp` found zero differing bytes on the smoke row, on
`renameCore`, and on a compact row (`LTP_CHK_MEMO=1` artifacts included).

**Phase 3: artifact size (same declaration, `--spine --no-obligations`, compact off → on).**

| Row | `.mm0` | `.mm1` |
| --- | ---: | ---: |
| `EnvModelM.renameCore` | 243,490,900 → **114,428,153 B** (−53.0%) | 251,426,434 → **122,329,687 B** (−51.3%) |
| `blockTablesStage_of` | 1,051,712,658 → **377,393,846 B** (−64.1%) | — (not measured before) |
| `abs_re_inner_pairVec_le` (smoke) | 334,821 → **244,288 B** (−27.0%) | — |

The reduction comes from the three §14.5 mechanisms together — content-deduplicated `deq_ax`/
`ax_type`/`ax_leaf` assumptions, `def cxK` context-spine interning, and 64 KiB `def`-body splits —
not from the proof writer.

**Phase 1: `--no-obligations` and disk hygiene (`renameCore`, `--compact`).**

| | wall | emit phase | `.mm0` | obligations JSONL |
| --- | ---: | ---: | ---: | ---: |
| with obligations | 28.79 s | 23.7 s | 114,428,153 B | 631,633,500 B |
| `--no-obligations` | **15.23 s** | **10.2 s** | 114,428,153 B | **0 B** |

So the obligation stream the scan always deleted cost 13.6 s (47% of the emit) and 632 MB of disk
per declaration. Peak RSS was 1.02 GB both ways: the win is I/O and formatting, not memory.
With `--no-obligations`, the scan's per-declaration work directory is removed on success, leaving
no `full.mm0`/`full.mm1`/`full.mmb` behind (previously ~17 GB accumulated across a sweep).

**Phase 2: fork-after-index (`ConLeche.Model.no_proof_of_Empty_pure`, 35 rules).**

| Scan mode | scan's own elapsed | process wall, max RSS |
| --- | ---: | ---: |
| forked (default) | **0.2 s** | 6.03 s, 191 MB |
| `--subprocess-emit` | 5.1 s | 11.53 s, 195 MB |

The 5.9 s difference is the `capstone.ndjson` index (SHA-256 off, counted offsets, `ind_decls`/
`ind_types` reuse) being paid once per scan instead of once per declaration. On the planned 3,975
declaration sweep that is the ~9 CPU-hours §14.4 named, minus the one index.

**Phase 3: proof writer (linear tuples + iterative writer).** Honest result: no measurable win.
The smoke row emitted in 37.7 s / 447 MB with the new writer against 36.3 s / 436 MB with the
pre-change copy in `_build/p3`; `renameCore` 11.3 s / 1.02 GB against 10.1 s / 1.02 GB. Proof text
was never the dominant copy at these sizes. What it does buy is the removal of the O(N²) worst
case and, decisively, the `(head, arg, …)` tree that Phase 4 encodes directly.

**The wall that did not move: `mm0-rs` elaboration on the largest rows.** Compact `renameCore`
now compiles, and the frozen verifier accepts the result:

| `renameCore` | `mm0-rs compile` | `.mmb` | `mm0-c` |
| --- | ---: | ---: | ---: |
| non-compact (§14.1) | 373 s, 17.1 GB | 29,966,736 B | 2.74 s, 313 MB |
| compact | **3:13.4, 20.87 GB** | **10,719,208 B** | **1.32 s, 166 MB**, exit 0 |

`blockTablesStage_of` remains out of reach on this host even idle and compact: `mm0-rs` aborts on
an allocation after 6:14 at an 18 GiB address-space cap, 6:45 at 24 GiB (25.1 GB RSS), and 7:05 at
27 GiB (27.5 GB RSS). The compact artifact (377 MB `.mm0`, 401 MB `.mm1`) is well under `mm0-c`'s
512 MiB input limit; it is `mm0-rs`'s re-expansion of `def sdK` at every use during elaboration
that is still the ceiling. That is exactly what §14.6's direct `.mmb` synthesis removes, which is
why Phase 4 remains the plan's critical path.

**Still open.** Phase 4 rungs 4a–4c have landed (4c is green on the one medium row that exists
locally — see the rung-4c paragraphs below, which correct an earlier misreading of the same store
measurement). `scripts/mmb_emit.py --prefix DIR` writes the
theory prefix (3 sorts, 30 terms/defs, 21 axioms, 4,280 B `.mmb`) and `mm0-c prefix.mmb < prefix.mm0`
exits 0; its tables agree field-for-field with `mm0-rs`'s own `.mmb` for the same theory (the only
differences are mm0-rs's optional `Save`/`Ref` sharing), and a corrupted proof stream and a mutated
axiom statement are both rejected.

`--artifact DIR` now writes the capstone `no_proof_of_Empty_pure` binary: 3 sorts, 82 terms/defs,
37 axioms/theorems, **18,184 B**, `mm0-c full.mmb < full.mm0` **exit 0**, byte-identical across runs,
and a single flipped byte at the theorem's proof stream (offset 12,562) makes `mm0-c` exit 255
(`stmt: 310F`). The earlier `ty_app` failure was not a unification bug but an *ordering* one: a rule's
arguments live in its premises, not in its conclusion, so top-down instantiation had to invent them
before the subproof that determines them ran. `compile_proof` now solves the whole derivation as one
unification problem — a metavariable per argument, one equation per `hypothesis[parent] =
conclusion[child]`, the root equated with the declared statement, and definitions opaque terms that
may be unfolded on either side — and only then emits, wrapping each premise in `Conv` + `Unfold`/`Cong`
where the child derived a different but definitionally equal statement. `--dry-run` prints each rule
application's arguments and the equation that fixed each one (`arg 0 = tnil  fixed by ty_app#20
premise 1 vs ax_const_0#21`), which is what made the ordering visible.

`--selftest` now carries three positive controls and three negative ones: a bare rule application
(`thm_proof`), a conclusion stated unfolded (`thm_unfold`, one `Unfold`), and a projection under a lift
(`thm_proj`: `Unfold`, then `Cong` into the lift's argument, then the shared `tpr` nodes). Each
theorem's proof stream is then corrupted at its recorded offset and must be refused, the dry run must
write no file, the build must be byte-deterministic, and the theory prefix is re-checked.

**Rung 4c: `declQuotPB_at` is green at the stock 2²⁷ cap** — but not for the reason an earlier
reading of the same numbers gave. The row is `declQuotPB_at` (118,588,845 B `.mm0`, 118,596,405 B
`.mm1`, 10,570 rules, 3,838 assumptions, 3 sorts, 1,523 terms/defs, 3,860 axioms/theorems).

The first measurement — `mm0-c` refusing with `store overflow` at `Term 22` in a statement at
`0x1C2E92E`, with a 146,300,828 B highwater — was attributed to conversion materialisation in the
*theorem proof*. That attribution was wrong, and the way to see it is to account for the store
per statement instead of per file. `g_store` is reset at the start of every statement
(`verifier.c:verify`), so the highwater is the largest single statement, and decoding the emitted
streams one statement at a time gives:

| statement | stream | store |
| --- | --- | --- |
| `def sd1254` | 14,419,471 B | **146,300,816 B** |
| `def sd1174` | 2,565,877 B | 26,049,656 B |
| `thm_declQuotPB_at` (the whole proof) | 145,942 B | 128,676 B |

The overflow was `sd1254` — one `def` body — not the proof, which is three orders of magnitude
below it. `proof_expr` built every *occurrence* of a node and saved none, so a body whose text
repeats a shape many times was materialised once per occurrence. The theorem proof, by contrast,
was already sharing by need (`Stream.emit`) and had never been the problem, so cutting it into
local theorems could not have fixed this row.

The fix is one sharing pass for `def` and `axiom` statements too (`--chunk-store-bytes`, which is
also the switch that turns on local-theorem chunking; the plain path is byte-for-byte unchanged,
which keeps the 4b artifact at 18,128 B):

| run | `.mmb` | largest statement | verdict at 2²⁷ | wall | peak RSS |
| --- | --- | --- | --- | --- | --- |
| no sharing | 58,694,704 B | 146,300,816 B (`sd1254`) | `store overflow` | 2:59 | 4.19 GB |
| sharing only (`--chunk-store-bytes 100000000`) | 32,441,376 B | **128,676 B** (`thm_declQuotPB_at`) | **exit 0** | 2:43 | 3.75 GB |
| + chunking (`--chunk-store-bytes 60000`) | 32,840,928 B | 120,540 B, 204 local theorems | exit 0 | 2:46 | — |

The store model is exact, not estimated: `store_var` is 12 B, `store_term` is 16 + 4·arity, and
`load_args` adds 12 B per binder. It reproduces the highwater of the 4b artifact byte for byte
(7,772 B measured by a `-DHIGHWATER` build, 7,772 B predicted) and reproduces `sd1254`'s
146,300,816 B, which is the 146,300,828 B highwater less the 12 B of its one binder.

**The 87,780,488 B in the highwater column is the parser's, not the verifier's.** `parser.c` shares
`g_store` with the verifier (`parse_term` nodes are allocated from the same buffer, and
`parser.c:383` resets it per declaration), so the highwater includes the cost of parsing the `.mm0`
that arrives on stdin — which is the same file for any `.mmb`. Measured directly: our `.mmb` and
`mm0-rs`'s 6,051,136 B `.mmb` both report exactly 87,780,488 B against the same `full.mm0`, and
ours reports 128,676 B for its largest *verification* statement. That number is 65% of the 2²⁷ cap
and is not a property of the emitter.

The chunking path itself is verified at scale: `--chunk-store-bytes 60000` on this row emits 204
local theorems (4064 axioms/theorems in the table), `mm0-c` exit 0, and the largest statement falls
to 120,540 B — the root rule's own conclusion expression, which no cut can split because it is a
single term. `--selftest` carries the small-scale controls: a chunked artifact must verify, must
emit at least one local theorem, must refuse a corrupted byte in *each* local theorem's stream, and
must leave every statement smaller than the single-statement build.

The other two 4c rows are now measured as well, and all three go through this emitter:

| row | rules | `.mmb` | largest statement | local theorems | wall | peak RSS | verdict at 2²⁷ |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `declQuotPB_at` | 10,570 | 32,441,376 B | 128,676 B | 0 | 2:44 | 3.70 GB | exit 0 |
| `CtxOkP.extend` | 18,602 | 43,365,752 B | **85,032 B** | 88 | 6:35 | **1.12 GB** | exit 0 |
| `TgtNodePres.kit._proof_1` | 65,334 | 68,992,840 B | 327,156 B | 897 | 24:35 | 6.54 GB | exit 0 |

All three are `mmb_emit.py --artifact <dir> --chunk-store-bytes 100000000` on the `.mm0`/`.mm1` pair
the sweep leaves behind, and `mm0-c` accepts each artifact. For the record, `mm0-rs compile` also
accepts all three (126.2 s for the two that had no local `.mm1`, producing 1,825,952 B and
10,140,336 B) — the direct path is bigger in bytes and smaller in memory, and it is the one that
reports the store.

**The 24 GB was a tree, not a plan.** The earlier note here blamed the plan's retention of one
statement per rule ("Σ|statement|"), on the strength of a stack sample. Instrumenting the phases
disproved it: on `CtxOkP.extend` (46,997 rules) the unification phase — the one the sample caught —
never passes **335 MB**, and it is not slow (≈2.5 min for 132,244 metavariables). The pass that grew
was the one right after it: `resolve()`, which rebuilds each rule's arguments and conclusion over
the solved substitution. That substitution is a *DAG* — one subterm is reached from many
metavariables — and `resolve` rebuilt it per path, so 335 MB of shared structure became a 15 GB tree
in two minutes. One memo keyed by `id()` of the input node keeps the DAG, and the same pass now ends
at **966 MB**, the whole plan at ≈1.0 GB. The memo holds each key's input so an id cannot be reused
while its entry lives; it is what makes the three rows above possible at all.

Two smaller things came out of the same measurements. `_cost`, the partitioner's model, now says
plainly what `Stream.emit` allocates: one `store_term` per *distinct* expression, because a node
that occurs twice is saved once and referred to after that (the stream's own share table is keyed
by the expression, so distinctness is structural). And the budget is a floor as well as a ceiling: a
single rule application's own arguments and conclusion are one statement and cannot be cut, so
`declBasisPB_emptyK` emits a 210,380 B statement under a 60,000 B budget and the report now says
`OVER` instead of implying it fit.

**Rung 4d is not reached.** `EnvModelM.renameCore` first stopped the parse with `RecursionError` at
the default limit of 1,000 — a statement nests as deep as the proof that builds it — so the CLI now
runs at 400,000 (from CPython 3.11 a Python-to-Python call no longer consumes C stack, so this is a
depth budget). Past the parse, the row is twenty times `CtxOkP.extend` and the plan does not scale
to it: `build` (parsing the 251 MB `.mm1` beside the 243 MB `.mm0`) settles at **5.0 GB**, unification
ends at **5.8 GB** with **2,727,667** metavariables against `extend`'s 132,244, and the resolve pass
was at **24 GB after 9.5 minutes** with no artifact. It was stopped there rather than let it reach
the 30 GB the machine has: what is affordable at 47,000 rule applications is not affordable at
2.7 million arguments, and no artifact means no verdict.

The obvious next step — stop keeping a statement per rule and rebuild each one when the stream uses
it — is now implemented as `--resolve-on-demand` (`Resolver`: arguments, conclusion and the parent's
demand resolved where they are used, memo dropped on return, nothing held across a descent). It does
the job it was for: `EnvModelM.renameCore` under it peaked at **7.73 GB** instead of 24 GB and still
climbing, so the plan no longer grows with the rule count. It is opt-in rather than the default
because it costs about three times the wall clock on the rows that already work — `CtxOkP.extend`
went from 6:35 to **at least 19 minutes at the same 1.12 GB peak**, resolving each node again in the
layout, the counting pass, the stream, and once more for a `Conv` — while on a small row the two
paths are indistinguishable (`declBasisPB_emptyK`: 2:40 on demand against 2:45 retained, the same
26,679,440 B artifact, `mm0-c` accepting both).

It does not give 4d an artifact either: `renameCore` with the flag hit a **60-minute timeout**
(exit 124) at that 7.73 GB peak. So 4d needs the memory *and* the time, and with the memory solved
the time is the wall — 770,595 rule applications, each resolved in the layout and again in both
emission passes.

**4e and 4f are started, not finished.** The 104 rows 4f asks for are the 79 that `mm0-rs` could
not compile inside 10 GiB and the 25 that outlasted its 240 s (see `_build/conleche/sweep-exit-report.md`);
the sweep log yields 92 names, of which **88** are in this export's scope. The sweep is running as

```
lean-proof-scan ../con-leche/_out/capstone.ndjson ConLeche.Model _build/conleche/sweep4f \
  --only=<the 88 names> --chunk-store-bytes=30000000 \
  --memo=_build/conleche/model.memo --record-failures
```

and the first row shows what the list is like: `admVal_kid`'s `.mm1` is **221 MB / 64,702 lines** —
`renameCore` scale (88,838 lines for 770,595 rules) — and the emitter cleared its 900 s budget
(`mmb_emit ⏱ .admVal_kid: over 900 s`) at 5.6 GB. A 60,000 B budget did the same thing before it
for the same reason: the cost of a row that size is parsing and resolving a quarter of a gigabyte
of derivation, not the number of cuts. So the sweep below that scale will report rows, and the
rows above it need the on-demand path that `lean-proof-scan` does not yet pass through
(`--resolve-on-demand` is an emitter flag only), plus a per-row budget of roughly an hour. 4e's
five rows are inside this list, and their highwater counters need their artifacts, so they are
**not measured** here: no artifact, no verdict, and this subsection says so rather than counting
them either way.

Where that row's 18 GB above unification goes is now measured rather than guessed. `build` on the
251 MB `.mm1` produces **770,595** rule applications at 5.0 GB; unification ends at 5.83 GB with
2,727,667 metavariables; and the resolve pass then grows **21 MB per 1,000 rule applications**
(≈21 KB each) — 6.56 GB at 5,000 and 9.76 GB at 155,000 of the 770,595. Extrapolated, that pass
alone needs ≈22 GB and the run ≈28 GB, which is what the 24 GB at 9.5 minutes was on its way to. So
here the plan's retained statements *are* the wall, at 770,595 × 21 KB, even though on `extend`
streaming them away changed nothing measurable. The middle ground — retain a statement only while
the layout or the stream is using it, and hold none across a descent — is the next thing to try,
now that the price of the fully on-demand version (3× wall clock) is a number instead of a worry.

`--chunk-store-bytes=N` is now wired into `scripts/lean-proof-scan`: it compiles the row with
`mmb_emit.py --artifact … --chunk-store-bytes N` instead of `mm0-rs compile`, bounds the emitter on
its own budget (`SCAN_MMB_TIMEOUT`, `SCAN_MMB_MEM_GB`) and still takes the verdict from `mm0-c`.
Measured on `declBasisPB_emptyK` (8,447 rules): 218.1 s, 9,870 local theorems at a 60,000 B budget,
26,679,440 B `.mmb`, `pass ✓`, and re-emitting the same directory reproduces the same 26,679,440 B.

Rungs 4d–4f are not started. The `scripts/verify-invariants` run and the full 3,975-row closure
count are therefore not yet re-measured; the last recorded closure count remains **3,871 / 3,975**
(`§13.62l`).

---

## 15. Compositional proof-producing compilation in MM0 (`PC00`–`PC15`)

*(Consolidated from the former `PLAN_proof_chain.md` into this single MM0 proof plan.)*

**Status (reconciled 2026-11-27):**

- **Implemented:** `PC07` (`mm0/proof_chain/chain.toml`, `docs/proof/CHAIN_GATE.md`,
  `scripts/proof-chain` — full IR-level composition gate across five MM0 artifacts with ten
  mutation/profile controls); `PC10` for the NVIDIA tier (`safestos/gpu/src/target.rs`,
  `mm0/proof_chain/nvidia/native.toml`, `scripts/gpu/boundary` — ELF64/`EM_CUDA` identification
  and mutation controls, with PTX → SASS lowering kept as an explicit `[gap]`).
- **Partial / started with committed artifacts:**
  - `PC02`: `mm0/proof_chain/word.{mm0,mm1}`, `docs/proof/SEMANTICS.md`, `scripts/pc02-controls`
    (foundational word/order carrier, map memory, and clamp bounds; source reflection lives in `PC04`).
  - `PC03`: `mm0/proof_chain/relation.{mm0,mm1}`, `docs/proof/COMPOSITION.md`,
    `scripts/pc03-compose` (edge/observation/identity/two-edge composition and conditional →
    discharged premise step; no general trace induction yet).
  - `PC04`: `mm0/proof_chain/clamp_source.{mm0,mm1}`, `docs/proof/SOURCE_IR.md`,
    `lib/gpu/Gpu_proof_interface.ml`, `bin/gpu_proof`, `scripts/pc04-reflect` (direct clamp case
    reflected with recorded trusted AST/IR→MM0 edge; helper reflection and reporting cut open).
  - `PC05`: `mm0/proof_chain/clamp_wgsl.{mm0,mm1}`, `mm0/proof_chain/clamp_transport.{mm0,mm1}`,
    `docs/proof/PARSED_WGSL.md`, `scripts/pc05-reflect`, `scripts/pc05b-transport` (parsed Naga
    module reflected for clamp; general scalar/wrapper edge open).
  - `PC06`: `mm0/proof_chain/gpu_plan.{mm0,mm1,closure}`, `docs/proof/GPU_PLAN.md`,
    `scripts/pc06-obligations` (single-theory `compose_bound` reuse at two launch bounds, closure
    digests, binder-substitution matcher; cross-theory reuse and arithmetic/runtime residual
    discharge open).
  - `PC08`: `mm0/proof_chain/native/{add,arith}.capture`, `mm0/proof_chain/native_{add,arith}.mm0`,
    `mm0/proof_chain/native/X86Arith.lean`, `docs/proof/NATIVE_EDGE.md`, `scripts/native-edge`
    (captures, closed x86_64 decoder tables, and 24-theorem Lean SDM arithmetic/frame model;
    edges open for stack contents, ABI memory, and trap body).
  - `PC09`: `mm0/proof_chain/mlir/stage.toml`, `mm0/proof_chain/mlir/toolchain.toml`,
    `docs/proof/MLIR_CHAIN.md`, `scripts/mlir-chain`, `scripts/mlir-bundle` (`kernelir-to-mlir`
    and `mlir-canonicalize` captured, `G20a`/`G20b` PTX emission verified; `convert-gpu-to-nvvm`
    and MLIR semantics remain open `[gap]`s).
  - `PC11`: `docs/proof/NPU_PROFILE.md`, `mm0/proof_chain/npu/{target,quantdot}.toml`,
    `mm0/proof_chain/npu_operator.mm0`, `examples/npu/QuantDot.{aui,aum}`, `scripts/npu-profile`
    (AMD XDNA profile and operator statements; `host_measured = false`, declared rows are `[gap]`s).
- **Pending:** `PC00`, `PC01`, and `PC12`–`PC15`.

This is an extension of [PLAN_gpu_kernels.md](../PLAN_gpu_kernels.md) for proof reuse across
Austral, intermediate representations, and CPU/GPU/NPU instructions. The
[design contract](PROOF_CHAIN.md) specifies the semantics, obligation interfaces, evidence classes,
and explicit native-code boundaries.

**How §14 and §15 connect:** Both lanes share the frozen `mm0-c` root of trust and W3 owner-approval
workflow. Lean-authored ISA semantics in `PC08` (`mm0/proof_chain/native/X86Arith.lean`, RV64
models) feed through the Lean 4 → MM0 pipeline of §§12–14, while §14's statement-keyed ledger,
`--compact` deduplication, and direct `.mmb` synthesis advance `PC15`'s bounded-size checked reuse
goals (subject to §14.2's invariants on `docs/cic.mm0`, `docs/cic_typing.mm0`, and
`scripts/check-lean-typing-proof`).

No new proof is supplied by these planning sections. Existing W3 approvals, `mm0/isa.mm0`,
CLIF/memory gaps, and unrelated in-progress proof work remain as found. The goal includes final
instructions; any earlier cut is an intermediate milestone, never a replacement definition of native
completion.

### 15.1 Required architecture

1. Application properties are proved at the highest useful shared representation.
2. Each representation has an explicit semantics and observation/resource model.
3. Lowering edges emit per-compilation correspondence/translation certificates,
   using reusable lemmas for supported constructs and passes.
4. Lower proofs apply imported higher theorems and discharge their exact residual
   obligations. Splitting/strengthening a residual interface requires an MM0
   implication proof connecting the interfaces.
5. A proof dependency DAG records exact subjects, theories, premises and proof
   applications. Its metadata is checked against actual MM0 proof dependencies.
6. Each claim reports its deepest checked representation and remaining boundaries.
   GPU virtual ISA and NPU operator IR are useful cuts, not native completion.
7. MM0-required profiles accept only proofs checked by MM0 under their declared
   foundation/assumption policy. Lean/Why3 checks, statement encodings, hashes,
   tests and human approval keep their distinct evidence classes.

Prefer per-compilation translation validation to trying to verify all of
Cranelift/LLVM/Naga/vendor compilers initially. This still requires a defined
source/target semantics, sound proof rules and a decoding/byte connection.
An unsupported instruction/pass must remain an open edge or refuse a strict
profile, not become an unchecked semantic axiom.

### 15.2 Relation to the GPU implementation tasks

| GPU task | Proof-chain integration |
|---|---|
| G01–G04: checked frontend/KernelIR | PC01/PC02 define the proof interface and semantics before schema freeze; PC04 relates actual source bodies |
| G06/G07: WGSL and validation | PC05 emits/checks semantic correspondence; syntactic Naga validation alone is insufficient |
| G12: first device release | May remain an explicitly execution-tested release; only a separate proof profile can claim composed MM0 evidence |
| G13: memory-plan obligations | Consumes the shared semantics/interface in PC02/PC06; Why3 is a separate evidence route, not an automatic MM0 discharge |
| G14/G15: authorized async host | PC13 supplies resource/event transfer obligations |
| G16/G17: float/composites/iteration | PC12 supplies numeric/quantization/error and progress interfaces |
| G19–G21: MLIR/native GPU backend | PC09/PC10 capture passes, actual emitted subjects and virtual/native boundaries |
| G18/G23: integrations/devices | Reuse the algorithm theorem with separately checked target/runtime instantiations |

CPU proof work also extends the existing C/CPS/CLIF/native routes; those do not
yet share KernelIR. NPU work begins with PC11's named target/operator profile,
not an assumption that a generic GPU map is accepted by every accelerator.

### 15.3 Executor rules and command profiles

Read `AGENTS.md`, [docs/PROOF_CHAIN.md](PROOF_CHAIN.md), the current card, and
the relevant existing theory/scripts. Preserve unrelated changes, especially
`scripts/lean-typing-proof` (and §14.2's invariants) and current numerical work.
All new code/models stay in `australVM` unless a later task explicitly
identifies a cross-repo patch. `../hydro` is a read-only architecture reference.

Use one bounded task/subtask per patch. Begin with one property, one kernel and
one edge. Add model interpretation/negative controls before widening coverage.
Do not add an axiom with the same meaning as the preservation theorem being
attempted. A missing proof is a named conditional premise. Do not auto-approve
statements or change existing trust budgets to make a gate pass.

Candidate paths below that belong to still-pending cards are **proposed
interfaces**, not existing tools. Register emitted theories/certificates with
the existing comparator/emitter registry only after their statements and proof
ownership are concrete; do not invent approval state or alter the current W3
table on a planning turn.

Run compiler commands under the required Nix devshell, as in `AGENTS.md`. For a
new MM0 artifact, the actual tool invocation shape is:

```sh
mm0-rs compile /tmp/proof-stage/example.mm1 /tmp/proof-stage/example.mmb
mm0-c /tmp/proof-stage/example.mmb < /tmp/proof-stage/example.mm0
```

The `.mmb` output is positional. Use the flake environment that actually supplies
these tools and record their versions. `mm0-c` accepts a proof relative to its
specification/axioms; report that dependency closure. Missing tools/provers are
gaps, not proof success. All `dune` commands run inside
`nix develop "git+file://$PWD#ocaml" -c ...`; Lean/export commands use the existing
version-matched Lean shell. Do not import Hydro's different Lean/Mathlib pin.

Gate commands (implemented in `scripts/proof-chain` since PC07; strict profile
hardening continues in PC14):

```text
scripts/proof-chain check MANIFEST --profile POLICY
scripts/proof-chain report MANIFEST
scripts/proof-chain selftest
```

`check` returns 0 only when the requested property/cut/assumption policy is met;
1 is refusal; 2 is malformed input or unavailable required checking tools,
reported distinctly. `report` may successfully describe an incomplete chain,
but its success cannot satisfy `check`. An optional report never produces a
native-proved flag. Strict deployment profiles also require the existing
statement-approval policy independently of proof elaboration.

### 15.4 Milestones

| Milestone | Tasks | Deliverable |
|---|---|---|
| C0: interfaces and foundations | PC00–PC03 | Audited semantic subjects and real MM0 composition lemmas |
| C1: first reused proof | PC04–PC07 | One source property reused through a real KernelIR→WGSL edge; exact remaining native gaps |
| C2: backend branches | PC08–PC11 | Target-specific CPU, MLIR/GPU and NPU cuts, with actual instruction/compiler boundaries |
| C3: stronger properties and enforcement | PC12–PC15 | Numerical/resource refinements, strict profiles and scalable checked reuse |

PC00–PC03 are design prerequisites for the GPU proof interface; PC04–PC07 can
follow the relevant G tasks without waiting for physical hardware. A proved
source-to-WGSL chain is a meaningful first result (`PC07` delivers the gate on
the clamp fixture). Final CPU/GPU/NPU instruction coverage is complete only for
the specific backends/claims whose remaining edges are actually discharged.

### 15.5 Task cards

### PC00 — Audit the reusable proof inventory and actual compiler graph

**Depends:** none. **Files:** new `docs/proof/INVENTORY.md`, execution log.

Record existing artifacts by subject, theorem statement, theory, assumptions,
evidence class and approval status. Inspect the actual emitted CPU target and
the existing RV64 conversion separately. Inspect Hydro's files named in the
design, including `internal/FIDELITY.md`, rather than importing its README's
broad claims. Record source revisions and which native/device artifacts can
actually be captured on this host.

Do not copy historical counts as new measurements. Reuse current proof/check
commands only on the small relevant artifacts; no broad Lean corpus rebuild.

**Accept:** the inventory separates structural proofs, asserted statements,
conditional obligations, decoded subjects and external boundaries. It explicitly
records `clif.mm0` as shape-only, `store_projection` as open, and Lean statement
translation as statement evidence. No existing approval/proof file is changed.

### PC01 — Define typed subject, claim and residual-obligation interfaces

**Depends:** PC00. **Files:** new `docs/proof/SCHEMA.md`, schema/fixture files,
small isolated `scripts/proof-chain` parser/report skeleton.

Freeze `austral.proof-chain.v1` records from the design. Include canonical
statement/context identity, source/target binding, numeric/memory theory,
parameter/specialization mapping and allowed assumptions. Assign residual
obligation IDs from these semantics, not a human label. Bind imported theorem
names to exact content/context and dependency closure.

Reserve the optional GPU-bundle manifest reference before G02/G07 freeze their
schema. Enforce bounded parsing, no duplicate IDs/keys, no dangling references
and an acyclic proof DAG. Distinguish a missing backend from an implemented but
unproved transformation.

**Accept:** small valid manifests report exact cuts/residuals. Unknown theory,
wrong context, cycles, duplicate obligation, stale target or missing intermediate
subject refuse. A hash-only link cannot report semantic preservation.

### PC02 — Establish the minimal shared MM0 semantics

**Status:** partial. The word/order carrier, map memory and clamp bounds are
implemented in `mm0/proof_chain/word.{mm0,mm1}` with finite controls in
`scripts/pc02-controls`; the source reflection edge remains PC04 work.

**Depends:** PC01; coordinate with G02/G04 for actual KernelIR constructors.
**Files:** `docs/proof/SEMANTICS.md`, small `mm0/proof_chain/` foundational
theories and their `.mm1` proofs; independent interpretation/witness tests.

Start with the admitted typed scalar/conditional fragment and the map memory
plan. Define program objects, evaluations, u32/Boolean values, resources and
observations. Choose an explicit reviewed foundational logic/order/word theory;
state what is defined and what its foundational axioms mean. Reuse existing
libraries only with a justified interpretation into this semantic domain.
Do not treat the old integer-ring or abstract register `R` sort as u32 by name.

Prove the first source property, the clamp result bound, over all admitted
inputs in this model. Define how the theorem's variables instantiate the actual
source function. Add finite interpretation tests/counterexamples as independent
controls, without counting finite tests as the general proof.

**Accept:** actual MM0 proof terms check against the chosen specification;
foundation axioms and interpretation/trust boundaries are listed. A changed
comparison direction or incompatible numeric model invalidates the claim.
If a necessary library/proof is absent, keep it open rather than adding the
application property as an axiom.

### PC03 — Prove generic transfer, composition and premise substitution

**Status:** partial. Edges, observation, identity, the two-edge composition,
parameter instantiation and the conditional→discharged premise step are in
`mm0/proof_chain/relation.mm0` with proofs in `.mm1`, checked assembled over
`word.mm0` by `scripts/pc03-compose`. The trace is a chain of step lemmas with
successor edge facts as premises; there is no trace induction principle yet.

**Depends:** PC02. **Files:** common MM0 relation/trace theory and proofs;
small proof-composition emitter/fixtures (`docs/proof/COMPOSITION.md`).

Define source/target state/observation relations, target-step simulation and the
safety-property transfer relation precisely. Prove identity, composition,
parameter instantiation and hypothesis discharge under those definitions.
Do not simply declare `refines_trans` as an uninterpreted axiom and call the
compiler proved. Trace inclusion direction must preserve every modeled target
behavior; safety and progress lemmas remain distinct.

Construct a two-edge example that references one imported source-property
theorem. Compose it conditionally with one explicit pending edge premise, then
discharge that exact premise with a checked example proof. The emitter uses
normal MM0 theorem applications/hypotheses, respecting the repository's proof
argument conventions.

**Accept:** both conditional and discharged versions check; the second has a
strictly smaller open-premise set. Replacing an assumption with a weaker or
unrelated proposition, changing its binder or duplicating a fake discharge fails.
There is no new axiom that grants the desired lowering as its own premise-free rule.

### PC04 — Bind one real Austral source property to KernelIR

**Status:** partial. The direct clamp case is reflected from the checked typed
AST and the actual KernelIR (`lib/gpu/Gpu_proof_interface.ml`, `bin/gpu_proof`)
and the committed fragment proves the reflected bound
(`mm0/proof_chain/clamp_source.mm0`, `docs/proof/SOURCE_IR.md`). The
AST/IR→MM0 mapping is a recorded trusted edge; helper reflection and the
reporting cut are not implemented.

**Depends:** PC03 and G04. **Files:** `lib/gpu/Gpu_proof_interface.*`;
small source/IR reflection emitter; `examples/gpu/` proof fixture.

Use the actual checked typed source and serialized KernelIR, not a retyped
handwritten model of the sample. Emit the source-body reflection and lowering
witness for identity/clamp, including resolved comparisons/variables and helper
bindings supported by that sample. The MM0 statement names both semantic
objects; source parsing/reflection/decoding assumptions are separately recorded
until proved.

Apply the PC02 application theorem and a checked source→IR preservation proof
for this fragment. Extend to one helper only after the direct case checks.
Capture unsupported constructs as explicit uncovered rules.

**Accept:** the real fixture's IR inherits the source bound via theorem reuse;
reversing the actual source condition or mapping a parameter to the wrong IR
value breaks the proof. Merely changing a digest must not make a false semantic
correspondence true. A trusted reflection edge is visible in the reported cut.

### PC05 — Validate the actual KernelIR→WGSL semantic edge

**Depends:** PC04 and G06/G07. **Files:** a restricted WGSL/Naga semantic adapter,
MM0 translation-certificate emitter and tests (`docs/proof/PARSED_WGSL.md`,
`mm0/proof_chain/clamp_wgsl.{mm0,mm1}`, `mm0/proof_chain/clamp_transport.{mm0,mm1}`,
`scripts/pc05-reflect`, `scripts/pc05b-transport`); no general shader verifier.

Read the actual rendered shader through the parsed representation used by the
bundle checker. For the initial scalar fragment, provide a model of its
operations and a witness mapping KernelIR variables/conditions/calls to actual
shader nodes. Prove the scalar relation and generated-wrapper memory obligations
under the shared map model. Do not infer scalar equivalence from the existing
fixed-pattern memory audit alone.

Record the WGSL parser/model correspondence as a boundary unless a checked
decoding/reflection theorem closes it. Naga validation remains a syntactic/type
check and separate prerequisite. Refuse unsupported expressions/passes instead
of silently abstracting them to the source value.

**Accept:** source, IR and parsed actual WGSL have composed claim evidence.
Swap subtraction operands, change unsigned comparison, alter output indexing
and change buffer roles in scratch copies with recomputed hashes: semantic
checks fail even though byte provenance has been made internally consistent.

### PC06 — Implement exact obligation discharge and reusable proof caching

**Status:** partial. `compose_bound` is the shared algorithm theorem, applied by
the clamp clause and by G13's plan at two launch bounds
(`mm0/proof_chain/gpu_plan.mm0`, `docs/proof/GPU_PLAN.md`);
`scripts/pc06-obligations` checks the assembly, the reuse, the residual table
and forged records. The plan's arithmetic/runtime premises stay residual.
The obligation cache and the alpha-renaming matrix are implemented over that
one assembled theory: `mm0/proof_chain/gpu_plan.closure` records each
statement's canonical digest, its applications and its transitive premise
closure, and is recomputed and refused when stale; instance rows are checked by
a binder-substitution matcher that refuses a renamed-away binder, a dropped
premise and a collision. What remains is reuse *across* theories (the cache is
single-theory) and a discharge that closes a residual, since no residual has an
MM0 route yet.

**Depends:** PC03, PC05. **Files:** obligation linker/checker, tiny cache, negative
fixtures; shared theory imports and bound proof references.

Implement theorem matching with exact types/contexts, binder substitution,
subject and theory identities. Replace a pending obligation only with an actual
MM0 proof application or a checked implication to a new concrete interface.
Recompute the transitive assumption set; disallow silently added trusted leaves.
Do not accept a cited file or encoded theorem statement as a discharge.

Demonstrate one shared algorithm theorem reused by two different valid lowering
artifacts and by the same artifact with a new concrete launch bound. Reuse the
proof only when the statement's instantiated premises still hold. Cached results
are hints; final MM0 replay remains authoritative.

**Accept:** unused higher proof bytes remain stable when a lower obligation is
closed. Wrong target/profile, hidden stronger precondition, stale theorem,
alpha-renaming collision, missing binder and a forged “proved” record fail.
Changing lower code with the same source invalidates the edge certificate.

### PC07 — Deliver the first complete IR-level composition and gate

**Depends:** PC06. **Files:** `scripts/proof-chain check/report/selftest`, one
small frozen proof-chain fixture, source/IR/shader subject manifests and docs
(`mm0/proof_chain/chain.toml`, `docs/proof/CHAIN_GATE.md`).

Replay actual MM0 artifacts and compare the declared proof graph with the
checker-established theorem/dependency closure. The acceptance claim is one
source property through the checked IR/WGSL-model cut, with parser/reflection and
remaining driver/runtime premises listed precisely. Do not call this native
GPU instruction certification.

Separate logical gaps from required approval state and external model
assumptions. Exercise missing tools, changed formulas and incomplete proof files.
Document a bounded repeat command for a cheap executor; do not require the full
Lean corpus or a GPU merely to check these proof terms.

**Accept:** theorem reuse and exact residual closure are demonstrable in a real
small source fixture. Required cut/profile failures are nonzero. Report mode can
show a valid conditional theorem without satisfying a stricter policy.

**Status:** implemented. `mm0/proof_chain/chain.toml` declares the fixture —
assembly order, the source→IR→shader cut (function, proved bound, equality link
and recorded digest per layer), one proof-graph row per theorem, and the entry
theorem with its premises, axiom leaves and residual classes — and
`scripts/proof-chain check` replays the five artifacts with `mm0-rs`/`mm0-c`
before holding every row to what the replay establishes. The graph counts
proof-position references as dependencies, so `transported_bound` is seen to
reuse PC05a's `wgsl_inherits_source_bound` rather than restate it; PC06's cache
uses the same definition (`name@n` applied, bare `name` mentioned) and checks it
against the artifact that exercises it, so the two graphs cannot drift. `check --profile
certified` refuses the one external model assumption (`native_agrees`);
`report` prints the same chain as a conditional theorem without applying the
profile, which is the plan's "report mode" sentence. `selftest` runs ten
controls — a changed statement, an incomplete proof file, a forged proof
record, a deleted cut layer, a graph row that drops a dependency, an undeclared
residual, a disagreeing shared digest, the strict profile's refusal, report
mode's success where that profile fails, and an absent toolchain as a gap.
Nothing here is GPU instruction certification, and no parser/decoder is proved:
the cut's edges are recorded reflections.

### PC08 — Connect one actual CPU instruction fragment

**Depends:** PC07; actual CPU code-capture/build availability from PC00.
**Files:** isolated CPU decoding/semantics adapters, small captured code fixtures,
new MM0 edge certificates (`mm0/proof_chain/native/`, `docs/proof/NATIVE_EDGE.md`,
`scripts/native-edge`); existing bridge capture interface only if required.

Pick the actual emitted host ISA and one bounded scalar fragment. Capture the
real code bytes, ABI, relocations and specialization. Define the decoder→semantic
object relation and prove the selected instructions simulate the corresponding
actual C/CPS/CLIF fragment. Add separate edges where an external C compiler is
used. Existing KernelIR source properties can be reused through a proved common
source relation; do not invent a KernelIR→CPS path that the compiler does not run.

Use a supported reviewed instruction model or record the exact foundational
model assumptions. RV64 model statements cannot certify AArch64 output. Opcode
census and `encdec` laws remain useful coverage checks, not this preservation proof.

*(Bridge to §§12–14: `mm0/proof_chain/native/X86Arith.lean` and the pinned RV64
models use the Lean 4 toolchain and `lean4export` / MM0 statement conversion
infrastructure developed in §§12–14; scaling the Lean → MM0 proof path in §14
directly supports closing Lean-authored ISA semantics proofs into MM0.)*

**Accept:** one actual native fragment has a conditional or fully discharged
claim with an accurate target cut. Change an instruction operand/immediate or
relocation and the relation fails. An unavailable decoder/model produces an
explicit open edge, not a successful native profile.

**Status:** partial, by the card's own third sentence. Two fixtures are
compiled on the CPS path and captured through the bridge's `cps2cell`:
`native/add.capture` holds the machine code the JIT would run for `add` (61
bytes, 17 instructions, one `Abs8` relocation to `trappingAdd`) and its caller
`main`; since `+` became a native trapping opcode its arithmetic is *inlined*
too — `add r12, rsi` and one `jo` whose trap path calls `trappingAdd`.
`native/arith.capture` holds `sub` (61 bytes, 17 instructions) and `mul` (64
bytes, 18 instructions), whose arithmetic is *inlined* by `trapping_arith_op` —
`sub r12, rsi`, `imul rsi` and one `jo` falling back to
`trappingSubtract`/`trappingMultiply` — plus their caller's immediates `9`/`4`/`3`.
`scripts/native-edge` re-decodes each capture with a closed per-fragment x86_64
table (22 and 29 forms; an unknown byte is refused, and a relocation must land on
an immediate of matching width), re-derives each capture byte-identically from
its fixture when a toolchain is present, and holds the generated statements
`native_add.mm0`/`native_arith.mm0` to them. The edges are **open**:
there is no x86_64 instruction semantics in this repository (the converted
models are RV64, which `docs/PROOF_CHAIN.md` records cannot certify other
targets), so the artifact states `native_add_edge` with `-- certificate: [gap]`,
no `axiom` and no `theorem`, and the gate prints the gap rather than a profile.
Ten controls per fragment each refuse: a changed argument immediate, a changed
relocation target, a flipped instruction byte, a truncated body, a relabelled
arch, a hand-edited statement, an edge relabelled a certificate, an added axiom,
a **reviewed x86_64 model appearing** (`MODEL_SOURCES`: `$X86_MODEL` or
`mm0/statements/x86_instructions.mm0`), and a changed *cited* model whose pin is
stale. The model itself is now real, not deferred:
`mm0/proof_chain/native/X86Arith.lean` cites the Intel SDM for `SUB`, `ADD`,
`IMUL` and `SETO` and proves twenty-nine theorems on a toy machine state — the
inline value and the clear overflow flag for in-range arguments, the guarded
path returning that value (for `add` and `sub` both), the out-of-range cases
setting OF, the `imul` truncation, the SysV
frame at real stack addresses (`push`/`pop`/`sub rsp`/`mov rbp,rsp`, the
callee-saved `r12`, `call`/`ret` each moving `rsp` one slot), and the edge from
entry to `ret` (`run_fragment_in_range`, `run_fragment_restores_caller_stack`,
`run_fragment_restores_rbp`, `run_fragment_overflows`). The fallback is wired
in `run_fragment_calls_the_trap`: the callee is a theorem parameter, so
`trappingSubtract`'s body is not assumed, but the call's `rdi`/`rsi` arguments
and its `rax` result are proved. `scripts/native-edge check`
runs `lean` on it, pins its sha256 into both stated edges, and refuses a capture
whose ALU form has no semantics in `MODELED`. The `[gap]` is now named: the
arithmetic core, the stack-pointer discipline and the `call`/`ret` wiring are
proved; the stack's byte contents, the ABI's memory model and the trap callee's
body are not. Closing the rest needs those in the same model (and a bitvector
word type); none of that is invented here. The sibling `../Bend` checkout was searched
and is not an ISA model: it emits C/Metal/CUDA, so nothing was converted from it.

### PC09 — Track and certify selected MLIR lowering steps

**Depends:** PC07 and G19/G20. **Files:** MLIR subject/pass capture, restricted
semantic adapters and per-pass witness/checker modules
(`mm0/proof_chain/mlir/`, `docs/proof/MLIR_CHAIN.md`, `scripts/mlir-chain`,
`scripts/mlir-bundle`).

Capture real pre/post IR for every selected pass or an explicitly declared
combined pass boundary. Include dialect semantics, legalizations, canonicalization
and target options in the subject identity. Start with one scalar clamp/map
without floating-point transformations, fusion or shared memory.

Reuse the PC03 composition and PC04 algorithm theorem. Prove selected pass-local
relations using small instantiated rules/translation validation. A pass-manager
success or MLIR verifier is not an equivalence proof. An uncaptured optimization
cannot disappear from the chain because the previous and next files have hashes.

**Accept:** actual Austral→KernelIR→MLIR→selected device-IR claim composes, with
all unchecked passes listed. Mutate a comparison predicate or pass option and
stale/invalid evidence is refused.

**Status:** started, with the first pass now **captured**. The pre-MLIR side is
the `clamp` KernelIR PC04 reflects and PC07 composes (`ir_sha256 =
48caf04e…`, predicate `GreaterThan`, `u32-modular-v1`). `G20a` is built:
`lib/gpu/Gpu_mlir.ml` renders that same KernelIR to a `gpu`/`arith`/`memref`/
`scf` module (signless `i32`, unsigned predicates, no wrap flags, explicit
static extent, dominating `ult` guard), `gpu_proof dump-mlir` writes it, and
eleven tests hold the encoding, the named refusals (helper call, non-v1 profile,
non-positive extent, one-armed return) and the mutation requirement. The
capture is byte-pinned: `mm0/proof_chain/mlir/ir/clamp.kernelir` and
`clamp.mlir`, with `kernelir-to-mlir = captured` in
`mm0/proof_chain/mlir/stage.toml`. `G19a` is met on this host: `scripts/gpu/mlir-probe` pins `mlir-opt`/`llvm`
19.1.7 and runs verify → `--gpu-lower-to-nvvm-pipeline=cubin-format=isa
cubin-chip=sm_70` → PTX for both the handwritten smoke fixture and the emitted
`clamp` module, recording versions, target, pipeline, parameter layout and
digests in `mm0/proof_chain/mlir/toolchain.toml` (four controls; a `[gap]` when
no MLIR is installed). So the captured `clamp.mlir` is *verified and lowered* to
`sm_70` PTX (`mm0/proof_chain/mlir/ir/clamp.ptx`, guard visible as
`setp.gt.u32`), not merely captured, and `scripts/mlir-chain check` attests that
the file it records is that same module. `mlir-canonicalize` is captured as a
real pass now: `scripts/mlir-chain capture-canonicalize` runs `mlir-opt
--canonicalize` on the captured module (the `scf.if` becomes `arith.select`)
and pins both sides, which must chain by digest to `kernelir-to-mlir`'s output.
`convert-gpu-to-nvvm` stays `uncaptured` as a *PC09 pass*: the bundled pipeline
is not a pass-local relation and no MLIR semantics is available, so no
preservation is proved and the checker prints both the
capture-is-not-preservation `[gap]` and the uncaptured-pass `[gap]` beside its
`[pass]`. `scripts/mlir-chain` also
re-derives the subject from `clamp_source.mm0`, requires exactly the pinned route
and options, rejects a captured row whose IR is missing or does not hash, and
refuses a captured pass whose pre side is not its predecessor's post; seven
controls refuse (comparison predicate, pass option, dropped pass, forged
capture, stale digest, restated count, an unchained capture).

`G20b` is built: `--target-type=mlir` publishes `kernel.kernelir`,
`kernel.mlir`, `kernel.ptx` and `bundle.json` through the compiler's own
frontend, with the chain `kernelir → mlir → ptx` plus toolchain, target,
pipeline, ABI and the numeric contract. `gpu_proof verify-mlir-bundle` re-hashes
each derivative, requires the emitter's own header digest to match the recorded
IR (a re-hashed forgery does not rescue the pair), and re-derives the ABI from
the PTX. `scripts/mlir-bundle` compiles the fixture through WGSL and MLIR and
requires their KernelIR identity and bytes to agree, publishes the MLIR set
twice for byte identity, and fires each refusal (tampered derivative,
conflicting profile, reduction, non-positive extent, missing `mlir-opt`,
nonexistent override) beside the positive control that a CPU target still
compiles without MLIR. What this buys the proof chain is a *subject*: PC09's
captured module now has a compiler-produced sibling with a checkable provenance
chain, and the compiler's PTX was measured equal to the G19a probe's capture. It
does not buy preservation — no MLIR semantics is declared, so
`mlir-canonicalize` and `convert-gpu-to-nvvm` stay unproved.

### PC10 — Make GPU virtual/native boundaries enforceable

**Depends:** PC09 and G21 for the native-MLIR branch; PC05 suffices for an initial
WGSL-branch inventory. **Files:** GPU subject/capture records, strict target
profiles and smallest available decoder/translation tests
(`safestos/gpu/src/target.rs`, `mm0/proof_chain/nvidia/native.toml`,
`scripts/gpu/boundary`).

Track actual backend output: SPIR-V where produced, PTX where produced, and the
native GPU executable only when it can be captured and identified. Driver
specializations/optimizations, device revision, ISA and launch ABI are separate
inputs. Reuse device-IR proofs only after proving an appropriate machine-state,
memory and schedule relation for the supported instruction fragment.

Initially the useful result may be a rigorous PTX/SPIR-V cut with a named
native-lowering gap. To extend it, implement/check a target-specific decoder and
semantic translation certificate for one actual native fragment. Do not create
a universal GPU ISA or use disassembly text alone as a semantics proof.

**Accept:** a PTX-only or WGSL-only certificate cannot satisfy native-required
policy. An inaccessible native blob is reported as uncaptured. Any claimed
native fragment is linked to actual bytes with operand/memory/ABI mutation
controls. Final hardware behavior remains relative to its stated ISA model.

**Status:** implemented for the NVIDIA branch, with the native-lowering edge
still a named gap. `safestos/gpu/src/target.rs` makes the boundary a total order
(`wgsl < spirv < ptx < native`) and a record (tier, digest of the bytes at that
tier, ABI, and for native the PTX subject, device and blob facts); `verify`
refuses a record below the policy, a native record with no bytes (an
*uncaptured* blob), bytes whose digest is not the recorded one, and a container
that no longer identifies as what was recorded. `avm-target capture` links the
published PTX with the driver's own linker (`cuLinkCreate`/`cuLinkAddData`) and
`target::identify` reads the result as an ELF64/`EM_CUDA` container: format,
`e_machine`, the `.text.*` byte count and per-section digests — identification,
not disassembly, and the record carries that limit. `scripts/gpu/boundary`
captures `difference` and `add` at extent 65 (2600-byte container, 384 bytes of
SASS each), records them in `mm0/proof_chain/nvidia/native.toml`, and requires:
a `ptx` claim that names the same bytes is refused `--policy native` (and
satisfies `--policy ptx`); an operand-order edit to `sub.s32 %r6, %r4, %r5`
links to different bytes the record refuses; the same entry at extent 66 (a
different baked memory bound) likewise; a bundle whose recorded `abi.params`
was raised by one descriptor is refused before linking; and an absent blob is
reported *uncaptured* (exit 3), never verified. Measured while building it: a
commutative `add` with its operands swapped links to the *same* cubin (ptxas
canonicalises it), which is why the operand control uses `sub`. `check` holds a
fresh capture to the record field by field, so a driver change is visible drift.
What is not established: the native-lowering relation (PTX → SASS semantics),
any operand/memory/ABI *preservation* — the mutation controls show the record's
subject is these bytes, not that the bytes mean the PTX — and the SPIR-V tier
has a policy slot but no producer. One device and driver are measured
(GTX 1060 Max-Q, `sm_61`, driver API 13000).

### PC11 — Define the first NPU proof branch and its opaque cut

**Depends:** PC01, PC02, PC07. **Files:** `docs/proof/NPU_PROFILE.md`,
`mm0/proof_chain/npu/{target,quantdot}.toml`, `mm0/proof_chain/npu_operator.mm0`,
`examples/npu/QuantDot.{aui,aum}`, `scripts/npu-profile`; no generic NPU backend.

Choose one actual target/runtime and one supported tensor operation. Establish
whether its compiler IR, command/executable format and instruction semantics are
accessible. Define a tensor/operator extension and its mapping from an admitted
Austral computation; include shape, layout, accumulator and numeric semantics.
Reuse high-level algorithm proofs only via a checked interpretation.

Emit MM0 obligations for the inspectable operator/layout/DMA-command stages.
If a vendor compiler outputs an opaque artifact, name its identity and preserve
an explicit unproved operator→binary/firmware edge. The existing NPU SRAM gate
can contribute its narrow size property but cannot discharge this edge.

**Accept:** an honest target-specific proof inventory and at least one concrete
inspectable claim or conditional interface. A DMA certificate or successful
inference test cannot satisfy native-instruction-required policy. If the target
cannot expose the required semantics, its native proof remains blocked on that
specific external prerequisite while higher claims stay reusable.

### PC12 — Add numeric-domain and approximation transfer

**Depends:** PC03, PC06; G16/G17 before numerical kernel integration.
**Files:** shared numeric interpretation/error theories and MM0 lemmas, domain
profiles and targeted semantic counterexamples.

Define explicit bridges for mathematical integers, modular words, trapping
integers, real models, Float32 and the chosen NPU quantization profile. Separate
algebraic identity from ordered bounds/no-overflow properties. For approximate
lowering use a declared distance/error relation and prove the application
property's robustness under that relation. Compose sensitivity/error bounds,
not an unjustified sum of epsilons.

**Accept:** a simple bounded application property transfers with its exact or
weakened bound. Reassociation, saturation, signedness, bad zero-point and
insufficient margin cases fail or require new premises. An integer theorem
cannot silently become a floating-point result certificate.

### PC13 — Relate runtime resource and scheduling events

**Depends:** PC03, PC05; G14/G15 for actual adapter integration.
**Files:** a small launch/completion event semantics, MM0 resource/simulation
lemmas and adapter trace-validation fixtures.

Use explicit context/generation, buffer regions, access permissions, submit,
completion/visibility and release events. Prove invariants under arbitrary
modeled schedules and distinguish them from progress under named fairness/
completion assumptions. Relate observed adapter events to these states; document
trusted capture hooks and any unobserved driver activity.

**Accept:** the kernel's higher pre/postconditions are reused only with valid
bindings/visibility. Wrong-context receipt, early reuse after timeout, lost
completion and duplicate completion are counterexamples/refusals. Correct value
outputs alone cannot discharge the resource proof.

### PC14 — Enforce complete per-property proof profiles

**Depends:** PC07; each native/numeric/resource profile additionally depends on
its relevant branch tasks. **Files:** manifest/loader policy and `proof-chain`
gates, integration with G12/G13 and existing approval checks.

Profiles select property set, theory/model versions, backend/cut and permitted
foundation/external assumptions. Audit exact transitive theorem dependencies,
open premises, decoded subjects and current byte bindings. Reject stale,
weakened, skipped or asserted-only evidence. Keep optional execution-tested
releases available with their narrower labels.

**Accept:** staged proofs meet their own cuts and fail stricter ones. Required
native, ownership or numeric claims fail if any relevant edge is unresolved.
Approving statements does not promote a conditional theorem or an opaque NPU
binary to full proof. A missing tool cannot produce a proof-pass marker.

### PC15 — Bound proof size and preserve reuse across changes

**Depends:** PC06, PC07, PC14 (and coordinates directly with §14's scaling work).
**Files:** proof cache/certificate packaging and small scaling controls; isolated
tooling adapters.

Package shared theorem libraries once with content-bound imports and exact
assumption closures. Reuse the existing statement-keyed ledger and
obligation-stream manifest/index design from §§13–14 where appropriate, while
honoring §14.2's invariants on `docs/cic*.mm0` and `scripts/check-lean-typing-proof`.
§14's `--compact` mode and direct `.mmb` synthesis (`scripts/mmb_emit.py`) supply
the bounded-RAM, `mm0-c`-checked packaging pattern for large derivations; do not
expand a large Lean/Mathlib proof corpus for each kernel or treat a JSON cache
hit as proof truth without cold MM0 verification. Bound parser depth, nodes,
proof bytes and replay time by profile.

**Accept:** two backend certificates share the same application proof dependency;
a local lowering edit rebuilds its edge and dependent composition only. Cold
MM0 replay still checks the complete required closure. Missing/cyclic imports,
truncated chunks and stale cached dependencies refuse; unchanged lower proofs
are not trusted solely because their filenames stayed constant.

### 15.6 Completion and handoff

The first executable proof milestone (`PC07`) is implemented; `PC10` is
implemented on the NVIDIA tier with an explicit native-lowering gap; and
`PC02`–`PC06`, `PC08`–`PC09`, and `PC11` have committed partial artifacts while
`PC00`, `PC01`, and `PC12`–`PC15` remain pending. The eventual claim must name a
supported property/backend and the concrete instruction boundary reached, with
its explicit foundations and physical/runtime assumptions. There is no blanket
“all CPU/GPU/NPU properties verified” flag.

Maintain an execution ledger (in `PC00`) with status, relevant revisions,
commands, checked theorem IDs, pending obligations and next action. Suggested
handoff prompt for the compositional proof-chain lane:

> Implement the next eligible PC task under `docs/lean4mm0.md` (§15),
> coordinating with §14 (when touching Lean → MM0 scaling/caching) and with its
> named GPU task prerequisites. Preserve existing proof work and approvals.
> Demonstrate reuse by actual MM0 theorem application, audit the exact
> remaining premises, and run the task's positive and mutation controls. Keep
> unavailable native/compiler/NPU boundaries explicit. Do not replace a missing
> preservation proof with an asserted axiom, statement export, digest or test.
