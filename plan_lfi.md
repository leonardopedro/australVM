# LFI Execution Plan — AustralVM + unfer + termux-app

**Status:** adapted from the original architecture sketch on 2026-12-02, from
the dual-mode-IPC / reactive-UI / scaling sketch on 2026-12-04 (§L9–L11), and
reconciled with [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) and
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) on 2026-12-04 (§2c).
- **Owner scope alignment (2026-12-04):** LFI is the execution and sandboxing
  substrate not only for untrusted Austral CPS modules, but also for **Rust +
  `cap-std` modules linked through AustralVM (analogous to WASM/WASI)**:
  `cap-std` defines Rust's capability coupling (like WASI handles), while LFI +
  `.avm` cell verification (`lfi-verify` + `avm-exec` `load_with_bti` + Cedar
  `Execute`/`Call:<symbol>`) enforce memory, CFI, fuel, and syscall containment.
  This replaces the need for a general umbrella compiler or direct-import MIR
  oracle (`PLAN_umbrella_production.md` `U32` descoped).
- **Executed:**
  - **L0 / L1:** Why3-proved CPS admission gate (`lib/why3_plugin/cps_gate.mlw` →
    `lib/Cps_gate.ml`, `lib/Cps_audit.ml`, `LFI-2001`/`LFI-2002`).
  - **L2 / L3:** deterministic fuel metering (`[limits] fuel`, `au_fuel_step` /
    `au_fuel_exhausted`, `austral_reset_fuel`) and checked memory (`--lfi-sandbox`,
    `__sandbox_load`/`__sandbox_store` with `select_spectre_guard`, `LFI-3001`/`LFI-3002`).
  - **L4 / L5:** `audit_direct_calls` (`LFI-4001`), Cranelift bump 0.131 → **0.138**
    for `AVM_LFI_BTI=1` (`bti c` + `PROT_BTI` in JIT, `CaptureModule`/`cps2cell`,
    `avm-exec` `load_with_bti` `LFI-4002` + `AVM_CELL_BTI=1`, `exec-image-aarch64.rs`),
    and `x21` pinned arena register (`enable_pinned_reg` + `x18` exclusion +
    `enter_jit_in` + `sandbox_clamp_addr` via `get_pinned_reg()`).
  - **L6 / L7:** per-module `PROT_NONE`-guarded bump arena (`guard | arena | guard`,
    `[limits] arena_bytes`, `LFI-6001`), exec'd worker `safestos/cranelift/src/bin/cps_worker.rs`
    (`isolation::call_exec`, fd 3 CPS, fd 4 fixed-base sealed memfd arena, fd 5
    result pipe, `LFI-7001`..`LFI-7004`), and `../termux-app` worker hardening
    (W^X, `PR_SET_SPECULATION_CTRL`, affinity, watchdog).
  - **L9:** host-granted tier (`[limits] ipc`, `LFI-7102`), pointer-free `LFIM`
    transport (`safestos/cranelift/src/ipc.rs`: `PortTable`, `RingLayout`,
    `MAX_DEPTH=32`, `MAX_NODES=4096`), the module-side linear binding
    (`examples/lfi-ring/Ring.aui`/`.aum` + `RingDemo.aum`), and the tier's
    negative control (`scripts/w3-drift-controls lfi-tier-refusal`).
- **Next executable stages:**
  - **L4 (elevated priority):** `lfi-verify` / `scripts/lfi-object-check` load-time
    verification (the WASM-validation equivalent for externally compiled
    Rust+`cap-std` LFI `.avm` cells linked through AustralVM).
  - **L7:** linking Rust+`cap-std` + Austral `.avm` cells into `cps_worker` +
    `avm-exec` `linker.rs`, on-device Android run of `cps_worker` / termux host,
    and staging `cps_worker` beside the root `austral` binary (`worker_path`
    already probes `safestos/cranelift/target/release/`).
  - **L8:** end-to-end acceptance script covering (a)–(e) transcripts.
  - **L10–L11:** Android UI / scaling measurements on device.
**Repositories in scope:** `australVM` (this tree), `../unfer` (probability
kernel + grants), `../termux-app` (Android host shell).
**Sibling plans reconciled:** [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md),
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) (§2c).

This document replaces the previous `plan_lfi.md`. It keeps the original
goal — execute untrusted Austral at near-native speed with defense against
malicious payloads and microarchitectural side channels — and corrects the
parts that did not match the three trees. Every claim below names the file
that makes it true or the stage that would.

---

## 0. What the original plan got wrong, and what replaces it

| Original claim | What the tree actually has | Adapted decision |
| --- | --- | --- |
| "The OCaml compiler lowers Austral directly to CLIF, then a Why3-extracted OCaml pass verifies the CLIF." | OCaml lowers to the compact **CPS IR** in `lib/CpsGen.ml` (opcode table `lib/Cps_codec.ml`). The Rust bridge decodes those bytes and builds CLIF in `safestos/cranelift/src/cps.rs`. No CLIF exists in the OCaml process. | Run the verified gate **over CPS IR**, in OCaml, before any artifact is written. Treat the Rust lowering as a second, separately measured gate (cranelift verifier + ISA census + fuzz). |
| "Why3 is used only by the proposal." | Why3 is already a production seam: `lib/why3_plugin/authorize_gate.mlw` → pinned `lib/authorize_gate.ml` (S36), `npu_dma_gate.mlw` → `npu_dma_gate.ml`, `lib/liquid/LiquidWhy3.ml` (subprocess VC proving), `lib/liquid/subset/liquid_measure.mlw` → `LiquidMeasure`, driver `lib/why3_plugin/unfer_ocaml.drv`, gates in `scripts/verify-invariants`. | Reuse that exact pattern. The new gate is `lib/why3_plugin/cps_gate.mlw` → `lib/Cps_gate.ml` + `lib/Cps_gate.mli`, and the gate re-extracts and re-proves it. |
| "TCO is already `return_call` / `return_call_indirect`." | Only a **self** tail call becomes a loop (`CpsGen.body_has_self_tail`, `cps.rs::self_tail_target`). `BlockManager::emit_return_call` emits `call` followed by `return`, and the comment says so. | TCO for non-self calls is L4 work, tied to the LFI frame layout; it is not assumed here. |
| "Reserve x21/x18 and emit `[x21, wN, uxtw]`." | Baseline had crates.io `cranelift 0.131` with no register pinning; L4/L5 bumped `safestos/cranelift` to crates.io **`cranelift 0.138`**, enabling `enable_pinned_reg` (`x21`), `x18` exclusion, `enter_jit_in`, and `get_pinned_reg()` clamping (with 64-bit arena window, not 32-bit `uxtw`), while `lfi-verify` remains unimplemented. | Keep 64-bit `x21` pinning + `select_spectre_guard` on Cranelift 0.138 (synced across Umbrella lockfiles via `scripts/check-lockfiles`); complete `lfi-verify` / `scripts/lfi-object-check` in L4. |
| "Android `isolatedProcess` service must be built." | `../termux-app` already ships `OpenShellSandboxService` with `android:isolatedProcess="true"` (`app/src/main/AndroidManifest.xml`), and its worker only receives a socket FD from the daemon. | Reuse that service shape for the LFI arena host; the missing piece is the sealed-memory/arena handoff and watchdog, not process isolation itself. |
| "The allowlist is a new subsystem." | `../unfer` supplies the grant model: 18 `uk_*` + 5 `uz_*` symbols, `ManifestAuthEngine`, `check_call_permission`, UK-4001 in `src/auth.rs`, `modhost`. | The LFI gate is the ambient-authority floor *beneath* the manifest engine: it removes clocks/syscalls/threads/raw I/O from the reachable surface; `uk_*`/`uz_*`/`rs_*` remain manifest-granted. |

The rest of the original sketch — nested OS isolation, W^X loading, speculation
controls, quantized trampolines, wall-clock watchdog — is sound and survives,
re-sequenced below.

