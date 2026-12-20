# Adapted Verification, Proof-Caching & Cross-Plan Roadmap (`extended.md`)

**Status (2026-12-19): `EX1`–`EX5` implemented; `EX3` controls already present.**
`EX4` adds `stdlib/egison/rules/certified_rewrites.egison`, certified by
`../unfer/logos iso` through `scripts/egison-certified-rewrites`, and the opt-in
`EGISON_CERTIFIED_REWRITES=1` mode of `scripts/egison-conformance` (both modes
agree on all conformance cases and all 34 frozen checksums). `EX5` adds
`scripts/check-ultrafinitist-usmk` and `scripts/check-lfi-x86-diff` (out-of-process
`ANTT_CORE_BIN`/`x86-run`, zero forbidden linkage; `[gap]` when the tool is absent),
which `verify-invariants` runs as four `EX5:` checks (two selftests plus two probes).
`EX4` packaging adds `scripts/egison-cell`: an `Egison.Rules.*` slice builds a signed
`.avm` cell, passes `lfi-verify`, refuses a tampered signature, and runs inside
`cps_worker --image` with `x0` equal to the CPS/JIT reference (`x0=217` for the
default `MultisetHead` slice). `scripts/egison-cell all` packages all 17 generated
rule modules, including a `ListPairs` cell that reuses one cursor across two scans
through `rewind`; it also checks that `--egison-specialize` keeps the
`__sandbox_load`/`__sandbox_store` counts unchanged. `make egison-cell` runs the
sweep.
`EX1` lives in `lib/liquid/LiquidWhy3.ml` (`AUSTRAL_LIQUID_CACHE`, keyed by the
emitted obligations, active pragmas/`Liquid_Profile`, `mm0/trusted_edges.json`
digest and Why3/alt-ergo versions); `EX2` emits `<module>.verdict.axioms` and
`scripts/check-trusted-edges` verifies it (`ledger` mode plus selftest cases).
`scripts/check-liquid-cache` is the ex1/ex2 negative control, and `verify-invariants` runs it as the `EX1:` check (a missing `./austral` is an explained gap). `EX3`'s forgery
controls are `test/LiquidVCTest.ml` (`test_gram_witness_recheck_refuses_a_forgery`)
and `test/lrat_bv_check/LratBvCheckTest.ml` (`test_a_tampered_cnf_is_rejected`).
This document was the planned architecture & adaptation roadmap (2026-12-19). This document
adapts the original, out-of-context six-phase verification draft into a
grounded, mutually compatible plan for `australVM`, `../unfer`, and `../timepiece`.
It aligns directly with
[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md),
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md), [`plan_lfi.md`](plan_lfi.md),
[`PLAN_egison.md`](PLAN_egison.md),
[`PLAN_liquid_types.md`](PLAN_liquid_types.md),
[`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md),
and [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md),
uses `` `../rattle/` `` (`` `rattle/` ``, `` `antt/` ``, `` `x86-model/` ``;
Apache-2.0, Copyright 2026 Anthropic PBC) strictly as a **read-only architectural
reference**, and leaves all Bend-language plans paused and untouched.

---

## 1. Unified Cross-Plan Architecture (Present Reality, 2026-12-19)

1. **No general umbrella compiler (`U31`/`U32` descoped); WASM/WASI three-lane Rust+`cap-std` architecture:**
   Because [`scripts/capstd-probe`](scripts/capstd-probe) measured (2026-12-08)
   that statically linking `cap-std 3.4.6` with `ld -r` pulls a 24.7 MiB
   `ET_REL` object carrying 4,633 functions, 178 undefined libc symbols, 18 TLS
   symbols, 1,572 GOT relocations, 971 writable sections, and `std` syscalls
   refused by `verify_cell`, arbitrary `std` Rust linking inside sandboxed guest
   cells is out of scope. Rust interop runs across three settled lanes:
   - **Host / `trusted-native` lane:** `cap-std` lives on the host side
     (`safestos/cranelift/src/capstd_mod.rs` `--features capstd`, `InstanceCaps`,
     `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)`) alongside
     `umbrella/src/bin/umbrella_worker.rs` (`U23` `AWKR` framing, `U25`
     ML-DSA-65 cells/bundles, `D24` claims).
   - **Untrusted LFI Rust guest cell lane:** `no_std` flat `ET_REL` objects pack
     via `avce-from-object` into signed `.avm` **v3** cells (`data_start` rodata
     boundary + `avm-manifest` `FORMAT_V4`/`FORMAT_V5` ML-DSA-65), are checked by
     `lfi-verify` (`LFI-4003`) + `load_with_bti` (`LFI-4002`) + Cedar
     `Execute`/`Call:<symbol>`, and execute in `cps_worker --image` (with
     opt-in `--os-sandbox`) calling host `cap-std` capability verbs
     (`au_cap_read`, `au_cap_write`, `au_cap_list`, `au_cap_stat`,
     `au_cap_delete`, `au_cap_rename`, `au_cap_net_*` + mTLS flags).
   - **Pure Rust compute translation lane:** [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md)
     `§12` (`scripts/llm-translate` + `../unfer/logos` `rust_front.rs` +
     `dnx-verify`; `M1–M3` `CLOSED / FROZEN`, `M4` built at 227 selftest rows)
     lowers pure Rust directly into Austral CPS, inheriting
     `lib/Totality.ml` `fold` totality and LFI natively.
2. **Shipped baselines & hard stops across all five active plans:**
   - [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md): `U00`–`U25`
     `frontend::Hardening` + `umbrella/src/cache.rs`
     (`SCHEMA = "umbrella.frontend-cache/2"`), `U27` local `aarch64` lanes and
     CI matrix wired (2026-12-19); `U31`/`U32` descoped.
   - [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md): Sprint 10 prefix/Android layout
     (`§11.7` Gate 11.9), `../graft` `GAVMPK02` sync, and `§12 M4` (227 rows)
     shipped on 2026-12-19; `§12 M1–M3` remain **CLOSED / FROZEN**.
   - [`plan_lfi.md`](plan_lfi.md): `L1`–`L9`, `L10` stages A–B, and `L12`
     shipped; `L4` exotic ARMv8.5–v9.4 opcode decoding remains **FROZEN** at 211
     selftest cases.
   - [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md):
     `UL0`–`UL7` implemented (`UL7` closed via
     [`scripts/check-ul7-roundtrip`](scripts/check-ul7-roundtrip), commit
     `79fdebd5e`); `UL7b` Phase 1 `ocaml2coreir`, six anchors, and `UL7b.3`
     (`scripts/check-synthesis-verify`) landed; `UL7b.2b` (direct Why3
     `Mltree → CoreIR/DeltaNet` in `../why3`) and `UL8` (3-workspace CI matrix)
     remain open.
   - [`PLAN_egison.md`](PLAN_egison.md): `E0`–`E6` complete (`0.27x` vs Sweet
     Egison GHC `-O2` across 25/25 workloads, `FockOrderRunner` `6.7 µs`,
     `--egison-specialize` `6.42 µs`, 2026-12-19 v1 follow-ups landed); `E7`
     planned.
   - [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md):
     zero-blob `fdroid` APK (`G8`), live Cloudflare R2 static-HTTPS `D24`
     `suzuri-channel/1` hydration (`G5`), and RaTeX/GPUI `mathed` + `logos unf`
     `\formal` derived-block seam (`G11`–`G19`) landed; Sprint 2 (`termux2avm` +
     `$ORIGIN` native `app.suzuri` Tier 0–1) is the open `G1`/`G2`/`G7` blocker.

---

## 2. Audit & Adaptation of the Original Six-Phase Proposal

Every phase of the unadapted draft conflicted with shipped compiler invariants,
expanded the Trusted Computing Base (TCB), or duplicated existing subsystems.
The table below summarizes the delta, followed by detailed technical decisions:

| Original Draft Phase | Already Exists in Tree | Rejected / Unsafe Design | Adapted Direction (`EX1`–`EX5`) |
| :--- | :--- | :--- | :--- |
| **Phase 1:** Surface refinement syntax, `decreases`, `EraseGhost`, cache | `lib/liquid/`, `Liquid_Profile`, `Stages → Mtast` erasure, `fold`-only `Totality.ml` | `{v: Int \| ...}`, `FinInt<N>`, `requires`/`ensures`/`decreases`, `EraseGhost.ml` | **`EX1` + `EX2`:** Opaque declaration-level `LiquidWhy3` cache (`` `../rattle/antt/` `` pattern + strict cache keying) & `<module>.verdict.axioms` |
| **Phase 2:** Linked Z3/CVC5, `UncheckedBounds`, `KoppermanSmt.ml` | LGPL-isolated Why3 subprocess (**N8**), `U-SMK` `decideGram` (`A1–A6`), `bvcert`/`LratBvCheck.ml` (**N9**) | Linking Z3 into bridge; stripping `--lfi-sandbox` `select_spectre_guard`; `QF_NRA` Kopperman solver | Keep Why3 subprocess + `U-SMK` + `LratBvCheck.ml`; enforce **L3/L5 Non-Elision Invariant** |
| **Phase 3:** `ReflectEval.ml` Cranelift JIT → Z3 `true` axiom | `prob_kernel` witnesses, `LratBvCheck.ml`, `GramDecide.ml`, `mm0-c`, `nanoda` | Injecting unverified Cranelift JIT results directly as SMT axioms (**N8/N9** breach) | **`EX3`:** JIT/Rust as untrusted **witness synthesizer** + small-kernel verification |
| **Phase 4:** Rewrite `Egison.aum` + `@certified_rewrite` before SMT | [`PLAN_egison.md`](PLAN_egison.md) (`E0–E6` shipped `0.27x`, `stdlib/egison/`, `scripts/egison-gen`) | Duplicate `Egison.aum`; unverified pre-SMT rewrite rules | **`EX4` / `E7.1`:** Opt-in certified rewrites on `stdlib/egison/` via `logos` UNF/TED or Why3/MM0 |
| **Phase 5:** Link `antt-core` into `safestos/cranelift` + `.olean` import | `mm0-rs`/`mm0-c` + `lean4mm0` + `nanoda` (`rfl`-only); `` `../rattle/` `` read-only ref | Linking `antt-core` into bridge/runtime (Rust 1.99 nightly, 9 GiB build, unmaintained research preview per `` `../rattle/rattle/docs/THREAT_MODEL.md` ``) | **`EX5`:** Keep `` `../rattle/` `` read-only reference; optional out-of-process `ANTT_CORE_BIN` + `x86-model` diff testing |
| **Phase 6:** New OCaml `DeltaNetGen.ml` | `../unfer/logos` CoreIR/DeltaNet (`austral2coreir`, `unf.rs`, `ted.rs`, `dnx-verify`, `UL7b`) | Duplicate `DeltaNetGen.ml` in OCaml | Keep `../unfer/logos` as sole DeltaNet engine (`UL7b.2b` + `§12 M4`, `M1–M3` frozen) |

### 2.1 Phase 1 Adaptation — Pragma Surface, `fold` Totality, & Opaque Verification Caching (`EX1`, `EX2`)
- **Keep existing syntax & erasure:** AustralVM already parses Liquid contracts via `pragma` strings (`lib/liquid/{LiquidParse,LiquidTypes,LiquidConstraints,LiquidWhy3,TotalityCheck,UltrafinitistGate}.ml`, [`PLAN_liquid_types.md`](PLAN_liquid_types.md)), carries `pragma Liquid_Profile(<lane> | Ultrafinitist)` through `Compiler_plugin.set_module_pragmas`, erases ghost/refinement metadata cleanly at `Stages → Mtast` (`test/LiquidErasureTest.ml` proves byte-identical CPS), and enforces termination via **`fold` over finite structure** (`lib/Totality.ml`, `TotalityCheck.ml` T1–T5). Introducing `{v: Int | ...}`, `FinInt<N>`, arbitrary `decreases` metrics, or `EraseGhost.ml` is rejected because it fragments the frontend and violates the 2026-12-06 `fold`-not-fuel/decreases decision.
- **Adopt opaque-by-default declaration caching (`EX1`) safely:** Adopting `` `../rattle/antt/` ``'s opaque-by-default declaration-level content hashing avoids re-proving unchanged declarations in `lib/liquid/LiquidWhy3.ml`. Because `` `../rattle/rattle/docs/THREAT_MODEL.md` `` documents that stale AnTT caches and unkeyed axiom/library-order assumptions accept false proofs, `EX1` must key every cache entry using `umbrella/src/cache.rs` discipline (`SCHEMA` versioning): hash the normalized declaration AST, explicit contract, unfolded-callee digests, active `Liquid_Profile(<lane>)` / `Ultrafinitist` profile, active `trusted_edges.json` axioms, and `why3`/prover binary versions — and **never** share untrusted caches across builds.
- **Adopt foreign-axiom ledgers (`EX2`):** Adopting Rattle's `NAME.verdict.axioms` reporting, emit a deterministic `<module>.verdict.axioms` ledger listing every admitted axiom, extracted driver edge, and solver mechanism relied upon per build, cross-checked against [`mm0/trusted_edges.json`](mm0/trusted_edges.json) and [`scripts/check-trusted-edges`](scripts/check-trusted-edges).

### 2.2 Phase 2 Adaptation — LGPL Subprocess Isolation, `U-SMK`, & L3/L5 Non-Elision
- **Never link SMT/Why3 solvers into the bridge (`N8`):** `safestos/cranelift`, `safestos/adapter-rt` (`U10b` <1 MB), and `safestos/pkg` remain strictly free of Why3 (LGPL) and Z3/CVC5 native linkage. Refinement VCs discharge strictly out-of-process through `why3 prove -P alt-ergo` / `z3` (`LiquidWhy3.ml`), exact rational LDLᵀ (`lib/liquid/GramDecide.ml`, $O(m^3)$), and in-process RUP LRAT/BV verification ([`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), zero SMT solver trust per **N9**).
- **LFI L3/L5 Non-Elision Invariant (critical security fix):** The original draft's proposal to tag proven array accesses as `UncheckedBounds` to emit raw Cranelift loads **directly violates** [`plan_lfi.md`](plan_lfi.md) L3 (`--lfi-sandbox` `__sandbox_load`/`__sandbox_store` + `select_spectre_guard`/`csdb`) and L5 (`audit_sandbox_addresses`, `LFI-5001`). Because speculative execution bypasses software-proven bounds, Liquid bounds proofs must **never** strip LFI Spectre guards or arena address audits on untrusted/hosted cells; any bounds-check elision stays confined strictly to non-sandboxed `trusted-native` builds.
- **Align completely with `U-SMK_{D,M,ρ,B}` instead of `KoppermanSmt.ml`:** Encoding an "infinite Kopperman limit" into `QF_LRA`/`QF_NRA` as a complete decision procedure contradicts [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) **N1** (`List`/`Int*Int` is $\Pi^0_1$-complete, hence rejected by `UltrafinitistGate` `E6040`), **N2** (Gram/PSD checks use exact `decideGram`, not stalling `QF_NRA`), **N3** (no bare unenclosed floats), **N11** (only the `2M` `±1`-commutator `Tent2M` ladder is admitted), and **N12** (arbitrarily large CRT bridges remain in external Lean `../timepiece` while per-cell channels stay bounded).

