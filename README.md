[![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/leonardopedro/australVM)

<!-- status: verified | tests: 328 dune / 34 suites + 142 safestos/pkg + 167 bridge cargo (excl. umbrella demo) | last_verified: 2026-11-26 -->

## Verification

The `status:` line above is a claim with a command behind it, not decoration:
the commands in the fenced block below are the ones that printed those counts,
with the date they were measured. No script re-reads the line itself. The gates
this repo actually runs are `scripts/verify-invariants` (symbol census, symbol
sync, the `AuthorizationEngine` default and the archetype surface), in CI, and
`scripts/check-todo-ledger` (every code marker sits in a file `docs/TODO_LEDGER.md`
names with a reviewed reason),
which passes but is run by hand — no workflow or make target invokes it. The
counts move only when a suite grows, and are bumped by hand together with the
run that measured them.

Everything below runs through the flake devshell — `nix develop -c` supplies
dune/ocaml/`python3`, which a bare NixOS shell does not have:

```sh
nix develop -c bash -c '
export LD_LIBRARY_PATH="$HOME/.local/lib:$LD_LIBRARY_PATH"   # Cranelift bridge .so
export UNFER_LOGOS_BIN=/path/to/unfer/target/debug/logos    # deltanet UNF gate

dune build @install --profile release
dune runtest --force          # 328 tests, 34 suites, all OK
cargo test --manifest-path safestos/pkg/Cargo.toml --workspace   # 392 passed, 6 ignored, 0 failed
cargo test --manifest-path safestos/cranelift/Cargo.toml         # 167 passed, 1 ignored, 0 failed
./run-examples.sh
python3 test-programs/runner.py   # "All tests passed" (331 programs)
'
```

Both environment variables are load-bearing and neither is discoverable from the
failure: without the first, every binary dies with
`libaustral_cranelift_bridge.so: cannot open shared object file`; without the
second, the deltanet gate has no reference reducer to compare against. An empty
`FAILURES.txt` in the repo root means a run failed — it is not checked in.

What "verified" does **not** mean: the unikernel/Mirage packaging under
`unikernel/` needs the optional Mirage toolchain and is not covered by the
counts above.

Every test compiles into the *same* process-global JIT module, so each function
needs a distinct name — `test/JitTest.ml` threads a `fname` through
`compile_named` (`run_0`, `run_add`, `run_fact`, `run_match`, …) for exactly that
reason. Reusing a name with a different signature fails the whole compile
(`DuplicateDefinition` / `IncompatibleSignature`). An earlier note here pointed at
an `AGENTS.md` §S36b that no longer existed; the live statement of the rule is
the comment at `test/JitTest.ml:11`. See also `../unfer/docs/CHECKLIST_EVIDENCE.md`
(S36b) and `../unfer/docs/CHECKLIST_DETAIL_ARCHIVE.md`.

# Austral Policy-Driven VM (SafestOS Extension)

A high-performance, secure runtime for Austral (extended with Tail Call Optimization) based on **Cranelift JIT** and **AWS Cedar**, inspired by the **Theseus OS** architecture.

The proposed [distributed security development plan](PLAN_distributed_security.md)
covers australVM and unfer together, with a [source review](docs/DISTRIBUTED_SECURITY_REVIEW.md)
and small implementation tasks inspired by Hydro and Hydro Lean.

The [umbrella production plan](PLAN_umbrella_production.md) adds a focused
[interop review](docs/UMBRELLA_PRODUCTION_REVIEW.md) and
[debugging/test matrix](docs/umbrella/TEST_MATRIX.md) for the Rust/cap-std compiler path.

The compiler emits validated WGSL bundles for a restricted subset of
Austral-authored kernels. The [execution record](docs/gpu/EXECUTION.md)
documents source/C/IR checks, device dispatch/readback and the measured
hardware corpus; [authoring and release evidence](examples/gpu/pointwise/README.md)
covers installation, the admitted subset, diagnostics and the M2 not-covered
claims. `scripts/check-gpu` has separate `source`/`optional`/`required` modes,
and CPU CI never presents as GPU coverage. The [memory-plan obligation spec](docs/gpu/OBLIGATIONS.md)
records the Why3 index/bounds goals for the actual bundle and keeps the MM0
certificate as a separate gap until the shared proof chain exists. PC02's
[word and map semantics](docs/proof/SEMANTICS.md) prove the clamp bounds over
the modeled carrier, PC03's [composition layer](docs/proof/COMPOSITION.md)
proves identity/two-edge transfer and premise discharge, PC06
[applies it to the memory plan](docs/proof/GPU_PLAN.md) while keeping the
plan's residual obligations explicit, and PC04
[reflects the real clamp body and KernelIR](docs/proof/SOURCE_IR.md) into a
proved bound with a recorded trusted edge; the WGSL reflection remains open. The
[GPU service adapter](examples/gpu/service/README.md) exposes a versioned,
manifest-gated `rs_gpu_*` contract. The [G15 record](docs/gpu/EXECUTION.md)
covers the linear-job API and the asynchronous completion callback. The
[next implementation steps](docs/gpu/NEXT_STEPS.md) detail a bounded integer
fold, a workgroup reduction and the MLIR backend from the current KernelIR.

The [Bend capabilities plan](docs/LIQUID_BEND_PLAN.md) starts with the existing
Liquid split checker and a replayable MM0 certificate. It stages dependent
types, explicit equality and induction before an optional BendTT-style profile.
Separate cards reuse the host adapters for shared memory and parallel jobs.

The [compositional MM0 plan](docs/lean4mm0.md#15-compositional-proof-producing-compilation-in-mm0-pc00pc15) makes higher-level proofs
reusable across lowering steps, with a [shared proof-chain contract](docs/PROOF_CHAIN.md)
for CPU, GPU and NPU representations. It follows Hydro's typed-IR/semantic-transfer
pattern while recording actual compiler, instruction and opaque-device proof gaps.

The [Bend–AustralVM integration plan](PLAN_bend_austral_integration.md) uses
SafestOS, the CPS/Cranelift CPU backend and the same MM0 proof chain from both
languages. The [parallel execution plan](docs/SAFESTOS_PARALLEL_PLAN.md) adds
bounded fork/join, continuation optimizations and shared accelerator jobs.

## 🚀 Current Status: Phase 11 (Policy-Driven OS VM)
The project has successfully integrated a multi-tier security model combining compile-time linear type checks with JIT-time Cedar policy enforcement.

### Key Accomplishments (Phase 11)
- [x] **AWS Cedar Integration**: JIT-time static analysis blocks unauthorized calls.
- [x] **Multi-Tier Capabilities**: Linear tokens for Network, Memory, and Hot-Swapping.
- [x] **SafestOS Runtime Linkage**: Linked C-based scheduler and cell loader into the JIT bridge.
- [x] **Hot-Swappable Cells**: Metadata generation for `CellDescriptor` is operational.

### Since Phase 11
Phase 11 is the last *phased* milestone; newer work ships per-plan, and the
`status:` line at the top is the measured claim, with the counts and the date
the run that printed them:
- **Valen-inspired group borrows** — parser + typechecker (`PLAN_valen.md` P1, 2026-10-16).
- **`extern rust` interop, tier 1** — kernel-boundary gate with an `rs_*` namespace and `modhost authorize` (`PLAN_valen.md` §4 P2, 2026-10-17).
- **`umbrella/` prototype** — mixed Austral/Rust module bundles; a plain subfolder since 2026-10-18 (`PLAN_valen.md` P3).
- **avm-pkg content-addressed package engine** — `safestos/pkg/` crates (`avm-cas`, `avm-eval`, `avm-virtio`, `avm-vmm`, `avm-cli`), see `PLAN_avm_pkg.md`.
- **SpectrumOS-derived driver-domain direction** — design plan only, in `docs/spectrum_plan.md`.

### 🏛 Architecture
1. **Frontend (OCaml)**: Compiles Austral to monomorphized CPS IR.
2. **Bridge (C/Rust)**: 
    *   **Cedar Engine (Rust)**: Manages `PolicySet` and `Entities`.
    *   **Cranelift JIT (Rust)**: Translates CPS to machine code, performing Cedar checks on every `App` (Application) node.
3. **Runtime (C)**: Provides the lock-free scheduler, cell loader, and memory management (derived from SafestOS).

## 🛠 Features
- **Static Policy Enforcement**: Cedar queries during JIT compilation provide zero-runtime overhead security.
- **Linear Type Safety**: Capabilities are unforgeable tokens that must be consumed to perform privileged operations.
- **Hot-Swapping**: Structural type-safety checks allow replacing modules without restarting the VM.
- **Cranelift Optimized**: Native machine code generation for x86_64.

## 📂 Directory Structure
- `lib/`: OCaml compiler frontend and CPS generator.
- `safestos/cranelift/`: Rust bridge containing Cedar and Cranelift logic.
- `safestos/runtime/`: C runtime providing the VM execution environment.
- `test_programs/`: Austral examples for capabilities and hot-swapping.

## 🦀 Rust toolchain

The Rust bridge (`safestos/cranelift/`) pins **1.99.0** via its
`rust-toolchain.toml`, and the nix flake provides the same rustc for
`make bridge` — single stable toolchain shared with the unfer/
dynamic-arctic/velysterm repos (no nightly anywhere). Bump deliberately.