---

## 1. Trust architecture (as built and as planned)

```
untrusted .aui/.aum
        │  lib/Compiler_cps.ml
        ▼
CPS IR bytes ──► [L1] Cps_audit ──► Cps_gate (Why3, proved)
        │             refusal: LFI-2001 / LFI-2002, no artifact written
        │  lib/CpsGen.ml
        ▼
safestos/cranelift/src/cps.rs
        │  [L2] fuel meter        [L3] checked memory   [L4] AArch64 hardening
        ▼
Cranelift CLIF ──► cranelift_codegen::verify_function
        │  [L4] clif_dump / obj digest / ISA census
        ▼
machine code ──► [L5] lfi-verify ──► [L6] host (unfer grants, watchdog)
        │                                   │
        └───────── [L7] termux-app isolatedProcess worker ◄─ sealed arena FD
```

**What the Why3 gate proves.** Over a finite set of symbol ids, `gate` returns
0 if and only if every symbol is allowed and none is forbidden
(`lib/why3_plugin/cps_gate.mlw`, goals `contains'vc`, `admitted'vc`,
`gate'vc`). It proves the *decision*, not that the walk found every call: the
walk is `Cps_audit`'s and is covered by unit tests, not by the proof. Nor does
it prove that the CPS→CLIF lowering preserves call identity — that is why L4
keeps the ISA census and the Cranelift verifier mandatory, and why the decoder
is listed as trusted-but-measured rather than verified.

**Trusted computing base, stated.** Cranelift's AArch64 backend, the OCaml CPS
lowering, the Rust CPS decoder, and the host loader. The plan shrinks the
*authority* of that TCB (deny clocks/syscalls/threads/raw I/O, bound memory,
meter fuel) and *measures* it (opcode census, object digest, fuzz, verifier).
It does not claim the TCB is proved.

---

## 2. Stages, with acceptance gates

### L0 — Baseline (done)
- `dune build lib/ bin/ test/` under `nix develop "git+file://$PWD#ocaml"`.
- `scripts/verify-invariants` remains the repo-wide gate; new LFI checks join
  it rather than replacing it.

### L1 — Verified CPS admission gate (done in this revision)
Artifacts:
- `lib/why3_plugin/cps_gate.mlw` — allowed/forbidden admission, three proved
  goals under alt-ergo.
- `lib/Cps_gate.ml` — byte-identical `why3 extract` output (no hand header, so
  the drift check can be exact), contract in `lib/Cps_gate.mli`.
- `lib/Cps_audit.ml/.mli` — symbol classification, IR walk, diagnostics.
  Default policy is a deny-list (clocks, architectural counters, syscalls,
  threads, mappings, raw I/O); `AVM_LFI_ALLOW` switches to allowlist mode,
  `AVM_LFI_DENY` extends the deny-list.
- Seams: `Compiler_cps.write_cps_binary` (compile-only, bundle flush) and
  `Compiler.ml::admit_cps` (direct JIT and hot swap). A refusal raises
  `Lfi_rejected`, which the JIT path handles **before** its C-fallback
  catch-all, so a rejected module can never be silently compiled by the C
  backend.
- Tests: `test/CpsAuditTest.ml`, 10 cases including the empty set and a
  forbidden symbol that is also "allowed" (the conjunction must still refuse).
- Gate: `scripts/verify-invariants` re-extracts and re-proves the `.mlw`.

Acceptance (observed):
```
dune build test/CpsAuditTest.exe && ./_build/default/test/CpsAuditTest.exe
  → Ran: 10 tests … OK
AUSTRAL_BIN=… scripts/cps-corpus /tmp/lfi-corpus
  → all 14 existing corpus modules still emit (no false positives)
```

### L2 — Deterministic fuel (core done; plumbing next)
Goal: no guest loop or self-tail chain runs unbounded.

Done:
- `module.rs` parses `[limits] fuel` (a positive iteration count), refuses
  zero/negative values, and applies `fuel_budget_for`: a manifest value wins,
  otherwise a hosted module gets `cps::DEFAULT_FUEL_BUDGET` (10,000,000).
  A hot swap may narrow the budget but not widen or drop it.
- `cps.rs::compile_cps_to_clif_with_budget` is the explicit seam the module
  host uses; `compile_cps_to_clif` keeps its env-driven default for the
  compiler's own path.
- Every call (tail or ordinary) spends a **shared** budget:
  `compile_cps_to_clif_with_budget` arms `GLOBAL_FUEL`, `emit_global_fuel_step`
  emits `au_fuel_step` before the call, and exhaustion aborts with
  `Austral: Fuel budget exhausted (calls)`. The per-function SSA counter cannot
  bound mutual recursion (each callee is a fresh frame); this can.
  `austral_reset_fuel(n)` re-arms the shared counter at an entry point.
- `cps.rs::BlockManager::emit_fuel_step` decrements a per-function fuel SSA
  value at every `While` back edge and every self-tail restart, then branches
  to a trap block at `<= 0`. The trap block calls `au_fuel_exhausted`
  (`lib.rs`, SIGABRT with the stable message `Austral: Fuel budget exhausted`)
  and then emits a `TrapCode::unwrap_user(1)` terminator.
- The budget is read at emission time from `AVM_FUEL_BUDGET`, falling back to
  the host's `cps::set_fuel_budget`. **Zero is the default and emits nothing**,
  so the pinned certificate/object-digest path is byte-identical (the full
  `cps_tests` suite, 44 cases, still passes unmetered).
- Test: `loop_traps_when_fuel_is_exhausted` re-execs
  `fuel_trap_child_exit` with a budget of 5 and requires SIGABRT plus the
  message — the same uncatchable-abort pattern the arithmetic-overflow tests
  use, because a recoverable budget failure would let a guest spin on it.

Remaining:
- Make the budget mandatory in the termux-app worker (L7); the hosted path is
  metered now, the standalone compiler is not.
- The shared budget is thread-local and armed at compile time; a host that
  calls an entry point repeatedly must reset it per invocation with
  `austral_reset_fuel`. `ModuleHost::call` now does this itself from
  `fuel_budget_for(manifest)` before every JIT invocation, so one entry gets
  one budget and repeated entries no longer spend each other's.
  `module_tests::each_entry_gets_its_own_shared_fuel_budget` re-execs a child
  with `[limits] fuel = 2` and requires five entries to succeed (the fourth
  would abort without the reset). The same test exposed a pre-existing gap: the
  module host's `JITBuilder` never registered `au_fuel_step`/
  `au_fuel_exhausted`, so a metered hosted module could not finalize; both are
  registered now.
- Per-function loop fuel and the shared call budget are independent knobs, so
  the bound inside one entry is still `calls × per-function budget`; only the
  *chain* across entries is bounded by the reset.
- Test the budget's *off* byte-identity explicitly (today it follows from the
  conditional emission, not from a captured digest).
- Gate: `cargo test --test cps_tests`; `scripts/isa-census` still covers all
  23 opcodes (no new opcode was introduced).

### L3 — Checked memory (Spectre v1 shape; core done)
Goal: no sandboxed load/store through an unclamped address.

Done (core + front end):
- `--lfi-sandbox` is the compiler input for the lowering (the environment
  form `AVM_LFI_SANDBOX=1` still works and is additive). It requires
  `--use-cps-jit`; skipping it on a memory module leaves raw `Deref`/`Store`
  in the artifact.
- The **hosted** compile is checked by default (`[limits] sandbox` absent or
  `true`), passing `require_sandbox = true` to
  `compile_cps_to_clif_checked`, so a CPS artifact with `0x20`, `0x30`,
  `__slot_get` or `__deref` fails with `LFI-3002` instead of loading. `false`
  is refused at parse: a manifest author cannot opt out of the boundary. This
  was briefly inverted (2026-12-03) because the unconditional form broke
  `tests/distributed_io`: its spans were read through `__slot_get` at
  addresses outside any region, and the clamp redirected them to the base.
  L6's arena fixes the cause rather than the symptom — the module's heap now
  comes from the region (§L6), and the fixture is regenerated with
  `--lfi-sandbox` so its artifact names the checked intrinsics.