### 2.3 Phase 3 Adaptation — Witness-Producing Fast Path (`EX3`), Never Raw JIT Axioms
- Injecting raw boolean results of Cranelift JIT execution (`ReflectEval.ml`) as `true` axioms into Z3/Why3 expands the TCB to include OCaml lowering + Cranelift JIT + host CPU + memory safety, breaching **N8/N9**.
- Instead, **`EX3`** keeps Cranelift JIT (e.g., `fock_sirk` or generated Austral/Rust kernels) and native Rust (`prob_kernel`) strictly outside the proof TCB as **untrusted witness synthesizers**. The fast path produces concrete machine-checkable certificates — rational LDLᵀ factors `(L, d)`, DIMACS+RUP LRAT proofs, rational interval enclosures, or DeltaNet bijection witnesses `π` — which a small independent checker (`GramDecide.ml`, `LratBvCheck.ml`, `mm0-rs`/`mm0-c`, or `nanoda` pure-`rfl`) verifies before any theorem is admitted.

### 2.4 Phase 4 Adaptation — Extend `PLAN_egison.md` (`EX4` / `E7`), Do Not Rewrite It
- [`PLAN_egison.md`](PLAN_egison.md) already delivered `stdlib/egison/`, `scripts/egison-gen`, `scripts/egison-conformance`, `E1–E6` (`0.27x` vs Sweet Egison GHC `-O2`), `FockOrderRunner` (`6.7 µs`), `--egison-specialize` (`6.42 µs`), linear cursors admitted by `HardwareBoundsGate` (`UL4b`), and the 2026-12-19 v1 follow-ups. Writing a new `Egison.aum` from scratch is rejected.
- **`EX4` / `PLAN_egison.md` `E7.1`:** Add opt-in `@certified_rewrite` canonicalization rules directly on [`stdlib/egison/`](stdlib/egison/README.md) and `FockOrderRunner.aum`, proving each rule sound once via `../unfer/logos` UNF/TED equivalence (under A1 no-wrap bounds, `UL7b` pattern) or Why3/MM0 and registering the edge in [`mm0/trusted_edges.json`](mm0/trusted_edges.json) before feeding simplified goals to `LiquidWhy3`. **First slice done (2026-12-20):** `pragma Certified_Rewrite(<rule>)` is admitted only when `stdlib/egison/rules/certified_rewrites.egison` holds the rule and the anchoring edge `egison.certified_rewrites` is still declared in `mm0/trusted_edges.json` (`lib/CertifiedRewrite.ml`; `E6041` unlisted rule or undeclared edge, `E6042` unreadable file). The compiler reads the same rule file `scripts/egison-certified-rewrites` proves, so there is one registry. Measured here: `scripts/egison-certified-rewrites check` certifies the one rule and finds the edge (exit 0), its `selftest` refuses a drifted rule (exit 0), and `test/certified_rewrite/` drives the real compiler for 7 cases (7 OK). The rule's only site, `examples/egison/FockOrderRunner.aum`, now declares the pragma, so a shipped module exercises the gate; `scripts/egison-conformance` passes in both modes afterwards (117 `ok`, exit 0). `scripts/egison-certified-rewrites apply` refuses a module that does not declare the rule (`selftest` pins it), and both `check` and `selftest` run in the gate as `check_py_gap_ok` lines, so a host without `logos` gets a gap, not a pass.
- **Cross-plan LFI & cache rules:** Keep E5 borrow-threaded `rewind(cursor: &![Cursor, R], ...)` mandatory for L6 bump-arena survival (`au_free` is a no-op), preserve the **L3/L5 Non-Elision Invariant**, and hash `--egison-specialize` in `umbrella/src/cache.rs` (`frontend::Hardening`) if ever exposed through `umbrella`.

