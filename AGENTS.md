# Agent Guidelines: australVM (Module Runtime)

australVM is the **module runtime** for the unfer modular probability kernel.
Austral cells (`.aui`/`.aum`) are linear-typechecked, lowered to CPS binary IR,
and JIT-compiled by the safestos cranelift bridge. Modules call the unfer kernel
in-process via native `uk_*` symbols registered in the JIT.

## Layout that matters

- `lib/` — the OCaml Austral compiler. `Compiler.ml` (`use_cps_jit` path),
  `Compiler_cps.ml` (Mtast → CPS IR), `CamlCompiler_rust_bridge.ml` (FFI to the
  Rust JIT). Build with `dune build lib/ bin/ test/`.
- `safestos/cranelift/` — the Rust JIT bridge (`austral_cranelift_bridge`).
  - `src/lib.rs` `cranelift_init()` registers `au_*` runtime symbols and, under
    feature `unfer-kernel`, all 92 `uk_*` + 5 `uz_*` kernel symbols from
    `unfer_ffi` (data-driven `UNFER_SYMBOLS`/`ZENODO_SYMBOLS` tables).
  - `src/auth.rs` — `AuthorizationEngine` trait, `ManifestAuthEngine` (TOML
    grants), `AllowAll`, and `safestos_load_auth_manifest()`. Cedar is an
    **optional** backend (`--features cedar`, on by default).
  - `src/cps.rs` `check_call_permission()` gates every call: `__`/`au_`/self are
    free; everything else (including `uk_*`) goes through `auth::check`.
  - `src/bin/modhost.rs` — loads a `module.toml` manifest and answers the
    kernel-call authorization question (UK-4001 enforcement point).
- `examples/kernel/UnferKernel.aui/.aum` — typed Austral bindings for `uk_*`.
  Byte buffers are `Address[Nat8]` + `Int64` length; handles are `Int64`.

## Build / feature notes

- `cargo build` (default features) → Cedar engine is the default authorizer.
- `cargo build --no-default-features --features unfer-kernel` → `AllowAll`
  default authorizer; no script builds that configuration, so every demo goes
  through `modhost` and the manifest gate explicitly
  (`examples/modules/demo_hosted/run_demo.sh` is the live JIT execution demo).
- `crate-type` includes `rlib` so in-crate bins (`modhost`) link the bridge; the
  OCaml side still links the `cdylib`/`staticlib` at
  `safestos/cranelift/target/release/libaustral_cranelift_bridge.{a,so}` — so
  **rebuild that release artifact** after touching the bridge, or the OCaml
  `austral` binary will use a stale lib (and may miss `uk_*` symbols).
  Since A15 this is enforced, not just advised: `make all` and `make test`
  run `check-bridge-fresh`, which refuses to link when any bridge source
  (`src/*.rs`, `Cargo.toml`, `Cargo.lock`) is newer than the `.so` and tells
  you to run `make bridge`. Check it alone with `make check-bridge-fresh`.
  `make bridge` also runs `make stage-bridge`, which deploys the two derived
  copies the gates read — `./libaustral_cranelift_bridge.so` (what
  `verify-invariants` W5 compares) and `$(HOME)/.local/lib/` (what the test
  binaries load) — and `drift-controls`/`test-locked` take it as an order-only
  prerequisite, so a fresh release build is never seen as stale by a control.
  Every one of those copies (`./libaustral_cranelift_bridge.so`, the
  `$(BRIDGE_DIR)` copy, and the `cps_worker`/`modhost` bins) is deployed as
  `cp` to `<name>.tmp` then `mv -f` into place, **never** `cp` straight onto the
  final name: a running compiler/JIT/worker has the file mapped, and truncating
  it in place faults past the new end of file (SIGBUS, exit 135 — measured
  2026-12-07 when a concurrent `make bridge` rewrote the `.so` under a gate run).
  A rename swaps the inode instead, so the running process keeps reading the old,
  intact file. `verify-invariants` enforces the rule with a W5 scan of the
  Makefile's non-comment `cp` lines (`W5: no Makefile recipe copies straight onto
  a bridge copy (stage by rename)`), which runs over `AUSTRALVM_MAKEFILE` (the
  tree's Makefile by default) so the drift control
  `scripts/w3-drift-controls bridge-stage-truncation` can point it at a scratch
  copy with the direct form; the scan also has an in-gate self-control over its
  own probe, so a scan that matched nothing cannot pass.
- **Shell discipline (measured 2026-10-21).** Run every `dune` command
  inside `nix develop`, never a bare `nix-shell`. The two environments
  carry different glibcs (devshell 2.42, bare nix-shell 2.37 on this
  host), and dune relinks its test executables and ppx driver binaries
  to whichever environment is active — a `nix-shell … dune runtest`
  poisons `_build` with 2.37-linked exes that then cannot satisfy the
  bridge's `GLIBC_2.39`, and the failure surfaces as a loader error
  far from the command that caused it. Symptom: `version GLIBC_2.39 not
  found` (or a dead `ppx.exe` under `_build/default/.ppx/`). Remedy:
  re-run the command under `nix develop` — dune re-executes the link in
  the current environment and `_build` heals (stale ppx drivers are
  regenerable cache: `rm -rf _build/default/.ppx/<hash>` is safe).
  `../scripts/check-elf-interpreters` (workspace gate) catches the dead-
  loader half of this class across all repos in one scan.
  `scripts/toy-witness` compiles `scripts/toy-witness.rs` with `rustc` on every
  run (no cargo, no build directory) and exits 2 when `rustc` is missing, which
  `verify-invariants` reports as a `[gap]`.
  The same rule covers the Rust-side checks: `clippy` and `rustfmt` are **shell
  inputs**, not host tools (measured 2026-11-26 — the devshell had neither, so
  `clippy-driver` came from the user profile at 1.99.0 while the shell's `rustc`
  was 1.99.1, and `cargo clippy` died with `E0514: found crate … compiled by an
  incompatible version of rustc`). Keep them listed in `devShells.default` and
  `devShells.ocaml`, and run lint through the shell: `make lint`.
  The Rust **test** suites go through `make test-rust`, never a bare
  `cargo test`, and that is a memory rule as much as a shell one: cargo
  spawns one `rustc` per core and the suites link 23 test binaries, so at the
  default 12 jobs the run was OOM-killed on this 30 GiB host (2026-12-10;
  re-measured 2026-12-12: `/proc/meminfo` reports MemTotal 15636936 kB,
  about 14.9 GiB, with 15 GiB swap, so the December 10 figures describe a
  larger host or a host before a memory change, and the 12 GiB floor below
  cannot be met here),
  while `make test-rust`'s `-j $(CARGO_JOBS)` cap finished green at a 11.05 GiB
  peak (`docs/data/build/2026-12-10-cargo-test-memory.tsv`). The target takes
  `CARGO_TEST_FLAGS` to narrow the run, e.g. `--lib` or
  `'--test cps_tests --test module_tests'`.
  The **bridge** build has the same rule one level up. `make bridge` is
  serialized on `.bridge.lock` (two sessions can share this checkout, and two
  `--release` builds at once is what the job cap cannot bound), and it runs
  cargo through `scripts/mem-guard`, which waits until `MemAvailable` is at
  least `BRIDGE_MIN_AVAIL_GIB` (12) and runs the build in a
  `systemd-run --user --scope` with `MemoryMax=BRIDGE_MEM_MAX_GIB` (18) and
  swap off — so an overrun kills the build's own cgroup, not the desktop.
  On the 14.9 GiB host measured 2026-12-12 that floor and cap do not fit:
  the 2026-12-12 bridge rebuild ran with `BRIDGE_MIN_AVAIL_GIB=4`,
  `BRIDGE_MEM_MAX_GIB=10` and `CARGO_JOBS=1` (one `rustc` at a time, about
  22 minutes), and `MemAvailable` stayed near 3.4 GiB at the link peak.
  On a small host, lower the three values together; do not raise the floor
  above MemTotal, because `mem-guard` then waits the full timeout and exits 3.
  Measured 2026-12-10 11:33: a `-j 4` bridge build beside a concurrent link and
  the gate's Lean runs ended in a *global* OOM (kernel
  `constraint=CONSTRAINT_NONE`, `task=rustc anon-rss:2891316kB`), not a scoped
  one; the guarded rebuild measured `MemoryMax=19327352832`, `MemoryCurrent`
  9.6 GiB at three minutes and finished in 6m48. A host without systemd (a CI
  container) runs the command unguarded, and `--wait 0`/`AVM_MEM_SCOPE=0` opt
  out of either half.
- **When `nix develop` itself will not build (measured 2026-11-13, aarch64).**
  This channel's `alt-ergo` fails inside its own build (`ocamlopt: I/O error:
  as --debug-prefix-map …` — no assembler reachable in that sandbox), and since
  `devShells.default` carries the prover, the whole shell is unbuildable and no
  `dune` command can run at all. `nix develop .#ocaml` is the same nixpkgs and the
  same OCaml/rust/python inputs without why3/alt-ergo/z3; it is enough for
  `make all` and `make test` (measured: 161 tests, 18 suites, 0 failures on a
  clean `_build` on 2026-11-13; re-measured 2026-11-20 as `284 tests` across
  `30 suites`; re-measured 2026-11-26 as `328 tests` across `34 suites` — the
  suites the distributed merge added, plus the goal-name stability test;
  re-measured 2026-12-12 as `444 tests` across `41 suites`, 0 failures, by
  running the 41 `_build/default/test/*.exe` binaries one at a time, each in
  a `MemoryMax` scope (34 suites at 4 GiB; the seven Liquid suites need 8 GiB;
  a parallel `make test` OOM-killed a test binary and the agent on this host
  at 23:04–23:10 on 2026-12-12). All
  `dune runtest --force` runs, all `OK`) and **not** enough for anything that
  must *prove* —
  `LiquidWhy3.prove` then takes its structured-skip path. Use `.#ocaml` to build,
  `default` to prove. Address the flake as `git+file://$PWD#ocaml`: a plain path
  makes nix copy the whole worktree (14 GB of `refi/target`) into the store
  before it starts. `dune` itself (3.23.1 with OCaml 5.5.2, measured 2026-11-22)
  exists only inside that shell — the host has none — so every `make` target
  that needs it is reached through the shell:

  ```bash
  nix develop "git+file://$PWD#ocaml" -c make all     # or test / bridge
  ```

  **Measured 2026-11-20 on an x86_64 host:** the default devShell builds here and
  carries why3 1.8.2, z3 4.16.0 and alt-ergo 2.6.3, so `liquid-golden` is not a
  gap in it — `scripts/w3-drift-controls liquid-golden` holds (258 s) and the
  gate prints `174 passed, 5 explained gap(s), 0 failed`
  (`docs/data/gate/2026-11-20-default-shell.log`), against `159 passed, 8
  explained gap(s)` under `.#ocaml`, which ships no prover by design.
  Re-measured 2026-12-12 on the same host: the case holds (849 s; the drifted
  gate reads `323 passed, 15 explained gap(s), 8 failed`, the eight reds being
  the checks the drifted golden turns red), recorded as
  `2026-12-12\td4372cfed\t1\t1\t849\t849\t1/1\t0\theld\tliquid-golden\t-` in
  `docs/data/w3/drift-timings.tsv`.

  `check-dune` (an order-only prerequisite of `$(BIN)` and `bridge`) refuses
  outside the shell and prints that command, because the alternative was a
  `dune: command not found` arriving after `make bridge` had already rebuilt
  cargo.