- With the switch on, `Compiler_cps` emits the checked forms:
  `MDeref` → `__sandbox_load`, a pointer-like `MAssign` → `__sandbox_store`,
  and every `__slot_get(ptr, off)` → `__sandbox_load(ptr + off)`. The default
  path is unchanged (verified on `examples/memory-ops`: the sandbox CPS names
  both intrinsics, the default CPS names neither).
- `__sandbox_load (addr)` and `__sandbox_store (addr, value)` are CPS
  intrinsics (still opcode `0x04`, no new byte, so `ISA_REGISTRY` and
  `mm0/isa.mm0` do not move). They subtract the arena base, compare the
  unsigned offset against the byte limit, and feed the result through
  **`select_spectre_guard`**, then load/store from the clamped address.
- The region is installed by `cps::set_sandbox_region(base, limit)` or the
  exported `austral_set_sandbox_region`; with no region the intrinsics
  **refuse to compile** (`LFI-3001`), so an unconfigured host cannot fall back
  to an unchecked access.
- The region can be set by `set_sandbox_region`/`austral_set_sandbox_region`
  or, for a launcher that cannot call the FFI, by `AVM_SANDBOX_BASE` /
  `AVM_SANDBOX_LIMIT`.
- Test `sandbox_intrinsics_clamp_to_the_configured_region` covers: no region
  refuses; in-arena load reads the cell; out-of-arena load returns the base
  cell; out-of-arena store lands at the base. `CpsAuditTest` pins the
  front-end rewrite shapes (sandbox on/off).

Remaining:
- `__array_index`/`__span_index` are still unlowered in the bridge and have
  no sandbox form; `__ptr_slot_get` yields a raw address and relies on the
  enclosing dereference being rewritten.
- Address form is still a 64-bit absolute value; the 32-bit `uxtw` offset and
  `x21` base are L5. `select_spectre_guard` lowers to `csel` + a speculation
  barrier on AArch64, but whether that is `csdb` in this backend is checked in
  L4 via `clif_dump`, not assumed.
- A sandboxed CpsModule should carry `(base, limit)` per region rather than a
  process-global setting. `au_alloc` is now the arena bump allocator (L6),
  which is what let the checked form become the default again; the *region*
  is still one per process, so two hosted modules share it and see each
  other's heap.

### L4 — AArch64 hardening and the second net (started)
Done:
- The generated CLIF is audited before `define_function`:
  `audit_direct_calls` refuses any `CallIndirect` with `LFI-4001`, because the
  lowering emits direct, named calls only.
- `verify-invariants` pins both fail-closed refusals as wiring checks — the
  hosted path still passes `require_sandbox = true` to
  `compile_cps_to_clif_checked` and the emission path still calls
  `audit_direct_calls` — because the behavioural tests are Rust suites the
  gate does not run; the pins keep a refusal from becoming test-only.
- `AVM_LFI_BTI=1` **emits** AArch64 branch-target identification: every
  function entry carries a `bti c` landing pad. The bridge moved from
  cranelift-codegen 0.131.3 to **0.138.0** for this, and 0.138 puts `use_bti`
  in the *ISA* settings group (`settings::builder()` is target-agnostic and
  rejects it with `BadName("use_bti")`), so `apply_isa_hardening()` sets it on
  the target's `IsaBuilder` before `finish`. Every JIT/module/capture builder
  goes through that helper (including `CaptureModule::for_target`, which
  applies it when the triple is aarch64), and the opt-in stays fail-closed: an
  ISA that has no such setting refuses the compile.
- The pads are *enforced*, not just emitted. cranelift-jit 0.138 derives
  `BranchProtection::BTI` from the same `use_bti` ISA flag and its
  `finalize_definitions` re-`mprotect`s the code region with `PROT_BTI` (0x10)
  before publishing it, so every JIT path in this bridge gets BTI-enabled pages
  without a custom memory provider. The kernel reports it as `bt` in
  `/proc/self/smaps` VmFlags; `cps_tests::bti_opt_in_marks_the_jit_code_page_bti`
  asserts that flag on the page containing the compiled entry. On a CPU without
  the `bti` feature cranelift skips the `mprotect` by design, so the child
  reports that instead of claiming enforcement.
- `cps_tests::bti_opt_in_emits_a_landing_pad`: a child process compiles with
  `AVM_LFI_BTI=1` and requires `bti c` (0xD503245F) among the first 32 bytes.
  It was "pad or refuse" while the setting was absent; an older pinned
  Cranelift refuses the compile instead.
- `cps_tests::bti_opt_in_puts_a_pad_at_every_captured_entry`: the same opt-in
  through `CaptureModule` (the `.avm`/`cps2cell` path) on a two-function
  module, requiring each captured body to open with a BTI hint. Measured end
  to end on `examples/memory-ops` (`--emit-cps-only`, `cps2cell`): `main`
  (152 bytes) and `monomorph_(Id.MonoId 15)` (20 bytes) both begin `d503245f`
  (`bti c`), arch `aarch64`.
- Cell text carries pads, and the cell side of the enforcement is now the
  loader's, not only the executor's. `avm-exec` keeps the assembled image as
  read-only **data** (its safe `memmap2` path has no executable mapping, and
  `PROT_BTI` on a non-executable page enforces nothing), so what it can decide
  is whether the text is *safe to map* `PROT_BTI`. Under `AVM_LFI_BTI=1`
  `load`/`load_with_bti` refuse a cell whose declared entry does not begin
  `bti c`, with `LFI-4002` and the offending symbol named — the alternative is
  a `PROT_BTI` mapping that faults at the first instruction, or a page left
  unmarked while the pads are decoration. A conforming image is reported as
  `LoadedImage::bti`, carried in the rendered image as `"bti": true`, and the
  child spawned by `run_image` receives `AVM_CELL_BTI=1`, which is the
  executor's instruction to set `PROT_BTI` (or ship the ELF
  `GNU_PROPERTY_AARCH64_FEATURE_1_BTI` note) on the mapping it creates.
  Tests: `loader::tests::an_aarch64_cell_with_landing_pads_is_marked_for_bti`,
  `an_unpadded_aarch64_entry_is_refused_under_the_opt_in` and
  `a_non_aarch64_cell_is_neither_refused_nor_marked`.
- **The executor's half is in the tree.** `examples/nix-pkg/exec-image-aarch64.rs`
  maps the loader's image at its recorded base, maps each provider at its own,
  and — when `AVM_CELL_BTI=1` (or the document's `"bti": true`) — maps the text
  `PROT_READ | PROT_EXEC | PROT_BTI`, so the kernel makes every indirect branch
  into the page land on a `bti`. It does not trust the flag: every declared
  symbol's first word must be `bti c` or it exits 3 with `LFI-4002` (mapping
  `PROT_BTI` over an unpadded entry would fault at its first instruction
  instead), and a kernel that refuses `PROT_BTI` fails closed. It reads the
  page's real flags back from `/proc/self/smaps` and prints `bti=on|off`, then
  exits 3 if the flag was requested and the page does not carry `bt`.
  Two things a first draft missed and the measurement caught: AArch64 has no
  coherent I-cache, so freshly written text needs the `dc cvau`/`ic ivau`/
  `dsb ish`/`isb` sequence before the call (SIGILL otherwise — x86 hides
  this), and the executor is compiled with plain `rustc`, so the sequence is
  written out rather than calling libgcc's `__clear_cache`.
  `examples/nix-pkg/bti-exec-selfcheck.sh` runs four cases against real
  AArch64 text (`bti c; movz w0, #42; ret`): enforced (`x0=42`, `bti=on`),
  unclaimed (`bti=off`), the document's own field, and unpadded text refused
  with exit 3. `verify-invariants` runs it on an AArch64 host with `rustc` and
  reports an explained `[gap]` elsewhere, so "the pads are enforced" is an
  observation (the `bt` flag in smaps), not a promise.
