# Adapted Verification, Proof-Caching & Cross-Plan Roadmap (`extended.md`)

**Status (2026-12-20): `EX1`–`EX6` landed; `EX1b`, `EX2b` (including Suzuri `\formal` wiring), `EX4b` (L6 fixed-arena control + Android `mathed-replay` `.avm` v3 cell + AST/`LiquidConstraints` Tent2M Fock/Mehler rules), `EX5b` (pinned `../timepiece` MM0 replay + `cps_worker` differential; the x86-model runner payload stays a gap here), `EX6a` (statically-sized heap allocations charged as working-set placements, E6009/E6010 refusals), and `EX6b` (module-declared `Liquid_Sku` profile + profile name/digest/provenance in the gate verdict and ledger; per-function cross-call fold with E6027/E6028; explicit host `step_max`/`stack_max` ceilings with E6047; opt-in `Liquid_Hw_Strict` dynamic-allocation refusal E6048; declared `Liquid_Hw_Requires` capacity contract as a recursion cut point with E6049, including an optional `Depth` for depth-parameterized bounds and an optional `Allocation` bound for dynamic-size allocations, with dynamic allocations detected and charged in every expression position; an allocation inside a constant-bound `for` loop charged once per iteration and one inside an unknown-trip loop (including a `while` condition) refused E6051; sibling branches joined by max in the capacity fold; bridge default profiles exposed and recorded in the verdict/ledger; function-pointer calls under a declared capacity profile refused E6050) implemented.**
This document adapts the original, out-of-context six-phase verification draft
into a grounded, mutually compatible architecture for `australVM`, `../unfer`,
and `../timepiece`. It aligns directly with
[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md),
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md), [`plan_lfi.md`](plan_lfi.md),
[`PLAN_egison.md`](PLAN_egison.md),
[`PLAN_liquid_types.md`](PLAN_liquid_types.md),
[`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md),
and [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md),
uses `` `../rattle/` `` (`` `rattle/` ``, `` `antt/` ``, `` `x86-model/` ``;
Apache-2.0, Copyright 2026 Anthropic PBC) and `` `../Vx/` `` (Apache-2.0 with
LLVM Exceptions, Copyright the Vx authors) strictly as **read-only architectural
references**, and leaves all Bend-language plans paused and untouched.

| Packet | Status (2026-12-20) | Shipped Artifacts | Verified Controls / Observed Gaps | Hardening Follow-Up (`EX1b`–`EX5b`) |
| :--- | :--- | :--- | :--- | :--- |
| **`EX1`** | **Implemented (`EX1b` done)** | `lib/liquid/LiquidWhy3.ml` (`AUSTRAL_LIQUID_CACHE`, `schema=liquid.decl-cache/2`), [`scripts/check-liquid-cache`](scripts/check-liquid-cache) | `check-liquid-cache` passed on 2026-12-20 (1 hit unchanged; 7 prover calls across contract, `Liquid_Profile`, `trusted_edges.json`, `why3` version, `WHY3_CONFIG`, and `certified_rewrites.egison` invalidations); per-obligation keys; SHA-256 via `Digestif`; unique temp names; wired in `scripts/verify-invariants` | Done: split per declaration (theory/callee contracts in each goal key), hash `WHY3_CONFIG` & `certified_rewrites.egison`, PID-unique `.tmp` + rename, SHA-256 |
| **`EX2`** | **Implemented (`EX2b` done)** | `lib/liquid/LiquidWhy3.ml` (`write_verdict_axioms`, `write_hardware_ledger`, `<module>.verdict.axioms`), [`scripts/check-trusted-edges`](scripts/check-trusted-edges) (`ledger`), Suzuri `mathed_code_tree/src/formal_seam.rs` (`VerdictLedger`, `parse_verdict_ledger`, `resolve_verdict_ledger`, `verify_verdict_ledger`) | Emitted ledger passes `check-trusted-edges`; tampered edge refused (`check-liquid-cache`, 2026-12-20); hardware-gate ledger emitted for a contract-free module and accepted by `ledger`; Suzuri ledger parser and derived-block render tests passed (8 `formal_seam` tests, 2 `markdown_live_preview` tests) | Done: relied edges only (`ul5.pass_emission`, plus `egison.certified_rewrites` when the pragma is declared), `origin=proved` only on `Proved _`, hardware-gate ledger for contract-free modules, `liquid.ok` real `prover_version`, `proof:` metadata resolves `<module>.verdict.axioms` beside the note and renders a derived `\formal` block with zero solver linkage |
| **`EX3`** | **Implemented (witness recheck)** | `lib/liquid/GramDecide.ml`, [`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), `prob_kernel/src/{usmk,bvcert,lrat}.rs` | Zero JIT booleans injected as SMT axioms; forgery controls recorded in `test/LiquidVCTest.ml` & `test/lrat_bv_check/LratBvCheckTest.ml` | **`EX3b`:** add in-compiler Cranelift witness-synthesis hook only if `U-SMK` / `Tent2M` host synthesis becomes a bottleneck |
| **`EX4`** | **Implemented (`E7` first slice)** | [`lib/CertifiedRewrite.ml`](lib/CertifiedRewrite.ml) (`E6041`/`E6042`), [`lib/liquid/LiquidCanon.ml`](lib/liquid/LiquidCanon.ml), `stdlib/egison/rules/certified_rewrites.egison`, [`scripts/egison-certified-rewrites`](scripts/egison-certified-rewrites), [`scripts/egison-cell`](scripts/egison-cell), `test/certified_rewrite/`, `test/liquid_canon/` | `egison-certified-rewrites check` & `selftest` passed on 2026-12-20 (`../unfer/logos iso --json`, `egison.certified_rewrites`, 5 rules); 7 compiler tests, 3 `liquid_canon` tests, `EGISON_CERTIFIED_REWRITES=1` 117 `ok` + 34 checksums, and 17-module `egison-cell all` (`x0=217`, `ListPairs` `rewind`, unchanged `__sandbox_load`/`__sandbox_store`) recorded in tree | **`EX4b` (done):** tight L6 fixed-arena `arena_bytes = 16384` `modhost` control (rewind completes; un-rewound loop hits `LFI-6001`); [`scripts/mathed-rules-cell`](scripts/mathed-rules-cell) signed `.avm` v3 cell (`lfi-verify` admitted, tampered refused, `cps_worker --image` `x0 = 808828499` matches JIT); AST matching in `scripts/egison-certified-rewrites apply` and `LiquidCanon` canonicalization of `LiquidConstraints` goals with certified `Tent2M` Fock/Mehler rules |
| **`EX5`** | **Implemented (`EX5b` payloads done)** | [`scripts/check-ultrafinitist-usmk`](scripts/check-ultrafinitist-usmk), [`scripts/check-lfi-x86-diff`](scripts/check-lfi-x86-diff), `scripts/verify-invariants` (`4` `EX5:` checks) | Both selftests passed on 2026-12-20 (including a tampered MM0 export and drifted/missing `x0` controls); the ultrafinitist probe replayed the pinned `../timepiece` `kopperman_mehler` export (`[ok]`), then exited `2` (`[gap]`) with `ANTT_CORE_BIN` absent; the x86 probe exited `2` (`[gap]`) with `X86_MODEL_RUN`/`X86_MODEL_CELL` absent | Done: naming comment vs `../unfer/scripts/check-ultrafinitist-usmk`; widened linkage scans (`adapter-rt`, `umbrella`, optional `../suzuri/Cargo.lock`, Why3/Z3/CVC5); pinned `../timepiece` `kopperman_mehler.{mm0,mm1}` digest replay through `mm0-rs`+`mm0-c`; `cps_worker --image` register/output (`x0`) + status differential pair |
| **`EX6`** | **Implemented (`EX6a` + `EX6b` slices)** | `lib/HardwareBoundsGate.ml` (heap-allocation placements, `Liquid_Sku` profile resolution, verdict provenance, cross-call/recursion fold, capacity-contract cut points, host ceilings, strict dynamic check), `lib/CstUtil.ml` (`Liquid_Sku`, `Liquid_Hw_Strict`, `Liquid_Hw_Requires` pragma parsing), `lib/liquid/LiquidWhy3.ml` (ledger profile fields), `lib/Compiler.ml`, `lib/CamlCompiler_rust_bridge.ml`, `lib/rust_bridge.c`, `safestos/cranelift/src/hardware_gate.rs`, `test/CpsLoopLoweringTest.ml` (`34` new cases), [`../Vx/`](../Vx/) read-only reference | `CpsLoopLoweringTest.exe`: 60/60 OK; a constant `allocateBuffer(4)` is charged `32` bytes; an oversized allocation is refused `E6009`; two live allocations over a 48-byte SKU (`cpu_dram`) are refused `E6010`; the fitting case is admitted under a 256-byte SKU; a module `Liquid_Sku` pragma overrides `AUSTRAL_HW_MACHINE`, pins the profile sha256 in the verdict, and conflicting/unreadable SKUs refuse `E6001`; an explicit host profile records its name, digest and provenance; a caller-held 32 bytes plus callee peak 32 is refused `E6027` along `caller -> callee` while sequential calls compose by max; allocating recursion is refused `E6028` (`'spin' calls itself`); `Liquid_Hw_Strict` refuses dynamic-size `allocateBuffer(n)` as `E6048` while the unstrict control is admitted; explicit host `step_max`/`stack_max` refuse the plan's `steps`/`depth` as `E6047`; `Liquid_Hw_Requires(Function => "countdown", Bytes => "32")` admits a recursive function whose allocation is not held across its call, composes as a cut point (`outer -> countdown` refused `E6027` when 48 held + 32 contract exceed 72), refuses a contract below the function's own peak as `E6049`, refuses a contract that ignores 32 held-across bytes as `E6049`, and refuses conflicting bounds as `E6001`; a depth-parameterized contract (`Depth => "2"`) admits growing recursion at its declared bound (each activation holds 32 bytes, depth 2 reaches 64), refuses a depth-3 contract over a 64-byte bound as `E6049` (reaches 96 bytes), and refuses conflicting depths as `E6001`; an optional `Allocation => "M"` bounds each dynamic-size allocation in that function, so `Liquid_Hw_Strict` admits the covered dynamic allocation while charging `M` against the contract (`Bytes => "32", Allocation => "64"` refuses `E6049` naming the 64-byte peak) and conflicting allocation bounds refuse `E6001`; a dynamic allocation in a non-binding position (`return allocateBuffer(n)`) is refused `E6048` under `Liquid_Hw_Strict` and charged by its `Allocation` bound (`Bytes => "32", Allocation => "64"` refuses `E6049` with `its own peak is 64 bytes`, `Bytes => "64", Allocation => "64"` admits); a statically-sized allocation in a non-binding position (`return allocateBuffer(4)`) is charged as an `allocation` placement (`32` bytes) and an oversized one refuses `E6009`; a function-pointer call under a declared capacity profile refuses `E6050` naming the caller and pointer instead of silently ignoring the unknown callee, while the no-capacity control is admitted; a `for` loop with constant bounds charges its allocation once per iteration (`for i from 0 to 3` charges `128` bytes and an oversized total refuses `E6009`), while an allocation in a `while` loop is refused `E6051` under a declared capacity and the no-capacity control is admitted; sibling `if` branches join by `max` in the capacity fold, so two branches that each allocate a bounded dynamic buffer are admitted under a 32-byte contract while two sequential allocations are refused `E6049` (peak 64 bytes); a build with no module SKU and no environment profile records the bridge's compiled-in default profiles (`x86_64_h100_sxm`, `x86_64_host`) with their sha256 digests in the verdict/ledger for both machine and host, and the default host's `step_max`/`stack_max` ceilings now apply too, while the OCaml-side fold and unknown-loop refusal still run only for an explicit machine profile (2026-12-20). `HwLanePragmaTest.exe` (real compiler path): 9/9 OK; `scripts/check-trusted-edges selftest`: 26/26 refused, real file accepted | `EX6b` remaining: lexical scope-chain peak summaries (blocked by the never-freeing arena), strict-by-default dynamic sizes, running the OCaml-side fold/E6050/E6051 against the bridge default machine profile |