- **UL4b hardware build gate (`hardware-gate`, on by default).** `Compiler.ml`
  calls `gate_hardware_bounds` before it lowers a module, so a build that has no
  certificate does not happen. `lib/HardwareBoundsGate.ml` walks the monomorphic
  AST into a `PlacementPlan` (parameters, `let`s, destructured bindings and
  temporaries are one word each with half-open live intervals, plus the pass's
  own per-node arena — N10); `safestos/cranelift/src/hardware_gate.rs` hands it
  to `prob_kernel::buildgate::gate_build`, which derives the
  `E6002`/`E6003`/`E6009`/`E6010`/`E6029`/`E6033` obligations and consumes a
  DIMACS/LRAT certificate. A refusal is `E6009`/`E6029`/`E6034` on stderr with no
  source; `E6035` means the plan itself could not be read. `AUSTRAL_HW_MACHINE`
  and `AUSTRAL_HW_HOST` select the profiles (a JSON path or the JSON text;
  default is the kernel's shipped H100 + host SKUs) and `AUSTRAL_HW_CERT_DIR`
  writes `<module>.cnf`/`<module>.lrat` (`AUSTRAL_HW_CERT_DIR`, default a
  per-process directory under `$TMPDIR` — a shared `<module>.cnf` is a suite of
  parallel compilers truncating each other's proof).
  **The lane is the module's own (UL1).** `pragma Liquid_Profile(<lane>)` before
  `module body` declares the lowering lane (`emit` by default; also
  `standalone`, `sirk`, `pcnl`) — the module-level pragmas are kept on the
  concrete module body and arrive as `prepared_module.prepared_pragmas`, so the
  declaration travels with the module instead of with the shell that builds it.
  `AUSTRAL_HW_LANE` stays the fallback for an unannotated tree, and the
  module's own declaration wins when both are present. A module that names two
  different lanes is refused (`E6001`), and `test/hw_lane_pragma/` drives the
  real compiler for the declared/undeclared/precedence/conflict cases.
  The walk reports the step
  numbers of the loops it lowered as steps. The hops of that lane's path are
  **not** restated in OCaml: `hardware_gate.rs` appends
  `prob_kernel::buildgate::lane_seams`, which comes from
  `logos::austral_codegen::hardware::seam_paths`, so this side and the kernel's
  emitter cannot disagree. A lane with no step loop claims no seam; an unknown
  lane is refused (`E6001`) rather than silently dropping the claim. Exercised
  end to end: `AUSTRAL_HW_LANE=pcnl` refuses a module with a `for` loop on the
  H100 with `E6029 … npu_sram` and exit 255, while `sirk` admits it with the
  step loop's goals in the certificate.
  **The certificate is re-checked in process.** After admission
  `lib/LratBvCheck.ml` (an OCaml RUP checker with `prob_kernel::lrat`'s
  semantics: positive hints only, deletions honoured, the proof must end in the
  empty clause) reads the two files and re-derives the refutation; a pair that
  does not re-check refuses the build `E6034` and the `HW GATE:` line carries
  the checked counts. No external `lrat_check` is needed (the `unfer` example
  stays as the independent cross-check). `tests/hardware_gate.rs` covers
  admission, a capacity refusal, an unawaited seam, a bad plan, an unknown lane,
  the lane seams in and out, a lane without a step loop, and the written pair.

## Scripts & gates

Everything under `scripts/`; `python3` is not on `PATH` in a bare NixOS
shell, so the `nix-shell -p python3 --run …` wrapper is part of each command:

- `scripts/verify-invariants` — the repo's invariant gate (symbol census vs
  `SYMBOL_REGISTRY`, cross-repo sync, …). Runs in CI
  (`.github/workflows/build-and-test.yml`); a missing interpreter is reported
  as an explained gap, never as a false failure.
- `scripts/check-links` — relative markdown links resolve
  (CI: `.github/workflows/linkcheck.yml`).
- `scripts/capstd-probe` — rebuilds the `cap-std 3.4.6` staticlib probe in a
  scratch directory and asserts `avce-from-object`'s refusal (`aliases the same
  range function`, no `.avce` written), after requiring the `ld -r`-merged
  object to carry functions, TLS and writable/read-only allocatable sections.
  A trivial object must translate in the same run, so "refused" cannot mean
  "refuses everything"; `--selftest` requires an accepting stub and a
  wrong-message stub to fail the check. It also measures the object's libc/std
  surface (undefined symbols by seam, TLS/thread-local, GOT, writable bytes,
  `.init_array`) and requires every class non-zero — the numbers behind "a
  general libc/std sandbox would be needed" are re-derived, not quoted.
  `--online` builds against a live registry (the CI job needs it; the default
  stays `--offline` for a warm host) and the crate is pinned `=3.4.6`. Exit 0
  refused-with-control, 1 a claim failed, 3 a missing tool or an unresolvable
  `cap-std` (`[gap]`). Runs in CI (`.github/workflows/ci.yml`,
  job `capstd-probe`, with `--selftest --online`). This is the measurement
  behind the U26 cap-std limit, not a re-quote of the gitignored
  `target/capstd-probe`.
- `scripts/pkg-chain-report-check LOG_A LOG_B [--write DIR]` — the scheduled
  two-root chain job's assertions: the first log must be a build and the second
  a hydration at `work-a`/`work-b`, each stage's host and guest root must be its
  own stage directory, and every digest must equal the `PLAN_avm_pkg.md` §9.14
  pin. `--selftest` (run by `verify-invariants`) drifts a valid pair one field
  at a time and requires each refusal. `scripts/pkg-bootstrap-chain` also
  refuses a report whose run-level `work_root` is not the `--work` it passed.
- `scripts/avm-test-census [--status N] <log>` — the avm-pkg CI step's test
  census (one `::notice`/`::error` annotation per test binary, the last 20
  failure lines as `::error` annotations on failure — `Compiling`, `Running`,
  `Doc-tests`, `Finished` and `test result:` are dropped, because the census
  line already carries the result and GitHub shows ten annotations per step —
  and the "did not compile" line when no `test result:` appeared). `--status` is
  cargo's exit status, which the script
  exits with, so the step still fails on a red suite. A red run annotates the
  binaries that are not `ok` and then the tail, never the green lines first:
  the workspace has more test binaries than the ten annotation slots a step
  gets, and a run whose first ten lines were all `ok` (48484030081) named no
  failure at all. `selftest` exercises the
  green, red, red-in-a-workspace-of-twelve, compile-failure and usage paths,
  diffing each case's output
  against its block in `scripts/avm-test-census.golden` — levels, both titles
  and the message text byte for byte, not by substring — so the red path, the
  one the step is read through, has its own case. The avm-pkg job runs
  `selftest` before `cargo test` (`build-and-test.yml`), which is what keeps it
  from rotting. `make annotation-selftests` runs it and
  `scripts/avm-hot-bench-report`'s selftest locally (plain bash: no dune, no
  bridge). The green path fills the ten slots with per-binary lines, so the
  workspace total used to be the eleventh and unreadable; the avm-pkg step now
  writes the `expect` output to `$GITHUB_STEP_SUMMARY` and emits the total line
  as the step's **first** `::notice` (`title=avm-pkg test totals`), ahead of
  the census lines.
  The workspace total is written down three times — this step's own name
  (`(N passed / M ignored, measured DATE)`), the README banner and §3 of
  `PLAN_avm_pkg.md` — so `declared [ROOT]` compares them (exit 1, naming the
  site that moved) and `expect <log> [ROOT]` compares the same declarations
  with the log's census, including the plan's `(N of them)` binary count. The
  gate runs `declared`, which needs no cargo, so a half-edit is red before any
  run; the avm-pkg step runs `expect` on green, so the number in the step name
  cannot outlive a real run. Neither can know the total without a log, and the
  gate has none — it checks agreement, not measurement. Both modes have
  selftest cases over a fixture tree (agreeing, README drift, plan drift,
  matching log, stale log), and breaking the step-name comparison or the log
  comparison was mutation-tested to fail them.
- `scripts/avm-hot-bench-report [--status N] [--reference|--not-reference]
  <out>` — the avm-pkg job's hot-store smoke reporting half. It prints the
  report, then: nothing on success; the last three lines as `::error
  title=hot-bench::` and exit with the status on an enforced miss; the last
  three as `::warning title=hot-store latency (not enforced on this runner)::`
  plus the `[gap]` line, its number and exit 0 on a hosted runner. Enforcement
  defaults to `AVM_LATENCY_REFERENCE=1` (what the step reads); the flags exist
  for `selftest`, which pins pass, enforced, enforced-by-env, hosted and usage
  paths by diffing each against `scripts/avm-hot-bench-report.golden` byte for
  byte, the `[gap]` line and its number included.
- `scripts/nightly-record [--run ID] [--write]` — turns a nightly run's public
  `::notice` annotations (baseline verdict, per-case `gate:` clocks, section
  roll-up) into rows for `docs/data/w3/nightly-drift-clocks.tsv`, with no token:
  it reads `/check-runs/<job id>/annotations`. Without `--write` it prints the
  rows; a run before the notice publish (e.g. #9) exits 2 with that reason.
  GitHub keeps only a step's first ten notices (measured 2026-12-13), which a
  21-case sweep overflows, so `drift-controls` also publishes one aggregate
  `cases: <case>=<secs>s …` line *first*; the reader prefers it and falls back
  to the `[case] gate:` notices for older runs. `selftest` reads the notice awk
  out of `.github/workflows/nightly-gate.yml`, runs it over a sample
  `report_case` transcript, and feeds the lines through the reader; it pins
  that the aggregate is emitted first, that a case whose individual notice was
  capped is still carried exactly once, and its negative control restores a
  column-0 `gate:` selector and requires both the clocks and the aggregate to
  disappear, which is the 2026-12-13 defect it caught.
  The nightly `drift-controls` job runs it before the sweep, and
  `make annotation-selftests` runs it locally. `--pending` records every recent
  completed run the table has no row for (the catch-up path: a run whose
  watcher died with its sandbox is still appendable later), and `--dump PATH`
  writes the raw notices behind the rows. The nightly workflow's
  `record-clocks` job (`needs: [drift-controls, drift-serial]`, `always()`, 10
  min) runs the reader on GitHub's infrastructure after both halves and
  uploads the rows and raw notices as a 90-day artifact plus the job summary,
  so the evidence outlives any one machine; it does not commit —
  `nightly-record --pending --write` is the one-command owner catch-up.
  Run #11 (`49218288408`, 2026-12-14) exercised it end to end: the aggregate
  line carried all 21 clocks, the reader turned it into both rows, and the
  `record-clocks` job uploaded `nightly-clocks-49218288408-1` (148 B) while the
  parallel half's 408 KB log artifact stayed behind a 401. It also measured
  that the failure `::error` was not readable as an attribution: the ten-notice
  cap had already dropped the per-case notices, and the message truncates near
  4 KB, so the sweep's `w3-drift-controls: FAIL <case>` line — one of more than
  40 matches for "fail", since every case's `gate:` line contains "failed" —
  was cut before GitHub's cap and the red run named no case. Both halves now
  print a `---- case ----` block first (the sweep's FAIL lines, a read-only
  control's `[FAIL] scripts/… exited N`, a control's own `FAIL:`), and the
  sections under it are cut to 12/12/18 lines so the attribution survives both
  cuts.
- `scripts/ci-logs` — reads a GitHub Actions job's log through the REST API
  with `GH_TOKEN` (or `GITHUB_TOKEN`) from the environment, because the web log
  needs admin rights. No arguments: the latest run on the current branch, its
  job/step table, and the log of every failed job; `--list`, `--run <id>`,
  `--job <substr>`, `--branch`. The log endpoint's 302 is followed by hand so
  the token is never sent to the signed storage URL. A missing token is exit 2
  with the export line, never an unauthenticated fallback (60 requests/hour is
  how the 403 rate-limit wall appeared). The repo comes from `origin`.
  `python3` is not on the host PATH, so run it as
  `nix-shell -p python3 --run "scripts/ci-logs …"`.
- `scripts/ci-artifact [NAME]` — downloads a GitHub Actions artifact through
  the REST API and prints its files (`--dir` writes them instead), with
  `GH_TOKEN` (or `GITHUB_TOKEN`) from the environment; a missing token is exit
  2 with the export line, never an unauthenticated fallback. By default it
  looks in the newest run on the current branch (`--repo OWNER/NAME`,
  `--branch`, `--run <id>`, `--list`). `--all-runs` searches every run in the
  repository via `/repos/{repo}/actions/artifacts`, whose `name` filter is an
  exact match, and orders the response itself by `created_at` then `id` — the
  endpoint does not return it sorted (measured 2026-12-09: the second
  `capstd-probe` row was 43 s newer than the first, so taking the response
  order fetches the older artifact). `--branch` narrows that search on
  `workflow_run.head_branch`; `--run` together with `--all-runs` is a usage
  error (exit 2). An expired or missing artifact is exit 1 and says to re-run
  the job, since Actions keeps artifacts 90 days. `--selftest` pins the
  newest-first sort (including the `id` tie-break), the branch filter and the
  usage error with no token and no network, by driving `main` over a fixture
  shaped like the endpoint's unsorted answer; mutating any one of them turns it
  red.
- `scripts/au2mm0` — reflects an Austral kernel's obligations to integer
  polynomials and decides them twice (symbolic expansion + exact sampling),
  refusing `div`/`float` as a gap. `emit` writes
  `mm0/<stem>_certificate.{mm0,mm1}` over `docs/kernel_alg.mm0` and re-checks it
  with `mm0-rs` + `mm0-c` when they are installed; a false obligation is refused
  before any file is written.
- `scripts/mm0_ring.py` — the W2 prover behind `emit`: a proof-producing
  normalizer whose steps are ring-law applications from `docs/kernel_alg.mm0`
  and whose coefficient arithmetic is grounded as visible `cf_` facts. Its
  trust split is pinned in `BUDGETS` in `scripts/au2mm0`.
- `mm0/flux1d_certificate.{mm0,mm1}` — the first symbolic certificate (4
  obligations, `-- trust-split: structural=6 grounded=15 certificates=4`).
  Regenerated byte-identically by `verify-invariants`; its statements are
  approved in `mm0/approved/` (2026-11-20).
- `scripts/mm0-comparator` — approved MM0 statements, held out (approve /
  check / selftest). A generated statement is compared against
  `mm0/approved/<artifact>.stmts` plus a dependency-closure and theory hash;
  an artifact without an approval is reported as a `[gap]` by
  `verify-invariants`, never a silent pass.
- `scripts/stage-approvals` — stages the pending statement approvals under a
  scratch root (`--root`, default `$TMPDIR/australvm-approve-staging`) and prints
  the diff an owner would commit, without writing `mm0/approved/`: approval is an
  owner commit, so the diff *is* the decision and this only shows it. Takes a
  stem or `mm0/<stem>.mm0`; a name that is neither exits 64 before staging
  anything, because a comparator "refused" line is the message for a real stale
  artifact, not for a typo. Naming an artifact that is *already approved* is
  refused (exit 1) before anything is staged — the diff would be a re-approval
  and reads exactly like a first one — so re-approval is opt-in with
  `--reapprove`; the no-argument run never needs the flag, since it derives its
  artifacts from the approved root. An artifact whose staged copy is
  byte-identical to its approved copy is refused as "nothing to approve" (exit
  1) rather than printing an empty diff; `--approved-root` (default
  `mm0/approved`, read-only) names the copies to diff against. With no argument it stages every artifact in
  `artifacts_all=` that has **no** copy under `--approved-root`, so approval
  state is not listed here a second time: an approval is one edit — the
  artifact's `state` cell in the plan's §W3 table — and this script follows it.
  `verify-invariants` pins the 64, the named-approved refusal, the no-op
  refusal, the artifact list against §W3's rows, the staged set against §W3's
  pending rows, and the skip an approved copy produces, as `[pass] W3` lines.
- `scripts/clif2mm0` — emits/checks `mm0/clif.mm0`, the CLIF *shape* model
  (W9.2): `clif_dump` (a bridge binary) measures the instruction forms the CPS
  lowering really produces, and this generator writes one declaration per form
  with the arity in the argument list. It proves nothing (`-- proves: 0
  theorems`, pinned); a theorem there needs a proof in `mm0/clif.mm1`. The
  corpus it measures is `scripts/cps-corpus`, shared with `scripts/isa-census`
  so the opcode layer and the CLIF layer cannot measure different modules.
  Since 2026-11-14 the file also declares W9.3's step *vocabulary* — `sort St;`
  and `term clif_step (s: St) (o: op) (t: St): Prop;` — and states the
  obligation `clif_step s o t ⇒ isa_step (lower o) s t` with five pinned
  `-- cites:` digests and `-- certificate: [gap]`. It must contain no `axiom`
  and no `theorem`: `verify-invariants` fails if either appears, and also fails
  the `[gap]` line once `mm0/approved/isa.stmts` exists (the owner's approval
  is what turns a stated obligation into a cited one).
- `scripts/check-lean-typing-proof` — the emitter's byte-identity gate: FockPair
  in its three modes (expanded, shared, stopped) compared by size and sha256 with
  `scripts/lean-typing-proof.golden.tsv`, so "the artifacts do not move" is a
  check instead of a hand-run `cmp`. Needs the gitignored corpus under
  `mm0/exports/` and reports an explained gap without it. Re-record an intended
  byte change deliberately, in the same commit: `make check-typing-proof RECORD=1`.
- `scripts/check-todo-ledger` — code files (`*.rs`/`*.sh`/`*.py`/`*.toml`)
  carry no `TODO`/`FIXME`/`HACK`/`XXX` marker unless the file is listed in
  `docs/TODO_LEDGER.md` with a reviewed reason (the gate checks the listing;
  the reason is the review, and its closing line does not claim it); a ledger
  entry whose file no longer carries a marker is reported `[stale]` so it
  leaves with the work. Markdown
  historical status prose is out of scan scope by policy.
- `scripts/check-distributed-contracts` — the D00 structural checker for
  `docs/distributed/EXECUTION.md` (its baseline block) and
  `docs/distributed/contracts.tsv` (the boundary inventory): exact headers,
  unique ids, a known class/repo/status, and every referenced path and evidence
  file present — `U` paths resolve against `../unfer`. `--selftest` mutates each
  rule and requires the refusal. `verify-invariants` runs both, as two checks
  (`D00:`), and reports the sibling-repo absence as an explained gap rather than
  a red gate. A valid row says the record is well-formed; it never says the
  guarantee holds.
- `scripts/cps-fingerprint <cps>` — the bridge's own sha256 of the bytes
  (`austral_cps_fingerprint`); `--object <cps>` gives the digest of the
  cranelift-emitted code capture plus `arch=`. Not JIT symbols: no manifest
  grant applies. The object digest is host-native and defined for the first
  compilation in a fresh process, so `verify-invariants` only compares it on a
  matching arch and reports `[gap]` otherwise.
- `scripts/isa-census <module.cps>` — diffs the JIT decoder's own opcode count
  (`crate::isa::note`, `ISA_REGISTRY` in `safestos/cranelift/src/isa.rs`), the
  `-- op 0xNN` table in `mm0/isa.mm0`, and what the module actually read; exits
  1 on any uncovered or overstated opcode. `--corpus` compiles the example
  modules whose CPS path produces a function and censuses the union (one module
  only measures one kernel), and requires the opcodes left unexercised to be
  exactly its `UNREACHABLE_OPCODES` pin (an opcode named there is *not* read by
  this corpus, which is not the same as unreachable). It held no opcode from
  2026-11-14 and holds `div` since 2026-12-13 (905 reads at the first
  measurement, **1173 reads at the 2026-12-13 re-measurement**, where 23 of the
  24 declared opcodes are read and 0x0B `div` has a producer but no dividing
  module in this corpus): `sub`/`mul` come from
  `Compiler_cps.trapping_arith_op` turning the Pervasive
  `trappingSubtract`/`trappingMultiply` calls into 0x06/0x18 (the JIT keeps the
  trap-on-overflow contract via `emit_trapping_arith`), `add` comes from the
  same function turning `trappingAdd` into 0x05, and `match` is one 0x0A
  instead of a `CmpEq`+`If` chain. An opcode that stops being emitted without a
  reason written in the pin fails the census, so coverage cannot silently
  regress. `scripts/isa-hypotheses <isa.mm0>` refuses a
  `-- gap-hypothesis:` whose `-- cites:` sha256 pin is stale or missing, and
  classifies each one by content: `content-checked` only when every term/sort
  the hypothesis mentions is declared by a cited artifact. `bounds_from_layout`
  is not (no cited artifact has `in_bounds`/`typed`), so it reports `unchecked`
  and its count is pinned as `-- unchecked-citations: N` in `mm0/isa.mm0` — an
  unchecked citation can be declared, but not added or re-labelled silently.
  `ISA_REGISTRY` is the instruction-side twin of `SYMBOL_REGISTRY`.
- `scripts/isa-encdec [--write]` — regenerates the `encdec` table and its 24
  proofs plus the three `step_refines` proofs in `mm0/isa.mm0`, and derives
  `mm0/isa.mm1` (the MM0 proof file) from it. MM0 splits the two:
  `mm0-rs compile mm0/isa.mm1 <mmb>` (output is positional, not `-o`) then
  `mm0-c <mmb> < mm0/isa.mm0`. Editing `isa.mm0` by hand requires `--write`
  afterwards, or the gate reports the proof file stale. A `theorem` in the
  `.mm0` with no entry in the script's proof table is a hard error, never a
  silent `sorry`.
  - MM0 has no lambda in proof terms and proof-position arguments are
    *hypotheses*, not terms: `(req_trans run_add_def (req_symm ir_add_sem))`
    works, `(req_trans (run_add_def s dst a b) ...)` fails with "too many
    arguments" — term arguments are inferred from the goal.
  - A `.mm0` statement's premises (`$ A $ > $ B $`) become named binder
    hypotheses designed by the script (`h1`, `h2`, …) in the `.mm1`, which is
    how a proof stays a plain term instead of needing a lambda.
- The new arithmetic lowering is regression-tested in
  `safestos/cranelift/tests/cps_tests.rs`: `sub_opcode_computes_the_difference`
  and `mul_opcode_computes_the_product` check the value (operand order
  included), and `sub_opcode_traps_on_overflow` / `mul_opcode_traps_on_overflow`
  check the trap. The trap is `std::process::abort`, uncatchable in-process, so
  those two re-exec the test binary as a child (`--exact arith_trap_child_exit`,
  env `AVM_ARITH_TRAP`) and assert SIGABRT plus the `Overflow in
  trappingSubtract/Multiply (Int64)` message. Without `emit_trapping_arith`'s
  `brif` both would return a wrapped i64 and exit 0.
- `lib/Cps_codec.ml` is the OCaml opcode table; `CpsGen` writes every opcode
  through it, and `test/CpsCodecTest.ml` holds it to `mm0/isa.mm0`.
- `mm0/slot_layout.mm0`/`.mm1` — the `St`-level layout model `bounds_from_layout`
  cites: `in_bounds` is *defined* as membership in the slot list a state carries
  (`def in_bounds … = $ mem i (slots s) $`), and `in_bounds_alloc` proves
  allocation never drops a slot. `isa.mm0` repeats the same definition and
  `isa-hypotheses` refuses the two copies if they differ. The one unprovable
  premise left is about the compiler: that the layout pass lists every slot its
  code later dereferences.
- Memory instructions are emitted from source now: `MDeref` lowers to `Deref`
  (0x20) and `MAssign` on a pointer-like target lowers to `Store` (0x30). Before
  that, deref was a call to the `__deref` pseudo-function and a store through a
  reference was an assignment to a never-read `__assign_target` (silently
  dropped). `examples/memory-ops` is the runnable module that keeps both paths
  exercised, and it is in `isa-census --corpus` so they stay measured.
- `examples/kernel/TestKernel.aum` is the smallest module that calls the kernel
  (`uk_version`); `isa-census --corpus` includes it. The corpus compiles with
  `--target-type=c` (no host linker, so `uk_*` need not exist in the `.so`) and
  passes `--allow-all` to both the compiler and the census — the census measures
  bytes in a capture module and never executes them, so the grant question stays
  with `modhost`.
- Lean 4 is not on the host either; it comes from the flake's `lean` shell
  (`nix develop "git+file://$PWD#lean" -c …`): Lean 4.30.0, Lake 5.0.0 and a
  locally built `lean4export` (tag v4.30.0, NDJSON format 3.1.0). Keep lean's
  version and the exporter's tag equal — the pin is `lean` in `flake.nix`,
  which comes from the separate `nixpkgs-lean` input at Lean 4.30.0, not the
  channel's 4.35.0: the pinned Sail model does not compile under 4.35, whose
  compiler refuses `LeanRV64D.Defs.instruction` with "tag for constructor
  '…VIMCTYPE' is too big" (`LeanMaxCtorTag` is 243), and
  opencompl/sail-riscv-lean still targets `leanprover/lean4:v4.29.0`. Moving
  that input is what moves Lean, and the exporter's tag moves with it.
  `lean4export <Mod>`
  writes NDJSON to stdout (`LEAN_PATH=<dir> lean4export <Mod> > out.ndjson`);
  giving it a second positional argument panics, because argv after the module
  names is a *constant* list, not an output path.
- `scripts/rv64-model-mm0 [check]` — the W9.1 conversion, end to end, over two
  pinned models:
  - `$RISCV_MODEL` (`packages.riscv-lean`: opencompl/riscv-lean at `ccdfd676`,
    only its import-free `RISCV/Instructions.lean`) → `mm0/statements/
    riscv_instructions.{mm0,mm1,roots}` — 83 `RV64.*` declarations, 3 sorts /
    30 term-def / 94 ax-thm, `mm0-c` exit 0;
  - `$RISCV_MEMORY_MODEL` (`packages.sail-riscv-lean`: the repo's own
    `lake-manifest` lock, `Lean_RV64D` at `11d8fa2` + `lean-sail` at `0794631`,
    built to oleans by the derivation — ~28 min, cached in the store) →
    `mm0/statements/rv64_memory.{mm0,mm1,roots}` for
    `LeanRV64D.Functions.execute_LOAD`/`execute_STORE`, 3 sorts / 30 term-def /
    13 ax-thm, `mm0-c` exit 0. Unset and unbuildable → that stem is skipped and
    `deref`/`store` are reported NOT COVERED, never silently assumed.
  Both go through `lean` → `lean4export` → `lean2mm0-stmts emit --only` →
  `mm0-rs compile` → `mm0-c < .mm1`. The script then prints the `ISA_REGISTRY`
  diff: **15 opcodes map to a converted declaration, 8 are structural, 0 are
  uncovered**. The table is closed (an `isa.rs` opcode with no entry fails it),
  and "mapped" is checked against the artifact, so a missing declaration reads
  `NOT IN ARTIFACT`, not as covered.  `check` re-converts and diffs both stems.
  `make w9` runs this `check` together with `scripts/mem-refines` and asserts
  each one's acceptance line (`check: 2 stem(s) match`, `0 not covered`,
  `REFUTED as stated`), so a regressed converter or a lowering that grew the
  model's signature fails a command instead of reading as a `[gap]`.
  Runs under `nix develop "git+file://$PWD#lean"`: that shell carries lean,
  lean4export, `mm0`, python3 and **both** model paths (`$RISCV_MODEL`,
  `$RISCV_MEMORY_MODEL`) on purpose, so entering it may trigger the one-time
  28-minute Sail build. `.github/workflows/w9-isa-model.yml` runs `check`
  weekly, because a PR should not wait for that build.
-  `scripts/mem-refines` (see `make w9`) — refutes the tempting shortcut "the JIT's memory op
  lowers to the model's `execute_LOAD`/`execute_STORE`", for **both** opcodes.
  It reads the *committed* artifacts (`mm0/clif.mm0`'s `load__i64__r_i64`: 1
  operand, 1 result; `store__*`: 2 operands, 0 results) and the *pinned*
  `LeanRV64D/InstsEnd.lean` signatures (`execute_LOAD`: 5 arguments;
  `execute_STORE`: 4; both return `SailM ExecutionResult`, check `width ≤
  xlen_bytes` and can fault in `vmem_read`/`vmem_write`), so the verdict is
  measured instead of retyped. Exit 0 = refuted (the expected state), 1 = the
  shapes now agree (re-argue the correspondence), 2 = evidence missing.
  `verify-invariants` runs it and pins the refutation as `[pass]`.
- `scripts/mm0-comparator` — W3's held-out statements. Both modes take
  `--approved-root DIR`, and `approve --dry-run` prints what would be approved
  and writes nothing: the flow for an unapproved artifact is *approve into a
  scratch root, `check` against it, read the statements, then let the owner
  commit `mm0/approved/<artifact>.stmts`* (`distributed_trace` was approved on
  2026-12-30; no §W3 row is pending now). `isa`'s emitter is registered
  (`scripts/isa-encdec`), so its approval is anchored to a current artifact; the
  hand-written specifications have no emitter and the comparator says so.
- `mm0/store_projection.mm0` — the claims that *survive* that refutation, for
  both memory opcodes, stated and cited but not asserted: `aligned8 a ⇒
  in_linear_space a ⇒ store_projects s a v` and `… ⇒ load_projects s a` over
  uninterpreted state transformers (`jit_store_i64`/`isa_store_w8`,
  `jit_load_i64`/`isa_load_w8`), with `-- certificate: [gap]`, three pinned
  citations and **no** `axiom`/`theorem`. `mm0-c` accepting it means "the
  obligation is well-formed", never "it holds". It declares its own vocabulary
  (`-- theory: self-declared vocabulary`), which `verify-invariants` accepts in
  place of a `used=` coverage list; membership is still a W3 `[gap]` until the
  owner approves it. The file is named for the obligation it was created for
  and now covers load as well — the refutation leaving only a projection is the
  same argument for both.- `mm0/store_projection_toy.mm0` + `.mm1` — the projection *proved* on a toy
  model: a **three-cell** memory whose capacity is characterised by one axiom per
  case — a refresh (`at_put_held_other`, with `put_held`/`put_held_other`: a
  write to an address the memory already holds replaces that cell and leaves the
  other one; `at_put_held_keeps` + `at_put_held_no_new`: the *set* of held
  addresses is unchanged, which is how the toy proves "a refresh never evicts"
  without arithmetic — membership in both directions instead of a count), a free cell (`at_put_other`, guarded by `notfull m`: a write
  leaves other addresses alone), full and evicting (`at_drop`: four
  pairwise-distinct stores and the earliest address reads `unset` — four because
  a three-cell memory evicts on the fourth, so the depth is in the axiom), full and
  keeping (`at_keep_prev`: the oldest of the three survivors still reads its own
  value). Two guards are
  load-bearing: an *unconditional* preservation axiom would describe unbounded
  memory and contradict `at_drop`, and `put_held_other` needs `notfull` because a
  write to a fresh address in a full memory evicts the oldest cell. `notfull` is
  **not** closed under `put` — `put_init_notfull` and `put2_init_notfull` say only
  that the states after one and after two stores on `init` have a free cell, and
  the closure stops there because the third store fills the memory; an earlier
  closure axiom (`put_notfull`) was removed when the refresh case showed it cannot
  hold with `at_drop`, and `put2_init_notfull` is the counting step that keeps the
  third store's proof from needing arithmetic.
  Twenty cited axioms all told, `3 sorts, 18 term/def, 48 ax/thm`, no `sorry`.
  **Toy theorem count: 28**
  (keep the number on this line) — pinned: `verify-invariants` compares the
  number of `theorem`s in the `.mm0`, the number of `pub theorem`s proved in the
  `.mm1`, and this line and the matching one in the plan, so a new theorem with
  stale prose is a red gate. **Toy axiom count: 20** — pinned the same way, from
  the `axiom` declarations on both sides. **Toy shape: 3 sorts, 18 term/def, 48 ax/thm**
  (keep it on one line) — the figures `mm0-rs` prints, which is the authority
  here: `provable sort Prop` counts as a sort and a `grep '^sort '` would say 2.
  This is required at every site that quotes the shape, not just here: both
  documents' bullets and their backticked prose, plus the plan's transcript
  `[detail]`/`[pass]` lines — so a figure that grew (12 → 17 when the width-4
  definitions landed) cannot survive in one paragraph after another is fixed. Both
  sides are defined as the same write/read. The store-then-load-*elsewhere* pair
  (`toy_jit_store_load_other`, `toy_isa_store_load_other`) returns the value
  from before the store;  `toy_jit_two_cells_preserved` shows a store at `a` then
  a distinct `b` leave `a` readable (axioms composed through `veq_trans` with a
  `notfull` fact from `put_init_notfull`); `toy_jit_refresh_keeps_other_cell`
  shows a third store at `a` refreshing it in place while `b` stays readable,
  `toy_jit_refresh_keeps_held_cells`/`toy_jit_refresh_no_new_held` show `b` stays
  held and nothing new becomes held, and `toy_jit_repeated_refresh_never_evicts`
  shows two refreshes at `a` still leave `b`'s value readable.
  `toy_keep_store_invisible`/`toy_keep_refresh_misses_the_write` exist to show
  where the projection *fails*: `isa_store_w8_keep` is a second width-8 store
  with the other refresh order (first write wins), so on the same refresh trace
  it reads the value from before the refresh while the JIT side reads the new
  one. Both sides of every projection theorem are the same `put`, which is the
  assumption this pair makes visible.
  `toy_jit_refresh_visible`/`toy_isa_refresh_visible` close the same case from the
  other side — the *refreshed* address reads the new value back — and carry **no
  `vne` guard**, which is the asymmetry worth knowing: what a write returns at its
  own address does not depend on the rest of the memory, whether the other cell
  survives does. A second width
  (`jit_store_i32`/`isa_store_w4`, `jit_load_i32`/`isa_load_w4`, with an
  uninterpreted `narrow4` carrying only idempotence and congruence) proves the
  same shape at width 4, plus `toy_width4_load_after_wide_store` and
  `toy_width4_store_load_roundtrip` — there the narrowing is in the *proof*,
  since the width-4 loads narrow on the way out and `veq` alone cannot push
  through a function without `narrow4_cong`;
  `toy_jit_third_store_kept` reads the first of three stores back (the counting
  step `put2_init_notfull` exists for); `toy_jit_fourth_store_drops_oldest` and
  `toy_jit_fifth_store_drops_next` fire the *same* `at_drop` axiom on a fresh and
  then a one-store memory — it is stated for an arbitrary `m` so it fires at any
  depth, which is what makes the fifth store a theorem rather than a new
  assumption; and `toy_jit_recent_cells_readable` says what the fourth store kept
  (`at_keep_prev`, reading the oldest of the three survivors).
  Dropping `vne a b` or `notfull m` makes the different-address theorems
  unprovable, so both side conditions are load-bearing. The axioms are
  consistent by a witness that `scripts/toy-witness` **executes** (memory = a
  list of at most three `(address, value)` pairs, `put` = cons on the list with
  that address's pair removed and the result truncated to three, `get` = first
  match else `unset`, `held` = the address is one of the pairs, `notfull` =
  fewer than three): every axiom is checked over all memories of at most three
  cells on a four-atom domain (four, because `at_drop` needs four distinct
  addresses and a smaller domain would make it vacuous), and the six rejected
  candidates — `put_notfull`, the unguarded
  `at_put_other`/`put_held_other`, `at_drop_at_two_cells`,
  `keep_store_visible`, and
  `narrow4_is_identity` — must each *fail*
  there with a counterexample, so the guards (and the width-4 narrowing) are
  checked rather than assumed. Its `[hold]` rows are exhaustive over that finite
  domain — a check of the model's code, not a proof over arbitrary `Val`; its
  `[reject]` rows are domain-free, because a counterexample memory embeds in any
  atom type with at least that many atoms and a `[model]` row checks that the
  operations commute with the injective renaming the embedding uses. It is
  `[gap]`, never a pass, where `rustc` is absent. The same axiom set is
  *proved* a second time, in `mm0/toy_witness/ToyWitness.lean`: each axiom is a
  theorem about an arbitrary atom type with decidable equality (no finite
  enumeration, no atom-level threshold — `narrow4`'s two are at `Fin n` for
  every `n ≥ 2`), with the capacity-3 carrier in the model's type, and the
  proofs structural on the list that models a memory. The six rejected
  candidates are theorems about their negations, exhibited at `Fin 4` (a
  refutation needs one domain), and a degenerate `veq := ⊤` model is noted as a
  consistency trap (content comes from the instance proofs).
  It proves the toy's **28 theorems** as well as its 20 axioms, each as a chain of
  axiom instances (a missing axiom would leave the theorem that needs it open),
  and `verify-invariants` runs `lean` on it in the `lean` shell and requires the
  printed axiom, theorem and rejected-candidate lists to agree with the `.mm0`
  and the Rust witness. It also mutates five model definitions (`take 3`,
  `drop`, `notfull`, `narrow4`, `keep`) and requires elaboration to fail, since a
  proof's own failure mode is a definition it no longer depends on, audits
  `#print axioms` for all 48 declarations (nothing outside
  `propext`/`Classical.choice`/`Quot.sound`), and scans the comment-stripped code
  for `sorry`/`admit`/`native_decide`/`ofReduceBool` — the audit cannot see a
  `sorry` in a declaration it does not name. It proves the shape and says so in its header; it does not connect Cranelift or Sail to `put`/`get`,
  and `verify-invariants` pins that it cites the *current* `store_projection.mm0`
  and uses the same four transformer names, so a proof cannot drift onto a
  neighbouring (easier) statement — and that pin has its own control: the gate
  re-runs the digest comparison against a copy of the claim with `store_projects`
  renamed and requires it to report the pin stale, so a comparison that could not
  fail is a red gate rather than a green one; and it checks that the witness holds exactly
  the axioms the artifact declares, so a new axiom cannot slip past the model.
  It also mutation-tests the file thirteen ways,
  one per substantive axiom: rewriting `at_put`'s conclusion to "read
  unchanged", `at_put_other`'s preserved value to `unset`, `veq_trans`'s
  conclusion to reflexive, `at_drop`'s `unset` to the written value,
  `at_keep_prev`'s `vy` to `vx`, `at_put_held_other`'s preserved value to
  `unset`, `put_held`'s held *address* to the held *value*,
  `put_init_notfull`'s one-store state to `init`,
  `put2_init_notfull`'s two-store state to `init`, `at_put_held_keeps`'s kept
  address to the written one, `at_put_held_no_new`'s `held m y` to
  `held init y`, `narrow4_cong`'s conclusion and `narrow4_idem`'s inner
  `narrow4` must make `mm0-rs` refuse at
  `toy_jit_store_visible`, `toy_jit_store_load_other`,
  `toy_jit_two_cells_preserved`, `toy_jit_fourth_store_drops_oldest`,
  `toy_jit_recent_cells_readable`, `toy_jit_refresh_keeps_other_cell` (twice),
  `toy_jit_two_cells_preserved`, `toy_jit_third_store_kept`,
  `toy_jit_refresh_keeps_held_cells`, `toy_jit_refresh_no_new_held`,
  `toy_width4_load_after_wide_store` and `toy_width4_store_load_roundtrip`
  respectively — a proof that survived its own
  axiom being falsified would be deriving the claim from something else, and is
  reported as a failure. A mutation that fails to apply is a failure too. The
  control was itself tested by making the mutations no-ops (patterns that match
  nothing, patterns that change nothing, patterns that break the file
  elsewhere): each scratch run reports `1 failed`, exit 1.