- What is still the executor's job: linking a cell that calls runtime helpers
  needs the loader's `--resolve` addresses, and the executor installs no
  arena — a `--lfi-sandbox` cell carries its region as an immediate, so x21 is
  not needed for a self-contained cell; it becomes necessary only for a cell
  compiled once and entered against several per-module regions (L6), which
  the executor does not load today.
- The W5 certificate was re-pinned for the new backend in the same change:
  `mm0/flux1d_certificate.mm0` now records `obj=9d4f9b62… arch=aarch64` (the
  CPS digest is unchanged, `d6141e8a…`, because the OCaml lowering did not
  move), and the citation chain that quotes it was regenerated with the
  artifacts it names — `mm0/isa.mm0` (via `isa-encdec --write`),
  `mm0/clif.mm0` (via `clif2mm0 --write`), `mm0/store_projection.mm0/.mm1` and
  its toy, and the two PC08 fragments. Their *statements* are byte-identical;
  only the pinned digests moved, which is what the gate's citation checks
  exist to make visible.
Blocked:
- SSBS and the `cntvct_el0`/`pmccntr_el0` prohibition have no seam in 0.138:
  an emitted instruction is not expressible through the current CLIF, and the
  CPS name gate is the only timer-side control today.
- `scripts/clif2mm0` and `clif_dump` still need the width/flag checks; the
  object digest certificate (`W5`) stays the drift alarm.
- Static verification: integrate `lfi-verify` (or an equivalent AArch64 object
  checker) on the emitted ELF. Absent tool = `[gap]`, never a pass.
- Gate: `make w9` plus a new `scripts/lfi-object-check` wired into
  `verify-invariants`.

### L5 — LFI register/ABI adaptation (started)
**Decision (2026-12-03): neither A nor B as stated — use Cranelift's own
pinned-register seam.** Measured in cranelift-codegen 0.138, both registers
are already out of reach of the guest without a fork:
- `enable_pinned_reg` removes x21 from the AArch64 machine environment
  (`create_reg_env`), and the value is reached only by the explicit
  `set_pinned_reg`/`get_pinned_reg` instructions.
- x18 is not allocatable in that environment at all (the comment in
  `create_reg_env` reserves it as platform state).
So Option A's fork would duplicate a setting that exists, and Option B's
rewriter would add a correctness surface that has no `lfi-verify` here to check
it. What is genuinely ours to build is the *use* of x21, not its reservation.

Started (this revision):
- `AVM_LFI_PINNED_REG=1` sets `enable_pinned_reg` in `hardened_flags()`.
  That is a **shared** setting: `IsaBuilder::set` rejects it with
  `BadName("enable_pinned_reg")`, so setting it there (the BTI seam) would
  fail the build; the shared builder is where every JIT path's flags are made.
  Asking for it on a non-AArch64 target is refused (`apply_isa_hardening`).
- The verifier makes the seam fail-closed: a CLIF function that reads x21
  without the setting is refused with `GetPinnedReg/SetPinnedReg cannot be
  used without enable_pinned_reg` (`pinned_reg_tests::pinned_reg_read_needs_
  the_reservation` compiles the same body both ways), so the reservation
  cannot silently disappear while the lowering still reads x21.
- `cps_tests::pinned_reg_opt_in_compiles_and_runs` compiles and executes a
  module through the real JIT with the opt-in on; the wiring pin in
  `verify-invariants` keeps the setting inside `hardened_flags()` rather than
  on the ISA builder, where it would be a silent `BadName`.
- **The entry path is wired.** `enter_jit` is the one way into compiled code
  (`ModuleHost::call`, `execute_function{,_1,_2}`); with the opt-in on it calls
  `pinned_entry_call`, an inline-asm trampoline that pushes the host's x21,
  sets x21 to `pinned_reg_entry_base()` (the configured arena base, 0 without
  one), calls through the AArch64 argument registers x0…x3 and restores x21.
  It is a trampoline rather than a save/set/call/restore in Rust because LLVM
  does not know x21 is reserved and may use it as an ordinary register in
  between; `clobber_abi("C")` covers everything the callee may write.
- `cps.rs::sandbox_clamp_addr` takes its base from `get_pinned_reg()` under the
  opt-in, so the base stops being a per-compile immediate: one compiled cell
  serves any arena the host maps. Without the opt-in the immediate form is
  emitted unchanged, so the pinned CPS/obj digests do not move.
  `cps_tests::pinned_reg_entry_installs_the_arena_base` proves both halves end
  to end: a child compiles `__sandbox_load(base+8)` with the opt-in, enters
  through `enter_jit`, and reads the cell — a raw call would clamp against
  whatever x21 last held. `verify-invariants` pins the trampoline, the
  `get_pinned_reg` read and `ModuleHost`'s use of `enter_jit` as wiring.
Remaining:
- `[x21, wN, uxtw]`: CLIF has no base+offset form that pins the base to
  x21, so until a `lfi-verify`-checked pass exists the checked lowering
  keeps the software clamp (subtract, compare, `select_spectre_guard`).
- `svc` is forbidden by the CPS symbol gate (`Cps_audit` deny-list), not by
  an ISA flag: cranelift has no setting that removes the instruction.

### L6 — unfer manifest and host policy (arena and per-module regions done)
Done:
- **The arena.** `cps::install_arena(bytes)` reserves one anonymous mapping
  (`MAP_NORESERVE`, page-rounded) and installs it both as the sandbox region
  the checked lowering clamps against and as the bump allocator behind
  `au_alloc`/`au_calloc`. Every record, union and string/span struct a CPS
  module makes goes through `au_alloc`, so the module's whole heap now lies in
  the region `__sandbox_load`/`__sandbox_store` bound — without that, checked
  memory was not merely unimplemented, an in-bounds-looking malloc pointer was
  *outside* the region and the clamp redirected it to the base.
  - One arena per module. Each hosted compile reserves its own region and
    carries the base with the module (`IrRuntime::Jit { arena_base }`); entry
    (`enter_jit_in`) installs that base in x21 and makes it the active
    allocation arena, so `au_alloc` hands a module addresses inside its own
    region. A second module never shares the first one's heap and never
    receives a smaller region than its manifest asked for.
  - `au_free` is a no-op inside the arena (a bump arena has no free list) and
    still `free`s a system allocation, so the compiler path and the unit tests
    keep their behaviour. `au_calloc` keeps its zeroing contract, which arena
    pages only provide on first touch.
  - Exhaustion aborts with `LFI-6001: arena exhausted (used of total bytes
    used)` rather than returning null: the CPS has no null check after
    `__record_new`, and a half-written record is worse than a stopped process.
- `[limits] arena_bytes` sizes it (absent → `cps::DEFAULT_ARENA_BYTES`, 8 MiB);
  a non-positive or non-integer value is refused, never read as "unlimited" or
  as "absent". The hosted compile installs the arena *before* the CLIF is
  emitted, because the lowering reads the region at emission time.
- `[limits] sandbox` defaults to `true` again, now that the checked form has an
  arena to clamp against; `false` is refused at parse. The demo fixture
  `umbrella/modules/distributed_io/module.cps` is regenerated with
  `--lfi-sandbox` (its `gen_cps.sh` passes the flag and a region description,
  since emission reads the region even when nothing is executed), so the
  hosted demo now runs checked end to end: `tests/distributed_io` asserts the
  capability wrote the expected bytes, which a span clamped out of the region
  could not produce.
- Tests: `tests/arena.rs` (heap routing, one region per module,
  `set_active_arena` switching and refusing an uninstalled base,
  exhaustion as a child process asserting `LFI-6001` + SIGABRT),
  `module::tests::the_manifest_sizes_the_arena`,
  `module::tests::a_hosted_module_cannot_disable_checked_memory`.
