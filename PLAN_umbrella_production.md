# Umbrella / Rust Interop & Capability Runtime: Unified Production Plan

**Status: in progress, 2026-12-29.** This document merges
[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) and
[`PLAN_valen.md`](PLAN_valen.md) into one authoritative plan for AustralVM's
Rust interop, adapter runtime, capability enforcement, and Umbrella
orchestrator, and reconciles all shared seams with
[`PLAN_distributed_security.md`](PLAN_distributed_security.md),
[`PLAN_gpu_kernels.md`](PLAN_gpu_kernels.md),
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md),
[`plan_lfi.md`](plan_lfi.md),
[`plan_js.md`](plan_js.md),
[`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md),
[`../suzuri/composer.md`](../suzuri/composer.md),
[`docs/spectrum_plan.md`](docs/spectrum_plan.md),
[`PLAN_egison.md`](PLAN_egison.md), [`extended.md`](extended.md), and
[`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md).

- **Foundation shipped (`PLAN_valen.md` P0–P3):** P1 group borrowing
  (`lib/AbstractionPass.ml`, `test-programs/suites/018-group-borrow`), P2
  `extern rust` Tier 1 (`RS_FFI_SYMBOLS`, `test-programs/suites/019-extern-rust`),
  and P3 `umbrella/` orchestrator (`umbrella/`).
- **Umbrella cards (`U00`–`U24`):** `U00`–`U24` (plus remediation cards
  `U00b`, `U06b`, `U10b`) all have measured implementations recorded in
  [the execution record](docs/umbrella/EXECUTION.md) and §8 below: `U10b`
  (`safestos/adapter-rt`, 559 KB / 0.23 s), `U00b`, `U06b`, `U15` (UR17), `U21`
  (`TextAdapter` + `ordinary_library`), `U22` (`cap_fs` + real `rust_kv`),
  `U23` (`umbrella_worker`, `implemented with gaps`), and `U24` (8 fixed-seed
  corpora, 10/10 mutation controls, Miri/ASan nightly lane, and 10
  coverage-guided `fuzz/` targets with minimized corpora; `passed within
  stated profile`).
- **U25 (`implemented with gaps`, started 2026-12-04):** `scripts/check-lockfiles`
  (re-locking `umbrella/Cargo.lock` and `fuzz/Cargo.lock` after the Cranelift
  0.131 → 0.138 bump, wired into `verify-invariants`) and `umbrella doctor`
  (`umbrella/src/doctor.rs`, now with the descriptor/runtime ABI comparison)
  and the `PKG07` strict build policy (`--deny-build-overrides`) have landed,
  as have provider sha256/`DT_NEEDED` identity (with immutable, content-addressed
  staging before mapping), stale-on-disk artifact detection in `doctor`, a
  relocatable install prefix (`scripts/install-umbrella`), and the item 3
  `RUSTFLAGS`/`LD_PRELOAD` tampering tests. The signed bundle claim envelope
  (`avm-manifest` ML-DSA-65), the cross-tool `avm-pkg claim verify` package
  check, normalized bundle identity, and `doctor`'s ML-DSA-65 verification of
  a staged `.avm` cell's trailer against staged signer keys landed on
  2026-12-15/16. The `.avm` cell is now built and signed inside umbrella
  (`--emit-cell`, 2026-12-16) through the shared `avm-manifest` cell builder;
  a path-anchored trust store (`share/umbrella/trust/store`, binding each key
  to `cells/<name>.avm`) replaced loose staged key files on 2026-12-16.
- **Shared seams shipped:** Distributed D08/D09/D17/D18 (`umbrella/src/{project,trust,frontend,main}.rs`,
  `umbrella/modules/{distributed_io,DistributedRequest.aum}`,
  `umbrella/tests/{distributed_request,distributed_tls}.rs`) and GPU G14
  (`umbrella/modules/GpuService.aum`).
- **Owner scope simplification (2026-12-04):**
  - **No general umbrella compiler is needed.** Shipped `umbrella/` work
    (`U00`–`U25` partial) stays verified for existing `trusted-native` host
    adapters, while general cross-language compiler expansion (`U32` type
    oracle/direct import, `U31` async host integration, arbitrary Rust
    methods/`Drop`/generics/compiler-emitted callbacks, and building a general
    untrusted-Cargo/arbitrary-cdylib sandbox in `U26`) is **descoped**.
  - **In Rust, `cap-std` is sufficient on the host/provider side**
    (`safestos/cranelift/src/capstd_mod.rs`, `--features capstd`, `InstanceCaps`,
    and `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)`), simplifying
    `U19`/`U20` instead of expanding bespoke POSIX/FS/net layers.
  - **Portable / untrusted Rust interop uses LFI-sandboxed Rust modules linked
    through AustralVM (analogous to WASM/WASI):** per the 2026-12-08
    `scripts/capstd-probe` measurement (a `cap-std 3.4.6` staticlib linked via
    `ld -r` pulls 24.7 MiB, 4,633 functions, 178 undefined libc symbols, 18 TLS
    symbols, 1,572 GOT relocs, 971 writable sections, and `std` syscalls refused
    by `verify_cell`), **`cap-std` stays on the host side** (like `wasmtime-wasi`)
    while untrusted LFI Rust guest objects compile without libc/`std` staticlib
    (`no_std` flat `ET_REL` → `avce-from-object` → signed `.avm` **v3** cells,
    measured green on `aarch64` and `x86_64` CI), verified at load
    ([`plan_lfi.md`](plan_lfi.md) `lfi-verify` `LFI-4003` + `avm-exec`
    `load_with_bti` `LFI-4002`), and linked in `cps_worker --image` (opt-in
    `--os-sandbox` landed 2026-12-19) calling the full host `cap-std`
    capability-verb table (`au_cap_read`/`write`/`list`/`stat`/`delete`/
    `rename`/`au_cap_net_*` + mTLS flags, landed 2026-12-18) — complemented by
    [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) §12 (`scripts/llm-translate` +
    `../unfer/logos` Rust→CoreIR/CPS, M1–M3 **CLOSED / FROZEN at 225 selftest
    rows**, 2026-12-19) for pure Rust compute.
- **Remaining work:** Finishing **U25** (`safestos/pkg` lock check measured
  4/4 `[pass]` on a warm registry 2026-12-19, still `[gap]` on hosts without
  one; `D24` payload-digest-to-artifact binding, signer binding, field-shape
  gate, and mutation matrix all landed 2026-12-19), **U26** optional VM/hypervisor
  wrapping (all host `cap-std` verbs, mTLS client identity, `cps_worker
  --os-sandbox`, and `umbrella_worker --os-sandbox` landed 2026-12-18/19; the
  `--vm-sandbox` extension point landed 2026-12-19 for `cps_worker` and
  2026-12-20 for `umbrella_worker`, with no VMM launcher shipped here),
  completing **U27** (second-host `x86_64`/
  `aarch64` matrix), and completing **U28–U30** (`U28` PR census/`abi`/`e2e`
  landed, `package` and `isolated`/`ISO01` populated, and the scheduled nightly
  seven-lane step (including `isolated`) passed on the hosted x86_64 leg in run
  `50525446713` (observed 2026-12-20); `U29` `TROUBLESHOOTING.md`
  + `ABI_COMPAT.md` + stage transcripts landed; `U30` `scripts/umbrella-budget`
  + `umbrella-release-gate --package` + `PKG05` landed, final release sign-off
  open). **U31** and **U32** are descoped.
  *(Note the cross-plan hard stop rules in §7.2: `PLAN_avm_pkg.md` §12 M1–M3
  is frozen at 225 rows and `plan_lfi.md` L4 exotic ARMv8.5–v9.4 opcode
  decoding is frozen at 211 selftest cases.)*
- **Explicit non-claim:** **Not production-ready.** U25 `safestos/pkg` lock
  coverage on hosts without a warm registry, U26 a shipped VM launcher (the
  `--vm-sandbox` extension point is landed for both workers, but no VMM
  launcher ships in this tree; the opt-in OS sandbox keeps an empty network
  namespace unless a network endpoint is granted and needs unprivileged user
  namespaces), U27 (two-host execution), U28
  (scheduled `isolated` run on the aarch64 runner), U29 (second-host
  transcripts), and U30 (final
  release sign-off) have not been completed. U24's acceptance is met within
  its stated profile (fixed-seed corpora, bounded coverage-guided `fuzz/`
  smoke runs with minimized seed corpora verified on runner `46927308306`,
  10/10 mutation controls, and covered pure-Rust Miri/ASan targets, with
  `std`/Cranelift/JIT/`supervised` outside Miri/ASan).
- **Paused work (Bend integration):** Per owner decision (2026-11-27), all
  Bend-language integration plans remain **paused** and excluded from this plan
  (§1.2). Only the purely Rust-side compiler-oracle design is absorbed into
  optional card `U32`, while `../rust` remains strictly a read-only reference.

Companion deliverables: [source review](docs/UMBRELLA_PRODUCTION_REVIEW.md),
[test matrix](docs/umbrella/TEST_MATRIX.md), and
[execution ledger](docs/umbrella/EXECUTION.md).

---

## 1. Production scope, plan consolidation & paused work

The product is a lightweight Austral CPS/Cranelift compiler plus a focused
`umbrella` host orchestrator for existing `trusted-native` Rust adapters, paired
with **LFI-sandboxed Rust+`cap-std` modules linked through AustralVM**
(analogous to WASM/WASI) for portable/untrusted Rust code. **No general
umbrella compiler is needed** (owner decision 2026-12-04): `cap-std` in Rust
suffices for capability coupling, and arbitrary Rust layouts, macros, lifetimes,
trait objects, compiler-synthesized generics/methods/`Drop`, or arbitrary
untrusted native binaries are outside target scope.

| Area | Current implementation (measured 2026-12-18) | Production target |
|---|---|---|
| Build | `cargo.rs` selects exact package/target cdylib via `cargo metadata` + JSON stream (`build-finished`, `cdylib`, ELF arch validated in `U06b`); `process::run` bounded (8 MiB capture cap, 1 s pipe-drain grace); adapter builds use `Staging`; `--locked`/`--offline`/features/profile/target-dir CLI flags; JSON project schema (`schema: 1`, `deny_unknown_fields`); `scripts/check-lockfiles` guards all 4 locks (`umbrella`, `fuzz`, `adapter-rt`, `pkg`) around Cranelift 0.138 (`U25`); `--deny-build-overrides` refuses `RUSTFLAGS`/`RUSTC`/`CARGO_BUILD_TARGET` and `.cargo/config{,.toml}` before cargo (`PKG07`); the selected artifact's sha256 and `DT_NEEDED` names are read and reported, and the pinned copy is mapped through a held descriptor (`U25`); the generated adapter's path-based `DT_NEEDED` binding is checked against that held inode before the build and after the mapping (`U25`) | Explicit locked/offline build with bounded child supervision, `build-finished` + target/ELF checks, strict wrapper/config policy, and staged build/check/run |
| Interop | Versioned descriptors (`abi scalar 1`, `abi buffer 1/2`, `abi handle 1`, `abi text 1`, checked `Option`/`Either`/`Result`). Generated adapter crates link `safestos/adapter-rt` (`avm-adapter-rt`, `U10b`: 559 KB, 0.23 s). `TextAdapter` wired in driver run path and `ordinary_library` demo passes (`U21`). General compiler-side Rust direct-import/type-oracle (`U32`) descoped | Lightweight `avm-adapter-rt` (<1 MB, seconds) for `trusted-native` wrappers; cell-level LFI ABI (`load_with_bti`, `lfi-verify`, `linker.rs`) for `no_std` Rust `.avm` v3 cells calling host `cap-std` verbs |
| Calls | `compile_entry_i64` verifies zero-arg `Int64` entry; typed export pins (`trusted.signatures`) + descriptor pins (`descriptor_sha256`); `run_entry` checks `JIT_PANIC` + `cranelift_last_error()` (`U15`/UR17 closed); call denial exits `1` (`U06b`). Gaps: JSON stage events incomplete, residual `RTLD_GLOBAL` fallback in no-project/legacy `bind` | Verified entry ABI, typed host status separated from all `i64` bit patterns, checked `JIT_PANIC`, multiple calls and declared argument shapes |
| Values | Scalars (`Unit`/`Bool`/`Int32`/`Nat32`/`Int64`/`Nat64`/`Float32`/`Float64`), bounded byte buffers, `Option[T]`/`Either[L,R]`/`Result[T,E]` via `__checked`/`__free`, `abi text 1` (`&str` → `String`) in CLI + driver run path, linear `WidgetHandle`/`View`. General Rust methods/`Drop`/generics/compiler-emitted `abi text` descoped (no general umbrella compiler) | Checked scalars, bytes/text, `Option`/`Result`/`Either`, linear handles/views, and WASI-style opaque capability handles across AustralVM |
| Ownership | P1 group borrowing (erased pre-CPS); two-word generational `HandleRegistry<T>` + `ProviderValue` destructors; `Borrow` runtime claims + `View`; `__free` transfer tracking for checked unions. Gap: ordering of release vs dispose is runtime-checked; LFI bump arena stays disjoint from Rust adapter heap (§2.7) | Linear local wrappers, allocator-specific destroy thunks, scoped borrows/invalidation, compile-negative + runtime ownership guarantees |
| Callbacks | `CallbackRegistry` (`Call`/`Instance` lifetime, `Caller`/`Any` thread, `Forbid`/`Allow` reentrancy, `ErrorPolicy`), `__with`, `__retain`/`__invoke_retained`/`__retire_callbacks`, `subscribe` protocol. Compiler pragma emission for arbitrary callbacks descoped | Host-checked synchronous callback/adapter seams where already present; pointer-free TLV messages (`LFIM` IPC) across LFI cells |
| Filesystem | `capstd_mod.rs` supports `--features capstd` (`cap-std` `Dir`) plus `openat`/`O_NOFOLLOW` `RootDir`, `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)` for non-creating resolution (component walk as the pre-5.6 fallback), a hardlink refusal on read/write, per-root `FsRights`, cumulative write quota and per-root live-usage quota, `revoke`/`revoke_all`, `rs_cap_*` verbs, `cap_fs` (`run.sh` + `run_project.sh`), real `rust_kv` e2e (`U22`), and 28 worker fixtures (`U23`). **`cap-std` in Rust suffices on the host**; LFI `.avm` v3 guests call host verbs (`au_cap_read`, plus `au_cap_write`/`au_cap_list`/`au_cap_stat`/`au_cap_delete`/`au_cap_rename`/`au_cap_net_*` landed 2026-12-18) | `cap-std`-coupled host capability handles (WASI-analogous) passed cleanly to `trusted-native` adapters and LFI guest `.avm` v3 cells |
| Network | `netstd_mod.rs` (`NetPolicy`, CIDR `IpNet`, `rustls`+`ring` TLS, deadline, revocation, UDP/listen/raw refusal, project `capabilities.network`); loopback dial, CIDR `allow_ips`, TLS SAN + cert validity, timeout, `CONNECT` proxy-hop, socket-token generation, `send`/`query` peer allowlist, and unsupported-verb refusals measured through `umbrella_worker` (`U23`) | Bounded `cap-std` / policy-gated network capability handles (WASI-analogous) without bespoke general protocol expansion |
| Modules | Kahn topological source ordering + `--emit-cps-bundle` in `frontend.rs` / `Compiler.ml`; `frontend::Hardening` + `cache::SCHEMA = "umbrella.frontend-cache/2"` (landed 2026-12-06) hash `--lfi-sandbox`, `--pkg-totality=true`, and `AVM_LFI_ALLOW`/`DENY` (excluding `AVM_FUEL_BUDGET` per `fold` termination, §2.7). Gaps: multi-provider in one bundle, `cache.rs` key expansion for future modes | Explicit mixed module graph and `.avm` v3 cell linking (`avm-exec` `linker.rs`) for Austral + LFI Rust `no_std` modules |
| Runtime | Per-instance `InstanceContext` + `auth::enter_caller`, generation drain + callback retirement; supervised `umbrella_worker` (`U23`: `AWKR` framing, one generation per process, `--project`/`--provider`/`--adapter`, `RLIMIT_AS`, deadlines, `kill(-pgid, SIGKILL)`, `ENTERED_MARKER`) implemented with gaps (in-process path still uses legacy globals; multi-module bundle runs in one worker generation) | One-generation-per-supervised-worker (`umbrella_worker` for `trusted-native`; `cps_worker --image` + `LFIM` IPC for LFI cells), hard deadlines, deterministic cleanup |
| Isolation | `trusted-native` / `dev` profiles active (`cap-std` on host); raw `untrusted-native` refused at preflight. Bridge/pkg carry LFI L1–L7/L9 (`cps_worker --image` + `ipc.rs`), `avm-exec` (`avce-from-object`, `.avm` v3 `data_start`, `lfi-verify` `LFI-4003`, `load_with_bti` `LFI-4002`, `linker.rs`, probed `pivot_root`), `sandbox.rs`, and `docs/spectrum_plan.md` VMs. `scripts/capstd-probe` proves `std`+`cap-std` staticlibs do not fit flat `.avm` v3 cells (§2.7) | `trusted-native` (`umbrella_worker` + `cap-std`) and **LFI-sandboxed `no_std` Rust `.avm` v3 cells calling host `cap-std` verbs through AustralVM** (WASM/WASI model) + `PLAN_avm_pkg.md` §12 Rust→Austral translation; no general untrusted-Cargo umbrella compiler |
| Tooling | `scripts/test-umbrella` (`build`, `abi` 9 cases, `e2e` touched, `robustness` 8/8, `mutation` 10/10, `nightly` 5/5), 10 coverage-guided `fuzz/` targets (`46927308306` green), `--census`/`--api-census`, `D18`, `scripts/check-lockfiles` (4 locks), `umbrella doctor` (`--emit-cell` + `share/umbrella/trust/store`), `scripts/install-umbrella`, `TROUBLESHOOTING.md` + `ABI_COMPAT.md` (`U29`), `scripts/umbrella-budget` + `scripts/umbrella-release-gate --package` (`U30`). Gaps: two-host native `aarch64`/`x86_64` matrix (`U27`), a shipped `U26` VM launcher and OS-sandbox wrapping of legacy native workers, final release sign-off (`U30`) | All lanes populated and synchronized, JSON diagnostics, traceable artifacts, fuzz/Miri/ASan/mutation controls, relocatable packaging & runbooks |

Initial native release platforms: Linux `aarch64` and `x86_64`, each tested
natively. The current loader does not implement Windows support just because
`cargo.rs` recognizes `.dll`. Cross-building an adapter may be supported
separately; cross-running that adapter in a host-native JIT must refuse.
macOS/Windows/32-bit require a separate platform matrix before they are
advertised.

### 1.1 Plan lineage and shared-seam ownership

| Plan | Relationship to this document | Shared seams & current state (2026-12-29) |
|---|---|---|
| [`PLAN_valen.md`](PLAN_valen.md) | **Merged here.** Historical P0–P3 record preserved with a superseded banner | P0 (`ATTRIBUTION.md`), P1 group borrowing (`018-group-borrow`), P2 `extern rust` Tier 1 (`019-extern-rust`), P3 (`umbrella/`). Architectural constraint, tiers, group borrowing, Valen/`../rust` analysis, and attribution absorbed |
| [`PLAN_distributed_security.md`](PLAN_distributed_security.md) | **Shared seams reconciled**; consensus/QuePaxa/crypto remain there | **D08 ↔ U09/U18** (verified: `InstanceContext` + `bind_instance_with_identity`), **D09 ↔ U08/U19–U22** (verified: `trust.rs` + `distributed_io`), **D17 ↔ U13/U14** (verified: `Distributed.{aui,aum}`, `umbrella/tests/distributed_{request,tls}.rs`), **D18 ↔ U07/U28** (verified: `--liquid-required`, `verification.rs` enforced on PRs), **D24 ↔ U10/U25** (ML-DSA-65 claim envelope, `avm-pkg claim verify`, `umbrella --emit-cell`, `share/umbrella/trust/store`, `avm-pkg deploy` claim/manifest signer binding and payload-digest-to-artifact cell binding landed 2026-12-19) |
| [`PLAN_gpu_kernels.md`](PLAN_gpu_kernels.md) | **Shared seam**; WGSL/MLIR kernel compilation remains there | **G14/G15** (`umbrella/modules/GpuService.aum`, `stdlib/gpu/Jobs.aui`/`.aum`, `rs_gpu_*` client, coordinated with `plan_lfi.md` L12 batch confinement) |
| [`plan_lfi.md`](plan_lfi.md) | **Primary untrusted/portable Rust & Austral sandbox (`L1`–`L12`); cross-plan contract in §2.7** | **L1–L9, L10 stages A–B, L12 shipped** (Why3 `Cps_gate`, fuel, `--lfi-sandbox`, Cranelift 0.138 BTI, `lfi-verify` `LFI-4003` + `aarch64-crosscheck`, `x21` pinned arena + `LFI-5001` audit, `PROT_NONE`-guarded bump arena, `cps_worker --image`, `LFIM` port/ring IPC, `lfi-acceptance` (a)–(f), `ui.rs`, `batch.rs`). WASI split (`scripts/capstd-probe`): host holds `cap-std` (`capstd_mod.rs`/`InstanceCaps`); untrusted Rust guests are `no_std` flat `ET_REL` `.avm` v3 cells via `avce-from-object` calling host `cap-std` verbs (`au_cap_read`, etc.). Shared seams: `U18`/`U26` (`frontend::Hardening` + `cache::SCHEMA = 2` landed), `U25` (`check-lockfiles` & `doctor`) |
| [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) | **Packaging / CAS / signing / cell-linking & translation plane (`§10`–`§12`) for U25 & U26** | Sprints 6–10 shipped (`avm-manifest` `FORMAT_V4` ML-DSA-65 + `FORMAT_V5` `prefix_profile`/`prefix_mode`, Sprint 10 prefix/Android Gate 11.9, `.avm` **v3** cells with `data_start`, `cps2cell`, `avce-from-object`, `avm-exec` `linker.rs` + `load_with_bti` `LFI-4002` + `lfi-verify` `LFI-4003` + probed `pivot_root` + `elf_audit` + `canonical_archive`, `../graft` `GAVMPK02` sync, four-stage hermetic bootstrap, `§12` `M4` built at 227 rows with `M1–M3` frozen via `../unfer/logos`). Links Austral CPS cells and `no_std` LFI Rust `.avm` v3 cells calling host `cap-std` verbs |
| [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) & [`extended.md`](extended.md) | **Ultrafinitist Liquid verification, proof-caching & incremental compilation (`UL0`–`UL8`, `EX1`–`EX8` implemented)** | `UL0`–`UL7` implemented (`UL7` closed via `scripts/check-ul7-roundtrip`, commit `79fdebd5e`); `UL7b` Phase 1 + 6 anchors + `UL7b.3` landed; `UL7b.2b` direct Why3→DeltaNet & `UL8` open; `extended.md` ships `EX1`–`EX8` (`EX1b`, `EX2b`, `EX4b`, `EX5b`, `EX6a`/`EX6b` `CpsLoopLoweringTest.exe` 106/106, `EX7a`–`EX7d`, `EX8a`–`EX8e` incl. `umbrella --emit-cell-dir` per-module AVCE reuse, §2.8b guaranteed TCO vs Blood drop-glue audit); `` `../rattle/` ``, `` `../blood/` ``, and `` `../Vx/` `` are read-only references only |
| [`plan_js.md`](plan_js.md) | **Pure JS/TS → `dnx` Δ-Net translator (`crates/dnx-js`)** | Out-of-process JS/TS evaluator using shared `dnx-elab`/`dnx-core` (`dnx.effect` boundary, `Era`/`Rep` linearity wrappers, zero linkage into `umbrella`/`safestos/*`; present on `` `../dnx/` `` `main` at `caea10d`, 52 tests) |
| [`PLAN_egison.md`](PLAN_egison.md) | **Native Egison pattern matching & certified symbolic rewrites (`E0`–`E7`)** | `E0`–`E6` complete (`0.27x` vs Sweet Egison GHC `-O2`, 25/25 cases, `FockOrderRunner` `6.7 µs`, `--egison-specialize` `6.42 µs`, 2026-12-19 v1 follow-ups landed, `HardwareBoundsGate` passes in both modes); `E7` / `EX4b` landed 2026-12-20 (`lib/CertifiedRewrite.ml`, `LiquidCanon.ml`, 5 `logos iso` rules, `scripts/mathed-rules-cell`) |
| [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md) & [`../suzuri/composer.md`](../suzuri/composer.md) | **Android packaging consumer (`app.suzuri` on F-Droid, Sprint 4/4b live; Sprint 2 critical path) & Tier 0–3 Composer host** | `avm-pkg` Sprint 1/10 (`FORMAT_V5`, `GAVMPK02`), zero-blob `fdroid` APK (`G8`), live R2 static-HTTPS `D24` `suzuri-channel/1` (`G5`), and RaTeX/GPUI `mathed` (`G11`–`G19`) shipped; `composer.md` (2026-12-29) adds slim Tier-0 APK (`app.suzuri.composer`, 22.7 MB, 36–38 MB PSS, API 33 `ASurfaceControl` overlay planes via Java `SurfaceView` anchor, live `/system/bin/sh` PTY, `suzuri_composer` 139–140 tests), L10/L12 CPU+GPUI renderers, and CG3 `lfi-verify` resolved in 79 s while keeping `cap-std` host-side and `.avm` v3 cells sandboxed; Sprint 2 (`termux2avm` + `$ORIGIN` native `app.suzuri` Tier 0–1) is the open `G1`/`G2`/`G7` blocker; shares `$ORIGIN` linking while keeping `safestos/pkg` Cranelift-free/GUI-free |
| [`docs/spectrum_plan.md`](docs/spectrum_plan.md) & `safestos/cranelift/src/sandbox.rs` | **Optional defense-in-depth OS / hypervisor isolation for U26** | `sandbox.rs` (Linux user/net/ipc namespaces + `no_new_privs` + seccomp-bpf + Landlock) and Cloud-Hypervisor / Uhyve / Hermit unikernels |
| [`PLAN_umbrella_bend.md`](PLAN_umbrella_bend.md) (UB01 only) | **Descoped (2026-12-04); all Bend work paused** | Non-Bend `U32` compiler-oracle card descoped (no general umbrella compiler needed); `../rust` kept read-only |

### 1.2 Paused / excluded: Bend language integration

Per owner instruction (2026-11-27), **Bend language integration is paused**.
The following plans remain untouched and are **out of scope** for this plan:

- [`PLAN_umbrella_bend.md`](PLAN_umbrella_bend.md) (UB00, UB02–UB08 — Bend CLI,
  three-language build graph, `Process.run`/`.bendtt` bridges)
- [`PLAN_bend_austral_integration.md`](PLAN_bend_austral_integration.md)
- [`docs/LIQUID_BEND_PLAN.md`](docs/LIQUID_BEND_PLAN.md)
- [`docs/SAFESTOS_PARALLEL_PLAN.md`](docs/SAFESTOS_PARALLEL_PLAN.md)

No Umbrella milestone or release gate depends on Bend, BendRT, or `.bendtt`.

---

## 2. Architecture and design commitments

### 2.1 Core architectural constraint and interop tiers (from `PLAN_valen.md`)

> australVM's compiler stays JIT and lightweight. The Rust compiler is
> integrated **either** as an optional plugin over the existing seam **or** as
> a host orchestrator (`umbrella`) that includes australVM and Cargo/rustc as
> separate components — never by baking `rustc` into the OCaml compiler.

Interop progresses in explicit, layered tiers:

- **Tier 0 — Frozen kernel (`uk_*`/`uz_*`):** `safestos/cranelift/src/lib.rs`
  registers `au_*`, `uk_*`, and `uz_*`; every gated call passes
  `check_call_permission` in `safestos/cranelift/src/cps.rs`.
- **Tier 1 — `extern rust` (`rs_*`):** Austral declarations carry
  `Rust_Ownership` / `Handle_Ownership` pragmas checked in `lib/TypingPass.ml`
  and erased before CPS (`lib/Compiler_cps.ml`), emitting canonical adapter
  descriptors (`--emit-adapters`) while keeping `check_call_permission` live.
- **Tier 2 — `umbrella` orchestrator (`umbrella/`):** Owns Cargo subprocess
  invocation, generated wrapper compilation, explicit `RTLD_LOCAL` provider
  admission, CPS bundle compilation, capability injection, and execution.
- **Group borrowing (`PLAN_valen.md` §3 / P1, shipped):** Lexically scoped
  group regions (`lib/AbstractionPass.ml::group_region$*`,
  `test-programs/suites/018-group-borrow`) desugar into nested linear borrows
  before CPS lowering. Group borrowing **never** authorizes simultaneous Rust
  `&mut` references across FFI.

### 2.2 Separate build authority, native admission and invocation

Use a versioned strict JSON project document (`schema: 1`, `--project <json>`,
`umbrella/src/project.rs` with `#[serde(deny_unknown_fields)]` and section-qualified
unknown-field diagnostics) for Rust crates, profiles (`dev`, `trusted-native`,
`untrusted-native`), build/load permissions, typed trust pins, capability
roots/network policy, and call grants. (Earlier drafts provisionally named
`Umbrella.toml`; the implemented and tested contract is `--project <json>`,
while `module.toml` preserves the bridge's existing manifest grant and `[verify]`
vocabulary. Do not silently reinterpret legacy `fs` strings without explicit
rights as granting every operation in strict capability roots.)

Validation order:

```text
parse CLI / JSON project / policy preflight -> verify tools / target / lock & features
  -> Cargo metadata and locked build -> exact cdylib + sha256/exports check
  -> compile-only Austral CPS bundle -> verify typed exports & descriptor sha256
  -> build/load lightweight adapters (U10b) -> admit RTLD_LOCAL provider in worker
  -> inject host-created fs/net capabilities -> JIT -> checked invocation -> cleanup
```

Cargo build scripts and procedural macros are native execution. `dlopen` can
run library initializers (`.init_array`). A denied target call only establishes
that the call was blocked; it cannot undo prior native initialization. Tests
must track build, load, and call stages separately. If a deployment requires
zero untrusted execution, its build and load phases need U26 isolation, not
just a runtime call gate.

### 2.3 Versioned adapter ABI & lightweight runtime split (`avm-adapter-rt`)

Adapter contracts use canonical versioned text blocks (`schema 1`,
`umbrella/src/interface.rs`) emitted by `lib/Compiler_cps.ml` and validated
against `trusted.signatures` and `trusted.descriptor_sha256` before wrapper
compilation:

- **`abi scalar 1`:** Checked transport for `Unit`, `Bool`, `Int32`, `Nat32`,
  `Int64`, `Nat64`, `Float32` (`to_bits`/`from_bits`), `Float64` (`to_bits`/`from_bits`).
- **`abi buffer 1/2`:** `Nat8` `Address`/`Pointer` + 64-bit length pair;
  checked provenance/null-on-zero-length/non-negative/bounds before slice
  construction.
- **`abi handle 1`:** Two-word generational handles (`owner << 32 | slot`,
  `provider_gen << 32 | slot_gen`) with `__new`, `__use`, `__dispose`,
  `__borrow`, `__view`, `__borrow_mut`, `__write`, `__release`, `__with`,
  optional `callback` policy and `subscribe` retained-token protocol.
- **`abi text 1`:** Validated UTF-8 `&str` in and owned `String` `(ptr, len)` out.
- **Checked unions (`__checked` / `__free`):** `Option[T]`, `Either[L, R]`,
  `Result[T, E]` via out-pair `[tag, payload]` read from `union_layouts`, with
  static refusal sentinel recognition and `Compiler_cps.ml` release tracking.

**Adapter runtime split (`U10b` / UR15, shipped 2026-11-27):** Generated
adapter crates previously pulled the full `austral_cranelift_bridge`
dependency graph (~543 MB per cdylib). The pure adapter runtime
(`adapters.rs`, `handles.rs`, `callbacks.rs`) now lives in the `libc`-only
crate **`safestos/adapter-rt` (`avm-adapter-rt`)**, re-exported by
`austral_cranelift_bridge`. Generated adapter crates compile against
`libavm_adapter_rt.rlib` alone (measured **559 KB** cdylib in **0.23 s**).
Install-prefix discovery and ABI-version symbol checking across the bridge and
`avm-adapter-rt` remain owned by `U25`.

Generated descriptor, Rust wrapper and Austral declaration should come from one
schema with independent golden vectors and direct Rust call tests. Unsupported
Rust layouts (`String`/`Vec`/trait-object fat pointers/arbitrary enums/lifetimes/variadics)
remain rejected until explicitly modeled.

### 2.4 Ownership, capability identity and native lifetime

Rust-owned objects stay in a per-instance typed/generational registry. Austral
receives opaque `Linear` wrappers around host handles with private constructors.
Raw `Address` and bare integer tokens are not ownership proofs. Each object
records its provider generation and allocator-specific destructor. Never
`dlclose` native code or reset the JIT while a dependent call, handle, or
callback is live.

Borrowed views obey Rust's aliasing rules whenever a wrapper constructs `&` or
`&mut`: immutable borrows share; mutable borrows require exclusivity; any live
borrow refuses `__dispose` and generation drain. Reentrant callbacks never hold
the registry mutex across user code.

The trusted host alone opens ambient directory roots (`O_DIRECTORY | O_NOFOLLOW`
with per-component `openat` walking) and network policies (`NetPolicy` + CIDR +
`rustls` anchors). Classify every adapter explicitly as **capability-aware**,
**trusted-ambient**, or **isolated**, and refuse profiles whose requirements its
implementation cannot satisfy.

### 2.5 Runtime limits, worker supervision and failure semantics

For the first production runtime, **one loaded generation per supervised worker
process** is the target architecture (U23). This cleanly contains legacy global
bridge state (`safestos_load_auth_manifest`, static symbol registry, `LOADED`)
and allows hard deadlines via process-group termination (`kill(-pgid, SIGKILL)`).
A process is a lifecycle boundary, not automatically a security sandbox (U26).
In-process `trusted-native` remains an explicit lower-isolation profile.

Separate host execution status from all `i64` payload bit patterns (`-1`,
`i64::MIN`, `i64::MAX`). Catch unwinding panics inside generated `extern "C-unwind"`
wrappers (`STATUS_PANIC = 2`); check `cranelift_last_error()` alongside
`JIT_PANIC` (`i64::MIN`) in `execute_function` callers (UR17). Abort panic
profiles, traps, and segfaults are worker failures, never catchable exceptions.

Compile-only commands (`--emit-cps-only`) never initialize the bridge or execute
target code. Cache entries (`cache.rs`) store compilation/build bytes only,
never authorization verdicts.

### 2.6 Considered and not adopted (from `PLAN_valen.md` §6)

- **General cross-language umbrella compiler (owner decision 2026-12-04):** Not
  needed. In Rust, `cap-std` (`capstd_mod.rs`, `--features capstd`) is
  sufficient for capability coupling, and portable/untrusted Rust+`cap-std`
  modules are compiled as LFI-sandboxed `.avm` cells and linked through
  AustralVM (analogous to WASM/WASI) instead of building a general umbrella
  compiler, `rustc_driver` direct-import oracle (`U32`), async host integration
  (`U31`), or compiler-synthesized methods/`Drop`/generics/callbacks.
- **Patched `rustc` / `per-instance-mir` in the default stable path:** Not
  adopted; we do not maintain a fork of `valen-lang/rust` (`../rust` is a
  read-only reference only, §3.3 & `U32`).
- **LLVM AOT compilation replacing Cranelift JIT:** Two primary backends would
  double the verification and maintenance surface.
- **Generational GC or reference counting beside Austral linearity:** Adds a
  second memory model; host `HandleRegistry` handles explicit cross-FFI values
  only.
- **`.valen` source compatibility:** Design ideas are adapted cleanly; no source
  code is copied from `../Valen` or `../rust`.

### 2.7 Cross-plan compatibility contract (`PLAN_avm_pkg.md`, `plan_lfi.md` & `../suzuri/PLAN_termux_avm_pkg.md`)

1. **Single cryptographic identity layer (`avm-manifest` ML-DSA-65 + SHA-256 trust pins):**
   `safestos/pkg/avm-manifest` (`FORMAT_V4` ML-DSA-65 FIPS 204; `FORMAT_V5` adds
   §11's `prefix_profile`/`prefix_mode`; legacy v1–v3 Ed25519 refused at verify)
   and `avm-cas/src/crypto.rs` already implement canonical unsigned hashing,
   ML-DSA-65 signatures, and `--allow-signer` allowlist verification for
   manifests, `.avm` **v3** cells (`data_start` + ML-DSA-65 trailer; v2 without
   data still readable), and `GAVMPK02` packs. `U25` aligns signed bundle
   manifests (`umbrella --emit-cell`, `--emit-bundle-manifest`, path-anchored
   `share/umbrella/trust/store`, `avm-pkg claim verify`, `D24`) with
   `avm-manifest` v4/v5 + `.avm` cells v3 rather than inventing a second signing
   format, and [`plan_lfi.md`](plan_lfi.md) (§2c, Open Decision 6) reuses
   `avm-manifest` keys if third-party trust-tier attestation is ever added
   alongside deployer-enforced `[limits] ipc`.
2. **Unified layered isolation & worker stack (reconciling existing processes & `scripts/capstd-probe`):**
   - **Layer 0 (Admission):** LFI L1 (`lib/Cps_audit.ml` + Why3 `lib/Cps_gate.ml`,
     `LFI-2001`/`LFI-2002`), `avm-pkg` `lib/Totality.ml` (`--pkg-totality`),
     `HardwareBoundsGate` (UL4b), LFI L4 `audit_direct_calls` (`LFI-4001`) +
     `lfi-verify` (`avm_exec::verify::verify_cell`, `LFI-4003` scanning
     `0..data_start`), and `avm-exec` Cedar `Execute`/`Call:<symbol>` pre-load
     checks (`EPERM`).
   - **Layer 1 (In-code bounds & metering — pure/kernel Austral CPS & `no_std` LFI objects):**
     LFI L2 fuel (`[limits] fuel`), L3 checked memory (`--lfi-sandbox` +
     `select_spectre_guard`), L4 BTI (`AVM_LFI_BTI=1`, `bti c` + `PROT_BTI`,
     `avm-exec` `load_with_bti` `LFI-4002` + `AVM_CELL_BTI=1`), L5 `x21` pinned
     arena base + `audit_sandbox_addresses` (`LFI-5001`), and L6 per-module
     `PROT_NONE`-guarded bump arena (`[limits] arena_bytes`, `LFI-6001`).
   - **Layer 2 & WASM-analogous Rust+`cap-std` linking (3-lane split after `scripts/capstd-probe`):**
     - **Host / `trusted-native` lane (`cap-std` on host + `umbrella_worker`):**
       `cap-std` lives on the host/provider side (`safestos/cranelift/src/capstd_mod.rs`
       `--features capstd`, `InstanceCaps`, `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)`)
       alongside `umbrella/src/bin/umbrella_worker.rs` (`U23` `AWKR` framing,
       one generation per process for existing trusted Rust cdylib providers with
       `U25` sha256/`DT_NEEDED`/fd-held pinning and `RLIMIT_AS` 4 GiB JIT
       virtual window) — matching `cap-std` living in Wasmtime's host
       `wasmtime-wasi` rather than inside guest `.wasm`.
     - **Untrusted LFI Rust guest cell lane (`no_std` flat `ET_REL` → `.avm` v3 cell calling host `cap-std` verbs):**
       Because `scripts/capstd-probe` measured that linking `cap-std 3.4.6`
       staticlib with `ld -r` yields a 24.7 MiB `ET_REL` carrying 4,633
       functions, 178 undefined libc symbols, 18 TLS symbols, 1,572 GOT relocs,
       971 writable sections, and `std` syscalls refused by `verify_cell`,
       untrusted Rust guests compile without libc/`std` staticlib (`no_std` flat
       `ET_REL` + `.rodata`/`.data.rel.ro` → `avce-from-object` → signed `.avm`
       **v3** cells), are verified on `0..data_start` (`lfi-verify` `LFI-4003` +
       `load_with_bti` `LFI-4002` + Cedar `Execute`/`Call:<symbol>`), and run in
       `safestos/cranelift/src/bin/cps_worker.rs` (`--image`, or fd 3/4/5 +
       `ipc.rs` `LFIM` port/ring) calling host `cap-std` / `InstanceCaps`
       capability verbs (`au_cap_read` landed on `aarch64` & `x86_64` CI;
       write/list/stat/delete/rename/network verbs landed 2026-12-18)
       by opaque root index.
     - **Pure compute translation lane (`PLAN_avm_pkg.md` §12):** `scripts/llm-translate`
       + `../unfer/logos` (`rust_front.rs` CoreIR/CPS) + `dnx-verify` lowers
       pure Rust fragments directly into Austral CPS, inheriting
       `lib/Totality.ml` `fold` termination and LFI L1–L7 natively.
     - **OS / hypervisor defense-in-depth:**
       `safestos/pkg/avm-exec/src/runner.rs` (zero-`unsafe` `unshare(1)` + probed
       `pivot_root` + Cedar `EPERM` + `memfd` `--image /dev/fd/<n>`),
       `safestos/cranelift/src/sandbox.rs` (Linux namespaces + `no_new_privs` +
       seccomp-bpf + Landlock), and [`docs/spectrum_plan.md`](docs/spectrum_plan.md)
       VMs/unikernels wrap workers where stronger OS/VM containment is desired.
   - **U26 convergence rule:** Do **not** build a general umbrella compiler or
     a general libc/std/arbitrary-cdylib sandbox. `U26` hosts `cap-std`
     (`InstanceCaps`) on the host side, runs untrusted Austral & `no_std` Rust
     code as **LFI-verified `.avm` v3 cells linked through AustralVM**
     (`avce-from-object` + `lfi-verify` + `load_with_bti` + `cps_worker --image`
     calling host `cap-std` verbs), and uses optional `pivot_root`/`sandbox.rs`/VM
     defense-in-depth.
3. **Compiler flags & `cache.rs` key integrity:** `umbrella/src/frontend.rs`
   invokes `compile --use-cps-jit --emit-cps-only --emit-cps-bundle
   --target-type=tc` (+ `--liquid-required`) under one explicit
   `frontend::Hardening` posture, and `umbrella/src/cache.rs`
   (`SCHEMA = "umbrella.frontend-cache/2"`) hashes that posture with the rest of
   the inputs. The posture names only the switches that shape the artifact —
   `--lfi-sandbox` and `--pkg-totality=true` — plus the LFI audit policy
   (`AVM_LFI_ALLOW`/`DENY`), which is carried as data rather than inherited and
   can only tighten. Ambient `AVM_LFI_SANDBOX` and `AVM_FUEL_BUDGET` are
   removed from the child (mirroring D18), so a shell value cannot select a
   different lowering behind the key.

   **Bounded iteration is `fold`, not fuel (owner decision 2026-12-06):** the
   termination discipline for package/refined code is the existing `fold`
   extension of the Austral language — the `Liquid_Fold` marker and structural
   descent, as `lib/liquid/TotalityCheck.ml` T2 and `lib/Totality.ml` rule 2
   enforce (Dhall-style: iteration is a fold over a finite structure, so it is
   terminating by construction). A runtime fuel counter bounds a loop by
   aborting instead, so it is not a front-end input here: `AVM_FUEL_BUDGET` is
   neither threaded nor hashed. `AVM_LFI_BTI`/`AVM_LFI_PINNED_REG` are
   mapped-code properties, applied after the `--emit-cps-only` artifact exists,
   so they are not part of its key either.
4. **Memory model boundary (LFI guest bump arena vs `avm-adapter-rt` Rust heap):**
   Under LFI L6, `au_alloc`/`au_calloc` bump-allocate in the guest arena with
   **`au_free` as a no-op** (`LFI-6001` on exhaustion), whereas Umbrella wrappers
   allocate on the Rust heap (`HandleRegistry<T>`, checked-union `Box<[u64; 2]>`
   released via `<symbol>__free`, owned `String`). The two allocators are strictly
   disjoint: neither may free the other's allocations. Combining `--lfi-sandbox`
   with Rust adapters requires checking guest `(ptr, len)` spans against
   `[arena_base, arena_base + arena_len)` (or copying over IPC), copying
   `<symbol>__checked` out-pairs into the guest arena (sandboxed code cannot
   `__sandbox_load` a Rust-heap box), and sizing `arena_bytes` / worker lifetime
   for no-op `au_free`.
5. **Toolchain, Cranelift 0.138 & lockfile hygiene:** LFI L4 bumped
   `safestos/cranelift` to Cranelift **0.138.0**; `umbrella/Cargo.lock`,
   `fuzz/Cargo.lock`, `safestos/adapter-rt`, and `safestos/pkg` are synced and
   guarded by `scripts/check-lockfiles` (`U25`). `safestos/pkg` remains
   Cranelift-free (spawning `cps2cell`), and `safestos/adapter-rt` remains
   `libc`-only (`U10b`).
6. **Relocatable prefix & Android packaging seam ([`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md), [`../suzuri/composer.md`](../suzuri/composer.md)):**
   `U25`'s relocatable host install prefix (`scripts/install-umbrella --prefix`,
   `$ORIGIN`/prefix-relative discovery) aligns with `avm-pkg` §11 and Suzuri's
   isolated Android store (`/data/data/app.suzuri/files/s/<26-b32>-<name>/` +
   `profile/`, `$ORIGIN` `DT_RUNPATH` with zero absolute `RPATH`s, `D24` ML-DSA-65
   `suzuri-channel/1` claims, and `stage0-posix` tiny-seed bootstrapping) as well
   as [`../suzuri/composer.md`](../suzuri/composer.md)'s tiered Tier 0–3 host
   (`profiles/sku/`, `suzuri_composer`, L10/L12 host renderers). Native Bionic
   userland packages (`elf_audit`) and compact `no_std` LFI `.avm` **v3** guest
   cells calling host `cap-std` verbs share one `avm-manifest` / `PackRepo`
   transport without blurring their runtime admission boundaries, while Suzuri's
   APK stays strictly free of Typst, Why3, and `` `../rattle/` `` (`antt-core`)
   native linkage.
7. **Ultrafinitist Liquid compiler, `PLAN_egison.md`, `extended.md` (`EX1`–`EX8` implemented), [`plan_js.md`](plan_js.md), & read-only references (`` `../rattle/` ``, `` `../blood/` ``, `` `../Vx/` ``):**
   - **Strict out-of-process solver/checker boundary:** Why3 (LGPL, **N8**), `mm0-c`, `dnx-verify`, `dnx-js` ([`plan_js.md`](plan_js.md), zero linkage into `umbrella`/`safestos/*`), and any optional `ANTT_CORE_BIN` subprocess from [`extended.md`](extended.md) (`EX5`) stay strictly out-of-process and are **never** linked into `safestos/cranelift`, `safestos/adapter-rt` (`U10b` <1 MB), or `safestos/pkg`.
   - **Opaque verification caching, `EX7`/`EX8` alignment, guaranteed TCO, & `--egison-specialize` key discipline:** `EX1` opaque declaration-level caching in `lib/liquid/LiquidWhy3.ml` follows `umbrella/src/cache.rs` `SCHEMA` discipline (keying normalized declarations, active `Liquid_Profile`/lane, active `trusted_edges.json` axioms, library order, and prover versions, never sharing untrusted caches — closing the stale-cache defect documented in `` `../rattle/rattle/docs/THREAT_MODEL.md` ``). Implemented `EX7`–`EX8` extend this with `EX7a` length-framed/variant-tagged cache keys + env-drift gate (`schema=liquid.decl-cache/3`), `EX7d` root-only transitive `Grant { via }` & callback allowlists, and `EX8d` per-module `.avm` v3 cell / AVCE cache reuse (`umbrella --emit-cell-dir` + `umbrella/src/cache.rs`), while [`extended.md`](extended.md) `§2.8b` records the verified guaranteed-TCO vs Blood affine drop-glue audit. Likewise, if [`PLAN_egison.md`](PLAN_egison.md)'s opt-in `--egison-specialize` flag (`E6`) is ever exposed through `umbrella/src/frontend.rs`, it must join `frontend::Hardening` and be hashed in `umbrella/src/cache.rs` so default and specialized CPS artifacts never collide. Measured 2026-12-19 after rebuilding `./austral` from the current tree: `bash scripts/check-liquid-cache` passed all nine checks (unchanged declaration hits, four invalidations, ledger accepted, tampered ledger refused); `umbrella/src/frontend.rs` exposes no `--egison-specialize` flag, and the `safestos/{cranelift,adapter-rt,pkg}` Cargo manifests and locks name no Why3/Z3/CVC5/`antt` dependency.
   - **L3/L5 Non-Elision Invariant & read-only references:** Neither [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) Liquid bounds proofs nor `--egison-specialize` may ever strip `--lfi-sandbox` `select_spectre_guard`/`csdb` (L3) or `LFI-5001` audits on untrusted/hosted cells. Like `` `../rust` `` and `` `../Valen` ``, `` `../rattle/` `` (`` `rattle/` ``, `` `antt/` ``, `` `x86-model/` ``), `` `../blood/` ``, and `` `../Vx/` `` are strictly **read-only architectural references**. Measured 2026-12-19: compiling `AdjacentPair`/`AdjacentRunner` with `--lfi-sandbox --use-cps-jit --emit-cps-only` produced identical 8,759 B CPS with 10 `__sandbox_load` and 1 `__sandbox_store` occurrences both with and without `--egison-specialize`.

---

## 3. Implementation audit (2026-11-27, reconciled 2026-12-04): `umbrella/` & `../rust`

### 3.1 Historical findings (`UR01`–`UR14`) reconciliation

| Finding | Original defect (`docs/UMBRELLA_PRODUCTION_REVIEW.md`) | Status on 2026-12-04 |
|---|---|---|
| UR01 | `cap-std` unwired; `rust_kv/run_demo.sh` printed fake PASS | **Closed (`U22`, 2026-11-28).** `cap_fs` + `run_project.sh` + real `--project` `rust_kv` (`RustKv.aum` + `kvlib.rs`) matched against `reference.rs`, with `HAR02` rejecting the old fake-PASS transcript |
| UR02 | Accepted FFI types exceeded I64 word ABI | **Closed for scalars/buffers/text/unions.** `TypingPass.ml` + `U11`/`U12`/`U15`/`U21` mediate via versioned wrappers; aggregates remain rejected |
| UR03 | `Rust_Ownership` erased with free raw pointers | **Partially closed.** `U13`/`U14` linear `WidgetHandle`/`View` + `HandleRegistry`; static/negative view fixtures remain (U14) |
| UR04 | Cargo picked first `.so`/`.dylib`/`.dll` | **Closed (`cargo.rs` + `U06b` `build-finished`/`cdylib`/ELF checks)** |
| UR05 | `RTLD_GLOBAL` + process-global symbol resolution | **Closed for project/supervised/adapter paths (`RTLD_LOCAL` + `ProviderSet` + `adapters::register_exports`);** legacy no-project fallback & `adapters::bind` remain (UR18/UR20) |
| UR06 | Cargo/dlopen ran before manifest checks | **Closed (`project.rs` + `policy::preflight` + `trust::verify_*`)** |
| UR07 | Entry names unchecked; empty fallback | **Closed (`compile_entry_i64`)** |
| UR08 | Multi-module last-writer-wins; advisory C fallback | **Partially closed (`--emit-cps-only` + `--emit-cps-bundle` + Kahn order);** multi-package/duplicate short names remain (`U17`) |
| UR09 | Predictable `/tmp/umbrella-<pid>.cps`; raw `Command::output()` | **Closed (`U06b`, 2026-11-28).** `process::run` (8 MiB capture cap, pipe-drain grace) and `Staging` now wrap `cargo_build`, `adapters::build_at`, `nm`, `toolchain_probe`, and adapter build dirs |
| UR10 | Global `safestos_load_auth_manifest` merging | **Contained in production profile (`U23`, 2026-11-29).** Supervised `umbrella_worker` runs one generation per process with isolated manifest/provider/capability install; legacy in-process path still calls `safestos_load_auth_manifest` (UR20) |
| UR11 | `JIT_PANIC` / last-error unchecked; no cdylib panic tests | **Closed (`U15` completion, 2026-11-28 + `U23`, 2026-11-29).** `run_entry` checks `JIT_PANIC` + `cranelift_last_error()`; native traps/hangs/crashes are isolated per worker in `umbrella_worker` |
| UR12 | Prefix/lossy CLI parsing; wrong exit codes | **Closed (`cli.rs` + `U06b`, 2026-11-28).** Call denial now exits `1`, leaving exit `2` for usage errors |
| UR13 | No `--locked`/offline; checkout path assumptions | **In progress (`U25`, started 2026-12-04).** `--locked`/`--offline`/cache, `scripts/check-lockfiles` (Cranelift 0.138 sync), and `umbrella doctor` (with the descriptor/runtime ABI comparison, plus
`cps_worker`/`cps2cell` presence reporting) landed, as have provider sha256/`DT_NEEDED` identity, stale-on-disk artifact detection, a relocatable install prefix, versioned on-disk ABI symbols read by `doctor`, and the load-time refusal of a mismatched rlib/bridge before it is linked or spawned;
  `avm-manifest` signing remains |
| UR14 | No umbrella test suite | **Closed (`U00b`, 2026-11-27 + `U24`, 2026-12-01).** All `umbrella/tests/*.rs` wired in `scripts/test-umbrella`; `build` (30/30), `robustness` (8/8), `mutation` (10/10), `nightly` (5/5 Miri/ASan), and 10 coverage-guided `fuzz/` targets active |

### 3.2 Findings (`UR15`–`UR24`) from the 2026-11-27 audit — reconciled 2026-12-04

- **UR15 (P0 — Adapter link bloat & non-relocatable discovery):**
  `umbrella/src/adapters.rs:38-66` (`bridge_rlib()`) pulled the full Cranelift/Cedar/rustls/`unfer` graph (~585 MB per generation, ~20 min `cargo test` link time).
  **Partially closed (`U10b` 2026-11-27 + `U25` `umbrella doctor` 2026-12-04):** generated adapters link `safestos/adapter-rt` (`avm-adapter-rt`, 559 KB in 0.23 s); the relocatable install prefix (`scripts/install-umbrella` + `umbrella/src/layout.rs`) and stale-on-disk detection (`bridge-freshness`/`adapter-freshness`) landed on 2026-12-05, as did the versioned on-disk ABI marker (`au_scalar_abi_v1`, read by `doctor` from the bridge/rlib without mapping either), the load-time refusal that stops a mismatched rlib/bridge before it is linked or spawned, the fd-held mapping of the pinned provider, and the inode check that keeps the generated adapter's path-based `DT_NEEDED` binding honest before and after its mapping.
- **UR16 (P1 — Unwired child supervision, unbounded pipe drain & predictable adapter scratch):**
  **Closed (`U06b`, 2026-11-28):** `cargo_build`, `build_at`, `nm`, and `toolchain_probe` migrated to `process::run` (8 MiB capture limit, 1 s pipe-drain grace), and adapter builds use `Staging`.
- **UR17 (P0 — `execute_function` / `JIT_PANIC` unchecked in driver):**
  **Closed (`U15` completion, 2026-11-28):** both call sites run through `run_entry`, which clears the error slot, calls `execute_function`, and exits `1` with a typed error event when `JIT_PANIC` carries a message; a legitimate `i64::MIN` domain result leaves the slot clear and is returned.
- **UR18 (P1 — Call-denial exit code `2`, missing `TextAdapter` driver wiring & residual `RTLD_GLOBAL`):**
  **Substantially closed (`U06b` + `U21`, 2026-11-28):** call denial now exits `1`, and `TextAdapter` (`abi text 1`) is wired in the driver run path with `ordinary_library`. Only legacy no-project `policy::dlopen` (`main.rs`) and `adapters::bind` (`RTLD_GLOBAL`) remain (`U08`/`U23`).
- **UR19 (P1 — Cargo stream & target validation gaps):**
  **Substantially closed (`U06b`, 2026-11-28; `PKG07` policy added by `U25`, 2026-12-04):** `build-finished.success`, `target.kind` `"cdylib"`, and host ELF/arch checks before mapping are enforced, and `--deny-build-overrides` refuses `RUSTFLAGS`/`RUSTC`/`CARGO_BUILD_TARGET` and `.cargo/config{,.toml}` before cargo runs. Only the full `x86_64`/`aarch64` cross-target matrix (`U27`) remains.
- **UR20 (P1 — Residual process-global state & in-process execution):**
  **Contained in supervised profile (`U23`, 2026-11-29):** `umbrella_worker` runs one generation per worker process (`AWKR` IPC, `RLIMIT_AS`, deadlines, `kill(-pgid, SIGKILL)`, `--project`/`--provider`/`--adapter`); legacy in-process runs still touch global state (`safestos_load_auth_manifest` / `LOADED`) when `--supervised` is not selected.
- **UR21 (P1 — Test harness drift):**
  **Closed (`U00b`, 2026-11-27 + `U24`, 2026-12-01):** all integration suites and pinned counts are wired in `scripts/test-umbrella` (`build` 30/30, `robustness` 8/8, `mutation` 10/10, `nightly` 5/5); PR CI scheduling (`U28`) remains.
- **UR22 (P1 — Sibling `../unfer` build coupling & lockfile drift):**
  **Partially closed (`U00b` 2026-11-27 + `U25` `check-lockfiles` 2026-12-04):** `umbrella/Cargo.toml` isolates `--no-default-features` standalone builds while keeping `default = ["full-bridge", "cedar"]`; `scripts/check-lockfiles` catches lock drift after bridge updates (`0.131 → 0.138`) in `umbrella`, `fuzz`, `safestos/adapter-rt` and `safestos/pkg` (the last two added 2026-12-05); `U25`'s `DT_NEEDED` identity and relocatable prefix landed on 2026-12-05.
- **UR23 (P2 — JIT memory-builtin lowering gap):**
  **Closed (`U22`, 2026-11-28):** `Compiler_cps.ml` lowers `positiveOffset`/`load`/`store` to `Add`, `Deref` (0x20), and `Store` (0x30), so `examples/modules/cap_fs` increments complete words in place without `__embed` and matches the independent `reference.rs` oracle.
- **UR24 (P2 — Audit of `../rust` fork `c6f757802519a0fc2619dd79e0be879601899b06`):**
  Inspected directly at `/home/leo/Projects/rust` (branch `per-instance-mir`,
  unbuilt — no `build/` directory, 7 files, +95/-3 lines over Jan 2026 nightly
  `d940e56841dd`):
  1. **`per_instance_mir` query** (`rustc_middle/src/query/mod.rs`,
     `rustc_mir_transform/src/lib.rs`, `rustc_monomorphize/src/collector.rs`):
     runs *post-borrowck* at mono collection; injected MIR is **not**
     borrow-checked, and Valen's `collect_and_partition_mono_items.rs` works
     around warm-build query skipping.
  2. **`fill_extra_modules` + raw LLVM hooks** (`rustc_codegen_llvm/src/lib.rs`,
     `rustc_codegen_ssa/src/{base.rs,back/write.rs,traits/backend.rs}`): marked
     `// DO NOT SUBMIT` in four places; strictly LLVM AOT-only.
  3. **Cranelift backend independence:** `compiler/rustc_codegen_cranelift/src/base.rs:47`
     calls `tcx.instance_mir(instance.def)` directly (never consults
     `per_instance_mir`), and `rustc_codegen_cranelift` does **not** implement
     `ExtraBackendMethods` (only `rustc_codegen_llvm` and `rustc_codegen_gcc`
     do, and only `rustc_codegen_llvm` wires `fill_extra_modules`). Thus both
     Valen hooks are strictly LLVM-AOT mechanisms, not Cranelift JIT seams.
  4. **Decision:** Keep `../rust` **strictly as a read-only engineering
     reference** (no maintained fork, no patching or building `../rust`, no
     source copied; see §3.3). A read-only `rustc_driver` oracle (`U32a`)
     querying stock `rustc_private` (`fn_abi_of_instance`, `layout_of`) needs
     neither hook and preserves full borrow checking; `U32b` records the
     deferred AOT-only evaluation bounds.

### 3.3 `../rust` engineering reference map (read-only)

`../rust` carries full implementations of `rustc_codegen_cranelift`,
`rustc_abi`, `rustc_middle`, and `rustc_driver_impl` that serve as concrete
blueprints for Umbrella without building or forking `rustc`:

| `../rust` reference source | Concrete mechanism | Umbrella / Bridge seam |
|---|---|---|
| `compiler/rustc_codegen_cranelift/src/driver/jit.rs` (`create_jit_module`, `dep_symbol_lookup_fn`, lines 19–33, 95–107, 169–215) | Postorder dylib loading + per-`JITBuilder` `symbol_lookup_fn` closure over owned `Library` handles instead of `RTLD_GLOBAL`/global tables; explicit entry `Signature` check before `transmute` | **U08 / U09 / U18** (instance-scoped JIT symbol resolution without global state) |
| `compiler/rustc_codegen_cranelift/src/abi/pass_mode.rs` (`ArgAbiExt`, `reg_to_abi_param`, `cast_target_to_abi_params`), `abi/mod.rs` (`clif_sig_from_fn_abi`, `conv_to_call_conv`, `import_function`), `compiler/rustc_abi/src/callconv.rs` (`HomogeneousAggregate`) | Exact mapping from `PassMode` (`Ignore`/`Direct`/`Pair`/`Cast`/`Indirect`) and `RegKind` (`Integer`/`Float`/`Vector`) to Cranelift `AbiParam` (`.uext()`/`.sext()`, `StructArgument`, `StructReturn`) and `CallConv`, plus `ModuleError::IncompatibleDeclaration`/`IncompatibleSignature` diagnostics | **U11 / U12 / U21 / U27 / U32a** (exact boundary between word/pair-transportable types and wrapper-mediated aggregates on `x86_64` vs `aarch64`) |
| `compiler/rustc_codegen_cranelift/src/unwind_module.rs` & `debuginfo/unwind.rs` (`UnwindModule`, `UnwindContext::register_jit`, `.eh_frame` CIE/FDE + `DW.ref.rust_eh_personality` for `x86_64`/`aarch64`) | Unwinding across Cranelift JIT frames fails unless `.eh_frame` FDEs are emitted and registered after `finalize_definitions()` | **U15 / U23** (validates catching panics inside `extern "C-unwind"` wrappers + containing abort/foreign-unwinder panics as U23 worker crashes, plus blueprint if JIT unwinding is ever added) |
| `compiler/rustc_driver_impl/src/lib.rs` (`Callbacks::{config, after_expansion, after_analysis}` → `Compilation::Stop`, lines 252–383) & `compiler/rustc_middle/src/ty/layout.rs` (`layout_of`, `fn_abi_of_instance`, lines 732, 1370) | Out-of-process `rustc_driver` lifecycle stopping after full typecheck/borrowck (`tcx.ensure_ok().analysis(())`) and before codegen/linking | **U32a** (read-only descriptor oracle emitting `umbrella/src/interface.rs` schemas with zero MIR replacement or fork dependency) |
| `compiler/rustc_codegen_cranelift/src/base.rs:47` & `../rust` commit `c6f75780251` (`rustc_monomorphize/src/collector.rs`, `rustc_codegen_llvm/src/lib.rs`) | Proves `cg_clif` calls `tcx.instance_mir` directly and ignores `per_instance_mir` and `ExtraBackendMethods` | **U32b** (bounds optional AOT-only study without modifying or building `../rust`) |

---

## 4. Execution discipline, test lanes and build profiles

### 4.1 Execution discipline

Read applicable `AGENTS.md`, this plan's current task, its review finding and
its [test matrix](docs/umbrella/TEST_MATRIX.md) rows. Preserve
[`PLAN_distributed_security.md`](PLAN_distributed_security.md), all paused Bend
plans (§1.2), and all unrelated dirty files. Read `../Valen` and `../rust`
strictly as read-only references (see §3.3); never edit, patch, or require
building either reference repository.

One patch should normally touch at most three production files plus relevant
tests. Split a task into numbered substeps if necessary. First reproduce the
named symptom with a small fixture, then fix it, then run the targeted test plus
its relevant existing suite. Use child-process isolation for malformed native
calls, crashes and untrusted fixtures; never explore invalid pointers in the
agent's own process.

After each patch record: task/case IDs, source revisions and dirty inputs,
toolchain/features/target, exact command, exit/signal/timeout, observed oracle,
evidence path and remaining gaps in [the execution record](docs/umbrella/EXECUTION.md)
and §8. Do not regenerate expected outputs simply to make a failure disappear.
Every test needs a real success oracle and a discriminating failure oracle; no
unconditional `PASS`, zero-case pass, blanket `#[ignore]`, skip-as-pass, or
arbitrary `sleep` barriers. Existing held-out MM0 statement approval
(`scripts/mm0-comparator`) remains the owner's separate workflow.

### 4.2 Test lanes and commands

`scripts/test-umbrella` runs `umbrella`'s lane harness (`--lane`, `--case`,
`--all`, `--strict`, `--json`, `--list`, `--seed`). Currently populated lanes:
`cli` (`HAR01`, `HAR03`), `build` (`BLD08` + 12 `SUITE_*` entries), and
`capability` (`HAR02`). Remaining lanes (`abi`, `e2e`, `robustness`, `package`,
`isolated`, `oracle`) must be wired by **`U00b`** and **`U28`**.

| Lane | Contents | Dependencies / execution policy |
|---|---|---|
| `cli` | Real binary parsing and mock-tool stage boundaries | No compiler/network; every case must execute |
| `build` | Cargo message selection, tool supervision, staging and unit/wrapper suites | Local fixture crates only; cache tools once |
| `abi` | Descriptor, values, handles, ownership, real cdylib calls | Built fixture providers; native crash cases in children |
| `capability` | Actual rooted fs (`openat`/`O_NOFOLLOW`) and loopback network access | Unique roots/ports/certs; `capstd` where tested |
| `e2e` | Real compiler → bundle → adapter → JIT → capability IO | Fresh bridge/compiler identity; no mocks at the core seam |
| `robustness` | Worker crashes/cancellation, fuzz corpus and mutation controls | Fixed seeds and bounded runtime; separate sanitizer sublane |
| `package` | Relocation, target/version checks, locked/rebuilt artifacts | Native CI per supported target |
| `isolated` | Build and native escape controls (`sandbox.rs` / VM) | Tested isolation backend; required only for `untrusted-native` |
| `oracle` | Optional read-only `rustc_driver` / ABI oracle (`U32`) | Exact pinned toolchain; independent feature gate |

Command templates, from the repository root:

```bash
# All dune commands and make targets needing dune run in nix develop.
nix develop "git+file://$PWD#ocaml" -c make bridge
nix develop "git+file://$PWD#ocaml" -c make all
nix develop "git+file://$PWD#ocaml" -c make test

# Umbrella lane harness (non-strict allows gaps; --strict fails on required gaps).
nix develop "git+file://$PWD#ocaml" -c python3 scripts/test-umbrella --lane cli --strict --json
nix develop "git+file://$PWD#ocaml" -c python3 scripts/test-umbrella --lane capability --strict --json

# Umbrella integration tests (default features, or reduced features when ../unfer is mid-merge).
nix develop "git+file://$PWD#ocaml" -c cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib
nix develop "git+file://$PWD#ocaml" -c cargo test --locked --offline --no-default-features --features cedar,tier1-rs --manifest-path safestos/cranelift/Cargo.toml --lib

# Existing focused bridge & compiler suites.
nix develop "git+file://$PWD#ocaml" -c cargo test --locked --offline --manifest-path safestos/cranelift/Cargo.toml --features test-stubs --test tier1_extern_rust
nix develop "git+file://$PWD#ocaml" -c cargo test --locked --offline --manifest-path safestos/cranelift/Cargo.toml --features test-stubs,capstd --test capstd_tests
nix develop "git+file://$PWD#ocaml" -c cargo test --locked --offline --manifest-path safestos/cranelift/Cargo.toml --features test-stubs --test static_seam
nix develop "git+file://$PWD#ocaml" -c bash -c 'export LD_LIBRARY_PATH="$PWD/safestos/cranelift/target/release"; python3 test-programs/runner.py 018-group-borrow && python3 test-programs/runner.py 019-extern-rust && python3 test-programs/runner.py 025-linear-handles'

python3 scripts/check-links
git diff --check
```

---

## 5. Release milestones and task dependencies

| Milestone | Required result | Tasks |
|---|---|---|
| Foundation (Shipped) | Attribution, group borrowing, `extern rust` Tier 1, prototype `umbrella/` | `PLAN_valen.md` P0–P3 |
| R0 — honest baseline | Real evidence, synchronized harness, explicit unsupported cases, no false demo pass | `U00`, `U00b`, `U01`–`U04` |
| R1 — safe orchestration & lightweight RT | Exact artifacts, supervised children, compile-only output, scoped auth, `avm-adapter-rt` (<1 MB) | `U05`, `U06`, `U06b`, `U07`–`U10`, `U10b` |
| R2 — useful library interop | Scalars/bytes/text, owned values/borrows, checked unions/`JIT_PANIC`, scoped callbacks, mixed graph & cache | `U11`–`U18` |
| R3 — real capability modules & workers | Enforced fs/net rights, useful Rust adapters, `__embed$2` fix, real `rust_kv` demo, supervised workers | `U19`–`U23` |
| R4 — production trusted-native profile | Fuzz/sanitizer/mutation controls, locked packaging (`doctor` + `avm-pkg`), two native platforms, CI, runbooks, budgets/gate | `U24`–`U25`, `U27`–`U30` |
| R4-isolated | Separately validated untrusted build/native execution (`sandbox.rs` + `docs/spectrum_plan.md`) | `U26` plus R4 |
| Extensions | Optional async host handles (`U31`) and pinned `rustc` descriptor/ABI oracle (`U32a`/`U32b`) | `U31`, `U32a`, `U32b` |

Shared seams with [`PLAN_distributed_security.md`](PLAN_distributed_security.md):
D08 ↔ U09/U18 [verified], D09 ↔ U08/U19–U22 [verified], D17 ↔ U13/U14
[verified], D18 ↔ U07/U28 [verified], D24 ↔ U10/U25 [verified within stated scope
— cell payload binding; package claims are refused]. Implement each shared
seam once and link the same evidence from both ledgers.

---

## 6. Task cards (`U00`–`U32` + remediation cards)

Matrix IDs reference [the test matrix](docs/umbrella/TEST_MATRIX.md). Paths
marked **new** do not exist yet.

### U00 — Build an honest baseline and cheap test harness
**Status:** `implemented with gaps`. **Depends:** none. **Finding:** UR14.
**Cases:** HAR01/HAR03, BLD08. **Files:** `umbrella/tests/support/`,
`scripts/test-umbrella`, `docs/umbrella/EXECUTION.md`.

- **Done:** `scripts/test-umbrella` implements `--lane`/`--case`/`--all`/`--strict`/`--json`/`--list`/`--seed`, records setup/identity/build/test times separately, fails on unknown/empty selectors, wires `HAR01`–`HAR03`, `BLD08`, and 12 `SUITE_*` entries.
- **Remaining:** Build the remaining 6 lanes' cases; align `BLD08` version-mismatch detection with U25. (The 12 unwired `umbrella/tests/*.rs` suites were wired by **U00b** on 2026-11-27, each pinned to its measured count.)
- **Accept:** Unknown/empty selector exits 2; required gap fails `--strict`; failing child cannot report pass.

### U00b — Reconcile test harness inventory & decouple standalone umbrella features
**Status:** `passed within stated profile`. **Depends:** U00. **Findings:** UR21, UR22.
**Cases:** HAR01/HAR03, AUT06, PKG06. **Files:** `scripts/test-umbrella`,
`umbrella/Cargo.toml`, `umbrella/tests/support/harness.py`,
`docs/umbrella/EXECUTION.md`.

- **Done (2026-11-27):** all 17 `umbrella/tests/*.rs` suites are `SUITES`
  entries and `REQUIRED_CASES["build"]` members, each pinned to a count measured
  the same day (`buffer_roundtrip` 4, `cache` 7, `callbacks_retained` 3,
  `checked_adapters` 3, `distributed_request` 1, `distributed_tls` 3,
  `either_adapters` 4, `either_allocations` 3, `handles` 25, `linking` 1,
  `policy` 6, `text_adapters` 3, plus the five already wired, re-pinned the same
  day after U06b added tests: `interface` 7, `scalar_roundtrip` 3, `cli` 9,
  `entry` 12, `cargo_select` 5). `umbrella/Cargo.toml`
  now takes the bridge with `default-features = false, features = ["tier1-rs"]`
  and re-enables the kernel and Cedar via `default = ["full-bridge", "cedar"]`
  (`cedar` became its own feature on 2026-12-02 so the fuzz build can leave
  `cedar-policy-core` — and with it `serde_json/preserve_order` — out of the
  graph; see `fuzz/README.md`), so a
  reduced `--no-default-features` build needs no `../unfer`; the standalone case
  runs `policy` that way and its evidence records `bridge_features: reduced`.
  `harness.record_identity` records umbrella's declared feature profiles next to
  the bridge dependency spec, so the two are distinguishable in one JSON
  identity.
- **Remaining:** `package`, `isolated` and `oracle` still have no cases
  (`U28`); the `abi` lane now holds the adapter/ABI roundtrip suites, and the
  standalone profile is exercised by one suite, not the whole matrix.

1. Wire all 17 `umbrella/tests/*.rs` suites into `scripts/test-umbrella` across
   their proper lanes (`cli`, `build`, `abi`, `capability`, `e2e`) and update the
   stale pinned test counts (`SUITE_UMBRELLA_CLI`, `SUITE_UMBRELLA_ENTRY`, etc.)
   against measured `cargo test` runs.
2. Add an explicit feature flag in `umbrella/Cargo.toml` (e.g., `default = ["full-bridge"]`,
   or an explicit standalone profile without `unfer-kernel`) so umbrella can
   compile and test standalone when sibling `../unfer` is dirty/absent, while
   keeping full-feature production verification distinct and never silently
   counted as `unfer-kernel` coverage.
3. Update `REQUIRED_CASES` so no existing suite can silently vanish.

**Accept:** `scripts/test-umbrella --list` accounts for all 17 `umbrella/tests/`
suites; `--lane` runs execute non-empty verified suites; reduced vs full bridge
features are recorded distinctly in JSON identity.

### U01 — Remove false capability demo success
**Status:** `implemented with gaps`. **Depends:** U00. **Finding:** UR01.
**Cases:** HAR02. **Files:** `examples/modules/rust_kv/run_demo.sh`,
`examples/modules/rust_kv/fixtures/printed_success.txt`, `scripts/test-umbrella`.

- **Done:** `run_demo.sh` exits 3 with `UNSUPPORTED: capability execution is not implemented`, marks existing bridge tests as unexecuted references, and `HAR02` verifies the real demo, `printed_success.txt` rejection, and an `echo PASS` mutation guard.
- **Remaining:** U22 replaces this gap with the real compiled Austral + Rust adapter + capability IO pipeline.
- **Accept:** Missing implementation cannot produce `ALL TESTS PASSED`.

### U02 — Define strict profiles and perform policy preflight
**Status:** `implemented`. **Depends:** U00. **Findings:** UR01/UR06.
**Cases:** AUT01, BLD06, RUN06. **Files:** `umbrella/src/project.rs`,
`umbrella/src/policy.rs`, `umbrella/src/main.rs`, `umbrella/tests/policy.rs`.

- **Done:** Strict `schema: 1` JSON document with `deny_unknown_fields` and section-qualified diagnostics; separate `build`/`load`/`call` preflight decisions; `untrusted-native` refused before any stage; `stageprobe` `.init_array`/build-script marker test.
- **Remaining:** Wire project `grants` directly into per-instance `ManifestAuthEngine` without needing separate `--manifest` CLI flag; isolate blocking initializers in U23 worker.
- **Accept:** No build/load authorization reaches neither marker; denied call never claims build/initializer containment.

### U03 — Fix CLI grammar, diagnostics and exit contracts
**Status:** `implemented with gaps`. **Depends:** U00. **Finding:** UR12, UR18.
**Cases:** CLI01–CLI06. **Files:** `umbrella/src/cli.rs`,
`umbrella/src/main.rs`, `umbrella/tests/cli.rs`.

- **Done:** Exact `--name`/`--name=value` parsing over `OsString`, `--` delimiter, non-UTF-8 path preservation, exit 2 on usage error before spawning tools, `--json` NDJSON events with diagnostics on stderr, legacy demo compatibility.
- **Remaining:** Complete runtime-refusal JSON events (U15). (The call-grant refusal now exits `1`; U06b, 2026-11-27.)
- **Accept:** All malformed invocations exit 2 without spawning Cargo/frontend; operational/policy denials exit 1; JSON stdout contains only protocol events.

### U04 — Close unchecked ABI and entry invocation immediately
**Status:** `passed within stated profile`. **Depends:** U00/U02.
**Findings:** UR02/UR07. **Cases:** ABI01/ABI02, BLD05.
**Files:** `lib/TypingPass.ml`, `lib/TypeErrors.ml`, `safestos/cranelift/src/{cps,lib}.rs`,
`umbrella/src/main.rs`, `test-programs/suites/019-extern-rust/`.

- **Done:** `compile_entry_i64` refuses empty names, missing exports, non-zero arity, non-`Int64` returns, and non-64-bit hosts; `TypingPass.ml` refuses unsupported raw `rs_*` transport types (`008`/`009` fixtures); boundary i64 values tested.
- **Remaining:** Host ELF/architecture preflight on prebuilt `.so`/`.dylib`/`.dll` artifacts before `dlopen` (covered in `U06b`/`U27`).
- **Accept:** Mismatched signatures or foreign architectures refuse before native invocation.

### U05 — Select exact Cargo artifacts and make builds explicit
**Status:** `implemented with gaps`. **Depends:** U02/U03.
**Findings:** UR04/UR13/UR19. **Cases:** BLD01–BLD05, BLD09, PKG07.
**Files:** `umbrella/src/cargo.rs`, `umbrella/src/main.rs`,
`umbrella/tests/cargo_select.rs`, `umbrella/tests/fixtures/cargo-workspace/`.

- **Done:** `wanted_from_metadata_for` + `select_shared_artifact` match exact `package_id` and `target.name`; explicit `--cargo-package`/`--target-dir`/`--profile`/`--features`/`--locked`/`--offline` argv; refuses `RUSTC_WRAPPER`/`RUSTC_WORKSPACE_WRAPPER`; logs `RUSTFLAGS`/`.cargo/config*`.
- **Remaining (see `U06b`):** Verify `build-finished.success == true` and `target.kind` contains `"cdylib"` on stream artifacts; cross-check requested vs built features; enforce strict policy on `RUSTFLAGS`/`.cargo/config*` (`PKG07`).
- **Accept:** Dependency `.so`/proc-macros never win selection; failed/incomplete builds refuse; locked builds leave `Cargo.lock` untouched.

### U06 — Bound child processes and use private staging
**Status:** `implemented with gaps`. **Depends:** U03. **Findings:** UR09/UR16.
**Cases:** BLD07, CPS02, RUN03/RUN08, PKG07.
**Files:** `umbrella/src/process.rs`, `umbrella/src/staging.rs`.

- **Done:** `process::run` spawns in `process_group(0)`, drains stdout/stderr on threads, kills `-pgid` at deadline, distinguishes exit codes vs signals; `Staging::create` creates private non-reused directories cleaned on drop.
- **Remaining:** Closed by **U06b** below.
- **Accept:** No unbounded buffering, pipe hang after leader exit, predictable `/tmp` adapter dirs, or orphaned grandchildren.

### U06b — Harden child supervision, pipe bounds, adapter staging & Cargo stream checks
**Status:** `passed within stated profile`. **Depends:** U05, U06. **Findings:** UR16, UR18, UR19.
**Cases:** BLD03/BLD05/BLD07, CPS02, RUN03, PKG07.
**Files:** `umbrella/src/process.rs`, `umbrella/src/adapters.rs`,
`umbrella/src/cargo.rs`, `umbrella/src/main.rs`, `umbrella/src/trust.rs`,
`umbrella/src/cache.rs`.

- **Done (2026-11-27):** `process::run` retains at most `CAPTURE_LIMIT` (8 MiB)
  per stream while draining the rest, reports `stdout_truncated`/
  `stderr_truncated`, and bounds pipe drain with `recv_timeout` (1 s grace,
  then a second group kill and the captured prefix), so an orphan holding a
  pipe cannot wedge the parent. `process::isolate_env` replaces the inherited
  environment with a documented allowlist. `cargo_build` (metadata 120 s, build
  1800 s), `adapters::build_at` (rustc, 600 s), `trust::exports` (`nm`, 60 s)
  and `cache::toolchain_probe` (30 s) all run through `process::run` instead of
  raw `Command::output()`. Adapter scratch uses `staging::Staging` (fresh,
  never reused, pid-scoped; retained only while the mapped image lives, cleared
  at exit) instead of a predictable path plus a directory scan.
  `cargo::select_shared_artifact` refuses a stream whose `build-finished` is not
  `success: true` and a shared filename whose target kind is not `cdylib`;
  `cargo::validate_host_shared_library` refuses a non-ELF / foreign-`e_machine`
  artifact before mapping. The runtime call denial exits `1`, not `2` (`UR18`).
- **Remaining:** `adapters::bind` keeps its `RTLD_GLOBAL` mapping for
  forwarding (U08). `build_environment` still records `RUSTFLAGS`/`RUSTC` and
  `cargo_config_files` still lists configs unless
  `--deny-build-overrides` (`U25`, PKG07) is passed, which refuses both before
  cargo runs; artifact sha256/`DT_NEEDED` binding stays in `U25`.
- **Measured (2026-11-28):** `bash scripts/verify-invariants` on the rebuilt
  bridge → `207 passed, 11 explained gap(s), 0 failed`; `python3
  scripts/test-umbrella --lane build --strict` → **26/26 pass**, exit 0. The
  lane's first run caught three stale expectations (the adapter suite pointing
  at the bridge crate after U10b's extraction, the process pin before U06b's two
  new tests, and a D09 capstd test that predated `open(Kind::Net)` requiring a
  net policy); all three were corrected against the code, not by loosening an
  assertion. U15's `SUITE_UMBRELLA_DRIVER` joined the lane after that run, so a
  full lane now selects 27; the new case was measured alone (1 pass, exit 0).

1. Cap captured stdout/stderr per stream in `process::run` and enforce the
   deadline across pipe drain (`recv_timeout`) so a surviving grandchild holding
   a pipe FD cannot wedge the parent.
2. Route `cargo_build` (`main.rs`), `adapters::build_at`, `trust::exports` (`nm`),
   and `cache::toolchain_probe` through `process::run` with explicit deadlines
   and controlled environment allowlists instead of raw `Command::output()`.
3. Replace `adapters.rs` `temp_dir().join("umbrella-adapters-...")` + `atexit`
   with `staging::Staging`.
4. In `cargo.rs`, require `build-finished` (`success: true`) and `cdylib` target
   kind on matched stream artifacts; reject foreign ELF/non-Linux-`.so`
   artifacts before `dlopen` (`BLD05`); fix `main.rs:761` call denial exit `2` → `1`.

**Accept:** Noisy/hanging grandchild test completes within deadline; `cargo build`
with `build-finished: false` or non-host ELF refuses before mapping; adapter
scratch directories use private `Staging`.

### U07 — Add a fail-closed compile-only CPS artifact contract
**Status:** `implemented with gaps`. **Depends:** U04/U06. **Finding:** UR08.
**Cases:** CPS01/CPS02/CPS05–CPS07. **Files:** `umbrella/src/frontend.rs`,
`umbrella/src/staging.rs`, `lib/Compiler.ml`, `lib/Compiler_cps.ml`,
`lib/CliParser.ml`, `lib/CliEngine.ml`.

- **Done:** `--emit-cps-only` lowers without initializing bridge or executing native code; `frontend::compile` removes `CPS_JIT_ADVISORY`, drops `--allow-all`, threads `--liquid-required` (`D18`), verifies staged paths, byte counts, function counts, and deduplicated `Export` wire signatures.
- **Remaining:** Merge or validate adapter documents across all compiled modules instead of taking only the last module's `adapters` document (shared with U17).
- **Accept:** Bad JIT lowering never becomes runnable; compile-only fixture creates zero runtime/initializer markers.

### U08 — Bind providers explicitly and own loaded-library lifetimes
**Status:** `implemented with gaps`. **Depends:** U04/U05. **Findings:** UR05/UR18/UR20.
**Cases:** LNK01–LNK04, AUT05. **Files:** `umbrella/src/provider.rs`,
`umbrella/src/policy.rs`, `umbrella/src/main.rs`, `umbrella/tests/linking.rs`.
**Reference (`../rust` §3.3):** `rustc_codegen_cranelift/src/driver/jit.rs`
(`dep_symbol_lookup_fn` / per-`JITBuilder` `symbol_lookup_fn` closure +
postorder dylib loading).

- **Done:** `ProviderSet::load` maps `RTLD_LOCAL`, rejects duplicate paths/exports and reserved prefixes (`au_`/`__`/`uk_`/`uz_`), binds exact `dlsym(handle)` addresses into static registry before JIT init, retains handles without `dlclose`.
- **Remaining:** Support multiple explicit providers per project with per-provider ABI records; remove `RTLD_GLOBAL` fallback in `main.rs:744-753` and `adapters::bind` (`adapters.rs:431-432`); replace global symbol state with an instance-scoped resolver closure (following `driver/jit.rs`) or isolate per worker (U23).
- **Accept:** Preloaded conflicting symbols cannot win; multiple providers defining the same symbol refuse deterministically.

### U09 — Scope authorization and injected capabilities per instance
**Status:** `implemented with gaps`. **Depends:** U02/U08. **Findings:** UR10/UR20.
**Cases:** AUT02–AUT04, LNK03. **Files:** `safestos/cranelift/src/{auth,module,cps}.rs`,
`umbrella/src/{project,main}.rs`.

- **Done:** `InstanceContext` + `auth::bind_instance_with_identity` + `auth::enter_caller` + `replace_policy` isolate module A/B snapshots and prevent merged grant escalation on narrowed reload (`D08`).
- **Remaining:** Retire legacy global `safestos_load_auth_manifest` call from `main.rs:378`; add concurrent A/B worker tests (U23); unify handle owner tags with instance IDs.
- **Accept:** Module A never inherits B's grants; narrowed rebind refuses removed grants with `UK-4001`.

### U10 — Generate a versioned checked adapter contract
**Status:** `implemented with gaps`. **Depends:** U04/U05/U07/U08.
**Findings:** UR02/UR05/UR15. **Cases:** ABI03/ABI06, API03.
**Files:** `umbrella/src/{interface,adapters,trust,project,main}.rs`,
`umbrella/tests/{interface,entry,linking}.rs`.

- **Done:** Canonical descriptor text + parser + `rustc`-verified wrapper generation; adapters link admitted provider by absolute `DT_NEEDED`; `trust::verify_signatures` and `trust::verify_descriptor` check pins before `ProviderSet::load`; `--emit-trust-record` outputs deterministic pins; unsupported lifetimes/variadics/layouts refuse.
- **Remaining:** Canonicalize/strip comments before `descriptor_sha256`; support generated Austral `.aui`/`.aum` bindings from schema; close adapter link bloat via **U10b**.
- **Accept:** Signature/descriptor/provider mutations refuse before `dlopen` or native call.

### U10b — Extract lightweight `avm-adapter-rt` runtime crate
**Status:** `passed within stated profile`. **Depends:** U10, U13, U16. **Finding:** UR15 (P0).
**Cases:** ABI03–ABI08, OWN03–OWN09, PKG01/PKG05.
**Files:** **new** `safestos/adapter-rt/Cargo.toml`, `safestos/adapter-rt/src/{lib,adapters,handles,callbacks}.rs`,
`safestos/cranelift/Cargo.toml`, `safestos/cranelift/src/lib.rs`,
`umbrella/src/adapters.rs`, `umbrella/Cargo.toml`.

- **Done:** the three modules moved to `avm_adapter_rt` (`crate-type = ["rlib"]`, deps: `libc` only) and are re-exported by `austral_cranelift_bridge`, so every existing path still resolves. The last-error channel moved with them, and `cranelift_last_error()` reads it. `build_at`/`build_cached` link `libavm_adapter_rt.rlib` resolved from `UMBRELLA_ADAPTER_RT_RLIB`, then the install prefix's `lib/`, then a dev `deps/libavm_adapter_rt-*.rlib`. Generated wrappers reference `avm_adapter_rt::{adapters,handles,callbacks}`. Measured 2026-11-27: cdylib **559 584 B**, build **0.232 s**; adapter-rt suite **35 passed**. All nine acceptance suites pass: `interface` 7, `checked_adapters` 3, `linking` 1, `text_adapters` 3, `callbacks_retained` 3, `either_adapters` 4, `scalar_roundtrip` 3, `either_allocations` 3, `buffer_roundtrip` 4. Reaching them required repairing a pre-existing front-end build break (HEAD was unbuildable): `lib/Compiler_cps.ml` lowered `Memory.store`'s `AU_STORE` embed in expression position to the `Store` *statement*; it now lowers under `MDiscarding`, where a store can be emitted, and the OCaml suite passes (`dune runtest --force`, exit 0).
- **Remaining:** U25 install-prefix/`doctor` packaging; the dev `deps/` fallback is still a glob (pinned to the runtime's name).

1. Move pure adapter runtime modules (`adapters.rs`, `handles.rs`, `callbacks.rs`,
   with no `cranelift`, `cedar-policy`, `rustls`, or `unfer_*` dependencies)
   into `safestos/adapter-rt` (`crate-type = ["rlib"]`) and re-export them from
   `austral_cranelift_bridge` so all existing bridge APIs/tests keep working
   unchanged.
2. Update `umbrella/src/adapters.rs` (`build_at` / `build_cached`) to link
   generated adapter cdylibs against `libavm_adapter_rt.rlib` using an explicit
   staged/configured path (env/manifest/install-prefix, never guessing via
   `current_exe()/deps` globbing).
3. Measure cdylib binary size and compile latency before/after.

**Accept:** Generated adapter cdylib shrinks from ~585 MB to < 1 MB and
compiles in < 2 s; all `interface`, `handles`, `callbacks_retained`,
`scalar_roundtrip`, `buffer_roundtrip`, `checked_adapters`, `either_adapters`,
`either_allocations`, and `text_adapters` suites pass with zero behavior change.

### U11 — Complete scalar conversions and target calling conventions
**Status:** `passed within stated profile`. **Depends:** U10.
**Cases:** ABI04/ABI05. **Files:** `safestos/cranelift/src/adapters.rs`,
`umbrella/src/interface.rs`, `lib/Compiler_cps.ml`, `umbrella/tests/scalar_roundtrip.rs`,
`umbrella/modules/AdapterLive.aum`.
**Reference (`../rust` §3.3):** `rustc_codegen_cranelift/src/abi/{pass_mode.rs,mod.rs}`
(`ArgAbiExt`, `clif_sig_from_fn_abi`, `conv_to_call_conv`) and
`rustc_abi/src/callconv.rs` (`HomogeneousAggregate`) for exact `PassMode` →
Cranelift `AbiParam` / `CallConv` rules.

- **Done:** All 8 scalar types (`Unit`, `Bool`, `I32`, `U32`, `I64`, `U64`, `F32`, `F64`) encoded/decoded with `-0.0`/NaN/infinity bit-preservation, compiler emission + golden descriptors, and live JIT execution (`AdapterLive.aum` + `scalar_roundtrip.rs`).
- **Remaining:** Repeat natively on Linux `aarch64` and `x86_64` in U27 and validate `PassMode` boundaries against `pass_mode.rs` rules.
- **Accept:** Accepted scalar signatures match direct Rust calls bit-for-bit; unsupported signatures refuse.

### U12 — Implement bounded bytes, text and caller-owned output protocols
**Status:** `implemented with gaps`. **Depends:** U10/U11. **Finding:** UR03.
**Cases:** OWN01/OWN02. **Files:** `umbrella/src/interface.rs`,
`lib/{TypingPass,Compiler_cps}.ml`, `umbrella/tests/{buffer_roundtrip,text_adapters}.rs`,
`umbrella/modules/BufferLive.aum`.

- **Done:** `abi buffer 1/2` (`Address`/`Pointer` + length, canary/embedded-NUL/zero-length/SIGABRT negative tests, `BufferLive.aum` live JIT); `abi text 1` (`TextAdapter` `&str` → `String` `(ptr, len)` + `text_adapters.rs`).
- **Remaining:** Wire `TextAdapter` emission into OCaml compiler (`TypingPass.ml`/`Compiler_cps.ml`) and `umbrella/src/main.rs` (UR18); add caller-supplied capacity checks beyond declared length and owned result handles/UTF-8 error reporting; ensure text adapter panics map to structured status rather than aborting.
- **Accept:** Valid binary/UTF-8 roundtrips match direct Rust; malformed lengths/invalid UTF-8 refuse before dereference.

### U13 — Add linear owned Rust values and exact destruction
**Status:** `implemented with gaps`. **Depends:** U10/U12. **Finding:** UR03.
**Cases:** OWN03–OWN05/OWN08/OWN09, LNK05.
**Files:** `safestos/cranelift/src/handles.rs`, `umbrella/src/{interface,adapters}.rs`,
`umbrella/modules/WidgetHandle.{aui,aum}`, `test-programs/suites/025-linear-handles`,
`umbrella/tests/handles.rs`.

- **Done:** `HandleRegistry<T>`, two-word generational handles, `ProviderValue` RAII drop guard, `__new`/`__use`/`__dispose`, generation bump on `adapters::build_next`, linear Austral `Widget` wrapper with negative linearity fixtures (`025-linear-handles`).
- **Remaining:** Allow modules to pass callbacks to `__with` (or equivalent scoped accessor); handle generation exhaustion/overflow test (`OWN05`); decouple handle runtime via **U10b**.
- **Accept:** Compile-negative linearity fixtures fail; runtime stale/foreign handles refuse; drop count equals successful allocations.

### U14 — Enforce borrowed-view validity and Rust aliasing
**Status:** `implemented with gaps`. **Depends:** U13. **Finding:** UR03.
**Cases:** OWN06/OWN07. **Files:** `safestos/cranelift/src/handles.rs`,
`umbrella/src/interface.rs`, `lib/{Common,CstUtil,TypingPass,Monomorphize,Stages,Compiler_cps}.ml`,
`umbrella/modules/WidgetHandle.{aui,aum}`, `umbrella/tests/handles.rs`.

- **Done:** Shared immutable & exclusive mutable `Borrow` claims, `__borrow`/`__view`/`__borrow_mut`/`__write`/`__release` wrappers, `Handle_Ownership` `Write` pragma plumbing, opaque Austral `View` token (`holdView`/`holdViewMut`/`viewRead`/`viewWrite`/`release`).
- **Remaining:** Add Chest/Gem child-replacement invalidation fixture and compiler-negative view-leak/use-after-release fixtures; support multi-word/buffer view writes beyond one 64-bit word; test reentrant overlapping mutation (`OWN07`).
- **Accept:** Stale child access and conflicting mutable borrows refuse before touching freed memory; static vs runtime checks recorded.

### U15 — Handle Result/Option, panic and all execution failures explicitly
**Status:** `implemented with gaps`. **Depends:** U10/U13.
**Finding:** UR11, UR17 (P0). **Cases:** ABI01/ABI06/ABI08, OWN08, CLI06.
**Files:** `umbrella/src/main.rs`, `umbrella/src/interface.rs`,
`safestos/cranelift/src/{handles,lib}.rs`, `lib/{TypingPass,CheckedOptions,Compiler_cps,BuiltInModules,BuiltIn}.ml`,
`umbrella/tests/{checked_adapters,either_adapters,either_allocations}.rs`.
**Reference (`../rust` §3.3):** `rustc_codegen_cranelift/src/{unwind_module.rs,debuginfo/unwind.rs}`
(explains why unwinding across Cranelift JIT frames fails without `.eh_frame`
registration, validating local wrapper `catch_unwind` + U23 worker handling).

- **Done:** `STATUS_OK`/`STATUS_REFUSED`/`STATUS_PANIC` ABI on handle & checked wrappers; `Option[T]`/`Either[L,R]`/`Result[T,E]` typed admission + `__checked` + `__free` ownership-transfer release (`5000/5000` alloc/free verified); `-C panic=abort` child fixture.
- **Remaining:**
  1. ~~**Close UR17 (P0):** Check `cranelift_last_error()` / `JIT_PANIC` after `execute_function` in `umbrella/src/main.rs`~~ **Closed 2026-11-28:** both call sites share `run_entry`, which exits `1` (typed error event) when a panicked entry reports `JIT_PANIC` plus a last-error message; a genuine `i64::MIN` result stays distinguishable. See `docs/umbrella/EXECUTION.md` §U15.
  2. Emit JSON structured stage/status failure events (`CLI06`).
  3. Support aggregate payloads beyond single scalar per case and handle non-matched/nested-expression transfer limits cleanly.
- **Accept:** Every failure has a distinct stage/status; `i64::MIN` domain returns remain distinguishable from `JIT_PANIC` via `cranelift_last_error()`.

### U16 — Add scoped synchronous callbacks safely
**Status:** `implemented with gaps`. **Depends:** U14/U15.
**Cases:** API04–API07, OWN07. **Files:** `safestos/adapter-rt/src/callbacks.rs`,
`umbrella/src/{interface,adapters}.rs`, `umbrella/tests/callbacks_retained.rs`.

- **Done:** `CallbackRegistry`/`CallbackScope`/`CallbackToken`/`CallbackPolicy` (`Lifetime`, `ThreadAffinity`, `Reentrancy`, `ErrorPolicy`); `__with` drops lock across user code; retained `<target>__with__retain`/`__invoke_retained`/`__retire_callbacks` + `subscribe` protocol; generation retirement on `adapters::load_for_jit`.
- **Done (2026-12-16):** `API06` cross-thread refusal is measured under both `ErrorPolicy` values. `a_wrong_thread_refusal_never_retires_a_token_under_either_error_policy` invokes a caller-thread token from another thread under `StatusWord` and `RetireOnPanic`: each run refuses with `WrongThread`, makes zero calls and keeps the token live and usable on the owner thread. `a_cross_thread_panic_is_caught_and_the_error_policy_decides_the_token` runs a panicking `AnyThread` callback from another thread: both policies return `Panicked` and restore the active depth to 0; `RetireOnPanic` retires the token so the owner gets `Retired` and no second jump, while `StatusWord` keeps it live and the owner's next call fails with `Panicked` again. Measured: `cargo test --locked --offline --manifest-path safestos/adapter-rt/Cargo.toml` → **37 + 2 + 2 = 41 passed** (host aarch64); `scripts/test-umbrella`'s Miri/ASan adapter-rt pins moved 39 → 41.
- **Remaining:** Emit `callback` policy and `subscribe` descriptor lines from compiler `Handle_Ownership` pragmas; support Austral first-class/scoped callback invocation beyond host tests.
- **Accept:** Retired/stale/wrong-thread/reentrant tokens refuse before jumping or creating Rust references; callback panics contain cleanly.

### U17 — Build and link a mixed module/workspace graph
**Status:** `implemented with gaps`. **Depends:** U05/U07/U10. **Finding:** UR08.
**Cases:** CPS03/CPS04, API02. **Files:** `umbrella/src/{frontend,main}.rs`,
`lib/{Compiler,CliParser,CliEngine,Vm_plugin}.ml`, `umbrella/tests/entry.rs`.

- **Done:** `frontend::read_module_sources` + cycle/duplicate checks + Kahn topological ordering; `--emit-cps-bundle` emits all modules in one CPS artifact (`EitherProducer`/`EitherConsumer` cross-module test).
- **Remaining:** Support explicit project dependency graphs spanning multiple Rust crates/versions, aggregate adapter documents from *all* compiled modules (not only the last module), and qualified cross-module identity collision detection (`CPS04`).
- **Accept:** Multi-crate + multi-module graphs resolve exact qualified providers regardless of argument order; duplicate short names resolve or fail explicitly.

### U18 — Make cache invalidation and generation replacement correct
**Status:** `implemented`. **Depends:** U08/U09/U13/U17.
**Findings:** UR05/UR10/UR13. **Cases:** RUN07/RUN08, LNK04–LNK06, AUT04, OWN09, API05.
**Files:** `umbrella/src/{cache,adapters,main}.rs`, `safestos/cranelift/src/handles.rs`,
`umbrella/tests/cache.rs`.

- **Done:** Content-addressed `cache.rs` keying front-end artifact, provider cdylib, and adapter crate over full visible inputs; corrupt entries rebuilt; hits still run `trust::verify_*` and `UK-4001`; `load_for_jit` drains older generations' handle tables before retiring callbacks. A directory holding `module.cps` but not yet its record (the window between `store`'s two renames) reads as a miss, not a corrupt entry, so a reader can no longer `invalidate` a concurrent writer's bytes — the provider and adapter halves already had the same `record exists` guard. `RUN08` (2026-12-07): populating an entry holds an exclusive advisory lock on `<cache>/<key>/.lock` (`cache::EntryLock`, `std::fs::File::lock`) for the whole lookup→compile→store sequence, so two invocations that compute one key serialise — one compiles, the rest wait and read a hit — and a refusal's `invalidate` can no longer interleave with another writer's store. The atomic renames remain the corruption defense; the lock is advisory and is not claimed for filesystems that drop it. Measured by `concurrent_runs_on_one_key_compile_once_and_share_the_entry` (8 threads, one 0.1 s compiler: 1 miss, 7 hits, run counter 1, and the shared entry re-validates); with the lock acquire disabled the same test reports 8 misses.
- **Done (2026-12-08):** JIT products closed by documenting worker reuse rather than caching native code. A compiled generation is process-local: it binds symbol addresses resolved at load (`uk_*`/`uz_*`, adapter exports by exact address, the provider mapped for the
  process's instance), every mediated call carries the instance's authority and capability attribution, and it lives in the process arena; the bridge has no serialized code-object format, so a stored image would be a load that skipped symbol binding and the call gate. What is reused instead: the cache's front-end artifact (a warm hit skips `austral` and hands the same CPS to the JIT), and a worker's own generation — `load_generation` compiles once, every `invoke` runs `execute` on that pointer, and a supervised driver hands the CPS to the worker so the entry is compiled exactly once per run. A new supervised invocation recompiles the cached CPS in a new process. Measured: `cargo test --offline --test worker_ipc` → **19 passed** (`the_worker_loads_one_generation_and_serves_invoke` asserts the second invoke is the same entry, not a reload); `cargo test --offline --test cache` → **9 passed**. Documented in `docs/umbrella/EXECUTION.md` §U18 ("JIT products and worker reuse") and §U23 ("JIT compilation reuse").
- **Remaining:** none. Native code is not cached by design (see the done note); a fresh supervised invocation recompiles the cached CPS.
- **Done (2026-12-07):** the provider half of the key now walks the manifests: every `path = "..."` dependency reachable from the crate tree (recursively, cycle-safe) and every `{ workspace = true }` dependency resolved through the nearest `[workspace.dependencies]`, the workspace `Cargo.lock` when it sits above a member directory, and each build script's literal `cargo:rerun-if-changed` files/directories plus `cargo:rerun-if-env-changed` variable values. `hash_root` hashes a directory, a single file or an absent path (so creating a watched file is a new key) and never follows symlinks. The registry is still outside: its bytes are not in the tree and cargo's checksums pin them; a build-script input composed at run time (`format!`/environment interpolation) is skipped and reported as the remaining residue.
- **Accept:** Cold/warm outputs match; concurrent cache runs (`RUN08`) never corrupt entries; drained old handles never resolve in new tables.

### U19 — Enforce actual filesystem capabilities
**Status:** `implemented with gaps`. **Depends:** U09/U13. **Finding:** UR01, UR22.
**Cases:** FS01–FS09, AUT06. **Files:** `safestos/cranelift/src/{capstd_mod,module,lib}.rs`,
`umbrella/src/{project,main}.rs`, `safestos/cranelift/Cargo.toml`,
`examples/modules/cap_fs/run_project.sh`, `scripts/test-umbrella`.

- **Done:** `RootDir` (`O_DIRECTORY | O_NOFOLLOW`) + per-component `openat` walking, per-root `FsRights` (`read`/`write`/`create`/`list`/`delete`/`rename`), `renameat2(RENAME_NOREPLACE)`, cumulative write quota, revocation (`rs_cap_revoke`/`revoke_all`), symlink-swap race test (`400` iterations), project JSON `capabilities.{rights,roots,quota_bytes}`. `FS03` (2026-12-07): non-creating resolution asks the kernel for the whole relative path in one `openat2` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`, falling back to the per-component `openat` walk on a kernel without it, and a read or write of a regular file with more than one hard link is refused before any bytes move (the write preflight runs before `O_TRUNC`, so an outside inode is never truncated). `FS08` (2026-12-07): each root also carries a **live-usage** quota (`RootGrant.live_quota`, project `capabilities.roots[].live_quota_bytes` and `capabilities.state_live_quota_bytes`, manifest `[grants] fs` table `live_quota_bytes`), tracked per root and shared by its handles: a write charges only the growth over the file it replaces, a delete refunds the bytes, a rename inside the root moves none, and a refused write restores the figure before the truncating open — distinct from the cumulative `max_write_bytes`, which still counts lifetime writes and never refunds.
- **Done (2026-12-07):** `FS09` wires `examples/modules/cap_fs/run_project.sh` into `scripts/test-umbrella`'s `e2e` lane: the compiled module runs through `umbrella --project` (the document's grants are the call authority and its `capabilities` block the fs/net authority), the read/write result is compared with the independent `reference.rs`, the ungranted write is refused with `UK-4001` and creates no file, a granted loopback dial reads PONG, and an ungranted dial returns a refusal with a listener that accepts zero connections. The oracle requires the five per-check lines in order plus exit 0, and rejects a transcript that prints only the closing summary. Measured: `python3 scripts/test-umbrella --case FS09 --json` → 1 pass, 29.4 s (host aarch64, with `LD_LIBRARY_PATH` naming the front-end's bridge; without it the host's `austral --version` probe reports the explained front-end gap).
- **Done (2026-12-08):** `capstd_tests.rs` builds and runs offline again. The conflict was `src/bin/netcert.rs`: its only `main` body entry point, `austral_defeq_translate`, is `#[cfg(feature = "unfer-kernel")]`, so a bridge build with `--no-default-features` compiled a bin against an item the build had configured out (`E0425: cannot find function`). The bin now declares `required-features = ["unfer-kernel"]`, which only skips it for builds that cannot have it. Measured: `cargo test --offline --no-default-features --features test-stubs --test capstd_tests` → 6 passed (`capstd_stub_returns_error` included), 0 failed (host aarch64). The capstd-enabled `SUITE_CAPSTD` half now runs offline as well: `cap-primitives` is in the registry (the dependency graph `scripts/capstd-probe` builds pulled it), and `cargo test --offline [--release] --no-default-features --features test-stubs,capstd --test capstd_tests` → 6 passed, 0 failed (measured 2026-12-08 in both profiles), the count `scripts/test-umbrella` pins for `SUITE_CAPSTD`.
- **Done (2026-12-08):** `FS07`'s removed/renamed-root cases, in `capstd_mod::fs_tests`. `a_renamed_root_follows_its_descriptor_not_its_path` renames the granted directory after the set is built and requires the existing handle and a later `open_root` handle to keep reading the inode the set was built on, a write to land in the renamed directory, and a set built afterwards to provision a fresh empty directory at the granted name rather than inherit the moved one. `a_removed_root_keeps_open_handles_and_a_new_set_reprovisions` removes the root's path, requires the descriptor to survive (a later `open_root` lists it empty) and a write to be `NotFound` rather than resurrect the path, has a new set provision the name afresh, and then `revoke_all`s the older set so the surviving handle is `Revoked`. Measured: `cargo test --offline --no-default-features --features cedar,tier1-rs --lib fs_tests` → **18 passed**, 0 failed (host Linux aarch64). Negative control: making `open_root` re-resolve `RootDir::open(label)` instead of cloning the stored descriptor turned both new cases red (and `a_live_quota_tracks_occupancy_and_refuses_before_replacing`, which loses the shared occupancy figure); restored and re-ran 18 green.
- **Remaining:** none for the capstd suite — `SUITE_CAPSTD` is measured offline in both profiles above. The `cap-std`-crate *object* is still not a cell, which is U26's measured limit, not this card's.
- **Accept:** Outside sentinels stay unchanged across traversal/symlink/hardlink/race/quota tests; denied operations return exact reason (`CAP_ERR_REFUSED`/`CAP_ERR_REVOKED`).

### U20 — Implement bounded network capabilities
**Status:** `implemented with gaps`. **Depends:** U09/U13/U19.
**Cases:** NET01–NET06. **Files:** `safestos/cranelift/src/{netstd_mod,capstd_mod,module,lib}.rs`,
`umbrella/src/{project,main}.rs`, `safestos/cranelift/tests/fixtures/tls/`.

- **Done:** `NetPolicy` (endpoints, CIDR `IpNet`, `rustls`+`ring` trust anchor, bounded deadlines), `rs_cap_net_{dial,read,write,shutdown,unsupported}`, zero-accept denied listener test, DNS-rebinding range check, TLS identity verification, HTTP redirect re-check, manifest swap narrowing, project `capabilities.network`.
- **Done (2026-12-08, the binary-level dial):** the `umbrella --project` network dial is already measured by `FS09`'s e2e case (`examples/modules/cap_fs/run_project.sh`, stages 3–4): a granted loopback endpoint reads `PONG`, and the same dial with no `capabilities.network` block returns a refusal while its listener accepts **0** connections — so the earlier "full binary-level dial" item is retired, not re-implemented.
- **Landed (resolver bound):** `netstd_mod::resolve_within` runs `getaddrinfo` on its own thread and stops waiting at the policy deadline, so a slow lookup cannot stall a dial; the thread itself exits when the lookup returns.
- **Done (2026-12-09, NET05):** every capability handle is `(generation << 32) | index`, where the generation comes from a process-wide counter incremented once per `InstanceCaps`. `split_handle` refuses a token whose generation is not this set's before any table lookup, so a socket token reused by a sibling instance with the same module name (its table also starts at 1) — or by a reloaded instance — is refused by generation instead of resolving to the new set's handle; `close`, `revoke`, `settle`, and every fs/net verb go through it. Measured: `cargo test --offline --no-default-features --features test-stubs,capstd --lib net_tests` → **8 passed**, including `a_socket_token_from_another_instance_generation_is_refused` (the sibling's token differs, the reused token is refused with a `generation` message, and the issuing set still dials and reads `pong`); with `split_handle`'s comparison disabled the same test fails. `--test capstd_tests` → **6 passed**.
- **Remaining:** an explicit proxy-hop fixture (`NET03`) — a hop today is only a new dial through the same policy, and no proxy transport exists to test; and reclamation of a resolver thread whose `getaddrinfo` never returns, which the platform does not offer portably (the caller is already unblocked, so the residue is a leaked thread on a wedged lookup).
- **Accept:** Denied endpoints accept 0 connections; DNS rebinding/redirects/TLS mismatches/UDP-listen-raw refuse with typed errors.

### U21 — Expose useful ordinary Rust libraries through checked adapters
**Status:** `implemented with gaps`. **Depends:** U11/U12/U13/U14/U15/U17/U19/U20.
**Cases:** API01–API03, ABI06. **Files:** `umbrella/src/{interface,cli,main}.rs`,
generated Austral bindings, local adapter crates, `umbrella/tests/text_adapters.rs`.

- **Done:** `--descriptor-document` with `--emit-wrappers` / `--build-wrappers --provider` builds loadable `libumbrella_adapters_1.so`; `abi text 1` (`TextAdapter`) verified in `text_adapters.rs`; `TextAdapter` is parsed, reported (`kind: "text"`) and wrapped on the module run path (`front_end` + step 3.5), so the driver no longer drops an `abi text` block (UR18, 2026-11-28).
- **Done (2026-11-28):** `umbrella/tests/ordinary_library.rs` (harness case `SUITE_UMBRELLA_ORDINARY_LIBRARY`) builds an ordinary Rust library behind generated scalar/buffer/text wrappers: a free function, an inherent method, a `Drop` that runs exactly once, a concrete generic over `String`, an owned `Vec<String>`, a capability-aware read (`rs_cap_read`) beside a labelled trusted-ambient read, and a trusted-ambient loopback client. Every value is compared with a direct Rust oracle; the traversal is refused and the wrapper-rendered float return crosses by bits.
- **Remaining:** Emit `abi text` blocks from the compiler (Austral has no text type yet, so this needs a typed surface, not just a descriptor); generate Austral `.aui`/`.aum` bindings from schema (the demo drives the Rust wrapper half only).
- **Accept:** Generated Austral + Rust wrappers perform genuine library calls matching a direct Rust oracle; all unsafe seams documented and boundary-tested.

### U22 — Replace the prototype demo with a real capability workflow
**Status:** `implemented with gaps`. **Depends:** U01/U16/U21. **Finding:** UR01, UR23.
**Cases:** HAR02, FS01/FS04, NET01, AUT02/AUT03.
**Files:** `examples/modules/cap_fs/`, `examples/modules/rust_kv/`,
`lib/Compiler_cps.ml` (`__embed$2` fix), `umbrella/` project demo.

- **Done:** `examples/modules/cap_fs/` executes `CapFs.aum` through `modhost` with `rs_cap_open_root`/`rs_cap_read`/`rs_cap_write`, matching an independent `rustc` oracle under input perturbation while refusing `../outside/sentinel.txt` and `UK-4001` missing grants.
- **Remaining:**
  1. **UR23 closed (2026-11-28):** `module.cps` is regenerated after the
     lowering repair, contains no `__embed`, and `run.sh` passes all four
     checks against the `rustc` oracle. The committed CPS had also gone stale
     behind a new parse error (`while offset + 8 <= length` is not in this
     grammar, whose comparison operands are atomic), fixed by parenthesising
     the sum; `gen_cps.sh` now reproduces the artifact.
  2. **`umbrella --project` closed (2026-11-28):** `examples/modules/cap_fs/run_project.sh` drives the same compiled module through the project document (pinned provider admitted by `ProviderSet`, granted fs read/write matching `reference.rs`, `UK-4001` grant denial) and runs `NetProbe.aum`'s capability-aware loopback dial, including a denied dial that the listener never accepts. Project `grants` now build the call-authority engine for a `--project` run (U08/U22). **Scoped callback remains:** no module-facing callback ABI exists, so it is not measurable from an Austral module yet.
  3. **Closed (2026-11-28):** `examples/modules/rust_kv/run_demo.sh` is the real workflow (`RustKv.aum` + ordinary `kvlib.rs` provider through `umbrella --project`, matched against `reference.rs`, perturbed, traversal refused, `rs_cap_write` denial), and `HAR02` now requires exit 0, the measured lines and a marker written only after the checks — while still rejecting the old printed transcript and an `echo PASS` mutant.
- **Accept:** One `rust_kv` / `umbrella` workflow executes real positive & negative fs/net/callback paths matching an independent Rust oracle under perturbed inputs.

### U23 — Supervise native workers and bound execution
**Status:** `implemented with gaps`. **Depends:** U06b/U09/U15.
**Findings:** UR09/UR11/UR20. Lane evidence (2026-11-29): `--lane build`
30/30 cases, with `SUITE_CAPSTD` passing on the single re-run the harness's
1800 s case cap forced on a cold release build (the case then takes 447 s).
Gaps: the callback-deadlock fixture is unreachable (no module-facing callback
ABI, U22). A multi-module run is one U17 CPS bundle and runs in one worker
generation (step 35); mTLS client authentication (project and manifest paths)
landed in step 36; `revoke_all` has a module-facing verb (step 34); the
generation identity names the provider and adapter digests and `invoke-if`
enforces it (step 33).
**Cases:** RUN01–RUN03/RUN06, API06. **Files:** **new** `umbrella/src/worker.rs`,
worker binary/IPC framing, invocation state, crash/timeout fixtures.

- **Done (step 1, 2026-11-28):** `umbrella/src/worker.rs` defines the IPC frame
  contract — `AWKR` magic, version, kind, instance identity and a declared
  payload length bounded by `MAX_PAYLOAD` (1 MiB) *before* allocation. `decode`
  returns the consumed extent so a reader parses a sequence, distinguishes
  `Incomplete` from invalid, and refuses a frame minted for another instance.
  Seven unit tests cover round trip, every short prefix, the over-limit header
  with no payload bytes, the exact boundary, bad magic/version/kind and identity
  refusal in both directions.
- **Done (step 2, 2026-11-28):** `worker::serve` is the worker-side loop over
  `Read`/`Write`: one request gets one response under the same identity, a
  heartbeat is answered without dispatch, a handler refusal is a `refused:`
  response the loop survives, and a foreign frame never reaches the handler.
  The declared length is refused before its payload is read and a reply above
  `MAX_PAYLOAD` is refused with nothing written. 13 worker tests in total. The
  parent-side deadline/group-kill/reap already exists as `process::run` (U06b).
- **Done (step 3, 2026-11-28):** the client half, `worker::request`, sends a
  `Request`/`Heartbeat` and reads its one matching reply, refusing a
  client-sent `Response` before it reaches the wire and reporting a missing
  reply as `Closed` rather than an empty answer. `read_frame` is shared by both
  directions (a partial header/payload is an error, a clean EOF is `None`). The
  error type is `WorkerError` now that both ends use it. A real
  `UnixStream::pair` test drives client and `serve` together: 15 worker tests.
- **Done (step 4, 2026-11-28):** `umbrella/src/bin/umbrella_worker.rs` is the
  worker process (`--instance <u64>`, frames on stdin/stdout).
  `umbrella/tests/worker_ipc.rs` starts it in its own process group and measures
  a round trip, a handler refusal that keeps the worker up, a clean EOF exit 0,
  a foreign-instance frame that exits non-zero with no reply, an oversized
  header refused with no payload, and a group kill that leaves no worker. This
  exposed a real bug: `serve` never flushed, so a line-buffered stdout withheld
  reply frames; every reply is flushed now. Harness case
  `SUITE_UMBRELLA_WORKER_IPC` (pin 4).
- **Done (step 5, 2026-11-28):** `worker::call` is the parent half: it starts a
  worker in its own process group with `--instance`, exchanges one authenticated
  request under a hard deadline, kills the **group** on timeout and reaps it,
  and reports a worker that dies without replying as `Exit { code, stderr }`.
  A stuck worker is bounded (300 ms deadline, <5 s wall) and a crashing worker
  reports its status and diagnostics. One request per process follows U23's
  one-generation-per-worker rule; there is no session reuse. The suite is now
  7 tests, harness pin 7.
- **Done (step 6, 2026-11-28):** the worker loads **one** CPS generation before
  its first frame (`--cps <file> --entry <name>`) and serves `invoke` through
  the driver's own strict `compile_entry_i64` path and UR17's panic rule (a
  `JIT_PANIC` with an error message is a failure; a bare `i64::MIN` is a
  value). Without a generation, `invoke` is a refusal while `status` still
  works. Measured with a hand-built CPS: `invoke` returns 42 twice through the
  same generation. Suite now 9 tests, harness pin 9. Generation swap, native
  crash/initializer fixtures and driver wiring remain (crash fixtures, effect
  accounting and generation identity landed in steps 7–9).
- **Documented (2026-12-08):** JIT compilation reuse. `load_generation` compiles
  the worker's one generation once before the first frame and every `invoke`
  calls `execute` on that pointer, so one JIT compile is amortised over the
  requests that worker serves. A supervised driver hands the CPS to the worker
  and returns after `run_supervised` before the parent's `jit_compile` calls, so
  the entry is compiled exactly once per supervised run, in the worker. Native
  code is not cached across processes: a compiled generation binds load-time
  symbol addresses (`uk_*`/`uz_*`, adapter exports by exact address, the provider mapped for the
  process's instance), carries the instance's authority/capability
  attribution, and lives in the per-process 4 GiB arena; the bridge has no
  serialized code-object format, so a stored image would be a load that skipped
  symbol binding and the call gate. What crosses runs is the front-end cache's
  CPS bytes, which a new worker recompiles. Measured: `cargo test --offline
  --test worker_ipc` → 19 passed (`the_worker_loads_one_generation_and_serves_invoke`:
  the second invoke is the same entry, not a reload); `cargo test --offline
  --test cache` → 9 passed. Stated in `docs/umbrella/EXECUTION.md` §U23 ("JIT
  compilation reuse") and §U18 ("JIT products and worker reuse").
- **Done (step 7, 2026-11-28):** `call_with` passes worker arguments while the
  parent still supplies the instance identity. Hand-built CPS modules measure
  three native faults through a real worker: `while (1) {}` is a `Timeout`
  (300 ms, parent returns <5 s), `i64::MIN - 1` aborts (`SIGABRT`, `code:
  None`, never a wrapped value) and `*0` faults (`SIGSEGV`, `code: None`). No
  fault becomes a reply or a hang. Suite now 12 tests, harness pin 12.
- **Done (step 8, 2026-11-28):** failure before vs after an external effect is
  accounted, since the parent cannot observe effects directly. The worker
  flushes `umbrella-worker: entered generation` to stderr immediately before
  native code runs (`ENTERED_MARKER`), and the parent reads stderr on the
  timeout path as well; `Timeout`/`Exit` now carry `entered`. Measured: a
  generation that fails to load is `Exit { code: Some(1), entered: false }` (no
  effect possible, retryable), while the infinite loop is `Timeout { entered:
  true }` and the abort/null-deref are `Exit { code: None, entered: true }` (an
  effect may have been applied, so no retry). Suite now 13 tests, harness pin
  13. The marker is a boundary, not proof: it is diagnostics, not authenticated
  data, and providers are not installed in the worker yet, so "effect" today
  means native entry.
- **Done (step 9, 2026-11-28):** generation identity, which is what makes a
  swap observable: `generation` answers `entry=<name> cps=<sha256>`, the digest
  being the bridge's own `austral_cps_fingerprint` over the bytes it compiled
  (not a parent-side hash of the file). Two different CPS modules give different
  digests, and a worker without `--cps` answers `none`. The worker never reloads
  in place, so a swap is a new process with a new digest. Suite now 14 tests,
  harness pin 14. No driver-side consumer yet; adapters/providers are not   part of the identity because none are installed.
- **Done (step 10, 2026-11-28):** driver wiring — `umbrella --supervised
  [--deadline-ms N]` hands the entry's CPS to the worker beside it instead of
  compiling and running it in-process. Measured with the real binary: `RESULT
  7` from a real invocation, the in-process `entry … compiled, executing`
  marker absent and `runs in a supervised worker` present; an infinite loop at
  `--deadline-ms 300` exits non-zero with `did not reply within … after entering
  its generation` in <5 s; `--deadline-ms` without `--supervised` is a usage
  error (exit 2). A project document is refused (capabilities are installed
  in-process only) and a multi-module bundle is refused (one generation per
  worker); adapters/providers are not refused, so a module calling one fails at
  worker load with the JIT's unresolved-symbol error. New harness case
  `SUITE_UMBRELLA_SUPERVISED` (3 tests); `cli` suite 20 tests.
- **Done (step 11, 2026-11-29):** the worker maps adapter cdylibs before it
  loads its generation: repeatable `--adapter <cdylib>` goes through
  `policy::dlopen` (`RTLD_NOW|RTLD_GLOBAL`, the driver's no-document mapping,
  so the JIT's global resolver sees the same symbols), and a mapping failure
  exits 1 before any frame is served. Three `rustc`-built fixtures measure it
  through the worker's own load path: a `.init_array` initializer that writes a
  marker file (positive control — the file exists only if the worker ran the
  constructor), a constructor that never returns (`Timeout { entered: false }`
  in <5 s, because the hang is inside `dlopen` and no generation exists yet),
  and an absent library (`Exit { code: Some(1), entered: false }` naming the
  path). Suite now 17 tests, harness pin 17. The driver does not pass
  `--adapter` yet, and exports are mapped for their initializer/global symbols
  rather than registered by exact address (`adapters::load_for_jit`), so a
  capability-aware supervised run is still the next step; callback deadlocks
  remain unreachable until a module-facing callback ABI exists (U22).
- **Done (step 12, 2026-11-29):** the driver now hands the worker both the
  authority and the mediated artifact. In a supervised run it builds the
  adapter crate but does **not** map it (mapping it in the driver would run its
  initializer in the process the worker exists to keep native code out of), and
  `run_supervised` passes `--adapter <crate>` together with the run's
  `--manifest`. The worker installs that manifest with
  `safestos_load_auth_manifest` before it maps anything or compiles the
  generation, so every gated call is decided by the document the driver
  preflighted instead of by an absent engine (which denies); a manifest the
  loader rejects exits 1 before serving. Measured end to end with a tiny
  `rustc`-built provider crate and a hand-built CPS calling
  `rs_narrow__adapter`: with the grant, `RESULT 7` and the driver's stderr says
  the worker maps the wrappers (and never `built and loaded`); with a different
  grant, the worker refuses the call (`UK-4001 … rs_narrow__adapter`) and the
  run exits non-zero. Supervised harness case pin now 5; `worker_ipc` stays 17.
  Project documents are still refused (capabilities are installed in-process
  only), so grants reach the worker only as `--manifest`; exports are mapped
  globally rather than registered by exact address, and for a no-document run
  the driver still maps the provider before the front end, so that provider
  initializer runs in both processes.
- **Done (step 13, 2026-11-29):** exact-address adapter exports in the worker.
  `adapters::register_exports` is the registration half of `load_for_jit`
  (symbol list in, `dlsym` scoped to one image, collision check, then
  `register_static_symbol`) now shared by both; the worker's `--adapter` entry
  carries the exports named by the following `--adapter-exports`, and
  `load_adapters` registers them after mapping and before the generation is
  compiled. The driver's `build_adapters` returns the built crate's export list
  and `run_supervised` passes `--adapter <crate> --adapter-exports <a,b,…>`.
  Measured with a decoy control: two cdylibs export the same probe (99 / 7), the
  decoy is mapped first, and the same CPS returns `99` without registration but
  `7` with it — so the exact address, not global first-match, answers. A symbol
  the image does not export exits 1 before serving; `--adapter-exports` without
  a preceding `--adapter` and an empty symbol are usage errors. `worker_ipc`
  suite now 19 tests (harness pin 19), supervised 5. Libraries stay mapped
  globally because that scope is what lets a word-native `rs_*` call reach its
  provider through the adapter's `DT_NEEDED`; the provider itself is not
  registered by address, and the worker keeps no retirement/drain hooks since
  it loads one generation by construction.
- **Done (step 14, 2026-11-29):** a project document is supervised instead of
  refused. `project::{auth_engine, bind_instance, install_capabilities}` are the
  shared pieces (the in-process run now calls them too, so its transcript is
  unchanged); the worker's `--project` loads the document, builds the grant
  engine (a separate `--manifest` still wins, as in the driver), binds its
  instance, enters the caller scope and installs the capability set before any
  library is mapped or compiled; a failure exits 1 before serving. `--provider`
  + `--provider-exports` maps the admitted cdylib with `ProviderSet::load`
  (`RTLD_LOCAL`, exact-address registration). The driver no longer refuses
  `--supervised` with a document, no longer maps the provider itself for such a
  run, and passes `--project`/`--provider`/`--provider-exports`. Measured: a
  document admitting a `rustc` cdylib by sha256, granting `rs_add` and declaring
  capabilities yields `RESULT 7` from a supervised worker and creates the state
  directory (proof the install ran there); a document whose network trust anchor
  is absent parses and preflights but fails in the worker's
  `install_capabilities` with `cannot construct capabilities`. Supervised suite
  now 7 tests (harness pin 7); entry 12, policy 6 and the library's project tests
  16 still pass. Multi-module bundles remain refused, and a no-project run still
  maps its provider in the driver because it has no declared exports to hand
  over.
- **Done (step 15, 2026-11-29):** a capability verb is exercised through the
  supervised worker, not just its installation. A hand-built CPS does
  `{ let h = rs_cap_dir_open(); return rs_cap_close(h); }`; through the project
  path it returns `RESULT 0`, so the worker's installed table answered the open
  with a live handle and accepted its close. The control removes `capabilities`
  from the same document while leaving both verbs granted: the calls compile and
  the same CPS returns a negative code, so the success is the table and not any
  installed-looking setup. Supervised suite now 8 tests (harness pin 8); no
  production source changed. The pair takes no buffers, so `rs_cap_write`/
  `rs_cap_read` with paths and a network verb remain fixtures to add.
- **Done (step 16, 2026-11-29):** the supervised worker binds the provider from
  the document's *declared ABI*, not the trusted pin list. `project::
  declared_provider_abi` returns the `rs_*` grants that are not generated
  wrappers and that the library defines; the driver passes only `--provider
  <path>` and the worker computes the list itself, mapping through
  `ProviderSet::load` when it is non-empty and through the new
  `ProviderSet::map_only` (map, register nothing) when the document grants no
  provider call. `provider_exports` in the driver composes the same function and
  still includes the trusted pin list for the in-process path, whose behaviour
  is unchanged. Measured by a unit test that feeds the ABI a pinned-but-ungranted
  symbol, a bridge verb and a wrapper (only the granted provider symbols come
  back), by a `map_only` unit test (mapping registers nothing), and end to end:
  the capability-verb supervised test now grants no provider symbol (`rs_add` is
  only the artifact pin), so it exercises `map_only`, and `RESULT 0` still comes
  from the installed capability table. Lib 157, supervised 8, entry 12, policy 6,
  harness pass.
- **Done (step 17, 2026-11-29):** `rs_cap_write`/`rs_cap_read` with real path and
  data buffers through the supervised worker. The hand-built CPS builds
  `note.txt` as a `Span` constant (`0x21`), decomposes it with `__slot_get` into
  data pointer and size, stores a known 64-bit word in an `au_calloc` buffer,
  calls `rs_cap_write(handle, path_ptr, path_len, data_ptr, 8)`, then reads the
  file back into a second buffer and returns that buffer's first word. Through
  the project path the run returns `RESULT 72623859790382856`, the value only a
  real read-back can produce, and the test independently compares
  `state/note.txt` with `word.to_le_bytes()` via `std::fs` — the filesystem, not
  the module, is the oracle for the write. The control removes `capabilities`
  while leaving all three verbs granted: the same CPS then returns a different
  value and creates no file, so the round trip needed the installed table.
  Opening with `read,write` alone fails at creation (`-5`), which is the rights
  check firing; the fixture grants `create,read,write`. Supervised suite now 9
  tests (harness pin 9); no production source changed. One 8-byte word is
  written (the JIT moves words, not bytes), and a network verb and root-index
  open remain fixtures to add.
- **Done (step 18, 2026-11-29):** a declared root is opened **by index** through
  the supervised worker. The document declares
  `roots: [{path: "data", rights: "create,read,write"}]`; the hand-built CPS
  calls `rs_cap_open_root(1)` (no path crosses the boundary), writes a known
  word to `note.txt` under it, reads it back and returns it, so the run prints
  the word and the test compares `state/data/note.txt` with its little-endian
  bytes. The inspection that made the test honest: an approved root lives
  inside the instance's state directory (`state/data/`), not beside the
  document, so the assertion is about the real containment boundary. Controls:
  the same root with `read` only opens a handle but refuses the write (no file,
  no round-trip word), and `rs_cap_open_root(9)` returns a negative code, so a
  module can pick among approved roots but cannot invent one. Supervised suite
  now 10 tests (harness pin 10); no production source changed. Only the
  directory root kind is exercised; a network verb remains the next fixture.
- **Done (step 19, 2026-11-29):** a granted loopback dial through the supervised
  worker. The document's `capabilities.network` block approves
  `127.0.0.1:<port>`; the hand-built CPS opens a net capability, dials that
  endpoint, writes `PING`, reads the reply and returns its length. The test
  binds a real listener before the run, asserts it received exactly `PING` and
  replied `PONG`, and only then accepts `RESULT 4` — the peer, not the module,
  is the oracle that bytes crossed the socket. The control removes only
  `capabilities.network` while leaving all five verbs granted: the run returns
  a negative code and a second non-blocking listener is never accepted, so the
  refusal is the missing policy rather than a denied symbol. Supervised suite
  now 11 tests (harness pin 11); no production source changed. Plain TCP only
  (`tls = 0`); TLS, the peer/send/query verbs and non-loopback `allow_ips`
  remain unexercised.
- **Done (step 20, 2026-11-29):** the worker's address-space bound — the
  `rlimit` half of requirement 2 that was missing entirely. `worker::Limits {
  address_space_bytes }` is applied as `RLIMIT_AS` in a `pre_exec` hook (one
  syscall between fork and exec, so the worker cannot raise it again), and
  `--supervised --worker-memory-mb <n>` is the driver knob; the flag without
  `--supervised` is a usage error (exit 2) and the worker line reports the bound
  it applied. Measured with one generation that calls `au_calloc(1, 8 GiB)` and
  reads the first word: unbound it prints `RESULT 0` (the control), under a
  6144 MiB cap it exits without replying *after entering* its generation (the
  allocation fails, the null read faults), and under 128 MiB it exits *before*
  entering — because the JIT reserves 4 GiB of address space for its arena, a
  finding worth keeping: any useful cap must exceed the arena, and a smaller one
  is a load-time failure, not a runtime one. Both sides of the effect boundary
  are therefore exercised by a limit rather than only by crashes. Supervised
  suite now 12 tests (harness pin 12); `RLIMIT_CPU` is deliberately not set
  (the deadline bounds time) and disk stays bounded by the state-dir quota.
- **Done (step 21, 2026-11-29):** the peer allowlist and the `send`/`query`
  pair through the supervised worker. The document states
  `capabilities.peers: ["sink"]` (plus a `network` block, since that is what
  makes `rs_cap_net_open` issue a `Net` handle at all); the hand-built CPS opens
  the handle, builds the peer id and a `PING` payload as `Span` constants,
  decomposes both with `__slot_get` and calls `rs_cap_send`, returning the
  request id. The run prints `RESULT 1` — the first id a fresh handle assigns —
  and `state/sink.log` does not exist, because nothing in a worker settles a
  request: a queue entry is not a delivery. A second CPS returns
  `rs_cap_query(net, id, 0, 0)` instead and prints `RESULT 0`, the pending
  state. The control changes only the peer list (to `["other"]`): the same CPS
  now names `sink`, which the document did not approve, and `send` refuses it
  with `-4` (`CAP_ERR_BAD_ARG`) before any request exists, still with no sink
  file. Supervised suite now 13 tests (harness pin 13); no production source
  changed. TLS (`tls = 1`) and a non-loopback `allow_ips` refusal remain
  unexercised, and a settled request (a transport, or the demo sink's
  `settle`) is still only reachable from the bridge's own tests.
- **Done (step 22, 2026-11-29):** the address-range half of the network
  authority. A project document can approve an endpoint by name while the
  address it resolves to lies outside every approved range, and the dial is
  refused **before** a socket is opened: with
  `endpoints: ["127.0.0.1:<port>"]` and `allow_ips: ["10.0.0.0/8"]` the
  supervised run of `ping_loopback` returns `-5` (`CAP_ERR_REFUSED`) and a
  non-blocking listener on that exact port is never accepted. The control
  rewrites only the range list to `127.0.0.1`; the same CPS then completes the
  ping (`RESULT 4`, listener saw `PING` and replied `PONG`), so the refusal is
  the range and not a listener that never worked. The endpoint list is
  unchanged between the two runs, and the endpoint-approval check and the
  range check share the `Denied`/`-5` code, so the test's oracle for "which
  check fired" is the document difference plus the unaccepted socket rather
  than the code alone. Supervised suite now 14 tests (harness pin 14); no
  production source changed. TLS (`tls = 1`) is the one network mode left
  unexercised through the worker.
- **Done (step 23, 2026-11-29):** the TLS mode, through the worker. The test
  generates a CA and a server certificate for `127.0.0.1` with `rcgen` (already
  a dev-dependency; the anchor is written as DER, which `certs_from_pem`
  accepts), serves `PONG` from a `rustls` listener in the test process, and the
  document points `capabilities.network.ca` at the anchor. The supervised run of
  `ping_loopback(port, 1)` returns `RESULT 4`, and the listener only gets that
  far by completing the handshake and reading `PING` through a
  `rustls::StreamOwned`, so the value is a real encrypted round trip rather
  than a plaintext one. The control drops only the anchor: `dial_only(port, 1)`
  — a CPS that returns the dial's own code, because a full ping masks it behind
  the refused read (found while writing this fixture: `-5` was the read, not
  the dial) — reads `-10` (`CAP_ERR_TLS`), and a second non-blocking listener on
  the approved port is never accepted, so a missing anchor is a refusal and
  never a downgrade. Supervised suite now 15 tests (harness pin 15); no
  production source changed. The fixture trusts one IP SAN; an expired chain is
  not exercised through the worker, and mutual TLS through a project document is
  still untried (name mismatch moved to step 24).
- **Done (step 24, 2026-11-29):** hostname verification through the worker, the
  other half of what a trust anchor means. The document from step 23 is reused
  unchanged — same approved endpoint, same approved range, same verbs — and the
  server certificate is still signed by the anchor's CA and still well-formed;
  the only difference is its single SAN, `127.0.0.2`, while the module dials
  `127.0.0.1`. `dial_only(port, 1)` returns `-10` (`CAP_ERR_TLS`) and the peer's
  own `rustls::StreamOwned` sees the read fail, so the `-10` is the client's
  hostname check refusing a CA-valid certificate rather than the listener being
  unreachable. `tls_identity` now takes the SAN as a parameter (the step-23 test
  passes `127.0.0.1`), which is what makes the two cases differ in one value;
  the matched case still returns `RESULT 4`. Supervised suite now 16 tests
  (harness pin 16); no production source changed. An expired chain and mutual
  TLS remained the gaps left by this step; the chain moved to step 25.
- **Done (step 25, 2026-11-29):** the validity half of certificate checking
  through the worker. `tls_identity_with(dir, san, expired)` gives the server a
  leaf whose name matches the dial (`127.0.0.1`) and whose chain ends in the
  document's anchor, but whose window is 2020-01-01…2020-12-31; the CA stays
  valid 2019–2031, so the leaf's expiry is the only defect. Date construction
  uses `rcgen::date_time_ymd`, so no dependency was added. The supervised run of
  `dial_only(port, 1)` returns `-10` (`CAP_ERR_TLS`) and the peer's read fails,
  so validity is checked rather than inferred from chain presence; if rustls
  ignored validity the handshake would succeed, the peer would read `PING`, and
  the run would return a non-negative code. Supervised suite now 17 tests
  (harness pin 17); no production source changed. Mutual TLS through a project
  document is the one capability-adjacent transport path left untried, and it
  needs a production change (the bridge builds its client config with
  `with_no_client_auth()`), not a fixture.
- **Done (step 26, 2026-11-29):** the per-operation network deadline, as a read
  bound rather than a dial bound. The document's block carries
  `timeout_ms: 300` (`project_with_timeout`); the test's listener accepts the
  dial and then holds the socket for 1.5 s without reading or writing, so the
  module's `rs_cap_net_read` hits the socket timeout. `ping_loopback(port, 0)`
  returns `RESULT -9` (`CAP_ERR_TIMEOUT`) while the run's `--deadline-ms` is
  30 s, so the code is the document's deadline inside the worker, not the
  parent killing the process; a peer that closed instead would give a clean
  zero-byte read (`RESULT 0`), and an unbounded read would leave no `RESULT` at
  all. A loose elapsed assertion (< 10 s) only guards that boundary. Supervised
  suite now 18 tests (harness pin 18); no production source changed. The dial
  deadline and the write deadline share the same policy value and are not
  separately exercised.
- **Done (step 27, 2026-11-29):** the disk quota, through the worker. The
  document's `quota_bytes` is set to 12 (`project_with_quota`); the module writes
  the same 8-byte file twice, and `write_twice` returns the *second* write's
  code, so `RESULT -6` (`CAP_ERR_TOO_LONG`) is the quota refusing after the first
  write was charged. The charge precedes opening the descriptor, so the file
  still holds the first word — checked with `std::fs`, not through the module.
  Control: the same CPS against the same document with `quota_bytes: 4096`
  returns `RESULT 8` and the file is written, so `-6` is the quota and not a
  broken verb. Supervised suite now 19 tests (harness pin 19); no production
  source changed. The quota is cumulative per capability set and never refunds a
  delete; only the refusal path is exercised here, not that accounting across
  several files.
- **Done (step 28, 2026-11-29):** path confinement. The module hands
  `rs_cap_write` the literal `../escaped.txt` through the directory capability;
  the bridge's `components` check refuses any `..` component before opening
  anything, so the answer is `RESULT -5` (`CAP_ERR_REFUSED`, `FsError::Escape`'s
  code) and `dir/escaped.txt` — one level above the granted `state/` — does not
  exist. The control writes `note.txt` through the same handle: `RESULT 8` and
  the bytes land under `state/`, so the refusal is the path, not the verb.
  Supervised suite now 20 tests (harness pin 20); no production source changed.
  Absolute paths, NUL bytes and symlinks are refused by the same `components` /
  `open_final` code and are not separately exercised through the worker.
- **Done (step 29, 2026-11-29):** revocation of a handle the module holds. The
  CPS writes `note.txt`, calls `rs_cap_revoke` on its own directory handle, then
  writes again; the second write is `RESULT -8` (`CAP_ERR_REVOKED`, from
  `with_fs_handle`'s `entry.revoked` branch) and the first write's bytes are
  still on disk, because revoking withdraws the authority rather than undoing
  the work. The control runs the same two writes without the revoke and gets
  `RESULT 8`, so `-8` is the withdrawal and not the repeated write. Supervised
  suite now 21 tests (harness pin 21); no production source changed. Only the
  module-assisted handle revoke is exercised; `revoke_all` (the instance's whole
  set, e.g. on unload or hot-swap) has no module-facing verb and would need a
  driver-level event.
- **Done (step 30, 2026-11-29):** an unprovided network operation. The module
  calls `rs_cap_net_unsupported("udp")` against a document whose block grants
  outbound TCP: `RESULT -11` (`CAP_ERR_UNSUPPORTED`), a named answer rather than
  a library default. Two controls separate the three answers: an unknown word
  (`smtp`) is refused as a non-operation (`-5`, `NetError::Denied`), and the same
  CPS with the `network` block removed gets `-5` because there is no policy to
  consult — so `-11` is a policy decision, not a blanket refusal. Supervised
  suite now 22 tests (harness pin 22); no production source changed. The verb is
  answered, not attempted: the test shows the documented refusal, not that a UDP
  or listen request would otherwise have been served.
- **Done (step 31, 2026-11-29):** a path the module deleted. One generation
  writes `note.txt`, calls `rs_cap_delete` on the same handle, then reads the
  name back: `RESULT -7` (`CAP_ERR_NOT_FOUND`, the code `FsError::NotFound`
  maps to), so the delete is visible to the next verb instead of leaving a
  cached copy. The oracle is the filesystem: `state/note.txt` does not exist
  after the run and nothing else removed it. The control is the identical
  write-and-read generation without the delete — `RESULT <word>` and the bytes
  on disk — which is what attributes the `-7` to the removal rather than to a
  document whose write or read right is missing. Supervised   suite now 23 tests (harness pin 23); no production source changed. Only the
  missing-file answer is exercised: a delete of an already-deleted name and
  delete-vs-refund quota accounting have no worker-level fixture yet.
- **Done (step 32, 2026-11-29):** the `rename` verb, through the worker. One
  generation writes `note.txt`, calls `rs_cap_rename` to `moved.txt`, then reads
  `moved.txt` — a name it never wrote — so `RESULT <word>` is the file having
  moved rather than a value read back from where it was written. The oracle is
  the filesystem: `state/note.txt` is gone and `state/moved.txt` holds the exact
  8 bytes. The control renames a name the capability does not hold; the answer
  is `RESULT -7` (`CAP_ERR_NOT_FOUND` from `stat_at`'s `ENOENT`), which a verb
  that reported success without touching the filesystem could not produce, and
  the refused rename creates no target. Supervised suite now 24 tests (harness
  pin 24); no production source changed. Only the move within one capability is
     exercised: renaming into an existing name (`FsError::Exists` → `-5`) and a
   rename across two declared roots have no worker-level fixture yet.
- **Done (step 33, 2026-12-16):** the generation identity names every mapped
  input and the driver enforces it. `worker::generation_identity(entry, cps,
  provider, adapters)` formats `entry=<n> cps=<sha256> provider=<sha256|none>
  adapters=<sha1,sha2|none>`, `worker::cps_fingerprint` is the one bridge
  digest helper both sides call, and `PinnedImage` records the `sha256` of
  the bytes it opened so the provider digest is the mapped descriptor's. The
  worker's `generation` reply carries the full string and `invoke-if
  <identity>` executes only when the requested identity equals the loaded one;
  a mismatch is refused before `execute`, so the entered-generation marker
  stays absent. The driver's `run_supervised` computes the admitted identity
  (provider digest is `artifact_identity.sha256`, adapter digest is
  `trust::sha256_file` of the built crate), prints it, and sends `invoke-if`
  instead of `invoke`. Measured: `--lib -- worker::` → 16 passed;
  `--no-default-features --lib` → 235 passed; `--test worker_ipc` → 20 passed
  (new `the_generation_identity_names_adapter_digests_and_invoke_if_refuses_a_mismatch`
  requires the adapter digest in `generation`, a mismatch to refuse with the
  marker seen once over the whole run, and the admitted identity to return 7);
  `--test supervised` → 25 passed (adapter and project cases assert the
  identity line names the adapter and provider digests). Harness pins:
  `SUITE_UMBRELLA_WORKER_IPC` and `ASAN_UMBRELLA_WORKER_IPC` 19 → 20,
  `ASAN_UMBRELLA_LIB` 226 → 235 (the measured total; the pin had been 8 behind
  the tree). **Limit:** the provider digest is read from the held descriptor,
  but the adapter digest is taken from the path after `dlopen`, so a swap in
  that window is not detected (`revoke_all` landed in step 34; multi-module
  bundles in the worker landed in step 35).
- **Done (step 34, 2026-12-16):** the whole capability set can be revoked from
  the module. `rs_cap_revoke_all()` joins `RS_FFI_SYMBOLS` and calls
  `InstanceCaps::revoke_all()`; every later verb on an outstanding handle is
  `CAP_ERR_REVOKED` (`-8`). In `umbrella/tests/supervised.rs`,
  `a_supervised_project_run_refuses_a_revoked_capability_set` writes
  `note.txt`, calls `rs_cap_revoke_all()`, then writes again: `RESULT -8` and
  the first write's bytes stay on disk. A second run writes once, revokes the
  set, then calls `rs_cap_dir_open()`: the fresh open is refused with
  `RESULT -5` (`CAP_ERR_REFUSED`, the code `rs_cap_dir_open` uses for any open
  error) rather than returning a handle, so the whole set is gone and not only
  the first handle. The control runs the same two writes without the revoke and
  returns `RESULT 8`. Measured: `cargo test --locked --offline --manifest-path
  umbrella/Cargo.toml --test supervised` → **26 passed**. Harness pin
  `SUITE_UMBRELLA_SUPERVISED` 25 → 26. **Limit:** `rs_cap_dir_open` maps a
  revoked-set open to `-5`, not `-8`; the write refusal carries the
  `CAP_ERR_REVOKED` code.
- **Done (step 35, 2026-12-16):** a multi-module run is one bundled generation
  in the supervised worker. U17's `--emit-cps-bundle` lowers every source
  module into one CPS artifact, and `compile_entry_i64` compiles the whole
  bundle once, so the worker's one generation already carries the cross-module
  call. The driver's dead refusal (it keyed on a multi-artifact list the
  front-end no longer produces) is removed. In `umbrella/tests/supervised.rs`,
  `a_supervised_run_executes_a_multi_module_bundle_in_one_worker_generation`
  passes `Consumer.aum` (importing `Producer`) before `Producer.aum` through a
  fake front end that writes one two-function CPS bundle where `compute`
  tail-calls `helper`: the run returns `RESULT 42` in the supervised worker
  with the in-process marker absent. Measured: `cargo test --locked --offline
  --manifest-path umbrella/Cargo.toml --test supervised` → **27 passed**.
  Harness pin `SUITE_UMBRELLA_SUPERVISED` 26 → 27.   **Limit:** the fixture uses
  a hand-built bundle (the real compiler's bundle is covered by `U17`); the
  worker still compiles one generation per process, so a new run recompiles
  the cached bundle.
- **Done (step 36, 2026-12-16):** mTLS client authentication. `netstd_mod`
  gains `ClientIdentity` (certificate chain + PKCS#8 key, PEM or DER) and
  `NetPolicy::with_client_identity`, which builds the rustls client config with
  `with_client_auth_cert`; an identity without a trust anchor is refused
  rather than presenting a certificate to an unverified server. The project
  document's `capabilities.network` accepts paired `client_cert`/`client_key`
  paths (relative to the document, requiring `ca`), and the manifest's
  `[grants]` accepts `net_cert`/`net_key` (relative to the module directory,
  and a swap may not change the identity). In `umbrella/tests/supervised.rs`,
  `a_supervised_project_run_presents_a_client_certificate_when_the_peer_demands_it`
  runs a server whose rustls config requires a client certificate signed by
  the document's CA: the document names `client_cert`/`client_key`, the
  supervised worker dials TLS, sends `PING` and reads `PONG` (`RESULT 4`). The
  control removes only the identity pair from the same document against the
  same demanding peer: the TLS 1.3 client finishes its own flight before the
  server's alert arrives, so the missing identity surfaces on the first read
  as an error or EOF (never `RESULT 4`), and the peer's own read fails.
  Measured: `cargo test --locked --offline --manifest-path
  umbrella/Cargo.toml --test supervised` → **28 passed**; `--lib -- project::`
  → 24 passed (the new pairing/anchor validation test included);
  `cargo test --locked --offline --manifest-path safestos/cranelift/Cargo.toml
  --lib -- netstd_mod::tests::a_client_identity` → 1 passed and `--
  a_swap_may_narrow_but_not_widen_network_grants` → 1 passed. Harness pin
  `SUITE_UMBRELLA_SUPERVISED` 27 → 28. **Limit:** a missing client identity in
  TLS 1.3 is observed at the first application read (EOF/IO error), not as
  `CAP_ERR_TLS` at dial time; the new manifest path is covered by the policy
  parse/swap unit tests, not by a separate live manifest-run fixture.

1. Run **one loaded native generation per supervised worker process** for the
   production profile, containing legacy global auth/symbol/loader state.
   Authenticate local IPC frames with instance identity and bound frame/output sizes.
2. Parent enforces hard deadlines, cancellation, supported `rlimit` bounds,
   and child-tree reaping (`kill(-pgid, SIGKILL)`), distinguishing failure
   before vs after an external effect.
3. Test native infinite loops, `.init_array` initializer hangs, traps, `SIGABRT`,
   `SIGSEGV`, callback deadlocks, and worker crash mid-call; parent stays
   responsive and emits structured status.

**Accept:** Zero native faults become success values, parent hangs, or orphans.
(Lifecycle containment only; `U26` establishes sandbox/escape claims.)

### U24 — Fuzz, sanitize and mutation-test the boundaries
**Status:** `passed within stated profile`. **Depends:** U10b/U14/U15/U16/U19/U20/U23.
**Cases:** HAR04, CPS05 and matrix controls.
**Files:** **new** parser/descriptor/CPS/IPC fuzz targets, regression corpus,
`scripts/test-umbrella` `robustness`/`nightly` lanes, **new** coverage-guided
`fuzz/` targets for the Cargo stream, descriptor, frame, project JSON and CLI
boundaries, and `.github/workflows/umbrella-{weekly,fuzz}.yml`.

- **Done (step 1, 2026-11-29):** the worker IPC frame decoder, under a
  fixed-seed corpus. `umbrella/tests/fuzz_frames.rs` drives `worker::decode`
  with 8000 generated inputs from four seeds, each case a seeded xorshift shape:
  short input, a header of unconstrained fields, a header whose declared length
  is one of the boundaries (0, uniform, `MAX_PAYLOAD`, `MAX_PAYLOAD + 1`,
  `u32::MAX`), a valid frame truncated at a random point, and a valid frame with
  one bit flipped. The test asserts the decoder's *invariants* for every answer,
  not a table: a decoded frame consumes exactly its header plus the payload it
  returned and never more than the input; `Incomplete` only for bytes the caller
  has not supplied and never below `HEADER_LEN`; `TooLarge` only above
  `MAX_PAYLOAD` and decidable from the header; `ForeignInstance` only for
  another identity; `BadMagic`/`UnsupportedVersion`/`UnknownKind` only for
  inputs that carry them. Two fixed cases keep the corpus honest: a well-formed
  frame must decode, and `encode` must refuse a payload above the limit; the
  loop also requires that more than 100 generated inputs were accepted, so it
  cannot pass by only exercising refusals. A failure prints seed, iteration,
  shape, expected identity and the input in hex — deterministic, so no corpus
  directory is needed to reproduce it. 3 tests; no production source changed.
  The corpus is not coverage-guided and covers one boundary only: steps 2, 5,
  6 and 10 add the CPS header/IR, the JSON project, the CLI, the Cargo stream,
  descriptor text, status tags and handle words. Since step 4 it is pinned as
  `SUITE_UMBRELLA_FUZZ_FRAMES` in the `robustness` lane.

- **Done (step 2, 2026-11-30):** the CPS header/IR boundary, under a fixed-seed
  corpus. `safestos/cranelift/tests/cps_fuzz.rs` drives `cps::compile_cps_to_clif`
  through `CaptureModule` with 1200 generated modules from four seeds, in seven
  shapes: pure noise, a magic field with nothing behind it, valid magic with
  hostile header fields (module-name length, function count), one function
  header with a wrong body length, a generated body through the real emitter, a
  valid module truncated at a random point, and a valid module with one bit
  flipped. The body generator crosses `0x07`/`0x04` intrinsic calls at and below
  their minimum arity in tail, value (`let`) and store positions, unknown
  opcodes, string literals with declared lengths past the input, and arbitrary
  bytes. Every input must return `Ok(CpsModule)` or `Err(String)`: a panic is
  caught and reported as a corpus failure with seed, iteration, shape and hex
  input, and an accepted module must have matching name and signature tables.
  The corpus is not vacuous in either direction (at least 20 accepted, at least
  500 refused).
  The corpus immediately found a real panic: `__record_new` (and the other
  intrinsics the emitter lowers by indexing `args`) indexed an empty argument
  vector and aborted the compile at `cps.rs:392`. The fix is
  `check_intrinsic_arity`, called in both `emit_expr` and `emit_stmt_list`
  before operands are emitted: `__slot_get`/`__ptr_slot_get` need 2 operands,
  `__deref`/`__record_new` need 1, `__union_new` needs 2, and anything short is
  an `Err` naming the intrinsic and its declared count. That is the only
  production change this step. 3 tests; `cargo test --offline --test cps_fuzz`
  → 3 passed, and `--test cps_tests` still green.   The corpus is not
  coverage-guided; nesting depth is bounded by the generator, so a
  deeply-nested body is not exercised. Steps 5–6 cover the JSON project and the
  CLI; step 10 covers the Cargo stream, descriptor text, status tags and handle
  words. Since step 4 it is pinned as `SUITE_CPS_FUZZ` in the `robustness`
  lane.

- **Done (step 4, 2026-11-30):** the plan's `robustness` lane exists and pins
  both corpora. `scripts/test-umbrella` gains `SUITE_CPS_FUZZ`
  (`safestos/cranelift`, release, 3 tests) and `SUITE_UMBRELLA_FUZZ_FRAMES`
  (`umbrella`, debug, 3 tests), both required, plus `ROBUSTNESS_SUITES` so the
  suite-case comprehension assigns them to `robustness` rather than `build`;
  `REQUIRED_CASES["robustness"]` pins both, and `_validate_inventory` already
  refuses a required case missing, unrequired, or in another lane. The `build`
  lane's inventory is unchanged (`--lane build` still selects its 30 cases, not
  these two). `python3 scripts/test-umbrella --lane robustness --json` →
  **2 pass, 0 fail, exit 0** (see `docs/umbrella/EXECUTION.md`). No test or
  production source changed. Steps 5–6 added `SUITE_UMBRELLA_FUZZ_PROJECT` and
  `SUITE_UMBRELLA_FUZZ_CLI` with the same wiring, so the lane now selects four
  corpora; `--lane build` remains 30 cases.

- **Done (step 5, 2026-11-30):** the project JSON boundary, under a
  fixed-seed corpus. `umbrella/tests/fuzz_project.rs` drives
  `project::parse` with 1200 generated documents from four seeds in nine
  shapes: noise, a valid document truncated at a random byte, a valid document
  with one byte replaced, a wholly valid document assembled from the schema's
  own vocabulary (so the accepting path is exercised, not only refusals), an
  unknown field in each section, a value of the wrong JSON type, 120–320-deep
  nesting, a duplicate key, and numeric edges (`u64::MAX`, `u64::MAX + 1`,
  `-1`, `1e400`, `null`). Every input must return `Ok(Project)` or `Err(String)`:
  a panic is caught and reported with seed, iteration, shape and the document
  text; an error must be non-empty and name the document path; an accepted
  document must satisfy the invariants `validate` promises (schema 1, a named
  module with sources, prefixed grant symbols, relative non-escaping roots, a
  non-empty identity) and must still build an `auth_engine`, because the grant
  list exists for that consumer. Non-vacuity in both directions (≥ 20 accepted,
  ≥ 500 refused). Two further tests pin the accepting path (200 assembled
  documents parse and re-check) and the strictness controls (an unknown field
  in every top-level section is refused by name; 400-deep nesting is refused,
  never overflowed). 3 tests; no production change.

- **Done (step 6, 2026-11-30):** the CLI grammar, under a fixed-seed corpus.
  `umbrella/tests/fuzz_cli.rs` drives `cli::parse` with 1600 generated argument
  vectors from four seeds in nine shapes: noise over the interesting-token
  alphabet, a valid prefix plus noise, a repeated single-valued option, a
  repeated switch, a truncated/extended option name, an option in value
  position, invalid UTF-8 in a path and in `--entry`, `--expect` at its i64
  edges and malformed, and a `--` tail of option-shaped tokens. Every vector
  must return `Ok` or `Err(UsageError)` and never panic; a usage error has a
  non-empty message; `--help`/`--version` are an action only before `--`; an
  accepted `Run` has a non-empty entry, no empty module, and preserves every
  non-empty token after `--` as a module path in order. Two further tests
  restate UR12's defects as controls (a prefix is not an option; `--entry
  --expect 7` never consumes the flag; `--expect -7` is the one negative value;
  `--` makes `--help` a path) and require every single-valued option and every
  switch to refuse a repeat by name. 3 tests; no production change.

- **Done (step 8, 2026-11-30 — plan item 2, ASan/LSan half):** the
  same pure-Rust targets the Miri half covers, under AddressSanitizer (which
  includes LeakSanitizer on this host). Nightly 1.102.0 (`2be539647`) already
  carried `rust-src` from the Miri step.
  `cd safestos/adapter-rt && RUSTFLAGS="-Zsanitizer=address" cargo +nightly
  test --target aarch64-unknown-linux-gnu --offline` → **35 passed, 0 failed,
  exit 0** (the adapter/handle/callback tests, unchanged from the Miri count),
  and `cd umbrella && RUSTFLAGS="-Zsanitizer=address" cargo +nightly test
  --target aarch64-unknown-linux-gnu --offline --no-default-features --lib
  --test worker_ipc` → **lib: 158 passed, 0 failed**; `worker_ipc`: **18
  passed, 1 failed**. The one failure is the suite's *deliberate*
  null-dereference fixture (`a_null_dereference_is_a_worker_fault_not_a_result`):
  it expects the worker to die by SIGSEGV, and ASan's SEGV handler catches the
  intended fault first and exits 1, so the test sees an exit code where it
  expects a signal. It is neither a sanitizer finding in the worker nor a test
  regression: re-running with `ASAN_OPTIONS=detect_leaks=1:handle_segv=0` gives
  **19 passed, 0 failed, exit 0**, which pins the cause to the ASan handler.
  No `ERROR: AddressSanitizer`, `SUMMARY: AddressSanitizer` or LeakSanitizer
  report appears in any run. ASan is verifiably active rather than assumed:
  the test binary carries 447 `__asan*` symbols and prints the runtime's
  initialisation banner (`verbose=1`), including its `__isoc99_*` interceptor
  warnings on this glibc.
  Two limits are recorded rather than hidden. `-Zbuild-std` (instrumenting
  `std` too) produces a binary that **segfaults at startup on this host before
  the test harness runs** (even `--list`), with no ASan report; the
  crate-instrumented build above is the one used, so `std` itself is not
  instrumented. Cranelift/JIT-generated code and the `supervised`/JIT suites
  are not instrumented, so they are outside what this run covers.

- **Done (step 9, 2026-11-30):** the `robustness` lane selects all four
  corpora and holds them together. `python3 scripts/test-umbrella --lane
  robustness --json` → **4 selected, 4 pass, 0 fail, 0 gap, exit 0**, cases
  1 168 736.5 ms: `SUITE_CPS_FUZZ` 3 passed (1 035 311.7 ms, a release relink),
  `SUITE_UMBRELLA_FUZZ_CLI` 3 passed (101 654.0 ms), `SUITE_UMBRELLA_FUZZ_FRAMES`
  3 passed (16 271.3 ms), `SUITE_UMBRELLA_FUZZ_PROJECT` 3 passed (15 382.3 ms).
  The two new suites are required cases, so a corpus that loses a test is red;
  `--lane build` still selects its 30 cases.

- **Done (step 7, 2026-11-30 — plan item 3):** all ten required negative
  mutation controls exist as a `mutation` lane. **new**
  `scripts/umbrella-mutation-controls` owns the anchors and the verdict; each
  control records the matrix row it verifies, reads the target file, requires
  its baseline command green, applies exactly one replacement (an anchor that
  matches zero or more than one time is a failure, never a silent no-op),
  requires the named detector tests to print `... FAILED` while a named
  unaffected test still prints `... ok`, then restores the original bytes and
  requires the sha256 to match. A killed run leaves a
  `.umbrella-mutation-backup` beside the file; the next run (or `--restore`)
  puts it back before reading the tree, which is how an interrupted run is
  recoverable. `scripts/test-umbrella` gains the `mutation` lane, ten required
  cases `MUT01`–`MUT10`, and `REQUIRED_CASES["mutation"]`; `--lane build`
  remains its 30 cases.
  `python3 scripts/test-umbrella --lane mutation --json` → **10 selected, 10
  pass, 0 fail, 0 gap, exit 0**, cases 1 160 624.8 ms. The controls and the
  detector that went red: MUT01 first-shared-library selection →
  `cargo::tests::selects_the_wanted_target_and_ignores_other_shared_libraries`;
  MUT02 signature comparison → `trust::tests::a_changed_typed_signature_is_refused`;
  MUT03 generation reuse → `handles::tests::a_slot_whose_generation_would_wrap_is_retired_not_reused`;
  MUT04 borrow invalidation → `handles::tests::a_live_borrow_blocks_mutation_and_destruction_until_released`;
  MUT05 capability denial (`..` removal before `openat`) →
  `d09::handles_are_instance_scoped_bounded_and_never_reach_a_denied_target`;
  MUT06 native call authorization → `uk_call_denied_under_deny_all` and
  `uk_call_denied_when_grant_missing`; MUT07 status decoding →
  `a_status_word_is_checked_and_domain_edges_are_not_statuses`; MUT08 worker
  deadline group kill → `process::tests::a_hanging_child_is_killed_at_the_deadline_and_reaped`;
  MUT09 cache CPS digest → `cache::tests::a_stored_artifact_round_trips_and_a_shortened_cps_is_refused`;
  MUT10 demo success claim → the harness `HAR02` case ("demo claims success
  (`PASS`)"). MUT05 and MUT06 run the bridge's debug test binaries: the
  control is about a decision, not optimized code, and release relinking cost
  more than the rest of the lane.
  **Deviation:** the matrix says "disposable worktree/copy". A separate
  worktree would rebuild the crate per control (the bridge release link alone
  is ~20 min on this host), so the driver mutates the file in place, keeps the
  original bytes in memory and in a backup file, and re-hashes after restore.
  The guarantee the wording is for — the tested sources are unchanged at the
  end, and no control can leave a mutation behind — is asserted rather than
  assumed; what is not provided is process isolation from a concurrent reader
  of the tree while a control runs.

- **Done (step 3, 2026-11-30 — plan item 2, Miri half):** Miri is not available
  on the repo's pinned 1.99.0 stable toolchain (`the 'miri' component … is not
  available`), so a minimal nightly was installed for this run only
  (`rustup toolchain install nightly --profile minimal --component miri` →
  rustc 1.102.0-nightly, `2be539647`, 2026-11-29). `cd safestos/adapter-rt &&
  cargo +nightly miri test` → **35 passed, 0 failed**, exit 0: the scalar codec
  in `adapters.rs` (9 — encode/decode roundtrips, float bit preservation,
  checked narrowing, versioned encoding), `handles.rs` (14 — word pairs,
  view/mutable tokens, generations, live-borrow refusal, drain), and
  `callbacks.rs` (12 — affine call scopes and thread affinity); `libc` is the
  crate's only dependency. `cd umbrella && cargo +nightly miri test
  --no-default-features --test fuzz_frames` → **3 passed, 0 failed** (102.44 s),
  exit 0: the worker IPC frame codec from step 1 under Miri, 8000 generated
  inputs, kernel feature off. No production source changed this step.
  Miri's own diagnostic is recorded rather than ignored: `callbacks.rs:362`
  casts a stored integer back to `*mut c_void`, so Miri warns it may miss
  pointer bugs behind exposed provenance. Cranelift/JIT code cannot run under
  Miri at all. The ASan/LSan half of this item is step 8, below.

- **Done (step 10, 2026-11-30):** the four remaining boundaries, each as a
  fixed-seed corpus in the same style. **new** `umbrella/tests/fuzz_cargo.rs`
  (2 tests) drives `cargo::select_shared_artifact` with 1200 streams from four
  seeds in ten shapes — noise, truncation, one random JSON line, one matching
  cdylib artifact (accepted), two distinct matches (refused), a matching target
  that is not a cdylib, a matching artifact followed by
  `build-finished success=false`, only another package/target, a malformed
  artifact line, and the same artifact repeated. Every answer must be
  `Ok(PathBuf)` or `Err(String)` and deterministic; an accepted path must be a
  shared-library filename from a line naming the wanted `package_id`/target and
  declaring `cdylib`, and no selection may survive a failed build. **new**
  `umbrella/tests/fuzz_descriptors.rs` (3 tests) drives
  `Adapter::parse_descriptor`/`parse_descriptors` with 1200 documents from four
  seeds in ten shapes (noise, truncation, bit flip, valid with random tags and
  union, unknown field, bad status tags, numeric edges, duplicate symbol,
  missing line, untransportable value); an accepted descriptor must satisfy the
  schema/ABI/Unit/tag/union invariants and round-trip through
  `descriptor_text`, and whole documents keep one block per symbol. **new**
  `safestos/adapter-rt/tests/fuzz_status.rs` (2 tests) sends 4096 words from
  four seeds through `Status::from_word`: `0`/`1`/`2` decode and round-trip,
  every other value is `Err(word)` carrying the word, and the i64 edges `-1`,
  `MIN`, `MIN+1`, `MAX`, `MAX-1`, `3` stay domain results. **new**
  `safestos/adapter-rt/tests/fuzz_handle_words.rs` (2 tests) sends 4000 word
  pairs through a three-value `HandleRegistry`: a null pair is `Malformed`, a
  foreign owner `ForeignOwner`, an unloaded provider `StaleProvider`, an
  untouched or moved-on slot `Stale`, and only a pair minted for a live slot
  reads that value; `handle_from_words` preserves both words exactly and a read
  never changes the live count. All four are wired as required cases —
  `SUITE_UMBRELLA_FUZZ_CARGO` (2), `SUITE_UMBRELLA_FUZZ_DESCRIPTORS` (3),
  `SUITE_ADAPTER_RT_FUZZ_STATUS` (2), `SUITE_ADAPTER_RT_FUZZ_HANDLE_WORDS`
  (2) — in `ROBUSTNESS_SUITES` and `REQUIRED_CASES["robustness"]`.
  `cargo test --offline --manifest-path umbrella/Cargo.toml --test fuzz_cargo
  --test fuzz_descriptors` → 2 + 3 passed; `cargo test --offline
  --manifest-path safestos/adapter-rt/Cargo.toml --test fuzz_status --test
  fuzz_handle_words` → 2 + 2 passed. `python3 scripts/test-umbrella --lane
  robustness --json` → **8 selected, 8 pass, 0 fail, 0 gap, exit 0**, cases
  4 349.5 ms (the release CPS binary was already built, so this run did not
  relink it). No production source changed. Like the earlier corpora, a
  failure prints its seed, iteration, shape and input instead of writing a
  file; the corpus is still not coverage-guided.

- **Done (step 11, 2026-11-30 — plan item 2 pinned):** the Miri and ASan runs
  from steps 3 and 8 are now a required `nightly` lane, so they are performed
  by a lane rather than remembered in prose. `scripts/test-umbrella` gains
  `LANES` entry `nightly`, `NIGHTLY_CONTROLS`, `NIGHTLY`, `REQUIRED_CASES["nightly"]`,
  `_nightly_case` and five cases: `MIRI_ADAPTER_RT` (39), `MIRI_UMBRELLA_FUZZ_FRAMES`
  (3), `ASAN_ADAPTER_RT` (39), `ASAN_UMBRELLA_LIB` (158) and
  `ASAN_UMBRELLA_WORKER_IPC` (19). Each case probes `cargo +nightly --version`
  (and `cargo +nightly miri --version` for the Miri half) and raises an
  explained `[gap]` naming the `rustup` command when the toolchain or component
  is absent; `--strict` then fails the lane, so an unrunnable sanitizer case is
  never a pass. The gap path was exercised with a PATH shim whose `cargo`
  refuses only `+nightly`: the case reports the gap with the install line and
  exits 0, and `--strict` exits 1. The ASan cases set `RUSTFLAGS=-Zsanitizer=address`, derive the
  target from `rustc +nightly -vV`'s host (the sanitizer refuses to infer one),
  use `ASAN_OPTIONS=…:verbosity=1` so the runtime must announce itself
  (the positive control that the binary is instrumented), refuse any
  `ERROR:`/`SUMMARY:`/LeakSanitizer report, and pass `handle_segv=0` only for
  `worker_ipc`, whose deliberate null dereference is a SIGSEGV fixture.
  `python3 scripts/test-umbrella --lane nightly --keep --json` → **5 selected,
  5 pass, 0 fail, 0 gap, exit 0**, cases 181 208.2 ms: Miri adapter-rt 39
  passed (59 734.1 ms, 39.14 s interpreted), Miri `fuzz_frames` 3 passed
  (116 643.4 ms, 102.44 s), ASan adapter-rt 39 passed (310.7 ms), ASan umbrella
  `--lib` 158 passed (2 812.0 ms), ASan `worker_ipc` 19 passed (1 705.1 ms).
  The first run of the lane pinned the adapter count at 35 (the pre-corpus
  figure) and was red at 39: the crate now has the status and handle-word
  corpora, 2 + 2, and both Miri and ASan run them too. The pin was corrected to
  39 and the lane re-run green; it is a count of the crate's own tests, so a new
  adapter-rt integration test must update the pin and this record together.
  Limits: nightly is not provisioned by the harness (the lane reports a gap and
  names the install command), `std` is not instrumented (`-Zbuild-std`
  segfaults at startup on this host), and Cranelift/JIT code cannot run under
  Miri or ASan.

- **Done (step 12, 2026-12-01 — coverage-guided targets):** the fixed-seed
  corpora say *what* each parser must do; a coverage-guided target lets
  libFuzzer find the inputs they do not name. **New** `fuzz/` crate
  (`umbrella-fuzz`, its own `[workspace]`, `libfuzzer-sys` 0.4.13 and
  `umbrella` with `default-features = false`) with three bins:
  `cargo_stream` (`select_shared_artifact`: deterministic answer, accepted path
  is a `.so`/`.dylib`/`.dll` the stream offered), `descriptor`
  (`Adapter::parse_descriptor`/`parse_descriptors`: schema/ABI/Unit/tag/union
  invariants, canonical `descriptor_text` round-trip, one block per symbol) and
  `frames` (`worker::decode`: a decoded frame consumes exactly header+payload
  and re-decodes from that extent; every refusal is decidable from the bytes
  seen). One committed seed per target under `fuzz/corpus/<target>/base` at the
  time (step 14 replaced the single seeds with minimized corpora);
  `fuzz/artifacts/` (crash inputs) is ignored. `cargo check --manifest-path
  fuzz/Cargo.toml --bins` → all three compile. Measured runs from the repo root
  (`cargo +nightly fuzz run <target> --fuzz-dir fuzz -- -max_total_time=30`):
  `cargo_stream` 200 986 execs / 2 283 new units, `descriptor` 223 068 / 760,
  `frames` 231 396 / 29 — **0 crashes**, exit 0; a 11 s `descriptor` probe ran
  70 860 execs and added 956 units, so the coverage feedback (not just the
  process) is exercised. Limits: these are bounded smoke runs, not a coverage
  claim; they need nightly and `cargo-fuzz` (`cargo install cargo-fuzz
  --locked`), and `umbrella` still takes the bridge unconditionally, so the
  bridge's sibling `../unfer` checkout must exist.

- **Done (step 13, 2026-12-01 — weekly CI):** **new**
  `.github/workflows/umbrella-weekly.yml` runs the nightly work where a green
  local lane cannot: `schedule: cron "0 4 * * 1"` (Mondays 04:00 UTC, before
  W9.1's 06:00 job) plus `workflow_dispatch`, and push/pull-request path
  triggers for the lane, the fuzz crate and the five parsers it fuzzes. Job
  `nightly-lane` installs `nightly` with `miri,rust-src`, checks out the
  bridge's `unfer`/`dynamic-arctic` siblings, prefetches both `--locked`
  manifests (the lane builds `--offline`), and runs `python3
  scripts/test-umbrella --lane nightly --strict --json`, so a runner without
  nightly/miri is red instead of a silent gap. Job `fuzz` installs nightly and
  `cargo-fuzz` and gives each target a bounded 60 s run (120 s before
  2026-12-03; see the budget note at the end of this step). The YAML parses
  (`yaml.safe_load`: both jobs, all four triggers) and every command in it was
  run locally in this session.

  The workflow's first real runner result is a `push` run (id `46456682893`,
  2026-11-30, head `518d17d29e`): `nightly-lane` **passed** (5m16s, so the
  pinned Miri/ASan cases hold on a GitHub runner with `--strict`), and `fuzz`
  **failed** at its fuzz step. The cause is the committed loop's invocation:
  `cargo +nightly fuzz run "$target" -- -max_total_time=120` without
  `--fuzz-dir fuzz` exits immediately with `Error: could not find a cargo
  project` (reproduced locally, exit 1) because the repository root is not a
  cargo package. The working tree adds `--fuzz-dir fuzz` (and the two new
  targets); the fix is uncommitted, so the failure is still what the runner
  last saw. `workflow_dispatch` could not be exercised from this environment:
  the repository is public but there is no `gh` and no `GITHUB_TOKEN`, and the
  dispatch API is authenticated-only.

  **Budget (2026-12-03):** the per-target window is 60 s, not 120 s. The
  120 s predates the negated `paths` patterns that keep a `fuzz/**/*.md` edit
  from buying a run; once those pushes are excluded every run is a real code
  change, and the ten windows were 20 of the `fuzz` job's ~24 minutes. Measured
  on this host: `cache_key` at 60 s reports **20 366 units in 61 s**, `cov: 235`
  — the full committed edge total, so the shorter window still reaches the
  signal the corpus was minimized against — and 46 new units, dropped
  afterwards so the committed corpus stays the minimized fixed point. The push
  that landed it (`40d33531`) ran the lane green at the new budget: run
  `47132904212` has `fuzz` 14:58:26Z→15:13:11Z = **14m45s** (its first window
  takes 4m45s because it compiles the targets; the nine after it are ~62 s
  each) against ~24 minutes before, and `nightly-lane` green at 14:58:26Z→
  15:02:59Z. Trade: a defect that needs more than 60 s of exploration is now
  reachable only from a longer local run.

- **Done (step 14, 2026-12-01 — project JSON and CLI targets, longer run,
  minimized corpora):** **new** `fuzz/fuzz_targets/project_json.rs` and
  `fuzz/fuzz_targets/cli.rs`, two bins in `fuzz/Cargo.toml`, and the weekly
  `fuzz` job now runs all ten targets (the path triggers also name
  `umbrella/src/project.rs`, `umbrella/src/cli.rs` and, for the capability
  targets of the extension below, the bridge's `netstd_mod`/`capstd_mod`). The project target
  asserts `Ok`/`Err` for every document, that a diagnostic names the document
  path, the `validate` invariants for an accepted document (schema 1, named
  module with sources, `rs_`/`uk_`/`uz_` grant symbols without surrounding
  whitespace, relative non-`..` roots, a non-empty identity) and that
  `auth_engine` accepts it. The CLI target treats the input as a NUL-separated
  argv, so paths keep invalid UTF-8, and asserts a non-empty diagnostic, the
  `--`/`--help`/`--version` precedence, that tokens after `--` stay module paths
  in order, and that the profile is `dev`/`release`.

  A 180 s run per target (from the repo root, `cargo +nightly fuzz run <target>
  --fuzz-dir fuzz -- -max_total_time=180 -print_final_stats=1`) measured
  1 169 929 execs for `descriptor`, 1 377 318 for `frames` and 824 397 for
  `cli`, all exit 0, but found two crashes:

  * `project_json` (287 762 execs before the crash) accepted a document whose
    grant symbol holds a control character, then `auth_engine` refused it: the
    engine rendered TOML with Rust's `{:?}`, and TOML does not accept the
    `\u{7f}` form Rust emits. A document `parse` accepts but the deployment
    cannot use is the inconsistency the fixed-seed suite already forbids, so
    this was a **production fix** in `umbrella/src/project.rs`: `auth_engine`
    now renders names and grant symbols through `toml_string`, a TOML basic
    string escaper (`\\`, `\"`, `\b`, `\t`, `\n`, `\f`, `\r`, and `\uXXXX`
    for C0/DEL), and a unit test (`a_control_character_in_a_name_still_builds_the_engine`)
    pins it. `cargo test --offline --manifest-path umbrella/Cargo.toml --lib
    project::tests` → 17 passed, 0 failed; the crashing input reproduces as
    passing.
  * `cargo_stream` (668 663 execs) tripped the target's own assertion, not the
    selector: the selected path was offered in a line where JSON escaped a
    character (`\b`), so `text.contains(path)` was false for a legitimately
    selected file. The **target** now decodes each artifact line with
    `serde_json` and requires the path among the matching `cdylib` line's
    `filenames`; `serde_json` joined the fuzz crate's dependencies for it. The
    crashing input passes, and the assertion is stronger, not weaker.

  Re-ran the two changed targets for 120 s each after the fixes: `cargo_stream`
  713 897 execs / 1 347 new units and `project_json` 565 946 / 1 591, **both
  exit 0, no crash, no `fuzz/artifacts/` entry**. The harvested corpora were
  then minimized with `cargo +nightly fuzz cmin <target> --fuzz-dir fuzz` and
  committed as seeds: `cargo_stream` 848 files / 110 930 B, `descriptor`
  510 / 56 871 B, `frames` 9 / 169 B, `project_json` 935 / 154 726 B and `cli`
  339 / 47 596 B — 2 641 files, 370 292 B, replacing the five single `base`
  seeds. A second `cmin` pass then took in the saved inputs of the two
  findings below, kept both of them as seeds and dropped 17 files whose
  features other seeds already cover: 2 624 files / 367 970 B (`descriptor`
  498 / 56 028 B, `project_json` 930 / 153 247 B). That pass was verified
  rather than assumed: a merge adds a file only when it contributes
  coverage, and the minimized set adds 0 files / 0 features / 0 edges on top
  of the original in both directions for `descriptor`, and 0 / 0 / 0 in three
  runs for the 5 removed `project_json` files against a base without them
  (exact absolute counts are not comparable there: `project_json`'s own totals
  move by a few features between runs on unchanged input). Limits unchanged: these are bounded windows, not a coverage claim;
  nightly and `cargo-fuzz` are needed, and the sibling `../unfer` checkout
  must exist.

  Pushed as `514ed2de` and merged as `b958179a`, which triggered the workflow's
  first push run at that head (id `46653397368`, 2026-12-01, read through the
  public API). The `--fuzz-dir fuzz` fix is visible in it: the fuzz step ran
  7m29s instead of failing in its first second (the head before it, `518d17d29e`,
  had failed at once with `Error: could not find a cargo project`), and it still
  exited 1 with no log read here (the log endpoint needs admin rights on this
  public repository). **`nightly-lane` failed on a count this step moved:**
  `ASAN_UMBRELLA_LIB` ran 159 tests against a pinned 158, because
  `a_control_character_in_a_name_still_builds_the_engine` joined
  `project::tests`. Reproduced locally — `python3 scripts/test-umbrella --lane
  nightly --strict --json` → 4 pass, 1 fail, exit 1, the failing detail being
  `ran 159 tests, pinned 158` — and the pin in `scripts/test-umbrella` now reads
  162 (it moved again with the two tests the fuzz findings below added; the
  other four cases were green throughout).

  The fuzz loop was split into one step per target, because a single step can
  report only that *some* target failed and the job log is not readable here.
  The next run (id `46666774297`, head `9e38db18`) then named it: `cargo_stream`
  passed its 120 s window, `descriptor` failed, the other three were skipped.
  A 900 s local `descriptor` run reproduced it after 74 104 execs, and the
  finding is a **production defect in the canonical text**: a descriptor with an
  empty parameter list parsed from `params ,` but `descriptor_text` rendered it
  as `params ` — the line's only value was whitespace, which the parser trims
  — so the adapter's own canonical text was refused (`descriptor line `params`
  has no value`). That adapter is real: `foreign_needs_adapter` asks for one
  whenever a function of *no arguments* returns a non-word-native type, and
  `render_wrapper` already renders it (`fn target( ) -> f64`). The empty list
  now has one spelling in both writers — the bare key `params` — in
  `umbrella/src/interface.rs` (`descriptor_text`, `parse_descriptor`) and in
  `lib/Compiler_cps.ml`'s emitter, so the compiler and the reader agree. The
  crashing input replays clean, `umbrella --lib interface::tests` → 34 passed,
  and `dune build lib/ bin/ test/` succeeds; the OCaml suite's LiquidVC cases
  fail in this shell for the pre-existing reason that `austral.exe` cannot load
  `libaustral_cranelift_bridge.so` (no `make bridge` here), which is unrelated
  to this change.

  The run after that fix (id `46680971254`, head `2c56f213`) cleared
  `cargo_stream`, `descriptor` and `frames`, and named the next one: `project_json`
  failed its 120 s window. A 900 s local run reproduced it: the target's
  external check ("an accepted grant has no surrounding whitespace") fired on
  `uz_verify` stored as `" uz_verify"`. That is a **production defect**, not a
  target assertion: `validate` prefix-checked the *trimmed* symbol but kept the
  raw one, and both the authorization engine and `declared_provider_abi` compare
  the exact string — so the document granted a symbol no call names, reading as
  a grant and behaving as none (and an `rs_` grant with a leading space silently
  left the provider-ABI pin). `validate` now refuses surrounding whitespace and
  names the trimmed spelling to write
  (`umbrella/src/project.rs`, test
  `a_grant_symbol_with_surrounding_whitespace_is_refused`). The saved input
  replays clean, `project::tests` → 18 passed and `--test fuzz_project` → 3
  passed.

  The run after that fix (id `46689770318`, head `d3b67d39`) is green: both jobs
  succeeded. `fuzz` passed **all five** per-target 120 s steps
  (`cargo_stream`, `descriptor`, `frames`, `project_json`, `cli`), and
  `nightly-lane` passed 5/5 with `ASAN_UMBRELLA_LIB` at 162. So the weekly job
  is now measured green on a runner, not inferred from local runs. The two
  crash inputs were then committed as corpus seeds and the following run (id
  `46694300873`, head `a85a4de3`) was green on both jobs again, so the seeds
  replay inside the weekly window too.

  **Extension — the capability boundaries (2026-12-02):** two more targets,
  `fuzz/fuzz_targets/capabilities.rs` and `fuzz/fuzz_targets/net_policy.rs`,
  take the blocks `project_json` could only reach by mutating a whole document.
  `capabilities` feeds a `capabilities` block straight to
  `umbrella::project::Capabilities` and holds every derived view to the block it
  came from: `state_rights` is `FsRights::parse` of `rights` (absent is the
  all-rights grant), `root_grants` accepts exactly the roots whose path is UTF-8
  and whose rights parse, one grant per root in document order, and `net_policy`
  succeeds exactly when the block's spellings parse and its `ca` is readable. An
  absolute `ca` is skipped rather than read, so a fuzz input cannot choose a file
  on the host. `net_policy` feeds the `network` block to `NetPolicy::new` and
  asserts the dialect: `new` is exactly as permissive as its element parsers, the
  policy carries one rule per distinct spelling in document order, a wildcard
  admits `api.<suffix>` and not `<suffix>`, an exact host is matched
  case-insensitively, a range admits its own network address and says nothing
  about the other address family, and `udp`/`listen`/`raw` are `Unsupported`
  while `tcp` is `Denied`. Both are bounded smoke windows, not a coverage claim.
  Each ran 180 s from an empty corpus and exited 0: `capabilities` 1 310 651
  execs / 3 136 units, `net_policy` 1 320 218 / 2 791. `cmin` then left 1 021
  files / 53 051 B and 964 / 43 214 B, and two more passes dropped 6 and 11
  more at identical feature and edge counts before a pass dropped nothing
  (1 015 / 52 972 B and 953 / 43 113 B); re-merging each set into the other adds
  0 files / 0 features / 0 edges in both directions, so the committed corpora are
  coverage-equivalent, and `-runs=0` replays 1 015 and 953 seeds clean. The
  weekly job gained one step per target (seven total). Nothing was found in
  these windows; that is the absence of a crash, not evidence of one.

1. Fuzz CLI, JSON project, Cargo stream, CPS header/IR, descriptor text, status
   tags, handle words, and worker IPC under size/depth limits; save minimized
   reproducers. All eight boundaries now have a corpus (steps 1–2, 5–6, 10);
   a fixed-seed failure prints its seed, shape and input, while the
   coverage-guided targets (step 12) keep `fuzz/corpus/<target>/` and save a
   crash input under `fuzz/artifacts/`.
2. Run pure Rust adapter/handle/codec crates under **Miri** and worker/adapter
   tests under **ASan/LSan** (recording JIT limitations explicitly rather than
   silently skipping).
3. Run all 10 required negative mutation controls from
   [the test matrix](docs/umbrella/TEST_MATRIX.md#required-negative-controls)
   in disposable copies: verify baseline green, edit applied, target case fails
   for intended reason, copy cleaned.

**Accept:** Fixed-seed fuzz corpus green, zero sanitizer errors on covered
targets, 10/10 mutation controls verified. **Met (2026-11-30):** all eight
boundaries have a fixed-seed corpus in the `robustness` lane (8/8), all ten
mutation controls hold in the `mutation` lane (10/10), and the Miri/ASan runs
are pinned as the required `nightly` lane (5/5, zero sanitizer reports).
**Extended (2026-12-01):** coverage-guided targets for the Cargo, descriptor
and frame parsers ran 200 986 / 223 068 / 231 396 execs in 30 s windows with
no crash (step 12), and the nightly lane plus those targets are scheduled
weekly in CI (step 13; the workflow itself has not yet run on a GitHub
runner). **Extended again (2026-12-01):** project JSON and CLI targets joined
them (step 14); a 180 s per-target run found a real `auth_engine` defect that
is now fixed (`toml_string`) and a too-strong assertion in the Cargo target
that is now decoded from the stream, after which both targets reran clean for
120 s, and the minimized corpora (2 624 files after the second `cmin` pass,
the two crash inputs included) are the committed seeds. **Extended (2026-12-02):**
`capabilities` and `net_policy` targets cover the capability and network-grant
blocks directly; 180 s each, exit 0 (1 310 651 and 1 320 218 execs), minimized to
1 015 / 953 files — then 4 592 files / 464 055 B of seeds in total, each set
verified coverage-equivalent to its harvest by re-merging in both directions.
**Extended (2026-12-02, remaining boundaries):** `cache_key` covers
`cache::key` (compiler bytes, each module source, the liquid flag and the
provider half; the target varies file *contents* in its own scratch dir, so an
input cannot choose a path), `preflight` covers `policy::preflight` (a reserved
profile or a document authorizing neither stage is refused with a reason; an
accepted one decides `build`/`load` as stated and `call` as its grants do, and
the report carries each decision and U02's scope sentence) and `trust_record`
covers `trust::trust_record` (one signature per export sorted by name, the
descriptor pin is `sha256_bytes` of the admitted document). Harvested at
120–180 s and minimized to a fixed point, then re-minimized with the seed
sweep's units folded back in: `cache_key` 26 files / 3 437 B,
`preflight` 1 287 / 52 173 B and `trust_record` 153 / 8 580 B (`capabilities`
1 009 / 52 897 B and `net_policy` 1 598 / 301 789 B); a second
`preflight` harvest found 63 edges the committed set lacked, so the union was
minimized and now absorbs that harvest with 0 new edges. The same pass over
the three pure parse boundaries settles them at `cargo_stream` 834 files /
107 028 B, `cli` 336 / 47 529 B and `frames` 9 / 169 B unchanged; the
symmetric union test adds 0 new coverage edges in both directions, with only 3–14
feature counters differing between the sets.
**Committed inventory (2026-12-03, re-measured):** after `cache_key` was
re-minimized to its own fixed-point signal (the PID-free scratch directory, see
`fuzz/README.md`), the ten committed sets are **6 513 files / 722 794 B**:
`net_policy` 1 586 / 301 493 B, `preflight` 1 281 / 52 112 B, `capabilities`
1 006 / 52 880 B, `project_json` 834 / 111 698 B, `cargo_stream` 800 / 90 215 B,
`descriptor` 497 / 56 018 B, `cli` 335 / 47 505 B, `trust_record` 151 / 8 577 B,
`cache_key` 14 / 2 127 B and `frames` 9 / 169 B; their replay edge totals are
2 630 / 1 302 / 1 306 / 2 630 / 1 402 / 665 / 700 / 491 / 235 / 66. The boundaries
the coverage layer cannot reach (`adapters`, `frontend`, `staging`, `process`,
`provider::load` needing `dlopen` or a writable tree) keep fixed-seed suites
only, which the robustness lane still measures. Totals: **10 corpora, 6 680 files
/ 782 877 B**, each set re-merged against a fresh harvest in both directions.

**Runner finding (2026-12-02):** the weekly `fuzz` job failed at `net_policy` on
two push runs (`46851636584` at `6c159ce2`, `46868361394` at `4d0a29ba`; steps 13–15
skipped in the second), both times on an assertion this host's aarch64
exploration had not reached. Reproduced as `{"endpoints":["::1"],"allow_ips":[]}` —
the target's canonical-spelling oracle was wrong for a bare IPv6 literal — then,
after fixing that, as `{"endpoints":["[]"],"allow_ips":["::/0"]}`, which exposed a
real parser defect: the bracket form accepted an empty host, so an endpoint
could be granted with no address. `Endpoint::parse` now requires a bracketed
IPv6 address (`[]`, `[]:80`, `[example.com]:443` refused, with unit asserts).
A third finding was the oracle again: with `*.*` and `*` both granted, the bare
suffix is approved by the other rule, so the wildcard claims are now made
against the rule itself. `net_policy` then ran 180 s clean (1 055 759 execs), but
a third push run (`46877728417` at `38aa7e21`) failed the same step again, and
a seed sweep found a second parser defect: the host component was not trimmed,
so `example.com :55` granted a host with a trailing space that could never match
itself, and ` :55` passed the non-empty guard with a blank host. Both branches
now trim the host (with unit asserts for `example.com :55`, ` :55`, `[] :55`).
The re-minimized corpus then re-opened the boundary twice: the target's own
oracle bracketed a bare IPv4 host (`[10.0.0.1]:443`), which the parser rightly
refuses (an oracle defect — it now brackets only an IPv6 host), and the parser
accepted a bare host carrying a colon (`66: :606`), whose canonical spelling
`66::606` is an unrelated IPv6 literal (a bare host with a colon is now refused,
with unit asserts). With both fixed, `net_policy` ran 180 s clean (1 043 588
execs) and its corpus settled at 1 598 / 301 789 B, covering everything the
previously pushed set covered (0 lost edges) and adding the new paths' edges.
`net_policy` then ran 180 s clean (1 125 848 execs) plus four 90 s windows under
different seeds (2.07 M execs), and its corpus was 1 505 files / 297 612 B before
the seed sweep grew it to 2 579; a re-minimization brought it to 1 517 / 278 981 B
with coverage intact in both directions, and the two findings it re-opened then
settled it at 1 598 / 301 789 B. The regression inputs are included. **Runner verified (2026-12-02):** run `46927308306` at `ffc928e9` — after
the two boundary defects the re-minimized corpus re-opened were fixed — both
jobs **success**, all ten fuzz steps (6–15) `success` in 16:42:46–17:07:41,
`coverage-guided fuzz targets` 25m34s and `Miri and AddressSanitizer lane`
5m36s, and the publishing steps `success`. Run `46895707833` at `d3d3a591`
was green on the re-minimized corpora before those defects surfaced, and run
`46889201689` at `4cf72626` before the re-minimization.
`workflow_dispatch` still cannot be exercised from here (no `gh`, no token; the
dispatch API answers 401), and the next scheduled slot is Monday 2026-12-07 04:00
UTC.

### U25 — Lock artifact identity and package a relocatable toolchain
**Status:** `implemented with gaps` (started 2026-12-04: item 1's lockfile
identity half, provider sha256/`DT_NEEDED` identity and strict build policy, and
item 2's `umbrella doctor` diagnosis, stale-on-disk detection and relocatable
prefix are in, as are item 3's `LD_PRELOAD`/loader tampering test, immutable
provider staging before mapping, the versioned on-disk ABI marker that `doctor`
reads, the load-time refusal of a mismatched on-disk handshake, item 1's lock
awareness for the two standalone workspaces, item 1's fold-based hardening key
in `frontend.rs`/`cache.rs` (`--lfi-sandbox`/`--pkg-totality` plus the LFI audit
policy, with `AVM_FUEL_BUDGET` deliberately not used — the `fold` extension is
the termination discipline), and item 2's canonical `D24` claim-identity
payload, its `avm-manifest` signing (verified across tools by `avm-pkg claim
verify` in the package check); the `.avm` cell packaging remains).
**Depends:** U05/U06b/U07/U08/U10/U10b/U18.
**Findings:** UR13/UR15/UR22. **Cases:** PKG01–PKG03/PKG07, AUT05.
**Files:** **new** `umbrella doctor` command, bundle/install layout,
`safestos/pkg/` (`PLAN_avm_pkg.md`) & `D24` claim manifest integration.

1. Bind `Cargo.lock`/features/target (extending `scripts/check-lockfiles`
   awareness to `safestos/adapter-rt` and standalone `safestos/pkg` alongside
   Cranelift 0.138, and keeping `capstd` / `cap-std` enabled where Rust
   capability handles are needed), compiler/bridge/`avm-adapter-rt`/schema ABI
   versions, provider sha256, and relevant transitive native `DT_NEEDED`
   identities; close TOCTOU replace windows via immutable staging/open-fd
   pinning. Also thread and hash the hardening posture (`--lfi-sandbox`,
   `--pkg-totality`, the `AVM_LFI_ALLOW`/`DENY` audit policy) in `frontend.rs` /
   `cache.rs` (`SCHEMA` bump, §2.7) before enabling any LFI-hardened profile.
   Bounded iteration is the `fold` extension, not `AVM_FUEL_BUDGET` (owner
   decision 2026-12-06), so no fuel budget is threaded or keyed.
2. Package into a fresh relocatable prefix for the Austral + LFI cell-linking
   toolchain (removing `../austral` and `current_exe()/deps` assumptions);
   extend `umbrella doctor` to detect version mismatches (reading compiled
   bridge/`avm-adapter-rt` version symbols) and optionally report `cps_worker`
   (`plan_lfi.md` L7) and `cps2cell` (`PLAN_avm_pkg.md`) without running target
   code. Align signed bundle manifests with `safestos/pkg/avm-manifest`
   (post-quantum D24 claim envelope; since 2026-12-06 its manifest v4 and
   `.avm` cell v2 and `GAVMPK02` pack signatures are ML-DSA-65 too) + `.avm`
   cells and `PLAN_distributed_security.md` D24.
3. Test offline locked rebuilds, moved install prefix, `RUSTFLAGS`/`LD_PRELOAD`
   tampering, and mismatched bridge/`avm-adapter-rt` handshake refusals.

**Landed (2026-12-04, item 1's lockfile half):** the bridge's 0.131 → 0.138
bump (`7d3e98d81`) regenerated only the bridge's own lock, so
`umbrella/Cargo.lock` and `fuzz/Cargo.lock` no longer resolved against it and
every harness suite (`--locked --offline`) refused to run. Both locks are
regenerated, and `scripts/check-lockfiles` (with a three-verdict `--selftest`)
is wired into `scripts/verify-invariants` so the same drift fails the gate; see
[`docs/umbrella/EXECUTION.md`](docs/umbrella/EXECUTION.md#lockfile-drift-after-the-cranelift-0138-bump-2026-12-04).
This is item 1's lock identity, not the packaging work below.

**Landed (2026-12-04, item 2's diagnosis half):** `umbrella doctor`
(`umbrella/src/doctor.rs`, `Action::Doctor`, the `main.rs` branch) stats the
front-end, its bridge library and the `avm-adapter-rt` rlib, and reports the
compiled `ADAPTER_ABI_VERSION`/`BUFFER_ABI_VERSION` without spawning the
front-end, cargo or target code; a missing required piece exits 1, a missing
adapter runtime is a warning. `doctor` is a subcommand only as the last token,
so a `doctor.aum` path stays a path. The lib test count moved 162 → 168, then to
169 when the ABI comparison landed (`ASAN_UMBRELLA_LIB`'s pin and this record
together).

**Landed (2026-12-04, item 1's ABI version detection):** the `abi` check is now
a comparison, not a report. It reads the scalar ABI number from the *linked*
adapter runtime (`austral_cranelift_bridge::adapters::SCALAR_ABI_VERSION`,
re-exported from `avm-adapter-rt`) and refuses when `ADAPTER_ABI_VERSION`
differs, naming both numbers and exiting 1, because descriptors written with one
encoding cannot be decoded by the other. The lib test
`the_descriptor_abi_is_the_encoder_the_runtime_ships` fails on the same drift, and
the `interface.rs` comment that claimed a bridge test pinned the equality now
names the real enforcement. **Limit:** this compares two crates compiled into
the binary, so a *stale on-disk* bridge `.so`/rlib is still not detected — none
carries a versioned symbol to read — and the buffer transport has no runtime
counterpart; that stays in the U25 gap below.
See [`docs/umbrella/EXECUTION.md`](docs/umbrella/EXECUTION.md#u25--umbrella-doctor-2026-12-04).

**Landed (2026-12-04, item 1's `PKG07` strict build policy):**
`umbrella --deny-build-overrides` makes the build environment a refusal instead
of a record: the same `build_environment` pairs and `cargo_config_files` list
the run prints are passed to `cargo::deny_build_overrides` inside the
`build_allowed` branch, before `cargo metadata`, the build or the front-end, and
the first override (variable and value, or config path) exits 1. Without the
flag they stay recorded in the cache key; `RUSTC_WRAPPER`
`RUSTC_WORKSPACE_WRAPPER` were already refused. Measured: `cargo test --locked
--offline --lib -- cargo:: cli::` 41 passed; `--test cli` 10 passed (the new
end-to-end test proves the refusal occurs with a fake `cargo` marker still
absent); full `--lib` 170 passed; `ASAN_UMBRELLA_LIB` 1 pass (`asan: 170
passed`, exit 0); `SUITE_UMBRELLA_CLI` pin 9 → 10. **Limit:** the policy is
opt-in and covers only umbrella's own crate build, not generated-adapter
`rustc` invocations; artifact sha256/`DT_NEEDED` binding remains open.
See [`docs/umbrella/EXECUTION.md`](docs/umbrella/EXECUTION.md#u25--strict-build-override-policy-pkg07-2026-12-04).

**Landed (2026-12-05, item 1's provider identity):** the selected path is no
longer the identity. `umbrella/src/elf.rs` reads an ELF image's SHA-256 and its
`DT_NEEDED` names from the dynamic section without mapping the library (mapping
runs its initializer), and `cargo_build` identifies the artifact it selected
before anything maps it. The identity is printed, carried in the `artifact`
JSON event as `provider{path,sha256,needed}`, and read from the *copy* a cache
hit will map; `store_provider` re-reads the stored copy and refuses when its
identity differs from the built bytes, so a swap between build and store is a
refusal rather than a mislabelled entry. A prebuilt provider (build not
authorized) is identified the same way. Measured: `cargo test --locked --offline
--lib -- elf::` 6 passed; full `--lib` 185 passed. **Limit:** the list is
recorded, not resolved against a pinned loader path.

**Landed (2026-12-05, item 1's immutable provider staging):** identity alone
left the window between the digest read and `dlopen` open. `elf::stage_pinned`
now copies the identified bytes into a directory this process owns, under the
file name `<sha256>.so`, read-only, published by atomic rename; the copy is
re-read when its name already exists and a name that does not hold its bytes is
a refusal. `main` maps that path (and the adapter crate links it), so the
loader opens our copy rather than the build or cache path a second writer could
replace; bytes that changed between identification and staging are refused by
name. With a cache root the copy lives under `<cache>/providers/` (a stable path
across runs); without one it lives in a private staging directory retained for
the process. Measured: `--test scalar_roundtrip` 3 passed (including the live
JIT run through generated adapters, so mapping and linkage both follow the
pinned path); `--lib -- elf::` 7 passed; full `--lib` 187 passed. **Limit:** a
writer able to write the pinned directory could still rename over the target;
holding the mapping open by fd would close that residual window too — it does
now, see the fd-held mapping block below (2026-12-05).

**Landed (2026-12-05, item 2's stale-artifact detection):** `doctor` resolved
the bridge only as `safestos/cranelift/target/release/…`, so a prefix or a
stale checkout copy was invisible. It now resolves `[prefix]/lib/`, then the
checkout path, then beside the front-end, and adds `bridge-freshness` and
`adapter-freshness`: each compares the artifact's mtime with the newest source
in `safestos/cranelift/src` or `safestos/adapter-rt/src` (plus `Cargo.toml` and
`Cargo.lock`). An artifact older than its tree is a required failure naming the
newer source and the rebuild command; in an installed prefix, where no sources
exist, the check reports "freshness not comparable" instead of claiming fresh.
Measured: the three new doctor tests (`a_bridge_older_than_its_sources_fails_the_report`,
`a_bridge_newer_than_its_sources_is_fresh`,
`an_adapter_runtime_older_than_its_sources_is_stale`) pass in the 185-test lib
run. **Limit:** this is mtime-based, so a rebuild of unchanged sources leaves an
older-looking artifact; it deliberately does not fail that case, because no
cryptographic version symbol exists to read on disk yet.

**Landed (2026-12-05, item 2's relocatable prefix):** `scripts/install-umbrella
--prefix DIR` stages `bin/umbrella`, `bin/austral`,
`lib/libaustral_cranelift_bridge.so` and `lib/libavm_adapter_rt.rlib`, and
refuses (exit 3) a missing piece by name. The driver now resolves its front-end
from the running executable (`<prefix>/bin/austral`) before the compile-time
`CARGO_MANIFEST_DIR/../austral` fallback (`umbrella/src/layout.rs`), the
front-end's `LD_LIBRARY_PATH` includes the prefix's `lib/`, and `doctor` reads
the prefix bridge. `umbrella/tests/install_prefix.rs` installs a prefix, moves
it, and runs the moved driver's `doctor` with `AUSTRAL_BIN` and
`UMBRELLA_ADAPTER_RT_RLIB` removed: exit 0, every detail under the new path,
and no mention of the old location; the installer's missing-piece and
no-prefix refusals are separate cases (3 passed). The suite is wired as
`SUITE_UMBRELLA_INSTALL_PREFIX` (required, 3 tests) in `scripts/test-umbrella`.
**Limit:** the prefix carries no `avm-manifest` signing; the `--cratedir`
default now prefers a project-local or prefix-local `rscrate` (2026-12-15, see
below). (2026-12-15: the optional `cps_worker`/`cps2cell` helpers are now staged
when present, see below.)

**Landed (2026-12-05, item 3's `LD_PRELOAD` tampering test):** item 3 names
`RUSTFLAGS`/`LD_PRELOAD` tampering, and only the first had a test. The child
environment allowlist is now a named predicate (`process::inherited`), unit
tested to refuse `LD_PRELOAD`, `LD_LIBRARY_PATH`, `LD_AUDIT`, `AUSTRAL_BIN`,
`UMBRELLA_ADAPTER_RT_RLIB`, `CARGO_BUILD_TARGET` and `RUSTC_WRAPPER` while
keeping `PATH`/`HOME`/`RUSTFLAGS`/`CARGO_HOME`. The end-to-end half is
`umbrella/tests/cli.rs::loader_tampering_does_not_reach_a_build_child`: a fake
`cargo` dumps its environment and exits 1, and a run with a (missing, so
ignored) `LD_PRELOAD`, `/evil/lib` on `LD_LIBRARY_PATH` and `AUSTRAL_BIN` set
still reaches cargo metadata, whose recorded environment has none of the three
and does have `PATH`. Measured: `--lib -- process::tests::loader` 1 passed;
full `--lib` 186 passed; `--test cli` 11 passed (10 before), `SUITE_UMBRELLA_CLI`
pin 10 → 11 and `ASAN_UMBRELLA_LIB` 185 → 186.

**Landed (2026-12-05, item 2's versioned on-disk ABI symbols):** the `abi`
check compares two crates compiled into the binary, so a stale `.so`/rlib on
disk was still invisible — none carried a version a file reader could see.
`avm-adapter-rt` now exports `au_scalar_abi_v1` (the name *is* the version; a
`const` assertion fails the build if `SCALAR_ABI_VERSION` moves without
renaming it), and `umbrella/src/elf.rs` reads the defined symbol names of an
ELF image (`.dynsym` and `.symtab`) or of an `ar` archive's object members
with no mapping and no `nm` — the same no-map rule as the `DT_NEEDED`
reader. `doctor`'s new `abi-on-disk` check scans the bridge and adapter runtime
for `au_scalar_abi_v<n>`: equal versions are reported as read, a different one
is a required failure naming both versions and the rebuild, and a readable
artifact with no marker at all is a required failure saying it predates the
marker (`rebuild: make bridge`). A file that is neither ELF nor an archive is
reported as "on-disk ABI not comparable" rather than as agreeing, which keeps
the prefix test's synthetic pieces honest. Measured: `--lib` **194 passed**
(187 + four symbol-reader tests + three `abi-on-disk` tests); `--test doctor`
**4 passed**, its complete-layout expectation now naming `abi-on-disk` as an
explained gap on the scratch layout; `ASAN_UMBRELLA_LIB` pin 187 → 194; `readelf
--dyn-syms` on the pre-change release bridge finds no `au_scalar_abi_v1`, while
the adapter-runtime rlib built from the changed source contains it. **Limit:**
the checkout's release bridge predates the marker until `make bridge` runs (this
host could not run that release rebuild: it would recompile the whole bridge
for a different `rustc` and the disk had ~3 GB free), so `umbrella doctor` on
this tree reports exactly that rebuild.

**Landed (2026-12-05, item 3's load-time ABI handshake):** `doctor` named a bad
artifact but did not stop a run from using one. `elf::scalar_abi_versions`
(extracted from `doctor`, which now calls it) is the one symbol-table reader;
`elf::on_disk_abi` classifies an artifact as agreeing, unversioned, mismatched
or not comparable, and `elf::require_scalar_abi` turns a *provable* mismatch
into a refusal before the artifact is linked or spawned. It is called at the two
points of use: `adapters::build_at` checks the resolved `avm-adapter-rt` rlib
before `rustc` is spawned, so no wrapper is compiled against another version's
encoder, and `frontend::compile` checks the first existing bridge candidate —
the one the loader will find — before the `austral` child is spawned, because
loading the bridge runs its initializer. The message names the piece, both
versions and the rebuild. An unversioned artifact (built before the marker) is
not a mismatch — silence cannot prove disagreement — so load proceeds and
`doctor`'s required `abi-on-disk` check remains the thing that fails it; a file
that is neither ELF nor an archive stays "not comparable". Measured: `--lib`
**202 passed** (194 + four `on_disk_abi` verdict tests + three adapter-runtime
handshake tests + one front-end refusal test); `--test doctor` 4 passed;
`--test scalar_roundtrip` 3 passed (it builds against this checkout's
pre-marker rlib, i.e. exactly the unversioned case); `--test install_prefix` 3
passed; `ASAN_UMBRELLA_LIB` pin 194 → 202 (`asan: 202 passed`). The bridge
refusal test writes a synthetic ELF naming `au_scalar_abi_v9` where the loader
would look and asserts the child never ran. **Limit:** the checkout's release
bridge still predates the marker, so it is the unversioned case here and
`doctor` reports it; `doctor`'s own message for a mismatch and the load refusal
share the reader but not the text.

**Landed (2026-12-05, item 1's standalone lock awareness):**
`scripts/check-lockfiles` resolved only `umbrella` and `fuzz`, so the two
standalone workspaces carried locks no lane checked — `safestos/adapter-rt`
(tested with `cargo test --manifest-path`) and `safestos/pkg`, whose seven
members resolve from one workspace lock and whose avm-pkg lane builds
`--locked`. Both are now entries in the same `--locked --offline` resolve, and
the selftest grew the shape they have: a workspace whose *member* version bumps
without regenerating the workspace lock must be refused (its two earlier cases
cover a path dependency and an unavailable registry crate). Measured:
`--selftest` **5/5**; the real run reports `umbrella`, `fuzz` and `adapter-rt`
`[pass]`, with `safestos/pkg` a `[gap]` on this host because the offline index
lacks `blake3 1.8.9` (the version its lock pins), so the script exits 3 and the
gate reports the explained gap; `scripts/check-census` exit 0 (351 statements,
206 distinct, 144 table rows, 152 covered) after the gate's check text moved to
"the four downstream lockfiles". **Limit:** this is resolution, not compilation:
a lock can resolve and still name a yanked or unbuildable crate, and `pkg`'s own
gap needs a warm registry to decide.

**Landed (2026-12-05, item 2's `D24` claim-identity payload):** umbrella emitted
only a `trusted`-block fragment, and the plan's §2.7 rule is one signing layer
(`avm-manifest`), so a second signed format was never the answer.
`umbrella --emit-bundle-manifest FILE` now writes the canonical claim document
`D24` item 1 describes, from facts the run measured: module and profile, the
project schema, each source file's SHA-256, the CPS digest and size, the
provider's SHA-256, `DT_NEEDED` names and scalar ABI, the descriptor digest, the
feature set, the grants and the typed export signatures. Every object is
rebuilt from a `BTreeMap` and every set is sorted, so the same facts always give
the same bytes and the printed SHA-256 is a stable bundle identity (a plain
`serde_json::Map` would not do: Cedar enables `preserve_order`, making it
insertion-ordered). The document states the signing layer in `signing: {format:
"avm-manifest", signed: false}` and lists the `D24` fields this run does not
measure in `unbound` — `approved_statements`, `object_capture_sha256`,
`policy_epoch`, `proof_artifacts`, `theory` — instead of omitting them, because
an absent claim must be named. The flag needs a project document, and that is a
usage refusal (exit 2) *before* cargo, not a failure after a build. Measured:
`--lib` **205 passed** (202 + two trust tests + one CLI parser test); `--lib --
trust:: cli::` 33 passed; `--test cli` **12 passed** (11 + the
bundle-without-project refusal, whose fake cargo proves it never ran);
`--bin umbrella` builds; `ASAN_UMBRELLA_LIB` pin 202 → 205 (`asan: 205
passed`), `SUITE_UMBRELLA_CLI` pin 11 → 12. **Limit:** the
document is the payload an `.avm` cell carries, not a signed artifact: umbrella
adds no signature and no `.avm` packing (`avm-cli pack`/`cps2cell`). The `D24`
step-3 deployment gate now exists in `avm-pkg deploy` (signature, freshness,
evidence class and `unbound` checks) and the manifest/cell formats are
ML-DSA-65; umbrella still emits `signed: false` by design.

**Landed (2026-12-05, item 2's optional helper report):** item 2 names
`cps_worker` (`plan_lfi.md` L7) and `cps2cell` optionally, "without running
target code". `doctor` now reports both — resolved beside the front-end, in the
bridge's release directory, on `PATH`, or (for `cps2cell`) through
`AVM_CPS2CELL` — by presence only and never by executing them: the worker runs
target code and `cps2cell` builds a cell, so running either would contradict
the report's own promise. Both are non-required, so their absence warns instead
of deciding the status. Measured: `--lib` **206 passed** (205 + the
present/missing-helper test); `--lib -- doctor::` 12 passed; `--test doctor`
**4 passed** (its complete-layout expectation now names the two helpers as
reported-but-absent); `ASAN_UMBRELLA_LIB` pin 205 → 206 (`asan: 206 passed`).
**Limit:** this is a presence check: it cannot tell whether a present
`cps_worker` is the right build, and checks no version or signature for either
helper.

**Landed (2026-12-05, item 1's fd-held mapping):** the pinned copy closed the
window between identification and `dlopen` only down to the last step: the
loader still opened `<sha256>.so` *by name*, so a writer with access to the
pinned directory could rename over it afterwards. `elf::PinnedImage` now opens
the copy once and reads its digest **through that descriptor** (and refuses an
optional expected identity that disagrees), `stage_pinned` re-opens the
published copy and identifies *that* descriptor rather than trusting the bytes
it just wrote, and `policy::dlopen_held` maps the image the descriptor refers
to. `main` threads the `PinnedImage` through admission and
`ProviderSet::load_pinned` maps it, keeping the descriptors alive for the life
of the set. Two measured details are load-bearing: the name handed to `dlopen`
is a `0600`-directory symlink of its own pointing at `/proc/self/fd/<n>`, not
that path directly, because the loader caches an image under the requested
name forever while descriptor numbers are reused — naming both mappings
`/proc/self/fd/3` made the second library resolve the first one's symbols
(caught by the existing preload test, which then read the wrong value); and the
descriptors are held because closing them lets a later pin reuse the number.
Measured: `--lib` **208 passed** at the mapping patch (206 + the rename-over-the-path test, which
asserts the held image still returns its own value after the path is replaced,
and the identity-mismatch test); `--lib -- provider::` 12 passed; `--test
scalar_roundtrip` **3 passed** (the live JIT run still maps and links); `--test
linking` 1 passed; `ASAN_UMBRELLA_LIB` pin 206 → 208 (`asan: 208 passed`).
**Also landed (the adapter's name-based binding):** the generated adapter
cdylib can only record the copy's *path* in `DT_NEEDED`, so
`PinnedImage::names_held_image` compares the path's device and inode with the
held descriptor and `require_names_held_image` refuses when they differ —
`build_adapters` calls it before the crate is built (the path recorded in
`DT_NEEDED` must be the admitted copy) and after `load_for_jit` (every
`DT_NEEDED` name has been resolved by then, so a replaced path means the
adapter bound an image this run never identified). A supervised run checks
before handing the path to the worker. **Limit:** this is detection, not
prevention: a writer that restores the original name after the adapter is
mapped leaves the check green, though the mapping already resolved is
unchanged; and the worker maps its adapter in its own process, so only the
driver's hand-off is checked. Measured: `--lib` **209 passed** with the
held-name test, which renames over the pinned path and requires the refusal to
name the phase it ran in.

**Also landed (the worker's own pin):** only the provider's path crosses the
supervised boundary, so `umbrella_worker` opens the image once and maps that
descriptor (`PinnedImage::open` + `load_pinned`/`map_only_pinned`) instead of
re-opening the name it was handed; its admission line reports the descriptor
count. Two tests: `provider::the_workers_admission_maps_its_own_held_descriptor`
opens, replaces the path, then maps and requires the held value (`--lib`
**210 passed**, measured), and
`supervised::the_supervised_worker_maps_the_provider_through_its_own_held_descriptor`
drives the real worker through a deliberately ungranted call so its captured
stderr surfaces, requiring `(mapped through 1 held descriptor(s))`; the
`SUITE_UMBRELLA_SUPERVISED` pin moves 24 → 25. The new supervised case was not
executed in the environment this was edited in (no terminal), so the pin is a
claim about the suite's size, not a recorded pass.

**Landed (2026-12-06, item 1's fold-based hardening key):** the front-end had
no hardening input at all: `compile` passed `--use-cps-jit --emit-cps-only
--emit-cps-bundle --target-type=tc`, so a sandboxed or totality-checked profile
had no seam, and an ambient `AVM_LFI_SANDBOX` could select the checked-memory
lowering in `Compiler_cps` without the cache key ever seeing it. The posture is
now one value, `frontend::Hardening { sandbox, totality, allow, deny }`:
`compile_with` passes `--lfi-sandbox` and `--pkg-totality=true` only when asked,
sets `AVM_LFI_SANDBOX=1` only then, carries the LFI audit policy as data (it can
only tighten, so an inherited value is preserved rather than dropped), and
removes `AVM_LFI_SANDBOX` / `AVM_FUEL_BUDGET` from the child, so neither a shell
lowering choice nor a bridge budget can shape the artifact behind the key.
`Artifact` records the posture, `cache::SCHEMA` moved to
`umbrella.frontend-cache/2`, and the key hashes `sandbox`, `totality` and the
presence-tagged `allow`/`deny` pair (unset ≠ empty: an empty allowlist admits
nothing). **Bounded iteration is `fold`, not fuel** (owner decision
2026-12-06): the `Liquid_Fold` extension and `--pkg-totality`'s structural
descent are terminating by construction, so `AVM_FUEL_BUDGET` is deliberately
not threaded or hashed, and `AVM_LFI_BTI`/`PINNED_REG` are mapped-code
properties fixed after the `--emit-cps-only` artifact exists. `compile(...)`
keeps its signature for existing callers and delegates with
`Hardening::none()`, which is what the driver uses today. Measured:
`cargo check --locked --offline --lib --tests` exit 0 (9m44s); `--lib --
frontend::` **25 passed** (the two new tests included: the unhardened posture
passes no switch and scrubs the fuel budget; the hardened one passes both
switches with its own allowlist and an unset deny); `--lib -- cache::` **7
passed** (the new key test proves sandbox, totality, a deny extension and
unset-vs-empty allowlist all move the key); `--test cache` **7 passed** (the
round-trip now carries `hardening`). **Limit:** no profile requests the
hardening switches yet — `Hardening::none()` is the driver's only construction —
so the seam is exercised by tests, not by a shipped profile; `U26` owns the
profile that sets them.

**Landed (2026-12-08, the installed demo):** the accept clause is now measured,
not just the layout. `avm-adapter-rt` is dependency-free (its one libc symbol is
declared in `callbacks.rs`), so a moved prefix's `lib/libavm_adapter_rt.rlib`
really is enough to build the generated wrappers; before that the wrapper build
failed `E0463` looking for libc's metadata beside the rlib. `--cratedir` is
canonicalized before the build, so the demo can name a provider beside the
project instead of a checkout path. `scripts/umbrella-release-gate --package`
installs, moves and runs the Demo module from outside the checkout with the
measured result (see U30's 2026-12-08 entry). **Limit:** the prefix still carries
no `avm-manifest` signature or `.avm` cell.

**Landed (2026-12-15, relocatable cell helpers):** `scripts/install-umbrella`
now stages the optional `bin/cps_worker` and `bin/cps2cell` beside the
front-end when they are available (found in the bridge release directory, the
bridge debug directory, or the checkout root, or named explicitly with
`--cps-worker`/`--cps2cell`; an explicitly named missing path is exit 3, while
an absent auto-discovered helper is skipped because both are optional).
`doctor`'s `cps2cell` lookup now also checks the front-end's own directory,
which is `bin/` in a prefix, matching the existing `cps_worker` lookup. The
moved-prefix test stages both helpers and requires `doctor`'s `cps-worker` and
`cps2cell` details to name `bin/cps_worker` and `bin/cps2cell` under the new
location. Measured: `cargo test --locked --offline --manifest-path
umbrella/Cargo.toml --test install_prefix` → 3 passed; `--lib doctor::` → 12
passed. **Limit:** the prefix still carries no `avm-manifest` signature or
`.avm` cell.

**Landed 2026-12-15 (`cap-std` default alignment).** `umbrella/Cargo.toml`'s
`full-bridge` feature now also enables `austral_cranelift_bridge/capstd`, so the
default umbrella binary and its project capability path compile the real
cap-std-backed module instead of the stub; `--no-default-features` still leaves
it out for the standalone fuzz targets. `umbrella/Cargo.lock` gained the
bridge's cap-std dependency graph (96 lines, resolved `--offline`). Measured:
`cargo check --locked --offline --manifest-path umbrella/Cargo.toml` → exit 0
(9m44s, host aarch64); `bash scripts/check-lockfiles` → 4/4 `[pass]`;
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --test
install_prefix` → 3 passed (4m18s, rebuilt with the new default);
`python3 scripts/umbrella-release-gate --package` → `[pass]`. **Limit:** the full default umbrella suite was not re-run; the bridge's own `SUITE_CAPSTD`
still runs with its explicit `--features test-stubs,capstd`.

**Landed 2026-12-15 (relocatable `--cratedir` default).**
`layout::crate_dir` resolves the provider crate without a flag from the project
document's sibling `rscrate`, then from `<prefix>/share/umbrella/rscrate`, and
only then from the checkout's `modules/rscrate`; `with_defaults` passes the
project directory. `scripts/umbrella-release-gate --package` no longer passes
`--cratedir rscrate` for the moved-prefix Demo or missing-entry runs, so the
package check exercises the project-local default. Measured: `cargo test
--locked --offline --manifest-path umbrella/Cargo.toml --lib layout::` → **10
passed** (four new resolver cases); `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** at this landing no release prefix shipped
a `share/umbrella/rscrate` (closed by the next entry); the prefix still carries
no `avm-manifest` signature or `.avm` cell.

**Landed 2026-12-15 (provider crate staged in the prefix).**
`scripts/install-umbrella` now stages `umbrella/modules/rscrate` (or
`--rscrate DIR`, excluding `target/`) under `<prefix>/share/umbrella/rscrate`,
so the fallback `layout::crate_dir` already resolves exists in a moved prefix;
an explicitly named crate without `Cargo.toml` exits 3, an absent
auto-discovered one is skipped. The release-gate package check no longer copies
`rscrate` beside the project: it requires the moved prefix's
`share/umbrella/rscrate/Cargo.toml` and runs Demo with only the prefix copy,
and the selftest gained the missing-crate refusal and now reports **19/19**.
Measured: `bash -n scripts/install-umbrella`; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --test install_prefix` → **3 passed** (the
moved-prefix test asserts the staged provider crate and that `target/` is not
copied); `python3 scripts/umbrella-release-gate --selftest` → 19/19;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** at this landing the prefix carried no
signed `.avm` cell (closed by the next entry); the bundle manifest itself is
still unsigned.

**Landed 2026-12-15 (staged `.avm` cells in the prefix).**
`scripts/install-umbrella --cell FILE` (repeatable) checks the `AVMC` magic and
stages each cell at `<prefix>/share/umbrella/cells/<basename>`; a missing or
non-`AVMC` cell exits 3. `doctor` now reports a `cells` check by reading only
each staged cell's `AVMC` header (magic and version 2/3) — never mapping or
executing it — and a bad cell decides the status. The release-gate package
check builds a real signed cell with the checkout's `avm-pkg`/`austral`/
`cps2cell` when `avm-pkg` is built, stages it, and requires the moved prefix's
`doctor` to report it; the selftest gained the positive and missing-cell cases
and now reports **21/21**. Measured: `bash -n scripts/install-umbrella`;
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --test
install_prefix` → **4 passed** (staged-cell report and bad-magic refusal
included); `--lib -- doctor::` → **13 passed**; `python3
scripts/umbrella-release-gate --selftest` → 21/21; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** `doctor` checks cell shape, not the
ML-DSA-65 signature; the signed bundle manifest itself is still not produced
by umbrella.

**Landed 2026-12-15 (PKG02's on-disk ABI refusal in the package check).**
`scripts/umbrella-release-gate --package` now builds a second prefix whose
adapter runtime rlib is a same-length byte rewrite of the real one with
`au_scalar_abi_v1` → `au_scalar_abi_v9`, and requires `doctor` to exit non-zero
with `ok: false` and the `abi-on-disk` check naming `exports scalar ABI 9`.
The selftest gained the exit-0 and unnamed-mismatch refusals and now reports
**23/23**. Measured: `python3 scripts/umbrella-release-gate --selftest` →
23/23; `python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo
result `-1781872834555808882`, wrong-ABI prefix refused). **Limit:** the
control covers the adapter runtime's on-disk marker; the signed bundle
manifest itself is still not produced by umbrella.

**Landed 2026-12-15 (signed bundle claim envelope via `avm-manifest`).**
umbrella now depends on the in-tree `avm-manifest` crate (the one ML-DSA-65
signing layer) and `--emit-bundle-manifest <json>` accepts
`--claim-out <file> --claim-seed <hex32> --claim-epoch <n>
[--claim-issued-unix <n>]`. After writing the canonical `umbrella-bundle/2`
bytes, umbrella signs those exact bytes with `avm_manifest::claim::sign_claim`
into a D24 ML-DSA-65 envelope and prints the verifying key; missing or partial
claim flags, or claim flags without `--emit-bundle-manifest`, are usage errors
(exit 2). `umbrella/Cargo.lock` and `fuzz/Cargo.lock` gained the offline
ML-DSA-65/blake3 graph.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--lib -- cli:: trust::` → 36 passed (cargo-build/trust-claim and parser cases
included); `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--test entry -- the_emitted_bundle_manifest_signs_into_a_d24_claim` → 1
passed (a full CLI run signs the emitted payload and verifies it against the
seed's key); `--test cli` → 13 passed; `bash scripts/check-lockfiles` → 4/4
`[pass]`; `python3 scripts/umbrella-release-gate --selftest` → 23/23.
**Limit:** the envelope is verified in the Rust test with `verify_claim`, not
by invoking the `avm-pkg claim verify` CLI; the `.avm` cell is still staged as
a separate tool-built artifact, not built by umbrella.

**Landed (2026-12-15, cross-tool claim verification in the package check).**
`scripts/umbrella-release-gate --package` now runs the moved prefix a second
time from a generated project document (the provider the Demo run left pinned
in a cache directory, pinned by sha256 and its traced exports) and requires it
to emit the bundle manifest and sign it into a D24 claim. When the checkout's
`avm-pkg` is built, the gate signs the same payload with `avm-pkg claim sign`
for the seed's verifying key, runs `avm-pkg claim verify --claim … --trust …
--now … --epoch … --max-age 60 --payload-out …`, and requires exit 0, a
`verified` report, and the extracted payload bytes to equal the emitted
manifest; an absent `avm-pkg` leaves that half unmeasured, like the cell build.
The selftest gained the failing-claim, missing-envelope, refused-claim,
unverified-report and payload-mismatch cases and now reports **28/28**.
Measured: `python3 scripts/umbrella-release-gate --selftest` → **28/28**;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`, umbrella claim accepted by `avm-pkg claim verify`); a
wrapper `AVM_PKG_BIN` that exits 3 on `claim verify` made the package check
exit 1 naming the refusal and the unverified report. **Limit:** the `.avm` cell
is still staged as a separate tool-built artifact, not built by umbrella.

**Landed (2026-12-16, PKG03 normalized bundle identity).** The bundle manifest
recorded each source with its caller-supplied path, so naming the same project
by an absolute path in another root gave a different claim identity.
`trust::source_identity` now records a source inside the project document's
directory relative to that directory with `/` separators (resolving `.`/`..`
and symlinks when the paths exist); a source outside the project keeps its
lexically normalized path. The release-gate package check copies the claim
project into a second root, names the project and source absolutely from
another working directory, and requires the emitted bundle bytes to equal the
first run's; the selftest gained the failed second run and differing identity
cases and now reports **30/30**. Measured: `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --lib -- trust::` → **13 passed**;
`--test entry -- the_bundle_identity_is_normalized_across_project_roots` → **1
passed**; `python3 scripts/umbrella-release-gate --selftest` → **30/30**;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the identity normalization covers sources
inside the project tree; a source outside it is outside the scope the manifest
claims and keeps its absolute path. The `.avm` cell is still staged as a
separate tool-built artifact, not built by umbrella.

**Landed (2026-12-16, staged cell signature verification).** `doctor` used to
read only a staged `.avm` cell's `AVMC` header, so a corrupted or wrongly
signed cell read as present. `avm-manifest` now exposes the shared raw
primitives `sign_raw_ml_dsa65` / `verify_raw_ml_dsa65`; `install-umbrella
--cell-signer HEX` (repeatable) validates a hex-encoded 1952-byte ML-DSA-65
verifying key and stages it under `share/umbrella/trust/<id>.pub`. When any
signer key is staged, `doctor` splits each v2/v3 cell's 3309-byte trailer and
requires the signature to verify under a staged key; a tampered cell decides
the status with `signature does not verify under any staged signer`. With no
signer key staged, the `cells` check is an explicit non-required gap
(`signature not checked: no signer key staged under ...`), never a verified
cell. The release-gate package check passes the verifying key `avm-pkg build`
reports, requires `signature verified` in the moved prefix's `doctor`, and
installs a second prefix whose staged cell is edited after signing and
requires `doctor` to exit non-zero naming the signature refusal; the selftest
reports **33/33**. Measured: `cargo test --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-manifest a_raw_ml_dsa65_signature` → 1 passed;
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
doctor::` → **13 passed**; `--test install_prefix` → **6 passed** (staged
signer verifies a real cell and a tampered one fails); `python3
scripts/umbrella-release-gate --selftest` → **33/33**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`, real signed cell verified and tampered copy refused).
**Limit:** trust is a staged key file, not a path-anchored trust store.

**Landed (2026-12-16, `.avm` cell built and signed by umbrella).** Umbrella
used to run the front end and stage a cell built by another tool. The shared
cell layout moved from `avm-exec` into `avm-manifest`
(`safestos/pkg/avm-manifest/src/cell_builder.rs`; `avm-exec` re-exports it, so
its callers and tests are unchanged), which puts the cell format beside the ML-
DSA-65 signature layer umbrella already depends on. Umbrella now accepts
`--emit-cell <file>` with `--cell-seed <hex32>`, `--cell-drv <hex32>`, optional
`--cell-caps <json>` and optional `--cps2cell <bin>`. It requires an admitted
project run, writes the bundle CPS to a private work directory, runs
`cps2cell --allow-all` to capture the AVCE container, then calls
`avm_manifest::cell_builder::build_cell` to lay out and sign the v3 cell;
`--allow-all` is a new explicit capture flag on `cps2cell`, because that
helper only compiles to bytes and never executes a module, so execution grants
stay with the host. On success it prints the byte size, function/import/reloc
counts, derivation hash and ML-DSA-65 verifying key. In `umbrella/tests/entry.rs`,
`umbrella_builds_and_signs_a_cell_from_the_admitted_bundle` builds a cell from
a fake `cps2cell` AVCE, parses it with `CellView::parse`, checks version 3, the
requested derivation hash, the capability table and the `compute` symbol,
requires the signature to verify under the seed's key, requires a flipped
trailer byte not to verify, and requires `--emit-cell` without `--project` to
exit 2. The release-gate package check now also has the moved prefix emit its
cell from the real Demo run, copies it into a second prefix, and requires the
installed `doctor` to report `signature verified`; the selftest checks missing
cell emission and an unverified detail as red. Measured (2026-12-16, host
aarch64): `cargo test --locked --offline --manifest-path safestos/pkg/Cargo.toml
-p avm-manifest cell_builder` → **4 passed**; `cargo check --locked --offline
--manifest-path safestos/pkg/Cargo.toml -p avm-exec` → exit 0;
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
cli::` → **25 passed**; `--test entry` → **15 passed**;
`python3 scripts/umbrella-release-gate --selftest` → **35/35**;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`, the umbrella-built cell verified by the installed
doctor); release bridge rebuilt with `-j 2`, staged, and
`make check-bridge-fresh` / `make check-bridge-copy` exit 0. Harness pin
`SUITE_UMBRELLA_ENTRY` 12 → 15 (the tree already had 14
entry tests; the new cell case makes 15). **Limit:** umbrella requires a
project document and explicit 32-byte seed and derivation hash for the cell;
the manifest path is not a second cell builder, and `avm-pkg build` itself still
spawns `cps2cell` without `--allow-all`, so its gated-call builds remain
limited as before.

**Landed (2026-12-16, path-anchored trust store).** `doctor` used to trust any
hex `.pub` file under `<prefix>/share/umbrella/trust/` for every staged cell,
and the installer named such files only by a key prefix. The trust decision is
now anchored to a cell's path inside the prefix. `scripts/install-umbrella`
writes `<prefix>/share/umbrella/trust/store` with one line per staged cell and
signer, `cells/<name>.avm <hex-key>`; it stages no `.pub` file, refuses a
`--cell-signer` with no `--cell` (exit 2), and refuses two `--cell` arguments
with the same basename. `doctor` parses that store strictly (comments and
blank lines allowed; otherwise exact two fields; path must be `cells/<name>.avm`
with one component, no `..`; a 1952-byte ML-DSA-65 key in hex), requires the
store and every cell to be regular files (symbolic links are refused), refuses
a staged cell that has no entry for its own path, and verifies the trailer
only with the key(s) bound to that path. A wrong-path entry, a malformed line,
a path outside `cells/`, or a symlinked cell is a named refusal; loose `.pub`
files grant nothing, and no store keeps the shape check as an explicit gap
(`signature not checked: no path-anchored trust store at ...`). The release
package check now requires the copied prefix to refuse the umbrella-built cell
before its store entry exists (`has no trust-store entry for cells/...`),
parses the key from umbrella's own output, appends that entry, then requires
the installed `doctor` to report `signature verified`; two new selftest cases
cover an unrefused unbound cell and an unbound key, for **37/37**. Measured
(2026-12-16, host aarch64): `bash -n scripts/install-umbrella` exit 0; `python3
-m py_compile scripts/umbrella-release-gate` exit 0; `cargo test --locked
--offline --manifest-path umbrella/Cargo.toml --lib -- doctor::` → **13
passed**; `--test install_prefix` → **9 passed** (path binding, loose-key
refusal, signer-without-cell refusal included); `python3
scripts/umbrella-release-gate --selftest` → **37/37**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the store is a plain text file in the
prefix, so an attacker who can write the prefix can still grant trust; the
anchor stops a key trusted for one cell path from vouching for another and
refuses symlinks, but it does not record ownership or file modes.

**Landed (2026-12-16, trust store and directory mode/owner checks).** `doctor`
refuses a trust store or trust directory on Unix that is group- or
world-writable (it names the mode) or owned by another uid than the effective
user, and refuses a trust directory that is a symbolic link or not a directory
before it reads the store. The installer writes the trust directory mode 0755
and the store mode 0644 explicitly. `umbrella/src/doctor.rs` adds cases for a
0666 store, a 0777 trust directory and a symlinked trust directory, each
refused and then verified again after restoration; the owner check has a pure
unit test (`owned by uid 1234, not the effective user uid 5678`). Measured:
`bash -n scripts/install-umbrella` exit 0; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --lib -- doctor::` → **13 passed**;
`--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the owner
mismatch branch is unit-tested on the pure helper only (the host cannot chown
to another uid without root); directories above the trust directory are not
checked.

**Landed (2026-12-16, trust-path prefix directory check).** `doctor` also
checks `<prefix>`, `<prefix>/share`, `<prefix>/share/umbrella` and
`<prefix>/share/umbrella/trust`: each must be a real directory (not a symbolic
link), owned by the effective user, and not group- or world-writable. The
first bad component refuses the check and the store is not read. The installer
writes the three directories above the store mode 0755. Tests cover a 0777
`share/umbrella`, a symlinked `share` (each refused and then verified after
restoration), and the generic owner helper. Measured: `bash -n
scripts/install-umbrella` exit 0; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --lib -- doctor::` → **13 passed**;
`--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the owner
mismatch is unit-tested on the pure helper only; directories above `<prefix>`
are still not checked.

**Landed (2026-12-16, cells directory and cell file check).** `doctor` also
requires `<prefix>/share/umbrella/cells` to be a real directory (a symlink or
non-directory is a refusal), and on Unix refuses a group- or world-writable
cells directory or staged cell file and checks both against the effective
user. The installer writes `share`, `share/umbrella` and `share/umbrella/cells`
mode 0755 when it stages a cell. Tests cover a 0777 cells directory, a 0666
cell file and a symlinked cells directory, each refused and then verified after
restoration. Measured: `bash -n scripts/install-umbrella` exit 0; `cargo test
--locked --offline --manifest-path umbrella/Cargo.toml --lib -- doctor::` →
**13 passed**; `--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the owner
mismatch is unit-tested on the helper only; directories above `<prefix>` are
still not checked.

**Landed (2026-12-17, installed doctor refuses a writable trust store).**
`scripts/umbrella-release-gate --package` now copies the moved prefix, makes
`<prefix>/share/umbrella/trust/store` mode 0666, and requires the installed
`doctor` to exit non-zero with the `cells` check naming `is group- or
world-writable (mode 666)`. It then restores mode 0644 and requires the same
installed `doctor` to verify the staged cell again. This measures the store
mode check with the installed binary, not only in `doctor` unit tests. The
selftest gained three cases (accepted writable store, refusal without the mode
name, restored store still refused) and reports **40/40**. Measured: `python3
-m py_compile scripts/umbrella-release-gate` exit 0; `python3
scripts/umbrella-release-gate --selftest` → **40/40**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** at that landing the control changed the store mode only; a writable
trust or cells directory was still measured in `doctor` unit tests only, and
the next entry closes that.

**Landed (2026-12-17, installed doctor refuses writable trust and cells
directories).** The package check's mode controls now cover all three trust
path targets: copies of the moved prefix make the trust store 0666, the trust
directory 0777 and the cells directory 0777, and each copy's installed `doctor`
must exit non-zero with the `cells` check naming the matching `trust store`,
`trust directory` or `cells directory` and its mode refusal. Each copy is then
restored (0644 / 0755 / 0755) and the installed `doctor` must exit 0 and verify
the staged cell again. The selftest gained four cases (accepted trust
directory, accepted cells directory, cells-directory refusal naming another
path, and a staged-cell package with no mode controls) and reports **44/44**.
Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0;
`python3 scripts/umbrella-release-gate --selftest` → **44/44**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the owner-mismatch branches still depend on
the pure helper unit tests, because the host cannot chown to another uid.

**Landed (2026-12-17, installed doctor refuses symlinked trust and cells
directories).** The package check now also makes two prefix copies in which
`<prefix>/share/umbrella/trust` or `<prefix>/share/umbrella/cells` is a
symbolic link to the real directory beside it (the target still verifies).
Each copy's installed `doctor` must exit non-zero and report a failing `cells`
check naming the matching `trust directory` or `cells directory` and `is a
symbolic link (symbolic links are refused)`. The real directory is then put
back and the installed `doctor` must exit 0 and verify the staged cell again.
The selftest gained four cases (accepted symlinked trust directory, a
symlinked cells directory refusal naming another path, a restored symlinked
trust directory that still refuses, and a staged-cell package with no symlink
controls) and reports **48/48**. Measured: `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **48/48**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** symlinks above
`<prefix>` (for example a symlinked `<prefix>/share`) are still measured in
`doctor` unit tests only.

**Landed (2026-12-17, installed doctor refuses symlinked prefix share
directories).** The symlink controls now also cover `<prefix>/share` and
`<prefix>/share/umbrella`: copies make each a symbolic link to the real
directory beside it, and each copy's installed `doctor` must exit non-zero and
report a failing `cells` check naming `prefix directory` with that link path
and `is a symbolic link (symbolic links are refused)`. The real directory is
then put back and the installed `doctor` must exit 0 and verify the staged
cell again. The selftest gained three cases (accepted symlinked `share`,
symlinked `share` refusal that does not name the symlink, accepted symlinked
`share/umbrella`) and reports **51/51**. Measured: `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **51/51**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** a symbolic-link trust store file
and a symbolic-link cell file are still measured in `doctor` unit tests only,
and the next entry closes that.

**Landed (2026-12-17, installed doctor refuses symlinked trust store and cell
files).** The package check now also makes two prefix copies in which
`trust/store` or the staged cell file is a symbolic link to the real file
beside the prefix (the target still verifies). Each copy's installed `doctor`
must exit non-zero with a failing `cells` check: the store copy must name
`trust store` and `is not a regular file`, and the cell copy must name the cell
file and `is not a regular staged cell file (symbolic links are refused)`. The
real file is then put back and the installed `doctor` must exit 0 and verify
the staged cell again. The selftest gained four cases (accepted symlinked
store file, a symlinked cell file that names another file, a restored
symlinked cell file that still refuses, and a staged-cell package with no file
controls) and reports **55/55**. Measured: `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **55/55**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the prefix root
itself was still measured in `doctor` unit tests only, and the next entry
closes that.

**Landed (2026-12-17, installed doctor reports absent bridge, front-end, adapter runtime and trust store).**
The package check now has four absence controls. In copies of the moved prefix
it removes the bridge, the front-end, the adapter runtime, or the trust store.
A missing bridge or front-end must make the installed `doctor` exit non-zero
with a failing required check naming the missing piece; the front-end control
passes the missing path with `--austral` because the development binary falls
back to the checkout front-end when its sibling is absent. A missing adapter
runtime or trust store must leave the installed `doctor` exit 0: the adapter
runtime check is reported `ok: false` but not required, and the cells check
must report `signature not checked: no path-anchored trust store at <path>`
with no `signature verified` claim. Each piece is then restored and the
installed `doctor` must exit 0 and verify the staged cell again. The selftest
gained thirteen cases (one missing absence-control list, and for each piece:
accepted absence, wrong path, and failed restore) and reports **103/103**.
Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0;
`python3 scripts/umbrella-release-gate --selftest` → **103/103**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the owner-mismatch branches are still
measured in `doctor` unit tests only.

**Landed (2026-12-17, installed doctor refuses trust-store path traversal).** The package check now has two more trust-store entry controls. In copies of the moved prefix it rewrites the staged cell's store line path to `cells/../<name>.avm` and to `cells/sub/<name>.avm`. Each copy's installed `doctor` must exit non-zero, report `ok: false` with a failing `cells` check, name the store path and line number, and carry the matching refusal wording: "names `cells/../<name>.avm`, not a cell path `cells/<name>.avm`" or "names `cells/sub/<name>.avm`, not a cell path `cells/<name>.avm`". The original store text is then written back, and the installed `doctor` must exit 0 and verify the staged cell again. The selftest gained six cases (for each path: accepted exit 0, wrong store path, and failed restore) and now reports **141/141**. Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate --selftest` → **141/141**; `python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch branches are still measured in `doctor` unit tests only.

**Landed (2026-12-17, installed doctor refuses malformed cell headers).** The package check now has four staged-cell header controls. In copies of the moved prefix it rewrites the staged cell to: a 3-byte short header, magic `XXXX` with the rest unchanged, AVMC version 9 with the rest unchanged, or the valid 6-byte header plus 10 zero bytes (a truncated signature trailer). Each copy's installed `doctor` must exit non-zero, report `ok: false` with a failing `cells` check, name the cell path, and carry the matching refusal wording: "is too short for an AVMC header", "has no AVMC magic", "names AVMC version 9 (known: 2, 3)", or "is too short for a v<version> ML-DSA-65 signature trailer". The original cell bytes are then written back, and the installed `doctor` must exit 0 and verify the signature again. The selftest gained thirteen cases (one missing header-control list, and for each shape: accepted exit 0, wrong cell path, and failed restore) and now reports **135/135**. Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate --selftest` → **135/135**; `python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch branches are still measured in `doctor` unit tests only.

**Landed (2026-12-17, installed doctor refuses malformed trust-store entries).** The package check now has four trust-store entry controls. In copies of the moved prefix it rewrites the staged cell's store line in four ways: a malformed line with one field, a path outside `cells/` (`other/<name>.avm`), a 32-byte key (the first 64 hex characters), and a key with a non-hex character. Each copy's installed `doctor` must exit non-zero, report `ok: false` with a failing `cells` check, name the store path and line number, and carry the matching refusal wording: "expects <cells/NAME> <hex-key>", "names ... not a cell path cells/<name>.avm", "holds 32 bytes ... not a 1952-byte ML-DSA-65 verifying key", or "holds a non-hex key". The original store text is then written back, and the installed `doctor` must exit 0 and verify the staged cell again. The selftest gained thirteen cases (one missing entry-control list, and for each entry shape: accepted exit 0, wrong store path, and failed restore) and now reports **122/122**. Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate --selftest` → **122/122**; `python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch branches are still measured in `doctor` unit tests only.

**Landed (2026-12-17, installed doctor reports absent cell helpers).** The package check now also makes absence controls for the two optional cell helpers when they are staged. In copies of the moved prefix it removes `bin/cps_worker` or `bin/cps2cell` and runs the installed `doctor` with `PATH=/usr/bin:/bin` and `AVM_CPS2CELL` unset, so no host copy can stand in. Each copy must exit 0, report `ok: true`, and carry the helper check with `required: false`, `ok: false`, and the full `not found (...)` hint naming how to build it or find it. The helper is then restored, and the installed `doctor` must exit 0 and verify the staged cell again. The selftest gained six cases (for each helper: accepted absence, wrong wording, and failed restore) and now reports **109/109**. Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate --selftest` → **109/109**; `python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch branches are still measured in `doctor` unit tests only.

**Landed (2026-12-17, installed doctor refuses non-directory and non-regular trust paths).**
The package check now has six shape controls. In copies of the moved prefix,
`share`, `share/umbrella`, `share/umbrella/trust` and
`share/umbrella/cells` are each replaced by a regular file, and `trust/store`
and the staged cell file are each replaced by a directory. Each copy's
installed `doctor` must exit non-zero with a failing `cells` check that names
the replaced path and the shape refusal (`is not a directory`, `is not a
regular file`, or `is not a regular staged cell file (symbolic links are
refused)`). The real entry is then put back and the installed `doctor` must
exit 0 and verify the staged cell again. `umbrella/src/doctor.rs` now checks
the prefix, share, umbrella and trust directories before it looks up the
cells directory, so a bad ancestor reports its own path instead of a generic
cells-directory error. The selftest gained nineteen cases (six
accepted refusals, six wrong-path refusals, six failed restores, and one
missing shape-control list) and reports **90/90**. Measured: `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **90/90**; `cargo build --locked --offline --manifest-path
umbrella/Cargo.toml` exit 0; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only, and a non-directory
prefix root is not controlled because the installed binary cannot run from
inside a file.

**Landed (2026-12-17, installed doctor refuses writable prefix directories).**
The package check's mode controls now also cover the prefix directory, the
`share` directory and the `share/umbrella` directory. A copy of the moved
prefix makes one of those directories mode 0777, and that copy's installed
`doctor` must exit non-zero with a failing `cells` check naming `prefix
directory`, that directory's path and `is group- or world-writable (mode
777)`. The copy is then restored to 0755 and the installed `doctor` must exit
0 and verify the staged cell again. `scripts/install-umbrella` now sets the
prefix root mode to 0755 explicitly, so the installed layout is
deterministic. The selftest gained nine cases (for each directory: accepted
writable mode, a refusal naming another path, and a failed restore) and
reports **71/71**. Measured: `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **71/71**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the non-directory
and owner-mismatch branches are still measured in `doctor` unit tests only.

**Landed (2026-12-17, installed doctor refuses a writable staged cell file).**
The package check's mode controls now also cover the staged cell file: a copy
of the moved prefix makes the staged `.avm` cell mode 0666, and that copy's
installed `doctor` must exit non-zero with a failing `cells` check naming the
cell file, `is group- or world-writable (mode 666)` and that file's name. The
copy is then restored to 0644 and the installed `doctor` must exit 0 and verify
the staged cell again. The selftest gained three cases (accepted writable cell
file, wrong cell file name, and failed restore) and reports **62/62**.
Measured: `python3 -m py_compile scripts/umbrella-release-gate` exit 0;
`python3 scripts/umbrella-release-gate --selftest` → **62/62**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the owner-mismatch branches are still
measured on pure helper unit tests only, because the host cannot chown to
another uid.

**Landed (2026-12-17, installed doctor refuses a symlinked prefix root).**
The package check now copies the moved prefix to a real directory and makes a
symbolic link to it beside it. It runs the real installed `doctor` with
`--austral <linked-prefix>/bin/austral`, so the prefix resolves through the
link. The run must exit non-zero and report a failing `cells` check naming
`prefix directory` with the linked root path and `is a symbolic link
(symbolic links are refused)`. The link is then removed and the installed
`doctor` on the real prefix must exit 0 and verify the staged cell again. The
selftest gained four cases (accepted symlinked prefix root, a refusal naming
another root, a failed restore, and a staged-cell package without its
symlinked-root control) and reports **59/59**. Measured: `python3 -m
py_compile scripts/umbrella-release-gate` exit 0; `python3
scripts/umbrella-release-gate --selftest` → **59/59**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the owner-mismatch branches are still
measured on pure helper unit tests only, because the host cannot chown to
another uid.

**Landed (2026-12-16, `avm-pkg build` capture grant).** `avm-pkg build`
spawned `cps2cell` without `--allow-all`, so a cell whose CPS calls a gated
symbol failed at capture even though `cps2cell` only emits code bytes and never
executes it. `safestos/pkg/avm-cli/src/main.rs` now passes `--allow-all` first
followed by the input and output paths; execution grants remain with the host
that loads the cell. The fake `cps2cell` in the CLI tests handles and records
the argument, and `build_compiles_an_austral_source_through_plan_and_cps`
requires `--allow-all` as the helper's first argument. Measured:
`cargo test --locked --offline --manifest-path safestos/pkg/Cargo.toml -p
avm-cli build_compiles_an_austral_source_through_plan_and_cps` → 1 passed; the
`build_` filter ran 15 passed and 1 failed, the failure being the pre-existing
host hermetic-root error (`/usr/bin/sh: cannot execute: required file not
found`), unrelated to this change.

**Accept:** Installed demo runs outside the source checkout; wrong versions or
tampered transitive dependencies fail handshake before execution.

### U26 — Link LFI-sandboxed Rust+`cap-std` modules through AustralVM (WASM-analogous isolation)
**Status:** `implemented with gaps` (reframed 2026-12-04 and reconciled with
`scripts/capstd-probe` 2026-12-08: replaces general untrusted-Cargo/cdylib
umbrella sandbox with WASM/WASI host `cap-std` + guest `no_std` `.avm` v3 cells.
Landed: hardened *compile* posture `frontend::Hardening` + `project.rs`
`compile` block (2026-12-06); `cps_worker --image` cell executor + `avce-from-object`
+ `.avm` v3 (`data_start`) + `lfi-verify` (`LFI-4003`) + `load_with_bti`
(`LFI-4002`) + `au_cap_read` wired from `RustCapRead`/`RustStr` through host
`InstanceCaps` on `aarch64` & `x86_64` CI (2026-12-08); and `scripts/capstd-probe`
measuring why full `std`+`cap-std` staticlibs stay on the host. Write/list/stat,
delete/rename and network verbs landed 2026-12-18 (`au_cap_write`,
`au_cap_list`, `au_cap_stat`, `au_cap_delete`, `au_cap_rename`, `au_cap_net_*`),
plus the optional mTLS client identity flags (`--cap-net-client-cert`/`-key`);
the opt-in `cps_worker --os-sandbox` OS profile landed 2026-12-19; the optional
VM/hypervisor wrapping extension point (`--vm-sandbox WRAPPER`) landed
2026-12-19 for `cps_worker` and 2026-12-20 for `umbrella_worker`, with no VMM
launcher shipped here). **Depends:** U02/U19/U20/U23 (`plan_lfi.md` L1–L7/L9, `PLAN_avm_pkg.md` `avm-exec` `linker`/`loader`/`Runner`/`object_avce`/`verify`).
**Cases:** RUN02/RUN04/RUN06. **Files:** `safestos/cranelift/src/bin/cps_worker.rs`,
`safestos/cranelift/src/ipc.rs`, `safestos/cranelift/src/capstd_mod.rs`,
`safestos/cranelift/src/sandbox.rs`, `safestos/pkg/avm-exec/src/{linker,loader,runner,object_avce,verify}.rs`,
`umbrella/src/{frontend,cache}.rs`, [`docs/spectrum_plan.md`](docs/spectrum_plan.md).

1. **Primary untrusted Rust path (analogous to WASM/WASI, §2.7):** link
   **LFI-sandboxed `no_std` Rust `.avm` v3 cells through AustralVM** calling
   host `cap-std` / `InstanceCaps` capability verbs rather than building a
   general libc/std sandbox (`scripts/capstd-probe`) or general umbrella compiler:
   - **`cap-std` stays on the host side** (`capstd_mod.rs`, `InstanceCaps`),
     while untrusted Rust guest modules compile without libc/`std` staticlib
     (`no_std` flat `ET_REL` + `.rodata`/`.data.rel.ro` → `avce-from-object` →
     signed `.avm` **v3** cells with ML-DSA-65 trailer and Cedar capabilities).
     Pure Rust compute can also translate to Austral via `PLAN_avm_pkg.md` §12.
   - AustralVM verifies LFI invariants (`lfi-verify` `LFI-4003` over
     `0..data_start` + `load_with_bti` `LFI-4002` + Cedar `Execute`/`Call:<symbol>`),
     links cells through `avm-exec/src/linker.rs`, and runs in `cps_worker`
     (`--image` / `L7` + `LFIM` `port` IPC `ipc.rs`), passing opaque root
     indices and mediating host `cap-std` verbs (`au_cap_read`; write/list/stat/
     delete/rename/network verbs landed) across the boundary (analogous to
     WASI file descriptors).
   - Keep `frontend.rs` / `cache.rs` keying `frontend::Hardening`
     (`cache::SCHEMA = "umbrella.frontend-cache/2"`: `--lfi-sandbox`,
     `--pkg-totality=true`, `AVM_LFI_ALLOW`/`DENY`, deliberately excluding
     `AVM_FUEL_BUDGET` per 2026-12-06 `fold` termination decision, §2.7 item 3)
     and preserve the disjoint-allocator contract between LFI's bump arena and
     host `cap-std` / adapter handles.
2. **Optional OS / VM defense-in-depth:** wrap `cps_worker` or legacy native
   workers in `avm-exec` `Runner::hermetic` (probed `pivot_root`),
   `safestos/cranelift/src/sandbox.rs` (namespaces + `no_new_privs` + seccomp-bpf +
   Landlock), or [`docs/spectrum_plan.md`](docs/spectrum_plan.md) VMs when
   multi-tenant VM isolation is required. General untrusted Cargo build-script
   sandboxing (`RUN05` for arbitrary un-LFI'd `build.rs`/proc-macros) is not
   required once untrusted Rust arrives as pre-built, LFI-verified `.avm` cells.
3. Keep raw `untrusted-native` `dlopen` disabled in preflight; admit untrusted
   Rust modules only through the verified LFI `.avm` cell path.

**Landed (2026-12-06, the hardened compile profile):** a project document can
now request the hardened posture instead of the driver guessing it. The strict
schema gained a `compile` block (`umbrella/src/project.rs`), refused like every
other section for unknown fields and by field for a malformed policy:

```json
"compile": {"sandbox": true, "totality": true,
            "lfi_allow": ["uk_version", "uz_verify"], "lfi_deny": ["au_abort"]}
```

`Project::hardening()` converts it to the one `frontend::Hardening` value the
front-end and its cache key take (U25), with any field it does not name taken
from the deployment's environment; a document with no block is exactly the
unhardened posture. `lfi_allow`/`lfi_deny` are joined once, in the schema, into
the compiler's colon-separated `AVM_LFI_ALLOW`/`DENY`, and an empty or
separator-bearing name is a validation error rather than a silent change of
which names are in force. `main` derives the posture from the preflighted
document, so the flags reach the compiler and the cache key together. The
iteration discipline stays fold-based: `--pkg-totality` admits structural
descent or a finite-range `for`, never a counting `while` (see `PLAN_avm_pkg.md`
§9.11, withdrawn 2026-12-06). Measured: `--lib -- project::` **22 passed** (the
four new schema/posture tests included); `--test cli --
a_project_compile_block_reaches_the_front_end_as_flags` **1 passed** — a project
with the block above reaches a recording front-end with `--lfi-sandbox`,
`--pkg-totality=true`, `AVM_LFI_SANDBOX=1`, `AVM_LFI_ALLOW=uk_version:uz_verify`
and no fuel budget. `--lib -- frontend::` 25 passed and `--test cache` 7 passed
were re-measured in U25's entry. **Limit at this landing:** the block hardens the *compile*;
the cell executor, capability handle handoff and per-symbol `Call:<symbol>`
gate have since landed below, and a pre-built Rust object now packs and runs as
a cell below, while linking a cell's `cap-std` imports to host capability
handles remains open, and an `untrusted-native` profile is still refused by
preflight.

**Landed (2026-12-08, the cell executor half):** `avm-pkg load --exec` links a
`.avm` cell in `avm-exec` (`load_with_bti`, `link_cells`), renders the relocated
image and hands it to a caller-supplied executor; the only executor was an
example compiled by `rustc`, so a linked cell never ran through the runtime's
worker. `cps_worker --image PATH` is now that executor: it maps the owner's text
and every provider's text at the recorded bases, makes them executable (with
`PROT_BTI` when the loader marked the image, after refusing an unpadded entry
with `LFI-4002`), calls the entry under the CPS one-word ABI (`--entry`, default
`main`, `--arg`) and prints `entry=… x0=… f64_bits=… bti=…`. The linker stays in
`avm-exec`: the bridge does not depend on it by design (spec §6.2's path-dep
separation), so this mode maps and calls what the loader produced. Measured:
`cargo test --offline --test cps_worker_image` → **3 passed** (an owner-only
image returns 42 with `bti=off`; a provider image is mapped at its recorded
base and still runs; a symbol table without `main` exits 71 with
`LFI-7003 … no entry 'main'`), and `cargo build --offline --bin cps_worker`
exit 0. **Limit:** the cases synthesize the loader's document, and no `cap-std`
handle crosses the boundary yet; that handoff is the rest of this card, and a
host refusing `PROT_BTI` fails closed without being exercised.

**Landed (2026-12-08, a real cell end to end):**
[`examples/cps-worker-cell/run.sh`](examples/cps-worker-cell/run.sh) takes
`Constant.aum` through austral → `cps2cell` → `avm-pkg build` (7 487 B, 1
function, 0 imports, 0 relocations) → `avm-pkg load` (Cedar `Execute`,
`link_cells`, rendered image on a memfd) → `cps_worker --image`, and requires
`main` to return 42: measured `"spawned":true,"exit":0` with
`"stdout":"entry=main x0=42 … bti=off\n"`, and `deny.cedar` refused with
`EPERM` before any executor existed. The real path found two defects, both
fixed: the hermetic child `PATH` omitted `/usr/sbin:/sbin`, so a host whose
`pivot_root` lives there died 127 for every executor (`HERMETIC_PATH` now
includes them, pinned by
`the_child_path_can_find_every_prelude_tool_the_host_has`), and `avm-pkg load`
threw away the executor's stderr, which is what hid that status (the error now
carries it). **Limit:** this cell has no imports, so no `cap-std` handle
crosses the boundary; and the measurement used the script's `AVM_AUSTRAL` /
`AVM_EXEC` overrides because this host's front-end and release worker name a
missing store interpreter and its hermetic root has no FHS `/lib` — host
conditions, not code paths.

**Landed (2026-12-08, capability handles at the boundary):**
`cps_worker --cap-root DIR` opens each directory once through
`capstd_mod::caps::InstanceCaps` with `read,list` rights and hands the entry the
root **indices** (then any `--arg` values); no path or raw descriptor crosses.
`--cap-read ADDR` installs a trampoline at the loader-resolved address so the
guest can redeem a handle only by calling the host, `(handle, name_ptr,
name_len) -> byte length`, with the name range-checked inside a mapped image
and the read going through the capability table (owner, right and revocation
checks included). Measured: `cargo test --offline --test cps_worker_image` →
**6 passed**, adding a host-mediated 11-byte read (`x0=11`), an ancestor
traversal refused (`../secret.txt` → `x0=-1`) and an unissued handle refused
with a readable path (`x0=-1`). With the two BTI cases below, the same file
measures **9 passed** (the ninth refuses a trampoline address that lies inside the image).

**Landed (2026-12-08, the host verb bound from a real cell):**
`examples/cps-worker-cell/CapRead.aum` imports `au_cap_read` and `au_alloc`,
receives the root index as its entry argument, and reads `probe.txt` only
through the host. `avm-pkg load` gained `--exec-arg` (forwarded to the
executor after `--image`) and `--exec-bind` (a directory mounted into the
hermetic root at its own path; `/` refused), and `cps_worker --alloc ADDR`
installs the module-heap thunk the span lowering needs — the JIT registers
`au_alloc`, an image does not. The name check now admits a span the host
allocated as well as one inside the mapped image, and still refuses the
guest's stack. Measured on this `aarch64` host, exit 0: `capread.avm` is
7 692 B and the real cell reads **`x0=11`**; with no root granted the same
cell returns **`x0=-1`**; and `deny-call-cap-read.cedar`, which permits
`Execute` and `Call:au_alloc` but not `Call:au_cap_read`, is refused by name
with `EPERM` before any executor. The build is recorded `unproven` and built with
`--no-totality`, because the package totality pass forbids every foreign
function, a capability verb included. On the `aarch64` host that measured them
the kernel granted `PROT_BTI`: a padded entry maps and runs with `bti=on` (read
from `/proc/self/smaps`), and an unpadded entry requested as BTI is refused
with `LFI-4002` naming it — the suite's two cases. This host (2026-12-08)
advertises no `bti` in `/proc/cpuinfo`, so `mprotect(PROT_BTI)` is refused and
the positive case prints the suite's explained gap; the unpadded refusal still
runs. **Limit:** linking a cell's `cap-std` imports to host capability handles,
and trampolines for architectures other than `aarch64`/`x86_64`, remain open.

**Landed (2026-12-08, a pre-built object as a cell):** the cell pipeline began
at `cps2cell`'s `AVCE` container, so code this tree does not compile had no way
in. `avce-from-object` (`safestos/pkg/avm-exec/src/object_avce.rs` +
`src/bin/avce-from-object.rs`) is that entry: it reads an ELF64 little-endian
`ET_REL` object, lays every sized `STT_FUNC` in an executable section out as an
`AVCE` body, maps the relocation kinds the cell linker applies
(`R_AARCH64_CALL26` → `Arm64Call`, `ABS64/32` → `Abs8/4`, `R_X86_64_PLT32/PC32`
→ the rel32 kinds, `R_X86_64_64/32` → `Abs8/4`), turns undefined symbols the
relocations name into the cell's `imports` (the names Cedar's
`Call:<symbol>` judges), and refuses everything else — aliases, overlapping
ranges, data/section/middle-of-function targets, `SHT_REL`, `JUMP26` and
unknown types. `avm-pkg build` already accepted `.avce`, so no CLI flag was
added. Measured: `cargo test --offline -p avm-exec --lib object_avce` →
**9 passed** (the constant body, an undefined call becoming an import, a local
call through a section symbol, and six refusals), and
[`examples/cps-worker-cell/run-rust.sh`](examples/cps-worker-cell/run-rust.sh)
→ `RustConst.rs` (1048 B object) → one 12-byte body, 0 imports, 0 relocations
→ `rust-const.avm` (7 487 B) → `load --exec cps_worker` returns
`entry=main x0=42 … bti=off`; the control refuses the worker executable by
naming `ET_REL`. The object is unpadded by default because this host's kernel
does not grant `PROT_BTI`; under `AVM_LFI_BTI=1` the script compiles with
`-Z branch-protection=bti` (needs `RUSTC_BOOTSTRAP=1`) and requires `bti=on`.
**Limit:** at that point the entry had no imports, so a `cap-std`-using object
was still open; the translator copies bytes and resolves no symbol itself.

**Landed (2026-12-08, a capability import resolved for a Rust object):**
`examples/cps-worker-cell/RustCapRead.rs` is a rustc object whose body calls
`au_cap_read`. `avce-from-object` records the undefined symbol as the cell's
one import and its `CALL26` as one relocation, and `avm-pkg load` gained the
resolver: `--cap-read ADDR` records `au_cap_read` in the runtime symbol table
*and* forwards the same address to the executor's thunk, `--cap-root DIR`
binds the directory into the hermetic root and forwards it as the root the
entry receives by index, and `--cap-name TEXT` forwards a host-allocated name.
Only top-level spellings are the loader's, so the older
`--exec-arg --cap-read …` form still belongs to the executor.
`cps_worker --cap-name` allocates the text through `au_alloc` (recorded in the
host ranges the name check admits) and passes `(pointer, length)` after the
root indices, which is how an object carries a name without a `.rodata`
reference the flat cell cannot express. Measured on this `aarch64` host:
`RustCapRead.o` 1 232 B → `imports=1 relocations=1` → `rust-cap-read.avm`
7 546 B → `x0=11` for an 11-byte file read through the host; `--cap-name
missing.txt` → `x0=-1`; `deny-call-cap-read.cedar` → `EPERM`
`Call:au_cap_read` before any executor. `run-rust.sh` also refuses
`BadReloc.rs` (a GOT-mediated `extern static`) with `ELF relocation type 311
is not one the cell linker applies`. `cps_worker` now probes `/proc/cpuinfo`
for `bti` and degrades a requested `PROT_BTI` to `bti=off (requested but
unavailable: <reason>)` instead of failing; `cargo test --offline --test
cps_worker_image` → **9 passed**, the padded case taking that explained-gap
path here. **Limit:** GOT indirection and trampolines outside
`aarch64`/`x86_64` remain refused; a `cap-std`-crate object is measured below
and is not a data-location problem.

**Landed (2026-12-08, a Rust string literal read from the cell):** a flat cell
carried function bodies only, so `&"literal"` (the `ADRP`/`ADD` pair against
`.rodata`) was refused. The cell format is now version 3: the text region is
`code || data || page padding`, the header states `data_start`, and the
verifier scans (and pad-checks) only `0..data_start` — arbitrary data bytes are
not instructions, and a data symdef is not an entry. `AVCE` version 3 carries
the data list with each symbol's own relocations (version 2 carried bare
bytes). The linker gained `Arm64AdrPrelPgHi21`, `Arm64AddAbsLo12Nc` (page
difference and low 12 bits of the real address) and `Arm64Prel32` (`S + A - P`),
and `object_avce` carries a **reachable** read-only allocatable `PROGBITS`
section as one data symbol (`R_AARCH64_ADR_PREL_PG_HI21`/`ADD_ABS_LO12_NC`/
`R_AARCH64_PREL32`; `st_value` folds into the addend). A data section may carry
its **own** relocations — a pointer table — and the reachable set closes over
them transitively, so a table's `PREL32` entries pull in the strings they name.
`.data.rel.ro` is accepted because it is read-only after relocation, which is
the cell's model; `.data`/`.bss` are refused by name. Measured on this
`aarch64` host: `cargo test --offline -p avm-exec --lib object_avce` → **14
passed** (a referenced `.rodata` string, a `.rodata` table of two `PREL32`
offsets with the second's compensating `+4`, a `.data.rel.ro` section, and a
writable `.data` refused); `cargo test --offline -p avm-exec --lib` → 71
passed, the five hermetic-subprocess cases failing only because this host has
no `/bin/sh`; `examples/cps-worker-cell/RustStr.rs` (1 464 B object) →
`functions=1 data=1 imports=1 relocations=3` → `rust-str.avm` 7 796 B →
`load --cap-read … --cap-root … --exec cps_worker` with **no** `--cap-name`
reports `x0=11`; `RustPtrTable.rs` (1 856 B) → `functions=1 data=3 imports=0
relocations=4` → `rust-ptr-table.avm` 8 038 B → `x0=97` (`'a'` read through
the table); the same data path on x86_64, `RustStrX86.rs` (1 280 B, built for
`x86_64-linux-android`, the only x86_64 core the local toolchain has) →
`arch=x86_64 functions=1 data=2 imports=0 relocations=2` (two `lea` +
`R_X86_64_PC32`, addend `-4`, for the literals `"probe.txt"` and `".lock"`) →
`rust-str-x86.avm` 7 785 B, linked with `symbols=3` — and the linker patch is
pinned by a host-independent unit test (`x86_pcrel32_reaches_a_data_symbol`),
because this aarch64 host cannot map an x86_64 cell. `run-rust.sh` reports the
execution half (`x0=158`) as an explained gap off x86_64.
**Limit:** GOT-mediated data (`R_AARCH64_ADR_GOT_PAGE`/`LD64_GOT_LO12_NC`),
mutable data (`.data`, `.bss`) and TLS, and a data region more than the ±4 GiB
an `ADRP` reaches remain refused.

**Measured (2026-12-08, why data relocations do not make a `cap-std` cell):** a
real crate (`target/capstd-probe`, `cap-std 3.4.6`, `crate-type =
["staticlib"]`, `panic = "abort"`, one `Dir::from_raw_fd(...).open("probe.txt")`)
builds offline (`scripts/capstd-probe` rebuilds it and asserts the refusal).
Its static archive is 455 objects; `ld -r` produces a 24 745 288 B `ET_REL` with
**4 633** `STT_FUNC` symbols, **18** TLS symbols, **178** undefined symbols,
**971** writable and **3 516** read-only allocatable sections. `avce-from-object` refuses it on the first thing a flat symdef table
cannot say (`ld -r` merged two identical functions into one range: `CString::
into_c_string` aliases `into_boxed_c_str`), and the blockers behind that are
structural, not the data section: a cell has no writable data, no TLS, no GOT,
and `verify_cell` refuses the supervisor calls std's I/O path contains. Making
this a cell would need a general libc/std sandbox, which U26 deliberately does
not build. The `cap-std`-crate limit therefore stays open, with this measurement
instead of the earlier guess that data relocations were the only obstacle.

**Landed (2026-12-18, host capability verbs write/list/stat).** The guest
capability table had only `au_cap_read`; it now also has
`au_cap_write(handle, name_ptr, name_len, data_ptr, data_len) -> i64` (data in
the mapped image or a host `--alloc` buffer), `au_cap_list(handle, name_ptr,
name_len, out_ptr, out_cap) -> i64` (newline-separated sorted names into a
host-allocated buffer; a too-small buffer is refused, not truncated) and
`au_cap_stat(handle, name_ptr, name_len, out_ptr) -> i64` (two little-endian
`u64` words: size and kind 1 file / 2 directory / 3 other). `InstanceCaps::stat`
(`capstd_mod.rs`) is the host half and needs `read` or `list`; a symlink is
refused as an escape. `cps_worker` adds `--cap-write`, `--cap-list`,
`--cap-stat` and `--cap-rights RIGHTS` (repeatable, paired in order with
`--cap-root`; the default stays `read,list`, so a root is not writable unless
`write`/`create` is named). Output buffers must be host allocations because the
mapped image is read-only. `avm-pkg load` resolves the three imports through
`--cap-write`/`--cap-list`/`--cap-stat`, refuses a conflicting `--resolve`,
forwards `--cap-rights` and requires `--exec`. Measured (2026-12-18, host
aarch64): `cargo test --offline --test cps_worker_image` → **13 passed** (a
7-byte write reads back `payload`; the same write refused `-1` under the
default `read,list`; a two-file list returns 18 joined bytes; a 5-byte file
stat returns `4294967301` and the root `8589934592`); `cargo test --offline
--lib -- stat_reports_size_and_kind` → **1 passed**; `cargo test --locked
--offline --manifest-path safestos/pkg/Cargo.toml -p avm-cli -- cap` → **2
passed** and `-- top_level` → **1 passed**. **Limit:** `au_cap_net_*` remains
open (no `NetPolicy` construction in the worker yet).

**Landed (2026-12-18, host capability verbs delete/rename).** The guest
capability table gains `au_cap_delete(handle, name_ptr, name_len) -> i64` and
`au_cap_rename(handle, from_ptr, from_len, to_ptr, to_len) -> i64`; both return
0 on success and -1 on refusal, so the guest can tell a completed operation
from a denied one. The host half is the existing `InstanceCaps::delete`
(needs `delete`, refuses a directory) and `InstanceCaps::rename` (needs
`rename`, refuses to overwrite the target), with both names read through the
same range-checked `guest_name`. `cps_worker` adds `--cap-delete` and
`--cap-rename`; `avm-pkg load` resolves `au_cap_delete`/`au_cap_rename`
through them, refuses a conflicting `--resolve`, and requires `--exec`.
Measured (2026-12-18, host aarch64): `cargo test --offline --test
cps_worker_image` → **16 passed** (the three cases: `au_cap_delete` removes a
file and returns 0; the same delete under the default `read,list` returns -1
and leaves the file; `au_cap_rename` moves `from.txt` to `to.txt` and returns
0 with the content preserved); `cargo test --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-cli -- cap` → **2 passed** (both new flags in
the no-executor refusal case). **Limit:** `au_cap_net_*` remains open, as
before.

**Landed (2026-12-18, host capability verbs for the network).** The guest
capability table gains `au_cap_net_dial(handle, host_ptr, host_len, port, tls)
-> 0`, `au_cap_net_write(handle, data_ptr, data_len) -> bytes written`,
`au_cap_net_read(handle, out_ptr, out_cap) -> bytes read` (0 = EOF),
`au_cap_net_shutdown(handle) -> 0` and `au_cap_net_unsupported(handle, op_ptr,
op_len) -> -11` for UDP/listen/raw (`-1` for any other refusal). The handle is
the root index, as for the filesystem verbs; the host opens one `Net` handle
per root on first use. There is no ambient socket: `cps_worker` builds a
`netstd_mod::NetPolicy` only from `--cap-net-endpoint HOST:PORT` (repeatable),
`--cap-net-range CIDR` (repeatable), `--cap-net-ca FILE` and
`--cap-net-timeout MS` (default 5000), and issues no policy without an
endpoint. Output buffers on read must be host `--alloc` allocations.
`avm-pkg load` resolves the five imports through `--cap-net-dial`,
`--cap-net-read`, `--cap-net-write`, `--cap-net-shutdown` and
`--cap-net-unsupported`, refuses a conflicting `--resolve`, forwards the policy
flags, and requires `--exec`. Measured (2026-12-18, host aarch64): `cargo test
--offline --test cps_worker_image` → **20 passed** (the four new cases: a guest
dials loopback, writes `ping`, half-closes, and reads the 4-byte `pong` reply;
a dial to an endpoint outside the grant returns `-1`; network verbs without a
policy return `-1`; `au_cap_net_unsupported("udp")` returns `-11`); `cargo
test --locked --offline --manifest-path safestos/pkg/Cargo.toml -p avm-cli --
cap` → **2 passed** (the nine new flags added to the no-executor refusal
case). **Limit:** the worker does not expose mTLS client identity flags
(`ClientIdentity`), and optional OS/VM wrapping remains open.

**Landed (2026-12-19, optional OS sandbox for `cps_worker`).**
`cps_worker --os-sandbox` re-execs the worker through
`austral_cranelift_bridge::sandbox` (user/network/IPC namespaces,
`no_new_privs`, seccomp deny-list and Landlock), inheriting the worker's
`--image`/CPS/arena/result descriptors. The profile is derived from the
worker's own flags: readable system/runtime directories, the image file's
directory, the `--cap-root` directories and the network trust/identity files;
only a root granted `write`/`create`/`delete`/`rename` is writable. The child
reports `sandbox=os` on the image run line, and L7's `isolation::call_exec`
passes the flag when `AUSTRALVM_CPS_WORKER_OS_SANDBOX=1`. The module is now
compiled unconditionally (it was behind a non-default feature) and its seccomp
deny-list drops the x86-only `ioperm`/`iopl` entries on other architectures.
Measured (2026-12-19, host aarch64): `cargo test --offline --test
cps_worker_image` → **27 passed** (the confined image run returns `x0=42` and
`sandbox=os`; the `/dev/fd/<memfd>` image path returns the same; a granted
`--cap-root` read still returns `x0=11` inside the
sandbox); `cargo test --offline --test isolation` → **7 passed** (the L7
exec handoff still maps the shared arena and returns its result through the
sandbox); `--lib -- sandbox::tests` → **3 passed**. **Landed (2026-12-19, optional VM/hypervisor extension point).**
`cps_worker --vm-sandbox WRAPPER` re-execs through an operator-supplied launcher
as `<WRAPPER> <worker-exe> [worker args...]` with descriptors 0..5 preserved and
`AVM_VM_SANDBOX_ACTIVE=1`; the flag pair is stripped before forwarding, the
child reports `sandbox=vm`, and a missing or failing wrapper refuses `LFI-7007`
rather than running unconfined. L7's `isolation::call_exec` passes it when
`AUSTRALVM_CPS_WORKER_VM_WRAPPER` is set. **Limit:** the OS sandbox is
opt-in and needs unprivileged user namespaces (an explicit `--os-sandbox`
refuses rather than running unconfined); without a network grant the empty
network namespace has no reachable endpoint. No VMM launcher ships in this
tree (no KVM or guest image here), so a real VM launch is a host input.

**Landed (2026-12-19, network grants inside the OS sandbox).**
`SandboxProfile::share_network` keeps the caller's network namespace when set;
`ecma.rs` leaves it false and `cps_worker --os-sandbox` sets it only when
`--cap-net-endpoint` is present, so a worker with an explicit `NetPolicy` can
dial its granted endpoint while a worker without one keeps the empty network
namespace. Measured (2026-12-19, host aarch64): `cargo test --offline --test
cps_worker_image` → **28 passed**, adding
`the_os_sandbox_option_keeps_a_granted_network_exchange_working` (guest dials,
writes and reads the 4-byte `pong` reply with `x0=4` and `sandbox=os`); `cargo
test --offline --test isolation` → **7 passed**.

**Landed (2026-12-19, legacy native worker wrapping).** `umbrella_worker
--os-sandbox` re-execs itself under `sandbox.rs` before authority parsing,
mapping or compilation; the driver adds the flag when
`AUSTRALVM_UMBRELLA_WORKER_OS_SANDBOX=1`. The profile reads the runtime/library
and executable directories, the directories of `--cps`, `--manifest`,
`--project`, `--provider` and `--adapter`, and the project document's
capability roots; only roots whose rights include a mutating operation are
writable. A private `TMPDIR` scratch directory is writable for the worker's
borrowed-descriptor mapping and is removed on exit. The child reports
`sandbox=os` on stderr and an explicit `--os-sandbox` refuses on a host without
unprivileged user namespaces (`--os-sandbox needs unprivileged user
namespaces`). Measured (2026-12-19, host aarch64): `cargo test --offline
--manifest-path umbrella/Cargo.toml --test worker_ipc --test supervised` →
**30 passed** in `supervised` (adding the environment-driven sandbox case and a
project capability/provider run under the sandbox) and **21 passed** in
`worker_ipc` (adding the direct `--os-sandbox` protocol case). **Limit:** the
wrapping is opt-in and needs unprivileged user namespaces; the separate
`--vm-sandbox` extension point is noted below, and no VMM launcher ships.

**Landed (2026-12-20, sandbox primitive probe and x86_64 stat codegen).**
`cps_worker_image` on hosted `ubuntu-latest` failed
`a_guest_stats_a_file_through_the_host_capability` because the x86_64 guest
kept the stat output pointer in `rcx` across the host call, which is
caller-saved; it now keeps the out pointer in `r12` (callee-saved and saved/restored; the single
push also leaves `rsp` 16-byte aligned at each call), verified by disassembling
the emitted bytes. Three `the_os_sandbox_option_*` tests also failed there because Ubuntu
24.04's AppArmor restriction allows `unshare(CLONE_NEWUSER)` but denies the
capabilities inside the new namespace, so `unshare(CLONE_NEWNET|CLONE_NEWIPC)`
failed after `sandbox::supported()` had returned true. `supported()` now probes
the whole sequence in a forked child with async-signal-safe calls only (uid/gid
maps, net+ipc namespaces, `no_new_privs`, and creating and restricting with a Landlock ruleset), so
such a host is an explained skip and `--os-sandbox` refuses with `LFI-7003`;
the refusal wording now names the capabilities and Landlock. Measured
(2026-12-20, host aarch64): `cargo test --offline --test cps_worker_image` →
**28 passed**; the probe still returns true on this host.

**Landed (2026-12-20, CI inventory and lint fixes).**
`scripts/check-umbrella-unsafe` named `umbrella/src/doctor.rs`; the runbook now
lists its `libc::geteuid` ownership site (`check-umbrella-unsafe` pass, selftest
4/4). `make lint` found `clippy::collapsible_if` in `netstd_mod.rs` and
formatting drift in `safestos/cranelift`; both are fixed (`make lint` clean for
clippy `-D warnings` and `fmt --check`). The avm-pkg census gate saw 424 passed
/ 6 ignored / 0 failed over 22 binaries while the declared total was 417, so
the three declared sites (CI step name, README banner, §3) now say 424 passed /
6 ignored (measured 2026-12-19); `./scripts/avm-test-census declared` exits 0.

**Landed (2026-12-20, VM extension point for `umbrella_worker`).**
`umbrella_worker --vm-sandbox WRAPPER` re-execs as `<WRAPPER> <worker-exe>
[worker args...]` with descriptors 0..2 preserved and `AVM_VM_SANDBOX_ACTIVE=1`,
strips the flag pair before forwarding, and exits 1 with a `--vm-sandbox`
message when the launcher is missing or fails. Measured (2026-12-20, host
aarch64): `cargo test --offline --manifest-path umbrella/Cargo.toml --test
worker_ipc` → **23 passed** (the OS-sandbox case plus the two VM cases:
`the_vm_sandbox_option_refuses_when_the_wrapper_is_missing` and
`the_vm_sandbox_option_runs_the_worker_through_the_wrapper`, where the wrapper
sees `AVM_VM_SANDBOX_ACTIVE=1`, `--instance`, and no `--vm-sandbox` while the
worker still answers `status`); `scripts/test-umbrella`'s
`SUITE_UMBRELLA_WORKER_IPC` and `ASAN_UMBRELLA_WORKER_IPC` pins moved 20 → 23.


**Accept:** Every promised escape fixture executes and has its marker blocked.

### U27 — Complete native target and platform validation
**Status:** `implemented with gaps` (items 2–3 landed 2026-12-06; the nightly `umbrella-fast-lanes` runner matrix gained a native `ubuntu-24.04-arm` leg on 2026-12-19; on 2026-12-19 all seven lanes passed locally on Linux `aarch64` — `cli`/`capability`/`e2e`/`package`/`isolated` and `build`/`abi` 31/31 cases — and the hosted `ubuntu-latest` x86_64 leg passed all seven lanes in run `50525446713` on `f31d8701b` (observed 2026-12-20); the hosted `ubuntu-24.04-arm` leg is still open: its `make bridge` terminated at 30m47s and the job now caps `CARGO_JOBS=2` on that runner, unverified hosted). **Depends:** U11/U25. **Cases:** ABI07, BLD05, PKG04.
**Files:** platform target validation module, CI runner matrix, ABI vectors.
**Reference (`../rust` §3.3):** `rustc_codegen_cranelift/src/abi/{pass_mode.rs,mod.rs}`
and `rustc_abi/src/callconv.rs` for `x86_64` vs `aarch64` ABI divergence rules
(`RegKind`, `HomogeneousAggregate`, `PassMode::Cast`/`Indirect`).

1. Execute identical ABI, ownership, capability, and e2e suites natively on
   **Linux `aarch64`** and **Linux `x86_64`**.
2. Validate ELF/architecture/pointer-width/endianness/target-triple metadata
   separately for build target vs worker execution target.
3. Refuse unsupported OS/arch or cross-target binaries before `dlopen`.

**Landed (2026-12-06, items 2 and 3):** `cargo::validate_host_shared_library`
now reads the artifact's four platform facts from its ELF header and checks each
one against the host instead of trusting the extension and the machine word
alone:

- `EI_CLASS` (pointer width) — previously unchecked, and a same-machine ELF can
  be the other width (AArch64 ILP32 carries `e_machine` 183 just as LP64 does);
- `EI_DATA` (byte order) — refused when it is not the host's;
- `e_machine` — the existing foreign-architecture refusal;
- `EI_OSABI` — previously unchecked, and two images can share a machine while
  being linked for different userspace ABIs (`x86_64` FreeBSD and `x86_64`
  Linux both say 62). Only System V (0) and GNU/Linux (3) are admitted on Linux.

The validator returns the parsed `ElfPlatform` (`pointer_bits`, `little_endian`,
`machine`, `osabi`, plus `describe()`), and `main` prints it as evidence —
`umbrella: artifact <path> is ELF64 little-endian AArch64, ABI System V
(e_machine 183) — matches this host` — so the run names *what* was checked
rather than asserting a check happened. Measured: `--lib -- cargo::` **24
passed**, five of them new — 32-bit on a 64-bit host, an ELF for FreeBSD, a
big-endian ELF, an unknown `EI_CLASS`, and the host-shaped acceptance control
that a validator refusing everything would otherwise satisfy. `--lib` full
**223 passed**; `cargo check --all-targets` exit 0. **Gap:** item 1 needs a
Linux `x86_64` host to execute the lanes natively — not measurable here, so no
cross-platform parity is claimed; macOS/Windows validation is still magic-only,
and the build-target-vs-worker-target comparison is limited to the worker
running on this host.

**Landed (2026-12-19, CI runner matrix).** `nightly-gate.yml`'s
`umbrella-fast-lanes` job runs the same definition on a matrix of
`ubuntu-latest` (x86_64) and `ubuntu-24.04-arm` (aarch64), so both hosts run
the identical `cli`/`build`/`abi`/`capability`/`e2e`/`package`/`isolated`
lanes.
The aarch64 leg is wired but no hosted run has been recorded from this
checkout, so no second-host result is claimed. **Measured locally (2026-12-19,
Linux `aarch64` host):** `scripts/test-umbrella --lane e2e --strict` → **2
passed** (`E2E01`, `FS09`), exit 0; `--lane cli --lane capability --lane
package --lane isolated --strict` → **5 passed** (`HAR01`, `HAR03`, `HAR02`,
`PKG05`, `ISO01`), exit 0; `--lane build --lane abi --strict` → **31 selected,
31 pass, 0 fail, 0 gap**, exit 0 (4,523,428 ms case time; `SUITE_CAPSTD`
1,066,254 ms and `SUITE_SCALAR_ABI` 1,052,643 ms were the two slowest cases).
**Hosted run (observed 2026-12-20, run 50525446713 on `f31d8701b`, 2026-12-19):**
the `umbrella-fast-lanes (ubuntu-latest)` job completed success: `make bridge`
passed and the seven-lane step finished success (step 9, 91 min 19 s); the
`ubuntu-24.04-arm` leg failed in `make bridge` at 30m47s (`bridge-build ...
Terminated` after the last crate's warning), so its lanes were skipped. The job
now sets `CARGO_JOBS=2` on the arm64 runner; no hosted run has confirmed it.
**Limit:** the hosted arm64 runner and its full lane step are still unmeasured
from this checkout, and the x86_64 result was observed through the public jobs
API (step outcomes/timings), not a locally re-run transcript.
**Accept:** Both Linux `aarch64` and `x86_64` pass all required lanes;
any unmeasured target is excluded from release claims.

### U28 — Wire strict CI and coverage inventory
**Status:** `in progress` (2026-12-07: the required-case census, the
owned/borrowed API census, the `D18` required-verification profile and the
descriptor-golden drift are enforced on PRs, a foreign-target artifact is
refused by the load path, and the `e2e` lane runs `cap_fs` through a
touched-only selection; the `abi` lane holds the nine adapter/ABI roundtrip
suites).
**Depends:** U00b/U22/U23/U24/U25/U27 (`U26` for isolated).
**Cases:** HAR01/HAR03, AUT06, CPS07, PKG06.
**Files:** `.github/workflows/` umbrella job, `scripts/test-umbrella`,
`scripts/verify-invariants` hooks.

1. Fast PR lanes run `cli`, `build`, `abi`, `capability`, and touched `e2e`;
   `robustness` (fuzz/sanitizers/mutations) and multi-arch `package` run on
   bounded schedules with saved evidence. Never require building `../rust` on
   PRs.
2. Enforce `REQUIRED_CASES` census, feature-enabled `capstd`/TLS coverage,
   owned/borrowed API census, and descriptor golden drift; integrate `D18`
   required-verification checks.
3. Preserve `check-bridge-fresh`, `isa-census`, `check-todo-ledger`, and
   `verify-invariants`.

**Accept:** Removing any required case, disabling a required feature, or
stubbing a guard fails CI with bounded, readable logs.

**Landed 2026-12-06.** `scripts/test-umbrella --census` compares every lane's
required-case count with `REQUIRED_CASE_CENSUS` (57 cases across six lanes at
this writing) and exits 1 when a case disappears, so a deletion is red even when
the remaining cases pass; `.github/workflows/build-and-test.yml` runs it first,
then `scripts/check-adapter-descriptors` against the `austral` and bridge that
job built, then `--lane cli --lane build --lane capability --strict`. The `abi`
lane in item 1 has no cases yet, so it is not selected (an empty selection is a
usage error, not a green lane). The `umbrella-cross-target` job installs
`aarch64-unknown-linux-gnu` plus `gcc-aarch64-linux-gnu`, builds the fixture
workspace for that foreign triple, and requires the load-path refusal with
`UMBRELLA_REQUIRE_CROSS_TARGET=1`, so the skip the test prints on a host without
the cross toolchain cannot pass CI.

**Landed 2026-12-06 (item 2's remaining halves).** `scripts/test-umbrella
--api-census` classifies every `*_ABI_VERSION` `umbrella/src/interface.rs`
declares (`scalar`/`buffer` borrowed, `text` mixed borrowed-in/owned-out,
`handle` owned) and counts the descriptor blocks the committed goldens actually
carry: **9 descriptors over 4 transports — borrowed 8 / mixed 0 / owned 1**
(scalar 5, buffer 3, handle 1, text 0). A new transport constant with no class,
a version outside its pinned range, a descriptor block with no `schema 1`, or a
removed block fails the census; the scalar constant must also equal
`avm_adapter_rt`'s `SCALAR_ABI_VERSION`. Measured green on this tree, and red
when the `buffer 2` block was removed from `adapters.golden` (then restored).
The PR job runs it after the required-case census, and then runs
`scripts/check-verification-profile` (`D18`) against the `austral` and `modhost`
`make bridge` built: measured here `exit 0` with all four lines (required mode
fails closed for a missing and a refusing prover, optional mode reports the
gap, the complete profile is accepted and every mutation refused). Neither new
step was an `abi` lane selection; that lane was populated separately on
2026-12-07 (below).

**Landed 2026-12-07 (item 1's `e2e` half).** `examples/modules/cap_fs` runs on
the checked lowering again: `Compiler_cps`'s `MEmbed` arm no longer emits raw
`Deref`/`Store` for `*($1)`/`AU_STORE($1, $2)` (both route through the
`--lfi-sandbox` helpers), and `gen_cps.sh` now passes `--lfi-sandbox` with a
compile-time placeholder region for the emission JIT. The committed
`module.cps` is regenerated (3,105 bytes) and `run.sh` is green on all four
checks. `scripts/test-umbrella` gains `E2E01` in the `e2e` lane (optional, so
the required census stays 58 across 8) with a checked-CPS assertion, the four
measured lines, and a summary-only transcript rejected as its control; a new
`--touched-from FILE` selects touched-only cases by changed path, and no match
prints `touched selection matched no case; nothing to run` and exits 0. The PR
job runs `--lane e2e --touched-from` after the fast lanes, fetching the event's
base commit first. Measured locally: `E2E01` pass in 4.1 s; touched with
`lib/Compiler_cps.ml` pass; unrelated touched path runs nothing; `HAR01` pass;
`--census` pinned. The workflow step itself is unexecuted here.

**Landed 2026-12-18 (the `isolated` lane).** `ISO01` is the `isolated` lane's
required case: it runs `scripts/lfi-acceptance`, requires all nine `[pass] L8`
detail lines and the closing summary, treats exit 2 with `[gap] lfi-acceptance`
as an explained prerequisite gap, and rejects a summary-only transcript with
the same oracle as its negative control. The required census is now 59 cases
across 9 lanes; `nightly-gate`'s umbrella lanes step includes `--lane isolated`.
Measured locally: `--census` passes, `--case ISO01 --strict --json` passes in
56.7 s (9 transcript lines), `--lane cli --strict --json` passes 2/2.

**Landed 2026-12-07 (the `abi` lane).** The nine adapter/ABI roundtrip suites
moved out of `build` into `abi`: `SUITE_SCALAR_ABI`, `SUITE_UMBRELLA_SCALARS`,
`…_BUFFER`, `…_TEXT`, `…_HANDLES`, `…_CHECKED`, `…_EITHER`,
`…_EITHER_ALLOC` and `…_CALLBACKS`. `--lane abi` therefore selects nine cases
instead of exiting 2 with `selected no cases`, and the PR fast-lane step now
runs `cli`, `build`, `abi` and `capability`. The required total is unchanged
at 57; only the per-lane pin moved (build 31→22, abi 0→9), and `--census`
prints `census: abi 9 … pinned`. Measured locally: `--census` green and
`--case SUITE_UMBRELLA_CHECKED` pass (3 tests, 36.1 s). The runner self-test's
empty-selection check moves from `abi` to the still-empty `oracle` lane, so it
keeps testing the zero-selection path. Remaining: `package`, `isolated` and
`oracle` are still empty, and the other umbrella suites stay in `build` until
their lanes are argued.

### U29 — Write operator/debugger and compatibility runbooks
**Status:** `in progress` (2026-12-06: items 1–3 landed —
[`TROUBLESHOOTING.md`](docs/umbrella/TROUBLESHOOTING.md) carries the stage tree,
profiles/types/targets, build-script trust and the residual `unsafe` inventory,
and [`ABI_COMPAT.md`](docs/umbrella/ABI_COMPAT.md) carries item 3. 2026-12-07:
a captured failure transcript for every stage in the tree is added there. What
is not measured is a second host).
**Depends:** U28. **Cases:** PKG01/PKG02/PKG06.
**Files:** `umbrella/README.md`, **new** `docs/umbrella/TROUBLESHOOTING.md`,
`docs/umbrella/ABI_COMPAT.md`.

1. Document `build`/`check`/`run`/`doctor`, `trusted-native` vs
   `untrusted-native`, supported types/targets, build-script trust, and residual
   `unsafe` seams.
2. Publish stage-by-stage diagnostic decision tree (`parse -> preflight -> cargo
   -> artifact -> frontend -> descriptor -> load -> auth -> worker/JIT -> IO -> cleanup`).
3. Document schema/ABI migrations, provider reload, revocation, rollback, and
   effect-uncertain recovery.

**Accept:** Clean-environment operator resolves faults without checkout-internal
paths or unverified claims.

**Landed 2026-12-06 (item 3).** `docs/umbrella/ABI_COMPAT.md` documents the nine
versioned contracts (`project schema 1`, `descriptor schema 1`, scalar `1`,
buffer `1`–`2`, text `1`, handle `1`, the `au_scalar_abi_v<n>` on-disk marker,
worker frame `1`, front-end cache `umbrella.frontend-cache/2`), which of them is
strict equality and which is a range, and the regenerate-or-refuse migration
path (no in-place migration tool is claimed). It states provider reload by
generation with a fresh registry and drain, filesystem/network revocation
checked before the syscall, artifact-only rollback (`content-addressed images`;
no effect rollback), and the `ENTERED_MARKER` boundary: `entered: false` proves
no effect, `entered: true` is effect-uncertain and the only correct recovery is
application idempotency/compensation, never a retry claimed by the runtime. The
runbook names its own limits: `untrusted-native` is still refused, no second
platform has measured the contracts, and there is no captured failure
transcript per version mismatch. Item 1's residual `unsafe` inventory is in
[`TROUBLESHOOTING.md`](docs/umbrella/TROUBLESHOOTING.md) (process control,
provider/adapter `dlopen`/`dlsym`, generated wrapper blocks, bridge string
calls), with the contract each site relies on and the explicit non-claim that
no Miri run covers the `dlopen` path.

**Landed 2026-12-07 (item 2's transcripts).**
[`TROUBLESHOOTING.md`](docs/umbrella/TROUBLESHOOTING.md) now carries a
"Captured stage transcripts" section: one real run per stage of the decision
tree, copied from stderr with the observed exit status. Measured on Linux
`aarch64` with `umbrella 0.1.0` (Rust 1.99.0): parse (`--json --bad`) exit 2
with empty stdout; preflight (`untrusted-native`) exit 1; cargo (a crate with
no `cdylib`) exit 1; artifact (a non-ELF provider) exit 1; frontend (an import
cycle) exit 1; descriptor (a document with no adapter blocks) exit 1; load (a
project authorizing the build but not the map) exit 1; auth (no manifest) exit
1 naming `UK-4001 … 'anon' … 'rs_demo_checksum__adapter'`; worker/JIT (a
missing entry name) exit 1; IO (an uninstallable `state_dir`) exit 1 before any
effect; cleanup as the rerun after a 1 ms supervised deadline kill, exit 1 then
exit 0 with `RESULT -1781872834555808882`. Only the checkout and scratch path
prefixes are substituted; the runbook says so above the blocks. The cleanup
case has no distinct error message in this build and the section says that
rather than inventing one. Still open: the same transcripts on the second
native platform, which is U27's host, not this one.

### U30 — Establish resource/performance budgets and final release gate
**Status:** `in progress` (2026-12-07: `scripts/umbrella-budget` measures build
cold/warm/no-change, scalar crossing latency against the direct call, and a
supervised-generation soak with RSS/fd/tmp bounds; a measured baseline is
committed; the release gate requires the pinned census, 100% required cases and
10/10 mutation controls, and is wired as a dispatch-only CI job. All four
crossing latencies and fs/net end-to-end throughput are measured, so item 1 is
closed; the budget is wired into that dispatch job. 2026-12-08: the gate now
measures the relocatable package too — a moved prefix's `doctor`, a Demo run
from outside the checkout, two clean fault refusals and no scratch leak). **Depends:** U18/U22/U23/U25/U29.
**Cases:** PKG05, FS08, RUN02/RUN07/RUN08.
**Files:** **new** bounded benchmark/soak script, release evidence summary.

1. Measure cold/warm build, no-change rebuild, scalar/buffer/handle/callback
   crossing latency vs direct Rust, and realistic fs/net e2e throughput.
2. Soak-test repeated worker generations/reloads/cancellations for RSS, mmap,
   FD, child, and `/tmp` growth bounds; calibrate explicit budgets per target.
3. Gate release on 100% required cases, 10/10 mutation controls, zero
   unexplained skips, clean fault handling, documented residual `unsafe`, and
   verified relocatable package (`U26`/`U32` gated separately).

**Accept:** Measured evidence supports the exact advertised profile and enforces
regression budgets.

**Landed 2026-12-07 (items 1–2, partial).** `scripts/umbrella-budget` is the
bounded benchmark: `measure` runs the phases and prints a TSV block (`--write`
stores it, `make budget`), `check` re-measures against
[`docs/data/umbrella/budget.tsv`](docs/data/umbrella/budget.tsv) and exits 1 on a
regression (`make budget-check`). Measured on Linux `aarch64` with
`umbrella 0.1.0` (Rust 1.99.0), median of 3: `rscrate` cold 0.223 s / warm
0.049 s / no-change 0.049 s; scalar crossing 15.348 ns/call direct vs
72.300 ns/call through the generated adapter (56.952 ns/call overhead, 1e6
calls); supervised `Demo` generation 4.292 s/run wall, 410020 KiB peak RSS
across the process tree, 77 peak fds, 0 leaked `umbrella-*` scratch
directories. Time/latency get a 1.5–2x factor, RSS 1.25x, and fds/tmp are exact
ceilings; a baseline from another host is exit 2. The negative control (a
baseline claiming a 0.001 s cold build) reports `[fail] … 0.224 <= 0.002` and
exits 1.

The soak paid for itself immediately: a run with no cache root retained the
provider-pin staging directory for the process without ever removing it, so
every run left one `umbrella-provider-pin-*` directory in `/tmp` (three runs,
three directories). `umbrella/src/main.rs` now keeps those guards in a
process-lifetime vector and drops them from `atexit`, and the re-measured soak
reports 0 leaks.

**Landed 2026-12-07 (PKG05).** The `package` lane was empty; PKG05 is now its
required case. `umbrella-budget --phase churn` drives both halves: supervised
generations cancelled at `--deadline-ms 1` (each must exit non-zero, with no
surviving `umbrella_worker` and no new `umbrella-*` scratch entry) and six
in-process adapter generations built and loaded by the ignored
`pkg05_reload_churn_stays_bounded` handles test. Measured: 3/3 cancellations,
0 survivors, 0 leaks, 0 descriptor growth over 6 reloads, and one retained
adapter scratch directory per generation (the images and their guards live to
process exit by design, so the bound is per-generation, not zero). `PKG05`
passes in 24.9 s; the required census is 58 cases across 8 lanes. Still open:
recording a per-host CI baseline (the dispatch job measures on the runner and
reports the committed baseline's host mismatch as a gap).

**Landed 2026-12-07 (item 1, crossing latency).** Every transport now has an
ignored `adapter_crossing_latency_is_measured` probe in the suite that owns it —
scalar, buffer (8-byte checksum), handle (mint + destroy) and callback (one
retained dispatch) — and `umbrella-budget --phase latency` runs all four,
parsing `budget ` lines from each. Each probe warms up, then measures the
direct provider symbol against the generated wrapper and prints direct, adapter
and overhead ns/call; the script budgets all twelve rows at 1.5x. Measured
medians (Linux aarch64): scalar 16.584/72.785 ns, buffer 113.510/170.668 ns,
handle 132.756/193.141 ns, callback 17.889/302.420 ns (direct/adapter), all
`[pass]` under `make budget-check`.

**Landed 2026-12-07 (item 1, fs/net throughput).** The ignored
`budget_throughput` suite exports `avm_fs_sink`/`avm_net_sink` from a provider
`cdylib`, renders their real buffer wrappers, and pushes 64 KiB per call for 512
timed calls (32 warm-up) into an open file and a loopback receiver that drains
the exact byte count. It reports direct and adapter MiB/s: measured
10929/11340 MiB/s file and 2882/2850 MiB/s loopback. Throughput is budgeted as
a floor (0.5x baseline), not a ceiling; the latency rows keep their 1.5x
ceilings. `umbrella-budget selftest` (13 checks) proves a buffer, handle or
callback probe that stops printing — silent or one metric short — is red and
names the missing metric, and `check` maps that to exit 1. The dispatch-only
release job now runs the selftest, measures every phase on the runner (so a
broken probe fails on any host), then compares against the committed baseline,
reporting a host mismatch as a warning gap rather than a pass. Item 1 is
complete; the remaining U30 work is per-host CI baselines and item 3's
fault-handling/package checks.

**Landed 2026-12-07 (item 3's residual `unsafe` inventory).** The runbook's
"Residual unsafe seams" table omitted `umbrella/src/worker.rs` (the
`pre_exec` + `setrlimit(RLIMIT_AS)` limit and the process-group `SIGKILL`) and
named `bin/umbrella_worker.rs` without its backticked basename. Both are fixed,
and **`scripts/check-umbrella-unsafe`** now walks `umbrella/src` for real
(comment-stripped) `unsafe` uses and fails naming every file the table does not
list; measured 8 files listed, `[pass]`. Its `--selftest` (4 checks) requires a
listed file to pass, an omitted one to fail by name, a comment-only mention to
count as no site, and a listed file not to cover another. The check runs in the
PR umbrella job and the dispatch-only release job. The table stays
one-directional on purpose: it may name seams whose unsafe text is generated
(`interface.rs` renders it), and such a row is not stale.

**Landed 2026-12-07 (item 3, the release gate).** `scripts/umbrella-release-gate`
is the conjunction the plan names. It runs `test-umbrella --census` and then
`test-umbrella --all --strict --json`, and requires: the census exits 0 with its
lanes summing to the pinned total; every required case passes (100% per lane);
the mutation lane carries exactly `MUT01`–`MUT10` and all ten pass; the summary
reports 0 fail and 0 gap; the selected count matches the case events; and the
run exits 0. A required case's explained gap is red here even where `--strict`
would accept an optional one. `--census-file`/`--run-file` re-verify saved
transcripts, and `--selftest` feeds synthetic events to the same verifier,
requiring the measured shape to pass and each of eight perturbations (required
gap, nine mutation controls, duplicated mutation id, required failure, summary
gap, census refusal, non-zero run, census without a total) to fail: measured
9/9 checks for that half. `make
release-gate` runs it; `make release-gate-selftest` runs only the proof. CI has
a `release-gate` job behind the `release_gate` dispatch input; it is
**unexecuted** in this tree (the first dispatch is its measurement).

**Landed 2026-12-08 (item 3, the relocatable package).** The gate's last open
half was the package it releases, and measuring it found a real defect: a moved
prefix's `doctor` found `lib/libavm_adapter_rt.rlib`, but the generated-wrapper
build could not use it. The rlib's only crate dependency was `libc` (for
`pthread_self`), so `rustc` looked for libc's metadata beside the rlib and
reported the *adapter runtime* as unfound (`E0463`) — a prefix that ships only
the documented rlib could never build an adapter. `avm-adapter-rt` now declares
that one C symbol itself and has no crate dependencies, which is what its
Cargo.toml already promised the generated adapters; the three locks lose the
edge. `scripts/umbrella-release-gate --package` installs a real prefix with
`scripts/install-umbrella`, moves it, and runs, with `AUSTRAL_BIN`,
`UMBRELLA_ADAPTER_RT_RLIB`, `LD_LIBRARY_PATH` and `LD_PRELOAD` removed:
`doctor` (exit 0, `ok: true`, every piece under the new path), the Demo module
from a project copied outside the checkout with its own `rscrate` provider
(`done` with result `-1781872834555808882`), a usage error (exit 2, empty stdout),
and a missing entry (exit 1 with a typed `error` event), then requires no
`umbrella-*` scratch entry in the private `TMPDIR`. Measuring it also exposed
that a relative `--cratedir` never matched cargo's absolute metadata path; the
driver now resolves it once, before the build and the cache key. Measured:
`--package` `[pass]`; `--selftest` **16/16** (the package verifier's seven new
perturbations included); `cargo test --locked --offline --lib` **226 passed**;
`--bin umbrella` **3 passed** (the relative-`--cratedir` test included);
`--test install_prefix` 3 and `--test cli` 13 passed; `scripts/check-lockfiles`
4/4 `[pass]`. **Limit:** `--package` needs a built driver, front-end, bridge and
adapter rlib, so the saved-transcript replay mode reports it as not covered; the
fault half is two refusal paths, not the injected-crash fixtures the robustness
lane already runs.

**Landed 2026-12-15 (cell helpers in the released package).**
`scripts/umbrella-release-gate --package` now stages the available
`cps_worker`/`cps2cell` helpers through the installer's `--cps-worker` and
`--cps2cell` flags and requires the moved prefix's `doctor` JSON to report each
staged helper at `<moved>/bin/<name>`; a transcript whose doctor omits a staged
helper fails. The selftest gained the two helper directions (both reported /
one missing) and now reports **18/18**. Measured: `umbrella-release-gate
--selftest` → 18/18, `--package` → `[pass]` (moved-prefix Demo result
`-1781872834555808882`). **Limit:** helpers are still optional, so a build
without them leaves the check unexercised, as before; the prefix still carries
no `avm-manifest` signature or `.avm` cell.

### U31 — Optional asynchronous host integration
**Status:** `descoped` (owner decision 2026-12-04 — no general umbrella compiler needed). **Depends:** U16/U20/U23.
**Cases:** API08. **Files:** future/task handle adapter, worker protocol, cancel tests.

1. Keep Rust futures/executor state inside the host; expose linear pending/result
   handles with explicit poll/wakeup/cancel semantics.
2. Test completion/cancel races, double completion, worker crash mid-future,
   and effect-uncertain outcomes; forbid borrowed Austral buffers across await.

**Accept:** Zero UAF, leaked tasks, or false rollback claims; until passed,
product supports synchronous adapters only.

### U32 — Optional pinned Rust type-oracle/direct-import plugin
**Status:** `descoped` (owner decision 2026-12-04 — no general umbrella compiler needed; portable/untrusted Rust+`cap-std` modules link through AustralVM as LFI-sandboxed `.avm` cells instead of direct `rustc_driver` MIR/ABI import). **Depends:** U10/U10b/U14/U17/U25/U27.
**Cases:** ORC01–ORC06. **References (strictly read-only):** `../Valen`
(`b2aa19bd`), `../rust` (`c6f757802519a0fc2619dd79e0be879601899b06`, UR24 &
§3.3); keep both reference checkouts strictly read-only and unmodified.

Split cleanly based on the 2026-11-27 audit (UR24 & §3.3):

#### U32a — Read-only `rustc_driver` descriptor & ABI oracle (preferred, stock `rustc_private`)
1. Publish a capability/gap report comparing stable adapters vs direct-import
   requirements (methods, concrete generics, `Drop`, `fn_abi_of_instance`,
   `layout_of`).
2. Build an out-of-process `rustc_driver` oracle pinned to an exact stock
   toolchain sysroot/fingerprint (no compiler fork required) using
   `callbacks.after_analysis(compiler, tcx) -> Compilation::Stop` after
   `tcx.ensure_ok().analysis(())` (`rustc_driver_impl/src/lib.rs:374-382`) to
   query `tcx.fn_abi_of_instance` and `tcx.layout_of` (`rustc_middle/src/ty/layout.rs:732,1370`),
   classify `PassMode`s (`rustc_codegen_cranelift/src/abi/pass_mode.rs`), and
   emit the same `umbrella/src/interface.rs` descriptor schema
   (`--descriptor-document`). Never embed `rustc` inside the OCaml compiler.
3. Verify cold/warm query invalidation (`ORC04`), refusal of unsupported
   pass modes/lifetimes/layouts (`ORC03`), and borrow-checked wrapper generation
   matching direct Rust oracles (`ORC02`, `ORC06`).

#### U32b — Deferred AOT-only study of `per-instance-mir` hooks (optional, no `../rust` fork)
1. `../rust` (`c6f75780251`) is treated strictly as a read-only design study
   proving `per_instance_mir` / `fill_extra_modules` is LLVM-AOT-only and unused
   by `rustc_codegen_cranelift/src/base.rs:47` (§3.3). Do not create or
   maintain a fork of `../rust`.
2. Revisit only if an explicit LLVM-AOT cross-language synthesis requirement
   cannot be served by `U32a` + stable Cranelift wrappers; stage any such
   experiment in its own pinned build/toolchain artifact, testing warm-build
   query firing, placeholder optimizer attributes (`ORC05`), and borrow checking
   (`ORC06`). Never allow `--no-borrow-check` in any production profile.

**Accept:** `U32a` (and `U32b` if ever pursued) passes `ORC01`–`ORC06` behind
its own feature/toolchain gate and routes all execution through the production
host's provider/capability boundary; ordinary projects never require it.

---

## 7. Debugging order, recommended execution queue and stop rules

### 7.1 Prioritized execution queue (from 2026-12-19 state)

1. **Completed 2026-11-27..2026-12-01 (`U10b`, `U00b`, `U06b`, `U15`, `U21`/`U22`, `U23`, `U24`):**
   - `U10b` (`avm-adapter-rt`: 559 KB cdylib, 0.23 s) — done.
   - `U00b` (all `umbrella/tests/` suites wired + standalone `--no-default-features` decoupled) — done.
   - `U06b` (child supervision, pipe-drain bounds, `Staging`, Cargo checks, exit code `1`) — done (`PKG07` `--deny-build-overrides` landed in `U25`).
   - `U15` UR17 (`run_entry` checks `JIT_PANIC` + `cranelift_last_error()`) — done.
   - `U21` + `U22` (`TextAdapter` driver wiring, `ordinary_library`, UR23 memory lowering, `cap_fs` `--project` + loopback, real `rust_kv` e2e) — done (compiler `abi text`/callback pragmas descoped).
   - `U23` (`umbrella_worker`, `AWKR` framing, `RLIMIT_AS`, deadlines, 28 supervised capability fixtures incl. `revoke_all`, multi-module bundle, mTLS client auth) — `implemented with gaps` (callback-deadlock fixture unreachable).
   - `U24` (8 fixed-seed corpora, 10/10 mutation controls, Miri/ASan nightly lane, 10 coverage-guided `fuzz/` targets with minimized corpora verified green on runner `46927308306`) — `passed within stated profile`.
2. **`U25` completion (`implemented with gaps`):** `scripts/check-lockfiles` (all
   4 locks), `umbrella doctor` (ABI markers + `cps_worker`/`cps2cell` + ML-DSA-65
   `.avm` trailer verify against `share/umbrella/trust/store`), `--deny-build-overrides`,
   fd-held `DT_NEEDED` binding, `--emit-bundle-manifest` (`D24`), `--emit-cell`,
   and `scripts/install-umbrella` are landed. `avm-pkg deploy` checks the
   manifest's signature, binds a D24 claim to the manifest's signer
   (2026-12-18), and binds the payload's `cps.sha256` to the deployed cell's
   derivation hash and signature (2026-12-19). `bash scripts/check-lockfiles` →
   4/4 `[pass]` on 2026-12-19 with a warm registry; remaining = offline
   `safestos/pkg` lock coverage on hosts without one.
3. **Core cross-plan milestone (`U26` + `plan_lfi.md` + `PLAN_avm_pkg.md`):**
   Landed: `frontend::Hardening` + `cache::SCHEMA = 2` (2026-12-06, `fold`-based
   termination), `lfi-verify` (`LFI-4003`), `avce-from-object` + `.avm` v3
   (`data_start`), `cps_worker --image` + `load_with_bti` + `au_cap_read`
   (`aarch64` & `x86_64` CI), `scripts/capstd-probe` proving host-side
   `cap-std` + guest `no_std` cells is the clean WASM/WASI split (alongside
   `PLAN_avm_pkg.md` §12 Rust→Austral translation, M1–M3 **frozen at 225
   rows**), the full host `cap-std` verb table (`au_cap_write`/`au_cap_list`/
   `au_cap_stat`/`au_cap_delete`/`au_cap_rename`/`au_cap_net_*` + mTLS flags,
   2026-12-18), the opt-in `cps_worker --os-sandbox` OS profile and the
   `--vm-sandbox` hypervisor wrapper extension point (both 2026-12-19).
   Remaining = a real VMM launcher and guest image (`docs/spectrum_plan.md`).
4. **In-progress release pillars (`U27` → `U28` → `U29` → `U30`):**
   - `U27`: artifact validation landed; `nightly-gate.yml`'s
     `umbrella-fast-lanes` now uses a native `ubuntu-latest` + `ubuntu-24.04-arm`
     matrix (2026-12-19); all seven lanes (`cli`/`capability`/`e2e`/`package`/
     `isolated` and `build`/`abi` 31/31) passed locally on `aarch64` (2026-12-19)
     and the hosted `ubuntu-latest` x86_64 leg passed all seven in run
     `50525446713` (observed 2026-12-20), while a hosted aarch64 run remains
     open; a `qemu-x86_64` harness confirmed the x86_64 stat guest codegen
     (`rcx` clobber control: new exit 0, old exit 139, 2026-12-20).
   - `U28`: PR `--census`, `--api-census`, `D18`, descriptor goldens, `abi` lane
     (9), `e2e` touched, and cross-target refusal landed; `package` and
     `isolated` lanes populated (`ISO01` runs `scripts/lfi-acceptance`); the
     scheduled nightly step ran all seven lanes including `isolated` green on
     the hosted x86_64 leg in run `50525446713` (observed 2026-12-20); the
     aarch64 leg is still open.
   - `U29`: `TROUBLESHOOTING.md` (with stage transcripts) + `ABI_COMPAT.md`
     landed; second-host transcripts open.
   - `U30`: `scripts/umbrella-budget`, `PKG05`, and `scripts/umbrella-release-gate
     --package` (with helper staging, `18/18` selftest) landed; final release
     sign-off open.
   - `U31`, `U32`, and general umbrella compiler expansion are **descoped**.

### 7.2 Debugging order and stop rules

When a case fails, first locate the last completed pipeline stage and verify
tool/target identity. Reduce to a local fixture, compare the direct Rust oracle,
then inspect generated schema/declaration, CPS signature, resolved provider, and
runtime context. Probe invalid pointers/aborts/UB only in disposable children.

Do not repair wrong native results by changing goldens, disabling optimizer
checks, extending `--allow-all`, making linear handles `Clone`, switching
borrows to raw pointers, suppressing sanitizer failures, accepting arbitrary
`.so` paths, or turning errors into success.

If two small repair attempts do not reduce the same failure, record the exact
symptom, input, competing explanations, and next discriminating experiment. Split
the task rather than expanding into a compiler rewrite.

**Cross-plan hard stop rules (2026-12-19):**
1. **HARD STOP — `PLAN_avm_pkg.md §12 M1–M3` `CLOSED / FROZEN` at 225 rows:** do
   NOT add further combinatorial `Loop*`/`While*`/`If*`/`Let*` nesting fixtures
   to `scripts/llm-translate` or `examples/rust-translate/`. Next package-engine
   work is Sprint 10 (`PLAN_avm_pkg.md §11.7`).
2. **HARD STOP — `plan_lfi.md L4` exotic ARMv8.5–v9.4 decoding `CLOSED / FROZEN`
   at 211 selftest cases:** do NOT add further one-opcode-per-commit ARMv9
   extension decoders (SME/SME2/ZT0/SVE/MTE/MOPs/etc.) to `verify.rs`. Reopen
   only if a real emitted `.avm` cell fails `lfi-verify` or a baseline-AArch64
   soundness defect appears.
3. **HARD STOP — `cap-std` stays on the host (`scripts/capstd-probe`):** do NOT
   attempt to statically link `std`+`cap-std` into flat `.avm` v3 cells; use
   host `cap-std` (`capstd_mod.rs` / `InstanceCaps` + `au_cap_*` verbs) for
   `no_std` LFI `.avm` v3 guests and `umbrella_worker` for `trusted-native`
   providers.

---

## 8. Master execution record & copyable assignment

Reconciled across `PLAN_valen.md` (P0–P3), `docs/umbrella/EXECUTION.md`
(`U00`–`U30`), and `PLAN_distributed_security.md` / `PLAN_gpu_kernels.md` /
`PLAN_avm_pkg.md` / `plan_lfi.md` / `../suzuri/PLAN_termux_avm_pkg.md` shared
seams as of **2026-12-18**. Allowed statuses: `pending`; `reproducing`;
`implemented with gaps`; `passed within stated profile`; `descoped`;
`experimental/unsupported`.

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| `PLAN_valen` P0–P1 (group borrowing) | `018-group-borrow` | passed within stated profile | `ATTRIBUTION.md`, `lib/AbstractionPass.ml`, `test-programs/suites/018-group-borrow` (5 cases) | `python3 test-programs/runner.py 018-group-borrow` | Nested linear borrow desugaring pre-CPS; negative escape/alias rejections pass | Does not authorize simultaneous Rust `&mut` across FFI |
| `PLAN_valen` P2–P3 (`extern rust` + prototype) | `019-extern-rust`, `SUITE_TIER1`, `SUITE_RSCRATE` | passed within stated profile | `RS_FFI_SYMBOLS`, `safestos/rsffi`, `umbrella/modules/{Demo.aum,rscrate}`, `test-programs/suites/019-extern-rust` | `python3 test-programs/runner.py 019-extern-rust` (8/8); `tier1_extern_rust` (6/6); `rscrate` (2/2) | `Rust_Ownership` checked pre-CPS; `rs_*` manifest-gated (`UK-4001`); FNV-1a `"au!"` matches | Superseded on driver path by U02–U22 strict pipeline |
| U00 harness & baseline | HAR01, HAR03, BLD08 | implemented with gaps | `scripts/test-umbrella`, `umbrella/tests/support/`, `docs/umbrella/EXECUTION.md` | `python3 scripts/test-umbrella --lane cli --strict --json` (0); `--lane build --strict --json` | Strict selection/gap/child-fail contracts verified; 12 `SUITE_*` pins wired | 12 of 17 `umbrella/tests/` suites unwired; counts stale (`U00b`) |
| U00b harness sync & feature decoupling | HAR01/HAR03, AUT06, PKG06 | passed within stated profile | `scripts/test-umbrella` (`SUITES`, `REQUIRED_CASES`), `umbrella/Cargo.toml` (`[features]`), `umbrella/tests/support/harness.py` | `python3 scripts/test-umbrella --list` → all 17 `umbrella/tests/*.rs` suites; `--case SUITE_UMBRELLA_POLICY --case SUITE_UMBRELLA_STANDALONE` → 2 pass (6 + 6 tests); counts measured 2026-11-27 with `cargo test --offline --test <name>` | Every measured suite keeps its pinned count; `default = ["full-bridge", "cedar"]` re-enables the bridge's `unfer-kernel` and its Cedar backend through explicit features, and a `--no-default-features` case builds/tests standalone (recorded as `bridge_features: reduced`) | Six lanes still have no cases (U28); the reduced case is one suite (`policy`), not a second full matrix |
| U01 demo honesty | HAR02 | passed within stated profile | `examples/modules/rust_kv/{run_demo.sh,fixtures/printed_success.txt}`, `scripts/test-umbrella` | `bash examples/modules/rust_kv/run_demo.sh` (exit 0 with the front-end and bridge, 2 naming the unusable tool otherwise); `scripts/test-umbrella --lane capability --strict --json` (0, or 1 with an explained `frontend unavailable` gap) | Refuses fake PASS; catches `echo PASS` mutant; a missing prerequisite is a gap, not a pass or a failure | `untrusted-native` isolation waits on U26 |
| U02 strict schema & preflight | AUT01, BLD06, RUN06 | implemented with gaps | `umbrella/src/{project,policy,main}.rs`, `umbrella/tests/{policy.rs,fixtures/stageprobe}` | `cargo test --offline --lib --test policy` (5 + 6 passed) | Unknown fields named; `untrusted-native` refused; stage markers ordered | Grants still passed separately via `--manifest`; blocking initializers need U23 |
| U03 CLI grammar & JSON mode | CLI01–CLI06 | implemented with gaps | `umbrella/src/{cli,main}.rs`, `umbrella/tests/cli.rs` | `cargo test --offline --lib --test cli` (139 lib + 9 passed, 2026-11-27) | Exact flags, non-UTF-8 paths, exit 2 on usage without spawning tools; call denial exits 1 (U06b) | Runtime-refusal JSON events still incomplete (U15) |
| U04 strict entry & compiler transport | ABI01/ABI02, BLD05 | passed within stated profile | `safestos/cranelift/src/{cps,lib}.rs` (`compile_entry_i64`), `lib/TypingPass.ml`, `019-extern-rust/008..009` | `strict_entry_*` (7 passed); `runner.py 019` (8/8); `test/entry` | Rejects empty/missing/wrong-arity/non-i64 entries & raw invalid scalar imports | Foreign ELF arch check before `dlopen` in `U06b`/`U27` |
| U05 exact Cargo artifact selection | BLD01–BLD05, BLD09, PKG07 | implemented with gaps | `umbrella/src/{cargo,main,cli}.rs`, `umbrella/tests/cargo_select.rs`, `fixtures/cargo-workspace` | `cargo test --offline --test cargo_select` (5 passed); `SUITE_UMBRELLA_CARGO` | Proc-macros/deps ignored; verbatim `package_id` match; `RUSTC_WRAPPER` refused | `build-finished`, `target.kind`, ELF check, strict `RUSTFLAGS`/config policy (`U06b`) |
| U06 bounded child & staging | BLD07, CPS02, RUN03 | implemented with gaps | `umbrella/src/{process,staging}.rs` | `cargo test --offline --lib process::tests` (6 passed); `staging` (2 passed) | `process_group(0)` + `SIGKILL` reaps grandchildren; private `Staging::create` | Raw `Command::output()` & `/tmp/umbrella-adapters-*` remain (`U06b`) |
| U06b supervision/staging/Cargo hardening | BLD03/BLD05/BLD07, CPS02, RUN03, PKG07 | passed within stated profile | `umbrella/src/{process,adapters,cargo,main,trust,cache}.rs` | `cargo test --offline --lib` → 139 passed (incl. orphan-pipe, capture-cap, build-finished/kind, foreign-ELF); `--test {scalar_roundtrip,linking,checked_adapters,policy,cli}` → 3+1+3+6+9 passed | Orphan-held pipe returns inside the grace; capture is capped and flagged; non-ELF/foreign ELF and `build-finished:false` refuse before mapping; call denial exits 1 | `RUSTFLAGS`/`.cargo/config.toml` enforcement (PKG07) still logging-only; `adapters::bind` `RTLD_GLOBAL` (U08) |
| U07 compile-only CPS artifact | CPS01/CPS02/CPS05–CPS07 | implemented with gaps | `lib/{Compiler,Compiler_cps,CliParser,CliEngine}.ml`, `umbrella/src/{frontend,staging,main}.rs` | `dune build`; `019/010` `--emit-cps-only` → 182 B CPS; `cargo test --lib frontend::` (22 passed as of U17) | Emit-only never initializes JIT; drops `--allow-all`/`CPS_JIT_ADVISORY`; threads `--liquid-required` | Adapter doc still read from last module only (U17) |
| U08 explicit provider binding | LNK01–LNK04, AUT05 | implemented with gaps | `umbrella/src/{provider,adapters,policy,main}.rs`, `umbrella/tests/{entry,linking}.rs` | `cargo test --offline --test linking` (1 passed); `provider::tests` | `RTLD_LOCAL` + `dlsym(handle)` beats preloaded symbol; duplicate exports refused | Multi-provider per project; remove `RTLD_GLOBAL` fallback (`main.rs:744`, `adapters::bind`) |
| U09 per-instance identity & policy | AUT02–AUT04, LNK03 | implemented with gaps | `safestos/cranelift/src/{auth,module,cps}.rs`, `umbrella/src/{project,main}.rs` | Reduced bridge `auth::tests` (13 passed); `project::tests` | A/B snapshots isolated; narrowed rebind refuses with `UK-4001` | Retire `safestos_load_auth_manifest` call (`main.rs:378`); concurrent worker tests (U23) |
| U10 checked adapters & trust pins | ABI03, ABI06, API03 | implemented with gaps | `umbrella/src/{interface,adapters,trust,project,main}.rs`, `umbrella/tests/{interface,entry}.rs` | `cargo test --test interface` (7 passed); `trust::tests`; `--emit-trust-record` | Typed signatures & `descriptor_sha256` checked before `ProviderSet::load` | Comment-sensitive digest; no generated Austral bindings (link bloat closed by `U10b`) |
| U10b `avm-adapter-rt` extraction | ABI03–ABI08, OWN03–OWN09, PKG01/PKG05 | passed within stated profile | `safestos/adapter-rt/` (`avm_adapter_rt`), re-exported by `safestos/cranelift/src/lib.rs`; `umbrella/src/{adapters,interface,cache}.rs`; `lib/Compiler_cps.ml` (front-end store-lowering repair) | `cargo test --manifest-path safestos/adapter-rt` (35 passed); `umbrella --descriptor-document … --build-wrappers …` → 559 584 B cdylib in 0.23 s; all nine acceptance suites pass (`interface` 7, `checked_adapters` 3, `linking` 1, `text_adapters` 3, `callbacks_retained` 3, `either_adapters` 4, `scalar_roundtrip` 3, `either_allocations` 3, `buffer_roundtrip` 4); `dune runtest --force` exit 0 | Generated adapters link `libavm_adapter_rt.rlib` only; error channel shared with `cranelift_last_error`; artifact 543 MB → 559 KB | `U25` still owns install-prefix/`doctor` packaging: the dev fallback scans `deps/` for `libavm_adapter_rt*.rlib` after `UMBRELLA_ADAPTER_RT_RLIB` and the prefix `lib/` |
| U11 scalar conversions & JIT path | ABI04/ABI05 | passed within stated profile | `safestos/cranelift/src/adapters.rs`, `umbrella/src/interface.rs`, `lib/Compiler_cps.ml`, `umbrella/modules/AdapterLive.aum` | `cargo test --test scalar_roundtrip` (3 passed); `SUITE_ADAPTERS` (9); `SUITE_SCALAR_ABI` (6) | 8 scalars match direct Rust bit-for-bit (`-0.0`/NaN); bad widths refused | Linux `x86_64` measured; repeat natively on `aarch64` (U27) |
| U12 buffers & `abi text 1` | OWN01/OWN02 | implemented with gaps | `umbrella/src/interface.rs`, `lib/{TypingPass,Compiler_cps}.ml`, `umbrella/tests/{buffer_roundtrip,text_adapters}.rs` | `buffer_roundtrip` (3 passed); `text_adapters` (3 passed); `check-adapter-descriptors` | Exact byte extent, NUL preservation, SIGABRT on bad length; `&str` → `String` | `TextAdapter` not wired in compiler/`main.rs` (UR18); capacity/UTF-8 error status |
| U13 linear handles & destructors | OWN03–OWN05/OWN08/OWN09, LNK05 | implemented with gaps | `safestos/cranelift/src/handles.rs`, `umbrella/src/{interface,adapters}.rs`, `WidgetHandle.{aui,aum}`, `025-linear-handles` | Bridge `handles` (13); umbrella `handles` (24 as of U16); `025-linear-handles` (3/3) | Generational two-word handles; single Drop; generation bump refuses old handles | `__with` unused from modules; generation exhaustion edge test (`OWN05`) |
| U14 borrowed views & aliasing | OWN06/OWN07 | implemented with gaps | `safestos/cranelift/src/handles.rs`, `umbrella/src/interface.rs`, `lib/*`, `WidgetHandle.{aui,aum}` | Bridge `handles` (13); umbrella `handles` (21+); `WidgetHandle` compiles | Shared immutable / exclusive mutable `Borrow`; live borrow blocks `__dispose` | Chest/Gem replacement fixture, negative view fixtures, multi-word views |
| U15 checked unions, `__free`, panic ABI | ABI01/ABI06/ABI08, OWN08, CLI06 | implemented with gaps | `safestos/cranelift/src/handles.rs`, `umbrella/src/{interface,main}.rs`, `lib/{CheckedOptions,Compiler_cps,TypingPass,BuiltIn*}.ml` | `checked_adapters` (3); `either_adapters` (4); `either_allocations` (3: `5000/5000` alloc/free, `0` leaked); `cargo test --offline --bin umbrella` (2: panic is an error, `i64::MIN` is not a panic) | `Option`/`Either`/`Result` `__checked` + `__free`; `STATUS_PANIC` in wrappers; `-C panic=abort` child; driver refuses `JIT_PANIC` (`run_entry`, exit 1) | Aggregate payloads; JSON stage events (UR17 closed 2026-11-28) |
| U16 scoped & retained callbacks | API04–API07, OWN07 | implemented with gaps | `safestos/adapter-rt/src/callbacks.rs`, `umbrella/src/{interface,adapters}.rs`, `umbrella/tests/callbacks_retained.rs` | `cargo test --manifest-path safestos/adapter-rt/Cargo.toml` (37 unit + 4 boundary = 41 passed, cross-thread `ErrorPolicy` cases included); `callbacks_retained` (3 passed) | Call/instance lifetime, thread affinity, reentrancy, `subscribe`, generation retirement, cross-thread refusal and panic under both error policies | Compiler pragma emission for `callback`/`subscribe`; first-class module callbacks |
| U17 module graph & CPS bundling | CPS03/CPS04, API02 | implemented with gaps | `umbrella/src/{frontend,main}.rs`, `lib/{Compiler,CliParser,CliEngine,Vm_plugin}.ml`, `umbrella/tests/entry.rs` | `frontend::` (22 passed); `CliParserTest` (5); `entry` (11+); `either_allocations` (3) | Cycle/duplicate refusal; Kahn topological sort; single `--emit-cps-bundle` | Multi-crate qualified identity; aggregate adapter docs across all modules |
| U18 run cache & generation drain | RUN07/RUN08, LNK04–LNK06, AUT04, OWN09, API05 | implemented | `umbrella/src/{cache,adapters,main}.rs`, `safestos/cranelift/src/handles.rs`, `umbrella/tests/cache.rs` | `cache::tests` (9); `test cache` (9); `test entry` (12); `draining` (1); `worker_ipc` (19, one generation compiled per process and reused by every invoke) | Content-addressed front-end/provider/adapter cache keyed by path dependencies, workspace lockfile and build-script rerun inputs; per-key advisory lock for concurrent invocations; drain before callback retire; JIT native code intentionally not cached, with U23 worker reuse documented | None (JIT native code is not a cache artifact; reuse is the cached CPS plus one generation per worker) |
| U19 rooted filesystem capabilities | FS01–FS09, AUT06 | implemented with gaps | `safestos/cranelift/src/{capstd_mod,module,lib}.rs`, `umbrella/src/{project,main}.rs`, `examples/modules/cap_fs/run_project.sh`, `scripts/test-umbrella` | Reduced bridge `fs_tests` (18 passed incl. 400-iter symlink race, the live-quota case, the outside-hardlink refusal and the FS07 renamed/removed-root pair); `caps::fs03_tests` (1); `project::tests` (23); `cargo test --offline --no-default-features --features test-stubs --test capstd_tests` → 6 passed, `capstd_stub_returns_error` included; `python3 scripts/test-umbrella --case FS09 --json` → 1 pass, 29.4 s (granted `--project` fs run matching `reference.rs`, ungranted write refused, granted dial PONG, ungranted dial with zero connections) | `openat`/`O_NOFOLLOW` `RootDir` with `openat2(RESOLVE_BENEATH)`, hardlink refusal, per-root rights and live quota, cumulative write quota, revocation, project schema; the binary-level project run and its transcript-only negative control are now a harness case; FS07 pins a root as a descriptor rather than a path (rename moves no authority, removal is not revocation, a new set re-provisions the name) | The capstd-enabled `SUITE_CAPSTD` run needs a cached `cap-primitives` offline |
| U20 bounded network capabilities | NET01–NET06 | implemented with gaps | `safestos/cranelift/src/{netstd_mod,capstd_mod,module,lib}.rs`, `umbrella/src/{project,main}.rs`, `tests/fixtures/tls/` | Reduced bridge `net` (16 passed, the proxy-hop and generation tests included); `project::` (15 passed); CI job `capstd-net` runs `net_tests` (`--no-default-features --features test-stubs,capstd`) on every push and requires the NET03 proxy-hop and NET05 generation tests by name | Endpoint/CIDR/rustls verification, zero-accept denial, redirect re-check, `CONNECT` hop decided at the proxy, socket-token generation, UDP/listen refusal | Project binary dial run |
| U21 descriptor wrappers & text | API01–API03, ABI06 | implemented with gaps | `umbrella/src/{cli,main,interface}.rs`, `umbrella/tests/text_adapters.rs` | Reduced `cli` (20 + 9 passed incl. `build-wrappers` + `dlopen`); `text_adapters` (3 passed); `cargo test --bin umbrella` 2 passed after the run-path wiring; `ordinary_library` 1 passed (harness case `SUITE_UMBRELLA_ORDINARY_LIBRARY`) | `--descriptor-document` `--emit-wrappers`/`--build-wrappers`; `abi text 1`; module run path parses/reports/wraps text blocks; ordinary library behind scalar/buffer/text wrappers with a direct oracle | Emit `abi text` from the compiler (no Austral text type yet); generate Austral bindings from schema |
| U22 capability workflow demo | FS01/FS04, HAR02 | implemented with gaps | `examples/modules/cap_fs/` (`CapFs.aum`, `module.toml`, `reference.rs`, `run.sh`), `capfsdemo.rs` | `bash examples/modules/cap_fs/run.sh` → exit 0 (word increment matches `reference.rs` at 23 and 31 bytes, traversal refused, `UK-4001`); `bash examples/modules/cap_fs/run_project.sh` → exit 0 (project grants, pinned `ProviderSet`, loopback `PONG`, denied dial accepted 0 connections); `bash examples/modules/rust_kv/run_demo.sh` → exit 0 (granted read/write matches `reference.rs`, perturbed, denied); `python3 scripts/test-umbrella --case HAR02` 1 pass | Compiled Austral module reads/writes granted roots matching `rustc` oracle; traversal refused; real in-place word transform (no `__embed`); project document is the call and capability authority; `rust_kv` marker proves the workflow ran | Scoped callback (no module-facing ABI yet) |
| Shared seams: Distributed (`D08`/`D09`/`D17`/`D18`/`D24`) & GPU (`G14`/`G15`) | — | verified within stated scope (`D24` deploy signer binding, field-shape mutation matrix and payload-digest-to-artifact cell binding landed) | `umbrella/modules/{distributed_io,DistributedRequest.aum,GpuService.aum}`, `stdlib/gpu/Jobs.aui`/`.aum`, `umbrella/tests/distributed_{request,tls}.rs`, `safestos/pkg/avm-manifest/src/claim.rs` | `distributed_request` (1); `distributed_tls` (2); `G14`/`G15` via `gpu.yml`; `D18` via `check-verification-profile`; `D24` via `avm-pkg claim verify` + `--emit-bundle-manifest` + `--emit-cell` | Per-instance identity, pinned build/load, mTLS linear remote handles, `--liquid-required`, GPU service, ML-DSA-65 `D24` claim envelope | `avm-pkg deploy` verifies the manifest signature, binds the claim signer to the manifest signer, and requires the deployed `.avm` cell's derivation hash to equal the payload's `cps.sha256` with its trailer signed by the claim signer (2026-12-19); `verify_payload` checks every measured field's shape and `check-claim-manifest` runs one-field mutations (2026-12-18); source/provider/descriptor digests are not reconstructable from cell bytes and package archives are refused a bundle claim |
| U23 supervised workers | RUN01–RUN03/RUN06, API06 | implemented with gaps | `umbrella/src/worker.rs`, `umbrella/src/bin/umbrella_worker.rs`, `umbrella/tests/{worker_ipc,supervised}.rs` | `python3 scripts/test-umbrella --lane build --json` → 30/30 cases (2026-11-29; `SUITE_CAPSTD` re-run alone: 447 s); `cargo test --locked --offline --manifest-path umbrella/Cargo.toml --test supervised` → 28 passed (2026-12-16), 30 passed (2026-12-20 after the OS-sandbox cases) | One native generation per process; faults, deadlines, group kill, effects and capability verbs measured through the worker, including module-facing `revoke_all`, a multi-module bundle in one worker generation, and mTLS client authentication (project document) with a missing-identity control | Callback deadlock unreachable (no callback ABI); mTLS client identity on the manifest path measured by parse/swap tests only |
| U24 fuzz, sanitize and mutation controls | HAR04, CPS05 | passed within stated profile | `umbrella/tests/fuzz_{frames,project,cli,cargo,descriptors}.rs`, `safestos/cranelift/tests/cps_fuzz.rs`, `safestos/adapter-rt/tests/fuzz_{status,handle_words}.rs`, `scripts/umbrella-mutation-controls`, `scripts/test-umbrella` (`robustness`/`mutation`/`nightly` lanes), `fuzz/fuzz_targets/{cargo_stream,descriptor,frames,project_json,cli,capabilities,net_policy,cache_key,preflight,trust_record}.rs` | `python3 scripts/test-umbrella --lane robustness --json` → 8/8 cases (2026-11-30); `--lane mutation --json` → 10/10 (1 160 624.8 ms); `--lane nightly --json` → 5/5 (181 208.2 ms); `--lane build --json` → 30/30, 0 fail, 0 gap, 3 426 921.4 ms (2026-12-01, identity `8dc6dfa9f18f`); 10 coverage-guided `fuzz/` targets minimized and runner-verified (`umbrella-fuzz.yml` + `umbrella-weekly.yml` split; run `46927308306` green on all 10 fuzz targets and Miri/ASan nightly lane); `cargo +nightly miri test` adapter-rt 39 + `fuzz_frames` 3; ASan adapter-rt 39, umbrella lib 158, `worker_ipc` 19 | Fixed-seed corpora over IPC frames, CPS IR, project JSON, CLI, Cargo stream, descriptor text, status words and handle words; 10/10 mutation controls verify their detector and restore the tree; Miri/ASan and bounded `fuzz/` smoke runs pinned in split weekly workflows | `std` uninstrumented; Cranelift/JIT and `supervised` outside Miri/ASan; nightly is an explained gap when absent on local non-nightly hosts |
| U25 lockfile/provider identity, stale detection & relocatable prefix | PKG01–03/PKG07, AUT05 | implemented with gaps | `umbrella/Cargo.lock`, `fuzz/Cargo.lock` regenerated to cranelift 0.138; `scripts/check-lockfiles`; `umbrella/src/doctor.rs` (`Action::Doctor`, the ABI comparison), `umbrella/src/interface.rs`'s equality test; `umbrella/src/cargo.rs` `deny_build_overrides`, `umbrella/src/{cli,main}.rs`, `umbrella/tests/cli.rs`; `umbrella/src/{elf,layout,doctor,process,adapters,frontend,trust}.rs` (the last carrying `--emit-bundle-manifest`'s canonical `D24` payload), `safestos/adapter-rt/src/adapters.rs` (`au_scalar_abi_v1`), `umbrella/tests/{install_prefix,cli,entry}.rs`, `scripts/install-umbrella`; U25 cell build: `safestos/pkg/avm-manifest/src/cell_builder.rs` (shared layout, re-exported by `avm-exec/src/cell_builder.rs`), `umbrella/src/{cli,main}.rs` (`--emit-cell`, `--cell-seed`, `--cell-drv`, `--cell-caps`, `--cps2cell`), `safestos/cranelift/src/bin/cps2cell.rs` (`--allow-all` capture flag), `scripts/umbrella-release-gate` | `bash scripts/check-lockfiles` (4 locks: `umbrella`/`fuzz`/`adapter-rt` pass, `safestos/pkg` a `[gap]` for an offline registry without `blake3 1.8.9`, exit 3); `--selftest` (5/5); gate `[pass] U25: …` + the explained `pkg` gap; `cargo test --locked --offline --lib doctor::` (12 passed, the `cps_worker`/`cps2cell` presence test included), the CLI test (1) and the ABI test (1); `cargo test --locked --offline --lib` (210 passed, the helper presence, fd-held mapping, adapter-name and worker-admission tests included); `cargo test --locked --offline --lib -- trust:: cli::` (33 passed, the canonical-bytes and unbound-field tests included) and `-- doctor::` (12 passed); `cargo test --locked --offline --test doctor` (4 passed, reporting `cps-worker`/`cps2cell` without running them); `cargo test --locked --offline --lib -- cargo:: cli::` (41 passed); `cargo test --locked --offline --test cli` (12 passed, the loader-tampering and bundle-without-project cases included); `cargo test --locked --offline --test install_prefix` (3 passed: the moved prefix finds every piece, and the installer refuses a missing front-end and a missing `--prefix`); `cargo test --locked --offline --test scalar_roundtrip` (3 passed, including the live JIT run through generated adapters, which now maps the pinned provider); `cargo test --no-default-features --lib -- --list` (209 tests); `python3 scripts/test-umbrella --case SUITE_UMBRELLA_INSTALL_PREFIX --strict --json` (1 pass, 3 tests); `python3 scripts/test-umbrella --case ASAN_UMBRELLA_LIB --strict --json` (last measured: 1 pass, `asan: 209 passed`; the pin now reads 210 and awaits a re-run); `cargo test --locked --offline --test supervised a_supervised_project_run_installs` (1 passed, the pre-existing case) and `SUITE_UMBRELLA_SUPERVISED` (pin 25, the new held-descriptor case not executed here) | A lock that no longer satisfies its manifest is refused; a missing front-end/bridge fails `doctor`, a missing adapter runtime warns; a descriptor ABI that disagrees with the linked encoder exits 1; an on-disk bridge or rlib naming another scalar ABI, or carrying no marker, fails `doctor` naming the rebuild (a file that is neither ELF nor an archive is `[gap]`, not agreement), and a provable mismatch is refused at the point of use — before `rustc` links the rlib and before the `austral` child is spawned for the bridge; a missing `cps_worker`/`cps2cell` is reported but warns, because `doctor` never spawns either; `--deny-build-overrides` refuses `RUSTFLAGS`/`RUSTC`/`CARGO_BUILD_TARGET` and `.cargo/config{,.toml}` before cargo spawns; the front-end hardening posture (`--lfi-sandbox`, `--pkg-totality=true`, `AVM_LFI_ALLOW`/`DENY`) is part of the front-end cache key and `AVM_FUEL_BUDGET` is not, because bounded iteration is the `fold` extension (`frontend::Hardening`, `cache::SCHEMA = "umbrella.frontend-cache/2"`; `--lib -- frontend::` 25 passed, `--lib -- cache::` 7 passed, `--test cache` 7 passed, `cargo check --lib --tests` exit 0) | the `.avm` cell is built and signed by umbrella (`--emit-cell`, 2026-12-16) and accepted by the installed `doctor`'s signature check in the package check, while the signed `D24` claim stays verified by `verify_claim` and the `avm-pkg claim verify` CLI and `D24`'s step-3 deployment gate lives in `avm-pkg deploy`; trust is a path-anchored store (`share/umbrella/trust/store` binds each key to `cells/<name>.avm`; 2026-12-16), a plain text file inside the prefix; `doctor` refuses a store that is group- or world-writable or owned by another uid (2026-12-16, Unix mode/owner check) and the installer writes it mode 0644; the lock check resolves rather than builds (a yanked or unbuildable crate still resolves, and `safestos/pkg` needs a warm registry to decide); the driver's provider is mapped through the pinned copy's held descriptor and the adapter's path-based `DT_NEEDED` binding is checked against that inode before the build and after the mapping (detection, not prevention: a restorer can defeat it); and an artifact that predates the marker passes the load handshake because silence cannot prove a mismatch (`doctor` is the required check that fails it); the hardening seam is measured by tests only, since no profile requests `--lfi-sandbox`/`--pkg-totality` yet (`U26` owns that profile) |
| U26 hardened compile posture (project `compile` block) | RUN02/RUN04 (compile half) | implemented with gaps | `umbrella/src/project.rs` (`Compile`, `Project::hardening`), `umbrella/src/{frontend,cache,main}.rs`, `umbrella/tests/cli.rs`, `PLAN_avm_pkg.md` §9.11 | `cargo test --locked --offline --lib -- project::` → 22 passed; `--test cli -- a_project_compile_block_reaches_the_front_end_as_flags` → 1 passed; `python3 test-programs/runner.py 029-pkg-totality` → 6/6; `TotalityTest.exe` → 22 passed | A project requests `--lfi-sandbox`/`--pkg-totality=true` and its LFI policy through one `frontend::Hardening`, which the cache key also carries; a `while` is refused by `--pkg-totality` and a `for`/structural fold is admitted | The LFI `.avm` cell linking, `cps_worker` IPC and Cedar handoff this card's accept criterion names remain open; `untrusted-native` is still refused |
| U26 cell executor (`cps_worker --image`) | RUN02/RUN04 (execute half) | implemented with gaps | `safestos/cranelift/src/bin/cps_worker.rs`, `safestos/cranelift/tests/cps_worker_image.rs`, `examples/cps-worker-cell/`, `safestos/pkg/avm-exec/src/{runner,object_avce,cell_builder,linker,verify}.rs`, `safestos/pkg/avm-exec/src/bin/avce-from-object.rs`, `safestos/pkg/avm-cli/src/main.rs` | `cargo test --offline --test cps_worker_image` → 9 passed at first landing, **30 passed** (2026-12-20 after the OS-sandbox, network-in-sandbox, sandbox-probe and VM-extension cases; a padded entry under `PROT_BTI` reports `bti=on` where the host grants it, an unpadded one is refused `LFI-4002`, a thunk inside the image is refused); `examples/cps-worker-cell/run.sh` → cell 7 487 B and `entry=main x0=42`, deny control refused with `EPERM`, then `capread.avm` (7 692 B) reads `probe.txt` through the host (`x0=11`), an ungranted handle is refused (`x0=-1`), and a `Call:au_cap_read` denial is refused by name; `cargo test --offline -p avm-exec --lib object_avce` → 14 passed (including a referenced `.rodata` string, the ADRP/ADD and PREL32 kinds, a pointer table's own relocations, and `.data.rel.ro`); `cargo test --offline --test cps_worker_image` → 16 passed (2026-12-18: `au_cap_write` writes 7 bytes, `au_cap_list` returns 18 joined bytes, `au_cap_stat` returns `4294967301` for a 5-byte file and `8589934592` for the root; a write without the right is `-1`; `au_cap_delete` removes a file and returns 0, a delete without the right is `-1`, and `au_cap_rename` moves a file and returns 0; **20 passed** after the network verbs: `au_cap_net_dial`/`shutdown`/`read` on loopback return the 4-byte reply `pong`, a dial outside the grant is `-1`, verbs without a policy are `-1`, and `au_cap_net_unsupported("udp")` is `-11`); `examples/cps-worker-cell/run-rust.sh` → a 1 048 B `rustc` object becomes a 7 487 B cell whose entry returns `x0=42`, `RustCapRead.o` (1 232 B) becomes a 7 546 B cell with `imports=1 relocations=1` whose `au_cap_read` import resolves through `--cap-read`/`--cap-root`/`--cap-name` and reads a granted 11-byte file (`x0=11`), a missing name is refused (`x0=-1`), `Call:au_cap_read` denial is refused by name, and `BadReloc.rs` is refused with `ELF relocation type 311 is not one the cell linker applies`, and `RustStr.rs` (1 464 B) translates to `functions=1 data=1 imports=1 relocations=3`, builds a 7 796 B cell, and reads `probe.txt` (`x0=11`) with **no** `--cap-name` because its `.rodata` literal is inside the mapped cell, and `RustPtrTable.rs` (1 856 B) translates to `functions=1 data=3 imports=0 relocations=4`, builds an 8 038 B cell, and reads `'a'` through the table (`x0=97`), and `RustStrX86.rs` (1 480 B, `x86_64-linux-android`) translates to `arch=x86_64 functions=1 data=2 imports=0 relocations=2`, builds a 7 785 B cell linked with `symbols=3` whose two PC32 fields the linker patches (unit test `x86_pcrel32_reaches_a_data_symbol`), and is not executed here because `cps_worker` is host-native (an explained gap on this aarch64 host); the `x86_64 cell execution (U26)` CI job measures it on ubuntu-latest (run `48274379280`, job `148200186237`: `x0=42`, `11`, `-1`, `11`, `97`, `158`, no `[gap]`), with a debug pass and then the same example against a release build of `cps_worker`/`avm-pkg`/`avce-from-object` (the three paths are named explicitly, so the shipped-profile pass cannot fall back to the debug binaries), per-arch translation shapes and the static relocation model for the capability fixtures, and on a host whose `cps_worker` cannot start (measured 2026-12-09: a missing interpreter) every executor step reports `[gap]` while translation, build and the executor-free link checks still measure (exit 0; five executor steps, the bti posture and the x86 half as `[gap]`); `cargo build --release -p avm-cli` and `cargo build --release --bin cps_worker` exit 0 | A real `.avm` cell built by austral/`cps2cell`/`avm-pkg` runs through `cps_worker` end to end; the hermetic child `PATH` now finds `pivot_root`; a failed executor's stderr reaches the error message; `--cap-root` hands the guest root indices and `--cap-read` lets it redeem one only through the host (traversal and unissued handles refused); the real `CapRead` cell binds `au_cap_read`/`au_alloc` and reads a granted root through `load --exec-arg`/`--exec-bind` | A `cap-std`-crate object stays open and was measured instead of guessed (`scripts/capstd-probe` rebuilds it and asserts the refusal): a `cap-std 3.4.6` staticlib linked with `ld -r` is a 24 745 288 B `ET_REL` with 4 633 functions, 18 TLS and 971 writable sections, refused first on `ld -r`-merged aliases and structurally on writable data/TLS/GOT and the supervisor calls std needs; its measured surface — 178 undefined libc symbols (57 fs / 20 net / 39 process / 14 pthread / 12 unwind), 18 TLS symbols with 212 aarch64 TLSDESC relocations, 1 572 aarch64 GOT relocations, 50 088 writable bytes and 2 `.init_array` sections — is what a general libc/std sandbox would have to carry, and the probe prints it in CI (`capstd-probe --selftest --online`) and uploads the transcript as the `capstd-probe` artifact (measured run `48274379280`, 884 B) so the limit is re-derived and readable without admin log access; trampolines outside aarch64/x86_64 remain open; a requested `PROT_BTI` degrades to `bti=off (requested but unavailable: <reason>)` when the host cannot enforce it, and `bti=on` is required where it can; the capability cell is `unproven` by the package totality pass, which forbids foreign functions; `cps_worker` now presents an optional mTLS client identity (`--cap-net-client-cert`/`--cap-net-client-key`, both-or-neither, needs `--cap-net-ca`) through `NetPolicy::with_client_identity` (2026-12-18: `cps_worker_image` 24 passed, including a real mutual-TLS loopback exchange); TLS half-close (`--cap-net-shutdown`) is implemented; `cps_worker --os-sandbox` runs the image and L7 paths under the userns/netns/seccomp/Landlock profile (2026-12-19: `cps_worker_image` 28 passed after a granted network exchange ran under the sandbox, `isolation` 7 passed), and `umbrella_worker --os-sandbox` wraps the legacy native worker via `AUSTRALVM_UMBRELLA_WORKER_OS_SANDBOX=1` (2026-12-19: `supervised` 30 passed, `worker_ipc` 21 passed; 2026-12-20 with the two VM cases: `worker_ipc` 23 passed), while no VMM launcher ships |
| U27 native target & platform validation | ABI07, BLD05, PKG04 | implemented with gaps | `umbrella/src/{cargo,elf,layout}.rs`, `umbrella/tests/`, `umbrella-cross-target` CI job, `nightly-gate.yml` `umbrella-fast-lanes` matrix | `UMBRELLA_REQUIRE_CROSS_TARGET=1` CI job refuses foreign `aarch64` builds on `x86_64`; host ELF/pointer-width/`EI_OSABI`/target validation measured (2026-12-06); nightly matrix runs the same lanes on `ubuntu-latest` + `ubuntu-24.04-arm` (2026-12-19, YAML only); local Linux `aarch64` all seven lanes passed (2026-12-19; `cli`/`capability`/`e2e`/`package`/`isolated` 7 cases, `build`/`abi` 31/31); hosted `ubuntu-latest` x86_64 leg passed all seven in run `50525446713` (observed 2026-12-20); `qemu-x86_64` harness confirmed the x86_64 stat codegen (2026-12-20) | Foreign cross-target binaries refused before mapping; platform evidence printed | A hosted aarch64 run (bridge `CARGO_JOBS=2` unverified hosted) and a native x86_64 rerun of the 2026-12-20 fixes remain open |
| U28 strict CI & coverage inventory | HAR01/HAR03, AUT06, CPS07, PKG06 | in progress | `.github/workflows/build-and-test.yml`, `scripts/test-umbrella`, `scripts/check-adapter-descriptors`, `scripts/check-verification-profile` | `scripts/test-umbrella --census` (`REQUIRED_CASE_CENSUS`), `--api-census`, `D18`, `abi` lane (9 cases), `--lane e2e --touched-from` (`E2E01` checked-CPS `cap_fs`), `capstd-net` CI job | PR lanes enforce `cli`/`build`/`abi`/`capability`/`e2e` touched, censuses, and `D18` | `package` and `isolated` lanes populated (PKG05, ISO01); scheduled nightly seven-lane step including `isolated` passed on hosted x86_64 in run `50525446713` (observed 2026-12-20); aarch64 leg open; `oracle` lane descoped with U32 |
| U29 operator/debugger & compatibility runbooks | PKG01/PKG02/PKG06 | in progress | `umbrella/README.md`, `docs/umbrella/TROUBLESHOOTING.md`, `docs/umbrella/ABI_COMPAT.md` | Published stage decision tree, residual `unsafe` inventory, 9 ABI compatibility contracts, and captured stage failure transcripts on Linux `aarch64` (2026-12-06..07) | Clean-environment operator resolves faults and migration/rollback recovery | Paired transcripts from the second native platform (`x86_64`) wait on U27 |
| U30 budgets & release gate | PKG05, FS08, RUN02/RUN07/RUN08 | in progress | `scripts/umbrella-budget`, `docs/data/umbrella/budget.tsv`, `scripts/umbrella-release-gate` | `make budget` / `make budget-check` (cold/warm/no-change, crossing latencies, worker soak 0 leaks); `scripts/umbrella-release-gate --selftest` (`18/18`) & `--package` (moved prefix + `doctor` + Demo + fault controls) | Regression budget enforcement and packaged release gate verified (`PKG05`) | Final release sign-off pending U25 offline `safestos/pkg` lock coverage on cold hosts, U27 two-host parity, and hosted/scheduled U28–U30 runs |
| U31–U32 (async, oracle plugin) | API08, ORC01–06 | descoped | `PLAN_umbrella_production.md` §1, §2.6, U31–U32 | — | Replaced by `trusted-native` (`cap-std`) + LFI `no_std` `.avm` v3 cells calling host `cap-std` verbs (`U26`) + `PLAN_avm_pkg.md` §12 | Zero general umbrella compiler needed |

Copyable assignment prompt for the next execution turn:

```text
Execute Uxx substep N from PLAN_umbrella_production.md.
Read its review finding (URxx), matrix rows, applicable AGENTS.md and dependency
evidence in docs/umbrella/EXECUTION.md. Preserve distributed/Bend plan docs and
unrelated dirty files. Keep ../Valen and ../rust strictly read-only and
unchanged (consult §3.3 as a design reference only). Create the smallest
reproducing fixture, apply a bounded patch, and run the targeted test plus
affected suite (and `make bridge` if bridge Rust changed). Native crash/UB
fixtures run only in children. Do not weaken grants, ABI/ownership contracts,
goldens, or proof statements to get green. Report exact command/status, oracle,
evidence paths and remaining gaps; update §8 and docs/umbrella/EXECUTION.md.
Stop at the next bounded patch.
```

---

## 9. References, provenance and licence discipline

- **Valen** (`../Valen`, `b2aa19bdcd01570efba6684fac9a3d08a43c7d37`,
  Apache-2.0, read-only reference): design inspiration only (group borrowing,
  `bifrost/extern_abi.rs` compiler ABI querying, `orchestrator.rs`,
  Chest/Gem borrow invalidation tests). No source copied; see
  [`ATTRIBUTION.md`](ATTRIBUTION.md) and `../ATTRIBUTION.md`.
- **Rust / Valen Rust fork** (`../rust`, `c6f757802519a0fc2619dd79e0be879601899b06`
  on branch `per-instance-mir`, MIT/Apache-2.0, strictly read-only reference,
  unbuilt): reference blueprints for Cranelift JIT symbol lookup and unwinding
  (`rustc_codegen_cranelift`), Rust ABI/layout (`rustc_abi`, `rustc_middle`),
  `rustc_driver` lifecycle hooks (`rustc_driver_impl`), and the audited
  `per-instance-mir` study (UR24, §3.3). Ideas adapted only; no fork maintained
  and zero source copied.
- **Sibling authoritative plans:**
  [`PLAN_distributed_security.md`](PLAN_distributed_security.md) (and
  [review](docs/DISTRIBUTED_SECURITY_REVIEW.md)),
  [`PLAN_gpu_kernels.md`](PLAN_gpu_kernels.md),
  [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md),
  [`plan_lfi.md`](plan_lfi.md),
  [`docs/spectrum_plan.md`](docs/spectrum_plan.md),
  [`PLAN_liquid_types.md`](PLAN_liquid_types.md),
  [`PLAN_sota_kernel_verification.md`](PLAN_sota_kernel_verification.md).
- **Paused Bend plans (excluded):**
  [`PLAN_umbrella_bend.md`](PLAN_umbrella_bend.md),
  [`PLAN_bend_austral_integration.md`](PLAN_bend_austral_integration.md),
  [`docs/LIQUID_BEND_PLAN.md`](docs/LIQUID_BEND_PLAN.md),
  [`docs/SAFESTOS_PARALLEL_PLAN.md`](docs/SAFESTOS_PARALLEL_PLAN.md).