- `scripts/l11a-ordering-drift-control` — the L11a negative control: it inserts
  `dump m;` above the index-closure audit in a scratch copy of
  `lib/liquid/LiquidCheck.ml` and requires the gate (reading that copy through
  `AUSTRALVM_LIQUID_CHECK`) to exit 1 with exactly `[FAIL] L11a: the liquid pass
  runs the index-closure audit before emitting`. Every one of the three
  substance pins is required **by name in both directions**: the unmutated copy
  must print all three `[pass]` lines and no `[FAIL]` line, and the mutated copy
  must print `[FAIL]` *and not* `[pass]` for the ordering pin, `[pass]` *and
  not* `[FAIL]` for the other two, with the counts over those three pins at
  three passes / zero failures and two passes / one failure. The counts are over
  the three pins, not `[pass] L11a:` lines, because the gate also prints two
  `L11a:` wiring pins about this control. Asserting only the expected verdict
  would let a pin print both lines and still pass, so the opposite line is
  refused; a copy of the control that appends a `[pass]` ordering line inside
  `run_gate` (making the mutated run print both) exits 1 with `'the liquid pass
  runs the index-closure audit before emitting' also printed '[pass] L11a: …'`,
  which is what makes the both-directions half load-bearing rather than
  decorative. Writing it exposed a
  weak pin, which now compares against the *first* `dump m;`. The gate pins this
  control's wiring (`L11a: the ordering pin has a negative control`, `… moves the
  copy through the gate's own hook`) because the gate cannot run the control —
  the control runs the gate.