---

## 1. Unified Cross-Plan Architecture (2026-12-20)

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
2. **Shipped baselines & hard stops across all six active plans:**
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
     first slice landed on 2026-12-20 (`lib/CertifiedRewrite.ml`,
     `scripts/egison-certified-rewrites`, `scripts/egison-cell`, `EX4b` AST
     and `LiquidConstraints` Tent2M/Fock/Mehler canonicalization).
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

| Original Draft Phase | Already Exists in Tree | Rejected / Unsafe Design | Implemented Direction (`EX1`–`EX5`) |
| :--- | :--- | :--- | :--- |
| **Phase 1:** Surface refinement syntax, `decreases`, `EraseGhost`, cache | `lib/liquid/`, `Liquid_Profile`, `Stages → Mtast` erasure, `fold`-only `Totality.ml` | `{v: Int \| ...}`, `FinInt<N>`, `requires`/`ensures`/`decreases`, `EraseGhost.ml` | **`EX1` + `EX2`:** `AUSTRAL_LIQUID_CACHE` (`` `../rattle/antt/` `` pattern + strict cache keying) & `<module>.verdict.axioms` |
| **Phase 2:** Linked Z3/CVC5, `UncheckedBounds`, `KoppermanSmt.ml` | LGPL-isolated Why3 subprocess (**N8**), `U-SMK` `decideGram` (`A1–A6`), `bvcert`/`LratBvCheck.ml` (**N9**) | Linking Z3 into bridge; stripping `--lfi-sandbox` `select_spectre_guard`; `QF_NRA` Kopperman solver | Keep Why3 subprocess + `U-SMK` + `LratBvCheck.ml`; enforce **L3/L5 Non-Elision Invariant** (`scripts/egison-cell`) |
| **Phase 3:** `ReflectEval.ml` Cranelift JIT → Z3 `true` axiom | `prob_kernel` witnesses, `LratBvCheck.ml`, `GramDecide.ml`, `mm0-c`, `nanoda` | Injecting unverified Cranelift JIT results directly as SMT axioms (**N8/N9** breach) | **`EX3`:** JIT/Rust kept strictly as untrusted **witness synthesis** + small-kernel verification |
| **Phase 4:** Rewrite `Egison.aum` + `@certified_rewrite` before SMT | [`PLAN_egison.md`](PLAN_egison.md) (`E0–E6` shipped `0.27x`, `stdlib/egison/`, `scripts/egison-gen`) | Duplicate `Egison.aum`; unverified pre-SMT rewrite rules | **`EX4` / `E7.1`–`E7.2`:** `pragma Certified_Rewrite` (`E6041`/`E6042`) via `logos iso` + `.avm` v3 cells (`scripts/egison-cell`) |
| **Phase 5:** Link `antt-core` into `safestos/cranelift` + `.olean` import | `mm0-rs`/`mm0-c` + `lean4mm0` + `nanoda` (`rfl`-only); `` `../rattle/` `` read-only ref | Linking `antt-core` into bridge/runtime (Rust 1.99 nightly, 9 GiB build, unmaintained research preview per `` `../rattle/rattle/docs/THREAT_MODEL.md` ``) | **`EX5`:** Keep `` `../rattle/` `` read-only reference; out-of-process `ANTT_CORE_BIN` & `x86-run` probes with no-linkage checks |
| **Phase 6:** New OCaml `DeltaNetGen.ml` | `../unfer/logos` CoreIR/DeltaNet (`austral2coreir`, `unf.rs`, `ted.rs`, `dnx-verify`, `UL7b`) | Duplicate `DeltaNetGen.ml` in OCaml | Keep `../unfer/logos` as sole DeltaNet engine (`UL7b.2b` + `§12 M4`, `M1–M3` frozen) |