### 2.5 Phase 5 Adaptation — `` `../rattle/` `` Strictly Read-Only Reference + Optional Subprocess (`EX5`)
Grounded inspection of `` `../rattle/` `` (`3237c1496`, Apache-2.0, Copyright 2026 Anthropic PBC) establishes both what is valuable and why it must **never** be linked into `australVM`:
- **Measured constraints from `` `../rattle/README.md` `` & `` `../rattle/rattle/docs/THREAT_MODEL.md` ``:** Rattle and `antt/` are an **unmaintained, unaudited research preview** with documented soundness gaps (stale AnTT caches accepting false theorems, custom axioms with implicit/tactic/library-order dependence, unlinked libraries). Building `` `../rattle/antt/` `` requires Rust 1.99 nightly, ~15 min and 9 GiB RAM (full Rattle bootstrap: 4–6 h and 32 GiB RAM), links `mimalloc` + `num-bigint` + `libc`, and targets x86-64 Linux only.
- **No-Linkage Rule:** Linking `antt-core` into `safestos/cranelift`, `safestos/adapter-rt`, or `safestos/pkg` is **rejected** — it violates `U10b` (<1 MB adapter budget), conflicts with `scripts/mem-guard` (`CARGO_JOBS=1` on a 14.9 GiB host), and embeds unaudited nightly dependencies into runtime binaries.
- **Primary `../timepiece` bridge remains MM0/Nanoda:** Keep `mm0-rs`/`mm0-c` + `lean4mm0` + `nanoda` (`rfl`-only) + `UL7b` Why3→DeltaNet as the primary bridge.
- **What we adopt from `` `../rattle/` `` (read-only architectural reference):**
  1. Opaque declaration hashing with strict cache-poisoning controls (`EX1`).
  2. Explicit `<module>.verdict.axioms` ledgers (`EX2`).
  3. Aeneas-verified slow-kernel out-of-process recheck pattern (paralleling our existing `mm0-c` + `LratBvCheck.ml` independent rechecks).
  4. Executable ISA semantics & hardware differential fuzzing from `` `../rattle/x86-model/` `` complementing [`scripts/lfi-aarch64-crosscheck`](scripts/lfi-aarch64-crosscheck) and [`mm0/isa.mm0`](mm0/isa.mm0).
  5. Optional out-of-process **`ANTT_CORE_BIN`** subprocess (`EX5`, same isolation seam as `WHY3_CLI` / `mm0-c` / `dnx-verify`) if higher-order `../timepiece` Lean proofs ever require AnTT replay beyond `lean4mm0`/`nanoda`.

