# LFI Execution Plan — AustralVM + unfer + termux-app

**Status:** adapted from the original architecture sketch on 2026-12-02, from
the dual-mode-IPC / reactive-UI / scaling sketch on 2026-12-04 (§L9–L11), from
the retained-tree UI sketch on 2026-12-05 (§L10 rewritten as a contract), from
the **SpectrumOS-style GPU-sharing sketch on 2026-12-05** (§L12 added: a module
submits a validated batch through the existing `rs_gpu_*` surface, never a
device), and reconciled with
[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md),
[`PLAN_avm_pkg.md`](PLAN_avm_pkg.md),
[`PLAN_gpu_kernels.md`](PLAN_gpu_kernels.md),
[`PLAN_egison.md`](PLAN_egison.md), [`extended.md`](extended.md), and
[`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md)
(reconciled 2026-12-19 in §2c).
- **Owner scope alignment (2026-12-04, reconciled with `scripts/capstd-probe` 2026-12-08):**
  LFI is the execution and sandboxing substrate not only for untrusted Austral
  CPS modules, but also for **untrusted Rust guest cells linked through
  AustralVM (analogous to WASM/WASI)**:
  - **`cap-std` lives on the host side** (`safestos/cranelift/src/capstd_mod.rs`,
    `--features capstd`, `InstanceCaps`, and `trusted-native` Rust providers),
    since `scripts/capstd-probe` measured that statically linking `cap-std 3.4.6`
    yields a 24.7 MiB `ET_REL` with 178 undefined libc symbols, 18 TLS symbols,
    1,572 GOT relocs, 971 writable sections, and `std` syscalls refused by
    `verify_cell`.
  - **Untrusted LFI Rust guest cells** compile without libc/`std` staticlib
    (`no_std` flat `ET_REL` + `.rodata`/`.data.rel.ro` → `avce-from-object` →
    signed `.avm` **v3** cells with `data_start`), are verified on `0..data_start`
    by `lfi-verify` (`LFI-4003`) + `load_with_bti` (`LFI-4002`) + Cedar
    `Execute`/`Call:<symbol>`, and execute in `cps_worker --image` calling host
    `cap-std` capability verbs (`au_cap_read`, etc., measured on `aarch64` &
    `x86_64` CI), alongside [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) §12 for pure
    Rust compute translation. This replaces the need for a general umbrella
    compiler or direct-import MIR oracle (`PLAN_umbrella_production.md` `U32` descoped).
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
    `enter_jit_in` + `sandbox_clamp_addr` via `get_pinned_reg()`), plus the
    checked address audit `audit_sandbox_addresses` (`LFI-5001`) every checked
    compile runs before `define_function`.
  - **L4 (verification):** `lfi-verify` (`avm_exec::verify::verify_cell`, called
    by `load_with_bti` before `link_cells`, `LFI-4003`), its binary
    (`avm-exec/src/bin/lfi-verify.rs`, `--selftest`), and
    `scripts/lfi-object-check` wired into `verify-invariants`.
  - **L6 / L7:** per-module `PROT_NONE`-guarded bump arena (`guard | arena | guard`,
    `[limits] arena_bytes`, `LFI-6001`), `[limits] allowlist` host policy over the
    kernel grants (`LFI-6002`), exec'd worker `safestos/cranelift/src/bin/cps_worker.rs`
    (`isolation::call_exec`, fd 3 CPS, fd 4 fixed-base sealed memfd arena, fd 5
    result pipe, `LFI-7001`..`LFI-7004`), and `../termux-app` worker hardening
    (W^X, `PR_SET_SPECULATION_CTRL`, affinity, watchdog).
  - **L10 stages A–B:** the host side of the UI boundary (`safestos/cranelift/src/ui.rs`:
    a closed `Kind` vocabulary, `set` tokens resolved against a host `Policy`
    *after* the module's rules, `mount` → the ordered `Mounted` list a backend
    consumes, and `Patch` restricted to node ids the mount issued), plus the
    stage B frame (`describe_message`/`patch_message`, one `ipc::Message` field)
    and its two sinks — `mount_from_ring`/`patch_from_ring` through the page
    `ModuleHost::hand_ring_page` hands out (`ModuleHost::mount_ui`/`patch_ui`)
    and `mount_from_port`/`patch_from_port`. `tests/ui.rs` (11 tests), the gate
    pins `LFI: the UI boundary is a table, not a callback (L10)` and `LFI: the
    mount boundary is the last writer, in walk's order (L10)`, and the negative
    control `scripts/w3-drift-controls l10-mount-order`. Stage C (the renderer)
    is not built. The Austral-side encoder **is** (2026-12-07):
    `examples/lfi-ring/Ring.aum`'s `pushDescribe`/`pushPatch` write the same
    `UI_TAG_DESCRIBE`/`UI_TAG_PATCH` frames into the ring page, and
    `RingFrameDemo.aum` (suite `034-lfi-ring/003-push-a-tree`) pushes and
    decodes its own frame at run time.
  - **L12 stage A:** host-side admission of a module's GPU batch
    (`safestos/gpu/src/batch.rs`: one `Message` field, `GPU_TAG_BATCH`, an
    artifact digest that must name a bundle `Artifacts::admit` validated through
    `validate_wgsl`/`wrapper::audit`, input words with explicit lengths, and a
    dispatch shape; refusals `LFI-7150`–`LFI-7154`), with
    `safestos/gpu/tests/batch.rs` (9 tests) deciding every one of them on a CPU
    host, the gate pin `LFI: a GPU batch's digest is validated before the host
    trusts it (L12)` (the `validate_wgsl` line above the `by_digest.insert`
    line), and the negative control
    `scripts/w3-drift-controls l12-admission-order`. It admits and returns an
    `AdmittedBatch`; it submits
    nothing. Stage B (executed) adds the per-batch budgets, the host-granted
    `[limits] gpu` tier and the ring/port transport glue.
  - **L9:** host-granted tier (`[limits] ipc`, `LFI-7102`), pointer-free `LFIM`
    transport (`safestos/cranelift/src/ipc.rs`: `PortTable`, `RingLayout`,
    `MAX_DEPTH=32`, `MAX_NODES=4096`), the module-side linear binding
    (`examples/lfi-ring/Ring.aui`/`.aum` + `RingDemo.aum`), and the tier's
    negative control (`scripts/w3-drift-controls lfi-tier-refusal`).
- **Still open as of 2026-12-19 (with hard stop rules):**
  - **L4 (`CLOSED / FROZEN` for exotic ARMv8.5–v9.4 extensions at 211 selftest
    cases, 2026-12-19):** Baseline AArch64 emitted by Cranelift 0.138 and
    `no_std` Rust `.avm` v3 cells is fully covered (`compared=208,
    mismatched=0`, all 4 real cells clean). **HARD STOP RULE:** Do NOT add
    further one-opcode-per-commit decoders for exotic ARMv8.5–v9.4 extensions
    (SME/SME2/ZT0/SVE/MTE/MOPs/CSSC/CPA/LSUI/etc.) to `verify.rs`. Reopen L4
    decoding ONLY if a real emitted `.avm` cell fails `lfi-verify` or a
    concrete baseline-AArch64 soundness bug is found.
  - **L7 / U26:** Full host `cap-std` verb table (`au_cap_read`,
    `au_cap_write`, `au_cap_list`, `au_cap_stat`, `au_cap_delete`,
    `au_cap_rename`, `au_cap_net_*` + optional mTLS client identity flags
    `--cap-net-client-cert`/`--cap-net-client-key`) and the opt-in
    `cps_worker --os-sandbox` OS profile **landed 2026-12-18/19**; the optional
    VM/hypervisor wrapping **extension point** (`cps_worker --vm-sandbox
    WRAPPER`, `AUSTRALVM_CPS_WORKER_VM_WRAPPER`, `LFI-7007` on a missing
    wrapper, `sandbox=vm`) landed 2026-12-19 and `umbrella_worker --vm-sandbox
    WRAPPER` landed 2026-12-20 for the trusted-native worker — no VMM launcher
    ships in this tree (no KVM/guest image here), so a real VM launch stays a
    host input and an explained gap; on-device Android `cps_worker` / termux-app run on
    hardware remains hardware-blocked.
  - **L10 / L11 / L12:** L10 stage C Android renderer (host repo), L11 on-device
    scaling measurements (hardware-blocked), L12 C.3(3) vendor-triggered GPU
    device loss (hardware-blocked). Do NOT synthesize CPU-only L4 opcode
    commits while device stages are paused.
- **Chronological milestone log (historical "Next executable stages" delivered 2026-12-05..2026-12-14):**
  - **L4 (elevated priority, executed 2026-12-05):** `lfi-verify` /
    `scripts/lfi-object-check` load-time verification (the WASM-validation
    equivalent for externally compiled Rust+`cap-std` LFI `.avm` cells linked
    through AustralVM): `avm_exec::verify::verify_cell`
    (`safestos/pkg/avm-exec/src/verify.rs`) runs inside `load_with_bti` before
    linking, refusing `LFI-4003`, with the binary command and the script above.
  - **L4 (helper reachability built 2026-12-07):** the scan covers the whole
    text section rather than each symdef's range, and the loader admits every
    linked provider through it before `link_cells`, so a helper cannot carry a
    syscall into a clean owner (`verify.rs`
    `a_supervisor_call_outside_every_body_is_still_refused`, `loader.rs`
    `a_provider_with_a_supervisor_call_is_refused_before_linking`).
  - **L4 (independent decode built 2026-12-07):** the word mask no longer stands
    alone. `lfi-verify --emit-fixtures DIR` writes the selftest's cells and each
    cell's text section, and `scripts/lfi-aarch64-crosscheck` disassembles those
    bytes with GNU `objdump` and requires its forbidden/clean verdict to equal
    the scan's on every fixture that reaches property 4 (7 compared: 4 clean, 3
    forbidden as of that build; the 2026-12-09 block below re-counts them),
    skipping the cells refused before the scan and the x86 fixture.
    It then blinds its own disassembler and requires the comparison to catch
    the `svc` fixture, so a comparison that could not fail is red. Gate:
    `LFI: an independent AArch64 disassembly agrees with the scan (L4)`; no
    objdump is an explained `[gap]`.
  - **L4 (real cells measured 2026-12-07):** the crosscheck no longer reads only
    synthesized words. `lfi-verify --dump-text <cell>` writes a `.avm` cell's
    text section to stdout, and `scripts/lfi-aarch64-crosscheck [cell.avm …]`
    runs that over the paths it is given, else every `*.avm` in the tree, and
    when the tree holds none it builds one from `examples/lfi-ring` through the
    tree's own `austral` → `cps2cell` → `avm-pkg build` (all three overridable
    with `LFI_AUSTRAL`/`LFI_CPS2CELL`/`LFI_AVM_PKG`). A real cell's scan verdict
    and objdump reading must agree exactly as a fixture's do; measured here, the
    built `Ring` cell (32 functions, 9 imports, 94 relocations) is `clean` on
    both sides. A host without that toolchain prints that it is fixture-only and
    does not fail, because the toolchain is a shell input, not an artifact.
  - **L4 (branch destinations built 2026-12-07):** the cross-mapping branch is
    no longer open. `verify.rs`'s property 5 decodes every direct branch
    immediate — `b`/`bl` (imm26), `b.cond`, `cbz`/`cbnz` (imm19),
    `tbz`/`tbnz` (imm14) and compare-and-branch (`cb*`/`cbb*`/`cbh*`, imm9) —
    and refuses one whose target is outside this cell's
    text (`LFI-4003`, “a direct branch may not leave the cell”). A cross-cell
    call is the linker's `Arm64Call` relocation, whose word holds a zero
    immediate before linking, so the check does not block it. The selftest adds
    two admissions (a branch into the padding, a branch within the body) and two
    refusals (past and before the section), and the crosscheck now reads each
    decoded branch's printed target and requires its inside/outside verdict to
    equal the scan's (11 compared: 6 clean, 3 forbidden, 2 leaving as of that
    build; 13 in the 2026-12-09 block below).
  - **L4 (system group is an allowlist, 2026-12-09):** property 4 named two
    classes of a six-class space — the `0xD530` `mrs` and `0xD510` `msr`
    prefixes — and admitted the rest, so `at s1e1r, x0` (`0xd5087800`) and
    `tlbi vmalle1` (`0xd508871f`), both assembled with `aarch64-linux-gnu-as`
    and read back with `objdump` for this check, passed the scan. It is now an
    **allowlist** over the whole `0xD5` group: a word may be a hint
    (`0xD5032…`, the `bti` landing pads and `paciasp`/`autiasp` included), a
    barrier (`0xD5033…`), an `msr`-immediate PSTATE write (`0xD5034…`) or
    `dc`/`ic` maintenance (`0xD50B7…`); every other `0xD5` word is refused with
    its encoding named, and `mrs`/`msr` keep their own message because a clock
    read is the side channel the tier forbids. Measured the same day:
    `verify.rs::a_system_instruction_outside_the_allowed_classes_is_refused`
    decides `at`/`tlbi`/`ic iallu` (three refusals), the barriers test decides
    nine allowed words across the four classes (hints, barriers, `daifset`,
    `dc cvau`/`ic ivau`), and `lfi-verify --selftest` held **16 cases (5
    admitted, 11 refused)** at that build, with two new fixtures (`at-in-text`,
    `tlbi-in-text`).
    `scripts/lfi-aarch64-crosscheck` reads the same classes from objdump — `at`,
    `sys`, `sysl`, `tlbi` are forbidden, `ic ivau` is allowed and `ic iallu` is
    not — and reports `compared=13 clean=6 forbidden=5 leaves=2` plus the one
    real `Ring` cell, clean on both sides. Negative control measured in place:
    with the allowlist's condition replaced by `if false` the new test fails
    (the file restored from a copy, digest re-checked), so the refusal is the
    class check rather than the pass.
  - **L4 (branch-register group is an allowlist, 2026-12-09):** the `0xD6`
    group (`0xD6…`/`0xD7…`, class bits `1101011`) was the last place a word
    named control flow without being looked at: `eret` (`0xd69f03e0`) and
    `drps` (`0xd6bf03e0`), both UNDEFINED at EL0, sat in a scan that refuses
    `at`/`tlbi` for exactly that reason, so the two halves of "no supervisor
    instruction" disagreed with each other. It is now an allowlist: `br`,
    `blr` and `ret` are the forms a cell carries (`Rn` = 31 is UNDEFINED for
    all three and is refused), `eret`/`drps` are refused **by name**, and any
    other word in the class is refused with its encoding. Measured the same
    day: `verify.rs::the_branch_register_group_admits_only_calls_and_returns`
    admits `br x0`/`blr x16`/`ret` and refuses `eret`/`drps` by name;
    `lfi-verify --selftest` now holds **24 cases (7 admitted, 17 refused)**
    with eight new fixtures (`indirect-branch-calls`, `eret-in-text`,
    `drps-in-text`, the two below for the register bound, and the three below
    for the copy pass), and
    `scripts/lfi-aarch64-crosscheck` classifies them on its own
    (`compared=21 clean=8 forbidden=11 leaves=2`, plus the real
    `examples/lfi-ring` cell still clean, so neither refusal hits emitted
    text). Negative control measured in place: with the class condition
    replaced by `if false` the new test fails (the file restored from a copy,
    digest re-checked).
  - **L4 (indirect branches bounded by register, 2026-12-09):** `br`, `blr` and
    `ret` name no address, so the scan cannot read their target — but the
    contents of two registers *are* defined by this tree, and a branch through
    either is refused **by name**: `x21`, where L5's pinned register holds the
    sandbox base at entry (`enter_jit_in`, `run_guest_in_arena`), so the target
    is a non-executable arena mapping; and `x18`, the platform register the
    JIT's register environment reserves and no lowering writes. Every other
    register stays admitted (`blr x16` is what a veneer reads), so the check is
    a named bound rather than a ban on the class. Measured the same day:
    `verify.rs::an_indirect_branch_through_a_nameable_register_is_refused`
    refuses `br`/`blr`/`ret x21` and `br`/`blr x18` with the form and the
    register in the message, and still admits `br x0`/`blr x16`/`ret`; the two
    fixtures (`branch-through-arena-base`, `branch-through-platform-register`)
    are refused by `--selftest`, and the crosscheck's own disassembler calls
    `br`/`blr`/`ret` through `x18`/`x21` forbidden and still agrees with the
    scan on every comparable fixture. Negative control measured in place: with
    `x21`'s arm renumbered to a register the check never sees, the new test
    fails (the file restored from a copy, digest `f35892d3…` re-checked). This
    bounds the *spelling*; the copy pass below carries the bound to the value
    through the control-flow graph, and “Not claimed” under L4 states where it
    stops.
  - **L4 (indirect branches follow register copies, 2026-12-09; the copies
    cross branch targets since 2026-12-10):** the bound above read only the
    number the branch word names, so `mov x9, x21; br x9` was admitted.
    `verify.rs::forbid_supervisor_calls` first kept a block-local provenance
    table; it now runs a forward **must-analysis over the control-flow graph**
    built from the text. One node per decoded word: a conditional branch has
    its target and its fall-through, an unconditional `b` only its target, `bl`
    leaves for its callee and every call carries its fall-through, every `ret`
    sends its state to every call fall-through through a fact-preserving join,
    indirect `br`/`blr`/`ret` carry the caller's facts to every landing pad
    except their own function entry (which would loop), and every entry is
    seeded with the empty state. A call, a branch or fall-through entering an entry, and an
    indirect transfer, keep the caller's facts instead of intersecting them
    with that empty seed. `transfer` applies one word to the state entering
    it — a
    decoded `mov Xd, Xm` (`effect`'s `Copy`) sets `state[dst]`, a decoded write
    (`Writes`) clears it, a word the pass does not decode (a load, a store, an
    unlisted form) clears the whole state — and `merge` keeps only the entries
    every predecessor agrees on, so a join is an intersection and never a guess
    about which arm ran. A `br`/`blr`/`ret` through a register whose origin is
    `x18` or `x21` is refused with the copy's offset and the origin's reason,
    wherever in the graph the copy was made.
    Measured 2026-12-09–10:
    `verify.rs::an_indirect_branch_through_a_copied_register_is_refused`
    refuses `mov x5, x21; br x5`, `mov x6, x18; blr x6` and the two-step
    `mov x5, x21; mov x7, x5; ret x7`;
    `a_copy_chain_survives_a_branch_target` refuses `mov x5, x21; b +4; br x5`
    (the copy crosses the target) and still admits
    `mov x5, x21; cbz x0, +8; mov x5, x0; br x5` (the arms disagree at the
    join, so nothing is proven); and `a_copy_chain_ends_at_an_undecoded_word`
    pins the remaining stop (`ldr x5, [x0]`), so that admission is a stated
    limit rather than an accident. `--selftest` holds **26 cases (8 admitted,
    18 refused)** with five copy fixtures (the three straight-line ones above,
    `branch-through-copied-arena-base-after-a-branch` refused, and
    `branch-through-a-copy-on-one-path-only` admitted), and
    `scripts/lfi-aarch64-crosscheck`'s disassembler follows the same chain
    across branch words — **compared=23 clean=9 forbidden=12 leaves=2** — and
    the real `examples/lfi-ring` cell is still clean, so the pass does not
    refuse text this tree emits. `cargo test -p avm-exec --lib` **97 passed**.
    Negative controls measured in place: with the `x21` copy origin renumbered
    the copy test fails, and with the `b`/`bl` edge dropped the dataflow test
    fails (the file restored from a copy each time, digest re-checked).
    `scripts/l4-copy-drift-control` measures the same weakening through **the
    gate**: it makes `transfer` clear the state on entry to every word,
    rebuilds `lfi-verify`, and requires the whole gate to exit non-zero with
    `[FAIL] LFI: an independent AArch64 disassembly agrees with the scan (L4)`
    while the shape pin and the loader's L4 line stay `[pass]`; it then
    restores the source bytes and the binary, checks the digest, and re-runs
    the crosscheck green (measured 2026-12-10: exit 0 for the control, the
    gate refused, the restored crosscheck held). Its wiring — the script at
    the path above, the `state = [None; 32]; // l4-copy-control` anchor and the
    expected `[FAIL]` line — is pinned by
    `LFI: the loader admits a .avm cell through lfi-verify before relocating it
    (L4)`, so a rename of the pass or of the verdict fails the gate rather than
    silently orphaning the control.
  - **L4 (the crosscheck reads the graph, union join; 2026-12-26):** the join
    above is a **union**: `merge` keeps a register's provenance when *either*
    arm carries it and unions the `sp`-relative slots, so `mov x5, x21; cbz x0,
    +8; mov x5, x0; br x5` is now **refused** (the arm that still holds `x21`
    reaches the branch) where the 2026-12-09 record admitted it, and
    `branch-through-a-copy-after-an-sme2-multi-vector-store-keeps-the-spill`
    refuses because the transfer treats that store as writing no general
    register and keeping the slot. `scripts/lfi-aarch64-crosscheck` still read
    the listing once, so it disagreed on exactly those two fixtures
    (`mismatched=2`). Its awk model now runs the same shape: it parses the
    words, builds edges (`b` only its target, a conditional branch both
    arms, `br`/`blr`/`ret` none), seeds the entry empty, and reprocesses a word
    from the union of its predecessors' outputs until they stop changing; the
    SME2/SVE multi-vector stores (`st1d {z0.d-z3.d}, pn8, [x0]`, `stnt1*`) no
    longer drop the tracked slots, because the scan keeps a slot fact for every
    store whose base offset it does not know. Measured with
    `nix shell nixpkgs#pkgsCross.aarch64-multiplatform.buildPackages.binutils`:
    `LFI_OBJDUMP=…-aarch64-unknown-linux-gnu-objdump bash
    scripts/lfi-aarch64-crosscheck` → **compared=208 clean=56 forbidden=146
    leaves=6 skipped=3 mismatched=0**, exit 0, the blinded checker caught on
    152 fixtures. No real AArch64 cell was measured in this run: with no
    `*.avm` in the tree the script builds one from `examples/lfi-ring`, and
    this host's `austral`/`cps2cell` emit x86_64 unless a target triple is
    given, so that cell is reported `skipped`, not compared. The whole gate
    re-run the same day in `nix develop "git+file://$PWD#ocaml"` (with
    `LFI_OBJDUMP` set to that objdump) reports **315 passed, 25 explained
    gap(s), 4 failed**: the L2 fuel row, the L4 loader row and the L4
    crosscheck row all `[pass]`. The four reds are outside LFI: EX7b (the
    checked-in `_build` `.cmi` was compiled by another OCaml version), the CI
    selftest mutation control (`census/plain` is already red), U25
    (`fuzz/Cargo.lock` is stale and cannot resolve offline), and the Egison
    conformance oracle (the hardware build gate refuses the runner modules
    with `E6009`/`E6051`). `make bridge` after that run
    (`BRIDGE_MIN_AVAIL_GIB=4 BRIDGE_MEM_MAX_GIB=10 CARGO_JOBS=2`, ~40 min,
    exit 0) rebuilt `_build` with the shell's OCaml; `scripts/check-admitted-cps`
    then passes all six EX7b checks. EX7a and EX7c stay `[gap]` until the test
    executables are built (`make all`). The build prunes `unfer_protocol` from
    `safestos/cranelift/Cargo.lock`; that one line is restored and the bridge
    copy touched so `check-bridge-fresh` stays satisfied.
  - **The four non-LFI reds closed (2026-12-27):** the same gate command run the
    next day reports **320 passed, 24 explained gap(s), 0 failed**, exit 0.
    The four earlier reds each had a cause outside the LFI code:
    the census paragraph quoted a stale count (431 statements / 267 distinct /
    93 neither for the measured 434 / 270 / 96), now updated in
    `PLAN_sota_kernel_verification.md` and `scripts/check-census` exits 0; U25's
    offline resolve only needed the missing crates present in the local cargo
    cache (`cargo metadata --locked` run once for `umbrella` and `fuzz` without
    `--offline`; no lockfile changed) and `scripts/check-lockfiles` now passes
    all four rows; the checked-in `./austral` was built at 23:19 before commit
    `060f22f64` added the `Liquid_Hw_Relaxed` walk/gate change, so rebuilding
    `lib/` and `bin/` with the flake's OCaml 5.5.2 in
    `nix develop "git+file://$PWD#ocaml"` (and replacing `./austral`) makes the
    Egison runners admit again (the conformance line is `[pass]`).
    EX7b's typechecker control passes in this run too. EX7a and EX7c stay
    `[gap]` (`EnvDriftTest.exe` and `HwBoundsDiffTest.exe` are not built;
    `make all` is still not run).
  - **The two EX7 gaps closed (2026-12-28):** building
    `_build/default/test/env_drift/EnvDriftTest.exe` and
    `_build/default/test/hw_bounds_diff/HwBoundsDiffTest.exe` with `dune build
    -j 2` in the flake's OCaml shell makes EX7a pass (3/3). EX7c first failed:
    the differential oracle read `used=0` for every seed because
    `lib/rust_bridge.c` still defined legacy `au_print_int`/`au_exit`/`au_alloc`/
    `au_free` C stubs. Those definitions interposed the Rust bridge's
    arena-aware `au_alloc` in the executable, so JIT allocations skipped the
    installed arena (L6). Removing the four duplicate C definitions fixes it:
    `HwBoundsDiffTest.exe` now passes 2/2 (`minimal seed: ex7c-0, static=0,
    used=8`), `JitTest.exe` passes 30/30, and `CpsLoopLoweringTest.exe` passes
    106/106. The full gate run with that fix reports **322 passed, 22 explained
    gap(s), 0 failed**, exit 0; EX7a, EX7b and EX7c are all `[pass]`. `./austral`
    is rebuilt from the fixed `lib/`.
  - **The why3 gaps closed (2026-12-28):** running the gate in
    `nix develop "git+file://$PWD#default"` instead of `#ocaml` puts why3 1.8.2,
    alt-ergo 2.6.5 and z3 5.4.1 on PATH (all already in the Nix store; the
    `#ocaml` shell leaves the provers out). The witness `~/.why3.conf` now
    registers those store paths from `why3 config detect` (backup:
    `~/.why3.conf.bak-20261228`). The full gate run in that shell reports
    **346 passed, 15 explained gap(s), 0 failed**, exit 0, and closes seven
    why3 rows: D21 (epoch, fence, replay, audit), UL7/UL7b, and the four Liquid
    golden checks plus the LFI CPS gate extraction and proof.
  - **Four more gaps closed (2026-12-29):** the gate run in the same
    `#default` shell now reports **349 passed, 11 explained gap(s), 0 failed**,
    exit 0 (`target/vi-rerun6.log`). PC05a, G16b and G18 needed built checkers:
    `cargo build --bin avm-gpu` and `cargo build --release --bin avm-gpu --bin
    avm-target` in `safestos/gpu` (a CPU-only build; no device feature), so
    PC05a's mm0 replay of the reflected clamp and G16b's `wgsl-f32-v1` profile
    both run. W9.3 needed the pinned model realised: `nix build
    .#sail-riscv-lean.src`, after which `scripts/mem-refines` reads
    `LeanRV64D/InstsEnd.lean` and reports the documented `REFUTED as stated`
    (exit 0) instead of exit 2. G18 exposed a toolchain pairing bug:
    `scripts/gpu/unfer-scale` links the unfer example with the system `cc` so
    it runs against the host loader, but took `cargo` from PATH, which is the
    Nix one inside `nix develop`; Nix rustc plus the system linker produced a
    `proc-macro2` build script that died with `undefined symbol:
    __pointer_chk_guard, version GLIBC_PRIVATE`. The script now prepends the
    first PATH directory that ships its own `rustc` (a rustup toolchain; Nix
    store entries are skipped), so the example is built and run by one
    toolchain: G18 passes on the Intel UHD 630 adapter (6 of 6 values match
    unfer's f64 scale bit for bit, control refused). Removing three gaps made
    two wider ones visible, both NVIDIA-only: G21a and PC10 now name the
    missing `avm-nvlaunch` `nvidia`-feature build instead of a missing
    `avm-gpu`/`avm-target`.
  - **The NVIDIA and MLIR rows closed (2026-12-29, second run):** the gate run
    in the same shell reports **354 passed, 7 explained gap(s), 0 failed**,
    exit 0 (`target/vi-rerun8.log`). This host now has a device, a
    `NVIDIA GeForce GTX 1060 with Max-Q Design` (sm_61, driver API 13000), so
    the three rows that only needed the launcher build are closed:
    `cargo build --release --features nvidia --bin avm-nvlaunch --bin
    avm-target --bin avm-gpu` in `safestos/gpu` (`nvidia` is a dlopen path, no
    CUDA toolkit at build time). G21a launches the v1 corpus on the device —
    14 launches over 12 entries agree with the `avm-gpu reference` evaluator,
    and the four named controls plus the two helper-call refusals hold
    (`CUDA_ERROR_INVALID_PTX` for the newer target is the driver's own verdict);
    PC10 captures two native blobs and refuses the ptx-under-native policy and
    the operand/memory/ABI mutations; PC10b lists 24 instruction words per
    384-byte `.text` and localises the two edits to different words. G16b's
    device leg needed `--features device` on the release `avm-gpu` build, which
    is what the Makefile worktree card already prescribes: the kernel now runs
    on the Intel UHD 630 through wgpu (4 elements, max 1 ULP from the binary32
    oracle, budget 2), so the row is no longer a gap naming the missing
    feature. G20b needed the pinned tool: `nix build
    "github:NixOS/nixpkgs/c555305170f8bdcc9d420912c04cdf3d6d61d08c#llvmPackages_19.mlir"`
    (that channel rev is the `flake.lock` `nixpkgs` one) realises
    `mlir-19.1.7`. Once the recorded store path had been GC-collected,
    `scripts/mlir-bundle` looked at the override, the record and `PATH` only, so
    a store-resident tool was invisible; it now falls back to the same
    `/nix/store/*mlir-1*` glob `scripts/gpu/launch` and
    `scripts/gpu/mlir-probe` use, so the bundle check runs with no environment
    override (`scripts/gpu/mlir-probe` still reports G19a as pinned rather than
    re-run, because `llc` is not installed; that row is unchanged).
  - **The MLIR re-run, W9.1 and the pkg chain closed (2026-12-29, third run):**
    the gate run reports **358 passed, 5 explained gap(s), 0 failed**, exit 0
    (`target/vi-rerun9.log`). `nix build
    "github:NixOS/nixpkgs/c555305170f8bdcc9d420912c04cdf3d6d61d08c#llvmPackages_19.llvm"`
    realises `llvm-19.1.7`, so `scripts/gpu/mlir-probe` now re-runs both
    subjects (verify → lower → extract, byte-identical PTX) and its 4 controls
    behave. `make w9` under `nix develop .#lean` converts the pinned RV64 model
    (both stems, 24 opcodes, 0 not covered) and `mem-refines` still reports the
    strong correspondence REFUTED as stated; the gate needs `RISCV_MODEL` plus
    `lean`/`lean4export` on `PATH` for W9.1, which is how the third run was
    invoked. For pkg, the four pinned tarballs were fetched into
    `target/pkg-sources` (all four sha256 pins hold), `plan.json` was emitted by
    the rebuilt `austral` from `stdlib/pkg/Bootstrap.aum`, the sysroot was built
    and `safestos/pkg/target/release/avm-pkg` was built: the degraded chain run
    now exits 1 with `"hermetic":false` and no hermeticity claim.
  - **The three LFI drift controls re-ran and held (2026-12-29/30, fourth run):**
    `scripts/w3-drift-controls l10-mount-order`, `l12-admission-order` and
    `lfi-tier-refusal` each ran the full mutated gate in the `default` shell
    (`W3_DRIFT_CASE_TIMEOUT=12000`; the default 2700 s bound is too tight on
    this host — a solo gate spends 3249 s in W2/W5/W6 alone, and 4022 s with
    three running at once). Every case reported `holds` (exit 0, 6109 s each,
    logs `target/w3-drift-l10.log`, `target/w3-drift-l12.log`,
    `target/w3-drift-l9.log`): l10 fails only the L10 mount-order pin, l12 only
    the L12 digest pin, and `lfi-tier-refusal` fails the L9 ring-grant and L12
    GPU-grant pins while the transport and budget pins beside them stay
    `[pass]`. Each gate run reports 8 explained gaps (the 5 from the full-env
    run plus W9.1/lean and the LLVM-record rows the `default` shell lacks).
  - **EX5 probes closed on this host (2026-12-30):** `../rattle` was cloned
    and both optional probes built: `x86-run` via `lake build` in
    `x86-model/x86-run` (1052 jobs, Lean `v4.33.1` from elan) and `antt` via
    `cargo build --release --bin antt` (nightly-2026-08-15, 17m44s). The
    payloads live in `target/x86-diff/`: `fixture` is a 228-byte static ELF
    printing `x0=42` (built with `as`/`objcopy` from
    `x86-user/examples/hello.S` with the text replaced) and `cell.json` is the
    `render_image` document with `text="b82a000000c3"` (mov eax,42; ret),
    `base="0x10000000"`, `symbols.main` at that base, `bti=false`,
    `providers=[]`. `scripts/check-lfi-x86-diff` reports
    `[ok] … agree (x0=42, status 0)` when `X86_MODEL_FIXTURE` and
    `X86_MODEL_CELL` point at them; `scripts/check-ultrafinitist-usmk` reports
    `[ok]` for the replay and the ANTT probe (`antt 0.0.0`, output sha256
    `94877c48…`). Full gate `target/vi-rerun12.log`: 362 passed, 2 explained
    gaps, 0 failed (the remaining gaps are W5, PC09 and the AArch64 BTI
    self-check).
  - **L7 (staging built 2026-12-07; executor built 2026-12-08):** linking
    Rust+`cap-std` + Austral `.avm` cells into `cps_worker` + `avm-exec`
    `linker.rs`. The linker and provider admission are built and tested in
    `avm-exec`, and `cps_worker --image` now executes the rendered image
    (`avm-pkg load --exec cps_worker`), mapping the owner and provider text at
    the loader's bases and refusing an unpadded entry under `AVM_CELL_BTI`
    (`LFI-4002`); three cases synthesize the loader document, and
    `examples/cps-worker-cell/run.sh` builds a real cell through
    austral/`cps2cell`/`avm-pkg` and requires `main` to return 42 through the
    worker (measured 2026-12-08). The capability handoff exists at the boundary
    — `--cap-root` gives the entry root indices through `InstanceCaps`, and
    `--cap-read` installs the only redemption path — and a real cell binds it:
    `examples/cps-worker-cell/CapRead.aum` imports `au_cap_read`/`au_alloc`,
    receives the root index, and `run.sh` requires `probe.txt` to read as 11
    bytes, an unissued handle to return -1, and `deny-call-cap-read.cedar` to
    refuse `Call:au_cap_read` before any executor (commit `3fa968ddf`,
    2026-12-08). The on-device Android run of
    `cps_worker` / termux host (still a gap: hardware), and staging —
    `make stage-bridge` now copies `cps_worker` + `modhost` beside `./austral`,
    and `scripts/lfi-acceptance` measures a staged directory running an isolate
    entry with the release fallback absent (and refusing it once the sibling
    worker is moved away).
  - **L8 (built 2026-12-07; (f) added 2026-12-10):** `scripts/lfi-acceptance`
    runs the (a)–(f) transcripts over five modules in `examples/lfi-acceptance/`
    (workload, a forbidden symbol, a fuel overrun, an out-of-arena read, a record
    store through the allocator's pointer), hosted by `modhost`; every case
    asserts its diagnostic. Gate: `LFI: L8's acceptance transcripts (a)–(f) hold
    (L8)`. (a), (c), (d) and (f) are also the end-to-end evidence for L5's
    `LFI-5001` audit, which runs at *load*: a lost clamp or a lost allocator leg
    turns them red with `modhost: load failed: LFI-5001` before they run — that is
    how both audit defects of 2026-12-09 reached the gate, and (f) is the case
    that keeps the allocator leg measured after the fix. Negative control,
    measured 2026-12-10: deleting only the allocator leg (`if !clamped &&
    !address_comes_from_allocator(…)` rewritten to `if !clamped`) and rebuilding
    the bridge turns (a), (c), (d), (e) and (f) red at load with exactly
    `modhost: load failed: LFI-5001: function 'main' has a store whose address is
    neither the sandbox clamp's select_spectre_guard nor a pointer the host
    allocator returned`, while (b) still passes — the run exercises the allocator
    leg, not the audit wholesale. The audit's refusing
    direction needs an unclamped CLIF function no Austral source can express, so
    it stays with `cps.rs::sandbox_audit_tests`. Passing (f) alone cannot tell
    "the leg is enabled" from "the audit stopped refusing" (an audit returning
    `Ok(())` admits the same store), so the gate also pins all three legs in
    source: `LFI: the LFI-5001 audit keeps its clamp, allocator and field-offset
    legs (L5)` requires the clamp recogniser (`Opcode::SelectSpectreGuard`), the
    allocator conjunct and its wording (`nor a pointer the host`, `allocator
    returned`), the field-offset bound (`!field_offset_bytes(i64::from(offset))`,
    `outside the field-offset bound`), the `LFI-5001` refusal itself, and the
    three behavioural test names. Its control `LFI: the audit-leg pin refuses
    each removed leg in turn (L5)` writes one scratch copy of `cps.rs` per leg —
    clamp (`SelectSpectreGuard` → `Iadd`), allocator (`if !clamped`), field offset
    (`if false`) — plus one with the refusal gone (`return Err(format!`
    replaced), and requires the pin to fail on each, with the mutation checked
    as applied. The acceptance line itself can shrink the same way: a script
    that lost one of its six transcripts still exits 0 on the rest, so
    `LFI: the L8 acceptance script still runs its six transcripts (L8)` reads
    `scripts/lfi-acceptance` for each transcript's pass line and the marker that
    makes it that case ((b) `LFI-2001`, (d) `__sandbox_load`, (e) the worker's
    `LFI-700x`, (f) `__record_new` and `LFI-5001`), and its control `LFI: the
    transcript pin refuses a removed transcript in turn (L8)` removes one marker
    per mutant and requires the pin to fail on each. Both pins have a
    whole-gate red transcript, measured 2026-12-11 and recorded as rows in
    `docs/data/w3/probes.tsv`: with a scratch `cps.rs` whose allocator conjunct
    is gone (`!clamped && !address_comes_from_allocator(…)` → `!clamped`) the L5
    pin prints `[FAIL] LFI: the LFI-5001 audit keeps its clamp, allocator and
    field-offset legs (L5)` and its control `[FAIL] … the audit-leg pin refuses
    each removed leg in turn (L5)` — the base no longer holds the line its
    `allocator-removed` mutant rewrites, so the control reports `the mutation did
    not apply` rather than a held pin — and with one `L8(a)` pass line renamed in
    `scripts/lfi-acceptance` the L8 pin and its control go red the same way. Both
    runs read `312 passed, 12 explained gap(s), 4 failed`, exit 1, with the other
    308 checks green; rows `lfi-audit-leg-allocator`,
    `lfi-audit-leg-allocator-control`, `lfi-transcript-a`,
    `lfi-transcript-a-control`. The sealed-arena half
    of (e) is a stated gap (device/termux-app), not a claim.
  - **L10 stage B (built 2026-12-07):** the Austral-side encoder
    (`Ring.pushDescribe`/`pushPatch` in `examples/lfi-ring`) writes the
    `UI_TAG_DESCRIBE` / `UI_TAG_PATCH` frames into the ring page, and
    `RingFrameDemo.aum` pushes and decodes its own tree at run time (suite
    `034-lfi-ring/003-push-a-tree`). The remaining L10 work is stage C, the
    host repository's renderer, which this plan does not claim.
  - **L10 stage B (the sink has a pump, 2026-12-14):** the two sinks
    (`mount_ui`/`patch_ui`) existed but nothing in this host called them, so a
    module could describe a tree and the page was never read — the asymmetry
    L12's batch loop did not have. `ui::drain_from_ring` is now the pump:
    it pops every frame the module left in its ring page in send order, mounts
    each description (replacing the host's current tree) and applies each
    patch to it, so a patch can only name a node id the host issued in this
    run; an empty ring is `Ok(vec![])` rather than a refusal, which is what
    lets a loop call it after every call, and a patch before any description or
    an unknown `UI_TAG_*` is refused by name. `modhost host` calls it after
    every call (`drain_ui_frames`) and reports `ui_mount` (`nodes`) and
    `ui_patch` (`id`) events; the deployment names its style vocabulary with
    `--ui-style token=<u32>` (pinned) and `--ui-theme token` (settable), because
    a token with no rule refuses the whole mount. The page `--ring-page` hands
    out is now 8 x 512 bytes instead of 8 x 64: the module is told the layout at
    `attachRing`, and the demo tree's description frame is 112 bytes (its own
    length checks), so a 64-byte slot could carry no tree at all. Measured:
    `tests/ui.rs` adds three cases (the drain applies a description then a patch
    in send order and reports an empty ring as no work; a patch before any
    description is refused; an unknown tag is refused), 14 tests in the suite;
    `tests/modhost_cli.rs` runs the real binary with `--ring-page` and reads the
    8 x 512 page, so the pump's empty path runs in that test. **Not measured end
    to end:** no module has pushed a tree through the host's page. A probe on
    2026-12-14 measured why, and the answer is two walls, not one:
    - *The handoff words reach no Austral entry* (closed 2026-12-14). An
      entrypoint takes a `RootCapability` or nothing (`lib/Entrypoint.ml`), so
      the four words `--ring-page` appends are reachable only from a synthesized
      CPS module. The page now travels as a runtime symbol instead:
      `ModuleHost::hand_ring_page` records the page against the arena it
      allocated it in (`cps::set_ring_page`), and `au_ring_page` answers the
      *active* arena's page, so two hosted modules cannot read each other's. The
      `@embed` arm problem is gone with it: a module names the symbol, and
      `cranelift_init` registers it beside `au_alloc`. A module with no page
      reads `0`, never a stale base. Measured: `tests/ring_page.rs`
      (`au_ring_page_answers_the_page_recorded_for_the_active_arena`, 2 tests in
      the binary) compiles a CPS module that calls the symbol and shows `0`
      before a handoff, the recorded base after one, and `0` again once a second
      arena without a page is active; `tests/ipc.rs`
      (`the_host_hands_a_granted_module_its_ring_page`) reads the record back
      against the arena the real host allocated, so the handoff is measured on
      the host's own path and not only through the helper.
    - *The frame writer is C-only.* `Ring.pushDescribe` writes byte-precise
      frames with `store` on a `Pointer[Nat8]`, and the CPS path's store is
      opcode 0x30, **one 8-byte word per call** (`Memory.load` is likewise "one
      word per call"). The width half is now a runtime symbol rather than a new
      opcode: `au_store8(base, at, value)` writes the low byte of `value`, and it
      is bounded exactly as the word store is — the address must lie inside an
      installed arena, so it grants nothing the word store did not already. An
      opcode would have to be carried by the encdec table, the CLIF model and
      the ISA census (`scripts/isa-encdec`, `mm0/isa.mm0`, `scripts/isa-census`);
      that is the larger change and is not needed to close this gap. Measured:
      `tests/ring_page.rs` shows one byte written and its two neighbours
      untouched, a negative offset refused, and an address in no arena refused
      (`-1`, nothing written).
    - *The writer's casts and `rem` had no CPS arm* (closed 2026-12-14). A
      probe module compiled, then failed to link (`can't resolve symbol
      __embed$1`), which `034-lfi-ring/003-push-a-tree` never sees: that suite
      compiles with `--target-type=c`, where the same code is byte-exact. The
      lowering now takes the shapes the writer is written with:
      `(size_t)($1)`/`(uint64_t)($1)`/`(int64_t)($1)` are the word itself,
      `(uint8_t)($1)` is a mask (`And`), `$1.size`/`$1.data` were already slot
      loads and `(int64_t)($1.size)` is the same load, `((uint64_t)256)` is the
      literal, and `au_ring_page()` is the symbol above. `rem` has **no** opcode
      (the table is closed and `scripts/isa-census` pins it), and `div` (0x0B) is
      the *signed* `sdiv`, which is not what a `Nat64` division means: `Nat*`,
      `Index` and `ByteSize` take the bridge's `au_udiv`/`au_urem` instead, the
      `Int*` types keep `Div`/`au_rem`, and all three symbols answer `0` for a
      zero divisor (every instance checks it first). Measured:
      `tests/ring_page.rs`'s
      `the_unsigned_division_and_remainder_symbols_handle_the_high_bit` —
      `2^63 + 1` is `9` modulo 10 unsigned and `-7` signed, `2^63 / 2` is `2^62`
      unsigned, and a zero divisor is `0`; 3 tests in that binary.
    - **Measured end to end (2026-12-14).** `examples/lfi-ring/RingFrameDemo.aum`
      now pushes into the page a host handed it: `pushIntoHostPage` reads the
      four layout words back from the control header the host wrote
      (`ipc::RING_SLOTS` 24, `RING_SLOT_BYTES` 32, `RING_GENERATION` 40), so the
      module is told the layout rather than assuming the demo's own (2 x 256),
      and pushes the same description and patch. `examples/lfi-ring/run_frame_jit.sh`
      compiles the example to one CPS artifact (`--emit-cps-bundle`: a
      per-module artifact leaves `Ring`/`Austral.Memory` calls unresolved) and
      runs `modhost host … --allow-ring --ring-page --ui-style fg=7 --ui-theme
      fg --json`, which reports `ui_mount nodes=2` and `ui_patch id=1` — the
      host's own `ui::drain_from_ring` mounted the described tree and applied the
      patch to the node **it** issued (ids number from 0, so the child is 1;
      the demo's own page keeps node 11, its byte-level self-check). 27 s on
      this host. `scripts/verify-invariants`' L10 check pins the lowering arms,
      the symbols and their registrations, the C prelude's `au_ring_page`
      (a C-built cell has no host page and answers `0`, so the same source still
      links and runs at `--target-type=c`), the demo's push, and runs the script
      in the same check when `./austral` and `modhost` are both built (a tree
      with neither prints that the run is not measured here instead of
      claiming a pass). `034-lfi-ring` stays green (4 tests). The script also
      measures the refusal leg on the same module bytes: with no style rule for
      `fg` (`--ui-style`/`--ui-theme` both absent) the mount is refused with
      `LFI-7140` and no `ui_mount` event is printed — `fg` being *themed* is a
      rule that resolves, which is why the refused run drops both flags, not
      only the pin — so the acceptance is the host's decision on what the
      module pushed. A second refusal leg runs `RingFrameBadPatch.aum` (entry
      `badMain`) on the same host and page: it pushes a valid description and a
      patch for node 11, which the mount did not issue, and the host refuses
      the drain as a whole with `LFI-7141` (no `ui_mount` and no `ui_patch`
      reported); both pushes returned 0, so the refusal is the host's check on
      the frame.
  - **L12 (stages A–B executed 2026-12-05; C.1–C.3 built 2026-12-06; C.3's latency, throughput, worker footprint, compositor present-loop cadence, warm-worker split and reset path measured 2026-12-06 on one adapter, Adreno X1-85; preemption and a vendor-triggered loss stay gaps, measured):** GPU access from a
    sandboxed module — a validated batch (WGSL artifact digest + buffer words +
    dispatch shape) over L9's `Message`, admitted by `safestos/gpu`'s existing
    `validate_wgsl`/`wrapper::audit` and measured against a host
    `BatchBudget` (dispatch, sample and byte caps, all `LIMIT_REFUSED`);
    module-facing calls stay the manifest-gated `rs_gpu_*` in
    `safestos/gpu/src/service.rs`. The tier is host-granted (`[limits] gpu`,
    `LFI-7155`) and the transport glue (`src/gpu_batch.rs`, feature `gpu-batch`)
    pops the field from a ring slot or a port inbox and calls `batch::admit`,
    reached from the host through `ModuleHost::admit_gpu_batch`.
    **The module side and the host loop are wired too.** A module calls
    `au_gpu_submit(ptr, len)`, the JIT symbol `cranelift_init` registers under
    `gpu-batch` (`src/lib.rs`, and the hosted builders in `src/module.rs`); it
    copies the bytes out of the module's arena (`cps::arena_owns`), frames the
    one `GPU_TAG_BATCH` field, and leaves the message in the host-installed
    sink — ring page or port queue — answering `SUBMIT_ACCEPTED`,
    `SUBMIT_NO_INBOX`, `SUBMIT_BAD_BUFFER` or `SUBMIT_TRANSPORT_REFUSED`,
    never an admission verdict. `drain_inbox` is the host loop: it admits every
    pending message through `admit_from_ring`/`admit_from_port` until the sink
    is empty. `examples/gpu-batch/SubmitBatch.aum` is the compiling module (it
    declares `au_gpu_submit` as a `Foreign_Import`), and `modhost host …
    --allow-gpu --gpu-bundle … --gpu-wgsl … --batch-file …` is the
    deployment: it validates the artifact, stages the bytes in the module's arena
    and appends `(address, length)` to the call arguments, installs the sink the
    manifest's `[limits] gpu`/`ipc` ask for, and drains after every call.
    Measured 2026-12-06 with `SubmitBatch` compiled to CPS (`Generated 1
    functions`, export `submit	Int64,Int64	Int64`) over both sinks: the port
    queue and the ring page each answered `submit: 0`, then
    `batch: admitted 8 element(s) in 1 workgroup(s), 96 byte(s) (artifact
    5b20d8c9d117)`, exit 0.
    **The replayer process split is built (C.1), and the device executor under it
    is built too (C.3 below).**
    `safestos/gpu/src/replayer.rs` frames one batch per request
    (`version:u8 body_len:u32 body`) and one result back (`version:u8 status:i64
    out_len:u32 out`), both bounded by the 64 KiB L9 field cap the transport
    already uses; `gpu_replayer`, a bin beside `avm-gpu`, is started with the
    artifact alone — no manifest, no grant table, no module pointer, no
    credential — and executes the frame with the bounded reference evaluator;
    `Replayer` is the host's handle, where a dead worker is `DEVICE_LOST` (-9)
    and stays lost until `teardown`. `modhost host … --gpu-replayer <path>` is
    the deployment, and measured 2026-12-06 over the same `SubmitBatch` demo the
    batch was admitted on the host and answered `replay: status 0, 8 element(s)
    returned in frame 1`, then `replayer served 1 batch(es)`, exit 0.
    **C.2 is built:** `modhost --gpu-trace` records each admitted batch as the
    replayer's own request frame (`safestos/gpu/src/trace.rs`), and `avm-gpu
    replay <bundle-dir> --trace <file>` replays it through a `gpu_replayer`
    process, refusing a frame naming an artifact this host did not validate with
    `LFI-7151`; measured 2026-12-06 the demo's trace replayed as
    `{"frames":1,"elements":8,"served":1,"executor":"reference"}`.
    **C.3's numbers, measured 2026-12-06 on an Adreno X1-85:** `gpu_replayer
    --device` holds a `run::DeviceRunner` (the adapter, device and pipeline) for
    its lifetime and dispatches each frame on it, and `scripts/gpu-benchmark`'s
    `replay` phase records a 30-frame trace and replays it through both
    executors at the default and at the raised `BatchBudget::FRAME` cap; §L12
    C.3 (1)–(5) below carry the numbers.
  - **L10–L11:** Android UI / scaling measurements on device.

**Backlog (2026-12-16; device debugging is paused — no Waydroid runs for now).**
The paragraphs above are a log. What is left splits by what it needs:

| Queue | Unit | State |
| --- | --- | --- |
| host | L4: refuse a move of x18/x21 into a SIMD/FP register (`fmov`, `ins`, `dup`, SVE `dup`/`insr`) | done in this revision (§L4) |
| host | L4: refuse a move of x18/x21 into ZT0 (`movt` ZT0, Xt) | done in this revision (§L4) |
| host | L4: follow a copy across an unrelated load or store (single, pair, literal; every addressing form) | done in this revision (§L4) |
| host | L4: decode the prefetch forms (`prfm`/`prfum`, every addressing form) as inert | done in this revision (§L4) |
| host | L4: decode the memory-tag stores (`stg`/`stzg`/`st2g`/`stz2g`/`stgm`/`stzgm`) | done in this revision (§L4) |
| host | L4: decode the exclusive and ordered loads/stores (`ldxr`/`ldaxr`/`ldar`/`ldlar`, `ldxp`/`ldaxp`, `stxr`/`stlxr`, `stlr`/`stllr`, `stxp`/`stlxp`) | done in this revision (§L4) |
| host | L4: decode the atomic read-modify-write and compare-and-swap forms (`swp`, `ldadd`/`stadd`, `ldclr`/`stclr`, `ldeor`/`steor`, `ldset`/`stset`, `ldsmax`/`stsmax`, `ldsmin`/`stsmin`, `ldumax`/`stumax`, `ldumin`/`stumin`, `cas`/`casp`) | done in this revision (§L4) |
| host | L4: decode the memory-tag loads (`ldg`/`ldgm`) as writing Rt only | done in this revision (§L4) |
| host | L4: decode the unprivileged acquire/release forms (`ldapur`/`ldapurb`/`ldapurh`/`ldapursb`/`ldapursh`/`ldapursw`, `stlur`/`stlurb`/`stlurh`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the 64-byte block forms (`ld64b`, `st64b`/`st64bv`/`st64bv0`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the SIMD/FP load/store forms (`ldr`/`str`/`ldur`/`stur`/`ldp`/`stp`, every addressing form and the literal load) in the copy pass | done in this revision (§L4) |
| host | L4: decode the SVE load/store forms (the SVE memory space, including the vector/predicate `ldr`/`str`, contiguous, multi-vector, non-temporal, first-fault/no-fault, gather and prefetch forms) in the copy pass | done in this revision (§L4) |
| host | L4: decode the non-memory SVE scalar forms that write a general-purpose register (`cntb`…`cntd`, `inc`/`dec` and saturating families, `cntp`, `firstp`/`lastp`, scalar `lasta`/`lastb`/`clasta`/`clastb`, `rdvl`/`rdsvl`/`addvl`/`addpl`/`addsvl`/`addspl`, `ctermeq`/`ctermne`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the non-memory SVE vector and predicate forms (including the forms that read general-purpose operands such as `whilelt`, `index` and `psel`) as writing no general-purpose register in the copy pass | done in this revision (§L4) |
| host | L4: decode the SIMD/FP non-memory forms (the vector/scalar moves and FP conversions that write a general-purpose register, and the rest as writing no general-purpose register) in the copy pass | done in this revision (§L4) |
| host | L4: decode the add/subtract-with-carry and conditional-compare forms (`adc`/`adcs`/`sbc`/`sbcs`, `ccmp`/`ccmn`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the flag-manipulation forms (`rmif`/`setf8`/`setf16`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the system-encoded general-register writes (`chkfeat x16`, `gcspopm`, `gcsss2`) and the guarded-stack stores | done in this revision (§L4) |
| host | L4: decode the authenticated loads (`ldraa`/`ldrab`) in the copy pass | done in this revision (§L4) |
| host | L4: cover the negative-offset authenticated loads (`ldraa`/`ldrab`, offset sign in bit 22) in the copy pass | done in this revision (§L4) |
| host | L4: decode the compare-and-branch forms (`cbgt`/`cbge`/`cbhi`/`cbhs`/`cbeq`/`cbne`, immediate, `cbb*` and `cbh*`) as inert and as branch targets | done in this revision (§L4) |
| host | L4: decode the data-processing (1 source) forms (`rbit`, `rev16`/`rev32`/`rev`, `clz`/`cls`, `pac*`/`aut*`/`xpac*`) as writing Rd | done in this revision (§L4) |
| host | L4: decode the min/max immediate forms (FEAT_CSSC `smax`/`smin`/`umax`/`umin` with an 8-bit immediate) as writing Rd | done in this revision (§L4) |
| host | L4: decode the checked pointer add/subtract and multiply-add forms (FEAT_CPA `addpt`/`subpt`/`maddpt`/`msubpt`) as copies, frame-derived bases, or writes Rd | done in this revision (§L4) |
| host | L4: decode the unprivileged atomic read-modify-write forms (FEAT_LSUI `ldtadd`/`ldtclr`/`ldtset`/`swpt` and the `stt*` aliases) in the copy pass | done in this revision (§L4) |
| host | L4: decode the memory copy and memory set forms (FEAT_MOPS `cpyfp`/`cpyfm`/`cpyfe`, `cpyp`/`cpym`/`cpye`, `setp`/`setm`/`sete`, `setgp`/`setgm`/`setge` and their option variants) in the copy pass | done in this revision (§L4) |
| host | L4: decode the ordered, acquire and release pair forms (FEAT_LRCPC3 `ldiapp`/`stilp` and FEAT_LSCP `ldap`/`ldapp`/`stlp`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the signed 32-bit unprivileged acquire loads (`ldapursb`/`ldapursh` with a W destination) in the copy pass | done in this revision (§L4) |
| host | L4: decode the acquire loads (`ldapr`/`ldaprb`/`ldaprh`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the exception-generation group (`brk`/`hlt`/`dcps1`-`dcps3`/`tenter`/`tcancel`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the SME ZA memory forms (`ld1b`/`ld1h`/`ld1w`/`ld1d` and `st1b`-`st1d`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the SME ZA array and multi-vector memory forms (`ldr`/`str za[...]` and `ld1q`/`st1q`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the SME non-memory spaces (outer products, ZA array vector moves and `movt` ZT0 transfers) in the copy pass | done in this revision (§L4) |
| host | L4: decode the SME2 multi-vector loads/stores and the `0xA0`/`0xA1` outer products in the copy pass | done in this revision (§L4) |
| host | L4: decode the indexed SIMD/FP load/store forms (`ldr`/`str` with pre- or post-index) in the copy pass | done in this revision (§L4) |
| host | L4: decode the advanced SIMD structure load/store forms (`ld1`-`ld4`, `st1`-`st4`, `ld1r`-`ld4r`, `ldap1`/`stl1`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the tagged add/subtract forms (`addg`/`subg`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the tag arithmetic forms (`subp`/`subps`/`irg`/`gmi`) in the copy pass | done in this revision (§L4) |
| host | L4: decode the signed load forms (`ldrsb`/`ldrsh`/`ldrsw`, unscaled, pre/post-index, unprivileged and register offset) in the copy pass | done in this revision (§L4) |
| host | L4: the general memory gap ("Not claimed") | partly narrowed (2026-12-21: `sp`-derived bases, 64-bit pair/pre-post-index, zero-register-offset and exclusive/ordered/acquire loads, frame-base/pair stores, direct spills, 32- and 64-bit atomic read-modify-write/compare-and-swap, `ldapur`, ordered-pair and block loads, authenticated loads, 32- and 64-bit unprivileged `ldtr` and non-temporal pair `ldnp` loads, zero-register destinations, identity `sp` writes, non-write-back 32-bit pair loads, narrow and write-back loads through an affine frame-derived base refused on tracked slots, unaligned tracked slots kept through overlap checks on every load form, shared provenance kept across branch joins with differing frame offsets becoming affine, narrow loads that overlap a tracked slot attributed through `LoadFrame`/`LoadNarrowPairFrame`/`LoadTruncatedWriteback` including narrow atomic, exclusive, ordered and acquire forms, narrow stores and non-zeroing memory-tag stores that leave tracked slots live, frame-derived bases at unknown offsets refused on tracked slots, and SIMD/FP scalar/pair/unprivileged and structure loads refused on tracked slots with slot-limited stores, unknown-address stores that keep the tracked slots, scalar integer-to-FP conversions (`scvtf`/`ucvtf`) refused at the move, bitfield copies (`ubfx`/`sxtw` low-32 extracts and `bfm` inserts/identities) keeping their provenance and frame slots, constant compare-and-branch edges on a zero-register immediate operand, flag-setting `adds`/`subs` immediate keeping their frame base, guarded-stack `gcspushm`/`gcsss1`/`gcsstr`/`gcssttr` stores of a named register refused at the store, FEAT_MOPS memory copies that may touch a tracked slot refused at the copy, zero-immediate zero-tag `addg`/`subg` treated as copies, unproven `sp` writes refused while a tracked slot is live, checked pointer `addpt`/`subpt` and `maddpt`/`msubpt` copies or frame bases kept when a zero register or zero-valued register is the offset/multiplicand, SVE/SME/ZT0 loads through a tracked base refused while a tracked slot is live and ZT0 stores decoded to clear only the covered range, conditional atomic stores (`stxr`/`stlxr`/`stxp`/`stlxp`/`cas`/`casp`) keeping tracked slots because a failed check leaves the old bytes, a return join that keeps a frame offset only when both sides prove it, a named pointer written into `sp` keeping its provenance across known and unknown `sp` updates (`mov sp, x21`, `add sp, x21, #imm`, register-offset extended adds, masked logical writes, `addg`/`addvl` writes to `sp`), guarded-stack memory stores (`gcsstr`/`gcssttr`) decoded as writing no general register and keeping the tracked slots and live copies, a normal branch join that keeps a copy or spill fact either path proves instead of intersecting it away, and tagged pointer arithmetic (`addg`/`subg`, `irg`, `gmi`, `subp`/`subps`) keeping its frame derivation or provenance or becoming affine instead of dropping it, SVE address arithmetic (`addvl`/`addpl`/`addsvl`/`addspl`) with a nonzero immediate keeping a frame-derived base affine, and the SVE scalar increment/decrement families (`incb`-`incd`, `decb`-`decd`, `sqinc*`/`sqdec*`/`uqinc*`/`uqdec*`) keeping a frame-derived destination affine, and arithmetic adjustments (`add`/`sub` immediate, register and extended-register forms, SVE address arithmetic, SVE scalar increments, tagged adds and write-backs) keeping a named register's origin on a copy so a branch or store through the result is refused); the arbitrary-address case is still open and needs a full memory model or a cell-format feature (§L4 Blocked), not a decode patch |
| host | L7: a real cell binds the host capability verb (`CapRead.aum`) | done (commit `3fa968ddf`, recorded under §L7) |
| host | L10 stage C renderer; L11 applying a module's tick commands | host repository's work; not claimed here |
| device | L11: memory and idle CPU per tier (`modhost host --ticks N` on a device) | gap; paused until a device session is wanted |
| device | L7: W^X transition and guarded-mapping edge cases; Android run of `cps_worker`/termux host | gap; paused |
| device | L12: vendor-triggered `DEVICE_LOST`, preemption, VRAM peak | gap; paused |
| owner | Open decision 3 (fuel units) and 5 (delete the fork fallback) | decisions, not code units |

**HARD STOP RULE (2026-12-19):** L4 opcode decoding is **CLOSED / FROZEN at
211 selftest cases**; do NOT pick additional ARMv8.5–v9.4 extension decode
increments from `§L4 Blocked`. Baseline AArch64 emitted by Cranelift 0.138 and
`no_std` Rust `.avm` v3 cells already passes cleanly (`compared=208,
mismatched=0`, all 4 real cells clean), and the general memory gap stays
explicitly stated rather than grinded away one extension opcode at a time.
Reopen L4 decoding ONLY if a real emitted `.avm` cell fails `lfi-verify` or a
concrete baseline-AArch64 soundness defect is found. Direct unblocked host
capacity to real remaining work: [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) Sprint
10 (`§11.7` install prefix + `FORMAT_V5` + Android/Suzuri profile) and
[`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) `U27`–`U30`
(two-host parity & release sign-off).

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
| "Reserve x21/x18 and emit `[x21, wN, uxtw]`." | Baseline had crates.io `cranelift 0.131` with no register pinning; L4/L5 bumped `safestos/cranelift` to crates.io **`cranelift 0.138`**, enabling `enable_pinned_reg` (`x21`), `x18` exclusion, `enter_jit_in`, and `get_pinned_reg()` clamping (with 64-bit arena window, not 32-bit `uxtw`). `lfi-verify` was built in L4 afterwards — `avm_exec::verify::verify_cell` runs inside `load_with_bti` (`LFI-4003`), with the binary and `scripts/lfi-object-check` — and what stayed open there is the scan's instruction coverage, not a missing tool. | Keep 64-bit `x21` pinning + `select_spectre_guard` on Cranelift 0.138 (synced across Umbrella lockfiles via `scripts/check-lockfiles`); the scan now treats the system group as an allowlist (L4, 2026-12-09). |
| "Android `isolatedProcess` service must be built." | `../termux-app` already ships `OpenShellSandboxService` with `android:isolatedProcess="true"` (`app/src/main/AndroidManifest.xml`), and its worker only receives a socket FD from the daemon. | Reuse that service shape for the LFI arena host; the missing piece is the sealed-memory/arena handoff and watchdog, not process isolation itself. |
| "The allowlist is a new subsystem." | `../unfer` supplies the grant model: 92 `uk_*` + 5 `uz_*` symbols, `ManifestAuthEngine`, `check_call_permission`, UK-4001 in `src/auth.rs`, `modhost`. | The LFI gate is the ambient-authority floor *beneath* the manifest engine: it removes clocks/syscalls/threads/raw I/O from the reachable surface; `uk_*`/`uz_*`/`rs_*` remain manifest-granted. |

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
- One **shared** budget bounds one entry's whole work: every call (tail or
  ordinary) and every loop turn spends it. `compile_cps_to_clif_with_budget`
  arms `GLOBAL_FUEL`, `emit_global_fuel_step` emits `au_fuel_step` before a
  call, `emit_fuel_step` (a `While` back edge and a self-tail restart) emits
  the same call, and exhaustion aborts with
  `Austral: Fuel budget exhausted`. One counter means one message: with both
  kinds of step on it, a call/loop suffix would be guessing which step was the
  last. `austral_reset_fuel(n)` re-arms the counter at an entry point.
- **The bound is the budget itself, not `calls × per-function budget`
  (2026-12-10).** `emit_fuel_step` used to decrement a per-function SSA value
  and branch to a trap block calling `au_fuel_exhausted` (`lib.rs`,
  `TrapCode::unwrap_user(1)`). That bounded each function's loop on its own, so
  two functions that looped `n` times each before handing over ran
  `calls × n` steps inside one entry under a budget of `m ≥ n` — the product is
  what the shared counter removes; `METERED` now decides only whether a step is
  emitted at all. Measured by
  `cps_tests::one_entry_spends_one_budget_on_loops_and_calls`: two functions run
  100 self-tail turns each with one hand-over between them (201 metered steps),
  which at a budget of 150 must abort (`assert_trapped`: SIGABRT plus the
  message), while the same module at 1000 must return `0` — so the bound
  refuses the overrun, not the work. Negative control measured in place: making
  `emit_fuel_step` a no-op (loop turns stop spending the shared budget) fails
  the test with `the entry escaped its shared budget`; restored, it passes.
- The budget is read at emission time from `AVM_FUEL_BUDGET`, falling back to
  the host's `cps::set_fuel_budget`. **Zero is the default and emits nothing**,
  so the pinned certificate/object-digest path is byte-identical (the full
  `cps_tests` suite, 55 passed / 15 ignored, still passes unmetered).
- **The off path is measured on the object bytes (2026-12-10).**
  `cps_tests::fuel_off_capture_matches_the_pinned_object_digest` re-execs a
  child twice — the object digest is defined for the first compilation in a
  fresh process — over a fixed `while (1) {}` module. With `AVM_FUEL_BUDGET`
  removed the capture imports nothing starting `au_fuel` and its digest equals
  the pinned `d506239b66ec…` (aarch64 codegen, pinned arch-scoped the way W5's
  certificate is); the same module compiled with a budget of 5 imports
  `au_fuel_step` and digests differently, so the digest is shown to be
  sensitive to the metering it is supposed to miss on the off path. Negative
  control measured in place: changing the install condition from
  `budget > 0` to `budget >= 0` fails the test with `an unmetered module
  imported ["au_fuel_step"]` (the file restored from a copy, digest
  re-checked). CI runs the binary through `.github/workflows/ci.yml`'s `cargo
  test --manifest-path safestos/cranelift/Cargo.toml`. `verify-invariants` pins
  that measurement (`LFI: the unmetered fuel path is pinned by its object bytes
  (L2)`): the test's name, the pinned digest and the re-exec'd child half must
  all still be in `cps_tests.rs`, so a rename or a deleted pin is red instead of
  silently leaving no check behind.
- **The exec'd worker refuses an unmetered module (2026-12-10).**
  `module::run_guest_in_arena` — L7's worker entry, what `cps_worker` calls —
  returns `LFI-7006` for `fuel <= 0` before it compiles. Zero is the
  compiler's "emit no metering" default, so a worker that accepted it would run
  whatever CPS it was handed unbounded; the host already passes a positive
  budget, so this closes the boundary itself (`--fuel 0` on the worker's command
  line, or a future caller) rather than narrowing what a module may request.
  `module_tests::the_worker_refuses_an_unmetered_run` measures the refusal for
  `0`, `-1` and `-10_000`; the check precedes the compile, which is why an empty
  CPS buffer is enough to exercise it.
- Test: `loop_traps_when_fuel_is_exhausted` re-execs
  `fuel_trap_child_exit` with a budget of 5 and requires SIGABRT plus the
  message — the same uncatchable-abort pattern the arithmetic-overflow tests
  use, because a recoverable budget failure would let a guest spin on it.
- **Host work is charged from the same budget (2026-12-10).** A step alone
  made one `uk_*` call free however much host work it declared, so a metered
  entry could hand the kernel a megabyte under a 100-step budget. Every kernel
  call (`uk_*`/`uz_*`/`rs_*`) now spends `max(0, last arg) / HOST_BYTES_PER_STEP`
  steps *before* it runs (`emit_host_work_charge` emits `au_fuel_charge`), the
  unfer ABI's `(…, ptr, len)` / `(…, buf, cap)` word being the last argument;
  `au_alloc`/`au_calloc` charge `1 + bytes / HOST_BYTES_PER_STEP` themselves,
  because the special-cased record/union opcodes never pay a call step.
  `HOST_BYTES_PER_STEP` is 256. Measured by
  `cps_tests::a_kernel_call_pays_for_the_bytes_it_declares` (a two-argument
  `uk_test_charge` handed 100 000 bytes costs 390 steps: at a budget of 100 the
  call aborts before the kernel is entered, at 10 000 it returns its argument)
  and `cps_tests::an_allocation_pays_for_the_bytes_it_asks_for` (a 1 MiB record
  costs 4097: aborts at 100, allocates at 10 000). Negative control measured in
  place: making `emit_host_work_charge` a no-op and dropping `au_alloc`'s charge
  fails both tests at the child's "granted more host work/bytes" panic;
  restored, both pass.
- **Printing is charged by the bytes it writes (2026-12-11).** The print
  intrinsics were constant-charge calls: their argument is a value, not a byte
  count, so `au_print_span` could be handed a megabyte span that cost one call
  step. `au_print_int`, `au_printf`, `au_print_bool` and `au_print_span` now
  build their text first and spend `len / HOST_BYTES_PER_STEP` steps through
  `charge_print_bytes` *before* writing any of it — the call step is still paid
  at the call site, so `au_print_int(1)` stays free beyond it, while a 30 KiB
  span is 117 steps and an exhausted budget aborts with nothing on stdout.
  `au_printf` and `au_print_span` buffer into a `Vec<u8>` (not a `String`) so
  literal bytes that are not UTF-8 are written byte-for-byte. Measured by
  `cps_tests::a_print_pays_for_the_bytes_it_writes`: a 30 000-byte
  `Span[Nat8]` aborts at a budget of 100 and prints at 10 000. Negative control
  measured in place: making `charge_print_bytes` a no-op fails the aborting
  half (`the print was granted more bytes than the budget pays for`); restored,
  it passes.
- **The runtime's remaining intrinsics are constant-charge (2026-12-11).**
  With printing priced by its bytes, what is left in the `au_*` runtime is the
  host work that does not scale with an argument: `au_exit` formats and writes
  one diagnostic, and `au_free` returns one system allocation, so each now
  spends one step *before* it does that work. `au_make_span` keeps paying
  through `au_alloc`, which charges the 16-byte box it allocates; a null or
  arena-owned `au_free` hands nothing back and is not charged. Measured by
  `cps_tests::a_constant_charge_intrinsic_pays_exactly_one_step`: each of the
  three is re-exec'd as a child at a budget of 0 (the abort must land inside
  the intrinsic, before its work) and at 1 (it must finish), so an integer
  charge is pinned at exactly one from both sides — no charge lets the first
  half return, a charge of two aborts the second. Negative control measured in
  place: replacing both charges with `global_fuel_charge(0)` fails the
  aborting half on `au_exit` (`overflow must abort, not return a wrapped
  value`, with the diagnostic already printed); restored, it passes.
  Since 2026-12-11 the same one step covers the arithmetic intrinsics: the
  trapping `Int64` quartet, the `Float64` arithmetic/comparison/conversion
  group and the remote-named `au_f*` helpers each charge at entry, so a
  float-heavy guest cannot chain free host operations. Measured by
  `cps_tests::arithmetic_intrinsics_pay_exactly_one_step` over those twenty
  intrinsics, the same two bounds per name (abort at 0, finish at 1). The gate
  requires each of those bodies to carry the charge and pins the measurement's
  child name (`const_charge_child_exit`) beside the test names, because a
  re-exec whose `--exact` filter matches no test still exits 0 and would leave
  the intrinsics unmeasured. Negative control measured in place: replacing
  `au_f64_ne`'s charge with `global_fuel_charge(0)` fails the aborting half
  (`overflow must abort, not return a wrapped value`, empty stderr); restored,
  it passes.
- **Every `au_*` runtime symbol states its price (2026-12-11).** With the
  arithmetic group priced, the host authority was the last free runtime
  surface: all eighteen `au_dist_*` verbs and the four `au_channel_*` verbs run
  host work (a transport submit, an authority mutation, a contract build) whose
  argument is an opaque handle or id, never a byte count, so a metered guest
  could drive them without spending anything. They now spend one step each,
  charged in the one funnel per family — `distributed::dispatch` for the
  eighteen verbs, `au_channel_acquire`/`with_contract`/`au_channel_release` for
  the channel group — *before* the transport or the registry is touched, so a
  zero budget refuses the verb instead of letting it run. `au_gpu_submit`
  (L12) is the one call whose argument *is* a length: it copies the declared
  body out of the module's arena, so it pays `len / HOST_BYTES_PER_STEP`
  before the copy, the same price the print group pays for the bytes it writes.
  Measured by `cps_tests::host_authority_intrinsics_pay_exactly_one_step`
  (`dist_reset` and `channel_acquire`, abort at 0 and finish at 1, the same
  two-sided bounds as the intrinsics above). Negative control measured in
  place: deleting the step from `dispatch` fails the aborting half
  (`overflow must abort, not return a wrapped value`, empty stderr); restored,
  it passes. `au_gpu_submit` sits behind the `gpu-batch` feature, which the
  default build does not compile, so its charge is pinned in source by the
  gate rather than re-exec'd here. With every charge in place the whole bridge
  suite is green: `make test-rust` runs 29 test binaries and 347 tests with 0
  failed, so the new accounting breaks no existing test.
  The whole runtime's price list, which is what the gate's L2 pin now checks
  one symbol at a time:

  | symbol(s) | charge |
  | --- | --- |
  | `au_print_int`, `au_printf`, `au_print_bool`, `au_print_span` | `bytes / HOST_BYTES_PER_STEP`, charged before any byte is written; the call step is the caller's |
  | `au_alloc`, `au_calloc` | `1 + bytes / HOST_BYTES_PER_STEP`, charged before the allocation |
  | `au_make_span` | pays through its `au_alloc(16)`: one step for the 16-byte box, no separate charge |
  | `au_free` | 1; 0 for a null or arena-owned pointer, which hands nothing back |
  | `au_exit` | 1, charged before the diagnostic |
  | `au_fuel_step`, `au_fuel_charge`, `au_fuel_exhausted`, `austral_reset_fuel` | none — this *is* the meter; charging it would make a budget cost budget |
  | `au_trapping_add/subtract/multiply/divide` | 1 each, charged at entry whether or not it aborts |
  | `au_f64_add/subtract/multiply/divide`, `au_f64_lt/le/gt/ge/eq/ne`, `au_f32_to_f64`, `au_f64_to_f32` | 1 each |
  | `au_fadd`, `au_fsub`, `au_fmul`, `au_fdiv` | 1 each |
  | `au_dist_reset/introduce/retire/issue_token/token_wire/adopt_wire/open_request/submit/retry/wait/cancel_wait/release_request/respond/receipt_code/receipt_release/authorize/release_token/release_resource` | 1 each, in `dispatch` |
  | `au_channel_acquire`, `au_channel_ordered`, `au_channel_exactly_once`, `au_channel_release` | 1 each |
  | `au_gpu_submit` | `len / HOST_BYTES_PER_STEP`, charged before the body is copied |

  `austral_reset_fuel`/`austral_set_sandbox_region` are host control calls,
  not guest work: they arm the meter and the clamp and are not registered as
  module-callable symbols, which is why they carry no price of their own.
- **Both metering sites are pinned to the one symbol (2026-12-10).**
  `verify-invariants` requires `emit_fuel_step` (the loop back edge and
  self-tail restart) to route through `emit_global_fuel_step`, the only place
  `"au_fuel_step"` is declared, with at least two call sites emitting it,
  `emit_host_work_charge` to declare `"au_fuel_charge"`, every print body to
  charge through `charge_print_bytes`, and `au_exit`/`au_free` to charge their
  one step —
  `LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)`.
  The pin is a comparison: a scratch copy whose loop-turn wrapper leaves the
  shared emitter must fail it (`LFI: the fuel-site pin refuses a loop turn that
  left the shared step (L2)`), so a pin that could only ever pass is red.
  Since 2026-12-11 the pin also refuses a **stale bridge**: the pin reads
  `cps.rs`/`lib.rs`, but what a hosted run loads is the `.so`, so when either
  source is newer than the bridge the gate loads it fails with a `[detail]`
  naming the staleness and `make bridge` rather than passing on source text the
  loaded library does not contain. `check-bridge-fresh` only guards a link;
  the gate is also run by hand, and the comparison is skipped when
  `AUSTRALVM_LFI_CPS_SRC` points at a scratch copy (whose fresh mtime says
  nothing about the loaded bridge). A normal run only takes the green
  direction, so the gate also exercises the refusal in both directions —
  `LFI: the stale-bridge pin names a newer source and accepts a current bridge
  (L2)` stamps a scratch pair (a bridge older than its sources must name the
  newer one; a bridge newer than both must name nothing), and a comparison
  that never fired or one that fired on a current bridge fails it.
- **The control sweep holds on the metered lowering (2026-12-10).**
  `make drift-controls` at `ea869ef1e`, in a detached worktree so no concurrent
  session could move the bridge under it: `w3-drift-controls: 19 case(s) held
  in 75m59s with -j 6` (all nineteen, none skipped), the eleven read-only
  controls, `w5-resample-drift-control`, `obj-drift-control` and
  `subst-obligation-drift-control` all held, and the same tree's gate reads
  `283 passed, 15 explained gap(s), 0 failed`
  ([transcript](docs/data/gate/2026-12-11-ocaml-shell-l2-fuel-sweep.log); a
  worktree carries none of the gitignored corpora, which is why its gap count
  is higher than the checkout's). The row is in
  `docs/data/w3/drift-timings.tsv`. Re-measured on the committed tree after the
  concurrent sessions' L5, L8 and ul5/ul4 work landed — `f61eba3c9` in a
  detached worktree, no uncommitted edits — the gate reads
  `314 passed, 15 explained gap(s), 0 failed`
  ([transcript](docs/data/gate/2026-12-11-ocaml-shell-l2-constant-charge.log)),
  with the three L2 pins at transcript lines 434–436. Re-measured again at
  `86f438540` (the arithmetic-intrinsic charges inside that same pin, on top of
  the other session's L5/L8 probe commit) the committed tree still reads
  `314 passed, 15 explained gap(s), 0 failed`
  ([transcript](docs/data/gate/2026-12-11-ocaml-shell-l2-arith.log)): the pin at
  line 434 now requires all twenty arithmetic bodies to charge and names the
  measurement's child, so the coverage grew without a new gate line. When the
  P6/allocateBuffer work landed as merge `692bf5760` (merged tree
  `d6ccfa8ce`), the same gate read the same totals
  ([transcript](docs/data/gate/2026-12-11-ocaml-shell-l2-arith-merged.log)), so
  the charges and their pin survive the merge.

Remaining:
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
- The charge is what the caller *declared*: a kernel that does work
  independently of its length word (its own simulation loop, not the buffer it
  was handed) is outside what a call-site charge can see, and the entry itself
  is still not charged, so a budget of `n` admits `n` declared steps plus the
  bytes those steps pay for.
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
- **A span index is lowered, not named (2026-12-07).** `s[k]` used to emit
  `__span_index`, a symbol no backend defines, so a module that indexed a span
  could not be JIT-compiled at all. `Compiler_cps.span_element_addr` loads the
  span's `data` word (`__slot_get`, or `__sandbox_load(span + 0)` when the
  checked lowering is on, so that read is clamped like any other) and adds
  `k * sizeof(T)` through the same `pointer_element_addr` a pointer index uses,
  literal-index fold included; the enclosing `Deref`/store is the element
  traffic. The borrow form goes through the same function, because the
  typechecker reports the borrow's element for an `MArrayIndex` on a span.
  `CpsAuditTest`'s `span index lowering shapes` pins both sandbox states, and
  test-programs suite `016-spans/009-cps-index-span` compiles such a module
  with `--use-cps-jit`, where a regressed name is a hard compile error.

Remaining:
- An index whose base the typechecker does not classify as a pointer, address
  or span still falls back to an `__array_index` call no backend defines; that
  arm is unreachable for well-typed input (those three are the only indexable
  heads), so it stays a loud unresolved symbol rather than a guessed lowering.
- Span construction and the embed store were the two gaps the index lowering
  exposed, and both are lowered now (2026-12-07). `Memory.span`/`spanWrite`
  embed `au_make_span($1, $2)`, which is a bridge symbol: the CPS
  representation of a span is a pointer to a `{data@0, size@8}` box (the same
  shape opcode `0x21` builds for a string literal, and the shape
  `span_element_addr` reads slot 0 of), so `lib.rs`'s `au_make_span`
  allocates that box through `au_alloc` — the module arena, when one is
  installed — and writes both words, instead of returning the C back end's
  by-value `au_span_t` the i64 JIT cannot pass. It is registered in
  `cranelift_init` and in `module.rs`'s hosted builder.
  `Memory.store`'s `AU_STORE($1, $2)` embed now lowers through
  `store_stmt ~sandbox`, so a hosted module's store is `__sandbox_store`
  rather than a raw `0x30` the checked loader refuses. Measured: a module that
  calls `spanWrite` compiles, loads and runs through `modhost` (12 functions,
  status 0 — the old artifact panicked with `can't resolve symbol
  __embed$2`), and its CPS dump reads
  `__sandbox_store((__sandbox_load(local + 0) + (i * 8)), value)` — no
  `__assign_target`, which is where a span-index store used to be dropped
  (`MAssign` stores through an `MArrayIndex` over a span, and its type is the
  element, not a borrow, so the pointer-like test did not see it).
  `MBorrow` now also aliases a span (`MonoSpan`/`MonoSpanMut`) instead of
  binding the reference to `0`.
- **A scalar or pointer borrow is a real cell (2026-12-08).** A record, a
  reference and a span are pointers already, so `&x` is that pointer and the
  path accessors read through it. A scalar or pointer is not: `MBorrow` used
  to alias `MonoPointer`/`MonoAddress` to `Var original`, so `!ref` on
  `&ptr` loaded the buffer's first word instead of yielding the pointer, and
  a scalar had no slot at all. The lowering now allocates an 8-byte cell
  through `au_alloc` (arena memory when one is installed), stores the value
  into it, and binds the reference to the cell's address, so `!ref` is the
  load and `*ref = v` the store the C back end's variable slot performs.
  Whether a borrow gets a cell is decided from its body, not only from its
  type (`collect_borrow_origins` / `stmt_uses_borrow_as_value`): a
  desugared path borrow (`p->f`, `s[i]`, `&(r.f)`) is used as the pointer
  value and stays an alias, so a field read in a loop allocates nothing, and
  the path sites (`MSlotAccessor`, `MPointerSlotAccessor`, the pointer
  `MArrayIndex` arm) load a cell borrow first (`borrow_cell_value`).
  `test/CpsBorrowCellTest.ml` pins all three shapes on emitted CPS.
- **A JIT module can print (2026-12-08).** `Austral.Pervasive`'s `print`
  method is a trait method whose `Printable` instance bodies live in the
  builtin module, which a user module's compilation does not emit, so a JIT
  module that printed ended in an unresolved `Austral.Pervasive::print`
  import. `Compiler_cps.printable_call` lowers the call from the argument's
  mono type to the runtime call the instance body made: `au_printf` with
  `%li`/`%zu`/`%f` (a Float32 widens through `au_f32_to_f64` first), `nil`
  for Unit, and `au_print_bool` for the Bool instance's two literals. The
  `@embed` texts themselves are lowered too (`au_printf_format`): the C
  runtime's variadic `au_printf` becomes the bridge's fixed
  `au_printf(fmt_span, value)`, where the format is a CPS string constant and
  `au_printf` prints the conversion the literal names (`%i`/`%d`/`%li`,
  `%u`/`%zu`, `%f` with C's six decimals, `%c`). `au_print_bool`,
  `au_printf` and `au_make_span` are registered in all three JIT builders
  (`lib.rs`'s `cranelift_init` and swap path, and `module.rs`'s hosted one).
- **Printing a span (2026-12-08).** `Printable(Span[B, R]).print` is
  `return printSpan(value)`, and the per-element `printSpan` bodies live in
  the builtin module too, so neither resolved in a JIT module. The bodies now
  share `Pervasive.printSpanElements`, which walks the span and prints each
  element with its own `Printable` instance, one space between elements
  (`Nat8` keeps its text form: a byte span prints as raw characters with no
  separators, because a `Span[Nat8]` is the string type). The lowering folds
  both `Pervasive::printSpan` and `print` on a `MonoSpan` argument into the
  bridge's `au_print_span(span, kind)`, where `kind` names the element
  instance (`span_element_kind`): the bridge has no dynamic dispatch, so the
  number is what selects `%li`/`%zu`-decimal, signed vs unsigned extension,
  `%f` with C's six decimals, `true`/`false`, or the raw byte. `au_print_span`
  is registered in the same three builders as `au_print_bool`.
- **Width-typed loads and stores (2026-12-08).** The plain `Deref`/`Store`
  opcodes and `__sandbox_load`/`__sandbox_store` move eight bytes whatever the
  element type, so a `Span[Nat8]`/`Span[Int32]` element read its neighbours'
  bytes and compared unequal to the literal. `Compiler_cps.memory_width` reads
  the width and extension off the element type; a non-word element names it in
  the call (`__load_u8`/`__load_i16`/`__store32`, and the `__sandbox_…`
  variants that keep the L3 clamp), and `cps.rs`'s `typed_mem_op`/
  `emit_typed_mem` load with the matching Cranelift type and `uextend`/
  `sextend` (or `ireduce` then store). `Nat8`/`Nat16` zero-extend (their C
  types are unsigned and `%i` promotes them as such), `Int8`–`Int32`
  sign-extend, `Float32` is four bytes of zero-extended bits, `Bool` one byte,
  everything else stays a word — so a word-wide access keeps the historic
  `Deref`/`Store`/`__sandbox_load` shape. The element type needed one fix:
  `get_expr_type`'s `MSpanIndex`/`MArrayIndex` arms now strip the borrow around
  the base (`deref_ty`), as the stride computation already did; without it a
  `Span[Nat8]` element through `s[i]` reported `Unit` and the word path fired.
  A 2^32 value round-trips through a `Span[Int64]`, which a zero-extended
  32-bit load could not. `test/CpsBorrowCellTest.ml` pins the three emitted
  forms (`__load_i32`, `__store32`, `__load_u8`). Two artifacts moved with it:
  `examples/memory-ops` now writes both an `Int32` field (the width-typed
  store) and an `Int64` field (the word store 0x30), which is what keeps
  `isa-census --corpus` measuring `store`; and the `Pervasive` change adds one
  temporary to the builtin module's compilation, which shifts the global
  temporary counter and so renames user-module temps (`u_tmp_ref1` →
  `u_tmp_ref2`; the memsafe ledgers' region indices move with it, `w`'s
  `&![Handle, Region<9>]` becoming `Region<10>` in
  `mm0/ledgers/linearity_ledger*.json`). The lowered bytes moved without a
  semantic change, so every artifact that records them was re-emitted by its
  own generator, not hand-edited: the flux1d certificate (`au2mm0 emit`), the
  two memsafe certificates (`scripts/ledger2mm0`), the encdec table and its
  proofs (`scripts/isa-encdec --write`), the CLIF model
  (`scripts/clif2mm0 --write`), and the two native edges
  (`scripts/native-edge`'s renderer, which cannot re-derive an x86_64 capture
  on this host but does re-render the statement from the stored one). What
  changed in the hand-written artifacts is only their `-- cites:` digests
  (`mm0/isa.mm0`, `mm0/store_projection.mm0`, `mm0/store_projection_toy.mm0`).
  The approved statements under `mm0/approved/` did **not** move: staging
  each of the six re-generated artifacts against its approved copy is
  byte-identical, which is the check that the drift is in the recorded
  digests and not in what was approved.
- **The JIT-executed span program (2026-12-08).**
  `examples/jit-spans/Spans.aum` builds a span with `span`/`spanWrite`, writes
  through `Span![…]`, reads back through `Span[…]`, and prints — all in
  JIT-compiled code. `scripts/check-jit-spans` compiles it with
  `--use-cps-jit --lfi-sandbox`, hosts it through `modhost` (the checked
  loader refuses raw `Deref`/`Store`), and diffs its stdout (`5 6 7 11`); the
  build-and-test job runs it as its own step, and the script reports an
  explained `[gap]` (exit 2) when `austral`, the bridge `.so` or `modhost` is
  not built.
- **C/JIT span parity (2026-12-08).** `scripts/check-jit-parity` compiles
  `examples/jit-parity/Spans.aum` with both back ends and requires the two
  runs' own output to be byte-identical: the C program's stdout from the
  gcc-built artifact, and the hosted JIT run's stdout with `modhost`'s own
  lines dropped. The module builds Nat8, Int32, Int64 and Float64 spans with
  `span`/`spanWrite`, writes and reads each through `Span![…]`/`Span[…]`, and
  prints each span (and the first byte as a number) — so the width-typed
  load/store, `au_print_span` and the `printSpan` bodies are measured against
  what the C renderer prints for the same source, not against a hand-written
  expectation. Measured: `[pass] … (DCB|68|-6 70000 5|4294967296 -7 11|
  1.500000 -2.250000 3.000000)`. The build-and-test job runs it as its own
  step after the JIT span check; a missing compiler, bridge `.so`, `modhost`
  or `gcc` is an explained `[gap]` (exit 2).

- **The region travels with the compile (2026-12-08).** The lowering used to
  read one process-global `(base, limit)`, so two hosted compiles that
  interleaved — thread A installs, thread B installs, A emits — baked B's base
  into A's code while A's entry set x21 to A. `cps::compile_cps_to_clif_checked_in_region`
  now takes the region as an argument (a thread-local override, restored by a
  `Drop` guard so a refusal halfway through cannot leak it), `CpsModule` records
  the `(base, limit)` it was emitted for, and the hosted loader passes the arena
  it just reserved (`arena_state`) rather than relying on install order.
  Measured by `cps::region_override_tests` (3 unit tests: a caller-supplied
  region lowers a `__sandbox_load` clamp that has *no* installed region to fall
  back on and does not leak into the global; the installed region is still the
  fallback and a named one restores it; a refused compile restores it too), by
  `each_module_gets_its_own_region`, and end to end by
  `module_tests::two_hosted_modules_get_their_own_regions` — two hosted modules
  with `[limits] sandbox = true`, each 64 KiB: distinct bases, both regions at
  their manifest size, and A→B→A calls with each module still on its own region.
  `verify-invariants` pins the wiring as well (`LFI: the hosted compile is
  handed its own region, not the installed one`), because the install and the
  emit happen inside one call: every behavioural check above stays green if the
  lowering were reverted to reading the process-global region, and the pin is
  what refuses that.

- **A pointer slot address is checked, not raw (2026-12-10).** `p->f`
  (`MPointerSlotAccessor`) denotes the field's *address*, so the sandbox cannot
  rewrite it into a load. `Compiler_cps.ptr_slot_addr_expr` emits
  `__sandbox_addr(base + off)` under `--lfi-sandbox`; `cps.rs` clamps it with
  the same `select_spectre_guard` compare `__sandbox_load` uses and refuses
  `LFI-3001` with no region, and the unchecked `__ptr_slot_get` is now refused
  by `require_checked_memory` in a hosted compile in both expression and tail
  positions — so a sandboxed artifact cannot carry a raw address past its
  enclosing dereference. Measured three ways: `CpsAuditTest`'s `sandbox
  lowering shapes` pins both front-end forms, `CpsFieldReadTest`'s `a sandboxed
  pointer slot address is clamped` compiles a real `p->hi` through a borrow
  with the switch on, and `cps_tests::sandbox_intrinsics_clamp_to_the_configured_region`
  asserts an in-arena address passes through, an out-of-arena one becomes the
  base, and no region refuses. Negative control: reverting the helper to the
  raw form fails the field-read test with
  `__sandbox_load(__ptr_slot_get(p_tmp_ref4, 8))`, and the file was restored
  byte-identically.

Remaining (found while measuring the above):
- The clamped access still reads from a computed 64-bit address; the 32-bit
  `uxtw` offset and the general `x21` base are L5 (the base is x21 already
  under the reservation, the offset is not a bound — see L5). The speculation
  barrier behind `select_spectre_guard` is
  measured now (see L4): the backend emitted a bare `csel` until
  `apply_isa_hardening` set the aarch64 `use_csdb` setting.
- The override makes an interleaved compile *correct*, not *serialised*: the
  active arena is per-thread now (2026-12-16), so two modules entered on two
  threads allocate from their own regions; `tests/arena.rs::
  each_thread_has_its_own_active_arena` puts both threads on a barrier between
  `set_active_arena` and `au_alloc` and requires each allocation inside its own
  arena and the matching `arena_size`. The `arenas()` registry and
  `set_sandbox_region` stay process-wide, so installs and tests still
  serialize; a thread that never entered or installed has no active arena,
  instead of inheriting another thread's choice.

### L4 — AArch64 hardening and the second net (started)
Done:
- **`select_spectre_guard` is measured, not assumed, and it needed a setting
  (2026-12-08).** The open question was whether the checked clamp's guard
  lowers to `csdb` in this backend. `clif_dump` cannot answer it — it prints
  CLIF, where the guard and a plain select are the same instruction — so the
  answer is read from the emitted AArch64 text:
  `cell_capture`'s `aarch64_spectre_guard_clamp_carries_a_csdb_barrier`
  compiles `__sandbox_load` for `aarch64-unknown-linux-gnu` through
  `CaptureModule` and disassembles the captured bytes by word. Before the fix
  it measured `movz/movz/sub/cmp/csel/ldr/ret` — a select, no barrier: 0.138's
  `use_csdb` aarch64 ISA setting defaults off, so `select_spectre_guard`
  lowered to a bare `csel`. `apply_isa_hardening` now sets `use_csdb=true` for
  every AArch64 target (it changes only code containing a guard, so a module
  without one keeps its bytes), and a Cranelift whose ISA has no such setting
  refuses instead of compiling the clamp unbarriered; the test now requires
  `csel` immediately followed by `csdb` (0xD503229F), and the same test is its
  own negative control — it failed on the pre-fix build with exactly the
  `csel`-only dump. `verify-invariants` pins the setting's place in
  `apply_isa_hardening` and the test's existence (`LFI: the checked clamp's
  spectre guard is a barrier, not a bare csel`), because the gate runs no cargo
  suite.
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
- **The timer prohibition is closed, on the path this section's Blocked list
  used to call name-gated only (recorded 2026-12-08).** Two layers, and both
  refuse `cntvct_el0`/`pmccntr_el0`: the CPS *name* gate is
  `lib/Cps_audit.ml`'s `forbidden_symbols`, which lists both counters beside
  the libc clocks (`clock_gettime`, `gettimeofday`, `nanosleep`, …) and refuses
  a call by name; the *instruction* gate is `verify.rs` property 4, which
  refuses every `mrs`/`msr` register form over the whole code region, with the
  three encodings pinned in
  `verify.rs::a_system_register_access_in_the_text_is_refused` (`mrs x0,
  cntvct_el0` 0xD53BE040, `mrs x0, pmccntr_el0` 0xD53B9D00, `msr cntvct_el0,
  x0` 0xD51BE040). The scan runs over the cell **and** every provider before
  `link_cells` (`loader.rs::
  a_provider_with_a_supervisor_call_is_refused_before_linking`), so a helper
  cannot carry the clock for an owner whose own text is clean. A name gate
  cannot see a register read inside text the compiler emitted, which is what
  the mask adds; the mask cannot see a call to a libc symbol, which is what
  the name gate adds.
Blocked:
- **SSBS: no seam in the JIT, and the seam that exists is not this layer's.**
  cranelift-codegen 0.138's CLIF has no system-register write, so
  `apply_isa_hardening` cannot ask the backend to raise `PSTATE.SSBS` the way
  it asks the ISA builder for `use_bti`/`use_csdb`; the barrier this path does
  emit is measured (`csdb` right after the `csel`, above). The kernel interface
  is `prctl(PR_SET_SPECULATION_CTRL, PR_SPEC_STORE_BYPASS,
  PR_SPEC_DISABLE_NOEXEC)`, and that attribute is **per-thread**: JIT'd module
  code runs on whichever thread calls it, so setting it once at compile time
  would cover the compiling thread and not the execution. The worker that owns
  the executing thread applies it (`sandbox.harden` in
  `../termux-app/openshell-android/src/sandbox.rs`, L7, reported as
  `unsupported`/`refused` when the kernel will not). What stays unclaimed is
  the in-process JIT path: its mitigation is the `csdb` after the clamp, not
  SSBS, and calling that "hardened" would be the kind of claim this plan
  exists to avoid.
- `scripts/clif2mm0` and `clif_dump` still need the width/flag checks; the
  object digest certificate (`W5`) stays the drift alarm.
Done (elevated, 2026-12-05):
- **`lfi-verify` is the load-time admission gate**, and it runs inside the
  loader rather than beside it: `avm_exec::verify::verify_cell`
  (`safestos/pkg/avm-exec/src/verify.rs`) decides five properties on the cell
  bytes, `avm_exec::loader::load_with_bti` calls it for the cell *and* for every
  provider **before** `link_cells`, and a refusal is `LoadError::Verify`
  (`LFI-4003`). The properties, each with its own suite case:
  (1) every **code** symdef is a call target, so every entry carries `bti c`
  when the admission asks for BTI — the loader's `LFI-4002` only inspected the
  declared entry; a data symdef (version 3, at or after `data_start`) is not an
  entry and is not pad-checked; (2) every relocation lands inside some symdef
  body (code or data), so no reloc can patch the header, capability table or
  signature trailer, and its symbol is a symdef or a declared import;
  (3) symdef bodies are pairwise disjoint, and a code symdef is at least one
  instruction; (4) the **code region** (`0..data_start`) carries no supervisor
  call (`svc`, `hvc`, `smc` on aarch64; `syscall`, `sysenter`, `int 0x80` on
  x86_64) and no aarch64 system-register access (the `mrs`/`msr` **register**
  forms, whose
  fixed 12-bit prefixes `0xD53`/`0xD51` the scan masks); (5) every direct
  branch (`b`, `bl`, `b.cond`, `cbz`/`cbnz`, `tbz`/`tbnz` and the
  compare-and-branch forms `cb*`/`cbb*`/`cbh*`) names a target inside
  the code region, so a relative jump cannot leave the mapping whose bytes were
  scanned. Property 4 is an allowlist over the system group plus explicit
  exception-call words, not a general decoder; property 5 decodes branch
  immediates and nothing else. The module documentation says so.
- **Helper reachability (2026-12-07; narrowed by version 3, 2026-12-08).** The
  scan covers the **whole code region** (`0..data_start`), not each symdef's
  recorded range: a body can branch to an offset no symdef names (a target
  inside the code is admitted by property 5), so every code byte is measured,
  and a refusal in the gap names `text outside every function body`. The read-only
  data region after `data_start` is not scanned as instructions (a string literal
  is not a `svc` or a branch). The loader admits the cell **and every provider**
  through that same scan before `link_cells`, so a helper's text is as checked
  as the owner's — an owner with clean text cannot import a syscall from a
  helper cell. Two tests hold it: `verify.rs`'s
  `a_supervisor_call_outside_every_body_is_still_refused` (an `svc` and an
  `mrs` parked in the padding) and `loader.rs`'s
  `a_provider_with_a_supervisor_call_is_refused_before_linking` (a clean owner
  linking an `svc` helper is `LFI-4003`, and the same link without the syscall
  is admitted). A direct branch whose immediate leaves the cell never reaches
  this argument: property 5 refuses it before linking.
- **The scan reads system registers too (2026-12-07).** The register forms of
  `mrs`/`msr` are refused, `cntvct_el0` and `pmccntr_el0` included — the clock
  a timing side channel needs, and the tier's rule is that a module has no
  clock. The 12-bit mask is measured, not remembered: `aarch64-linux-gnu-as`
  encodes `mrs x0, cntvct_el0` as `0xD53BE040` and `msr cntvct_el0, x0` as
  `0xD51BE040`, while `dsb`/`isb`/`dc cvau`/`ic ivau`/`bti c` all keep the
  `0xD50` prefix the scan lets through (the executor emits them for fresh text),
  so the scan does not refuse the barriers a conforming cell or the executor
  uses. `verify.rs` decides the three register words and the four barrier/cache
  words; `lfi-verify --selftest` adds the `mrs` and `msr` refusals.
- **`safestos/pkg/avm-exec/src/bin/lfi-verify.rs`** is the same code as a command
  (`lfi-verify [--no-bti] <cell>…`, `--selftest`, `--emit-fixtures <dir>`,
  `--dump-text <cell.avm>`).
  `--selftest` synthesizes cells with `build_cell` and requires five admissions
  and nine refusals (a padded cell, a reloc to a declared import, the
  `dsb`/`isb`/`msr daifset` words the executor writes, and branches inside the
  body and into the padding; pad missing, `svc`, `mrs`, `msr`, x86 `syscall`,
  reloc outside every body, reloc naming no provider, branch past the text and
  branch before it), so a verifier that admitted everything — or refused
  everything — fails its own check. `--emit-fixtures` writes those cells and their text
  sections for the independent disassembler below.
- **`scripts/lfi-object-check`** runs that binary over `$LFI_VERIFY`, the
  release or debug build, plus `--selftest` and every `*.avm` cell in the tree;
  with no binary it exits 2 and the gate reports a `[gap]`, never a pass.
  `verify-invariants` pins the shape (`LFI: the loader admits a .avm cell
  through lfi-verify before relocating it (L4)`) and runs the script
  (`LFI: lfi-object-check admits its cells and refuses its controls (L4)`).
- **The mask has a second opinion (2026-12-07).** `scripts/lfi-aarch64-crosscheck`
  feeds the fixtures' text sections — and a real `.avm`'s, read through
  `lfi-verify --dump-text` — to `aarch64-linux-gnu-objdump -D -b binary -m
  aarch64` and reads the decoded mnemonics: `svc`/`hvc`/`smc`/`mrs`, and `msr`
  when no operand is a `#` literal (the immediate form `msr daifset, #2` the
  executor writes is admitted on both sides).   It also reads every direct branch's
  printed target (`b 0x44`, `cbz x0, 0x8c`, `b.eq 0x84  // b.none`) and calls
  it `leaves` when the target is at or past the end of the blob, so property 5's
  decode and its sign extension are measured by a decoder that does not share
  its code. The three verdicts (`clean`, `forbidden`, `leaves`) must agree on
  every fixture the scan reaches; the script's own control blinds the
  disassembler and requires the `svc` fixture to be reported as a mismatch, so
  the agreement is a measurement rather than an identity. The first run found a
  real bug in the checker's parser (it read `daifset,` as the operand and
  called the allowed immediate form forbidden), which is the kind of thing this
  comparison exists for. It says the refused forms, the allowed
  barrier/immediate words and the branch targets are read the same way by an
  independent decoder; it does not prove the mask exhaustive over every
  system-register encoding.
- **L4 (a spill is followed too, 2026-12-14):** the copy pass tracked
  registers only, so the classic spill laundered a copy past it:
  `mov x5, x21; str x5, [sp, #16]; ldr x9, [sp, #16]; br x9` was admitted. The
  dataflow state is now `State { regs, stack }` (`verify.rs`): `effect` decodes
  `str`/`ldr` of a 64-bit register through `sp` (unsigned offset,
  `imm12 * 8`) and the unscaled `stur`/`ldur` (`simm9`); a store records what
  the stored register held in the slot at that offset, and a load from the
  *same* offset reads that fact back — so the branch through the reload is
  refused with `copied from x21`, exactly like the `mov` chain. A store of a
  register with no provenance overwrites the slot's fact instead of leaving an
  older one there, any store or load the pass does not decode still clears the
  whole state, slots included (a base other than `sp` could name the same bytes
  by an address the pass cannot follow), and so does a write to `sp` itself —
  the slots are offsets from the value the store was made through. The table
  was initially a 64-slot hash table that answered only a load naming the
  slot's offset exactly; that was unsound because a store to a colliding offset
  could drop the fact (2026-12-21, below, replaced it with an exact list).
  Measured:
  `verify.rs::a_spilled_copy_of_the_arena_base_is_refused` (both addressing
  forms), `a_reload_from_another_slot_is_not_attributed`,
  `a_moved_stack_pointer_ends_the_tracked_slots` and
  `a_store_through_another_base_ends_the_tracked_slots`; `lfi-verify
  --selftest` holds **30 cases (10 admitted, 20 refused)** with the fixtures
  `branch-through-a-spilled-arena-base` (refused),
  `branch-through-a-spilled-other-register` (admitted),
  `store-arena-base-to-memory` (refused) and
  `store-ordinary-value-to-memory` (admitted); and
  `scripts/lfi-aarch64-crosscheck`'s own disassembler follows the same spill —
  **compared=27 clean=11 forbidden=14 leaves=2** — with the tree's four
  aarch64 real cells still clean. The crosscheck half is the measurement: an
  independent decoder that did not follow the spill would call the refused
  fixture clean, and the comparison fails on that disagreement.
- **L4 (the base never reaches memory untracked, 2026-12-14):** following the
  `sp` slot closed one half of the memory case; the other was the store that
  does not go through it — `mov x5, x21; str x5, [x0]`, and the same through a
  pair or a write-back form, which put the address where a later load could
  read it back into a register no branch check can attribute. The store itself
  is now refused: `verify.rs::store_sources` decodes every 64-bit `str`/`stur`
  addressing form (unsigned offset, unscaled, pre- and post-index, register
  offset) and the store pair's three forms, and the scan refuses a store whose
  source *is* x18/x21 or holds a copy of one, unless it is exactly the tracked
  `sp`-relative slot. The refusal names the register, the origin and the copy
  offset, so it reads like the branch refusal beside it. Tests:
  `a_store_of_the_arena_base_outside_the_sp_slot_is_refused` (six forms: four
  single-register addressing modes, the pair to `[x0]` and to `[sp]`, and
  `str x21` itself rather than a copy) and
  `a_store_of_an_ordinary_value_is_admitted`; the crosscheck's own decoder
  flags the same store, so the two fixtures agree on both sides. The tree's
  four aarch64 real cells are still clean, so the pass does not refuse text
  this tree emits — the rule is a bound on one address, not a ban on stores.
- **L4 (every store size and ordering, 2026-12-14):** the store rule read the
  64-bit `str`/`stur` and the pair only, so `mov x5, x21; strb w5, [x0]` — and
  the same through the 32-bit view, the unprivileged `sttr`, or an
  exclusive/ordered store — was admitted, and a later load could rebuild the
  address from the bytes written. `store_sources` now drops the size field
  (bits 31:30) from its masks, so the byte, half-word, 32-bit and 64-bit
  stores of the same register are all read; it decodes `sttr`/`sttrb`/`sttrh`
  (the unscaled form with bit 11), and `stxr`/`stlxr`/`stlr`/`stllr`, keeping
  the load/store bit (22) so their load twins (`ldxr`/`ldaxr`, `ldar`/`ldlar`)
  are not read as stores — a load's bits 4:0 are a destination, not a value.
  Measured:
  `a_store_of_the_arena_base_outside_the_sp_slot_is_refused` now holds
  **twenty forms** (six addressing forms, `str x21` itself, four narrowed
  stores, three 32-bit forms, a narrowed store through `sp`, and the six
  exclusive/ordered/unprivileged stores), and
  `an_exclusive_load_is_not_read_as_a_store` holds the four load twins in the
  other direction; and the crosscheck's own
  decoder reads the same mnemonics and the same 32-bit register numbers, so
  `scripts/lfi-aarch64-crosscheck` reads the fixtures with both sides agreeing,
  with   the four aarch64 real cells still clean. `scripts/l4-store-drift-control`
  measures this rule's weakening through **the gate**: it makes
  `store_sources` return `None` for every word, rebuilds `lfi-verify`, and
  requires the whole gate to exit non-zero with `[FAIL] LFI: an independent
  AArch64 disassembly agrees with the scan (L4)` while the loader's L4 line
  stays `[pass]`; it then restores the source bytes and the binary, checks the
  digest, and re-runs the crosscheck green (measured 2026-12-15: exit 0 for the
  control, the gate refused, the restored crosscheck held). Its wiring — the
  script, the `return None; // l4-store-control: no store is attributed`
  anchor and the expected `[FAIL]` line — is pinned by the same L4 shape check
  as the copy control.
- **L4 (the exclusive pair and the atomic stores are read too, 2026-12-15):**
  the store rule named the plain stores and the single exclusive/ordered ones,
  so `mov x5, x21; stxp w6, x5, x7, [x0]` and the atomic read-modify-write
  stores (`swp x5, x7, [x0]`, `cas x0, x5, [x0]`, `stadd x5, [x0]`, the
  `ldadd`/`ldclr`/`ldeor`/`ldsmax`/`ldsmin`/`ldumax`/`ldumin`/`ldset`
  spellings and their narrowed forms) were admitted, and each can write the
  copied address to memory: `stxp` stores two registers (Rt and Rt2), `cas`
  stores Rt, `casp` stores the Rt pair, and `swp` and the arithmetic forms name
  their source in Rs (bits 20:16), not Rt — `swp` writes Rs and reads the old
  value into Rt, and the arithmetic stores write a value derived from Rs, so a
  zero cell would receive the address itself. `store_sources` now decodes all
  of those classes (the pair and CASP include the size/acquire bits in the
  mask so `ldxp`/`ldaxp` and an `stxp` with `xzr` as Rt2 are not misread; the
  LSE mask keeps the class bits and bits 11:10, and the plain register-offset
  load/store forms have a nonzero option there and do not).
  Measured: the refusal test now holds **thirty forms** (the ten new ones are
  `stxp`, `stlxp`, `swp`, `swpb`, `stadd`, `ldadd`, `stset`, `cas`, `casa`,
  `casp`), `an_exclusive_load_is_not_read_as_a_store` adds `ldxp`/`ldaxp`, the
  ordinary-value test now includes `stxp`/`swp`/`cas`/`casp`, and
  `lfi-verify --selftest` holds **35 cases (10 admitted, 25 refused)** with
  the new fixtures `store-exclusive-pair-arena-base-to-memory`,
  `store-atomic-swap-arena-base-to-memory` and
  `store-compare-swap-arena-base-to-memory`; the crosscheck's own decoder
  follows the same operands (status register skipped for `stxp`, Rs for the
  atomics, Rt/Rt pair for `cas`/`casp`), so
  `scripts/lfi-aarch64-crosscheck` reads **compared=32 clean=11 forbidden=19
  leaves=2** over the fixtures (21 of which the blinded checker must catch),
  with the four aarch64 real cells still clean. The wiring is pinned by the
  same L4 shape check (the three fixture names and the two new mask lines).
- **L4 (the unprivileged-release and 64-byte stores are read too, 2026-12-15):**
  the store rule still missed two GPR store classes. The unprivileged release
  stores `stlur`/`stlurb`/`stlurh` (FEAT_LRCPC) are a distinct unscaled form
  (`word & 0x3FE0_0C00 == 0x1900_0000`) whose source is Rt in bits 4:0, so
  `mov x5, x21; stlur x5, [x0, #8]` was admitted; the 64-byte `st64b`,
  `st64bv` and `st64bv0` stores write the **eight** registers starting at Rt
  (bits 4:0), so `st64b x16, [x0]` stores x16..x23 (x21 included) and
  `st64b x0, [x0]` after `mov x5, x21` stores the copy. Worse, those three
  words matched the old LSE mask with Rs (bits 20:16) read as the source: for
  `st64b` that field is `xzr`, and for `st64bv`/`st64bv0` it is the status
  result the store **writes**, not a value it stores, so the eight registers
  were missed and a status register of x18/x21 would have been a false
  refusal. `store_sources` now reads `stlur`/`stlurb`/`stlurh` (the mask keeps
  bit 22, so the acquire twins `ldapur`/`ldapurb`/`ldapurh` are not stores),
  the LSE rule now requires the opc field (bits 15:12) to be one of the LSE
  opcodes 0..=8 (the 64-byte class is 9/A/B, and `ld64b` is D), and the new
  `block_store_sources` returns `(Rt, 8)` for the 64-byte stores (mask
  `0xFFE0_CC00 == 0xF820_8000`, which excludes `ld64b`). The store check reads
  both lists before refusing. Measured: the refusal test now holds **thirty-six
  forms** (six new: `stlur`, `stlurb`, `stlurh`, `st64b x16`, `st64bv`,
  `st64bv0`), `an_exclusive_load_is_not_read_as_a_store` adds `ldapur` and
  `ld64b`, the ordinary-value test adds `stlur`/`st64b`/`st64bv`, and
  `lfi-verify --selftest` holds **37 cases (10 admitted, 27 refused)** with
  the two new fixtures `store-release-unprivileged-arena-base-to-memory` and
  `store-64-byte-block-arena-base-to-memory`; the crosscheck's own decoder
  reads `stlur`/`stlurb`/`stlurh` and the eight registers from Rt for the
  three 64-byte stores, so `scripts/lfi-aarch64-crosscheck` reads
  **compared=34 clean=11 forbidden=21 leaves=2** over the fixtures (23 of
  which the blinded checker must catch), with the four aarch64 real cells
  still clean. The same L4 shape check pins the two fixture names,
  `block_store_sources`, the refined LSE condition (with its opc range), and
  the `stlur` and 64-byte masks.
- Not claimed: property 5 does not trace a value through the words it does not
  model. The register bound refuses `x18` and `x21` by name, and the copy pass
  follows copies over the control-flow graph — a copy (`mov` or one of the
  alias forms the last L4 bullets name) survives a branch target and a join
  keeps a copy or spill fact that either arm proves, so an arm that copies or
  spills the named address still reaches the branch with it
  (`a_copy_chain_survives_a_branch_target`) — so `mov x9, x21; br x9` and a
  copy that crosses a branch are both refused, and a spill through `sp` is
  followed, and a store of either register through anything but that slot is
  refused (the bullets above), so the value cannot reach memory untracked by a
  store the decode names: the plain store in every size and addressing form,
  the store pair, the unprivileged `sttr`, the exclusive/ordered stores
  (`stxr`/`stlxr`/`stlr`/`stllr`), the exclusive pair (`stxp`/`stlxp`),   the compare-and-swap and atomic read-modify-write stores (`cas`/`casp`, `swp`,
  `stadd`/`ldadd` and the rest of the LSE family), the unprivileged atomic
  forms (`ldtadd`/`ldtclr`/`ldtset`/`swpt` and the `stt*` aliases), the
  memory-set forms (`setp`/`setm`/`sete`, `setgp`/`setgm`/`setge` and their
  option variants, whose data source is Rs), the ordered and release pair
  stores (`stilp`/`stlp`, whose two sources are Rt and Rt2), the
  unprivileged release
  stores (`stlur`/`stlurb`/`stlurh`), and the 64-byte stores (`st64b`/
  `st64bv`/`st64bv0`, all eight registers from Rt) are all read, and the load
  twin of each is excluded by its load bit (`ldapur`/`ld64b` included), so a
  load into a register that held a copy is not read as a store of that copy.
  A move of either register into a SIMD/FP register or into ZT0 is also refused
  at the move (`vector_copy_source` and `zt0_copy_source`, above).
  Since 2026-12-16 the plain integer loads and stores (every addressing form),
  the authenticated loads (`ldraa`/`ldrab`), the acquire loads (`ldapr`/`ldaprb`/
  `ldaprh`), the exception-generation forms (`brk`/`hlt`/`dcps1`-`dcps3`/
  `tenter`/`tcancel`), the literal loads, the pair forms,
  the SIMD/FP load/store forms (every addressing form, including the pre- and
  post-index forms), the advanced SIMD structure load/store forms (`ld1`-`ld4`,
  `st1`-`st4`, `ld1r`-`ld4r`, `ldap1`/`stl1`), the tagged add/subtract forms
  (`addg`/`subg`), the tag arithmetic forms (`subp`/`subps`/`irg`/`gmi`), the SVE
  load/store forms, the SME ZA load/store forms (`ld1b`-`ld1d`, `st1b`-`st1d`,
  `ldr`/`str za[...]` and `ld1q`/`st1q`), the SME non-memory forms (outer
  products, ZA array vector moves and `movt`),
  the non-memory SVE scalar forms, the non-memory SVE
  vector and predicate forms, the SIMD/FP non-memory forms, the
  data-processing (1 source) forms (`rbit`, `rev16`/`rev32`/`rev`, `clz`/`cls`,
  `pac*`/`aut*`/`xpac*`), the min/max immediate forms (FEAT_CSSC
  `smax`/`smin`/`umax`/`umin` with an 8-bit immediate), the checked pointer
  add/subtract forms (FEAT_CPA `addpt`/`subpt`), the unprivileged atomic
  read-modify-write forms (FEAT_LSUI `ldtadd`/`ldtclr`/`ldtset`/`swpt` and
  the `stt*` aliases), the memory copy and memory set forms (FEAT_MOPS
  `cpyfp`/`cpyfm`/`cpyfe`, `cpyp`/`cpym`/`cpye`, `setp`/`setm`/`sete`,
  `setgp`/`setgm`/`setge` and their option variants), the ordered, acquire
  and release pair forms (FEAT_LRCPC3 `ldiapp`/`stilp` and FEAT_LSCP
  `ldap`/`ldapp`/`stlp`) and the signed 32-bit
  unprivileged acquire loads
  (`ldapursb`/`ldapursh` with a W destination) are decoded far
  enough
  to name the general registers they write (none, for SIMD/FP and SVE memory,
  the SVE vector/predicate forms, most SIMD/FP non-memory forms,   the conditional compares, the compare-and-branch forms, the flag-manipulation forms, the exception-generation
  forms, the SME ZA memory forms, the SME non-memory forms (except the `movt`
  direction that writes a general register) and the system-encoded
  forms that write no general register; bits 4:0
  for the SIMD/FP moves and FP conversions into a general register, the
  data-processing (1 source) forms, the min/max immediate forms, the SVE
  scalar forms, the add/subtract-with-carry forms, the tagged add/subtract
  forms, the tag arithmetic forms, the `movt` GPR transfer,
  the authenticated loads into
  Rt, the acquire loads (including the signed 32-bit unprivileged
  `ldapursb`/`ldapursh` forms) into Rt, or a copy
  of Rn for a zero-immediate address add; the pre-index authenticated load
  and the pre- or post-index SIMD/FP load or store write their base back as
  well, as do the post-index structure loads and stores), so an unrelated
  load, store or
  SIMD/FP or SVE
  instruction no
  longer clears the state. What stays outside the pass: a value passed through an
  instruction the pass still does not decode (which clears the state, pinned
  by `a_copy_chain_ends_at_an_undecoded_word`, now the permanently undefined
  word `0x0000_0000`) and a base loaded from the cell's own data, where a branch through a
  register whose origin the decode cannot name is admitted. The pass refuses only what the
  graph proves about *registers and the slots it models*; it is not a memory
  model, so a value it cannot attribute at all is not connected to a later
  load. What
  bounds those is the rest of the tier: the text carries no
  supervisor call (property 4, every byte of it), every entry is a `bti c`
  landing pad (property 1), a cell has no capability that computes another
  mapping's address — the linker patches absolute provider addresses into the
  relocated copy, not into words the module can name — and the sandbox
  `cps.rs` arms is `PROT_READ | PROT_WRITE`, never executable, so a branch into
  module-written words faults on fetch instead of running them. The group
  itself **is** checked: since 2026-12-09 every word of the branch-register
  class is either `br`/`blr`/`ret` or a refusal (`eret`/`drps` by name,
  anything else by encoding), so an indirect branch is a form the scan admitted
  rather than a word it never read. That is the argument, not a decode, and the
  plan states it as such.
- **L4 (the memory-tag store pair is read, 2026-12-15):** `stgp` stores two
  general registers and sets an allocation tag, so it is a value store, not
  one of the tag-only forms (`stg`/`stzg`/`st2g`/`stz2g`/`stgm`/`stzgm`). The
  pair mask already matched its encoding
  (`mov x5, x21; stgp x5, x6, [x0]` was refused), but nothing tested or named
  it, and the independent crosscheck decoder did not list the mnemonic. It is
  now the thirty-seventh refused form in
  `a_store_of_the_arena_base_outside_the_sp_slot_is_refused`, admitted with an
  ordinary value in `a_store_of_an_ordinary_value_is_admitted`, and the
  fixture `store-memory-tag-pair-arena-base-to-memory` holds it.
  `scripts/lfi-aarch64-crosscheck` reads `stgp` like `stp` (its first two
  operands are the sources), so `lfi-verify --selftest` holds **38 cases (10
  admitted, 28 refused)** and the crosscheck reads **compared=35 clean=11
  forbidden=22 leaves=2**; the fixture name is pinned by the same L4 shape
  check.
- **L4 (the copy aliases are followed too, 2026-12-15):** the copy pass read
  one spelling of a register copy — the 64-bit `mov` alias `orr Xd, xzr, Xm` —
  so `mov w5, w21`, `orr x5, x21, xzr`, `add x5, x21, #0` (and `adds`/`sub`/
  `subs`, with or without the `lsl #12` shift), `add x5, x21, xzr`, `sub
  x5, x21, xzr`, `add x5, x21, xzr, uxtx #0`, and the full-width bitfield
  moves behind `lsl`/`lsr`/`asr #0` cleared the state and let the copy reach a
  branch or a store admitted. `effect` now decodes each of those identities
  (the ORR shifted form with a zero operand in either position and 32- or
  64-bit, ADD/SUB immediate with a zero immediate, shifted-register with a
  zero operand and zero shift, extended-register with Rm the zero register,
  and BFM/SBFM/UBFM with `immr=0` and `imms=width-1`); a zero source clears
  the destination instead of copying, and `sp` (register 31) is still read as
  the stack pointer where the form means it. Measured:
  `a_copy_alias_is_followed_to_a_branch_and_a_store` holds **fifteen** alias
  encodings against both a `br x5` and a `str x5, [x0]`, and
  `a_non_copy_arithmetic_is_not_read_as_a_copy` holds five near misses
  (a nonzero immediate, a negation, an `orr` with no zero operand, a nonzero
  shift, and a move of the zero register) admitted; `lfi-verify --selftest`
  holds **42 cases (10 admitted, 32 refused)** with the fixtures
  `branch-through-an-orr-copy-of-the-arena-base`,
  `branch-through-a-bitfield-copy-of-the-arena-base`,
  `store-through-an-add-copy-of-the-arena-base` and
  `store-through-a-narrowed-mov-of-the-arena-base`. The crosscheck's own
  decoder follows the same aliases (`mov` of `w` registers, `orr` with a zero
  operand, `add`/`sub` with `#0` or `xzr`, and `lsl`/`lsr`/`asr #0`), so
  `scripts/lfi-aarch64-crosscheck` reads **compared=39 clean=11 forbidden=26
  leaves=2 skipped=3 mismatched=0** (28 fixtures blinded) with the four
  aarch64 real cells still clean. The same L4 shape check pins the three new
  mask lines, the test name and the four fixture names.
- **L4 (the remaining single-instruction copy aliases are followed too,
  2026-12-15):** four more identity forms cleared the state and let a copy of
  x21 reach a branch or a store admitted: `and`/`ands`/`orr xd, xn, xn` (the
  same register in both operands, 32- and 64-bit), the variable shifts
  `lsl`/`lsr`/`asr`/`ror` with the zero register as the count, `csel xd, xn,
  xn, cond` (both sources the same register), and `extr xd, xn, xm, #0` (which
  copies the second source `xm` whatever `xn` is; `ror #0` is the
  same-register spelling — measured on the aarch64 host: `extr x5, x20, x21,
  #0` returned `0x2222`). `effect` now decodes each one and returns a copy; the
  zero-register operands still write zero. Measured:
  `a_copy_alias_is_followed_to_a_branch_and_a_store` holds **seventeen**
  more encodings (thirty-two in that change) against both a `br x5` and a `str x5,
  [x0]`, and `a_non_copy_arithmetic_is_not_read_as_a_copy` adds eleven near
  misses (`and`/`orr`/`lsl` with a different second register, a `csel` with
  different sources, a nonzero rotate, an `extr` whose second source is not
  x21 or whose lsb is nonzero, `csinv`/`csinc`, and the zero-producing `bic`/
  `eor`); `lfi-verify --selftest` holds **47 cases (10 admitted, 37 refused)**
  with the fixtures `branch-through-a-logical-copy-of-the-arena-base`,
  `branch-through-an-extract-copy-of-the-arena-base`,
  `store-through-a-conditional-select-copy-of-the-arena-base`,
  `store-through-a-variable-shift-copy-of-the-arena-base` and
  `store-through-a-rotate-copy-of-the-arena-base`. The crosscheck's own
  decoder follows the same forms, so `scripts/lfi-aarch64-crosscheck` reads
  **compared=44 clean=11 forbidden=31 leaves=2 skipped=3 mismatched=0** (33
  fixtures blinded) with the four aarch64 real cells still clean. The same L4
  shape check pins the four new mask lines and the five fixture names.
- **L4 (the shifted-register zero sources are read too, 2026-12-15):** the
  logical (shifted register) group is now decoded as one class (opc, N and the
  shift), and the zero-register sources were still missed: `add`/`sub` with
  Rm=xzr and a nonzero shift was a copy (the near-miss test had wrongly listed
  `add x5, x21, xzr, lsl #1`), `add xd, xzr, xm` with zero shift copies xm, and
  `orr`/`eor` with Rm=xzr copy xn whatever the shift while `orr`/`eor` with
  Rn=xzr and a zero shift copy xm; `bic`/`bics` with Rm=xzr copy xn because
  `~0` is all ones. Measured on the aarch64 host: `add x5, x21, xzr, lsl #1`,
  `sub x5, x21, xzr, lsl #5`, `orr x5, x21, xzr, lsl #3`, `eor x5, x21, xzr`
  and `bic x5, x21, xzr` all returned `0x1234` from `x21`, while `orn` returned
  all ones and `and` with `xzr` returned zero. The alias test now holds
  **forty-four** encodings and the near-miss test **twenty** (five added and
  the misplaced `add ... lsl #1` moved to the aliases); `lfi-verify --selftest`
  holds **51 cases (10 admitted, 41 refused)** with the fixtures
  `branch-through-an-eor-copy-of-the-arena-base`,
  `branch-through-a-shifted-zero-copy-of-the-arena-base`,
  `store-through-a-bic-copy-of-the-arena-base` and
  `store-through-an-extended-zero-copy-of-the-arena-base`. The crosscheck's
  own decoder follows the same rules (including the optional shift tokens),
  so `scripts/lfi-aarch64-crosscheck` reads **compared=48 clean=11
  forbidden=35 leaves=2 skipped=3 mismatched=0** (37 fixtures blinded) with
  the four aarch64 real cells still clean. The same L4 shape check pins the
  new mask lines and the four fixture names.
- **L4 (the always-true conditional selects are read too, 2026-12-15):** a
  conditional select with condition `al` or `nv` is always true, so all four
  operations (`csel`, `csinc`, `csinv`, `csneg`) copy their first source
  whatever the second source is. Measured on the aarch64 host: `csel`, `csinc`,
  `csinv` and `csneg` with `al` or `nv` all returned the first source's value
  (`0x1234`) in 64-bit and 32-bit forms. The copy pass now decodes the whole
  conditional-select group with condition `0xE` or `0xF` in either width (and
  keeps the earlier same-register `csel` rule). The alias test now holds
  **fifty-four** encodings and the near-miss test **twenty-three** (a
  nonzero-condition `csneg` and two `al`/`nv` selects with a zero first source
  added). `lfi-verify --selftest` holds **53 cases (10 admitted, 43 refused)**
  with the fixtures `branch-through-an-al-select-copy-of-the-arena-base` and
  `store-through-an-nv-select-copy-of-the-arena-base`. The crosscheck's own
  decoder follows the same `al`/`nv` rule, so `scripts/lfi-aarch64-crosscheck`
  reads **compared=50 clean=11 forbidden=37 leaves=2 skipped=3 mismatched=0**
  (39 fixtures blinded) with the four aarch64 real cells still clean. The same
  L4 shape check pins the new mask, condition check and the two fixture names.
- **L4 (a zero multiplicand copies the addend, 2026-12-15):** in the
  data-processing (3 source) multiply-add/sub group, a zero multiplicand (Rn or
  Rm = the zero register) makes the product zero, so `madd`/`msub` and the long
  `smaddl`/`smsubl`/`umaddl`/`umsubl` copy their addend Ra whatever the other
  factor is. Measured on the aarch64 host: all six returned the addend's value
  (`0x1234`) in 64-bit and 32-bit forms, in both zero-operand positions, while
  the high-half multiplies `smulh`/`umulh` returned zero with a zero factor.
  The copy pass now decodes that group with op31 in `{0, 1, 5}` (the last two
  only in the 64-bit form) and a zero Rn or Rm. The alias test now holds
  **sixty-seven** encodings and the near-miss test **twenty-seven** (a nonzero
  product, a zero addend and both high-half multiplies added).
  `lfi-verify --selftest` holds **55 cases (10 admitted, 45 refused)** with the
  fixtures `branch-through-a-multiply-add-copy-of-the-arena-base` and
  `store-through-a-multiply-sub-copy-of-the-arena-base`. The crosscheck's own
  decoder follows the same rule, so `scripts/lfi-aarch64-crosscheck` reads
  **compared=52 clean=11 forbidden=39 leaves=2 skipped=3 mismatched=0**
  (41 fixtures blinded) with the four aarch64 real cells still clean. The same
  L4 shape check pins the new mask, op31 condition and the two fixture names.
- **L4 (a vector register may not receive the arena base, 2026-12-16):** the
  copy pass follows general registers and the `sp`-relative slots, so a move
  of x18/x21 into a SIMD/FP register used to clear the state and admit a later
  SIMD store of it. `vector_copy_source` now decodes the general-to-FP forms —
  `fmov` (`Sd`/`Dd`/`Vd.D[1]`), `ins (general)`, `dup (general)` at every
  width, and the SVE scalar `dup`/`insr` — and the scan refuses the move when
  the source is either named register or a copy of one (measured: all ten
  encodings, assembled with `aarch64-linux-gnu-as` and read back with
  `objdump`, refused with `into a vector register`; a move of an ordinary
  value admitted). `lfi-verify --selftest` holds **59 cases (10 admitted, 49
  refused)** with four new fixtures (`branch-through-a-vector-copy-of-the-arena-base`,
  `store-through-a-vector-dup-of-the-arena-base`,
  `store-through-an-sve-vector-copy-of-the-arena-base`,
  `store-through-an-sve-insr-of-the-arena-base`), and the crosscheck's own
  decoder refuses the same moves as `bad` (its `fmov`/`dup`/`insr`/vector
  `mov` operand rule), so `scripts/lfi-aarch64-crosscheck` reads
  **compared=56 clean=11 forbidden=43 leaves=2 skipped=3 mismatched=0**
  (45 fixtures blinded) with the four aarch64 real cells still clean. The
  same L4 shape check pins the new masks, the function name and the four
  fixture names. A value loaded into a vector register from memory stays in the
  general gap below: the pass has no memory model for it.
- **L4 (a copy survives an unrelated load or store, 2026-12-16):** the copy pass
  cleared the whole state on every word it did not decode, so an ordinary load
  or store between a copy and a branch laundered it: `mov x5, x21; ldr x6,
  [x0]; br x5` was admitted because the load wiped x5's provenance. `effect`
  now decodes the plain load/store forms just far enough to name the general
  registers they write: the integer loads and stores in every size and
  addressing form (unsigned offset, unscaled, post/pre-index, unprivileged and
  register offset), the literal loads, and the pair loads/stores. A load
  writes its destination (and its base when the addressing mode writes back,
  or for a pair), so a load into another register leaves the copy live; a
  store writes only its write-back base and drops the tracked `sp` slots,
  because a store through an unknown base can alias them. The vector-load
  spellings stay undecoded (`prfm`/`prfum` are decoded in the bullet below),
  and the five-class address masks live in the L4 shape check. Measured: `a_copy_survives_an_unrelated_load_or_store`
  refuses `br x5` after thirteen unrelated load/store words (including
  post/pre-index, register-offset, literal and pair forms) and admits a load
  or write-back that overwrites x5 itself; `a_copy_chain_ends_at_an_undecoded_word`
  now uses `ldr q0, [x0]` (a vector load, still undecoded) and stays admitted;
  `cargo test -p avm-exec --lib` **111 passed**. `lfi-verify --selftest` holds
  **63 cases (10 admitted, 53 refused)** with four new fixtures
  (`branch-through-a-copy-after-an-unrelated-load`,
  `branch-through-a-copy-after-a-post-index-load`,
  `branch-through-a-copy-after-an-unrelated-store`,
  `branch-through-a-copy-after-a-pair-load`), and the crosscheck's own decoder
  follows the same register-write rule, so `scripts/lfi-aarch64-crosscheck`
  reads **compared=60 clean=11 forbidden=47 leaves=2 skipped=3 mismatched=0**
  (49 fixtures blinded) with the four aarch64 real cells still clean. The
  same L4 shape check pins `Registers { mask: u32, store: bool }`, the new
  test name, the new masks and the four fixture names.
- **L4 (a prefetch writes no register, 2026-12-16):** `prfm` and `prfum`
  were undecoded, so a prefetch cleared the whole state and laundered a copy:
  `mov x5, x21; prfm pldl1keep, [x0]; br x5` was admitted. `effect` now
  decodes the prefetch forms (unsigned-offset `prfm`, unscaled `prfum`,
  register-offset `prfm` and the PC-relative literal `prfm`) as `Inert`, since
  none writes a general-purpose register or a write-back base. Measured with
  `aarch64-linux-gnu-as`/`objdump`: `a_copy_survives_an_unrelated_load_or_store`
  refuses `br x5` after all four encoding forms; `cargo test -p avm-exec --lib`
  **111 passed**. `lfi-verify --selftest` holds **65 cases (10 admitted, 55
  refused)** with two new fixtures
  (`branch-through-a-copy-after-a-prefetch`,
  `branch-through-a-copy-after-an-unscaled-prefetch`), and the crosscheck's
  own decoder keeps the copy map across `prfm`/`prfum`, so
  `scripts/lfi-aarch64-crosscheck` reads **compared=62 clean=11 forbidden=49
  leaves=2 skipped=3 mismatched=0** (51 fixtures blinded) with the four
  aarch64 real cells still clean. The same L4 shape check pins the four
  prefetch class masks and the two fixture names. The vector-load spellings
  stay undecoded, and the general memory gap below is unchanged.
- **L4 (a memory-tag store writes a tag, not a register, 2026-12-16):** the
  tag-only stores (`stzgm`/`stgm` and the `stg`/`stzg`/`st2g`/`stz2g` offset,
  post-index and pre-index forms) were undecoded, so a tag store cleared the
  whole state and laundered a copy: `mov x5, x21; stg x0, [x1]; br x5` was
  admitted. `effect` now decodes all six store forms as `Registers` with an
  empty mask (or the write-back base for post/pre-index), because they write
  tag memory, not the register's value; `ldg`/`ldgm` share the class and stay
  undecoded. Measured with `aarch64-linux-gnu-as`/`objdump`: the six encodings
  and the post/pre-index write-back forms are added to
  `a_copy_survives_an_unrelated_load_or_store`, and a write-back through x5 is
  admitted; `cargo test -p avm-exec --lib` **111 passed**. `lfi-verify
  --selftest` holds **68 cases (11 admitted, 57 refused)** with three new
  fixtures (`branch-through-a-copy-after-a-memory-tag-store`,
  `branch-through-a-copy-after-a-post-index-memory-tag-store`,
  `branch-through-a-copy-after-a-writeback-memory-tag-store`), and the
  crosscheck's own decoder reads the six forms like a store (dropping spills and
  a write-back base), so `scripts/lfi-aarch64-crosscheck` reads
  **compared=65 clean=12 forbidden=51 leaves=2 skipped=3 mismatched=0**
  (53 fixtures blinded) with the four aarch64 real cells still clean. The same
  L4 shape check pins the class mask, the tag-class and tag-mode lines and the
  three fixture names. The general memory gap below is unchanged.
- **L4 (an exclusive or ordered load/store keeps a copy alive, 2026-12-16):**
  the exclusive and ordered load/store forms were undecoded, so `mov x5, x21;
  ldxr x6, [x0]; br x5` and `stxr w6, x0, [x1]` cleared the state and
  laundered the copy. `effect` now decodes the class (mask `0x3FE0_0000`,
  dropping the size and the acquire/release bit; a single form is `0x7C00 ==
  0x7C00`): `ldxr`/`ldaxr` and `ldar`/`ldlar` write Rt, `ldxp`/`ldaxp` write
  Rt and Rt2, `stxr`/`stlxr`/`stxp`/`stlxp` write the status register Ws, and
  `stlr`/`stllr` write no general register. A store drops the tracked slots
  like any other store. Measured with `aarch64-linux-gnu-as`/`objdump`: the
  fourteen encodings join `a_copy_survives_an_unrelated_load_or_store` and four
  writes of x5 (status or load) join the ending loop; `cargo test -p avm-exec
  --lib` **111 passed**. `lfi-verify --selftest` holds **72 cases (12 admitted,
  60 refused)** with four new fixtures
  (`branch-through-a-copy-after-an-exclusive-load`,
  `branch-through-a-copy-after-a-load-acquire`,
  `branch-through-a-copy-after-an-exclusive-store`,
  `branch-through-a-copy-after-an-exclusive-status-write`), and the
  crosscheck's own decoder follows the same writes, so
  `scripts/lfi-aarch64-crosscheck` reads **compared=69 clean=13 forbidden=54
  leaves=2 skipped=3 mismatched=0** (56 fixtures blinded) with the four aarch64
  real cells still clean. The same L4 shape check pins the class mask, the
  single-form check, the load-class match and the four fixture names. The
  atomic read-modify-write, 64-byte block and unprivileged-release forms stay
  undecoded, and the general memory gap below is unchanged.
- **L4 (an atomic read-modify-write or compare-and-swap keeps a copy alive, 2026-12-16):**
  the LSE atomic read-modify-write forms (`swp` and `ldadd`/`stadd`,
  `ldclr`/`stclr`, `ldeor`/`steor`, `ldset`/`stset`, `ldsmax`/`stsmax`,
  `ldsmin`/`stsmin`, `ldumax`/`stumax`, `ldumin`/`stumin`, with or without
  acquire/release) and the compare-and-swap forms (`cas`/`casp`, every size
  and ordering) were undecoded, so `mov x5, x21; ldadd x0, x6, [x1]; br x5`
  cleared the state and laundered the copy. `effect` now decodes the LSE class
  (`word & 0x3F20_0C00 == 0x3820_0000`, opcode bits 15:12 in `0..=8`) as
  writing Rt (bits 4:0; the store-only `st*` spellings have Rt = 31, the zero
  register) and storing; `cas` (`word & 0x3FE0_7C00` matches `0x08A0_7C00` or
  `0x08E0_7C00`) writes Ws (bits 20:16), the register the old value lands in on
  failure, and `casp` (full mask `0xFFE0_7C00`, matched before the exclusive
  block because `stxp`/`ldxp` share its class bits) writes the Ws pair (Rs and
  Rs+1). Measured on the aarch64 host with `aarch64-linux-gnu-as`/`objdump` and
  a native probe: `cas x1, x2, [mem]` with a mismatch left the old memory value
  in Ws and `casp` did the same for the Ws pair; `swp`/`ldadd` returned the old
  value in Rt and left Rs unchanged; `stadd` wrote no GPR. `block_store_sources`
  gained the opcode check (`matches!((word >> 12) & 0xF, 9..=11)`) its own
  comment already assumed — the class mask alone also matched the `swp` opcode
  (0x8), which read a swap's Rt and the following seven registers as a 64-byte
  block store and made `swp x0, x5, [x1]` refuse as a store of x5.
  `cargo test -p avm-exec --lib` **111 passed**. `lfi-verify --selftest` holds
  **78 cases (14 admitted, 64 refused)** with six new fixtures
  (`branch-through-a-copy-after-an-atomic-load`,
  `branch-through-a-copy-after-an-atomic-swap`,
  `branch-through-a-copy-after-a-compare-swap`,
  `branch-through-a-copy-after-a-compare-swap-pair`,
  `branch-through-a-copy-after-an-atomic-destination-write`,
  `branch-through-a-copy-after-a-compare-swap-write`), and the
  crosscheck's own decoder follows the same writes, so
  `scripts/lfi-aarch64-crosscheck` reads **compared=75 clean=15 forbidden=58
  leaves=2 skipped=3 mismatched=0** (60 fixtures blinded) with the four aarch64
  real cells still clean. The same L4 shape check pins the pair `ws` mask, the
  `block_store_sources` opcode check and the six fixture names. The 64-byte
  block and unprivileged-release forms stay undecoded in the copy pass, and the
  general memory gap below is unchanged.
- **L4 (a memory-tag load keeps a copy alive, 2026-12-16):** the tag loads
  `ldg` and `ldgm` (tag classes 1 and 3, mode 0) share the memory-tag class
  with the tag stores but were left undecoded, so `mov x5, x21; ldg x6, [x0];
  br x5` cleared the state and laundered the copy. `effect` now decodes them
  as writing Rt only (`Registers { mask: 1 << rt, store: false }`; Rt = 31 is
  `Inert`), with no write-back base, so a copy in another register stays live
  across them and a load into the copy's own register ends it. The fixture
  `branch-through-a-copy-after-a-memory-tag-load` and
  `branch-through-a-copy-after-a-memory-tag-load-multiple` are refused, and
  `branch-through-a-copy-after-a-memory-tag-load-write` (`ldg x5, [x0]`) is
  admitted; `a_copy_survives_an_unrelated_load_or_store` adds `ldg`/`ldgm` to
  its surviving encodings and `ldg x5`/`ldgm x5` to the writes that end the
  copy. `lfi-verify --selftest` holds **81 cases (15 admitted, 66 refused)**,
  and `scripts/lfi-aarch64-crosscheck` reads **compared=78 clean=16
  forbidden=60 leaves=2 skipped=3 mismatched=0** (62 fixtures blinded) with
  the four aarch64 real cells still clean. The same L4 shape check pins the
  three fixture names and the tag load condition.
- **L4 (an unprivileged acquire or release keeps a copy alive, 2026-12-16):**
  the unprivileged acquire/release forms (FEAT_LRCPC) were undecoded in the
  copy pass, so `mov x5, x21; ldapur x6, [x0, #8]; br x5` cleared the state
  and laundered the copy. `effect` now decodes the six loads (`ldapur`,
  `ldapurb`, `ldapurh`, `ldapursb`, `ldapursh`, `ldapursw`) as writing Rt only
  (Rt = 31 is `Inert`) and the three stores (`stlur`, `stlurb`, `stlurh`) as
  writing no general-purpose register and storing to memory; their class is
  kept apart from the unscaled forms by the unprivileged bit. The fixtures
  `branch-through-a-copy-after-an-unprivileged-acquire-load` and
  `branch-through-a-copy-after-an-unprivileged-release-store` are refused, and
  `branch-through-a-copy-after-an-unprivileged-acquire-load-write`
  (`ldapur x5, [x0, #8]`) is admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the seven loads and four
  stores to its surviving encodings and `ldapur x5`/`ldapursw x5` to the
  writes that end the copy. `lfi-verify --selftest` holds **84 cases (16
  admitted, 68 refused)**, and `scripts/lfi-aarch64-crosscheck` reads
  **compared=81 clean=17 forbidden=62 leaves=2 skipped=3 mismatched=0**
  (64 fixtures blinded) with the four aarch64 real cells still clean. The same
  L4 shape check pins the new class match and the three fixture names.
- **L4 (a 64-byte block form keeps a copy alive, 2026-12-16):** the LS64
  block forms were undecoded in the copy pass, so `mov x5, x21; st64b x8,
  [x1]; br x5` cleared the state and laundered the copy. `effect` now decodes
  `ld64b` as writing the eight registers starting at Rt (bits 4:0) and no
  base, and `st64b`/`st64bv`/`st64bv0` as storing to memory and writing the
  status register Ws (bits 20:16; the zero register when 31); the opcode field
  is checked because the class shares bits with `swp`. The fixtures
  `branch-through-a-copy-after-a-64-byte-store` and
  `branch-through-a-copy-after-a-64-byte-load` are refused, and
  `branch-through-a-copy-after-a-64-byte-store-write` (`st64bv x5, x8, [x1]`)
  and `branch-through-a-copy-after-a-64-byte-load-write` (`ld64b x5, [x0]`)
  are admitted; `a_copy_survives_an_unrelated_load_or_store` adds the block
  loads and stores to its surviving encodings (with a block that does not name
  x5, which property 4 refuses as a store) and the status and block writes to
  the writes that end the copy. `lfi-verify --selftest` holds **88 cases (18
  admitted, 70 refused)**, and `scripts/lfi-aarch64-crosscheck` reads
  **compared=85 clean=19 forbidden=64 leaves=2 skipped=3 mismatched=0**
  (66 fixtures blinded) with the four aarch64 real cells still clean. The same
  L4 shape check pins the load class and the four fixture names.
- **L4 (a SIMD/FP load or store keeps a copy alive, 2026-12-16):** the
  SIMD/FP load/store forms were undecoded in the copy pass, so `mov x5, x21;
  ldr q0, [x0]; br x5` dropped the whole state and admitted the branch. The
  class is the V bit (26) set: unsigned offset (`0x3D00_0000`), the register
  forms (unscaled, post-index, pre-index and register offset, `0x3C00_0000`
  with the mode bit 10 marking the pre/post-index write-back), the pair forms
  (`0x2C40_0000` load and `0x2C00_0000` store) and the literal load
  (`0x1C00_0000`). These forms touch vector registers, so a load writes no
  general-purpose register; a store writes no general-purpose register and
  drops the tracked slots; a pre/post-index or pair form counts its base as
  written (as the integer pair decode does), so a write-back through the
  copied register ends the copy. `lfi-verify --selftest` holds **93 cases (20
  admitted, 73 refused)**, with `branch-through-a-copy-after-a-vector-load`,
  `branch-through-a-copy-after-a-vector-store` and
  `branch-through-a-copy-after-a-vector-pair-load` refused and
  `branch-through-a-copy-after-a-vector-load-write` and
  `branch-through-a-copy-after-a-vector-store-write` admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the vector load/store
  encodings to its surviving words and the vector write-backs and pairs to the
  writes that end the copy; `a_copy_chain_ends_at_an_undecoded_word` now uses
  an SVE load (`ld1b z0.b, p0/z, [x0]`, still undecoded) and stays admitted.
  `scripts/lfi-aarch64-crosscheck` reads **compared=90 clean=21 forbidden=67
  leaves=2 skipped=3 mismatched=0** (69 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the four masks and
  the five fixture names.
- **L4 (an SVE load or store keeps a copy alive, 2026-12-16):** the SVE
  load/store forms were undecoded in the copy pass, so `mov x5, x21; ld1b
  z0.b, p0/z, [x0]; br x5` dropped the whole state and admitted the branch.
  The SVE group has bits 28..25 = 0010, and its memory space is bits 31..29 =
  100..111 (mask `0x9E00_0000 == 0x8400_0000`). A sample of 400,000 words in
  that mask disassembles only to SVE loads, stores and prefetches; stores are
  the op0 111 half (bits 30..29 both set, mask `0x6000_0000 == 0x6000_0000`),
  and a store drops the tracked slots. These forms write vector or predicate
  registers and no general-purpose register, and the SVE prefetches
  (`prfb`/`prfd`/`prfh`/`prfw`) write no register and keep the slots.
  `lfi-verify --selftest` holds **99 cases (20 admitted, 79 refused)**, with
  `branch-through-a-copy-after-an-sve-load`,
  `branch-through-a-copy-after-an-sve-store`,
  `branch-through-a-copy-after-an-sve-vector-load`,
  `branch-through-a-copy-after-an-sve-vector-store`,
  `branch-through-a-copy-after-an-sve-gather-load` and
  `branch-through-a-copy-after-an-sve-prefetch` refused;
  `a_copy_survives_an_unrelated_load_or_store` adds the SVE load/store and
  prefetch encodings to its surviving words, and
  `a_copy_chain_ends_at_an_undecoded_word` now uses the non-memory SVE word
  `cntb x0` (`0x0420_E3E0`). `scripts/lfi-aarch64-crosscheck` reads
  **compared=96 clean=21 forbidden=73 leaves=2 skipped=3 mismatched=0** (75
  fixtures blinded) with the four aarch64 real cells still clean. The L4 shape
  check pins the two masks and the six fixture names.
- **L4 (the SVE scalar forms keep a copy alive, 2026-12-16):** the non-memory
  SVE scalar forms that write a general-purpose register were undecoded in the
  copy pass, so `mov x5, x21; cntb x6; br x5` dropped the whole state and
  admitted the branch. `effect` now decodes the count family (`cntb`/`cnth`/
  `cntw`/`cntd`), the scalar increment/decrement family (`inc*`/`dec*` and the
  saturating `sqinc*`/`sqdec*`/`uqinc*`/`uqdec*`), the predicate count and
  first/last-element forms (`cntp`, `incp`/`decp`, `sqincp`/`sqdecp`,
  `uqincp`/`uqdecp`, `firstp`/`lastp`, and the GPR-destination scalar
  `lasta`/`lastb`/`clasta`/`clastb`), the address arithmetic (`rdvl`/`rdsvl`,
  and `addvl`/`addpl`/`addsvl`/`addspl`) and the compare-and-terminate pair
  (`ctermeq`/`ctermne`, which read two GPRs and write flags only). The count,
  predicate and last-element forms write `bits 4:0` (register 31 is the zero
  register there, so it is `Inert`); the address forms with a zero immediate
  are *copies* of the source `Rn` (bits 20:16), because a zero immediate is an
  identity and would otherwise launder the copy, while a nonzero immediate
  writes the destination (register 31 there is `sp`, so it drops the tracked
  slots). Each mask was checked against objdump over every word it matches. The
  vector and predicate SVE arithmetic stayed undecoded in that revision (it is
  decoded in the bullet below). `lfi-verify --selftest`
  holds **107 cases (22 admitted, 85 refused)**, with
  `branch-through-a-copy-after-an-sve-scalar-count`,
  `branch-through-a-copy-after-an-sve-predicate-count`,
  `branch-through-a-copy-after-an-sve-last-element`,
  `branch-through-a-copy-after-an-sve-address-add`,
  `branch-through-a-copy-after-an-sve-zero-address-add` and
  `branch-through-a-copy-after-an-sve-conditional-terminate` refused, and
  `branch-through-a-copy-after-an-sve-scalar-write` and
  `branch-through-a-copy-after-an-sve-address-add-write` admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the new encodings to its
  surviving and overwriting words, the new unit test
  `an_sve_address_add_with_zero_immediate_copies` checks the zero-immediate
  copy in both directions, and `a_copy_chain_ends_at_an_undecoded_word` then
  used the non-memory SVE vector word `add z0.b, z0.b, z1.b` (`0x0421_0000`),
  replaced in the bullet below once that form was decoded.
  `scripts/lfi-aarch64-crosscheck` reads **compared=104 clean=23 forbidden=79
  leaves=2 skipped=3 mismatched=0** (81 fixtures blinded) with the four aarch64
  real cells still clean. The L4 shape check pins the family masks, the
  zero-immediate copy expression and the eight fixture names.
- **L4 (the SVE vector and predicate forms keep a copy alive, 2026-12-16):**
  the remaining non-memory SVE forms were undecoded in the copy pass, so `mov
  x5, x21; add z0.b, z0.b, z1.b; br x5` dropped the whole state and admitted
  the branch. The SVE group has bits 28..25 = 0010 and bit 31 clear for these
  forms (mask `0x9E00_0000 == 0x0400_0000`), after the general-purpose-writing
  scalar masks above match first. A sample of 1.2 million words in that space
  disassembles only to these forms or to undefined encodings, and every
  general-register operand in it (`whilelt`, `index`, `psel`, `mov`, ...) is a
  read, so `effect` decodes them as writing no general-purpose register and a
  copy stays live. The fixtures
  `branch-through-a-copy-after-an-sve-vector-arithmetic`,
  `branch-through-a-copy-after-an-sve-predicate-form` and
  `branch-through-a-copy-after-an-sve-vector-read` are refused;
  `a_copy_survives_an_unrelated_load_or_store` adds the SVE vector and
  predicate encodings to its surviving words, and
  `a_copy_chain_ends_at_an_undecoded_word` now uses the SIMD/FP vector
  arithmetic word `add v0.4s, v0.4s, v1.4s` (`0x4EA1_8400`), which stays
  undecoded. `lfi-verify --selftest` holds **110 cases (22 admitted, 88
  refused)**, and `scripts/lfi-aarch64-crosscheck` reads **compared=107
  clean=23 forbidden=82 leaves=2 skipped=3 mismatched=0** (84 fixtures
  blinded) with the four aarch64 real cells still clean. The L4 shape check
  pins the mask and the three fixture names.
- **L4 (the SIMD/FP non-memory forms keep a copy alive, 2026-12-16):** the
  SIMD/FP non-memory forms were undecoded in the copy pass, so `mov x5, x21;
  add v0.4s, v0.4s, v1.4s; br x5` dropped the whole state and admitted the
  branch. The group has bits 28..25 = 0111 or 1111 (mask `0x0E00_0000 ==
  0x0E00_0000`, bits 27..25 = 111), after the memory and SVE classes above.
  Its general-register-writing forms are decoded first and write bits 4:0:
  the advanced SIMD copy forms `umov`/`smov` and the `mov` alias
  (`0xBFE0_FC00 == 0x0E00_3C00` or `0x0E00_2C00`), the scalar FP one-source
  class (`0x7F20_FC00 == 0x1E20_0000`) with a general-register destination
  opcode (`fcvtns`/`fcvtnu`/`fcvtas`/`fcvtau`/`fcvtps`/`fcvtpu`/`fcvtms`/
  `fcvtmu`/`fcvtzs`/`fcvtzu` to integer, `fmov` to GPR and `fjcvtzs`), and
  the fixed-point conversion class (`0x7F20_0000 == 0x1E00_0000`) with
  `fcvtzs`/`fcvtzu` (opcode 0x18 or 0x19). Register 31 is the zero register in
  these, so a destination of 31 is inert. Every other form in the group writes
  vector, predicate or FP registers or flags and no general-purpose register,
  and the forms that read one (`dup`, `ins`, `scvtf`, ...) only read it; the
  rest is decoded as writing no general-purpose register. `objdump` over every
  word of the `umov`/`smov` classes (65,536 each), the scalar FP one-source
  class (262,144) and the fixed-point class at one scale (262,144) shows these
  are the only forms in the group whose first operand is a general-purpose
  register, and a 500,000-word sample of the whole group agrees. The fixtures
  `branch-through-a-copy-after-a-simd-vector-arithmetic`,
  `branch-through-a-copy-after-a-scalar-fp-form`,
  `branch-through-a-copy-after-a-vector-to-gpr-move`,
  `branch-through-a-copy-after-a-fp-to-gpr-conversion` and
  `branch-through-a-copy-after-a-fixed-point-conversion` are refused, and
  `branch-through-a-copy-after-a-vector-to-gpr-move-write`,
  `branch-through-a-copy-after-a-fp-to-gpr-conversion-write` and
  `branch-through-a-copy-after-a-fixed-point-conversion-write` are admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the SIMD/FP encodings to
  its surviving and overwriting words, and
  `a_copy_chain_ends_at_an_undecoded_word` now uses the permanently undefined
  word `0x0000_0000`, which stays undecoded. `lfi-verify --selftest` holds
  **118 cases (25 admitted, 93 refused)**, and `scripts/lfi-aarch64-crosscheck`
  reads **compared=115 clean=26 forbidden=87 leaves=2 skipped=3
  mismatched=0** (89 fixtures blinded) with the four aarch64 real cells still
  clean. The L4 shape check pins the five masks and the eight fixture names.
- **L4 (the carry-add and conditional-compare forms keep a copy alive,
  2026-12-16):** the add/subtract-with-carry forms (`adc`/`adcs`/`sbc`/`sbcs`,
  also spelled `ngc`/`ngcs` when Rn is the zero register) and the conditional
  compares (`ccmp`/`ccmn`, register and immediate) were undecoded in the copy
  pass, so `mov x5, x21; adc x6, x1, x2; br x5` and `mov x5, x21; ccmp x0, x1,
  #0, eq; br x5` dropped the whole state and admitted the branch. The carry
  forms have fixed bits 0x1FE0_FC00 == 0x1A00_0000 and write bits 4:0 (a
  destination of 31 is the zero register and writes nothing); `objdump` over
  every word of that class (262,144) shows only `adc`/`adcs`/`sbc`/`sbcs` and
  their `ngc`/`ngcs` aliases. The conditional compares have fixed bits
  0x3FE0_0410 == 0x3A40_0000 and write the flags only; a 60,000-word sample of
  the class disassembles only to `ccmp`/`ccmn`. The fixtures
  `branch-through-a-copy-after-an-add-with-carry` and
  `branch-through-a-copy-after-a-conditional-compare` are refused, and
  `branch-through-a-copy-after-an-add-with-carry-write` is admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the carry and
  conditional-compare encodings to its surviving and overwriting words.
  `lfi-verify --selftest` holds **121 cases (26 admitted, 95 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=118 clean=27 forbidden=89
  leaves=2 skipped=3 mismatched=0** (91 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the two masks and
  the three fixture names.
- **L4 (the flag-manipulation forms keep a copy alive, 2026-12-16):** the
  flag-manipulation forms `rmif` (FEAT_FlagM) and `setf8`/`setf16` (FEAT_FlagM2)
  were undecoded in the copy pass, so `mov x5, x21; rmif x6, #4, #0; br x5` and
  `mov x5, x21; setf8 w6; br x5` dropped the whole state and admitted the
  branch. They read a general register and write only the condition flags.
  `rmif` has fixed bits 0xFFE0_7C00 == 0xBA00_0400 (its imm6, Rn and mask
  fields are the only free bits), and `setf8`/`setf16` have fixed bits
  0xFFFF_FC00 == 0x3A00_0800 and 0x3A00_4800 (only Rn is free). `objdump` over
  every word of the `rmif` class (32,768) shows only `rmif`, and over every
  `setf8`/`setf16` word (64) only the two forms. The fixtures
  `branch-through-a-copy-after-a-flag-manipulation` and
  `branch-through-a-copy-after-a-setf` are refused;
  `a_copy_survives_an_unrelated_load_or_store` adds the three encodings to its
  surviving words.
  `lfi-verify --selftest` holds **123 cases (26 admitted, 97 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=120 clean=27 forbidden=91
  leaves=2 skipped=3 mismatched=0** (93 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the three masks and
  the two fixture names.
- **L4 (system-encoded general-register writes no longer launder a copy,
  2026-12-16):** the system-group rule treated every `0xD5` word as inert, but
  three admitted system encodings write a general register. `chkfeat x16` is
  the hint-space word `0xD503251F` and replaces x16 with the feature status;
  `gcspopm Xt` (`0xD50B7720 | Rt`) and `gcsss2 Xt` (`0xD50B7760 | Rt`) are
  SYS aliases (`sys #3, C7, C7, #1/#3`) that write the popped or switched
  guarded-stack address into Xt. So `mov x16, x21; chkfeat x16; br x16`,
  `mov x5, x21; gcspopm x5; br x5` and `mov x5, x21; gcsss2 x5; br x5` were
  admitted. The guarded-stack stores `gcspushm` (`0xD50B7700 | Rt`) and
  `gcsss1` (`0xD50B7740 | Rt`) read their operand and write memory, so they
  are decoded as stores that drop the tracked `sp` slots. A full enumeration
  of the four allowed system 12-bit prefixes (16,384 words) shows these are
  the only general-register or memory writes among the admitted system words;
  the other `sys #3, C7, …` words and the prediction-restriction aliases only
  read their register. The fixtures
  `branch-through-a-copy-after-a-chkfeat`/`-gcs-pop`/`-gcs-switch`/`-gcs-push`
  are refused and the three `-write` fixtures are admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the five encodings to its
  surviving words and the two register-writing forms to its overwriting words.
  `lfi-verify --selftest` holds **130 cases (29 admitted, 101 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=127 clean=30 forbidden=95
  leaves=2 skipped=3 mismatched=0** (97 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the two masks and
  the seven fixture names.
- **L4 (authenticated loads no longer clear a copy, 2026-12-16):** the
  authenticated loads `ldraa`/`ldrab` (FEAT_PAuth) were undecoded in the copy
  pass, so `mov x5, x21; ldraa x6, [x0]; br x5` cleared the whole state and
  admitted the branch. They have fixed bits 0xFF60_0400 == 0xF820_0400 (bit 23
  selects LDRAA or LDRAB, bit 11 selects the pre-index write-back, imm9 is in
  bits 20:12, Rn in bits 9:5 and Rt in bits 4:0). They load from memory and
  write Rt (31 is the zero register), and the pre-index form also writes its
  base Rn (31 is `sp`, which drops the tracked slots). `objdump` over every
  word of the class (2,097,152) shows only `ldraa` and `ldrab` (1,048,576
  each). The fixtures `branch-through-a-copy-after-an-authenticated-load` and
  `branch-through-a-copy-after-an-authenticated-load-b` are refused, and
  `branch-through-a-copy-after-an-authenticated-load-write` and
  `branch-through-a-copy-after-an-authenticated-load-writeback` are admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the two surviving encodings
  and the two overwriting encodings. `lfi-verify --selftest` holds **134 cases
  (31 admitted, 103 refused)**, and `scripts/lfi-aarch64-crosscheck` reads
  **compared=131 clean=32 forbidden=97 leaves=2 skipped=3 mismatched=0** (99
  fixtures blinded) with the four aarch64 real cells still clean. The L4 shape
  check pins the mask and the four fixture names. A later unit corrects the
  mask to `0xFF20_0400`: bit 22 is the sign bit of the 10-bit signed offset,
  not a fixed bit (see the negative-offset authenticated-load bullet below).
- **L4 (acquire loads no longer clear a copy, 2026-12-16):** the acquire
  loads `ldapr`/`ldaprb`/`ldaprh` (FEAT_LRCPC2) were undecoded in the copy
  pass, so `mov x5, x21; ldapr x6, [x0]; br x5` cleared the whole state and
  admitted the branch. They have fixed bits 0x3FFF_FC00 == 0x38BF_C000 (bits
  31:30 select the size, Rn is bits 9:5 and Rt bits 4:0) and no write-back.
  They load from memory and write Rt (31 is the zero register), and a load
  leaves the tracked `sp` slots live. `objdump` over every word of the class
  (4,096) shows only `ldapr` (2,048), `ldaprb` (1,024) and `ldaprh` (1,024).
  The fixtures `branch-through-a-copy-after-an-acquire-load` is refused and
  `branch-through-a-copy-after-an-acquire-load-write` is admitted;
  `a_copy_survives_an_unrelated_load_or_store` adds the three surviving
  encodings and the three overwriting encodings. `lfi-verify --selftest` holds
  **136 cases (32 admitted, 104 refused)**, and `scripts/lfi-aarch64-crosscheck`
  reads **compared=133 clean=33 forbidden=98 leaves=2 skipped=3 mismatched=0**
  (100 fixtures blinded) with the four aarch64 real cells still clean. The L4
  shape check pins the mask and the two fixture names.
- **L4 (exception generation no longer clears a copy, 2026-12-16):** the
  exception-generation group (bits 31:24 = 0xD4: `brk`, `hlt`, `dcps1`-
  `dcps3`, the TME forms `tenter`/`tcancel`, and undefined encodings between
  them) was undecoded in the copy pass, so `mov x5, x21; brk #0; br x5`
  cleared the whole state and admitted the branch. `svc`/`hvc`/`smc` are
  refused by the scan; every other word of the class writes no general-purpose
  register, so the class is decoded as Inert. A sample across the group's
  `opc`/`op2`/`LL` fields disassembles only to those forms and `.inst`. The
  fixtures `branch-through-a-copy-after-a-break` and
  `branch-through-a-copy-after-a-halt` are refused;
  `a_copy_survives_an_unrelated_load_or_store` adds `brk`, `hlt` and `dcps3`.
  `lfi-verify --selftest` holds **138 cases (32 admitted, 106 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=135 clean=33 forbidden=100
  leaves=2 skipped=3 mismatched=0** (102 fixtures blinded) with the four
  aarch64 real cells still clean. The L4   shape check pins the mask and the two fixture names.
- **L4 (SME ZA memory no longer clears a copy, 2026-12-16):** the SME ZA
  memory forms (`ld1b`/`ld1h`/`ld1w`/`ld1d` and `st1b`/`st1h`/`st1w`/`st1d`
  into a ZA tile slice) were undecoded in the copy pass, so a word such as
  `ld1b {za0h.b[w12, 0]}, p0/z, [x0, x1]` cleared the whole state and admitted
  a branch through a copy of x21. They have fixed bits `word &
  0xFF00_0010 == 0xE000_0000` (size in bits 23:22, store bit 21); a sample of
  50,000 class words disassembles only to those eight forms, with bit 21
  matching the store mnemonic, and none writes a general-purpose register.
  The class is decoded as writing no GPR, with a store dropping the tracked
  slots. The fixtures `branch-through-a-copy-after-a-za-tile-load` and
  `branch-through-a-copy-after-a-za-tile-store` are refused;
  `a_copy_survives_an_unrelated_load_or_store` adds all eight encodings. The
  crosscheck needed no rule: its SVE load/store patterns already match these
  mnemonics and its base parsing ignores the ZA destination. `lfi-verify
  --selftest` holds **140 cases (32 admitted, 108 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=137 clean=33 forbidden=102
  leaves=2 skipped=3 mismatched=0** (104 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the mask and the two
  fixture names.
- **L4 (SME ZA array and multi-vector memory no longer clears a copy,
  2026-12-16):** the SME ZA array forms (`ldr za[...]`/`str za[...]`) and the
  multi-vector forms (`ld1q`/`st1q`) were undecoded in the copy pass, so a word
  such as `ld1q {za10v.q[w15, 0]}, p4/z, [x11, x24, lsl #4]` cleared the whole
  state and admitted a branch through a copy of x21. The array class has fixed
  bits `word & 0xFFDF_9C10 == 0xE100_0000` and the multi-vector class fixed
  bits `word & 0xFFC0_0010 == 0xE1C0_0000`; both use bit 21 as the store bit,
  write ZA or memory and no general-purpose register, and have no base
  write-back. A sample of 60,000 class words disassembles only to these four
  forms, with bit 21 matching the store mnemonic. The fixtures
  `branch-through-a-copy-after-a-za-multi-vector-load`,
  `branch-through-a-copy-after-a-za-multi-vector-store`,
  `branch-through-a-copy-after-a-za-array-load` and
  `branch-through-a-copy-after-a-za-array-store` are refused;
  `a_copy_survives_an_unrelated_load_or_store` adds all four encodings. The
  crosscheck extends its SVE load/store patterns with the `q` suffix for
  `ld1q`/`st1q`; its `ldr`/`str` patterns already cover the array forms and
  its base parsing ignores the ZA destination. `lfi-verify --selftest` holds
  **144 cases (32 admitted, 112 refused)**, and `scripts/lfi-aarch64-crosscheck`
  reads **compared=141 clean=33 forbidden=106 leaves=2 skipped=3
  mismatched=0** (108 fixtures blinded) with the four aarch64 real cells still
  clean. The L4 shape check pins the two masks and the four fixture names.
- **L4 (SME non-memory and ZT0 transfers no longer clear a copy,
  2026-12-16):** the SME non-memory forms in top bytes 0x80/0x81 (outer
  products such as `fmopa za0.s, p4/m, p0/m, z17.s, z1.s`) and 0xC0/0xC1 (ZA
  array vector moves, LUTI, `zero {za}` and the rest) were undecoded in the
  copy pass, so a word such as `fmopa za0.s, p4/m, p0/m, z17.s, z1.s` cleared
  the whole state and admitted a branch through a copy of x21. They write ZA,
  ZT0 or vector/predicate state and no general-purpose register, and none
  accesses memory; their fixed top bits are `word & 0xFE00_0000 == 0x8000_0000`
  and `word & 0xFE00_0000 == 0xC000_0000`. The exception inside them is the
  SME2 ZT0 transfer `movt` (`word & 0xFFFC_8FE0 == 0xC04C_03E0`):
  direction bits 17:16 = 00 is `movt Xt, zt0[...]`, which writes the
  general-purpose register in bits 4:0 (31 is the zero register), and
  directions 10 (`movt zt0[...], Xt`) and 11 (`movt zt0[...], Zt`) write ZT0
  and no general-purpose register. A sample of 9,000 words around the mask
  disassembles only to `movt` or undefined encodings, and a sample of 500,000
  words in each of the four top bytes finds no other form that writes a
  general-purpose register. The fixtures
  `branch-through-a-copy-after-an-sme-outer-product`,
  `branch-through-a-copy-after-a-za-array-vector-move`,
  `branch-through-a-copy-after-a-zt0-from-gpr` and
  `branch-through-a-copy-after-a-zt0-from-vector` are refused, and
  `branch-through-a-copy-after-a-movt-from-zt0-write` is admitted (the
  transfer overwrites the copy). `a_copy_survives_an_unrelated_load_or_store`
  adds the five surviving encodings and the overwriting `movt x5, zt0[16]` to
  its overwriting words. The crosscheck tracks ZA destinations and the `movt`
  forms (a GPR destination ends its copy; a `zt0` destination keeps the map).
  `lfi-verify --selftest` holds **149 cases (33 admitted, 116 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=146 clean=34 forbidden=110
  leaves=2 skipped=3 mismatched=0** (112 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the two masks and
  the five fixture names.
- **L4 (indexed SIMD/FP loads and stores no longer clear a copy, 2026-12-16):**
  the SIMD/FP load/store class with bit 24 clear (the unscaled, register
  offset, post-index and pre-index forms) was matched with a mask that also
  fixed bit 10 clear (`word & 0x3F00_0400 == 0x3C00_0000`), so the post-index
  (`bits 11:10 = 01`) and pre-index (`bits 11:10 = 11`) forms fell outside the
  decode and cleared the whole state. The class mask drops bit 10
  (`word & 0x3F00_0000 == 0x3C00_0000`) and the existing write-back mask reads
  it, so a post-index or pre-index SIMD/FP load or store writes its base (Rn,
  bits 9:5) and no other general-purpose register. A sample of 20,000 class
  words with bit 10 set disassembles only to `ldr`/`str` or undefined
  encodings, and the write-back base read matches each mnemonic. The fixtures
  `branch-through-a-copy-after-a-post-index-vector-load`,
  `branch-through-a-copy-after-a-pre-index-vector-store` and
  `branch-through-a-copy-after-a-pre-index-vector-load-write` are added (two
  refused, one admitted when the write-back overwrites the copy).
  `a_copy_survives_an_unrelated_load_or_store` adds four surviving indexed
  encodings and two overwriting ones (pre- and post-index write-backs).
  `lfi-verify --selftest` holds **152 cases (34 admitted, 118 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=149 clean=35 forbidden=112
  leaves=2 skipped=3 mismatched=0** (114 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the new mask and the
  three fixture names.
- **L4 (advanced SIMD structure loads and stores no longer clear a copy,
  2026-12-17):** the load/store structure classes (fixed bits 0xBF00_0000 ==
  0x0C00_0000 for multiple structures and 0x0D00_0000 for single structures,
  covering `ld1`-`ld4`, `st1`-`st4`, the replicate forms `ld1r`-`ld4r` and the
  ordered `ldap1`/`stl1`) were undecoded, so every one of them cleared the whole
  state. `effect` now decodes both classes: bit 22 is the load bit (clear means
  store, which drops the tracked slots) and bit 23 is the post-index write-back
  of the base (these classes have no pre-index form). A sample of 20,000 words
  in each class disassembles only to these mnemonics or undefined encodings,
  with bit 22 matching load/store and bit 23 matching the printed post-index on
  every form. The fixtures
  `branch-through-a-copy-after-a-structure-vector-load`,
  `branch-through-a-copy-after-a-structure-vector-load-write`,
  `branch-through-a-copy-after-a-single-structure-vector-store`,
  `branch-through-a-copy-after-a-single-structure-vector-load-write` and
  `branch-through-a-copy-after-a-replicate-vector-load-write` are added (two
  refused, three admitted when the post-index overwrites the copy).
  `a_copy_survives_an_unrelated_load_or_store` adds nine surviving structure
  encodings and five overwriting ones (post-index write-backs). The crosscheck
  names the bare structure mnemonics, the replicate forms and `ldap1`/`stl1`.
  `lfi-verify --selftest` holds **157 cases (37 admitted, 120 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=154 clean=38 forbidden=114
  leaves=2 skipped=3 mismatched=0** (116 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the new mask and the
  five fixture names.
- **L4 (tagged add/subtract forms no longer clear a copy, 2026-12-17):**
  the MTE tagged add/subtract class (`addg`/`subg`) was undecoded, so every
  form cleared the whole state and laundered a copy across it. `effect` now
  decodes the class (fixed bits 0xFFC0_C000 == 0x9180_0000 for `addg` and
  0xD180_0000 for `subg`; bits 15:14 are fixed clear, the uimm6 in bits 21:16
  is scaled by 16, and the tag shift is in bits 13:10) as writing the
  destination in bits 4:0, where register 31 is `sp`. A sample of 20,000 words
  in each class disassembles only to `addg`/`subg`, with the printed immediate
  and tag matching those fields on every form. The fixtures
  `branch-through-a-copy-after-an-addg` and
  `branch-through-a-copy-after-a-subg-write` are added (one refused, one
  admitted when the destination overwrites the copy).
  `a_copy_survives_an_unrelated_load_or_store` adds two surviving encodings
  and two overwriting ones. The crosscheck treats `addg`/`subg` as writing
  only their destination (and drops the spills when that destination is `sp`).
  `lfi-verify --selftest` holds **159 cases (38 admitted, 121 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=156 clean=39 forbidden=115
  leaves=2 skipped=3 mismatched=0** (117 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the new mask and the
  two fixture names.
- **L4 (tag arithmetic forms no longer clear a copy, 2026-12-17):**
  the MTE tag arithmetic class (`subp`/`subps`, `irg`, `gmi`) was
  undecoded, so every form cleared the whole state and laundered a copy across
  it. `effect` now decodes the class (fixed bits 0xDFE0_E800 == 0x9AC0_0000;
  bit 12 and bit 10 select the operation, bit 29 is the flag-setting S bit for
  `subp`/`subps`, and the destination is in bits 4:0) as writing the
  destination, with register 31 as `xzr` in `subp`/`subps`/`gmi` (so a
  destination of 31 writes no general-purpose register, and `subps Rd=xzr` is
  the `cmpp` alias) and as `sp` in `irg` (writing it drops the tracked slots).
  A sample of 20,000 words in each of the four bit-12/bit-10 classes
  disassembles only to these forms (or `.inst` for the invalid combinations),
  with the printed destination matching bits 4:0 on every valid form. The
  fixtures `branch-through-a-copy-after-an-irg` and
  `branch-through-a-copy-after-a-subp-write` are added (one refused, one
  admitted when the destination overwrites the copy).
  `a_copy_survives_an_unrelated_load_or_store` adds eight surviving encodings
  and four overwriting ones. The crosscheck treats `subp`/`subps`/`irg`/`gmi`
  as writing only their destination, treats `cmpp` as writing flags only, and
  drops the spills when `irg` writes `sp`. `lfi-verify --selftest` holds
  **161 cases (39 admitted, 122 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=158 clean=40 forbidden=116
  leaves=2 skipped=3 mismatched=0** (118 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the new mask and the
  two fixture names.
- **L4 (signed load forms no longer clear a copy, 2026-12-17):**
  the signed loads (`ldrsb`/`ldrsh`/`ldrsw`) in the unscaled, pre-index,
  post-index, unprivileged and register-offset classes were undecoded; only
  their unsigned-offset spellings (`0x3980`/`0x39c0`) were read. `effect` now
  decodes the opc-10 and opc-11 classes (`0x3880`/`0x38c0` for the
  write-back-clear forms, `0x38a0`/`0x38e0` for register offset) as writing
  Rt, and the base on write-back, with the same register mask as an ordinary
  load; the 32-bit sign-extending forms (`ldrsb w`/`ldrsh w`, opc 11) and the
  64-bit ones (opc 10) share the class shape. The fixtures
  `branch-through-a-copy-after-a-signed-load`,
  `branch-through-a-copy-after-a-signed-load-write` and
  `branch-through-a-copy-after-a-signed-load-writeback` are added (one refused,
  two admitted when the destination or the write-back overwrites the copy).
  `a_copy_survives_an_unrelated_load_or_store` adds ten surviving signed-load
  encodings and six overwriting ones. The crosscheck adds
  `ldursb`/`ldursh`/`ldursw` and `ldtrsb`/`ldtrsh`/`ldtrsw` to the load
  mnemonics. `lfi-verify --selftest` holds **164 cases (41 admitted, 123
  refused)**, and   `scripts/lfi-aarch64-crosscheck` reads **compared=161
  clean=42 forbidden=117 leaves=2 skipped=3 mismatched=0** (119 fixtures
  blinded) with the four aarch64 real cells still clean. The L4 shape check
  pins the two new class lines and the three fixture names.
- **L4 (negative-offset authenticated loads no longer clear a copy,
  2026-12-17):** the authenticated-load class fixed bits `0xFF60_0400 ==
  0xF820_0400`, which cleared bit 22, but the offset is a 10-bit signed value
  whose sign bit is bit 22 (low nine bits in bits 20:12, bit 21 fixed set,
  bit 10 fixed set). Positive-offset forms matched, while every negative-offset
  `ldraa`/`ldrab` fell through and cleared the copy state. `effect` now uses
  `0xFF20_0400 == 0xF820_0400`, which leaves bit 22 clear; the newly covered
  half of the class (2,097,152 words with bit 22 set) disassembles only to
  `ldraa` and `ldrab` (1,048,576 each), so the whole class is 4,194,304 words
  of those two mnemonics. The fixtures
  `branch-through-a-copy-after-a-negative-offset-authenticated-load` and
  `branch-through-a-copy-after-a-negative-offset-authenticated-load-writeback`
  are added (one refused, one admitted when the write-back overwrites the
  copy). `a_copy_survives_an_unrelated_load_or_store` adds two surviving
  negative-offset encodings and two overwriting ones. `lfi-verify --selftest`
  holds **166 cases (42 admitted, 124 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=163 clean=43 forbidden=118
  leaves=2 skipped=3 mismatched=0** (120 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the new mask and the
  two fixture names.
- **L4 (compare-and-branch forms are decoded as branches and as inert,
  2026-12-17):** FEAT_CMPBR adds compare-and-branch direct branches
  (`cbgt`/`cbge`/`cbhi`/`cbhs`/`cbeq`/`cbne` on 32- or 64-bit registers,
  their 6-bit-immediate forms, and the 32-bit byte `cbb*` and halfword `cbh*`
  register forms). They were undecoded: `effect` cleared the copy state across
  them, and `branch_target` did not read them, so a compare-and-branch could
  leave the cell unchecked. `effect` now returns `Effect::Inert` for every
  valid form (they read registers and write no general-purpose register), and
  `compare_branch_delta` decodes the shared family: bits 30:25 fixed
  `111010`, bit 31 width, bit 24 immediate select, bits 23:21 one of the six
  allocated conditions (4 and 5 undefined), bits 15:14 the operand kind
  (`00` base, `10` `cbb`, `11` `cbh`, `01` undefined; in the immediate form
  bit 15 is the immediate low bit and bit 14 is zero; `cbb`/`cbh` are 32-bit
  register forms only), and a signed 9-bit word offset in bits 13:5 (range
  -1024..+1020 bytes). `branch_target` now refuses an out-of-cell target with
  the name `compare-and-branch`, and the CFG builder gives these conditional
  branches their target and fall-through edge. The fixtures
  `compare-branch-past-text`, `compare-branch-immediate-past-text`,
  `compare-branch-byte-past-text` and `compare-branch-halfword-past-text`
  cover the four encodings (all four refused when the target is before the
  text), and `branch-through-a-copy-after-a-compare-branch` covers the inert
  copy rule (refused when `mov x5, x21` is followed by `cbgt` and `br x5`).
  `a_copy_survives_an_unrelated_load_or_store` adds five compare-branch
  encodings, and `a_direct_branch_that_leaves_the_text_is_refused` adds one
  inside and four outside targets. The crosscheck treats the `cb*`/`cbb*`/
  `cbh*` mnemonics as branches and reads their printed target. A sample of
  20,000 matched words disassembles only to those compare-and-branch forms,
  and the tested invalid condition/kind boundary words are undefined.
  `lfi-verify --selftest` holds **171 cases (42 admitted, 129 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=168 clean=43 forbidden=119
  leaves=6 skipped=3 mismatched=0** (125 fixtures blinded) with the four
  aarch64 real cells still clean. The L4 shape check pins the helper, the
  family mask and the five fixture names.
- **L4 (data-processing (1 source) forms are decoded as writing Rd,
  2026-12-17):** the one-source class (`rbit`, `rev16`, `rev32`, `rev`, `clz`,
  `cls`, and the pointer-authentication forms `pacia`/`pacib`/`pacda`/`pacdb`,
  `autia`/`autib`/`autda`/`autdb`, `paciza`/`pacizb`/`pacdza`/`pacdzb`,
  `autiza`/`autizb`/`autdza`/`autdzb`, `xpaci`/`xpacd`) fixed bits 30:21 but
  was undecoded: `effect` cleared the whole copy state across it. The class
  mask `word & 0x7FE0_0000 == 0x5AC0_0000` now returns `Effect::Writes` for
  Rd bits 4:0, and `Effect::Inert` when Rd is 31 (the zero register there),
  because every valid form writes only Rd. The fixtures
  `branch-through-a-copy-after-a-data-processing-one-source` and
  `branch-through-a-copy-after-a-pointer-authentication` are refused, while
  their `-write` forms overwrite the copy and are admitted.
  `a_copy_survives_an_unrelated_load_or_store` adds fourteen surviving
  encodings and four overwriting ones. The crosscheck treats those mnemonics
  as clearing only their destination register. A sample of 20,000 words in
  the class disassembles only to undefined encodings (19,859) or to 141 valid
  forms (`rbit`, `rev*`, `clz`/`cls`, `pac*`/`aut*`, `cnt`, `ctz`, `abs`),
  and every valid form's printed destination matches bits 4:0.
  `lfi-verify --selftest` holds **175 cases (44 admitted, 131 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=172 clean=45
  forbidden=121 leaves=6 skipped=3 mismatched=0** (127 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the class
  mask and the four fixture names.
- **L4 (signed 32-bit unprivileged acquire loads are decoded as writing
  Rt, 2026-12-17):** the unprivileged acquire/release class (FEAT_LRCPC)
  matched the unsigned class `0x1940_0000` and the 64-bit signed class
  `0x1980_0000`, but the signed loads whose bit-22 opcode selects the 32-bit
  `w` destination (`ldapursb`/`ldapursh`) sit in class `0x19C0_0000` and
  fell through as undecoded, so `effect` cleared the copy state across them.
  The rule now includes `0x19C0_0000` and returns `Effect::Registers` writing
  only Rt (bits 4:0, no write-back). The fixtures
  `branch-through-a-copy-after-a-signed-word-unprivileged-acquire-load` and
  `branch-through-a-copy-after-a-signed-halfword-unprivileged-acquire-load`
  are refused, while their `-write` forms overwrite the copy and are admitted.
  `a_copy_survives_an_unrelated_load_or_store` adds two surviving encodings
  (`ldapursb w6` and `ldapursh w6`) and two overwriting ones. The crosscheck's
  `mem_load` rule already names `ldapursb`/`ldapursh` and maps their `w`
  destination to the same register through `regof`. A sample of 2,000 words
  in the class disassembles only to `ldapursb`/`ldapursh` with a `w`
  destination (996 valid) or to undefined encodings (1,004), and every valid
  form's printed destination matches bits 4:0 with no write-back.
  `lfi-verify --selftest` holds **179 cases (46 admitted, 133 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=176 clean=47
  forbidden=123 leaves=6 skipped=3 mismatched=0** (129 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the
  extended mask and the four fixture names.
- **L4 (a move into ZT0 may not receive the arena base, 2026-12-17):** the
  SME2 ZT0 transfer `movt zt0[...], Xt` inside the SME non-memory space moves
  a general register into ZT0, and a later `movt Xt, zt0[...]` returns it to a
  general register, so `movt zt0[0], x21; movt x5, zt0[0]; br x5` used to be
  admitted because the copy pass does not model ZT0. `zt0_copy_source` now
  decodes the ZT0-from-GPR direction (`word & 0xFFFC_8FE0 == 0xC04C_03E0 &&
  (word >> 16) & 3 == 2`, source in bits 4:0) and the scan refuses it when the
  source is x18/x21 or a copy of one, naming the transfer as `into ZT0`.
  The fixtures `branch-through-a-zt0-copy-of-the-arena-base` and
  `branch-through-a-copy-into-a-zt0` are refused, while an ordinary transfer
  and the vector-source direction stay admitted. The crosscheck's own decoder
  refuses the same `movt` into ZT0 source condition. The new encodings were
  read back with `aarch64-linux-gnu-objdump` (both `movt zt0[...], xN` and
  `movt xN, zt0[...]`) and the source of the `zt0` <- GPR direction was checked
  in bits 4:0 on each.
  `lfi-verify --selftest` holds **181 cases (46 admitted, 135 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=178 clean=47
  forbidden=125 leaves=6 skipped=3 mismatched=0** (131 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the
  function, the mask and direction condition, and the two fixture names.
- **L4 (min/max immediate forms are decoded as writing Rd, 2026-12-17):** the
  FEAT_CSSC min/max immediate forms (`smax`, `smin`, `umax`, `umin` with an
  8-bit immediate, fixed bits 30:20 in mask `0x7FF0_0000 == 0x11C0_0000`) were
  undecoded, so `effect` cleared the whole copy state across them and
  `mov x5, x21; smax x6, x1, #1; br x5` was admitted. The rule now returns
  `Effect::Writes` for Rd (bits 4:0), and `Effect::Inert` when Rd is 31 (the
  zero register there), because every valid form writes only Rd. The register
  form was already covered by the data-processing (2 source) decode. The
  fixtures `branch-through-a-copy-after-a-minmax-immediate` and
  `branch-through-a-copy-after-an-unsigned-minmax-immediate` are refused,
  while their `-write` forms overwrite the copy and are admitted.
  `a_copy_survives_an_unrelated_load_or_store` adds five surviving encodings
  (`smax`, `smin`, `umax`, `umin` immediate and `smax xzr`) and two
  overwriting ones. The crosscheck treats those four mnemonics as clearing
  only their destination register. A sample of 20,000 words in the class
  disassembles only to those four forms (20,000 valid), and every form's
  printed destination matches bits 4:0 (with `xzr`/`wzr` when it is 31).
  `lfi-verify --selftest` holds **185 cases (48 admitted, 137 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=182 clean=49
  forbidden=127 leaves=6 skipped=3 mismatched=0** (133 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the class
  mask and the four fixture names.
- **L4 (checked pointer add/subtract forms are decoded as writing Rd,
  2026-12-17):** the FEAT_CPA checked pointer forms (`addpt`/`subpt`, fixed
  bits in mask `0xBFE0_E000 == 0x9A00_2000`, with bit 30 selecting subtract)
  were undecoded, so `effect` cleared the whole copy state across them and
  `mov x5, x21; addpt x6, x1, x2; br x5` was admitted. The rule now returns
  `Effect::Writes` for Rd (bits 4:0). Register 31 in the destination is `sp`,
  so a write to it drops the tracked slots as the other `sp` writes do. The
  fixtures `branch-through-a-copy-after-a-checked-pointer-add` and
  `branch-through-a-copy-after-a-checked-pointer-subtract` are refused, while
  their `-write` forms overwrite the copy and are admitted.
  `a_copy_survives_an_unrelated_load_or_store` adds five surviving encodings
  (`addpt`/`subpt`, two shifted forms and `addpt sp`) and two overwriting ones.
  The crosscheck treats those two mnemonics as clearing only their destination
  register (and dropping the tracked spills when it is `sp`). A sample of
  20,000 words in the class disassembles only to `addpt`/`subpt`, and every
  form's printed destination matches bits 4:0 (`sp` when it is 31).
  `lfi-verify --selftest` holds **189 cases (50 admitted, 139 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=186 clean=51
  forbidden=129 leaves=6 skipped=3 mismatched=0** (135 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the class
  mask and the four fixture names.
- **L4 (unprivileged atomic read-modify-write forms are decoded,
  2026-12-17):** the FEAT_LSUI unprivileged atomic forms (`ldtadd`/`ldtclr`/
  `ldtset`/`swpt` and their `stt*` aliases, fixed bits in mask
  `0xBF20_0000 == 0x1920_0000`, with bits 15:10 holding 0x01/0x05/0x0D/0x21)
  were undecoded, so `effect` cleared the whole copy state across them and
  `mov x5, x21; ldtadd x0, x6, [x1]; br x5` was admitted. The rule now
  returns `Effect::Registers` writing Rt (bits 4:0; 31 is the zero register
  and the `stt*` aliases) with `store: true`, so the tracked slots drop.
  `store_sources` reads Rs (bits 20:16), and the scan refuses those forms
  when Rs holds x18/x21 or a copy of one; an ordinary value is admitted.
  The fixtures `branch-through-a-copy-after-an-unprivileged-atomic` and
  `branch-through-a-copy-after-an-unprivileged-swap` are refused, while their
  `-write` forms overwrite the copy and are admitted.
  `a_copy_survives_an_unrelated_load_or_store` adds eight surviving encodings
  (`ldtadd`/`ldtclr`/`ldtset`/`swpt`, 32-bit, acquire, release and an alias)
  and two overwriting ones. The crosscheck reads the first operand as the
  stored value and clears the second operand for the returning forms. A sample
  of 50,000 words in the four opcodes disassembles only to those forms and the
  six `stt*` aliases, with every printed `Ws`/`Wt` operand matching bits 20:16
  and 4:0 (the zero register for 31).
  `lfi-verify --selftest` holds **193 cases (52 admitted, 141 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=190 clean=53
  forbidden=131 leaves=6 skipped=3 mismatched=0** (137 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the class
  mask and the four fixture names.
- **L4 (memory copy and memory set forms are decoded, 2026-12-17):** the
  FEAT_MOPS memory copy and memory set forms (`cpyfp`/`cpyfm`/`cpyfe`,
  `cpyp`/`cpym`/`cpye`, `setp`/`setm`/`sete`, `setgp`/`setgm`/`setge` and
  their option variants, fixed bits in mask `0xFB20_0C00 == 0x1900_0400`)
  were undecoded, so `effect` cleared the whole copy state across them and
  `mov x5, x21; cpyfp [x0]!, [x1]!, x2!; br x5` was admitted. A sample of
  50,000 words in the class disassembles only to these forms (38,813 valid
  words across 120 mnemonics) or to undefined encodings (11,187), and every
  valid form's printed operands match the fields: Rd (bits 4:0) is Xd, Rn
  (bits 9:5) is Xn, and Rs (bits 20:16) is Xs (the source pointer in a copy
  or the data byte in a set; 31 prints as `xzr`). The rule now returns
  `Effect::Registers` with `store: true`: a copy writes Xd, Xs and Xn; a set
  writes Xd and Xn only (Rs is its source), and `xzr` in a written field
  writes no general register. `store_sources` reads Rs for the set group, so
  the scan refuses a set that stores x18/x21 or a copy of one; an ordinary
  value is admitted. The fixtures `branch-through-a-copy-after-a-memory-copy`
  and `branch-through-a-copy-after-a-memory-set` are refused, while their
  `-write` forms overwrite the copy and are admitted, and
  `store-memory-set-arena-base-to-memory` is refused as a store of x5.
  `a_copy_survives_an_unrelated_load_or_store` adds ten surviving encodings
  (`cpyfp`/`cpyfm`/`cpyfe`/`cpyp`, an option variant, `cpyfp` with `xzr` size,
  `setp`/`sete`/`setgp` and `setp` with `xzr` source) and five overwriting
  ones (a copy through Xd, Xn or Xs and a set through Xd or Xn); the store
  tests add refused `setp`/`setgp` stores of x5 and admitted ordinary copy
  and set forms. The crosscheck reads a set's third operand as the stored
  value, clears the registers a copy/set writes and drops the tracked spills,
  matching the scan. `lfi-verify --selftest` holds **198 cases (54 admitted,
  144 refused)**, and `scripts/lfi-aarch64-crosscheck` reads **compared=195
  clean=55 forbidden=134 leaves=6 skipped=3 mismatched=0** (140 fixtures
  blinded) with the four aarch64 real cells still clean. The L4 shape check
  pins the class mask and the five fixture names.
- **L4 (ordered, acquire and release pair forms are decoded, 2026-12-17):**
  the FEAT_LRCPC3 ordered pair forms (`ldiapp`/`stilp`) and the FEAT_LSCP
  acquire/release pair forms (`ldap`/`ldapp`/`stlp`) share fixed bits in mask
  `0xBFA0_8C00 == 0x9900_0800`, with bit 30 selecting 32- or 64-bit, bit 22
  selecting load or store, bit 13 distinguishing `ldapp`, and bits 15:12
  selecting write-back (0000) or a no-offset form (0001/0101/0111). They were
  undecoded (the existing `ldapur`/`stlur` mask keeps bits 11:10, which these
  forms set to 10), so `effect` cleared the whole copy state across them and
  `mov x5, x21; ldiapp x0, x1, [x2], #16; br x5` was admitted. A sample of
  50,000 words in the class disassembles only to these five forms (17,203
  valid words: `ldiapp` 6,219, `stilp` 6,227, `ldapp` 1,588, `stlp` 1,583,
  `ldap` 1,586) or to undefined encodings (32,797), and every valid form's
  printed operands and write-back match the fields (0 mismatches): Rt
  (bits 4:0) and Rt2 (bits 20:16) are the two transfer registers, Rn
  (bits 9:5) is the base (`sp` when 31), and write-back is `0000` in bits
  15:12. The rule now returns `Effect::Registers`: a load writes Rt and Rt2
  (`xzr` is no general register) and the base when it writes back; a store
  writes memory (`store: true`), so its slots drop, and names only its
  write-back base (a pre-index `stilp`). `store_sources` reads Rt and Rt2 for
  the store half, so the scan refuses a store of x18/x21 or a copy of one;
  an ordinary value is admitted. The fixtures
  `branch-through-a-copy-after-an-ordered-pair-load`,
  `branch-through-a-copy-after-an-ordered-pair-store`,
  `branch-through-a-copy-after-a-load-acquire-pair`,
  `branch-through-a-copy-after-a-load-acquire-rcpc-pair`,
  `branch-through-a-copy-after-a-store-release-pair` and
  `store-ordered-pair-arena-base-to-memory` are refused, while their
  `-write`/`-writeback` forms (`ldiapp` through Rt or write-back,
  `stilp` through write-back) overwrite the copy and are admitted.
  `a_copy_survives_an_unrelated_load_or_store` adds seven surviving encodings
  (`ldiapp` with and without write-back, a 32-bit `ldiapp`, `ldap`, `ldapp`,
  `stilp`, `stlp`) and
  eight overwriting ones (`ldiapp`/`ldap`/`ldapp` through Rt or Rt2,
  `ldiapp` through write-back base, and `stilp` through write-back base);
  the store tests add four refused `stilp`/`stlp` stores of x5 (each source
  position) and admitted ordinary pair stores. The crosscheck reads a store's
  two operands as stored values, clears the registers each write-back form
  writes and drops the tracked spills, matching the scan.
  `lfi-verify --selftest` holds **207 cases (57 admitted, 150 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=204 clean=58
  forbidden=140 leaves=6 skipped=3 mismatched=0** (146 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins the class
  mask and the nine fixture names.
- **L4 (the SME2 multi-vector loads/stores and the `0xA0`/`0xA1` outer
  products are decoded, 2026-12-19):** a sample of 60,000 words in the
  `0xA0`/`0xA1` top-byte space disassembles only to two groups: with bit 23
  clear, the SME2 multi-vector loads and stores (`ld1b`/`ld1h`/`ld1w`/`ld1d`,
  `st1*`, `ldnt1*`, `stnt1*` with a `pn8`-`pn15` predicate-as-counter and a
  list or range of `z` registers), fixed mask `word & 0xFEC0_0000 ==
  0xA040_0000` with bit 21 selecting a store; with bit 23 set, the SME outer
  products (`fmopa`/`fmops`, `smopa`/`umopa`/`sumopa`/`usmopa` and their `*s`
  forms, plus the SME2 four-way outer products), fixed mask `word & 0xFE80_0000
  == 0xA080_0000`. The multi-vector forms were undecoded (the existing SME
  clause matched only top bytes `0x80`/`0x81` and `0xC0`/`0xC1`), so `effect`
  had no effect for them and their stores did not drop a tracked spill; the
  `0xA0`/`0xA1` outer products also matched nothing and stayed unclassified.
  The multi-vector forms write vector registers and no general-purpose
  register, have no write-back form, and the store half returns `store: true`
  so the tracked spill slots drop; the outer products write ZA or ZT0 and no
  general-purpose register, so a copy stays live across them. The fixtures
  `branch-through-a-copy-after-an-sme2-outer-product`,
  `branch-through-a-copy-after-an-sme2-multi-vector-load` and
  `branch-through-a-copy-after-an-sme2-multi-vector-store` are refused, while
  `branch-through-a-copy-after-an-sme2-multi-vector-store-clears-the-spill`
  is admitted. `a_copy_survives_an_unrelated_load_or_store` adds ten surviving
  encodings (the `0xA0` outer-product forms `smopa`/`umopa`/`sumopa`/`smops`,
  `ld1d` range and list forms, `st1d`, `ldnt1d` and `stnt1d`).
  `lfi-verify --selftest` holds **211 cases (58 admitted, 153 refused)**, and
  `scripts/lfi-aarch64-crosscheck` reads **compared=208 clean=59
  forbidden=143 leaves=6 skipped=3 mismatched=0** (149 fixtures blinded) with
  the four aarch64 real cells still clean. The L4 shape check pins both masks
  and the four new fixture names.
- **L4 (the memory model names `sp`-derived bases and pair loads, 2026-12-20):**
  the copy pass tracked only a literal `sp` base, so `mov x9, sp; ldr x10,
  [x9, #16]; br x10` reloaded a spilled copy of x21 without attribution as
  long as an unrelated `str`/`ldr` did not intervene. `State` now also records
  a register that equals `sp + offset` (from a `mov`, 64-bit `add`/`sub`
  immediate, and copies of such a register), and a 64-bit `ldr`/`ldur` or
  `ldp` through it reads the tracked slot(s) at its effective offset
  (`Effect::LoadFrame`/`Effect::LoadPairFrame`). A write to `sp` still ends
  every tracked slot and frame offset, a nonzero `add`/`sub` still ends the
  provenance of a named register, and an ordinary store through a non-frame
  base still drops the tracked slots. Pre- and post-index 64-bit loads through
  a frame-derived base (`ldr [base], #imm` / `ldr [base, #imm]!` and the `ldp`
  pair forms) are followed too: the effective address is read before or after
  the base update, and the base keeps its updated offset for the next load. A
  direct `str x21, [sp, #16]` (or `x18`, or `stur`) also bypassed the copy
  tracking because it never went through a `mov`: `StoreStack` now records the
  named origin of `src` itself, so a later load from that slot still refuses
  the branch. A 64-bit store through a frame-derived base or a `stp` pair now
  writes only its own slot(s) (`Effect::StoreFrame`) instead of clearing every
  tracked slot, so an unrelated spill stays attributed across it; an unknown
  base still clears the table. A 64-bit single load/store with a register
  offset of `xzr` is the zero-offset form (register 31 is the zero register
  there, whatever the option and shift), so it now reads or writes the same
  slot as the immediate zero offset through `sp` or a frame-derived base;
  `ldr x10, [sp, xzr]` no longer hides a spill stored at slot zero. The
  baseline 64-bit exclusive, ordered and acquire loads (`ldxr`/`ldaxr`,
  `ldar`/`ldlar`, `ldxp`/`ldaxp`, `ldapr`) have no offset and read `[base]`,
  so through `sp` or a frame-derived base they now read the tracked slot(s) at
  offset 0 and 8 through the same `LoadFrame`/`LoadPairFrame` arms; a 32-bit
  load of the same form still truncates and is not attributed. Measured:
  `cargo test --offline -p avm-exec --lib` → **122 passed** (ten new cases:
  the moved stack pointer, the `add`/`sub` offset base, the 64-bit pair load
  in either half, the pre/post-index single and pair loads, the base-update
  follow, the direct spill of `x18`/`x21`, the zero-register-offset load, the
  exclusive/ordered/acquire loads, the frame-base and pair store, and the
  negative controls for a different slot, a clobbering store, the
  old-address post-index load and a truncated or empty-slot exclusive load),
  and `./target/debug/lfi-verify --selftest` → **211 case(s) held (58
  admitted, 153 refused)** (no selftest fixture changed). The shape pin in
  `scripts/verify-invariants` now names the ten new cases and the five new
  effect arms (`LoadFrame`, `AdjustFrame`, `LoadFrameWriteback`, `StoreFrame`,
  `LoadPairFrame`).
  The SIMD/FP scalar, pair and unprivileged load/store classes now use
  `Effect::VectorMemory`: a load that overlaps a tracked slot is refused before
  a later `mov`/`fmov` into a general register could branch through it, a
  store through a frame-derived base clears only the tracked slots its byte
  range covers (an unrelated spill survives), and the real write-back of the
  indexed and pair forms is followed instead of clearing the base. Measured:
  `cargo test --offline -p avm-exec --lib` → **123 passed** (one new case,
  `a_vector_load_of_the_spilled_slot_is_refused`, with nine refused loads, two
  kept-spill stores and three admitted controls), and
  `./target/debug/lfi-verify --selftest` → **211 case(s) held (58 admitted,
  153 refused)** (no selftest fixture changed).
  The advanced SIMD structure classes (`ld1`-`ld4`/`st1`-`st4` over several
  registers, the single-lane forms, the replicate `ld1r`-`ld4r` forms and the
  ordered `ldap1`/`stl1`) now decode through the same `VectorMemory` effect:
  their base-relative byte range is decoded (structure count, element width,
  and the `Q` register width), a load through `sp` or a frame-derived base
  that overlaps a tracked slot is refused before a later `mov`/`fmov` into a
  general register could branch through the spill, and a store clears only
  the tracked slots its byte range covers. The immediate post-index updates
  the base by the decoded byte size, while a register-offset post-index
  drops the base's frame offset because the scan does not follow the register
  value. Measured: `cargo test --offline -p avm-exec --lib` → **124 passed**
  (one new case, `a_structure_load_of_the_spilled_slot_is_refused`, with ten
  refused loads, two kept-spill stores and four admitted controls), and
  `./target/debug/lfi-verify --selftest` → **211 case(s) held (58 admitted,
  153 refused)** (no selftest fixture changed).
  The 64-bit returning atomic read-modify-write and compare-and-swap forms
  (`ldadd`/`swp`/`ldtadd`/`swpt` family and `cas`/`casp`) read the old memory
  value into a general register before the store clears the tracked slots, so
  `Effect::AtomicLoadFrame` now attributes the tracked slot at the base (and
  at `base + 8` for the `casp` pair) to that destination before dropping the
  slots. A 32-bit form still truncates and stays unattributed, and the
  store-only `stadd`/`sttadd` aliases write no destination. Measured:
  `cargo test --offline -p avm-exec --lib` → **125 passed** (one new case,
  `an_atomic_load_reads_the_spilled_slot`, with nine refused loads and five
  admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed).
  The 64-bit plain unprivileged acquire load (`ldapur xN, [base, #simm9]`)
  reads the tracked slot at the signed offset through `LoadFrame`, so it can
  no longer reload a spilled `x18`/`x21` into a general register unattributed.
  The 32-bit and signed sub-word forms still truncate and stay unattributed.
  Measured: `cargo test --offline -p avm-exec --lib` → **126 passed** (one new
  case, `an_unprivileged_acquire_load_reads_the_spilled_slot`, with four
  refused loads and three admitted controls), and
  `./target/debug/lfi-verify --selftest` → **211 case(s) held (58 admitted,
  153 refused)** (no selftest fixture changed).
  The 64-bit ordered/acquire pair loads (`ldiapp`/`ldapp`/`ldap`) now use
  `LoadPairFrame` with address offset 0 and a +16 writeback for the
  post-index form. Both destination slots are attributed through `sp` or a
  frame-derived base. The 32-bit `ldiapp` truncates and stays unattributed.
  Measured: `cargo test --offline -p avm-exec --lib` → **127 passed** (one new
  case, `an_ordered_pair_load_reads_the_spilled_slot`, with four refused loads
  and two admitted controls), and `./target/debug/lfi-verify --selftest` →
  **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture
  changed).
  The 64-byte block load `ld64b` now uses `LoadBlockFrame` to attribute the
  eight consecutive slots it reads from `sp` or a frame-derived base. It has
  no writeback. Measured: `cargo test --offline -p avm-exec --lib` → **128
  passed** (one new case, `a_block_load_reads_the_spilled_slot`, with four
  refused loads and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed).
  The authenticated loads (`ldraa`/`ldrab`) now attribute their signed-offset
  slot through `LoadFrame`, and the pre-index form reads the updated address
  and moves its base through `LoadFrameWriteback`. Measured: `cargo test
  --offline -p avm-exec --lib` → **129 passed** (one new case,
  `an_authenticated_load_reads_the_spilled_slot`, with five refused loads and
  two admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed).
  The 64-bit unprivileged load `ldtr` and the 64-bit non-temporal pair load
  `ldnp` now attribute their signed-offset slots through `LoadFrame` and
  `LoadPairFrame`: a load through `sp` or a frame-derived base can no longer
  reload a spilled `x18`/`x21` into a general register unattributed. The
  32-bit forms still truncate and stay unattributed. Measured: `cargo test
  --offline -p avm-exec --lib` → **130 passed** (one new case,
  `an_unprivileged_or_non_temporal_load_reads_the_spilled_slot`, with seven
  refused loads and three admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed).
  An instruction whose destination is the zero register (`xzr`), and a
  zero-offset write of `sp` from itself (`mov sp, sp` / `add sp, sp, xzr`),
  no longer drop the tracked slots. The copy and generic-write decoders now
  return `Inert` for a zero-register destination (and treat register 31 as
  `sp` only where the encoding does), so a later reload of the spill is still
  attributed instead of being laundered through a no-op. Measured: `cargo test
  --offline -p avm-exec --lib` → **131 passed** (one new case,
  `a_zero_destination_or_identity_sp_write_leaves_the_spilled_slot`, with
  eleven refused cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed).
  The 32-bit pair loads (`ldp w`, `ldnp w`, `ldpsw`) truncate and stay
  unattributed, but their non-write-back forms no longer count the base as
  written. A load through `sp` or a frame-derived base therefore leaves the
  tracked slots and the base's frame offset intact for a later 64-bit reload.
  Measured: `cargo test --offline -p avm-exec --lib` → **132 passed** (one new
  case, `a_truncating_pair_load_keeps_the_tracked_slot`, with four refused
  cases and one admitted control), and `./target/debug/lfi-verify --selftest`
  → **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture
  changed).
  Narrow stores through `sp` or a frame-derived base now clear only the
  tracked slots their byte range covers through `StoreFrameBytes`: the
  unsigned-offset, unscaled, pre/post-index, unprivileged and zero-index
  single stores in 8-, 16- and 32-bit sizes, plus the 32-bit and 64-bit
  non-temporal pair stores. An unrelated spill survives, while a store that
  overlaps the spill still clears it. Register-offset stores with a nonzero
  index still drop every tracked slot. Measured: `cargo test --offline
  -p avm-exec --lib` → **133 passed** (one new case,
  `a_narrow_store_clears_only_its_own_slot`, with five refused cases and two
  admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed).
  The memory-tag stores `stg`, `st2g` and `stgm` write only tag memory, so
  they no longer drop the tracked slots; their write-back forms still move
  their base (and a write-back to `sp` still drops the `sp`-relative slots).
  The zeroing forms `stzg` and `stz2g` now clear only the tracked slots their
  16- or 32-byte range covers through `StoreFrameBytes`; their signed offset
  is scaled by 16, pre-index uses `base + offset`, and post-index uses `base`
  then moves the base. `stzgm` zeroes a block sized by `DCZID_EL0.BS`, so it
  still clears all slots. Measured: `cargo test --offline -p avm-exec --lib`
  → **135 passed** (`a_tag_store_leaves_the_tracked_slot` now has seven
  refused cases and seven admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed).
  A 32-bit integer copy truncates and zero-extends its source, so it no longer
  decodes as the 64-bit `Effect::Copy`. The 32-bit logical, variable-shift,
  conditional select, multiply-add, extract, bitfield, and ADD/SUB immediate,
  shifted-register and extended-register identity forms now decode as a new
  `Effect::CopyTruncated`: it keeps named-register provenance (so a store or
  branch through a narrowed copy of `x21` is still refused) but clears the
  destination's `sp`-relative frame offset, so a later load through the
  truncated copy is not attributed to the tracked slot. A 32-bit
  extended-register write to `wsp` now writes `sp` (dropping the
  `sp`-relative slots) instead of reading as an identity; only the 64-bit
  `add sp, sp, xzr` identity stays `Inert`. The SVE address-add copy with a
  zero immediate to `sp` from `sp` is also `Inert`. Measured: `cargo test
  --offline -p avm-exec --lib` → **135 passed** (one new case,
  `a_truncating_copy_keeps_the_tracked_slot`, with three refused cases and
  eleven frame-copy controls; the copy alias test still covers the 32-bit
  spellings for provenance), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed). The
  shape pin adds the new test name.
  Single-register atomic, exclusive, ordered and unprivileged stores through a
  known `sp` or frame base now clear only the tracked slots their byte range
  covers: `stlur`/`stlurb`/`stlurh` and `stlr`/`stllr` use `StoreFrameBytes` with
  their signed offset or zero offset, and `stxr`/`stlxr`, `stxp`/`stlxp`,
  `cas`/`casp`, the LSE and unprivileged read-modify-writes, and the `st64b`
  family use a new `AtomicStoreFrame` (or `AtomicLoadFrame` with a `bytes`
  field for the 64-bit returning forms) that also clears any result or status
  register in the instruction's mask. Measured: `cargo test --offline -p
  avm-exec --lib` → **136 passed** (one new case,
  `a_single_atomic_store_clears_only_its_own_slot`, with thirteen refused cases
  and twelve admitted controls), and `./target/debug/lfi-verify --selftest` →
  **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture changed).
  The shape pin adds the new test name and `AtomicStoreFrame`.
  The ordered pair stores (`stilp` and `stlp`) through a known `sp` or
  frame-derived base now use `StoreFrameBytes` and clear only their byte
  range: the pre-index `stilp [base, #-16/-8]!` stores at `base - 16/-8` then
  moves the base, the no-offset `stilp [base]` and `stlp [base]` store at
  `base` in 8 or 16 bytes. An undefined store encoding in the class still
  drops every slot. Measured: `cargo test --offline -p avm-exec --lib` →
  **137 passed** (one new case, `a_pair_store_clears_only_its_own_slot`, with
  four refused cases and four admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  A copy into `sp` (`add`/`sub sp, Xn, #0`, the extended-register `add sp, Xn,
  xzr` form, and the 32-bit `wsp` spellings) now keeps the source's provenance
  in `regs[31]` while still dropping every `sp`-relative slot and frame offset,
  so `mov sp, x21; mov x0, sp; br x0` and the copy-through-another-register
  spelling are refused instead of laundering the arena base. Identity writes
  (`mov sp, sp`, `add sp, sp, xzr`) stay inert and a copy of an untouched `sp`
  stays admitted. Measured: `cargo test --offline -p avm-exec --lib` →
  **138 passed** (one new case,
  `a_copy_into_the_stack_pointer_keeps_the_provenance`, with five refused cases
  and two admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed). The
  shape pin adds the new test name.
  A pre- or post-index writeback with a zero offset does not change its base,
  so it now leaves the tracked slots and the base's provenance live instead of
  clearing the whole state. This covers the single load/store (`ldr x10,
  [sp, #0]!`, `str x0, [sp], #0`), the pair forms (`ldp`/`stp [sp], #0`) and
  the scalar/pair SIMD/FP forms (`str q0, [sp], #0`, `stp q0, q1, [sp], #0`);
  a nonzero writeback still drops the `sp`-relative slots and clears a moved
  base. Measured: `cargo test --offline -p avm-exec --lib` → **139 passed** (one
  new case, `a_zero_writeback_keeps_the_tracked_slot`, with nine refused cases
  and three admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed). The
  shape pin adds the new test name.
  A frame-derived base updated by a register-offset post-index no longer
  loses the fact that it still equals `sp + an unknown offset`: `State` now
  keeps an `affine` bitmask for such bases, and a scalar or vector load
  through an affine base is refused when any tracked slot exists, because the
  unknown offset could alias it. A store through an unknown base also keeps
  the other registers' frame offsets instead of clearing all of them, since a
  store does not change the registers. The same `affine` fact is now kept
  across `add`/`sub` with a register operand: when exactly one operand is
  `sp`-relative (the exact `sp` base of an extended-register `add`/`sub`, a
  known frame offset, or an affine base) and the other operand is untracked,
  the destination is still `sp + an unknown offset`, so `add x9, sp, x10`,
  `sub x9, sp, x10`, and `add x9, x10, x11` (with `x11` frame-derived) no
  longer turn the base into an untracked one before a load; an `add` of two
  untracked registers stays admitted. Measured: `cargo test --offline -p
  avm-exec --lib` → **140 passed** (one case,
  `an_unknown_frame_offset_still_names_the_spilled_slot`, now with seven
  refused cases and three admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  A known move of `sp` now shifts the tracked slot and frame offsets with it
  instead of dropping them: moving the stack pointer changes the base the
  offsets are named against, not the memory, so a spill is still tracked at
  its new `sp`-relative offset. This covers `add`/`sub sp, sp, #imm`, the
  pre- and post-index single loads and stores, the pair loads and stores,
  and the scalar/pair SIMD/FP and structure loads and stores with a known
  immediate write-back. The same shift now applies when `sp` is written from
  another base that names a known frame offset: `add sp, x11, #imm` and
  `add sp, x11, #0` (`mov sp, x11`) shift the tracked offsets by `x11`'s
  offset plus `imm` (and an identity move of a frame-derived base keeps the
  slots). The truncating and signed load forms with a known immediate
  write-back (single loads, 32-bit pair loads and narrow ordered-pair loads)
  now also shift the slots instead of clearing them; their loaded value is
  still not attributed, and the known base delta moves `sp` or a frame-derived
  base. The non-zeroing memory-tag store write-backs (`stg`/`st2g` pre- and
  post-index) also move `sp` or a frame-derived base by their known immediate
  instead of clearing the tracked slots; `stzgm` still clears all because its
  zeroed block size is unknown. A register-offset or other unknown write-back
  to `sp` and a source with an untracked or affine base still keep the
  conservative full clear. The pair-store decode now handles `stgp`
  correctly: its immediate scales by 16 bytes, it stores 16 bytes, and only
  its pre- and post-index forms write the base back. A write-back load whose
  destination is also its base now keeps both unpredictable outcomes: the
  loaded provenance stays in `regs` for the branch check, and the updated
  frame offset stays in `frames` for a later load. This covers the 64-bit
  single and pair forms and the truncating load forms. The scalar
  general-to-FP move check now also names the half-precision `fmov h0, w21`
  encoding, so x18/x21 cannot reach a vector register through it and return
  through a later `fmov` to a general register. A 64-bit pair load whose two
  destinations are the same register now keeps either loaded provenance, so
  an x21 spill in the first slot is not lost when the second slot is empty
  (`a_pair_load_reads_the_spilled_slot_back` now includes that case).
  The tracked-slot table is now an exact list of `(offset, origin, copy)` entries
  instead of 64 hash buckets keyed by `(offset >> 3) % 64`. The hash table was a
  concrete soundness hole: `str x21, [sp]; str x0, [sp, #512]; ldr x9, [sp];
  br x9` mapped the two offsets to the same bucket, so the unrelated ordinary
  store dropped the tracked spill and the reloaded branch was admitted. An
  exact list keeps both offsets and merges by exact entry; `State` is `Clone`
  rather than `Copy`. A store now clears a tracked slot only when it covers all
  eight bytes: a partial-width store leaves the untouched bytes in place, and
  the written bytes could match the old ones. In particular `str x21, [sp];
  ldr w0, [sp]; str w0, [sp]; ldr x9, [sp]; br x9` rewrites the low half with
  its own value and leaves the full address in the slot; that sequence,
  together with the hash-collision one, is added to
  `a_spilled_copy_of_the_arena_base_is_refused` (four cases). The partial-store
  rule also moves the 32-bit single store over the spill in
  `a_narrow_store_clears_only_its_own_slot` and the 32-bit `ldadd` over the
  spill in `a_single_atomic_store_clears_only_its_own_slot` from admitted to
  refused, because neither proves the old value gone.
  Narrow loads that overlap a tracked slot now keep the slot's provenance in
  the destination instead of dropping it: unsigned-offset and unscaled scalar
  loads (including signed and sub-word sizes) use an overlap lookup in
  `LoadFrame`, 32-bit pair loads use the new `LoadNarrowPairFrame`, and
  pre/post-index truncated loads use `LoadTruncatedWriteback`. A store whose
  source is one of those loaded values is refused before the slot can be
  cleared, and a branch through it is refused. In particular `str x21, [sp];
  ldp w10, w11, [sp]; stp w10, w11, [sp]; ldr x9, [sp]; br x9` is now refused
  at the pair store and is added to
  `a_truncating_pair_load_keeps_the_tracked_slot` (six refused cases and one
  admitted control, the admitted control now loading from a different slot).
  `an_ordered_pair_load_reads_the_spilled_slot` moves its 32-bit `ldiapp` case
  to refused (five refused cases and one admitted control), and
  `an_unprivileged_or_non_temporal_load_reads_the_spilled_slot` moves its
  32-bit `ldtr` case to refused.
  Measured: `cargo test --offline -p avm-exec --lib` → **142 passed**
  (`a_moved_stack_pointer_ends_the_tracked_slots` now has fourteen refused
  cases and four admitted controls; `a_tag_store_leaves_the_tracked_slot`
  now has eleven refused cases and eight admitted controls;
  `a_tagged_pair_store_covers_its_whole_range` has four refused cases and one
  admitted control; `a_writeback_load_into_its_base_keeps_both_outcomes` has
  six refused cases and two admitted controls;
  `a_spilled_copy_of_the_arena_base_is_refused` has four cases;
  `a_narrow_store_clears_only_its_own_slot` has six refused cases and one
  admitted control; `a_single_atomic_store_clears_only_its_own_slot` has
  fourteen refused cases and seven admitted controls), and
  `./target/debug/lfi-verify --selftest` → **211 case(s) held (58 admitted,
  153 refused)** (no selftest fixture changed). The shape pin adds
  `shift_sp` and `Effect::LoadNarrowPairFrame`.
  The remaining narrow-load forms now keep provenance too. `AtomicLoadFrame`
  gains a `narrow` flag: the 32-bit returning atomics (`cas`/`casp`, the LSE
  `ldadd`/`swp` family and `ldtadd`/`swpt`) read the old value through the
  overlapping tracked slot (4-byte windows for a narrow single or pair), and
  32-bit exclusive/ordered scalar loads use `LoadFrame` while pair loads use
  `LoadNarrowPairFrame`. All `ldapur` spellings, including the 32-bit and
  signed forms, use the signed-offset `LoadFrame`, and non-write-back 32-bit
  ordered pair loads use `LoadNarrowPairFrame`. Store-only aliases still use
  `AtomicStoreFrame` and clear only their byte range.
  The unknown-offset ("affine") load check now also covers
  `LoadNarrowPairFrame` and `LoadTruncatedWriteback`, so a 32-bit pair load or
  a write-back load through a frame-derived base whose offset is unknown can
  no longer launder a tracked slot.
  Exact-offset load lookups (`LoadStack`, `LoadFrameWriteback`,
  `LoadPairFrame`, `LoadBlockFrame`) now use the same overlap check, so an
  unaligned tracked slot (for example `stur x21, [sp, #4]`) still names every
  overlapping 8-byte load.
  A branch join now keeps a fact both paths prove when the two paths copied the
  same named register at different sites (or copied different named registers)
  and when both spilled into the same slot at different sites; it also keeps
  both spill facts when the paths spilled to overlapping-but-different offsets
  (for example `[sp]` and `[sp, #4]`), so a later load across the overlap is
  still attributed. A base that is `sp`-derived on both paths but at different
  offsets (or affine on one path and a known frame offset on the other)
  becomes affine, so a later load through it is still refused.
  Register-offset scalar loads (`ldr`/`ldr w`/sign-extending, including the
  32-bit and signed forms and zero-index `xzr`) are no longer decoded as if
  the register, option and scale bits were an immediate offset. A zero index
  (`xzr`) reads the exact slot at the base offset; any other index is an
  unknown offset, so through `sp` or a frame-derived base the load keeps the
  tracked provenance in its destination instead of admitting a branch through
  a spilled address. Measured:
  `cargo test --offline -p avm-exec --lib` → **145 passed**
  (`an_exclusive_or_ordered_load_reads_the_spilled_slot` now has seventeen
  refused cases and four admitted controls;
  `an_unprivileged_acquire_load_reads_the_spilled_slot` has eight refused
  cases and two admitted controls;
  `an_ordered_pair_load_reads_the_spilled_slot` has seven refused cases and
  one admitted control; `an_atomic_load_reads_the_spilled_slot` has seventeen
  refused cases and five admitted controls (including a `casp` with an odd
  `Rs` field that decodes both destinations to the same register, so the
  second slot no longer erases the first slot's provenance);
  `a_single_atomic_store_clears_only_its_own_slot` now has fifteen refused
  cases and seven admitted controls (a `st64bv` whose status write
  overwrites its own base still uses the old base address to clear only the
  slots it stores to);
  `an_unknown_frame_offset_still_names_the_spilled_slot` now has ten refused
  cases and three admitted controls, and
  `an_unaligned_tracked_slot_still_names_its_loads` has four refused cases
  and one admitted control, and `a_join_keeps_the_provenance_both_paths_share`
  has six refused cases, and
  `a_register_offset_load_keeps_the_spilled_provenance` has five refused
  cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds
  `a_register_offset_load_keeps_the_spilled_provenance` and
  `Effect::LoadRegisterOffsetFrame`.
  A call (`bl` and `blr`) now keeps the provenance state on its fall-through
  edge: both call forms return to the instruction after the call, and the old
  control-flow graph gave `bl` only its target and gave `blr` no successor, so
  `mov x5, x21; bl helper; br x5` and `mov x5, x21; blr x0; br x5` were
  admitted because the branch saw an empty state. Measured: `cargo test
  --offline -p avm-exec --lib` → **146 passed** (one new case,
  `a_call_keeps_the_copy_across_its_return`, with two refused cases and two
  admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed). The
  shape pin adds the new test name.
  The always-taken conditional branches `b.al` and `b.nv` now carry only
  their target edge, not a fall-through edge: the old graph added an
  infeasible fall-through state to a join, which dropped a proven copy and
  admitted a branch through it (`cbz`/`b.al` layout reaching `br x5` with
  x5 copied from x21 on the real path). Measured: `cargo test --offline
  -p avm-exec --lib` → **147 passed** (one new case,
  `an_always_taken_conditional_does_not_fall_through`, with two refused
  cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  The 64-bit non-temporal pair store `stnp x` now scales its immediate by
  eight and writes sixteen bytes: the generic pair-store decode used the
  32-bit scale and size for the 64-bit class, so a tracked slot beside the
  real range could be cleared and a later reload through `br` admitted
  (`str x21, [sp, #8]; stnp x0, x1, [sp, #16]; ldr x10, [sp, #8]; br x10`).
  Measured: `cargo test --offline -p avm-exec --lib` → **148 passed** (one
  new case, `a_non_temporal_pair_store_covers_its_whole_range`, with two
  refused cases and two admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  A branch join now keeps a frame derivation when only one arm derives that
  register: the old merge dropped the derivation when the other arm left the
  register untracked, so a load through the joined base lost the tracked
  slot's provenance and a later `br` was admitted
  (`str x21, [sp, #16]; cbz x0, +8; add x9, sp, #16; ldr x10, [x9]; br x10`).
  The join marks such a register as an affine base, and a load through an
  affine base is refused while a tracked slot exists. Measured: `cargo test
  --offline -p avm-exec --lib` → **149 passed** (one new case,
  `a_join_keeps_a_single_path_frame_derivation`, with two refused cases and
  one admitted control), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed).
  The shape pin adds the new test name.
  `cbz`/`cbnz` and `tbz`/`tbnz` on the zero register now carry only their
  feasible edge: `cbz xzr` and `tbz xzr` are always taken, and `cbnz xzr` and
  `tbnz xzr` never take the target. The old graph added both edges, and the
  infeasible edge could drop a proven copy at a join and admit a branch
  (`mov x5, x21; cbz xzr, +8; mov x5, x0; br x5`). Measured: `cargo test
  --offline -p avm-exec --lib` → **150 passed** (one new case,
  `a_zero_register_conditional_has_no_extra_edge`, with four refused cases and
  two admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed).
  The shape pin adds the new test name.
  Compare-and-branch (`cb<cc>`, FEAT_CMPBR) now carries only its feasible
  edge when the two register operands are the same register and the condition
  is constant (`cbge`/`cbhs`/`cbeq` always taken, `cbgt`/`cbhi`/`cbne` never
  taken), and `cblo x, #0` never takes its target. The old graph added both
  edges, and an infeasible edge could drop a proven copy at a join and admit a
  branch (`mov x5, x21; cbeq x0, x0, +8; mov x5, x0; br x5`, and
  `mov x5, x21; str x5, [sp]; mov x5, x0; cbne x0, x0, +8; ldr x5, [sp];
  br x5`). Measured: `cargo test --offline -p avm-exec --lib` → **151 passed**
  (one new case, `a_constant_compare_branch_has_no_extra_edge`, with seven
  refused cases and two admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  The 32-bit exclusive pair stores (`stxp w`/`stlxp w`, bits 31:30 = 10) also
  store two source registers, `Rt` and `Rt2`, but `store_sources` only matched
  the 64-bit encodings, so a copy of x21 could leave the registers through a
  narrow pair store and a branch through the reassembled value was admitted
  (`mov x5, x21; lsr x7, x5, #32; stxp w6, w5, w7, [sp]; ldr x9, [sp]; br
  x9`). Both narrow encodings are now named. Measured: `cargo test --offline
  -p avm-exec --lib` → **152 passed** (one new case,
  `a_narrow_exclusive_pair_store_of_the_arena_base_is_refused`, with four
  refused cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (58 admitted, 153 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  The pointer-authentication data-processing forms (FEAT_PAuth) now keep the
  address operand's provenance instead of clearing it. `xpaci`/`xpacd` strip a
  signed pointer back to the original address, the `pacia`-`autda` forms take
  the address from Rn, and `paciza`-`autdzb` and `xpaci`/`xpacd` work on Rd
  itself, so `mov x5, x21; xpaci x5; br x5`, `pacia x5, x21; xpaci x5; br x5`
  and the in-place sign-then-strip forms were admitted (the signed pointer and
  its stripped form reach x21). Measured: `cargo test --offline -p avm-exec
  --lib` → **153 passed** (one new case,
  `a_pointer_auth_strip_of_the_arena_base_is_followed`, with six refused cases
  and three admitted controls), and `./target/debug/lfi-verify --selftest` →
  **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture
  changed). The shape pin adds the new test name.
  A callee's return state now reaches the caller's call fall-through. `ret` had
  no successor, so `bl helper; br x5` with helper `mov x5, x21; ret` was
  admitted, as was a callee that spills x21 to the stack and returns into a
  caller load. Every `ret` now contributes its state to every call
  fall-through through a conservative join that keeps the caller's live facts
  and adds the returned facts, and the worklist recomputes a word from all
  predecessor outputs so an added callee fact is not lost at a later load.
  Measured: `cargo test --offline -p avm-exec --lib` → **154 passed** (one new
  case, `a_return_edge_keeps_the_callee_provenance`, with three refused cases
  and two admitted controls), and `./target/debug/lfi-verify --selftest` →
  **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture
  changed). The shape pin adds the new test name.
  A caller's copy now reaches a separate callee. A callee was seeded with the
  empty state and ordinary joins intersect with that seed, so `main` setting
  x5 = x21 and calling or branching to a helper that branches x5 was admitted
  (`mov x5, x21; bl helper; helper: bti c; br x5`, the branch, call, and
  indirect forms, for a separate symdef entry or an internal landing pad).
  Calls, edges into a function entry, and indirect transfers to landing pads
  now keep the caller's facts through fact-preserving edges; an indirect edge
  back to the same function entry is skipped to keep a self-loop finite.
  Measured: `cargo test --offline -p avm-exec --lib` → **155 passed** (one new
  case, `a_caller_copy_reaches_a_separate_callee`, with five refused cases and
  three admitted controls), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (58 admitted, 153 refused)** (no selftest fixture changed). The
  shape pin adds the new test name.
  The narrow acquire loads now keep the spilled provenance too. `ldapr` in the
  32-bit, byte and halfword sizes was decoded as only writing its destination,
  so it dropped the tracked slot's fact instead of carrying it, and `str x21,
  [sp]; ldapr w10, [sp]; br x10` (and the byte/halfword forms, through `sp` or
  a frame-derived base) was admitted. Every `ldapr` size now uses the same
  `LoadFrame` overlap check as the other narrow loads. Measured: `cargo test
  --offline -p avm-exec --lib` → **156 passed** (one new case,
  `a_narrow_acquire_load_keeps_the_spilled_provenance`, with five refused cases
  and three admitted controls), and `./target/debug/lfi-verify --selftest` →
  **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture
  changed). The shape pin adds the new test name.
  A `ret` now carries its state to landing pads too. `ret` was treated only as
  a callee return, so a cell that copied x21 into x5 and returned to a `bti c`
  pad through a PC-relative x30 (`mov x5, x21; adr x30, pad; ret; pad: bti c;
  br x5`) lost the copy at the pad and was admitted. `ret` now adds the same
  fact-preserving landing-pad predecessors as `br`/`blr`, keeping the state at
  a pad reached by return. Measured: `cargo test --offline -p avm-exec --lib`
  → **157 passed** (one new case,
  `a_ret_edge_keeps_the_provenance_at_a_landing_pad`, with two refused cases
  and two admitted controls), and `./target/debug/lfi-verify --selftest` →
  **211 case(s) held (58 admitted, 153 refused)** (no selftest fixture
  changed). The shape pin adds the new test name.
  A store through an unknown address now keeps the tracked slots instead of
  clearing them. The old rule dropped every slot when a store's base or offset
  was unknown, which is unsound: that store may miss the slot or cover only
  part of it, so `str x21, [sp]; strb w0, [sp, x1]; ldr x9, [sp]; br x9` and
  the same with an unknown base (`str x0, [x0]`, a narrow store, an exclusive
  store, a vector store, a stzgm block, or an SME2 multi-vector store) were
  admitted after dropping the fact. Every unknown-address store path now
  leaves the slot list unchanged; only a known range that fully covers the
  slot clears it. Measured: `cargo test --offline -p avm-exec --lib` →
  **158 passed** (`a_store_through_another_base_keeps_the_tracked_slots` now
  refuses six cases and admits two known full stores, and the new
  `a_register_offset_store_keeps_the_spilled_slots` refuses two cases and
  admits one), `./target/debug/lfi-verify --selftest` → **211 case(s) held
  (57 admitted, 154 refused)** (one existing fixture,
  `branch-through-a-copy-after-an-sme2-multi-vector-store-keeps-the-spill`, was
  corrected from Admit to Refuse for this concrete soundness defect; no fixture
  was added), and `scripts/lfi-object-check` stays clean. The shape pins add
  both test names.
  Scalar integer-to-FP conversions (`scvtf`/`ucvtf`, plain and fixed-point)
  now refuse a named register or a copy of one at the conversion. They were
  decoded as writing no general-purpose register, so `scvtf d0, x21; fcvtzs
  x5, d0; br x5` (and the `ucvtf`, half/single/double and fixed-point forms,
  or a `mov` copy of x21) reconstructed the arena base through an FP register
  the pass does not follow and was admitted. Every scalar `scvtf`/`ucvtf`
  destination (opcode 2/3 in the scalar FP one-source and fixed-point
  classes) now goes through the same move-into-a-vector-register refusal as
  `fmov`/`ins`/`dup`, and an ordinary value still converts. Measured: `cargo
  test --offline -p avm-exec --lib` → **160 passed** (two new cases,
  `an_integer_to_fp_conversion_of_the_arena_base_is_refused` and
  `an_integer_to_fp_conversion_of_an_ordinary_value_is_admitted`, with twelve
  refused conversion encodings, one refused copy chain and one admitted
  control), and `./target/debug/lfi-verify --selftest` → **211 case(s) held (57
  admitted, 154 refused)** (no selftest fixture changed). The shape pins add
  both test names.
  A call fall-through no longer assumes a callee keeps the caller's frame
  offset. The return join kept a known `sp` offset from either side, so when
  the caller had `x5 = sp` and the callee overwrote `x5` with an unrelated
  value, the joined state still treated `x5` as `sp`; a store through `x5`
  then cleared the caller's tracked slot on a path where the callee's store
  missed it, and `str x21, [sp]; mov x5, sp; bl helper; str x0, [x5]; ldr x6,
  [sp]; br x6` (helper `mov x5, x0; ret`) was admitted. The return join now
  keeps a known offset only when both sides prove the same offset; otherwise
  the register becomes affine, which keeps the slot on a store and refuses a
  load through it. Measured: `cargo test --offline -p avm-exec --lib` →
  **161 passed** (one new case,
  `a_return_join_does_not_assume_a_callee_keeps_the_frame_offset`, with two
  refused cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  Bitfield moves now keep the provenance they can carry. A 64-bit `ubfx`/`sxtw`
  that extracts only the low 32 bits is `mov wD, wN` by another spelling, but
  the bitfield decoder only matched full-width moves and returned `Writes`, so
  `ubfx x5, x21, #0, #32; br x5` (and `mov w5, x21` was refused) was admitted.
  A partial `bfm` was `Writes` too, which dropped the old destination's
  provenance and made `mov x5, x21; bfxil x5, x5, #0, #32; br x5` admitted, and
  the `bfm Xd, Xd, #0, #imm` identity dropped a frame base so
  `str x21, [sp, #16]; add x9, sp, #16; bfm x9, x9, #0, #31; ldr x10, [x9]; br
  x10` was admitted. The low-32 `ubfm`/`sbfm` forms are now `CopyTruncated`
  (keeping provenance but not a frame slot), the `bfm` identity is `Inert`
  (keeping both), and every other valid `bfm` keeps the provenance of its
  source or its previous destination with no exact frame slot. Measured:
  `cargo test --offline -p avm-exec --lib` → **162 passed** (one new case,
  `a_bitfield_copy_keeps_the_provenance`, with six refused branch cases, two
  refused store cases and three admitted controls), and
  `./target/debug/lfi-verify --selftest` → **211 case(s) held (57 admitted, 154
  refused)** (no selftest fixture changed). The shape pin adds the new test
  name.
  A compare-and-branch immediate form that compares the zero register is now
  treated as constant. `cbeq xzr, #0`, `cbne xzr, #1`, `cblo xzr, #1` and
  their 32-bit `wzr` spellings are always taken, while `cbeq xzr, #1`,
  `cbne xzr, #0`, `cbgt xzr, #0` and `cbhi xzr, #1` (plus `cblo x, #0` for
  any register) are never taken. Before, only the same-register forms and
  `cblo x, #0` skipped the infeasible edge, so `bti c; mov x5, x21; cbeq xzr,
  #0, +8; mov x5, x0; br x5` (and the never-taken shape spilling `x5` to
  `[sp]` and reloading it) added the dead edge, dropped the copied provenance
  at the join and admitted `br x5`. Measured: `cargo test --offline -p
  avm-exec --lib` → **162 passed** (the existing
  `a_constant_compare_branch_has_no_extra_edge` case extended with eight
  refused constants, no new test name), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The existing shape pin already names the extended test.
  Flag-setting `adds`/`subs` immediate now keep the frame base too. The
  immediate add/sub decoder required S=0, so `adds x9, x9, #8` and `subs x9,
  x9, #8` fell through to a plain write and dropped the frame offset, and
  `adds x8, sp, #8` never named a frame base. A later `ldr` through that base
  then found no tracked slot, so `bti c; str x21, [sp]; add x9, sp, #0; adds
  x9, x9, #8; ldr x10, [x9, #-8]; br x10` was admitted. The mask now ignores
  bit 29 for the value result, while a destination of `sp` with S=1 is still
  the zero register and writes no stack pointer. Measured: `cargo test
  --offline -p avm-exec --lib` → **163 passed** (one new case,
  `a_flag_setting_frame_add_keeps_the_frame_base`, with five refused cases and
  one admitted control), and `./target/debug/lfi-verify --selftest` → **211
  case(s) held (57 admitted, 154 refused)** (no selftest fixture changed). The
  shape pin adds the new test name.
  A guarded-stack store of a named register is now named as a store too. The
  FEAT_GCS stores `gcspushm`/`gcsss1` and the memory forms `gcsstr`/`gcssttr`
  write a general register into guarded-stack memory, which `gcspopm`/`gcsss2`
  can read back, but `store_sources` did not name them. So `bti c; gcsstr x21,
  [x2]; ldr x5, [x2]; br x5` and `mov x5, x21; gcspushm x5; gcspopm x10; br
  x10` were admitted. `store_sources` now names the two SYS aliases and the two
  `gcsstr`/`gcssttr` forms, so the store-source check refuses a named register
  or a copy of one at the store. Measured: `cargo test --offline -p avm-exec
  --lib` → **164 passed** (one new case,
  `a_guarded_stack_store_of_a_named_register_is_refused`, with four refused
  cases and one admitted control), and `./target/debug/lfi-verify --selftest`
  → **211 case(s) held (57 admitted, 154 refused)** (no selftest fixture
  changed). The shape pin adds the new test name.
  A FEAT_MOPS memory copy that may touch a tracked slot is now refused at the
  copy. The copy moves bytes between memory addresses and names no stored
  general register, so the store-source check never saw it; `bti c; str x21,
  [sp]; mov x0, sp; add x0, x0, #16; mov x3, sp; mov x1, #8; cpyfp [x0]!,
  [x3]!, x1!; ldr x5, [sp, #16]; br x5` moved the spilled x21 into an
  untracked slot and was admitted. `Effect::Registers` already cleared the
  written-back pointers, but nothing checked where the copy could read or
  write. The verifier now resolves each copy pointer (`Xd` bits 4:0, `Xs`
  bits 20:16, excluding the memory-set group) and refuses the copy when
  either pointer may start before the end of a tracked slot (`sp` offset 0,
  a known frame offset, or an affine frame-derived base). Measured: `cargo
  test --offline -p avm-exec --lib` → **165 passed** (one new case,
  `a_memory_copy_touching_a_tracked_slot_is_refused`, with two refused cases
  and one admitted disjoint control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  A zero-immediate, zero-tag `addg`/`subg` is now treated as a copy. Both
  forms returned a plain write, so `bti c; addg x5, x21, #0, #0; br x5` and
  the frame-base shape `str x21, [sp]; addg x9, sp, #0, #0; ldr x10, [x9]; br
  x10` were admitted. With a zero address immediate and zero tag the
  instruction computes its source address and tag unchanged (SP is allowed
  in either register field), so the word now returns `Effect::Copy` and keeps
  the source's provenance and frame offset. Measured: `cargo test --offline
  -p avm-exec --lib` → **166 passed** (one new case,
  `a_zero_tagged_add_copies_a_named_register_or_frame_base`, with three
  refused cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name.
  An unproven write to `sp` is now refused while a tracked slot is live. A
  write to `sp` from a register whose `sp` offset is not known (an affine
  frame-derived base, an untracked register, a 32-bit write or an unmodelled
  write-back) cleared the tracked slots, but the unknown part can be zero at
  runtime, so `sp` still names the old slot and a later load through `sp`
  hands the named address to a branch. For example `str x21, [sp]; mov x1,
  #0; add x0, sp, x1; mov sp, x0; ldr x5, [sp]; br x5` and `str x21, [sp];
  add sp, sp, x1; ldr x5, [sp]; br x5` were admitted. The scan now refuses
  any `sp` write whose offset is not a known immediate or a known frame
  offset while a tracked slot is live; a known frame offset still shifts the
  slots and is admitted. Measured: `cargo test --offline -p avm-exec --lib`
  → **167 passed** (one new case, `an_unknown_write_to_sp_keeps_the_tracked_slot`,
  with two refused cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name and the scan
  condition.
  Checked pointer arithmetic now keeps copies and frame bases. `addpt`/`subpt`
  returned a plain write, so `bti c; str x21, [sp]; addpt x9, sp, xzr; ldr
  x10, [x9]; br x10`, `bti c; addpt x5, x21, xzr; br x5` and
  `bti c; str x21, [sp]; mov x6, #0; addpt x9, sp, x6; ldr x10, [x9]; br x10`
  were admitted; `maddpt`/`msubpt` also returned a plain write, so
  `bti c; maddpt x5, xzr, x7, x21; br x5` was admitted. A zero offset
  register (`xzr`, or a register whose value is zero) leaves the base
  unchanged, so `addpt`/`subpt` now return a copy for an `xzr` offset
  register and a frame-derived affine base (or the unknown-`sp` refusal when
  the destination or base is `sp`) for another register; a zero multiplicand
  in `maddpt`/`msubpt` copies the addend. Measured: `cargo test --offline
  -p avm-exec --lib` → **168 passed** (one new case,
  `a_checked_pointer_arithmetic_copies_or_keeps_the_frame_base`, with ten
  refused cases and five admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name and updates the
  data-processing (3 source) condition.
  SVE, SME and ZT0 memory loads through a tracked base are now refused while a
  tracked slot is live, and ZT0 stores are decoded. `ldr z0, [sp]` after `str
  x21, [sp]` loaded the slot into a vector register, and `umov x5, v0.d[0]`
  moved it back into a general register without any provenance, so `bti c; str
  x21, [sp]; ldr z0, [sp]; umov x5, v0.d[0]; br x5` was admitted; the same
  shape worked through SVE contiguous, SME2 multi-vector, SME ZA tile and ZA
  array loads and through `ldr zt0, [sp]; movt x5, zt0[0]`. A ZT0 store through
  an unknown base (`str zt0, [x0]`) was undecoded and cleared the whole state,
  dropping the tracked slot, so a later `ldr x9, [sp]; br x9` was admitted.
  All these loads now use the base in bits 9:5: a load through `sp` or a
  frame-derived base is refused while a tracked slot is live; a load or store
  through an unrelated base stays admitted and keeps the slot. `str zt0`
  decodes as a 64-byte store that clears only slots its covered range holds.
  Measured: `cargo test --offline -p avm-exec --lib` → **169 passed** (one new
  case, `an_unmodelled_vector_load_of_the_tracked_slot_is_refused`, with eight
  refused cases and three admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name, the helper name and
  the ZT0 mask.
  Conditional atomic stores now keep the tracked slot. `stxr`/`stlxr` and
  `stxp`/`stlxp` may fail the exclusive check without writing memory, and
  `cas`/`casp` may fail the compare without writing memory, so the old bytes
  can remain in the slot; clearing the slot there dropped a live fact. For
  example `bti c; str x21, [sp]; mov x6, #0; stxr w5, x6, [sp]; ldr x7, [sp];
  br x7` and the same shape through `stlxr`, `stxp`, `stlxp`, `cas` and `casp`
  were admitted. `AtomicStoreFrame` and `AtomicLoadFrame` now carry a
  `conditional` flag; a conditional form still clears its status register
  but keeps the tracked slots, while `stlr` and the unconditional atomic
  stores and read-modify-writes still clear the slots their byte range covers.
  Measured: `cargo test --offline -p avm-exec --lib` → **170 passed** (one new
  case, `a_conditional_atomic_store_keeps_the_tracked_slot`, with six refused
  cases and one admitted control; `a_single_atomic_store_clears_only_its_own_slot`
  moved its five conditional-store overwrite cases from admitted to refused), and `./target/debug/lfi-verify --selftest`
  → **211 case(s) held (57 admitted, 154 refused)** (no selftest fixture
  changed). The shape pin adds the new test name and the conditional field.
  A named pointer written into `sp` now keeps its provenance across a later
  `sp` update. `mov sp, x21` recorded the copy in `regs[31]`, but a known
  `sp` shift cleared `regs[31]`, and a `sp` write through an unknown offset
  or an unmodelled write cleared it too, so `mov x5, sp; br x5` after the
  write was admitted. For example `bti c; mov sp, x21; add sp, sp, #16; mov
  x5, sp; br x5`, the same shape through `add sp, sp, x0`, `add sp, x21,
  x0`, `add sp, x21, #16`, `and sp, x21, #0xfffffffffffff000`, `addg sp,
  x21, #16, #0` and `addvl sp, x21, #1` were admitted. The transfer now keeps
  the old `sp` provenance across known shifts and unknown writes, and decodes
  the named source registers of writes to `sp` (`WritesSp`) so a direct named
  source is not lost either. Measured: `cargo test --offline -p avm-exec
  --lib` → **171 passed** (one new case,
  `a_named_pointer_in_sp_keeps_its_provenance_across_writes`, with seven
  refused cases and one admitted control), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (57 admitted, 154 refused)** (no selftest
  fixture changed). The shape pin adds the new test name, the provenance
  helper and the `WritesSp` effect.
  Guarded-stack memory stores now keep existing facts. `gcsstr`/`gcssttr`
  were not decoded by `effect`, so they fell through to the undecoded clear
  and dropped a live copy and every tracked `sp` slot. For example `bti c;
  mov x5, x21; gcsstr x0, [x2]; br x5`, the same shape through `gcssttr`, and
  `bti c; str x21, [sp]; gcsstr x0, [x2]; ldr x7, [sp]; br x7` were admitted.
  Both now decode as `Registers` with an empty mask and `store: true`, so they
  keep the slots and live copies; the store check still refuses a source that
  holds a named register. Measured: `cargo test --offline -p avm-exec --lib`
  → **172 passed** (one new case,
  `a_guarded_stack_memory_store_keeps_existing_facts`, with three refused
  cases and one admitted control), and `./target/debug/lfi-verify --selftest`
  → **211 case(s) held (57 admitted, 154 refused)** (no selftest fixture
  changed). The shape pin adds the new test name and the guarded-stack
  memory-store comment.
  A normal branch join now keeps every copy and spill fact either arm proves.
  The join used to be an intersection, so an arm that copied x21 into x5 (or
  spilled it into an `sp` slot) and an arm that left the register or slot
  untracked dropped the fact at the join, and `mov x5, x21; cbz x0, +8; mov
  x5, x0; br x5` was admitted on the arm that still held x21. `merge` now
  keeps a register provenance present on either arm and a tracked slot from
  either arm, while a frame derivation from one arm stays affine as before.
  Measured: `cargo test --offline -p avm-exec --lib` → **173 passed** (one new
  case, `a_join_keeps_a_single_path_copy_or_spill`, with two refused cases and
  one admitted control; `a_copy_chain_survives_a_branch_target` now refuses
  that case and keeps an untracked-branch control, and the three conditional
  edge tests keep their infeasible-edge controls as skipping paths), and
  `./target/debug/lfi-verify --selftest` → **211 case(s) held (56 admitted,
  155 refused)** (the existing `branch-through-a-copy-on-one-path-only`
  fixture now expects refusal; no fixture added or removed). The shape pin adds
  the new test name and the join comment.
  Tagged pointer arithmetic now keeps its frame derivation and provenance.
  `addg`/`subg` with a nonzero immediate or tag, `irg`, `gmi` and
  `subp`/`subps` were decoded as plain writes, so the result lost the source's
  frame offset or named provenance. For example `bti c; str x21, [sp, #16];
  addg x9, sp, #16, #0; ldr x10, [x9]; br x10`, the same shape through
  `subg`/`irg`/`subp`/`subps`, and `bti c; irg x9, x21, x0; br x9` or
  `bti c; gmi x5, x0, x21; br x5` were admitted. `addg`/`subg` now return
  `AdjustFrame` with the scaled immediate, `irg` returns a zero-delta
  `AdjustFrame` from the address operand, `gmi` returns a zero-delta
  `AdjustFrame` from the mask operand (the result can equal it when the tag
  bit is already set), and `subp`/`subps` return `AdjustFrameByRegister` with
  the subtract flag so a frame-derived base becomes affine through an
  untracked offset. Measured: `cargo test --offline -p avm-exec --lib` →
  **174 passed** (one new case,
  `tagged_pointer_arithmetic_keeps_the_frame_derivation`, with nine refused
  cases and three admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (56 admitted, 155 refused)** (no selftest
  fixture changed). The shape pin adds the new test name and the
  `AdjustFrame` source expressions.
  SVE address arithmetic now keeps a frame-derived source affine. `addvl`,
  `addpl`, `addsvl` and `addspl` with a nonzero immediate add an unknown
  multiple of the vector or predicate length to their source. Decoded as a
  plain write, a result from `sp` or a copied frame base lost that derivation,
  so `bti c; str x21, [sp, #16]; addvl x9, sp, #1; ldr x10, [x9]; br x10`
  (and the same shape through `addpl`/`addsvl`/`addspl` or a copied `sp`) was
  admitted. These forms now return `FrameAffine` from their source, and the
  transfer function marks the destination affine when the source is
  frame-derived, with a zero immediate still decoded as a copy and a write to
  `sp` still refused while a tracked slot is live. Measured: `cargo test
  --offline -p avm-exec --lib` → **175 passed** (one new case,
  `sve_address_arithmetic_keeps_the_frame_base_affine`, with five refused
  cases and two admitted controls), and `./target/debug/lfi-verify --selftest`
  → **211 case(s) held (56 admitted, 155 refused)** (no selftest fixture
  changed). The shape pin adds the new test name and the `FrameAffine` effect.
  SVE scalar increment and decrement forms now keep a frame-derived
  destination affine too. `incb`/`inch`/`incw`/`incd`, `decb`/`dech`/`decw`/
  `decd`, and the saturating `sqinc*`/`sqdec*`/`uqinc*`/`uqdec*` families
  update their destination in place by an unknown multiple of the active
  element count. Decoded as a plain write, a destination copied from `sp` or
  a frame base lost that derivation, so `bti c; str x21, [sp, #16]; mov x9,
  sp; incb x9; ldr x10, [x9]; br x10` (and the same shape through `decb`,
  `sqincb` or `uqdecd`) was admitted. These forms now return `FrameAffine`
  from the destination itself when the destination is not `xzr`, so a
  frame-derived destination becomes affine while an untracked or named
  destination is still cleared. Measured: `cargo test --offline -p avm-exec
  --lib` → **176 passed** (one new case,
  `sve_scalar_increment_keeps_the_frame_base_affine`, with four refused
  cases and three admitted controls), and `./target/debug/lfi-verify
  --selftest` → **211 case(s) held (56 admitted, 155 refused)** (no selftest
  fixture changed). The shape pin adds the new test name and the
  `sve_scalar_increment` classification.
  Arithmetic that adjusts a named register or its copy now keeps the derived
  origin. `add`/`sub` with a nonzero immediate or register operand, the
  extended-register and SVE address forms, the SVE scalar increments and the
  tagged `addg`/`subg`/`subp`/`subps`/`irg`/`gmi` forms were decoded as plain
  writes or copies, so a branch or store through the result was admitted:
  `bti c; mov x5, x21; add x5, x5, #16; br x5`, `bti c; add x5, x21, #1;
  br x5`, `bti c; mov x5, x21; add x6, x5, x0; br x6`, `bti c; mov x5, x18;
  add x5, x5, #4; str x5, [x0]` and `bti c; mov x5, x21; stg x0, [x5], #16;
  br x5` (and the same shapes through `addvl`, `incb`, `addg`/`subg`,
  `subp`/`subps`, and the SVE scalar saturating increments) were admitted.
  `AdjustFrame` now keeps `provenance_from` of its base for every immediate,
  not only the zero immediate; `AdjustFrameByRegister` keeps the base or index
  provenance; and `FrameAffine` keeps the base provenance, so a destination
  derived from x18/x21 by an adjustment is refused by the branch, store,
  vector-move and ZT0 checks like the copy itself. Measured: `cargo test
  --offline -p avm-exec --lib` → **172 passed, 5 failed** (the five failures
  are the hermetic runner/builder/loader tests that fail in this environment
  with `/bin/sh: not found` inside the sandbox; `verify::` alone is **97
  passed, 0 failed**, with the new case
  `an_arithmetic_adjustment_keeps_the_named_origin` holding seventeen refused
  cases and two admitted controls), and `./target/debug/lfi-verify --selftest`
  → **211 case(s) held (55 admitted, 156 refused)** (the existing
  `branch-through-a-copy-after-a-writeback-memory-tag-store` fixture now
  expects refusal; no fixture added or removed). The shape pin adds the new
  test name and the provenance lines.
  **What still stays the general
  gap:** an address computed by arithmetic the pass does not follow (a logical
  or multiply operation on a copied named register, a nonzero register offset
  through an arbitrary base, an arbitrary base, or a value loaded from the
  cell's own data) can still name a slot or a branch target without
  attribution; closing that needs the full memory model or cell-format
  guarantee named below.
Blocked:
- **HARD STOP RULE (2026-12-19):** Exotic ARMv8.5–v9.4 opcode-by-opcode
  decoding (SME/SME2/ZT0/SVE/MTE/MOPs/etc.) is **CLOSED / FROZEN at 211
  selftest cases**. Do NOT add further extension decoders to `verify.rs` unless
  a real emitted `.avm` cell fails `lfi-verify` or a concrete baseline-AArch64
  soundness bug is found; the general memory bound below stays stated as a gap.
- Register-indirect branches (`br`/`blr`) are not tracked through memory *in
  general*, per “Not claimed” above: the two registers whose contents this tree
  defines are refused by name, the value's provenance is followed through `mov`
  copies across branch targets (a join keeps a copy or spill fact that either arm proves), and
  since 2026-12-14 through the `sp`-relative spill/fill pair — the shape a
  register allocator emits — and a store of either register through anything
  else is refused outright, in every size and ordering the decode names, and
  a move of either into a SIMD/FP register or into ZT0 (`movt zt0[...], Xt`) is
  refused at the move (2026-12-16 and 2026-12-17, above), so the two named
  registers cannot reach memory by a store it can name or by a GPR-to-vector or
  GPR-to-ZT0 move it names. What is
  left is the general case: a value the pass never attributed (loaded from
  the cell's own data), a store form the decode does not name (the remaining
  SVE memory forms are still decoded as writing no general-purpose
  register, while the scalar, pair and unprivileged SIMD/FP loads and stores
  and the advanced SIMD structure forms are followed or refused by the memory
  model since 2026-12-20,
  the non-memory SVE scalar forms are decoded as writing bits 4:0 or
  copying a zero-immediate address source, the non-memory SVE vector and
  predicate forms are decoded as writing no general-purpose register, the
  add/subtract-with-carry forms, the tagged add/subtract forms (`addg`/`subg`)
  and the tag arithmetic forms (`subp`/`subps`/`irg`/`gmi`) are decoded as
  writing bits 4:0, with register 31 as `xzr` in `subp`/`subps`/`gmi` (which
  writes no general-purpose register) and as `sp` in `irg`, and the
  data-processing (1 source) forms (`rbit`, `rev16`/`rev32`/`rev`,
  `clz`/`cls`, and the `pac*`/`aut*`/`xpac*` forms are decoded as writing
  bits 4:0 (no general-purpose register when the destination is 31), with the
  pointer-authentication forms keeping the address operand's provenance),   the min/max immediate forms (`smax`/`smin`/`umax`/`umin` with an 8-bit
  immediate) are
  decoded as writing bits 4:0 (no general-purpose register when the
  destination is 31), the checked pointer add/subtract forms (`addpt`/`subpt`)
  are decoded as writing bits 4:0 (register 31 there is `sp`, so a write to it
  drops the tracked slots), the unprivileged atomic read-modify-write forms
  (`ldtadd`/`ldtclr`/`ldtset`/`swpt` and the `stt*` aliases) are decoded as
  writing bits 4:0 (no general-purpose register when the destination is 31,
  the `stt*` aliases) and as storing Rs (bits 20:16) to memory, the memory
  copy and memory set forms (FEAT_MOPS `cpyfp`/`cpyfm`/`cpyfe`,
  `cpyp`/`cpym`/`cpye`, `setp`/`setm`/`sete`, `setgp`/`setgm`/`setge` and
  their option variants) are decoded as writing Rd, Rn and, for a copy, Rs
  (no general-purpose register when a written field is 31) and as storing
  memory (the set group reads its data source Rs), the ordered, acquire and
  release pair forms (FEAT_LRCPC3 `ldiapp`/`stilp` and FEAT_LSCP
  `ldap`/`ldapp`/`stlp`) are decoded as writing both transfer registers and,
  on a write-back form, the base (a store writes only its write-back base),
  and as storing memory for the store half (both transfer registers are its
  sources), and the
  SIMD/FP non-memory forms are decoded as writing bits 4:0 for the moves and
  FP conversions into a general register and as writing no general-purpose
  register for the rest, conditional compares, the compare-and-branch forms,
  the flag-manipulation forms and the non-writing system-encoded forms (`chkfeat` writes x16, `gcspopm`/
  `gcsss2` write their operand, and the guarded-stack stores drop the slots)
  as writing no general-purpose
  register; the tag-only stores
  `stg`/`stzg`/`st2g`/`stz2g`/`stgm`/`stzgm` are decoded as writing no value
  and the tag loads `ldg`/`ldgm` as writing Rt only,   and the authenticated
  loads `ldraa`/`ldrab` (including the negative offsets whose sign bit is in
  bit 22) as writing Rt and, in the pre-index form, the base, and
  the acquire loads `ldapr`/`ldaprb`/`ldaprh` as writing Rt only, and the
  unprivileged acquire loads `ldapur`/`ldapurb`/`ldapurh`/`ldapursb`/
  `ldapursh`/`ldapursw` (including the signed 32-bit `ldapursb`/`ldapursh`
  forms whose bit-22 opcode splits them from the 64-bit class) as writing Rt
  only, and the signed loads `ldrsb`/`ldrsh`/`ldrsw` in the unscaled,
  pre/post-index,
  unprivileged and register-offset forms are decoded as writing Rt and the
  write-back base, and the
  exception-generation forms `brk`/`hlt`/`dcps1`-`dcps3`/`tenter`/`tcancel`, and
  the SME ZA memory forms `ld1b`-`ld1d`/`st1b`-`st1d` and the ZA array and
  multi-vector forms `ldr`/`str za[...]`/`ld1q`/`st1q`, and the SME
  non-memory forms (outer products, ZA array vector moves and the ZT0
  transfers except `movt Xt, zt0[...]`, which writes Rt) as
  writing no general-purpose register;
  `stset` is now read as the LSE bit-set store, whose Rs operand is a source,
  and `stlur`/`st64b` are read too; the unprivileged-release and 64-byte block
  forms are decoded in the copy pass), and a value assembled
  from
  bytes the pass cannot attribute at all. Closing *that* needs a memory model
  the pass does not have —   an arbitrary address computing an arbitrary slot, plus enough aliasing
  to say two addresses name the same bytes — or a feature the cell format does
  not carry (a per-word target-free guarantee, e.g. hardware BTI on every byte
  or a sandbox that faults a branch outside `PROT_BTI`-mapped text). Since
  2026-12-20 the pass follows `sp`-derived base registers, 64-bit pair loads
  and zero-register-offset loads, so copying `sp` into a register, adding or
  subtracting an immediate, or indexing by `xzr` no longer launders a spilled
  address; SIMD/FP scalar, pair, unprivileged and advanced SIMD structure
  loads that overlap a tracked slot are refused and their stores clear only
  the slots they cover, the 32- and 64-bit returning atomic
  read-modify-write and compare-and-swap forms attribute the old value to
  their destination, the 32- and 64-bit `ldapur` loads attribute their
  signed-offset slot, the 32- and 64-bit ordered pair loads attribute both
  slots, the 32- and 64-bit exclusive/ordered loads attribute the tracked
  slot, `ld64b` attributes eight consecutive slots, the authenticated
  `ldraa`/`ldrab` loads attribute their signed-offset slot (and move their
  base on the pre-index form), and the 32- and 64-bit unprivileged `ldtr`
  and non-temporal pair `ldnp` loads attribute their signed-offset slots,
  zero-register destinations or an identity `sp` write no longer drop the
  tracked slots, non-write-back 32-bit pair loads keep the base and tracked
  slots, frame-derived bases at unknown offsets are refused when a tracked
  slot exists, and narrow stores clear only their own byte range; arithmetic
  that adjusts a copied named register (`add`/`sub` immediate, register and
  extended-register forms, SVE address arithmetic, SVE scalar increments,
  tagged adds and write-backs) keeps the origin since 2026-12-25, so a branch
  or store through the result is refused; addresses computed in any other way
  remain the stated gap.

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
Done (2026-12-09): **the offset half measured in the x21/base combination it is
about.** `pinned_reg_entry_installs_the_arena_base`'s child now enters the same
three boundary addresses as the immediate-base test — `base + limit`,
`base + 2^32 + 8` and `base - 8` — through `enter_jit`, so the base is the value
the entry installed in x21 rather than a `iconst` baked at emission, plus an
out-of-region store. The expected value is the clamped base cell (11) in every
case; a clamp that read a stale x21, or that trusted a 32-bit offset (which
would read `base + 8`), returns 22. So the sentence below — the offset is not a
bound — is now measured with the pinned base and not only derived from the
immediate form. The masking claim itself stays arithmetic and is not a run:
`uextend` of the low 32 bits of `2^32 + 8` is 8.
Remaining:
- `[x21, wN, uxtw]`: the base half is done, the offset half is **not a bound**
  (2026-12-08), so the software clamp stays. When the reservation is on the
  base is already x21, read through `get_pinned_reg` (no instruction, no
  immediate). A 32-bit offset does not replace the limit compare, though: it
  masks the address to `base + 2^32`, which bounds an access only when the
  region is itself 4 GiB wide, and L6 sizes the arena from
  `[limits] arena_bytes` (8 MiB by default), so an offset of `2^32 + 8`
  truncates to 8 and names a cell *inside* the region. The three shapes that
  form would need a checked pass to catch are measured in
  `sandbox_intrinsics_clamp_to_the_configured_region` (immediate base) and in
  `pinned_reg_entry_installs_the_arena_base`'s child (base in x21): the byte at
  `base + limit` (the limit is exclusive), `base + 2^32 + 8` (a legal 32-bit
  offset and far outside a 32-byte region, which the clamp redirects to the
  base rather than reading as its low word), and `base - 8` (a difference that
  wraps to ~2^64 and is caught only because the compare is *unsigned*). The
  masking claim itself is arithmetic, not a run: `uextend` of the low 32 bits
  of `2^32 + 8` is 8. CLIF also has no base+offset form that pins the base to
  x21, so the checked lowering keeps subtract / compare /
  `select_spectre_guard`; what exists now is the pass that would refuse the
  `uxtw` form if it were emitted unclamped (below), not an alternative lowering
  that needs it.
Done (2026-12-09): **the checked pass that `[x21, wN, uxtw]` must satisfy.**
Every checked compile runs `cps.rs::audit_sandbox_addresses` over each emitted
CLIF function after `audit_direct_calls` and before `define_function`: every
`load`/`store` must take its address from `select_spectre_guard`, the value
`sandbox_clamp_addr` returns. A lowering that instead addressed
`base + uextend(wN)` — the 32-bit `uxtw` form, whose offset wraps for a region
narrower than 4 GiB — is refused as `LFI-5001` naming the function, and the
audit is skipped for an unchecked compile, which may dereference raw pointers by
design. Tests: `sandbox_audit_tests::the_sandbox_audit_refuses_an_unclamped_access`
builds both functions (a bare load, and the subtract / compare /
`select_spectre_guard` shape) and requires the first to be refused with
`LFI-5001` and the second to pass; `region_override_tests` compile
`__sandbox_load` with `require_sandbox`, so they prove the audit accepts what
the lowering really emits. Negative control, measured: making
`sandbox_clamp_addr` return its input (dropping the guard) turns
`a_compile_uses_the_region_it_was_given` red with `LFI-5001: function 'f0' has a
memory access whose address is not the sandbox clamp's select_spectre_guard`.
- `svc` is unreachable for two measured reasons, and neither is an ISA flag.
  The CPS opcode table has no `svc` (`ISA_REGISTRY` in
  `safestos/cranelift/src/isa.rs`, mirrored by `mm0/isa.mm0` and held to it by
  `test/CpsCodecTest.ml`), so no CPS byte can lower to the instruction; and the
  symbol gate refuses the *names* — `svc`, `__svc`, `syscall`, `prctl`, … — as
  `test/CpsAuditTest.ml`'s `every forbidden name in the table is refused`
  measures: it walks `Cps_audit.default_policy ()`'s own table, requires
  `LFI-2001` naming each entry, and admits an unlisted `uk_version` in the same
  run so the loop cannot pass for a gate that refuses everything. Dropping
  `svc` from the table fails that test (the loop alone would not notice, which
  is why the name is also asserted present). A cranelift flag that removes the
  instruction is not among those `hardened_flags()` sets
  (`safestos/cranelift/src/lib.rs`), so a future opcode would need the name gate
  plus a source-level check rather than a flag.

### L6 — unfer manifest and host policy (arena, per-module regions and allowlist done)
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
- `[limits] allowlist = "<file>"` is host policy *over* that decision, not a
  second grant list: the named file (relative to the module directory) holds
  one kernel symbol per line, `#` starts a comment, and it narrows `[grants]
  kernel`/`zenodo` to the intersection. A grant the file omits refuses the
  load (`LFI-6002` naming the omitting file and each dropped symbol) rather
  than being dropped, so a typo in the file cannot read as a denied symbol; a
  symbol the file names but the manifest did not grant stays ungranted; a
  missing or empty file is an error rather than "no policy" or "allow
  nothing". `ModuleHost::load` and `swap` apply it to the engine they install
  (`module::restrict_kernel_grants`), and `modhost authorize` applies the same
  file to its one-symbol decision. Tests:
  `module::tests::the_allowlist_file_narrows_kernel_grants` (parsing, the
  narrowing, the refusal naming only the omitted grant, the missing and empty
  file) and `tests/module_tests.rs::the_allowlist_file_gates_a_loaded_module`
  (a real load refused, then admitted once the file names the grant; removing
  the load-time call makes it panic).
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
whose watchdog cannot be armed is refused instead of run unbounded. The line
that *reaches* the caller is written by the daemon instead, because a frame
queued by the process being killed does not survive that kill (measured below);
the worker's SIGKILL fires at `budget + 500 ms` and is the backstop for a worker
the daemon's connection close cannot stop.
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
`(result, used)`, which the parent publishes with `cps::set_arena_used`. The
budget it compiles with is mandatory: `run_guest_in_arena` refuses `fuel <= 0`
with `LFI-7006` before compiling (§L2), so the worker cannot be asked to run
unmetered code. Two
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

Done (staging, 2026-12-07): `make stage-bridge` now copies `cps_worker` and
`modhost` next to `./austral` as well as the `.so` it already staged, so a
hosted module's deployment layout is one directory rather than the cargo tree.
`isolation::worker_path` probes beside the executable first, so the staged copy
is the worker such a module finds. Measured by `scripts/lfi-acceptance`: the
same isolate entry runs from a staged directory with `AUSTRALVM_CPS_WORKER`
unset and no release tree, and the run is refused with `LFI-7003 … (cps_worker)`
once the sibling worker is moved away — the sibling, not the fallback, is what
ran. A tree that has not built the bins is unaffected (the recipe skips a
missing bin and `worker_path` falls back to the release directory).

Done (2026-12-14, first on-device run, in a Waydroid container: Android 13 /
API 33, aarch64 image, `adb` attached): the app was built for `arm64-v8a` with
the staged OpenShell assets, installed, and its terminal ran
`openshell-android sandbox create`; logcat recorded the L7 boundary end to end:

```
OpenShellDaemonService: Binding OpenShell worker for session sess-…
ActivityManager: Start proc …:com.termux:…OpenShellSandboxService/u0i5
OpenShellDaemonService: Started OpenShell worker for session sess-…
OpenShellDaemonService: Entered session sess-…: arena bytes=8388608
  base=280168487464960 guards=[280168487460864,280168495853568] seals=7
```

`u0i5` is the ephemeral isolated UID, so the worker ran in `isolated_app`;
`seals=7` is `F_SEAL_SEAL|F_SEAL_SHRINK|F_SEAL_GROW` re-read from the memfd by
the worker, and the two guards are the pages before `base` and after
`base + 8388608`, sized by `policy.arena_bytes` (8 MiB). The host connected that
arena itself rather than trusting the frame.

The run also found four things the host-only suite cannot see, all fixed in
`../termux-app` (uncommitted there):

- Android 13 refuses a descriptor in the Intent of `startService`
  (`RuntimeException: Not allowed to write file descriptors here` at
  `Parcel.writeFileDescriptor` ← `Intent.writeToParcel` ←
  `IActivityManager$Stub$Proxy.startService`), so `OpenShellDaemonService` now
  binds the isolated service and hands the connected socket over Binder
  (`IWorkerAttach.attach`, `app/src/main/aidl/com/termux/app/openshell/
  IWorkerAttach.aidl`).
- The manifest named `.openshell.…`, which resolves to `com.termux.openshell`,
  while the classes live in `com.termux.app.openshell`; the daemon service was
  "not found" until the four entries were corrected.
- `TermuxApplication.onCreate` crashed in the isolated process (`UserManager`
  is null there, so `getSharedPreferences` throws); it returns early for an
  isolated UID now.
- `TermuxInstaller` called `Os.mkdir(path)`, which has no such overload.

The run after that one got further, and found three more device-only defects,
all fixed in `../termux-app` (uncommitted there) and re-measured on the device:

- **One exec ended the worker.** The worker sends `worker.exit` after *each*
  command, and the daemon read that frame as the worker's death: it dropped the
  worker channel, marked the session stopped and emitted `sandbox.stopped`, so
  the host unbound the isolated service and Android killed it (`isolated not
  needed`). That is the whole of the "killed about 8 s after the arena" symptom
  seen on 2026-12-14 — it followed the *first exec*, not a timer. `worker.exit`
  now only carries the command's exit status; the session ends when the worker
  connection closes or `sandbox stop` runs, and the connection close emits
  `sandbox.stopped`.
- **A re-bound service was handed a closed descriptor.** When the isolated
  process died, Android recreated the still-held binding and called
  `onServiceConnected` again, this time with the `ParcelFileDescriptor` the
  first call had already closed (`RuntimeException: Bad file descriptor` at
  `Parcel.writeFileDescriptor`), and that failure path then reported the
  *session* as stopped. One handoff per session now, and a re-bind releases the
  binding instead.
- **No budget reached the worker.** `exec` documented `budget_ms`, the worker
  honoured it, and neither the daemon nor the CLI sent it, so every command ran
  under the 30 s default. The request's `budget_ms` is forwarded now, and the
  CLI takes `sandbox exec … --budget-ms N -- argv`.

Measured on the device (Android 13 in Waydroid, `arm64-v8a`, one app instance
per run, session taken from the `create` reply):

```
create: {"name":"demo3","session":"sess-14540519b863beaffcdcf29294b9d522","state":"spawning"}
ready after 1s; selinux="android_app//&lxc-waydroid (complain)"
exec echo hello -> {"stream":"stdout","data":"hello\n"} {"stream":"exit","code":0}
exec pwd        -> {"stream":"stdout","data":"/\n"}   {"stream":"exit","code":0}
list            -> state "ready"   (the worker survived both commands)
stop            -> {"state":"stopped"}
```

and the watchdog, with a 2000 ms budget against a peer that accepts the
connection and never answers (`budget 2000 ms`, `fetch`):

```
OpenShellWorker: worker received cmd=exec
OpenShellDaemonService: Worker for session … was re-bound after it exited; releasing the binding
OpenShellDaemon: connection ended: attached=Some("sess-835ee1…")
exec fetch -> {"stream":"exit","data":"worker disconnected","code":1}
list       -> state "stopped"
```

So the SIGKILL is no longer host-only: the process hosting the worker died at
its budget. And `selinux` reads `android_app//lxc-waydroid
(complain)` rather than `u:r:isolated_app:s0`: Waydroid runs SELinux in
complain mode, so the domain boundary here is the ephemeral UID and the kernel's
isolated-process limits, not the `isolated_app` policy AOSP would apply. The
arena, the seal count and the SIGKILL are unaffected by that.

Two live sandboxes in one app instance were not possible on the build that
produced the `Bad file descriptor` note above. The current build came further,
and the exec half is now measured too (2026-12-16, the same Waydroid device
with this tree's `arm64-v8a` build reinstalled; the device had another
`com.termux` build, versionCode 13200, whose signature did not match):

```
create two-a -> state "spawning"   create two-b -> state "spawning"
both ready after 1s
list         -> two-a "ready", two-b "ready", different sessions
exec two-a   -> {"data":"from-two-a\n","stream":"stdout"} {"code":0,"stream":"exit"}
exec two-b   -> {"data":"from-two-b\n","stream":"stdout"} {"code":0,"stream":"exit"}
list         -> two-a "ready", two-b "ready", both still live
```

No second handoff failed, so the earlier "one sandbox per app instance" reading
was a property of that build, not of the design. The earlier exec half lost the
device to another session's install (versionCode 13200) at 11:42; re-running
`/data/local/tmp/l7-two.sh` after reinstalling this build measured both workers
answering their own commands (`from-two-a` and `from-two-b`, each exit 0) and
both still `ready` afterwards.

Two defects were left by that run and are now fixed, both in `../termux-app`
(uncommitted there). They were found by instrumenting the path instead of
reading it.

- **The overrun report cannot come from the process being killed.** The frame
was lost for two reasons, measured one after the other. First the daemon served
`net.request` on the worker's own connection thread, so that thread sat inside
the 10 s proxy read (5 s connect, 10 s read) while the watchdog's frame arrived
behind it. Moving the proxy answer to a helper thread fixed that half — and the
next device run showed the frame still lost, now with the connection thread
free. Second: the watchdog's `write(2)` of 166 bytes returned 166 (the
instrumentation now in `sandbox::fire` logs `wrote=166 of 166`) and the daemon
then read `Connection reset by peer (os error 104)` instead of a frame. A frame
queued by a process that is SIGKILLed in the same millisecond is not a report
anyone can rely on; `the_watchdog_frame_reaches_the_other_end_before_the_kill`
proves it is the kill and not the write, by driving the same sequence against a
single-threaded host child, which delivers the frame.
- **The daemon, which survives, now says what happened.** `exec` carries the
budget explicitly (so both sides cannot disagree), the daemon holds the command
to it, and on overrun it writes `LFI-7001: wall-clock budget exceeded (N ms);
killing worker` into the exec stream, follows it with an `exit` frame
(`data: "budget exceeded"`, `code: 1`), marks the session stopped and shuts the
worker connection down, so the worker sees EOF instead of running on with
nobody listening. The worker's own watchdog still writes the same line and
still SIGKILLs, but at `budget + 500 ms` (`Watchdog::arm_after`), after the
surviving party has had its turn.

Host evidence for that half is `a_budget_overrun_is_reported_by_the_daemon`
(the two frames, the stopped session, the closed worker connection) and
`worker_frames_survive_a_blocking_net_request` (a worker frame relayed while a
`net.request` is still blocked; with the synchronous arm restored the test
fails on its 10 s read timeout, so the relay half has a negative control). All
55 cases of `cargo test` in `../termux-app/openshell-android` pass.

Measured on the device after the fixes (Android 13 in Waydroid, `arm64-v8a`,
`--budget-ms 2000` against the listener that accepts and never answers):

```
OpenShellWorker: worker starting: session=sess-c5069a… fd=67 (from 68)
OpenShellWorker: worker received cmd=exec
exec fetch -> {"stream":"stderr","data":"LFI-7001: wall-clock budget exceeded (2000 ms); killing worker\n"}
            {"stream":"exit","data":"budget exceeded","code":1}
OpenShellDaemon: exec overran its budget: session=sess-c5069a…
OpenShellWorker: worker loop ended: session=… error=Broken pipe (os error 32)
ActivityManager: Killing …OpenShellSandboxService… (adj 0): isolated not needed
list       -> state "stopped"
```

The line reaches the client because the daemon writes it; the worker sees EPIPE
in the same millisecond and the isolated process is reaped at the budget, so the
worker's own SIGKILL never fires on this path (no `OpenShellWatchdog` line).
The ordinary path is unchanged in the same session: `exec echo hello` →
`hello`, `exec pwd` → `/`, both exit 0, the listing still reads `ready` between
them, and `stop` answers `stopped`.

The same run found one more device-only defect, now fixed: the worker wrapped
the descriptor Java owns (`ParcelFileDescriptor.getFd()`) in a `UnixStream`, so
both sides closed it — `fdsan: attempted to close file descriptor 68, expected
to be unowned, actually owned by ParcelFileDescriptor …` — and a close of an fd
the worker does not own can hit a number Java has since reused. `worker::run`
now works on `fcntl(F_DUPFD_CLOEXEC)` and logs `fd=67 (from 68)`; the fdsan line
is gone from the run after it.

The same session records what the kernel *provides* for the sealed arena and the
speculation controls, which the host-only suite cannot answer (`speculation` and
`cpu` joined the daemon's `Entered session` line: the worker already reported
them in its `sandbox.enter` reply and nothing read them):

```
OpenShellDaemonService: Entered session sess-943b0c…: arena bytes=8388608
  base=… guards=[…] seals=7
  speculation={"indirect-branch":"unsupported","store-bypass":"disabled-noexec"}
  cpu=0
```

So `store-bypass` took `PR_SPEC_DISABLE_NOEXEC` on this Waydroid kernel — the
Spectre v1 class is off for the worker and stays off across a later `exec` —
while `indirect-branch` is `unsupported`: that kernel has no BHB mitigation, and
the answer is recorded rather than assumed. `seals=7` is unchanged, the arena is
8 MiB (`policy.arena_bytes`) with both guards, and the workload cases still
answer `hello` / `/` with exit 0.

Still open from this stage: the W^X transition and the guarded-mapping edge
cases stay measured by `../termux-app`'s own suite on the host, since the
device exercises them only through the workload.

### L8 — End-to-end acceptance
A module that (a) computes a real workload, (b) attempts a forbidden symbol
and is refused at L1, (c) overruns fuel and is killed at L2/L6, (d) attempts an
out-of-bounds access and stays in its arena at L3, (e) runs as an isolated
worker with a sealed arena at L7, (f) allocates a record and stores into it, so
the load-time `LFI-5001` audit has to trust the allocator's pointer as well as
the clamp. Each failure mode gets its diagnostic code in the transcript.

Done (2026-12-07): `scripts/lfi-acceptance` compiles and hosts one module per
behaviour from `examples/lfi-acceptance/` through this tree's own `austral` and
`modhost`, and the transcript is the evidence (measured on this aarch64 host,
all nine lines `[pass]` after (f) joined on 2026-12-10):
- (a) `Workload.aum` runs its loop and returns; `modhost` prints `main: …` and
exits 0.
- (b) `Denied.aum` imports `clock_gettime`; the **compile** is refused with
`LFI-2001: Denied: function 'main' calls forbidden host symbol 'clock_gettime'`
and no `module.cps` is written, so nothing can be loaded around the gate.
- (c) `Fuel.aum` loops forever; with `[limits] fuel = 100` the host dies on
SIGABRT (status 134) with `Austral: Fuel budget exhausted`.
- (d) `Oob.aum` reads through a reference to address 4096, which no mapping of
the cell owns; with `--lfi-sandbox` the read names `__sandbox_load`, the
clamped access lands in the arena and the host exits 0 instead of faulting.
- (e) the same workload under `[limits] isolate = "process"` returns through
the exec'd `cps_worker`, and the fuel module under the same limit is no longer
a host abort: the worker aborts and the host answers `LFI-7003: the isolated
worker was killed by signal 6 before returning a result`, exiting 1. It said
`exited with status -1` until the signalled case was separated from an exit
code: a signal has none, and `-1` read as one.

Added 2026-12-10, reconciling the transcripts with L5's `LFI-5001` audit:
- (f) `Record.aum` allocates a record (`Pair(left => 0, right => 0)`), writes
both fields through a reference and reads one back. Its store address descends
from `__record_new` — the lowering's call to `au_alloc` — so the load only
succeeds because `audit_sandbox_addresses` trusts the allocator's pointer as
well as the clamp. The case asserts `__record_new` is in the emitted CPS before
it runs, so a lowering that stopped allocating there could not leave the case
silently measuring nothing, and it fails by name when the load answers
`LFI-5001`. Measured that day on this x86_64 host: all nine lines `[pass]` (the
other eight unchanged), `main: 281474839015440` for (f). The *refusing*
direction stays with `cps.rs::sandbox_audit_tests`, which builds the
`au_alloc`-shaped body and refuses it when the allocator index is absent or
names another import — no Austral source can express an unclamped checked
access, which is why (f) can only pin the accepting side.

L7's *sealed*-arena half lives in `../termux-app`: the `memfd` seals, the
speculation verdicts and the watchdog are measured on the device (L7's
transcripts above), and the W^X transition plus the guarded-mapping edge cases
are measured by that tree's own suite on the host. This script exercises the
exec'd worker, not the seal, and says so on every run. `verify-invariants` runs
it and reports a missing compiler, `modhost`, bridge `.so` or `cps_worker` as an
explained `[gap]`.

---

---

## 2b. Extension: dual-mode IPC, UI boundary and scaling tiers

A second sketch (2026-12-04) proposed a HaikuOS-shaped message layer, a
unified GPU text pipeline and Bevy-scale tiers. Its *shape* is worth adopting;
several of its premises are not true of these trees, and this section keeps the
first and corrects the second. L9's tier and transport are implemented and
tested; L10 (stages A–B) is a working boundary, L11 is a policy with no
evidence to measure on a host in this tree, and L12 (the fourth sketch, GPU
sharing) is a confinement specification whose host-side half already exists in
`safestos/gpu`. Each says so where it sits.

| Sketch premise | What these trees have | Adapted decision |
| --- | --- | --- |
| Trusted vs untrusted by **signing key** (`KEY_TRUSTED`/`KEY_UNTRUSTED`) | `src/auth.rs` grants (`ManifestAuthEngine`, UK-4001) per module manifest; `safestos/pkg/avm-manifest` ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md)) ships `FORMAT_V4` ML-DSA-65 signing (`FORMAT_V5` adds `prefix_profile`/`prefix_mode`) + mandatory `--allow-signer` allowlists in `australVM` | Keep `[limits] ipc` as a **host-enforced manifest cell** (deployer authority, matching `unfer`). If optional third-party attestation for trust-tier grants is added later (Open Decision 6), reuse `avm-manifest` ML-DSA-65 keys instead of inventing a second signing system. |
| 32-bit LFI window `[x21, x21 + 4 GiB)` | The clamp is 64-bit: `cps::Arena { base, len }`, and `x21` holds a 64-bit base in `enter_jit_in` | Keep 64-bit. A 32-bit window would widen every lowered offset and is not assumed. |
| `lfi-verify` as the verifier | This tree's equivalents are the L1 CPS gate (`lib/Cps_audit.ml`, `Cps_gate`), `cranelift_codegen::verify_function`, and the ISA census | No new verifier name; the ring's index checks are `select_spectre_guard` obligations (L3), stated where they are enforced. |
| `gpui-mobile`, `ratex`, `Slint`, `Bevy`; (2026-12-05) `fynix` | None of the three repos contains them, and no dependency in these trees names any of them | L10 specifies the **boundary only** (a module describes, the host draws); the renderer choice belongs to the host and is out of scope here. The `fynix` sketch's *shape* — a retained tree with fine-grained patches and Typst-style `set`/`show` rules — is adopted as the contract, because scoped styling is a confinement rule before it is a rendering one; the crate is not vendored and pinned by nothing (Open Decision 8). L11's “tiers” are a policy over which modules are resident and how they are scheduled, not an engine import. |
| `ASharedMemory` | L7's sealed `memfd` arena (`cps::arena_shared_fd`, `../termux-app/.../src/sandbox.rs`) | The ring is placed **inside the module's own arena memfd**, so it needs no second mechanism and no second descriptor. |
| (2026-12-05 GPU sketch) `virtio-gpu` + Venus/virglrenderer as the only safe GPU path | No guest kernel exists to hang a virtio device on, and the tree already has a module-facing GPU ABI that is *not* a device: `stdlib/gpu/Jobs.aui` → `rs_gpu_*` in `safestos/gpu/src/service.rs` (opaque ids, lengths, typed outcomes), checked by `safestos/gpu/src/validate.rs` (`naga` WGSL + `wrapper::audit`) | §L12 keeps the batch-is-data rule and adopts the sketch's four cautions (copy before validate, complexity budgets, no timing queries, replayer process), but the transport is L9's `Message` and the validator is the existing one. A virtio/Venus path would only be needed for an actual VM workload (`docs/spectrum_plan.md`) and is not planned. |
| (2026-12-05 GPU sketch) `!SharedRingCap` / `!PortCap`, `AHardwareBuffer`, DMA-BUF, timestamp queries | The tree's capability units are the manifest cell (`[limits] ipc`, host-granted via `check_ipc_tier`) and integer handles; no module holds an OS buffer handle or a query object | §L12 maps the two caps to `[limits] ipc` (port copied/mediated, ring first-party) and states that a module never receives a texture/`AHardwareBuffer`/DMA-BUF or a timestamp query. |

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

Done (both sides, in this tree): `examples/lfi-ring/Ring.aui` + `Ring.aum` are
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

The host half is `ModuleHost::hand_ring_page` (`safestos/cranelift/src/
module.rs`, returning `RingPage { base, layout, generation }`): it allocates the
page inside the module's own installed arena, installs the layout and the run's
generation through `ipc::ring_init`, and returns the address the module's
`attachRing` takes. Both directions of the tier decision are refusals, not
defaults — a port-only host will not hand a page to a manifest that asked
(`LFI-7102`, the same message the load path emits), and a ring host will not
hand one to a manifest that never asked. `tests/ipc.rs::
the_host_hands_a_granted_module_its_ring_page` measures the whole handshake:
the page lies inside the arena, a message pushed on **those bytes** pops back
unchanged with the host's generation, and a page read with another run's
generation is refused (`LFI-7106`).

Done (deployment half, 2026-12-09): the CLI that hands the page over is `modhost
host --ring-page`. It calls `hand_ring_page` with `RING_PAGE_SLOTS` 8 x
`RING_PAGE_SLOT_BYTES`, generation `RING_PAGE_GENERATION`, appends the four
words `attachRing(base, slots, slotBytes, generation)` takes to the call's
arguments **in that order**, and prints the page (`modhost: the module's ring
page is at 0x… (8x512 bytes,
generation 1)`; under `--json` a `ring_page` event with `base`, `slots`,
`slot_bytes`, `generation`). Both directions of the tier decision still decide
it: a ring manifest on a host without `--allow-ring` is refused at load
(`LFI-7102`), and `--ring-page` on a manifest that never asked answers `does not
ask` rather than a page. `tests/modhost_cli.rs::
the_ring_page_is_handed_to_the_entry_as_four_words` runs the real binary over a
synthesized module whose `run(base, slots, slotBytes, generation)` returns
`generation`; the result is the host's `1`, not the `0` a module that was passed
nothing would read. Measured negative control: with the handoff's `if ring_page`
rewritten to `if false` in place (restored, digest re-checked) the test fails
(`0 passed; 1 failed`), so the pass is the arguments arriving rather than the
call returning at all. `verify-invariants` pins the flag, the `hand_ring_page`
call, the test's name and the four pushes' order, inside the L9 tier check.
The slot width moved from 64 to 512 on 2026-12-14 (L10's pump is why): a
message that is one UI description does not fit 64 bytes — the demo tree's
frame is 112 — and the module is told the layout, so the deployment can hand
out a page its frames fit. The CLI test reads the new width (`8x512 bytes`, and
`slot_bytes: 512` in the `--json` event).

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
   the transport pin stays green. The same copy also inverts `check_gpu_grant`,
   so the L12 GPU-tier pin is measured by it too (§L12 stage B). Measured
   2026-12-04, `f73d43b3c`: gate `232
   passed, 13 explained gap(s), 1 failed`.

### L10 — The UI boundary (revised 2026-12-05: a retained-tree contract)

The sketch's renderer stack does not exist here, and importing it would not be
LFI work. What belongs in this plan is the contract that keeps an untrusted
module away from the renderer — and a third sketch (2026-12-05, the `fynix`
retained element tree: `no_std` + alloc, backend-agnostic, Typst-style `set` and
`show` rules, fine-grained retained patches) is useful for exactly that, because
"who may restyle a subtree" is a confinement question before it is a rendering
one. Its *shape* is adopted; the crate is not — `fynix` is in none of these
trees, is pinned by nothing here, and is a dependency of nothing in this plan
(Open Decision 8).

The boundary, in four rules:

- a module may **describe** a UI/LaTeX tree, never draw: the tree is a Mode B
  payload, validated against the depth/node caps before anything is batched
  (`ipc::Message`, `MAX_DEPTH=32`, `MAX_NODES=4096`);
- a trusted (`ipc = "ring"`) module may write pre-positioned instance arrays
  into its own ring — the host reads them as data with the same bounds checks
  as any other ring slot;
- no pointer from the host's compositor, GPU device or glyph atlas is ever
  placed in a module's arena, and the host never follows a pointer it read from
  one;
- **the mount boundary is the last writer.** A described subtree carries its own
  style tokens and `show`-style substitutions *of its own element kinds*, and
  the host applies its rules to the mounted subtree **after** the module's, so a
  tree cannot name a font, atlas, shader, window handle or fd: it asks for a
  token by name and the host resolves it or refuses the whole mount. An unknown
  token is a refusal, never a default — the same rule as `[limits] ipc`, which
  is never silently downgraded.

Two consequences worth stating, because the sketch is wrong about them for this
tree:

- a `show` rule here is a **syntactic table lookup over the decoded TLV**, keyed
  by element kind, never a callback into module code. The sketch's rules are
  Rust closures and proc-macro-generated prop getters bound to a host world;
  nothing like that can cross a process boundary, which is why the retained tree
  is entirely host-side and a Mode B module only sends the description its port
  binding can encode.
- an update is a **patch**, not a redraw: `(node id, changed fields)` pairs,
  where every id was issued by the host when it mounted the tree. A patch naming
  an id the host never issued is refused in the `LFI-71xx` IPC family, next to
  the existing tree caps, so a module cannot address a node it does not own.

On the Linux ARM64 target the same split holds for a Wayland shell: the
compositor (smithay or otherwise) and its retained scene graph are host-side,
client windows enter as imported textures, and a module tree describes chrome,
panels and widgets only — it never names a `WlSurface`, a DMA-BUF fd or a DRM
handle. The ring stays the only region shared, and it is the module's own arena
(`cps::arena_shared_fd`). On unrooted Android the display belongs to
SurfaceFlinger, so any compositor is *nested* inside the app's surface; L10
promises no system-wide display ownership.

**Staging** (none of this is built; each stage names the file and test that
would make it true, so the gap is specific rather than "UI work"):

- **A. Vocabulary and rule application, host side, no renderer. *Built
  2026-12-05.*** `safestos/cranelift/src/ui.rs`: a closed `Kind`
  (`panel`/`label`/`button`/`math`), `set` tokens resolved against a host
  `Policy` whose entries are `Host(value)` (pinned: the module's `set` is
  shadowed) or `Themed` (the subtree's value stands and its children inherit),
  `mount` returning the ordered `Mounted` list with host-issued ids, and
  `Patch` applied only to a token the host left `Themed` and an id the mount
  issued (`LFI-7140`/`LFI-7141`). `tests/ui.rs` measures all seven properties
  (mount order, host shadowing, themed inheritance, unknown token refuses the
  whole mount, patch on an unissued id, patch cannot move a pinned token, depth
  cap), and `scripts/verify-invariants` pins the shape — including that the file
  carries no `unsafe` block and no raw pointer type — as `LFI: the UI boundary
  is a table, not a callback (L10)`. Like the L9 pins this one is shape-only and
  names each test, so deleting a property fails the gate. The ordering half is
  its own pin — `LFI: the mount boundary is the last writer, in walk's order
  (L10)` compares the line numbers of the subtree `set` loop and the host token
  loop inside `walk`, because either grep alone stays green with the loops
  swapped — and it has the negative control `scripts/w3-drift-controls
  l10-mount-order`, which swaps the loops in a copy of `ui.rs` (read through
  `AUSTRALVM_LFI_UI_SRC`) and requires the ordering pin to fail while the table
  pin stays green.
- **B. The module-side half. *Built 2026-12-05 (frames and host sinks); the
  module's own encoder built 2026-12-07.*** A
  description is one `ipc::Message` field: `UI_TAG_DESCRIBE` carrying
  `[kind, [[token, value] …], [child …]]`, and a patch is `UI_TAG_PATCH`
  carrying `[node_id, [[token, value] …]]`. `ui::describe_message`/`patch_message`
  frame them, `ui::Mount::from_message`/`apply_message` consume them, and the
  two transports are `mount_from_ring`/`patch_from_ring` (a `ring_pop` from the
  page `ModuleHost::hand_ring_page` handed out, wrapped by `ModuleHost::mount_ui`
  / `patch_ui`) and `mount_from_port`/`patch_from_port` (a `PortTable` receive),
  so both modes land on the same host functions and the same bytes. The grammar
  refuses a frame of another shape (`LFI-7143`) and an element kind outside the
  closed set (`LFI-7142`); a two-field frame is refused, so nothing rides along
  with a tree. `tests/ui.rs` drives the ring with `ipc::ring_push` — the same
  bytes a module's `push` writes — and requires the ring mount to equal a direct
  `mount`, a ring patch to move only themed tokens and issued ids, and the port
  path to mount and patch identically. The module's half is built too:
  `examples/lfi-ring/Ring.aum` declares `pushDescribe(ring, kind, token,
  setting, childKind)` and `pushPatch(ring, node, token, setting)`, which write
  the `LFIM` header, the tag and the pointer-free TLV body at the slot's `+ 4`
  payload offset, set the slot's 4-byte length header and advance the control
  page's `head` — the layout `RingLayout`/`ring_push` install — refusing `-1`
  (layout/null page), `-2` (full), `-3` (tail past head) and `-4` (frame larger
  than the slot) without advancing `head`. The payload length is derived from
  the grammar before a byte is written, so a `-4` never runs past the slot.
  `examples/lfi-ring/RingFrameDemo.aum` installs the control page
  `ipc::ring_init` would install in an allocated region (it is a suite case
  that runs without a host, and stays one), pushes both frames, and decodes
  what it wrote — frame lengths (112 and 69), both tags, the node/kind/text/int
  productions, the slot headers and `head == 2` — returning `ExitSuccess` only
  if every byte is the wire `ui.rs` reads. It is a runnable suite case
  (`034-lfi-ring/003-push-a-tree`, compiled to C and executed by
  `test-programs/runner.py`), not a compile-only fixture.

  Done (live mount, 2026-12-09): the round trip the paragraph above used to
  leave to a deployment is measured through the host's own page API.
  `tests/ipc.rs::the_host_mounts_the_tree_a_module_pushed_into_its_page` calls
  `ModuleHost::hand_ring_page` (the page inside the module's arena, generation
  5), pushes a description into **those bytes**, mounts with
  `ModuleHost::mount_ui`, and requires the result to equal `ui::mount` of the
  same tree — then pushes a patch and requires `patch_ui` to move the themed
  `accent` and leave the pinned `fg` alone. A second mount on the emptied ring
  is `LFI_UI_FRAME`, not an empty tree. Before this, the ring page was only
  exercised against a `Vec<u8>` and `mount_ui`/`patch_ui` by nothing, so the
  host half of the boundary was tested against a buffer rather than against the
  page it hands out. Measured negative control: passing
  `page.generation + 1` to `mount_from_ring` inside `mount_ui` (restored by
  `git checkout`, digest re-checked) makes the test fail. `verify-invariants`
  names it in the L10 pin. The case where a *deployment* hands the page to a
  module entry is `modhost host --ring-page` (§L9).

  Done (module pushes a tree, 2026-12-14): the deployment case is measured too.
  `examples/lfi-ring/RingFrameDemo.aum` pushes the same two frames into the page
  `au_ring_page` answers (`hand_ring_page`'s record for the active arena), and
  `examples/lfi-ring/run_frame_jit.sh` compiles the example to one CPS bundle
  (`--emit-cps-bundle`) and runs `modhost host … --allow-ring --ring-page
  --call main --ui-style fg=7 --ui-theme fg --json`, which answers
  `ui_mount nodes=2` and `ui_patch id=1` — the host's `drain_ui_frames` mounted
  the module's description and applied its patch to the node the mount issued.
  The same script runs the refusal leg on the same bytes with no style rule for
  `fg` (both flags absent, not only the pin — a themed token is a rule that
  resolves): the mount is refused `LFI-7140` and no `ui_mount` is printed. A
  second refusal leg runs `examples/lfi-ring/RingFrameBadPatch.aum` (entry
  `badMain`): it pushes a valid description and a patch for node 11, which the
  mount never issues, and the host refuses the whole drain with `LFI-7141` —
  no `ui_mount` and no `ui_patch` is reported, so even the description ahead of
  the bad patch is not applied. The lowering arms this needed (the span/cast
  embeds, `au_ring_page()`, and the `rem`/unsigned-division symbols) are pinned
  in the same L10 gate check.
- **C. The renderer.** gpui-mobile / ratex / Bevy / smithay adapters are the host
  repository's work, not this plan's, and nothing here measures them. If a
  retained-tree crate is ever adopted it enters at this stage, vendored at a
  pinned revision behind the host boundary — never inside `cps_worker` and never
  in a Mode B sandbox, whose modules are Austral and hold no Rust closures.

Stages A and B are gates now; C is still a specification. Nothing on the host
side draws, no crate is vendored, and the renderer half remains the host
repository's work, so L10's *confinement* rules are measured while L10's
*rendering* claims are not made at all.

### L11 — Scaling tiers (planned; measurable only on a device)

“Tiers” here are a policy over which modules are resident and how they are
scheduled — not an engine import:

| Tier | Resident | IPC | Scheduler |
| --- | --- | --- | --- |
| 0 | none; daemon only | — | event-driven: the daemon wakes on a connection or a message, never on a timer |
| 1 | one module, per-event entries | `port` | one entry per message, fresh fuel, watchdog per dispatch |
| 2 | a module that needs a tick loop | `ring` + `tick_begin`/`tick_end` | fixed step (60/120 Hz), a frame budget per tick; a tick that overruns is killed and the instance is retired, not the host |

Tier 2's `tick_end` returns *commands* (the same pointer-free TLV as L9), never
a closure and never a pointer; the host applies them under its own policy. A
command may name a GPU batch (§L12), which is submitted by the host, never by
the module.

The acceptance evidence for tiers is memory and idle CPU on a device, which no
host in this tree can measure — so it is a stated gap until a device run exists,
not a claim.

Done (contract half, 2026-12-14): tier 2's frame contract is
`safestos/cranelift/src/tick.rs` — `TickDriver` at a named rate (60 or 120 Hz;
any other rate is `LFI-7204`, and so is a frame budget that does not fit inside
one step), `begin(now)`/`end(tick, commands, now)` with the caller's clock, and
a step of whole nanoseconds (60 Hz is 16 666 666 ns, so it loses 40 ns a second
to the truncation; quoted, not hidden). A tick returns `Vec<ipc::Message>` — the
same pointer-free TLV either mode carries, never a closure. An overrun
(`LFI-7202`) discards that tick's commands and retires the instance, after which
`begin` is `LFI-7203`; an out-of-order end is `LFI-7201`. Six unit tests cover
the rate refusal, the fixed step (120 ticks advance the due time by exactly 120
steps), the overrun retirement, the order refusals, a late begin being counted
while its due time does not drift, and a command surviving `Message::encode` /
`decode`.

Done (owner, 2026-12-14): the loop that owns a driver is `modhost host --ticks N
--tick-hz N [--tick-budget-us N]`. It builds the driver, waits until each tick's
due instant (`TickDriver::due`), begins it, runs the module's entrypoint, and
ends it after the host has drained whatever the frame submitted — so the budget
charges the module's work and the host's handling of it. `--json` reports one
`tick` event per frame and one `tick_summary`, and the human transcript ends
with `modhost: N ticks at H Hz (late, overruns)`, which is the line a device
measurement reads instead of counting wakeups by hand. Both loops are refused
in one command line (`--ticks` with `--repeat` is a usage error), and a rate or
budget named without `--ticks` is a usage error rather than a flag that changes
nothing. `tests/modhost_cli.rs::the_tier_two_loop_drives_the_entry_at_a_named_rate`
drives three 120 Hz frames and requires ids 1..3, the 8 333 333 ns step
and zero late ticks; it also pins the two `LFI-7204` refusals (59 Hz, and a
20 000 µs budget that does not fit a 60 Hz step) and the two usage errors.

That owner exposed a flaw in the contract's late rule, which is fixed in
tick.rs: the counter compared `now > next_due`, so *every* real wakeup was
"late", because a loop that sleeps until its due instant wakes a few µs after
it on any OS. A tick is now late only when it begins after the step it was due
in has already elapsed (`now >= next_due + step`) — a whole frame missed, which
is the number a device run reads. The six unit tests already describe that
threshold (one begins exactly at its due instant and must not count; one begins
a whole step late and must), so no assertion changed.

The module's tick commands are not applied by `modhost`: it has no renderer, so
a ring-tier module's commands stay in its page (the same page `--ring-page`
hands it) and the tick's own command list is empty. Applying them is L10 stage
C, which this plan does not claim. The device measurement the table above names
— memory and idle CPU per tier — still has no run behind it, so it stays a
stated gap, not a claim.

### L12 — GPU access from a sandboxed module (planned; a command batch, never a device)

A fourth sketch (2026-12-05, SpectrumOS-style GPU sharing) proposes giving
sandboxes the GPU through a paravirtualized command stream — `virtio-gpu` +
Venus/virglrenderer in a VM — instead of raw MMIO or device handles. The
adaptation is smaller than the sketch assumes, because **this tree already has
the module-facing half**: `stdlib/gpu/Jobs.aui`/`.aum` calls `rs_gpu_open`,
`rs_gpu_buffer_*`, `rs_gpu_submit`, `rs_gpu_poll`, `rs_gpu_result`,
`rs_gpu_cancel`, whose implementations are `safestos/gpu/src/service.rs`
(`pub extern "C" fn rs_gpu_*`) — opaque integer context/job/buffer identities,
explicit element counts, typed outcomes. No `wgpu` type, `VkDevice`,
`wgpu::Buffer`, `AHardwareBuffer`, DMA-BUF fd or device pointer crosses that
ABI, and the calls are gated by the manifest engine like any other `rs_*`
symbol (`src/cps.rs::check_call_permission`), so a module without the grant is
refused before it opens an adapter. On the host side the checker is
`safestos/gpu`: `validate::validate_wgsl` (Naga parse, then
`ValidationFlags::all()` with `Capabilities::empty()`), `wrapper::audit` (the
fixed memory-wrapper shape: one compute entry at workgroup size 64, a
dominating bounds guard, exactly one output store — loops, switches, barriers,
atomics and image stores are refused), `reduce_audit::audit_for`, the
`target::Tier` order (`wgsl < spirv < ptx < native`, so a WGSL artifact can
never stand in for native bytes), and the `service`/`coordinator` budget per
device (outstanding jobs and reserved bytes; `LIMIT_REFUSED`, `DEVICE_LOST`,
`STALE`).

The sketch's four rules survive, restated in these names and with the part it
gets wrong for this tree:

- **A module submits a batch, never a queue.** A GPU job is (a) a validated
  kernel artifact (the existing `schema::KernelBundle`, WGSL + canonical IR
  digest), (b) buffer *bytes* with explicit lengths, and (c) a dispatch shape —
  the same data a port message carries. Zero-copy shared GPU memory would put a
  TOCTOU window between the host's validation and the driver's read, and a
  timing path beside it, so it is not offered to any grade; the L9 ring, where
  a first-party module has it, may carry the *bytes* of a batch but the host
  still decodes and re-checks them before submission.
- **The mode split is L9's, not a second one.** `[limits] ipc = "port"` is the
  only tier for an untrusted module's GPU batches (every message copied and
  mediated); `="ring"` is a first-party grant that avoids the copy, and the
  host's permission check is unchanged. There is no `!SharedRingCap` or
  `!PortCap` here: the manifest cell and `check_ipc_tier` are those names.
- **Validation is the existing checker, and it is narrow on purpose.** A batch's
  shader goes through `validate_wgsl` + `wrapper::audit` exactly as a host-built
  bundle does; `wrapper.rs` states what it is not (a general shader verifier,
  or a proof that the scalar computation implements `KernelIR`), and this plan
  does not claim otherwise. New for L12: **per-batch budgets** — maximum
  dispatch workgroups, invocations (samples) and storage bytes — refused before
  submission, because a mobile GPU that spends seconds in one dispatch can
  reset the device (`VK_ERROR_DEVICE_LOST`) or freeze the phone. They live in
  `batch::BatchBudget` (stage B), not in `service.rs`: the `rs_gpu_*` service
  has its own element/limit contract, and a batch is admitted before it reaches
  that path.
- **The replayer is its own process.** The coordinator's worker thread model
  (`coordinator.rs`: one worker per device, admission budget) is the host-side
  command replayer. On Android the vendor driver (`libvulkan_adreno.so`,
  `libvulkan_mali.so`) is large closed-source C++; it belongs in a dedicated
  process, not the process holding user credentials. §L12 stage C.1 specifies
  that split for this tree (a `gpu_replayer` worker launched the way L7
  launches `cps_worker`) and builds its frame boundary; whether the Android
  deployment places the worker
  beside the
  vendor driver is the host repository's requirement, and the confinement
  property this tree can hold — no adapter in the credentialed process — is
  the part C.1 specifies.

Where the sketch is wrong for these trees, and what replaces it:

- **There is no guest kernel to hang a virtio device on.** Venus/virgl are a
  VM's paravirtual GPU: a guest Mesa driver turns Vulkan calls into a serialized
  stream for `virglrenderer` in the host. A CPS module is not a VM — it has no
  Mesa, no `vkQueueSubmit`, and no device it could name — so the portable unit
  here is the *batch description* above, and `lfi-verify` (`LFI-4003`) already
  keeps the module's text free of supervisor calls, which is the syscall-side
  half a guest driver would otherwise need. A virtio/venus transport would enter
  only if an actual VM workload (`docs/spectrum_plan.md`) needed one, and is not
  in this plan.
- **"Validate SPIR-V with naga" is not what naga does here.** Naga's front end
  used by this tree is `naga::front::wgsl::parse_str`; the artifact is WGSL at
  `Tier::Wgsl`, and a SPIR-V artifact would be a different front end and a
  different tier claim. The batch names its schema and digest, so a module
  cannot pass off bytes that were never validated as the artifact that was.
- **`fynix`/`smithay` compositing is not assumed.** L10 keeps the compositor
  host-side and, on unrooted Android, nested under SurfaceFlinger; a GPU batch's
  output is the host's buffer, and no sandbox reads another's pixels because no
  sandbox ever holds a texture handle (the same rule as L10's node ids).

Gaps this section states instead of promising: GPU timing (`VK_QUERY_TYPE_TIMESTAMP`,
frame-completion fences) is **never** exposed to a module — present notifications
are quantized by the host clock. The rule is §L12 C.4 (no clock in the module,
no duration in the worker's result frame, no query symbol in the granted
`rs_gpu_*` set), and all three halves are measured instead of promised: the
module has no clock (`lfi-verify`'s supervisor-call refusal), the result frame's
header is version, status and length (`replayer::RESPONSE_HEADER_BYTES`), and
the gate pins the granted set as an absence — no `query`/`timestamp`/`clock`/
`time` symbol among `service.rs`'s `rs_gpu_*` exports. In a stale sentence this
paragraph used to call the split unbuilt; the split is C.1's worker, and this
section says what is still open (a vendor-triggered loss, preemption) rather
than anything about the clock. A per-sandbox *running* VRAM quota is not implemented
(the stage B budget bounds one batch, and the coordinator's budget bounds one
device); mobile preemption behaviour, device-reset recovery and the credit for
"a hung dispatch does not take the UI down" are device measurements (L11's
gap, same device run) — §L12 C.3 says what each will be measured with, and
claims no number. `PLAN_gpu_kernels.md` G14 is the
general module-facing GPU adapter and G15 the asynchronous job lifecycle; L12 is
the confinement half — what a sandboxed module may send, and what the host
refuses — and neither plan claims the other's evidence.

**Staging:**
- **A. Batch admission, host side, no device (executed 2026-12-05).**
  `safestos/gpu/src/batch.rs` decodes the body of one `ipc::Message` field
  (`GPU_TAG_BATCH = 0x7601`): version, schema, canonical-IR digest, one length
  and byte run per input, and a workgroup count. `Artifacts::admit` is the only
  door into the digest table `admit` reads, and it refuses a bundle whose
  `ir_sha256`/`wgsl_sha256` do not reproduce from its own bytes or whose shader
  fails `validate_wgsl` (Naga + `wrapper::audit`), so *a digest in the table is a
  digest this host validated* — there is no path by which unvalidated shader
  bytes reach a driver through this module. `admit` then refuses a schema or
  digest it does not hold (`LFI-7151`), an input set that disagrees with the
  artifact or fails the host's own `run::preflight` (`LFI-7152`), a workgroup
  count other than the `ceil(n / 64)` the artifact's shape implies
  (`LFI-7153`), and a reservation over the byte ceiling the caller passes (the
  coordinator's `Budget::max_bytes`; `LFI-7154`); a body outside the grammar —
  wrong version, a length past what remains, a buffer count or size past its
  cap, trailing bytes, or more than one message field's 64 KiB (`LFI-7150`).
  `safestos/gpu/tests/batch.rs` (9 tests) decides every one of those on a CPU
  host with the same add-kernel fixture `tests/service.rs` opens: an admitted
  batch, a batch that survives the wire body unchanged, an unvalidated digest, a
  shader that never reaches the table, a bundle whose digest does not reproduce,
  buffer mismatches, dispatch mismatches (including 65 elements asked to run in
  one workgroup), the byte ceiling, and the grammar refusals. It returns an
  `AdmittedBatch` and never submits: the transport glue that reads the field from
  a ring slot or a port inbox, and the submission itself, are stage B/host work.
  The gate pins that order — `LFI: a GPU batch's digest is validated before the
  host trusts it (L12)` compares the `validate_wgsl` line with the
  `by_digest.insert` line by position, because either grep alone stays green
  with the insert moved above the check — and
  `scripts/w3-drift-controls l12-admission-order` is its negative control: it
  moves the insert above the validation in a copy of `batch.rs` (read through
  `AUSTRALVM_LFI_GPU_SRC`) and requires that pin to fail while the L10 and L9
  pins stay green (held 2026-12-05, 424 s;
  `docs/data/gate/2026-12-05-w3-drift-controls-l12-admission-order.log`).
- **B. Per-batch budgets, the `[limits] gpu` grant and the transport (executed
  2026-12-05).** `batch::BatchBudget` carries three caps — `max_workgroups`,
  `max_samples` (one sample is one workgroup lane) and `max_bytes` (inputs plus
  output) — and `admit` refuses each as `LFI-7154` before any device exists. The
  default is frame-scale (64 workgroups / 4,096 samples / 256 KiB) and a
  deployment raises it per host; `safestos/gpu/tests/batch.rs` decides each cap
  with its own test, and the module-visible status is G14's `LIMIT_REFUSED`
  (-4) whichever cap fired (`batch::service_status`; an unvalidated artifact is
  `BUNDLE_REFUSED`, a malformed batch `INVALID_ARGUMENT`). The tier is the
  manifest's request and the host's grant: `[limits] gpu = "none" | "batch"`
  (default `none`) in `ModuleManifest`, `ModuleHost::set_gpu_allowed` (false by
  default) and `check_gpu_grant` refusing `LFI-7155` at load, a hot-swap
  refusing to widen none → batch, and `modhost --allow-gpu` as the operator's
  grant; `tests/module_tests.rs` decides the parse, the refusal and the granted
  load. The transport is `safestos/cranelift/src/gpu_batch.rs` (feature
  `gpu-batch`, so the default JIT build does not link Naga): `batch_message`
  frames a batch as the one `GPU_TAG_BATCH` field, and `admit_from_ring` /
  `admit_from_port` pop from the same two sinks `ui.rs` reads, require exactly
  one bytes field, decode, and call `batch::admit` with the host's budget;
  `tests/gpu_batch.rs` admits one batch over both sinks, refuses an extra field
  and an empty ring, and checks a budget refusal arrives as `LIMIT_REFUSED`.
  The host-side door is `ModuleHost::admit_gpu_batch` — the batch analogue of
  `mount_ui` — which re-decides the tier in both directions (a manifest that
  did not ask for `[limits] gpu` has no batch path, one that asked gets
  `LFI-7155` unless the host granted it) and pops from the page the host
  installed; `tests/module_tests.rs` decides those two refusals and that a
  granted host reaches the ring and refuses an empty one. The loop that pumps
  the sink is `gpu_batch::drain_inbox`, and `modhost host` calls it after every
  call once it has installed the sink the manifest's `[limits] gpu`/`ipc`
  select. The L10 sink now has its own pump (2026-12-14, below), so both
  boundaries are drained after a call rather than only handed a function.
  The gate pins the grant (`LFI: the GPU batch tier is granted by the host, not
  claimed by the manifest (L12)`) and the three caps, the transport, the
  module's `au_gpu_submit` and the host loop, and the
  `ModuleHost::admit_gpu_batch` door (`LFI:
  a GPU batch's dispatch, sample and byte budgets are enforced (L12)`);
  `scripts/w3-drift-controls lfi-tier-refusal` is the negative control and now
  inverts both tier conditions (ring and GPU) in one copy of `module.rs`,
  requiring both tier pins to fail while the transport pin stays green (held
  2026-12-05, 404 s: gate `238 passed, 12 explained gap(s), 2 failed`, the two
  tier pins;
  `docs/data/gate/2026-12-05-w3-drift-controls-lfi-tier-refusal.log`).
- **C. Device: the replayer process split and its measurements (C.1–C.3 built
  and measured 2026-12-06 on an Adreno X1-85).** The frame boundary, the worker
  process, the trace and its replay are built and tested on a CPU host, and the
  worker has a `wgpu` executor behind the same frame (`--device`) that holds its
  device and pipeline for the worker's lifetime. C.3 records what the adapter
  measured and names the two items that remain gaps — a vendor-triggered device
  loss and preemption — with the reason each one is still open.
  `safestos/gpu/src/present.rs` is the real present loop (a window on this
  session's compositor, `PresentMode::Fifo`), and `gpu_replayer --serve` +
  `avm-gpu replay --worker-socket` is the warm-worker mode that keeps the device
  across sessions.

  - **C.1 The split: the credentialed process holds no adapter.** Today
    `safestos/gpu/src/device.rs` (`enumerate`/`probe`) and `run.rs` open `wgpu`
    in the same process that hosts modules. Stage C moves that behind a worker
    the way L7 moves an entry behind `cps_worker`. **Built
    2026-12-06:** `safestos/gpu/src/replayer.rs` is the grammar and the host
    driver, `safestos/gpu/src/bin/gpu_replayer.rs` the worker, and
    `modhost host … --gpu-replayer <path>` its deployment — the paragraph below
    is the design those files realise; the executor is the reference evaluator
    unless the worker is started with `--device`. The pattern it follows:
    `safestos/cranelift/src/isolation.rs::call_exec` is the pattern — exec a
    worker, hand it only what it needs over a pipe, give it a budget and a
    deadline, and read back a fixed-size result with no shared address space.
    The worker (`gpu_replayer`, a bin beside `safestos/gpu/src/bin/avm-gpu.rs`)
    receives **one admitted batch per frame** and answers with a result frame:
    `service.rs`'s status word (`DEVICE_LOST` -9, `LIMIT_REFUSED` -4, …), the
    declared output length and the output bytes. Both directions reuse the
    batch grammar instead of defining a second one
    (`batch::GpuBatch::encode`/`decode` for the request body) and are bounded
    by the message cap (`ipc::MAX_MESSAGE_BYTES`); every declared length is
    checked against what arrived before it is read, the way
    `ipc::Message::decode`'s length-checked `take` does.

    Admission does **not** move to the worker: `batch::admit` runs in the host
    before the frame is written, exactly as it does for an in-process
    submission today, so a restarted, wedged or replaced worker cannot admit
    anything — it only executes bytes the host already decided on. The worker
    holds no manifest and no grant table (`uk_*`/`rs_*` are resolved in the
    hosting process, not here), no module pointer or arena base, and no
    credential; its only input is the frame on the pipe. A worker that dies —
    a driver abort, `SIGKILL`, or a deadline — is `DEVICE_LOST` for its
    device: `Replayer::is_lost` is the state, `teardown` retires the process
    and joins it, and later submissions are refused with -9 — the same pair
    `coordinator.rs` names for its in-process worker, over a process instead
    of a thread. The host process survives, which is the vendor-driver
    isolation the sketch asked for, stated as this tree's host property rather
    than a promise about Android. The call that submits is also the one that
    waits, and it waits under a deadline: `Replayer::submit` reads the result
    within `SUBMIT_BUDGET` (30 s, the same bound `run::run` puts on a device
    poll and the work-done callback) and a worker that misses it is retired as
    `DEVICE_LOST`, with `submit_within` letting a deployment name a tighter one
    from its frame budget. That is a host-side hang bound, not a field in the
    result frame; the coordinator's own `Budget` still bounds outstanding jobs
    and bytes rather than duration.

  - **C.2 Replay: a measurement that does not need the module, or a device.**
    The host records every admitted batch as a trace frame — the same body
    `admit` accepted, plus the artifact digest and the dispatch shape — so a
    trace is canonical by construction and carries no pointer or module
    identity. A trace replays through C.1's worker on a device, or through
    `reference::Evaluator` (the bounded reference evaluator
    `avm-gpu reference` and `compare-reduce` already use) on a CPU host; a
    device result can therefore be compared element-for-element against the
    IR evaluation under the artifact's numeric profile, which is the same
    shape of comparison `scripts/gpu-hardware-check` (G11) already makes for
    the map path. Refusals: a trace naming an artifact this host no longer
    validates is `LFI-7151`, not a launch; a trace is a record of admitted
    batches, so replaying it does not re-admit and cannot widen a budget
    retroactively.
    **Built 2026-12-06:** `safestos/gpu/src/trace.rs` writes and reads a trace
    as a sequence of the replayer's own request frames (no second grammar, no
    index), `modhost host … --gpu-trace <file>` records the decision it just
    admitted, and `avm-gpu replay <bundle-dir> --trace <file> [--replayer
    <path>] [--device]` replays each frame through a `gpu_replayer` process,
    refusing a frame whose digest differs from the artifact this host
    validated with `LFI-7151` before the worker sees it. Measured 2026-12-06 on
    the `SubmitBatch` demo: `modhost … --gpu-trace` recorded 1 admitted batch,
    and the replay answered `{"frames":1,"elements":8,"served":1,
    "executor":"reference","status":"ok"}`. `tests/trace.rs` covers the round
    trip, the `LFI-7151` refusal and that a frame carries the admitted words
    rather than the module's bytes. **Measured 2026-12-06 on a device:** a
    trace recorded from `avm-gpu run --trace` (the same body a worker takes)
    replayed with `avm-gpu replay --device` and answered
    `{"frames":1,"elements":4096,"executor":"device","frame_ms":[187.71],
    "status":"ok"}` through a worker whose ready line names adapter `Adreno
    X1-85`; the 4,096 words it returned were the `avm-gpu reference`
    evaluation of the same inputs, unchanged. The trace is also C.3's
    benchmark input (§L12 C.3 (1)).

  - **C.3 Device numbers, measured on one adapter (gaps named per item).** The executor behind the frame is
    selectable at worker startup: `gpu_replayer --device` (a build with the
    `device` feature) dispatches through `run::run` in the worker process
    instead of the reference evaluator, `--adapter-name`/`--adapter-index`
    choose the adapter and `--require-hardware` refuses a software one, and
    `modhost … --gpu-replayer … --gpu-device` is the deployment.
    **Measured 2026-12-06 on an Adreno X1-85** (Vulkan, integrated-gpu, vendor
    20803, on an aarch64 X1E80100 host). The shell this repo builds in carries
    no Vulkan loader, so the binary resolves one from the host's
    `/usr/lib/aarch64-linux-gnu` via `LD_LIBRARY_PATH`; without that,
    `avm-gpu probe --list` answers `{"adapters":[]}` on this same host, which
    is where the earlier "no adapter" reading came from. `tests/replayer.rs`'s
    device test still answers a `[gap]` line when it finds no adapter rather
    than reporting a hardware run.
    The first measurement of the replay path (2026-12-06, one frame per
    replay) put a device frame at p50 133.38 ms, ~81x the direct submission,
    because the worker's executor called `run::run` per frame and re-paid the
    adapter request, device and pipeline for every batch. That is fixed: a
    worker now holds a `run::DeviceRunner` for its lifetime
    (`DeviceRunner::open`/`on_adapter` in `safestos/gpu/src/run.rs`, opened by
    `Worker::device` in `replayer.rs`), and a frame pays only its buffers, bind
    group, submission and readback. `avm-gpu run --trace-frames N` records one
    admitted frame N times, so the first replay sample carries the worker's
    startup and the rest are the latency a warm worker pays.
    (1) *Latency and throughput at budget scale* — measured with
    `scripts/gpu-benchmark --size 4096 --replay-frames 30` on `Pointwise:add`:
    - direct `avm-gpu run`: prepare 73.16 ms, upload 13.49 ms, submit 0.76 ms,
      readback 1.03 ms — 1.79 ms of execution, 2,294,521 el/s; process wall
      123.82 ms, 33,081 el/s end to end;
    - replay, device executor, N = 4,096 (the default budget exactly: 64
      workgroups, 4,096 samples, 49,152 of 262,144 bytes): cold 93.93 ms, warm
      p50 1.71 ms, p99 4.87 ms — 2.40 M el/s;
    - replay, reference executor, same trace: cold 3.99 ms, p50 2.32 ms,
      p99 2.54 ms;
    - replay at the raised cap (`BatchBudget::FRAME`: 256 workgroups, 16,384
      samples, 262,144 bytes) at N = 8,128, the largest frame one 64 KiB
      message can carry at arity 2 (127 workgroups, 8,128 samples, 97,536
      bytes): device cold 89.97 ms, p50 2.88 ms, p99 3.43 ms — 2.82 M el/s;
      reference cold 4.86 ms, p50 4.61 ms, p99 4.74 ms. The raised trace is
      admitted through `batch::admit` with that budget (`avm-gpu replay
      --batch-budget frame`), so the frame is not merely recorded at that size.

    Twice the elements cost 1.68x the frame time (1.71 -> 2.88 ms), so the
    raised frame is *faster* per element: a frame carries a fixed cost — its
    buffers, bind group, submission and readback — that does not grow with N.
    The `70.5 M` / `83.7 M el/s` this section quoted before 2026-12-06 divided
    the whole 30-frame trace's element count by one frame's median, which
    overstated both rates by the sample count and hid that comparison;
    `scripts/gpu-benchmark` now divides one frame's elements by that frame's
    latency.

    The warm 1.71 ms against the direct run's 1.79 ms execution is the point of
    the persistent runner: the split costs a pipe round trip and the process
    start (the cold sample), not a second device setup. The 4,096 words were
    the `avm-gpu reference` evaluation of the same inputs, unchanged. No
    speedup target is asserted, matching G12.

    A *warm worker* (`gpu_replayer --serve <socket>`, `avm-gpu replay
    --worker-socket <socket>`) holds the adapter, device and pipeline across
    sessions instead of per invocation: its startup was 72.52 ms, and three
    attached sessions cost 62.61 ms of wall clock each (that is the whole
    `avm-gpu replay` process, not the worker) with a first frame of p50 2.61 ms
    — 17.46 ms at maximum, the first session on an idle device — and a warm
    p50 of 1.72 ms. The spawned worker's 93.93 ms cold sample is startup and
    first frame together; this mode separates them.
    (2) *UI liveness under a maximal batch* — measured by `avm-gpu replay
    --present`, which submits the raised-cap trace on a helper thread while the
    main thread presents through a real window on this session's compositor
    (`PresentMode::Fifo`, GLES, `safestos/gpu/src/present.rs`): 240 replayed
    frames spanned 49 presented ones over 46 measured intervals, gaps p50
    16.68 ms / p99 18.17 ms / max 18.17 ms against the monitor's 59,999 mHz,
    0 deadline misses. A loop that submitted on its own thread would stall by
    the frame latency (p50 2.88 ms at the raised cap); the worker does not
    touch it. The present device is the host's own, in its own process beside
    the worker's and on the same adapter — that is what makes the contention
    real — and it presents a cleared frame, not the module's output: the
    measurement is cadence, not whether an artifact's pixels reach the screen.
    The loop asks GLES deliberately: on this host the Vulkan WSI path (Mesa's
    Wayland swapchain against labwc) never returns from its first
    `get_current_texture` — the surface is configured, the buffer is attached
    and committed with a frame callback that never arrives — a property of that
    presentation path, not of the compute path the worker dispatches on.
    `--ui-tick-ms` remains the harness's sleep cadence, for comparison with a
    host that has no compositor; it is not what the numbers above measure.
    (3) *Device reset* — measured by `avm-gpu replay --device
    --inject-device-loss-after 15`, which destroys the worker's device through
    `wgpu` (`DeviceRunner::trip_loss`) after 15 answered frames: frame 16 was
    answered `DEVICE_LOST` (-9), the host stayed alive and reported
    `device_lost=true`, `frames_before_loss=15`, `after_loss_status=-9` — the
    same status a submission after the loss gets. What stays a gap is the
    trigger: a vendor `VK_ERROR_DEVICE_LOST` is not reproducible on demand
    here, so the loss measured is a driver `destroy` (which fires the device's
    lost callback), not a driver fault.
    (4) *Preemption* — still a gap, now measured: one worker serves one frame at
    a time (`submit` waits for the result), so there is no long/short pair in
    flight to order; two workers on the same adapter replay concurrently
    (single 216.10 ms, two 220.06 ms, overlap 1.96) but nothing reports
    device-side order — the result frame has no timestamp, a module has no
    clock, and `wgpu` exposes no preemption or priority request.
    (5) *Memory and idle CPU* — measured by the same phase from `/proc`:
    `replay_worker_peak_rss_kb=53080` and
    `replay_worker_idle_cpu_pct=0.00` with nothing in flight. VRAM peak is a
    stated gap: neither Mesa's Vulkan driver nor wgpu reports it. The adapter
    the numbers describe is `device::probe`'s evidence (G09's `avm-gpu probe`).

  - **C.4 What a CPU host decides before any device run.** The split itself
    (host and `gpu_replayer` over the pipe), the trace round trip and
    `reference::Evaluator` replay, `SIGKILL` containment (`DEVICE_LOST`, host
    alive, device retired), and the no-timing rule: the result frame carries
    no duration field, the granted `rs_gpu_*` set in
    `safestos/gpu/src/service.rs` has no timestamp or query symbol, and a
    module has no clock at all (`lfi-verify`'s supervisor-call refusal).
    **Decided and measured for the split (2026-12-06):** `tests/replayer.rs`
    runs the admitted batch through the worker and compares the words, a
    killed worker answers `DEVICE_LOST` while the host stays alive and the
    device stays retired (`a_killed_worker_is_device_lost_and_the_host_survives`),
    a body outside the grammar is refused without killing the worker, and the
    frame caps are the message caps. The gate pins that boundary
    (`LFI: a GPU batch executes in a worker process that sees only the frame
    (L12)`), including the result frame's fixed header — version, status,
    length — which is what makes "no duration field" a shape rather than a
    convention. The trace round trip is measured too (C.2): recorded by
    `modhost --gpu-trace`, replayed by `avm-gpu replay` through the worker, with
    the `LFI-7151` refusal for a frame naming an artifact this host did not
    validate. The device numbers and a trace replayed on a device are now
    measured (C.2/C.3 above), including the real present loop (C.3 (2)); still
    not evidence: a vendor-triggered device loss (C.3 (3)).

---

## 2c. Cross-plan compatibility (`PLAN_umbrella_production.md`, `PLAN_avm_pkg.md`, `PLAN_gpu_kernels.md`, `plan_js.md`, `../suzuri/PLAN_termux_avm_pkg.md` & `../suzuri/composer.md`)

1. **WASM-analogous Rust+`cap-std` linking through AustralVM (reconciled with `scripts/capstd-probe`):**
   - **Host / `trusted-native` lane:** `cap-std` (`safestos/cranelift/src/capstd_mod.rs`,
     `--features capstd`, `Dir` / `InstanceCaps`) lives on the **host** side
     (analogous to `wasmtime-wasi`), because `scripts/capstd-probe` established
     that a statically linked `cap-std 3.4.6` object produces a 24.7 MiB
     `ET_REL` with 4,633 functions, 178 undefined libc symbols, 18 TLS symbols,
     1,572 GOT relocs, 971 writable sections, and `std` syscalls refused by
     `verify_cell`.
   - **Untrusted LFI Rust guest cell lane (`no_std` flat `ET_REL` → `.avm` v3 cell):**
     Guest Rust modules compile without libc/`std` staticlib (`examples/cps-worker-cell/{RustConst,RustCapRead,RustStr,RustPtrTable,RustStrX86}.rs`
     → `avce-from-object`) into signed `.avm` **v3** cells (`avm-manifest`
     `FORMAT_V4` ML-DSA-65 + `data_start` rodata boundary + Cedar capability table
     + declared imports/exports), are verified on `0..data_start` by
     `lfi-verify` (`LFI-4003`) + `load_with_bti` (`LFI-4002`) + Cedar
     `Execute`/`Call:<symbol>`, and execute in `cps_worker --image` (with
     opt-in `--os-sandbox` and the full landed host `cap-std` capability-verb
     table: `au_cap_read`, `au_cap_write`, `au_cap_list`, `au_cap_stat`,
     `au_cap_delete`, `au_cap_rename`, `au_cap_net_*` + optional mTLS flags,
     2026-12-18/19; or fd 3/4/5 + `LFIM` IPC) by opaque root index.
   - **Pure Rust compute translation lane:** [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) §12
     (`scripts/llm-translate` + `../unfer/logos` `rust_front.rs` CoreIR/CPS +
     `dnx-verify`, M1–M3 **CLOSED / FROZEN**, M4 built at 227 selftest rows,
     2026-12-19 — no further combinatorial loop fixtures) lowers pure Rust
     fragments directly to Austral CPS, inheriting `lib/Totality.ml` **`fold` termination** and LFI L1–L7 natively.
   - Because these lanes cover portable/untrusted Rust without cross-language
     MIR/ABI synthesis, [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md)
     descopes `U32` (`rustc_driver` direct-import oracle), `U31` (async), and
     general libc/std/arbitrary-cdylib umbrella sandboxing; `umbrella_worker` +
     `cap-std` stays scoped to the existing `trusted-native` adapter path.
2. **Worker and OS isolation boundaries (distinct roles):**
   - `safestos/cranelift/src/bin/cps_worker.rs` (`--image` and L7) + `ipc.rs`
     (`LFIM` port/ring) host **untrusted Austral CPS cells and `no_std` LFI
     Rust `.avm` v3 cells** calling host `cap-std` verbs, with fixed-base
     sealed arena memfd (`SHARED_ARENA_BASE`), no arbitrary unverified `dlopen`
     cdylib loading, and Android `OpenShellSandboxService` hosting.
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
3. **Umbrella front-end & `cache.rs` key contract (landed 2026-12-06):**
   `umbrella/src/frontend.rs` compiles under one explicit
   `frontend::Hardening { sandbox, totality, allow, deny }` and passes
   `--lfi-sandbox` / `--pkg-totality=true` only when the posture asks, with
   `AVM_LFI_SANDBOX` set only then; the LFI audit policy is carried as data and
   can therefore only tighten. It removes ambient `AVM_LFI_SANDBOX` and
   `AVM_FUEL_BUDGET` from the child, and `umbrella/src/cache.rs`
   (`SCHEMA = "umbrella.frontend-cache/2"`) hashes the switches and the
   presence-tagged `AVM_LFI_ALLOW`/`DENY` pair, so sandboxed, totality-checked
   and unhardened CPS artifacts never collide in cache. **Bounded iteration is
   `fold`, not fuel** (owner decision 2026-12-06): the `Liquid_Fold` extension
   and structural descent make iteration terminating by construction, whereas a
   fuel counter bounds a loop by aborting, so `AVM_FUEL_BUDGET` is neither
   threaded nor hashed here. `AVM_LFI_BTI`/`AVM_LFI_PINNED_REG` are
   mapped-code properties applied after the `--emit-cps-only` artifact exists,
   so they are not part of its key. The gate pins the wiring — the struct, the
   two switches, the scrubbed and re-added variables, the policy fields, the
   cache schema and both test names — as
   `LFI: the umbrella front-end passes the hardening posture and keys it in the cache (§2c)`.
   The same pin holds the document half: `umbrella/src/project.rs` parses the
   strict `[compile]` block (unknown fields refused by section, an empty or
   separator-bearing policy name refused), `Project::hardening` maps it to one
   `Hardening` with omitted policy fields taken from `Hardening::none()`'s
   ambient reads, and `main.rs` uses that one value for the cache key and the
   compile. The four `project.rs` tests are pinned by name.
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
5. **`avm-pkg` BTI, `.avm` v3 (`data_start`), & signing seams:** L4 admission is
   already live in `safestos/pkg/avm-exec/src/loader.rs` (`load_with_bti`,
   `LoadError::Bti`, `LFI-4002`, `AVM_CELL_BTI=1`) calling `verify::verify_cell`
   (`LFI-4003`, scanning `0..data_start` for owner and providers before
   `link_cells`), alongside `avce-from-object` (packing flat `ET_REL` objects
   and reachable `.rodata`/`.data.rel.ro` into `.avm` **v3** cells) and
   `examples/nix-pkg/exec-image-aarch64.rs` (`bti-exec-selfcheck.sh`).
   `safestos/pkg/avm-manifest` `FORMAT_V4` ML-DSA-65 (`FORMAT_V5` for §11's
   `prefix_profile`/`prefix_mode`) + `--allow-signer` + shared
   `avm_manifest::cell_builder` provide the repo's single cryptographic layer
   for manifests and `.avm` cells (`umbrella --emit-cell` + `share/umbrella/trust/store`;
   [`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) §10).
6. **GPU: `PLAN_gpu_kernels.md` G14/G15 are the adapter, L12 is the confinement:**
   the module-facing GPU surface is the `rs_gpu_*` ABI implemented in
   `safestos/gpu/src/service.rs` and declared in `stdlib/gpu/Jobs.aui`/`.aum`
   (G14's "no `wgpu` Rust layout or device pointers cross the FFI"), with G15's
   linear job lifecycle. §L12 is the LFI half: which messages a sandboxed
   module may send, the budgets checked before submission, and the rule that
   timing/query objects never leave the host. Neither plan claims the other's
   evidence: G14 is about the adapter contract, L12 about what a *sandboxed*
   module is allowed to describe.
7. **Cranelift 0.138 & lockfile hygiene:** L4's Cranelift 0.138 bump requires
   keeping downstream workspace locks synchronized (`scripts/check-lockfiles` now
   checks all 4 locks — `umbrella`, `fuzz`, `safestos/adapter-rt`, and
   `safestos/pkg` — and is wired into `scripts/verify-invariants` in Umbrella
   `U25`); `safestos/pkg` stays independent of Cranelift by calling `cps2cell`
   out-of-process.
8. **Android Suzuri packaging & cell-confinement boundary ([`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md), [`../suzuri/composer.md`](../suzuri/composer.md)):**
   On Android (`app.suzuri`), `avm-pkg`'s per-package isolated store
   (`files/s/<26-b32>-<name>/` + `profile/`, `targetSdkVersion=28`, mode `0700`,
   `elf_audit` `ElfRole::Executable`/`SharedLibrary` + `min(p_align) >= 0x4000`,
   zero `/data/data/com.termux` leaks) governs **native Bionic userland packages**
   and Suzuri's native block-level Wayland figures (`wayland_view` `G12`: `foot`,
   plotters), whereas L7 (`OpenShellSandboxService` / `cps_worker` FD-only sealed
   `memfd` / Android `isolated_app`, zero app-data path access) and L4
   (`load_with_bti` `LFI-4002`, `lfi-verify` `LFI-4003`, `LFI-5001`) govern
   **untrusted Austral CPS and `no_std` LFI Rust `.avm` v3 cells** calling host
   `cap-std` verbs per `scripts/capstd-probe`. Untrusted `.avm` cells (including
   optional `mathed` `\exec`/`\kernel`/`MATHED_RULES_BIN` cells, with L6
   borrow-threaded `rewind` for Egison cells) never receive direct Wayland or
   Vulkan sockets and communicate only through L9 `LFIM` IPC, L10 retained-tree
   UI contracts, or L12 validated GPU command batches. Both userland packages and
   guest cells share `avm-manifest` ML-DSA-65 + `GAVMPK02` + `PackRepo` without
   relaxing either set of admission checks.
   [`../suzuri/composer.md`](../suzuri/composer.md) enforces this invariant
   Lane B boundary across Tiers 0–3: host-only `ASurfaceControl` /
   `ANativeWindow` / Vulkan / Wayland handles (zero raw handles to `.avm` v3
   cells), L10 Stage C host renderers (`l10_cpu.rs`/`l10_host.rs` + L9 TLV/Mode A
   ring golden-pinned to `ipc.rs`, 16 tests), L12 host renderers
   (`l12_cpu.rs`/`l12_host.rs` 64 KiB RGBA→`RenderImage` / overlay-plane frame
   protocol, 5 tests), live `/system/bin/sh` PTY behind `mode=pty` header tap,
   slim Tier-0 APK (`app.suzuri.composer`, 22.7 MB, 36–38 MB PSS, API 33
   `ASurfaceControl` overlay planes via Java `SurfaceView` anchor), `EX6`
   `profiles/sku/android_tier*.json` compile-time bounds (CG1 4-SKU
   `E6009`–`E6052` matrix verified), `EX7c` `verdict_class` surfaced in
   `formal_seam.rs`, and implemented `EX7d` transitive `Grant { via }` +
   `allow_callbacks`. **CG3 resolved (2026-12-29):**
   `scripts/egison-cell MultisetHead` completes in 79 s, and `lfi-verify`
   admits the 33-function aarch64 `.avm` cell (`functions=33 imports=8
   relocations=141 bti=on`). The >37-minute stall came from over-tainting:
   non-link `ret` edges fanned into every landing pad and entry.
   `safestos/pkg/avm-exec/src/verify.rs` now classifies call/return edges.
9. **Ultrafinitist Liquid compiler ([`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md)), [`PLAN_egison.md`](PLAN_egison.md), [`extended.md`](extended.md) (`EX1`–`EX8` implemented), [`plan_js.md`](plan_js.md), & L3/L5/L6 invariants:**
   - **L3/L5 Non-Elision Invariant:** Neither `TRL-U` / Liquid bounds proofs (`extended.md` Phase 2 adaptation) nor `--egison-specialize` (`PLAN_egison.md` E6) may **ever** strip `--lfi-sandbox` `__sandbox_load`/`__sandbox_store` + `select_spectre_guard`/`csdb` (**L3**) or bypass `audit_sandbox_addresses` (`LFI-5001`, **L5**) on untrusted or hosted cells, because speculative execution bypasses software-only proof obligations.
   - **L6 bump-arena survival for Egison cells (`PLAN_egison.md` E5/E7):** Because L6 treats `au_free` as a no-op (`LFI-6001` on exhaustion), iterative Egison matchers and certified rewriters packaged as `.avm` v3 cells MUST reuse cursors via borrow-threaded `rewind(cursor: &![Cursor, R], count, strategy)` rather than allocating per scan. All 8 generated rule modules already pass `HardwareBoundsGate` (`UL4b`) in both default and `--egison-specialize` modes.
   - **`EX7`–`EX8` admission & guaranteed TCO (`extended.md §2.8b`):** Implemented `EX7d` enforces root-only transitive `[grants] delegation` chains and `allow_callbacks` allowlists alongside `LFI-4001` / Cedar `Call:<symbol>`; implemented `EX8d` per-module `.avm` v3 reuse never skips `lfi-verify` (`LFI-4003`), `load_with_bti` (`LFI-4002`), ML-DSA-65, or `LratBvCheck`. `safestos/cranelift/src/cps.rs` (`emit_return_call`, `self_tail_target`) guarantees tail calls with zero implicit drop glue because `LinearityCheck.ml` and `AbstractionPass.ml` close all borrows before tail jumps (contrasting with `` `../blood/` ``'s affine drop glue and `provide` LIFO teardown).
   - **Out-of-process JS/TS Δ-Net frontend ([`plan_js.md`](plan_js.md)):** `crates/dnx-js` (pure JS/TS → `dnx` Δ-Net with explicit `dnx.effect` boundary) runs strictly out-of-process and is never linked into `safestos/*`; any JS/TS-derived compute entering AustralVM runtime goes through verified `.avm` v3 cells.
   - **Witness-producing reflection (`EX3`) & read-only references (`` `../rattle/` ``, `` `../blood/` ``, `` `../Vx/` ``):** Cranelift JIT fast paths only synthesize concrete certificates verified independently by a small trusted kernel (`LratBvCheck.ml`, `GramDecide.ml`, `mm0-c`), never injecting unverified JIT booleans as SMT axioms; Why3 and any optional `ANTT_CORE_BIN` stay strictly out-of-process; `` `../rattle/x86-model/` `` serves strictly as a read-only reference for executable ISA differential testing alongside `scripts/lfi-aarch64-crosscheck`, and `` `../blood/` `` / `` `../Vx/` `` are read-only architectural references only.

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

# JIT execution and back-end parity (L3)
scripts/check-jit-spans
scripts/check-jit-parity          # every case; `scripts/check-jit-parity spans`
```

## 5. Open decisions

1. L3: **answered** — `--lfi-sandbox` is now an explicit compiler CLI flag and
   `[limits] sandbox = true` is mandatory on hosted compiles (L3). The Umbrella
   seam is landed too (§2c item 3): `umbrella/src/frontend.rs` takes the
   posture as `Hardening`, passes `--lfi-sandbox`/`--pkg-totality=true` only
   when asked, scrubs the ambient `AVM_LFI_SANDBOX`/`AVM_FUEL_BUDGET` and
   carries `AVM_LFI_ALLOW`/`DENY` as data, and `umbrella/src/cache.rs`
   (`umbrella.frontend-cache/2`) keys the switches and the policy pair; the
   gate pins this wiring as
   `LFI: the umbrella front-end passes the hardening posture and keys it in the cache (§2c)`.
2. L5: **answered & implemented** — `enable_pinned_reg` (`x21`) plus `x18`
   exclusion on Cranelift 0.138, `enter_jit` / `pinned_entry_call`, and
   `sandbox_clamp_addr` reading `get_pinned_reg()` are landed in L5.
   `lfi-verify` / `scripts/lfi-object-check` landed in L4 on 2026-12-05
   (`avm_exec::verify::verify_cell` inside `load_with_bti`, `LFI-4003`). The
   scan's system group is an allowlist since 2026-12-09 (`at`/`sys`/`sysl`/
   `tlbi` refused by class, not by two prefixes), and the branch-register group
   joined it the same day (`br`/`blr`/`ret` admitted, `eret`/`drps` refused by
   name); what remains open is the indirect branches, which carry no immediate
   for property 5 to read — bounded by the landing pads and the
   non-executable sandbox mapping, not by a decode.
3. L2: fuel units. The implementation counts **loop back edges and self-tail
   restarts**, so runtime is proportional to iterations, not instructions.
   Confirm that is the intended accounting before shipping a default budget.
   *(Reconciled 2026-12-06: package/refined code uses `fold`
   [`Liquid_Fold` / `Totality.ml` rules 1–2] for compile-time termination rather
   than fuel, so `umbrella/src/{frontend,cache}.rs` deliberately neither threads
   nor hashes `AVM_FUEL_BUDGET`; L2 loop-back-edge fuel remains the runtime
   backstop for non-total hosted LFI modules.)*
4. L6: **answered** — per module. Each hosted compile reserves its own region
   from `[limits] arena_bytes` and carries the base with the module; a
   per-instance split would need the region inside the instance's own address
   space, which is L7's isolated worker.
5. L7: **answered** — `isolate = "process"` now means an exec'd worker, not a
   fork. The fork path stays as the primitive and as the fallback for an arena
   that cannot be placed at a fixed address; should it be deleted once the
   fixed-base reservation is the only path?
6. L9: does the trust tier stay a manifest cell (`[limits] ipc`, host-enforced),
   or does it need a third-party ML-DSA-65 signature check reusing
   `safestos/pkg/avm-manifest` (`FORMAT_V4`/`FORMAT_V5`) + `--allow-signer`
   (`PLAN_avm_pkg.md`)? A signature lets a *third party* vouch for a module; a
   manifest cell only lets the deployer. The current design keeps `[limits] ipc`
   as deployer authority (matching `unfer`'s grant model) and avoids
   introducing any second signing system if third-party attestation is added
   later.
7. L9: ring mode for first-party modules from the start, or port-only until the
   ring has a control in `scripts/w3-drift-controls` (a rule with no negative
   control is not yet a rule here)? **Answered for the transport and the
   grant.** The transport's five gates are `tests/ipc.rs` tests pinned by two
   gate checks, and the grant has its control: `scripts/w3-drift-controls
   lfi-tier-refusal` inverts the refusal conditions in a scratch `module.rs`
   (ring and, since stage B, GPU) and
   requires the gate to fail both tier pins, and the module side exists too
   (`examples/lfi-ring`: `Ring.aui`/`Ring.aum` carry the control page's
   `Address[Nat8]` as a linear value, with both refusal directions measured).
   The default still stays port-only for manifests that do not ask ("granted",
   never "assumed": a manifest cannot widen its own tier and a swap may not
   widen it either). The host entry that *hands* the page over is now
   `ModuleHost::hand_ring_page`, with `tests/ipc.rs::
   the_host_hands_a_granted_module_its_ring_page`; the deployment that calls it
   is `modhost host --ring-page` (§L9, measured 2026-12-09 by
   `tests/modhost_cli.rs::the_ring_page_is_handed_to_the_entry_as_four_words`).
8. L10: is a retained-tree crate (the `fynix` shape: `no_std` + alloc, `set`/
   `show` rules, fine-grained patches) vendored behind the host boundary, or is
   §L10's contract implemented as a thin host-side table with no crate at all?
   The current decision is **contract only, no crate**: no tree here carries
   `fynix`, so vendoring it would add a dependency that is unpinned in this
   repository and whose footprint/redraw numbers would still have to be
   measured on a device. Revisit at L10 stage C, with a pinned revision, if the
   host repository actually adopts that renderer.
9. L12: is a sandboxed module's GPU batch a new message kind, or an ordinary
   `ipc::Message` whose payload is the existing `schema::KernelBundle` artifact
   (WGSL + canonical-IR digest) plus buffer bytes and a dispatch shape? The
   current decision is **the existing artifact in an ordinary message**: a
   second wire format would need a second validator and a second set of pins,
   and the sketch's virtio/Venus stream is a VM transport this tree has no
   guest to host. Revisit only if an actual VM workload (`docs/spectrum_plan.md`)
   asks for paravirtual GPU access, which would be `Tier::Spirv`/Venus work in
   the host repository, not a module ABI here.