- `scripts/l11b-conversion-drift-control` — the L11b negative control: it
  rewrites `LiquidIndex.ml`'s single `convert` decision line twice in place
  (restored by a trap, re-hashed, suite re-run) and requires the real suite to
  fail in opposite directions — `if true then Convertible` trips the four
  refusal cases while the acceptances still pass, `if false then Convertible`
  trips the four acceptance cases while the refusals still pass. Each of the
  eight is required **by name in both directions**: the four of the affected kind
  must print their `FAIL` line and the other four their `ok` line (the suite
  spells the two verdicts differently — `FAIL m + n must not convert to n + m`
  against `ok   m + n is not convertible to n + m` — so both names are listed),
  and the run must report exactly four failures. Requiring only the failures
  would let a mutation that also broke a case it should leave alone pass; the
  swapped-expectation copy of this control (expecting the permissive run's
  acceptances to `FAIL`) exits 1 naming all four, so the per-case assertion is
  load-bearing. It mutates in
  place because `LiquidTypes` needs `Stages` from `austral_core`, so a separate
  link of the module is not possible; the restore is asserted, not assumed. It
  needs `dune`, so run it under `nix develop "git+file://$PWD#ocaml"`. Its own
  control: making both mutations no-ops reports `the mutation did not apply`
  and exits 1. The gate pins its wiring too (`L11b: the conversion pin has a
  negative control`, `… mutates the rule LiquidIndex declares`, `… re-checks the
  tree after restoring`), and the anchor pin is the load-bearing one: rename the
  rule in `LiquidIndex.ml` without updating the control and the control exits
  early on its own "expected exactly one conversion rule" check, which nothing
  on the default path would run — the gate now says so instead.