### 2.1 Phase 1 Adaptation — Pragma Surface, `fold` Totality, & Opaque Verification Caching (`EX1`, `EX2`)
- **Preserved syntax & erasure:** AustralVM parses Liquid contracts via `pragma` strings (`lib/liquid/{LiquidParse,LiquidTypes,LiquidConstraints,LiquidWhy3,TotalityCheck,UltrafinitistGate}.ml`, [`PLAN_liquid_types.md`](PLAN_liquid_types.md)), carries `pragma Liquid_Profile(<lane> | Ultrafinitist)` through `Compiler_plugin.set_module_pragmas`, erases ghost/refinement metadata cleanly at `Stages → Mtast` (`test/LiquidErasureTest.ml`), and enforces termination via **`fold` over finite structure** (`lib/Totality.ml`, `TotalityCheck.ml` T1–T5). Introducing `{v: Int | ...}`, `FinInt<N>`, arbitrary `decreases` metrics, or `EraseGhost.ml` was rejected because it fragments the frontend and violates the 2026-12-06 `fold`-not-fuel/decreases decision.
- **Opaque-by-default caching (`EX1`) safely keyed:** Adopting `` `../rattle/antt/` ``'s opaque-by-default caching avoids re-proving unchanged modules in `lib/liquid/LiquidWhy3.ml`. Because `` `../rattle/rattle/docs/THREAT_MODEL.md` `` documents that stale AnTT caches and unkeyed axiom/library-order assumptions accept false proofs, `LiquidWhy3.declaration_cache_key` keys each obligation using `umbrella/src/cache.rs`-style schema versioning (`schema=liquid.decl-cache/2`) over that goal's `.mlw` view, sorted active pragmas (`Liquid_Profile`), `mm0/trusted_edges.json`, resolved `WHY3_CONFIG`, `certified_rewrites.egison`, and `why3`/`alt-ergo` versions — never sharing untrusted caches across builds.
- **Foreign-axiom ledgers (`EX2`):** Adopting Rattle's `NAME.verdict.axioms` reporting, `LiquidWhy3.write_verdict_axioms` emits `<module>.verdict.axioms` (`schema = 1`), cross-checked by [`scripts/check-trusted-edges`](scripts/check-trusted-edges) `ledger` against [`mm0/trusted_edges.json`](mm0/trusted_edges.json).