### 2.6 Phase 6 Adaptation — Reuse `../unfer/logos` CoreIR/Δ-Net Engine
- Reject building a duplicate `DeltaNetGen.ml` in OCaml. `../unfer/logos` already provides `austral2coreir`, `unf.rs`, `ted.rs`, `Confluence.lean`, `UL7b` `Ite`/`Match` agents, and `dnx-verify` ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) `§4.16` & `§12`). Remaining Δ-Net compiler work stays under `UL7b.2b` (direct Why3 `Mltree → CoreIR/DeltaNet` in `../why3`), while `PLAN_avm_pkg.md §12 M1–M3` stays **CLOSED / FROZEN** (`M4` built at 227 rows).

---

## 3. Planned Execution Packets (`EX1`–`EX5`)

All packets below are **implemented** (`EX1`–`EX5`, status at the top of this file) and each carries mandatory negative controls:

1. **`EX1` — Opaque Declaration-Level `LiquidWhy3` Cache:**
   - *Files:* `lib/liquid/LiquidWhy3.ml`, `umbrella/src/cache.rs` (pattern alignment), `test/liquid/`.
   - *Design:* Content-address each declaration's Why3 proof obligation by `(decl_ast, contract, callee_contract_hashes, active_Liquid_Profile, active_trusted_edges, why3_and_prover_versions)`. Never share unauthenticated external caches across builds. In [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md), the same opaque verdict-caching discipline pairs with `formal_seam.rs` (`SUZURI_LOGOS_BIN`) without keystroke latency or APK solver linkage.
   - *Acceptance / Negative Controls:* Unchanged declaration hits cache cleanly; mutating a dependency's postcondition, `Liquid_Profile(<lane>)`, `trusted_edges.json`, or prover version invalidates the key (closing `` `../rattle/rattle/docs/THREAT_MODEL.md` ``'s stale-cache defect).