- `scripts/tree-law-drift-control` — the L12.3 two-slot gate's negative
  control. The accepted binary-tree fixture must compile and print the
  `Node` index `1+(left+right)`, the measure `1+(size(left) + size(right))`,
  both `IH:left`/`IH:right` and the cited `logos_index_shift` rule; a scratch
  measure that skips `right` must be refused by its two-slot message, and a
  scratched law (`n + 1 = 1 + n + 1`, false at `Leaf`) must be refused by
  name. It compiles at `--target-type=tc`, so it needs `./austral` and the
  bridge but not `dune`; `make drift-controls` runs it in the read-only half.
- `scripts/egison-gen-drift-control` — the Egison generator check's negative
  control. It copies `scripts/egison-gen` and `stdlib/egison/rules/` into a
  scratch tree, drifts `sexy_prime`'s value offset (`#(p + 6)` → `#(p + 8)`, a
  legal rule on the stride-2 series four cells apart), and runs the whole gate
  with `AUSTRALVM_EGISON_GEN` pointing at the copy — the generator resolves its
  rule tree from its own location, so the copy checks the copy's modules and the
  real tree is never edited. It requires the copy to reproduce its own tree
  first, the drifted copy to name both `SexyPrime` modules stale, and the gate
  to exit 1 with `[FAIL] Egison: the committed rule modules match
  scripts/egison-gen`, no `[pass]` line for it, and the untouched conformance
  check still green. Read-only, one full gate run; in `READ_ONLY_CONTROLS`
  (`make drift-controls`).
- `scripts/egison-conformance-drift-control` — the same negative control for
  the conformance oracle. It copies `scripts/egison-conformance`, symlinks the
  real `stdlib/`, `examples/`, `austral` and `PLAN_egison.md` beside the copy
  (the oracle resolves its tree from its own location, so the modules, compiler
  and plan stay exactly what the committed check measures), drifts one expected
  checksum — `adj_first`'s single `(1, 3)` pair folds to 34 and the copy expects
  35 — and runs the gate with `AUSTRALVM_EGISON_CONFORMANCE` pointing at it. It
  requires the unperturbed copy to accept first, the drifted copy to fail
  `AdjacentRunner.adj_first: expected 35, got 34`, and the gate to exit 1 with
  `[FAIL] Egison: the conformance oracle agrees with the JIT`, no `[pass]` for
  it, and the untouched generator check still green. Read-only, one pristine
  conformance run plus one full gate run; in `READ_ONLY_CONTROLS`
  (`make drift-controls`).