### 2.2 Phase 2 Adaptation — LGPL Subprocess Isolation, `U-SMK`, & L3/L5 Non-Elision
- **Never link SMT/Why3 solvers into the bridge (`N8`):** `safestos/cranelift`, `safestos/adapter-rt` (`U10b` <1 MB), and `safestos/pkg` remain strictly free of Why3 (LGPL) and Z3/CVC5 native linkage. Refinement VCs discharge strictly out-of-process through `why3 prove -P alt-ergo` (`LiquidWhy3.ml`), exact rational LDLᵀ (`lib/liquid/GramDecide.ml`, $O(m^3)$), and in-process RUP LRAT/BV verification ([`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), zero SMT solver trust per **N9**).
- **LFI L3/L5 Non-Elision Invariant (critical security fix):** Tagging proven array accesses as `UncheckedBounds` to emit raw Cranelift loads **directly violates** [`plan_lfi.md`](plan_lfi.md) L3 (`--lfi-sandbox` `__sandbox_load`/`__sandbox_store` + `select_spectre_guard`/`csdb`) and L5 (`audit_sandbox_addresses`, `LFI-5001`). Because speculative execution bypasses software-proven bounds, Liquid bounds proofs and `--egison-specialize` never strip LFI Spectre guards or arena address audits on untrusted/hosted cells (`scripts/egison-cell` explicitly verifies unchanged `__sandbox_load`/`__sandbox_store` counts).
- **Aligned with `U-SMK_{D,M,ρ,B}` instead of `KoppermanSmt.ml`:** Encoding an "infinite Kopperman limit" into `QF_LRA`/`QF_NRA` as a complete decision procedure contradicts [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) **N1** (`List`/`Int*Int` is $\Pi^0_1$-complete, hence refused by `UltrafinitistGate` `E6040`), **N2** (Gram/PSD checks use exact `decideGram`, not stalling `QF_NRA`), **N3** (no bare unenclosed floats), **N11** (only the `2M` `±1`-commutator `Tent2M` ladder is admitted), and **N12** (arbitrarily large CRT bridges remain in external Lean `../timepiece` while per-cell channels stay bounded).

### 2.3 Phase 3 Adaptation — Witness-Producing Fast Path (`EX3`), Never Raw JIT Axioms
- Injecting raw boolean results of Cranelift JIT execution (`ReflectEval.ml`) as `true` axioms into Z3/Why3 expands the TCB to include OCaml lowering + Cranelift JIT + host CPU + memory safety, breaching **N8/N9**.
- Instead, **`EX3`** keeps native witness generation strictly outside the proof TCB: concrete rational LDLᵀ factors `(L, d)`, DIMACS+RUP LRAT proofs, rational interval enclosures, and DeltaNet bijection witnesses `π` are checked by small independent checkers (`GramDecide.ml`, `LratBvCheck.ml`, `mm0-rs`/`mm0-c`, or `nanoda` pure-`rfl`) before any theorem is admitted.

### 2.4 Phase 4 Adaptation — Extend `PLAN_egison.md` (`EX4` / `E7`), Do Not Rewrite It
- [`PLAN_egison.md`](PLAN_egison.md) delivered `stdlib/egison/`, `scripts/egison-gen`, `scripts/egison-conformance`, `E1–E6` (`0.27x` vs Sweet Egison GHC `-O2`), `FockOrderRunner` (`6.7 µs`), `--egison-specialize` (`6.42 µs`), linear cursors admitted by `HardwareBoundsGate` (`UL4b`), and the 2026-12-19 v1 follow-ups. Writing a duplicate `Egison.aum` from scratch was rejected.
- **`EX4` / `PLAN_egison.md` `E7.1`–`E7.2`:** [`lib/CertifiedRewrite.ml`](lib/CertifiedRewrite.ml) enforces `pragma Certified_Rewrite(<rule>)` against [`stdlib/egison/`](stdlib/egison/README.md)'s `rules/certified_rewrites.egison` and [`mm0/trusted_edges.json`](mm0/trusted_edges.json) (`egison.certified_rewrites`); [`scripts/egison-certified-rewrites`](scripts/egison-certified-rewrites) certifies rules via `../unfer/logos iso --json` (non-empty witness required); [`scripts/egison-cell`](scripts/egison-cell) packages generated rule modules as signed `.avm` **v3** cells with borrow-threaded `rewind` and L3/L5 Spectre guard checks.

### 2.5 Phase 5 Adaptation — `` `../rattle/` `` Strictly Read-Only Reference + Out-of-Process Seams (`EX5`)
Grounded inspection of `` `../rattle/` `` (`3237c1496`, Apache-2.0, Copyright 2026 Anthropic PBC) establishes both what is valuable and why it must **never** be linked into `australVM`:
- **Measured constraints from `` `../rattle/README.md` `` & `` `../rattle/rattle/docs/THREAT_MODEL.md` ``:** Rattle and `antt/` are an **unmaintained, unaudited research preview** with documented soundness gaps (stale AnTT caches accepting false theorems, custom axioms with implicit/tactic/library-order dependence, unlinked libraries). Building `` `../rattle/antt/` `` requires Rust 1.99 nightly, ~15 min and 9 GiB RAM (full Rattle bootstrap: 4–6 h and 32 GiB RAM), links `mimalloc` + `num-bigint` + `libc`, and targets x86-64 Linux only.
- **No-Linkage Rule:** Linking `antt-core` into `safestos/cranelift`, `safestos/adapter-rt`, or `safestos/pkg` is **rejected** — it violates `U10b` (<1 MB adapter budget), conflicts with `scripts/mem-guard` (`CARGO_JOBS=1` on a 14.9 GiB host), and embeds unaudited nightly dependencies into runtime binaries.
- **Primary `../timepiece` bridge remains MM0/Nanoda:** Keep `mm0-rs`/`mm0-c` + `lean4mm0` + `nanoda` (`rfl`-only) + `UL7b` Why3→DeltaNet as the primary bridge.
- **Adopted from `` `../rattle/` `` (read-only architectural reference):**
  1. Opaque caching with strict cache-poisoning controls (`EX1`).
  2. Explicit `<module>.verdict.axioms` ledgers (`EX2`).
  3. Independent slow-kernel out-of-process recheck pattern (paralleling `mm0-c` + `LratBvCheck.ml`).
  4. Executable ISA semantics & hardware differential fuzzing from `` `../rattle/x86-model/` `` complementing [`scripts/lfi-aarch64-crosscheck`](scripts/lfi-aarch64-crosscheck) and [`mm0/isa.mm0`](mm0/isa.mm0) (`EX5` `scripts/check-lfi-x86-diff`).
  5. Strictly out-of-process `ANTT_CORE_BIN` seam (`EX5` `scripts/check-ultrafinitist-usmk`, same isolation pattern as `WHY3_CLI`/`mm0-c`/`dnx-verify`).

### 2.6 Phase 6 Adaptation — Reuse `../unfer/logos` CoreIR/Δ-Net Engine
- No duplicate `DeltaNetGen.ml` in OCaml is built. `../unfer/logos` already provides `austral2coreir`, `unf.rs`, `ted.rs`, `Confluence.lean`, `UL7b` `Ite`/`Match` agents, and `dnx-verify` ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) `§4.16` & `§12`). Remaining Δ-Net compiler work stays under `UL7b.2b` (direct Why3 `Mltree → CoreIR/DeltaNet` in `../why3`), while `PLAN_avm_pkg.md §12 M1–M3` stays **CLOSED / FROZEN** (`M4` built at 227 rows).

### 2.7 Hardware-Bound Program Guarantees (`EX6`) adapts `../Vx/`

[`../Vx/`](../Vx/) is a heterogeneous-systems language that makes hardware
topology, memory spaces and capacities part of the type system
(`Memory HBM { capacity: 80 GiB, ... }` in `fleet/*.vx`), and refuses at compile
time the programs whose placement does not fit: `E6003` for unreachable spaces,
`E6009` for a single allocation over capacity, `E6010` for a peak live working
set over capacity, `E6027` for the cross-call peak, `E6028` for an allocating
recursion cycle and `E6033` for an unindexed register array. The load-bearing
mechanism is documented in `docs/working_set_peak_implementation_plan.md` and
`docs/cross_call_capacity_implementation_plan.md`: capacities come from declared
SKU files with provenance, placement is lexical, release follows the block
structure, the check is a **peak** over live placements (a sum over-refuses),
and per-function summaries fold over the call graph (sequential calls compose by
`max`; bytes held across a call compose by `+`); recursion that allocates is
refused unless a capacity contract cuts it.

`australVM` already carries the same shapes in UL4b: declared
`fleet_profiles/*.json` machine/host profiles with provenance,
`prob_kernel::hwprofile` (`E6002`/`E6003`/`E6009`/`E6010`/`E6029`/`E6033`), a
`PlacementPlan` walk of the monomorphic AST (`lib/HardwareBoundsGate.ml`) and a
DIMACS/LRAT gate (`E6034`) that refuses emission. What `EX6` adds is the
missing **program boundary** part of the Vx model:

1. **Memory work is visible to the gate.** A heap allocation with a statically
   known byte size is a `cpu_dram` placement just like a local, so `E6009`
   refuses an allocation larger than the declared space and `E6010` refuses the
   peak live set of the placements that coexist. The first slice (`EX6a`) is
   done: `au_calloc($1, $2)` and allocator-monomorph calls
   (   `Memory.allocateBuffer(n)`) with constant sizes are charged at every
   expression position, not only when bound to a local (static tiles the
   lowering promotes to registers are not double-charged), and the real
   `HardwareBoundsGate.gate` refuses E6009/E6010 under a small declared SKU.
2. **Cross-call and recursion peaks (`EX6b`, done for OCaml-side checks).**
   Each function now exports its own peak and the bytes still resident at every
   call; the summaries fold bottom-up over the call graph (sequential calls
   compose by `max`, bytes held across a call compose by `+`), an allocating
   SCC refuses `E6028`, and a folded path over the declared `cpu_dram` capacity
   refuses `E6027` naming the path. `pragma Liquid_Hw_Requires(Function =>
   "f", Bytes => "N")` declares a capacity contract for a function: a group
   whose every member carries a contract is checked against its own peak, its
   callers compose against the declared bound, and a violated or contradicted
   contract refuses `E6049` (duplicate conflicting bounds refuse `E6001`). An
   optional `Depth => "D"` makes the contract depth-parameterized: the group
   may hold bytes across its recursive call, and `Bytes` is the peak reachable
   through at most `D` nested activations (checked by iteration from the
   statically measured per-function peaks). Lexical scope-chain release stays
   out of scope: the installed arena never returns memory (`au_free` is a no-op
   for arena memory), so allocations live to function end rather than
   under-approximating the arena. Under a declared capacity profile a call
   through a function pointer has an unknown target that the fold cannot bound,
   so it refuses `E6050` naming the caller and pointer instead of ignoring the
   callee; a module with no capacity profile is unaffected. A `for` loop with
   constant bounds multiplies the allocation charge by its inclusive trip count
   (the arena never frees), and an allocation in a loop whose trip count is not
   statically known refuses `E6051` when a capacity is declared or the module is
   strict. Sibling `if`/`case` branches in the capacity fold join their live
   bytes by `max` instead of adding both branches' allocations, matching the
   fact that only one branch runs.
3. **Dynamic sizes and host ceilings (`EX6b`, done for explicit profiles).**
   `pragma Liquid_Hw_Strict` refuses an allocation whose size is not a
   statically known constant (`E6048`) instead of leaving it uncharged, unless
   the allocation's function carries a `Liquid_Hw_Requires(..., Allocation =>
   "M")` bound: the summary then charges `M` against the function's working set
   and contract. Dynamic allocations are found at every expression position,
   so a returned or passed allocation is refused or charged too, not only a
   binding. The default remains conservative-but-uncharged for functions
   without such a bound.
   An explicit or bridge-default host profile's `step_max`/`stack_max` now
   refuse the gate's own plan `steps`/`depth` figures (`E6047`, an `australVM`
   extension code); a build with no explicit host profile records the bridge's
   default host profile name and digest in the verdict/ledger.
4. **The SKU is part of the module claim (`EX6b`, first slice done).**
   `AUSTRAL_HW_MACHINE`/`AUSTRAL_HW_HOST` still select profiles for an
   unannotated tree, and `pragma Liquid_Sku(<profile>)` now lets a module name
   its target SKU as a JSON path or JSON text. The pragma wins over
   `AUSTRAL_HW_MACHINE`, conflicting or unreadable SKUs refuse `E6001`, and the
   gate verdict and `<module>.verdict.axioms` ledger record the selected
   profile name, the sha256 of its JSON bytes, and its provenance (machine and
   host profiles; with no module SKU and no environment value, the bridge's
   compiled-in default machine and host profiles are recorded instead).

The non-goal is unchanged: no Vx dependency is added to the runtime or bridge;
Vx is a read-only reference for the model and its refusal discipline.

---

## 3. Present Implementation (`EX1`–`EX5`) & Hardening Follow-Ups (`EX1b`–`EX5b`)

Each packet below documents **what is implemented and verified today (2026-12-20)** alongside concrete **known limits and hardening follow-ups (`EX1b`–`EX5b`)**:

1. **`EX1` — Opaque Proof Cache (`lib/liquid/LiquidWhy3.ml`, [`scripts/check-liquid-cache`](scripts/check-liquid-cache)):**
   - *Implemented & verified:* Enabled when `AUSTRAL_LIQUID_CACHE` names a directory. `declaration_cache_key` computes `schema=liquid.decl-cache/2` per goal over that goal's `.mlw` view (including `theory`, so callee contracts are in the key), sorted `Compiler_plugin.get_module_pragmas ()` (including `Liquid_Profile`), `AUSTRAL_LIQUID_TRUSTED_EDGES` (`mm0/trusted_edges.json`) bytes, resolved `WHY3_CONFIG`, `certified_rewrites.egison` bytes, `why3 --version`, and `alt-ergo --version`; hashes are SHA-256 via `Digestif`. `verify` proves only the goals whose keys missed and stores `Proved`/`Refused` verdicts (never `Unknown` or `NoEngine`), recomputing malformed entries. Observed green on 2026-12-20 (`scripts/check-liquid-cache`): 1 prover call for initial build + cached rebuild, advancing to `2`..`7` prover calls across contract mutation, `Liquid_Profile(Emit)`, `trusted_edges.json` edit, `WHY3_CLI` version change, `WHY3_CONFIG` change, and `certified_rewrites.egison` change (`EX1:` in `verify-invariants`).
   - *Known limits & `EX1b` follow-up:*
     1. **Per-declaration keys (done):** `declaration_cache_key` is now per obligation (`schema=liquid.decl-cache/2`); its key text is the `.mlw` for that goal alone, including the theory (callee contracts), pragmas and versions. `verify` proves only the goals whose keys missed.
     2. **Auxiliary files hashed (done):** resolved `why3_config_path ()` (`WHY3_CONFIG` / `~/.why3.conf`) and `certified_rewrites.egison` bytes (`AUSTRALVM_CERTIFIED_REWRITES`) are fields in every key; `check-liquid-cache` measures both invalidations.
     3. **Write concurrency & hash strength (done):** cache writes go through `Filename.temp_file` in the cache directory then `Sys.rename`; `hex_digest` uses SHA-256 via `Digestif`.

2. **`EX2` — Per-Build `<module>.verdict.axioms` Ledger (`lib/liquid/LiquidWhy3.ml`, [`scripts/check-trusted-edges`](scripts/check-trusted-edges)):**
   - *Implemented & verified:* `write_verdict_axioms` writes `<module>.verdict.axioms` (`schema = 1`, `module`, `outcome`, `solver`, `prover`, `why3_version`, `prover_version`, `trusted_edges_digest`, `trusted_edges_count`, `profile`, `edge = <id> | <kind>`, and `axiom = liquid.contract.<name>.<kind> | origin=proved`). Observed green on 2026-12-20: `scripts/check-trusted-edges ledger` accepts the emitted ledger and rejects an undeclared edge substitution.
   - *Known limits & `EX2b` follow-up:*
     1. **Relied edges & outcome-sensitive axioms (done):** `write_verdict_axioms` lists only relied-on edges (`ul5.pass_emission`, plus `egison.certified_rewrites` when the module declares the pragma) and writes `origin=proved` axiom rows only for `Proved _` outcomes.
     2. **Contract-free ledger & sidecar (done):** `LiquidWhy3.write_hardware_ledger` (called after `gate_hardware_bounds` in `lib/Compiler.ml`) writes an `outcome = admitted` hardware-gate ledger for contract-free modules; `check-trusted-edges` accepts its fields and the real `prover_version`.
     3. **Suzuri `\formal` seam (done):** `crates/mathed_code_tree/src/formal_seam.rs` parses `<module>.verdict.axioms` fail-closed (`VerdictLedger`, unknown fields / wrong schema / unknown outcome refused; missing file is a no-op). `markdown_live_preview` resolves `proof:` metadata as a module name or `.verdict.axioms` path beside the note, shows a derived `\formal` block (`✓` for `proved`/`admitted`, `✗` otherwise), and keeps `SUZURI_LOGOS_BIN`/`logos unf` as the only external process seam. Zero Why3/Z3/CVC5 linkage. Observed green on 2026-12-20: `cargo test -p mathed_code_tree formal_seam --offline` (8 passed), `markdown_live_preview` focused tests (2 passed), and `./script/clippy -p mathed_code_tree -p markdown_live_preview` exit 0.

3. **`EX3` — Witness-Producing Fast Path + Small-Kernel Recheck (`lib/liquid/GramDecide.ml`, [`lib/LratBvCheck.ml`](lib/LratBvCheck.ml), `prob_kernel/src/{usmk,bvcert,lrat}.rs`):**
   - *Implemented & controls present:* Finite `U-SMK` Gram witnesses and hardware-bound DIMACS/RUP LRAT certificates run through independent polynomial-time checkers (`GramDecide.ml`, `LratBvCheck.ml`, `mm0-c`), with zero raw JIT booleans injected into `LiquidWhy3` as SMT axioms. Forgery controls exist in tree (`test/LiquidVCTest.ml` `test_gram_witness_recheck_refuses_a_forgery` and `test/lrat_bv_check/LratBvCheckTest.ml` `test_a_tampered_cnf_is_rejected`).
   - *Known limits & `EX3b` follow-up:* Certificate synthesis currently happens in Rust (`prob_kernel`) or OCaml (`GramDecide`), not via an in-compiler Cranelift JIT reflection pass; add Cranelift witness synthesis only when a real `U-SMK`/`Tent2M` certificate bottlenecks host synthesis, preserving the strict tampered-witness refusal rule.

4. **`EX4` — Certified Egison Rewrites & Signed `.avm` v3 Packaging ([`lib/CertifiedRewrite.ml`](lib/CertifiedRewrite.ml), `stdlib/egison/rules/certified_rewrites.egison`, [`scripts/egison-certified-rewrites`](scripts/egison-certified-rewrites), [`scripts/egison-cell`](scripts/egison-cell), `test/certified_rewrite/`):**
   - *Implemented & verified:* `lib/CertifiedRewrite.ml` refuses undeclared/unregistered `pragma Certified_Rewrite(<rule>)` (`E6041`) or unreadable registry/ledger (`E6042`) against the single committed `certified_rewrites.egison` + `egison.certified_rewrites` edge in `mm0/trusted_edges.json` (`test/certified_rewrite/` tests 7 cases through the real compiler). `scripts/egison-certified-rewrites` checks equivalence witnesses via `../unfer/logos iso --json` (exiting `2` `[gap]` if `logos` is absent). Observed green on 2026-12-20: `scripts/egison-certified-rewrites check` (`1 rule(s) certified, edge egison.certified_rewrites present`) and `selftest` (drifted RHS and undeclared rewrite refused). Recorded in tree: `examples/egison/FockOrderRunner.aum` declares the rule, `EGISON_CERTIFIED_REWRITES=1` conformance passes 117 `ok` cases and all 34 frozen checksums, and `scripts/egison-cell all` (`make egison-cell`) builds signed `.avm` **v3** cells for all 17 generated `Egison.Rules.*` modules, enforces `lfi-verify` (`LFI-4003`), refuses tampered signatures, matches `cps_worker --image` `x0` against CPS/JIT (`x0=217` for `MultisetHead`), exercises `ListPairs` `rewind` across two scans, and checks that `--egison-specialize` preserves `__sandbox_load`/`__sandbox_store` counts.
   - *Site check and push gate (done, merged 2026-12-20):* `scripts/egison-certified-rewrites check` now refuses a rule whose `site` no longer declares it and a rule whose `lhs` no longer appears there (`selftest` prints three `[ok]` lines); `.github/workflows/build-and-test.yml` builds `logos` and runs `EGISON_CERTIFIED_REWRITES=1 python3 scripts/egison-conformance` as its own step, so both modes agree on every push (`117 ok`, 0 `FAIL`, both exit 0).
   - *Known limits & `EX4b` follow-up:*
     1. **AST/`LiquidConstraints` Tent2M Fock/Mehler rules (done):** `certified_rewrites.egison` now holds the source rule `fock_not_found_literal` plus `scope: liquid` rules `tent2m_commutator_cancel` (`1 - 1` → `0`), `tent2m_fock_zero_minus_one` (`0 - 1` → `-1`), `tent2m_mehler_numerator` (`1 * 262144` → `262144`) and `tent2m_mehler_scale` (`117649 * 4` → `470596`); every rule is proved by `logos iso` (`5 rule(s) certified`). `scripts/egison-certified-rewrites apply` now matches parsed A1 expression tokens, not raw substrings, so comments, strings and larger literals are untouched. New `lib/liquid/LiquidCanon.ml` applies the module's admitted rules to `LiquidConstraints` goal bodies before `LiquidWhy3` writes or keys the `.mlw`, with no rewrite when no rule is declared. Observed green on 2026-12-20: `scripts/egison-certified-rewrites selftest` (3 `[ok]` lines), `check` (5 rules), `apply` rewrote the same 3 `0 - 1` sites in `FockOrderRunner.aum` to `-1`; `test/liquid_canon/LiquidCanonTest.ml` 3 tests OK (Fock/Mehler rewriting, comment/boundary safety, pragma-gated goal canonicalization); `test/certified_rewrite/CertifiedRewriteTest.ml` 7 tests OK; `test/LiquidVCTest.ml` 26 tests OK; `scripts/egison-gen --check` exit 0.
     2. **Tight L6 arena control for `egison-cell` (done):** `scripts/egison-cell` now adds a `modhost` control with `[limits] arena_bytes = 16384`: a fixed target re-scanned twice (rewind shape) completes with `result: 523742867`, while a 4096-pass loop allocating a new target each pass triggers `LFI-6001: arena exhausted` (exit 134). The control is self-contained on `Egison.Core` because the multi-module hosted bundle currently trips an unrelated CPS verifier failure in `ListPairs.advanceRow`.
     3. **Suzuri Android delivery (done):** [`scripts/mathed-rules-cell`](scripts/mathed-rules-cell) packages the five `mathed-replay` goldens with `MathedAdapter.renderChecksum` and `Core.allocateExact` as a signed `.avm` **v3** cell (zero GHC/Typst); observed green on 2026-12-20: bundled CPS keeps `14 __sandbox_load / 1 __sandbox_store`, `lfi-verify` admits, tampered signature refused, `cps_worker --image` returns `x0=808828499` matching the JIT reference. `scripts/mathed-replay` still replays all five goldens byte-for-byte.

5. **`EX5` — Optional Out-of-Process `ANTT_CORE_BIN` & `x86-model` Differential Seams ([`scripts/check-ultrafinitist-usmk`](scripts/check-ultrafinitist-usmk), [`scripts/check-lfi-x86-diff`](scripts/check-lfi-x86-diff)):**
   - *Implemented & verified:* Both scripts scan `safestos/cranelift`, `safestos/adapter-rt`, and `safestos/pkg` Cargo manifests/lockfiles (plus `ldd` on built bridge binaries in `check-ultrafinitist-usmk`) to forbid `antt-core`/`rattle`/`why3`/`z3`/`cvc5` linkage, and run out-of-process external probes only when `ANTT_CORE_BIN` or `X86_MODEL_RUN`+`X86_MODEL_FIXTURE` exist. Observed green on 2026-12-20: both selftests passed; both probes verified clean linkage and exited `2` (`[gap]`) cleanly because the external `` `../rattle/` `` binaries are not built here; wired as four `EX5:` lines in `scripts/verify-invariants`.
   - *Known limits & `EX5b` follow-up:*
     1. **Script naming disambiguation (done):** both scripts' headers state that `australVM/scripts/check-ultrafinitist-usmk` is solely the `EX5` `ANTT_CORE_BIN` no-linkage/subprocess probe — distinct from `../unfer/scripts/check-ultrafinitist-usmk` (the full `UL0`–`UL8` MM0/Rust/Why3/LRAT gate).
     2. **Broadened no-linkage scans (done):** both `check-ultrafinitist-usmk` and `check-lfi-x86-diff` scan `umbrella/Cargo.{toml,lock}`, `safestos/adapter-rt/Cargo.lock`, `safestos/pkg/Cargo.lock`, and optional `../suzuri/Cargo.lock` (the diff script also refuses Why3/Z3/CVC5).
     3. **Real theorem/ISA payloads (done; runner still a host gap):** `check-ultrafinitist-usmk` now replays the pinned `../timepiece/converted/mm0/kopperman_mehler.{mm0,mm1}` export via `mm0-rs compile` (no warnings) + `mm0-c` against the spec, with sha256 pins and a tampered-export selftest control; `check-lfi-x86-diff` now runs `X86_MODEL_FIXTURE` on the x86 model and `X86_MODEL_CELL` in `cps_worker --image` and requires the printed `x0=<value>` register/output and status to agree, with agreeing/drifted/missing-`x0` mock selftest controls. Observed green on 2026-12-20: both selftests pass; the probe replayed the pinned MM0 export (`[ok]`) and exited `2` for the still-absent `ANTT_CORE_BIN`/`X86_MODEL_RUN`, never a pass.

6. **`EX6` — Hardware-Bound Program Guarantees ([`lib/HardwareBoundsGate.ml`](lib/HardwareBoundsGate.ml), [`test/CpsLoopLoweringTest.ml`](test/CpsLoopLoweringTest.ml)):**
   - *Implemented (`EX6a`) & verified:* The monomorphic-AST placement walk now charges statically-sized heap allocations as `cpu_dram`/`host` placements: an `au_calloc($1, $2)` embed or an allocator-monomorph call (`Memory.allocateBuffer(n)`) whose byte size resolves to a positive constant becomes a placement over the function's live interval, while a buffer `RegTile` promotes to registers is not double-charged. Existing `prob_kernel::hwprofile` checks then refuse at compile time: `E6009` when an allocation exceeds the declared space capacity and `E6010` when the peak live set of coexisting placements (locals + allocations) exceeds it. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 30/30 OK, including `a constant allocation is a memory placement` (`bytes:32`), `an oversized allocation is refused at compile time` (`E6009`), `a peak live allocation set is refused at compile time` (`E6010` under a 48-byte fixture SKU) and `a bounded allocation is admitted under a tiny SKU` (256 bytes); `HwLanePragmaTest.exe` 9/9 OK through the real compiler gate (`make all` itself stopped at the pre-existing bridge freshness check because `capstd_mod.rs` is newer than the release `.so`, so `_build/default/bin/austral.exe` was restaged to `./austral` by rename for the test run).
   - *Implemented (`EX6b`, module SKU + ledger provenance) & verified:* `pragma Liquid_Sku(<profile>)` (JSON path or JSON text) selects the machine SKU for that module and wins over `AUSTRAL_HW_MACHINE`; conflicting SKUs or an unreadable/invalid profile refuse `E6001`. The selected machine profile and an explicit host profile carry `name`, JSON-byte `sha256`, and `provenance` in the gate verdict and in `<module>.verdict.axioms` (`machine_profile*`/`host_profile*` fields accepted by `scripts/check-trusted-edges` and Suzuri's `formal_seam`). Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 34/34 OK (including a module SKU overriding a larger environment SKU and refusing `E6009`, exact sha256/provenance checks, conflicting/unreadable SKUs refusing `E6001`); `HwLanePragmaTest.exe` 9/9 OK; `scripts/check-trusted-edges selftest` 26/26 refused, real file accepted.
   - *Implemented (`EX6b`, cross-call/recursion, host ceilings, strict dynamic sizes) & verified:* Per-function summaries now record `self_peak` and per-call-site live bytes; the OCaml gate folds them over the call graph and refuses an allocating cycle (`E6028`, naming the cycle) or a call path over the declared `cpu_dram` capacity (`E6027`, naming the path and held/callee peaks). Explicit host profile `step_max`/`stack_max` ceilings refuse the plan's `steps`/`depth` (`E6047`). `pragma Liquid_Hw_Strict` (marker pragma parsed in `lib/CstUtil.ml`) refuses allocations with a non-constant size/count (`E6048`). Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 39/39 OK (including `a cross-call peak is refused as E6027` along `caller -> callee`, `sequential calls compose by max`, `an allocating recursion is refused as E6028`, `strict mode refuses dynamic-size allocations`, and `host StepMax and StackMax refuse the walk and depth`);    `HwLanePragmaTest.exe` 9/9 OK. These checks are OCaml-side and only run when the relevant profile is explicit in the module pragma or environment; the bridge still validates/certifies the placement plan.
   - *Implemented (`EX6b`, declared capacity contracts) & verified:* `pragma Liquid_Hw_Requires(Function => "f", Bytes => "N")` declares a working-set bound for a function, parsed in `lib/CstUtil.ml` and checked in `lib/HardwareBoundsGate.ml` (`E6049` when the function's own peak exceeds the bound, when a call to an external callee reaches past it, when bytes held across a recursive call plus the callee contract exceed it, or when the bound exceeds the space capacity; conflicting bounds refuse `E6001`). A cyclic group whose members all carry a contract is admitted as a cut point, and callers compose with `held + contract`; a group missing a member's contract still refuses `E6028`. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 44/44 OK (including `a capacity contract cuts recursive admission`, `a capacity contract is a cut point for callers`, `a too-small capacity contract is refused as E6049`, `a capacity contract must hold across recursion`, and `conflicting capacity contracts are refused`); `HwLanePragmaTest.exe` 9/9 OK.
   - *Implemented (`EX6b`, depth-parameterized capacity contracts) & verified:* `pragma Liquid_Hw_Requires(Function => "f", Bytes => "N", Depth => "D")` adds an optional positive `Depth` to the contract. A group whose contracts share that depth may hold bytes across the recursive call: the gate iterates the measured `self_peak`/held-bytes summaries `D - 1` times and requires the reachable peak at depth `D` to stay within each member's `Bytes`, callers still compose against `Bytes`, and disagreeing `Depth` values in one group refuse `E6049`. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 47/47 OK (including `a depth-parameterized contract admits growing recursion` at `Bytes=64, Depth=2`, `a depth-parameterized contract checks the declared depth` refusing `Bytes=64, Depth=3` with `reaches 96 bytes`, and `conflicting capacity contract depths are refused` as `E6001`).
   - *Implemented (`EX6b`, bounded dynamic allocations) & verified:* `Liquid_Hw_Requires` takes an optional `Allocation => "M"` (non-negative bytes) for each function. The per-function summary charges each dynamic-size allocation in that function as `M` aligned to the profile granule, so the contract's `Bytes` check and the cross-call fold see the bound; under `Liquid_Hw_Strict` a dynamic allocation covered by such a contract is admitted instead of refused `E6048`. Conflicting allocation bounds for one function refuse `E6001`. Dynamic allocations are detected and charged at every expression position, not only in a binding: `return allocateBuffer(n)` is refused `E6048` under strict mode (control without strict is admitted) and an `Allocation => "64"` bound charges its summary (refused `E6049` with `its own peak is 64 bytes` under `Bytes => "32"`, admitted under `Bytes => "64"`). Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 53/53 OK (including `an allocation bound covers a dynamic shape` admitted under `Bytes=64, Allocation=64`, `an allocation bound is checked against the contract` refusing `Bytes=32, Allocation=64` with `its own peak is 64 bytes`, `conflicting allocation bounds are refused` as `E6001`, `strict mode refuses an unbound dynamic allocation` refusing `E6048`, and `an allocation bound charges an unbound dynamic allocation` refusing `E6049` then admitting under `Bytes=64, Allocation=64`).
   - *Implemented (`EX6b`, non-binding static allocations) & verified:* the module-wide placement walk now charges a statically-sized allocation at every expression position, not only when bound to a local: `return allocateBuffer(4)` records an `allocation` placement of 32 bytes and an oversized returned allocation refuses `E6009`, while a binding still charges under `alloc <name>` and a static tile is still skipped. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 54/54 OK (including `a non-binding static allocation is charged`).
   - *Implemented (`EX6b`, unknown indirect callees) & verified:* the walk records every `MFptrCall` with its caller, and `precheck_refusals` refuses a module with a function-pointer call under a declared `cpu_dram` capacity profile as `E6050` (naming the caller and pointer variable, and the capacity) instead of silently dropping the unknown callee from the fold; the fold is skipped in that case. A module with no capacity profile is admitted as before. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 51/51 OK (`an indirect call is refused under capacity` refuses with `codes=E6050` and `'indirect' calls through function pointer 'fptr'`, and its no-capacity control is admitted).
   - *Implemented (`EX6b`, bridge default profiles) & verified:* the bridge exports `hardware_default_machine_profile`/`hardware_default_host_profile` (C ABI, raw JSON of `H100_PROFILE_JSON`/`HOST_PROFILE_JSON`), exposed to OCaml through `lib/rust_bridge.c` and `lib/CamlCompiler_rust_bridge.ml`. When no `Liquid_Sku` and no `AUSTRAL_HW_MACHINE`/`AUSTRAL_HW_HOST` value is set, the verdict records the default machine and host profile names, sha256 digests and provenance, so a defaulted build no longer leaves profile provenance blank in the ledger; the default host's `step_max`/`stack_max` ceilings are checked. The OCaml-side fold, E6047 from an explicit host, E6050 and E6051 still key off an explicit profile, so no-profile modules keep their previous admission behaviour beyond the bridge's own default-profile gate. Observed green on 2026-12-20: bridge rebuilt (`make bridge`, exit 0; release build 21m43s at one job, memory-guarded), `CpsLoopLoweringTest.exe` 58/58 OK (including `a default profile is recorded`), `HwLanePragmaTest.exe` 9/9 OK.
  - *Implemented (`EX6b`, sibling-branch join) & verified:* the cross-call capacity fold joins `if`/`case` branches (and `if` expressions) by `max` instead of adding both branches' allocations: two branches that each allocate a bounded dynamic buffer peak at one buffer and are admitted under a 32-byte contract, while two sequential allocations in one branch still refuse `E6049` with `its own peak is 64 bytes`. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 57/57 OK (including `sibling branches compose by max`).
  - *Implemented (`EX6b`, loop allocations) & verified:* the placement walk and the cross-call capacity fold resolve constant `for` loop bounds through the frontend's literal temporaries and multiply each allocation's charge by the inclusive trip count (`for i from 0 to 3` runs four times, so `allocateBuffer(4)` charges `128` bytes); an allocation inside a `while` loop or a non-constant `for` has no compile-time bound and refuses `E6051` under a declared capacity profile or `Liquid_Hw_Strict`, naming the function and site, while the no-capacity control is still admitted; a non-constant `for` loop with an allocation is refused `E6051` the same way (with its own no-capacity control admitted); a `while` condition that allocates is inside the unknown-trip loop too, so it refuses `E6051` under a declared capacity rather than being charged once, and is caught by the same scanner. Observed green on 2026-12-20: `CpsLoopLoweringTest.exe` 60/60 OK (including `a constant loop allocation is charged per iteration`, `an allocation in an unknown loop is refused`, `an allocation in a non-constant for loop is refused` and `an allocation in a while condition is refused`).
  - *Known limits & remaining `EX6b` follow-ups:* (1) dynamic-size allocations remain uncharged unless the module declares `Liquid_Hw_Strict` or the function carries an `Allocation` bound; (2) the module-wide placement walk still has no lexical scope-chain release (allocations live to function end because the installed arena never frees; sibling-if allocations over-approximate there, while the cross-call capacity fold joins them by `max`), and external/foreign calls with no local summary still contribute nothing to the fold (matching Vx's unknown-extern behaviour), while function-pointer calls under a capacity profile refuse `E6050`; (3) the OCaml-side fold, E6050 and E6051 still run only when a module `Liquid_Sku` or environment machine profile is explicit; the bridge's default machine profile is recorded and enforced by the bridge's own placement gate, not by those OCaml passes; (4) an unreadable explicit environment value leaves provenance blank in the verdict, though the bridge then refuses the build anyway.

---

## 4. Explicit Non-Goals

- No new Austral surface grammar (`{v: Int | ...}`, `FinInt<N>`, `decreases`) replacing pragma Liquid types and `fold` totality.
- No linking of Z3, CVC5, Why3, or `antt-core` into `safestos/cranelift`, `safestos/adapter-rt`, `safestos/pkg`, or `../suzuri`.
- No stripping `--lfi-sandbox` Spectre guards (`select_spectre_guard`/`csdb`) or `LFI-5001` audits on untrusted/hosted cells.
- No duplicate OCaml `DeltaNetGen.ml` backend, no reopening of frozen `PLAN_avm_pkg.md §12 M1–M3` loop-fixture work or `plan_lfi.md` L4 exotic-opcode work, and no modifications to paused Bend plans.
- No Vx dependency in the runtime/bridge and no fabricated hardware capacity: machine/host figures stay in provenance-tagged profiles, and compile-time capacity admission never becomes a runtime-only OOM check.