- Fuel and the manifest decision are unchanged: `auth.rs` stays the principal
  for `uk_*`/`uz_*`/`rs_*`, and the LFI gate cannot grant what it denies.
Remaining:
- Address-space isolation is L7's `[limits] isolate = "process"` (see §L7), not
  something per-module regions can give alone: the guards make a region's own
  edges unreadable, but every arena normally shares one page table, so a module
  that *computed* a neighbour's base and stayed inside its own clamp would
  reach it. With `isolate = "process"` the entry runs in a forked address space
  whose other arena spans are unmapped; a module compiled without it keeps the
  in-process behaviour and its neighbours' mappings.
- `tests/arena.rs` measures both halves: `the_arena_is_flanked_by_prot_none_guards`
  reads the pages' flags back from `/proc/self/maps` (`---p` outside, `rw-p`
  inside, and the last arena byte still usable), and
  `a_store_outside_the_arena_faults` re-execs itself and requires SIGSEGV for a
  store to either side.
- `[limits] arena_bytes` is enforced at the clamp, which bounds each access;
  the mapping is exactly that size, so the budget is also the region.
- The wall-clock watchdog (SIGKILL of the isolated worker) as the backstop for
  fuel bugs is still L7's: `AVM_FUEL_BUDGET` bounds iterations, not time.
- Optionally an allowlist file in `[limits]`; `modhost` reports the decision
  today through its own manifest output.

### L7 — termux-app isolated worker
Reuse `OpenShellSandboxService`'s pattern (isolated UID, SELinux
`isolated_app`, FD-only IPC), adding:
- a sealed `memfd_create`/`ASHaredMemory` descriptor carrying the verified
  image/arena; no app-data path access in the worker;
- `PROT_NONE` guards, `PROT_READ|PROT_WRITE` → `PROT_READ|PROT_EXEC` W^X
  transition, `PR_SET_SPECULATION_CTRL`, and `sched_setaffinity` where the
  kernel allows it;
- a watchdog thread that kills a worker which outlives its wall-clock budget.
- Tests live in `../termux-app/scripts/` (shell-level, no Android device in CI
  here); the Java service unit is `OpenShellSandboxService`-shaped.

Done (guards half, in this tree): `cps::install_arena` maps
`guard | arena | guard` — the whole span `PROT_NONE`, the middle opened
`PROT_READ|PROT_WRITE` — so the arena's first outside byte on either side is an
unreadable page. `cps::arena_guards` names the two pages, and
`tests/arena.rs` proves the flags from `/proc/self/maps` and the SIGSEGV from a
child process; `scripts/verify-invariants` pins both. This closes the L6 hole
"a computed neighbour address is still readable *within the region's edges*"
for overruns, not for a module that stays inside its own clamp.

