# `docs/data/gate` — recorded gate transcripts

The plan quotes per-shell gate totals (a shell can only run some checks, so the
same commit yields different `passed`/`gap` counts under `.#ocaml` and under
`.#lean`). A prose count cannot be re-read once the tree moves, so each count in
the plan points at a transcript here: the full stdout of one run, whose last
line is the summary the plan quotes.

| file | command | tree | summary |
|---|---|---|---|
| [`2026-12-13-ocaml-shell-head.log`](2026-12-13-ocaml-shell-head.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-13, `4f18f612f` — clean detached worktree at `/var/tmp/avm-gate/australVM` prepared by `make gate-worktree`; `TMPDIR=/var/tmp/avm-gate/tmp` | `verify-invariants: 325 passed, 11 explained gap(s), 0 failed` (exit 0) — counted gaps: G20b: the MLIR bundle not checked (no compiler or mlir-opt here); G21a: the device launch not checked (no device, driver library, compiler or avm-gpu here); PC10: the virtual/native boundary not checked (no device, driver library, compiler or avm-target here); PC10b: the instruction-word listing not checked (no device, driver library, compiler or avm-target here); G18: the unfer integration not run (no unfer checkout, cargo, or physical adapter here); W9.1: RV64 model not re-converted (needs the lean shell: run make w9); W9.3: memory correspondence not measured ([FAIL] pinned model source not available (set RISCV_MEMORY_SRC, or nix)); W9.3: the Lean witness proofs not checked (lean not on PATH); W3: distributed_trace has no approved statements (run scripts/mm0-comparator approve distributed_trace, then commit mm0/approved/); U25: umbrella/Cargo.lock resolves against umbrella/Cargo.toml: cargo could not resolve offline here (failed to download `android_system_properties v0.1.7`); pkg: a degraded chain run exits 1 (missing target/pkg-sources: avm-pkg tcc-0.9.27.tar.bz2 musl-1.2.5.tar.gz busybox-1.36.1.tar.bz2 hello-2.12.tar.gz plan.json sysroot) |
| [`2026-12-13-ocaml-shell-green.log`](2026-12-13-ocaml-shell-green.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-13, `38ef6b1f1` — the green re-run of the red row below, in the **detached worktree** at `/var/tmp/avm-gate/australVM` prepared by the new `make gate-worktree` (siblings linked beside it, `make bridge` and `make all`, release `avm-gpu`/`avm-target`/`avm-nvlaunch` and debug `lfi-verify` built), with no tracked changes. `TMPDIR=/var/tmp/avm-gate/tmp` | `325 passed, 11 explained gap(s), 0 failed` (exit 0) — the tree is green again after `0fd44ab02` re-pinned `mm0/proof_chain/npu_operator.mm0` to the current `lib/npu_dma_gate.ml` (`cef0a535…`): the red row's three failures (`PC11: the NPU branch's inspectable stages…`, `PC11: the NPU inventory's controls refuse`, `W9.3: the projection's citations still match their artifacts`) all read `[pass]`, the W9.3 line with `(3 pinned)`. Two differences are this session's work rather than the pin: **G16b now runs** (twelve `[pass]` lines, from the release `avm-gpu` the prep target builds — a debug build had left it `[gap] GPU checker not found`), and `G21a`/`PC10` now quote the real reason (`cannot load libcuda.so.1 … unavailable`) instead of "is not built", because the release `avm-target`/`avm-nvlaunch` exist. D00 also carries `1879b956b`'s two new refusals (`sibling path only in the working tree`, `sibling checkout is not a git repository`, `8 mutation control(s)`, `a path tracked in the sibling is accepted`) and reads `measured against unfer f7b2776` with no `(dirty)`. The eleven counted gaps are the host's: PC09's MLIR semantics, G20b (`mlir-opt`), the device-only halves of G21a/PC10/PC10b/G16b/G18, W9.1 and two W9.3 measures (lean shell, pinned model source), `distributed_trace` awaiting approval, U25's offline lock and the pkg degraded chain |
| [`2026-12-13-ocaml-shell.log`](2026-12-13-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-13, `302e3ddcf` — the merge that lands the refactor this session's earlier transcript measured as an overlay, in a **fresh detached worktree** at `/var/tmp/avm-gate/australVM` with no tracked changes, the `unfer` and `dynamic-arctic` siblings linked beside it (`/var/tmp/avm-gate/`, since `safestos/cranelift` reaches `arctic` at `../../../dynamic-arctic`), `make bridge` and `make all` built in it, and its `lfi-verify` (`cargo build -p avm-exec --bin lfi-verify` in `safestos/pkg`) and debug `avm-gpu` (`cargo build` in `safestos/gpu`) built so the three environment gaps stay closed. `TMPDIR=/var/tmp/avm-gate/tmp` | `321 passed, 12 explained gap(s), 3 failed` (exit 1) — **the committed tree is red here, and the failure is in the tree, not the worktree.** `mm0/proof_chain/npu_operator.mm0` line 86 still cites `lib/npu_dma_gate.ml sha256=d73504fe…`, but that file's digest is `cef0a535…` since `e0bd16627` ("port the Tent2M Mehler bound as the fourth anchor"), so `scripts/npu-profile check` exits 1 and the gate counts `PC11: the NPU branch's inspectable stages are checked and its opaque cut is named` and `PC11: the NPU inventory's controls refuse` as failed (its sub-log's own three `[FAIL] PC11` lines are echoed, not counted). The third is `W9.3: the projection's citations still match their artifacts`, whose detail names the same stale pin: `stale citation pin(s): mm0/proof_chain/npu_operator.mm0 of 57 (expected >= 5)`. Everything the earlier 324-run was taken for is still green: the Egison pin passes (`[pass] Egison: the conformance oracle agrees with the JIT`, and the `Egison: the generated rules…` section that was one of the two failures on the dirty tree now passes too), D00 reads `measured against unfer 626ddb9` with no `(dirty)`, `[pass] PC05a: parsed-WGSL reflection of the clamp fixture`, the two `LFI: lfi-object-check …` / `independent AArch64 disassembly` passes, and `[pass] LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)` at transcript line 504. The 12 counted gaps are the ocaml shell's usual set (MLIR/GPU device checks, Lean, `distributed_trace`, `U25`'s offline lock, the pkg degraded chain) |
| [`2026-12-12-rust-suite.log`](2026-12-12-rust-suite.log) | `nix develop "git+file://$PWD#ocaml" -c make test-rust` | 2026-12-12, `274e1ae9b` plus the uncommitted working tree this transcript lands with (this session's `tests/gpu_batch.rs` charge test, the `modhost.rs` pid formatting its `gpu-batch` build needed, and the `verify-invariants` gpu pin; the concurrent session's egison/pkg edits and probe/census rows untouched), `TMPDIR=/var/tmp` | `cargo test` exit 0: **29 test binaries, 347 tests, 0 failed**; `Doc-tests` adds `0` and every `test result:` line reads `0 failed`. The 10-test `gpu_batch` target is built only under `--features gpu-batch` and so is not part of the default suite; its new `au_gpu_submit_pays_for_the_bytes_it_copies` was measured on its own (`1 passed`, 0 failed) |
| [`2026-12-12-rust-suite-gpu-batch.log`](2026-12-12-rust-suite-gpu-batch.log) | `nix develop "git+file://$PWD#ocaml" -c cargo test --offline -j 4 --manifest-path safestos/cranelift/Cargo.toml --features gpu-batch` | 2026-12-12, `1347be33b` plus the same working tree as the row above (this session's charge test and gpu pin committed by then; the concurrent session's egison/pkg edits and probe/census rows untouched), run **from the repo root** so `.cargo/config.toml`'s aarch64 `+fp16,+fullfp16` rustflags apply — a first attempt run from `/var/tmp` did not see that file and died in `gemm-f16`'s `error: instruction requires: fullfp16`, which is the file's documented symptom, not a result about the bridge. `TMPDIR=/var/tmp` | `cargo test` exit 0: **30 test binaries, 357 tests, 0 failed, 22 ignored**; the extra binary and the `357 − 347 = 10` tests against the default suite are the `gpu_batch` target, whose `au_gpu_submit_pays_for_the_bytes_it_copies` is the L2 pin's measurement. `Doc-tests` adds `0` and every `test result:` line reads `0 failed`. The run waited once on the concurrent session's cargo lock (`Blocking waiting for file lock on build directory`, first line), which is a scheduling wait and does not change what was built |
| [`2026-12-12-ocaml-shell.log`](2026-12-12-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-12, a **clean checkout** at `7c15d44eb` in a detached worktree at `/var/tmp/avm-clean/australVM` with the `../unfer` and `../dynamic-arctic` siblings linked in, carrying **only** the other session's refactor — its `scripts/verify-invariants` (two prefix checks removed), its `docs/data/w3/probes.tsv` (the `chain-prefix-loss` and `pinned-export-gap` rows removed) and its `PLAN_sota_kernel_verification.md` census numbers (426/264/38/93, which `scripts/check-census` accepts here) — and nothing else dirty: no egison, pkg or NPU in-flight edits, no gitignored corpora. `make bridge` and `make all` were built in that worktree before the run, and its `lfi-verify` (`cargo build -p avm-exec --bin lfi-verify` in `safestos/pkg`) and debug `avm-gpu` (`cargo build` in `safestos/gpu`) were built for it, closing the three environment gaps the first run reported. `TMPDIR=/var/tmp` | `324 passed, 12 explained gap(s), 0 failed` (exit 0) — the clean re-run that replaces the earlier, dirty-tree transcript, whose single `[FAIL] Egison: the conformance oracle agrees with the JIT` (`FAIL SetRunner: HW GATE: Austral.Pervasive admitted in the emit lane`) came from the other session's uncommitted rule modules and is absent here, so the refactor itself is green. Against the first run of this worktree the only differences are the three closed gaps: the `PC05a: no checker at …` gap is gone while `[pass] PC05a: parsed-WGSL reflection of the clamp fixture` stays, while `[pass] LFI: lfi-object-check admits its cells and refuses its controls (L4)` and `[pass] LFI: an independent AArch64 disassembly agrees with the scan (L4)` now print (transcript lines 483-484) instead of the two `needs a built lfi-verify` gaps the first run reported. `[pass] LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)` is the check the new `lfi-arith-charge` probe row names, at transcript line 455, and `W3: the recorded probe evidence still names live gate lines` counts the refactor's 38 rows. The remaining twelve gaps are the ocaml shell's usual set (GPU/MLIR device checks, Lean, `distributed_trace`, the pkg chain); D00 reads `measured against unfer a08cd83 (dirty)` because the linked sibling checkout was dirty at run time |
| [`2026-12-11-w3-drift-controls-trust-split-layout.log`](2026-12-11-w3-drift-controls-trust-split-layout.log) | `nix develop .#ocaml -c bash scripts/w3-drift-controls -j 1 phase-d-trust-split-layout` | 2026-12-11, `dd4cd896a` — the tree at that commit **plus** the concurrent session's uncommitted `keyring.md`, `plan_lfi.md`, the three `safestos/cranelift/src/*.rs` edits, `PLAN_sota_kernel_verification.md`, `docs/data/w3/probes.tsv` and the LFI/D17 hunks of `scripts/verify-invariants`, so this is a working-tree run, not a clean HEAD checkout. `TMPDIR=/var/tmp` (the `mm0` copy does not fit the 16 GB `/tmp` tmpfs) | `phase-d-trust-split-layout: holds` — gate `317 passed, 12 explained gap(s), 2 failed`: the drift's own `[FAIL] Phase D: layout_certificate pins its trust split (7 structural / 5 grounded)` with `[pass] Phase D: gap_certificate pins its trust split (9 structural / 0 grounded)` beside it, which is the assertion pair the case exists for. The second failure is `CI: every selftest goes red when the script it pins moves (mutation control)`: that run's tree carried this session's first, standalone `.mm0`/`.mm1` pair check as a new `check` statement, which moved the gate's census count off the plan's paragraph; folding the pair comparison into the existing W9.3 projection-citations check (so no statement was added) is what turned it green, and `bash scripts/check-census` and `bash scripts/selftest-mutation-control` both exit 0 on the committed tree. Nothing in the case measures that line |
| [`2026-12-11-w3-drift-controls-trust-split-gap.log`](2026-12-11-w3-drift-controls-trust-split-gap.log) | `nix develop .#ocaml -c bash scripts/w3-drift-controls -j 1 phase-d-trust-split-gap` | 2026-12-11, the same tree as the row above, in its own scratch root and `TMPDIR=/var/tmp` | `phase-d-trust-split-gap: holds` — gate `317 passed, 12 explained gap(s), 2 failed`: the drift's own `[FAIL] Phase D: gap_certificate pins its trust split (9 structural / 0 grounded)` with `[pass] Phase D: layout_certificate pins its trust split (7 structural / 5 grounded)` beside it. The second failure is the same in-flight census line as the row above (same cause, same fix), not a result about the gap certificate |
| [`2026-12-11-ocaml-shell-l2-arith-merged.log`](2026-12-11-ocaml-shell-l2-arith-merged.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-11, `d6ccfa8ce` — the L2 arithmetic-intrinsic commit `86f438540` after the P6/allocateBuffer work landed as merge `692bf5760` (`fcf491a55` merged with `86f438540`), in the same detached worktree at `/var/tmp/avm-gate-l2c` with `../unfer` linked in, no uncommitted edits and none of the gitignored corpora. `make bridge` and `make all` were rebuilt in that worktree from the merged sources before the run | `314 passed, 15 explained gap(s), 0 failed` (exit 0) — the post-merge re-run of the row below, and the same totals: the merge changed 37 files (the P6 rows, the ledger scripts, `CpsLoopLoweringTest`) without moving this check. `[pass] LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)` is green at transcript line 434 with the twenty arithmetic charges and the pinned child name in it, and the L2 trio is lines 434–436. The 15 counted gaps are the worktree's environment (GPU/MLIR/device checks, the Lean checks, `lfi-verify` not built, `distributed_trace` awaiting approval, the offline `android_system_properties` lock, the pkg degraded chain) |
| [`2026-12-11-ocaml-shell-l2-arith.log`](2026-12-11-ocaml-shell-l2-arith.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-11, `86f438540` — the L2 arithmetic-intrinsic charges (`au_trapping_*`, `au_f64_*`, `au_f32_to_f64`/`au_f64_to_f32` and the remote-named `au_f*` helpers now spend one step each, with `cps_tests::arithmetic_intrinsics_pay_exactly_one_step` as their measurement) on top of the concurrent session's L5/L8 probe commit `1a4d01512`, in a detached worktree at `/var/tmp/avm-gate-l2c` with `../unfer` linked in, so the run carries no uncommitted edits and none of the gitignored corpora (`mm0/exports`, `target/pkg-sources`, a built `avm-gpu`/`lfi-verify`). `make bridge` and `make all` were built in that worktree before the run | `314 passed, 15 explained gap(s), 0 failed` (exit 0) — the same totals as the previous transcript, which is the point: the new pin adds coverage inside the L2 check rather than a new line. `[pass] LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)` at transcript line 434 now requires each of the twenty arithmetic bodies to carry `global_fuel_charge(1)` and pins the measurement's child name (`const_charge_child_exit`) beside the two test names, so a rename cannot leave the re-exec running zero tests. The three L2 lines are green at transcript lines 434–436, the stale-bridge control included. The 15 counted gaps are the worktree's environment (`avm-gpu`/`avm-target`/`mlir-opt`, the Lean checks, `lfi-verify` not built, `distributed_trace` awaiting approval, the offline `android_system_properties` lock, the pkg degraded chain); a sub-gate's `[gap]` details are not counted |
| [`2026-12-11-ocaml-shell-l2-constant-charge.log`](2026-12-11-ocaml-shell-l2-constant-charge.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-11, `f61eba3c9` — the L2 constant-charge/stale-bridge commit `daa150b77` with the concurrent session's L5 (`e09a1eab5`), L8 (`1f53557e5`) and ul5/ul4 (`f61eba3c9`) commits on top, in a detached worktree at `/var/tmp/avm-gate-l2b` with the `../unfer` and `../dynamic-arctic` siblings linked in, so the run carries no uncommitted edits and none of the gitignored corpora (`mm0/exports`, `target/pkg-sources`, a built `avm-gpu`/`lfi-verify`). `make bridge` and `make all` were built in that worktree before the run. A first run at `daa150b77` alone read `305 passed, 15 explained gap(s), 1 failed`: `CI: every selftest goes red when the script it pins moves (mutation control)` was red because the committed census paragraph still quoted 421 `check` statements while the L2 pin made the tree 422, and that session's commit both added their check and moved the paragraph to 423, so this transcript is the re-run after it landed | `314 passed, 15 explained gap(s), 0 failed` (exit 0) — the committed tree's total after the concurrent sessions' work, with the three L2 pins green at transcript lines 434–436: `[pass] LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)`, `[pass] LFI: the fuel-site pin refuses a loop turn that left the shared step (L2)` and `[pass] LFI: the stale-bridge pin names a newer source and accepts a current bridge (L2)`. The 15 counted gaps are the worktree's environment, not the tree's: no `avm-gpu`/`avm-target`/`mlir-opt` (the G20b/G21a/PC05a/PC09/PC10/PC10b/G16b/G18 lines), the Lean checks (`W9.1`, two `W9.3`, the witness), `lfi-verify` not built, `distributed_trace` awaiting approval, the offline `android_system_properties` lock, and the pkg degraded chain; the other `[gap]` lines are a sub-gate's detail and are not counted by the summary |
| [`2026-12-11-ocaml-shell-l2-fuel-sweep.log`](2026-12-11-ocaml-shell-l2-fuel-sweep.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-11, `ea869ef1e` (the L2 host-work charge, charged to the shared fuel budget), in a detached worktree at `/var/tmp/avm-gate-l2` with the `../unfer` and `../dynamic-arctic` siblings linked in — the sweep's own tree, so it carries neither another session's uncommitted edits nor the gitignored corpora (`mm0/exports`, `target/pkg-sources`, a built `avm-gpu`/`lfi-verify`). `make bridge` and `make all` were built in that worktree before the run | `283 passed, 15 explained gap(s), 0 failed` (exit 0) — the totals the §L2 sweep bullet in `plan_lfi.md` quotes, recorded here because the `2026-12-10 ea869ef1e … 19/19` row in `docs/data/w3/drift-timings.tsv` is the sweep's own record and had no gate log beside it. The two L2 pins the tree carries read `[pass] LFI: the loop-turn and call steps both spend the shared au_fuel_step (L2)` and `[pass] LFI: the fuel-site pin refuses a loop turn that left the shared step (L2)` (transcript lines 434–435). The gaps are the worktree's, not the tree's: the GPU/MLIR/device checks (no `avm-gpu`/`avm-target`/`mlir-opt`), the Lean checks (`W9.1`, two `W9.3`, the witness), `lfi-verify` not built here, `distributed_trace` awaiting approval, the offline `android_system_properties` lock, and the pkg degraded chain |
| [`2026-12-10-ocaml-shell-l8f.log`](2026-12-10-ocaml-shell-l8f.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-10, `518e53df3` (L8's (f) transcript added) on top of the merged `10cf0f9ad`, an x86_64 host with the bridge staged at `031aa87e…` (a concurrent rebuild had left the root copy one build behind; `make stage-bridge` staged it, and the run before that staging is the one this row's tree column replaces — its only failure was that W5 deploy line, not L8). The working tree also carried the concurrent session's uncommitted `PLAN_sota_kernel_verification.md`, `plan_lfi.md`, `safestos/cranelift/Cargo.lock` and `safestos/cranelift/src/cps.rs` | `278 passed, 13 explained gap(s), 0 failed` (exit 0). The line this run was taken for is `[pass] LFI: L8's acceptance transcripts (a)–(f) hold (L8)` at transcript line 460 — L8 now includes (f), the checked record store whose address comes from the allocator rather than the clamp, which is the leg of the `LFI-5001` audit the transcript set did not measure. Its nine `[pass]` lines are recorded in [`2026-12-10-lfi-acceptance-f.log`](2026-12-10-lfi-acceptance-f.log), including `L8(f) a checked record store passes the address audit and lands: main: 281474839015440 (status 0)`. At the time of this run the gate echoed that sub-report only on failure, which is why the two files are both here; since `2d158e256` it echoes it on success too, so a later gate transcript carries the nine case lines itself |
| [`2026-12-10-w5-resample-drift-control.log`](2026-12-10-w5-resample-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w5-resample-drift-control` | 2026-12-10, an x86_64 host with the bridge staged at `95995695…` (root and release copies equal at start and after), on a tree also carrying the concurrent session's uncommitted `scripts/verify-invariants` (the egison pins), `safestos/cranelift/src/cps.rs`, `safestos/pkg/avm-exec/src/verify.rs` and `Makefile` | `w5-resample-drift-control: held` — two full gate runs. **Default retry:** `verify-invariants: 277 passed, 13 explained gap(s), 0 failed`, with `note: a bridge copy was absent when sampled; re-sampled while the replacement settled` and `[pass] W5 (checked): the bridge the gate loads is the release artifact it was built from`; the root copy was held aside 1.04 s from the second emitter self-test block and restored by rename. **Negative direction** (`AUSTRALVM_W5_PRESENT_TRIES=0`, the same hold): `[gap]  W5: loaded bridge is the release artifact (one of the two copies is absent)` and no pass — so the passing run above is the retry's doing, not a hold that missed. The untouched line `[pass] W5: the bridge-copy scan refuses the direct form and ignores the rename form` is green in both. Restore is asserted against the start digest. The no-retry hold measured 0.00 s because with the retry disabled the gate reads the absence at once, while the default run's note only appears after the loop's first 1 s sleep; the control's own header states what this does not prove (the window's real width, and the release copy rather than the root one) |
| [`2026-12-09-default-shell-l4-copy-provenance.log`](2026-12-09-default-shell-l4-copy-provenance.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-12-09, `5ad7785a1` — the L4 register-copy provenance pass `cd137730a` merged with `origin/master` (the merge landed while the first transcript was being recorded, so this run is the re-measurement at the merged HEAD) — an aarch64 host, run in an **isolated clone** at `../australvm-gate-head` with the `../unfer` sibling in place, so it is a clean HEAD checkout instead of HEAD plus the other session's uncommitted tree. `make bridge` was built in that clone, and `lfi-verify` (release, `avm-exec`) and `avm-gpu` (debug) were built in it before the run, because their absence is reported as `[gap]` lines and the LFI sub-gates are this commit's subject | `277 passed, 13 explained gap(s), 0 failed` (exit 0). All five L4 lines are green at transcript lines 444, 446 and 456-458; the two LFI sub-gates read `24 case(s) held (7 admitted, 17 refused)` and `compared=21 clean=8 forbidden=11 leaves=2` with the real `examples/lfi-ring` cell clean, so the new copy pass refuses no text this tree emits. Against the pre-merge twelve, the gap set gains one line the merge brought (`pkg: tier-0 extract+audit not exercised`, no `target/pkg-sources` in the clone). That run's single failure — L8's acceptance transcripts, refused by the other session's uncommitted `cps.rs` (`LFI-5001`) — is absent here because the clone does not carry that edit: the same five transcripts pass |
| [`2026-12-09-default-shell-l4-branch-register.log`](2026-12-09-default-shell-l4-branch-register.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-12-09, `924b70660` (the L4 indirect-branch register bound and the `Some("…")` escaping fix in front of it), an aarch64 host. The working tree also carried the concurrent session's uncommitted `safestos/cranelift/src/cps.rs`, `Makefile`, `flake.nix`, `run_ocaml_tests.sh`, `PLAN_sota_kernel_verification.md` and two `plan_lfi.md` hunks; this is a HEAD-plus-that-tree run, not a clean HEAD checkout | `274 passed, 12 explained gap(s), 1 failed` (exit 1). The three L4 lines this commit is about are green at transcript lines 456-458: `the loader admits a .avm cell through lfi-verify before relocating it (L4)` (now that the pin's `Some("eret")`/`Some("drps")` patterns are escaped — they had been reading `Some(eret)` since `18c89bd96`, which is why that commit's pin was red), `lfi-object-check admits its cells and refuses its controls (L4)` (`21 case(s) held (6 admitted, 15 refused)`) and `an independent AArch64 disassembly agrees with the scan (L4)` (`compared=18 clean=7 forbidden=9 leaves=2`, one real `examples/lfi-ring` cell clean). The single failure is `LFI: L8's acceptance transcripts (a)–(e) hold (L8)`: every transcript dies at the same place, `modhost: load failed: LFI-5001: function 'main' has a memory access whose address is not the sandbox clamp's select_spectre_guard`, the checked address audit that exists **only** in the other session's uncommitted `cps.rs` (`git diff` finds `LFI-5001` twice there and `git show HEAD:…/cps.rs` finds it zero times), so it is their in-progress work refusing the acceptance example before it runs, not a result about this tree. The 12 counted `[gap]  ` lines are the same set as `2026-12-09-default-shell.log` |
| [`2026-12-09-default-shell.log`](2026-12-09-default-shell.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-12-09, `7b4d5409a` (the run's own probe count is that commit's 30 rows) plus the L4 allowlist change this transcript measures, committed next as `e88eaac10`; an aarch64 host. The tree also carried the concurrent session's in-progress `safestos/cranelift/src/cps.rs` edit and `PLAN_sota_kernel_verification.md` (the gate pins lines of `cps.rs` that the edit leaves in place, and it loads the staged `.so`, not a source build) | `275 passed, 12 explained gap(s), 0 failed`. **This shell carries why3**, and the run measures it: four D21 proofs (6/15/22 goals plus the trusted-base audit), 6 Liquid golden theories `type-checks under Why3`, and `W9.3: the toy's axioms hold in a concrete model`. Lean is *not* here, so W9.1 and the Lean witness stay gaps — the lean shell's transcript is the one that covers them. A first attempt failed W5 (`the bridge the gate loads is the release artifact it was built from`) because a concurrent rebuild left the root `.so` older than `target/release`; `make stage-bridge` staged it and this run is the one after, so the failure is not a code result. The 12 gap lines are the same set as the ocaml transcript and the two differ in exactly one line: the probe table reads 30 rows here and 26 there |
| [`2026-12-09-ocaml-shell.log`](2026-12-09-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-12-09, `1c81c0966` (the L9 `--ring-page` handoff and the L10 live-mount test), an aarch64 host; the only uncommitted file was another session's `PLAN_sota_kernel_verification.md`, which the gate does not read | `275 passed, 12 explained gap(s), 0 failed`. The twelve counted `[gap]  ` lines are G20b/G21a/PC10/PC10b (no `mlir-opt`, no `avm-gpu`/`avm-target` build), G16b/G18 (no GPU checker, no adapter), W9.1 and two W9.3 measures (no lean shell, no pinned model source), W3's `distributed_trace` still awaiting an owner approval, U25 (offline cargo cannot resolve `android_system_properties`), and the `pkg` degraded chain (no `target/pkg-sources`). PC09's `[gap]` line is printed by its sub-gate and is not one of the twelve. Both seams this run was taken for pass here: `[pass] LFI: ring mode is granted by the host, not claimed by the manifest (L9)`, `[pass] LFI: the mount boundary is the last writer, in walk's order (L10)` and `[pass] LFI: the UI boundary is a table, not a callback (L10)` at transcript lines 453-455 |
| [`2026-12-09-w3-drift-controls-comparator-gap.log`](2026-12-09-w3-drift-controls-comparator-gap.log) | `nix-shell -p python3 --run "bash scripts/w3-drift-controls comparator-gap"` | 2026-12-09, `d7a6a6222` plus the uncommitted comparator/`§W3` work it measures, an aarch64 host | `comparator-gap: holds` — gate `261 passed, 26 explained gap(s), 0 failed`: the drift's own `[gap]  W3: slot_layout could not be checked here`, the comparator's quoted `pairing generator absent` and `0 approved, 1 gap(s)` (the exit-0 evidence), **no** `[pass] W3: slot_layout matches its approved statements`, and a Phase D line still `[pass]`. The gap count is 26 rather than the tree's 12 because every approved artifact is unverifiable under the scratch artifact root — the branch is exercised once per artifact, and the case names one of them. **Negative control, measured the same day in both directions:** with the branch rewritten to `if false;` in place under a trap (restored, digest re-checked) the gate returned to `275 passed, 12 explained gap(s), 0 failed` — the silent pass — and the case exited 1 with `FAIL comparator-gap: [gap] W3: slot_layout could not be checked here did not appear`, in 846 s against this run's 786 s |
| [`2026-12-09-w3-drift-controls-bridge-stage-truncation.log`](2026-12-09-w3-drift-controls-bridge-stage-truncation.log) | `nix develop "git+file://$PWD#ocaml" -c make drift-controls DRIFT_JOBS=4` (the case's run inside the full sweep, from an isolated worktree) | 2026-12-09, recorded rev `5a1b394d0`, an x86_64 host | `bridge-stage-truncation: holds` — gate `266 passed, 17 explained gap(s), 1 failed`, the drift's own `W5: no Makefile recipe copies straight onto a bridge copy (stage by rename)` and nothing else; the scan's self-control and a Phase D line stay `[pass]`. Run in a detached worktree at `/home/leo/drift-tmp/ws/australVM` so no concurrent session in the main checkout could move the bridge under it; all 18 cases held (`18/18` in `docs/data/w3/drift-timings.tsv`) and all eleven read-only controls held, including `w3-emitter-drift-control`, `w5-arch-gap-control` and `l11a-ordering-drift-control` |
| [`2026-11-23-default-shell.log`](2026-11-23-default-shell.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-11-23, `0b2d0c3d`, on a clean tree against `unfer` at its `main` (`67feb84`) | `192 passed, 1 explained gap(s), 0 failed` — the same count as 2026-11-22; the only line that moved is D00, which now reads 24 contract rows (the D10 rows upstream added) and ends `measured against unfer 67feb84` |
| [`2026-11-23-ocaml-shell.log`](2026-11-23-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-23, `0b2d0c3d`, on a clean tree, same sibling | `177 passed, 4 explained gap(s), 0 failed` — `192 − 15` Liquid passes become three `why3` gaps; only the D00 line differs from the 2026-11-22 run |
| [`2026-11-23-lean-shell-rust.log`](2026-11-23-lean-shell-rust.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-23, `0b2d0c3d`, on a clean tree, same sibling | `178 passed, 3 explained gap(s), 0 failed` — `W9.1` passes here (`177 + 1`, `4 − 1`); only the D00 line differs |
| [`2026-11-23-nix-shell-python3.log`](2026-11-23-nix-shell-python3.log) | `nix-shell -p python3 --run "bash scripts/verify-invariants"` | 2026-11-23, `0b2d0c3d`, on a clean tree, same sibling | `177 passed, 4 explained gap(s), 0 failed` — no `why3` and no RV64 re-conversion; only the D00 line differs |
| [`2026-11-22-default-shell.log`](2026-11-22-default-shell.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-11-22, `892b83bc` (the merges of `79b29839`, the Lean-typing work and the capability-handle runtime, plus `mm0` in the shell, the quoted PC05 gap, the lock update the sibling's `nanoda_lib` move needs, and the nixpkgs bump with Lean pinned back to 4.30), on a clean tree | `192 passed, 1 explained gap(s), 0 failed` — only `W9.1`, which needs the lean shell; `PC05a`/`PC05b` replay here because this shell carries `packages.mm0` and `safestos/gpu`'s debug `avm-gpu` is built |
| [`2026-11-22-ocaml-shell.log`](2026-11-22-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-22, `892b83bc` (the merges of `79b29839`, the Lean-typing work and the capability-handle runtime, plus `mm0` in the shell, the quoted PC05 gap, the lock update the sibling's `nanoda_lib` move needs, and the nixpkgs bump with Lean pinned back to 4.30), on a clean tree | `177 passed, 4 explained gap(s), 0 failed` — `W9.1` and the three `why3` checks (`177 = 192 − 15`, `4 = 1 + 3`) |
| [`2026-11-22-lean-shell-rust.log`](2026-11-22-lean-shell-rust.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-22, `892b83bc` (the merges of `79b29839`, the Lean-typing work and the capability-handle runtime, plus `mm0` in the shell, the quoted PC05 gap, the lock update the sibling's `nanoda_lib` move needs, and the nixpkgs bump with Lean pinned back to 4.30), on a clean tree — the shell with `pkgs.rustc`, `pkgs.cargo` and `pkgs.stdenv.cc` | `178 passed, 3 explained gap(s), 0 failed` — `W9.1` passes (`178 = 177 + 1`) and the three `why3` checks remain; the five `toy-witness` comparisons and `[pass] logos mm0` run here |
| [`2026-11-22-lean-shell.log`](2026-11-22-lean-shell.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-22, `c7237736`, on a clean tree — superseded by the row above after `ff53c29b` gave the shell a linker | `166 passed, 9 explained gap(s), 0 failed` — `W9.1` passes here; `why3` is absent (3), the witness cannot be built (5), and the logos emitter cannot link, whose gap quotes the sub-gate's own line |
| [`2026-11-22-nix-shell-python3.log`](2026-11-22-nix-shell-python3.log) | `nix-shell -p python3 --run "bash scripts/verify-invariants"` | 2026-11-22, `892b83bc` (the merges of `79b29839`, the Lean-typing work and the capability-handle runtime, plus `mm0` in the shell, the quoted PC05 gap, the lock update the sibling's `nanoda_lib` move needs, and the nixpkgs bump with Lean pinned back to 4.30), on a clean tree | `177 passed, 4 explained gap(s), 0 failed` — no `why3` (3 Liquid checks) and no RV64 re-conversion (`W9.1`); this host's profile now carries `lean` (4.28.0) and a working `rustc`/`cc`, so the five `toy-witness` comparisons and the `logos` build that used to gap here (`167`/`10`/`0`) pass, leaving the bare and ocaml columns identical in count |
| [`2026-11-21-w3-approval-state-drift-control.log`](2026-11-21-w3-approval-state-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w3-approval-state-drift-control` | 2026-11-21, `85a368eb` plus the drift-control transcript check and the certificate re-pin `1f8ce68f`'s CPS order forced | `w3-approval-state-drift-control: holds` — gate `165 passed, 3 explained gap(s), 5 failed`, the five being the lines the deleted copy feeds |
| [`2026-11-21-w3-emitter-drift-control.log`](2026-11-21-w3-emitter-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w3-emitter-drift-control` | 2026-11-21, same tree as the row above | `w3-emitter-drift-control: holds` — gate `168 passed, 2 explained gap(s), 3 failed`, one drifted emitter cell and isa's approved copy with it |
| [`2026-12-05-w3-drift-controls-l12-admission-order.log`](2026-12-05-w3-drift-controls-l12-admission-order.log) | `nix-shell -p python3 --run "bash scripts/w3-drift-controls l12-admission-order"` | 2026-12-05, `7fa76fb65` plus the uncommitted L12 stage A (`safestos/gpu/src/batch.rs`, its test and the gate pin), an aarch64 host | `l12-admission-order: holds` — gate `237 passed, 12 explained gap(s), 1 failed`, the L12 admission-order pin, while the L10 and L9 pins beside it stay `[pass]` |
| [`2026-12-04-w3-drift-controls-lfi-tier-refusal.log`](2026-12-04-w3-drift-controls-lfi-tier-refusal.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w3-drift-controls lfi-tier-refusal` | 2026-12-04, `f73d43b3c` (the merge that reconciles the L7/L9 arena and IPC work with the distributed changes), an aarch64 host | `lfi-tier-refusal: holds` — gate `232 passed, 13 explained gap(s), 1 failed`, the L9 ring-grant pin, while the transport pin beside it stays `[pass]` |
| [`2026-11-21-w3-drift-controls-cert-approved.log`](2026-11-21-w3-drift-controls-cert-approved.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w3-drift-controls cert-approved` | 2026-11-21, same tree | `cert-approved: holds` — gate `170 passed, 2 explained gap(s), 1 failed`, the refinement's citations |
| [`2026-11-21-w3-drift-controls-liquid-golden.log`](2026-11-21-w3-drift-controls-liquid-golden.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w3-drift-controls liquid-golden` | 2026-11-21, same tree | `liquid-golden: holds` — gate `170 passed, 2 explained gap(s), 1 failed`, the pinned golden |
| [`2026-11-21-w93-certification-drift-control.log`](2026-11-21-w93-certification-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w93-certification-drift-control` | 2026-11-21, same tree | `w93-certification-drift-control: holds` — gate `170 passed, 2 explained gap(s), 1 failed`, the dropped approval |
| [`2026-11-21-w93-composition-drift-control.log`](2026-11-21-w93-composition-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w93-composition-drift-control` | 2026-11-21, same tree | `w93-composition-drift-control: holds` — gate `170 passed, 2 explained gap(s), 1 failed`, the drifted axiom count |
| [`2026-11-21-w93-closure-drift-control.log`](2026-11-21-w93-closure-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/w93-closure-drift-control` | 2026-11-21, same tree | `w93-closure-drift-control: holds` — gate `170 passed, 2 explained gap(s), 1 failed`, the drifted closure digest |
| [`2026-11-21-ocaml-shell.log`](2026-11-21-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-21, the merge of `b3c78130` with `ab6d1074`, this x86_64 host — re-recorded after the pull, so it covers the D00 and W5 checks too | `171 passed, 4 explained gap(s), 0 failed` — `W9.1` plus the three per-file Liquid checks `why3` would run |
| [`2026-11-21-lean-shell.log`](2026-11-21-lean-shell.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-21, same tree as the row above | `166 passed, 9 explained gap(s), 0 failed` — `W9.1` passes and `why3` is still absent, but this shell cannot link: its `rustc` is the host's rustup shim whose `cc` names a removed store path, so the five `scripts/toy-witness` comparisons and the `logos` emitter build gap instead of failing (`171 + 1 − 5 − 1 = 166`, `4 − 1 + 5 + 1 = 9`) |
| [`2026-11-21-default-shell.log`](2026-11-21-default-shell.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-11-21, same tree, where `devShells.default` builds | `186 passed, 1 explained gap(s), 0 failed` — `why3` present, so the three Liquid checks are 15 passes instead of 3 gaps (`171 + 15 = 186`, `4 − 3 = 1`) |
| [`2026-11-21-ocaml-shell-aarch64-d00-gated.log`](2026-11-21-ocaml-shell-aarch64-d00-gated.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-21, `3ad01bac` plus the W5 binary note and the D00 record | `177 passed, 3 explained gap(s), 0 failed` — the same three gaps as the run below, plus the two D00 checks (record well-formed, checker refuses every mutated record) |
| [`2026-11-21-ocaml-shell-aarch64.log`](2026-11-21-ocaml-shell-aarch64.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-21, `3ad01bac` plus the binary-staleness note and its control, an aarch64 host after `make all` | `175 passed, 3 explained gap(s), 0 failed` — the two Lean-only checks, the object digest pinned on x86_64, and the new `W5: the binary note …` control |
| [`2026-11-20-lean-shell-final.log`](2026-11-20-lean-shell-final.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-20, `b205f73f` plus the uncommitted §W3 control fixes and the regenerated `CHANGELOG.md` (log opens with Nix's dirty-tree warning) | `179 passed, 0 explained gap(s), 0 failed` |
| [`2026-11-20-ocaml-shell-final.log`](2026-11-20-ocaml-shell-final.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-20, same tree as the row above | `170 passed, 2 explained gap(s), 0 failed` — the two Lean-only checks |
| [`2026-11-20-default-shell.log`](2026-11-20-default-shell.log) | `nix develop "git+file://$PWD" -c bash scripts/verify-invariants` | 2026-11-20, an x86_64 host where `devShells.default` builds | `174 passed, 5 explained gap(s), 0 failed` |
| [`2026-11-20-ocaml-shell-zero-w3.log`](2026-11-20-ocaml-shell-zero-w3.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-20, same tree as the row below | `170 passed, 2 explained gap(s), 0 failed` — the two Lean-only checks |
| [`2026-11-20-lean-shell-zero-gaps.log`](2026-11-20-lean-shell-zero-gaps.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-20, the tree that lands the four §W3 approvals | `179 passed, 0 explained gap(s), 0 failed` |
| [`2026-11-20-lean-shell-all-approved-proto.log`](2026-11-20-lean-shell-all-approved-proto.log) | `AUSTRALVM_PLAN=… AUSTRALVM_APPROVED_ROOT=… nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` — the four staged §W3 approvals in a scratch root, the plan's four state cells flipped there | 2026-11-20, `8249b592` plus the local edit to `scripts/lean2mm0-stmts` | `174 passed, 3 explained gap(s), 2 failed` — what approving all four would do today |
| [`2026-11-20-lean-shell-postcleanup.log`](2026-11-20-lean-shell-postcleanup.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-20, `37fd65ec`, after reclaiming stale build caches (38 GB free when it started) | `175 passed, 4 explained gap(s), 0 failed` |
| [`2026-11-20-ocaml-shell-postcleanup.log`](2026-11-20-ocaml-shell-postcleanup.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-20, `8249b592`, the tree the first two rows run on | `166 passed, 6 explained gap(s), 0 failed` |
| [`2026-11-20-ocaml-shell.log`](2026-11-20-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-20, `8b8eb323` after `make bridge` | `166 passed, 6 explained gap(s), 0 failed` |
| [`2026-11-20-lean-shell.log`](2026-11-20-lean-shell.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-20, same tree as the row above | `175 passed, 4 explained gap(s), 0 failed` |
| [`2026-11-19-ocaml-shell.log`](2026-11-19-ocaml-shell.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/verify-invariants` | 2026-11-19, after the W5 object re-pin and the bridge-copy check | `165 passed, 6 explained gap(s), 0 failed` |
| [`2026-11-19-lean-shell.log`](2026-11-19-lean-shell.log) | `nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants` | 2026-11-19, same tree as the row above | `174 passed, 4 explained gap(s), 0 failed` |
| [`2026-11-19-obj-drift-control.log`](2026-11-19-obj-drift-control.log) | `nix develop "git+file://$PWD#ocaml" -c bash scripts/obj-drift-control` | 2026-11-19, after the W5 object re-pin | `obj-drift-control: held` |
| [`2026-12-05-w3-drift-controls-lfi-tier-refusal.log`](2026-12-05-w3-drift-controls-lfi-tier-refusal.log) | `nix-shell -p python3 --run "bash scripts/w3-drift-controls lfi-tier-refusal"` | 2026-12-05, `028cff7e6` plus the L12 stage B budgets, `[limits] gpu` grant and transport (uncommitted) | `lfi-tier-refusal: holds` — gate `238 passed, 12 explained gap(s), 2 failed`, the L9 ring-grant and L12 GPU-grant pins, while the L9 transport and L12 budget/transport pins stay `[pass]` |

The 2026-11-22 set re-runs the gate once per shell on `892b83bc` — the merges of
`origin/master` `79b29839`, the Lean-typing work and the capability-handle
runtime after it, which added the
D09 record, the `PC05b` transport and the `PC05a` replay, plus `packages.mm0` in
the default and ocaml shells, the gap line that quotes `scripts/pc05-reflect`'s
own reason, the workspace locks the sibling's `nanoda_lib` move needs, and the
nixpkgs bump whose Lean stays pinned at 4.30 through `nixpkgs-lean` (the
channel's 4.35 refuses the Sail model). Its D00 line reads 20 contract rows
rather than 14 (upstream's D09 and distributed rows landed in between) and ends
`measured against unfer ad3ed80`, the sibling's committed tip; the earlier
recordings on `7bb7b3ca` ended `(dirty)` because that worktree was mid-merge.
Four checks landed after those recordings, all of them shell-independent: the
two `PC07` lines (the frozen chain replays, and the chain checker's controls
refuse and report separately) and the two `PC08` lines (the captured host
fragment decodes and is pinned, and the native edge's controls refuse), which is
why every column moved by four and no other line changed.
`devShells.default` reads `192`/`1`/`0`: `.#ocaml`'s 15 missing Liquid passes
become its three `why3` gaps, so `177 = 192 − 15` and `4 = 1 + 3`. `.#lean`
converts `W9.1` (`178 = 177 + 1`, `3 = 4 − 1`). The bare `nix-shell -p python3`
invocation — the one `AGENTS.md` documents — now reads `177`/`4`/`0` as well:
this host's profile carries `lean` 4.28.0 and a `rustc`/`cc` that links, so the
five `toy-witness` comparisons and the `logos` build no longer gap there, and
only `why3` and `W9.1` remain missing. Both PC05 replays pass in every shell now: the
earlier recordings on `395c74c3` gapped `PC05a` in all four, and three of those
`[gap]` lines blamed `mm0-rs`/`mm0-c` when the missing piece was the
`safestos/gpu` debug `avm-gpu` the script also needs — which is why the gate now
passes the script's own reason through instead of naming the toolchain. All are
clean-tree runs of one tree, so unlike the 2026-11-21 rows they carry no
`warning: Git tree '…' is dirty` line. Each of the four was first recorded on
the commit that changed its shell (`d8111a94`, `6a3e385f`, `ff53c29b`), refreshed
at `5d484b18` (the merge, which moved only the D00 row count), again at
`c24ea9a3` and `d498b930`, at `395c74c3` where the certificate and citation
re-pin moved the digests, at `2ea08fcc` where the changed lines were the two PC05
checks and their counts, at `b8d628de`, where the counts were unchanged and
the toolchain moved (OCaml 5.5.2, Lean 4.30 from the pinned input), and finally
at `7bb7b3ca`, where the D00 row count moved to 20, and finally at `892b83bc`,
where the four PC07/PC08 lines landed and D00 measures a clean sibling.

The `lean` shell appears twice. The older row (`c7237736`) is what it reported
while its `rustc`/`cargo` were the host's rustup shims, whose `cc` names a
garbage-collected `ld-wrapper.sh`: the five `scripts/toy-witness` comparisons
and the `logos` emitter could not be built, so the gate reported them as gaps
and quoted the linker's own line (`166`/`9`/`0`). `ff53c29b` adds `pkgs.rustc`,
`pkgs.cargo` and `pkgs.stdenv.cc` to `devShells.lean`, and the re-recorded row
has both checks passing with only `why3` left (`172`/`3`/`0`,
`171 + 1 = 172` and `4 − 1 = 3`). That is a shell fix, not a relaxation: the
sub-gate itself reports `logos2mm0: 15 passed, 0 failed, 0 gapped` there, and the
bare shell — which still has no C toolchain — keeps the logos gap quoting
`logos2mm0: 0 passed, 0 failed, 1 gapped`.

The footer is authoritative, not a `grep`: the bare log has 177 `[pass]` lines
because subprocesses print their own, and the logos block emits two `[gap]`
lines for one gap, so the quoted figures are the footer's `165`/`10`. The bare
shell's arithmetic closes from the 2026-11-21 `ocaml` row (`171`/`4`/`0`):
`W9.1` is already one of those gaps, so the bare shell cannot build the witness
(five more gaps) or the logos emitter (one more), giving
`171 − 5 − 1 = 165` and `4 + 5 + 1 = 10`.

The 2026-11-21 trio re-records the tree where `b3c78130` and the pulled
`ab6d1074` meet, whose five §W3 rows are all approved. Two earlier recordings of
the same date are superseded by it, and both numbers are kept here because the
difference is a fact about the tree rather than a correction:
`174` / `183` / `176` was taken at `3ad01bac`, before the `D00` contracts, the
`D00` checker and the `W5: the binary note …` control were counted by the gate,
so it is three passes short of this trio in every shell; `168` / `164` / `183`
was this host's reading of the pre-merge tree, which is the same trio minus
those three checks. Within the trio the arithmetic closes: `171 + 15 = 186` once
`why3` is on PATH (the three Liquid checks become 15 passes there, so
`4 − 3 = 1` gap), and the `lean` shell turns `W9.1` into a pass while adding six
gaps — the five `scripts/toy-witness` comparisons, which cannot be built there,
and the `logos` emitter, whose `cargo build` cannot link in that shell
(`171 + 1 − 5 − 1 = 166`, `4 − 1 + 5 + 1 = 9`).

The `2026-11-20-lean-shell-postcleanup.log` row re-runs the gate on the tree the
2026-11-20 pair describes, after the volume went from 98% full to 58% by
deleting build caches only (the bridge release artifacts and the root `.so` copy
were kept and re-verified identical, and `make check-bridge-fresh` still
passes). It is kept as evidence that the counts do not depend on the caches:
same tree, same `175`/`4`/`0`, and its `…-ocaml-shell-postcleanup.log`
counterpart repeats it under `.#ocaml` (`166`/`6`/`0`, the two extra gaps being
the Lean-only W9.1 and witness checks). The lean run was slower than the row
below it because the host was under memory pressure — one
`lean2mm0-stmts emit` step held 8.7 GB RSS — which was the gate parsing a whole
export eagerly for two roots. That is fixed: `scripts/lean2mm0-stmts` now reads
the export lazily, 8.99 GiB → 0.46 GiB peak on the 783 MB RV64 memory export,
with byte-identical output, so the slow run is history rather than a property
to plan around.

The `2026-11-20-default-shell.log` row is the one shell where the Liquid checks
are not a gap: it carries why3 1.8.2, z3 4.16.0 and alt-ergo 2.6.3, so
`liquid-golden` holds there (258 s) and the five remaining gaps are the Lean-only
transcripts. Under `.#ocaml` the same tree reports the Liquid golden and subset
checks as a `[gap]` (`why3 not on PATH`), which is why that shell's count is
lower; neither figure is a regression in the other shell.

The `2026-11-20-ocaml-shell-zero-w3.log` row is the same tree under the other
shell, and it is the reason the two counts differ by more than the four approval
lines did: with the §W3 gaps closed, only the two checks `.#ocaml` cannot run
(the RV64 re-conversion and the Lean witness proofs) are left, so `170`/`2`/`0`
is the whole gap list rather than a subset of it.

The `2026-11-20-lean-shell-zero-gaps.log` row is the state the four §W3
approvals were landed for: with the statements committed, `mm0/clif.mm0` and
`mm0/store_projection.mm0` citing them, and the two checks that could only be
read before now measuring both directions, the gate reports no gap at all. The
`…-all-approved-proto.log` row below it is the probe that said the approval
commit alone would not get there, kept because it is the reason the certificate
and the controls changed in the same change.

The `2026-11-20-lean-shell-all-approved-proto.log` row is a probe rather than a
tree state: it stages the four §W3
approvals in a scratch root and flips the plan's state cells there — exactly
what an approval commit would change — to measure what the gate says about it.
It says no, twice. `W9.3: certification state matches mm0/approved/` fails
because `mm0/clif.mm0` still carries the `[gap]` certificate block, and that
block is emitted by `scripts/clif2mm0`, so citing the approval is a generator
edit rather than a comment edit. `W3: a §W3 row that disagrees with
mm0/approved/ is refused` fails because its stale-state probe is made by
flipping a *pending* row, and an all-approved table leaves it nothing to flip.
The three gaps are the same shape: `stage-approvals` stages nothing once every
artifact is approved, so the controls that copy a staging have none. Closing
those is §W3's described work — attach the proofs, cite the approval, build the
probe differently — not a copy of four files.

The `2026-11-19-obj-drift-control.log` row is not a gate count but a negative control's transcript: it is
here because it produced the `obj=` digest the certificate now pins, and because
it is what exposed a stale root `.so` that the gate had been measuring through.
Its command's own last line is the verdict.

The rows are ordered newest first: the 2026-11-19 pair describes `48658a42` and
the re-pins that followed it (`165`/`174`), and is kept because the plan's §3.5
block quotes that series; the 2026-11-20 pair is the tree after `8b8eb323`'s
merge added a check (`166`/`175`). A superseded row is history, not a claim about
`HEAD`.

The difference between the two shell counts is not a regression in either shell. The `ocaml` shell cannot run
the Lean-typed checks and the `lean` shell cannot run the OCaml compiler checks,
so each reports the other's checks as explained `[gap]` lines; the `lean` shell
carries the four §W3 approval gaps (isa, slot_layout, store_projection,
store_projection_toy) because an approval is an owner commit into
`mm0/approved/` and no gate can create one.

The `tree` column names a date rather than a commit for these rows because each
one was recorded for the commit that adds or updates it, and a commit cannot
contain its own hash; the summaries are what the plan cites, and each row's
command reproduces its summary on this tree.

Reproducing a row means running its command at its tree and comparing the last
line. The transcripts are evidence, not inputs: no check reads them, so a stale
row is caught only by re-running the command, not by the gate — the same rule as
`docs/data/w3/probes.tsv` (the perturbation is the measurement; only the
citation is re-read).

Each transcript is the latest run of its command, not the first: the `ocaml` one
was re-run after the prose edits that cite it and again after the W5 object
re-pin, printing the same `164 passed, 6 explained gap(s), 0 failed` (exit 0)
both times, then once more after the bridge-copy check was added (`165 passed`,
and `174 passed` under `.#lean`). That is the expected relation: a plan-only
edit does not change the check list, and a re-pinned digest does not either — a
new check does, and its line is in both logs.

## A `cancelled` CI job is not a failing one

These transcripts are produced locally, but the same counts are what CI's
`verify-invariants` job re-derives, so the two can be read side by side — with
one trap. GitHub cancels a run's still-running jobs when a new push supersedes
it, and `nix-pkg` was then by far the longest job in `Build and Test` (it built
the bridge, then ran the OCaml suite under `make test`; since 2026-12-04 both
are `build-and-test-linux`'s and `nix-pkg` only publishes the pair digests).
Measured 2026-11-23: on
three consecutive commits it read `cancelled` in the `OCaml suite (build,
typecheck, tests)` step, each time within a minute of a new upstream commit,
while `avm-pkg`, `verify-invariants` and `build-and-test-linux` in the same run
had already reported `success`. It then completed `success` on the first commit
that stayed the branch tip for an hour.

There is a second way to get the same word, and it is a real finding: a job cut
by its own `timeout-minutes` also reports `cancelled`, with no annotation.
Measured 2026-11-24 on `6c8591b3`: `nix-pkg` started 08:34:14Z and read
`cancelled` at 09:34:33Z — exactly 60:19 of job time, in the same step, with
`make bridge` having taken 24.9 minutes that run against 17.6 on the previous
green one. The next commit's run had started at 09:07, 27 minutes earlier, so
this was not a supersede either — `Build and Test` had no `concurrency:` group
and three runs on `master` were in flight at once, which is where the extra
seven minutes went. That is the bound being too tight, not the tree being wrong;
the fix was to raise it (90 minutes, with the measured split in the job's
comment) and to give the workflow its concurrency group, so the slow job stops
competing with a copy of itself. On `master` that group queues rather than
cancels (only pull-request runs still cancel a superseded run): a full run takes
~80 minutes against a push cadence that cancels it in ~20, so cancelling there
guaranteed that no run ever finished — measured 2026-11-25/26, 53 of 60 master
push runs `cancelled` and 4 `success`. A master run in flight is now allowed to
finish; a push during it replaces only the *pending* run, so intermediate
commits still go untested and the newest one waits its turn. The two cases separate by duration: a
superseded job dies within seconds of a newer push, a timed-out one dies on its
bound to the minute.

A third shape is the *step* bound, and it reads `failure` rather than
`cancelled`: measured 2026-11-24 on `ee68fe46`, the `OCaml suite (build,
typecheck, tests)` step ran its full 40 minutes (12:04:45Z→12:44:49Z) and the
job's annotation says so — "The action 'OCaml suite (build, typecheck, tests)'
has timed out after 40 minutes." The step before it had already passed, so the
job's `failure` is a verdict about the bound, not about the tree: the previous
green run had spent 39.9 of those 40 minutes on the same step. One side effect
is worth knowing for caching: a step timeout ends the job before the cache
action's post step, which then reads `skipped`, so a run that dies this way
leaves no cache entry behind. Measured either way: `ee68fe46` reports `Post
Cache cranelift / unfer_ffi build` as `skipped`, while `0da4a26a` — same job,
same step, the suite inside its new bound — reports it as `success`. A `success`
post step is still not an entry: the repository's cache list (2187 entries) has
neither `nix-pkg-jit-…` nor the `jit-…` key jit-stack has used for the same two
target directories, which is why that cache step was removed again after the
measurement below rather than kept as an unverified claim.

Moving `make bridge` meant measuring it first, and it did not move: 25.2 min on
`ee68fe46` (cold), 24.7 on `0da4a26a` (the run that saved the entry), 24.2 on
`fcc99fec` (the run that should have restored it). Splitting the recipe says why
a target cache could not have helped much either way: a cold `cargo build
--release --offline` of the bridge crate alone is 10m05s on the recording host,
and the rest of the 24 minutes is the OCaml compiler build in the same recipe.
The OCaml suite inside its 50-minute bound measured 39.5 min on `0da4a26a`, so
the step order, not the bridge, is what the job's cost is made of.

So read the line in this order: a job that reads `cancelled` says nothing about
the check it was running — it was cut, not failed, and a job that reports
`failure` (or `timed_out`) is the only one that carries a verdict about the
tree. The one `cancelled` line that does carry a finding is the job that sat on
its own timeout. The authoritative signal for a commit is the run whose jobs all reached
`success`; the commit before a cancellation is not evidence either way, and
re-reading its annotation finds none, because a cancellation writes no
annotation at all.

The scripts are unedited stdout, so they contain absolute paths, temp-dir names
and Nix store hashes from the recording host. The two gate transcripts open with
Nix's `warning: Git tree '…' is dirty` because each measured the tree of the
commit it was recorded for, before that commit existed; the summary line, not
the warning, is what the plan quotes.
