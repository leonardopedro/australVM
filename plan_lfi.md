# LFI Execution Plan — AustralVM + unfer + termux-app

**Status:** adapted from the original architecture sketch on 2026-12-02.
**Executed:** L1 (the verified CPS admission gate), L2 (fuel metering, the
manifest budget, and the shared tail-call budget), and L3 (checked
`__sandbox_load`/`__sandbox_store`, `select_spectre_guard`, front-end emission).
**Next executable stage:** L7's worker half (sealed arena descriptor, W^X,
speculation control, watchdog). L5's ABI decision is answered and its entry path
is wired (`enter_jit_in` installs the arena base in x21, the sandbox clamp reads
it), L6 gives each module its own region, and L7's guards half is in: every
arena is mapped `guard | arena | guard` with `PROT_NONE` edges.
**Repositories in scope:** `australVM` (this tree), `../unfer` (probability
kernel + grants), `../termux-app` (Android host shell).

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
| "Reserve x21/x18 and emit `[x21, wN, uxtw]`." | The bridge uses crates.io `cranelift 0.138`; no register pinning, no LFI addressing, no `lfi-verify`. | L3/L5 decide between a vendored Cranelift fork and a post-codegen rewrite. Neither is silently assumed. |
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
- What per-module regions plus guards still do not give: address-space
  isolation. Each arena is mapped `guard | arena | guard` created `PROT_NONE`
  and opened with `PROT_READ|PROT_WRITE` only in the middle
  (`cps::install_arena`, `cps::arena_guards`), so a store one byte outside the
  region faults and the region's own bounds are unreadable — but the regions
  themselves share one address space and one page table, so a module that
  *computed* a neighbour's arena base and stayed inside its own clamp would
  still reach it. A separate address space is L7's isolated process; the guards
  are the in-process part of that boundary, not a substitute for it.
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
Remaining: the worker half — sealed FD handoff, the W^X transition for any
loaded text, `PR_SET_SPECULATION_CTRL`, affinity, the watchdog, and the
`../termux-app` service/test wiring. `../termux-app/openshell-android/` is an
untracked work-in-progress tree, so nothing here was written into it.

### L8 — End-to-end acceptance
A module that (a) computes a real workload, (b) attempts a forbidden symbol
and is refused at L1, (c) overruns fuel and is killed at L2/L6, (d) attempts an
out-of-bounds access and stays in its arena at L3, (e) runs as an isolated
worker with a sealed arena at L7. Each failure mode gets its diagnostic code in
the transcript.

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

1. L3: the front end now emits `__sandbox_*` under `AVM_LFI_SANDBOX=1`.
   Should that switch become a manifest/CLI input (and therefore mandatory for
   hosted modules) rather than an environment variable?
2. L5: **answered** — neither. The pinned register (x21) plus Cranelift's
   existing x18 exclusion is the seam; what remains is host setup and using
   `get_pinned_reg` as the base (see L5).
3. L2: fuel units. The implementation counts **loop back edges and self-tail
   restarts**, so runtime is proportional to iterations, not instructions.
   Confirm that is the intended accounting before shipping a default budget.
4. L6: **answered** — per module. Each hosted compile reserves its own region
   from `[limits] arena_bytes` and carries the base with the module; a
   per-instance split would need the region inside the instance's own address
   space, which is L7's isolated worker.