Done (address-space half, in this tree — first implementation, now the fallback;
see the exec'd-worker paragraph below for what a hosted module gets): `[limits]
isolate = "process"` makes the entry run in a forked child with its own page
table (`src/isolation.rs`). The arena is installed `MAP_SHARED|MAP_ANONYMOUS`
(`cps::install_shared_arena`), so the module's heap writes are still visible to
the host; the parent collects every *other* arena's guard-inclusive span before
`fork` and the child `munmap`s them, so a running module cannot reach a
neighbour even by computing its base. The bump pointer starts where the
module's last call left it and the child reports the value it reached, which
the parent publishes (`cps::set_arena_used`), so allocation state survives the
boundary. A fault or a `std::process::abort` in the module kills the child, not
the host, and comes back as `LFI-7002`/`LFI-7003` with the child's signal or
exit status; a wall-clock budget (`DEFAULT_ISOLATION_BUDGET`, 30 s) SIGKILLs an
entry that outlives it. `tests/isolation.rs` proves the four properties — a
child write lands in the shared arena, a faulting entry is reported and the
host survives, a sleeping entry is killed at its budget, and a neighbour arena
is unmapped in the child while the host's copy stays intact — and
`tests/module_tests.rs` loads and calls a module with `isolate = "process"`.
`scripts/verify-invariants` pins both. The child takes no lock after `fork`
(`cps::enter_child_no_locks`), because another thread may have held any lock at
that moment.

Done (worker half, in `../termux-app/openshell-android/src/sandbox.rs`): the
daemon creates the arena as a sealed `memfd_create` descriptor
(`F_SEAL_SHRINK|F_SEAL_GROW|F_SEAL_SEAL`, no write seal so the shared mapping
stays possible); `sandbox.enter` re-reads the seals and file size rather than
trusting the frame, refuses an unsealed or mismatched descriptor, maps it
`guard | arena | guard` with `sysconf(_SC_PAGESIZE)` page sizes, and reports the
base, guards, seals, speculation verdicts and pinned CPU. `sandbox.harden`
applies `PR_SET_SPECULATION_CTRL` for store bypass and indirect branch
(`DISABLE_NOEXEC`, then `DISABLE`, reported as `unsupported`/`refused` when the
kernel will not) and pins the worker to the lowest allowed CPU. `WxImage` is
written `PROT_READ|PROT_WRITE` and transitioned to `PROT_READ|PROT_EXEC`, never
both. Every `exec` arms a watchdog thread (`budget_ms`, default 30 s) that
writes `LFI-7001` to the daemon and SIGKILLs the process on overrun; an `exec`
whose watchdog cannot be armed is refused instead of run unbounded.
`tests/sandbox.rs` covers the seals, the guards (`/proc/self/maps` plus a
SIGSEGV child on each side), the W^X flags, the hardening report and the SIGKILL
child; `tests/worker.rs` drives `sandbox.enter` over the real socket with an
`SCM_RIGHTS` descriptor, and `scripts/test-openshell-lfi.sh` runs both.

Wired end to end on the host side: `policy.arena_bytes` (default 8 MiB) is
what the daemon seals, the host-only `sandbox.enter` request creates the sealed
arena, sends it with `SCM_RIGHTS`, and answers with the worker's reply
(`src/daemon.rs`); the worker's reply is routed to the waiting host request the
same way `exec` frames are. `tests/daemon.rs` drives a real worker-shaped peer:
it receives the descriptor, the worker-side constructor accepts the seals and
size, and the host gets the base/bytes back.

On device the host side is wired too: `OpenShellDaemonService` reacts to
`sandbox.ready` by calling `sandbox.enter` on a host connection and logging the
arena layout, and stops the session if the call fails rather than letting it run
without an arena.

Done (exec'd worker half, in this tree): `[limits] isolate = "process"` no
longer forks. `isolation::call_exec` spawns `cps_worker`
(`src/bin/cps_worker.rs`) and passes everything by descriptor — the CPS bytes on
fd 3, the arena memfd on fd 4, the result pipe on fd 5 — so the worker inherits
nothing of the host image: no heap, no JIT, no other module's mapping. The
worker maps the arena at the parent's address, compiles the module's CPS for
itself (`module::run_guest_in_arena`), runs the entry and returns
`(result, used)`, which the parent publishes with `cps::set_arena_used`. Two
properties make the handoff possible and are pinned by tests: a shared arena is
backed by a memfd (`cps::arena_shared_fd`) instead of `MAP_ANONYMOUS`, and it
is reserved in a fixed low region (`SHARED_ARENA_BASE`, 256 MiB slots) rather
than wherever `mmap(NULL)` lands — a fresh process needs the *same* address,
because the clamp's base is baked into the CLIF and guest pointers name
absolute addresses. A worker that cannot map it refuses (`LFI-7004`); a missing
worker refuses (`LFI-7003`); the budget still SIGKILLs (`LFI-7002`).
`tests/isolation.rs` covers the fresh-image run (a value written to the arena
before the call is still there afterwards) and the missing-worker refusal;
`tests/module_tests.rs` now exercises the exec path through a real manifest.
The fork path (`isolation::call`) remains as the lower-level primitive its own
tests use and as the fallback when an arena cannot be placed at a fixed
address; it is no longer what a hosted module gets.

Remaining: an end-to-end run on a device (`scripts/test-openshell-lfi.sh` is
host-only), and staging `cps_worker` beside the root `austral` binary wherever a
hosted module uses `isolate = "process"` (`worker_path` already looks in
`safestos/cranelift/target/release/`).

### L8 — End-to-end acceptance
A module that (a) computes a real workload, (b) attempts a forbidden symbol
and is refused at L1, (c) overruns fuel and is killed at L2/L6, (d) attempts an
out-of-bounds access and stays in its arena at L3, (e) runs as an isolated
worker with a sealed arena at L7. Each failure mode gets its diagnostic code in
the transcript.

---

---

## 2b. Extension: dual-mode IPC, UI boundary and scaling tiers

A second sketch (2026-12-04) proposed a HaikuOS-shaped message layer, a
unified GPU text pipeline and Bevy-scale tiers. Its *shape* is worth adopting;
several of its premises are not true of these trees, and this section keeps the
first and corrects the second. L9's tier and transport are implemented and
tested; L10 is a boundary specification and L11 is a policy with no evidence to
measure on a host in this tree, and both say so where they sit.

| Sketch premise | What these trees have | Adapted decision |
| --- | --- | --- |
| Trusted vs untrusted by **signing key** (`KEY_TRUSTED`/`KEY_UNTRUSTED`) | `src/auth.rs` grants (`ManifestAuthEngine`, UK-4001) per module manifest; `safestos/pkg/avm-manifest` ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md)) already ships Ed25519 manifest/cell signing + mandatory `--allow-signer` allowlists in `australVM` | Keep `[limits] ipc` as a **host-enforced manifest cell** (deployer authority, matching `unfer`). If optional third-party attestation for trust-tier grants is added later (Open Decision 6), reuse `avm-manifest` Ed25519 keys instead of inventing a second signing system. |
| 32-bit LFI window `[x21, x21 + 4 GiB)` | The clamp is 64-bit: `cps::Arena { base, len }`, and `x21` holds a 64-bit base in `enter_jit_in` | Keep 64-bit. A 32-bit window would widen every lowered offset and is not assumed. |
| `lfi-verify` as the verifier | This tree's equivalents are the L1 CPS gate (`lib/Cps_audit.ml`, `Cps_gate`), `cranelift_codegen::verify_function`, and the ISA census | No new verifier name; the ring's index checks are `select_spectre_guard` obligations (L3), stated where they are enforced. |
| `gpui-mobile`, `ratex`, `Slint`, `Bevy` | None of the three repos contains them | L10 specifies the **boundary only** (a module describes, the host draws); the renderer choice belongs to the Android host and is out of scope here. L11's “tiers” are a policy over which modules are resident and how they are scheduled, not an engine import. |
| `ASharedMemory` | L7's sealed `memfd` arena (`cps::arena_shared_fd`, `../termux-app/.../src/sandbox.rs`) | The ring is placed **inside the module's own arena memfd**, so it needs no second mechanism and no second descriptor. |

### L9 — Two IPC modes: the fast ring and the mediated port

The two modes are kept, because they answer different threats: a first-party
module that owns the machine's CPU budget can be trusted with a shared ring; a
community mod cannot. What changes is where the decision lives.

```toml
[limits]
ipc = "port"     # default: every message is copied and mediated by the host
# ipc = "ring"   # opt-in: zero-copy ring in this module's sealed arena
```

**Mode A — ring (`ipc = "ring"`).** The module's arena already is a sealed
memfd shared with the host (L7), so the ring is a reservation inside it: one
control page (`head`, `tail`, slot count, a generation counter) followed by
fixed-size slots. The module's capability is an Austral linear value holding the
control page's `Address[Nat8]` plus its role; linear typing is what makes
duplication or use-after-close a type error in `*.aui`/`*.aum`, the same way
the kernel bindings already work (`examples/kernel/UnferKernel.aui`). The host
does **not** trust `head`/`tail`: each index is bounds-checked through
`select_spectre_guard` before use, an out-of-range index is `LFI-7101`, and the
generation counter refuses a slot written by an earlier run of the same module.
Ring mode is only granted to a module whose manifest asks for it *and* whose
policy permits the tier; a `port`-only host refuses `ipc = "ring"` at load
(`LFI-7102`) rather than degrading silently.

**Mode B — port (`ipc = "port"`).** Copy-on-send, copy-on-receive, no shared
mutable memory at all. The handle is an opaque `Int64` slot in the host's
table; the daemon maps slot → session and refuses a foreign or retired slot
(`LFI-7110`). This is the transport the Android worker already speaks
(`exec`, `sandbox.enter`, `file.open`, `net.request` in
`../termux-app/openshell-android/src/{worker,daemon}.rs`); the addition is the
slot table and a bounded queue per direction, not a new channel.

**Wire format (both modes).** A message is a pointer-free TLV payload: a length
and a tag per field, integers little-endian, no addresses, no `Int64` that the
host will dereference. It lives inside the arena region, so a message cannot
name memory outside it; a payload whose declared length exceeds the remaining
arena is refused before any field is read. Trees (UI descriptions, per-tick
commands) are validated structurally before interpretation: depth and node caps
are host constants, and exceeding either is a refusal, not a truncation.

**Side channels.** Port mode removes the shared-mutable-memory channel
entirely. What remains is timing, and the plan's existing defences apply: no
clocks inside a module (L1/L4), a wall-clock watchdog outside it (L7), and — new
here — the router strips high-resolution send timestamps from messages and
quantizes delivery, so a module cannot use arrival jitter as a clock. Bounded
queues mean a receiver that stops reading applies back-pressure instead of
letting one guest grow the host's memory.

**Fuel per message.** Every dispatch arms a fresh budget
(`cps::set_global_fuel`); a message that exhausts its own budget is a refusal of
that message (`LFI-7120`), not of the instance — unless it does so repeatedly,
which the instance's budget accounts for. The per-entry arming in
`module.rs::call` is the pattern.

Done (tier half, in this tree): `[limits] ipc` is parsed in
`ModuleManifest::from_toml_str` (`ipc_ring`), and the decision is the host's:
`ModuleHost::set_ring_allowed` defaults to `false`, so a manifest asking for a
ring on a port-only host is refused at load with `LFI-7102` and is *not* loaded
at all — never quietly served as a port. A value the loader does not know
(`ipc = "shared"`, `ipc = true`) is a parse error, not the default. The same
rule guards a hot-swap: a replacement may narrow ring → port but not widen
port → ring (`UK-4001 swap rejected`), because widening needs the grant, which
a manifest cannot give itself. `modhost host --allow-ring` is the deployment's
grant; without the flag the default policy is what runs.

Done (transport half, in this tree): `safestos/cranelift/src/ipc.rs` is the one
place a message is framed, and both modes use the same framing. The wire is
`Message`/`Wire`: a `LFIM` header, then fields of tag + kind + declared length +
body, integers little-endian, no addresses and no value the host dereferences.
Every read goes through a length-checked `take`, so a declared length past the
payload is refused before any of it is read (`LFI-7130`); trees are checked
against `MAX_DEPTH` (32) and `MAX_NODES` (4096) while decoding, and the refusal
names the depth. Mode B is `PortTable`: an opaque `i64` handle, one bounded
`VecDeque` per slot, a session check on every operation (a foreign or retired
slot is `LFI-7110`), and a full queue is back-pressure (`LFI-7111`) rather than
an unbounded push. Mode A is `RingLayout` + `ring_init`/`ring_push`/`ring_pop`
over the arena's first pages: a 4 KiB control page (`head`, `tail`, slot count,
slot size, generation) followed by fixed-size slots. The host re-checks the
control page against the layout *it* installed (`LFI-7105`), bounds-checks
every index before it is used (`LFI-7101`), refuses a slot whose declared
length exceeds the slot (`LFI-7103`), and refuses a page from an earlier run
(`LFI-7106`). `ipc::copies()` is the counter gate 1 reads: ring traffic does
not move it, a port send and receive move it twice. This is the transport the
plan's gates were written for.

Done (module side, in this tree): `examples/lfi-ring/Ring.aui` + `Ring.aum` are
the binding that hands a module the control page as a **linear** value. `Ring`
is a record in the `Linear` universe holding the page's `Address[Nat8]` and the
layout the host installed (`slots`, `slotBytes`, `generation`), so a push or a
pop does not have to trust the page to describe itself; `attachRing` is the one
constructor and `detachRing` the one consumer, which makes both failure modes a
compile error rather than a host check. `ringValid` restates the host's two
bounds (`RingLayout::validate`: at least one slot, a slot larger than its 4-byte
length header) so a module can refuse a binding it was handed wrongly.
`examples/lfi-ring/RingDemo.aum` is the receiving module, compiled and run
measured 2026-12-04 (`./austral compile … --entrypoint=Example.RingDemo:main`
exit 0, the binary exit 0). Both directions of the linear rule are measured on
this tree: moving the `detachRing` call after the layout checks and adding a
second `detachRing(ring)` is refused with `The variable `ring` has already been
consumed.`, and an early `return ExitFailure()` above `detachRing` is refused
with `The variable `ring` is not consumed by the time of the return statement.`
(The generic linearity rules those refusals rest on are suite `006-linearity`'s;
this module adds the case where the capability is the host's page.)

Acceptance gates for L9 (each is a test in the tree, and both halves are pinned
by `scripts/verify-invariants` as `LFI: the L9 transport is pointer-free and
bounded (L9)` and `LFI: ring mode is granted by the host, not claimed by the
manifest (L9)`):
1. *A ring message copies nothing.* `tests/ipc.rs::
a_ring_message_copies_nothing_and_a_port_message_copies_twice` sends the same
payload through both modes and requires `ipc::copies()` to stand still for the
ring and move twice for the port. The counter is the evidence, not the claim.
2. *A corrupt index is refused, not followed.* `tests/ipc.rs::
a_corrupt_ring_index_is_refused_and_leaves_the_arena_unchanged` sets `tail` to
64 past eight slots and requires `LFI-7101` with the whole ring region
byte-identical afterwards.
3. *A foreign port slot is refused.* `tests/ipc.rs::
a_foreign_port_slot_is_refused` sends session B's slot on session A's
connection and requires `LFI-7110`, then retires A's slot and requires the same
for the retired handle.
4. *A tree past the caps is refused.* `tests/ipc.rs::
a_tree_past_the_caps_is_refused_naming_its_depth` decodes a hand-built 40-deep
node chain and requires `LFI-7130` naming `depth 33 exceeds the cap of 32`; the
encoder refuses the same tree, so a sender inside this process cannot build
one.
5. *Ring mode is a manifest cell, not a client claim.* `tests/module_tests.rs::
the_ring_tier_is_granted_by_the_host_not_claimed_by_the_manifest` loads
`ipc = "ring"` on a port-only host and requires `LFI-7102`, then grants the
tier with `set_ring_allowed(true)` and requires the load to succeed.
   Gate 5 is the one with a negative control as well: `scripts/w3-drift-controls
   lfi-tier-refusal` inverts `check_ipc_tier`'s condition in a scratch copy of
   `module.rs` (read through `AUSTRALVM_LFI_TIER_SRC`, the same read-only
   relocation the Liquid pin has) and requires the gate to fail that pin while
   the transport pin stays green — measured 2026-12-04, `f73d43b3c`: gate `232
   passed, 13 explained gap(s), 1 failed`.

### L10 — The UI boundary (specified; implementation is the host's)

The sketch's renderer stack does not exist here, and importing it would not be
LFI work. What belongs in this plan is the contract that keeps an untrusted
module away from the renderer:

- a module may **describe** a UI/LaTeX tree, never draw: the tree is a Mode B
  payload, validated against the depth/node caps before anything is batched;
- a trusted (`ipc = "ring"`) module may write pre-positioned instance arrays
  into its own ring — the host reads them as data with the same bounds checks
  as any other ring slot;
- no pointer from the host's compositor, GPU device or glyph atlas is ever
  placed in a module's arena, and the host never follows a pointer it read from
  one.

That is all this plan needs from a UI toolkit, and it is testable without one:
the caps and the "no pointer crosses" rule are the acceptance gates (L9 gates 1
and 4).

### L11 — Scaling tiers (planned; measurable only on a device)

“Tiers” here are a policy over which modules are resident and how they are
scheduled — not an engine import:

| Tier | Resident | IPC | Scheduler |
| --- | --- | --- | --- |
| 0 | none; daemon only | — | event-driven: the daemon wakes on a connection or a message, never on a timer |
| 1 | one module, per-event entries | `port` | one entry per message, fresh fuel, watchdog per dispatch |
| 2 | a module that needs a tick loop | `ring` + `tick_begin`/`tick_end` | fixed step (60/120 Hz), a frame budget per tick; a tick that overruns is killed and the instance is retired, not the host |

Tier 2's `tick_end` returns *commands* (the same pointer-free TLV as L9), never
a closure and never a pointer; the host applies them under its own policy. The
acceptance evidence for tiers is memory and idle CPU on a device, which no host
in this tree can measure — so it is a stated gap until a device run exists, not
a claim.

---

## 2c. Cross-plan compatibility (`PLAN_umbrella_production.md` & `PLAN_avm_pkg.md`)

1. **WASM-analogous Rust+`cap-std` linking through AustralVM (replaces general umbrella compiler):**
   - `cap-std` (`safestos/cranelift/src/capstd_mod.rs`, `--features capstd`,
     `Dir` / host capability handles) defines the Rust capability coupling
     (analogous to WASI file descriptors/handles), while LFI enforces the hard
     sandbox boundary (memory clamp + `PROT_NONE` guards, `x21` pinning,
     `bti c`/`PROT_BTI` + `lfi-verify` machine-code validation, fuel metering,
     and `UK-4001` / Cedar `Call:<symbol>` mediation).
   - Externally compiled Rust+`cap-std` LFI modules are packaged as signed
     `.avm` cells ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md), `avm-manifest` Ed25519
     + Cedar capability table + declared imports/exports), verified at load
     (`lfi-verify` + `avm-exec` `load_with_bti` `LFI-4002` + Cedar `Execute`/
     `Call:<symbol>`), and linked alongside Austral `.avm` cells through
     AustralVM (`avm-exec/src/linker.rs` + `cps_worker` / `LFIM` IPC).
   - Because this covers untrusted/portable Rust without cross-language MIR/ABI
     synthesis, [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md)
     descopes `U32` (`rustc_driver` direct-import oracle), `U31` (async), and
     general untrusted-Cargo/arbitrary-cdylib umbrella sandboxing; `umbrella_worker`
     + `cap-std` remains scoped to the existing `trusted-native` adapter path.
2. **Worker and OS isolation boundaries (distinct roles):**
   - `safestos/cranelift/src/bin/cps_worker.rs` (L7) + `ipc.rs` (`LFIM` port/ring)
     host **untrusted Austral CPS cells and LFI-sandboxed Rust+`cap-std` cells**
     in an fd-only fresh `exec` with fixed-base sealed arena memfd
     (`SHARED_ARENA_BASE`), no arbitrary unverified `dlopen` cdylib loading, and
     Android `OpenShellSandboxService` hosting.
   - `umbrella/src/bin/umbrella_worker.rs` (`PLAN_umbrella_production.md` `U23`,
     `AWKR` IPC) stays focused on **existing `trusted-native` host adapters**
     (`--project`, `--provider`, `--adapter`, `cap-std`/`rs_cap_*`) one
     generation per process. Note its 4 GiB virtual JIT window reservation
     (`U23` step 20 `RLIMIT_AS`) vs LFI L6/L7's bounded fixed-base arena (default
     8 MiB + `PROT_NONE` guards).
   - `safestos/pkg/avm-exec/src/runner.rs` (`PLAN_avm_pkg.md`) provides
     zero-`unsafe` `unshare(1)` + probed `pivot_root` + Cedar `EPERM` + `memfd`
     (`--image /dev/fd/<n>`) for hermetic package derivations and `.avm` cell
     execution; `safestos/cranelift/src/sandbox.rs` and
     [`docs/spectrum_plan.md`](docs/spectrum_plan.md) VMs remain available as
     optional OS/hypervisor defense-in-depth (`U26`).
3. **Umbrella front-end & `cache.rs` key contract:** `umbrella/src/frontend.rs`
   presently invokes `compile --use-cps-jit --emit-cps-only --emit-cps-bundle
   --target-type=tc` (+ `--liquid-required`) and `umbrella/src/cache.rs`
   (`SCHEMA = "umbrella.frontend-cache/1"`) hashes only those inputs. Before any
   LFI-hardened profile runs through Umbrella (`U25`/`U26`), `frontend.rs` must
   explicitly thread `--lfi-sandbox` and scrub ambient `AVM_LFI_*` env vars when
   unrequested (matching `--liquid-required`), and `cache.rs` must bump
   `SCHEMA` and hash `--lfi-sandbox`, `AVM_LFI_ALLOW`/`DENY`, `AVM_LFI_BTI`,
   `AVM_LFI_PINNED_REG`, and `AVM_FUEL_BUDGET` so sandboxed and unsandboxed CPS
   artifacts never collide in cache.
4. **Memory-model boundary with host `cap-std` & adapter handles (`avm-adapter-rt`):**
   Under L6, `au_alloc`/`au_calloc` bump-allocate in `[arena_base, arena_base + arena_len)`
   with **`au_free` as a no-op** (`LFI-6001` on exhaustion). Host `cap-std`
   handles and Umbrella's existing `trusted-native` wrappers (`U10b`–`U15`)
   allocate on the host Rust heap (`HandleRegistry<T>`, `cap-std` `Dir`,
   checked-union `Box<[u64; 2]>` freed via `<symbol>__free`, owned `String`).
   The two allocators are strictly disjoint: LFI-sandboxed cells (Austral or
   Rust+`cap-std`) access host `cap-std` resources only via opaque integer
   handles and length-checked copies / `LFIM` TLV messages, verifying guest
   `(ptr, len)` spans lie inside `[arena_base, arena_base + arena_len)` rather
   than passing raw host pointers into `__sandbox_load`.
5. **`avm-pkg` BTI & signing seams:** L4 BTI admission is already live in
   `safestos/pkg/avm-exec/src/loader.rs` (`load_with_bti`, `LoadError::Bti`,
   `LFI-4002`, `AVM_CELL_BTI=1`) and `examples/nix-pkg/exec-image-aarch64.rs`
   (`bti-exec-selfcheck.sh`). `safestos/pkg/avm-manifest` Ed25519 + `--allow-signer`
   is the repo's single cryptographic signing layer for manifests and `.avm` cells
   ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) §10).
6. **Cranelift 0.138 & lockfile hygiene:** L4's Cranelift 0.138 bump requires
   keeping `umbrella/Cargo.lock` and `fuzz/Cargo.lock` synchronized (`scripts/check-lockfiles`,
   wired into `scripts/verify-invariants` in Umbrella `U25`); `safestos/pkg`
   stays independent of Cranelift by calling `cps2cell` out-of-process.

---

## 3. Threat model and non-goals

- **In scope:** capability escalation through host symbols, unbounded CPU,
  out-of-arena memory access, speculative bounds-bypass on committed loads,
  branch-target injection, Android app-data exposure, one guest stalling the
  host.
- **Partially addressed:** cross-core cache/bus timing. OS isolation (L7) and
  quantized trampolines raise cost; they do not prove absence. No claim is made
  that Prime+Probe is eliminated on shared hardware.
- **Out of scope:** a compromised kernel/hypervisor, a malicious host-deployed
  `uk_*` implementation, and compiler-backend miscompilation that also passes
  the Cranelift verifier, the ISA census and `lfi-verify`.

## 4. Command reference

```bash
# OCaml build and the new gate
nix develop "git+file://$PWD#ocaml" -c dune build lib/ bin/ test/
nix develop "git+file://$PWD#ocaml" -c ./_build/default/test/CpsAuditTest.exe

# Why3: prove and re-extract the gate (byte-identity is a gate)
why3 prove -P alt-ergo lib/why3_plugin/cps_gate.mlw
why3 extract -D lib/why3_plugin/unfer_ocaml.drv \
  lib/why3_plugin/cps_gate.mlw -o lib/Cps_gate.ml

# Bridge (L2+)
cargo test --manifest-path safestos/cranelift/Cargo.toml \
  --no-default-features --features unfer-kernel
nix-shell -p python3 --run "bash scripts/verify-invariants"
```

## 5. Open decisions

1. L3: **answered** — `--lfi-sandbox` is now an explicit compiler CLI flag and
   `[limits] sandbox = true` is mandatory on hosted compiles (L3). Remaining
   Umbrella integration seam: threading `--lfi-sandbox` explicitly through
   `umbrella/src/frontend.rs` and keying LFI flags in `umbrella/src/cache.rs`
   (§2c).
2. L5: **answered & implemented** — `enable_pinned_reg` (`x21`) plus `x18`
   exclusion on Cranelift 0.138, `enter_jit` / `pinned_entry_call`, and
   `sandbox_clamp_addr` reading `get_pinned_reg()` are landed in L5. Only
   `lfi-verify` / `scripts/lfi-object-check` verification remains in L4/L5.
3. L2: fuel units. The implementation counts **loop back edges and self-tail
   restarts**, so runtime is proportional to iterations, not instructions.
   Confirm that is the intended accounting before shipping a default budget.
4. L6: **answered** — per module. Each hosted compile reserves its own region
   from `[limits] arena_bytes` and carries the base with the module; a
   per-instance split would need the region inside the instance's own address
   space, which is L7's isolated worker.
5. L7: **answered** — `isolate = "process"` now means an exec'd worker, not a
   fork. The fork path stays as the primitive and as the fallback for an arena
   that cannot be placed at a fixed address; should it be deleted once the
   fixed-base reservation is the only path?
6. L9: does the trust tier stay a manifest cell (`[limits] ipc`, host-enforced),
   or does it need a third-party Ed25519 signature check reusing
   `safestos/pkg/avm-manifest` + `--allow-signer` (`PLAN_avm_pkg.md`)? A
   signature lets a *third party* vouch for a module; a manifest cell only lets
   the deployer. The current design keeps `[limits] ipc` as deployer authority
   (matching `unfer`'s grant model) and avoids introducing any second signing
   system if third-party attestation is added later.
7. L9: ring mode for first-party modules from the start, or port-only until the
   ring has a control in `scripts/w3-drift-controls` (a rule with no negative
   control is not yet a rule here)? **Answered for the transport and the
   grant.** The transport's five gates are `tests/ipc.rs` tests pinned by two
   gate checks, and the grant has its control: `scripts/w3-drift-controls
   lfi-tier-refusal` inverts the refusal condition in a scratch `module.rs` and
   requires the gate to fail the ring-grant pin, and the module side exists too
   (`examples/lfi-ring`: `Ring.aui`/`Ring.aum` carry the control page's
   `Address[Nat8]` as a linear value, with both refusal directions measured).
   The default still stays port-only for manifests that do not ask ("granted",
   never "assumed": a manifest cannot widen its own tier and a swap may not
   widen it either); what is still missing is a host entry that *hands* the
   page over — `attachRing` is the module's half of that ABI, not the host's.
