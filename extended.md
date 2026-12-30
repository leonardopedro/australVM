# Adapted Verification, Proof-Caching & Cross-Plan Roadmap (`extended.md`)

**Status (2026-12-29): `EX1`–`EX8` implemented (`EX1b`, `EX2b`, `EX4b`, `EX5b`, `EX6a`/`EX6b` core, `EX7a`–`EX7d`, and `EX8a`–`EX8e` landed; `CpsLoopLoweringTest.exe` 106/106 OK, `IncCacheTest.exe` 7/7 OK, `test-programs/test_runner.py` 13/13 OK).**

This document adapts the original, out-of-context six-phase verification draft
into a grounded, mutually compatible architecture for `australVM`, `../unfer`,
and `../timepiece`. It aligns directly with
[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md),
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md), [`plan_lfi.md`](plan_lfi.md),
[`PLAN_egison.md`](PLAN_egison.md), [`plan_js.md`](plan_js.md),
[`PLAN_liquid_types.md`](PLAN_liquid_types.md),
[`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md),
[`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md),
and [`../suzuri/composer.md`](../suzuri/composer.md),
uses `` `../rattle/` `` (`3237c1496`, Apache-2.0, Copyright 2026 Anthropic PBC),
`` `../Vx/` `` (Apache-2.0 with LLVM Exceptions), and `` `../blood/` ``
(`efcefabd`, MIT) strictly as **read-only architectural references**, and
leaves all Bend-language plans paused and untouched.