2. **`EX2` — Per-Build `<module>.verdict.axioms` Ledger:**
   - *Files:* `lib/HardwareBoundsGate.ml`, `lib/liquid/LiquidWhy3.ml`, `scripts/check-trusted-edges`, `mm0/trusted_edges.json`.
   - *Design:* Emit deterministic `<module>.verdict.axioms` listing every trusted edge, solver engine, and foreign contract discharged during compilation, verified by `check-trusted-edges` (and surfaceable cleanly inside Suzuri's derived `\formal` verdict blocks).
   - *Acceptance / Negative Controls:* Introducing an undeclared axiom or mismatched `origin` fails `check-trusted-edges` non-zero.
3. **`EX3` — Witness-Producing Cranelift/Rust Fast Path + Small-Kernel Recheck:**
   - *Files:* `lib/HardwareBoundsGate.ml`, `lib/liquid/GramDecide.ml`, `lib/LratBvCheck.ml`, `prob_kernel/src/{usmk,bvcert,lrat}.rs`.
   - *Design:* Route finite `U-SMK` / `Tent2M` / hardware certificates synthesized by Cranelift or native Rust exclusively through independent polynomial-time checkers (`GramDecide.ml`, `LratBvCheck.ml`, `mm0-c`).
   - *Acceptance / Negative Controls:* Tampering one coefficient, sign bit, or LRAT hint in any synthesized certificate must fail verification deterministically; zero raw JIT booleans enter `LiquidWhy3` as axioms.
4. **`EX4` — Certified Symbolic Rewrite Hooks on `stdlib/egison/` (`PLAN_egison.md` `E7.1`–`E7.2`):**
   - *Files:* `stdlib/egison/`, `scripts/egison-gen`, `examples/egison/FockOrderRunner.aum`, `mm0/trusted_edges.json`.
   - *Design:* Opt-in `@certified_rewrite` rules verified once via `../unfer/logos` UNF/TED (under A1 bounds) or Why3/MM0; generated rule modules (plus `MATHED_RULES_BIN` rules consumed by Suzuri) package as signed `.avm` **v3** cells reusing cursors via borrow-threaded `rewind` for L6 bump arenas inside L7 `OpenShellSandboxService`/`cps_worker` with zero GHC or Typst in the APK.
   - *Acceptance / Negative Controls:* Both unoptimized and rewritten/specialized modes agree on `scripts/egison-conformance`, all 34 frozen checksums, `HardwareBoundsGate`, and `LFI-5001` (`select_spectre_guard` preserved). A rule without a matching verified witness or moving a frozen checksum is refused at build time. **The rule is also held to its site (2026-12-20):** `scripts/egison-certified-rewrites check` refuses a rule whose `site` no longer declares it (a certified rule no module asks for) and a rule whose `lhs` no longer appears there (a rule with no site left), so `check` measures the tree and not only the proof. Measured: `check` exit 0, and with the pragma removed from `examples/egison/FockOrderRunner.aum` exit 1 naming the missing declaration, with the `lhs` edited away exit 1 naming the rule, the tree restored and `check` green again; `selftest` drives both refusals over a scratch site and prints three `[ok]` lines. **Both modes are enforced on every push (2026-12-20):** `.github/workflows/build-and-test.yml` runs `EGISON_CERTIFIED_REWRITES=1 python3 scripts/egison-conformance` in its own step after it builds `logos` (the plain step runs earlier, without `logos`), so the rewritten mode is compared with the same oracle on every push. Measured here: plain 3m7s, rewritten 3m7s, each `117 ok`, 0 `FAIL`, exit 0.
5. **`EX5` — Optional Out-of-Process `ANTT_CORE_BIN` & `x86-model` Differential Cross-Check:**
   - *Files:* `scripts/check-ultrafinitist-usmk` / `scripts/check-lfi-x86-diff` (planned, mirroring `scripts/lfi-aarch64-crosscheck`), `mm0/isa.mm0`, `mm0/trusted_edges.json`.
   - *Design:* Keep `` `../rattle/` `` read-only. If higher-order `../timepiece` transfer proofs or x86 LFI decoder/sandbox cross-checks opt into `` `../rattle/antt/` `` or `` `../rattle/x86-model/` ``, invoke external binaries strictly out-of-process, pin outputs in CAS/MM0, and verify zero runtime/bridge linkage (and zero `antt-core`/Why3/Z3 linkage in Suzuri's `libsuzuri.so` per `G6`) via `cargo tree` / `ldd`.

## 4. Explicit Non-Goals

- No new Austral surface grammar (`{v: Int | ...}`, `FinInt<N>`, `decreases`) replacing pragma Liquid types and `fold` totality.
- No linking of Z3, CVC5, Why3, or `antt-core` into `safestos/cranelift`, `safestos/adapter-rt`, or `safestos/pkg`.
- No stripping `--lfi-sandbox` Spectre guards (`select_spectre_guard`/`csdb`) or `LFI-5001` audits on untrusted/hosted cells.
- No duplicate OCaml `DeltaNetGen.ml` backend, no reopening of frozen `PLAN_avm_pkg.md §12 M1–M3` loop-fixture work or `plan_lfi.md` L4 exotic-opcode work, and no modifications to paused Bend plans.