- `scripts/bendtt-crosscheck` — L14.1's corpus and kernel pin. It validates
  `test-programs/bendtt/corpus.tsv` (the card's seven cases plus the four
  L14.2 boundary cases — branch duplication allowed/refused and packs with a
  closure, accepted/refused — their `accepted`/`refused` and `ghost`/`live`
  verdicts, every source written), holds `KERNEL.md`'s Bend revision +
  `bend2/bendtt.lean` sha256 + Lean version to format, compares `--kernel` to
  the pin, and runs `bend <src> --verdict` for each written row when `bend`
  is on `PATH`, recording measured rows in `test-programs/bendtt/verdicts.tsv`
  on `--record`. `verdicts.tsv` records all eleven (2026-12-03, Bend 2.0.40,
  pinned kernel sha256, Lean 4.34.0), every `expected` cell matched. A record
  is held to the pin and the corpus: a written row it omits is a `[gap]`
  naming that row, and a contradictory verdict, an unknown row or a different
  `kernel_sha256` is exit 1. Without the tool it validates the record and
  prints one re-check `[gap]` (also a GitHub warning annotation) with exit 0 —
  a verdict this tree cannot re-check is never reported as a pass.
  `--selftest` (19 checks) flips a verdict, an unknown status, a missing
  source, an unpinned kernel and a stale record, and requires each refusal.
  `--tamper-control` copies the corpus, flips one written row's `expected`
  cell and re-runs the real CLI with `--corpus`, requiring exit 1 that names
  the row; `--corpus DIR` reads sources, manifest, pin and record from a
  scratch copy. `.github/workflows/bendtt-crosscheck.yml` runs the selftest
  and the control, then checks out `bendlang/bend` at the pin, holds
  `bend2/bendtt.lean` to the sha256, installs Lean v4.34.0 and Bun, caches
  `~/.elan`, `~/.bun` and safe.ts's kernel cache `~/.bend/bendtt` under keys
  naming the tool versions and kernel digest (the install step reports cached
  vs installed and its wall time), and re-checks every row through
  `bend <src> --verdict`; on that runner a `[gap]` is a failed job, because
  the pinned kernel is present. Its last step runs `--record` into
  `$RUNNER_TEMP` (recording is an owner commit, so the job never writes into
  the checkout) and prints the exact table in the job summary with the rows
  the committed `verdicts.tsv` lacks named, so the pinned-kernel runner
  produces a verdict for a written-but-unrecorded row instead of leaving the
  corpus author's expectation in its place. Since 2026-12-03 the corpus has 14 rows:
  L14.3 added `identity-self-instantiated` (the guide's `idid`, instantiated
  at its own quantified type), `negative-r-consumer` (the family's field used
  once) and `negative-r-paradox` (the guide's Curry `app`, refused). Their
  sources are the guide's measured definitions; this checkout has no `bend`,
  so the record still holds 11 rows and the checker names the three as
  `[gap]`s until `--record` runs with the pinned kernel.
- `scripts/live-erased-check` — L14.2's executable live/erased model
  (`docs/LIVE_ERASED.md`): quantities `0`/`1`/`+`, a closure's captures
  consumed when it is built, packs transparent to the field's quantity, match
  arms joined rather than added, a proof match as a dead region, and
  structural descent on live self-calls (`Nat`, `fix`, `nmatch`; nested
  matches descend by transitivity, an erased self-call needs no descent).
  Thirty-six built-in cases accept and refuse the shapes the BendTT corpus
  records (branch duplication, packs with a closure, capture, erased reuse, a
  live escape, descent, foreign admission), each refusal by its named rule,
  plus L14.3's three changes behind a declaration: the impredicative `∀` with
  self-instantiation (`impredicative-*`; outside the declared scope it is
  `impredicative-outside-scope`), `Type : Type` for that scope with a
  deterministic conversion budget (`universe-*`, `conversion-*`), and the
  negative family `R` whose `R → Empty` field is consumed once
  (`negative-r-*`, `empty-live-witness`). The declarative rules are
  `docs/LIVE_ERASED.md`.
  A foreign or legacy call needs a separately admitted declaration
  (`Ξ(f) = (q, A, B)`); no declaration is `foreign-unmodelled`, and an affine
  value may not enter a declared `+` parameter (`foreign-copy-admission`).
  Eight falsification controls: a permissive `close` must flip exactly the
  five affine-copy refusals, a permissive descent exactly the two descent
  refusals, a granted impredicative scope exactly the outside-scope refusal
  (not the universe rule), a granted `Type : Type` exactly the
  stratification refusal, a removed conversion budget both conversions, a
  counted dead use must break the runtime-erasure invariant (an erased binder
  contributes zero usage; `test/LiquidErasureTest.ml` measures the compiler
  side separately), and a permissive foreign admission must flip exactly the
  copy-admission refusal while an unmodelled call stays refused.
  The wrong-erasure control (`erase_with`) is the lowering the erasure rule
  owes, measured over every case: a type binder (`tlam`), a type argument
  (`tapp`) and a proof-typed `lam`/`let` must all be gone from the lowered
  term, so its runtime binder count equals the source's non-`0` binders and
  no `tyarg` reaches live code. Keeping only the dead argument's *binding*
  trips the first measure and keeping only its *value* trips the second, each
  independently, on `erased-argument-applied` (one dead binder, one live one);
  a term with no dead binder is the control for the control and the two wrong
  lowerings agree with the correct one there.
  Each control restores the rule and requires the original verdicts again. It
  also states the relation to
  `LinearityCheck`'s exact-consumption permission as a verdict table: the
  model accepts every case exact consumption accepts and diverges in exactly
  `branch-one-sided-use` and `live-drop`, and the reverse direction fails
  the gate. Plain `python3`; `make test-drift` depends on it (`make live-erased`
  alone; `make test` is the suite alone, which is minutes). Agreement with the small positive L12 corpus was measured
  2026-12-03 (LiquidDependent/Family/IndexTypes/Erasure/Descent suites, 51
  tests, all OK against the built binary) and is a correspondence of the
  exercised shapes, not a proof that both implement one rule.
- `scripts/check-live-erased-lean` — L14.4: runs
  `mm0/live_erased/Boundary.lean`, the Lean mechanization of the model's
  *usage* core (`uses`, `accepts`, `erase`) and of the typed core's
  operational half (`namespace Typed`: `Ty`/`Tm`, `Has`, `Value`, `Step`, the
  `ren`/`lift` + `substAt` substitution with `subst_has`, and
  `progress`/`preservation` over De Bruijn terms). It pins twenty-three
  theorems by name, requires `#print axioms` to hold each to Lean's standard
  axioms, and its `--selftest` requires a dropped audit line and an injected
  `sorry` to be refused. The usage half's findings are `curry_refused` /
  `curry_copies_the_field`, `capture_refused`, `id_at_own_type_accepted`, and
  `erase_preserves_live_uses` / `erase_preserves_acceptance`; the typed half's
  are `get_append_left`/`get_append_right`, `ren_has`, `has_append_shift`,
  `subst_has`, `value_of_fn_type`, `progress`, `preservation` and the identity
  instances `id_has`/`id_applied_has`/`id_progress`/`id_preservation`. The two
  halves are **not** composed: `Has` carries no quantity, so nothing yet says
  an accepted term is typable; termination, the remaining consistency
  statement and the parser/foreign/CPS boundaries are also **not** mechanized
  and are listed as trusted imports in `docs/LIVE_ERASED.md`. Uses `lean` from
  PATH or `nix build .#lean`; absent both it is a `[gap]`, never a pass. `make
  live-erased` runs it after the Python model.
- `scripts/w3-emitter-drift-control` — the §W3 negative control that goes through
  the gate itself: it rewrites `isa`'s emitter cell in a copy of the plan to name
  a command `EMITTERS` does not hold for that row and requires
  `verify-invariants` (via `AUSTRALVM_PLAN`) to exit 1 with `[FAIL] W3: every §W3
  emitter cell names a real command`, the row named in the detail, and every §W3
  line that does not read that row still passing. One full gate run.
- `scripts/w93-composition-drift-control` — the same negative control for the
  §W9.3 composition table: it rewrites `store_projection_toy`'s `20 axioms` cell
  to `21` in a copy of the plan (the `70` stmts cell untouched, so only the
  composition column can fire) and requires the gate to exit 1 with
  `[FAIL] W9.3: the composition table's counts match the files it records`, the
  detail `store_projection_toy(says 21 axioms, staging 20)`, and the closure,
  approval-control and §W3 lines unchanged. One full gate run. The gate also
  re-reads the four cells and requires a literal comparison for every counted
  word they name (`… every field word a composition cell names has a literal
  comparison (8 word(s))`), so a field added to a cell cannot go uncounted.
- `scripts/w93-closure-drift-control` — the §W9.3 negative control for the
  `closure-sha256` column, which the count drift cannot exercise: it flips the
  first hex digit of `store_projection_toy`'s digest cell in a copy of the plan
  (every count cell untouched) and requires the gate to exit 1 with `[FAIL]
  W9.3: the composition table's closure digests match the files it records`, the
  detail `store_projection_toy(says '<row12>…', staging '<real12>…')`, the counts
  line and the approval control still passing. One full gate run.
- `scripts/w93-certification-drift-control` — the §W9.3 control for the
  refinement's certificate line: it copies `mm0/clif.mm0`, perturbs that one
  line, and runs the gate with `AUSTRALVM_CLIF` at the copy, requiring exit 1
  with `[FAIL] W9.3: certification state matches mm0/approved/` plus the
  `clif_step` vocabulary, pinned citations and §W3 lines unchanged. The
  perturbation follows the tree, because which direction is the trap depends on
  the owner's decision: with no `mm0/approved/isa.stmts` the copy claims the
  approval (required detail `no isa approval, yet clif.mm0 does not say [gap]`),
  and once the approval exists the copy drops the citation it must carry
  (required detail `isa.stmts exists — clif.mm0 must cite it, not a gap`). One
  full gate run either way.
- `scripts/w3-approval-state-drift-control` — the §W3 control for the state
  cell: it rewrites `isa`'s cell in a copy of the plan to `` `[pass]`, approved in
  `mm0/approved/` `` with no `mm0/approved/isa.stmts` behind it, and requires
  `verify-invariants` (via `AUSTRALVM_PLAN`) to exit 1 with `[FAIL] W3: the
  plan's §W3 stmts column matches what each artifact holds`, the detail
  `isa(says approved, but …/isa.stmts does not exist)`, exactly the three other
  lines that read the same cell red (digest column, approved-row emitter check,
  staging count) and nothing else, and the shape check plus the emitter column
  still green. One full gate run.
- `scripts/w3-drift-controls` — one case for each of the thirteen checks the
  census classified `copy`, plus the certification run with an approval present
  (`<case>`, `--list`, `all`, `-j N`); 22 cases: Phase D's two
  trust splits and its four coverage/vocabulary claims, the W8 hypothesis pin,
  the `clif_step` vocabulary and pinned citations, the witness's axiom table, the
  memsafe edge census, the Liquid golden, the refinement's certificate with an
  approval present, the three LFI pins (`lfi-tier-refusal`, `l10-mount-order`,
  `l12-admission-order`), the rename-staging scan (`bridge-stage-truncation`),
  `comparator-gap` (the W3 branch that reads the comparator's answer: the
  per-artifact check is pointed at a scratch model missing `pairing/gen_mm0.py`,
  so generation is `[gap]` with exit 0, and the run must print the `[gap]` and
  none of the `[pass] W3: <artifact> matches …` a fix-less gate printed), and
  `mm0-toolchain-gap` (the gate's "absent tool is a gap"
  branch: `mm0-rs`/`mm0-c` are taken out of `PATH` and the four W9.3 measures
  must read `[gap]` with the run still exiting 0 — otherwise every control above
  that needs a green baseline is unrunnable on a host without them; added in
  `4c7fce429`, dropped from `CASES` by a later edit, and restored on 2026-12-12 so
  `--list` and this paragraph agree), `why3-prover-gap` (the same absent-tool
  branch for Why3's prover: `alt-ergo` is taken out of `PATH` through a shim
  that keeps its sibling entries, and the four checks that need it — the
  extraction pins, the A1 band, the LFI CPS gate proof and the Liquid golden
  parse check — must read `[gap]` with the run still exiting 0), and
  `pinned-export-gap` (the
  mirror case: the certificate's recorded `-- Kernel export` digest is zeroed in
  a scratch `mm0/` copy, so the four checks that read the sibling `unfer`
  fixture must become `[gap]` with the run still exiting 0 and the digest it
  found named; a fixture that matches its pin with a drifted emitter must still
  fail, which is every other Phase D case). Each builds
  a scratch copy, drifts one claim in it, runs the
  whole gate with the read-only override that points at the copy
  (`AUSTRALVM_MM0_DIR`, `AUSTRALVM_LIQUID_GOLDEN`, `AUSTRALVM_W3_ART_ROOT`, or
  the existing `AUSTRALVM_CLIF` / `AUSTRALVM_APPROVED_ROOT`), and requires the
  verdict the drift belongs to: exit 1 with the expected `[FAIL]` line — or,
  for `comparator-gap`, the `[gap]` line and the absence of the `[pass]` a
  gate that only reads the comparator's exit code printed — plus at least one
  `[pass]` line the drift does not
  touch, because an expected failure alone is also what a run that broke
  wholesale prints. Since 2026-11-19 every case carries that second half; the
  nine that did not (`phase-d-theory-coverage`, `phase-d-imported-theory`,
  `phase-d-self-vocabulary`, `phase-d-measured-coverage`, `isa-hypothesis-pin`,
  `witness-axiom`, `memsafe-edge`, `cert-approved`, `w3-approved-row`) assert
  `Phase D: gap_certificate pins its trust split (9 structural / 0 grounded)`
  and `W3: every §W3 state cell …`, which read neither the drifted file nor the
  scratch approval root. One full gate run per case; logs kept under
  `$W3_DRIFT_LOGS`. A case is one gate run and nothing shorter, so the only
  speed-up is `-j N`: cases are independent (own scratch tree, own `TMPDIR`, the
  repository only read), and measured 2026-11-18 the then-14 cases take 62m43s
  at `-j 1` and 44m9s at `-j 2` — 18m34s (30%) off, 1.42x and not the 2x the two
  cores suggest, because a gate run does not itself parallelise. With 21 cases
  and the current gate the same sweep took 167m45s at `-j 2` (the
  `2026-12-12\t543ab940f` row), so treat the old figure as the historical
  speed-up measurement, not an estimate. (`mm0-toolchain-gap`
  joined as the 15th; the row the tree holds for it is
  `2026-11-21\t4c7fce42\t12\t15\t452\t30\t14/15\theld` — 15 requested in 452s at
  `-j 12`, 14 held and `liquid-golden` a `[gap]` for the absent why3. An earlier
  unrecorded pass took 18m49s for the same 15. Re-measured after the 2026-12-12
  restoration: `2026-12-12\ta79a0b7ab\t1\t1\t746\t746\t1/1\t0\theld`, the gate
  reading 276 passed / 48 explained gap(s) / 0 failed against 308 / 20 / 0 with
  the toolchain present.) The whole 21-case sweep at `-j 1` was run on
  2026-12-13 in the default devShell: 16306 s, 776 s per case, 19/21 held, and
  the two reds (`pinned-export-gap`, `mm0-toolchain-gap`) failed for one
  reason — the D21 block wrote a detected `WHY3CONFIG` only when **z3** was
  missing, so a home config holding z3 but not alt-ergo left every
  `why3 prove -P alt-ergo` reading `No prover ... corresponds`. The block now
  writes the detected config when either prover is absent and exports it only
  when both are listed; `check-why3-extraction-pins` and `check-why3-a1-range`
  do the same (a scratch `WHY3CONFIG` + `why3 config detect`, never the
  caller's file, as `scripts/gpu-obligations` already did). Both cases then
  hold (770 s, 758 s) and the rows are in `docs/data/w3/drift-timings.tsv`. The
  whole 21-case sweep was then run once more in one command at `-j 1` in the
  default devShell (2026-12-13, `09a4f16b3`): `21 case(s) held in 293m35s`,
  838 s per case, recorded as
  `2026-12-13\t09a4f16b3\t1\t21\t17615\t838\t21/21\t0\theld`, and its four
  slowest sections are all the W2/W5/W6 certificate probe (~400 s each). A
  case this shell
  cannot exercise is counted apart from `held` in the recorded row, so the row
  cannot claim a hold for a case that did not run. The last
  `copy` row, `W3: $_stem matches its approved statements`, is
  `w3-approved-row`: it copies the whole approved root into scratch and weakens
  one approved axiom there, so the check runs without the tree holding any new
  approval. Each run appends its own wall clock to
  `$W3_DRIFT_LOGS/timings.tsv` (and to `$W3_DRIFT_RECORD` when set); the rows
  kept in the tree are `docs/data/w3/drift-timings.tsv`, which the plan quotes
  instead of a retyped number. Its columns are `date rev jobs requested wall_s
  per_case_s held gap outcome cases died`: `held` reads `held/requested` and does
  not count a case the shell could not exercise, `gap` is that count, `cases`
  names what was asked for (`all` or the case name), and `died` names (comma
  separated) the cases that ended before their gate wrote a byte — empty report
  and empty status, so no transcript to attribute a red row to. `-` there means
  no such case, `?` a row recorded before the column existed. `cases` is what
  ties a row to
  `$W3_DRIFT_LOGS/runs/<id>/<case>/` — one directory per invocation, one per case
  inside it, holding that case's `01-g.log` and `report.txt`. The old
  `$W3_DRIFT_LOGS/<case>.log` was overwritten by the case's next run, so a red
  row could not be read back; nothing writes that path now. Retention is bounded
  (`W3_DRIFT_KEEP`, default 20 run directories, newest kept; `0` disables
  pruning), and a run's summary prints, per case, the log files under its own
  `runs/<id>/<case>/`, so a red case in a `make test-drift` transcript names its
  transcript. `liquid-golden` is the one case conditional on
  the shell: the gate guards that check on `command -v why3` and reports it as
  an explained `[gap]` when the prover is absent, so the drifted copy has no
  `[FAIL]` to produce. The case then prints `[gap] liquid-golden: why3 not on
  PATH …` and the summary reads `20 case(s) held, 1 not covered in this shell`
  — never a silent pass, which is what lets `make test-drift` run past
  `drift-controls` under `nix develop .#ocaml` (where the `default` shell that
  carries why3 does not build).
  `make drift-controls` runs it at `DRIFT_JOBS` (default `nproc`) plus the
  twelve read-only scripts listed in `READ_ONLY_CONTROLS` — the four §W3/§W9.3
  cell controls, `w5-arch-gap-control`, `w3-approval-state-drift-control`, the
  two L11 controls (`l11a-ordering`, `l11b-conversion`),
  `tree-law-drift-control`, the two Egison controls (`egison-gen`,
  `egison-conformance`) and `mathed-replay-drift-control` — then
  `obj-drift-control` and `subst-obligation-drift-control` serially, because
  those edit the tree and rebuild. `make test-drift` depends on it (`make test`
  is the suite alone since 2026-12-07, so a suite verdict lands in minutes and
  the sweep has its own bounded CI job). The two
  parallel halves together measure 1h25m27s serial against 1h01m31s at two jobs
  (2026-11-18, before the two L11 controls joined the loop; the ~30% saving is
  the point, not the wall clock). It never
  writes `mm0/approved/` — the approval a case needs lives in a scratch root — so
  no control can approve.
- `docs/data/w3/probes.tsv` — the measured probe evidence (retired emitter,
  stale `.mm1`, §W3's emitter and state cells, §W9.3's composition count and
  closure-digest cells, the refinement's certificate line in both directions, the
  model's `proves: 0 theorems` pin, and one row per `scripts/w3-drift-controls`
  case):
  artifact, perturbation, the check that fired, its message, Never edited by the gate; re-read every run, which fails when a row cites
  a `gate_line` the script no longer emits, an `expected_message` skeleton whose
  literal chunks (`…` marks the interpolated parts) are no longer in the script, or
  a `gate_exit`/`gate_total` pair of the wrong shape (a recorded run must have
  exited non-zero; `-` means the probe is exercised in-gate, not by a gate run).
- `scripts/check-census` — the counter behind the plan's "which checks have no
  measured failure" paragraph, so those numbers are re-measured, not trusted:
  it censuses every `check "…"` in `scripts/verify-invariants` as statements,
  distinct texts (a trailing count parenthetical dropped — it reports a number,
  not a different claim), the texts the plan's census table names, the texts a
  `docs/data/w3/probes.tsv` row records, the residue with neither, and the
  `class` totals (`control` / `derived` / `copy` / `tool` / `none`). It exits 1
  when the plan no longer quotes the measured counts — including the `copy`
  count, which is the gap — so a table that grows without the paragraph moving
  is caught here, and `make check-census` runs it. Kept out of
  `verify-invariants` because it reads the plan's prose rather than an artifact,
  so `build-and-test.yml` runs it as its own `census` job (checkout + python3,
  seconds) rather than a step in the long gate job: adding a `check` to
  `scripts/verify-invariants` now fails a pull request until the plan quotes the
  new numbers. Last measured 2026-12-14: `430 statements, 266 distinct, 41 probe
  rows (33 matched), 173 covered, 93 neither, copy 0`.
- `scripts/lib/arch.sh` — the one recorded-arch reader for the W5 object
  digest (`avm_recorded_arch`, `avm_host_arch`, `avm_arch_gap`), sourced by
  `verify-invariants`, `obj-drift-control` and `w5-arch-gap-control` so all
  three word a host mismatch the same way. The committed certificate records
  `arch=aarch64` (2026-11-19, the merge's incoming branch), so the obj
  comparison is `[pass]` on that host and the documented `[gap]` on this
  x86_64 one; `scripts/obj-drift-control` expects the obj line on a matching
  host and the cps line on a mismatched one, and exit 2 stays an explained gap
  in `make test`.
- `scripts/w5-arch-gap-control` — the arch-gap path itself: on this host the
  matching-arch run never takes it, so the control sets
  `AUSTRALVM_HOST_ARCH` to a label that is neither the recorded nor the real
  arch and requires the gate to exit 0 with `W5: object digest not comparable
  (recorded arch=…, this host is …)`, no obj `[pass]`, and the cps `[pass]`
  still there. Read-only, one full gate run; in `READ_ONLY_CONTROLS`.
  A host that cannot derive the object at all (`W5: CPS bytes not emitted`,
  `… object digest not re-deriv…`, `… code fingerprint not re-derivable`) never
  reaches the arch branch, so the control prints the gate's W5 lines, says
  `[gap]` and exits 2 — "not exercised in this shell", never a pass and never a
  failure of the arch branch. That path was added after run `48845272438`
  (2026-12-11): the control refused with `the gate did not state: …` on a runner
  whose gate had exited 0, which means the line was never reached rather than
  wrong. The parallel half of `make drift-controls` names every control's
  verdict (`[pass]`, `[gap] …`, `[FAIL] … exited N`) and maps exit 2 to a gap
  only when the control's own output says `[gap]`, so a `fail …; exit 2` setup
  error stays red — before that, a refusal reached the annotation as xargs'
  `Error 123` and the control's name had to be guessed from the log tail.
- W5's failed comparisons carry a staleness line. The certificate's `cps=`/`obj=`
  digests describe one `austral` and one bridge build, so when a comparison
  fails the gate prints `staleness: — austral is newer (…T14:08:25) than
  mm0/flux1d_certificate.mm0 (…T13:57:34), so the recorded digests may describe
  an older compiler build; re-emit it: …`: the mid-rebuild case reads as an
  artifact that predates the compiler, not as silently drifted code. It is a
  diagnosis and never a skip — the two digest `[FAIL]`s stay red. mtime alone
  cannot refuse the comparison: a rebuild of identical sources leaves the
  digests equal and the tree green (measured 2026-11-19 with `austral` 34
  minutes newer than the certificate), and CI writes the artifact at checkout
  before `make bridge` writes the binary, so an mtime-only refusal would be red
  on every run. The note is itself a comparison with a control:
  `[pass] W5: the staleness note is silent when the artifact is newest, and
  names the newer binary` stamps a scratch pair both ways.
- The mirror case has its own note, learned 2026-11-21: a checkout rewrites the
  artifact's mtime, so a `./austral` built before a serializer change looks
  *older* than the certificate and the note above stays silent — the gate then
  fails W5 with `recorded=c10ca9a9… bridge=fa4e9b29…` and explains nothing.
  `avm_binary_stale_note` compares the loaded binary against `lib/*.ml`,
  `lib/*.mli`, `bin/*.ml` and `_build/default/bin/austral.exe` and, only when a
  digest comparison has already failed, prints `— lib/CpsGen.ml is newer (…) than
  austral (…): the binary predates this tree, so its digests describe an older
  compiler build; run: make all`. Measured on this aarch64 host: `make all`
  alone restored `recorded == bridge`, because the pin was right and the binary
  was not. Control: `[pass] W5: the binary note is silent when the binary is
  newest, and names the newer source`.
- `scripts/obj-drift-control` — the W5 negative control: a semantics-preserving
  emitter edit moves `code.obj`, the gate refuses the certificate, and the tree
  is  restored. It rebuilds the compiler twice, so it is not in
  `verify-invariants`; run it under `nix develop` (needs `dune`). It resolves the
  bridge the way the gate, `scripts/cps-corpus` and
  `scripts/check-adapter-descriptors` do (repo root, else `target/release`), so a
  clean `make bridge` layout is exercised instead of reported as `[gap]`;
  measured there 2026-11-19: held, `obj=26bb3ab3…` → `524f7432…` with the
  program's exit status unchanged, gate `[FAIL] W5 (checked): the certificate's
  obj digest … (x86_64)`, pinned digests back after the restore. The run must
  also keep two lines it does not touch green — `W3: every §W3 emitter cell
  names a real command` and `Phase D: gap_certificate pins its trust split` —
  because the expected W5 `[FAIL]` alone would also appear if the gate had
  broken elsewhere. The
  `build-and-test-linux` CI job also runs `verify-invariants` inside `.#ocaml`
  after its `make test`, against the built `austral`/bridge and the sibling
  `unfer` checkout, so the checks that need artifacts are measured there
  instead of reported as gaps. (It ran in `nix-pkg` until 2026-12-04; that job
  keeps unfer at the pair-digest pin `26c292c2`, which predates
  `prob_kernel::buildgate`, so its `make bridge` failed with `error[E0432]` in
  `safestos/cranelift/src/hardware_gate.rs`. That job no longer builds a bridge
  at all: the pair gates (`examples/nix-pkg/run.sh` plus its three controls)
  moved with it, because they compile each pair with `austral`/`cps2cell` —
  `dnx-verify` is built there from a second, pinned sibling checkout under
  `$RUNNER_TEMP`, so the verifier stays at the digest pin while the compiler is
  this job's `main`.) The standalone `verify-invariants` job was upgraded to the
  same shape: it installs nix and Rust, runs `make bridge`, and then runs the
  gate without staging a root `.so` — the gate, `scripts/cps-corpus` and
  `scripts/check-adapter-descriptors` resolve the bridge at the repo root when
  it is there and under `safestos/cranelift/target/release` otherwise, which
  is the layout `make bridge` leaves and CI has. Measured from a clean tree
  on 2026-12-12: `309 passed, 20 explained gap(s), 0 failed`; the earlier
  `157 passed, 8 explained gap(s)` in 197 s was the same job when the gate ran
  157 checks.   Re-measured 2026-12-13 after the Why3 prover registration fix
  (below): `332 passed, 14 explained gap(s), 0 failed` — the six checks that
  turned from gap into pass are the alt-ergo proofs, which now run. Re-measured
  again the same day after the derived artifacts were re-done (`clif2mm0
  --write`, the `flux1d` pin, the PC08 captures and the restored pkg prefix
  check): `333 passed, 14 explained gap(s), 0 failed`, recorded as
  `docs/data/gate/2026-12-13-ocaml-shell-pc08-citations.log`. After the `div`
  opcode merged and its `isa` statements were re-approved (199, closure
  `8c5f6560…`): `332 passed, 15 explained gap(s), 0 failed`, recorded as
  `docs/data/gate/2026-12-13-ocaml-shell-div-approval.log` — the extra gap is
  W5's object digest, recorded on another arch. On 2026-12-14, after the
  egison/LFI/nix-pkg commits merged: `333 passed, 14 explained gap(s), 0 failed`
  (`docs/data/gate/2026-12-14-ocaml-shell-egison-pkg.log`), where UL7b passes
  because the sibling `unfer` checkout is present.
- Entry points outside `scripts/`: the `Makefile` (`make all` / `make test` /
  `make test-suite` / `make test-drift` / `make test-all` / `make bridge`, all guarded by `check-bridge-fresh`; `make w9` for the two
  lean-shell checks below; `make chain-pair` for the two-root bootstrap
  experiment — it clears `target/pkg-store` and both work roots so the first
  root must build, runs `scripts/pkg-bootstrap-chain` at each, and checks the
  pair with `--non-reference-host`, pinning `JOBS` (`CHAIN_JOBS`, default 4)
  because `NON_IDENTITY_ENV` keeps that knob out of the derivation key); it
  needs a release `avm-pkg` and
  `target/pkg-sources`, and a missing input is the chain's own exit 2, never a
  silent skip), `run-examples.sh`,
  `test-programs/runner.py`, `examples/modules/demo_hosted/run_demo.sh`.

```bash
nix-shell -p python3 --run "bash scripts/verify-invariants"
nix-shell -p python3 --run "python3 scripts/check-links"
```

Unapproved artifacts are `[gap] W3: <artifact> has no approved statements` lines
(none today: `distributed_trace` was approved on 2026-12-30, so the `w3-pending:`
is empty and only the `w3-approved:` line prints).
The gate prints two measured-size lines: `w3-pending:` (what each unapproved
artifact would hold out) and `w3-approved:` (what each approved one holds now, so
a shrunk artifact is visible even though its statement diff is the enforcement).
The plan's §W3 `stmts` column is checked on every run against the numbers the
row's *state* selects: today's staging for a pending row, `mm0/approved/<stem>.stmts`
for an approved one. A cell that disagrees fails `verify-invariants` with the row
named, as does half an approval (a committed copy whose row still says pending —
`flip this row's state cell` — or an approved row whose copy is missing or holds
a different number of statements), so edit the table only by reading that line.
A pending row also has to *re-derive* on every run — its artifact must stage,
because the row is the owner's next decision and a stale `.mm1` or a broken
generator should read as a finding about the artifact, not as "not measurable
here" — and the failure quotes the comparator's own line. `check` and `approve`
both default to `AUSTRALVM_APPROVED_ROOT` when it is set (the flag still wins),
so the comparator and the table cannot be pointed at different roots.
The table's `emitter that owns it` column is checked too: a cell
naming a command (`` `scripts/isa-encdec check` ``) must name a file that exists
and is executable with the script *and* mode `python3 scripts/mm0-comparator
emitters` reports for that stem, a cell saying `none` must be genuinely
unregistered, and any other wording fails — the registry in `EMITTERS` is the
single source of truth, so add an emitter there first and then update the row.
The `state` column is the approval record, so it has exactly two shapes:
`` `[gap]`, awaiting owner commit `` for a pending row and
`` `[pass]`, approved in `mm0/approved/` `` for an approved one, each optionally
followed by `; ` and an artifact-specific reason. `pending`, `TBD`, a bare
`[gap]` or `[pass]`, an approved cell that does not name `mm0/approved/`, a
trailing `;` with nothing after it, or a different reason (`blocked on X`) all
fail — every unapproval here waits on the same thing, an owner commit into
`mm0/approved/`. Flipping that one cell *is* the approval: the row stays, the
counts and the staging set are derived from the two states, and
`scripts/stage-approvals` stops staging the artifact once its copy exists. For
an approved row the emitter cell is re-run, not just read: the gate approves the
row again into a scratch root and requires the result to be byte-identical to
the committed copy, which is what keeps `emitter that owns it` true after the
`stmts`/digest columns start reading a fixed file. That check carries its own
negative control: the same code, given a registry with `isa` retired, must report
the retirement for the row that names the emitter, and report nothing with the
real registry over an identical staging.

## Gotchas

- Cross-module foreign calls resolve to the *interface* decl_id, not the body's
  `External_Name`. `Compiler_cps.ml` keys foreign functions by **both** decl_id
  and source name so imported `uk_*` calls lower to the external symbol
  (e.g. `uk_version`) instead of a qualified Austral name the JIT can't resolve.
- The JIT authorization principal is the **module** name (A10): manifest load
  records `[module] name` as the deployment principal and
  `check_call_permission` attributes each gated `uk_*`/`uz_*` call to it
  (fallback: CPS header's module name, then the caller for legacy binaries).
  `modhost` checks the manifest decision directly, and the live gate itself
  is tested in `cps.rs::a10_live_grant_tests` (see `unfer/docs/MODULES.md` §6).

## Changelog

`CHANGELOG.md` is **generated** from conventional commits (git-cliff,
config in `cliff.toml`, pattern adapted from `emthin/cliff.toml`).
The repo's pre-conventional/vendored history is excluded by design
(`filter_unconventional`), so a large skip count in git-cliff's warning
is expected. Refresh with:

```bash
nix run nixpkgs#git-cliff -- -o CHANGELOG.md
```

This checkout carries **no tags** (`git tag` is empty, upstream included), so
the plain command above folds the six released sections (`[0.2.0]` … `[0.0.1]`)
into `[Unreleased]` — git-cliff has no tag boundary to split on. Generate the
unreleased section and keep the released ones as they stand instead:

```bash
nix run nixpkgs#git-cliff -- --unreleased -o /tmp/unreleased.md
# then splice: /tmp/unreleased.md up to `## [0.2.0]`, and the released
# sections verbatim from the committed CHANGELOG.md
```