| Packet | Status (2026-12-29) | Shipped Artifacts | Verified Controls / Observed Gaps | Follow-Up |
| :--- | :--- | :--- | :--- | :--- |
| **`EX1`** | **Implemented (`EX1b` done)** | `lib/liquid/LiquidWhy3.ml` (`AUSTRAL_LIQUID_CACHE`, `schema=liquid.decl-cache/2`, SHA-256 via `Digestif`), [`scripts/check-liquid-cache`](scripts/check-liquid-cache) | `check-liquid-cache` passed 2026-12-20 (1 hit unchanged; 7 prover calls across contract, `Liquid_Profile`, `trusted_edges.json`, `why3` version, `WHY3_CONFIG`, and `certified_rewrites.egison`); wired in `scripts/verify-invariants` | Superseded by **`EX7a`** (`schema=liquid.decl-cache/3` framed/tagged keys + env-drift gate) and **`EX8b`** (`Liquid` facet in unified incremental cache) |
| **`EX2`** | **Implemented (`EX2b` done)** | `lib/liquid/LiquidWhy3.ml` (`write_verdict_axioms`, `write_hardware_ledger`), [`scripts/check-trusted-edges`](scripts/check-trusted-edges) (`ledger`), Suzuri `mathed_code_tree/src/formal_seam.rs` | Relied-on edges only; `origin=proved` only on `Proved _`; hardware-gate ledger for contract-free modules; real `prover_version` in `liquid.ok`; Suzuri `formal_seam` (8 tests) + `markdown_live_preview` (2 tests) passed 2026-12-20 | Extended by **`EX7c`** (`Proved`/`Bounded`/`Relaxed`/`Unknown` ledger status taxonomy) |
| **`EX3`** | **Implemented (witness recheck)** | `lib/liquid/GramDecide.ml`, [`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), `prob_kernel/src/{usmk,bvcert,lrat}.rs` | Zero raw JIT booleans injected as SMT axioms; forgery controls in `test/LiquidVCTest.ml` & `test/lrat_bv_check/LratBvCheckTest.ml` | **`EX3b`:** add in-compiler Cranelift witness synthesis only if `U-SMK`/`Tent2M` host synthesis bottlenecks |
| **`EX4`** | **Implemented (`EX4b` done)** | [`lib/CertifiedRewrite.ml`](lib/CertifiedRewrite.ml) (`E6041`/`E6042`), [`lib/liquid/LiquidCanon.ml`](lib/liquid/LiquidCanon.ml), `stdlib/egison/rules/certified_rewrites.egison`, [`scripts/egison-certified-rewrites`](scripts/egison-certified-rewrites), [`scripts/egison-cell`](scripts/egison-cell), [`scripts/mathed-rules-cell`](scripts/mathed-rules-cell) | 5 `logos iso`-certified rules; AST-token `apply` + `LiquidCanon`; `test/certified_rewrite/` (7), `test/liquid_canon/` (3), `LiquidVCTest.ml` (26), `EGISON_CERTIFIED_REWRITES=1` (117 `ok`, 34 checksums); 17-module `egison-cell all` (`x0=217`, `ListPairs` `rewind`, unchanged `__sandbox_load`/`__sandbox_store`); `arena_bytes = 16384` `modhost` control (`LFI-6001`); `mathed-rules-cell` (`x0 = 808828499`) | None blocking; multi-module hosted `ListPairs` bundle trips an unrelated CPS verifier failure tracked under `plan_lfi.md` |
| **`EX5`** | **Implemented (`EX5b` payloads done)** | [`scripts/check-ultrafinitist-usmk`](scripts/check-ultrafinitist-usmk), [`scripts/check-lfi-x86-diff`](scripts/check-lfi-x86-diff), `scripts/verify-invariants` (`4` `EX5:` checks) | Both selftests passed 2026-12-20 (incl. tampered MM0 & drifted/missing `x0`); widened no-linkage scans (`adapter-rt`, `umbrella`, `../suzuri/Cargo.lock`); pinned `../timepiece` `kopperman_mehler.{mm0,mm1}` replayed via `mm0-rs`+`mm0-c` (`[ok]`) | Both probes run with `../rattle` built (2026-12-30: ANTT probe `[ok]`, x86 pair agreed `x0=42`); `X86_MODEL_FIXTURE`/`X86_MODEL_CELL` are constructed `target/x86-diff/` payloads passed by env, so the plain gate still reports a gap unless they are set |
| **`EX6`** | **Implemented (`EX6a` + `EX6b` core)** | [`lib/HardwareBoundsGate.ml`](lib/HardwareBoundsGate.ml), `lib/CstUtil.ml`, `lib/Compiler.ml`, `lib/CamlCompiler_rust_bridge.ml`, `lib/rust_bridge.c`, `safestos/cranelift/src/hardware_gate.rs`, [`test/CpsLoopLoweringTest.ml`](test/CpsLoopLoweringTest.ml) | `CpsLoopLoweringTest.exe` 106/106 OK (2026-12-25); `HwLanePragmaTest.exe` 9/9 OK; `check-trusted-edges selftest` 26/26; covers `Liquid_Sku`, `Liquid_Hw_Strict`/`Relaxed`, `Liquid_Hw_Requires` (`Bytes`/`Depth`/`Allocation`), `E6001`/`E6009`/`E6010`/`E6027`/`E6028`/`E6047`–`E6052`, constructors, `au_realloc`, zero-trip loops, $O(\|G\|^3 \log D)$ max-plus depth | No lexical scope-chain release (never-freeing arena); uncontracted externals contribute `0` outside `Liquid_Hw_Strict`; static bounds are checked against real arena high-water by the **`EX7c`** differential oracle |
| **`EX7`** | **Implemented (`EX7a`–`EX7d`)** | `lib/liquid/{EnvInventory,LiquidWhy3}.ml`, `lib/{AdmittedModule,Admission,HardwareBoundsGate}.ml`, [`scripts/check-admitted-cps`](scripts/check-admitted-cps), [`scripts/check-refusal-reachability`](scripts/check-refusal-reachability), [`test/env_drift/`](test/env_drift/), [`test/hw_bounds_diff/`](test/hw_bounds_diff/), `safestos/cranelift/src/{auth,module,lib}.rs`, `safestos/cranelift/tests/ex7d.rs`, `safestos/pkg/avm-manifest/src/grants.rs`, [`scripts/check-ex7d`](scripts/check-ex7d) | `EnvDriftTest` 3/3; `check-liquid-cache` passed (schema 3); `check-admitted-cps` 5/5 (tokenless caller rejected by `ocamlc`); `check-trusted-edges selftest` 27/27; `HwBoundsDiffTest` 2/2 (under-charge mutant fails and prints `ex7c-0`); `check-refusal-reachability` 13/13, selftest 3/3; `check-ex7d` green with real `modhost authorize`; Rust `ex7d` 6/6 and `avm-manifest` grants 4/4 | **`EX7a`:** framed/tagged `schema=liquid.decl-cache/3` + env-drift gate; **`EX7b`:** `AdmittedModule.t` emission token; **`EX7c`:** `verdict_class` taxonomy, vacuous-pass guards & seeded/shrunk `EX6`-vs-arena high-water oracle; **`EX7d`:** root-only transitive `[grants] delegation` chains & `allow_callbacks` allowlist |
| **`EX8`** | **Implemented (`EX8a`–`EX8e`)** | `lib/{StageId,IncrementalCache,CounterSnapshot,Compiler}.ml`, `test/inc_cache/`, `lib/CliParser.ml`/`lib/CliEngine.ml`, `test-programs/runner.py`, `umbrella/src/{cache,frontend,main}.rs`, `scripts/check-inc-cache` | `IncCacheTest` 7/7 (full sequential run passed: prelude warm/uncached byte-identical, facet split/early cutoff, N-module hot-swap CodeObj reuse, verify `Conflict`, prune dry-run, run-only sticky); `test_runner.py` 13/13 (pure cache hit/invalidation, impure refusal, `--list` cone selection); `austral cache prune` and `scripts/check-inc-cache` wired; umbrella per-module AVCE reuse test passed; hot-swap smoke passed | **`EX8a`:** prebuilt `Pervasive`/`Memory` snapshot + `StageId`; **`EX8b`:** facet-split module cache (`.aui` early cutoff → `BodyCheck` → `Liquid` → `Mono` → `HwCert` → `Cps`); **`EX8c`:** `AUSTRAL_CACHE_VERIFY=full\|dirty` + external cache root & pruning; **`EX8d`:** per-module `CodeObj` reuse in CPS lowering/hot-swap plus umbrella per-module AVCE cache; **`EX8e`:** pure test-verdict cache & reaching-cone selection |

---

## 1. Unified Cross-Plan Architecture (2026-12-29)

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
2. **Shipped baselines & hard stops across all eight active plans:**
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
     `--egison-specialize` `6.42 µs`, 2026-12-19 v1 follow-ups landed); `E7` /
     `EX4b` landed on 2026-12-20 (`lib/CertifiedRewrite.ml`, `LiquidCanon.ml`,
     5 `logos iso`-certified rules, tight L6 `arena_bytes = 16384` control, and
     `scripts/mathed-rules-cell`).
   - [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md):
     zero-blob `fdroid` APK (`G8`), live Cloudflare R2 static-HTTPS `D24`
     `suzuri-channel/1` hydration (`G5`), and RaTeX/GPUI `mathed` + `logos unf`
     `\formal` derived-block seam (`G11`–`G19`) + `formal_seam.rs`
     `.verdict.axioms` resolution landed; Sprint 2 (`termux2avm` + `$ORIGIN`
     native `app.suzuri` Tier 0–1) is the open `G1`/`G2`/`G7` blocker.
   - [`../suzuri/composer.md`](../suzuri/composer.md):
     Tier 0–3 capability-adaptive Composer baseline (updated 2026-12-29):
     four SKU profiles `profiles/sku/android_tier{0,1,2}_*.json` +
     `desktop_tier3_full.json` verified against `EX6` (CG1 4-SKU `E6009`–`E6052`
     refusal matrix, `formal_seam.rs` 13 tests including `EX7c` `verdict_class`),
     slim Tier-0 APK (`app.suzuri.composer`, 22.7 MB, zero-blob 6-entry archive,
     `TOTAL PSS: 36,197–38,322 KB`, real API 33 `ASurfaceControl` overlay planes
     via Java `SurfaceView` anchor, live `/system/bin/sh` PTY, `suzuri_composer`
     139–140 tests), L10 Stage C `l10_cpu.rs`/`l10_host.rs` + L12 `l12_cpu.rs`/`l12_host.rs`
     (shared `host_protocol`), LRU caches + `onTrimMemory`, `ComposerHelmPanel`,
     and `MarkerSliceCap` + `MarkerApprovalRouter`. **CG3 resolved (2026-12-29):**
     `scripts/egison-cell MultisetHead` now completes in 79 s (compile,
     guard-count, JIT, `.avm` cell build, LFI admission and `cps_worker --image`
     returning `x0=217`). The old >37-minute `lfi-verify` stall was
     over-tainting: non-link `ret` edges fanned into every landing pad and
     entry. `safestos/pkg/avm-exec/src/verify.rs` now classifies call/return
     edges; `lfi-verify` admits the 33-function aarch64 cell (`functions=33
     imports=8 relocations=141 bti=on`).
   - [`plan_js.md`](plan_js.md):
     ECMAScript/TypeScript → `dnx_ast::Ast` → `dnx-elab` → `dnx-core` ΔK
     interaction-net translator (`crates/dnx-js`): pure subset with explicit
     `Era`/`Rep` linearity wrappers, `dnx.effect` (`Ast::Perform`) boundary,
     refusal of shared mutable aliasing (`LowerError::ImpureMutation`), and
     documented `dnx-core` cyclic-`Fix` / LO path-depth (>384) limits. Runs
     out-of-process with zero linkage into `safestos/*` or Suzuri. *(Verified
     2026-12-30: present on `` `../dnx/` `` `main` at `caea10d` (merged from
     `origin/feat/dnx-verify`) — `crates/dnx-js` with `oxc_* 0.56`, 52 tests in
     `tests/lower.rs` (measured 2026-12-30), and `dnx js` CLI.)*

---

## 2. Audit & Adaptation of External Proposals and Reference Systems

Every phase of the unadapted draft conflicted with shipped compiler invariants,
expanded the Trusted Computing Base (TCB), or duplicated existing subsystems.
The table below summarizes the delta, followed by detailed technical decisions
including the `` `../Vx/` `` (`EX6`) and `` `../blood/` `` (`EX7`) adaptations:

| Original Draft Phase | Already Exists in Tree | Rejected / Unsafe Design | Implemented Direction (`EX1`–`EX5`) |
| :--- | :--- | :--- | :--- |
| **Phase 1:** Surface refinement syntax, `decreases`, `EraseGhost`, cache | `lib/liquid/`, `Liquid_Profile`, `Stages → Mtast` erasure, `fold`-only `Totality.ml` | `{v: Int \| ...}`, `FinInt<N>`, `requires`/`ensures`/`decreases`, `EraseGhost.ml` | **`EX1` + `EX2`:** `AUSTRAL_LIQUID_CACHE` (`` `../rattle/antt/` `` pattern + strict cache keying) & `<module>.verdict.axioms` |
| **Phase 2:** Linked Z3/CVC5, `UncheckedBounds`, `KoppermanSmt.ml` | LGPL-isolated Why3 subprocess (**N8**), `U-SMK` `decideGram` (`A1–A6`), `bvcert`/`LratBvCheck.ml` (**N9**) | Linking Z3 into bridge; stripping `--lfi-sandbox` `select_spectre_guard`; `QF_NRA` Kopperman solver | Keep Why3 subprocess + `U-SMK` + `LratBvCheck.ml`; enforce **L3/L5 Non-Elision Invariant** (`scripts/egison-cell`) |
| **Phase 3:** `ReflectEval.ml` Cranelift JIT → Z3 `true` axiom | `prob_kernel` witnesses, `LratBvCheck.ml`, `GramDecide.ml`, `mm0-c`, `nanoda` | Injecting unverified Cranelift JIT results directly as SMT axioms (**N8/N9** breach) | **`EX3`:** JIT/Rust kept strictly as untrusted **witness synthesis** + small-kernel verification |
| **Phase 4:** Rewrite `Egison.aum` + `@certified_rewrite` before SMT | [`PLAN_egison.md`](PLAN_egison.md) (`E0–E6` shipped `0.27x`, `stdlib/egison/`, `scripts/egison-gen`) | Duplicate `Egison.aum`; unverified pre-SMT rewrite rules | **`EX4` / `E7.1`–`E7.2`:** `pragma Certified_Rewrite` (`E6041`/`E6042`), `LiquidCanon`, `logos iso`, `.avm` v3 cells (`scripts/egison-cell`, `scripts/mathed-rules-cell`) |
| **Phase 5:** Link `antt-core` into `safestos/cranelift` + `.olean` import | `mm0-rs`/`mm0-c` + `lean4mm0` + `nanoda` (`rfl`-only); `` `../rattle/` `` read-only ref | Linking `antt-core` into bridge/runtime (Rust 1.99 nightly, 9 GiB build, unmaintained research preview per `` `../rattle/rattle/docs/THREAT_MODEL.md` ``) | **`EX5`:** Keep `` `../rattle/` `` read-only reference; `kopperman_mehler` MM0 replay + out-of-process `ANTT_CORE_BIN`/`x86-run` probes |
| **Phase 6:** New OCaml `DeltaNetGen.ml` | `../unfer/logos` CoreIR/DeltaNet (`austral2coreir`, `unf.rs`, `ted.rs`, `dnx-verify`, `UL7b`) | Duplicate `DeltaNetGen.ml` in OCaml | Keep `../unfer/logos` as sole DeltaNet engine (`UL7b.2b` + `§12 M4`, `M1–M3` frozen) |

### 2.1 Phase 1 Adaptation — Pragma Surface, `fold` Totality, & Opaque Verification Caching (`EX1`, `EX2`)
- **Preserved syntax & erasure:** AustralVM parses Liquid contracts via `pragma` strings (`lib/liquid/{LiquidParse,LiquidTypes,LiquidConstraints,LiquidWhy3,TotalityCheck,UltrafinitistGate}.ml`, [`PLAN_liquid_types.md`](PLAN_liquid_types.md)), carries `pragma Liquid_Profile(<lane> | Ultrafinitist)` through `Compiler_plugin.set_module_pragmas`, erases ghost/refinement metadata cleanly at `Stages → Mtast` (`test/LiquidErasureTest.ml`), and enforces termination via **`fold` over finite structure** (`lib/Totality.ml`, `TotalityCheck.ml` T1–T5). Introducing `{v: Int | ...}`, `FinInt<N>`, arbitrary `decreases` metrics, or `EraseGhost.ml` was rejected because it fragments the frontend and violates the 2026-12-06 `fold`-not-fuel/decreases decision.
- **Opaque-by-default caching (`EX1`) safely keyed:** Adopting `` `../rattle/antt/` ``'s opaque-by-default caching avoids re-proving unchanged goals in `lib/liquid/LiquidWhy3.ml`. Because `` `../rattle/rattle/docs/THREAT_MODEL.md` `` documents that stale AnTT caches and unkeyed axiom/library-order assumptions accept false proofs, `LiquidWhy3.declaration_cache_key` keys each obligation (`schema=liquid.decl-cache/2`, SHA-256 via `Digestif`) over that goal's `.mlw` view (including theory/callee contracts), sorted active pragmas (`Liquid_Profile`), `mm0/trusted_edges.json`, resolved `WHY3_CONFIG`, `certified_rewrites.egison`, and `why3`/`alt-ergo` versions — never sharing untrusted caches across builds. `EX7a` hardens the framing further to match `` `../blood/docs/invariants.md` ``.
- **Foreign-axiom ledgers (`EX2`):** Adopting Rattle's `NAME.verdict.axioms` reporting, `LiquidWhy3.write_verdict_axioms` and `write_hardware_ledger` emit `<module>.verdict.axioms` (`schema = 1`), cross-checked by [`scripts/check-trusted-edges`](scripts/check-trusted-edges) `ledger` against [`mm0/trusted_edges.json`](mm0/trusted_edges.json) and consumed by Suzuri's `formal_seam.rs`.

### 2.2 Phase 2 Adaptation — LGPL Subprocess Isolation, `U-SMK`, & L3/L5 Non-Elision
- **Never link SMT/Why3 solvers into the bridge (`N8`):** `safestos/cranelift`, `safestos/adapter-rt` (`U10b` <1 MB), and `safestos/pkg` remain strictly free of Why3 (LGPL) and Z3/CVC5 native linkage. Refinement VCs discharge strictly out-of-process through `why3 prove -P alt-ergo` (`LiquidWhy3.ml`), exact rational LDLᵀ (`lib/liquid/GramDecide.ml`, $O(m^3)$), and in-process RUP LRAT/BV verification ([`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), zero SMT solver trust per **N9**).
- **LFI L3/L5 Non-Elision Invariant (critical security fix):** Tagging proven array accesses as `UncheckedBounds` to emit raw Cranelift loads **directly violates** [`plan_lfi.md`](plan_lfi.md) L3 (`--lfi-sandbox` `__sandbox_load`/`__sandbox_store` + `select_spectre_guard`/`csdb`) and L5 (`audit_sandbox_addresses`, `LFI-5001`). Because speculative execution bypasses software-proven bounds, Liquid bounds proofs and `--egison-specialize` never strip LFI Spectre guards or arena address audits on untrusted/hosted cells (`scripts/egison-cell` explicitly verifies unchanged `__sandbox_load`/`__sandbox_store` counts).
- **Aligned with `U-SMK_{D,M,ρ,B}` instead of `KoppermanSmt.ml`:** Encoding an "infinite Kopperman limit" into `QF_LRA`/`QF_NRA` as a complete decision procedure contradicts [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) **N1** (`List`/`Int*Int` is $\Pi^0_1$-complete, hence refused by `UltrafinitistGate` `E6040`), **N2** (Gram/PSD checks use exact `decideGram`, not stalling `QF_NRA`), **N3** (no bare unenclosed floats), **N11** (only the `2M` `±1`-commutator `Tent2M` ladder is admitted), and **N12** (arbitrarily large CRT bridges remain in external Lean `../timepiece` while per-cell channels stay bounded).

### 2.3 Phase 3 Adaptation — Witness-Producing Fast Path (`EX3`), Never Raw JIT Axioms
- Injecting raw boolean results of Cranelift JIT execution (`ReflectEval.ml`) as `true` axioms into Z3/Why3 expands the TCB to include OCaml lowering + Cranelift JIT + host CPU + memory safety, breaching **N8/N9**.
- Instead, **`EX3`** keeps native witness generation strictly outside the proof TCB: concrete rational LDLᵀ factors `(L, d)`, DIMACS+RUP LRAT proofs, rational interval enclosures, and DeltaNet bijection witnesses `π` are checked by small independent checkers (`GramDecide.ml`, `LratBvCheck.ml`, `mm0-rs`/`mm0-c`, or `nanoda` pure-`rfl`) before any theorem is admitted.

### 2.4 Phase 4 Adaptation — Extend `PLAN_egison.md` (`EX4` / `E7`), Do Not Rewrite It
- [`PLAN_egison.md`](PLAN_egison.md) delivered `stdlib/egison/`, `scripts/egison-gen`, `scripts/egison-conformance`, `E1–E6` (`0.27x` vs Sweet Egison GHC `-O2`), `FockOrderRunner` (`6.7 µs`), `--egison-specialize` (`6.42 µs`), linear cursors admitted by `HardwareBoundsGate` (`UL4b`), and the 2026-12-19 v1 follow-ups. Writing a duplicate `Egison.aum` from scratch was rejected.
- **`EX4` / `EX4b` (`PLAN_egison.md` `E7.1`–`E7.2`):** [`lib/CertifiedRewrite.ml`](lib/CertifiedRewrite.ml) enforces `pragma Certified_Rewrite(<rule>)` against [`stdlib/egison/`](stdlib/egison/README.md)'s `rules/certified_rewrites.egison` and [`mm0/trusted_edges.json`](mm0/trusted_edges.json) (`egison.certified_rewrites`); [`lib/liquid/LiquidCanon.ml`](lib/liquid/LiquidCanon.ml) canonicalizes `LiquidConstraints` goal bodies before `LiquidWhy3` writes/keys the `.mlw`; [`scripts/egison-certified-rewrites`](scripts/egison-certified-rewrites) certifies rules via `../unfer/logos iso --json` (non-empty witness required) and applies AST-token matches; [`scripts/egison-cell`](scripts/egison-cell) and [`scripts/mathed-rules-cell`](scripts/mathed-rules-cell) package rule modules as signed `.avm` **v3** cells with borrow-threaded `rewind`, a tight `arena_bytes = 16384` `modhost` control, and L3/L5 Spectre guard checks.

### 2.5 Phase 5 Adaptation — `` `../rattle/` `` Strictly Read-Only Reference + Out-of-Process Seams (`EX5`)
- **Measured constraints from `` `../rattle/README.md` `` & `` `../rattle/rattle/docs/THREAT_MODEL.md` ``:** Rattle and `antt/` (`3237c1496`, Apache-2.0) are an **unmaintained, unaudited research preview** with documented soundness gaps (stale AnTT caches, implicit/tactic/library-order-dependent axioms, unlinked libraries). Building `` `../rattle/antt/` `` requires Rust 1.99 nightly, ~15 min and 9 GiB RAM (full Rattle bootstrap: 4–6 h and 32 GiB RAM), links `mimalloc` + `num-bigint` + `libc`, and targets x86-64 Linux only.
- **No-Linkage Rule:** Linking `antt-core` into `safestos/cranelift`, `safestos/adapter-rt`, `safestos/pkg`, `umbrella`, or `../suzuri` is **rejected** — enforced by `scripts/check-ultrafinitist-usmk` and `scripts/check-lfi-x86-diff`.
- **Primary `../timepiece` bridge remains MM0/Nanoda:** Keep `mm0-rs`/`mm0-c` + `lean4mm0` + `nanoda` (`rfl`-only) + `UL7b` Why3→DeltaNet as the primary bridge. `EX5b` replays the pinned `../timepiece/converted/mm0/kopperman_mehler.{mm0,mm1}` export directly via `mm0-rs` + `mm0-c`, while `ANTT_CORE_BIN` and `X86_MODEL_RUN` (`../rattle/x86-model/`) remain optional out-of-process `[gap]` seams.

### 2.6 Phase 6 Adaptation — Reuse `../unfer/logos` CoreIR/Δ-Net Engine
- No duplicate `DeltaNetGen.ml` in OCaml is built. `../unfer/logos` already provides `austral2coreir`, `unf.rs`, `ted.rs`, `Confluence.lean`, `UL7b` `Ite`/`Match` agents, and `dnx-verify` ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) `§4.16` & `§12`). Remaining Δ-Net compiler work stays under `UL7b.2b` (direct Why3 `Mltree → CoreIR/DeltaNet` in `../why3`), while `PLAN_avm_pkg.md §12 M1–M3` stays **CLOSED / FROZEN** (`M4` built at 227 rows).

### 2.7 Hardware-Bound Program Guarantees (`EX6`) Adapts `` `../Vx/` ``
`` `../Vx/` `` is a heterogeneous-systems language that puts hardware topology,
memory spaces, and capacities into the type system (`Memory HBM { capacity: 80 GiB, ... }`
in `fleet/*.vx`), refusing placements that do not fit (`E6003`, `E6009`, `E6010`,
`E6027`, `E6028`, `E6033`). Building on UL4b's `fleet_profiles/*.json`,
`prob_kernel::hwprofile`, `lib/HardwareBoundsGate.ml`, and DIMACS/LRAT (`E6034`),
`EX6` brings the **program-boundary** part of the Vx model to `australVM`:

1. **Visible memory work (`EX6a`):** Static-size `au_calloc`, `au_realloc`,
   `Memory.allocateBuffer(n)`, and record/union constructors (`__record_new`,
   `__union_new`) are charged as `cpu_dram`/`host` placements at every expression
   position (skipping register-promoted static tiles, which follow the lowering's
   sandbox switch).
2. **Cross-call, loop, and contract folding (`EX6b`):** Per-function summaries
   record `self_peak`, call-site live bytes, and loop multiplicity, folding
   bottom-up over the call graph (`max` across sequential calls and sibling
   `if`/`case` branches, `+` across held bytes, `E6027`/`E6028`).
   `pragma Liquid_Hw_Requires(Function => "f", Bytes => "N" [, Depth => "D"] [, Allocation => "M"])`
   acts as a recursion cut point and dynamic-allocation bound (`E6049`).
3. **Strict dynamic sizes & host ceilings (`EX6b`):** Unbounded dynamic
   allocations refuse `E6048` by default and under `Liquid_Hw_Strict` (opt-out:
   `Liquid_Hw_Relaxed`), uncontracted external/indirect calls refuse `E6052` in
   strict mode, unknown-trip loops allocating directly or via callees refuse
   `E6051`, indirect calls under `cpu_dram` refuse `E6050`, and host
   `step_max`/`stack_max` ceilings refuse `E6047`.
4. **Module SKU & provenance (`EX6b`):** `pragma Liquid_Sku(<profile>)` overrides
   `AUSTRAL_HW_MACHINE`, and the gate verdict and `<module>.verdict.axioms`
   ledger pin `name`, JSON `sha256`, and `provenance` for both machine and host
   profiles (including the bridge's compiled-in defaults `x86_64_h100_sxm` /
   `x86_64_host` and unreadable-env failure provenance).

No Vx dependency enters the runtime or bridge.

### 2.8 Critical Adaptation of `` `../blood/` `` (`EX7`) — Goals Comparison, Adopted Patterns, & Rejected Features

`` `../blood/` `` (`efcefabd`, MIT) is a self-hosted, pre-alpha (~3.6M LoC)
general-purpose systems language targeting native LLVM binaries and WebAssembly
with incremental query caching, algebraic effect injection, runtime contracts,
and a rich pure-Blood verification library (`pkg/verify/`). Because its goals
and threat model differ sharply from `australVM`, `` `../blood/` `` must be
filtered critically rather than copied wholesale:

| Dimension | `` `../blood/` `` (`efcefabd`, MIT) | `australVM` + `../unfer` + `../suzuri` | Adaptation Decision |
| :--- | :--- | :--- | :--- |
| **Primary goal** | Monolithic general-purpose systems language & batteries-included ecosystem (LLVM, UI, SQL, HTTP, fibers) | Small linear-typed module runtime (`U10b` <1 MB) + verified probability kernel + Android packaging | **Reject scope**; borrow targeted compiler/verification invariants only |
| **Memory & authority** | Pre-alpha ownership checker (known gaps per `` `../blood/.github/SECURITY.md` ``); ambient lexical `needs`/`provide` effects | Strict linear capabilities passed explicitly; disjoint guest bump arena vs host Rust heap | **Reject `needs`/`provide`**; keep explicit linear caps |
| **Verification model** | Runtime-checked `requires`/`ensures`; SMT-free local bounds-elision (`compiler/prove`); rich testing/model-checking library (`pkg/verify`) | Erased compile-time Liquid/Why3/`U-SMK` `decideGram`/LRAT/MM0 proofs; L3/L5 Non-Elision | **Adopt** emission-token, proof-taxonomy, vacuous-pass, & differential-testing patterns; **reject** runtime-only contracts & LFI bounds elision |
| **FFI & crypto trust** | `allow_ffi: true` grants full process privileges (non-sandboxed); unaudited `std.crypto`/`pkg/tls` | Host `cap-std` + `no_std` LFI `.avm` **v3** guest cells (`LFI-4002`/`4003`/`5001`); `rustls`+`ring` & FIPS 204 ML-DSA-65 | **Adopt** root-only `Grant { via }` & `allow_callbacks` manifest discipline; **reject** non-sandboxed `allow_ffi` & custom unaudited crypto |
| **Cache & env hygiene** | Single-owner framed/tagged 256-bit `CacheKey`, `Stage<R>`, `verdict_env_drift_tests.blood` | `LiquidWhy3` (`schema=liquid.decl-cache/2`), `umbrella/src/cache.rs` (`SCHEMA = 2`), env vars across OCaml/Rust/scripts | **Adopt (`EX7a`)**: framed/tagged keys & audited env-drift ratchet |
| **Incremental compilation** | Fine-grained pure `Stage<R>`/`Reads` queries, facet early cutoff, `StageId` (`PerStage`/`WholeImage`), `BLOOD_VERIFY=1\|dirty`, prebuilt `std-store`, external pruned cache, reaching-cone test skipping | Per-goal `LiquidWhy3` cache (`EX1`) + whole-bundle `umbrella/src/cache.rs`; `Compiler.empty_compiler` rebuilds `Pervasive` + `Memory` (incl. `HardwareBoundsGate`) every startup; `compile_multiple` & `cps_jit_swap_modules` recompile all modules on any 1-line edit | **Adopt (`EX8`)** phased around `.aui`/`.aum` & `.avm` v3 cell linking; **reject** premature multi-worker WAL/wave complexity & never skip admission/LFI/LRAT checks on cache hits |

#### Patterns Adopted from `` `../blood/` `` (Mapped to `EX7a`–`EX7d` & `EX8a`–`EX8e`)
1. **Single-owner framed/tagged 256-bit cache keys & env-drift ratchet (`EX7a`):**
   From `` `../blood/docs/invariants.md` `` (`CacheKey`, `compiler/drive_core/host.blood`,
   `verdict_env_drift_tests.blood`): raw `"\n"` concatenation and un-tagged
   `"absent"` sentinels allow subtle cross-field collisions, and untracked env
   vars silently diverge verdicts. `EX7a` upgrades `LiquidWhy3.declaration_cache_key`
   to length-framed, variant-tagged (`Some`/`None` both tagged) SHA-256/BLAKE3
   encoding (`schema=liquid.decl-cache/3`) matching `umbrella/src/cache.rs`, and
   collects every compilation/verification env var (`AUSTRAL_*`, `AVM_*`,
   `WHY3_*`, `UNFER_LOGOS_BIN`, `EGISON_CERTIFIED_REWRITES`) in one audited
   inventory checked by a drift test.
2. **Type-enforced emission token (`EX7b`):**
   From `` `../blood/compiler/prove/README.md` `` (`VerifiedUnit` minted solely by
   `verify_direct_unit`, zero `--no-prove` bypasses, zero `assume` ops): require
   an abstract `AdmittedModule.t` token at CPS lowering (`Compiler_cps`),
   minted exclusively after `CertifiedRewrite.check`, `LiquidWhy3.verify` (when
   required), `TotalityCheck`, `UltrafinitistGate`, and `HardwareBoundsGate.gate`
   + `LratBvCheck` succeed. This makes gate bypass structurally unrepresentable
   in OCaml, mirroring `prob_kernel::usmk::CertifiedGap`.
3. **Strict `Proof<A>` taxonomy, vacuous-pass reachability guards, mutation gates, & seeded/shrunk differential testing (`EX7c`):**
   From `` `../blood/pkg/verify/README.md` `` (`Proof<A>`, `ReachTracker.expect`,
   `verify.breaks`, `std.Tape` + `bt1_` replay tokens):
   - Explicitly distinguish **`Proved`** (unbounded/full obligation discharged),
     **`Bounded`** (e.g., `EX6` `Depth`-bounded contract or bounded search),
     **`Relaxed`** (`Liquid_Hw_Relaxed`), and **`Unknown`** (`[gap]`) in
     `<module>.verdict.axioms` and `verify-invariants` so a bounded or relaxed
     admission is never read as an unbounded proof.
   - Pre-register required refusal codes (`E6001`, `E6009`, `E6010`, `E6027`,
     `E6028`, `E6041`, `E6042`, `E6047`–`E6052`) as `expect`-style reachability
     assertions in the gate suites so deleted/dead checks cannot pass vacuously,
     and enforce fail-first mutant verdicts (any non-`Violated` outcome counts
     as `Survived` and fails).
   - Use Blood's `@budget` / `verify.compare` idea strictly as a **deterministic,
     seeded, shrinkable differential test oracle** comparing `EX6`
     `HardwareBoundsGate` static byte bounds against actual `cps_worker`/arena
     high-water marks — systematically catching wrap, saturation, and zero-trip
     edge cases of the class fixed manually in `EX6b`, **never** replacing static
     compile-time admission.
4. **Root-only transitive capability delegation chains & explicit callback allowlists (`EX7d`):**
   From `` `../blood/docs/blood-defaults.md` `` (`Grant { via: ["http", "tls"], caps: [...] }`,
   `allow_callbacks`): require root `avm-pkg` / `modhost` manifests to authorize
   every transitive delegation chain explicitly before a transitive `.avm` cell
   dependency can invoke host `cap-std` verbs (`au_cap_*`), and keep exported
   callback symbols explicitly allowlisted (reinforcing `LFI-4001` and Cedar
   `Call:<symbol>`).
5. **Diagnostic memory-poisoning switches (optional, `U24` lane):**
   `` `../blood/docs/blood-defaults.md` ``'s `BLOOD_RT_SCRUB` (`0xDD` poison)
   and `BLOOD_RT_GUARD` patterns can inform optional debug-only switches inside
   `umbrella_worker` / `avm-adapter-rt` (`U24` ASan/Miri lane), complementing L6
   `PROT_NONE` guard pages.
6. **Incremental compilation with `.aui` early cutoff, prebuilt prelude, `StageId`, & clean-room verification (`EX8`):**
   From `` `../blood/pkg/core/query.blood` `` (`Stage<R>` over `Reads`,
   `Presence::{Absent, Present(digest)}`, sticky `RunOnly(Gap)`),
   `` `../blood/compiler/drive_core/identity/stage_identity.blood` ``
   (`StageId::{PerStage, WholeImage}`, `StageUnknown`, `VerifyMode::{Remember, Verify, Dirty}`),
   and `` `../blood/docs/compiler-workflow.md` `` (`BLOOD_STD_STORE`, external
   pruned cache, reaching-cone test selection): split `australVM`'s compiler
   along its natural `.aui`/`.aum` boundary into content-addressed facets
   (`Interface` → `BodyCheck` → `Liquid` → `Mono` → `HwCert` → `Cps` → `CodeObj`),
   cache the `Pervasive`+`Memory` prelude, keep warm per-module state across
   `--jit-server` hot-swaps, and enforce `AUSTRAL_CACHE_VERIFY=full` clean-room
   recompute-and-compare in CI.

#### Features Explicitly Rejected from `` `../blood/` ``
- **Implicit lexical `needs { S }` / `provide { L }` service injection:**
  Breaks Austral's explicit linear-capability value-parameter discipline (no
  ambient authority).
- **Runtime-checked `requires`/`ensures` & SMT-free-only bounds elision:**
  Cannot substitute for compile-time erased `TRL-U`/`U-SMK`/`Tent2M`/LRAT proofs,
  and eliding bounds checks violates `plan_lfi.md` L3/L5 Non-Elision
  (`select_spectre_guard`/`csdb`).
- **Non-sandboxed `allow_ffi: true`, pre-alpha ownership gaps, & unaudited crypto/TLS:**
  Rejected in favor of strict linear types, `no_std` LFI `.avm` **v3** guest
  cells + host `cap-std` verbs, and audited `rustls`+`ring` + FIPS 204 ML-DSA-65.
- **Monolithic 3.6M-LoC scope (LLVM self-hosting, BIR VM `@derive`, structured fibers/`race`, in-repo UI/SQL/HTTP):**
  Violates `U10b` (<1 MB), Cranelift-free/GUI-free `safestos/pkg`, `fold`-only
  totality, and Suzuri's separate GPUI+RaTeX APK.
- **Unseeded `std.Map` default for untrusted keys:**
  Retain deterministic `BTreeMap` / keyed hashing across `avm-cas`,
  `avm-manifest`, and compiler maps.
- **Premature multi-worker WAL/wave scheduler & cache-bypassed admission:**
  Do not import Blood's 275k-byte speculative `wave.blood` scheduler or bespoke
  WAL before single-process facet caching is profiled; never let a cache hit
  skip `trust::verify_*`, ML-DSA-65, `lfi-verify` (`LFI-4003`), `load_with_bti`
  (`LFI-4002`), Cedar `Execute`/`Call:<symbol>`, or `LratBvCheck`; never share
  untrusted checkout caches or incrementally patched dev binaries.

#### 2.8b TCO, Implicit Drop Glue, Lexical Borrow Regions, & Proof-Certificate Audit (Fact-Checking External `anomalyco/blood` Comparison)

Verified directly against `australVM` and `` `../blood/` `` (`efcefabd`) on
2026-12-29:

- **`australVM` guaranteed TCO (shipped):** `safestos/cranelift/src/cps.rs`
  (`emit_return_call`, `self_tail_target` / `restart_block` + L2 fuel metering)
  achieves guaranteed tail jumps and bounded stack/arena use (`EX6` `stack_max`,
  L6 arena) because `lib/LinearityCheck.ml` enforces strict linear consumption
  and `lib/AbstractionPass.ml` confines borrows to closed lexical regions —
  leaving **zero implicit scope-exit drop glue** and **zero ambient teardown**
  before a tail jump.
- **Verified gap in `` `../blood/` `` (`efcefabd`):** Although Blood is
  **Zero-RC** and already ships `linear struct`/`linear enum` (`?Discard`),
  ordinary affine heap-owning types (`Vec`, `Box<T>`, `Map`, owned `str`) and
  stateful `provide` layers (`` `../blood/docs/guide/effects.md` ``) run implicit
  LIFO drops at scope exit, and `` `../blood/compiler/` `` currently emits **no
  `musttail` or Wasm `return_call`** (`0` occurrences). Any frontend targeting
  Austral CPS or guaranteed-TCO `.avm` v3 cells must therefore enforce explicit
  consumption / drop hoisting and closed lexical borrow regions before tail jumps.
- **Corrections to the external comparison note:**
  1. *Zero-RC & existing static verifier:* `` `../blood/` `` (`efcefabd`) uses
     **Zero-RC** ownership (not retain/RC drop-glue), already has
     `linear struct`/`linear enum` + `view T`/`mut` borrow checking
     (`compiler/own/`), and already ships a static BIR certificate-checking
     verifier (`compiler/prove/README.md`: `VerifiedUnit`, abstract
     interpretation, zero-search witness oracle) rather than relying solely on
     runtime `requires`/`ensures`.
  2. *Capabilities/effects are **not** "already aligned":* Blood's
     `needs`/`provide` is scoped ambient effect injection with LIFO teardown,
     which conflicts with Austral's explicit linear-capability value passing (no
     ambient authority) and introduces scope-exit teardown that blocks TCO.
  3. *AustralVM proof architecture:* AustralVM checks linearity statically in
     `lib/LinearityCheck.ml`, hardware bounds via DIMACS/RUP-LRAT
     (`lib/HardwareBoundsGate.ml` + `lib/LratBvCheck.ml`), and refinement VCs
     via out-of-process Why3/Alt-Ergo + `U-SMK` `GramDecide.ml`, exporting
     refinement/bridge ledgers (`refinement_ledger.mm0`,
     `kopperman_mehler.{mm0,mm1}`) to `mm0-rs`/`mm0-c` (not per-call MM0
     linearity proofs).

---

## 3. Present Implementation Ledger (`EX1`–`EX8`)

### `EX1` — Opaque Per-Obligation Proof Cache (`EX1b` done)
- **Artifacts:** `lib/liquid/LiquidWhy3.ml` (`AUSTRAL_LIQUID_CACHE`, `schema=liquid.decl-cache/2`), [`scripts/check-liquid-cache`](scripts/check-liquid-cache).
- **Behavior & verification:** `declaration_cache_key` computes per-goal SHA-256 keys (`Digestif`) over the goal's `.mlw` view (including theory/callee contracts), sorted `Compiler_plugin.get_module_pragmas ()` (including `Liquid_Profile`), `AUSTRAL_LIQUID_TRUSTED_EDGES` (`mm0/trusted_edges.json`), resolved `WHY3_CONFIG`, `certified_rewrites.egison`, `why3 --version`, and `alt-ergo --version`. Writes use `Filename.temp_file` + `Sys.rename`; only `Proved`/`Refused` verdicts are cached (never `Unknown`/`NoEngine`), and malformed entries recompute. `scripts/check-liquid-cache` passed on 2026-12-20 (1 hit unchanged; 7 prover calls across contract, `Liquid_Profile`, `trusted_edges.json`, `why3` version, `WHY3_CONFIG`, and `certified_rewrites.egison` invalidations; wired as `EX1:` in `verify-invariants`). Next framing upgrade: `EX7a`.

### `EX2` — Per-Build `<module>.verdict.axioms` Ledger (`EX2b` done)
- **Artifacts:** `lib/liquid/LiquidWhy3.ml` (`write_verdict_axioms`, `write_hardware_ledger`), [`scripts/check-trusted-edges`](scripts/check-trusted-edges) (`ledger`), Suzuri `crates/mathed_code_tree/src/formal_seam.rs` (`VerdictLedger`, `parse_verdict_ledger`, `resolve_verdict_ledger`, `verify_verdict_ledger`).
- **Behavior & verification:** Emits `schema = 1` ledgers listing only relied-on edges (`ul5.pass_emission`, plus `egison.certified_rewrites` when declared), writes `origin=proved` only for `Proved _`, emits `outcome = admitted` hardware-gate ledgers for contract-free modules (after `gate_hardware_bounds` in `lib/Compiler.ml`), records real `prover_version` in `liquid.ok`, and passes `scripts/check-trusted-edges ledger` (tampered edge refused, 2026-12-20). Suzuri parses `<module>.verdict.axioms` fail-closed beside notes and renders derived `\formal` blocks with zero Why3/Z3/CVC5 linkage (observed green 2026-12-20: 8 `formal_seam` tests, 2 `markdown_live_preview` tests, clippy clean). Next taxonomy upgrade: `EX7c`.

### `EX3` — Witness-Producing Fast Path + Small-Kernel Recheck
- **Artifacts:** `lib/liquid/GramDecide.ml`, [`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), `prob_kernel/src/{usmk,bvcert,lrat}.rs`.
- **Behavior & verification:** Finite `U-SMK` Gram witnesses and hardware-bound DIMACS/RUP LRAT certificates are re-checked by independent polynomial-time checkers (`GramDecide.ml`, `LratBvCheck.ml`, `mm0-c`), with zero raw JIT booleans injected into `LiquidWhy3` as axioms. Forgery controls live in `test/LiquidVCTest.ml` (`test_gram_witness_recheck_refuses_a_forgery`) and `test/lrat_bv_check/LratBvCheckTest.ml` (`test_a_tampered_cnf_is_rejected`). **`EX3b`:** add an in-compiler Cranelift witness-synthesis hook only if `U-SMK`/`Tent2M` host synthesis becomes a measured bottleneck.

### `EX4` — Certified Egison Rewrites & Signed `.avm` v3 Packaging (`EX4b` done)
- **Artifacts:** [`lib/CertifiedRewrite.ml`](lib/CertifiedRewrite.ml) (`E6041`/`E6042`), [`lib/liquid/LiquidCanon.ml`](lib/liquid/LiquidCanon.ml), `stdlib/egison/rules/certified_rewrites.egison`, [`scripts/egison-certified-rewrites`](scripts/egison-certified-rewrites), [`scripts/egison-cell`](scripts/egison-cell), [`scripts/mathed-rules-cell`](scripts/mathed-rules-cell), `test/certified_rewrite/`, `test/liquid_canon/`.
- **Behavior & verification:**
  - `certified_rewrites.egison` holds 5 `../unfer/logos iso --json`-certified rules: source rule `fock_not_found_literal` (`0 - 1` → `-1` in `examples/egison/FockOrderRunner.aum`) plus `scope: liquid` rules `tent2m_commutator_cancel` (`1 - 1` → `0`), `tent2m_fock_zero_minus_one` (`0 - 1` → `-1`), `tent2m_mehler_numerator` (`1 * 262144` → `262144`), and `tent2m_mehler_scale` (`117649 * 4` → `470596`).
  - `scripts/egison-certified-rewrites` verifies non-empty witnesses, checks the `egison.certified_rewrites` edge, rejects rules whose `site` omits the pragma or `lhs`, and applies parsed A1 expression tokens rather than raw substrings (`check` 5 rules & `selftest` 3 `[ok]` lines green 2026-12-20; `.github/workflows/build-and-test.yml` runs `EGISON_CERTIFIED_REWRITES=1 python3 scripts/egison-conformance`, 117 `ok` + 34 checksums). `LiquidCanon.ml` canonicalizes `LiquidConstraints` goal bodies before `LiquidWhy3` writes/keys `.mlw` (3 `LiquidCanonTest.ml`, 7 `CertifiedRewriteTest.ml`, 26 `LiquidVCTest.ml` OK; `scripts/egison-gen --check` exit 0).
  - `scripts/egison-cell all` (`make egison-cell`) builds signed `.avm` **v3** cells for all 17 generated `Egison.Rules.*` modules, enforces `lfi-verify` (`LFI-4003`), refuses tampered signatures, verifies `cps_worker --image` `x0` parity (`x0=217` for `MultisetHead`), exercises `ListPairs` `rewind` across two scans, checks unchanged `__sandbox_load`/`__sandbox_store` counts across `--egison-specialize`, and runs a tight `modhost` L6 `[limits] arena_bytes = 16384` control (`rewind` shape returns `result: 523742867`; un-rewound 4096-pass allocating loop hits `LFI-6001: arena exhausted`, exit 134).
  - `scripts/mathed-rules-cell` packages the five `mathed-replay` goldens (`MathedAdapter.renderChecksum` + `Core.allocateExact`) as a signed `.avm` **v3** cell for Suzuri (zero GHC/Typst; `14 __sandbox_load / 1 __sandbox_store`, `lfi-verify` admitted, tampered signature refused, `cps_worker --image` `x0=808828499` matching JIT, `scripts/mathed-replay` green).
- **Known note:** The tight `arena_bytes = 16384` `modhost` control is self-contained on `Egison.Core` because the multi-module hosted bundle currently trips an unrelated CPS verifier failure in `ListPairs.advanceRow`.

### `EX5` — Optional Out-of-Process `ANTT_CORE_BIN` & `x86-model` Seams (`EX5b` payloads done)
- **Artifacts:** [`scripts/check-ultrafinitist-usmk`](scripts/check-ultrafinitist-usmk) (distinct from `../unfer/scripts/check-ultrafinitist-usmk`), [`scripts/check-lfi-x86-diff`](scripts/check-lfi-x86-diff), `scripts/verify-invariants` (`4` `EX5:` checks).
- **Behavior & verification:** Both scripts enforce zero forbidden linkage (`antt-core`/`rattle`/`why3`/`z3`/`cvc5`) across `safestos/cranelift`, `safestos/adapter-rt` (incl. `Cargo.lock`), `safestos/pkg` (incl. `Cargo.lock`), `umbrella/Cargo.{toml,lock}`, optional `../suzuri/Cargo.lock`, and built bridge binaries (`ldd`). `check-ultrafinitist-usmk` replays the pinned `../timepiece/converted/mm0/kopperman_mehler.{mm0,mm1}` export via `mm0-rs compile` + `mm0-c` (with sha256 pins and tampered-export selftest), and `check-lfi-x86-diff` compares `X86_MODEL_FIXTURE` on `x86-run` against `X86_MODEL_CELL` in `cps_worker --image` (checking `x0=<value>` and status, with agreeing/drifted/missing-`x0` selftest controls). Observed 2026-12-20: both selftests passed; `kopperman_mehler` replay passed (`[ok]`); both probes exited `2` (`[gap]`) cleanly because `ANTT_CORE_BIN` and `X86_MODEL_RUN`/`X86_MODEL_CELL` are absent on this host. Observed 2026-12-30: with `../rattle` cloned, `x86-run` (`lake build` in `x86-model/x86-run`, 1052 jobs) and `antt` (`cargo build --release --bin antt`, 17m44s) are built; the ANTT probe ran (`output sha256=94877c48…`) and `check-lfi-x86-diff` agreed (`x0=42`, status 0) when `X86_MODEL_FIXTURE` is a 228-byte static ELF printing `x0=42` (built from `x86-user/examples/hello.S`) and `X86_MODEL_CELL` is the `render_image` JSON with `text=b82a000000c3` (both in `target/x86-diff/`); full gate 362 passed, 2 explained gaps, 0 failed.

### `EX6` — Hardware-Bound Program Guarantees (`EX6a` + `EX6b` core implemented)
- **Artifacts:** [`lib/HardwareBoundsGate.ml`](lib/HardwareBoundsGate.ml), `lib/CstUtil.ml`, `lib/liquid/LiquidWhy3.ml`, `lib/Compiler.ml`, `lib/CamlCompiler_rust_bridge.ml`, `lib/rust_bridge.c`, `safestos/cranelift/src/hardware_gate.rs`, [`test/CpsLoopLoweringTest.ml`](test/CpsLoopLoweringTest.ml).
- **Consolidated capabilities (all verified in `CpsLoopLoweringTest.exe`):**
  1. **Heap, constructor, & tile placements (`EX6a`/`EX6b`):** Charges `au_calloc`, `au_realloc` (arg 2), `Memory.allocateBuffer(n)`, record constructors (`max(fields * 8, 8)`), and union constructors (`(max_fields + 1) * 8`, fallback `16`) at every expression position (including `return` and module `constant` initializers) as `cpu_dram`/`host` placements (`E6009`/`E6010`). Parameter live ranges start at each declaration's own first step (fixing `Austral.Pervasive` gate startup inflation), and `case` pattern bindings remain live through their branch body (`last + 1`). Static register tiles (`RegTile`) skip charging **except** under `AVM_LFI_SANDBOX` / `--lfi-sandbox`, where `body_tiles` disables promotion so sandboxed tiles remain charged and refused in unknown loops.
  2. **Constants, saturation, & arithmetic safety:** Resolves module `constant` declarations, immutable local bindings (`var` reassignment drops constness; shadowing respected), and `Austral.Pervasive` `trappingAdd`/`trappingSubtract`/`trappingMultiply`/`trappingDivide` only (non-Pervasive lookalikes stay dynamic). Negative or overflowing allocation byte products and constant-loop totals saturate to `max_int` (`E6009`). `loop_iterations` uses `checked_sub64` (overflowing `hi - lo` becomes unknown → `E6009`/`E6051`). Cross-call fold sums and depth states use `int64` to prevent `max_int` wraparound hiding `E6049`.
  3. **Cross-call fold, loops, & zero-trip precision:** Folds per-function summaries bottom-up (`max` across sequential calls and sibling `if`/`case` branches; `+` across held bytes, `E6027`). Constant-bound `for` loops multiply allocations and call edges by inclusive trip count and raise every body call's held bytes to the loop end-of-body live total; unknown-trip loops (`while`, `while` conditions, non-constant `for`) refuse direct allocations and calls to allocating local callees (transitive fixed point) as `E6051`. Empty-range constant `for` loops (e.g., `1 to 0`, multiplier `0`) drop call edges (avoiding false `E6028`), skip allocating-callee/dynamic (`E6048`)/uncontracted (`E6052`)/indirect (`E6050`) scans, and preserve multiplier `0` across nested `while`/non-constant `for` loops.
  4. **Recursion & capacity contracts (`Liquid_Hw_Requires`):** `pragma Liquid_Hw_Requires(Function => "f", Bytes => "N" [, Depth => "D"] [, Allocation => "M"])` cuts allocating recursion cycles (`E6028` otherwise, including cycles whose members only call an allocating callee outside the cycle), checks `Bytes` against self-peak and held+callee reach (`E6049`, naming contracted terminal bounds in `E6027`), computes depth-`D` reach in $O(|G|^3 \log D)$ saturating max-plus binary exponentiation (depth `1000000000` resolves in milliseconds), charges bounded dynamic allocations at `M` in both placement plan (`E6010`) and fold (`E6049`), and rejects duplicate fields, conflicting bounds/depths/allocations, `Bytes < 0`, `Depth < 1`, or `Allocation < 1` as `E6001` in both parser and gate.
  5. **Strict/relaxed dynamic allocations, indirect calls, & external contracts:** Dynamic-size allocations refuse `E6048` by default and under `Liquid_Hw_Strict` (opt-out: `Liquid_Hw_Relaxed`; both together refuse `E6001`). Function-pointer calls (`MFptrCall`) refuse `E6050` under `cpu_dram` capacity and `E6052` under `Liquid_Hw_Strict` even when no `cpu_dram` space exists. Foreign (`Foreign_Import`), local concrete method, and imported function/method calls use declared `Liquid_Hw_Requires` contracts as fold summaries (matched by declaration name or `as` import nickname; local declarations shadow imported bare names; conflicting alias bounds refuse `E6001`; `Austral.Pervasive` built-ins skipped). Under `Liquid_Hw_Strict`, uncontracted foreign/imported/indirect calls refuse `E6052`.
  6. **SKU selection, host ceilings, & provenance:** `pragma Liquid_Sku(<profile>)` overrides `AUSTRAL_HW_MACHINE` (conflicts/unreadable refuse `E6001`); host `step_max`/`stack_max` ceilings refuse `E6047`. Bridge exports `hardware_default_machine_profile`/`hardware_default_host_profile` (`x86_64_h100_sxm`, `x86_64_host`) so default-profile builds run the full OCaml fold/`E6050`/`E6051`/host-ceiling checks and record name, JSON `sha256`, and provenance (including unreadable `AUSTRAL_HW_MACHINE`/`AUSTRAL_HW_HOST` errors).
- **Latest measured checks:** `CpsLoopLoweringTest.exe` **106/106 OK** (2026-12-25); `HwLanePragmaTest.exe` **9/9 OK**; `scripts/check-trusted-edges selftest` **26/26** refused, real file accepted. *(Note: later `EX6b` slices verified `lib/` via `CpsLoopLoweringTest.exe` without rebuilding `./austral`.)*
- **Remaining `EX6b` limits:** (1) No lexical scope-chain release inside the placement walk (the installed arena never frees, so sibling-`if` allocations over-approximate there while the cross-call fold joins them by `max`); (2) outside `Liquid_Hw_Strict`, uncontracted foreign/imported calls contribute `0` to the fold (matching Vx).

### `EX7` — `` `../blood/` ``-Inspired Hardening & Differential Verification (**Implemented**)

1. **`EX7a` — Length-Framed, Variant-Tagged Cache Keys & Audited Env-Drift Gate:**
   - *Files:* `lib/liquid/LiquidWhy3.ml`, `umbrella/src/cache.rs`, `scripts/verify-invariants`, new `test/env_drift/`.
   - *Design:* Upgrade `declaration_cache_key` to `schema=liquid.decl-cache/3` using length-prefixed, variant-tagged (`Some`/`None` both tagged) SHA-256/BLAKE3 fields (no raw `"\n"` concat or `"absent"` sentinel). Centralize every env var that affects compilation, lowering, caching, or verification (`AUSTRAL_*`, `AVM_*`, `WHY3_*`, `UNFER_LOGOS_BIN`, `EGISON_CERTIFIED_REWRITES`) into one table with a drift test mirroring `` `../blood/compiler/drive/test_run/verdict_env_drift_tests.blood` ``.
   - *Controls:* Two distinct field splits with identical raw concatenation hash differently; an unlisted env read in `lib/` fails the drift test non-zero.
2. **`EX7b` — Type-Enforced `AdmittedModule.t` Emission Token:**
   - *Files:* `lib/Compiler.ml`, `lib/Compiler_cps.ml`, `lib/HardwareBoundsGate.ml`, `lib/CertifiedRewrite.ml`, `lib/liquid/LiquidWhy3.ml`.
   - *Design:* Require an abstract `AdmittedModule.t` value (hidden constructor) at CPS emission, minted only after `CertifiedRewrite.check`, `LiquidWhy3.verify` (when required), `TotalityCheck`, `UltrafinitistGate`, and `HardwareBoundsGate.gate` + `LratBvCheck` succeed.
   - *Controls:* Compiling a caller that attempts to emit CPS without running a required gate fails OCaml typechecking.
3. **`EX7c` — Strict Verdict Taxonomy, Vacuous-Pass Guards, & Seeded/Shrunk `EX6` Differential Oracle:**
   - *Files:* `lib/liquid/LiquidWhy3.ml`, `scripts/check-trusted-edges`, `scripts/verify-invariants`, `test/hw_bounds_diff/`.
   - *Design:* Emit explicit `verdict_class = proved | bounded | relaxed | unknown` in `<module>.verdict.axioms` (`Depth`-bounded `EX6` contracts = `bounded`, `Liquid_Hw_Relaxed` = `relaxed`, `[gap]` = `unknown`); add `expect`-style reachability assertions guaranteeing every refusal code (`E6001`, `E6009`, `E6010`, `E6027`, `E6028`, `E6041`, `E6042`, `E6047`–`E6052`) fires at least once in CI with fail-first mutant scoring (`Survived` = fail); add a seeded, shrinkable generator comparing `EX6` static byte bounds against actual `cps_worker` arena high-water marks (replayable via a deterministic seed token, never replacing static compile-time admission).
   - *Controls:* A planted `EX6` under-charge mutant fails the differential oracle and prints its minimal seed; a deleted refusal test triggers a vacuous-pass failure. [`../suzuri/composer.md`](../suzuri/composer.md) consumes `verdict_class` in `formal_seam.rs` (`VerdictLedger`).
4. **`EX7d` — Root-Only Transitive Delegation Chains (`Grant { via }`) & Explicit Callback Allowlists:**
   - *Files:* `safestos/pkg/avm-manifest/`, `safestos/cranelift/src/auth.rs`, `safestos/cranelift/src/bin/modhost.rs`, `scripts/capstd-probe`.
   - *Design:* Require root manifests to declare explicit transitive delegation chains before a transitive `.avm` cell dependency can invoke host `cap-std` verbs (`au_cap_*`), and enforce explicit callback export allowlists alongside `LFI-4001` / Cedar `Call:<symbol>`.
   - *Controls:* A transitive dependency invoking `au_cap_read` or exporting an unlisted callback without an explicit root grant fails pre-load admission (`EPERM`). [`../suzuri/composer.md`](../suzuri/composer.md) enforces these allowlists on L10/L12 `.avm` v3 cells.

### `EX8` — Incremental Compilation Pipeline (Adapted from `` `../blood/` ``, **Implemented**)

Prior to `EX8`, `australVM` only cached individual Why3 goals (`EX1`) and
whole-bundle CPS artifacts (`umbrella/src/cache.rs`, invalidated whenever any
single file changes), rebuilding `Austral.Pervasive` and `Austral.Memory`
(including `HardwareBoundsGate`) from source in `Compiler.empty_compiler` and
re-lowering every module from `empty_env` on a one-line edit in both
`compile_multiple` and `cps_jit_swap_modules`. Austral's explicit `.aui`/`.aum`
split, absence of ambient macros/`provide`, deterministic `CpsGen`
serialization, and existing `avm-exec` `linker.rs` make phased incremental
compilation cleanly tractable; `EX8a`–`EX8e` are now implemented as follows:

1. **`EX8a` — Prebuilt `Pervasive` + `Memory` Prelude Snapshot & `StageId`:**
   - *Files:* `lib/Compiler.ml` (`empty_compiler`, `cps_jit_swap_modules`), new `lib/StageId.ml` & `lib/IncrementalCache.ml`, `lib/CliParser.ml` (`AUSTRAL_STD_STORE`).
   - *Design:* Hash compiler executable bytes (`StageId::WholeImage`, failing closed with `StageUnknown` if unreadable/zero — never a magic constant) plus active profile/flag posture (`EX7a`), and cache the checked `Env` + `HwCert` + `Cps` snapshot of `Austral.Pervasive` and `Austral.Memory` so cold startups and hot-swaps skip rebuilding stdlib from source.
   - *Controls:* Cold build with warm prelude produces byte-identical `Env`/CPS vs uncached build (`AUSTRAL_STD_STORE=0`); mutating compiler bytes or `Liquid_Sku`/host profile invalidates the prelude key.
2. **`EX8b` — Facet-Split Module Cache & `.aui` Early Cutoff:**
   - *Files:* `lib/Compiler.ml` (`prepare_module`, `compile_mod`, `compile_multiple`), `lib/IncrementalCache.ml`, `lib/HardwareBoundsGate.ml`, `lib/liquid/LiquidWhy3.ml`, `lib/Compiler_cps.ml`.
   - *Design:* Split per-module compilation into content-addressed facets keyed by framed/variant-tagged `CacheKey` (`EX7a`) with explicit `Presence::{Absent, Present(digest)}` observations and sticky `RunOnly(Gap)` non-persistence:
     - `Interface` (`.aui` → checked `Env` slice, exported signatures, Liquid contracts, `Liquid_Hw_Requires` bounds, exported generic bodies — **early cutoff boundary**).
     - `BodyCheck` (`.aum` → typed/linearity/totality/plugin-checked `typed_module`, keyed on `.aum` + observed upstream `Interface` digests + active pragmas/flags).
     - `Liquid` (`EX1` per-goal Why3 cache unified under `schema=liquid.decl-cache/3`).
     - `Mono` (per-module `mono_module`, keyed on `BodyCheck` + instantiated generic bodies actually referenced).
     - `HwCert` (`HardwareBoundsGate` placement plan + cross-call fold summary + DIMACS/LRAT + `LratBvCheck`, keyed on `Mono` + resolved machine/host profile SHA-256 + `Liquid_Hw_*` + `AVM_LFI_SANDBOX` + imported `Liquid_Hw_Requires` summaries).
     - `Cps` (per-module `CpsGen.function_def list` + typed exports + adapter descriptors + `Cps_audit` verdict, keyed on `Mono` + `AVM_LFI_SANDBOX` + `egison_specialize` + LFI audit policy).
   - *Controls:* Editing a private `.aum` body without changing its `.aui` or exported contracts triggers **0** downstream `BodyCheck`/`Liquid`/`HwCert`/`Cps` recomputations (measured hit counters); editing a callee's `Liquid_Hw_Requires` or `.aui` signature invalidates callers; an untracked read marks the product `RunOnly` and writes no cache entry.
3. **`EX8c` — Clean-Room Verification (`AUSTRAL_CACHE_VERIFY=full|dirty`), External Cache Root, & Pruning:**
   - *Files:* `lib/IncrementalCache.ml`, `lib/CliEngine.ml`, `scripts/verify-invariants`, `scripts/check-inc-cache`.
   - *Design:* Implement `VerifyMode::{Remember, Verify, Dirty}`: under `AUSTRAL_CACHE_VERIFY=full`, every cache hit recomputes from scratch and fails closed (`Conflict`) if any facet byte or verdict differs from the cached entry (wired as a CI soundness gate). Store mutable caches outside checkouts (`$XDG_CACHE_HOME/austral/cache`, `AUSTRAL_CACHE_DIR` absolute path without `..`), serialize writes with advisory locks + atomic temp-rename, add `austral cache prune --max-gb N` (with `--dry-run`), and never trust a cache directory committed inside an untrusted checkout.
   - *Controls:* A planted stale or corrupted facet triggers `Conflict` under `AUSTRAL_CACHE_VERIFY=full`; `cache prune --max-gb 0` empties safely and `--dry-run` mutates nothing.
4. **`EX8d` — Per-Module `CodeObj`/`.avm` v3 Cell Reuse & Warm Incremental `--jit-server` Hot-Swap:**
   - *Files:* `umbrella/src/cache.rs`, `umbrella/src/frontend.rs`, `lib/Compiler.ml` (`cps_jit_swap_modules`), `safestos/cranelift/src/cps.rs`, `safestos/pkg/avm-exec/src/linker.rs`.
   - *Design:* Key Cranelift-compiled per-module objects / `.avm` **v3** cells (`CodeObj` facet) by `Cps` digest + target triple + `AVM_LFI_BTI`/`AVM_LFI_PINNED_REG` + Cranelift `StageId`, linking unchanged cells via `avm-exec` `linker.rs` rather than recompiling the whole bundle when one module changes; keep warm per-module `Env`/`Interface`/`Cps` state across `--jit-server` hot-swaps instead of rebuilding from `empty_env`. **Admission invariant:** a `Cps`/`CodeObj` cache hit never skips `trust::verify_*`, ML-DSA-65 signer verification, `lfi-verify` (`LFI-4003`), `load_with_bti` (`LFI-4002`), Cedar `Execute`/`Call:<symbol>`, or `LratBvCheck`.
   - *Controls:* Modifying 1 of `N` modules re-lowers and re-compiles only that module (plus dependents if `.aui` changed) and links identical final behavior; a tampered cached cell still fails `lfi-verify` / ML-DSA-65 before execution.    `umbrella/src/cache.rs` splits the compiler's optional bundle manifest into per-module CPS and caches each module's `cps2cell` AVCE object under the module CPS digest + helper bytes + lowering posture; unchanged modules skip code generation, a cross-module call resolves against the merged cell's symdefs (its locally supplied import is dropped, while duplicate symbol names still fall back to the whole-bundle object), and the cell is still parsed, signed and verified on every run. `--emit-cell-dir <dir>` writes one signed `.avm` v3 cell per module plus a `cells.json` manifest (last module = owner, earlier modules = providers; each module's cross-module imports and relocations stay in its cell for `avm-exec` `linker.rs` to resolve against the provider cells, and module drv hashes bind to each module CPS chunk). The `emit_cell_dir_writes_per_module_cells_for_linker` test loads the emitted owner cell against its provider through `avm-pkg load --provider` when that binary is built, so the linker resolves the owner's relocation to the provider's mapped symbol (the structural assertions still hold where `avm-pkg` is absent). `cps_jit_swap_modules` keeps a warm in-process per-module prefix cache of checked `Env` + lowered CPS + module name keyed by stage, source, interface and import presences, so a second swap after a one-module edit prepares only that module (`swap_cache_stats` measures it). [`../suzuri/composer.md`](../suzuri/composer.md) reuses unchanged per-module `.avm` v3 cells across iterative Composer cell rebuilds.
5. **`EX8e` — Pure Test-Verdict Caching & Reaching-Cone Test Selection (Optional):**
   - *Files:* `test-programs/runner.py` / test drivers, `lib/IncrementalCache.ml`.
   - *Design:* Cache verdicts strictly for pure (`caps: []`, no host FS/net/clock/FFI) tests keyed by transitive cone digest + `StageId` + audited env vars (`AUSTRAL_NO_TEST_CACHE=1` disables; `AUSTRAL_CACHE_VERIFY=dirty` forces re-run of affected tests), and expose reaching-cone selection (`--list <symbol>`).
   - *Controls:* A pure test hits cache when its cone is unchanged and invalidates on any transitive dependency edit; impure/capability tests never enter the verdict cache.

---

## 4. Explicit Non-Goals

- No new Austral surface grammar (`{v: Int | ...}`, `FinInt<N>`, `decreases`) replacing pragma Liquid types and `fold` totality.
- No linking of Z3, CVC5, Why3, or `antt-core` into `safestos/cranelift`, `safestos/adapter-rt`, `safestos/pkg`, or `../suzuri`.
- No stripping `--lfi-sandbox` Spectre guards (`select_spectre_guard`/`csdb`) or `LFI-5001` audits on untrusted/hosted cells.
- No duplicate OCaml `DeltaNetGen.ml` backend, no reopening of frozen `PLAN_avm_pkg.md §12 M1–M3` loop-fixture work or `plan_lfi.md` L4 exotic-opcode work, and no modifications to paused Bend plans.
- No Vx dependency in the runtime/bridge and no fabricated hardware capacity: machine/host figures stay in provenance-tagged profiles, and compile-time capacity admission never becomes a runtime-only OOM check.
- No `` `../blood/` `` dependency, no implicit `needs`/`provide` ambient authority replacing Austral's explicit linear capabilities, no runtime-only contracts replacing compile-time proofs, no non-sandboxed `allow_ffi: true`, no monolithic LLVM/fiber/stdlib bloat, no skipping admission/LFI/LRAT verification on cache hits, no sharing untrusted checkout caches or incrementally patched dev binaries, and no speculative multi-worker WAL/wave complexity before single-process facet caching is profiled.
