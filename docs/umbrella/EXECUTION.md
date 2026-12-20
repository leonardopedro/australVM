# Umbrella production execution record

Ledger for [`PLAN_umbrella_production.md`](../../PLAN_umbrella_production.md),
with the acceptance rows in
[`TEST_MATRIX.md`](TEST_MATRIX.md). Baseline findings are kept separate from
post-fix results: nothing here is marked passed because a test file exists, and
a blocker found in a *different* task's area is recorded as a gap rather than
repaired while executing U00.

Status vocabulary is the plan's §8 set: `pending`, `reproducing`,
`implemented with gaps`, `passed within stated profile`,
`experimental/unsupported`.

## U00 — harness and honest baseline

### What U00 added

| Path | Purpose |
|---|---|
| `scripts/test-umbrella` | lane runner: selection, per-case timeouts, unique scratch dirs, per-case evidence, setup-vs-case timing, required-gap accounting, NDJSON mode |
| `umbrella/tests/support/harness.py` | identity record (lock hashes, features, toolchain, target, native linker), prerequisite probe with stage identity, child-process capture |
| `umbrella/tests/support/fake_tool.py` | stand-in tool that records verbatim argv + `UMBRELLA_TEST_*` environment and writes an invocation marker |
| `umbrella/tests/support/__init__.py` | package marker |

The runner is stdlib-only Python 3 (uses `tomllib` when available, degrades to
an identity record without the features table on older interpreters). AGENTS.md
notes `python3` is absent from a bare NixOS shell, so invoke it the way the other
scripts are invoked:

```bash
nix-shell -p python3 --run "python3 scripts/test-umbrella --lane cli --strict --json"
```

### Runner contract

```
scripts/test-umbrella (--lane LANE | --case ID | --all) [--strict] [--json]
                       [--seed N] [--timeout SECONDS] [--scratch-root DIR]
                       [--keep] [--list]
```

- **Selection is explicit and exact**: only the selected cases run, in registry
  order. `--all` cannot be combined with `--lane`/`--case`. A run with no
  selector, an unknown lane, an unknown case, or a selection that resolves to
  zero cases exits **2** — an empty selection is an error, never an empty PASS.
- **Lanes**: `cli`, `build`, `abi`, `capability`, `e2e`, `robustness`,
  `package`, `isolated`, `oracle`. Lanes with no cases yet select zero and
  therefore also exit 2, which is how a missing lane suite stays visible.
- **Fixtures** (`SELFTEST_*`) exist to test the harness and run only when named
  with `--case`; lane and `--all` runs never include them.
- **Required inventory** is pinned in `REQUIRED_CASES`: a pinned case that is
  missing, in the wrong lane, or no longer marked required is an inventory
  error (exit 2), not a silent skip.
- **Verdicts**: `pass` (the case's own oracle held), `fail` (it did not),
  `gap` (a prerequisite this environment lacks). A child exiting 0 is never a
  pass by itself; cases check the marker/oracle the child was meant to produce.
- **Exit**: 0 all selected cases passed (gaps tolerated without `--strict`);
  1 any case failed, or `--strict` saw a required gap; 2 usage/inventory error.
- **Evidence**: one directory per run (`--scratch-root`, default `$TMPDIR`),
  containing `identity.json`, `summary.json`, and `cases/<ID>/evidence.json`.
  Passing runs clean it unless `--keep` is given; failures and gaps are always
  retained and the path is printed. In `--json` mode stdout carries only NDJSON
  events (`setup`, `case`, `summary`) and human diagnostics go to stderr.
- **Timing**: `setup_ns` (identity capture, before any case) is reported
  separately from per-case `duration_ns` and from `total_ns`.

### Case inventory

| Lane | Case | Kind | Oracle |
|---|---|---|---|
| cli | HAR01 | required | exactly the requested case IDs run; zero/unknown selection exits 2; a failing child is reported failing and exits 1 |
| cli | HAR03 | required | an absent required tool is an explained gap (exit 0 non-strict); `--strict` makes a required gap exit 1 |
| build | BLD08 | required | every prerequisite stage is reported individually; in a controlled-empty environment all are missing and each detail names its own stage plus a remedy |
| cli | SELFTEST_PASS | fixture | fake tool observes verbatim argv and the harness environment, and writes its marker |
| cli | SELFTEST_FAIL | fixture | a child that prints PASS and exits 0 without writing the marker must be reported `fail` |
| cli | SELFTEST_GAP | fixture, required | a required tool is absent, so `--strict` must fail the lane |

### Environment identity (U00 baseline, measured 2026-11-17)

Captured by `harness.record_identity` in the `setup` event; this is the identity
the baseline results below belong to, not a claim about future runs.

| Item | Value |
|---|---|
| git rev | `7f094b5a2457146a113926515295f837abce2d46` (+ uncommitted U00 files) |
| umbrella | `umbrella 0.1.0`, manifest sha256 `86ff19e46d50f7e9ef3e3e745af3d6e29fa40f9bad717be2acb70b88a4fd55c0` (U02 added the `serde` derive; U00 identity was `fdb950bf…`) |
| umbrella → bridge dep | path dependency, default features, no extra features |
| bridge | `austral_cranelift_bridge 0.1.0`; features `arctic-auth`, `capstd`, `cedar`, `ecmascript`, `federation`, `sandbox`, `test-stubs`, `tidepool`, `tier1-rs`, `unfer-kernel`, `zenodo-store`; default `cedar`, `unfer-kernel`, `tier1-rs` |
| lock: bridge | `safestos/cranelift/Cargo.lock` sha256 `30997b79c88dd0b3e195914fffbb0c3e3ec23ca8debdafaebdc392d8735f5f19` (refreshed 2026-11-17; the U00 baseline ran against the stale `1dc20a6a…` lock, see below) |
| lock: umbrella | `umbrella/Cargo.lock` sha256 `01095f2a8e585d0211fc0ecbf4e7e215af4d4114b3472d8a02d1b6132d61eed5` (refreshed by resolution only for U02: a `serde` edge from umbrella plus the same stale `sha2` edges the bridge lock carried; no version changed) |
| lock: rscrate | `umbrella/modules/rscrate/Cargo.lock` sha256 `463162dfcffe747b3f3d92cab434748a144638e9d282d68dd72353c7158cfebf` |
| toolchain | cargo 1.99.0, rustc 1.99.0, python 3.12.13, host `dune` 3.22.0; the front-end was built through `nix develop "git+file://$PWD#ocaml" -c make bridge` per AGENTS.md |
| target | `x86_64-unknown-linux-gnu` |
| native linker | `/usr/bin/cc` → `x86_64-linux-gnu`; `GNU ld (GNU Binutils for Deepin) 2.41` |

### Existing-suite inventory (actual assertions)

These are what the named suites assert, so "the file exists" is never the
evidence. None of them was modified.

| Suite | Tests | What they assert |
|---|---|---|
| `umbrella/modules/rscrate` (`cargo test`) | 2 | `au_vector` exercises the crate's vector helper; `empty_is_zero` checks the empty-input checksum path. Passed 2/2. |
| `safestos/cranelift/tests/tier1_extern_rust.rs` | 6 | `rs_*` namespace registration; granted vs. denied manifest execution of the reference checksum/`rs_version`; a `uk_*` grant does **not** grant `rs_*`; no manifest denies; `modhost` authorizes `rs_*`. |
| `safestos/cranelift/tests/capstd_tests.rs` | 4 run | manifest parses the cap-std archetype; fs/net grants default empty; hotswap refuses fs-grant escalation; cap-std blocks traversal. The file defines five `#[test]`s, but `capstd_stub_returns_error` is `#[cfg(not(feature = "capstd"))]`, so the capstd-enabled run executes the other four. |
| `safestos/cranelift/tests/static_seam.rs` | 3 | static seam resolves, executes and is still gated; the C-ABI registrar reaches the registry; late registration is refused. |

### Baseline results

| Command | Exit | Result / gap |
|---|---|---|
| `python3 scripts/test-umbrella --lane cli --strict --json` | 0 | HAR01 pass (≈0.69 s), HAR03 pass (≈0.47 s); setup ≈0.19 s. Evidence cleaned on pass. |
| `python3 scripts/test-umbrella --lane build --strict --json` | 1 → 0 | At U00, BLD08 was a **gap**: `frontend` missing — no stock `austral` binary at `<repo>/austral`. After `make bridge` built it (below), `--case BLD08` passes (238 ms) and `--lane build --strict` exits 0. The controlled-empty control still reports all five stages missing, each naming its stage and remedy. |
| `cd umbrella/modules/rscrate && cargo test --locked --offline` | 0 | 2 passed, 0 failed. |
| `bash examples/modules/rust_kv/run_demo.sh` | 3 | Honest after U01: capability execution unimplemented, uncovered path named. Before U01 it printed `PASS`/`ALL TESTS PASSED` and exited 0 without performing any capability operation. |
| bridge `--test tier1_extern_rust --features test-stubs` (`--locked`) | 101 → 0 | At U00 it was blocked before compiling: the committed lock was stale against `Cargo.toml` (`sha2` promoted to a direct dependency; a dropped `unfer_protocol` entry). After the lock refresh below: 6 passed, 0 failed. |
| bridge `--test static_seam --features test-stubs` (`--locked --offline`) | 101 → 0 | Same stale-lock blocker at U00; after the refresh, 3 passed, 0 failed. |
| bridge `--test capstd_tests --features test-stubs,capstd` (`--locked --offline`) | 101 → 0 | Same stale-lock blocker at U00; after the refresh, 4 passed, 0 failed (see the `cfg(not(capstd))` note above). |
| `test-programs/runner.py 019-extern-rust` | 0 | After the front-end build: 6/6 programs pass (`002-missing-ownership` … `007-ownership-linear-shape`), `All tests passed`. It was recorded as a gap at U00 because the front-end and a fresh bridge were missing, not attempted-and-passed. |
| umbrella demo (`cargo run -- --manifest module.toml modules/Demo.aum`) | not run | Needs the stock `austral` front-end at `<repo>/austral`; not run so the baseline does not imply it was. |

The bridge release `.so` was stale (dated Sep 29, older than its sources) and
the front-end binary was absent, so U00 recorded both rather than rebuilding
them. The build task that needed them then ran
`nix develop "git+file://$PWD#ocaml" -c make bridge CARGO_FLAGS="--offline -j 2"`:
it rebuilt the release bridge (`libaustral_cranelift_bridge.so` 16:15:21), ran
`dune build lib/ bin/`, and copied `_build/default/bin/austral.exe` to
`./austral` (16:15:28, `austral 0.2.0`). `make bridge` was used rather than
`make all` because the `.so` was older than the bridge sources (AGENTS.md
`check-bridge-fresh`); the target rebuilds the bridge and then the front-end,
which is the same artifact `make all` would produce. The binary needs
`LD_LIBRARY_PATH=safestos/cranelift/target/release` (as the Makefile's own
targets set); the umbrella driver prepends it automatically when the layout is
in-tree.

The lockfile diagnosis was taken on a backup/restore basis: `cargo metadata
--offline` was allowed to rewrite a copy, the diff (`+sha2`, `-unfer_protocol`)
inspected, and the tracked lockfile restored byte-identically.

The lock was then refreshed for real, and only by resolution: `cargo metadata
--offline` rewrote it with exactly that two-line diff (a `sha2` edge added to
the bridge package, a stale `unfer_protocol` edge removed from `unfer_ffi`) and
no version changed. The local crate cache was missing crates the resolution
needs (`arrayvec 0.5.2`, via the `pretty` test dependency), so `cargo fetch`
populated the cache; after that `cargo metadata --locked --offline` exits 0, and
every suite above runs under `--locked --offline`. `Cargo.toml` was not
touched, no feature was weakened and no dependency was removed to make the
build pass.

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U00 harness + baseline | HAR01, HAR03 | implemented with gaps | git `7f094b5a2457`; python 3.12.13; stdlib-only runner; bridge `0.1.0` identity recorded but not rebuilt | `python3 scripts/test-umbrella --lane cli --strict --json` — exits 0; harness self-cases HAR01/HAR03 pass, evidence cleaned on pass | exactly-selected execution, empty/unknown selection exit 2, failing child → fail/exit 1 (HAR01); explained gap + strict exit 1 (HAR03) | evidence for passing runs is cleaned by default (`--keep` retains it); `--seed` is recorded but no randomized semantics yet (U24); lanes that currently have no cases (abi, robustness, package, isolated, oracle) exit 2; cli carries HAR01/HAR03, build carries BLD08 + the SUITE_* cases, capability carries HAR02 |
| U00 prerequisite reporting | BLD08 | implemented with gaps | x86_64-unknown-linux-gnu; cc/ld present; cargo/rustc 1.99.0; bridge `.so` present; front-end absent | `python3 scripts/test-umbrella --lane build --strict --json` — exits 1 with a `frontend` gap; `prerequisites.json` names every stage | five stages reported once each; controlled-empty env reports all missing, each detail naming its stage and remedy (BLD08); real env gap names `frontend` | version *mismatch* detection (not just absence) is U25; the front-end still has to be built for BLD08 to pass |
| Baseline: existing suites | SUITE_TIER1, SUITE_CAPSTD, SUITE_STATIC_SEAM, SUITE_RSCRATE (lane `build`) | implemented git `7f094b5a2457`; cargo/rustc 1.99.0; refreshed bridge lock `30997b79…`; release profile reused | `python3 scripts/test-umbrella --case SUITE_TIER1 --case SUITE_CAPSTD --case SUITE_STATIC_SEAM --case SUITE_RSCRATE --strict --json` — exits 0, 4 selected / 4 pass / 0 fail / 0 gap (CAPSTD 497 s, STATIC_SEAM 510 s: those feature sets relink the bridge; RSCRATE 0.2 s, TIER1 149 s); each case runs `cargo test --locked --offline --release` on its own manifest/features | each case requires exit 0, at least one `test result: ok.` line, zero failed, and the baseline's pinned passing count (6/4/3/2); a suite that loses a test or reports a failure is a red case, not a smaller pass | the cases reuse the release profile (the plan's commands differ only there); the first run after a bridge edit relinks, so cases carry a 30-minute timeout and cargo is bounded to 2 jobs (`UMBRELLA_CARGO_JOBS`) — unbounded linking OOM-killed this 15 GB host; each passing case now reports build setup and test runtime separately (`build 0.0 s, tests 0.00s, 2 passed`), parsed from cargo's `Finished \`release\` profile … in <t>s` and the suite's `test result: … finished in <t>s` lines; the front-end is built, so BLD08 and `019-extern-rust` are no longer gaps |

Both U00 blockers are now cleared. The bridge lock is refreshed (digest above)
and all four baseline suites run and pass under `--locked --offline` as the
`SUITE_*` lane cases. The stock front-end is built (above), so BLD08 passes and
`test-programs/runner.py 019-extern-rust` runs and passes 6/6. The umbrella
demo itself (`cargo run -- --manifest …`) was still not run: it links the
default-feature bridge and is not needed to establish BLD08 or 019.

The `SUITE_*` cases keep the baseline honest in a second way: each pins the
passing count it measured (6 / 4 / 3 / 2), so a suite that silently loses a test
fails the lane instead of passing smaller. Measured negative control: changing
`SUITE_RSCRATE`'s pin to 3 makes that case `fail` and the run exit 1
(`ran 2 tests, pinned 3`), and the runner was restored byte-identically
(sha256 re-checked).

## U01 — remove false capability demo success

### What changed

| Path | Change |
|---|---|
| `examples/modules/rust_kv/run_demo.sh` | no longer prints `PASS`/`ALL TESTS PASSED`; checks the manifest declarations it actually inspects, reports the capability stage as `UNSUPPORTED`, names the uncovered path, and exits 3. The optional `modhost` build was removed rather than kept as a stand-in for a capability operation. |
| `examples/modules/rust_kv/fixtures/printed_success.txt` | the previous transcript, kept as the fixture the guard must reject |
| `examples/modules/rust_kv/README.md` | what the demo reports, which existing unit tests it merely references, the guard, and what U22 replaces it with |
| `scripts/test-umbrella` | `HAR02` case, lane `capability`, pinned in `REQUIRED_CASES` |

`HAR02` has three parts, and each can fail independently: the real demo must
exit 3 with no success claim and must name the uncovered path (with the unit
tests marked as unexecuted references); the printed-success fixture must be
rejected by the same textual oracle; and a mutated copy of the script whose
`uncovered_capability_execution` function is replaced by
`echo "PASS: capability execution"` must be caught. If the mutation applies but
produces no success claim the case fails, so the guard cannot pass vacuously;
if the mutation does not apply at all, the case fails too.

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U01 demo honesty | HAR02 | passed within stated profile | git `29cf22c6`; `bash` 5.x; the real Rust workflow (`kvlib.rs` + `reference.rs`) and the front-end/bridge prerequisites probed by `harness.probe_prerequisites` | `bash examples/modules/rust_kv/run_demo.sh` — exits 0 where `austral` and the bridge run; exits 2 naming the unusable tool where they cannot; `python3 scripts/test-umbrella --lane capability --strict --json` — exits 0 with the demo running, or exits 1 with an explained `frontend unavailable` gap (measured 2026-12-04 on this host, where `austral` exists but its loader is gone) | zero `PASS`/`ALL TESTS PASSED` lines (HAR02); the printed-success fixture and a temporary `echo PASS` regression both make the case fail/exit 1 (measured, script restored byte-identically by sha256); a required tool that cannot run is reported as a gap, never as a failure or a pass | `untrusted-native` isolation is still refused until U26 escape controls pass |

Since 2026-12-04 the demo implements the U22 workflow (exit 0, measured
lines and `RUST_KV_MARKER`) and exits 2, not 1, when a required tool cannot
run; `HAR02` probes `cargo`/`rustc`/`linker`/`frontend`/`bridge` first and
reports a non-usable stage as an explained gap (`--strict` exits 1).
`.github/workflows/build-and-test.yml` runs the lane with `--strict` after
`make bridge`, so the workflow is exercised on every push instead of only by
hand.

## U02 — strict profiles and policy preflight

### What changed

| Path | Change |
|---|---|
| `umbrella/src/project.rs` | **new**: versioned (`schema: 1`) project document — profile, module, build permission, load permission, call grants. Every struct is `deny_unknown_fields`, so a misspelled `allowedd` is a named diagnostic rather than a silent default. Validation names unsupported schema versions, an empty module, `build.allowed` without a crate, `load.allowed` without a provider, and a grant whose symbol is not `rs_`/`uk_`/`uz_`. |
| `umbrella/src/policy.rs` | **new**: three separate decisions (build / load / call) computed before any stage, a `report()` that prints each state with its reason plus the scope sentence, `run_stages` which invokes only authorized stages in order (and never calls after a failed or denied earlier stage), and `dlopen` (moved out of `main.rs` so the test maps the fixture through the same code). |
| `umbrella/src/lib.rs` | **new**: exposes `project` and `policy` so the tests do not need the whole pipeline (and therefore the front-end). |
| `umbrella/src/main.rs` | `--project <json>`: load, validate and preflight before cargo, dlopen or the front-end. Build-denied projects use a declared prebuilt provider instead of compiling; load-denied projects never dlopen; a call-denied project still runs the authorized build/load, prints the scope line, and exits 2 before invoking the entry. Modules may come from the project when no positional source is given. |
| `umbrella/Cargo.toml` / `Cargo.lock` | `serde` derive added (already in the lock through the bridge); the lock changed by resolution only, see the identity table. |
| `umbrella/tests/policy.rs`, `umbrella/tests/fixtures/stageprobe/` | the U02 oracles below, with a real build script and a real `.init_array` library initializer writing one line each to `stages.log`; the fixture's target dir lives in the test's scratch dir. |

The three permissions are deliberately not derived from one another. A project
may authorize a build without authorizing a call (BLD06's "call grants do not
claim containment"): the run then builds, loads and finally reports
`call=denied … a denied call does not mean the build or library initializer was
contained`. A project authorizing neither build nor load is refused in
`preflight`, before a `Preflight` value exists for `run_stages` to act on
(AUT01). `untrusted-native` is recognized by name and refused as U26's work, so
the default untrusted profile cannot be selected by accident.

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U02 schema + preflight | AUT01, BLD06 | implemented | git `7f094b5a2457`; cargo/rustc 1.99.0; umbrella manifest `86ff19e4…`, lock `01095f2a…`; bridge lock `30997b79…` | `cd umbrella && cargo test --offline --lib --test policy` — 5 schema tests + 6 policy tests, 0 failed; `cargo check --offline --bin umbrella` exits 0 (the driver wiring compiles) | an unknown field is named with its section (`build.allowedd`); schema 2, a malformed grant and a missing `build.crate` are each refused by name; a build/load-denied project is refused at preflight and writes no marker; a call-denied run leaves `build`+`load` markers and the report says those stages ran | the project's call grants are preflight-declared only; the authoritative UK-4001 gate is still the bridge manifest (`--manifest`), and wiring project grants into the Cedar engine is U09/U18's seam. Feature *availability* is checked for the profiles this build implements; comparing grants against the bridge's compiled symbol table is U25. There is no `scripts/test-umbrella` case for this suite yet — the cargo integration test is the oracle, and the runner's lane inventory stays U00's |
| U02 stage ordering | BLD06, RUN06 | implemented | same; fixture `stageprobe` builds with the host cargo offline, target dir in scratch | `cargo test --offline --test policy` — `authorized_stages_run_in_order_and_leave_markers` maps the cdylib with `policy::dlopen` and reads `stages.log` = `build\nload\ncall\n` (the first `build` is the test's own pre-build, needed to have a cdylib for the load closure) | the build script's marker and the library initializer's marker are separate lines, and a denied call still leaves the two earlier lines; a denied project leaves an empty log | RUN06's *isolated worker* and its deadline are U23's: the process here is the umbrella itself, so a blocking initializer is bounded only by the caller's timeout. The fixture proves ordering and authorization, not worker isolation |

## U03 — CLI grammar, diagnostics and exit contracts

### What changed

| Path | Change |
|---|---|
| `umbrella/src/cli.rs` | **new**: exact option matching over `OsString` args. `--name`/`--name=value` only (no prefix match), `--` ends options, a value is never taken from a token in option position, `--expect -7` is the one documented negative value, paths stay `PathBuf` with no UTF-8 round trip, repeating a single-valued option is an error, `--help`/`--version` win anywhere before `--`. `USAGE` is one constant. |
| `umbrella/src/main.rs` | parsing replaced by `cli::parse` + `with_defaults` (checkout-relative front-end/crate defaults). Usage errors print the diagnostic and usage to stderr and exit **2** before any stage; operational failures exit **1**. `--json` emits one typed event per stdout line (`{"event":"done","result":n}` / `{"event":"error","message":…}`) with all human text on stderr; human mode still prints `RESULT <n>`. |
| `umbrella/tests/cli.rs` | **new**: real-binary tests; a fake `cargo` and a recording `--austral` prove malformed invocations spawn nothing. |

The measured UR12 defects map one-to-one: `--help`/`--version` now exit 0; `--manifest-garbage` is an unknown option, not `--manifest`; `--entry --expect 7` is a missing value for `--entry`; `--entry=` is refused; `-x` is not a module path (use `--`). A new rule makes `--project` and `--manifest` mutually exclusive, since they are different policy sources; the legacy `--manifest module.toml --entry compute modules/Demo.aum` form still parses and is covered by `the_legacy_demo_invocation_is_not_a_usage_error`.

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U03 grammar + exits | CLI01, CLI02, CLI03, CLI05 | implemented | git `7f094b5a2457`; cargo/rustc 1.99.0; umbrella manifest `86ff19e4…` (unchanged by U03) | `cd umbrella && cargo test --offline --lib --test cli` — 12 cli parser tests + 6 binary tests, 0 failed | help/version exit 0 with no stage marker; unknown/prefix option, missing/empty value, malformed i64, duplicate option and `-x` exit 2 with the flag named and no `cargo` marker; `--k=v` equals separated form; legacy demo parses and its later failure is exit 1 | exit-2 coverage is parser-level plus binary-level for the measured defects; there is no `scripts/test-umbrella` case for this suite yet. The `-` (single dash) token is treated as a path, not stdin |
| U03 OS paths + JSON | CLI04, CLI06 | implemented | same; fixture `stageprobe` cdylib for the load-only project | `cargo test --offline --test cli` — `a_non_utf8_path_reaches_the_front_end_unchanged` reads the recording front-end's NUL-separated argv and finds the exact non-UTF-8 bytes; `json_mode_prints_one_typed_event_and_diagnostics_on_stderr` gets exactly one `error` event with a non-empty stderr | a path that is not valid UTF-8 survives parse and reaches the tool byte-for-byte; JSON stdout carries no `RESULT` and no human text, and a usage error writes no protocol at all | JSON mode currently covers the run's start and end events (done/error), not a per-stage stream; U15 owns runtime-refusal event detail. Paths in *diagnostics* are printed lossily (`display()`), which is a message concern, not an argument one |

## U04 — strict entry admission (bounded patch)

This patch implements U04 in two halves: the compiler rejects interop
signatures the baseline transport cannot carry, and an entry may only be
invoked when the bridge can call it correctly.

### What changed

| Path | Change |
|---|---|
| `safestos/cranelift/src/cps.rs` | `CpsModule` keeps each function's **declared** signature (parameter count and return-type byte) from the CPS header, which used to be read and discarded. The CLIF signature is always `(i64*) -> i64`, so this is the only place the declared types survive. |
| `safestos/cranelift/src/lib.rs` | **new** `compile_entry_i64(ir, len, name, name_len, expected_params)`: refuses a non-64-bit host (the documented transport is host-native 64-bit words in, one i64 out), an empty name (no `run`/`main`/first-function fallback), a missing export, a declared parameter count different from the caller's, and any return type other than `Int64` — naming the type found. Every refusal returns null with the reason on the last-error channel, so the caller never receives a pointer to miscall. The legacy named/unnamed APIs are unchanged. |
| `umbrella/src/main.rs` | the run's compile step uses `compile_entry_i64(..., 0)`: `execute_function` invokes the pointer as `fn() -> i64`, so the caller's contract is zero parameters and an Int64 result, and a module declaring anything else is refused instead of run. |
| `lib/TypingPass.ml` | the strict extern-rust interop (every `rs_*` import, which already requires `Rust_Ownership`) now also enforces the baseline transport: parameters must be `Int64` or a byte-buffer address/pointer, and the result must be `Int64`. `Int32`/`Bool`/`Float64`/`SingleFloat` pass the older buffer-protocol shape check but are refused here — a float travels in a vector register, and a narrower integer arrives as a truncated word. Aggregates keep their existing `rust_ownership_shape` message. |
| `lib/TypeErrors.ml` | new `rust_interop_transport` declaration error naming the type and why the word transport cannot carry it. |
| `test-programs/suites/019-extern-rust/008-transport-narrow-parameter` | `rs_narrow(width: Int32): Int64` — compile fails with the transport error (golden `austral-stderr.txt`). |
| `test-programs/suites/019-extern-rust/009-transport-float-result` | `rs_gain(scale: Int64): Float64` — compile fails with the transport error (golden `austral-stderr.txt`). |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U04 strict entry (this patch) | ABI01, ABI02, BLD05 | implemented (bridge + umbrella) | git `7f094b5a2457`; cargo/rustc 1.99.0; bridge crate `safestos/cranelift`; umbrella manifest `86ff19e4…` | `cd safestos/cranelift && cargo test --release --locked --offline -j 2` — `strict_entry_*` (7 tests: 10 i64 boundary values, matching signature, empty name, missing name, wrong arity + legacy control, five non-i64 return bytes, caller-arg mismatch); `cd umbrella && cargo test --offline --test entry` — 4 tests with a scripted front-end emitting hand-built CPS | boundary values round-trip exactly; a 1-parameter or non-i64-returning `compute` yields a null pointer, the diagnostic names the declared parameter count/return type, and stdout has no `RESULT` (the invocation marker); the same 1-parameter buffer compiles through the legacy named path, so the refusal is the signature gate, not the fixture; umbrella's live demo still runs | `compile_entry_i64` admits only `Int64` returns (Unit/Bool/I32/String/F64 are refused by name); the compiler-side strict type rejection (`lib/TypingPass.ml`, U04 step 1) is **not** implemented yet, so a module can still *emit* a non-writable parameter type — the bridge refuses to *invoke* it, which is the half that matters here. Parameter types are not in the CPS header (only names), so the bridge cannot check them; the compiler half enforces the baseline on the declarations instead (row below). The 32-bit-host refusal is not exercised on this host (aarch64/x86_64) |
| U04 strict interop, compiler side | ABI01, ABI02, UR02 | implemented | git `7f094b5a2457`; dune 3.23.1 / OCaml 5.4.1 via `nix develop "git+file://$PWD#ocaml"`; front-end `./austral` rebuilt by `make all` | `nix develop … -c python3 test-programs/runner.py 019` → 8/8 PASS (six pre-existing ownership fixtures plus 008 and 009); positive control: a module declaring `rs_checksum(buf: Address[Nat8], len: Int64): Int64` compiles with exit 0; `make test` → 19 suites OK | a narrower-than-64-bit parameter and a float result are refused at typechecking with the type named, before any CPS or invocation; a byte-buffer address plus i64 length (the kernel/checksum shape) still compiles, so the check is not "reject everything" | the check covers the strict `rs_*` interop tier only: legacy C imports (`putchar(Int32)`, `Span[Nat8]` for `puts`, libm's `Float64` in `examples/haversine`) keep their documented behaviour, because rejecting those today would break existing examples rather than fix a strict profile. `examples/haversine` is still an unchecked float-register call and is the fixture U11 must replace. Parameter types are erased before CPS, so this is a compile-time refusal only — the bridge cannot re-check them later. |

## U05 — exact Cargo artifact selection (bounded patch)

This patch completes U05: the build stream is read as a set of identities, the
artifact umbrella loads must be the one the crate directory declares, a fixture
workspace pins the real stream shapes that make that necessary, and everything
that varies the build is stated on the command line and recorded.

### What changed

| Path | Change |
|---|---|
| `umbrella/src/cargo.rs` | **new.** `wanted_from_metadata` reads `cargo metadata --no-deps` and requires exactly one package at the crate directory with exactly one `cdylib` target — otherwise it refuses, naming what it found. `select_shared_artifact` scans the build stream, matches only `compiler-artifact` payloads whose `package_id` names that package and whose `target.name` is that target, and requires exactly one shared-library filename. Zero matches, several matches, a match with no shared filename, and an unparseable stream line are all refusals that name the evidence; a dependency's cdylib or a proc-macro `.so` can no longer win by appearing first. |
| `umbrella/src/main.rs` | `cargo_build` asks for the identity first (`cargo metadata`, logged as ``cargo will build package `…`, target `…`, profile `…` ``), builds with the explicit argv, then selects with that identity. It also logs each applicable `.cargo/config{,.toml}` and every set build-affecting variable, and refuses `RUSTC_WRAPPER`/`RUSTC_WORKSPACE_WRAPPER`. |
| `umbrella/src/cargo.rs` (bullet 2) | `BuildRequest` (crate dir, package, target dir, `Profile::{Dev,Release}`, features, locked, offline) and `build_args`, which keeps every value one `OsString` (a feature list containing a space stays one argument; no shell). `build_environment` records `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_TARGET`, `CARGO_BUILD_RUSTFLAGS`, `RUSTC` and refuses wrappers; `cargo_config_files` lists merged configs from the crate dir upwards. `wanted_from_metadata_for` selects a workspace member by `--cargo-package`. |
| `umbrella/src/cli.rs` | new options with the U03 grammar: `--cargo-package <name>`, `--target-dir <dir>`, `--profile dev|release` (default `release`, the old behaviour), repeatable `--features <list>`, and the flags `--locked` / `--offline`; duplicates, empty values, unknown profiles and `--flag=value` on a flag are usage errors (exit 2). |
| `umbrella/src/lib.rs` | `pub mod cargo;` so the selector is unit-testable without spawning cargo. |
| `umbrella/tests/fixtures/cargo-workspace/` | **new** fixture workspace: `fixture-macros` (proc-macro), `fixture-shared` (transitive lib), `fixture-alpha` and `fixture-beta` (cdylibs depending on the lib, alpha also on the macro). No external dependencies, so `cargo build --offline` works. |
| `umbrella/tests/cargo_select.rs` | **new** 4 tests over the *real* stream: preconditions (proc-macro `.so`, transitive `.rlib`, both cdylibs present), per-identity selection into a custom `--target-dir`, a mixed package-id/target pair matching nothing, and the transitive library refused as not shared. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U05 exact artifact | BLD01, BLD02, BLD03 | implemented (bullets 1–3) | git `7f094b5a2457`; cargo 1.99.0; `umbrella/Cargo.toml` `86ff19e4…` | `cd umbrella && cargo test --offline --lib` → 27 passed, 9 of them `cargo::tests`; live path: `./target/debug/umbrella --manifest module.toml modules/Demo.aum` prints `cargo will build package `rscrate`, target `rscrate``, builds, loads and prints `RESULT -1781872834555808882` (unchanged from before this patch) | a stream containing a proc-macro `.so`, a dependency cdylib and the wanted cdylib selects the wanted one; absent target, two libraries for one target, a non-shared artifact and a malformed line each refuse with the evidence named; `cargo metadata` identity refuses a package with no cdylib or two cdylibs; **measured**: this cargo's path-dependency id is `path+file:///…/rscrate#0.1.0` with **no package name in it**, so matching extracts nothing from the id — the id from `cargo metadata` is compared verbatim, and a fixture pins that name-less shape | cargo config files and `RUSTFLAGS`/`CARGO_BUILD_TARGET`/`RUSTC` are **recorded, not restricted**: the log names every applicable `.cargo/config{,.toml}` and every set build-affecting variable, but only compiler wrappers are refused. A config that changes the linker or target still influences the build. `modhost`/manifest refusal of a foreign-native artifact is U10's descriptor work, not this selector. |
| U05 fixture workspace | BLD01, BLD03, PKG07 | implemented | git `7f094b5a2457`; cargo 1.99.0; `umbrella/tests/fixtures/cargo-workspace` (workspace: `fixture-macros` proc-macro, `fixture-shared` lib, `fixture-alpha`/`fixture-beta` cdylibs, no external deps) | `cd umbrella && cargo test --offline --test cargo_select` → 4 passed; harness: `scripts/test-umbrella --case SUITE_UMBRELLA_CARGO` → 1 pass, exit 0 (pinned at 4 tests) | preconditions assert the real stream carries a proc-macro `.so`, a transitive `.rlib` with no shared artifact, and both `libfixture_{alpha,beta}.so` — otherwise the selection tests would pass for the wrong reason; each cdylib is selected from its own package id into the custom `--target-dir`, a package id mixed with the other package's target matches nothing, and the transitive library is refused as “no shared-library filename” | the fixture runs `cargo build --offline` into a scratch target dir on every test run, so it is a build-shape pin, not an ABI check; it does not try to `dlopen` the fixture cdylibs or execute them |
| U05 explicit build inputs | BLD01, BLD02, BLD04, BLD09 | implemented | git `7f094b5a2457`; cargo 1.99.0 | `cd umbrella && cargo test --offline` — lib 34 (7 new: argv shape, feature boundaries, explicit fields, wrapper refusal + recording, package-by-name identity; plus 4 new CLI grammar tests); `cargo test --test cargo_select` — `explicit_package_profile_and_policy_reach_the_real_build` builds the fixture workspace with `--package fixture-beta --target-dir <scratch> --locked --offline` and dev profile | the real build's stream contains `fixture_beta` and **not** `fixture_alpha` (so `--package` really scopes it), the selected artifact is `<scratch>/debug/libfixture_beta.so` (so profile and target dir really reached cargo), and the identity came from `--cargo-package`; wrapper refusal is unit-tested for both wrapper variables with the variable and value named | `RUSTFLAGS`, `CARGO_BUILD_TARGET`, `RUSTC` and cargo config files are recorded in the log but not refused, so a config that rewrites the linker/target can still change the artifact. `--profile` maps only `dev`/`release` (custom profile names are not accepted). Feature *declarations* are passed but not cross-checked against the built features (bullet 2's "requested features match evidence" is not measured yet). |

## Harness pins for the U03/U04 suites

`scripts/test-umbrella` now wires the two umbrella test suites into the `build`
lane as required cases, so neither can silently shrink:

| Case | Suite | Pinned `test result` total |
|---|---|---|
| `SUITE_UMBRELLA_CLI` | `cargo test --test cli` (U03 grammar, exit contracts, JSON, non-UTF-8 path) | 9 |
| `SUITE_UMBRELLA_ENTRY` | `cargo test --test entry` (U04 strict entry from the umbrella side) | 14 |
| `SUITE_UMBRELLA_DRIVER` | `cargo test --bin umbrella` (U15/UR17: a panicked entry is an error; a real `i64::MIN` is a result; a relative `--cratedir` is resolved before cargo sees it) | 3 |
| `SUITE_UMBRELLA_CARGO` | `cargo test --test cargo_select` (U05 selection and explicit build options over a real fixture-workspace stream) | 5 |
| `SUITE_ADAPTERS` | `cargo test --lib adapters --release` in `safestos/adapter-rt` (U11 scalar word encoding; U10b moved the module and its tests here) | 9 |
| `SUITE_SCALAR_ABI` | `cargo test --test scalar_abi --release` (U11 scalar encoding across the C ABI) | 6 |
| `SUITE_UMBRELLA_INTERFACE` | `cargo test --test interface` (U10 descriptor + generated wrapper typecheck) | 7 |
| `SUITE_CAPSTD` | `cargo test --features test-stubs,capstd --test capstd_tests --release` (B10/D09 instance capabilities) | 6 |
| `SUITE_PROCESS` | `cargo test --lib process::tests` (U06 bounded child runner; 9: U06b's capture-limit and orphan-pipe cases plus the `child_helper` entry point the cases re-exec) | 9 |

`SUITES` entries now carry a fourth field saying whether the run uses
`--release`. The bridge suites keep `--release` (they reuse existing release
artifacts); the umbrella suites run the debug profile, because their assertions
are exit codes, messages and the absence of the `RESULT` marker — nothing they
check depends on optimization, and a release build of those test binaries is a
second full artifact set. The pinned totals are the counts `cargo test` prints,
so a new test that is not recorded here fails `SUITE_UMBRELLA_CLI`/`_ENTRY` with
the measured and pinned numbers named.

Evidence: `nix develop "git+file://$PWD#ocaml" -c python3 scripts/test-umbrella
--case SUITE_UMBRELLA_CLI --case SUITE_UMBRELLA_ENTRY` → `2 selected, 2 pass,
0 fail, 0 gap`, exit 0; `--case SUITE_UMBRELLA_CARGO` → `1 pass`, exit 0 (first run also builds the umbrella debug test binaries;
a dependency's `mathhook-core` build script takes ~7 min of CPU once).

## U10 — versioned adapter descriptor and generated wrapper (bounded start)

U10 depends on U07/U08, which do not exist, so this patch is the part that
stands on its own: the descriptor schema, its canonical text form, and a
wrapper generator whose output is actually compiled. Admission side-effects
(provider digests, modhost checks) are not in this slice.

### What changed

| Path | Change |
|---|---|
| `umbrella/src/interface.rs` | **new.** `DESCRIPTOR_SCHEMA = 1`, `ADAPTER_ABI_VERSION = 1`, `Scalar` (the eight scalar classes), `Adapter { schema, abi_version, symbol, target, params, returns }`, `validate`, canonical `descriptor_text`/`parse_descriptor`, and `render_wrapper`, which emits a `#[no_mangle] extern "C" fn <symbol>(word0: u64, …) -> u64` that decodes each argument with the bridge adapters, calls the native function with its real typed signature, and encodes the result. Unsupported types (`Span`, records, references) are refused with guidance; `Unit` in either position is refused because it has no word. |
| `umbrella/src/lib.rs` | `pub mod interface;` |
| `umbrella/tests/fixtures/adapters/rs_scale.{descriptor,wrapper.rs}` | golden descriptor and wrapper, regenerable with `UPDATE_GOLDEN=1`. |
| `umbrella/tests/interface.rs` | **new** 5 tests: the descriptor's encoding version equals the bridge's, the golden descriptor roundtrips byte-identically, the generated wrapper **typechecks with `rustc` against the bridge rlib**, a wrapper whose call drops an argument **must fail** to compile (the control), and a mismatched encoding version cannot render. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U10 descriptor + generator | ABI03, API03 | started (schema + generator + typecheck) | git `7f094b5a2457`; rustc 1.99.0; umbrella `86ff19e4…` | `cd umbrella && cargo test --offline --test interface` → 5 passed (the typecheck runs `rustc --emit=metadata` against the bridge rlib); `cargo test --offline --lib interface` → 7 passed; harness case `SUITE_UMBRELLA_INTERFACE` pins the 5 | the descriptor text is canonical and roundtrips byte-identically; the generated wrapper is compiled by rustc, not merely compared as text; the deliberately broken wrapper (one argument instead of two) is rejected with E0061, so the typecheck can fail; an `abi_version` of 99 is refused with the version named; `Span` is refused with "only scalars cross a descriptor … need a buffer or a versioned layout" | no compiler emission (CPS/`--emit-cps` does not carry a descriptor), no provider digest, no `modhost` admission check, no generation of Austral declarations, and no runtime wiring: the wrapper exists as generated source plus goldens. Lifetimes, variadics, aggregates and non-scalar returns are refused rather than supported. The typecheck depends on `umbrella/target/debug` artifacts, so it is a build-shape check in the dev profile only. |

## U11 — versioned scalar adapters (bounded start)

U11 depends on U10, which does not exist yet, so this patch is the part that
can stand alone: the **definition** of how Int32, Bool and Float64 become
words and back, versioned and tested against independently compiled Rust
calls. The compiler still refuses those signatures, because the native call
they would produce is exactly the guess U04 banned.

### What changed

| Path | Change |
|---|---|
| `safestos/cranelift/src/adapters.rs` | **new.** `SCALAR_ABI_VERSION = 1`, `ScalarType::{Unit,Bool,I32,U32,I64,U64,F32,F64}`, `ScalarValue`, `encode`/`decode`, checked `narrow_i64`, and `AdapterError` that names the type and the offending word. Integers are extended on the way out (sign for I32, zero for U32) and **checked** on the way in; `Bool` is a tag and only 0/1 are valid; floats are **bit-preserving** (`to_bits`/`from_bits`, never an `as i64` cast) so `-0.0`, infinities and NaN payloads survive; `Unit` has no word at all. |
| `safestos/cranelift/src/adapters.rs` (C ABI) | `au_scalar_abi_version`, `au_scalar_encode`, `au_scalar_decode`, `au_scalar_type_tag` — the encoding across the bridge's C surface: numeric type tags 0–7, bit-pattern payloads, refusals via the last-error channel that never write their output pointer. Generated wrappers may call these instead of linking Rust enums. |
| `safestos/cranelift/src/lib.rs` | `pub mod adapters;` |
| `safestos/cranelift/tests/scalar_abi.rs` | **new** 6 tests of the exported surface: version, tag roundtrip, integer extension rules, bool tags, float bit patterns and garbage refusal, Unit and null-output refusal. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U11 scalar codec | ABI04, ABI05 | implemented (definition + tests only) | git `7f094b5a2457`; rustc/cargo 1.99.0; crate `safestos/adapter-rt` (extracted from `safestos/cranelift` by U10b) | `cd safestos/adapter-rt && cargo test --offline --lib adapters` → 9 passed; `cargo test --offline --test scalar_abi` → 6 passed; harness cases `SUITE_ADAPTERS` (9) and `SUITE_SCALAR_ABI` (6) pin both | each scalar roundtrips through `encode`/`decode` **and** agrees with a direct call to a rustc-compiled `extern "C"` function (`i32*3`, `!bool`, `f64/2`, `mixed(i32,f64)->f64`); `-0.0` encodes as `0x8000…`, a NaN payload survives bit-for-bit and is explicitly asserted **not** equal to `x as i64`; bool tag 2, Int32 with garbage in the upper half, Nat32 with a bit above 31, Float32 with high bits and Unit-with-a-word are all refused with the type named; `narrow_i64` refuses out-of-range values instead of truncating | **not wired to any call path**: `lib/TypingPass.ml` still rejects Int32/Bool/Float64 at `rs_*` imports, and the bridge's entry path still admits only Int64, because a direct native call to a float-register ABI is the bug. Re-admission needs U10's versioned descriptor plus a generated wrapper that uses these adapters (U11 step 1's "generated adapter" half). No CPS opcode, `Cps_codec`, `ISA_REGISTRY` or corpus change is involved, so U11 step 3 is vacuously satisfied here. F32 arithmetic is only tested through the bit roundtrip, not a native `f32` call. The adapter is exposed across the C ABI (`au_scalar_*`) but the compiler and entry admission still do not use it. |

## U06 — bounded child processes (bounded start)

This patch is bullet 2's execution half and the deadline the plan asks for; the
private staging directory (bullet 1) is not in this slice.

### What changed

| Path | Change |
|---|---|
| `umbrella/src/process.rs` | **new.** `run(Command, Duration) -> Outcome { exit, stdout, stderr, timed_out }`: the child is spawned in its own process group (`process_group(0)`), stdout and stderr are drained by two reader threads so a noisy child cannot deadlock a pipe, `try_wait` is polled against the deadline, and on expiry the **group** is killed (`kill(-pgid, SIGKILL)`) and the leader reaped. `Exit::Code` and `Exit::Signal` are distinct outcomes; spawn and I/O failures are separate `ChildError` variants. |
| `umbrella/src/main.rs` | the front-end call goes through `process::run` with `FRONT_END_DEADLINE` (300 s); a timeout reports "exceeded its deadline and was killed with its process group" and the captured streams, and a non-zero/signal exit is reported with its `Exit` value. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U06 bounded child | RUN01, RUN03, BLD07 | started (deadline + group + reaping) | git `d2225612`; umbrella `86ff19e4…` | `cd umbrella && cargo test --offline --lib process` → 6 passed; harness case `SUITE_PROCESS` pins those 6; live demo still prints `RESULT -1781872834555808882` | a child writing 1 MiB to each stream is captured in full (no deadlock, nothing truncated); a hanging child is killed at the deadline with `Signal(SIGKILL)` and the call returns in well under 10 s; a helper that spawns a `sleep 60` grandchild leaves **no live grandchild** after the group kill (checked via `/proc/<pid>/stat`: gone or a zombie); exit 3 and `SIGABRT` are different outcomes; a missing program is `ChildError::Spawn` not a fake exit | no private per-build staging directory yet (bullet 1), no deadline on `cargo build`/`cargo metadata` (a build is legitimately slow), no environment allowlist policy in this module, and no readiness-event protocol — the tests use a bounded wait on `/proc`, not sleeps. `verify-invariants` still shows the W9.3 Lean/MM0 failures noted earlier, untouched here. |

## U07 — fail-closed compile-only CPS artifact (bounded patch)

This patch adds the additive emit-only compiler path and the host-side artifact
contract. The prototype path (`--use-cps-jit` without `--emit-cps-only`) is
unchanged, including its `Jit_compile_failed` refusal.

### What changed

| Path | Change |
|---|---|
| `lib/Compiler.ml`, `lib/Compiler.mli`, `lib/Compiler_cps.ml` | `emit_cps_only` ref and a separate branch in `compile_mod`: it runs `Compiler_cps.compile_module_cps`, writes the descriptor and CPS artifacts, and returns **before** `CamlCompiler_rust_bridge.initialize()` / `compile_binary`. An empty function list, a missing `--emit-cps`, an adapter write error and any lowering exception raise a compiler error; there is no C-backend fallback and no advisory environment in this branch. The normal path still prints `CPS JIT: Generated …` / `Emitted …` and still refuses an unresolved JIT symbol. `Compiler_cps.typed_exports` derives the functions/constants the lowering emits with their **wire** parameter/return types from the monomorphic module; the emit-only branch prints one tab-separated `CPS JIT: export\t<name>\t<params>\t<return>` line per export, so names with spaces/parentheses (monomorphs) remain unambiguous. |
| `lib/CliParser.ml`, `lib/CliParser.mli`, `lib/CliEngine.ml` | `--emit-cps-only` (bare bool). It is refused without `--emit-cps` and without `--use-cps-jit`, and is advertised in `compile --help`. `test/CliParserTest.ml`'s expected record carries the new field. |
| `umbrella/src/staging.rs` | **new.** A fresh private directory per run (`create_dir`, never reuse an existing path), a `fresh_path` refusal for pre-existing outputs, and removal on drop unless `retain()` is called. `cargo` staging is not moved here yet (U06 bullet 1 remains partly open). |
| `umbrella/src/frontend.rs` | **new.** `compile(austral, modules, liquid_required)`: runs `--emit-cps-only`, removes `CPS_JIT_ADVISORY` from the child environment, sets `AUSTRAL_LIQUID_REQUIRED=1` only when required (and removes an ambient value otherwise), and passes **no** `--allow-all`. It takes the **last** `CPS JIT: Generated <n> functions (<m> bytes)` line (a prefix compiles each module, and the last one is what survives the overwrite) and requires `n > 0`; requires every `Emitted CPS binary to <path>` line to name the staged path; and requires an existing non-empty file whose length equals `m`, plus an adapter document. Typed exports are parsed from the tab-separated lines into `Export { name, params, returns }`, require known CPS wire types, deduplicate identical declarations and refuse one name with two signatures. Failures are refusals, not warnings. `Artifact` carries source modules, module names, typed exports, CPS bytes, its sha256, the function count, the adapter document, the liquid mode and any `liquid:` notes. `digest` hashes all module CPS length-prefixed. Unit tests cover a complete acceptance, absence of `--allow-all`/advisory, liquid threading, missing/empty/zero-function/short-write/non-zero/foreign-path children, a missing export list and a same-name signature collision. |
| `umbrella/src/main.rs`, `umbrella/src/cli.rs`, `umbrella/src/lib.rs` | Stage 3 loops prefixes through `frontend::compile` instead of a `$TMPDIR/umbrella-<pid>.cps` file and the advisory opt-out. A new `--liquid-required` umbrella flag threads the requirement. The artifact digest, function count, module names and liquid mode are printed and emitted as one JSON `artifact` event. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U07 steps 1–3 (compile-only artifact + strict front-end) | CPS01/CPS02/CPS05–CPS07 | implemented with gaps | git `1bd6fee3` + this dirty patch; OCaml 5.5.2/dune 3.23.1 in `nix develop "git+file://$PWD#ocaml"`; umbrella is `umbrella/src/{frontend,staging,main,cli}.rs` | `dune build lib/ bin/ test/` → exit 0. Real fixture: `./_build/default/bin/austral.exe compile test-programs/suites/019-extern-rust/010-jit-unresolved-symbol/Test.aum --use-cps-jit --emit-cps-only --target-type=tc --emit-cps=_build/u07/out.cps --emit-adapters=_build/u07/out.adapters` → exit 0, `CPS JIT: module Test`, `Generated 1 functions (182 bytes)`, `CPS JIT: export<TAB>main<TAB><TAB>Int64`, `Emitted CPS binary to _build/u07/out.cps`; files `out.cps` 182 B and `out.adapters` 241 B; the stderr has **no** `functions compiled` and **no** `Compilation error`. `examples/memory-ops` additionally reports `export<TAB>monomorph_(Id.MonoId 15)<TAB>Int64<TAB>Int64`, proving a space-bearing monomorph name survives the tab format. Same module on the unchanged path (`--use-cps-jit --allow-all --emit-cps=…`) → exit 255 with the unresolved `rs_absent_word` error. `--emit-cps-only` without `--emit-cps` / without `--use-cps-jit` refuses with the named message. `CliParserTest.exe` → 4 tests OK. Rust: with the bridge's kernel feature temporarily disabled (and restored), `cargo test --offline --lib` → **98 passed, 0 failed** (including 11 frontend + 2 staging tests) and umbrella entry/cli/policy/linking → **5 + 6 + 6 + 1 passed**. | A lowering that the JIT cannot resolve still produces a CPS artifact in emit-only mode, because the bridge is never initialized or asked to compile it; the same bytes on the runnable path still fail closed. No `--allow-all` is passed by the umbrella, and the child environment proves the advisory opt-out is absent. The artifact now names every typed export the lowering actually produces, with wire types and no first-wins on a name collision. | The **default-feature** Rust build/test is still blocked in the sibling `../unfer` checkout, which is mid-merge with conflict markers in `unfer_consensus/src/lib.rs` (pulled in by `unfer_ffi` → bridge default `unfer-kernel`); the 98-test run above proves the new code typechecks and its tests pass, but not the production feature set. `front_end` still takes the adapter document from the last prefix; `cargo build` does not use private staging; `CliEngineTest` still fails its pre-existing mlir help expectation (`One of exe, tc, c, wgsl` vs the shipped `mlir`), unrelated to this patch. |

**Full-suite note.** `dune runtest test` on this host reports 9 `LiquidVCTest` failures with `compiling … failed (exit 127)` — the `.#ocaml` shell ships no prover/checker for that suite. That is the documented shell limitation, not a U07 result. `make all` is blocked before dune by `check-bridge-fresh` (`safestos/cranelift/src/adapters.rs` is newer than the existing `.so`), so the direct `dune build` above is the measured compile.

## U08 — explicit provider binding and loaded-library ownership

This patch replaces the project path's `dlopen` + `dlsym(RTLD_DEFAULT)` symbol
lookup with an explicit admission step. The no-project DenyAll path keeps the
prototype's global mapping, because it has no declared provider identity to
bind.

### What changed

| Path | Change |
|---|---|
| `umbrella/src/provider.rs` (new) | `ProviderSet::load(paths, declared)` rejects an empty provider/export set and repeated paths (textual and canonical, so a symlink is not a second provider); resolves each declared name with `dlsym` scoped to **that** mapped image; requires exactly one definition; rejects reserved `au_`/`__`/`uk_`/`uz_` names; checks the bridge's existing static registry for a same-name/different-address collision; and only then registers the selected addresses via `register_static_symbol`. A separate `select_from` makes the duplicate/missing/load-order rule testable without shared libraries. Handles are retained in `ProviderSet` and never `dlclose`d: JIT code bakes the addresses, so unmapping would invalidate live pointers/handles/callbacks. |
| `umbrella/src/main.rs` | Stage 2 uses `ProviderSet::load` for a project run. The built cdylib (or the single declared prebuilt provider) is the admitted image; the declared set is `trusted.exports` plus any granted `rs_*` symbol the library actually exports (adapter/bridge grants are left to their own resolution). Refuses more than one provider library (the project schema pins one artifact identity); refuses an empty declaration. Keeps the set alive to the end of `main` and reports the admitted export names. The no-project path still maps globally. |
| `umbrella/tests/entry.rs` | The U07 fake front-end now emits the completion/emitted-path lines the strict frontend requires. Adds `two_provider_libraries_are_refused_before_mapping`. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U08 steps 1–3 (explicit provider + lifetime) | LNK01–LNK04, AUT05 | implemented with gaps | git `1bd6fee3` + this dirty patch; `umbrella/src/provider.rs`; bridge seam `register_static_symbol` / `austral_register_static_symbol` (already covered by `safestos/cranelift/tests/static_seam.rs::late_registration_is_refused`) | Reduced-feature Rust config (kernel feature off because the sibling `unfer` checkout is mid-merge), restored afterwards: `cargo test --offline --lib` → **95 passed, 0 failed** (9 provider tests); `cargo test --offline --test entry --test cli --test policy` → **5 + 6 + 6 passed**; `cargo check --offline --bin umbrella` → 0. The real-library test compiles two C shared objects both exporting `rs_umbrella_pick`, preloads the first `RTLD_GLOBAL`, admits the second, and observes `2` (the exact handle's address, not load order); admitting both refuses `defined by more than one admitted library`. Entry test: two providers in `load.providers` → exit 1 with `declares 2 provider libraries`, no `RESULT`. Provider unit tests cover reserved names, missing exports, duplicate declarations/paths and a same-name/different-address static-registry collision. | A granted `rs_*` export is resolved from the exact admitted image before JIT initialization, so a preloaded same-named export cannot win that JIT import; the name-based call gate is unchanged, and registration alone grants nothing. | The provider is now mapped `RTLD_LOCAL` and the adapter crate links it explicitly (U10 follow-on), so the previous global-scope adapter caveat no longer applies. The multi-provider in-process profile is refused rather than bound (needs per-provider ABI records). The default-feature Rust build still cannot run here because of the external `unfer` merge conflict; the test run is reduced-feature. |

## U09 — per-instance authorization context (bounded start)

D08 already gave the bridge immutable instance identities and a caller stack,
but `check_instance_call` still asked the process-global **merged** manifest. A
reload that named the same module merged its grants into the old set, so a
narrowed policy retained the earlier permissions. This patch snapshots the
policy into the instance.

### What changed

| Path | Change |
|---|---|
| `safestos/cranelift/src/auth.rs` | `InstanceContext.policy: Option<Arc<ManifestAuthEngine>>`; `bind_instance_with_policy` and `bind_instance_with_identity` bind a context with a parsed manifest snapshot and the delegating **user**; `replace_policy` builds the same identity with a different snapshot for a reload's compile scope; `rebind_instance_with_policy` installs the replacement (and the old `rebind_instance` preserves the existing snapshot/delegator). `check_instance_call` consults the instance snapshot when present and falls back to the global engine only for legacy contexts (`policy: None`). `ManifestAuthEngine::primary_principal` lets a host bind the manifest's module when it has no project document. Tests: A cannot use B's grant, a narrowed rebind refuses the old grant with `UK-4001`, and a user delegator is recorded without becoming the grant principal. |
| `umbrella/src/project.rs` | Optional `identity.user`. `deny_unknown_fields` accepts only `identity.user`, and an empty/whitespace user is a named validation error. |
| `safestos/cranelift/src/module.rs` | `load` binds with `bind_instance_with_policy(..., engine.clone())` before merging the engine globally. A hot-swap compiles under `replace_policy(current, new_engine)` — so a narrowing cannot have a call admitted by the old grants — and on success rebinds with the new snapshot. The existing failure paths still roll the global engine back and revoke the uncommitted instance. |
| `umbrella/src/main.rs` | `install_auth` returns the parsed `ManifestAuthEngine`; every run binds one instance with that snapshot (empty policy for an explicit DenyAll run), derives the module name from the project or manifest, records `identity.user` as the delegator, and enters the caller scope **before** JIT compilation. The capabilities block now installs into that same instance instead of binding a second one. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U09 step 1–3 (module/user/instance identity + effective grants) | AUT02–AUT04, LNK03 | started | git `1bd6fee3` + this dirty patch; reduced bridge features `cedar,tier1-rs` because the sibling `unfer` checkout is mid-merge | `cd safestos/cranelift && cargo test --offline --lib --no-default-features --features cedar,tier1-rs auth::tests` → **13 passed** (three new); `cargo check --offline --lib --no-default-features --features cedar,tier1-rs` → 0; umbrella `cargo test --offline --lib project::tests` → **8 passed** (identity parse + empty-user refusal); `cargo check --offline --lib --bin umbrella` → 0; `cargo test --offline --test entry --test cli --test policy` → **5 + 6 + 6 passed** | Two contexts bound with different snapshots each see only their own grant; a narrowed `rebind_instance_with_policy` refuses the removed grant with `UK-4001` while the replacement's remaining grant still works; the replaced instance is not live. A delegator (`did:unfer:alice`) is recorded and shown in the context label, but the grant lookup still uses the module, so the user neither gains nor moves a permission. Compilation runs inside the caller scope, so the gate resolves the instance's module rather than whichever manifest loaded last. | The per-instance policy is a grant snapshot, not a separate authorization engine/worker: a process that can call `rebind_instance_with_policy` is trusted to name the module/user. `capstd` operation authorization still uses its own `InstanceCaps` registry, and cross-instance **handle** owner tags are U13/U18. The global merged engine still exists for legacy callers and is merged on load, so it is not a containment boundary. No concurrent A/B calls or one-worker-per-generation invariant are exercised here. Default-feature Rust tests remain blocked by the external `unfer` merge conflict. |

## U10 follow-on — adapter/provider linkage, local scope

The U08 mapping was `RTLD_LOCAL`-safe for JIT imports but the adapter cdylibs
still had ordinary undefined `rs_*` references, so they needed the provider in
the global scope. This patch closes that gap for the driver path.

### What changed

| Path | Change |
|---|---|
| `umbrella/src/adapters.rs` | `AdapterCrate` records its exported symbols. `build_at`/`build_next_against` pass the admitted provider's **canonical absolute path** to `rustc` as a link input, so the crate gets `DT_NEEDED=/abs/path/libprovider.so` and the loader reuses the already-mapped image. `load_for_jit` maps the adapter `RTLD_LOCAL`, resolves each export through the adapter's own handle and registers it by address (refusing a same-name/different-address collision). `build_next`/`load` remain as the legacy global-scope path used by the reload tests. |
| `umbrella/src/policy.rs` | `dlopen_local` (RTLD_LOCAL) beside the existing global `dlopen`; both share one error-reporting path. |
| `umbrella/src/provider.rs` | Provider mapping uses `dlopen_local`; its docs now state the adapter-linkage half. |
| `umbrella/src/main.rs` | `build_adapters(adapters, provider)` uses `build_next_against(..., Some(provider))` and `load_for_jit`; the admitted `cdylib` is the link target. Module/README docs updated. |
| `umbrella/tests/linking.rs` | **new.** Builds a C provider exporting `rs_link_probe`, admits it locally, generates a scalar adapter, links it against that provider, maps it locally, and calls the adapter's exported symbol: it returns the provider's `7`. Without the link, the local adapter `dlopen` fails. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U10 linkage (RTLD_LOCAL provider/adapter) | LNK01/LNK02, ABI03 | implemented for the driver path | git `1bd6fee3` + this dirty patch; reduced bridge features `cedar,tier1-rs` because the sibling `unfer` checkout is mid-merge | `cargo test --offline --test linking` → **1 passed**; `cargo test --offline --lib` → **96 passed**; `cargo test --offline --test entry --test cli --test policy` → **5 + 6 + 6 passed**. The test's provider C source and adapter both map locally; the adapter's `rs_link_probe__adapter` returns `7`. `readelf -d` of the built adapter records the absolute provider path as `NEEDED`, and a probe host confirmed the loader reuses the existing mapping (one `libp.so` object) rather than loading a second copy. | The admitted provider's address, the adapter's calls and the JIT-visible adapter symbol all come from named handles/registrations, not `RTLD_DEFAULT`. A preloaded same-named export cannot answer for the provider call. | The legacy `build_next`/`load` path (used by the existing reload tests) still maps globally and intentionally leaves the references unresolved; only the driver uses the linked-local path. The adapter crate links the provider by absolute path, so moving the provider file after the build would break the adapter load. Reload/bind tests have not been rerun through the local path. Default-feature builds remain blocked by the external `unfer` conflict. |

## U10 — typed artifact pins and adapter data in the event

The link half above bound the provider and adapter images. This half binds what
flows through them: the module's exact typed signatures and the compiler-emitted
adapter descriptor document are now pins in the same `trusted` record, checked
before any descriptor-driven native work.

### What changed

| Path | Change |
|---|---|
| `umbrella/src/project.rs` | `TrustedArtifact` gains `signatures` (`[{name, params, returns}]`) and an optional `descriptor_sha256`. Both are optional for existing documents; when present, signatures are exact, names are unique, and the digest must be 64 hex digits. Nested unknown fields are named as `trusted.signatures[i].<field>`. |
| `umbrella/src/trust.rs` | `sha256_bytes`; `verify_signatures` compares the artifact's typed exports to the pin as an exact set (missing, extra, renamed, retyped or changed-arity all refuse with the name and both signatures); `verify_descriptor` hashes the emitted document; `verify_artifact` runs both. An absent pin is not a claim, so it is not a refusal. |
| `umbrella/src/main.rs` | The merged typed exports and the last prefix's descriptor document are verified against the project pin **before `ProviderSet::load`**: the provider identity checks still run before the front-end, but the mapping itself waits for the typed gate, so a refused contract never runs a provider initializer. After a successful artifact, `--emit-trust-record <path>` writes the pins `trust::trust_record` derives (signatures sorted by name, plus `descriptor_sha256`) as a fragment for the project's `trusted` block. The `artifact` JSON event carries `exports`, `adapters` (`kind` and `abi_version` as separate fields beside `symbol` and the canonical `descriptor` text) and `adapters_sha256`, alongside the CPS digest. |
| `umbrella/src/cli.rs` | `--emit-trust-record <json>`: single-valued, non-empty path, refused twice like any other single-valued option. |
| `umbrella/tests/entry.rs` | Five new cases: a pinned signature with a different arity is refused before `RESULT`; a wrong `descriptor_sha256` is refused before native work; both refusal cases also assert the stageprobe's `stages.log` holds no `load` marker (the probe appends it only when the cdylib's initializer runs); the artifact event's `exports`, empty `adapters`, and `adapters_sha256` are asserted; and a successful run's `--emit-trust-record` file carries the admitted `compute() -> Int64` signature and `sha256("")` descriptor pin. |

### Ledger

| Task/substep | Case IDs | Status | Source/tool/feature identity | Command and evidence | Oracle/result | Remaining limits |
|---|---|---|---|---|---|---|
| U10 typed signatures + descriptor/provider digests, generated trust record, contract-before-mapping | ABI03, ABI06, API03 | implemented for the driver path | this dirty patch; `umbrella/src/{project,trust,main,cli}.rs`; `umbrella/tests/entry.rs`; reduced bridge features `cedar,tier1-rs` because the sibling `unfer` checkout is mid-merge | Reduced-feature `cargo test --offline --lib` → **105 passed, 0 failed** (new trust/project/cli cases included); `cargo test --offline --test entry --test cli` → **9 + 6 passed**. The pin tests use a real stageprobe cdylib and the real `umbrella` binary: a signature pinned as `compute(Int64) -> Int64` against an artifact exporting `compute() -> Int64` exits 1 with `trusted signatures refused` and no `RESULT`; a `descriptor_sha256` of all zeroes exits 1 with `trusted descriptor refused` and no `RESULT`; the success event reports `exports[0].name == compute`, `adapters == []`, and `adapters_sha256 == sha256("")`; a successful `--emit-trust-record` run writes a JSON fragment whose signature and digest pins parse back as the project's `trusted` fields; and both refusal tests leave the provider fixture's `stages.log` without `load`, which is the regression that the mapping used to print before the pins were checked. | A caller can pin an exact export name, parameter list and return type, and the compiler's adapter contract, before the artifact is used, and can generate those pins from an admitted run instead of copying them by hand. The provider bytes are still checked by D09's `library_sha256` before `dlopen`; the descriptor is checked after the front-end but before any wrapper is built or loaded, because the descriptor only exists then. Provider mapping now follows that check, so a tampered contract cannot run a provider initializer. | Signature pins cover CPS wire types, not source-level Austral types; the descriptor pin is exact bytes of the last prefix's document, so a change in meta-comment text also refuses. Provider and descriptor pins are not signatures over the provider's behaviour. Default-feature Rust verification remains blocked by the external `unfer` conflict. |

## W9.3 gate run in the lean shell — blocked, results recorded

Attempted exactly as documented:

```bash
nix develop "git+file://$PWD#lean" -c python3 --version && \
nix develop "git+file://$PWD#lean" -c bash scripts/verify-invariants
```

**The shell does not build on this host (2026-11-17).** Nix fails while
realising `lean4export-4.30.0`'s pinned source:

```
error: hash mismatch in fixed-output derivation '…-source.drv':
         specified: sha256-LysjGOikBaaOdZdwxA+RwzfnQweTaU3kpFuWc6LxmXc=
            got:    sha256-kg0XW1HTJplBHznI4FM9KxSZIuQ/5P0IILp3FjDRXJA=
error: Cannot build '…-lean4export-4.30.0.drv'  (1 dependency failed)
error: Cannot build '…-nix-shell-env.drv'
```

So no shell command runs: there is no `lean` 4.30.0, no `lean4export`, and no
`mm0` from the flake. Fixing it means re-pinning the exporter's source hash in
`flake.nix` — an owner decision about the proof toolchain, not a test fix, so it
is recorded here instead of changed.

**Bare-shell fallback (what this host can measure).** `lean` resolves to host
elan **4.33.1**, `lean4export` is absent, `mm0-c`/`mm0-rs` are absent.
`bash scripts/verify-invariants` gives **112 passed, 17 explained gaps, 8
failed**. Nineteen W9.3 checks pass, including the toy model's counts (28
theorems / 20 axioms), the citation digests, the witness agreement and the
mutation controls. The 8 failures are:

| W9.3 check | Why it fails here |
|---|---|
| load/store are refuted as the model's `execute_LOAD`/`execute_STORE` | needs the pinned `$RISCV_MEMORY_MODEL` (flake lean shell, Sail build) |
| the memory projection is stated as vocabulary, accepted by `mm0-c` | `mm0-c` absent |
| the toy projection's theorems check without `sorry` | `mm0-rs` absent |
| the toy's proofs depend on its axioms (mutating one refuses them) | `mm0-rs` absent |
| a Lean development proves the same axioms | `ToyWitness.lean:628:70: error: failed to synthesize` — elaboration under host Lean **4.33.1**, not the pinned 4.30.0 |
| every Lean declaration rests on Lean's standard foundation only | axiom audit reports `[(0 (1 0) 1) ]` outside `{propext, Classical.choice, Quot.sound}` under 4.33.1 |
| the no-sorry scan refuses an injected `sorry` that Lean itself accepts | depends on the Lean run above |
| the no-sorry scan does not count banned words inside comments | depends on the Lean run above |

**Conclusion recorded:** the W9.3 proof-of-record results are **not** produced by
this host. The 8 failures are consistent with the missing pinned toolchain
(4.30.0 + `lean4export`, `mm0-c`, `mm0-rs`, Sail model) rather than with the
artifacts, and the earlier W1/W9 failures were separately traced to a stale
root `libaustral_cranelift_bridge.so` (July) and fixed. W9.3 must be re-run in
CI or after the `lean4export` pin is refreshed; nothing here claims it passes.

## U11 admission — scalar imports now call the generated adapter

The U04 transport restriction is replaced by adapter-mediated admission.

| Path | Change |
|---|---|
| `lib/TypingPass.ml` | `is_transport_word_parameter` / `is_transport_i64_result` and the `rust_interop_transport` rejection are gone: `Bool`, `Int32`/`U32`, `F32`/`F64` parameters and results are admitted. The buffer-protocol shape check (`rust_ownership_shape`) still refuses aggregates, and `is_adapter_protocol_type` refuses the scalars the adapter ABI has no encoding for (`Int8`/`Int16`/`Nat8`/`Nat16`/`Index`/`ByteSize`) with `rust_adapter_unsupported` — those used to typecheck and then lower to an `<name>__adapter` symbol no wrapper could implement, so the failure surfaced as a JIT `can't resolve symbol` (and, because a JIT error is only printed while the C output is still produced, with exit 0). Fixture: `test-programs/suites/019-extern-rust/008-adapter-unsupported-scalar`. The same reasoning refuses a byte buffer in an *adapter-mediated* signature (`rust_adapter_buffer_unsupported`): the descriptor has no length/capacity/provenance layout yet, so `Compiler_cps` could not describe it. The word-native shape is unchanged — `rs_checksum(buf: Address[Nat8], len: Int64): Int64` still typechecks, emits exactly `rs_checksum` and yields an adapter document with no descriptors. Fixture: `test-programs/suites/019-extern-rust/009-buffer-needs-adapter`. **Superseded by U12's mediation** (see that section): a byte buffer now always emits `<name>__adapter` plus a descriptor, whatever the word widths. |
| `lib/Compiler_cps.ml` | `foreign_needs_adapter` decides per `MForeignFunction` signature: if every parameter is `Int64`/`Nat64`/address/pointer and the result is `Int64`/`Nat64`, the call keeps the declared external symbol (unchanged word-native path); otherwise the lowered symbol is `<ext_name>__adapter`. Hence a float-register or narrow-integer call can only ever name the wrapper. |

**Evidence (measured, emitted CPS).** A module declaring and calling
`rs_narrow(width: Int32): Int64` compiles and emits CPS containing exactly
`rs_narrow__adapter` (no `rs_narrow`):

```
$ ./austral compile M.aum --entrypoint=M:main --use-cps-jit --allow-all \
      --target-type=c --emit-cps=M.cps --output=M.c
CPS JIT: Generated 1 functions (126 bytes)
panicked: can't resolve symbol rs_narrow__adapter
$ strings M.cps | grep -o 'rs_narrow[a-z_]*' | sort -u
rs_narrow__adapter
```

That is the fail-closed admission contract: the module typechecks, and it
**cannot** be loaded unless the generated wrapper is present, because the raw
symbol is never requested. With `umbrella/tests/fixtures/adapters/rs_scale`'s
wrapper compiled in, the same shape executes through `au_scalar_*`.

**Test-suite fallout (recorded honestly).** The two U04 fixtures
`019-extern-rust/008-transport-narrow-parameter` and `009-transport-float-result`
asserted the *rejection* this patch removes; with scalars admitted they compiled
and linked against a nonexistent `rs_narrow`, so they were deleted rather than
kept as unconditional passes. `test-programs/runner.py 019` is now **6/6 PASS**
(002–007). The runner has no per-fixture C stub support, so a success fixture
for a foreign symbol is not expressible there; the admission evidence above is a
compiler-level check, and an executing adapter fixture belongs with the U10/U11
integration work.

**Checks run:** `nix develop "git+file://$PWD#ocaml" -c make all` exit 0;
`LD_LIBRARY_PATH=$PWD:$PWD/safestos/cranelift/target/release python3
test-programs/runner.py 019` 6/6 PASS (the runner execs `./austral`, so the
bridge `.so` must be on the loader path; without it every fixture fails on the
loader, which is an environment fault and not a compiler result).

`make test` first failed two cases and both were fixed at the cause, in the
tree rather than in the assertions: `GpuWgslTest`/`GpuFrontendTest`/
`GpuSubsetTest` read `examples/gpu/pointwise/*` by repository-relative path,
which dune never stages — the stanza now lists them in `(deps …)` and the tests
resolve them through `TestUtil.fixture`, which walks up to the staged copy; and
`CliEngine:5` still expected the pre-GPU target sentence `One of \`exe\`, \`tc\`,
\`c\``, while the help — correctly — advertises the shipped `wgsl` as well, so
the expectation was updated to the parser's real vocabulary. `make test` now
exits 0.

## U11 — the CPS lowering emits the adapter descriptor (*pinned golden*)

The descriptor is now produced by the compiler, not typed by hand: the CPS
lowering knows exactly which foreign calls need a wrapper and what their
scalars are, so it is the only side that can state the contract.

| Path | Change |
|---|---|
| `lib/Compiler_cps.ml` | while lowering, each `rs_*` signature that is not word-native is recorded (`required_adapters`) and mapped to `<ext_name>__adapter`. `adapter_descriptors_text` renders them in the canonical form of `umbrella/src/interface.rs`: header comment, then one block per adapter (`schema 1`, `abi scalar 1`, `symbol`, `target`, `params A,B`, `returns R`), **sorted by symbol**, blocks separated by a blank line. `write_adapter_descriptors` writes it. A signature the schema cannot express (e.g. a buffer parameter beside a scalar result) is an error, never a guessed layout. |
| `lib/Compiler.ml`, `lib/CliParser.ml{,i}`, `lib/CliEngine.ml` | new `--emit-adapters=<path>`; refused with `--target-type=wgsl` like `--emit-cps`, and listed in the compile help. |
| `test-programs/adapters/rs_scalars.aum` | golden fixture: `rs_scale(Float64, Int64) -> Float64`, `rs_narrow(Int32) -> Int64`, `rs_toggle(Bool) -> Bool`, plus `rs_word_native(Int64) -> Int64` which must produce **no** descriptor. |
| `test-programs/adapters/adapters.golden` | the pinned text. |
| `scripts/check-adapter-descriptors` | re-emits and diffs byte for byte; exit 0 exact match, 1 diff, 2 cannot measure (no compiler binary / fixture / compile failure). Wired into `scripts/verify-invariants` as `U11: the CPS lowering's adapter descriptors match the golden`, with 2 reported as a gap. |
| `umbrella/tests/interface.rs` | `the_compilers_emitted_descriptors_parse_here` reads the same golden and parses every block with `Adapter::parse_descriptor`, asserting the symbol order, `<target>__adapter` naming, schema/abi versions and `rs_scale`'s `(F64, I64) -> F64`. The golden is therefore pinned from both languages: the compiler must keep emitting it, and the generator must keep being able to read it. |

**Measured.** `./scripts/check-adapter-descriptors` → `[pass] 3 descriptor(s)` on
two consecutive runs (byte-stable). `cargo test --offline --test interface` →
**6 passed** (pin raised from 5 in `scripts/test-umbrella`).
`verify-invariants` → **113 passed, 17 explained gaps, 8 failed**; the 8 are the
known W9.3 toolchain failures (no `mm0-c`/`mm0-rs`, host Lean 4.33.1, no Sail
model), unchanged by this patch. The gate's file had arrived from an upstream
merge carrying conflict markers (`<<<<<<< HEAD` around the W3 `_plan_file`/
`_appr_root` declarations, which are already defined above that block); the
stale hunk was dropped and the script parses again — same 113/17/8 figures
before and after that repair.

**Regression found and fixed while measuring.** The first version redirected
*every* non-word-native foreign import to `__adapter`, which broke
`examples/ffi`'s C import `putchar(Int32)`: no generated wrapper exists for a C
ABI, so the module stopped compiling (the gate reported `cps-corpus: [gap]
examples/ffi compiled no function`). Adapter mediation is now scoped to `rs_*`
imports — the Rust-interop contract — and the gap disappeared.

### U11.2 — the wrapper's *values*, measured against direct Rust calls

`umbrella/tests/scalar_roundtrip.rs` turns the descriptor into a running pair: it
writes a Rust library that exports the five declared targets (`#[export_name]`,
because the wrapper declares the same names in `extern "C"`), appends the wrapper
`render_wrapper` generates for each descriptor (one module per wrapper — the
generator writes a file per adapter, and each starts with the same `use`),
compiles the lot into a `cdylib`, loads it with the platform loader, and calls
both sides: the target as Rust declares it (`f64`, `i64`, `bool`) and the
wrapper with `u64` words built by the bridge's own `encode`.

Every result is compared **by bits**, and the cases are chosen so a plausible
wrong encoder fails: `-0.0` (a numeric cast drops the sign), `rs_sub` called with
both orders (a commuted pair returns a different value), `0.0/0.0` and
`1.0/0.0` (NaN and infinity survive the word), `rs_narrow(-7)` (a negative
`Int32` sign-extends), and `rs_toggle(true)` (a `Bool` word is 0 or 1). NaN is
compared to the direct call's bits rather than a constant, because the payload is
the implementation's and the claim is only that the word carries it.

The second test is the failure oracle: a wrapper whose result leaves through
`result as i64 as f64` still compiles and still returns `-10.0` for
`rs_scale(-2.5, 4)`, and loses only the sign of zero — so the bit assertion is
what has to catch it, and the test pins that the mutation really does return
`+0.0` (otherwise the control has stopped discriminating).

**Measured.** `scripts/test-umbrella --case SUITE_UMBRELLA_SCALARS --case
SUITE_UMBRELLA_INTERFACE` → 2/2 pass (2 and 6 tests); the harness counts are
pinned in the same `SUITES` table.

### U11.3 — the build consumes the descriptor

`umbrella` no longer asks a second time what the compiler already knows. The
front-end is invoked with `--emit-adapters=<tmpfile>`, and
`Adapter::parse_descriptors` reads the whole document: blocks are blank-line
separated, `#` lines are comments, a duplicate symbol is refused, and a
document with no adapters is a real state — the module needs none. The parse is
the same code the golden test uses, so the emitter's output has exactly one
reader in the tree.

Stage 3.5 then does the work the descriptor names: `build_adapters` renders one
wrapper per adapter with `render_wrapper`, writes them into a scratch crate,
links it against the bridge **rlib** found beside the umbrella executable, and
`dlopen`s the result (`RTLD_NOW|RTLD_GLOBAL`) *after* the module's own cdylib,
so the targets are already resolvable when the wrapper's relocations are
processed. An empty descriptor prints `the module needs no scalar adapters`, so
the no-adapter case is stated rather than silently skipped — `Demo.aum`'s live
run reports exactly that and still returns its documented `RESULT`.

**Measured.** `cargo test --offline --test interface` → 7 passed (new
`a_document_with_a_repeated_symbol_is_refused`; pin raised 6 → 7);
`./target/debug/umbrella --manifest module.toml modules/Demo.aum` →
`umbrella: the module needs no scalar adapters` then
`RESULT -1781872834555808882`.

### U11.4 — the live JIT path, and the float word

`scalar_roundtrip.rs`'s third test drives the real `umbrella` binary over
`modules/AdapterLive.aum`, whose eight externs are `Int32`, `Bool`, two `Float64`,
two `Float32` and (since the unsigned leg) `Nat32`/`Nat64` signatures — none
word-native, so all go through `<target>__adapter`. The test builds the target
crate, grants the eight adapter symbols in a manifest, and asserts the `RESULT`,
the `built and loaded 8 adapter wrapper(s)` line naming each symbol, and that a wrong `--expect` fails (`compute`
returns `0` unless every mediated result is right, so the wrong-expectation run
is the oracle that `RESULT` is really the entry's). It needs the dune-built
`austral` front-end at the repo root and **fails** with that instruction when it
is absent, rather than skipping.

**Measured.** `cargo test --offline --test scalar_roundtrip` → 3 passed;
`scripts/test-umbrella --case SUITE_UMBRELLA_SCALARS` → pass, 3 tests (pin
raised 2 → 3).

**What it exposed, and the fix: `Float64` crossed as a rounded integer.** A first
version of the module also called `rs_scale_bits(2.5, 4)` and returned the bits
of the product. It returned `12`. That was not a wrapper bug: the CPS binary
carries one 64-bit literal and no float type, so `CpsGen.FloatLit` wrote
`Int64.of_float (Float.round f)` — `2.5` became the word `3` — and the adapter,
which correctly decodes its `u64` parameter as an `f64`, read
`f64::from_bits(3)`; `4 * that` is a denormal whose bits are exactly `12`.

The word a float needs in a one-word value model is its IEEE-754 bit pattern, so
`FloatLit` now writes `Int64.bits_of_float f`. Every `f64` has bits (NaN and
infinity included), which is why the out-of-range compile error that rounding
required is gone with it. The JIT needed no change: every import is declared
`(i64, …) -> i64` and every value is one word, so a float parameter was always
passed verbatim — only the literal was lying about the value. `AdapterLive.aum`
now takes a `Float64` parameter *and* returns one (`rs_scale` then `rs_bits`),
and the expected `0x4024000000000000` covers the literal, the `F64` parameter
decode and the `F64` result encode in one number that the old encoding could not
produce.

**`Float32` needed the literal narrowed, not a new opcode.** A Float32 word is
the f32 bits zero-extended (the ABI's `F32` decode refuses a word with bits above
bit 31), but `Mtast.MFloatConstant` is a string with no width and the typechecker
wraps a narrower literal in a cast, so every literal reached the CPS as an f64
bit pattern and the wrapper aborted with `0x3ff8000000000000 is not a valid
Float32 word`. `CpsGen.FloatLit32` writes `Int32.bits_of_float` under the same
`Int_lit` opcode (masked to 32 bits, since `Int64.of_int32` sign-extends), and
`Compiler_cps` emits it where the destination's declared type is
`MonoSingleFloat`: a call argument (the callee's parameter table), a local
(`MLet`/`MLetTmp` record their types), and a `return` (the enclosing function's
return type). The literal is looked for through casts, and only a literal is
narrowed — a Float32 returned by a foreign call is already the target's word.
`AdapterLive.aum` checks `rs_f32_bits(1.5)` = `0x3FC00000` (a literal written
straight into an argument) and `rs_f32_bits(rs_f32_scale(2.5, 1))` =
`0x40200000` (a literal in a Float32 local, then the parameter decode and the
result encode), both inside the module, before the Float64 leg returns.

**`Float64` arithmetic now lowers to bridge primitives.** The JIT's
`add`/`sub`/`mul` are integer operations and `trapping_arith_op` had already
turned `trappingSubtract`/`trappingMultiply` into the integer `Sub`/`Mul`
opcodes — on a float word that is arithmetic on two IEEE bit patterns, and the
multiply traps as integer overflow for perfectly ordinary values. `Compiler_cps`
now intercepts the four `TrappingArithmetic(Float64)` calls *before* that
fallback (the call node carries its result type, `MonoDoubleFloat`) and emits an
`App` to `au_f64_add`/`au_f64_subtract`/`au_f64_multiply`/`au_f64_divide`, the
same shape Int64 `+`/`/` already had. The four take and return the f64 bits in
the one-word model, are registered by `register_float_symbols` on every builder
(`cranelift_init`, the hotswap builder, `compile_cps_binary`), and are grant-free
because `au_` symbols are (`check_call_permission`). Divide aborts on `rhs ==
0.0` with `Division by zero in trappingDivide (Float64)`, mirroring
`BuiltInModules.ml`'s Int64/Float64 `TrappingArithmetic`; otherwise it is IEEE.
No opcode, `Cps_codec`, `ISA_REGISTRY` or census change is involved, so U11 step
3 stays satisfied. `AdapterLive.aum` now computes
`((rs_scale(2.5, 4) + 2.5) - 0.5) * 2.0 / 4.0` and returns it only when its bits
are `6.0` = `0x4018000000000000`, so a wrong operand order, a widened literal or
an op still on the integer path is a different number; `test/JitTest.ml` pins
each op separately (`f64_add`/`f64_subtract`/`f64_multiply`/`f64_divide`, 14
cases in the suite).

**Float32 arithmetic is not carried, and the reason is in the typechecker.**
The bridge already keeps both conversions (`au_f32_to_f64`, `au_f64_to_f32`) and
`test/JitTest.ml` exercises the whole shape by hand in four `f32_*` cases (29 in
the suite): widen both words, run the matching `au_f64_*` op, narrow back, so
`(((2.5 + 1.5) * 4.0) - 2.0) / 2.0` reads back `7.0` = `0x40E00000`. A
prototype of the source-level half was verified end-to-end (`adapter live`
lane, exit 0, that number accepted) and then reverted: `Float32` has no
`TrappingArithmetic` instance — `The typeclass TrappingArithmetic has no instance
which matches for Float32` — and the typechecker refuses the program before
lowering, so the lowering alone changes nothing.

Adding the instance is a two-line change to `lib/builtin/Pervasive.aui`/`.aum`
(`concat_builtins.py` embeds them into the generated, git-ignored
`lib/BuiltInModules.ml`), and that is where the cost is: every Austral
declaration there consumes ids from the *global* declaration/temp counter, which
the builtin module increments before any user module, so one `instance` line
renames every LiquidVC goal (`LiquidConstraints.goal_name` hashes the declaration
id) and every temporary in the compiled output. Measured on this tree, that one
line moved five LiquidVC goldens, `mm0/clif.mm0`'s use counts, both memsafe
ledgers and certificates, the flux1d certificate's `cps=`/`obj=` binding (and its
`arch`), and the `-- cites:` digests in `mm0/isa.mm0` and
`mm0/store_projection.mm0` that quote those artifacts — and from there the plan's
`§W3` digest rows and the toy-Lean pin. Each is regenerable, but they are
owner-committed trust artifacts, so re-pinning them belongs in its own change
(the alternative is making goal names and certificates independent of builtin
declaration order first).

**`Float64`/`Float32` comparisons now lower to bridge primitives too.**
`MComparison` used to fall through to the integer `CmpLt`/`CmpGt`/… opcodes,
which `icmp` the bit words as *signed* integers: right for positive values,
reversed between two negatives (`-2.0` = 0xC000… sorts above `-1.0` = 0xBFF0…),
`Eq` calling `-0.0` unequal to `0.0`, and a NaN equal to itself. `Compiler_cps`
now reads the operand type (`comparison_type`: a `MonoSingleFloat` operand makes
the comparison single-precision, otherwise any `MonoDoubleFloat` makes it
double) and emits `au_f64_lt`/`le`/`gt`/`ge`/`eq`/`ne` — the same 0/1 word the
`Cmp*` opcodes produce, so `If` and the boolean ops are untouched, and again no
opcode, `Cps_codec`, `ISA_REGISTRY` or census change. `Eq`/`NotEqual` go through
the primitives as well, because IEEE equality is not word equality. Float32
widens both words with `au_f32_to_f64` first (exact: every f32 is an f64, order
and NaN-ness preserved), mirroring the arithmetic chain; integer operands keep
the `Cmp*` opcodes. `AdapterLive.aum` now also requires `-2.0 < -1.0` and
`0.0 = -0.0` and `scaled32 = factor` (the widening path) before returning its
bits, so a comparison still on the opcodes returns 0 with every other leg
passing; `test/JitTest.ml` pins each primitive (11 cases: negative ordering both
ways, the `<=`/`>=` boundaries, `0.0 = -0.0`, `0.0 ≠ -0.0`, NaN `=`/`≠`/`<`,
and two Float32 widen cases).

**A `Nat64` literal above 2^63-1 compiled to `0`.** Both lowering paths decoded
integer literals with `try Int64.of_string s with _ -> 0L`, and `Int64.of_string`
rejects every unsigned literal above 2^63-1 — so a legal `Nat64` such as
`9223372036854775809` became the constant `0` in the CPS, silently. The literal's
text is the value: in the one-word model it is its two's-complement word
(`0x8000_0000_0000_0001`), so `Util.int_literal_word` now decodes the whole
unsigned 64-bit range exactly (leading zeros stripped, hex/octal/binary and
signed forms still through `Int64.of_string`) and *refuses* a literal outside
the range instead of wrapping it. Measured by diffing the emitted CPS: before,
the `Int_lit` operand was `00 00 00 00 00 00 00 00`; after, `01 00 00 00 00 00
00 80`. Pinned by `test/CpsCodecTest.ml`'s `integer literal words cover the
unsigned range` (2^63, 2^63+1, 2^64-1, sign and hex forms, and the two
out-of-range refusals), which is the same table the `Int_lit` opcode lives in.

**Unsigned widths, live.** `AdapterLive.aum` now carries the `Nat32`/`Nat64`
half of U11 step 1 through the real ABI: `rs_u32_low(0xFFFF_FFFF): Nat32` returns
`0xFFFF` (the `U32` decode refuses a word above `u32::MAX`, so a truncated or
sign-extended read is a different number), and `rs_u64_high(2^63+1): Nat32`
returns `0x8000_0000` — the full 64-bit word whose sign bit is set, narrowed by
the wrapper's `U32` result encode. Both are checked inside the module before it
returns its RESULT, so a `U64` parameter narrowed to 32 bits or sign-extended
returns 0 with every other leg passing. The lane's wrapper count rose 6 → 8 and
the grants name the two new `__adapter` symbols.

**A failed CPS JIT compile is now a hard error, not a printed warning.** A module
whose JIT compile fails has no runnable function, yet the compile used to print
`CPS JIT: Compilation error: …` and exit 0 (the C backend output is still
produced, which is why the old path looked successful). Measured on
`AdapterLive.aum` compiled without the wrappers loaded: exit 0 before, exit 255
now, with a diagnostic naming the unresolved symbol and the three ways a symbol
can be missing (`rs_*` adapter, `uk_*`/`uz_*` kernel, `au_*` primitive).
`CPS_JIT_ADVISORY=1` is the one opt-out, and only the umbrella's front-end run
sets it: that stage wants the CPS artifact and the descriptor, cannot see the
adapters it will build next, and compiles the CPS again itself once they are
loaded (stage 3.5). Its stderr still carries the compiler's error line, so the
advisory run reports what it tolerated instead of hiding it.

### U12 (bounded start) — the buffer descriptor's conventions

`umbrella/src/interface.rs` reads and validates an `abi buffer` block (version 1
and version 2), so the buffer layout is a checked contract. What it fixes, and
refuses anything else about:

* `params <n>` — total parameter count; every index is a parameter index.
* `lengths Nat64|Int64` — the length is a **separate 64-bit parameter**, named
  by index in each `buffers` entry. A 32-bit length is refused (a buffer above
  4 GiB would wrap), and no length is ever inferred from a pointer or an
  allocation.
* `buffers mode:buffer:length,…` — `mode` is `read`, `write` or `readwrite`;
  the buffer and length indices must be in range, distinct, and each buffer
  appears once. Capacity is the length: a `write` buffer's length is what the
  caller granted.
* `empty null-len0` — the only empty convention defined: length 0 means empty
  and only then may the pointer be null; length > 0 requires a non-null pointer
  covering at least that many bytes. A non-null pointer alone is never enough.
  A different convention needs its own ABI version, and an absent `empty` line
  is an error rather than a default.
* `returns` — a scalar, not `Unit`.
* `scalars index:Type,…` — version 2 only: 64-bit integer words (`Int64` or
  `Nat64`) that sit beside a buffer and are neither it nor its length. They are
  carried unchanged (`w<i> as i64`), never read as a length. In version 2 every
  parameter must be exactly one of a buffer, a buffer's length or a declared
  scalar — an unexplained parameter has no type the wrapper could give it, so it
  is refused. Version 1 keeps its published meaning (every non-buffer parameter
  is a length) and is not tightened under its old number.

`abi scalar` blocks in the same document are skipped, so one descriptor file
can describe both kinds.

**The writer now exists, for the shape version 1 can describe.** A parameter
that needs an adapter *and* carries a byte buffer is admitted only when every
buffer is an `Address[Nat8]` (crosses `readwrite`) or a `Pointer[Nat8]`
(crosses `read`) with its length as the immediately following `Nat64`/`Int64`
parameter, the lengths share one type, and the result is a scalar. The direction
comes from the pointer type, not from the `Rust_Ownership` annotation —
`Monomorphize` drops the pragma before CPS lowering, and an address is mutable
whether or not the callee says it only reads. `Compiler_cps.adapter_block`
writes the block; `TypingPass.check_rust_ownership` applies the identical rule,
so an admitted signature always has a descriptor and a refused one names no
`<name>__adapter`. Version 2 extends that shape with word scalars, so a
64-bit integer that measures no buffer is carried as a declared scalar instead
of being refused: `stdlib/gpu/Jobs`'s
`(context, buffer, offset, Address[Nat8], len)` calls compile as `abi buffer 2`
with `scalars 0:Int64,1:Int64,2:Int64`. Anything else is refused there with a
reason: a buffer with no length after it, a narrower integer, Bool, float or
non-Nat8 pointer beside a buffer, mismatched length types, or a buffer result. No parameter type escapes that
check: a byte buffer is always mediated, so `Address[Nat8]` + `Int64` → `Int64`
— the shape that used to stay word-native — now emits a block and lowers to
`<name>__adapter` as well.

`umbrella::interface::render_buffer_wrapper` implements the block: the shim
takes the same words as parameters, binds a length word once even when two
buffers share it, refuses a length above `i64::MAX`, maps length 0 to a null
pointer and panics on a non-zero length with a null pointer, then calls the
target with `*const u8`/`*mut u8` and the declared length type. Buffer and
scalar wrappers are rendered into one crate, because the JIT resolves
`<name>__adapter` without knowing which descriptor produced it.

Evidence: `test-programs/adapters/adapters.golden` is emitted from
`rs_scalars.aum` and pinned byte-for-byte by `scripts/check-adapter-descriptors`
(6 descriptors: `rs_count` read/Nat64→Nat32, `rs_fill` readwrite/Int64→Int32,
`rs_stamp` readwrite/Int64→Int64 with `scalars 2:Int64` — the version 2 shape —
and the three scalar ones), `umbrella/tests/interface.rs` parses and renders
those blocks from the same document, and the unit tests here cover the
round-trip, the mixed document, the wrapper's bindings, and the refusals (mode,
length type, index/duplicate rules, empty convention, ABI version).

**The wrapper now transports bytes, measured.**
`umbrella/tests/buffer_roundtrip.rs` compiles the targets and the rendered
wrappers into one `cdylib` and calls both through the real ABI (3 passed):

* a 5-byte fill into an 8-byte allocation leaves the three bytes past the
declared length at their canary, so the wrapper is shown to pass the *declared*
extent rather than the allocation, and its result and bytes match the direct
call;
* a checksum over `[1, 0, 2, 0, 3]` equals the direct call's and differs from
the checksum of `[1, 2, 3]`, so the NULs crossed as data (a `CString`-style
path would stop at the first one);
* the probe protocol is the empty convention in use: length 0 is passed as a
null pointer and the target still answers the needed size, writing nothing;
* a negative length and a non-zero length with a null pointer each abort
(`SIGABRT`, message checked) in a re-executed child of the test binary — the
wrapper refuses before the target is called, and the abort is why the check
lives in a child.

**A buffer call now crosses the JIT.** `umbrella/modules/BufferLive.aum` is a
compiled Austral module that allocates a Nat8 buffer itself (`allocateBuffer`
is the `au_calloc` intrinsic, a registered JIT symbol), passes it with a `Nat64`
length to three `rs_*` targets and returns 170 only if the second call reads
back exactly the four bytes the first wrote and the third returns that sum as an
`Int64`. `the_jit_executes_a_buffer_call_from_a_compiled_module` runs it through
the umbrella binary (`RESULT 170`, `--expect` checked) and requires the driver's
"built and loaded 3 adapter wrapper(s)" line naming all three wrappers, so the
chain is measured end to end: front-end names `rs_live_fill__adapter`, the
driver generates and loads it, the JIT resolves the mediated call, and the
wrapper marshals a pointer the *module* allocated.

The oracle is inside that run rather than in a second one: the allocation is
zeroed and the declared extent is 4 of 8, so `rs_live_fill` returns -1 when the
byte past the declared extent is no longer zero. A wrapper that passed the
allocation size would therefore produce RESULT 0, not 170.

**The word-native bypass is closed.** A buffer signature whose words are all 64
bits wide used to be lowered as a direct call: measured, `(Address[Nat8],
Nat64) -> Int64` produced a CPS naming `rs_wide` and an adapter document with no
block for it (consistent — the document only describes adapters the lowering
will call — but the call then dereferenced a pointer the wrapper's guards had
never seen; a null pointer with a non-zero length reached the target).
`Compiler_cps.foreign_needs_adapter` and `TypingPass`'s mirrored admission rule
now force mediation whenever a parameter is a buffer, so that shape emits
`abi buffer 1` … `returns Int64` and the CPS names `<target>__adapter`. Two
consequences are pinned rather than asserted: `Demo.aum`'s `rs_demo_checksum`
moved with it and `umbrella/module.toml` now grants `rs_demo_checksum__adapter`
(granting the native symbol would grant nothing, since no module can reach it),
and the live module carries a third, all-64-bit target (`rs_live_wide`) whose
only grant is `rs_live_wide__adapter` — a regression to the direct symbol is
refused by the JIT gate (UK-4001) instead of passing quietly. That change
needed no golden regeneration: both buffer cases already had scalar results
narrower than 64 bits. (Version 2 later added a third buffer case, `rs_stamp`,
for the word-scalar shape — see U12 above.)

**Not yet carried:** there is no text/UTF-8 distinction and no owned result
handle, and no capacity check beyond the declared length (the wrapper cannot see
the caller's allocation).

## U13 — the typed generational handle registry (bounded start)

An owned Rust value cannot be a word: the module would hold an address the
provider may have freed or reused, and neither side could tell. The first piece
is the table that owns those values. `umbrella/src/handles.rs` keeps one entry
per slot and `HandleRegistry<T>` hands out an opaque `Handle` — no integer, no
public constructor — that names a slot and the *provider generation* of the
slot's own state.

Four things are checked on every `get`/`get_mut`/`take`/`destroy`, in this
order, so the cheapest refusal does not depend on the value being live:

* **owner** — `Owner::issued` tags the handle with a per-registry instance;
  a handle from another instance (a second provider) is `ForeignOwner`.
* **type** — `TypeTag::named` carries the object type; asking the registry for
  a different `T` than the handle names is `ForeignType`, and a registry whose
  entries are not the queried type cannot be indexed by it at all.
* **provider generation** — a handle minted before the provider was rebuilt
  (`StaleProvider`) is refused even when its slot is live again.
* **slot generation** — destroying bumps the slot's generation, so the old
  handle is `Stale` forever and a value stored later in that slot is not
  reachable through it.

**Retirement, not wrap.** The slot generation is bumped with `checked_add`.
At `u32::MAX` the slot is retired instead of wrapping to 0, because a wrap would
make a handle from `u32::MAX` generations ago indistinguishable from a fresh
one; `insert` refuses with `Exhausted` only when every slot is retired. The
unit test `a_slot_whose_generation_would_wrap_is_retired_not_reused` drives that
path directly (a free slot is set to `u32::MAX`, one insert reuses it, one
`take` retires it, and the next insert must take a different slot).

**Destruction is exactly once.** `destroy` removes the value and drops it
inline, `take` moves it out to the caller's `T`; both bump the generation, so
the second attempt is `Stale` and never a second `drop`. `released` counts
successful ends (`destroy` + `take`), `retired` counts slots retired at the
generation ceiling, `issued` counts handles minted and `live` counts slots that
still hold a value — the counters the Drop oracle in the integration test is
compared against.

Evidence: `cargo test --offline --lib handles` (1 white-box test) and
`cargo test --offline --test handles` (8 behavioural tests over a `Tracked`
drop-counter oracle): schema version, read through the handle, double destroy
drops once, a reused slot does not resurrect, foreign owner, foreign type,
stale provider generation, and `take` leaving the handle stale.

**The wire form.** A handle crosses as two 64-bit words, packed without loss
because every component is 32 bits: `word0 = owner << 32 | slot`, `word1 =
provider generation << 32 | slot generation`. The pair `(0, 0)` is the null
handle and is refused as `Malformed` rather than read as slot 0, and owner tags
start at 1, so no live handle encodes to it. The words carry no type tag: the
type is the wrapper's, because the generator numbers the registries in one
adapter crate from 1, so a handle minted for one object type has an owner tag no
other registry in that crate holds. That is what keeps "wrong type" a refusal
even though the pair has no room for a type.

**The registry lives in the bridge.** `safestos/cranelift/src/handles.rs` is the
table; `umbrella/src/handles.rs` re-exports it. A generated wrapper is compiled
with `austral_cranelift_bridge` as its only dependency, so a registry hosted in
the umbrella crate could not be linked by the very code that must use it — and
two copies of the table would be two tables. `HandleRegistry::new` is `const`,
which is what lets a wrapper hold one in a `static Mutex` with no initialization
step and no allocation until the first insert.

**Allocation and free are counted separately.** `allocated` counts stored
values and `freed` counts the values this table destroyed in place;
`take` releases a slot but hands the value to the caller, so it is not a
`freed`. That is what lets a test hold `allocated`, `freed`, `released` and the
provider's own drop counter against each other: a value that left through
`take` is dropped by the caller, and the oracle sees exactly that.

**The generator.** An `abi handle 1` block names the type, the two provider
symbols, the constructor's arity and — when the module names one — the
provider's reader:

```text
schema 1
abi handle 1
symbol rs_widget__new
target rs_widget
type widget
constructor rs_widget_ctor
destructor rs_widget_dtor
use rs_widget_read
params 1
```

The `use` line is optional and sits between `destructor` and `params`, so a
descriptor without a reader is byte-identical to the older form and a reader is
never implied.

The compiler writes that block itself: a `Foreign_Import` carrying a
`Handle_Ownership` pragma names only the handle's *target*, and the CPS
lowering derives `<target>__dispose` for the call and emits one `abi handle 1`
block beside the scalar/buffer ones, in the same canonical document
(`--emit-adapters`). The pragma is
`Handle_Ownership(Object => "widget", Constructor => "avm_widget_ctor",
Destructor => "avm_widget_dtor", Params => "2", Use => "avm_widget_read")`;
the field is spelled `Object` because `Type` is a keyword, and `Use` is optional
— it names the provider's reader and is what makes a `use` line, and so a
`__use` wrapper, exist. It is validated against the import's signature on the
typed AST: it needs a `Foreign_Import`, a plain-identifier target that is not
already a wrapper name, a non-empty and distinct constructor/destructor pair,
non-negative arity, and exactly the dispose ABI (two `Int64` words in, one
`Int64` status word out). The annotation rides through monomorphization as the
descriptor's facts, since the lowering — not the typing pass — writes adapters.
A `Foreign_Import(External_Name => "avm_widget__use")` is what calls the
reading wrapper; the lowering leaves that name alone, because the wrapper is a
generated symbol, not a handle import.

**The pragma's refusals are fixtures, not prose.** Both are typing-pass errors,
so they fire before any descriptor is written and need no provider symbol to
exist. `test-programs/suites/027-handle-pragma` runs them:

* `000-dispose-signature` — the import the pragma annotates must have the
dispose ABI, two `Int64` words in and one `Int64` out. An `Int32` first
parameter is refused with "A `Handle_Ownership` import must have the dispose
wrapper's signature…", because the call the lowering derives (and the words
the registry accepts) are 64 bits wide.
* `001-not-foreign` — the pragma describes a foreign import only. Putting it on
a function with a body is refused with "The `Handle_Ownership` pragma can only
annotate a foreign import declared with `Foreign_Import`…", so a plain Austral
function cannot be given a destructor it never had.

Both stderr transcripts are captured byte for byte, so a reworded diagnostic is
a fixture update rather than a silent drift.

**The wrapper ABI.** All four wrappers speak `i64` only and return a status
word: `0` done, `1` refused. A refusal never writes the out slot, so a caller
cannot mistake an old word for a fresh one, and the words stay live unless the
wrapper is `__dispose`.

| wrapper | signature | notes |
| --- | --- | --- |
| `__new` | `(w0..wN-1, *mut i64 out) -> i64` | `out` receives the two handle words; a null `out` refuses before the provider allocates |
| `__use` | `(lo, hi, *mut i64 out) -> i64` | one provider word written through `out`; rendered only with a `Use` fact; does not consume the handle |
| `__with` | `(lo, hi, extern "C" fn(*mut c_void) -> i64, *mut i64 out) -> i64` | the callback gets the provider's pointer while the table is locked; `out` gets its word. Rendered always; a module passes an ordinary Austral function of type `Fn[Pointer[T], Int64]`, whose code address the lowering takes |
| `__dispose` | `(lo, hi) -> i64` | only a live pair reaches the destructor; every other case is `1` |

The out slot is an `i64*`, so the module hands over a `Pointer[T]` obtained from
a *record* borrow (`refMutToPointer(&!slot)`): a scalar borrow lowers to the
constant address 0 and would be refused as a null `out`, which is why the
slots are one-word records rather than bare `Int64`s.

`HandleAdapter::parse_descriptors` numbers the registries from 1 and the number
is the owner tag the words carry; the tag is not part of the text, because it is
the generator's numbering inside one crate, not a fact about the type. The
descriptor is refused unless `symbol` is exactly `<target>__new` (so the dispose
symbol `<target>__dispose` is derived from the same name and a module cannot
name a dispose for a type whose constructor it never named), unless the type is
a plain identifier, unless the tag is non-zero, and unless constructor and
destructor differ. `render_handle_wrapper` writes both wrappers into one module
over one registry:

* `__new(words…, out)` — the constructor's `params` 64-bit words, a status word,
  and the handle's two words written through `out`. Status `0` is done, `1` is
  refused; a null `out` is refused *before* the provider allocates, so a
  mistaken caller cannot leak an allocation that has no handle.
* `__dispose(lo, hi)` — the two words back through `destroy_words`: a null pair,
  another registry's owner, a previous provider generation and a stale slot are
  all `1`, and only a live pair reaches the destructor.
* `__use(lo, hi, out)` — rendered only when the descriptor has a `use` line.
  The same live pair is resolved in the same registry, the provider's reader
  (`avm_widget_read`) turns its pointer into one `i64`, and `out` receives it.
  A refusal (null `out`, stale words, another owner) returns `1` and leaves
  `out` untouched, so a caller cannot read an old word as a fresh value, and
  reading does not consume: the words stay live for `__dispose`.
* `__with(lo, hi, callback, out)` — the scoped borrow, rendered for every
  handle adapter because it needs nothing from the provider. The live pair is
  resolved, the caller's `extern "C" fn(*mut c_void) -> i64` is handed the
  provider's own pointer *while the table is locked*, and its word is written
  to `out`. The borrow ends with the call: the value cannot be destroyed while
  the callback holds it, and the module receives a word, never the pointer. A
  null `out`, a null callback, a stale pair, another owner or a previous
  generation is refused before the callback runs. The lock is not re-entrant,
  so a callback that calls back into this registry would deadlock — the price
  of a borrow the other wrappers cannot invalidate.
* The registry's `PROVIDER_GENERATION` is the render's, not the descriptor's:
  `render_handle_wrapper_at` writes the build's generation, `main.rs` takes the
  next number for every build in the process, and generation 0 (the reserved
  number) is refused at render time. A reload's table therefore refuses the
  previous build's words as `StaleProvider` instead of resolving a slot that
  now means a different value.
* The constructor's pointer is wrapped in `ProviderValue`, whose `Drop` calls the
  provider's destructor. The host never frees a provider's memory; a refused
  insert drops the value there and then, so the provider is not leaked, and a
  destroyed value is freed once because the registry never mints its words
  again.

**The module side is a linear type.** `umbrella/modules/WidgetHandle.aui`
exports only `type Widget: Linear;` plus `adopt(lo, hi)`, `read(widget)`,
`dispose(widget)` and a `main` that is the intended path; the record itself is the body's, so no client
module can construct a `Widget` by hand. `adopt` is the construction seam (it
takes the words a granted `__new` produced) and `dispose` destructures the
record — which is the linear obligation discharged — and hands the words
straight back to the dispose wrapper. The body declares no wrapper symbol:
`pragma Foreign_Import(External_Name => "avm_widget");` names the target and
`Handle_Ownership` names the provider facts (including `Use =>
"avm_widget_read"`); the compiler derives `avm_widget__dispose` for the call
and emits the block the generator renders. `read` borrows the record, passes
its words and a local `Pointer[Word]` slot to the generated
`avm_widget__use` (a pointer, not an `Address`: the wrapper writes one word
through it — and a *record* borrow, because the lowering makes a scalar borrow
the constant address 0), and returns the word the provider's reader produced
or `-1` when the words were refused — a borrow, not a consume, which is why
the same handle can still be disposed afterwards. `main` is the whole path,
from source: `widgetNew(7, 9, refMutToPointer(&!pair))` writes the minted pair
into a local record, `adopt` makes it the linear value, `read` borrows it,
`dispose` hands it back once. Both constructor parameters are 64-bit scalars,
so the call is word-native: measured, the compiled body contains
`extern au_int64_t avm_widget__dispose(au_int64_t lo, au_int64_t hi);` and the
direct call, `extern au_int64_t avm_widget__new(au_int64_t lo, au_int64_t hi,
mono_15* out);` and its direct call, with no adapter, because there is no
buffer and nothing to encode.
`--emit-adapters` writes `test-programs/adapters/handles.golden`, which
`scripts/check-adapter-descriptors` diffs byte for byte, and
`umbrella/tests/interface.rs` parses with the same reader the build uses.

Evidence: `cargo test --offline --lib handles` in the bridge (3 white-box
tests: the retirement path, the word pair and the separated counters) and
`cargo test --offline --lib --test handles` in the umbrella (63 lib tests plus
the handles integration test: the registry and encoding cases, create/destroy,
read, the scoped borrow, and a reload), The wrapper test compiles the provider and
both generated modules into one `cdylib` and drives them through `dlsym`: a
constructor returns `0` and a non-null pair, the first dispose returns `0` and
the provider's drop counter moves once, the second returns `1` with the counter
unchanged, another type's dispose refuses these words while its own still work,
a slot reused after disposal hands out the same low word with a new generation
and the old words are refused while the new value stays live, and a forged
provider generation, a null `out` and the null pair are each refused without
allocating. `test-programs/suites/025-linear-handles` runs three fixtures
(`python3 test-programs/runner.py 025-linear-handles` → 3 PASS): adopt-then-
dispose runs and exits 0, forgetting the handle is a linearity error ("is not
consumed by the time of the return statement"), and disposing it twice is a linearity error ("has already been consumed"),
and `test-programs/suites/027-handle-pragma` runs the pragma's two refusals
(`python3 test-programs/runner.py 027-handle-pragma` → 2 PASS): a dispose
import with an `Int32` word and the pragma on a non-foreign function.
`./austral compile
umbrella/modules/WidgetHandle.aui,umbrella/modules/WidgetHandle.aum
--entrypoint=WidgetHandle:main --target-type=c` exits 0.

**Not yet carried:** the module mints through `__new` (the bridge names
`__embed` per arity — `__embed$<argc>` — so one module may carry embeds of
several shapes, which is what the record out slot needed), reads through
`__use`, lends through `__with` and disposes through `__dispose`. The
callback is the module's own `onBorrow`, declared with the foreign import as
`Fn[Pointer[Pair], Int64]`: the CPS lowering names the emitted function
(`function_value_names`) and the JIT resolves a bare `Var` that is not a
local to that function's **code address** (`func_addr`), which the call
passes as the `au_fnptr_t` argument. Two limits stay visible: a function
value resolves only to a function *in the same CPS module* (a cross-module
function value would need an import with a signature the name alone does not
carry), and `MFptrCall` is still a call by name, so a module cannot yet call
through a function value it was given — it can only hand one over.The provider generation is not constant and is no longer exercised by
a second render: `umbrella/src/adapters.rs` builds each crate at the next
generation into a new artifact, and `tests/handles.rs` drives a real reload —
build, `dlopen`, build again, `dlopen` — so the reloaded crate refuses the
previous build's words while the previous crate still resolves its own.

A module that is already running follows a reload. Each build exports its
wrappers twice: the forwarder (`<target>__new`, `__with`, `__dispose`, …) is
the symbol the JIT resolved at compile time, and the body is a
generation-suffixed implementation (`<target>__new__impl_<generation>`). The
forwarder looks the name up in a per-image binding table and runs the body it
finds, or its own when nothing was bound — which is what the first build does.
`adapters::bind` walks a loaded build's `umbrella_bind_<target>` entry point and
binds each forwarder to the next build's implementation, so the compiled
module's calls reach the current table without being recompiled:
`a_module_running_across_a_reload_sees_the_next_generation` runs a module
across the bind, has it read through the reloaded table (accepting the next
generation's words), and checks that the reload then refuses the words it
minted before. What a reload does **not** swap is the provider's own code: a
new build is a new wrapper crate over the same `<target>_ctor`/`_dtor`/accessor
symbols, so a provider whose behavior changed needs a rebuilt provider *and* a
freshly loaded wrapper image, not merely a new generation. Borrows/views over an
owned handle are still U14's.

**Still not carried:**
Only literals, mediated calls, Float64 arithmetic and float comparisons carry a
float; a Float32 that goes through a slot or a record field is still one opaque
word, so nothing in the JIT checks the width for you, and a Float32 comparison
is correct because widening cannot fail, not because the width was checked.

## U14 — borrowed views over owned handles (runtime boundary)

A handle is a value the table owns, but a module also needs to *look at* that
value without consuming it, and a second path that could mutate or destroy it
while a view is live would be a use-after-free dressed as a borrow. The table
now has claims: `borrow` mints an immutable view token and `borrow_mut` an
exclusive one, `release` discharges the token, and every conflicting operation
is refused while a claim is live.

**What is checked, and where.** `Borrow` is deliberately neither `Clone` nor
`Copy`, so one claim has exactly one token and `release` takes it by value; a
token this registry did not issue — or one already released — is
`HandleError::UnknownBorrow` rather than a second decrement. Claims are kept per
slot, so:

* any number of immutable claims coexist (a group borrow, several readers);
* a mutable claim is refused while any claim is live, and a new claim of any
  kind is refused while a mutable claim is live;
* `get` is refused while a mutable claim is live (no `&T` beside a `&mut T`),
  `get_mut` while any claim is live, and `take`/`destroy` while any claim is
  live — a borrowed value cannot be replaced or freed under its view;
* `get_borrowed`/`get_mut_borrowed` are the paths through a token: reading
  works for either claim, mutation only for the exclusive one, and a copied
  handle's own `get_mut` stays refused while the claim is live — so the token
  is the capability and the handle is not;
* `borrow_words`/`borrow_mut_words` are the same checks over the two module
  words, so a caller never has to rebuild a `Handle` to take a view.

The Chest/Gem shape is the test `replacing_a_child_while_its_view_is_live_is_refused`:
a view of the child is taken, `destroy`/`take` of the child is refused with
`Borrowed`, and only after `release` may the child be replaced. The old handle
then resolves to `Stale` because the slot generation moved on, so the stale view
cannot name the replacement. `a_group_borrow_coexists_and_a_mutable_claim_excludes_everything`
checks the group/conflict rules in both directions (including a write through
`get_mut_borrowed` and the refusal of the handle's own `get_mut`),
`a_live_borrow_blocks_mutation_and_destruction_until_released` checks that
reading is what a view may do and every write is refused, and
`a_token_from_another_registry_is_refused` checks that a foreign token cannot
touch another table.

**Which guarantee is static, which runtime.** The module side is static where
U13 made it so: `Widget` is `Linear`, so forgetting or double-disposing a handle
is a type error, and no module can fabricate a handle from two integers. The
borrow rules above are **runtime** checks at the registry boundary. `__use` and
`__dispose` take no claim; they are single-word operations under the registry
mutex and the slot generation checks.

**A module-held view.** The `__with` callback scopes a borrow to one call, which
is not the same as a module *holding* a view across statements. Three generated
wrappers make that possible, and `WidgetHandle` uses them:

* `<target>__borrow(lo, hi, out)` mints an immutable claim and writes its
two-word token through `out` (claim id and owner tag); a null `out`, a stale
pair or a foreign owner is refused and the out slot is untouched;
* `<target>__view(w0, w1, out)` reads the provider's word through the token,
rendered only when the descriptor names a provider reader (it calls that
reader); a released or foreign token is refused;
* `<target>__release(w0, w1)` discharges the claim; releasing twice is
`UnknownBorrow`, so a copied token cannot decrement someone else's claim;
* when the descriptor also names a writer, `<target>__borrow_mut(lo, hi, out)`
mints an exclusive token and `<target>__write(w0, w1, value)` calls that provider
writer under the claim. An immutable token is refused by
`get_words_view_mut`, so a reader's view cannot become a writer's; a writer
panic is caught like a reader panic.

On the module side `type View: Free` is opaque, `holdView(widget): View` mints
a read-only view (`0`/`0` on refusal), `holdViewMut(widget): View` mints the
exclusive one, `viewRead(view)` reads through either token, `viewWrite(view,
value)` mutates through the exclusive one and `release(view)` discharges it.
`WidgetHandle.main` is the whole path from source: mint, adopt, hold a view,
read through it, release it, hold the exclusive view, write through it, release
it, then read through `__use`, lend through `__with` and dispose. The registry
refuses `__dispose` while either view is held, so a module that disposes before
releasing gets a status word, not a freed value; the compiler cannot see the
ordering, so this half is runtime.
The borrowed-view guarantee is thus split: **static** for ownership and
linearity (`Widget` is `Linear`), **runtime** for view lifetime and handle
validity.

`__with` remains the callback-scoped form and is safe by exclusion: it holds
the registry mutex for the callback, so a concurrent `__dispose` waits rather
than invalidating the borrow, at the cost of a non-reentrant callback. A
module still cannot call *through* the function value it hands `__with`
(`MFptrCall` is a call by name), which is why the held view exists.

**Evidence.** `cargo test --offline --lib handles` in `safestos/cranelift` →
13 passed (the 3 U13 registry tests, 8 borrow/view tests and the mutable-token
test); `cargo test --offline --lib` → 90 passed, 0 failed; `rustfmt --check`
clean on `src/handles.rs`. In `umbrella`, `cargo test --offline --lib
interface` → 30 passed (including the rendered-wrapper assertions and the
`write`-line parse/validate cases), and `cargo test --offline --test handles`
→ 21 passed, including:

* `a_held_view_blocks_disposal_until_the_module_releases_it` — a view is
minted and read, `__dispose` is refused while it is held, release lets the same
words dispose exactly once, and a second release or post-release read is
refused;
* `a_mutable_view_writes_and_the_write_is_visible_after_release` — a read-only
token's `__write` is refused, an exclusive token writes, still blocks disposal,
reads the written word through `__view`, and after release the value `__use`
returns is the written one while the released token cannot write again;
* the two `reexport` tests, exercising the claims and the word tokens only
through `umbrella::handles`, so the re-export and the bridge's table are the
same definition rather than two types that happen to agree.

`bash scripts/check-adapter-descriptors` → 6 scalar/buffer + 1 handle golden
match. The updated `WidgetHandle` compiles from source (`./austral compile ...
--target-type=c` → exit 0); its `abi handle 1` golden gained exactly one line,
`write avm_widget_write`, and was re-recorded deliberately in this change. The
three new wrappers are generated from the descriptor rather than described in
it.

**Not yet carried:** the exclusive view exists only when the descriptor names a
`write` line, so a provider that exposes no writer gets no mutation wrapper at
all — the generator never invents a writer symbol. A write carries exactly one
64-bit word; wider payloads need a buffer adapter or a handle. A claim is not
scoped to a thread or a reactor: it is per registry and released explicitly, so
lexical scoping for host callers is still the caller's to enforce. There is no
compiler-negative fixture for releasing a view after disposal — the module
ordering is checked at the registry boundary, not by the type system. U15's
payload and panic rules are separate.

## U15 — the result/panic status ABI in the generated wrappers (bounded start)

The handle wrappers already returned a status word beside the payload they wrote
through `out`; U15 makes that ABI named and checked, and stops a provider panic
from crossing it.

**The status words.** `safestos/cranelift/src/handles.rs` defines
`STATUS_OK = 0` (done), `STATUS_REFUSED = 1` (the host refused — a bad, stale or
foreign word, a null out, a null callback — so no provider code ran) and
`STATUS_PANIC = 2` (a provider panic was caught). `Status::from_word` is the one
decoder: the three words map to `Ok`/`Refused`/`Panic` and every other value is
`Err(word)`. That is what keeps a payload out of the status channel: `-1`,
`i64::MIN` and `i64::MAX` are not statuses, and `Status::from_word` returns them
as the unrecognised value rather than reading a legitimate domain result as a
failure. The generated wrappers use the constants instead of bare `0`/`1`, so
the ABI is one spelling.

**Panics.** The generated handle module declares the provider's constructor and
reader in an `extern "C-unwind"` block; the destructor stays in an `extern "C"`
block because `ProviderValue::drop` calls it through that ABI. Every provider
call the wrapper makes is wrapped in
`std::panic::catch_unwind(std::panic::AssertUnwindSafe(...))`:

* `__new` — a panicking constructor returns `STATUS_PANIC`, writes no handle and
  stores no value, so the table has nothing to clean up;
* `__use` and `__view` — a panicking reader returns `STATUS_PANIC` and leaves the
  out slot untouched, so no old word can be mistaken for a fresh read;
* `__with` — a callback that unwinds is caught the same way; the claim and the
  value stay live, so `__dispose` can still run.

A provider built with `panic=abort` never unwinds: the process aborts and this
is a **worker crash**, not a catchable status. The generated module says so in
its own comment. A panicking destructor is also not caught (it runs inside
`ProviderValue::drop`, not through a wrapper call) and is a provider fault.

**Evidence.** Bridge `cargo test --offline --lib handles` → 12 passed
(`a_status_word_is_checked_and_domain_edges_are_not_statuses` covers the three
words and the rejected edges `-1`, `i64::MIN`, `i64::MAX`, `3`). Umbrella
`cargo test --offline --lib interface` → 28 passed, including the render
assertions for the status imports, the `C-unwind` block, `catch_unwind` at each
site and the named statuses. `cargo test --offline --test handles
a_panicking_provider_is_a_status_word_and_keeps_the_value_live` → 1 passed over
a compiled wrapper crate: a panicking constructor returns `STATUS_PANIC` with
no handle and no stored value; a live value whose reader panics returns
`STATUS_PANIC` with the out slot untouched, and remains releaseable and
disposable; the same through a held view. The ordinary path still reports
`STATUS_OK`/`STATUS_REFUSED` — `the_reading_wrapper_hands_back_the_provider_value`
→ 1 passed. `a_panic_abort_provider_aborts_the_worker_instead_of_reporting_a_status`
compiles a self-contained `panic=abort` child binary that calls a panicking
`extern "C-unwind"` provider through the same `std::panic::catch_unwind` site
the rendered wrapper uses, and requires `SIGABRT`, so the "worker crash, not a
status" contract is measured rather than only documented. It does not link the
bridge rlib: this toolchain refuses to link a crate whose `crate-type` includes
`cdylib` into a `panic=abort` binary ("requires panic strategy `unwind`"), which
is a toolchain restriction, not a change in the contract; the whole file is 22
passed before U16 and 24 passed after it.

**Checked scalar/buffer channel.** The payload wrappers keep their ABI (a
payload return, abort on a bad word or a provider panic), and `interface.rs`
renders an additive checked form per descriptor:
`<symbol>__checked(words..., out: *mut u64) -> i64`. It declares the provider
`extern "C-unwind"`, decodes the words before the call (`STATUS_REFUSED` on a
word that does not decode, a negative buffer length, a null buffer with a
non-zero length, or a null out slot), catches a provider panic as
`STATUS_PANIC`, and writes the encoded payload only on success. A module opts
in by importing the checked symbol explicitly, so no existing module changes.
`cargo test --offline --test checked_adapters` → 1 passed: success writes the
payload, a boolean word `2` is `STATUS_REFUSED` with the out slot untouched, a
panicking provider is `STATUS_PANIC` with the out slot untouched, a null out is
refused, and a later call still succeeds. `--lib interface` → 31 passed with
the render assertion that the checked form uses `C-unwind`, the three statuses
and the out write, while the payload form keeps `extern "C"`.

**Not yet carried:** the checked scalar/buffer form is opt-in at the symbol
level, not selected by the compiler for an ordinary `rs_*` import, so a module
that keeps the payload import still aborts on a bad word or a provider panic.
`Result`/`Option` tags and owned-output cleanup after a failure are U15's next
steps, not carried here. The `panic=abort` crash is now
exercised by the child-process fixture above, and the module's convenience
`read` still collapses a refusal to `-1`, so a
provider result of `-1` is indistinguishable at the module level (the wrapper's
`out` slot and status word are not).

**UR17 — the driver refuses a panicked entry (2026-11-28).** `umbrella/src/main.rs`
runs the compiled entry through one helper. `run_entry_checked` clears the
bridge's last-error slot, calls `execute_function`, and returns `Err` when the
result is `JIT_PANIC` and that slot now holds a message; `run_entry` turns the
error into `die(…)` — exit `1` and a typed `error` event in JSON mode. Both
former call sites (the capability branch and the plain path) use it, so the
duplicated print block is gone and a panicking helper can no longer emit
`RESULT -9223372036854775808` or a `"done"` event. A genuine `i64::MIN` domain
value leaves the slot clear and is still returned: that is the acceptance's
distinguishability half, not a special case.

Evidence: `cargo test --offline --bin umbrella` → **2 passed**
(`panicking_entry_is_an_error_not_a_result`,
`i64_min_domain_value_is_not_a_panic`). Because no `tests/` file can reach the
private helper, the pair is wired into the lane as required case
`SUITE_UMBRELLA_DRIVER` (`scripts/test-umbrella`, `--bin umbrella`, pin 2):
`python3 scripts/test-umbrella --case SUITE_UMBRELLA_DRIVER --json` → **1 pass,
2 tests, exit 0** (1.96 s). `cargo test --offline --test scalar_roundtrip` →
**3 passed**, so the healthy JIT path still prints its value. Not measured: a
live Austral module whose entry panics at run time — the regression is the
sentinel/error distinction, exercised directly through `execute_function`.

## U16 — scoped synchronous callbacks behind checked tokens (bounded start)

A callback crosses two boundaries at once: a native library may retain the
function pointer and its context, and the JIT code that issued them can be
retired. The bounded start makes the host able to refuse a call *before* it
jumps, and it removes the lock the old `__with` held across the callback.

**The registry.** `safestos/cranelift/src/callbacks.rs` adds
`CallbackRegistry`, `CallbackScope`, `CallbackToken`, `CallbackPolicy`,
`Lifetime` (`Call`/`Instance`), `ThreadAffinity` (`CallerThread`/`AnyThread`),
`Reentrancy` (`Forbidden`/`Nested`) and `ErrorPolicy`
(`StatusWord`/`RetireOnPanic`). `invoke` checks, in this order, a null token,
the generation retirement watermark, the token's generation, the scope's
closed flag, the token's slot, the registration thread and the reentrancy
depth. Only then does it copy the function pointer and context out, **drop the
mutex**, and call under `catch_unwind`. A `Call` token is one-shot: after its
first invocation it is retired, so a library that retained it and calls again
is refused by identity. `retire`, `close` and
`CallbackRegistry::retire_generations_through` are the explicit retirement
paths; dropping a scope closes it and clears its registrations.

**The wrapper.** `render_handle_wrapper_at` renders `__with` as: resolve the
handle, read the provider pointer, mint an **immutable claim** with
`borrow_to_words` and drop the table lock; open a `CallbackPolicy` with
`Lifetime::Call`, `ThreadAffinity::CallerThread`, `Reentrancy::Forbidden` and
`ErrorPolicy::StatusWord`; register the caller's callback with the provider
pointer as its context; `invoke` it; drop the scope; release the claim on every
path (including a scope-open failure). A nested `__with` on the same handle is
valid because immutable claims coexist and neither call holds the lock; a
`__borrow_mut`, `__write` or `__dispose` during the callback is refused by the
live claim. The callback declares `extern "C-unwind"` so a `panic=unwind`
provider can unwind into the catch; a `panic=abort` provider still aborts the
process (worker crash).

**Thread identity without TLS.** `std::thread::current()` inside a generated
cdylib registers a thread-local destructor in that image; after `dlclose` the
destructor points at unmapped code and the process faults at teardown (measured
as a SIGSEGV after the test body, only when `__with` had run). The registry
therefore compares `libc::pthread_self()` instead, which has no such
bookkeeping. On a non-unix host the key is `0`, so affinity is inert there; the
generated wrappers and fixtures are unix builds.

**Evidence.** Bridge `cargo test --offline --lib --no-default-features
--features cedar,tier1-rs callbacks` → 12 passed: direct-oracle argument/result
identity, one-shot `Call` token and reusable `Instance` token, a token from
another scope and the null token refused without a jump, a retired generation
refused before the jump, wrong-thread refused and `AnyThread` allowed, forbidden
reentrancy refused while the nested case succeeds (both prove no lock is held
across the callback), a panic is `Panicked` with `StatusWord` keeping the token
and `RetireOnPanic` retiring it, and `close` refuses every token and clears the
registrations. Umbrella `cargo test --offline --lib interface` → 31 passed,
including the render assertions that `__with` claims, registers through a scope,
drops the table lock before the scope opens and releases the claim after the
invoke. `cargo test --offline --test handles` → 24 passed, including
`a_callback_panic_is_a_status_word_and_the_value_survives` (a panicking
trampoline in the fixture library returns `STATUS_PANIC`, writes no out word,
leaves the value live and disposable, and the claim is released on the panic
path) and `a_callback_cannot_mutate_the_value_it_borrowed` (during the callback
`__borrow_mut` is refused by the live claim while a nested `__with` succeeds and
returns its own word; after the callback the same `__borrow_mut`/`__write`
succeed and the written value is read back). The panicking trampoline lives in
the fixture library rather than the test binary because a panic raised in one
Rust runtime and caught in another is a foreign exception Rust refuses to catch.

**Not yet carried.** This is the synchronous, call-scoped half of U16. No CPS
first-class callback value exists yet, so the only module-visible use is the
`__with` borrow; the `CallbackPolicy` is fixed by the generator rather than
described in the adapter document; the bridge can retire a provider generation,
but no host call site calls `retire_generations_through` on reload yet; retained
`Instance` callbacks, thread-hop callbacks in production and a per-descriptor
callback policy belong to the next card. The `panic=abort` fixture no longer
links the bridge rlib because this toolchain refuses to link a `cdylib` crate
type into a `panic=abort` binary, so it reproduces the catch site rather than
the rendered wrapper.

## U21 — rendering provider wrappers from a descriptor document (bounded start)

`umbrella --descriptor-document <file> --emit-wrappers <dir>` is a render-only
path: it reads the text `austral compile --emit-adapters` writes, parses the
`abi scalar`, `abi buffer` and `abi handle` blocks with the same parsers the
build path uses, renders each wrapper and writes one combined `mod wN { … }`
source to `<dir>/wrappers.rs`. It never starts cargo, the front-end or the JIT,
and it refuses a document with no adapter blocks, a malformed block, or a run
that also names modules (exit 2 for the grammar error, 1 for the operational
one). The CLI test writes a scalar document with a fake `cargo` on PATH and
requires exit 0 plus the rendered `rs_scale__adapter` wrapper and its native
signature, with the cargo marker absent; a comment-only document is refused with
`no adapter blocks`. Re-measured 2026-11-27 with the reduced bridge features
(`cedar,tier1-rs`, because the sibling `unfer` checkout is mid-merge):
`cargo test --offline --lib cli` → **20 passed** (the earlier 17 predates U18's
two cache-parser cases and the new build-pairing case) and
`cargo test --offline --test cli` → **9 passed** (the render test plus the
build test below).

This is rendering, not building: it does not compile the generated source, link
a provider, or choose a provider generation. Those stay on the build path
(`adapters::build_at`, called by a module run).

**Building the wrappers from the document (2026-11-27).**
`--descriptor-document <file> --build-wrappers <dir> --provider <lib>` is the
same renderer plus the build step: the document's blocks are parsed by the
build path's readers (`abi scalar`, `abi buffer`, `abi handle` and `abi text`)
and handed to `adapters::build_at` at generation 1, with the named provider
linked by absolute path. No front-end, module, cargo build or JIT is involved;
the report is a `wrappers_built` event carrying the count, generation, artifact
path and exported symbols. The grammar makes the pairing explicit: exactly one
of `--emit-wrappers` and `--build-wrappers`, `--build-wrappers` requires
`--provider`, and `--provider` without a build is refused, so neither path can
silently ignore the other. Evidence: reduced-feature
`cargo test --offline --lib cli` → **20 passed** and
`cargo test --offline --test cli` → **9 passed**. The new integration test
compiles a provider cdylib with `rustc` (`rs_scale(x: f64) -> f64` returning
`x * 3.0`), writes a one-block descriptor document, runs the real binary, then
dlopens `<dir>/libumbrella_adapters_1.so`, resolves `rs_scale__adapter` and
requires `1.5 → 4.5` — so the measurement is the exported wrapper's behaviour,
not its source text.

Limitations: the artifact is generation 1 of a fresh process, so the path is
for a user build that will load that crate itself; it is not a reload path and
nothing retires or drains a previous build. Provider admission, trust pins and
manifest authorization are not consulted here — the provider is a link input,
not an admitted `ProviderSet` image — so this path says "these wrappers compile
and behave", not "this provider is trusted". It needs `rustc` on `PATH` and the
bridge rlib beside the umbrella executable, exactly like the module-run build.

**Text transport `abi text 1` (2026-11-27).** A text block names one `symbol`,
one `target`, `params Text` and `returns Text`. The wire convention is two
words in (pointer, length) and one boxed pair out: the wrapper validates UTF-8,
calls the provider's real `extern "C" fn(&str) -> String`, and returns a
`#[repr(C)]` pair of `(ptr, len)` that the caller reads at offsets 0 and 8 and
releases with `<symbol>__text_free`. Null is the refusal (a null pointer with a
non-zero length, invalid UTF-8, or a length that cannot index the host); the
empty answer is a non-null pair of length 0. Evidence:
`cargo test --offline --test text_adapters` → **3 passed**: a provider written
as an ordinary Rust `&str -> String` function is built to a cdylib, the wrapper
is rendered, compiled and dlopened, and `"hello"` / `"héllo"` / `""` come back
byte-exact with multi-byte text measured in bytes; invalid UTF-8 and a null
pointer with a length are nulls; a read-only grant of the shape to more than
one text parameter, a scalar parameter, a non-`Text` return, an unknown
transport version and an unknown field are each refused by name.

Limitations: this is the generator and ABI half. The compiler emits neither an
`abi text` block nor the two-word argument convention, so a module built from
source cannot yet declare a `Text`/`String` import; the module-run path does not
read text blocks. The shape is fixed at one borrowed `&str` in and one owned
`String` out — several text parameters or a scalar beside text need a wire
convention this version does not have, so they are refused rather than guessed.
A provider panic crosses the C-ABI boundary and aborts, so it is not mapped to
the null refusal.

**Retained instance callbacks and reload retirement (2026-11-25).** A `__with`
callback is call-scoped and one-shot. A provider that keeps the pointer needs an
instance scope, so every handle wrapper now renders three more exports beside
`<target>__with`: `<target>__with__retain(lo, hi, callback)` opens an
instance-lifetime scope at the crate's `PROVIDER_GENERATION`, checks the handle
through the same registry, registers the callback and keeps the checked token;
`<target>__with__invoke_retained(lo, hi, out)` is the host seam onto the same
trampoline (the token is reusable, and a caught panic is `STATUS_PANIC`); and
`<target>__with__retire_callbacks(generation)` closes every retained scope at or
below that generation and retires it in the registry. `load_for_jit` records each
mapped crate and, before loading the next generation, calls the previous
builds' own retirement hooks through their own image (`dlsym` is image-scoped:
every generation exports the same hook name). The hook is `dlsym`ed from the
crate the host already has, so no second symbol table is needed.

**The provider protocol.** A retained callback is useless to native code unless
the provider can invoke it, so the handle descriptor gained an optional
`subscribe <symbol>` line. When it is present, `__retain` also calls the
provider's subscription entry point with `(owner_ptr, dispatch, slot)`: `dispatch`
is `unsafe extern "C-unwind" fn(slot: *mut c_void, out: *mut i64) -> i64` and
`slot` is an opaque registry id, not a pointer into the wrapper's memory. The
provider stores the pair and calls `dispatch(slot, &mut value)` whenever the
event arrives. The wrapper crate stays mapped for the process, so the slot
stays valid; retirement closes the scope behind the id, and the trampoline
returns `STATUS_REFUSED` instead of jumping into replaced JIT code. A provider
that refuses the subscription (non-zero) makes `__retain` drop the entry, close
the scope and return refusal: no token survives a failed handoff. The line is
canonical text after `write` and before `params`; the compiler does not emit it
yet, so it is a host/descriptor extension that the parser and renderer share.

**Policy from the descriptor.** The handle descriptor's optional `callback`
line names `lifetime=call|instance`, `thread=caller|any`,
`reentrancy=forbidden|nested` and `error=status|retire`, in that canonical
order. Every field is optional and an absent one keeps the wrapper's previous
fixed value, so a descriptor written before the line renders exactly what it
used to. `lifetime` gates the retained API as a whole: `call` renders no
`__retain`/`__invoke_retained`/retirement hook, and a descriptor naming both
`lifetime=call` and `subscribe` is refused (a call-scoped callback cannot be
handed to a provider). `thread`, `reentrancy` and `error` feed both the
`__with` scope and the retained scope; `reentrancy` and `error` default
differently per wrapper (`forbidden`/`status` for `__with`, `nested`/`retire`
for a retained token) so an unset field changes nothing.

Evidence: `cargo test --offline --test callbacks_retained` → 3 passed. The first
builds two real wrapper generations against a provider cdylib, mints a handle in
generation one, retains a callback and invokes it twice through the host seam
(16 from the provider's value each time), loads generation two through
`load_for_jit`, and asserts the first build's retained token is now refused with
the out slot untouched while generation two retains and invokes its own. The
second is the provider protocol: the provider stores the dispatch/slot pair and
the *test calls the provider's own `fire` export*, which invokes the trampoline
it was handed (16 twice); after the reload the same provider call is refused
with the out slot untouched, and the second generation's subscription replaces
the pair and returns 3. A failure to retire would return 16 a third time; a
retirement that cleared all generations would also refuse generation two. The
third test is the policy: the canonical text keeps `thread=any
reentrancy=nested error=retire`, the rendered `__with` and retained scopes
carry `ThreadAffinity::AnyThread` / `Reentrancy::Nested` /
`ErrorPolicy::RetireOnPanic`, `lifetime=call` removes the retained API and its
retirement hook, `lifetime=call` with a `subscribe` symbol is refused, and at
run time a retained token opened on the test thread is refused (status 1, no
value) by a spawned thread under the default caller affinity and accepted
(16) under `thread=any`.

Limitations: `Reentrancy::Nested` and `RetireOnPanic` are the instance policy,
so a panicking retained callback retires that token. Affinity is checked
between the scope's opening thread and the invoking thread, so the `thread`
field changes behavior only for a retained token invoked later: a `__with`
scope is opened by the caller inside the same call. The compiler emits neither
the `callback` line nor a `subscribe` symbol yet (no `Handle_Ownership` pragma
for them), so a module compiled from source gets the defaults and cannot
request the provider protocol without the host editing its descriptor. A
`panic=abort` provider still aborts the worker, and a panic in a *different*
dylib's panic runtime cannot be caught (`Rust cannot catch foreign
exceptions`), so retention assumes the provider does not unwind.

**Result/Option tags (bounded start, 2026-11-25).** The scalar descriptor now
carries `status checked` plus `failure <tag>` / `success <tag>`, and the
generated `<symbol>__checked` returns the `Option` union pointer directly: tag
at offset 0, encoded payload at offset 8, which is the layout the `match`
lowering already reads. A word that does not decode, a provider panic, or an
unencodable payload returns the failure tag, so a refusal never reaches the
module as the payload word. The compiler half detects an `rs_*` import whose
declared result is the built-in `Option[T]` (cases `None` then `Some`, scalar
payload; tags from the union's own layout), emits the status lines in
`adapter_block`, and lowers the call to `<symbol>__checked` instead of the
payload symbol. The payload wrapper is still rendered, so a caller naming the
plain symbol is unchanged.

Evidence: `cargo test --offline --lib interface` → 32 passed, including
`a_checked_option_descriptor_renders_a_tagged_union_wrapper` (canonical
round-trip, distinct tags, the union allocation, the shared failure value and
the five refusals); `cargo test --offline --test checked_adapters` → 3 passed. Two of them measure
the wrapper in isolation (the provider and the rendered Option wrapper in one
cdylib: `Some` is tag 1 with the encoded payload at offset 8, a bad `Bool` word
and a provider panic are tag 0 with no payload, a false flag is still a
successful `Some`). The third is the live path:
`the_jit_calls_the_checked_wrapper_the_compiler_selected` runs the real
front-end over `umbrella/modules/CheckedOption.aum`, asserts the emitted
descriptor carries `status checked` with tags 0/1, builds and loads the
wrappers through `load_for_jit`, compiles the emitted CPS and executes it. The
module returns 11 only when the JIT's `match` reads tag 1 and payload 7 from
the union; a wrong tag, a payload-word return or an unselected checked wrapper
returns a different number. `dune build lib/ bin/ -j 4` under `nix develop
"git+file://$PWD#ocaml"` → exit 0.

**How the selection reaches the lowering (2026-11-25).** The typer admits
exactly the built-in `Option[T]` with an adapter-scalar payload:
`TypingPass.checked_option_result` resolves the `NamedType`, requires the
`Austral.Pervasive` declaration, and checks the `None` (no payload) / `Some`
(one slot) shape. It records `(failure tag, success tag, payload)` in
`lib/CheckedOptions.ml`, keyed by the external symbol. That indirection is
load-bearing: a foreign signature can name a union monomorph whose definition
was emitted in the importing module, so `Compiler_cps`'s own
`MUnionMonomorph` table does not hold that id — without the typer's record the
result looks like a non-scalar and the descriptor is refused. The CPS pass
uses the record to set the descriptor's `returns` (the mono form of the admitted
scalar) and registers a synthetic `None`/`Some` layout under the signature's id,
so the JIT's `match` compares a loaded tag against the union order rather than
the source order of the `when` clauses. The tags written to the descriptor are
read back from the layout the `match` lowering actually holds for that id — a
module that uses the union itself carries its own `MUnionMonomorph`, whose case
order is not always the declaration order the typer saw. With no local layout
the registered `None`/`Some` shape is that layout, so both paths agree with the
dispatch.

**Either and Result (two payload-bearing cases, 2026-11-25).** `Either[L, R]`
and `Result[T, E]` are the named two-case unions an `rs_*` result may declare
whose cases both hold a value, so a refusal is not an empty case. They take one
transport: the scalar descriptor grows four optional lines — `union Either`,
`failure-case Left`, `success-case Right`, `failure-payload Int64` (or `union
Result`, `failure-case Err`, `success-case Ok`) — and the wrapper's provider
writes `[tag, payload]` into an out pair (`fn target(params..., out: *mut
u64) -> i64`; status `0` means filled). The wrapper validates the tag (failure,
success, else refusal) and decodes/re-encodes the payload at the case's
declared scalar type; a non-zero status, a panic, an unknown tag or an
undecodable payload all return the failure tag with payload `0`. A
`failure-payload` line is what selects this form, so an `Option` descriptor is
byte-identical to before.

The admitted set is the typer's `checked_payload_unions` table
(`Either`/`Left`/`Right`, `Result`/`Err`/`Ok`), and `Result` is now a built-in
of `Austral.Pervasive` (`Ok` is argument 0, `Err` argument 1). The tags are the
ones the JIT reads, not the ones the declaration suggests. `EitherImport.aum`'s
own `Either[Int64, Int64]` monomorph lists `Right` before `Left`, so the
descriptor emits `failure 1` / `success 0`, and the provider must write tag 0
for `Right` and 1 for `Left` (the descriptor's tags, not Rust's enum order).
`ResultImport.aum`'s `Result` monomorph lists `Err` before `Ok`, so its
descriptor emits `failure 0` / `success 1`; the Result test reads those tags
back from the descriptor and writes the provider against them, which is the tag
test for that shape.

**Owned-output cleanup (2026-11-25).** The checked wrapper allocates the union
it returns (`Box::into_raw`), so it also exports `<symbol>__free`. The `match`
lowering copies the tag and every slot a case binds into locals, calls the free
symbol, and only then dispatches on the copies: a `return` inside a case cannot
skip the release, and no case body reads freed memory. The free function
recognises the wrapper's own static refusal value (and null) and does not free
it; every answered call is a one-allocation Box. The transport admits scalar
payloads, so a copied word owns nothing and needs no release of its own.
The conversion tables are sequenced explicitly in `MBlock` (`let first = … in
let second = …`) because OCaml's right-to-left argument evaluation would
otherwise register a temp's ownership after the `match` that consumes it.

**Ownership across a call (2026-11-26).** A checked union passed to another
function leaves the caller's table instead of being dropped: while lowering a
call, `note_checked_argument_transfer` records `(callee, parameter index) →
free symbol` for an argument whose type is the union, and
`build_cps_function` registers that parameter as owned before converting the
callee, so the callee's `match` on the parameter releases the union. The same
transfer is recorded for an `MConcreteMethodCall`, keyed by the instance-method
id (`callee_meth_key`). That required emitting the method bodies the CPS
lowering used to drop: `MConcreteInstance` now contributes one function per
`MConcreteMethod` under `concrete_method_<ins_meth_id>`, the name the call
site uses, and the method's parameters are registered from the same transfer
table before its body is converted. Only methods declared in this module use
that name; an imported instance (and a Pervasive intrinsic such as
`Austral.Pervasive::trappingAdd`, which the bridge registers under its
qualified name) keeps the qualified name, so the existing intrinsic
resolution is unchanged. The
monomorphizer hoists the parameter into a temp (`let _t = value`), so
`register_checked_owned` now moves ownership through a copy of an owned
variable rather than clearing it. A callee can pass the value on again, so
`compile_module_cps` converts until a pass records no new transfer and keeps
only the last pass's code (`checked_owned_fn_params` is the fixpoint). This is
also where the release-before-dispatch order became real: the tree used to
emit `discard <free>` *after* the `match`, and a case body that `return`s ends
the function, so every fixture's release was skipped.

**Ownership across a module boundary (2026-11-26).** The transfer above only
works for a callee whose body *this* compilation emits: a callee lowered in its
own front-end run has no record naming the caller's provider, so its `match`
frees nothing. The caller is the side that holds `<symbol>__free`, so the
release is the caller's: `compile_module_cps` fills `emitted_callee_keys` with
the decl/monomorph/method ids it emits, and `caller_release_needed` consults it
at every non-foreign call. A call into a key that is not there is hoisted by
`caller_release_setup` at the statement boundary: it binds each transferred
union to a temporary, calls the callee, emits `discard <free>(temporary)`, and
the statement reads the result temporary (`xfer_hoisting` marks the call's own
conversion so the expression path neither refuses nor releases it twice).
The convention is exactly one owner: the callee releases a union this
compilation recorded as transferred into it, the caller releases any other
union it passes by value. Two shapes are deliberately excluded and stay
leaks rather than risking a double free or a use-after-free: a call whose
declared result is a union (the callee may return the pointer it was given) and
a call nested inside a larger expression that the statement hoist cannot
sequence (`austral` refuses that shape at compile time: "A checked union is
passed to a function whose body this compilation does not emit…"). The CPS for
`EitherConsumer.computeThrough` reads `let __xfer_arg0 =
rs_choose_consumer__adapter__checked(1); let __xfer_ret1 =
consume(__xfer_arg0); discard rs_choose_consumer__adapter__free(__xfer_arg0);
return __xfer_ret1`, and `a_union_crossing_a_module_boundary_is_released_by_the_caller`
measures 5000 allocations / 5000 frees / no live bytes (it pinned 5000/0/
`5000 * 16` before this change).

Evidence: `cargo test --offline --test either_adapters` → 4 passed. The
descriptor test measures both case names, the tags and the round-trip, refuses
a partial union block, and requires the `__free` export; the wrapper test
measures both cases and every refusal through the real ABI (wrong payload,
unknown tag, non-zero status, a `Bool` word of 2) plus freeing an answered
union, freeing the shared refusal value, and a null release; the two live tests
run the real front-end over `umbrella/modules/EitherImport.aum` and
`ResultImport.aum`, assert the emitted descriptor carries the union, both case
names and `failure-payload Int64` with the layout's tags (Either 1/0, Result
0/1), build and load the wrapper, require the CPS to name
`<symbol>__free`, compile it, and execute `computeRight` → 11 / `computeLeft` →
22, `computeOk` → 11 / `computeErr` → 22, and `computeThrough` → 11 (the
checked union crosses into `consume` and is released there — same module). `cargo test
--offline --lib --test checked_adapters --test callbacks_retained` → 110/3/3
passed; `dune build lib/ bin/ -j 4` under `nix develop
"git+file://$PWD#ocaml"` → exit 0. Both fixtures are in `scripts/cps-corpus`
(marked `@cps`, because the checked call is JIT-only and the C backend refuses
the generated symbol): `scripts/isa-census --corpus` → 14 modules, 1024 opcode
reads, 23 distinct, 23 declared, 0 uncovered, and the empty
`UNREACHABLE_OPCODES` pin still holds. `scripts/clif2mm0 --write` re-measured
the corpus at 20 forms / 918 instructions, and the dependent content pins
(`store_projection.mm0`/`.mm1`, the toy's citation of it, and the two
`proof_chain` artifacts) were refreshed to the new digests.

**The free path, measured (2026-11-26).** `umbrella/tests/either_allocations.rs`
builds the same generated wrapper in a crate with a counting global allocator
and exports its counters, so the allocation and release of the wrapper's
`Box<[u64; 2]>` are observed rather than inferred. 2000 `__checked` + `__free`
pairs allocate exactly 2000 times, free exactly 2000 times and leave no live
bytes; 500 unreleased calls are visible as 500 live 16-byte allocations, and
releasing them returns the counter to its baseline (the counter can see the
leak it is checking for); and 5000 JIT executions of `computeThrough` allocate
5000 times, free 5000 times and leave nothing live — the callee's `match`
releases the union it was passed. Measured negative control: with the release
moved back after the case dispatch, the same test fails at the JIT step with
`the callee's match releases the union it was passed: left: 0, right:
5000` — the returning cases skip the discard — and with the release before the
dispatch it passes.

The file now carries three measurements. `a_concrete_method_releases_the_union_it_is_passed`
uses `umbrella/modules/EitherMethod.aum`, where the checked union is an
argument of a concrete instance method (`Sink(Int64)`'s `send`, so the call is
an `MConcreteMethodCall`): 5000 JIT calls allocate 5000 times, free 5000 times
and leave no live bytes, because the method's own `match` releases it.
Measured negative control: with the transfer note disabled the same test fails
with `the method's match releases the union it was passed: left: 0, right:
5000`. `a_union_crossing_a_module_boundary_is_released_by_the_caller` compiles
`EitherProducer` and `EitherConsumer` as separate CPS artifacts, passes
`EitherConsumer`'s checked union to `EitherProducer.consume`, and measures the
release: the value crosses correctly (`computeThrough` → 11) and 5000 calls
allocate 5000 times, free 5000 times and leave no live bytes. The producer was
compiled on its own and cannot name the caller's `__free`, so the *caller*
releases the union after the call returns — `lib/Compiler_cps.ml`'s
`caller_release_setup` hoists `let __xfer_arg0 = <union>; let __xfer_ret1 =
consume(__xfer_arg0); <free>(__xfer_arg0); return __xfer_ret1` at the
statement boundary. Measured before the change, the same test pinned the leak:
5000 allocations, 0 frees, `5000 * 16` live bytes.

`cargo test --offline --test either_allocations` → 3 passed (≈149 s, mostly
the wrapper and JIT builds).

**Descriptor goldens (2026-11-26).** `test-programs/adapters/either.golden` and
`result.golden` pin the two checked-union descriptors, emitted from the two
fixtures through the CPS-only path (the C backend has no checked symbol).
`scripts/check-adapter-descriptors` compiles them and diffs byte for byte along
with the scalar and handle goldens; all four match.

Limitations: a `Result`/`Either` whose error case is empty is not admitted
(the `Option` arm is name-based). The release is emitted for the `match` that
consumes the call — directly, through the local/temp the value is bound to (the
table follows the name until the match, and a rebinding clears it), or in the
callee a call transfers it to, or by the caller when the callee's body is not
in this compilation. A result that is never matched, whose name is rebound
first, or that is passed through a function pointer (`MFptrCall`) is not
released — a leak, not a wrong free, and the linear type system makes the
unconsumed value a type error in the fixtures' shape. The cross-module case is
measured: `EitherConsumer`'s checked union reaches `EitherProducer.consume`,
which reads it correctly and does not release it (its own compilation has no
transfer record); the caller releases it after the call returns
(`a_union_crossing_a_module_boundary_is_released_by_the_caller`). The
convention that makes this sound: a checked union passed by value to a callee
whose body this compilation does not emit is owned by the caller until the call
returns, so exactly one side frees — the callee only releases a union this
compilation recorded as transferred into it. A call whose declared result is a
union is exempt (the callee may return the pointer it was given), and a call in
a position that cannot sequence the release (an operand of a larger expression)
is refused at compile time rather than silently leaked. A transferred parameter
that the callee never matches is still a leak; the transfer does not invent a
release point. A provider in a separate
dylib cannot have its panic caught by the wrapper's `catch_unwind` (`Rust
cannot catch foreign exceptions`: each Rust dylib carries its own panic
runtime), so the live test's provider does not panic; the
caught-panic-to-failure mapping is measured in the same-crate wrapper tests. A
checked Option import whose union monomorph is missing locally is resolved by
shape; the compiler refuses rather than guesses when more than one
`Option`-shaped layout exists.

## U17 — one bundled CPS artifact and a derived build order (slice, 2026-11-26)

**The bundle.** The CPS lowering writes one module's functions per `compile_mod`
call, each truncating `--emit-cps`, so the umbrella compiled one artifact per
dependency prefix (`[A]`, `[A, B]`, `[A, B, C]`) and loaded them all into the
JIT. `--emit-cps-bundle` (with `--emit-cps-only`) accumulates every module's
functions in `Compiler.bundled_functions` and writes the artifact once, from
`Compiler.flush_cps_bundle`, after the whole source list has been lowered
(`Vm_plugin`'s compiler calls it). The per-module `CPS JIT: module <name>`,
export lines and adapter-descriptor writes are unchanged; the one
`CPS JIT: Generated <n> functions (<m> bytes)` / `Emitted CPS binary to <path>`
pair describes the bundle, which is the line the host front-end already parses.
A lowering failure raises before the flush, so no partial artifact is written;
`--emit-cps-bundle` without `--emit-cps-only` is refused by `CliEngine`.
`umbrella/src/frontend.rs` passes the flag and `umbrella/src/main.rs` now
compiles the source list once (`let artifacts = vec![frontend::compile(austral,
&ordered, liquid_required)?]`), so the JIT holds one artifact containing every
dependency as well as the entry module.

Measured on the two-module fixture: `./austral compile
umbrella/modules/EitherProducer.{aui,aum} umbrella/modules/EitherConsumer.aum
--use-cps-jit --emit-cps-only --emit-cps-bundle …` prints one `Generated 3
functions (734 bytes)` for `consume`, `computeThrough` and `main`.
`umbrella/tests/entry.rs`'s `a_two_module_list_is_one_bundled_front_end_invocation`
uses a recording front-end (one log line per argument per invocation): a
two-module umbrella run logs exactly one `compile`, `--emit-cps-bundle`, and
both module paths, and the run returns `RESULT 7`. `cargo test --offline --test
entry` → 10 passed.

**The module list.** The list is no longer required to be *typed* in
dependency order. `frontend::check_dependency_order` first refuses the shapes
no ordering can satisfy: a module name declared twice (the refusal names both
paths and positions, because the second definition would enter the JIT's flat
function table beside the first), an import cycle among listed modules (the
refusal prints the path, e.g. A -> B -> A) and a self-import. `import_cycle` is
a DFS over the listed-only edges, so an import of a module outside the list (a
built-in, a Rust provider) cannot close a cycle here and stays the compiler's
business.

`frontend::dependency_order` then returns the build order — positions into the
source list, each module after the listed modules it imports — and
`umbrella/src/main.rs` hands the compiler that order. It is Kahn's algorithm
with the caller's order as the tie-break, so modules with no constraint between
them keep the order they were given, and the unreachable branch (leftover
modules) is a named refusal rather than an infinite loop; a genuine cycle was
already refused above. Because a client is not imported by its dependencies, it
still lands last and the bundle keeps its name. Measured by the entry test
`a_client_listed_before_its_dependency_is_compiled_after_it`: `Client.aum`
(which imports `Lib`) is passed first, and the recording front-end's argv shows
`Lib.aum` before `Client.aum`. `cargo test --offline --test entry` → 11 passed;
`cargo test --offline --lib frontend::` → 22 passed (the duplicate, self-import
and two- and three-module-cycle refusals plus the stable, the reversed and the
three-deep ordering cases).
`CliParserTest.exe` → 5 tests OK, the fifth being `--emit-cps-bundle` beside
`--emit-cps-only` (`--emit-cps=out.cps`, one module, `--target-type=tc`): the
flag parses to `true` without consuming the source list or the CPS path.

The adapter document is written once per module, but the descriptor tables
(`required_adapters`, `required_handles`) are module-level and never reset, so
each write is cumulative and the final one — the only one a bundled run leaves
on disk — carries every module's descriptors. Measured on the same fixture:
two `Emitted adapter descriptors` lines, and the document at the staged path
holds the consumer's `symbol rs_choose_consumer__adapter` block, which is the
only adapter the pair declares. A bundle that compiled the entry module last
would therefore still lose nothing.

Limitations: the bundle is named after the last module *built*, which is the
client in a project whose dependencies are listed as imports of it, but a
helper module listed after the client and imported by nothing keeps its place
and its name; the ordering check reads only `module`/`module body`/`import`
declaration lines, so a module whose name is spelled with an argument list or a
qualified import beyond the first token is the compiler's report, not this
check's; and two modules that declare the same adapter symbol with different
signatures are resolved last-wins by the descriptor table rather than refused
(the export list refuses that collision for functions, not yet for adapters).

## U18 — a content-addressed run cache (slice, 2026-11-26)

**What is cached.** One key covers the run's derived, non-executing artifacts,
under `<cache>/<key>/`:

* the front-end artifact (`module.cps` + `artifact.json`): the CPS bundle and
  the compiler's reported facts, including the adapter document;
* the provider build (`provider/<library>` + `provider.json`): the cdylib cargo
  produced, copied so one stable path is mapped, linked and trust-checked;
* the generated adapter crate (`adapters/<digest>/`): the compiled wrapper
  image, keyed by its rendered source, generation, provider image/path and
  bridge rlib.

The key covers the cache schema and the literal lowering arguments
(`--use-cps-jit --emit-cps-only --emit-cps-bundle --target-type=tc`), the liquid
mode, the compiler binary's bytes, every source file's bytes in the **derived
leaf-first order** (which carries both the sources and their import graph), and
— when a build is authorized — the provider crate tree, the explicit build
request (package, target dir, profile, features, locked/offline), the recorded
build-affecting environment, the `cargo`/`rustc` version report, every path
dependency the crate and workspace manifests reach, the workspace `Cargo.lock`,
and each build script's declared rerun inputs. A project
document defaults the cache to `<project dir>/.umbrella-cache`;
`--cache-dir <dir>` overrides it, and a run with no project document keeps the
cache off. The artifact event still carries
`"cache": "hit"|"miss"|"invalid"|"disabled"` and the key.

**Path dependencies and build-script inputs (2026-12-07).** The provider tree
alone is not the build. After hashing the crate directory, the key walks every
`Cargo.toml` it contains (and every manifest of a discovered dependency) and
follows `path = "..."` entries from `[dependencies]`, `[dev-dependencies]`,
`[build-dependencies]` and each `[target.<cfg>]` copy, recursively and
cycle-safe, hashing each dependency's tree outside the crate directory. A
`{ workspace = true }` entry resolves through the nearest ancestor
`[workspace.dependencies]`, and that workspace's `Cargo.lock` is hashed when it
sits above a member directory. Build scripts are read, not run: the literal
`cargo:rerun-if-changed=` files and directories are hashed (relative to the
package, an absent one recorded as absent, so creating it is a new key) and
`cargo:rerun-if-env-changed=` names are hashed by current value (presence
included). Paths that resolve inside the crate tree are skipped because the
tree hash already covers them, and `hash_root` never follows a symlink. What is
still not covered: registry crates (their bytes are not in the tree; cargo's
checksums pin them by version) and a build-script input the script composes at
run time (`format!`/environment interpolation is skipped) — the artifact's own
digest and a project's `library_sha256` remain the authority for that residue,
which the cache event states rather than hiding.

**The hit is bytes, not an admission.** The cache sits before
`trust::verify_before_build`/`verify_before_load`/`verify_artifact`,
`install_auth` and the JIT call gate; a hit still has to pass the project's
signature/descriptor pins and every `uk_*`/`uz_*` call still goes through
UK-4001. No grant, digest or signature decision is stored in the entry.

**JIT products and worker reuse (2026-12-08).** The cache stops at the bytes
the JIT consumes. Native code is not stored, because a compiled generation is
process-local in a way a file entry cannot be: its call sites bind symbol
addresses resolved while *this* process loads it (`uk_*`/`uz_*` registered from
`unfer_ffi`, adapter exports registered by exact address, the provider mapped for
the process's instance), every mediated call is attributed to the instance's authority and
capability set, the Cranelift arena is a 4 GiB reservation in this address
space, and the generation identity is the bridge's fingerprint of the CPS bytes
it compiled. The bridge has no serialized code-object format, so a cached image
would not be a generation swap but a load that skipped symbol binding and the
`uk_*`/`rs_*` call gate — a different thing from a cache hit.

The reuse that does exist is on both sides of that boundary. A warm front-end
hit skips `austral` and hands the same CPS bytes to the JIT; and a worker
compiles its one generation once before its first frame (`load_generation` →
`compile_entry_i64`) and every later `invoke` runs `execute` on that same
pointer without reloading — the second `invoke` in
`the_worker_loads_one_generation_and_serves_invoke` is explicitly the same
entry, not a reload. A supervised run therefore performs exactly one JIT
compilation of the entry, in the worker, amortised over the invokes that
process serves; a new supervised invocation is a new process and recompiles the
cached CPS it was handed. Measured: `cargo test --offline --test worker_ipc` →
**19 passed** (the reuse case named above); `cargo test --offline --test cache`
→ **9 passed**. §U23's "JIT compilation reuse" step states the worker side in
full.

**A bad entry cannot answer.** Each record is re-checked on every load: the CPS
digest is recomputed and compared, the CPS must be non-empty, the
function/export counts must be non-zero, and the recorded module list must
equal the requested one; the provider and adapter copies are re-hashed against
their records. Files are written aside and renamed into place, so a reader sees
no entry or a complete one, and two writers of one key agree because equal
inputs produce equal bytes. Concurrent invocations that share a cache directory
are serialised per key: the whole lookup→compile→store sequence holds an
exclusive advisory lock on `<cache>/<key>/.lock` (`cache::EntryLock`,
`std::fs::File::lock`), so one process populates a key and a second that
computed the same inputs waits and reads a hit, and a refusal's `invalidate`
cannot interleave with another writer's store. The lock is advisory — the
renames remain the corruption defense — and no claim is made for a filesystem
that does not carry locks. A refused entry is reported and the bad half is
removed (`invalidate` / `invalidate_provider`) before the fresh artifact is
stored — the failing test exposed that a refusal which left the bytes behind
repeated forever and recompiled on every run.

**Measured.** `cargo test --offline --lib cache::tests` → **9 passed** (the
original round trip / digest refusals / missing-entry cases, plus provider copy
round trip and corrupt-copy refusal, a key that moves on an edited provider
crate or build request and differs from a run with no provider, an adapter
digest that moves with the generation plus store/load by digest, and the two
new cases: `the_key_covers_a_path_dependency_outside_the_crate_dir` edits
`../dep/src/lib.rs` and requires a new key while a file beside the dependency
leaves it unchanged, and `the_key_covers_a_build_scripts_rerun_inputs` edits a
`cargo:rerun-if-changed=../shared/asset.txt` target and requires a new key while
a sibling the script does not name leaves it unchanged, and removing the
watched file is a new key again). With either discovery removed the matching
test fails, so both are measured rather than decorative.
`cargo test --offline --test cache` → **9 passed**: the compiler is a script
that embeds a run counter and writes a fixed adapter document, so the warm test
asserts the counter stays at 1 and the artifact is byte-identical; an edited
source, an edited `import` line, a re-written compiler binary and the liquid
mode each move the key and recompile; a truncated entry is reported as
`Invalid` and the next run is warm again; an entry whose record has not been
renamed into place yet (the intermediate state `store` leaves between its two
renames) is a `Miss`, not a corrupt entry, and the rebuild completes it; eight threads
start on one key against a compiler that sleeps 0.1 s, and exactly one miss and
seven hits are reported with the run counter at 1 and the shared entry
re-validating afterwards (with the lock acquire disabled the same test reports
eight misses, so the assertion measures the lock); with no cache directory
every run compiles. `cargo test --offline --test entry` → **12 passed**, including
`a_project_run_warms_a_project_relative_front_end_cache`: two runs of the real
binary with no `--cache-dir` write `<project dir>/.umbrella-cache`, the first
lands in the recording front-end's log once, the second reports
`front-end cache hit` and adds no invocation. `cargo test --offline --lib cli::`
→ 18 passed; `--test cli` → 8 passed.

One real-compiler measurement through the same seam (`EitherProducer.{aui,aum}`,
unoptimized test build, temporary harness, deleted afterwards): cold **749 ms**,
warm **556 ms**, same 458-byte CPS and 241-byte adapter document. The warm call
does no compiler work; its remaining cost is SHA-256 over the 9.3 MB `austral`
binary in an unoptimized build, which is why the wall-clock gap is small here
and is not presented as a speedup. The script test is the exact evidence that
the subprocess does not run.

**Generation replacement drains live handles.** A provider reload used to
retire the replaced build's retained callbacks but leave every value its handle
table still owned alive for the life of the process. `HandleRegistry::drain`
now destroys every live value and advances its slot generation; each rendered
handle adapter exports `<target>__drain`, and `adapters::load_for_jit` calls the
old builds' hooks before retiring callbacks and mapping the next crate. A live
borrow makes the table refuse, and the reload stops while the old build is
still intact instead of freeing a value a module can still read. Measured:
`cargo test --offline --no-default-features --features cedar,tier1-rs --lib
handles::tests::draining` → 1 passed (two live values drained; a held borrow
refuses the whole drain); `cargo test --offline --test handles
a_generation_replacement_drains_the_old_tables_live_values` → 1 passed (two
provider values are constructed in generation one, loading generation two drops
both to zero live, the old words are stale, and the new table mints and
destroys its own); `cargo test --offline --test callbacks_retained` → 3 passed,
so the drain-before-retire order did not change the callback retirement the
reload contract already had.

Limitations: the provider and adapter halves are covered by keying/storage
unit tests, not by a measured cold/warm provider build through the binary (only
the front-end warm path is measured end to end), so the adapter-crate reuse
assumes one adapter build per process — a second build in the same process
mints a new generation and therefore a new key; the provider key hashes what
umbrella can see (crate tree, request, environment, toolchain, the path
dependencies and workspace lockfile the manifests reach, and each build
script's declared rerun inputs) but deliberately not the cargo registry, whose
bytes are not in the tree, and not a build-script input the script composes at
run time, so a project that pins `library_sha256` is the backstop that refuses
stale provider bytes; the key includes each module's path and the
whole compiler digest, which over-invalidates on a moved tree; native code is
deliberately not cached — a fresh supervised invocation recompiles the CPS it
was handed in a new worker, so the reuse is the front-end cache plus one
generation per worker (§U23); the half-written-entry window of a shared cache directory is
tested (a reader sees a miss, never a corrupt entry, so it cannot invalidate a
writer's bytes), but genuinely concurrent invocations are not run against one
cache directory (`RUN08`).

## U19 — right-scoped, rooted filesystem capabilities (2026-11-26)

**What changed.** A directory capability is now an open descriptor, not a path
the host re-resolves. `RootDir` opens the approved root once with
`O_DIRECTORY | O_NOFOLLOW`. **FS03** (2026-12-07): a non-creating operation
asks the kernel to resolve the whole relative path from that descriptor in one
`openat2` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`,
so an escape (`EXDEV`), a symlink at any component (`ELOOP`) and a
`/proc/self/fd` reopen are refused by the kernel, not only by this crate's
lexical split; a kernel without `openat2` (`ENOSYS`/`EINVAL`) falls back to the
per-component walk with `openat(..., O_NOFOLLOW)`, where a symlink swapped in
between any two steps is likewise refused (ELOOP or ENOTDIR, classified as
`Escape`). The lexical rules stay first — empty, absolute, NUL and `..` are
refused before a syscall — but they are no longer the boundary. No path string
is handed back to the host at any point.

**FS03 — external hardlinks.** A capability never creates a second name for an
inode (there is no `link` verb), so a regular file whose `st_nlink` is above one
is reachable from a name this root does not control. Both `read` and `write`
refuse it (`Denied`), and the write preflight runs before `O_TRUNC`, so the
outside inode's bytes are never truncated. `delete` and `rename` still address
only the inside directory entry, which cannot change the other name's bytes.

`FsRights` (`read`, `write`, `create`, `list`, `delete`, `rename`, parsed from
a comma list) is what a handle carries. `InstanceCaps::new_with_grants` opens
the state directory as root 0 with the rights a document states, plus each
extra `RootGrant` (a state-directory-relative subtree and its own rights). A
granted root is provisioned inside the instance's own tree when absent; an
existing symlink or file is refused. `open_root(index)` is the only way to
reach one, and `rs_cap_open_root` exposes it to a module — with an index, never
a path. `create` and `write` remain separate, so a writer cannot grow the tree
it may only edit; `delete` refuses directories; `rename` uses
`RENAME_NOREPLACE` where the kernel has it (the old `fstatat` guard is the
documented fallback on kernels without `renameat2`).

**Grants, quota and lifetime.** The manifest accepts
`[grants] fs = ["data/", { root = "cache/", rights = "read,list" }]`; a plain
string is the historical all-rights grant, a table without `rights` is refused.
`[limits] max_write_bytes` is the cumulative write quota. The project document
adds `capabilities.rights`, `capabilities.roots` (`{ path, rights }`, relative
to `state_dir`) and `capabilities.quota_bytes`, all validated by name.

**FS08 — per-root live usage.** A root may also name a live-usage quota, which
bounds what it *holds now* rather than the writes it has ever accepted: the
manifest spells it as `live_quota_bytes` in the `{ root, rights, … }` table, and
the project document as `capabilities.state_live_quota_bytes` (root 0) or
`roots[].live_quota_bytes`. `InstanceCaps` keeps one counter per root, shared by
every handle that names it (`root_live_usage(index)` reads it): a write charges
`new_len − replaced_len`, so replacing a file charges only its growth; a delete
refunds its bytes; a rename inside the root moves none; and a write refused by
the quota restores the figure before the truncating open, so the old bytes and
the accounting both stand. This is per capability set, not a directory scan: a
file placed under the root by another process is invisible to it. The
cumulative `max_write_bytes` is unchanged and still never refunds; a live quota
follows the same swap rule as the other grants, so lowering it (or adding one
where the old grant named none) is a narrowing and raising or dropping it is an
escalation. A
hot-swap may narrow these grants but not widen them: a new path, a new right on
an existing path, a dropped quota or a larger one is refused with UK-4001.
`revoke(handle)` and `revoke_all()` are checked before every syscall and every
new open; installing a replacement or uninstalling a set revokes the old one,
so a cloned `Arc` observes a dead capability rather than one more call. Handles
hold the root through an `Arc`; closing the last one closes the descriptor.

**ABI.** `rs_cap_open_root`, `rs_cap_list` (newline-separated names, required
length negated when the buffer is short), `rs_cap_delete`, `rs_cap_rename` and
`rs_cap_revoke` join the existing verbs in `RS_FFI_SYMBOLS`, each gated by name
like any other `rs_*` call. `CAP_ERR_NOT_FOUND` (-7) and `CAP_ERR_REVOKED` (-8)
stay distinct so a caller can tell "not there" from "withdrawn" from "you may
not". The documented collision with the negated-required-length convention is
unchanged.

**Measured.** `cd safestos/cranelift && cargo test --offline
--no-default-features --features cedar,tier1-rs --lib fs_tests` → **18 passed**
(`a_live_quota_tracks_occupancy_and_refuses_before_replacing` fills a root to
its bound, refuses growth before the truncating open, refunds on delete, shows a
rename moving no bytes and a second root keeping its own figure; the FS03 case
`an_outside_hardlink_cannot_be_read_or_written` plants a hardlink to an outside
file, requires `Denied` from read and write, and checks the outside bytes and
the inside name still hold the sentinel). `cargo test --offline
--no-default-features --features cedar,tier1-rs --lib fs03_tests` → **1 passed**:
the same normal file, symlinked parent, symlinked file, lexical escape and
absolute path through the kernel `openat2` resolution and through the component
walk, plus a direct `openat2` call that asserts this host's kernel resolves the
flags (otherwise the cases would silently have taken the fallback).
The new cases: each approved root carries its own rights and index (and a root
outside index range is refused); a granted root cannot escape the state
directory (lexical `..` and a symlinked root are both refused); the quota is
cumulative and refuses before opening the target (old bytes survive); revocation
refuses every verb, a closed handle cannot be re-presented, and `revoke_all`
refuses handles that outlive it and every later open; installing a replacement
or uninstalling revokes the previous set; the ABI verbs open root 0, write,
list (`a.txt\nb.txt`), rename, delete, report `NOT_FOUND` for a missing file and
`REVOKED` after `rs_cap_revoke`; a malformed manifest entry is refused by name.
The FS07 pair pins the root as a descriptor rather than a path. Renaming the
granted directory after the set is built moves neither authority nor bytes: the
existing handle and a handle opened later from the same set still read the inode
the set was built on, a write lands in the renamed directory, and a set built
afterwards provisions a fresh empty directory at the granted name instead of
inheriting the moved one. Removing the root's path likewise keeps the
descriptor and lets `open_root` issue handles, but the kernel refuses to create
an entry in an unlinked directory, so a write is `NotFound`, the removed path is
not resurrected, and the name exists again only because a new set provisioned
it; `revoke_all` is what refuses those handles afterwards. The same pair failed
under a control that made `open_root` re-resolve the stored path: all three
assertions moved red (the two new tests plus the live-quota case, which lost the
shared occupancy figure a fresh `RootDir` does not carry).
The symlink-race case runs a swapper thread that alternates a real directory
(with `inside`) and a symlink to an outside directory for 400 reads: every read
returns `inside` or an inside-but-empty file or a typed refusal, never the
outside sentinel, whose bytes are unchanged afterwards. The same run measured
`cargo test --offline --lib project::tests` → **23 passed** (including the live
quota fields and a case proving the document's live quotas reach the installed
set),
including the new capability rights/roots/quota parse and the six malformed
forms, and the full bridge `--lib` suite → 142 passed, 1 failed
(`cps::a10_live_grant_tests::an_instance_context_is_the_authority_and_a_stale_one_is_refused`,
which needs `unfer-kernel` for `uk_version` to be a declared symbol and so
cannot pass in this reduced build).

Limitations: a root's authority follows its descriptor, so renaming or removing
the directory path is not a revocation — only `revoke`/`revoke_all` (or
uninstalling the set) withdraws it — and a removed root cannot be written
through, because the kernel refuses to create entries in an unlinked directory;
the hardlink defense is a link-count refusal, so a filesystem that
reports a synthetic count above one (some overlay or network filesystems) is
refused rather than bypassed; the `openat2` path is the one measured on this
host, while a kernel without it takes the component walk — held to the same
answers by `fs03_tests`, but not exercised on this host; the live counter is this capability set's accounting, so a file another process
places under the root (or one present before the set was built) is not counted
until these handles replace it; the manifest rights and the project rights are
measured at the parser and `InstanceCaps` level, and since 2026-12-07 also end
to end through `umbrella --project`: `FS09` in `scripts/test-umbrella` runs
`examples/modules/cap_fs/run_project.sh`, which uses the project document's
`grants` as the call authority and its `capabilities` block as the fs/net
authority, compares the granted read/write with the independently compiled
`reference.rs`, requires the ungranted write to be refused (`UK-4001`) with no
file created, reads PONG from a granted loopback dial, and requires an
ungranted dial to return a refusal while its listener accepts zero connections.
The oracle wants the five per-check lines in order plus exit 0, and the case's
internal negative control requires a summary-only transcript to be rejected.
Measured: `python3 scripts/test-umbrella --case FS09 --json` → 1 pass, 29.4 s
(2026-12-07, aarch64; `LD_LIBRARY_PATH` must name the front-end's bridge because
the host's `austral` has no `$ORIGIN` search path, and without it the harness
reports the explained front-end prerequisite gap rather than a failure).
`tests/capstd_tests.rs` builds and runs again under `--no-default-features`
(2026-12-08): the blocker was `src/bin/netcert.rs`, whose `main` calls
`austral_defeq_translate`, an item gated behind `unfer-kernel` — so a bridge
build without that feature tried to compile a binary that called a function
the build had configured out (`cannot find function
\`austral_defeq_translate\``). The bin now declares
`required-features = ["unfer-kernel"]` in `safestos/cranelift/Cargo.toml`, so
the capstd-disabled stub build skips it. Measured: `cargo test --offline
--no-default-features --features test-stubs --test capstd_tests` → 6 passed,
including `capstd_stub_returns_error`, 0 failed (2026-12-08, aarch64). The
capstd-*enabled* suite (`SUITE_CAPSTD`) now runs offline too — the registry
carries `cap-primitives`, which the dependency graph of `scripts/capstd-probe`
pulled. Measured, both profiles: `cargo test --offline [--release]
--no-default-features --features test-stubs,capstd --test capstd_tests` →
**6 passed**, 0 failed, the count the harness pins, so the gap note is retired
rather than carried. `FS07`'s removed/renamed-root cases landed in U19's plan
entry (`18 passed`, 2026-12-08).

## U20 — bounded network capabilities (2026-11-26)

**What changed.** A `Net` handle was previously a demo sink with a configured
peer list; it had no socket and no address policy. It is now a **dial**
capability. `safestos/cranelift/src/netstd_mod.rs` holds `NetPolicy`, which the
host builds from the manifest: `[grants] net` names approved endpoints
(`host:port`, a bare host meaning port 443, `*.example.com` matching
subdomains only), `[grants] net_ips` names the address ranges the name may
resolve into (CIDR or a single address; an empty list refuses every dial rather
than meaning "any"), `[grants] net_ca` names a PEM/DER trust-anchor bundle
relative to the module directory, and `[limits] net_timeout_ms` is the connect
and per-IO deadline (default 5 s). An empty `[grants] net` issues no policy at
all, so `open(Kind::Net)` refuses and a module can never hold a handle it could
not use. The project document has the same block under
`capabilities.network = { endpoints, allow_ips, ca, timeout_ms }`; `ca` is
relative to the project document, the parsed values are validated by field
(endpoint, CIDR, zero deadline, empty list, empty anchor), and the umbrella
`main` attaches the built policy before installing the instance.

**Enforcement point.** `NetPolicy::dial` re-checks the requested endpoint, then
resolves the name and requires **every** resolved address to be inside the
approved ranges before any connection is attempted; a name that resolves partly
outside is refused instead of retried through the denied address (the
DNS-rebinding case). The connection is `connect_timeout`-bounded and carries
read/write deadlines. With `tls` set, rustls performs the handshake during the
dial, against the granted anchors and the requested server name (DNS name or IP
SAN); a failed identity check is `CAP_ERR_TLS`, there is no plaintext fallback,
and a policy with no anchor refuses TLS outright. Redirects, proxy hops and
reconnects are not special-cased in the transport: each is a new dial through
the same handle and policy, so the destination is re-checked rather than
inheriting the first connection's verdict.

**ABI and lifetime.** `rs_cap_net_dial`, `rs_cap_net_read`, `rs_cap_net_write`,
`rs_cap_net_shutdown` and `rs_cap_net_unsupported` join `RS_FFI_SYMBOLS`. A
`Net` handle owns at most one connection; `revoke` drops it immediately and
refuses every later verb, and `close`/`revoke_all`/replacement/uninstall drop it
with the handle. `CAP_ERR_TIMEOUT` (-9), `CAP_ERR_TLS` (-10),
`CAP_ERR_UNSUPPORTED` (-11) and `CAP_ERR_IO` (-12) are distinct from both a
rights refusal and `NOT_FOUND`. UDP, listening and raw sockets have no rights
model and are refused by name (`rs_cap_net_unsupported`); an unknown operation
name is a refusal, not an accepted no-op. A hot-swap may narrow the endpoint
list, the address ranges, the deadline, or keep the same anchor; a new endpoint,
range, dropped/lengthened deadline or changed anchor is refused with UK-4001.

**Measured.** `cd safestos/cranelift && cargo test --offline
--no-default-features --features cedar,tier1-rs --lib net` → **16 passed**: the
endpoint/cidr/PEM parsers; a policy with an endpoint but no range refusing a
resolvable name; a handle without a policy never being issued; a denied endpoint
whose listener counts **zero** accepted connections; an allowed loopback dial
carrying `ping`/`pong` with the dialed peer address reported; `localhost`
resolving outside the approved ranges refused before connecting (also zero
accepts); TLS accepting a certificate for `127.0.0.1` under the granted CA and
refusing the same CA's `good.test`-only certificate for that address as
`CAP_ERR_TLS`, with no connection retained; ABI `rs_cap_net_open`/`dial`/
`revoke`/`write` and `udp`/`listen`/`raw-socket` returning
`CAP_ERR_UNSUPPORTED`; a handle token from a sibling instance's generation
refused (the reused socket token) while the issuing set still dials and reads
`pong`; and the manifest swap test narrowing endpoints/ranges/
deadline while refusing every widening direction; a resolver that does not
answer releases the caller at the deadline while a real lookup still returns
its addresses; and an executed HTTP redirect fixture where the second hop is a
fresh checked dial — followed successfully when both endpoints are granted, and
refused with **zero** connections to the target when only the redirecting
endpoint is; and an executed `CONNECT` proxy hop, where granting the proxy
carries the hop to a target the endpoint list does not name while a direct dial
to that same target is still refused in the same run, and where granting only
the target refuses the proxy with **zero** accepts. The TLS fixtures are local
(CA, a `localhost`+`127.0.0.1` server certificate and a `good.test`-only one,
same key) under `tests/fixtures/tls/`; no public network is contacted. The U19
regression run `--lib fs_tests` → **14 passed**. Umbrella `cargo test --offline
--lib project::` (reduced bridge features) → **15 passed**, including the new
network parse/build test and seven malformed forms named by field;
`cargo check --offline --bin umbrella` → 0. The full reduced-feature bridge
`--lib` suite → 156 passed, 1 failed: the pre-existing
`cps::a10_live_grant_tests::an_instance_context_is_the_authority_and_a_stale_one_is_refused`,
which needs `unfer-kernel` for `uk_version` to be a declared symbol and cannot
pass in this reduced build. `cargo check --offline --lib` in `umbrella` (reduced
bridge features) also passes, with `Cargo.toml` and `Cargo.lock` restored
afterwards.

Limitations: resolution is bounded for the *caller* by running `getaddrinfo` on
its own thread, but the lookup itself cannot be cancelled, so an abandoned
thread can linger until the resolver returns (it cannot stall the dial). There
is no HTTP/TLS client library on top — the redirect fixture lives in the test,
and proxy, redirect and credential policy belong to the module's protocol; the
capability enforces the **dial** (and TLS identity), not application headers. The trust
anchor is a file named by the manifest, not the host's system root store; a
module with no `net_ca` cannot use TLS at all. Only outbound TCP is represented.
The project wiring is measured at the document/`InstanceCaps` level and by
`cargo check` of the binary, not by a full project run that dials (no fixture
project executes a network call yet); NET03's redirect and proxy hop are
executed loopback fixtures, and the hop's verdict is the proxy's, not the
tunnel target's — the fixture makes that boundary visible rather than claiming
the target was vetted. NET05 (2026-12-09): every
handle token is `(generation << 32) | index`, stamped from a process-wide
counter, so a socket token reused by a sibling or reloaded instance (whose
table also starts at 1) is refused by generation before the policy or the
table is consulted; `net_tests::
a_socket_token_from_another_instance_generation_is_refused` measures that (and
that the issuing set's token still dials and reads `pong`), and the same test
fails with the generation comparison disabled.

## U22 — a capability workflow example (bounded start, 2026-11-27)

`examples/modules/cap_fs/` is the start of the real capability workflow: the
instance root is that directory, the only approved subtree is `data/` with the
`read` right, and the state root itself carries no rights. `./run.sh` builds
`safestos/cranelift/src/bin/capfsdemo.rs` and runs it over the example:
`rs_cap_open_root(1)` names the approved root, `rs_cap_read` reads
`data/records.txt` into a caller buffer and the bytes are compared to a direct
`std::fs::read` of the same file (the independent oracle), `../outside/sentinel.txt`
must return exactly `CAP_ERR_REFUSED`, `outside/sentinel.txt` must be unchanged
afterwards, and a write under the read grant must be refused without creating a
file.

Measured 2026-11-27 (reduced bridge features `cedar,tier1-rs` because the
sibling `unfer` checkout is mid-merge): `bash examples/modules/cap_fs/run.sh` →
exit 0 with

```
granted read: data/records.txt -> 23 byte(s), identical to a direct std::fs::read
denied read: data/../outside/sentinel.txt -> refused (code -5), no bytes copied
outside sentinel: unchanged at …/outside/sentinel.txt (17 byte(s))
write under a read grant: refused (code -5), no file created
capfs workflow: granted read matched, traversal refused, sentinel intact
```

The read is genuinely mediated by the capability (handle + relative path, the
`rs_cap_*` boundary a module calls), and the traversal names a file the process
could read directly but the granted subtree does not contain, so the refusal is
about the capability rather than filesystem access.

Limitations: this measures the capability boundary, not the module runtime. No
Austral module is compiled, no provider is loaded, no JIT call is made, and the
grant is constructed in the demo binary rather than read from a project
document. U22's card still asks for the compiled module through umbrella
provider loading, a scoped callback, a granted output capability, a project
document carrying the same grant, and perturbation of the input so a canned
output cannot pass. `examples/modules/rust_kv` remains the unimplemented status
demo guarded by `scripts/test-umbrella --case HAR02`; this example does not
replace or relax that guard.

### Compiled-module path (2026-11-27)

U22's module runtime half now runs. `examples/modules/cap_fs/CapFs.aum` is a
real Austral module compiled by the stock front end to `module.cps`
(`gen_cps.sh`, committed so a fresh checkout needs no OCaml); `modhost` loads
that CPS under `module.toml`, installs the instance capability set and invokes
`compute` through the JIT. The module itself calls `rs_cap_open_root`,
`rs_cap_read` and `rs_cap_write` with pointer/length words, so every verb is
gated by the manifest's `kernel` grants and every root by its `fs` grants.

`bash examples/modules/cap_fs/run.sh` (reduced bridge features
`cedar,tier1-rs`; `modhost` rebuilt from current sources at
`safestos/cranelift/target/release/modhost`) → **exit 0**:

```
granted: read data/records.txt, wrote out/result.txt (23 bytes) matching the reference
denied traversal: ../outside/sentinel.txt refused while the module ran; sentinel unchanged
perturbation: changed input produced the changed reference output (31 bytes)
denied: without the rs_cap_write grant the load is refused (UK-4001) and no file is created
```

The oracle is `reference.rs`, compiled by `rustc` on each run and given ambient
filesystem access; the output must equal its bytes, not just a length. The
perturbed run replaces the record and requires both a changed output and a
match to the perturbed reference, so a canned result fails. The denied run
removes only `rs_cap_write` from a copy of the manifest and requires exit 1,
`UK-4001` naming the verb, and no `result.txt`.

Limitations: the module's transform is a byte-for-byte copy, because the memory
builtin that would index its buffer (`positiveOffset`) lowers to an unresolved
`__embed$2` under the JIT; that is a measured compiler/JIT gap, not a grant
decision. (`load`/`store` do lower now — `Deref`/`Store` — after the 2026-11-27
front-end repair recorded under U10b, but this module does not use them.) A scoped callback, a module loopback dial, and the
umbrella project-document wiring remain, as does replacing
`examples/modules/rust_kv`'s unimplemented status demo.

## U10b — `avm-adapter-rt` extraction (2026-11-27)

UR15 closed: generated adapter cdylibs no longer link the whole bridge.

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| U10b extracted adapter runtime | passed within stated profile | `safestos/adapter-rt/` (`Cargo.toml`, `src/{lib,adapters,handles,callbacks}.rs`); bridge `pub use avm_adapter_rt::{adapters,callbacks,handles}`; `umbrella/src/{adapters,interface,cache}.rs`; umbrella tests updated to link the new rlib | `cargo test --manifest-path safestos/adapter-rt/Cargo.toml --offline` → **35 passed**; `cargo check --manifest-path umbrella/Cargo.toml --offline --lib` → 0; `cargo test --manifest-path umbrella/Cargo.toml --offline --test checked_adapters --test linking --test text_adapters` → **3 + 1 + 3 passed**; measurement: `umbrella --descriptor-document adapters.txt --build-wrappers out --provider libprovider.so` → **559 584 B**, `real 0m0.232s` (previously measured stale artifacts of **543 MB** from the 2026-11-22 run) | An adapter cdylib statically links only `avm_adapter_rt` (plus libc); `au_scalar_encode`/`au_scalar_decode` are still exported from the bridge cdylib, and `cranelift_last_error()` reads the runtime's shared per-thread slot. The extracted crate owns the error channel, so a refusal recorded inside an adapter is visible through the bridge. | `-C opt-level=2 -C strip=debuginfo` is applied to the generated cdylib; `strip=debuginfo` keeps the symbol table `dlsym` needs. The rlib path is resolved explicitly from `UMBRELLA_ADAPTER_RT_RLIB`, then `<prefix>/lib/libavm_adapter_rt.rlib`, then a dev `deps/libavm_adapter_rt-*.rlib`; U25 owns the relocatable install prefix and `doctor`. Default-feature umbrella builds still require the sibling `unfer` checkout. |

### Front-end repair that unblocked the live suites (2026-11-27)

`lib/Compiler_cps.ml` did not compile at HEAD: `Memory.store`'s
`@embed(Unit, "AU_STORE($1, $2)", …)` was lowered in *expression* position to
`Store`, a `cps_stmt` (`dune build bin/austral.exe` → `lib/Compiler_cps.ml:1135:
There is no constructor Store within type cps_expr`). Every live umbrella suite
needs that front end, so U10b's acceptance could not be measured. The repair
keeps the documented lowering and moves the store to where a store can be
emitted: `MDiscarding (MEmbed … "AU_STORE($1, $2)" …)` now converts to a `Store`
statement (0x30), and the expression-level `AU_STORE` case is gone (it had no
legal `cps_expr`). `load`/`Deref` and the pointer offsets are unchanged.

Evidence: `nix develop "git+file://$PWD#ocaml" -c dune build bin/austral.exe`
exit 0; `dune runtest --force` (with the repo-root bridge `.so` on
`LD_LIBRARY_PATH`) exit 0, every suite `OK`; the three suites that were blocked
on the stale front end now pass — `scalar_roundtrip` 3, `either_allocations` 3,
`buffer_roundtrip` 4. Together with the earlier `interface` (7),
`checked_adapters` (3), `linking` (1), `text_adapters` (3),
`callbacks_retained` (3) and `either_adapters` (4), all nine suites U10b's
acceptance names pass. The `.so` was not rebuilt (the bridge change is the
adapter-runtime extraction, which these OCaml suites do not load symbols from);
that is a limitation of this run, not a claim about `make bridge`.

## U00b — harness inventory & standalone feature profile (2026-11-27)

UR21/UR22 closed: every `umbrella/tests/*.rs` suite is a harness case with a
freshly measured pin, and umbrella can build without the sibling `../unfer`.

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| U00b all 17 suites wired | passed within stated profile | `scripts/test-umbrella` (`SUITES`, `REQUIRED_CASES["build"]`); `umbrella/tests/support/harness.py` (`record_identity`) | counts measured 2026-11-27 with `cargo test --offline --test <name>`: `buffer_roundtrip` 4, `cache` 7, `callbacks_retained` 3, `checked_adapters` 3, `distributed_request` 1, `distributed_tls` 3 (two result lines), `either_adapters` 4, `either_allocations` 3, `handles` 25, `linking` 1, `policy` 6, `text_adapters` 3, plus the five already wired, re-pinned the same day after U06b added tests (`interface` 7, `scalar_roundtrip` 3, `cli` 9, `entry` 12, `cargo_select` 5); `python3 scripts/test-umbrella --list` names all 17 | `_suite_case` fails when a suite's summed `test result` total differs from its pin, so a suite cannot shrink silently | The pins came from direct `cargo test` runs; the lane was later re-run end to end (26/26, 2026-11-28, see U06b) |

## U06b — child supervision, pipe bounds, adapter staging & Cargo stream checks (2026-11-27)

UR16, UR18 and UR19 closed: no unbounded capture, no pipe hang behind a
surviving grandchild, no predictable adapter scratch path, and no artifact
mapped before its `build-finished`/target kind/host ELF have been checked.

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| UR16 bounded capture & pipe drain | passed within stated profile | `umbrella/src/process.rs` (`CAPTURE_LIMIT`, `PIPE_GRACE`, `Capture::finish`) | `cargo test --offline --lib` → **139 passed**, including `capture_is_capped_and_flagged`, `noisy_child_is_drained_to_the_end`, `leader_exit_with_a_held_pipe_returns_within_the_grace` and `orphan_pipe_does_not_wedge_the_parent` | Each stream keeps at most 8 MiB and sets `stdout_truncated`/`stderr_truncated`; the drain is a `recv_timeout` of 1 s, then a second `-pgid` kill, then the captured prefix | The cap is per stream, not a total; a child that never exits is still bounded by its own deadline, not by the cap |
| UR18 supervised children & isolated env | passed within stated profile | `umbrella/src/{main,adapters,trust,cache}.rs` via `process::run` + `process::isolate_env` (`CHILD_ENV_ALLOWLIST`) | `cargo test --offline --test {scalar_roundtrip,linking,checked_adapters,policy,cli}` → **3 + 1 + 3 + 6 + 9 passed**; `--lib` → 139 (call denial now `die_with_code(…, 1)`) | `cargo metadata` 120 s, `cargo build` 1800 s, adapter `rustc` 600 s, `nm` 60 s, toolchain probe 30 s; a runtime call denial exits `1` (operational failure), not `2` (usage) | The allowlist is the documented set; a tool that needs an unlisted variable needs a code change, not a user override |
| UR19 Cargo stream checks & host ELF preflight | passed within stated profile | `umbrella/src/cargo.rs` (`select_shared_artifact`, `validate_host_shared_library`) | `--lib` → 139, including `select_refuses_a_failed_build_finished_stream`, `select_refuses_a_non_cdylib_target_kind` and `validate_refuses_foreign_or_non_elf` | A matched artifact whose `build-finished` is not `success: true` or whose target kind is not `cdylib` is refused; a non-ELF, big-endian or foreign-`e_machine` `.so` is refused before `dlopen` | The kind check runs after the existing "no shared filename" guard, so that refusal stays reachable; only the host's `e_machine` values are accepted |
| Adapter scratch staging | passed within stated profile | `umbrella/src/adapters.rs` (`SCRATCH`, `staged_scratch`, `clear_scratch`) on `staging::Staging` | `--test checked_adapters` → 3 passed; the retained `Staging` outlives the mapped image and is cleared at exit | A fresh pid-scoped directory per build, never reused, never a `temp_dir().join("umbrella-adapters-…")` scan | Retained while the image lives, so an adapter mapped for the process lifetime keeps its directory until exit |

Full-lane evidence (2026-11-28): `python3 scripts/test-umbrella --lane build
--strict --json` → **26 selected, 26 pass, 0 fail, 0 gap, exit 0** (2727 s,
release test binaries cached). That count predates U15's driver case; the lane
now selects 27, and `SUITE_UMBRELLA_DRIVER` was measured on its own (1 pass, exit
0) rather than re-running the whole lane. The first run of the same lane exposed three
failures, all repaired here rather than re-pinned blindly: `SUITE_ADAPTERS`
still ran `cargo test --lib adapters` in the bridge crate after U10b moved the
module to `safestos/adapter-rt` (0 tests against a pin of 9); `SUITE_PROCESS`
measured 8 where the pin said 6 (U06b's capture-limit and orphan-pipe cases);
and `capstd_tests::d09` unwrapped `open(Kind::Net)` on an instance with no net
policy, which `6c4d437a` made a refusal — a pre-existing HEAD failure, fixed by
giving that instance the smallest policy that issues a net handle (6 tests, so
`SUITE_CAPSTD` moved 4 → 6).

The bridge was rebuilt in the same session (`make bridge`: release link 25m28s
plus `dune build lib/ bin/`, `./austral` refreshed), and the invariant gate on
that build reads **207 passed, 11 explained gap(s), 0 failed** (exit 0). The
gaps are environmental: GPU/MLIR/RV64-lean toolchains absent, the W5 object
digest recorded for a different arch than this host, and `distributed_trace`
unapproved in `mm0/approved/`.

Limitations: the `RUSTFLAGS`/`.cargo/config.toml` strict-mode policy (PKG07) is
recorded by `build_environment` but still not enforced, and `adapters::bind`
keeps its `RTLD_GLOBAL` mapping for forwarding (U08).
| U00b standalone profile | passed within stated profile | `umbrella/Cargo.toml`: bridge dependency `default-features = false, features = ["tier1-rs"]`, `default = ["full-bridge", "cedar"]`, `full-bridge = ["austral_cranelift_bridge/unfer-kernel"]`, `cedar = ["austral_cranelift_bridge/cedar"]` (Cedar became a separate feature on 2026-12-02 so a fuzz build can leave `cedar-policy-core` out — it hard-enables `serde_json/preserve_order`, whose `IndexMap` hash seed wobbles libFuzzer's counters; the reduced profile therefore builds with the bridge's `AllowAll` authorizer) | `cargo check --offline --no-default-features --lib` exit 0 (65 s); `python3 scripts/test-umbrella --case SUITE_UMBRELLA_POLICY --case SUITE_UMBRELLA_STANDALONE --keep --json` → **2 pass**, 6 + 6 tests, exit 0; evidence shows `bridge_features: full` / `reduced`, and `identity.json` records the dependency spec and umbrella's declared profiles | The reduced run is its own build (`--no-default-features` in its recorded argv) and is never reported as `unfer-kernel` coverage | One suite (`policy`) exercises the reduced profile; the rest of the matrix is full-bridge only |

## U22 / UR23 — real buffer transform in the compiled module (2026-11-28)

UR23 closed: `CapFs.aum` increments complete words through
`Austral.Memory`'s `positiveOffset`/`load`/`store`, and the committed CPS is
regenerated from the repaired lowering rather than reused from before it.

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| UR23 memory builtins lower to JIT instructions | passed within stated profile | `lib/Compiler_cps.ml` (`MEmbed` `*($1)`/`$1 + $2`/`$1 - $2`, `MDiscarding (MEmbed … "AU_STORE($1, $2)")` → `Store`); `examples/modules/cap_fs/{CapFs.aum,module.cps}` | `bash examples/modules/cap_fs/gen_cps.sh` → 3030 B, `grep -c __embed module.cps` = 0; `bash examples/modules/cap_fs/run.sh` exit 0: granted read/write match the `rustc` reference at 23 B, perturbed input matches at 31 B, `../outside/sentinel.txt` refused with the sentinel unchanged, ungranted `rs_cap_write` load refused (`UK-4001`) with no output file | `reference.rs` is compiled on every run and implements the same "increment each complete 8-byte word" rule; the output differs from the input, so a canned result cannot pass | The JIT moves one 64-bit word per access, so trailing bytes shorter than a word are copied unchanged; this is the documented rule both sides implement, not a general byte-wise load |
| Stale CPS and a grammar-level parse error | repaired in the same change | `examples/modules/cap_fs/{CapFs.aum,module.cps}` | The committed `module.cps` (2070 B, 2026-11-27 20:08) predated the 22:09 lowering repair; regenerating it first failed at `CapFs.aum:70` because `while offset + 8 <= length` compares a non-atomic expression and this grammar's `comp_op` takes `atomic_expression` operands. Parenthesising the sum (`(offset + 8) <= length`) compiles, and `module.adapters` is byte-identical. | `gen_cps.sh` is the only producer; `run.sh` regenerates only when the file is absent, so a stale artifact would otherwise persist silently | The committed `.cps` is a build artifact; it must be regenerated whenever the lowering changes |

## U21 — `TextAdapter` on the module run path (2026-11-28)

UR18's driver-side text gap is closed for the build path: `front_end` parses
`abi text` blocks alongside scalar/buffer/handle ones, the `artifact` event
reports them as `kind: "text"`, and step 3.5 builds their wrappers in the same
adapter crate.

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Text blocks flow through the module run path | passed within stated profile | `umbrella/src/main.rs` (`front_end` → `Ok((artifacts, buffers, handles, texts, adapters, …))`; `GeneratedAdapter::Text` in step 3.5; `descriptors` chain) | `cargo check --offline --manifest-path umbrella/Cargo.toml` exit 0; `cargo test --offline --manifest-path umbrella/Cargo.toml --bin umbrella` → 2 passed; the renderer/parser path is the already-covered `text_adapters` (3 passed) | The same `TextAdapter::parse_descriptors` / `render_text_wrapper` pair the `--descriptor-document` path uses, so the two paths cannot describe different wires | No compiler emits `abi text` yet (Austral has no text type), so this path has no in-tree producer and was not exercised end to end; it is wiring, verified by compile and the existing renderer suite |

## U21 — ordinary Rust library behind checked adapters (2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Ordinary library shapes through generated wrappers | passed within stated profile | `umbrella/tests/ordinary_library.rs`; harness `SUITE_UMBRELLA_ORDINARY_LIBRARY` (pin 1) | `cargo test --offline --test ordinary_library` → 1 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_ORDINARY_LIBRARY --json` → 1 pass, exit 0 | The test renders scalar/buffer/text wrappers from descriptor text, compiles them with the library into one cdylib and calls the real ABI: free function, inherent method, `Drop` (exactly one), concrete `sorted_unique::<String>`, owned `Vec<String>`, a `Float64` scalar return, and two fs paths. `oracle_transform` is an independent Rust computation in the test; the traversal is refused and the sentinel is unchanged. | The capability-aware read uses the bridge's `rs_cap_read`; the provider itself never holds authority. The trusted-ambient read and loopback probe are labelled and intentionally uncontained. No Austral bindings are generated from a schema (Austral has no text type), so the Rust wrapper half is what this suite drives. |

## U22 — `--project` workflow and loopback dial (2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| cap_fs through `umbrella --project` | passed within stated profile | `examples/modules/cap_fs/{run_project.sh,provider.rs,loopback.rs,NetProbe.aum}`; `umbrella/src/main.rs` (`project_auth_engine`) | `bash examples/modules/cap_fs/run_project.sh` exit 0: granted fs read/write matches `reference.rs` (23 B), ungranted `rs_cap_write` refused with `UK-4001` and no file, loopback dial returns `RESULT 4` (`PONG`), and with no network block the dial returns a refusal while the listener accepts 0 connections | `reference.rs`; the loopback fixture asserts the `PING` it receives; the denied case keeps a listener alive and requires it to remain unaccepted. The project document is the single policy source: `grants` build the engine, `capabilities` roots/network, `trusted` pins the provider. | Fixed port 39517 (an Austral entry takes no arguments); scoped callback not covered — no module-facing callback ABI exists. `modhost`'s `run.sh` remains the independent path. |

## U22 — real `rust_kv` workflow and HAR02 (2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| rust_kv positive/negative e2e | passed within stated profile | `examples/modules/rust_kv/{run_demo.sh,RustKv.aum,kvlib.rs,reference.rs}`; `scripts/test-umbrella` (`case_har02`) | `bash examples/modules/rust_kv/run_demo.sh` exit 0: granted `data/store.jsonl` read → library summary `out/summary.txt` matches `reference.rs`, perturbed input matches the perturbed reference, traversal refused with the sentinel unchanged, `rs_cap_write` grant denial exits non-zero and writes nothing. `python3 scripts/test-umbrella --case HAR02` → 1 pass | `reference.rs` is compiled every run and shares no code with `kvlib.rs`; `HAR02` requires exit 0, the three measured lines and `RUST_KV_MARKER`, which the script writes only after every check. The old `fixtures/printed_success.txt` must still be rejected by the success-claim oracle, and an `echo PASS` mutant must produce a claim with no marker. | The library holds no authority; the module's granted roots are the only filesystem authority. Callbacks are out of scope for the same reason as above. |

Full-lane note: the harness now selects two new cases (`SUITE_UMBRELLA_ORDINARY_LIBRARY` in `build`, and the rewritten `HAR02` in `capability`). Both were measured individually. The full 28-case build lane was not re-run in this session.

## U23 — worker IPC frame contract (first step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Authenticated, bounded worker frames | passed within stated profile | `umbrella/src/worker.rs` (`MAGIC`, `VERSION`, `HEADER_LEN`, `MAX_PAYLOAD`, `Frame`, `FrameError`, `encode`/`decode`); `umbrella/src/lib.rs` (`pub mod worker`) | `cargo test --offline --lib worker` → 7 passed (139 filtered, so the existing suite is untouched) | Round trip and exact consumption; every short prefix is `Incomplete` with the total extent; a header declaring `MAX_PAYLOAD + 1` is refused **before** any payload byte arrives; the boundary frame at `MAX_PAYLOAD` is accepted; bad magic/version/kind refused; a complete frame minted for another instance is refused while the same bytes are valid for their own instance; error messages name the bound and the identity | This is the wire format only. No supervisor, worker binary, deadline/reaping, or crash fixtures yet — those are the remaining U23 steps. The frame limit bounds one frame, not total worker output; the parent-side output cap is a later step. |

## U23 — worker serve loop (second step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| One-request/one-response worker loop | passed within stated profile | `umbrella/src/worker.rs` (`serve`, `ServeError`, `UnexpectedFrame`); reuses `decode`/`encode` | `cargo test --offline --lib worker` → 13 passed (139 filtered) | Requests are answered under the same instance identity and consumed exactly; a heartbeat is answered without calling the handler; a handler refusal becomes `refused: <reason>` and the loop continues; a foreign-instance frame is refused **without calling the handler**; an oversized header is refused before its payload is read; a truncated payload is `Io(UnexpectedEof)`; a `Response` frame and an oversized reply are refused with nothing written; a clean EOF ends the loop. | The loop is generic over `Read`/`Write` and has no JIT wiring yet; the worker binary, per-generation invocation state and crash/`.init_array`/deadlock fixtures remain. Deadline, group kill and reaping on the parent side are already `process::run` (U06b), not duplicated here. |

## U23 — worker client half (third step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Client request/reply against the serve loop | passed within stated profile | `umbrella/src/worker.rs` (`request`, `read_frame`, `WorkerError` — renamed from `ServeError` because both directions use it, `WorkerError::Closed`) | `cargo test --offline --lib worker` → 15 passed (139 filtered) | Over a real `UnixStream::pair`, a client sends `Request`/`Heartbeat` and receives the matching `Response`/`Heartbeat` under the same instance; a handler refusal arrives as `refused: …`; the server exits cleanly when the client drops. A `Response` from the client is refused before anything is written, and a missing reply is `Closed`, never an empty answer. | Still no worker binary/JIT wiring. Both ends speak frames over `Read`/`Write`; process supervision is `process::run` (U06b). Crash/`.init_array`/callback-deadlock fixtures and per-generation invocation state remain. |

## U23 — worker binary and process-boundary suite (fourth step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| `umbrella_worker` over a real process boundary | passed within stated profile | new `umbrella/src/bin/umbrella_worker.rs`; `umbrella/tests/worker_ipc.rs`; harness `SUITE_UMBRELLA_WORKER_IPC` (pin 4); `src/worker.rs` now flushes every reply | `cargo test --offline --test worker_ipc` → 4 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | Spawned in its own process group with `--instance <u64>`: `status`/`echo:` replies arrive, a handler refusal is a `refused:` response and the worker stays up, closing stdin exits 0, a frame for another instance exits non-zero **without a reply**, and a header above `MAX_PAYLOAD` exits non-zero with no payload sent. Every read is bounded by a 5 s `recv_timeout`; a stuck worker is killed as a group. | The handler serves `status`/`echo:` only; the JIT-backed generation handler, per-generation state and crash/`.init_array`/callback-deadlock fixtures remain. The parent in this suite reads directly; wiring `worker::request` into the driver is a later step. |

A real defect surfaced here and was fixed rather than worked around: `serve` wrote each reply but never flushed, so a line-buffered stdout held binary frames until exit. The in-process `Vec` writer had hidden it; the process test did not.

## U23 — parent-side supervised call (fifth step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| `worker::call` spawns, bounds and reaps | passed within stated profile | `umbrella/src/worker.rs` (`call`, `kill_group`, `WorkerError::{Spawn, Timeout, Exit}`); `umbrella/tests/worker_ipc.rs` (pin now 7) | `cargo test --offline --test worker_ipc` → 7 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | `call` starts the worker in its own process group with `--instance`, exchanges one authenticated request and returns the reply after reaping; a silent worker is `Timeout { waited }` with the group killed and the call returning in well under the deadline's slack (300 ms deadline, <5 s wall); a worker that exits without replying is `Exit { code: Some(7), stderr: boom }`; an oversized outgoing payload is refused locally. The reply's identity is the requested instance. | The child's stderr is a diagnostic channel read after exit, not a second data stream; a worker that fills it without exiting is already stuck and dies at the deadline. One request per process (U23's one-generation-per-worker rule), so there is no session reuse yet; the JIT-backed handler and crash/initializer fixtures remain. |

## U23 — JIT-backed worker generation (sixth step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| One loaded generation served through `invoke` | passed within stated profile | `umbrella/src/bin/umbrella_worker.rs` (`--cps`/`--entry`, `load_generation`, `execute`); `umbrella/tests/worker_ipc.rs` (pin now 9) | `cargo test --offline --test worker_ipc` → 9 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | A hand-built CPS v1 module (`compute` returning the Int64 literal 42) is compiled once at worker start; `invoke` returns `42` twice through the same generation (no reload), a clean EOF still exits 0, and `invoke` without `--cps/--entry` is a `refused: … no generation loaded` response while `status` keeps working. `execute` uses UR17's rule: a `JIT_PANIC` with a non-null error slot is a failure, a bare `i64::MIN` is a value. Loading uses the same `compile_entry_i64` strict path the driver uses (a non-Int64 return is refused before serving, measured manually: `declares return type Unit; the strict path only admits Int64`). | One generation per process, loaded before the first frame; there is no hot generation swap. Native crash/initializer-hang fixtures, per-generation invocation accounting (effect before/after) and the driver wiring remain. The worker does not yet install project capabilities or provider mappings; its entry has no gated calls in this test. |

## U23 — JIT compilation reuse (2026-12-08)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| One JIT compile per worker generation; a new process recompiles the cached CPS | passed within stated profile | `umbrella/src/bin/umbrella_worker.rs` (`load_generation`, `execute`); `umbrella/src/cache.rs` (cache holds CPS/provider/adapter bytes only); `umbrella/tests/worker_ipc.rs` (`the_worker_loads_one_generation_and_serves_invoke`) | `cargo test --offline --test worker_ipc` → **19 passed**; `cargo test --offline --test cache` → **9 passed** | The worker compiles its generation once before serving (`compile_entry_i64` in `load_generation`, whose digest is the bridge's fingerprint of those bytes) and every `invoke` frame calls `execute` on that same pointer; a second invoke is the same entry, not a reload. A supervised driver hands the entry's CPS to the worker instead of compiling in-process, so the entry is compiled exactly once per run, in the worker. What crosses runs is the front-end cache's CPS artifact: a warm hit skips `austral`, and the fresh worker still compiles that CPS in its own process. | Native code is not a cache artifact: an image binds load-time symbol addresses (`uk_*`/`uz_*` registered from `unfer_ffi`, adapter exports by exact address, the provider mapped for the process's instance), carries the instance's authority/capability attribution, and depends on the per-process arena, so a stored image would have to skip the binding and the call gate; the bridge exposes no serialized code format. One generation per process and one request per supervised invocation means consecutive supervised runs recompile; a multi-module bundle is still refused. The in-process path likewise compiles per process. |

## U23 — native fault fixtures (seventh step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Infinite loop, overflow abort and null dereference | passed within stated profile | `umbrella/src/worker.rs` (`call_with`: extra worker args, instance still supplied by the parent); `umbrella/tests/worker_ipc.rs` (pin now 12) | `cargo test --offline --test worker_ipc` → 12 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | Three hand-built CPS modules, loaded into the worker: `while (1) {}` is `Timeout { waited: 300 ms }` and the parent returns in under 5 s; `i64::MIN - 1` is `Exit { code: None }` (the trapping subtract aborts: `SIGABRT`, not a wrapped value); `*0` is `Exit { code: None }` (`SIGSEGV`). No fault becomes a reply, and no fault hangs the parent. | `.init_array` initializer hangs and callback deadlocks are not covered yet (the worker loads no cdylib initializer; callbacks are not module-facing). Per-generation effect accounting and driver wiring remain. Faults are measured on the worker's own generation, not through project capabilities. |

## U23 — before/after-effect accounting (eighth step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Failure before vs after native entry | passed within stated profile | `umbrella/src/worker.rs` (`ENTERED_MARKER`, `entered_marker_seen`, `Timeout { waited, entered }`, `Exit { code, entered, stderr }`); `umbrella/src/bin/umbrella_worker.rs` (marker flushed before `execute`); `umbrella/tests/worker_ipc.rs` (pin now 13) | `cargo test --offline --test worker_ipc` → 13 passed; `cargo test --offline --lib worker` → 15 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | The worker writes one line, `umbrella-worker: entered generation`, to stderr and flushes it immediately before running native code. The parent reads stderr on the timeout path too. A missing generation is `Exit { code: Some(1), entered: false }` (nothing could have run, so a caller may retry); the infinite loop is `Timeout { entered: true }`, the abort and the null dereference are `Exit { code: None, entered: true }` (an effect may already have been applied, so no retry). The marker is a boundary, not proof an effect happened. | The marker is written by the worker binary, not by generated code: a generation that writes the same line itself would be indistinguishable (stderr is diagnostics, not authenticated data). Project capabilities/providers are still not installed in the worker, so "effect" is measured as "native entry", not per-`uk_*`/`rs_cap_*` call. Generation swap, `.init_array` hangs, callback deadlocks and driver wiring remain. |

## U23 — generation identity / swap-by-process (ninth step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The worker names the generation it runs | passed within stated profile | `umbrella/src/bin/umbrella_worker.rs` (`load_generation` returns the digest, `fingerprint`, `generation` request); `umbrella/tests/worker_ipc.rs` (pin now 14) | `cargo test --offline --test worker_ipc` → 14 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | `generation` answers `entry=<name> cps=<sha256>`, where the digest is the bridge's own `austral_cps_fingerprint` over the bytes it compiled, so the parent compares against the artifact it asked for instead of hashing the file on its own side. Two different CPS modules yield different digests, and a worker started without `--cps` answers `none` rather than a stale identity. A swap is therefore observable as a *new process with a new digest*; the worker never reloads in place. | No driver-side consumer yet: `umbrella` does not start workers, so the comparison is measured in the suite, not in the run path. The digest identifies the bytes handed to the JIT, not the adapters/providers a generation would bind (none are installed). `.init_array` hangs, callback deadlocks and driver wiring remain. |

## U23 — driver wiring `--supervised` (tenth step, 2026-11-28)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| `umbrella --supervised` runs the entry in the worker | passed within stated profile | `umbrella/src/cli.rs` (`supervised`, `deadline_ms`); `umbrella/src/main.rs` (`worker_program`, `run_supervised`, `report_result`, refusals); `umbrella/tests/supervised.rs` (3 tests); `scripts/test-umbrella` case `SUITE_UMBRELLA_SUPERVISED` (pin 3) | `cargo test --offline --test supervised` → 3 passed; `cargo test --offline --lib cli::` → 20 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The real driver binary hands the entry's CPS to the worker beside it and prints `RESULT 7` from a real invocation; the in-process marker `entry ... compiled, executing` is absent, and `runs in a supervised worker` is present, so the path is observed rather than assumed. An infinite loop with `--deadline-ms 300` exits non-zero with `did not reply within … after entering its generation` in <5 s. `--deadline-ms` without `--supervised` is a usage error (exit 2), so a bound cannot be silently ignored. | Only a plain single-module run: a project document is refused (capabilities are installed in-process only) and a multi-module bundle is refused (the worker loads one generation). Adapters and providers are not refused, so a module that calls one fails at worker load with the compiler's unresolved-symbol error instead of running with ambient authority — a failure, but the message is the JIT's, not the driver's. The worker does not install capabilities, so no capability-aware gated call is exercised through this path. |

## U23 — adapter cdylib load and `.init_array` hang (eleventh step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| Worker maps adapters before loading its generation | passed within stated profile | `umbrella/src/bin/umbrella_worker.rs` (`--adapter`, `load_adapters` using `policy::dlopen`); `umbrella/tests/worker_ipc.rs` (`adapter_fixture`, pin now 17) | `cargo test --offline --test worker_ipc` → 17 passed; `cargo test --offline --test supervised` → 3 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | Repeatable `--adapter <cdylib>` maps each library with `RTLD_NOW|RTLD_GLOBAL` (the driver's no-document mapping, so the JIT's global resolver sees the same symbols) **before** the generation is loaded. Three `rustc`-built fixtures: an initializer that writes a marker file proves the worker ran the constructor; a constructor that spins forever is a `Timeout { waited: 300 ms, entered: false }` with the parent back in <5 s, because the hang is inside `dlopen` and no generation exists yet; an absent library is `Exit { code: Some(1), entered: false }` naming `mapping adapter` and the path. | The flag maps libraries for their *initializer and global symbols*; it does not register adapter exports by exact address (`adapters::load_for_jit`) nor bind descriptors, so this does not yet make a capability-aware or adapter-calling module runnable in a supervised worker. The driver does not pass `--adapter` yet — that is the next step. `.init_array` hang is covered; callback deadlocks remain unreachable because no module-facing callback ABI exists (U22 limitation). |

## U23 — supervised authority and mediated artifacts (twelfth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised run carries its grants and its adapter crate into the worker | passed within stated profile | `umbrella/src/bin/umbrella_worker.rs` (`--manifest`, `load_manifest` via `safestos_load_auth_manifest`, before `load_adapters`/`load_generation`); `umbrella/src/main.rs` (`build_adapters(…, load)`, `run_supervised(…, manifest, adapter)`); `umbrella/tests/supervised.rs` (`fake_front_end_with`, `calls`, `provider_crate`, 5 tests); `scripts/test-umbrella` pin 5 | `cargo test --offline --test supervised` → 5 passed; `cargo test --offline --test worker_ipc` → 17 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | With a `rustc`-built cdylib provider (`rs_narrow(i32) -> i64`), a fake front end whose CPS is `return rs_narrow__adapter(7)` and a manifest granting that symbol, `umbrella --supervised` prints `RESULT 7`; the driver's stderr says the worker maps the wrappers and never `built and loaded`, so the driver did not map the adapter itself. The same run with a manifest granting `rs_other__adapter` exits non-zero with the worker's own `UK-4001 … rs_narrow__adapter`, so the document handed over is the authority in the worker, not an absent engine's default. | Project documents remain refused, so capabilities are still not installed in a worker and grants arrive only as `--manifest`. The worker maps exports for initializer/global-symbol resolution, not by exact address (`adapters::load_for_jit`), and a no-document run still maps the provider in the driver before the front end, so that initializer runs in both processes. Callback deadlocks remain unreachable without a module-facing callback ABI (U22). |

## U23 — exact-address adapter exports in the worker (thirteenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised worker binds adapter exports by exact address | passed within stated profile | `umbrella/src/adapters.rs` (`register_exports`, shared with `load_for_jit`); `umbrella/src/bin/umbrella_worker.rs` (`--adapter-exports` on the preceding `--adapter`, `load_adapters` registers after mapping); `umbrella/src/main.rs` (`build_adapters` returns the export list, `run_supervised` passes it); `umbrella/tests/worker_ipc.rs` (`call_body`, `grant_manifest`, pin now 19) | `cargo test --offline --test worker_ipc` → 19 passed; `cargo test --offline --test supervised` → 5 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_WORKER_IPC --json` → 1 pass, exit 0 | Two `rustc` cdylibs export the same `rs_adapter_probe` (99 and 7); the decoy is mapped first, so the same CPS without `--adapter-exports` returns `99` through global scope. With `--adapter-exports rs_adapter_probe` after the real image the worker resolves that symbol from *that* handle and registers its address, and the run returns `7`: the control is what makes the registration observable rather than assumed. A symbol the image does not export exits 1 before any frame with `does not export …` and `entered: false`; `--adapter-exports` without a preceding `--adapter`, or an empty symbol in the list, is a usage error. | Libraries are still mapped `RTLD_NOW|RTLD_GLOBAL`: that scope is what lets a word-native `rs_*` call resolve its provider through the adapter crate's `DT_NEEDED`. Only the named adapter exports are pinned by address; the provider is not registered here. The worker registers no retirement/drain hooks because it loads exactly one generation by construction, and project documents are still refused, so grants arrive as `--manifest`. |

## U23 — project capabilities and provider in the supervised worker (fourteenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A project run is supervised with its own instance, capabilities and provider | passed within stated profile | `umbrella/src/project.rs` (`auth_engine`, `bind_instance`, `install_capabilities`, shared with the in-process run); `umbrella/src/bin/umbrella_worker.rs` (`--project`, `--provider`/`--provider-exports`, setup before mapping); `umbrella/src/main.rs` (supervised no longer refuses a document, skips its own provider mapping, passes the document and admitted exports); `umbrella/tests/supervised.rs` (`provider_library`, `project_document`, `project_with_missing_ca`, pin now 7) | `cargo test --offline --test supervised` → 7 passed; `cargo test --offline --test entry --test policy` → 12 + 6 passed; `cargo test --offline --lib project` → 16 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | A document admitting a `rustc` cdylib by sha256, granting `rs_add` and declaring a capability set runs under `--supervised`: the worker loads the document, binds its instance, installs the caps (`state` appears only because that ran) and maps the provider through `ProviderSet::load`, so `RESULT 7` is a `rs_add(3, 4)` resolved from the registered address. The driver stderr names the module in its supervised-worker line and never prints `compiled, executing`. A document whose network trust anchor is missing parses and preflights but its `install_capabilities` fails in the worker (`cannot construct capabilities`), which is the refusal path a driver-side install would have taken. | Multi-module bundles are still refused (one generation per worker). No-project supervised runs still map their provider in the driver (there are no declared exports to hand over), so that initializer runs in both processes; project runs now map only in the worker. The fixture exercises grant enforcement and capability *installation*, not a capability verb called through the worker. |

## U23 — a capability verb through the supervised worker (fifteenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised project run executes filesystem capability verbs | passed within stated profile | `umbrella/tests/supervised.rs` (`app`, `var`, `open_and_close_capability`, `project_without_capabilities`, pin now 8); no production change this step | `cargo test --offline --test supervised` → 8 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | A hand-built CPS `{ let h = rs_cap_dir_open(); return rs_cap_close(h); }` runs through the supervised project path and prints `RESULT 0`: the open returned a live handle from the worker's installed capability table and the close accepted it. The control is the same CPS under the same document with `capabilities` removed — both verbs stay granted, so the compiler accepts the calls and the negative RESULT is the absent table, not a denied symbol, which is what rules out "any installed-looking setup returns 0". | The verbs are the no-buffer pair (`dir_open`/`close`); `rs_cap_write`/`rs_cap_read` take path and data pointers, so a Python-free hand-built buffer is the next fixture, and no network verb is exercised. The test asserts success and a negative control, not the handle's numeric identity or a rights-level refusal (e.g. a root opened with too few rights). |

## U23 — the supervised provider binds the document's declared ABI (sixteenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The worker binds provider exports from the document's grants, not the trusted pin list | passed within stated profile | `umbrella/src/project.rs` (`declared_provider_abi`, unit test); `umbrella/src/provider.rs` (`ProviderSet::map_only`, unit test); `umbrella/src/bin/umbrella_worker.rs` (`--provider` only; ABI computed from the document, `map_only` when empty); `umbrella/src/main.rs` (supervised passes only the library path; in-process `provider_exports` now composes the same ABI function) | `cargo test --offline --lib` → 157 passed; `cargo test --offline --test supervised` → 8 passed; `cargo test --offline --test entry --test policy` → 12 + 6 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The ABI is exactly the `rs_*` grants the document makes that are not `<target>__adapter` wrappers and that the library defines; the unit test gives the document a pinned export it never grants, a bridge verb (`rs_cap_dir_open`) and a generated wrapper, and only the two granted provider symbols come back. End to end, the capability-verb test now grants no provider symbol at all (`rs_add` is only the trusted artifact pin), so the worker maps the library through `map_only` and `RESULT 0` still comes from the installed capability table — the pin list is not the binding source. | `trusted.exports` still verifies the library's identity before mapping (unchanged), and the in-process path still binds the pin list *plus* the declared ABI because a pre-pin run may rely on it. ABI computation reads the library's dynamic symbols, so a provider that hides an export behind a version script is not bound. |

## U23 — write and read through a supervised capability (seventeenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised project run writes and reads a file through capability verbs | passed within stated profile | `umbrella/tests/supervised.rs` (`let_var`, `string_lit`, `store`, `int_lit`, `write_and_read_capability`, new test, pin now 9); no production change this step | `cargo test --offline --test supervised` → 9 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The hand-built CPS opens the worker's directory capability, builds `note.txt` as a `Span` constant (`0x21`), decomposes it with `__slot_get` into data pointer and size, stores a known 64-bit word in an `au_calloc` buffer and calls `rs_cap_write` with it; it then reads the file back into a second buffer and returns that buffer's first word. `RESULT 72623859790382856` is therefore the file's content after a real read, and the test also compares `state/note.txt` with `word.to_le_bytes()` via `std::fs` — the write is checked by the filesystem, not by the module's own report. The control is the same CPS under a document with no `capabilities`: every call stays granted, so a different RESULT and an absent file show the verbs needed the installed table. | The state root is opened with `create,read,write` because the path does not exist yet; a `read,write` grant fails at creation (`-5`), which is the rights check firing, not a bug. One 8-byte word is written (the JIT moves words, not bytes), the path is fixed, and no root-index or network verb is exercised; the control asserts a mismatch, not a specific negative code. |

## U23 — a declared capability root opened by index (eighteenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised project run opens a declared root by index | passed within stated profile | `umbrella/tests/supervised.rs` (`project_with_root`, `write_and_read_capability` now takes its opener, new test, pin now 10); no production change this step | `cargo test --offline --test supervised` → 10 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document declares `roots: [{path: "data", rights: "create,read,write"}]`; the module calls `rs_cap_open_root(1)` — an index, never a path — writes a known word to `note.txt` there, reads it back and returns it, and the test compares `state/data/note.txt` with `word.to_le_bytes()`. An approved root is provisioned inside the instance state dir, which the test discovered by inspection rather than assuming (`state/data/`), so the oracle is the actual containment boundary. Two controls: the same root with `read` only opens a handle but refuses the write, leaving no file and no round-trip word; `rs_cap_open_root(9)` returns a negative code, so a module can choose among approved roots but cannot invent one. | Roots are named by document order (index 0 is the state dir), so the fixture pins index 1; only the filesystem root kind is exercised. The read-only control asserts refusal by the missing round trip and absent file, not a specific negative code. |

## U23 — a granted loopback dial through the supervised worker (nineteenth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised project run dials a granted loopback endpoint | passed within stated profile | `umbrella/tests/supervised.rs` (`project_with_network`, `ping_loopback`, new test, pin now 11); no production change this step | `cargo test --offline --test supervised` → 11 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The module opens a net capability, dials the endpoint the document's `capabilities.network` block approves, writes `PING`, reads the reply and returns its length; the test binds a real loopback listener before the run and asserts it received exactly `PING` and replied `PONG`, so `RESULT 4` means bytes crossed the socket rather than a number the module made up. The control removes only `capabilities.network` while leaving all five verbs granted: the run returns a negative code and a second non-blocking listener is never accepted — the missing policy, not a denied symbol. | Plain TCP only (`tls = 0`); the TLS path, the peer/send/query verbs and a non-loopback `allow_ips` are not exercised. The control asserts a negative code and an unaccepted listener, not a specific error value. |

## U23 — an address-space bound on the supervised worker (twentieth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised run bounds the worker's address space | passed within stated profile | `umbrella/src/worker.rs` (`Limits`, `call_bounded`, `set_address_space`), `umbrella/src/cli.rs` (`--worker-memory-mb`), `umbrella/src/main.rs` (required `--supervised`, bound reported on the worker line); test in `umbrella/tests/supervised.rs`, pin now 12 | `cargo test --offline --test supervised` → 12 passed; `cargo test --offline --lib` → 158 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The bound is `RLIMIT_AS` set in the child between fork and exec. A generation allocating 8 GiB under a 6144 MiB cap exits without replying *after entering* its generation (the allocation fails and the null read faults), while the identical generation with no cap prints `RESULT 0` — the unbound run is the control that the failure is the bound and not this host. The measured finding: the JIT arena reserves 4 GiB of address space, so a 128 MiB cap kills the worker *before* any generation exists ("before replying", never "after entering") — the retryable side of the effect boundary. `--worker-memory-mb` without `--supervised` exits 2, and the driver's worker line names the bound it applied. | Address space only; `RLIMIT_CPU` is not set because the deadline already bounds elapsed time, and disk is bounded by the state-dir quota rather than `RLIMIT_FSIZE`. Any cap must exceed the 4 GiB arena reservation, so the useful range is coarse. The exit code is `None` (signal), asserted by its absence of a code rather than by signal number. |

## U23 — the peer allowlist and send/query in the supervised worker (twenty-first step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised project run queues a request for a configured peer only | passed within stated profile | `umbrella/tests/supervised.rs` (`project_with_peers`, `send_to_peer`, new test, pin now 13); no production change this step | `cargo test --offline --test supervised` → 13 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document states `capabilities.peers: ["sink"]`; the module opens a net handle, builds the peer id and a `PING` payload as `Span` constants, decomposes them with `__slot_get` and calls `rs_cap_send`, returning the id. The run prints `RESULT 1` (the first id a fresh handle assigns), and `state/sink.log` is absent: nothing in a worker settles a request, so a queue entry is not a delivery. A second CPS returns `rs_cap_query(net, id, 0, 0)` and prints `RESULT 0`, the pending answer. The control rewrites only the peer list to `["other"]`: the same CPS names `sink`, which the document no longer approves, and `send` refuses it with `-4` (`CAP_ERR_BAD_ARG`) before a request exists — a specific code, so "refused" is not confused with the generic `-5`. | Only the peer list and the pending/refused states are measured. `send` requires a `Net` handle, and a handle requires the `network` block, so the document carries one even though no endpoint is dialed; TLS (`tls = 1`), a non-loopback `allow_ips` and a *settled* request (a real transport, or the demo sink's `settle`) are not exercised through the worker. The sink is checked for absence, not its content. |

## U23 — the address-range half of the network authority (twenty-second step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised run refuses a dial whose resolved address is outside the approved ranges | passed within stated profile | `umbrella/tests/supervised.rs` (`project_with_allow_ips`, new test, pin now 14); no production change this step | `cargo test --offline --test supervised` → 14 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document approves `endpoints: ["127.0.0.1:<port>"]` — the exact port the test listens on — while `allow_ips` lists only `10.0.0.0/8`. The supervised `ping_loopback` run returns `-5` (`CAP_ERR_REFUSED`) and a non-blocking listener on that port is never accepted, so the dial died on the resolved address before a socket was opened. The control rewrites only the range list to `127.0.0.1`; the same CPS then returns `RESULT 4` and the listener read `PING` and replied `PONG`, so the listener was reachable and the refusal was the range. | Both the endpoint-approval check and the range check report `Denied` (`-5`), so the code alone does not say which fired; the oracle is the unchanged endpoint list plus the unaccepted socket. Only a numeric loopback target is used (no DNS), TLS is still not exercised through the worker, and the run asserts the refusal is a value (exit 0), not that the worker logged which check refused. |

## U23 — a verified TLS dial through the supervised worker (twenty-third step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised run dials a TLS endpoint its document's anchor vouches for | passed within stated profile | `umbrella/tests/supervised.rs` (`tls_identity`, `project_with_ca`, `dial_only`, `ping_loopback(port, tls)`, new test, pin now 15); no production change this step | `cargo test --offline --test supervised` → 15 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The test generates a CA and a `127.0.0.1` server certificate with `rcgen` (already a dev-dependency) and serves `PONG` from a `rustls` listener; the document names the CA by `capabilities.network.ca`. The supervised `ping_loopback(port, 1)` run returns `RESULT 4`, and the listener can only return that after completing the handshake and reading `PING` through a `rustls::StreamOwned`, so the value is a real encrypted round trip. The control removes only the anchor and returns the dial's own code through `dial_only(port, 1)`: `-10` (`CAP_ERR_TLS`), with a second non-blocking listener on the approved port never accepted — a missing anchor refuses rather than downgrading to plaintext. Writing it exposed a fixture trap: a full ping reports the *read's* `-5` after a refused dial, so the refusal code is only visible when the generation returns `rs_cap_net_dial` itself. | The trust anchor is one DER certificate for an IP SAN; an expired chain and a client certificate are not exercised through the worker (the certificate-name mismatch moved to the twenty-fourth step), and mutual TLS is untried through a project document. The control asserts the specific `-10` and an unaccepted socket; it does not assert a worker log naming the refusal. |

## U23 — hostname verification through the supervised worker (twenty-fourth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised TLS dial refuses a CA-signed peer certificate for another name | passed within stated profile | `umbrella/tests/supervised.rs` (`tls_identity(dir, san)` now takes the SAN; new `a_supervised_project_run_refuses_a_tls_peer_with_a_mismatched_name`; pin now 16); no production change this step | `cargo test --offline --test supervised` → 16 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The server certificate is generated exactly as in the twenty-third step (`rcgen`, signed by the same CA, `ServerAuth` EKU, single IP SAN) and the project document is identical — the approved endpoint, approved range and granted verbs are unchanged — except that the SAN is `127.0.0.2` while the module dials `127.0.0.1`. The run returns `RESULT -10` (`CAP_ERR_TLS`), and the peer's own `rustls::StreamOwned` read fails, so the refusal is the client's hostname check and not an unreachable listener. "Which check fired" rests on the one-value document/certificate difference together with the matched case still returning `RESULT 4`; the code alone is shared with a missing anchor and an untrusted chain. | Hostname verification only: the expired chain moved to the twenty-fifth step; a client certificate is still not exercised through a project document, and mutual TLS is untried. The peer asserts that the handshake did not complete, not which alert the client sent. |

## U23 — an expired certificate refused through the supervised worker (twenty-fifth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised TLS dial refuses an expired certificate from the trusted CA | passed within stated profile | `umbrella/tests/supervised.rs` (`tls_identity_with(dir, san, expired)`, new `a_supervised_project_run_refuses_an_expired_tls_peer`; pin now 17); no production change this step | `cargo test --offline --test supervised` → 17 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The leaf's SAN is `127.0.0.1`, the dialled address, and it is signed by the document's anchor; only its validity window (2020-01-01…2020-12-31) is wrong, the CA remaining valid 2019–2031. `rcgen::date_time_ymd` sets both windows, so no dependency was added. `dial_only(port, 1)` returns `RESULT -10` (`CAP_ERR_TLS`) and the peer's `rustls::StreamOwned` read fails. Had validity been ignored, the handshake would have completed, the peer would have read `PING`, and the run would have returned a non-negative code — so the case distinguishes "expired" from "trusted chain present". | Validity of the leaf only; a not-yet-valid certificate, a revoked chain and mutual TLS are not exercised through a project document. The peer asserts the handshake did not complete, not the specific alert. |

## U23 — the network read deadline through the supervised worker (twenty-sixth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised TLS-less dial whose peer never answers is ended by the document's `timeout_ms` | passed within stated profile | `umbrella/tests/supervised.rs` (`project_with_timeout`, new `a_supervised_project_run_times_out_a_silent_network_peer`; pin now 18); no production change this step | `cargo test --offline --test supervised` → 18 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document grants the endpoint with `timeout_ms: 300` and the run is started with `--deadline-ms 30000`. The listener accepts the TCP connection and holds it open 1.5 s without reading or writing; `ping_loopback(port, 0)` writes `PING` and its read returns `RESULT -9` (`CAP_ERR_TIMEOUT`), the code `netstd`'s `TimedOut` mapping produces. Three other outcomes are distinguishable and absent: a closed socket would read 0 bytes and print `RESULT 0`, a dial failure would be `-5`/`-4`, and a blocked read would be ended by the parent at 30 s with no `RESULT` at all. The elapsed bound (< 10 s) is a coarse guard against the parent path, not a timing measurement. | The read deadline only: the dial and write deadlines share the same policy value (`NetPolicy::timeout` sets both socket timeouts) and are not separately exercised, so "the write deadline fires" is inferred from the shared field rather than observed. |

## U23 — the capability quota through the supervised worker (twenty-seventh step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised write past the document's `quota_bytes` is refused with `CAP_ERR_TOO_LONG` | passed within stated profile | `umbrella/tests/supervised.rs` (`project_with_quota`, `write_twice`, new `a_supervised_project_run_refuses_a_write_past_its_quota`; pin now 19); no production change this step | `cargo test --offline --test supervised` → 19 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document grants `create,write` with `quota_bytes: 12`; `write_twice` writes an 8-byte word to `note.txt` twice and returns the second write's code, so `RESULT -6` is the charge on the second write, the first having been admitted. The bridge charges before opening the descriptor, so `state/note.txt` must still hold the first word — read with `std::fs`, independent of the module. The control re-runs the identical CPS against the same document with `quota_bytes: 4096`: `RESULT 8` and the file is written, which is what distinguishes the quota from a verb that fails to write. | The refusal path only: quota accounting across several files and the "a delete does not refund a write" rule are covered by the bridge's in-process unit test, not here. Quota is per capability set, so a second declared root carrying its own quota is not exercised. |

## U23 — capability confinement at a path boundary (twenty-eighth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A supervised write whose path leaves the directory capability's root is refused | passed within stated profile | `umbrella/tests/supervised.rs` (`write_named`, new `a_supervised_project_run_refuses_a_path_that_leaves_its_root`; pin now 20); no production change this step | `cargo test --offline --test supervised` → 20 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The capability is rooted at `state/`, and the module supplies the literal `../escaped.txt`. `components` refuses a `..` component before any descriptor opens, so the call returns `RESULT -5` (`CAP_ERR_REFUSED`, the code `FsError::Escape` maps to), and the independent oracle is the filesystem: `escaped.txt` does not exist in the instance directory, one level above the root. The control writes `note.txt` through the same handle, returns `RESULT 8`, and its bytes are read back from `state/note.txt` with `std::fs`, so the refusal is attributable to the path rather than to the verb or the handle. | One escape shape only. Absolute paths, NUL bytes and symlinked final components are refused by neighbouring checks in the same module (`components`, `open_final`'s `O_NOFOLLOW`) and are covered by the bridge's in-process tests, not here. The module's path is a literal, so a path assembled at runtime buys nothing extra: the check is on components, not on provenance. |

## U23 — a revoked capability handle in the supervised worker (twenty-ninth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A capability the module revokes itself is refused on the next verb | passed within stated profile | `umbrella/tests/supervised.rs` (`write_revoke_write`, new `a_supervised_project_run_refuses_a_revoked_capability`; pin now 21); no production change this step | `cargo test --offline --test supervised` → 21 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The CPS writes 8 bytes through `rs_cap_dir_open`, calls `rs_cap_revoke` on that handle, then writes again and returns the second write's code: `RESULT -8` (`CAP_ERR_REVOKED`, raised by `with_fs_handle`'s `entry.revoked` branch before any syscall). Revocation is not deletion, so `state/note.txt` must still hold the first word — read with `std::fs`. The control runs the identical two writes *without* the revoke: `RESULT 8`, which is what attributes the `-8` to the withdrawal rather than to writing the same path twice. | The per-handle revoke only. `revoke_all` — the instance's whole capability set, which unload and hot-swap use — has no module-facing verb, so it is not reachable from a fixture and stays untested at this layer. Rights withdrawal through the document (a second run with narrower `rights`) is covered by the declared-root test's control, not here. |

## U23 — an unprovided network operation in the supervised worker (thirtieth step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A network operation the capability does not provide is answered `CAP_ERR_UNSUPPORTED` | passed within stated profile | `umbrella/tests/supervised.rs` (`unsupported_verb`, `project_without_network`, new `a_supervised_project_run_answers_an_unprovided_network_operation`; pin now 22); no production change this step | `cargo test --offline --test supervised` → 22 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document grants the verb and a `network` block limited to outbound TCP; `rs_cap_net_unsupported("udp")` returns `RESULT -11`, the code `NetError::Unsupported` maps to. Two controls give the neighbouring answers: `smtp` is not a network operation this capability understands, so `NetPolicy::unsupported` returns `Denied` and the CPS reports `-5`; and the same `udp` call with the `network` block removed reports `-5` because `net_policy()` yields nothing. Three codes for three causes, so `-11` is the policy's named refusal and not a generic one. | The answer only — the run proves the documented refusal is reached, not that a UDP dial or a listen would otherwise have been attempted and served. `allow_ips`/`timeout_ms` are not consulted on this path, so it says nothing new about them. |

## U23 — a deleted path read back through the supervised worker (thirty-first step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A path the module deletes reads as `CAP_ERR_NOT_FOUND` on the next verb | passed within stated profile | `umbrella/tests/supervised.rs` (`write_delete_read`, new `a_supervised_project_run_reads_a_path_it_deleted_as_not_found`; pin now 23); no production change this step | `cargo test --offline --test supervised` → 23 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document grants `create,read,write,delete`; one generation writes `note.txt` through `rs_cap_dir_open`, calls `rs_cap_delete` on that handle, then reads the same name and returns that code. `RESULT -7` is `CAP_ERR_NOT_FOUND`, which `fs_code` produces only for `FsError::NotFound` — here `open_final`'s `ENOENT` mapping, since the read never creates. The independent oracle is the filesystem: `state/note.txt` is absent after the run and nothing but the module's own delete removed it. The control is the identical write-and-read generation without the delete: `RESULT <word>` and the 8 bytes on disk, so the `-7` is the removal and not a write/read right the document failed to grant. | The missing-file answer only. A second delete of the same name (which the bridge's in-process test covers), the "a delete does not refund a write" quota rule, and `rs_cap_rename` have no worker-level fixture. The code alone is shared with a read of a path that never existed, which is why the run pairs it with the file's absence and a control that does write the file. |

## U23 — the rename verb through the supervised worker (thirty-second step, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| A file the module renames is readable under its new name | passed within stated profile | `umbrella/tests/supervised.rs` (`rename_and_read`, `rename_missing`, new `a_supervised_project_run_renames_a_file_it_then_reads`; pin now 24); no production change this step | `cargo test --offline --test supervised` → 24 passed; `python3 scripts/test-umbrella --case SUITE_UMBRELLA_SUPERVISED --json` → 1 pass, exit 0 | The document grants `create,read,write,rename`. One generation writes an 8-byte word to `note.txt`, calls `rs_cap_rename` to `moved.txt`, then reads `moved.txt` back and returns its first word. `RESULT <word>` is only reachable if the rename moved the bytes: the name that was read was never passed to a write. The independent oracle is the filesystem — `state/note.txt` does not exist and `state/moved.txt` holds `word.to_le_bytes()`, read with `std::fs`. The control calls the same verb for `gone.txt`, a name the capability does not hold: `RESULT -7` (`CAP_ERR_NOT_FOUND`, from `stat_at`'s `ENOENT` before any rename syscall), and `state/never.txt` is not created — so a verb that returned `0` without consulting the filesystem would fail this control. | The move within one directory capability only. Renaming onto an existing name (`FsError::Exists`, which `fs_code` reports as `-5`) and a rename across two declared roots are covered by the bridge's in-process test, not here. The `rename` right itself is not separately refused through the worker (the document grants it); the declared-root test's control is the only rights-withdrawal fixture at this layer. |

## U24 — a fixed-seed fuzz corpus over the worker frame decoder (step 1, 2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The IPC frame decoder holds its contract over a fixed-seed corpus | passed within stated profile | **new** `umbrella/tests/fuzz_frames.rs` (`Rng`, `header`, `Case`, `check`, `a_well_formed_frame_decodes`, `encode_refuses_an_oversized_payload`, `the_frame_decoder_holds_its_contract_over_a_fixed_seed_corpus`); no production change this step | `cd umbrella && cargo test --offline --test fuzz_frames` → 3 passed; run in a separate `CARGO_TARGET_DIR` because the build lane held the shared one (see identity caveat below) | 8000 inputs from four fixed seeds, generated by a seeded xorshift: short inputs, headers with unconstrained fields, declared lengths at 0 / uniform / `MAX_PAYLOAD` / `MAX_PAYLOAD + 1` / `u32::MAX`, valid frames truncated at a random point, and valid frames with one flipped bit. Every answer is checked against the decoder's contract rather than a table: a decoded frame consumes exactly `HEADER_LEN + payload.len()`, never more than the input, never above `MAX_PAYLOAD`, for the expected instance, with the header's kind; `Incomplete { needed }` requires `needed >= HEADER_LEN` and `input.len() < needed`; `TooLarge` requires `declared > MAX_PAYLOAD` and at least a header of input; `ForeignInstance` must name the expected identity and a different found one; `BadMagic`/`UnsupportedVersion`/`UnknownKind` must not fire on inputs that carry the valid value. A failure prints seed, iteration, shape, expected identity and the input in hex, which is the reproducer. Non-vacuity: a well-formed frame must decode, `encode` must panic above the limit, and the loop requires more than 100 accepted inputs. | The corpus is not coverage-guided and is not claimed as one. Only one boundary is covered so far: the CLI, JSON project document, Cargo stream, CPS header/IR, descriptor text, status tags and handle words have no fuzz target yet, and at the time the plan's `robustness` lane did not exist, so this suite was run directly; since step 4 it is pinned as `SUITE_UMBRELLA_FUZZ_FRAMES` in that lane. The invariant checks run in-process; no sanitizer was used for this target. |

## U23 — full `--lane build` evidence (2026-11-29)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| All 30 `--lane build` cases pass at the current pin | passed within stated profile | rev `e68d84aa1c27d7087afba7fab7882a1a384b8949`, 55 dirty entries; supervised suite 24, worker_ipc 19 | `python3 scripts/test-umbrella --lane build --json` → 29 pass, 1 fail (`SUITE_CAPSTD exceeded its 1800.0s timeout`), cases 5489379.3 ms, exit 1; then `python3 scripts/test-umbrella --case SUITE_CAPSTD --json` → 1 pass, 0 fail, cases 447315.7 ms, exit 0 | The 29 cases that finished inside their per-case cap cover BLD08, the bridge suites (`SUITE_{SCALAR_ABI,STATIC_SEAM,TIER1,ADAPTERS,PROCESS,RSCRATE}`), all 21 `SUITE_UMBRELLA_*` suites (including `SUPERVISED` at 24 tests and `WORKER_IPC` at 19) and `SUITE_UMBRELLA_STANDALONE`. `SUITE_CAPSTD` produced no failing test: the harness killed it at its 1800 s cap while the cold `target/release` tree was still linking LTO test binaries, so its evidence file records the timeout and nothing else. Re-running that one case against the warm artifacts returns 6 passed in 447 s, which is why the lane is recorded as 30/30 with that re-run named rather than as a clean single run. | The lane's own exit status was 1. This is evidence that every case passes, not that one invocation passes within its caps on a cold tree; on this host the first release build of the bridge test binaries costs more than the 1800 s cap, so a from-scratch lane run must either pre-build the release artifacts or raise that cap. `SUITE_CAPSTD` was measured alone, so its 447 s is a warm-tree figure. |

## U24 — a fixed-seed fuzz corpus over the CPS header/IR boundary (step 2, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The CPS header/IR boundary holds its contract over a fixed-seed corpus | passed within stated profile | **new** `safestos/cranelift/tests/cps_fuzz.rs` (`Rng`, `module_v2`, `healthy_module`, `INTRINSICS`, `gen_body`, `gen_module`, `Case`, `check` and the three tests); one production change: `check_intrinsic_arity` in `safestos/cranelift/src/cps.rs`, called from `emit_expr` and `emit_stmt_list` | `cd safestos/cranelift && cargo test --offline --test cps_fuzz` → 3 passed; `cargo test --offline --test cps_tests` → 42 passed, 1 ignored, exit 0 | 1200 generated modules from four fixed seeds, each case produced by a seeded xorshift in one of seven shapes: pure noise (empty included), a magic field with nothing usable behind it, valid magic with hostile header fields (module-name length and function count at 0/1/2/3/`u32::MAX`/uniform), one function header whose body length is one short, one long, `u32::MAX` or exact, a generated body through the real emitter, a valid module truncated at a random point, and a valid module with one bit flipped. Bodies cross `0x07`/`0x04` intrinsic calls at and below their minimum arity in tail, value (`let`) and store positions, unknown opcodes, string literals whose declared length exceeds the input, and arbitrary bytes. The contract asserted for every input is `Ok(CpsModule)` or `Err(String)` — an unwind is caught and reported with seed, iteration, shape and hex input, and an accepted module must have `name_map.len() == signatures.len()`. Non-vacuity is checked in both directions (at least 20 accepted, at least 500 refused). The red run found a real panic: `__record_new` with zero operands indexed an empty `args` at `cps.rs:392`; `check_intrinsic_arity` now refuses a short intrinsic call before emitting operands (`__slot_get`/`__ptr_slot_get` 2, `__deref`/`__record_new` 1, `__union_new` 2). | The generator bounds body nesting, so a deeply nested body is not exercised (the reader has no depth limit to test against yet). The corpus is not coverage-guided and is not claimed as one. Only the CPS header/IR boundary is covered by this step; the CLI, JSON project document, Cargo stream, descriptor text, status tags and handle words still have no fuzz target, the `robustness` lane did not exist when this step ran, so the suite was run directly; since step 4 it is pinned as `SUITE_CPS_FUZZ` in that lane. |

## U24 — the `robustness` lane pins both fuzz corpora (step 4, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The `robustness` lane runs both fixed-seed corpora and pins their counts | passed within stated profile | `scripts/test-umbrella`: `SUITE_CPS_FUZZ` (`safestos/cranelift`, release, 3 tests), `SUITE_UMBRELLA_FUZZ_FRAMES` (`umbrella`, debug, 3 tests), `ROBUSTNESS_SUITES`, and `REQUIRED_CASES["robustness"]`; no test or production source changed | `python3 scripts/test-umbrella --lane robustness --json` → 2 selected, **2 pass, 0 fail, 0 gap**, cases 1193567.7 ms, exit 0; `SUITE_CPS_FUZZ` 1061640 ms (3 passed), `SUITE_UMBRELLA_FUZZ_FRAMES` 131813 ms (3 passed). `--list` reports the `build` lane still at 30 cases and names exactly the two robustness cases | The suites are the corpora from steps 1 and 2, run through the harness's own `cargo test --locked --offline` path and held to their pinned `3` by `_suite_case`, so a corpus that loses a test is a red case. `REQUIRED_CASES` marks both required, and `_validate_inventory` refuses a required case that is missing, not marked required, or assigned to another lane; the `build` lane's selection is unchanged (30 cases) because `ROBUSTNESS_SUITES` moves only these two. | The release `cps_fuzz` case spent 1061.6 s compiling/linking on a cold release tree; the corpus itself took 0.02 s. The lane does not run the Miri step (Miri needs a nightly component the harness does not provision), and the plan's remaining mutation controls are not in this lane. |

## U24 — adapter/handle runtime and the frame codec under Miri (step 3, plan item 2's Miri half, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The pure-Rust adapter/handle runtime and the frame codec are UB-clean under Miri | passed within stated profile | `safestos/adapter-rt` (`adapters.rs`, `callbacks.rs`, `handles.rs`; `libc` only) and `umbrella/src/worker.rs` via its `fuzz_frames` test; no production change | Miri was absent from the pinned 1.99.0 stable toolchain, so `rustup toolchain install nightly --profile minimal --component miri` was used for this run (rustc 1.102.0-nightly, `2be539647`, 2026-11-29). `cd safestos/adapter-rt && cargo +nightly miri test` → 35 passed, 0 failed, exit 0. `cd umbrella && cargo +nightly miri test --no-default-features --test fuzz_frames` → 3 passed, 0 failed, 102.44 s, exit 0 | Miri interprets the code and checks every pointer, bounds and provenance operation: the adapter-rt suite covers the scalar codec in `adapters.rs` (9 tests: encode/decode roundtrips, float bit preservation, checked narrowing, versioned encoding), `handles.rs` (14: word pairs, view and mutable tokens, generation wrap, live-borrow refusal, drain) and `callbacks.rs` (12: affine call scopes, thread affinity); the umbrella run re-executes the 8000-input fixed-seed corpus from step 1 against the worker frame decoder. `--no-default-features` drops the kernel feature so the run needs no sibling `../unfer` checkout; the test itself touches only the pure codec. Miri's diagnostic is explicit: `callbacks.rs:362` converts a stored integer to `*mut c_void`, so Miri warns it may miss pointer bugs behind exposed provenance; the handle and codec paths use plain references. | Miri requires nightly, so the run is not on the repo's pinned 1.99.0 compiler — a UB result is still a UB result, but the artifact is not the default toolchain. Cranelift/JIT code cannot run under Miri (it executes native code), so the bridge entry points and CPS lowering are not covered. The ASan/LSan half of plan item 2 (worker/adapter tests) is still unrun. |

## U24 — a fixed-seed fuzz corpus over the project JSON boundary (step 5, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The project document boundary holds its contract over a fixed-seed corpus | passed within stated profile | **new** `umbrella/tests/fuzz_project.rs` (`Rng`, `BASE`, `TOP_KEYS`, `Case`, `check`, `check_accepted`, `valid_document`, `gen_document` and the three tests); no production change | `cd umbrella && cargo test --offline --test fuzz_project` → 3 passed, 0 failed, exit 0; the same file is pinned as `SUITE_UMBRELLA_FUZZ_PROJECT` in the `robustness` lane and selected by `python3 scripts/test-umbrella --lane robustness --json` | 1200 documents from four fixed seeds, generated by a seeded xorshift in nine shapes: pure noise (empty included), a valid document truncated at a random byte, a valid document with one byte replaced, a wholly valid document assembled from the schema's own vocabulary, an unknown field in each section, a value of the wrong JSON type, 120–320-deep nesting, a duplicate key, and a numeric edge (`u64::MAX`, `u64::MAX + 1`, `-1`, `1e400`, `null`). Every input must return `Ok(Project)` or `Err(String)`: a panic is caught and reported with seed, iteration, shape and the document text; an error must be non-empty and name the document path; an accepted document must satisfy the invariants `validate` promises (schema 1, a named module with sources, `rs_`/`uk_`/`uz_` grant symbols without whitespace, relative non-`..` roots, a non-empty identity) and must still build an `auth_engine`. Non-vacuity in both directions: at least 20 accepted and at least 500 refused. Two further tests pin the accepting path (200 assembled documents parse and re-check) and the strictness controls (an unknown field in every top-level section is refused by name; 400-deep nesting is refused, never overflowed). | The generator states the schema's vocabulary by hand, so a field the parser adds later is not generated until this file names it; the corpus is not coverage-guided. The accepted-document invariants restate `validate` from the outside rather than re-calling it, which is the point, but `Capabilities::net_policy` (which reads a CA file from disk) is not invoked by the corpus. |

## U24 — a fixed-seed fuzz corpus over the CLI grammar (step 6, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The CLI grammar holds its contract over a fixed-seed corpus | passed within stated profile | **new** `umbrella/tests/fuzz_cli.rs` (`Rng`, `SINGLE`, `BOOLEAN`, `valid_value`, `Case`, `check`, `gen_args` and the three tests); no production change | `cd umbrella && cargo test --offline --test fuzz_cli` → 3 passed, 0 failed, exit 0; pinned as `SUITE_UMBRELLA_FUZZ_CLI` in the `robustness` lane | 1600 argument vectors from four fixed seeds in nine shapes: noise over the interesting-token alphabet, a valid prefix plus noise, a repeated single-valued option (inline and separate form, each given a value its own validator accepts so the duplicate rule is what fires), a repeated switch, a truncated or extended option name, an option in value position, invalid UTF-8 in a path and in `--entry`, `--expect` at its i64 edges and malformed, and a `--` tail of option-shaped tokens. Every vector must return `Ok(Parsed)` or `Err(UsageError)` and never panic; a usage error has a non-empty message; `--help`/`--version` are an action only before `--`; an accepted `Run` has a non-empty entry, no empty module, and preserves every non-empty token after `--` as a module path in order. Non-vacuity in both directions (≥ 20 accepted, ≥ 400 refused). Two further tests restate UR12's defects as controls (a prefix is not an option; `--entry --expect 7` never consumes the flag; `--expect -7` is the one negative value; `--` makes `--help` a path) and require every single-valued option and every switch to refuse a repeat by name. | The corpus is not coverage-guided and exercises the parser, not the binary's exit statuses (the `cli` suite already covers those). Invalid UTF-8 is a Unix-only construction (`OsStringExt::from_vec`), which matches the platform the lane runs on. |

## U24 — the ten required negative mutation controls as a `mutation` lane (step 7, plan item 3, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| All ten test-matrix mutation controls verify their detector | passed within stated profile | **new** `scripts/umbrella-mutation-controls` (`CONTROLS` table, `run_control`, `_cargo_verdict`, `_harness_verdict`, backup/recovery); `scripts/test-umbrella` gains `LANES` entry `mutation`, `MUTATION_CONTROLS`, `REQUIRED_CASES["mutation"]` and ten required cases; no production source changed | `python3 scripts/test-umbrella --lane mutation --json` → **10 selected, 10 pass, 0 fail, 0 gap**, cases 1 160 624.8 ms, exit 0. Per case: MUT01 103 337.8 ms, MUT02 32 493.8 ms, MUT03 1 742.2 ms, MUT04 1 471.2 ms, MUT05 416 333.5 ms, MUT06 388 603.5 ms, MUT07 2 224.6 ms, MUT08 172 357.0 ms, MUT09 32 901.0 ms, MUT10 8 765.1 ms. Each control was also run alone first; the lane re-runs all ten through `scripts/test-umbrella` | Each control names a matrix row, a file, an exact anchor and replacement, a detector command, the tests that must fail, and at least one test that must still pass. The driver requires the baseline command green, the anchor to occur exactly once, the mutated file hash to differ, the named tests to print `... FAILED` (return code non-zero) while the named unaffected test prints `... ok`, then restores the original bytes and requires the sha256 to equal the pre-run value. The detectors that fired: MUT01 `cargo::tests::selects_the_wanted_target_and_ignores_other_shared_libraries`; MUT02 `trust::tests::a_changed_typed_signature_is_refused`; MUT03 `handles::tests::a_slot_whose_generation_would_wrap_is_retired_not_reused`; MUT04 `handles::tests::a_live_borrow_blocks_mutation_and_destruction_until_released`; MUT05 `d09::handles_are_instance_scoped_bounded_and_never_reach_a_denied_target`; MUT06 `uk_call_denied_under_deny_all` + `uk_call_denied_when_grant_missing`; MUT07 `a_status_word_is_checked_and_domain_edges_are_not_statuses`; MUT08 `process::tests::a_hanging_child_is_killed_at_the_deadline_and_reaped`; MUT09 `cache::tests::a_stored_artifact_round_trips_and_a_shortened_cps_is_refused`; MUT10 the harness `HAR02` case. MUT05 and MUT06 use debug bridge test binaries: a release relink costs more than the rest of the lane and the control is about a decision, not optimization. | **Deviation from the matrix wording:** "disposable worktree/copy" is implemented as an in-place edit with the original bytes held in memory and in `<file>.umbrella-mutation-backup`, restored in `finally` and hash-verified; `--restore` recovers a run killed between the two. A separate worktree would rebuild the crate per control (MUT05 alone takes ~6 min per direction warm, ~20 min for a release link), so it was not used. What that gives up is process isolation from a concurrent reader while a control runs; what it keeps is that the tree is byte-identical at the end. MUT10 mutates the demo script, not production Rust, and the harness control it trips is the `echo PASS; exit 0` guard HAR02 already owns. MUT03 mutates the generation-reuse rule rather than the owner tag: the crate's named tests exercise generation reuse end to end, while no test resolves a foreign owner through `get`, so an owner mutation would have been undetected (and the control would have failed). |

## U24 — adapter runtime and worker tests under ASan/LSan (step 8, plan item 2's sanitizer half, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The pure-Rust adapter runtime and the worker frame/IPC tests are clean under AddressSanitizer and LeakSanitizer | passed within stated profile | `safestos/adapter-rt` (`adapters.rs`, `callbacks.rs`, `handles.rs`) and `umbrella`'s `--lib` unit tests plus `tests/worker_ipc.rs`; nightly 1.102.0 (`2be539647`, 2026-11-29) with `rust-src`; no production change | `cd safestos/adapter-rt && RUSTFLAGS="-Zsanitizer=address" ASAN_OPTIONS="detect_leaks=1" cargo +nightly test --target aarch64-unknown-linux-gnu --offline` → **35 passed, 0 failed, exit 0**. `cd umbrella && RUSTFLAGS="-Zsanitizer=address" ASAN_OPTIONS="detect_leaks=1" cargo +nightly test --target aarch64-unknown-linux-gnu --offline --no-default-features --lib --test worker_ipc` → `--lib`: **158 passed, 0 failed**; `worker_ipc`: **18 passed, 1 failed**, exit 101. The failing test is `a_null_dereference_is_a_worker_fault_not_a_result`, the suite's intentional UB fixture: ASan's SEGV handler converts the deliberate null dereference into exit code 1 where the test requires a raw SIGSEGV. Re-running the same binary with `ASAN_OPTIONS="detect_leaks=1:handle_segv=0"` → **19 passed, 0 failed, exit 0**, which pins the failure to the handler and not to the worker. | ASan is verifiably active: the instrumented test binary carries 447 `__asan*` symbols, and running it with `ASAN_OPTIONS=verbosity=1` prints the runtime's initialisation banner (with `failed to intercept '__isoc99_*'` warnings on this glibc). No run contains `ERROR: AddressSanitizer`, `SUMMARY: AddressSanitizer` or a LeakSanitizer report. The `--lib` run also covers the umbrella driver/unit tests, so the green count is larger than the worker module alone. | The `-Zbuild-std` configuration (instrumenting `std` as well) produces a binary that **segfaults at startup on this host before printing anything, even for `--list`**, with no ASan report; the crate-instrumented build above is used instead, so `std` is not instrumented. Cranelift/JIT-generated code cannot be instrumented and the `supervised`/JIT suites were not run under ASan, so this is not a sanitizer claim about generated code. The single default-mode failure is the intentional-fault fixture, recorded as an ASan/test-contract interaction rather than a finding. |

## U24 — the `robustness` lane selects all four corpora (step 9, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The `robustness` lane runs the frame, CPS, project-JSON and CLI corpora and pins each count | passed within stated profile | `scripts/test-umbrella`: `SUITE_CPS_FUZZ`, `SUITE_UMBRELLA_FUZZ_FRAMES`, `SUITE_UMBRELLA_FUZZ_PROJECT`, `SUITE_UMBRELLA_FUZZ_CLI`, all in `ROBUSTNESS_SUITES` and `REQUIRED_CASES["robustness"]`; no test or production source changed | `python3 scripts/test-umbrella --lane robustness --json` → **4 selected, 4 pass, 0 fail, 0 gap**, cases 1 168 736.5 ms, exit 0: `SUITE_CPS_FUZZ` 3 passed (1 035 311.7 ms, a release relink after the bridge source changed), `SUITE_UMBRELLA_FUZZ_CLI` 3 passed (101 654.0 ms), `SUITE_UMBRELLA_FUZZ_FRAMES` 3 passed (16 271.3 ms), `SUITE_UMBRELLA_FUZZ_PROJECT` 3 passed (15 382.3 ms) | Each suite runs through the harness's own `cargo test --locked --offline` path and is held to its pinned `3` by `_suite_case`, so a corpus that loses a test is a red case. Both new suites are required in the lane, and `_validate_inventory` refuses a required case that is missing, unrequired or assigned elsewhere. The `build` lane's 30-case selection is unchanged because `ROBUSTNESS_SUITES` moves only these four. | The CPS case's 17.3 min is almost entirely compiling and linking the release `cps_fuzz` binary; the corpus itself takes 0.02 s. The lane does not run the Miri or ASan steps (both need a nightly the harness does not provision), and the ten mutation controls live in the separate `mutation` lane. |

## U24 — fixed-seed corpora for the Cargo stream, descriptor text, status words and handle words (step 10, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The four remaining boundaries hold their contracts over fixed-seed corpora | passed within stated profile | **new** `umbrella/tests/fuzz_cargo.rs` (2 tests), `umbrella/tests/fuzz_descriptors.rs` (3), `safestos/adapter-rt/tests/fuzz_status.rs` (2), `safestos/adapter-rt/tests/fuzz_handle_words.rs` (2); `scripts/test-umbrella` gains `SUITE_UMBRELLA_FUZZ_CARGO` (2), `SUITE_UMBRELLA_FUZZ_DESCRIPTORS` (3), `SUITE_ADAPTER_RT_FUZZ_STATUS` (2), `SUITE_ADAPTER_RT_FUZZ_HANDLE_WORDS` (2) in `SUITES`, `ROBUSTNESS_SUITES` and `REQUIRED_CASES["robustness"]`; no production source changed | `cargo test --offline --manifest-path umbrella/Cargo.toml --test fuzz_cargo --test fuzz_descriptors` → 2 + 3 passed, exit 0. `cargo test --offline --manifest-path safestos/adapter-rt/Cargo.toml --test fuzz_status --test fuzz_handle_words` → 2 + 2 passed, exit 0. `python3 scripts/test-umbrella --lane robustness --json` → **8 selected, 8 pass, 0 fail, 0 gap, exit 0**, cases 4 349.5 ms (the release CPS binary was already built, so this run re-used it) | **Cargo stream:** 1200 streams from four seeds; `select_shared_artifact` must answer `Ok`/`Err` deterministically, an accepted path must be a shared-library filename offered by a line whose `package_id` and target are exactly the wanted pair and whose kind declares `cdylib`, and no artifact may be selected from a `build-finished success=false` stream; non-vacuity ≥ 20 accepted and ≥ 500 refused. **Descriptors:** 1200 documents; `Adapter::parse_descriptor` must not panic, an accepted descriptor must satisfy schema 1 / ABI 1 / non-empty symbol and target / no Unit transport word / distinct in-range tags / a union only with tags and a non-Unit payload, and must round-trip through `descriptor_text`; documents keep one block per symbol and a comment-only document is empty. **Status words:** 4096 words; only `0`/`1`/`2` decode and round-trip, every other value is `Err(word)` carrying the word, and `-1`, `i64::MIN`, `i64::MIN+1`, `i64::MAX`, `i64::MAX-1` and `3` are results, not statuses. **Handle words:** 4000 pairs; a null pair is `Malformed`, a foreign owner `ForeignOwner`, an unloaded provider `StaleProvider`, an untouched slot `Stale`, only a pair minted for a live slot reads that value, `handle_from_words` preserves both words exactly, and a read never changes `live()` | The corpora are not coverage-guided and write no reproducer file: a failure prints seed, iteration, shape and input. The descriptor generator names the schema's fields by hand, so a field added later is not generated until the file names it. The handle corpus pins one owner/kind/provider triple, which is the shape a generated wrapper uses; it does not exercise generation wrap (the unit suite does). |

## U24 — the Miri and ASan runs as a required `nightly` lane (step 11, plan item 2, 2026-11-30)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The Miri and AddressSanitizer runs are lane cases with pinned counts and a runtime-announcement control | passed within stated profile | `scripts/test-umbrella`: `LANES` entry `nightly`, `NIGHTLY_CONTROLS`, `NIGHTLY`, `REQUIRED_CASES["nightly"]`, `_nightly_host_triple`, `_nightly_case`, `_nightly_fn`, `ASAN_REPORTS` and five required cases; no production source changed | `python3 scripts/test-umbrella --lane nightly --keep --json` → **5 selected, 5 pass, 0 fail, 0 gap, exit 0**, cases 181 208.2 ms: `MIRI_ADAPTER_RT` 39 passed (59 734.1 ms; 39.14 s interpreted), `MIRI_UMBRELLA_FUZZ_FRAMES` 3 passed (116 643.4 ms; 102.44 s), `ASAN_ADAPTER_RT` 39 passed (310.7 ms), `ASAN_UMBRELLA_LIB` 158 passed (2 812.0 ms), `ASAN_UMBRELLA_WORKER_IPC` 19 passed (1 705.1 ms). The first run of the lane was red at 39 against a 35 pin: the adapter crate now also holds the status and handle-word corpora (2 + 2), so both toolchain runs execute 39 tests. The pin was corrected to 39 and the lane re-run green. The absent-nightly path was exercised with a PATH shim whose `cargo` refuses only `+nightly`: `--case MIRI_ADAPTER_RT` reports a gap carrying `install it: rustup toolchain install nightly …` and exits 0, and `--case ASAN_ADAPTER_RT --strict` exits 1 | Each case probes `cargo +nightly --version` (and `cargo +nightly miri --version` for the Miri cases) and raises an explained `[gap]` naming the `rustup` install line when the toolchain or component is absent; `--strict` makes that a red lane, so an unrunnable sanitizer case is never reported as a pass. Test counts are pinned per case. The ASan cases set `RUSTFLAGS=-Zsanitizer=address`, derive the target triple from `rustc +nightly -vV`, and require the run to contain `AddressSanitizer` (the `verbosity=1` initialisation banner) while refusing any `ERROR: AddressSanitizer`, `SUMMARY: AddressSanitizer` or `LeakSanitizer: detected memory leaks` line; `worker_ipc` additionally sets `handle_segv=0` so its deliberate null-dereference fixture still dies by SIGSEGV instead of ASan's exit 1 | The harness does not provision nightly, so on a host without it the lane prints five gaps and exits 0 (red under `--strict`). `std` is not instrumented (`-Zbuild-std` segfaults at startup on this host) and Cranelift/JIT code cannot run under Miri or ASan, so the `supervised`/JIT suites stay outside these claims. The adapter-rt pin follows the crate's whole test set, so adding an integration test there requires updating the pin and this record together. |

## U24 — coverage-guided targets for the Cargo, descriptor and frame parsers (step 12, 2026-12-01)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The three parsers are fuzzed with libFuzzer coverage feedback | passed within stated profile | **new** `fuzz/Cargo.toml` (`umbrella-fuzz`, own `[workspace]`, `libfuzzer-sys` 0.4.13, `umbrella` with `default-features = false`), `fuzz/fuzz_targets/{cargo_stream,descriptor,frames}.rs`, `fuzz/README.md`, `fuzz/corpus/<target>/base` seeds; `.gitignore` ignores `fuzz/artifacts/`; no production source changed | `cargo check --manifest-path fuzz/Cargo.toml --bins` → all three bins compile. From the repo root: `cargo +nightly fuzz run cargo_stream --fuzz-dir fuzz -- -max_total_time=30` → 200 986 execs, 2 283 new units, exit 0; `descriptor` → 223 068 execs, 760 new units, exit 0; `frames` → 231 396 execs, 29 new units, exit 0; **no crash and no `fuzz/artifacts/` entry**. An 11 s `descriptor` probe ran 70 860 execs and added 956 units, which shows the coverage feedback is live rather than a loop over a fixed seed | `cargo_stream`: the selector answers `Ok`/`Err` deterministically for the same bytes, and an accepted path is a `.so`/`.dylib`/`.dll` filename that appears in the input. `descriptor`: an accepted descriptor keeps schema 1 / ABI 1, non-empty symbol and target, no `Unit` parameter or return, distinct in-range tags, a union only with tags and a non-`Unit` payload, and round-trips through `descriptor_text`; `parse_descriptors` defines each symbol once. `frames`: `Ok` consumes exactly `HEADER_LEN + payload.len()`, never more than the input, and re-decodes from that extent; `Incomplete` only beyond the supplied bytes; `TooLarge` only above `MAX_PAYLOAD`; `ForeignInstance` only for another identity; `BadMagic`/`UnsupportedVersion` only when the bytes carry them | Bounded 30 s smoke windows, not a coverage or exhausted-search claim. The targets need nightly and `cargo-fuzz` (`cargo install cargo-fuzz --locked`); `cargo fuzz` must be run from the repo root with `--fuzz-dir fuzz` (a standalone fuzz crate does not sit under a cargo package). `umbrella` takes the bridge unconditionally, so the sibling `../unfer` checkout must exist. The generated corpus from these runs was deleted at the time; step 14 replaced the three single `base` seeds with minimized corpora |

## U24 — the nightly lane and fuzz targets on a weekly CI schedule (step 13, 2026-12-01)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The nightly lane and the coverage-guided targets run weekly in CI | implemented, first runner run pending | **new** `.github/workflows/umbrella-weekly.yml` (`nightly-lane` and `fuzz` jobs); triggers `schedule: cron "0 4 * * 1"`, `workflow_dispatch`, and push/pull-request paths for the workflow, `scripts/test-umbrella`, `fuzz/**`, the five parser sources and `safestos/adapter-rt/**` | `yaml.safe_load` parses the workflow: jobs `nightly-lane`, `fuzz`; triggers `schedule`, `workflow_dispatch`, `push`, `pull_request`. `nightly-lane` installs `nightly` with `miri,rust-src`, clones the `unfer`/`dynamic-arctic` siblings, runs `cargo +nightly fetch --locked` for both manifests and then `python3 scripts/test-umbrella --lane nightly --strict --json`, so a missing toolchain or component is red. `fuzz` installs nightly and `cargo-fuzz` and runs each of the ten targets for 60 s from the repo root with `--fuzz-dir fuzz` (halved from 120 s on 2026-12-03, once docs-only `fuzz/**/*.md` pushes stopped buying runs, so every run is a real code change; step 14 extended the loop from three to five, and the capability/cache/policy/trust extensions to ten) | The lane command is the same `--lane nightly --strict --json` measured 5/5 locally (step 11); `--strict` turns each explained toolchain gap into a failure, which is what makes an absent nightly visible on the runner. The fuzz loop is the same `cargo +nightly fuzz run <target> --fuzz-dir fuzz` invocation measured in step 12 The first real runner result is a `push` run (id `46456682893`, 2026-11-30, head `518d17d29e`, read through the public API): `nightly-lane` **passed** (5m16s, so `--strict` found no toolchain gap on the runner), while `fuzz` **failed** at the fuzz step because the committed loop ran `cargo +nightly fuzz run "$target" -- …` without `--fuzz-dir fuzz`; that invocation exits 1 with `Error: could not find a cargo project` (reproduced locally), since the repo root is not a cargo package. The fix (`--fuzz-dir fuzz` plus the two new targets) was committed as `514ed2de`, merged as `b958179a` and pushed, and a second `push` run at that head (id `46653397368`, 2026-12-01) shows it: the fuzz step ran 7m29s rather than failing in its first second, and still exited 1, with the failing log unreadable here (the job-log endpoint needs admin rights). On that same run `nightly-lane` failed on a count step 14 moved — `ASAN_UMBRELLA_LIB` ran 159 tests against a pinned 158 — reproduced locally (`--lane nightly --strict --json` → 4 pass, 1 fail) and the pin corrected to 159. `workflow_dispatch` was not exercised: the repository is public, but this environment has no `gh` and no `GITHUB_TOKEN`, and the dispatch endpoint is authenticated-only. The workflow only bounds each fuzz target at 60 s (a smoke run, not exhaustive coverage) |

## U24 — project JSON and CLI targets, a longer run and minimized corpora (step 14, 2026-12-01)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The project JSON and CLI parsers are fuzzed with libFuzzer coverage feedback, and the corpora are a minimized longer-run harvest | passed within stated profile | **new** `fuzz/fuzz_targets/project_json.rs`, `fuzz/fuzz_targets/cli.rs`, two bins in `fuzz/Cargo.toml`, `serde_json` as a fuzz-crate dependency; `umbrella/src/project.rs` gains `toml_string` and the unit test `a_control_character_in_a_name_still_builds_the_engine`; `.github/workflows/umbrella-weekly.yml` loop split into one step per target and path triggers extended; `umbrella/src/interface.rs` gives the empty parameter list one canonical spelling (the bare `params` key) and `lib/Compiler_cps.ml`'s emitter writes it; `fuzz/corpus/<target>/` now holds minimized sets | `cargo check --manifest-path fuzz/Cargo.toml --bins` → five bins compile when this row was written; the capability extension below makes it seven. Short runs: `project_json` 96 716 execs / 1 722 units and `cli` 114 167 / 929 in 20 s, exit 0. Longer 180 s runs: `descriptor` 1 169 929 execs, `frames` 1 377 318 and `cli` 824 397, exit 0; `project_json` crashed after 287 762 execs and `cargo_stream` after 668 663. After the fixes, 120 s reruns: `cargo_stream` 713 897 execs / 1 347 units and `project_json` 565 946 / 1 591, **both exit 0, no `fuzz/artifacts/` entry**. `cargo +nightly fuzz cmin <target> --fuzz-dir fuzz` then minimized the harvest to `cargo_stream` 848 files / 110 930 B, `descriptor` 510 / 56 871 B, `frames` 9 / 169 B, `project_json` 935 / 154 726 B, `cli` 339 / 47 596 B (2 641 files, 370 292 B); the two files over the minimized set are the saved inputs of the two crashes found afterwards, committed as regression seeds. A second `cmin` pass over those seeds reduced the set to 2 624 files / 367 970 B (`descriptor` 498 / 56 028 B, `project_json` 930 / 153 247 B) and dropped 17 files whose features other seeds cover; both saved inputs survived, and coverage equivalence was checked by re-merging the sets, which adds a file only when it contributes coverage: 0 files / 0 features / 0 edges in both directions for `descriptor`, and 0 / 0 / 0 in three runs for the 5 removed `project_json` files against a base without them (`project_json`'s absolute totals move by a few features between runs on unchanged input, so only the set-inclusion test is meaningful). The capability boundaries then joined as two more targets (`fuzz/fuzz_targets/capabilities.rs`, `fuzz/fuzz_targets/net_policy.rs`, `austral_cranelift_bridge` as a fuzz-crate path dep so the targets name the production parsers): `capabilities` holds `state_rights`/`root_grants`/`net_policy` to the block they came from (one grant per root from the same rights parser, absent `rights` = all, an unreadable `ca` is a refusal, an absolute `ca` is skipped rather than read), and `net_policy` holds `NetPolicy::new` to its element parsers (exactly the named rules in document order, wildcard admits a subdomain but not the bare suffix, exact hosts match case-insensitively, a range admits its own network address and not the other family, `udp`/`listen`/`raw` `Unsupported` and `tcp` `Denied`). `cargo +nightly check --bins --offline` → seven bins; 180 s runs from an empty corpus exited 0 (`capabilities` 1 310 651 execs / 3 136 units, `net_policy` 1 320 218 / 2 791); `cmin` left 1 037 files / 53 317 B and 981 / 43 473 B, and repeated passes dropped 22 and 28 more at identical feature and edge counts (1 015 / 52 972 B and 953 / 43 113 B) until a pass dropped nothing, with re-merging each set into the other adding 0 files / 0 features / 0 edges in both directions and `-runs=0` replaying 1 015 and 953 seeds clean. That makes 4 592 files / 464 055 B of committed seeds and seven 120 s steps in the weekly job. `cargo test --offline --manifest-path umbrella/Cargo.toml --lib project::tests` → 17 passed; `--test fuzz_project --test fuzz_cli` → 3 + 3 passed | **Project JSON target:** every document returns `Ok`/`Err` without a panic and parses the same way twice; a refusal is non-empty and names the document path; an accepted document has schema 1, a named module with sources, `rs_`/`uk_`/`uz_` grant symbols without surrounding whitespace, relative non-`..` roots, a non-empty identity, and builds its `auth_engine`. **CLI target:** the input is a NUL-separated argv (invalid UTF-8 preserved in paths); every vector returns `Ok`/`Err` deterministically, an error is non-empty, `--help`/`--version` win only before `--`, tokens after `--` stay module paths in order, an accepted `Run` has a non-empty entry and no empty module, and the profile is `dev`/`release`. **The two findings:** `project_json` exposed `auth_engine` rendering TOML through Rust `{:?}`, so a control character in a name produced `\u{7f}`, which TOML refuses; `auth_engine` now escapes with `toml_string`, and a unit test keeps a control character in a name parseable *and* engine-buildable. `cargo_stream` exposed the target's own `text.contains(path)` assertion: a JSON-escaped filename (`\b`) is offered by a line that does not spell it literally, so the target now decodes the artifact lines with `serde_json` and checks the matching `cdylib` line's `filenames` — stronger than the substring it replaced. Both crashing inputs pass afterwards | Bounded windows, not a coverage claim. The project target converts invalid UTF-8 lossily, because `parse` takes `&str`; the CLI target consumes the raw bytes as argv, which is the only faithful boundary there. The minimized corpora are the output of one host's libFuzzer build, so they are seeds, not an exhaustive set. Nightly and `cargo-fuzz` are required, and the sibling `../unfer` checkout must exist. `workflow_dispatch` was not exercised: this environment has no `gh` and no token. The weekly workflow's first real runner run (push `46456682893`) passed `nightly-lane` and failed `fuzz` because the committed loop omitted `--fuzz-dir fuzz`. After the fix was pushed (`b958179a`, run `46653397368`) the fuzz step ran 7m29s instead of failing at once and still exited 1, so a later target or a runner-only condition remained; the step's log could not be read without admin rights. Locally, all five targets replayed their corpora and ran a 120 s window clean, and `cargo_stream` ran 600 s clean. `nightly-lane` failed on that run because this step's new unit test raised `ASAN_UMBRELLA_LIB` to 159 against a 158 pin; the pin now reads 162 (the two tests the fuzz findings added moved it again). The loop was then split into one step per target so the job page names the failing target, and the next run (id `46666774297`, head `9e38db18`) did: `cargo_stream` passed, `descriptor` failed, the rest were skipped. A 900 s local `descriptor` run reproduced it in 74 104 execs and the finding was a **product defect**: an adapter with an empty parameter list parsed from `params ,` but rendered as `params ` (whitespace-only value, trimmed on read), so its own canonical text was refused; the compiler's emitter could produce exactly that block for a function of no arguments returning a non-word-native type. Both writers and the reader now use the bare key `params` for the empty list (`umbrella/src/interface.rs`, `lib/Compiler_cps.ml`). The crash input replays clean, `cargo test --offline --manifest-path umbrella/Cargo.toml --lib interface::tests` → 34 passed, and `dune build lib/ bin/ test/` succeeds; the OCaml suite's LiquidVC cases fail in this shell because `austral.exe` cannot load `libaustral_cranelift_bridge.so` (no `make bridge` here), unrelated to this change. The following run (id `46680971254`, head `2c56f213`) cleared `cargo_stream`, `descriptor` and `frames` and failed `project_json` in its 120 s window; a 900 s local run reproduced it, and the finding was a second **product defect**: `validate` prefix-checked the *trimmed* grant symbol but stored the raw one, so `" uz_verify"` was accepted while the authorization engine and `declared_provider_abi` compare the exact string — a document that reads as a grant and grants nothing. `validate` now refuses surrounding whitespace and names the trimmed spelling; the saved input replays clean, `--lib project::tests` → 18 passed and `--test fuzz_project` → 3 passed. The run after that fix (id `46689770318`, head `d3b67d39`) is green: `fuzz` passed all five per-target 120 s steps and `nightly-lane` passed 5/5 with `ASAN_UMBRELLA_LIB` at 162. A following run (id `46694300873`, head `a85a4de3`) was green on both jobs again after the two crash inputs were committed as corpus seeds, so they replay inside the weekly window too |

## U24 — the runner failed `net_policy`, and the parser defect it found (2026-12-02)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The weekly `fuzz` job runs every coverage-guided target | passed on a runner (2026-12-02, run `46889201689` at `4cf72626`) | `net_policy`’s oracle and `safestos/cranelift/src/netstd_mod.rs`’s bracket branch | Two push runs read through the public API: `46851636584` (head `6c159ce2`, 2026-12-02T09:30Z) and `46868361394` (head `4d0a29ba`, 11:09Z). In both, `Miri and AddressSanitizer lane` **passed** and `coverage-guided fuzz targets` **failed at step 12 `fuzz net_policy`** (45 s, then 13 `cache_key`, 14 `preflight` and 15 `trust_record` skipped); steps 6–11 (`cargo_stream`, `descriptor`, `frames`, `project_json`, `cli`, `capabilities`) passed. Step logs need admin rights (403), so the failures were reproduced locally: `{"endpoints":["::1"],"allow_ips":[]}` tripped the canonical-spelling assertion (`::1:443` is a different address and must be bracketed), and after that fix `{"endpoints":["[]"],"allow_ips":["::/0"]}` tripped it again — `Endpoint::parse("[]")` returned an endpoint with an **empty host**. `netstd_mod.rs` now requires a bracketed IPv6 literal; `cargo test --release --lib endpoint_patterns` → 1 passed (with new asserts for `[]`, `[]:80`, `[example.com]:443`, `[::1]` and bare `::1`). A third finding was the target’s own oracle: with `*.*` and `*` both granted, the bare suffix is approved by the other rule, so the wildcard claims are now made against the rule (`rule.matches`). `net_policy` then ran 180 s from the corpus, **exit 0, 1 055 759 execs, 1 184 new units**; a third push run (`46877728417` at `38aa7e21`) failed the step again, and a seed sweep (`-seed=6`) found a second parser defect: the host was not trimmed, so `example.com :55` granted a host that can never match itself and ` :55` passed the non-empty guard with a blank host. Both branches trim the host now, with unit asserts for `example.com :55`, ` :55` and `[] :55`; `net_policy` then ran 180 s clean (**1 125 848 execs**) plus four 90 s windows at seeds 11–14 (**2.07 M execs, exit 0**), `cmin` left 1 505 files / 297 612 B, the seed sweep grew that to 2 579, and a re-minimization to a fixed point left 1 517 / 278 981 B with `-runs=0` replaying them, exit 0; that set then re-opened the boundary twice — the target's oracle bracketed a bare IPv4 host (`[10.0.0.1]:443`, which the parser refuses; oracle defect, fixed to bracket only an IPv6 host) and the parser accepted `66: :606`, whose canonical spelling `66::606` is an IPv6 literal (a bare host with a colon is refused now, unit asserts included) — and after both fixes it ran 180 s clean (1 043 588 execs) with the corpus at 1 598 / 301 789 B, losing no edge of the set it replaced (the other four minimized sets: `capabilities` 1 009 / 52 897 B, `preflight` 1 287 / 52 173 B, `trust_record` 153 / 8 580 B, `cache_key` 26 / 3 437 B; every set adds 0 files / 0 edges to and from the set it replaced). Re-minimized the same way, the three pure parse boundaries settle at `cargo_stream` 848 → 834 / 107 028 B, `cli` 339 → 336 / 47 529 B and `frames` 9 / 169 B unchanged (their earlier per-set round trips reported a few residual edges because the greedy merge drops a file whose edge another selection recovers; the symmetric union test — each set merged into the other — then adds **0 new coverage edges in both directions**, and the only differences are 3–14 feature counters, which are not stable) | The runner failure is the finding: an assertion the aarch64 host’s exploration had not reached, and behind it a parser that accepted an address-less endpoint. The unit asserts pin the refusals, the corpus carries the inputs (`::1`, `[]`, `[]:80`, `[example.com]:443`, `*.*` next to `*`), and the 180 s window is measured | All ten steps and both jobs then passed on a runner again at `d3d3a591` (`46895707833`: `coverage-guided fuzz targets` 13:49:55Z→14:16:58Z and `Miri and AddressSanitizer lane` 13:49:54Z→13:55:02Z, steps 6–15 all `success`), so the weekly run is green on the re-minimized corpora, not only on the pre-minimization set (`46889201689`). After the two boundary defects that set re-opened were fixed the run passed again at `ffc928e9` (`46927308306`: `coverage-guided fuzz targets` 16:42:46Z→17:07:41Z, ten steps all `success`, `Miri and AddressSanitizer lane` 16:43:23Z→16:48:59Z), publishing steps included. `workflow_dispatch` remains unexercised: the dispatch API is authenticated-only and this environment has no token (HTTP 401) |

The weekly lane was confirmed again once every corpus was re-minimized against the deterministic build (commit `fa3cf7cd`): run `46994008259` (created 23:22:27Z) is green — `coverage-guided fuzz targets` 23:22:29Z→23:46:30Z (ten per-target 120 s steps plus `publish saved crash inputs` and `upload crash artifacts`) and `Miri and AddressSanitizer lane` 23:22:29Z→23:46:31Z (its `run the nightly lane` step 23:23:50Z→23:26:55Z), both `success`; the run carries only two `Node.js 20 is deprecated` warnings from the workflow's own actions, not from the crates or the corpora. The `ft`/`corp` counters still move between runs (see `fuzz/README.md`, "Coverage determinism"); every reported edge total is stable.

The last movable counter was removed (commit `30acba8b`, 2026-12-03): `cache_key`'s
scratch directory no longer embeds the process id, so the module paths `cache::key`
hashes are the same bytes in every process, and workers are isolated by an
exclusive advisory lock held across each check's writes and key derivations. The
target replays `235` edges / `ft` 279 / `corp` 14/2 127 B in 20/20 runs, in
`-jobs=8` and `-jobs=16` runs (exit 0, no diagnostic), and every input alone is
stable in 12/12 (the edge total rose 229 → 235 as the lock checks landed: see
below); the corpus was
re-minimized to that signal (19 → 14 files, 0 new files / 0 new features / 0 edges
against the set it replaced, both directions). The lock's two halves are now an
executable self-check (`contended_once`, run once per process before the first
check): while the lock is held a second handle must fail with
`TryLockError::WouldBlock`, and an unlocked `std::fs::write` must still succeed.
That is the statement of the lock being *advisory*: it serialises the `-jobs`
workers, which cooperate, and deliberately does not stop a process that never
locks, since the fixed scratch path holds no durable state or secrets. The check
also runs across **processes** (`two_processes_once`): it spawns this binary
twice, each child records a hold and a release under `AVM_CACHE_KEY_PROBE`, and
the log must read `held, released, held, released` from two different pids. The
in-process pair cannot show that, because an advisory `flock` is per open file
description. Eight simultaneous `-jobs` processes exposed a defect in the first
version: the release half asserted that `try_lock` succeeds immediately, but
another process can legitimately take the lock in the gap, so the check itself
aborted (`the released scratch lock must not contend: "WouldBlock"`). The
release half now blocks until the lock is free, which still fails on a real
non-release; each parent logs to a pid-named file so concurrent parents cannot
interleave their pairs, and a child's probe runs once per process because the
child replays the whole corpus at startup. Adding the checks to the target moved
`cache_key`'s own signal 229 → 235 edges and `ft` 273 → 279; the corpus still
covers the new path (14 files, unchanged), and no other row moved. Re-checked as a fixed point after the change: merging the 14
files into a populated copy reports `0 new files with 0 new features added; 0 new
coverage edges`, in both directions, so the set is still a fixed point under the
new signal. (A merge into an *empty* directory reports 273 edges because every
input is new to it; that number is not the signal, only the "0 new" line is.) The push that landed it ran the
weekly workflow on the new head: run `47049659030` (created 06:23:27Z, head
`cdb954f7`) is green — `coverage-guided fuzz targets` 06:23:30Z→06:49:24Z
(19 steps: the ten per-target 120 s windows, `publish saved crash inputs`,
`upload crash artifacts`) and `Miri and AddressSanitizer lane`
06:23:30Z→06:27:05Z (8 steps, `run the nightly lane` included), both `success`
with no failed, cancelled or skipped step; the two `Node.js 20 is deprecated`
warnings come from the workflow's own actions. The docs commit `18cfe939` ran
the same workflow again: run `47053417021` (created 06:52:43Z) is green as
well — `coverage-guided fuzz targets` 06:52:46Z→07:17:34Z and `Miri and
AddressSanitizer lane` 06:52:46Z→06:56:11Z, both `success`, no
failed/cancelled/skipped step. The commit that corrected the committed seed
totals (`73d5eaa6`, 6 513 files / 722 794 B) ran it a third time: run
`47057960318` (created 07:26:38Z) is green — `coverage-guided fuzz targets`
07:26:40Z→07:52:57Z and `Miri and AddressSanitizer lane`
07:26:40Z→07:30:45Z, both `success`, no failed/cancelled/skipped step. The
inventory re-measurement (`ca04ef46`) ran it a fourth time: run
`47063864209` (created 08:08:25Z) is green — `coverage-guided fuzz targets`
08:08:28Z→08:33:15Z and `Miri and AddressSanitizer lane`
08:08:28Z→08:12:28Z, both `success`, no failed/cancelled/skipped step. The
corpus re-measurement record (`7bebbaac`, a `fuzz/**` edit) ran it a fifth
time: run `47076230587` (created 09:27:38Z) is green — `coverage-guided fuzz
targets` 09:27:41Z→09:52:20Z (19 steps: the ten per-target 120 s windows,
`publish saved crash inputs`, `upload crash artifacts`) and `Miri and
AddressSanitizer lane` 09:27:42Z→09:32:41Z (8 steps, `run the nightly lane`
included), both `success`, no failed/cancelled/skipped step. This is the
measured cost of a `fuzz/**` docs edit: it re-runs the whole weekly lane. The
contended-lock self-check (`f9ab465e`) ran it a sixth time: run
`47085060935` (created 10:20:30Z) is green — `coverage-guided fuzz targets`
10:20:32Z→10:46:24Z (19 steps) and `Miri and AddressSanitizer lane`
10:20:32Z→10:24:19Z (8 steps), both `success`, no
failed/cancelled/skipped step, so `contended_once` holds on the runner too. The
fuzz-README measurement (`c4de1724`) ran it a seventh time: run
`47091757717` (created 11:00:55Z) is green — `coverage-guided fuzz targets`
11:00:58Z→11:26:45Z (19 steps) and `Miri and AddressSanitizer lane`
11:00:58Z→11:04:44Z (8 steps), both `success`, no
failed/cancelled/skipped step. The release-half race fix and two-process
self-check (`6c386dca`) ran it an eighth time: run `47106710322` **failed at
parse time with no jobs** — `paths` and `paths-ignore` cannot be declared on the
same event, which is how the docs-only cost fix was written. Switched to negated
`paths` patterns (`6aabf4f2`); run `47106939960` (created 12:34:24Z) is green —
`coverage-guided fuzz targets` 12:58:45Z→13:23:35Z (19 steps) and `Miri and
AddressSanitizer lane` 12:36:54Z→12:40:38Z (8 steps), both `success`, no
failed/cancelled/skipped step, so the blocking release half and the two-process
`held, released, held, released` check pass on the runner, and a run that parses
has two jobs. That failed run is the measured statement that the `paths-ignore`
written first was invalid, not a step failure.

The same day the per-target window was halved to 60 s: with docs-only pushes
excluded, every run of the lane is a change to what it executes, and the ten
windows were 20 of the job's ~24 minutes. Measured on this host before the
change: `cargo +nightly fuzz run cache_key --fuzz-dir fuzz --
-max_total_time=60 -print_final_stats=1` → **20 366 units in 61 s**, `cov: 235`
(the committed edge total, so the shorter window still reaches the full
committed signal) and 46 new units, which were removed again so the committed
corpus stays the minimized fixed point. The push that landed it (`40d33531`) ran
the lane at the new budget: run `47132904212` (created 14:58:23Z) is green —
`coverage-guided fuzz targets` 14:58:26Z→15:13:11Z (**14m45s**, down from
~24 minutes; the first window takes 4m45s because it compiles the targets and the rest are ~62 s each; the steps are the ten one-minute windows plus
`publish saved crash inputs` and `upload crash artifacts`) and `Miri and
AddressSanitizer lane`
14:58:26Z→15:02:59Z, both `success` with no failed, cancelled or skipped step.
The trade is explicit: a defect needing more than 60 s of exploration is now
reachable only from a longer local run.

Two more costs in the lane were left uncut by both of those changes. The
`push` trigger had no `branches:` filter, and GitHub fires `push` *and*
`pull_request` for a commit on a same-repo PR branch, so one such commit ran
the whole lane twice — the measured cost of one lane run is 5m16s
(`nightly-lane`) plus 14m45s (`fuzz`), so ~20 minutes. `push` now names
`master`, the filter `build-and-test.yml` and `pkg-chain.yml` already use,
and the `pull_request` block below is what checks a PR branch. A superseded
PR run was not cancelled either: `concurrency` now cancels it
(`cancel-in-progress` for `pull_request` only, as in both of those
workflows), so the newest commit's verdict is the one that runs. The event
name is in the group because GitHub cancels a *pending* run whenever a new
one joins its group (`cancel-in-progress` is about a run already in flight);
sharing with `push` could let a push drop the scheduled run while it waits
for a runner, and that run is the weekly evidence.

Costs deliberately left: the two lanes still install nightly (~15 s) and
the fuzz job compiles `cargo-fuzz` from source once per run. Their
`timeout-minutes` (90 and 60 against 3m06 and 14m17 measured) are failure
bounds, so lowering them would cap a hang, not the typical cost.

The cache option was re-measured on 2026-12-04 and taken for the compiled
targets. The **14 GB** figure above is this host's `fuzz/target`, which also
holds a `release` directory (**9.5 GB**) and an older triple build; a clean
build of just the ten targets — `CARGO_TARGET_DIR=/tmp/fuzz-ci-target cargo
+nightly fuzz build --fuzz-dir fuzz`, the shape CI produces — is **2.1 GB** and
took **12m50s** on this 2-core host, under GitHub's **10 GB** per-repository
limit. In CI that compile is the first fuzz window minus its minute:
357 s - 60 s ≈ **297 s** of the 16m03 job, so a hit replaces about **28%** of
the job with a restore. The job now restores `fuzz/target` with
`actions/cache`, keyed on the nightly version (`cargo +nightly --version`,
because a toolchain move invalidates every fingerprint and a key that ignored
it would go stale rather than save) and both lockfiles, and prints
`fuzz/target`'s size as a notice so a build that outgrows the limit is seen.
The first run with the cache (run `47308845290`, head `459881877`) is the
measured miss: `restore the fuzz build` takes **0 s**, the first window is
**445 s** and the job **17m44s** (against 16m03s without the cache), and the
post-job save takes **6 s**. That first window is *longer* than the 357 s
earlier run, so the compile varies between runs (297–385 s). A second miss,
after the lockfile fix below changed the key (run `47349728030`, head
`21d105ec2`), reproduces that path on the new key: `restore the fuzz build`
**0 s**, the first window **426 s**, the job **17m17s** (14:02:27→14:19:44), and
the post-job save **5 s**; its size notice reads `fuzz build size::1.8G` (the
same directory as the 2.1 GB above; `du` on the runner counts it lower).

The hit is now measured too: run `47353568403` (head `18a7bf2eb`, 2026-12-04,
the same key as that miss) is **12m05s** (14:29:52→14:41:57), with `restore the
fuzz build` **8 s**, the first window **109 s** (the 60 s run plus ~49 s of
cargo revalidating the restored tree), the other nine 62–65 s, and the
post-job save step **0 s** (a hit is not re-saved). Against the 17m17s miss
that is **5m12s (30%)** off the job; the compile is ~317 s of the first window
(426 s − 109 s), of which the restore costs 8 s. The cache restores the
*dependency* build, not edits: a push that changes `umbrella/src/cli.rs` (run
`47388319628`, 2026-12-04) restores in 1 s but still rebuilds that crate and
the ten targets, so its first window is **417 s** — which is why the `paths`
split matters more than the cache for edits. The nightly toolchain
(**585 MB**, 10 s) and `cargo-fuzz`'s **2.5 MB**
binary (21 s) stay uncached — 2% of the job. The sibling checkouts are
load-bearing rather than redundant: the fuzz graph enables no feature that
uses `arctic`, yet a probe on a synthetic crate shows `cargo metadata` fails
on an absent optional path dependency (`no matching package named 'gone'
found`), because Cargo resolves the manifest before any feature selects it —
so `../dynamic-arctic` is still required and the comment in the job is right.
The remaining >10% lever was the path split, and it was taken on
2026-12-04: the lane and the fuzz job are now two workflows
(`umbrella-weekly.yml` and `umbrella-fuzz.yml`), each with a `paths` list
that names only what its job reads. A `scripts/test-umbrella` change now runs
only the Miri/ASan lane, and a `fuzz/**` change only the fuzz job; an
`umbrella/src/*.rs` change still runs both, as before. Measured on the change
that landed it — run `47254767321`, whose only lane-relevant file was the
harness: `Miri and AddressSanitizer lane` 02:51:14Z→02:54:20Z (**3m06s**,
8 steps) `success` and `coverage-guided fuzz targets`
02:51:14Z→03:05:31Z (**14m17s**, 18 steps) `success`, so the old shared
path set really did run the fuzz job for a file it never reads. Both files
keep the Monday `0 4 * * 1` cron, so the weekly evidence is unchanged —
two scheduled runs instead of one run with two jobs, the same two jobs.
`umbrella-schedule-check.yml` now checks each lane with
`scripts/check-umbrella-schedule --workflow <file>` and listens to both
workflow names in `workflow_run`, so neither cron can stop firing unnoticed
(the older single-workflow check could only watch one).

The capability lane was added to the gate's own job on 2026-12-04 and
reverted the same day: run `47292689780` (head `a35cf96a`) reached step 10
with every prerequisite built (`make bridge` and `verify-invariants` green)
and `HAR02` reported **`fail: 1, gap: 0`** after 120 s, so the demo itself
failed a check on a runner. The step log needs admin rights, so the failing
check is not identifiable from the run, and the step was reverted rather
than left red on an unidentified check. The first attempt
(`47260898470`, head `e8ed67b3`) ran under `#ocaml` and was red too, but its
step log also needed admin rights, so whether it was a gap or a failure is
not known; it was moved to the shell that built the bridge on the guess that
the offline registry was the difference, and the second run shows that guess
was not the whole story. A next attempt needs the case's `detail` published
as an annotation, and the runner's bridge features / umbrella profile
compared with the local configuration that passed.

Verified after the split (head `1e321216`): run `47258237622` is the
Miri/ASan lane alone, 03:18:57Z→03:21:58Z (**3m01s**, 8 steps) `success`,
and run `47258237681` is the fuzz job alone, 03:18:59Z→03:33:19Z
(**14m20s**, 18 steps) `success` with all fifteen fuzz steps green, so each
workflow runs exactly the job whose trigger fired. The fuzz list drops only
`scripts/test-umbrella`, the harness the targets never import;
`umbrella/src/frontend.rs` and `umbrella/src/worker.rs` stay, because
`trust_record` imports `frontend::Export` and `frames` imports `worker`.
The schedule check (`47258237701`) passed in 10 s while checking both files.

The push that landed the trigger change (`969d7bf2`) ran the
lane once, on `master` (run `47244462538`, 01:33:22Z→01:49:04Z, **15m42s**):
`coverage-guided fuzz targets` 01:33:24Z→01:49:03Z (**15m39s**, 18 steps)
and `Miri and AddressSanitizer lane` 01:33:24Z→01:36:20Z (**2m56s**, 8
steps), both `success` with no failed, cancelled or skipped step, so the
branch filter and the concurrency block parse and leave the lane intact.

One cost was still in the `umbrella-schedule-check.yml` lane itself: its
`push:` had no branch filter, so a same-repo PR commit ran it on the PR branch,
where it checks the same default-branch schedule a `master` run would (its
answer is branch-independent). It now names `master` only, and since the split
it checks both workflow files in one job (two API requests, still under a
minute).

The workflow has **32 runs so far and all of them are `push` runs** (the split
is the newest, run `47254767321`), including
the parse failure above and the trigger change's run `47244462538`; **no
`schedule` event has fired yet** (`?event=schedule` → `total_count` 0,
re-checked 2026-12-04 02:15 UTC). The Monday 2026-12-07
04:00 UTC scheduled run **cannot exist yet**: today is 2026-12-04, so no
scheduled run can be observed or recorded until Monday. The trigger is verified
against GitHub's own syntax: `"0 4 * * 1"` is minute 0, hour 4, any day of
month, any month, day-of-week 1, and GitHub's example (`1-5` is Monday through
Friday) fixes 1 as Monday (POSIX five fields, the 5-minute floor and no
`@weekly`/`L`/`#`/seconds field, which GitHub's reference lists as
unsupported). None of the **five** workflows with a schedule has a `timezone:`
key (re-counted 2026-12-04 after the split: `umbrella-weekly` 04:00,
`umbrella-fuzz` 04:00, `w9-isa-model` 06:00, `pkg-chain` 07:00 and the daily
`umbrella-schedule-check` 20:00), and the `schedule` event defaults to UTC, so
"Mondays 04:00 UTC" is what GitHub runs. GitHub added an optional IANA
`timezone:` next to `cron` in March 2026; it is deliberately unused here
because UTC has no DST transition (a local-time schedule in a DST zone can skip
an hour, and GitHub's own example moves a 02:30 schedule to 03:00), and every
margin in the check (the sixteen hours, `--since-days` 8) is stated in UTC.
GitHub reads the trigger only from the file on the **default
branch** and runs scheduled workflows only there, so the file's
2026-11-30T14:46:03Z landing (`cd9ab76f`, a Monday whose 04:00 UTC had already
passed) makes the first possible scheduled run 2026-12-07 04:00 UTC; the
workflow's first run ever was a `push` run, `46456682893`,
2026-11-30T15:59:43Z, and the workflow object's own `created_at` is
2026-11-30T15:59:41Z (`updated_at` 2026-12-03T12:34:22Z). Checked on
2026-12-03 09:22 UTC, when the newest run was `47063864209`
(08:08:25Z): still no scheduled run, so there is no result to record yet.
Re-verified on 2026-12-04 (about 04:10 UTC), after the split: both lanes are
`active` with `?event=schedule` → `total_count` 0, and their workflow objects'
`created_at` are the clock the check uses — `umbrella-weekly`
2026-11-30T15:59:41Z (due 2026-12-08T15:59:41Z) and `umbrella-fuzz`
2026-12-04T03:18:55Z (due 2026-12-12T03:18:55Z) — so the first Monday run on
2026-12-07 04:00 UTC arrives before either is due and cannot be flagged
`missing`. Re-verified again at 08:55 UTC the same day: the weekly lane has
**33** runs (the newest is the split's `47258237622`, 03:18:57Z, still a
`push`), `?event=schedule` is still 0 for both lanes, and the check's own
08:00 slot had **not** fired by then (55 minutes late). The daily slot is now
20:00 UTC, sixteen hours after the lanes' 04:00.

Three documented failures are not about the cron expression and belong to the
same reading: GitHub delays scheduled runs under load — the start of every hour
is the busiest minute, which is the minute all five crons pick — and may drop
queued jobs. Measured on this repository's own scheduled history: the
`w9-isa-model` 06:00 Monday cron fired at 15:19Z (2026-11-16), 17:45Z
(2026-11-23) and 18:48Z (2026-11-30) — 9h19m, 11h45m and 12h48m late, with
`0 6 * * 1` unchanged in the file since before all three (`f812b46fa`), and
the check's 08:00 slot above is 55 minutes late so far. So "four hours after"
was inside the delay, and the check's daily slot moved to 20:00 (04:00 + the
largest observed 12h48m = 16:48) so a delayed lane run is not read as
`missing` on a due week; no cron time rules out a longer delay. A public
repository's schedule is auto-disabled after 60 days with no repository
activity, and a commit that changes the cron reactivates it (a cron edit is
the documented re-enable, a push alone is not). So a
`missing` verdict can mean a dropped or disabled run, not a wrong cron; the
check flags that the run did not happen, and `--since-days` 8 is the 7-day
period plus a day, so a dropped run is caught after about a week.

The check's age is the workflow's own `created_at` (2026-11-30T15:59:41Z), not
its file's last commit: an edit would otherwise restart the clock, and today's
trigger commit (`969d7bf2`, 2026-12-04T01:33:18Z) would move the first
`missing` flag from 2026-12-08T15:59:41Z — about 1.5 days after the first
scheduled run — to 2026-12-12.

That next run cannot be observed before it
happens: `workflow_dispatch` needs a token this environment does not have
(HTTP 401), so these same-workflow push runs on the pushed head are the evidence
that it runs green, not the scheduled run itself.

`scripts/check-umbrella-schedule` is the check for that gap: it asks the runs
endpoint for `event=schedule` and exits **1** when none has fired since the
workflow was due (*missing*: `created_at` + 8 days) or when the newest one's
conclusion is not `success` (*red* —
`failure`, `cancelled` and `timed_out` all count), **3** while it is still
queued or in progress, **2** when the request cannot be made (refused, rate
limited, not a runs list), and **0** only on a completed `success`. A token is
not needed (60 unauthenticated requests an hour); `--json` replays a saved list
response and `--selftest` exercises all eleven verdicts offline (`11/11`, exit
0), including the due rule. Measured 2026-12-04 00:02 UTC, **before the due
rule**: live → `missing: no scheduled run has ever fired ... total_count 0`,
exit **1**; after the rule (00:15 UTC) → `not due yet: ...`, exit **0**, which
is the verdict until the workflow is eight days old (2026-12-08T15:59:41Z);
a saved failure response → `red: run 7 (failure, cafebabe0000, …) did not
succeed`, exit **1**. The live question stays out of `scripts/verify-invariants`,
which makes no network requests (see the CI-surface notes above); since
2026-12-04 the gate checks the verdict table it is read through instead, with
`check_py "CI: the umbrella schedule flag reports a missing run as missing and
a red one as red" python3 scripts/check-umbrella-schedule --selftest` — so
folding `missing` or `red` into a pass, or dropping `--strict`'s exit 1, fails
a local gate run without a token. Measured in a full gate run on this host:
`[pass] CI: the umbrella schedule flag reports a missing run as missing and a
red one as red` (line 553 of the log), `210 passed, 15 explained gap(s), 10
failed`, the ten being the pre-existing PC08/PC11/W9/W1/memsafe/LFI host gaps;
`bash scripts/check-census` is unchanged at 341 statements because the census
counts `check "…"` and this is a `check_py`.
`.github/workflows/umbrella-schedule-check.yml` is where it is enforced: a
job of under two minutes (9 s, 10 s and 71 s measured) on every push, a daily
20:00 UTC cron (sixteen hours after the lanes' 04:00 slot, because the
repository's own scheduled runs have landed up to 12h48m late, so four hours
was inside the delay; that cron is on the busiest minute too, so it can itself
be delayed, which no verdict depends on), and a `workflow_run` trigger
on both lanes' `completed` type, so a red scheduled run
is flagged minutes after it ends rather than at the next push or 20:00. That
event fires for every lane run, so the job's `if:` (`github.event_name !=
'workflow_run' || github.event.workflow_run.event == 'schedule'`) skips the
lane's push and pull-request completions instead of re-checking; the name is
matched exactly against the workflow's own `name` (`Umbrella weekly deep
checks`, active). That trigger has not fired yet — the next lane run will
exercise the skip branch, and the next scheduled completion the flag branch —
so it is wired and parsed, not run. The job runs with
`--pending-ok` so a queued or running run is a wait (exit 3 → 0) rather than a
failure, and the job's `actions: read` token for the runs and commits
endpoints. An empty schedule is `not due yet` (exit 0) until the workflow's own
`created_at` is `--since-days` old (default 8: one weekly period plus a day;
2026-12-08T15:59:41Z here), so the days before the first scheduled run
cannot red every push; the cost is that a lane which stops firing is flagged
a week after the workflow was created, not the moment it misses. Measured
2026-12-04 02:15 UTC: the live check → `not due yet: the workflow was
created 2026-11-30T15:59Z, less than 8 day(s) ago`, exit **0**, while
`--since-days 3` makes it due and reads `missing: no scheduled run has fired
since the workflow was due`, exit **1** — the missing path against the real
API; the saved failure response still reads `red: run 7 (failure,
cafebabe0000, …) did not succeed`, exit **1**.

A red scheduled run is red only until the lane passes again, and since
2026-12-07 the lane also passes on pushes: when the newest scheduled run's
conclusion is not `success`, the check looks for a *later* completed run of the
same workflow with event `push` or `schedule` that succeeded, and reads
`pending-green` (exit 0) if it finds one — the schedule's own proof is still the
next scheduled run, so this never reads `green`, and the lookup costs one extra
request spent only in the red case. The ordering is compared in `verdict` (a run
older than the red one cannot supersede it: selftest case `a success older than
the red run does not supersede it`), and a `--json` replay stays red because the
saved response contains no later run. Measured 2026-12-07: the fuzz lane's
scheduled run `47846994840` (failure, `cdc9f933`, 14:52Z — the `cache_key`
compile break) was superseded by the push run `47905972611` (success,
`62fff70f`, 19:58Z), so `--workflow .github/workflows/umbrella-fuzz.yml
--pending-ok` printed `pending-green: run 47846994840 (failure, …) did not
succeed, but run 47905972611 (success, …) concluded success after it, so that red
is stale; the next scheduled run is the schedule's own evidence` and exited
**0**, where the same state used to exit **1** on every push; `umbrella-weekly.yml`
still read `green` on its own scheduled run `47840715476`, and `--selftest`
reports `14/14 verdict(s) as expected` (the two new cases are the supersession
and the run that is later but did not pass).

The enforcing job is green (run `47237975510`, head `5756b202`, job
`144721861333` 00:41:17Z→00:41:26Z, **9 s**), and the step log needs admin
rights, so the step also publishes its verdict as an `::notice title=umbrella
schedule::` annotation — the public check-runs API reads it back:
`check-umbrella-schedule: not due yet: the workflow was edited too recently
for a run …` (that run's wording; the message now names `created_at`), which
is the step actually having run, not a job that ran nothing.
(The jobs API reports `steps: []` for it, so the annotation is the evidence;
the same step's `::warning` about `actions/checkout@v4`'s Node 20 being forced
to Node 24 is the pin every workflow here shares.) A docs-only push then ran
it again (run `47239198833`, 00:52:38Z→00:53:49Z, **71 s**) with the same
`not due yet` notice, so the check is a push-time cost of ~1 minute.

## U24 — full `build` lane verification (2026-12-01)

| Case | Status | Identity | Command / evidence | Oracle | Limits |
|---|---|---|---|---|---|
| The whole build lane is green after the new robustness/nightly wiring | passed | lane identity `8dc6dfa9f18f`; 30 cases; no source change beyond the bridge lock repair described below | `python3 scripts/test-umbrella --lane build --json` → **30 selected, 30 pass, 0 fail, 0 gap, exit 0**, cases 3 426 921.4 ms (setup 222.1 ms). Earlier attempts: a run that reached 100% disk and reported linker/`rustc` failures, and a run whose four release suites refused because commit `ef816085` had deleted `unfer_protocol` from `safestos/cranelift/Cargo.lock` while `Cargo.toml:55` still requires it. `cargo metadata --offline --manifest-path safestos/cranelift/Cargo.toml` restored that one line; the four suites and the three not-yet-run cases then passed, and the final whole-lane run above was made on the restored lock | Every case reports `pass`; the lane exits 0 only when all 30 do | The failing attempts are infrastructure, not verdicts: disk exhaustion produced bogus test failures and the committed lock deletion produced `--locked` refusals. Each was rerun; the final transcript is a single invocation. The lane takes ~57 min on this 2-core host because the release feature suites rebuild the bridge |

## Lockfile drift after the Cranelift 0.138 bump (2026-12-04)

`7d3e98d81` (2026-12-03) moved the bridge from Cranelift 0.131 to 0.138 — the
version that carries AArch64 `use_bti` for L4/LFi — and regenerated only
`safestos/cranelift/Cargo.lock`. `umbrella/Cargo.lock` and `fuzz/Cargo.lock`
kept `cranelift 0.131.3`, so the umbrella workspace's lock no longer satisfied
the bridge path dependency (`umbrella/Cargo.toml:46`). `make bridge` cannot see
it (it builds only the bridge manifest), but every umbrella suite reaches cargo
through `scripts/test-umbrella`, and that argv is `--locked --offline`
(`scripts/test-umbrella:907` and `:1075`) — so the resolve refuses to run.

Pre-fix, reproduced on this host (aarch64, 2026-12-04):

- `cargo test --offline --locked --manifest-path umbrella/Cargo.toml --lib --no-run`
  → exit 101, `error: cannot update the lock file … because --locked was passed to prevent this`.
- `cargo metadata --offline --locked --manifest-path umbrella/Cargo.toml` → exit 101, same message.
- `cargo metadata --offline --locked --manifest-path fuzz/Cargo.toml` (against the
  committed lock) → exit 101, same message.

`cargo metadata --offline` regenerated `umbrella/Cargo.lock`: 19 packages locked
(`cranelift*` 0.131.3 → 0.138.0, `hashbrown 0.16.1` → 0.17.2,
`wasmtime-internal-core`/`wasmtime-internal-jit-icache-coherence` 44.0.3 → 51.0.0),
adding `mach2 0.6.0` and `memmap2 0.9.12`. The same command reproduced the
local `fuzz/Cargo.lock` byte for byte (`diff` → 0 lines; a local fuzz build had
already regenerated it), so the two commits change exactly the same graph.
`mach2` is a macOS-only dependency that was not in the cargo cache, so the
locked resolve still failed offline until `cargo fetch --manifest-path
umbrella/Cargo.toml` downloaded it. A Linux build does not need it (the
dependency is target-gated); `cargo metadata` describes every target, which is
why it did.

Verified after the fix on this host:

- `cargo metadata --offline --locked` for both manifests → exit **0**.
- `cargo test --offline --locked --manifest-path umbrella/Cargo.toml --lib` →
  **162 passed, 0 failed**; the test profile compiled in **12m02s** (the 0.138
  rebuild) on this 2-core host, and the tests themselves ran in 2.22s. This is
  the harness's own locked/offline form, not a relaxed command.
- `python3 scripts/test-umbrella --case SUITE_UMBRELLA_CLI --strict --json` →
  **1 selected, 1 pass, 0 fail, 0 gap, exit 0** (`build time unknown, tests
  1.18s, 9 passed`), i.e. the harness's own `--locked --offline` argv compiles
  and runs a suite again, not just the raw cargo command above.

The regression check is **`scripts/check-lockfiles`** (U25 item 1's lockfile
half), wired into `scripts/verify-invariants` as a live check plus its selftest
control, so `make test-drift` reaches it through the drift controls and the
verify-invariants CI job runs it directly. It asks `cargo metadata --locked
--offline` of `umbrella/Cargo.toml` and `fuzz/Cargo.toml` — the same form the
suites use, no compile — and on drift it names the lock and the regeneration
command. Exit 3 (cargo absent, or the offline registry lacks a package) is an
explained gap, never a pass or a failure. `--selftest` builds three scratch
path-only packages and requires all three verdicts: a consistent pair resolves,
a bumped path dependency's version is refused as drift (exit 1, the lock
named), and a crates.io name the offline index lacks is a gap (exit 3).
Measured 2026-12-04: `bash scripts/check-lockfiles` → both `[pass]`, exit 0;
`--selftest` → `selftest 3/3`, exit 0; the census rows are classed `control`
(`347 check statements, 202 distinct, 51 with neither, control 42, copy 0`).

Limits: the `build` lane (30 cases, ~57 min) and the `fuzz` job's 2.1 GB build
were not run here; what is measured is the resolve for both locks, the umbrella
graph compiled and tested with them, and one harness suite through the
harness's own argv. The first CI `make test` on the fix (run `47349728170`)
was killed by the runner running out of disk at 15:27:58Z (the only annotation
is the agent's `No space left on device`), so it is not a verdict on this
tree; `f615ce5fa` adds a disk-reclaim step before the nix/cargo work. The
re-run with that reclaim (run `47364852907`, head `d39b7a78b`) is **green at
`make test`**: 15:48:06Z→16:46:56Z, **58m50s**, after a 15m50s bridge/compiler
build, and the run then failed at the following `end-to-end tests` step
(`python test-programs/runner.py`, exit 255, the annotation's only detail),
which is the OCaml e2e runner, not this lane. That
lock push also ran the umbrella weekly lane (`47349728090`, head `21d105ec2`),
which is **red**: `run the nightly lane` failed after 4m13s (the job's only
annotation is exit code 1, and the step log needs admin rights). The same lane
passes **5/5** locally on the current tree (`identity 6b969129ca60`: Miri
adapter-rt 39, Miri `fuzz_frames` 3, ASan adapter-rt 39, ASan umbrella lib
162 (the pin is 168 after `doctor`), ASan `worker_ipc` 19), so this is not the lock: the workflow installs the
day's latest nightly while this host has 2026-11-27. The next push-triggered
run (`47388319256`, head `5fe892b4a`, the `doctor` change) is **green**, so the
`21d105ec2` red was transient (runner nightly), not the tree. The push touches `fuzz/**` and
`umbrella/Cargo.lock`, so it ran the fuzz workflow (run `47349728030`, green,
17m17s) and Build and Test on `master`. Because the cache key hashes both
lockfiles, that run was a **miss** (restore 0 s) that saved the new key (5 s);
the next run with that key (run `47353568403`, head `18a7bf2eb`) hit it in
**8 s** and finished in **12m05s** — the measurement is in the cache paragraph
above.
The disk was at 100% before the build, so the gitignored
`fuzz/target` (14 GB, a local build cache) was removed to make room; the CI
cache is unaffected.

## U25 — `umbrella doctor` (2026-12-04)

U25 item 2 asks for `umbrella doctor`: diagnose missing or version-mismatched
tools/libs without running target code. Its first half is in — `umbrella/src/
doctor.rs`, `Action::Doctor` in `cli.rs`, and the branch in `main.rs` — and it
stats, in the order a run resolves them:

| Check | Required | What it decides |
|---|---|---|
| `front-end` | yes | the executable at `--austral` / `AUSTRAL_BIN` / `../austral` exists and has an executable bit |
| `bridge` | yes | `<front-end dir>/safestos/cranelift/target/release/libaustral_cranelift_bridge.so` exists — the same path `frontend::compile` adds to `LD_LIBRARY_PATH` |
| `adapter-runtime` | no | the `avm-adapter-rt` rlib `adapters::adapter_rt_rlib()` would link (env, install-prefix `lib/`, then dev `deps/`); missing is a warning because only `--build-wrappers` needs it |
| `abi` | yes | the descriptor's scalar version (1) against the *linked* adapter runtime's encoder, and `BUFFER_ABI_VERSION` (2); a mismatch exits 1 |

It spawns nothing — not the front-end, not cargo, not target code — so the
answer is available on exactly the machine whose toolchain is in doubt.
Required pieces decide the exit status (1 when one is missing), and `--json`
prints one `doctor` event carrying every check. `doctor` is accepted only as
the last argument, so `doctor.aum`, `./doctor`, `mods/doctor` and
`doctor extra.aum` stay module paths; the CLI test
`doctor_is_a_subcommand_only_as_the_last_token` pins that, and the module has
six tests for a complete layout, a missing front-end, a missing bridge, a
missing adapter runtime (reported but not required) and the comparison that
makes the ABI line a check rather than a statement. The two
CLI fuzzers that match on `Action` (`fuzz/fuzz_targets/cli.rs` and
`umbrella/tests/fuzz_cli.rs`) gained a `Doctor` arm and assert the subcommand
only appears as the last token with no module recorded, so the match stays
exhaustive and the property is fuzzed rather than assumed.

Measured 2026-12-04: `cargo check --offline --locked --manifest-path
umbrella/Cargo.toml --bins --lib` → exit 0; `cargo test --offline --locked
--manifest-path umbrella/Cargo.toml --lib doctor::` → **6 passed**; the CLI test
→ **1 passed**; `cargo check --offline --locked --manifest-path fuzz/Cargo.toml
--bins` → exit **0** (the new `Doctor` arm compiles in the fuzz target).
`umbrella/tests/doctor.rs` spawns the built binary on a scratch layout for four
end-to-end properties — a complete layout exits 0 with the four checks in order,
a missing front-end exits 1 and names the path, the human report goes to stderr
with `MISSING`, and `doctor.aum` is still a module path — so the grammar and the
exit status are measured through the shipped command, not only through
`diagnose`. The complete-layout case names its adapter runtime through
`UMBRELLA_ADAPTER_RT_RLIB` rather than trusting cargo to have staged one under
`target/debug/deps`: on a fresh runner that staging is not guaranteed, and the
first CI run of the test read the optional check as missing (exit 101 at the
checks comparison). `cargo test --test doctor` → **4 passed** (these do not move
`ASAN_UMBRELLA_LIB`, which counts the library's tests).

The weekly lane runs that file as its own step ("umbrella doctor (end to
end)") after the pinned sanitizer cases, with the default features, because
no harness case covers a command that spawns the binary; the lane's trigger
list now includes `umbrella/src/doctor.rs` and `umbrella/tests/doctor.rs`, so an
edit to either re-runs it. The lib count was **170** at that change under both the default and
`--no-default-features` (`cargo test --no-default-features --lib -- --list` →
`170 tests, 0 benchmarks`; it is **185** since the 2026-12-05 U25 patch below),
so the nightly lane's `ASAN_UMBRELLA_LIB` pin moved
from 162 to 170 (162 → 168 with `doctor`, 169 with the ABI comparison, 170 with
the strict build-override policy), and the case was re-measured through the
harness after each change: `python3 scripts/test-umbrella --case
ASAN_UMBRELLA_LIB --strict --json` → **1 pass, 0 fail, 0 gap, exit 0**.

**ABI version detection (2026-12-04).** The scalar ABI number this binary writes
into every descriptor must be the number the adapter runtime it links encodes
with, and nothing enforced that beyond a comment. `doctor`'s `abi` check now
reads the encoder's constant from the *crate*
(`austral_cranelift_bridge::adapters::SCALAR_ABI_VERSION`, re-exported from
`avm-adapter-rt`) and compares it with `ADAPTER_ABI_VERSION`: equal numbers
report `scalar adapter ABI 1 (the linked adapter runtime agrees), buffer ABI 2`,
a difference reports both numbers and exits 1, because wrappers generated against
the descriptor's encoding could not be decoded by the other runtime. The lib
test `the_descriptor_abi_is_the_encoder_the_runtime_ships` fails the suite if the
two ever drift, and the `interface.rs` comment that claimed a bridge test pinned
the equality now names the real enforcement.

Limits: this is a comparison of two *crates*, so it catches a binary linked
against a different adapter runtime (a vendored or prebuilt bridge) but not a
stale artifact on disk: neither the bridge `.so` nor the rlib carries a
versioned symbol to read, and reading one would need an ELF/archive parser that
none of them has yet. The buffer transport has no runtime counterpart to
compare against. A stale on-disk artifact therefore stays a U25 gap; relocatable
packaging (the rest of item 2) and item 3's tampering/prefix tests are still
pending. (The on-disk half was closed on 2026-12-05 by the
`au_scalar_abi_v1` marker and the `abi-on-disk` check below; the crate
comparison is unchanged and still decides the `abi` line.)

## U25 — strict build-override policy (PKG07, 2026-12-04)

`build_environment` recorded `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`,
`CARGO_BUILD_TARGET` and `CARGO_BUILD_RUSTFLAGS` into the cache key and printed
them, and `cargo_config_files` printed every `.cargo/config{,.toml}` above the
crate directory, but a run proceeded with either in effect. That is enough to
*separate* two builds in the cache; it is not enough for a run that must
reproduce a named toolchain, which is what PKG07 asks for. The variables are
not inert: `RUSTFLAGS`/`RUSTC` are on `process::isolate_env`'s allowlist, so they
reach `rustc`, and a cargo config changes the build from disk without appearing
in the environment at all.

`umbrella --deny-build-overrides` (with the app): `cargo::deny_build_overrides` is
called with the same recorded pairs and config list the run already reports,
*inside* the `build_allowed` branch and **before** `cargo metadata`, the build or
the front-end. It refuses the first recorded pair (sorted, so the message is
deterministic) naming variable and value, or the first config naming its path,
and exits 1; a clean environment with no config prints `build policy: strict
(no environment override, no cargo config in effect)` and continues. Without the
flag nothing changes — the values stay recorded and part of the key, which is
the intended non-strict behavior. Compiler wrappers are refused with or without
the flag, as before, because they replace the compiler itself.

The CLI unit tests pin the flag (takes no value, duplicate refused, off by
default), the fuzzer's `BOOLEAN` list includes it, and the policy function has
its own test over three variables, a config path and the clean case. The
end-to-end property is `umbrella/tests/cli.rs`'s
`strict_build_policy_refuses_an_override_before_cargo_is_spawned`: with a fake
`cargo` on PATH that would leave a marker, `RUSTFLAGS=-Cdebuginfo=1` plus the
flag exits 1, the stderr names `RUSTFLAGS=-Cdebuginfo=1`, and the marker stays
absent.

Measured 2026-12-04: `cargo test --locked --offline --lib -- cargo:: cli::` →
**41 passed** (the new policy test included); `cargo test --locked --offline
--test cli` → **10 passed** (9 before); full `--lib` → **170 passed**;
`python3 scripts/test-umbrella --case ASAN_UMBRELLA_LIB --strict --json` →
**1 pass, exit 0** (`asan: 170 passed in 2.43s`). `scripts/test-umbrella`'s
`SUITE_UMBRELLA_CLI` pin moved 9 → 10 and `ASAN_UMBRELLA_LIB` 169 → 170.

Limit: this covers only the crate build umbrella performs itself. It does not
refuse a `RUSTFLAGS`/config override in the `rustc` invocation for generated
adapters (a different argv, already environment-isolated the same way), and it
is opt-in, so a run without the flag still records rather than refuses. The
remaining PKG07 policy — binding the artifact's sha256/`DT_NEEDED` identity — is
still U25 work.

## U25 — provider identity, stale on-disk artifacts, and a relocatable prefix (2026-12-05)

**Provider identity (item 1).** A selected artifact used to be a path plus the
ELF/arch check, so nothing named the bytes a run would map or the native
libraries those bytes pull in. `umbrella/src/elf.rs` reads both without clever
trust in the loader: the SHA-256 of the file, and the `DT_NEEDED` names from the
program headers' `PT_DYNAMIC` section (no section table, no mapping — mapping
runs the library's initializer). `cargo_build` identifies the artifact after
`validate_host_shared_library` and before anything maps it; the summary is
printed (`sha256 …, DT_NEEDED: libc.so.6, …`) and carried in the `artifact`
JSON event as `provider{path,sha256,needed}`.

The binding is enforced at the cache boundary: `provider_build_cached` reads the
identity from the copy a cache hit will map, and after `store_provider` re-reads
the stored copy and refuses (invalidating the entry) when its identity differs
from the built bytes. A build that is not authorized identifies its prebuilt
provider the same way. Unit tests synthesize an ELF64 (string table plus
`DT_NEEDED`), assert the parsed names, the digest and the refusals for
non-ELF/truncated images.

Identity alone still left the window between the digest read and `dlopen`
open, so `elf::stage_pinned` copies the identified bytes into a directory this
process owns under `<sha256>.so`, read-only, published by atomic rename; an
existing name is re-read and a name that does not hold its bytes is a refusal.
`main` maps that path and the adapter crate links it, so the loader opens our
copy rather than the build or cache path a second writer could replace. Bytes
that change between identification and staging are refused by digest. With a
cache root the copy lives under `<cache>/providers/` (stable across runs);
without one it lives in a private staging directory retained for the process.

Limit: the dependency list is recorded, not resolved against a pinned loader
search path; a writer able to write the pinned directory could still rename
over the target. Holding the mapping by fd closes that — landed later the same
day, see the fd-held mapping section at the end of this file.

**Stale on-disk artifacts (item 2).** `doctor` used to only stat the bridge and
adapter runtime, so a checkout holding an artifact older than its sources read
as healthy. It now resolves the bridge at `[prefix]/lib/` first, then
`safestos/cranelift/target/release`, then beside the front-end, and reports
`bridge-freshness` and `adapter-freshness`: the artifact's mtime against the
newest file under `safestos/cranelift/src` (or `safestos/adapter-rt/src`) plus
the crate's `Cargo.toml`/`Cargo.lock`. A stale artifact is a required failure
that names the newer source and the rebuild command (`make bridge`,
`cargo build --manifest-path safestos/adapter-rt/Cargo.toml`). In an installed
prefix the sources do not exist, so the check says "freshness not comparable"
instead of claiming fresh. Limit: mtime-based by design, because no on-disk
artifact carries a versioned symbol to read yet; a rebuild of unchanged sources
leaves an artifact whose mtime is new, which is correctly fresh.

**Relocatable prefix (item 2).** `scripts/install-umbrella --prefix DIR` stages
the four pieces (`bin/umbrella`, `bin/austral`,
`lib/libaustral_cranelift_bridge.so`, `lib/libavm_adapter_rt.rlib`) and exits 3
naming the first missing one. The driver's default front-end is now resolved
from the running executable (`<prefix>/bin/austral`) before the compile-time
`CARGO_MANIFEST_DIR/../austral` fallback (`umbrella/src/layout.rs`), the
front-end's `LD_LIBRARY_PATH` includes the prefix's `lib/`, and `doctor` reads
the prefix bridge. `umbrella/tests/install_prefix.rs` installs a prefix, renames
it, and runs the moved driver's `doctor` with `AUSTRAL_BIN` and
`UMBRELLA_ADAPTER_RT_RLIB` removed: exit 0, every check detail under the new
location, and no mention of the old one. The installer's refusals (missing
front-end, missing `--prefix`) are separate cases. The suite is wired into the
harness as the required `SUITE_UMBRELLA_INSTALL_PREFIX` case (3 tests).

**On-disk ABI marker (item 2).** The `abi` check compares two crates compiled
into the binary, so the file a run will actually load could still be from
another version. `avm_adapter-rt` now exports `au_scalar_abi_v1`: the symbol's
name carries the version, so a reader never has to map or call the library, and a
`const` assertion in `adapters.rs` refuses to build when `SCALAR_ABI_VERSION`
moves without the marker being renamed. `umbrella/src/elf.rs::symbol_names`
reads an artifact's defined symbols with no `nm` and no mapping — `.dynsym` and
`.symtab` for an ELF image, and each object member for an `ar` archive (the
shape of the `avm-adapter-rt` rlib). `doctor`'s `abi-on-disk` check scans the
bridge and the adapter runtime for `au_scalar_abi_v<n>`: matching versions are
reported as read (with the buffer ABI staying this binary's), a different one
is a required failure naming both numbers and the rebuild, and a readable
artifact with no marker is a required failure saying it predates the marker and
naming `make bridge`. A file that is neither ELF nor an archive is reported as
"on-disk ABI not comparable" — an explained gap, because the prefix test stages
synthetic pieces — and never as agreement.

**Loader tampering (item 3).** The child environment allowlist is now a named
predicate (`process::inherited`), unit tested to refuse `LD_PRELOAD`,
`LD_LIBRARY_PATH`, `LD_AUDIT`, `AUSTRAL_BIN`, `UMBRELLA_ADAPTER_RT_RLIB`,
`CARGO_BUILD_TARGET` and `RUSTC_WRAPPER` while keeping `PATH`, `HOME`,
`RUSTFLAGS` and `CARGO_HOME`. The end-to-end half is
`umbrella/tests/cli.rs::loader_tampering_does_not_reach_a_build_child`: a fake
`cargo` records its environment and exits 1, and a run with a missing (so
loader-ignored) `LD_PRELOAD`, `/evil/lib` on `LD_LIBRARY_PATH` and
`AUSTRAL_BIN` set still reaches `cargo metadata` — the recorded environment
contains none of the three and does contain `PATH`.

Measured 2026-12-05: `cargo test --locked --offline --lib` → **194 passed**
(170 + elf 11 + layout 6 + doctor freshness 3 + three on-disk ABI tests + the
loader predicate; the earlier patch measured 187, and the four symbol-reader
tests plus the three `abi-on-disk` tests moved it to 194); `cargo test --locked
--offline --test scalar_roundtrip` → **3 passed** (the live JIT run goes through
the pinned provider); `cargo test --locked --offline --test doctor` → **4
passed**, its complete-layout expectation naming `abi-on-disk` as an explained
gap on the scratch layout; `cargo test --locked --offline --test cli` → **11
passed**; `cargo test --locked --offline --test install_prefix` → **3 passed**;
`python3 scripts/test-umbrella --case SUITE_UMBRELLA_INSTALL_PREFIX --strict
--json` → **1 pass, exit 0**; `python3 scripts/test-umbrella --case
ASAN_UMBRELLA_LIB --strict --json` → **1 pass, exit 0** (`asan: 194 passed`).
`ASAN_UMBRELLA_LIB`'s pin moved 170 → 187 → 194 and `SUITE_UMBRELLA_CLI`'s 10
→ 11.

Limit: the prefix carries no LFI `cps_worker`/`cps2cell`, no `avm-manifest`
signing, and no `../austral`-free `--cratedir` default; those remain U25/U26.
`readelf --dyn-syms` on this checkout's pre-change release bridge finds no
`au_scalar_abi_v1`, and the release rebuild would have recompiled the whole
bridge for the host's `rustc` with ~3 GB free disk, so it was not run here:
`umbrella doctor` on this tree reports the bridge as predating the marker and
names `make bridge`. The adapter-runtime rlib built from the changed source
does contain the marker.

### U25 — load-time ABI handshake (2026-12-05)

`doctor` named a bad artifact; it did not stop a run from using one. The
handshake now does, and it shares the reader so the two cannot disagree:
`elf::scalar_abi_versions` is the one symbol-table reader, `elf::on_disk_abi`
classifies a file (`Agrees` / `Unversioned` / `Mismatch(versions)` /
`NotComparable`), and `elf::require_scalar_abi` turns a provable mismatch into a
refusal before the artifact is linked or spawned.

Two call sites, each immediately before the artifact would be used:

- `adapters::build_at` checks the resolved `avm-adapter-rt` rlib **before**
  `rustc` is spawned, so wrappers are never compiled (and the resulting crate
  never mapped) against an encoder of another version;
- `frontend::compile` checks the first existing entry of
  `layout::bridge_candidates` — the bridge the loader will actually find —
  **before** the `austral` child is spawned, because loading the bridge runs its
  initializer.

The refusal names the piece, its path, the version it exports, the version this
binary writes, and the rebuild (`cargo build -p avm-adapter-rt (or make bridge)`
for the rlib, `make bridge` for the bridge). An artifact that predates the
marker is *unversioned*, not mismatched: load cannot prove a disagreement from
silence, so it proceeds and `doctor`'s required `abi-on-disk` check is what
fails it (with freshness beside it). A file that is neither ELF nor an archive
is `not comparable` for the same reason.

Measured 2026-12-05: `cargo test --locked --offline --lib` → **202 passed**
(194 + four `on_disk_abi` verdict tests + three adapter-runtime handshake tests
+ one front-end refusal test); `cargo test --locked --offline --test doctor` →
**4 passed**; `cargo test --locked --offline --test scalar_roundtrip` → **3
passed** (the live JIT run still builds its adapters against this checkout's
pre-marker rlib, which is exactly the unversioned case); `cargo test --locked
--offline --test install_prefix` → **3 passed**; `python3
scripts/test-umbrella --case ASAN_UMBRELLA_LIB --strict --json` → **1 pass,
exit 0** (`asan: 202 passed`). `ASAN_UMBRELLA_LIB`'s pin moved 194 → 202.
The bridge refusal test writes a synthetic ELF naming `au_scalar_abi_v9` where
the loader would look, then asserts the error names both versions and that the
fake front-end never ran. The checkout's release bridge still predates the
marker, so it is the unversioned case here; `doctor` reports it as such.

### U25 — the two standalone locks are checked too (2026-12-05)

`scripts/check-lockfiles` guarded `umbrella` and `fuzz` only, so the two
standalone workspaces own locks no lane checked. Both were already building
`--locked` from their own manifest: `safestos/adapter-rt` (`cargo test
--manifest-path safestos/adapter-rt`) and `safestos/pkg`, whose seven members
resolve from one workspace lock. A bump inside a member of `safestos/pkg` that
regenerated only that member — or that workspace's own lock — would therefore
have left every other lane green and failed the avm-pkg job instead.

The checker now resolves all four, and its selftest covers the shape the new
entries have: a workspace whose *member* version bumps without regenerating the
workspace lock (`5/5`: resolves, path-dep drift refused, workspace-member drift
refused, undecidable is a gap). Measured on this bare host: `umbrella`, `fuzz`
and `adapter-rt` `[pass]`; `safestos/pkg` is a `[gap]` — the offline index
lacks `blake3 1.8.9`, the version its lock pins — so the gate reports the gap
and exits 0, which is exactly the "a bare host may have no registry" branch the
checker was built for, not a missing check.

The gate's check text moved from "the umbrella and fuzz lockfiles" to "the four
downstream lockfiles" and the plan's census table row was updated with it;
`scripts/check-census` re-measured **351 statements, 206 distinct, 144 table rows
(144 matched), 152 covered** afterwards.

### U25 — the D24 claim-identity payload (2026-12-05)

`U25` item 2 asks umbrella's signed bundle manifests to align with
`safestos/pkg/avm-manifest` and `PLAN_distributed_security.md` `D24`, and §2.7
fixes the direction: there is **one** signature layer in `australVM`
(`avm-manifest`, now ML-DSA-65), so umbrella must not grow a second signed
format. Umbrella had no signed manifest at all —
only `--emit-trust-record`, a `trusted`-block fragment.

`umbrella --emit-bundle-manifest FILE` now writes the canonical claim document
`D24` item 1 describes, built only from facts the run measured:

- `module`, `profile`, `schema`, `sources` (`{path, sha256}` per compiled file);
- `cps` (`sha256`, `bytes`), `provider` (`sha256`, sorted `needed`, `scalar_abi`);
- `adapters.descriptor_sha256`, sorted `features` and `grants`, and the typed
  `exports` (`name`, `params`, `returns`).

Canonicality is enforced, not hoped for: every object is rebuilt from a
`BTreeMap` and every set is sorted in `trust::bundle_manifest`, so the same facts
give byte-identical output and the `sha256` the run prints is a stable bundle
identity. That matters here because Cedar enables
`serde_json/preserve_order`, which makes a plain `serde_json::Map`
insertion-ordered — two runs assembling the same facts in another order would
otherwise pin different identities.

The document states what it is not. `signing: {format: "avm-manifest", signed:
false}` names the single signature layer and does not claim a signature, and
`unbound` lists the `D24` fields this run cannot measure —
`approved_statements`, `object_capture_sha256`, `policy_epoch`,
`proof_artifacts`, `theory` — because `D24` requires an absent claim to be named
rather than implied by silence.

The flag's prerequisite is checked before anything runs: without `--project`
`--emit-bundle-manifest` is a usage error (exit 2) — the claim binds the
project's schema, profile and grants, so a run that has no document cannot
describe what it would claim, and a build it could not use must not start.

Measured 2026-12-05: `cargo test --locked --offline --lib` → **205 passed** (202
+ the canonical-bytes test, the unbound-field test and the CLI parser test);
`cargo test --locked --offline --lib -- trust:: cli::` → **33 passed**;
`cargo test --locked --offline --test cli` → **12 passed** (11 + the
bundle-without-project refusal, whose fake `cargo` never runs);
`cargo build --locked --offline --bin umbrella` → exit 0;
`python3 scripts/test-umbrella --case ASAN_UMBRELLA_LIB --strict --json` → **1
pass, exit 0** (`asan: 205 passed`), and `--case SUITE_UMBRELLA_CLI` → **1 pass,
12 passed**. The ASan pin moved 202 → 205, the CLI pin 11 → 12.

**Limit, stated plainly:** this is the payload, not the signature. Umbrella does
not sign it and does not pack it into an `.avm` cell (`avm-cli pack` /
`cps2cell`). The signature side lives in `avm-manifest` and is called by
`avm-pkg deploy` (below); umbrella still writes `signed: false`. At the time of
this measurement `safestos/pkg` could not resolve offline on this host (its lock
pinned `blake3 1.8.9`, which the local registry index lacks); that was fixed on
2026-12-06 and the envelope below is its first verified result.

### U25 — the D24 claim envelope and deployment gate (2026-12-06)

`D24` item 3 gates a deployment on signature, required evidence class and
freshness. The payload existed; nothing could sign or check it, and the obvious
reuse — the binary manifest's Ed25519 signature — was both the wrong layer and,
per the owner's direction, the wrong primitive: elliptic-curve signatures are no
longer accepted for new claims.

`avm-manifest::claim` now implements the envelope `avm-manifest/d24/claim/v1`:

- **Opaque payload.** `sign_claim` takes the payload bytes and `verify_claim`
  returns them unchanged. Neither parses or re-serializes the document, so the
  canonical emitter remains the only authority on what the bytes are.
- **Post-quantum, one algorithm.** `ALGORITHM_ML_DSA_65` is the only id admitted
  (`ml-dsa 0.1.2`, FIPS 204, the deterministic signing variant). A frame naming
  any other algorithm is refused with `UnsupportedAlgorithm` *before* any key or
  signature work — the test patches the id to 2, the shape an Ed25519 claim
  would present, and requires that refusal.
- **Freshness is signed.** `epoch` and `issued_unix` sit in the frame header and
  inside the signed message, as does the payload length, so moving the issue
  time back to beat an age bound invalidates the signature. Parsing is strict:
  exact lengths, known magic/version, and no trailing bytes.
- **Trust is the caller's.** `verify_claim` checks the signing key against
  `ClaimRequirements::trusted_keys` (an empty set trusts nothing; an embedded
  key never vouches for itself) before verifying, then refuses a policy epoch
  older than required, an issue time beyond `clock_skew_secs` in the future, and
  an age past `max_age_secs`. A signature is identity evidence only — the gate
  says so; `evidence::verify_payload` is the companion check over the payload.

**Evidence classes.** `umbrella-bundle/2` carries an `evidence` object: every
measured field names a D24 class, its assumptions and its gaps. The emitter's
facts are measurements, so each is `runtime-tested` with the stated assumption
that a digest is identity evidence, not a proof of semantics. `unbound` stays
the five fields the run cannot measure, and `avm-manifest::evidence` refuses a
payload where the two sets do not cover the D24 vocabulary exactly once, where a
class is unknown, where `signing.signed` is true, or where a required class
floor (`--require FIELD=CLASS`) is not met. A `model-refinement-proved` claim
must name its substitution count, its four-token empty-grep and its trusted
mirror.

**Legacy signatures migrated.** The binary manifest is format v4 (length-framed
1952-byte ML-DSA-65 keys and 3309-byte signatures); the `.avm` cell is version 2
(3309-byte trailer). Formats 1–3 and cell version 1 still parse so old bytes can
be read, but verification refuses them rather than falling back to Ed25519, and
`Manifest::migrate_to_current_format` is the explicit, identity-moving
migration. Pack files are `GAVMPK02`, also ML-DSA-65; the old `GAVMPK01`
layout is refused rather than read, so a stale pack cannot pass as a newer
one.

Measured 2026-12-06: `cargo test -p avm-manifest --offline` → **35 passed** (13
envelope cases: round trip, deterministic bytes, tampered payload, tampered
header, foreign algorithm id, untrusted key, bad magic/version, truncation and
trailing bytes, impossible length, corrupt signature, stale age, older epoch,
future issue; the 14 evidence cases above; 8 manifest/format cases).
`cargo test -p avm-cas --offline` → **70 lib + 33 integration passed, 5
ignored** (the pack v2 tests included); the `avm-exec` cell-builder tests → **3
passed**; the new `avm-pkg deploy` claim test → **1 passed** (sign, fresh pass,
stale, untrusted, over-claimed class and tampered-signature refusals);
`scripts/check-claim-manifest` → **13 passed, 0 failed** (fresh sign/verify plus
twelve refusals). `bash scripts/check-lockfiles` → **4 `[pass]`**,
including `pkg/Cargo.lock`.

`cargo test -p avm-cli --offline` reaches **45 of 47** cases; the two failures (`load_links_and_runs_the_image_through_the_runner`,
`build_chain_rebuilds_only_the_changed_stage_inside_the_hermetic_root`) are the
hermetic runner exec'ing the host's dynamically linked `/bin/sh` inside a pivot
root that carries only `/nix/store`, which exits 127. This host grants
unprivileged user namespaces, so the hermetic path is taken here; GitHub's
runners do not, so CI exercises the non-hermetic path. Both failures predate
this change (they touch `avm-exec`/`avm-cli`, not `avm-manifest`) and are
reported, not worked around.

**The deployment command.** `avm-pkg deploy` signs or verifies the claim before
it switches `current`: `--bundle FILE --sign SEED --epoch N --claim-out FILE`
writes the envelope, and `--claim FILE --trust KEY... [--max-age S] [--epoch N]
[--clock-skew S] [--require FIELD=CLASS]...` runs the signature/freshness gate
and then the evidence/`unbound` gate. A refusal exits non-zero and touches no
deployment directory, so a stale or untrusted claim cannot become active.

The operator flow — key trust, epoch policy and claim review — is in
[`docs/distributed/CLAIMS.md`](../distributed/CLAIMS.md), and
`scripts/check-claim-manifest` (the `avm-pkg` CI job) exercises the gate with
its negative controls. `D24` item 4's CI job is this control; the envelope, the
evidence/unbound gate, the manifest/cell/pack migration and the claim job are
landed.

### U25 — doctor reports the two helpers without running them (2026-12-05)

`U25` item 2 names `cps_worker` (`plan_lfi.md` L7's exec child) and
`cps2cell` (`PLAN_avm_pkg.md`'s CPS converter) as an *optional* report,
"without running target code". `doctor` reported the front-end, bridge and
adapter runtime only.

It now reports both, resolved in the order the spawning stages resolve them:
`cps_worker` beside the front-end, then in the bridge's release directory, then
on `PATH`; `cps2cell` through `AVM_CPS2CELL`, then `PATH`, then the release
directory. Both are **presence only** — `helper_check` stats and stops — because
running either would contradict the report's own promise: the worker executes
target code and `cps2cell` builds a cell. Both are non-required, so a missing
one is a warning (`missing`) and does not decide the exit status.

Measured 2026-12-05: `cargo test --locked --offline --lib` → **206 passed**
(205 + the present/missing-helper test); `--lib -- doctor::` → **12 passed**;
`cargo test --locked --offline --test doctor` → **4 passed**, its
complete-layout expectation now naming `cps-worker` and `cps2cell` as
reported-but-absent; `ASAN_UMBRELLA_LIB` → **1 pass, exit 0**
(`asan: 206 passed`). The ASan pin moved 205 → 206.

**Limit:** presence, not identity. It cannot tell whether a found `cps_worker`
is the one this tree built, still less whether a found `cps2cell` matches the
bridge beside it; neither carries a version marker this check reads.

### U25 — the pinned provider is mapped through a held descriptor (2026-12-05)

Immutable staging narrowed the replace window but did not close it: the loader
still opened `<sha256>.so` by name after the digest was read, so a writer with
access to the pinned directory could rename over it in between.

`elf::PinnedImage` now opens the copy once and reads the digest through *that*
descriptor (`open` takes the optional pinned `Identity` and refuses a
disagreement). `stage_pinned` publishes the copy and then re-opens it, so the
identified bytes are the descriptor's, not the bytes the call just wrote.
`policy::dlopen_held` maps that descriptor, `main` threads the image through
admission, and `ProviderSet::load_pinned` keeps the descriptors alive for the
life of the set.

Two details came out of measurement rather than design:

- The name given to `dlopen` is a symlink in a private `0700` directory pointing
  at `/proc/self/fd/<n>`, **not** that path directly. The loader caches an image
  under the requested name for the life of the process and never forgets it,
  while descriptor numbers are reused after a pin is dropped — two mappings both
  named `/proc/self/fd/3` made the second library resolve the first one's
  symbols. The existing preload test caught it by reading the wrong value.
- The descriptors are held by `ProviderSet` for the same reason: freeing the
  number invites exactly the alias above.

Measured 2026-12-05: `cargo test --locked --offline --lib` → **208 passed**
(206 + the rename test, which replaces the pinned path with a different build
and asserts the mapped image still returns its own value, and the
identity-mismatch test); `--lib -- provider::` → 12 passed;
`cargo test --locked --offline --test scalar_roundtrip` → **3 passed** (the live
JIT run still maps and links); `--test linking` → 1 passed;
`ASAN_UMBRELLA_LIB` → **1 pass** (`asan: 208 passed`). The ASan pin moved
206 → 208.

The adapter's binding closes the same way, as far as a path can be checked:
`PinnedImage::names_held_image` compares the path's device and inode with the
held descriptor, and `build_adapters` requires it before the crate is built
(the path it writes into `DT_NEEDED` must be the admitted copy) and again after
`load_for_jit` — at that point every `DT_NEEDED` name has been resolved, so a
path that no longer names the held image means the adapter bound something this
run never identified, and the run is refused. A supervised run checks before
handing the path to the worker.

Measured 2026-12-05 as well: `cargo test --locked --offline --lib` → **209
passed**, adding the held-name test (rename over the pinned path, require the
refusal and the phase it names); `--test scalar_roundtrip` → 3 passed;
`ASAN_UMBRELLA_LIB` → `asan: 209 passed`; the ASan pin moved 208 → 209.

**Limit:** the check is detection, not prevention. A writer that restores the
original name after the adapter has been mapped leaves the check green — the
mapping already resolved is unaffected, but the window is not made impossible.
The worker maps its adapter in its own process, so only the driver's hand-off
is checked there.

### U25 — the supervised worker pins the provider itself (2026-12-05)

Only the provider's path crosses the process boundary, so the worker's pin
begins where the driver's ends. `umbrella_worker` now opens the image once
(`elf::PinnedImage::open`) and maps that descriptor through
`ProviderSet::load_pinned`/`map_only_pinned`, rather than calling `load`/`map_only`
again on the name it was handed; its admission line reports the descriptor
count it holds.

Two tests cover it. `provider::the_workers_admission_maps_its_own_held_descriptor`
is the worker's sequence with a replacement injected between the open and the
map: it requires the held value (lib total **210 passed**, measured).
`supervised::the_supervised_worker_maps_the_provider_through_its_own_held_descriptor`
drives the real worker with a deliberately ungranted call, so the worker exits
and its captured stderr — where the admission line is written — is surfaced;
the test requires `(mapped through 1 held descriptor(s))`. The
`SUITE_UMBRELLA_SUPERVISED` pin moves 24 → 25, and `ASAN_UMBRELLA_LIB`'s moves
209 → 210.

The supervised case and the 210 ASan run were **not executed** where this was
written (no terminal available); the last measured ASan run was 209. The other
assertions in that case — non-zero exit for the ungranted call — follow the
existing adapter-denial case in the same file.

### U25 — the fold-based hardening key in the front-end cache (2026-12-06)

The front-end had no hardening input: `frontend::compile` passed
`--use-cps-jit --emit-cps-only --emit-cps-bundle --target-type=tc`, so a
sandboxed or totality-checked profile had no seam, and an inherited
`AVM_LFI_SANDBOX` could select the checked-memory lowering inside
`Compiler_cps` while the cache key knew nothing about it.

The posture is now one value, `frontend::Hardening { sandbox, totality, allow,
deny }`. `compile_with` passes `--lfi-sandbox` and `--pkg-totality=true` only
when the posture asks, sets `AVM_LFI_SANDBOX=1` only then, carries the LFI audit
policy (`AVM_LFI_ALLOW`/`DENY`) as data — those variables can only tighten
admission, so dropping an inherited one would weaken a deployment — and removes
`AVM_LFI_SANDBOX` and `AVM_FUEL_BUDGET` from the child. `Artifact` records the
posture, and `cache::SCHEMA` moved to `umbrella.frontend-cache/2`; the key hashes
`sandbox`, `totality` and the presence-tagged `allow`/`deny` pair, so an empty
allowlist (which admits nothing) and no allowlist are different keys.

**Bounded iteration is `fold`, not fuel** (owner decision 2026-12-06). The
termination discipline is the existing `fold` extension of the Austral language:
the `Liquid_Fold` marker and structural descent (`lib/liquid/TotalityCheck.ml`
T2, `lib/Totality.ml` rule 2), Dhall-style — iteration is a fold over a finite
structure, so it terminates by construction. A runtime fuel counter bounds a
loop by aborting instead, so `AVM_FUEL_BUDGET` is neither threaded nor hashed;
`AVM_LFI_BTI`/`AVM_LFI_PINNED_REG` are mapped-code properties fixed after the
`--emit-cps-only` artifact exists and are not part of its key either.
`compile(...)` keeps its signature for existing callers and delegates with
`Hardening::none()`, which is what the driver uses today.

Measured 2026-12-06: `cargo check --locked --offline --lib --tests` exit 0
(9m44s); `cargo test --locked --offline --lib -- frontend::` → **25 passed**,
including `the_unhardened_posture_passes_no_switch_and_scrubs_the_fold_replaced_budget`
and `a_hardened_posture_passes_its_switches_and_its_own_audit_policy`;
`--lib -- cache::` → **7 passed**, including
`the_hardening_posture_and_its_audit_policy_are_part_of_the_key` (sandbox,
totality, a deny extension and unset-vs-empty allowlist each move the key);
`--test cache` → **8 passed** (the stored record now round-trips `hardening`;
the eighth is the half-written-entry miss above).

**Limit:** no profile requests the hardening switches yet — `Hardening::none()`
is the driver's only construction — so the seam is exercised by tests, not by a
shipped profile. `U26` owns the profile that sets them, and `AVM_LFI_ALLOW`/
`DENY` are still the deployment's, not a project document field.

### U26 — the hardened compile profile, and fold-only totality (2026-12-06)

A project can now request the hardened posture rather than the driver guessing
it. The strict schema gained a `compile` block:

```json
"compile": {"sandbox": true, "totality": true,
            "lfi_allow": ["uk_version", "uz_verify"], "lfi_deny": ["au_abort"]}
```

`Project::hardening()` converts it to the single `frontend::Hardening` value the
front-end and its cache key take (U25's seam), with any field it does not name
taken from the deployment's environment; a document with no block is exactly the
unhardened posture. `lfi_allow`/`lfi_deny` are joined once, in the schema, into
the compiler's colon-separated `AVM_LFI_ALLOW`/`DENY`, and an empty or
separator-bearing name is a validation error instead of a silent change of which
names are in force. The section is strict like the rest: an unknown field is
refused by section (`compile.sandboxx`). `main` derives the posture from the
preflighted document *before* the cache key, so the flags and the key move
together.

**The totality rule is now fold-only** (`lib/Totality.ml`, owner decision
2026-12-06). The counting-`while` admission was withdrawn: termination by a
mutable variant is a runtime fuel budget, not a structural measure. Iteration
must be a fold — structural descent (the `Liquid_Fold` discipline also enforced
by `lib/liquid/TotalityCheck.ml` T2) or a finite-range `for`. The rule-1
machinery (`check_bounded_while` and its guard/variant helpers) is deleted
rather than left dormant, so no code path can re-admit a counting loop.

Measured 2026-12-06, this host (aarch64):

- `cargo test --locked --offline --lib -- project::` → **22 passed**, including
  the four new schema/posture tests (block conversion, no block = unhardened,
  empty/separator-bearing policy name refused, unknown field named by section).
- `cargo test --locked --offline --test cli --
  a_project_compile_block_reaches_the_front_end_as_flags` → **1 passed**: a
  project with the block above reaches a recording front-end with
  `--lfi-sandbox`, `--pkg-totality=true`, `AVM_LFI_SANDBOX=1`,
  `AVM_LFI_ALLOW=uk_version:uz_verify` and no fuel budget.
- `dune build test/TotalityTest.exe` under `nix develop "git+file://$PWD#ocaml"`
  → exit 0; `TotalityTest.exe` → **22 tests, OK**. The file drops the eight
  counting-loop shape tests and the two acceptances, keeping three rejection
  tests — a constant-guard `while`, the *former* literal-bound counting loop and
  the *former* variable-bound one. The withdrawn shapes are the regression.
- `make bridge` (needed: `safestos/cranelift/src/cps.rs` was newer than the
  release `.so`, and the compiler link failed on `hardware_bounds_gate`), then
  `python3 test-programs/runner.py 029-pkg-totality` → **6/6 pass**.
  `004-bounded-loop` is now a runnable `for` fold (`for i from 0 to 9`, whose
  `to` bound is inclusive — the first version wrote `to 10` and the fixture
  caught the off-by-one by exiting 1); `006-variable-bound-loop` and
  `005-refuse-variable-bound` pin the withdrawal's exact stderr.

**Gap:** `scripts/check-deltanet-tail-fold` cannot run here — its
`$UNFER_LOGOS_BIN` (`../unfer/target/debug/logos`) is absent — so its
`Accumulator` probe was compiled by hand instead: the module with the appended
`probe` still compiles under the script's new flag set (no `--pkg-totality` for
the harness-bearing copy; the fold claim is on the `Extracted` copy), exit 0,
1024-byte CPS, all three exports. The script's own end-to-end run is unmeasured
on this host.

**Limit at this landing:** this hardened the *compile*. The cell executor, the
capability handle handoff and the per-symbol `Call:<symbol>` gate have since
landed and are measured below; compiling Rust+`cap-std` modules to LFI `.avm`
cells remains open, as does an `untrusted-native` profile (still refused by
preflight).

### U26 — the cell executor half: `cps_worker --image` (2026-12-08)

The `.avm` cell path had every piece except an executor that was part of the
runtime: `avm-pkg load --exec` links a cell in `avm-exec` (`load_with_bti`,
`link_cells`), renders the relocated image, and hands it to a caller-supplied
program. The only such program was an example compiled by `rustc`
(`examples/nix-pkg/exec-image*.rs`), so a linked cell never ran through the
worker that runs isolated modules.

`cps_worker` now accepts that handoff. With `--image PATH` it reads the
loader's document, maps the owner's text and every provider's text at the
recorded bases, makes them executable (with `PROT_BTI` when the loader marked
the image, after refusing an unpadded entry with `LFI-4002`), calls the entry
under the CPS one-word ABI (`--entry`, default `main`, and `--arg`), and prints
`entry=… x0=… f64_bits=… bti=…`. `avm-pkg load --exec cps_worker` therefore
runs a linked cell through the same binary that compiles and runs a CPS module
in a fresh image. The linker stays in `avm-exec`: the bridge deliberately does
not depend on it (spec §6.2's path-dep separation), so this mode maps and calls
the image the loader produced rather than re-implementing relocation.

Measured on this `aarch64` host:

- `cargo test --offline --test cps_worker_image` → **3 passed**: an owner-only
  image returns 42 and reports `bti=off`; an image with a provider cell maps
  the provider at its recorded base and still runs; an image whose symbol table
  has no `main` exits 71 with `LFI-7003 … no entry 'main'`.
- `cargo build --offline --bin cps_worker` → exit 0.

**Limit, stated rather than implied:** the worker's own cases synthesize the
rendered document, and no `cap-std` capability handle crosses the boundary
yet. That is the rest of U26 (the Cedar `Call:<symbol>` handoff and the
host-handle side), not a claim this change makes. `AVM_CELL_BTI` is honoured,
but a host that refuses `PROT_BTI` fails closed and is not exercised by these
cases.

### U26 — a real cell, end to end (2026-12-08)

[`examples/cps-worker-cell/run.sh`](../../examples/cps-worker-cell/run.sh)
closes the synthesized-image gap with the production pipeline:

```text
Constant.aum → austral → cps2cell → avm-pkg build (verify, sign, store)
             → avm-pkg load (Cedar Execute, link_cells, rendered image on a memfd)
             → cps_worker --image (map at the loaded base, call main)
```

Measured on this host, exit 0: the cell is 7 487 B (1 function, 0 imports, 0
relocations), `load` reports `"spawned":true,"exit":0` and
`"stdout":"entry=main x0=42 f64_bits=0x000000000000002a bti=off\n"`, and the
`deny.cedar` control is refused with `EPERM` before any executor exists. The
module's `main` returns the constant 42 on purpose: the arithmetic primitives
are host imports resolved to stub addresses, so this measures the cell path,
not the helper ABI.

Bringing the real path up found two defects, both fixed:

- **The hermetic child `PATH` omitted the sbin entries.** The pivot probe
  inherits the caller's `PATH` (which carries `/usr/sbin`), but
  `run_with_env` set the child to `/usr/bin:/bin:/run/current-system/sw/bin`.
  On a host whose `pivot_root` is `/usr/sbin/pivot_root`, the prelude probed
  true and then died 127 before `exec`, for every executor, `/usr/bin/true`
  included. `HERMETIC_PATH` now includes `/usr/sbin:/sbin`, and
  `the_child_path_can_find_every_prelude_tool_the_host_has` pins that every
  prelude tool the host has resolves there (1 passed).
- **`avm-pkg load` discarded the executor's stderr.** A failed spawn printed
  only `failed (exit status: 127)`, which is exactly the status that hid the
  cause. The error now carries the child's stderr when it has any.

**Host conditions observed while measuring, not code defects.** This host's
`./austral` and the release `cps_worker` name a Nix store interpreter path
that no longer exists, and its hermetic root carries only `/nix/store` (no
FHS `/lib`). The measurement therefore passed two overrides the script
supports: `AVM_AUSTRAL` (a wrapper naming an existing glibc loader) and
`AVM_EXEC` (a store-resident wrapper around the worker). A host with a
current front-end and a store-linked worker needs neither.

### U26 — a capability handle across the worker boundary (2026-12-08)

The executor now carries the WASI-shaped handoff rather than only the call:

- `cps_worker --cap-root DIR` (repeatable) opens each directory once through
  `capstd_mod::caps::InstanceCaps` — the D09 table the JIT's `au_cap_*` symbols
  use — with `read,list` rights. The entry receives the roots' **indices** as
  its first arguments, followed by any `--arg` values. No path and no raw
  descriptor crosses into the guest.
- `cps_worker --cap-read ADDR` installs a trampoline at the address the loader
  was told (`avm-pkg load --resolve`), so a guest can redeem a handle only by
  calling the host: `(handle, name_ptr, name_len) -> byte length`. The name
  must lie inside an image this worker mapped (range-checked), and the read
  goes through `InstanceCaps::read`, so the owning module, the `read` right and
  revocation all apply. A refusal is a negative result, never a zero-length
  success.

Measured on this `aarch64` host: `cargo test --offline --test cps_worker_image`
→ **9 passed**, including a guest that reads an 11-byte file through the host
(`x0=11`), a `../secret.txt` traversal refused (`x0=-1`), and a handle the host
never issued refused even though its path is readable (`x0=-1`). The test
images are synthesized per architecture; the trampoline is `ldr x9,#8; br x9`
(aarch64) or `mov rax,imm64; jmp rax` (x86_64).

Two of the eight cover `PROT_BTI` at the worker: a padded `bti c` entry maps
and returns 42 with `bti=on` (the kernel's flags read back from
`/proc/self/smaps`), and an unpadded entry requested as BTI is refused with
`LFI-4002` naming `main`. A host that does not grant `PROT_BTI` makes the
positive case print an explained gap, never a pass. The ninth case pins the
thunk-clash guard: `--cap-read` or `--alloc` naming an address inside the
mapped image is refused with `LFI-7005` before anything is written.

### U26 — the host verb bound from a real cell (2026-12-08)

`examples/cps-worker-cell/CapRead.aum` closes the boundary-only measurement.
It imports `au_cap_read` and `au_alloc`, takes the capability root **index**
as its entry argument, and reads `probe.txt` only by calling the host. The
loader gained the two pieces the hermetic executor path was missing:

- `load --exec-arg <arg>` (repeatable) forwards an argument to the executor
after `--image`; `load --exec-bind <dir>` mounts a directory into the hermetic
root at its own path, refusing `/`, so a capability root named by the host is
visible without staging a copy of it.
- `cps_worker --alloc ADDR` installs the module-heap thunk at the address
`load --resolve au_alloc=…` records. A CPS string/span literal allocates
through `au_alloc`; the JIT registers that symbol, an image does not. The name
check admits a span the host allocated as well as bytes inside a mapped image,
so the literal's heap buffer is accepted while the guest's own stack still is
not.

Measured on this `aarch64` host, exit 0: `constant.avm` is 7 487 B and returns
42, `deny.cedar` refuses before any executor, `capread.avm` is 7 692 B and the
real cell reads `x0=11` from a root opened with `--cap-root`, and the same
cell with no root granted returns `x0=-1`. A third control uses
`deny-call-cap-read.cedar` — `Execute` and `Call:au_alloc` permitted, only
`Call:au_cap_read` forbidden — and `load` refuses with `EPERM: capability
denied for action "Call:au_cap_read"` before any executor runs. `cargo test --offline --test
cps_worker_image` passes 6/6 in both debug and release; the release run exposed
a defect in the *test* guest, not the worker: it saved `x30` in `x19` and never
restored the callee-saved register, which corrupted the host frame and showed
as `free(): invalid size` at teardown. The guest now saves `x30` on the stack. The capability build is recorded
`unproven` and passes `--no-totality`: the package totality pass forbids every
foreign function, a capability verb included, so claiming `proven` there would
be false.

**Still open:** a `cap-std`-crate object (now measured: it is not a
data-location problem — see the 2026-12-08 data-region section below), and
trampolines for architectures other than `aarch64`/`x86_64`. A Rust object's
capability import now resolves to the host handle — see the 2026-12-08
sections below.

### U26 — a pre-built object as a cell (2026-12-08)

The cell pipeline began at `cps2cell`'s `AVCE` container. That left the
"compile Rust to a cell" half of this card without an entry point for code this
tree does not compile: an object from an external toolchain had no reader.
`avce-from-object` (`safestos/pkg/avm-exec/src/object_avce.rs`, binary
`src/bin/avce-from-object.rs`) is that step, and `avm-pkg build` already
accepted `.avce`, so no CLI flag changed.

It is a narrow translator, not a linker. It reads an ELF64 little-endian
`ET_REL` object, lays every sized `STT_FUNC` in an executable section out as an
`AVCE` function body, maps the relocation kinds the cell linker applies, and
turns undefined symbols those relocations name into the cell's `imports` — the
names Cedar's `Call:<symbol>` gate judges. It refuses aliases and overlapping
ranges (a flat symdef table cannot describe either), a relocation into the
middle of a function (cells name entries), data/section targets that are not a
whole function, `SHT_REL` (no explicit addend), `R_AARCH64_JUMP26` (the cell
linker's `Arm64Call` rewrites the word to a `bl`), and unknown relocation
types. The arch comes from `e_machine`; only `aarch64` and `x86_64` have cell
codes.

Measured on this `aarch64` host: `cargo test --offline -p avm-exec --lib
object_avce` → **12 passed** at the data-region step (a constant body; an
undefined call becoming an import; a local call through a section symbol with
the offset moved out of the addend; a referenced `.rodata` string; a data
symbol's offset folding into the addend; refusals for an unsupported type, a
data target, a writable section, an alias, a non-relocatable ELF, an unknown
machine and truncation).
`examples/cps-worker-cell/run-rust.sh` compiles `RustConst.rs` to a 1 048 B
object, translates it to one 12-byte body with 0 imports and 0 relocations,
builds a 7 487 B signed cell, and `load --exec cps_worker` reports
`entry=main x0=42 … bti=off`; its control hands the translator the worker
executable and requires the refusal to name `ET_REL`. On a host whose
`cps_worker` cannot start at all (measured 2026-12-09: a missing interpreter)
the script reports each executor step as `[gap]` and still measures
translation, cell build and the executor-free link checks — exit 0 with five
executor steps, the bti posture and the x86 host half as `[gap]`, and
`RustStrX86` still linked with `symbols=3`.

Branch protection follows the CPS path's opt-in. The default object is
unpadded and runs with `bti=off`; under `AVM_LFI_BTI=1` the script adds
`-Z branch-protection=bti -Cunsafe-allow-abi-mismatch=branch-protection`
(needs `RUSTC_BOOTSTRAP=1`) and requires `bti=on`. This host's
`/proc/cpuinfo` advertises no `bti`, so a padded cell's `mprotect(PROT_BTI)`
is refused and the padded run is the worker suite's explained gap, never a
pass — the same posture the suite already documents.

**Still open at that point:** the example entry had no imports, so a
`cap-std`-using object (and resolving its undefined names to host capability
handles across the boundary) was the rest of this card; the translator copies
bytes and resolves no symbol itself. The next section closes it for a Rust
object's capability import.

### U26 — a capability import resolved for a Rust object (2026-12-08)

The pre-built-object path had no import; this closes it with
`examples/cps-worker-cell/RustCapRead.rs`, a rustc object whose body is one
`bl au_cap_read`. `avce-from-object` turns the undefined symbol into the cell's
single import (and the `CALL26` into one relocation), and `avm-pkg load` gained
the resolver side:

- `--cap-read ADDR` records `au_cap_read` at `ADDR` in the runtime symbol table
  and forwards the same value as the executor's `--cap-read ADDR`, so one option
  binds the import to the host capability-read thunk. `--cap-root DIR` mounts
  the directory into the hermetic root and forwards it as the executor's root
  (the entry receives its index); `--cap-name TEXT` forwards a host-allocated
  name. These are parsed only at the loader's top level: an
  `--exec-arg --cap-read …` sequence remains the executor's own tokens, so the
  older `run.sh` spelling still works.
- `cps_worker --cap-name TEXT` allocates the text through `au_alloc`, records it
  in the host ranges the name check admits, and passes `(pointer, length)` after
  the root indices and before `--arg` values. The object receives the name
  instead of embedding it in `.rodata`, which the flat cell format does not
  carry; the read itself is `capstd_mod::InstanceCaps::read`, so the root's
  rights, owning module and revocation still apply.

Measured on this `aarch64` host: `RustCapRead.o` is 1 232 B and translates to
`imports=1 relocations=1`; `rust-cap-read.avm` is 7 546 B; `load --cap-read
0x10400000 --cap-root <dir> --cap-name probe.txt --exec cps_worker` reports
`x0=11` for the 11-byte file; the same cell with `--cap-name missing.txt`
reports `x0=-1`; and `deny-call-cap-read.cedar` is refused with `EPERM`
`Call:au_cap_read` before any executor. `run-rust.sh` also compiles
`BadReloc.rs` (a GOT-mediated `extern static`) and requires the translator to
refuse it with `ELF relocation type 311 is not one the cell linker applies`,
naming the unsupported relocation instead of writing it.

**BTI is probed, then claimed honestly.** `cps_worker` checks `/proc/cpuinfo`
for the `bti` feature before mapping a requested `PROT_BTI`. A host without it
maps the text unprotected and reports `bti=off (requested but unavailable:
<reason>)`; a kernel that refuses the flag after a positive probe degrades the
same way with the kernel's error. `cargo test --offline --test cps_worker_image`
→ **9 passed**; on this host the padded-entry case takes the degradation path
and reports `this CPU does not advertise bti in /proc/cpuinfo`, while a host
that grants BTI still requires `bti=on`.

**Still open:** GOT-mediated data and a `cap-std`-crate object compiled from
source (measured in the next section), and trampolines outside
`aarch64`/`x86_64`.

### U26 — a Rust string literal read from the cell (2026-12-08)

A flat cell carried function bodies only, so rustc's `&"literal"` — the
`ADRP`/`ADD` pair against `.rodata` — was refused. The format now distinguishes
code from data:

- **Cell version 3.** The text region is `code || data || page padding`, and
the header carries `data_start`. The verifier pad-checks and scans only
`0..data_start`; a data symdef is not an entry, and data bytes that happen to
look like `svc` or a branch are not instructions. Version-2 cells still parse
(`data_start` is the whole text). `AVCE` version 3 carries the data list with
each symbol's own relocations; version 2 carried bare data bytes.
- **Linker.** Three aarch64 kinds: `Arm64AdrPrelPgHi21` writes the page
difference into an `ADRP`'s `immlo`/`immhi`, `Arm64AddAbsLo12Nc` writes
`(S + A) & 0xfff` into an `ADD` immediate (both preserve opcode and `Rd`), and
`Arm64Prel32` writes a raw `S + A - P` word — a `.rodata` table of offsets.
- **Translator.** A relocation may target a **reachable** allocatable data
`PROGBITS` section; that section becomes one data symbol, its own relocations
are carried (`PREL32` for a string table, `ABS64` in `.data.rel.ro`), and the
reachable set closes over them transitively. A data symbol's `st_value` folds
into the addend; the addend itself is relocation arithmetic and may point
outside the section (`PREL32`'s second entry carries `+4` to compensate for
its field position), so only `st_value` is bounds-checked. `.data.rel.ro` is
accepted (read-only after relocation); `.data`/`.bss` and TLS are refused by
name; unreferenced sections are not carried.

Measured on this `aarch64` host: `cargo test --offline -p avm-exec --lib
object_avce` → **14 passed**; the linker and verifier gained the ADRP/ADD,
PREL32 and "data is not code" cases. `examples/cps-worker-cell/RustStr.rs` is
1 464 B and translates to `functions=1 data=1 imports=1 relocations=3` (the
`.rodata` symbol plus `ADRP`+`ADD`+`CALL26`); `rust-str.avm` is 7 796 B and
`load --cap-read 0x10400000 --cap-root <dir> --exec cps_worker` reports
`x0=11` **without** `--cap-name`, so the name pointer is inside the mapped
cell and the worker's range check admits it. `RustPtrTable.rs` is 1 856 B and
translates to `functions=1 data=3 imports=0 relocations=4` — the two string
sections and the `.rodata` table, whose two `PREL32` entries are the table's
own relocations; `rust-ptr-table.avm` is 8 038 B and the entry reads `'a'`
back through the table (`x0=97`). The same data path on x86_64 is
`RustStrX86.rs`: rustc uses `lea reg, [rip + .lit]`, so the literal arrives as
`R_X86_64_PC32` (`X86PCRel4`, addend `-4`). It is 1 280 B built for
`x86_64-linux-android` — the only x86_64 core this toolchain carries, and a
plain SysV `ET_REL` object with no C-library dependency. It carries **two**
literals (`"probe.txt"`, `".lock"`), so it measures more than one data symbol:
translates to `arch=x86_64 functions=1 data=2 imports=0 relocations=2`, becomes
a 7 785 B cell that links with `symbols=3`, i.e. two PC32 fields each naming
distinct `.rodata`, and the patch is pinned host-independently by
`x86_pcrel32_reaches_a_data_symbol` (asserting `S + A - P`). On x86_64 the
entry reads both first bytes and returns `'p' + '.'` = 158. That execution is
a `[gap]` on this aarch64 host (`cps_worker` is host-native) and is measured
on an x86_64 runner by `ci.yml`'s `x86_64 cell execution (U26)` job: run
`48274379280`, job `148200186237` completes with `x0=42`, `11`, `-1`, `11`,
`97` and `158` and no `[gap]` line. That job builds debug tools (execution is
what it measures), pins `run-rust.sh`'s translation shapes per arch (`lea` is
one disp32, the pointer table three relocations), and builds the capability
fixtures with `-C relocation-model=static`, because the default x86_64 PIC
model routes the extern through `R_X86_64_GOTPCRELX`, a relocation a flat cell
does not apply; it installs the `x86_64-linux-android` core explicitly, since
the toolchain action's `targets:` input did not leave it where `rustc --print
target-libdir` sees it (measured: the first run reported its no-core `[gap]`).
It then runs the same example against a **release** build of `cps_worker`,
`avm-pkg` and `avce-from-object` — the profile a cell ships with — with the
three paths named explicitly so the pass cannot silently fall back to the
debug binaries `pick` would otherwise choose.

**Still open:** GOT-mediated data, mutable data (`.data`, `.bss`) and TLS, and
an `ADRP` target more than ±4 GiB away.

### U26 — a real `cap-std` object: measured, still not a cell (2026-12-08)

With data relocations landed, the remaining question was whether a real
`cap-std` crate object could now become a cell. Measured, not assumed: a crate
(`cap-std 3.4.6`, `crate-type = ["staticlib"]`, `panic = "abort"`, one
`Dir::from_raw_fd(...).open("probe.txt")`) builds offline; `ld -r` on its 455
archive members gives a 24 745 288 B `ET_REL` with **4 633** `STT_FUNC`,
**18** TLS, **178** undefined symbols, **971** writable and **3 516** read-only
allocatable sections. `avce-from-object` refuses it at
`CString::into_c_string` aliasing `into_boxed_c_str` (an `ld -r` merge a flat
symdef table cannot describe). Behind that refusal the mismatch is structural:
a cell has no writable data, no TLS and no GOT, and `verify_cell` refuses the
supervisor calls std's I/O path contains. Turning that object into a cell
would require a general libc/std sandbox, which U26's scope explicitly
excludes. The limit stays open with this measurement attached.

`scripts/capstd-probe` reproduces the probe from source in a scratch directory
and asserts the refusal, so this is not a number quoted from a gitignored
directory: it rebuilds `cap-std 3.4.6`, merges the archive with `ld -r`,
requires the object to have functions, TLS and writable sections, requires
`avce-from-object` to exit non-zero with `aliases the same range function`
(and to write no `.avce`), and translates a trivial object in the same run so
"refused" cannot mean "refuses everything". `--selftest` requires two mutant
translators (one accepting, one refusing with other text) to fail that check.
A missing tool or an offline registry without `cap-std` is a `[gap]` (exit 3),
never a pass. Re-measured here: `scripts/capstd-probe --selftest` → `[pass]`, the
counts above, refusal at the alias and both mutants rejected. The probe runs in
CI (`.github/workflows/ci.yml`, job `capstd-probe`) with `--online`, because a
cold runner has no offline registry; the crate is pinned `=3.4.6` there. The
job publishes the transcript as the `capstd-probe` artifact (also on failure),
because a job log needs admin rights; `scripts/ci-artifact capstd-probe` reads
it back in the terminal with a token from `GH_TOKEN` (`--all-runs` finds the
newest transcript across every workflow run, for when its run was not the
latest push).

#### What a general libc/std sandbox would have to carry (measured 2026-12-08)

The same merged object answers the question instead of the plan asserting it.
`scripts/capstd-probe` prints this surface on every run and requires each class
to be non-zero, so the numbers below cannot rot into a claim about an object
that no longer has the property:

| requirement | measured on the `ld -r` object |
| --- | --- |
| **libc entry points** | **178** undefined symbols; of which **57** filesystem (`open`, `read`, `fstatat`, `chdir`, `ioctl`, …), **20** network (`socket`, `connect`, `getaddrinfo`, …), **39** process/exec (`fork`, `execvp`, `posix_spawn*`, `kill`, `sigaction`, `chroot`, `setuid`, …, overlapping classes), **14** pthread, **12** `_Unwind_*`, plus `dlsym`, `dl_iterate_phdr`, `syscall`, `mmap64`, `mprotect`, `__errno_location`, `environ`, `__dso_handle` |
| **dynamic TLS** | **18** TLS symbols (`std::thread::current`, `panic_count`, `RandomState` keys, …) and, on aarch64, **212** TLSDESC relocations (4 kinds × 53) — a thread pointer, a per-thread block and a TLSDESC resolver |
| **writable, initialised data** | **50 088** writable bytes across **971** sections, including **2** `.init_array` sections — a writable copy per load and initialisers that run before entry |
| **GOT indirection** | **1 572** aarch64 GOT relocations (787 `ADR_GOT_PAGE` + 785 `LD64_GOT_LO12_NC`) among **19** relocation types — a GOT slot is a pointer written at load, which the read-only cell data plan does not have |
| **an alias-free symdef view** | `ld -r` makes `CString::into_c_string` and `into_boxed_c_str` share one range; a flat symdef table cannot describe that, so a loader would need per-object cells (no `ld -r`) or a real section/symbol table with aliases |
| **supervisor operations** | `fork`, `execvp`, `posix_spawn*`, `kill`, `chroot`, `setuid`/`setgid`/`setgroups`, `setsid`, `pause`, `pidfd_*` are in the 39 process entries; the LFI verifier refuses supervisor instructions, so these must be absent, refused at load, or re-expressed as capability-checked host calls (the `au_cap_*` model) |

The first three rows are why the answer is a sandbox and not a translator fix:
the object asks the host for process-wide, mutable and per-thread state that a
cell's read-only image and symbol-grant ABI do not have. The last two are why
the same object is also refused statically, before any of that state matters.
This is a measurement of *one* crate on *one* host; it is not a claim that any
`cap-std` object needs exactly these counts. `scripts/capstd-probe` classifies
the relocation classes by architecture — an aarch64 object names them
`TLSDESC`/`GOT_PAGE`, an x86_64 one `TPOFF`/`GOTPCREL` — and prints the host
arch with the counts, so the CI job's x86_64 runner checks the same claim
instead of aarch64's spelling (that spelling mismatch failed the job's first
run on 2026-12-09).

### U27 — platform metadata validated per fact; two-host parity not measured (2026-12-06)

`cargo::validate_host_shared_library` (the BLD05 refusal that runs before
anything maps the artifact) checked the ELF magic, a length floor, the
endianness byte and `e_machine`. Two facts that decide whether the image can be
loaded were missing, and each has a real counterexample:

- **`EI_CLASS` (pointer width)** — AArch64 ILP32 images carry `e_machine` 183
exactly like LP64 ones, so the machine check alone admits an image this 64-bit
host cannot execute.
- **`EI_OSABI`** — `x86_64` FreeBSD and `x86_64` Linux both say 62; only the ABI
byte distinguishes them. Only System V (0, what rustc emits) and GNU/Linux (3)
are admitted on Linux.

The function now parses those facts into an `ElfPlatform` (`pointer_bits`,
`little_endian`, `machine`, `osabi`), refuses each mismatch with a message that
names *both* sides (`is a 32-bit ELF, this host executes 64-bit code`; `is an
ELF for FreeBSD (EI_OSABI 9)`), and returns the platform so the run can record
it. `main` prints `umbrella: artifact <path> is ELF64 little-endian AArch64, ABI
System V (e_machine 183) — matches this host`, which is the evidence the earlier
code could not produce.

Measured on this `aarch64` host: `cargo test --lib -- cargo::` → **24 passed**
(five new — 32-bit class, FreeBSD ABI, big-endian, unknown `EI_CLASS`, and the
host-shaped acceptance control that a check refusing everything would fail);
`cargo test --lib` → **223 passed**; `cargo check --all-targets` → exit 0.

**Gaps.** U27's item 1 (execute the identical suites natively on Linux `aarch64`
*and* `x86_64`) is not measurable here — this is one host, so no parity or
cross-platform release claim is made. macOS and Windows artifacts are still
validated by magic only (no header parse), and the "build target vs worker
execution target" comparison covers only a worker on this host. `PassMode`
boundary validation against `pass_mode.rs` remains as `U11`'s note says.

### U28 — required-case census and descriptor goldens enforced on PRs (2026-12-06)

U28's acceptance is "removing any required case, disabling a required feature,
or stubbing a guard fails CI". Until this landing nothing compared the required
inventory with a pin: a case deleted from both `CASES` and `REQUIRED_CASES`
simply shrank the lane, and every remaining case still passed.

`scripts/test-umbrella --census` is that pin. It derives per-lane counts from
`REQUIRED_CASES`, compares them with `REQUIRED_CASE_CENSUS`, and prints the ids
of any lane that disagrees. Measured on this tree:

```text
census: abi          9 required case(s) — pinned
census: build       22 required case(s) — pinned
census: capability   1 required case(s) — pinned
census: cli          2 required case(s) — pinned
census: mutation    10 required case(s) — pinned
census: nightly      5 required case(s) — pinned
census: package      1 required case(s) — pinned
census: robustness   8 required case(s) — pinned
census: 58 required case(s) across 8 lane(s) — pinned
```

2026-12-07: the nine adapter/ABI roundtrip suites (`SUITE_SCALAR_ABI`,
`SUITE_UMBRELLA_SCALARS`, `…_BUFFER`, `…_TEXT`, `…_HANDLES`, `…_CHECKED`,
`…_EITHER`, `…_EITHER_ALLOC`, `…_CALLBACKS`) moved from `build` to the `abi`
lane, so `--lane abi` selects work instead of exiting 2. The total stays 57;
only the per-lane pin moved (build 31→22, abi 0→9), and the PR fast-lane step
now runs `--lane abi` as well. Measured locally:
`--census` prints the lines above, and `--case SUITE_UMBRELLA_CHECKED` passes
(3 tests).

The negative control is a copy of the script with one `REQUIRED_CASES` entry
removed (`SUITE_STATIC_SEAM`): it reports `census: FAIL lane 'build' has 21
required case(s), pinned 22`, the total line `FAIL 56 … pinned 57`, and exits
1. The mode is a usage-free early return: it spawns nothing, so it can run
before the bridge and the front-end exist.

`.github/workflows/build-and-test.yml` now runs, after `make test` and with the
bridge/`austral` that job built:

1. `python3 scripts/test-umbrella --census`;
2. `python3 scripts/test-umbrella --api-census` (the owned/borrowed adapter
   API census, below);
3. `scripts/check-verification-profile` (`D18`, below);
4. `scripts/check-adapter-descriptors` (the U11 goldens the CPS lowering and
   umbrella's generated adapters share; `verify-invariants` measures the same
   check, but this step fails under its own name);
5. `python3 scripts/test-umbrella --lane cli --lane build --lane abi --lane
   capability --strict`, after fetching the umbrella and adapter-runtime manifests (the
   suites run `--locked --offline`), with the failing `[fail]`/`[gap]` lines
   published as an annotation.

### U28 — owned/borrowed API census and D18 profile in the PR job (2026-12-06)

`scripts/test-umbrella --api-census` is the ownership half of U28 item 2. It
reads the `*_ABI_VERSION` constants `umbrella/src/interface.rs` declares and the
`abi <transport> <version>` blocks in the committed adapter goldens, and it
fails in four ways: a transport constant with no ownership class, a version
outside that transport's pinned range, a descriptor block without `schema 1`, or
a block count that disagrees with the pin. The scalar constant must also equal
`avm_adapter_rt`'s `SCALAR_ABI_VERSION`, which is the equality that makes a
generated wrapper linkable.

The classification is the descriptor boundary, not a claim about Rust types:
`scalar` and `buffer` are **borrowed** (by-value words; caller-owned bytes with
a declared direction), `text` is **mixed** (`&str` in, owned `String` out), and
`handle` is **owned** (provider keeps the allocation; the module holds a handle
with a destructor). Measured on this tree:

```text
api-census: 9 descriptor(s) over 4 transport(s), borrowed 8 / mixed 0 / owned 1 — pinned
```

That is scalar 5, buffer 3, text 0, handle 1 from `adapters.golden`,
`either.golden`, `result.golden` and `handles.golden`. The negative control is
the `buffer 2` block removed from `adapters.golden`: it reports
`transport 'buffer' has 2 descriptor(s), pinned 3` and
`borrowed descriptor(s): 7, pinned 8`, exit 1; the file was restored and the
census re-ran green. `text` is classified but unexercised (no text golden), so
its zero is a pin, not coverage.

`scripts/check-verification-profile` is `D18`'s end-to-end check, wired into the
same job: required mode fails closed for a missing prover and for one that
refuses `deterministic_goal`, optional mode exits 0 with `liquid: [gap]`, the
complete strict profile is accepted at `9/9`, and the missing sidecar plus
identity/authorizer mutations are refused. Measured here `exit 0` with its four
summary lines. The script supplies its own failing and refusing `WHY3_CLI`
fixtures, so the step needs `austral` and `modhost` (built by `make bridge`) but
not a solver.

**Gaps.** The `abi` lane named by the plan has no cases, so it is not selected —
`test-umbrella` treats an empty selection as exit 2 rather than a green lane.
The `e2e` lane is wired (see below) but has one optional case and runs only
through a touched-only selection, so a branch that touches no relevant path
runs it zero times. The lane step is measured locally case by case, not as one
CI run: the workflow itself is unexecuted here, and the new steps are measured
by running their commands directly.

### U22/U28 — `cap_fs` runs on the checked lowering, and `e2e` is wired (2026-12-07)

`modhost` compiles a hosted module with `[limits] sandbox` defaulting to true,
so the committed `module.cps` — lowered without checked memory — was refused at
load with `LFI-3002: __slot_get requires checked memory`. Two front-end fixes,
both in the CPS lowering:

- `lib/Compiler_cps.ml`'s `MEmbed` arm lowered `*($1)` to raw `Deref` and
  `AU_STORE($1, $2)` to raw `Store`, bypassing the `deref_expr`/`store_stmt`
  helpers that know about `--lfi-sandbox`. Both now route through those
  helpers, so a checked compile has no raw memory opcode left for the loader to
  refuse.
- `examples/modules/cap_fs/gen_cps.sh` passes `--lfi-sandbox`. The JIT compile
  that emission performs needs a configured region even though nothing it emits
  is executed there, so the script supplies a compile-time
  `AVM_SANDBOX_BASE`/`AVM_SANDBOX_LIMIT` placeholder; modhost compiles the CPS
  again against the manifest's own arena.

Measured: `bash examples/modules/cap_fs/gen_cps.sh` → 3,105 bytes;
`bash examples/modules/cap_fs/run.sh` → exit 0 with all four checks and the
closing line (granted write of 23 bytes matching `reference.rs`, traversal
refused with the sentinel unchanged, perturbed output 31 bytes, `UK-4001`
without `rs_cap_write`).

`scripts/test-umbrella` gains `E2E01` in the `e2e` lane (optional in the lane,
so the required census stays 58 across 8): it requires `__sandbox_load` in the
committed CPS, runs `run.sh`, checks the five lines only a real run prints, and
rejects a summary-only transcript as its negative control. A new
`--touched-from FILE` restricts a selection to cases whose `touches` prefixes
appear in that file (one path per line, `git diff --name-only` shape); a run
where nothing matches prints `touched selection matched no case; nothing to
run` and exits 0. Measured locally: `--lane e2e --strict` → 1 pass (4.1 s);
touched with `lib/Compiler_cps.ml` → 1 pass; touched with an unrelated path →
nothing to run; `--case HAR01` → 1 pass; `--census` → 58 required cases across
8 lanes, pinned. The CI job runs the lane after the fast lanes and fetches the
event's base commit so the changed list is real in a shallow checkout; that
step is unexecuted here.

### U28/U27 — a foreign-target build is refused by the load path (2026-12-06)

`umbrella/tests/cross_target.rs` builds the U05 fixture workspace
(`tests/fixtures/cargo-workspace`) with `cargo build --target <the other Linux
triple>` into its own target directory, selects the cdylib from the real JSON
stream with `cargo::select_shared_artifact`, and requires
`cargo::validate_host_shared_library` to refuse it — the exact pair the binary's
build stage calls. It reads `e_machine` from the selected file as well, so the
test names the foreign machine it got instead of trusting the triple it asked
for.

The host control runs first and must be accepted: without it a load path that
refused every artifact would satisfy the foreign test for the wrong reason.
Measured on this `aarch64` host: `cargo test --no-default-features --offline
--manifest-path umbrella/Cargo.toml --test cross_target` → **2 passed**. The host
control accepted the host build (ELF machine 183); the foreign half printed
`SKIP (explained gap, not a pass): cargo could not build the fixture for
x86_64-unknown-linux-gnu (missing std or linker); the foreign refusal was not
measured: …`. A gap is not a pass, so `.github/workflows/build-and-test.yml`
adds job `umbrella-cross-target`, which installs the `aarch64-unknown-linux-gnu`
std and `gcc-aarch64-linux-gnu` and runs the same test with
`UMBRELLA_REQUIRE_CROSS_TARGET=1`; there a missing toolchain fails instead of
skipping. That job's cross link is unexecuted on this host — the local evidence
is the host control and the gap line.

### U29 — stage-by-stage operator decision tree (2026-12-06)

[`docs/umbrella/TROUBLESHOOTING.md`](TROUBLESHOOTING.md) is U29 item 2. It is
written against this binary's own surface: `doctor`'s nine checks
(`front-end`, `bridge`, `adapter-runtime`, `bridge-freshness`,
`adapter-freshness`, `abi`, `abi-on-disk`, `cps-worker`, `cps2cell`; `MISSING`
decides exit 1), the `policy:` report's three decisions and its scope sentence,
the typed `--json` events (`error`, `artifact`, `wrappers`, `wrappers_built`,
`doctor`, `done`), and the exit-status split (2 usage before any stage, 1
operational). The tree is `parse -> preflight -> cargo -> artifact -> frontend
-> descriptor -> load -> auth -> worker/JIT -> IO -> cleanup`, with a stage table
(symptom / narrowing command / expected evidence) and per-stage notes that
quote the messages the code emits, including the U27 platform line and the
`UK-4001` denial.

### U29 — ABI and schema compatibility runbook (2026-12-06)

[`docs/umbrella/ABI_COMPAT.md`](ABI_COMPAT.md) is U29 item 3. It lists the nine
versioned contracts this tree carries and where each is declared: project
schema `1`, descriptor schema `1`, scalar encoding `1`, buffer transport `1`–`2`,
text `1`, handle `1`, the `au_scalar_abi_v<n>` on-disk marker, worker frame `1`
and the front-end cache `umbrella.frontend-cache/2`. It separates strict
equality (project, descriptor schema, scalar, worker frame) from the range
buffer/text/handle parsers accept, and from the two version readers that work
on bytes (`doctor`'s `abi-on-disk` and the load-time marker check).

Item 3's procedures are written as operator steps, not as claims of tooling:
migration is regenerate-or-refuse (regenerate wrappers with
`--descriptor-document`/`--emit-wrappers`, rebuild bridge and adapter runtime,
never edit a marker), reload is a new provider generation with a fresh registry
and a drain, revocation is checked before the syscall and returns
`CAP_ERR_REVOKED` (`-8`) without undoing effects, and rollback is artifact-only
(content-addressed images; external effects are reconciled outside the runtime).
Effect-uncertain recovery is the `ENTERED_MARKER` boundary: `Timeout`/`Exit`
carry `entered`, `false` proves the generation was not entered, `true` means the
call may have applied an effect and the runtime returns an error rather than a
retry or a fabricated result.

**Gaps.** The residual `unsafe` inventory is in
[`TROUBLESHOOTING.md`](TROUBLESHOOTING.md); since 2026-12-07 it names
`worker.rs` and `umbrella_worker.rs` too, and `scripts/check-umbrella-unsafe`
fails if a source file carrying `unsafe` has no row (8 files listed, measured
`[pass]`). Since 2026-12-07 that runbook
carries a captured failure transcript per stage of its decision tree.
`untrusted-native` remains refused (U26), no second native platform has measured
these contracts (U27), and this compatibility runbook still has no captured
transcript for a forced *version-mismatch* per contract — it names the command
and the line the code emits.

### U30 — bounded resource/performance budgets, measured (2026-12-07)

U30 asks for measured build/crossing/soak numbers with explicit budgets.
`scripts/umbrella-budget` is the bounded benchmark that produces them; it
measures only what it can reproduce on one host, and `check` compares a fresh
run with the committed baseline instead of retyping a remembered number.

Measured here (`Linux aarch64`, `umbrella 0.1.0`, Rust 1.99.0, `--runs 3`,
medians) and recorded in [`budget.tsv`](../data/umbrella/budget.tsv):

```text
build, rscrate in an isolated target dir
  cold        0.225 s
  warm        0.049 s
  no change   0.050 s
scalar crossing, 1,000,000 calls
  direct      16.584 ns/call
  adapter     72.785 ns/call
  overhead    56.201 ns/call
buffer crossing (8-byte checksum), 1,000,000 calls
  direct     113.510 ns/call
  adapter    170.668 ns/call
  overhead    57.158 ns/call
handle mint + destroy, 200,000 calls
  direct     132.756 ns/call
  adapter    193.141 ns/call
  overhead    60.385 ns/call
callback dispatch (retained), 1,000,000 calls
  direct      17.889 ns/call
  adapter    302.420 ns/call
  overhead   284.531 ns/call
fs write through a buffer wrapper, 64 KiB x 512 calls
  direct   10929.417 MiB/s
  adapter  11339.966 MiB/s
loopback send through a buffer wrapper, 64 KiB x 512 calls
  direct    2882.034 MiB/s
  adapter   2850.284 MiB/s
soak, 3 supervised Demo generations
  wall        4.297 s/run (median)
  peak RSS    410132 KiB (process tree)
  peak fds    77
  tmp leaks   0
PKG05 churn
  cancellations          3 runs, 0 surviving workers, 0 tmp leaks
  in-process reloads     6 generations, fd growth 0, 6 retained scratch dirs
```

`check` applies a factor to time/latency (2x for sub-second builds, 1.5x for
latency, 1.25x for RSS) and an exact ceiling to fds and leaked `umbrella-*`
scratch directories; a different host is exit 2 rather than a silent
comparison. Measured green on this tree; the negative control is a baseline
with `build_rscrate_cold_s` set to `0.001`, which reports `[fail] … 0.224 <=
0.002` and exits 1.

**The soak found a real leak, which is fixed here.** A run with no cache root
called `Staging::retain()` on the provider pin, so every process left one
`umbrella-provider-pin-*` directory in `/tmp`: three soak runs, three new
directories. `main.rs` now holds the retained guards in a process-lifetime
`Mutex` and removes them from an `atexit` handler, so the pin lives exactly as
long as the process and not longer. Re-measured after the fix:
`soak_tmp_leak_dirs=0`.

**PKG05: reload and cancellation churn (2026-12-07).** `umbrella-budget
--phase churn` drives both halves of the test-matrix row. Cancellation: `N`
supervised generations with `--deadline-ms 1`, each required to exit non-zero,
with no `umbrella_worker` process surviving and no new `umbrella-*` scratch
entry; measured 3/3 cancelled, 0 survivors, 0 leaks. In-process reload: the
ignored `handles` test `pkg05_reload_churn_stays_bounded` builds and loads six
adapter generations and measures `/proc/self/fd` and the retained
`umbrella-adapters-*` directories; measured 0 descriptor growth and one
retained scratch directory per generation, which is the design (the mapped
images and their guards live until process exit), so the assertion is
per-generation growth, not zero. `PKG05` runs the churn phase in the `package`
lane (required, 24.9 s measured), which makes that lane non-empty; the census
is now 58 required cases across 8 lanes.

**Buffer, handle and callback crossing (2026-12-07).** Each transport has its
own ignored probe in the suite that already owns it, and `umbrella-budget
--phase latency` runs all four: scalar (`scalar_roundtrip`), buffer
(`buffer_roundtrip`, an 8-byte checksum), handle (`handles`, mint + destroy so
the slot allocator and the destructor are both in the loop) and callback
(`callbacks_retained`, one retained dispatch through the generation check and
trampoline). The direct side is the provider symbol as Rust declares it; the
adapter side is the generated wrapper. Measured medians are in the block above
and in `budget.tsv`; all twelve latency rows pass their 1.5x bounds. The
callback path is the expensive one by design — 284.5 ns of overhead is the
generation check plus the trampoline — while buffer and handle crossings cost
about one extra indirect call (~57–60 ns).

**File and network end-to-end throughput (2026-12-07).** The ignored
`budget_throughput` suite exports `avm_fs_sink` and `avm_net_sink` from a real
provider `cdylib`, renders both buffer wrappers, and sends 64 KiB per call
(512 timed calls after 32 warm-up) into an open file and into a loopback
receiver that drains the exact byte count. Both report direct-symbol and
adapter MiB/s; measured 10929/11340 MiB/s for the file and 2882/2850 MiB/s for
loopback (direct/adapter), in `budget.tsv`. These are host numbers — the file
path's writeback and loopback's stack are not comparable across machines — so
`check` treats them as floors at half the baseline, unlike the latency
ceilings. That completes U30 item 1's measurement list.

`umbrella-budget selftest` (13 checks, green) feeds the parser a full probe
shape and, for scalar, buffer, handle and callback, a silent probe and a probe
missing one metric; each quiet case must raise naming the missing metric. A
probe that stops printing is therefore exit 1 from `check`, not a quietly
smaller measurement.

The budget is wired into the dispatch-only release job: it measures every phase
on the runner (so a broken probe fails on any host) and then compares against
the committed baseline, reporting a host mismatch as an `::warning` gap rather
than a pass. That job is unexecuted until its first dispatch.

**Not covered.** Cancellation churn exercises the supervised deadline path, not
a mid-generation in-process abort (the synchronous call model has no such
cancellation), and the budgets are a single-host tripwire, not a cross-platform
guarantee.

**Release gate (2026-12-07).** `scripts/umbrella-release-gate` requires, from
one run, the pinned census, 100% of required cases (per lane), exactly ten
mutation controls (the exact ten ids) all passing, zero failures and zero gaps,
a summary that agrees with the case events, and a zero exit. `--selftest`
proves the verifier can fail: the measured shape passes and eight perturbations
(a required gap, nine mutation controls, a duplicated mutation id, a required
failure, a summary gap, a census refusal, a non-zero run, a census missing its
total) each turn it red — 9/9 checks for the transcript half (16/16 with the
package perturbations below).
Measured `--selftest` green; the full `--all --strict` run is hours and is not
executed here. `.github/workflows/build-and-test.yml` gains a `release-gate`
job behind the `release_gate` dispatch input; it is unexecuted, so the first
dispatch is its measurement.

**The relocatable package (2026-12-08).** The gate's last open half was the
package it releases, and measuring it found a real defect. A moved prefix's
`doctor` found `lib/libavm_adapter_rt.rlib`, but the generated-wrapper build
could not use it: the rlib's only crate dependency was `libc` (for
`pthread_self`), so `rustc` looked for libc's metadata beside the rlib and
reported the adapter runtime itself as unfound (`E0463`). A prefix that ships
the documented rlib could therefore never build an adapter. `avm-adapter-rt`
now declares that one C symbol itself (`unsafe extern "C" { fn pthread_self()
-> *mut c_void; }`) and has no crate dependencies, which is the contract its
Cargo.toml already stated; `safestos/adapter-rt/Cargo.lock`, `umbrella`'s lock,
`fuzz`'s lock and the bridge's lock lose the edge.

`scripts/umbrella-release-gate --package` measures the package the gate
releases. It installs a real prefix with `scripts/install-umbrella`, moves it,
and then, with `AUSTRAL_BIN`, `UMBRELLA_ADAPTER_RT_RLIB`, `LD_LIBRARY_PATH` and
`LD_PRELOAD` removed, requires:

- `doctor` exits 0 with `ok: true` and names no staged path;
- the Demo module runs from a project copied outside the checkout, with its own
  `rscrate` provider beside it (`--cratedir rscrate`), and reports `done` with
  result `-1781872834555808882`;
- a usage error exits 2 with empty stdout, and a missing entry exits 1 with a
  typed `error` event;
- the run leaves no `umbrella-*` scratch entry in its private `TMPDIR`.

Measuring it exposed a second defect: a relative `--cratedir` never matched
`cargo metadata`'s absolute manifest path, so the run reported that cargo named
no package there. `with_defaults` now resolves the directory once, before the
build and the cache key that carries it. The default mode of the gate runs the
package check after the transcript checks; `--census-file`/`--run-file` replay
mode reports it as not covered, because it measures the filesystem. The
selftest grew seven perturbations for the package verifier (doctor failure,
wrong result, a leaked staged path, a usage error that exits 0, a missing entry
without an error event, a leftover scratch entry, plus the measured shape) and
now reports 16/16. Measured: `--package` `[pass]`; `cargo test --locked
--offline --lib` 226 passed; `--bin umbrella` 3 passed; `--test install_prefix`
3 and `--test cli` 13 passed; `scripts/check-lockfiles` 4/4 `[pass]`.
**Limit:** the package check needs built artifacts, so a replay-only run reports
it as uncovered; the fault half is two refusal paths, not the injected-crash
fixtures the robustness lane already runs, and the prefix still carries no
`avm-manifest` signature or `.avm` cell (U25/U26).

## U24 — the weekly lane's `pthread_self` UB and a stale ASan pin (2026-12-10)

The weekly lane had been red on every push since 2026-12-07 (ten runs), and its
step log needs admin rights, so the failure was reproduced from the current tree
instead: `python3 scripts/test-umbrella --lane nightly --strict --json` →
**3 pass, 2 fail**, on two independent causes.

**`MIRI_ADAPTER_RT` exited 1 on real UB, not a stale count.** Miri reported
`callbacks::thread_key` → `pthread_self` as *"calling a function with return
type u64 passing return place of type `*mut std::ffi::c_void`"*
(`safestos/adapter-rt/src/callbacks.rs:71`): the declaration chose a pointer
return because `pthread_t` is a pointer on Darwin and `unsigned long` on Linux,
and the comment asserted the two shared an ABI. They do not share a *guaranteed*
one, and Miri refuses the mismatch outright — the first test to open a callback
scope (`a_call_affine_scope_refuses_another_thread`) aborted the run at test 10
of 35. The declaration is now per family: `-> usize` on Linux/Android (where
`pthread_t` is `unsigned long`, word-sized on both 32- and 64-bit targets) and
`-> *mut c_void` everywhere else unix.

**`ASAN_UMBRELLA_LIB` failed on a stale pin**: it ran 226 tests against 223. The
four `#[test]` functions that landed after the 223 measurement — the run-cache
key's path-dependency and build-script-input tests, the relative `--cratedir`
resolution test and capstd's live-quota test — had not moved the pin, so the
case was red on bookkeeping rather than on a sanitizer finding.

Verified on this Linux/aarch64 host, same command: `--lane nightly --strict
--json` → **5 selected, 5 pass, 0 fail, 0 gap, exit 0** (cases 201 700.5 ms):
`MIRI_ADAPTER_RT` 39 passed (39.16 s interpreted), `MIRI_UMBRELLA_FUZZ_FRAMES`
3 passed, `ASAN_ADAPTER_RT` 39 passed, `ASAN_UMBRELLA_LIB` **226 passed**,
`ASAN_UMBRELLA_WORKER_IPC` 19 passed. The miri run alone was also checked
directly (`cargo +nightly miri test --locked --offline --manifest-path
safestos/adapter-rt/Cargo.toml` → exit 0, 35 + 2 + 2 test results), so the 39 is
the crate's four binaries, not one.

**Limit:** the fix is exercised on the host's nightly (2026-12-09 here); CI
installs that day's nightly, so a future Miri tightening is the weekly lane's to
report. The `worker_ipc` and `fuzz_frames` cases were not changed and are only
covered by the lane run above.

## The nightly gate's umbrella pin and the drift-control case bound (2026-12-10)

The `Nightly gate` run on `7ae7c3d` (run `48477893319`) failed two of its jobs,
and neither log is readable without admin rights, so both were reproduced from
the tree.

**`umbrella-fast-lanes`: a stale pinned count.** The annotation the workflow
publishes named it exactly: `SUITE_UMBRELLA_DRIVER ran 3 tests, pinned 2`. The
third `--bin umbrella` test is the relative `--cratedir` resolution the installed
adapter-runtime fix added (`umbrella/src/main.rs`), so the suite's behaviour was
right and only the pin was behind. Measured here: `python3
scripts/test-umbrella --case SUITE_UMBRELLA_DRIVER --strict` → **1 pass, 3
passed**. The pin is 3 (`scripts/test-umbrella` and the pinned-total table
above).

**`drift-controls`: the case bound had fallen below one gate run.** Thirteen
cases failed with `the gate run produced no summary line`, which is what an exit
124 looks like — `timeout` truncates the log before the gate's
`verify-invariants: …` summary — and the sweep's own line said so:
`[FAIL] Phase D: slot_layout.mm0 states its theory coverage` on a run that had
been terminated, not refused. Reproduced: the same case under the 900 s bound
was killed at 900 s (`gate: Terminated (exit 124)`), and under a raised bound the
same case **finished and held at 953 s** on a 2-core host, with the gate printing
`268 passed, 13 explained gap(s), 9 failed` for the drifted copy. The 900 s bound
came from a 222 s measurement on a 12-core host (2026-12-07); the gate has since
grown (the tier-0 merge added 321 lines to `scripts/verify-invariants` and more
corpus work), so the bound now sits below a healthy run. It is **2700 s** now,
set from the clocks the gate prints rather than from one total: run
`49073037852` (2026-12-13) measured ten CI gate runs at 1663–1745 s each, so
2700 s is 1.55x the slowest, and it stays above the 2400 s that replaced 900 s
on 2026-12-10 — the value the hosted runner measured as too tight, not as a hung
gate: run `49000688847` (2026-12-12) killed `pinned-export-gap` at 2400 s under
`-j 4`, where the four concurrent gate runs were the cost. A bound hit prints
the bound, the elapsed clock and the section the gate was inside, so the next
kill names itself
instead of reading as a gate with no summary. The workflow and `Makefile`
comments that quoted the earlier numbers were updated with them.

Two additions since then push that clock inside a run, because a case that dies
at the bound has to name *what* took the bound and not only that it died. Every
gate run now prints `[clock] <section>: start` on entering each of its 38
sections, the section's clock when it leaves, and the slowest five at exit; the
`TERM`/`INT` trap reports the section in flight, so `timeout`'s SIGTERM leaves a
`cut short: the gate ended inside this section` line naming the consumer (the
exit status a control sees is still `124`). The `[clock]` prefix is deliberately
outside `[pass]`/`[gap]`/`[FAIL]`, so no control's matcher, probe shape check or
`check-census` count reads it. And each case's model copy is now selective: a
scratch `mm0/` carries what the gate reads through `AUSTRALVM_MM0_DIR`, which is
top-level `*.mm0` only, while `mm0/statements/` (667 MB) and `mm0/metamath/`
(81 MB) stay behind — `scripts/mem-refines` names
`mm0/statements/rv64_memory.mm0` at the repository root, and nothing reads those
directories through the copy. Measured 2026-12-12: a copy is 2.8 MB and 160
files instead of 750 MB and 2295, so a 21-case sweep writes ~60 MB instead of
~15 GB, and two 120 s gate runs — one against the trimmed copy, one against a
full one — are identical over the first 167 non-`[clock]` lines. The copy's own
clock is recorded as `<case>/copy-seconds` beside `gate-seconds`, so I/O is not
read as gate work when a case is killed. Re-measured with both in place:
`phase-d-trust-split-gap` held at **1131 s** on this 2-core host (`302 passed,
21 explained gap(s), 13 failed`), `W2/W5/W6` alone taking 519 s, `Egison` 190 s,
`pkg` 172 s and `logos` 127 s — the sections a bound hit now names. The case
the runner actually killed, `pinned-export-gap`, is the same shape on the same
host: **1150 s** with `W2/W5/W6` 533 s, `Egison` 191 s, `pkg` 175 s and
`logos` 129 s, so the clock is not peculiar to one drift. That run's verdict is
this host's, not the runner's — its gate reported `303 passed, 21 explained
gap(s), 12 failed` on the missing why3 proof and BTI checks — so the clock is
what transfers, and the sections are what a bound is argued from.
`gate_run` also ranks those `[clock]` lines into
`runs/<id>/<case>/<NN>-sections.tsv` and prints the three largest on the case's
`gate:` line, because the CI artifact that carries a case's logs is uploaded
only for a red sweep — on a green one the step log is the only per-case record
of where the time went, and a bound can only be argued from those per-case
costs. The sweep's final summary rolls those files up: after the per-case log
listing it prints the five largest sections across every case, each with the
case that spent it (`slowest sections across the sweep (per gate run, largest
first):` and `  519s  <case>  <section>` rows), so a green run names its costly
cases in its own transcript rather than leaving them in run directories a green
run does not upload. The nightly workflow also copies that roll-up, the sweep's
verdict and its `timing:` line into `$GITHUB_STEP_SUMMARY`, because a green run
uploads no logs artifact and its step log answers 403 anonymously — the job
summary is the one surface a reader without a token can still see.

**Limit:** the nightly workflow is `schedule`/`workflow_dispatch` only, and no
token is available here, so the fix is verified locally (one case, 953 s, held)
and the next scheduled slot is what confirms the full sweep. The step (150 min)
and job (240 min) caps were sized from ~1000 s per case and four concurrent gate
runs (~67 min of waves), and that sizing did not survive the runner: run
`48598847243` (2026-12-10, the 14:37 slot) was killed at the 150 min step bound
with the sweep still running and **no case refused** — the run carries no
`make test-drift failed` annotation, only `timed out after 150 minutes`.
The measured step clocks say 150 min was enough for the sweep as it stood on
2026-12-07 and is not enough now:
run `47871210142` (green) spent 1 h 43 m 20 s in the step on 17
`w3-drift-controls` cases + 9 read-only controls + `obj-drift-control` (~47 min
of slack), while the 12-10 content (19 cases + 11 read-only +
`w5-resample-drift-control` + `obj-drift-control`) was still running when the
same bound killed it at 9013 s. The two red sweeps before it (`48477893319`,
`48329908063`: 76.3 and 74.6 min) aborted on the old 900 s case bound, so they
say nothing about sweep length. The w3 half alone is 69 min at `-j 4` on this
host (the 2026-12-09 row). The current requirement is therefore a measured lower
bound — more than 150 min, exact value unknown because no run has yet finished
this content. A 220 min step bound was tried on 2026-12-11 and cut as well: run
`48734993198` (the 02:17 slot, delivered 07:16Z) was killed at 13212 s with the
sweep still running, and its only annotation was `timed out after 220 minutes`
— no case was refused. The requirement is therefore above 220 min, so the caps
are now 310 min (step) and 360 min (job, the GitHub-hosted ceiling); the case
bound is 2700 s: 1.55x the slowest of run `49073037852`'s ten gate clocks
(1745 s) and above the 2400 s the 2026-12-12 runner showed too tight (described
above). A 310 min cut would have meant the sweep is longer than one
hosted job; it was never cut, but the two runs below showed the cap was never
the obstacle either, so the sweep is split instead (§ next-but-one paragraph).
The step now measures itself: each attempt appends one row to
`docs/data/w3/nightly-drift-clocks.tsv` (date, rev, run, attempt, outcome, wall
clock, note), and a failure or the step timeout uploads the w3 sweep's
per-case logs under `drift-logs/w3/runs/<id>/<case>/`, its `timings.tsv` and
that table as the `nightly-drift-<run id>` artifact, so the next kill is
measurable instead of leaving only a `timed out` annotation. The rows already in
the table are step clocks read from `/actions/runs/<id>/jobs`: 6200 s green on
2026-12-07, 4530/4476/4576 s cut by the old 900 s case bound, 9013 s cut by the
150 min bound and 13212 s cut by the 220 min bound — the last five are kills or
aborts, not sweep-length measurements. The 2026-12-11 kill predates the
artifact, so it carries no per-case logs. CI has
no push here, so a new row is still an owner commit — but reading it no longer
needs the artifact or a token. Since 2026-12-13 each job also emits its
baseline verdict, `timing:` line, per-case `gate:` clocks (prefixed `[case]`)
and section roll-up as `::notice` annotations, which
`/check-runs/<job id>/annotations` serves publicly for a green run;
`scripts/nightly-record --run <id> --write` turns them into the table's two rows
and refuses a duplicate. A run that predates the notices (run #9) exits 2 with
that reason, and the artifact remains the only place with the per-case logs.

The 310 min bound was exercised next and was **not** reached: run `48845272438`
(the 14:37 slot, delivered 18:15Z) ended `make test-drift` at 18194 s (303 min)
with the annotation `make test-drift failed (exit 2)`, no timeout. The red is a
control, not the sweep's clock — the w3 cases and the read-only controls ran,
and `w5-arch-gap-control` refused with `the gate did not state: W5: object
digest not comparable (recorded arch=aarch64, this host is riscv64)` on an
x86_64 runner. The control checks the gate's exit code before that line, and it
reported `did not state` rather than `exited N`, so that gate run was green
(0 failed) and the arch line was never *reached*: the branch before it — one of
`W5: CPS bytes not emitted`, `… object digest not re-deriv…`, `… code
fingerprint not re-derivable` — fired, i.e. the runner could not derive the
object digest the branch compares. Which of the three it was is written in the
unreadable artifact, not in the annotation. So the control was demanding a
branch its host cannot reach, and `scripts/w5-arch-gap-control` now states that
as `[gap]`/exit 2 instead; the parallel half of `make drift-controls` names each
control's verdict and maps that exit 2 to a gap only when the control says
`[gap]` itself, so the next refusal names the control instead of reaching the
annotation as `Error 123`. (A `1 failed` line did appear in some transcripts of
this content, but not in the control's own run, whose exit-0 requirement
passed; the next day's run shows it is the gate's own baseline red on the
hosted runner — the transcripts repeat `1 failed` around `baseline: running the
unperturbed gate to record this host's failures` — which is a different red from
the control's, and still unattributed in detail here.) Because Make
aborted at the read-only layer,
`w5-resample-drift-control` and `obj-drift-control` never started, so 303 min is
a lower bound on the parallel half alone and 310 min is below what this content
needs; the next bound decision needs a run that reaches those two serial
controls. The artifact exists (`nightly-drift-48845272438-1`, 274 KB) but the
artifact API returns 401 without a token, so its per-case logs, `timings.tsv`
and this table's CI-written row are still unread here.

The 2026-12-12 02:17 slot (delivered 07:12Z, run `48945714629`, head
`5ea985454`) answered with a different red at the same layer. `make test-drift`
ended at 13373 s (223 min), and the annotation named one control —
`egison-conformance-drift-control: FAIL: the scratch copy of the oracle does not
accept its own tree` — because the copy held four symlinked entries and one
copied script while `scripts/egison-conformance` had begun running
`scripts/mathed-replay`, which reads `safestos/`, `stdlib/` and `./austral` from
the oracle's ROOT: the pristine run died at `can't open file
…/scripts/mathed-replay` before it could testify about any drift. The control
now takes the tree whole — every top-level entry symlinked, `scripts/` copied —
which is what this host was checked with: the pristine copy reaches its 60 `ok`
lines and its goldens, and stops only on `can't resolve symbol
Austral.Pervasive::print`, this host's Dec 7 `austral` against `8ba77f0b1`
(Dec 8, "let a JIT module print"). Two measurements come out of that run. The
read-only layer is comparable across hosts and moves by more than 25%: 13373 s
here against 18194 s the day before, while doing strictly more work (the egison
replay did not exist in the earlier head), so a fixed cap is measuring the host
as much as the sweep. And the layer's own refusal is not systematic:
`w5-arch-gap-control` held, which it can only do when the gate reaches and
prints the arch line, so this runner *did* derive the object digest that the
2026-12-11 runner could not. The W5 object capture therefore varies with the
host, and the `[gap]`/exit 2 the control states is the right verdict on the
hosts that cannot derive it. At that point both serial controls were still
ahead — the sweep stopped at the read-only layer whenever a control there was
red, so no run had measured `w5-resample-drift-control` or `obj-drift-control`
— and 310 min remained untested as a bound rather than proven too small. Run
`49000688847` (2026-12-12) closed the gap from the other side: its parallel
half died red in `pinned-export-gap` at the 2400 s case bound, so the read-only
controls (the arch-gap control among them) never ran at all, while the serial
half ran all three tree-moving controls for the first time and finished green in
3807 s, 2.4x inside its 150 min bound. The parallel half now runs the read-only
controls *before* the w3 cases and keeps both statuses, so a red case can no
longer hide them, and the case bound was raised to 3600 s with a printed clock
and the section the gate was inside when it fires.

Run `49073037852` (2026-12-13) is the first sweep at the 3600 s bound (lowered
to 2700 s after its clocks were read), and the first whose per-case gate clocks
could be read without a token: the job logs
answer 403 and the artifact 401, but the check-run annotation is public and
carries the workflow's `---- tail ----` block, whose `gate: … (exit 1, <N>s;
slowest …)` lines give a run's wall clock and its three costliest sections. Its
serial half was green in **2807 s**, 1000 s faster than run `49000688847`'s
3807 s and 3.2x inside the 150 min cap. The parallel half ended **red at 14751 s**
(246 min), 64 min inside the 310 min cap — so the bound was not the obstacle.
Two controls failed: `w3-emitter-drift-control` and
`l11a-ordering-drift-control`, which printed `control: the gate failed on the
unmutated copy (exit 1)`. That second line is the finding, and the annotation is
enough to name it: a drifted run's `diff -u` inside the emitter control lists
three §W3 failures the cell feeds (`every §W3 emitter cell names a real command`,
the approved-row emitter and the in-gate retired-emitter control) **plus** three
it does not — `PC11: the NPU branch's inspectable stages are checked and its
opaque cut is named`, `PC11: the NPU inventory's controls refuse`, and `W9.3:
the projection's citations still match their artifacts` — so the gate was
already red before the perturbation. The check-run annotation for the same-rev
`verify-invariants` job (150866981875) names the cause:
`[FAIL] PC11: cited artifact lib/npu_dma_gate.ml has sha256 cef0a5355634…, the
artifact pins d73504fe23d3…`. `mm0/proof_chain/npu_operator.mm0` still pinned
the digest `e0bd16627` changed, so `scripts/npu-profile check` exits 1; the gate
counts its two `PC11` checks as failed (the sub-log's own `[FAIL] PC11: cited
artifact …` line is echoed, not counted) and the all-`mm0` citation sweep fails
the W9.3 projection check on the same file. All three are the tree's, not the
runner's: the pin is checked with `sha256sum` against a committed file, and no
missing toolchain produces it. `0fd44ab02` re-pins the digest; the re-run
recorded at `docs/data/gate/2026-12-13-ocaml-shell-green.log` (`325 passed, 11
explained gap(s), 0 failed`) is the green measurement, with the red row's three
failures reading `[pass]`. The `4 failed` in the tail's `gate:`
lines is therefore not a four-check baseline: the same-rev CI job counts three,
and those lines are case runs (the three tree failures plus that case's own
drift, where it adds one), while the emitter case's `6 failed` is the same three
plus its own three. The annotation's fourth `[FAIL]` line is the NPU script's
own `cited artifact …` line — echoed by the gate, not a gate check. The ten lines
do answer the section question: every one took **1663–1745 s**, of which `W2/W5/W6`
spent **709–725 s** (~42%), `pkg` **310–344 s** (~19%) and `Egison`
**166–192 s** (~10%). At ~1700 s a case the 2700 s bound is 1.55x the measured
cost rather than near it, and the gap between runs is small (82 s wall, 16 s in
`W2/W5/W6`), so the lowering is argued from a stable per-case cost.

The sweep also stops at a red baseline now: `scripts/w3-drift-controls` runs the
unperturbed gate once before the cases (`W3_DRIFT_BASELINE`, default 1) and
aborts with `[FAIL] baseline: the gate is red before any drift` plus the gate's
`[FAIL]` lines, so a recurrence of this shape reads as one verdict in ~30 min
instead of two control failures after 4 h. The stale pin itself is now one named
line: the new `Citations: every pinned digest under mm0/ matches the file it
names` check scans every `-- cites:` line under `mm0/` (and `AUSTRALVM_CLIF`
when set) and prints `mm0/proof_chain/npu_operator.mm0(cites
lib/npu_dma_gate.ml)`, rather than surfacing only through the §W9.3 projection
check's name. `clif-citations` measures its failure.

The nightly therefore runs the sweep as two jobs, not one longer one.
`drift-controls` is the parallel half (`make test-drift-parallel`: the L14.2
model, the w3 cases and the read-only controls) under the measured 310 min step
cap, and `drift-serial` is the three tree-moving controls that
`make test-drift-serial` runs — `w5-resample-drift-control`,
`obj-drift-control` and `subst-obligation-drift-control` — under 150 min, which
its first row now measures: 3807 s green (run `49000688847`). It now opens with
the same `scripts/gate-baseline` guard as the parallel half, so a red tree stops
all three at one named verdict; the 3807 s row predates that gate run, so the
first measurement with it adds one unperturbed gate (~28 min, still well inside
the cap).
They share no `needs`, so they run concurrently and neither can starve the other; the read-only half's
twice-measured reds (18194 s and 13373 s) are what a single job made the serial
half pay for. Each job builds its own bridge (~20 min) and writes its own row to
`docs/data/w3/nightly-drift-clocks.tsv`, whose note now starts `parallel half:`
or `serial half:` — two rows per run, and the two-row shape is what the table's
`note` column is for. Each job also publishes those clocks as public notices, so
`scripts/nightly-record --run <id> --write` can append the same two rows from a
checkout with no token, then `git diff`/commit them. `make test-drift` still
runs both halves, in order, for a local sweep.

## U25 — relocatable cell helpers in the prefix (2026-12-15)

The relocatable prefix staged `bin/umbrella`, `bin/austral` and the two native
libraries, but left the optional cell toolchain (`cps_worker` from `plan_lfi.md`
L7 and `cps2cell` from `PLAN_avm_pkg.md`) behind in the checkout. The installer
now stages both helpers under `<prefix>/bin` when they exist (bridge release
dir, bridge debug dir, or checkout root, or `--cps-worker`/`--cps2cell`; an
explicitly named missing path exits 3, an absent auto-discovered one is simply
skipped because both are optional). `doctor` now also checks the front-end's
own directory for `cps2cell`, so in a prefix it finds `<prefix>/bin/cps2cell`
the same way it already found `<prefix>/bin/cps_worker` there.

Measured: `bash -n scripts/install-umbrella`; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --test install_prefix` → 3 passed (the
moved-prefix test stages both helpers and asserts `doctor` reports
`<moved>/bin/cps_worker` and `<moved>/bin/cps2cell` after the move);
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib
doctor::` → 12 passed. **Limit:** the prefix still carries no `avm-manifest`
signature or `.avm` cell; that remains open in U25.

## U25/U30 — cell helpers in the release-gate package check (2026-12-15)

The package verifier now measures the helpers staged in the previous entry:
`scripts/umbrella-release-gate --package` finds `cps_worker`/`cps2cell` when
built, passes them to `scripts/install-umbrella`, and `verify_package` requires
the moved prefix's `doctor` JSON to report each staged helper at its
`<moved>/bin/<name>` path. The selftest gained the positive (both helpers
reported) and negative (a staged helper missing from doctor) checks and now
reports 18/18.

Measured: `python3 scripts/umbrella-release-gate --selftest` → 18 checks, all
hold; `python3 scripts/umbrella-release-gate --package` → `[pass]` (moved-prefix
Demo result `-1781872834555808882`). **Limit:** the helpers remain optional, so
a build without them passes through the helper assertions unexercised; the
prefix still carries no `avm-manifest` signature or `.avm` cell.

## U25 — cap-std in the default umbrella feature set (2026-12-15)

`umbrella/Cargo.toml`'s `full-bridge` feature now enables
`austral_cranelift_bridge/capstd`, so the default umbrella binary compiles the
real cap-std-backed capability module; `--no-default-features` builds (fuzz
targets) still leave it out. `umbrella/Cargo.lock` gained the bridge's cap-std
dependency graph offline (96 added lines).

Measured: `cargo check --locked --offline --manifest-path umbrella/Cargo.toml`
→ exit 0 (9m44s, host aarch64); `bash scripts/check-lockfiles` → 4/4 `[pass]`;
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --test
install_prefix` → 3 passed (4m18s, rebuilt with the new default);
`python3 scripts/umbrella-release-gate --package` → `[pass]`. **Limit:** the
full default umbrella suite was not re-run, and the bridge's `SUITE_CAPSTD`
still passes its explicit `--features test-stubs,capstd` selection.

## U25 — relocatable `--cratedir` default (2026-12-15)

`umbrella/src/layout.rs::crate_dir` resolves the default provider crate without
`--cratedir` from the project document's sibling `rscrate`, then
`<prefix>/share/umbrella/rscrate`, then the checkout's `modules/rscrate`;
`with_defaults` passes the project directory. `scripts/umbrella-release-gate
--package` dropped `--cratedir rscrate` from its moved-prefix Demo and
missing-entry runs, so the package check now exercises that default.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--lib layout::` → 10 passed (four new resolver cases); `cargo build --locked
--offline --manifest-path umbrella/Cargo.toml --bin umbrella` → exit 0;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** at this landing no prefix shipped a
`share/umbrella/rscrate` (closed by the next entry); the prefix still carries
no `avm-manifest` signature or `.avm` cell.

## U25 — provider crate staged in the prefix (2026-12-15)

`scripts/install-umbrella` now stages `umbrella/modules/rscrate` (or
`--rscrate DIR`, excluding `target/`) under `<prefix>/share/umbrella/rscrate`,
so the default `layout::crate_dir` fallback exists in a moved prefix. An
explicitly named crate without `Cargo.toml` exits 3; an absent auto-discovered
one is skipped. The release-gate package check no longer copies `rscrate`
beside the project: it requires the moved prefix's
`share/umbrella/rscrate/Cargo.toml`, runs Demo with only that copy, and its
selftest gained the missing-crate refusal and now reports 19/19.

Measured: `bash -n scripts/install-umbrella`; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --test install_prefix` → 3 passed (the
moved-prefix test asserts the staged provider crate and that `target/` is not
copied); `python3 scripts/umbrella-release-gate --selftest` → 19/19;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** at this landing the prefix carried no
signed `.avm` cell (closed by the next entry); the bundle manifest itself is
still unsigned.

## U25 — staged `.avm` cells in the prefix (2026-12-15)

`scripts/install-umbrella --cell FILE` (repeatable) checks the `AVMC` magic and
stages each cell at `<prefix>/share/umbrella/cells/<basename>`; a missing or
non-`AVMC` cell exits 3. `doctor` reports a `cells` check by reading only each
staged cell's `AVMC` header (magic and version 2/3) without mapping or
executing it, and a bad cell decides the status. The release-gate package
check builds a real signed cell with the checkout's `avm-pkg`/`austral`/
`cps2cell` when `avm-pkg` is built, stages it, and requires the moved prefix's
`doctor` to report it; the selftest gained the positive and missing-cell cases
and now reports 21/21.

Measured: `bash -n scripts/install-umbrella`; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --test install_prefix` → 4 passed;
`--lib -- doctor::` → 13 passed; `python3 scripts/umbrella-release-gate
--selftest` → 21/21; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** `doctor` checks cell
shape, not the ML-DSA-65 signature; the signed bundle manifest itself is still
not produced by umbrella.

## U25 — PKG02 on-disk ABI refusal in the package check (2026-12-15)

`scripts/umbrella-release-gate --package` now builds a second prefix whose
adapter runtime rlib is a same-length byte rewrite of the real one with
`au_scalar_abi_v1` → `au_scalar_abi_v9`, and requires `doctor` to exit non-zero
with `ok: false` and the `abi-on-disk` check naming `exports scalar ABI 9`.
The selftest gained the exit-0 and unnamed-mismatch refusals and now reports
23/23.

Measured: `python3 scripts/umbrella-release-gate --selftest` → 23/23;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`, wrong-ABI prefix refused). **Limit:** the control
covers the adapter runtime's on-disk marker; the signed bundle manifest itself
is still not produced by umbrella.

## U25/D24 — signed bundle claim envelope via `avm-manifest` (2026-12-15)

umbrella now depends on the in-tree `avm-manifest` crate (the one ML-DSA-65
signing layer) and `--emit-bundle-manifest <json>` accepts `--claim-out <file>
--claim-seed <hex32> --claim-epoch <n> [--claim-issued-unix <n>]`. After
writing the canonical `umbrella-bundle/2` bytes, umbrella signs those exact
bytes with `avm_manifest::claim::sign_claim` into a D24 ML-DSA-65 envelope and
prints the verifying key; missing or partial claim flags, or claim flags
without `--emit-bundle-manifest`, are usage errors (exit 2).
`umbrella/Cargo.lock` and `fuzz/Cargo.lock` gained the offline ML-DSA-65/blake3
graph.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--lib -- cli:: trust::` → 36 passed; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --test entry --
the_emitted_bundle_manifest_signs_into_a_d24_claim` → 1 passed (a full CLI run
signs the emitted payload and verifies it against the seed's key); `--test cli`
→ 13 passed; `bash scripts/check-lockfiles` → 4/4 `[pass]`; `python3
scripts/umbrella-release-gate --selftest` → 23/23. **Limit:** the envelope is
verified in the Rust test with `verify_claim`, not by invoking the `avm-pkg
claim verify` CLI; the `.avm` cell is still staged as a separate tool-built
artifact, not built by umbrella.

## U25/D24 — cross-tool claim verification in the package check (2026-12-15)

`scripts/umbrella-release-gate --package` now runs the moved prefix a second
time from a generated project document: the Demo run leaves its provider pinned
in a cache directory, so the project pins that provider's sha256 and traced
exports (with the staged rscrate `Cargo.lock` digest) and only authorizes load.
The run must emit the bundle manifest and sign it into a D24 claim with
`--emit-bundle-manifest`/`--claim-*`. When the checkout's `avm-pkg` is built,
the gate calls `avm-pkg claim sign` on the same manifest for the seed's
verifying key, then `avm-pkg claim verify --claim … --trust … --now … --epoch 3
--max-age 60 --payload-out …`, and requires exit 0, a `verified` report and the
extracted payload bytes equal to the emitted manifest; an absent `avm-pkg`
leaves that half unmeasured, like the cell build.

Measured: `python3 scripts/umbrella-release-gate --selftest` → **28/28**;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`, umbrella claim accepted by `avm-pkg claim verify`); a
wrapper `AVM_PKG_BIN` that exits 3 on `claim verify` made the package check exit
1 with `the avm-pkg claim verify CLI refused the umbrella claim (exit 3)`, so
the new check is live. **Limit:** the `.avm` cell is still staged as a separate
tool-built artifact, not built by umbrella.

## U25 — PKG03 normalized bundle identity (2026-12-16)

The bundle manifest recorded each source with its caller-supplied path, so
naming the same project by an absolute path in another root changed the claim
identity. `trust::source_identity` now records a source inside the project
document's directory relative to that directory with `/` separators (resolving
`.`/`..` and symlinks when the paths exist); a source outside the project keeps
its lexically normalized path. The release-gate package check copies the claim
project into a second root, names the project and source absolutely from
another working directory, and requires the emitted bundle bytes to equal the
first run's; the selftest gained the failed second run and differing-identity
cases and now reports **30/30**.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--lib -- trust::` → **13 passed**; `--test entry --
the_bundle_identity_is_normalized_across_project_roots` → **1 passed**;
`python3 scripts/umbrella-release-gate --selftest` → **30/30**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the normalization covers sources inside the
project tree; a source outside it is outside the scope the manifest claims and
keeps its absolute path. The `.avm` cell is still staged as a separate
tool-built artifact, not built by umbrella.

## U23 — generation identity names provider and adapter digests (2026-12-16)

The worker's `generation` reply named only the entry and the bridge's CPS
digest, so the provider and adapter cdylibs a generation binds were outside the
identity. `umbrella/src/worker.rs` now has `cps_fingerprint` (the one bridge
digest helper both sides call), `generation_identity(entry, cps, provider,
adapters)` (format `entry=… cps=… provider=<sha256|none>
adapters=<sha1,sha2|none>`) and `invoke_if_request`. `PinnedImage` records the
sha256 of the bytes it opened, so the worker's provider digest is the mapped
descriptor's; adapter digests come from `trust::sha256_file` after `dlopen`.
The worker reports the full identity on `generation`, and a new `invoke-if
<identity>` request executes only when the requested string equals the loaded
one; a mismatch is refused before `execute`, so the entered-generation marker
stays absent. The driver's `run_supervised` builds the admitted identity
(provider digest is `artifact_identity.sha256`; adapter digest is the built
crate's), prints `umbrella: worker generation identity …`, and sends `invoke-if`
instead of `invoke`.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--lib -- worker::` → **16 passed** (the formatter/none unit test included);
`--no-default-features --lib` → **235 passed**; `--test worker_ipc` → **20
passed** (`the_worker_reports_the_generation_identity_it_loaded` now expects
`provider=none adapters=none`; the new
`the_generation_identity_names_adapter_digests_and_invoke_if_refuses_a_mismatch`
requires the adapter digest in the reply, the wrong-identity request to be
refused with the entered marker seen once over the whole run, and the admitted
identity to return 7); `--test supervised` → **25 passed** (the adapter case
asserts the identity line's adapters field is not `none`; the project case
asserts it names the provider file's sha256). `scripts/test-umbrella` pins moved
`SUITE_UMBRELLA_WORKER_IPC` and `ASAN_UMBRELLA_WORKER_IPC` 19 → 20 and
`ASAN_UMBRELLA_LIB` 226 → 235 (the measured total; the lib pin had been 8
behind the tree). **Limit:** the provider digest comes from the held
descriptor, but the adapter digest is read from the path after `dlopen`, so a
swap in that window is not detected; multi-module bundles and `revoke_all` stay
open in the plan.

## U16 — cross-thread callback refusal under both error policies (2026-12-16)

`API06` left cross-thread error behavior under `ErrorPolicy` variations
unmeasured. `safestos/adapter-rt/src/callbacks.rs` now has two tests for it.
`a_wrong_thread_refusal_never_retires_a_token_under_either_error_policy` opens a
`CallerThread` scope under `StatusWord` and again under `RetireOnPanic`, invokes
the token from another thread, and requires `WrongThread`, zero calls, one live
callback and a successful owner-thread call each time: a structural refusal is
not a callback error and must not retire the token.
`a_cross_thread_panic_is_caught_and_the_error_policy_decides_the_token` opens
an `AnyThread` scope under both policies and runs a panicking callback on another thread: both runs require
`Panicked` and `active() == 0`; `RetireOnPanic` then requires zero live
callbacks, `Retired` on the owner thread and no second jump, while `StatusWord`
keeps the callback live and the owner's next call fails with `Panicked` again.

Measured: `cargo test --locked --offline --manifest-path
safestos/adapter-rt/Cargo.toml` → **37 unit passed + 2 fuzz_status + 2
fuzz_handle_words = 41 passed**, exit 0 (host aarch64). `scripts/test-umbrella`
pins `MIRI_ADAPTER_RT` and `ASAN_ADAPTER_RT` 39 → 41 (and its comment's unit
count 35 → 37). **Limit:** the Miri/ASan runs were not re-run here; only the
plain debug test binary was measured, so the sanitizer pins are updated counts
for the suite, not new sanitizer evidence. Module-facing callbacks still have no
compiler pragma emission (`callback` / `subscribe` descriptor lines).

## U23 — module-facing `revoke_all` (2026-12-16)

The plan still listed `revoke_all` as having no module-facing verb, so the
whole-set revocation could only be reached by unload and hot-swap. The bridge
now exports `rs_cap_revoke_all()` (registered in `RS_FFI_SYMBOLS`, so the
manifest gate checks the grant by name) and it calls
`InstanceCaps::revoke_all()`.

`umbrella/tests/supervised.rs` adds
`a_supervised_project_run_refuses_a_revoked_capability_set`. The first worker
run writes `note.txt`, calls `rs_cap_revoke_all()`, and writes again through
the same handle: `RESULT -8` (`CAP_ERR_REVOKED`) and the first write's bytes
stay on disk. The second run writes once, revokes the set, then calls
`rs_cap_dir_open()`: the open is refused with `RESULT -5`
(`CAP_ERR_REFUSED`, the code `rs_cap_dir_open` uses for every open error)
instead of returning a handle. The control runs the same two writes without the
revoke and returns `RESULT 8`.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--test supervised` → **26 passed**, exit 0 (host aarch64). `scripts/test-umbrella`
pin `SUITE_UMBRELLA_SUPERVISED` moved 25 → 26. **Limit:** the fresh-open
refusal reports `-5`, not `-8`; only the same-handle write carries
`CAP_ERR_REVOKED`. Multi-module bundles stay open in the plan.

## U23 — multi-module bundles in one supervised generation (2026-12-16)

The plan still listed a multi-module bundle as refused by the supervised
worker. That refusal keyed on the front-end emitting one CPS artifact per
dependency prefix, but U17's `--emit-cps-bundle` lowers every source module
into one CPS artifact, so the worker receives one bundle and
`compile_entry_i64` compiles all of its functions into the one generation.
The dead refusal in `umbrella/src/main.rs` is removed.

`umbrella/tests/supervised.rs` adds
`a_supervised_run_executes_a_multi_module_bundle_in_one_worker_generation`: a
fake front end writes a two-function CPS bundle where `compute` tail-calls
`helper`, and the driver is given `Consumer.aum` (which imports `Producer`)
before `Producer.aum` so the dependency sort has to order the pair. The
supervised run returns `RESULT 42` and prints the supervised-worker line with
no in-process `compiled, executing` marker.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--test supervised` → **27 passed**, exit 0 (host aarch64). `scripts/test-umbrella`
pin `SUITE_UMBRELLA_SUPERVISED` moved 26 → 27. **Limit:** the fixture uses a
hand-built bundle (the real compiler's bundle is covered by U17); the worker
still compiles one generation per process, so a new run recompiles the cached
bundle. mTLS client auth stays open.

## U25 — staged `.avm` cell signature verified by `doctor` (2026-12-16)

`doctor`'s `cells` check read only the `AVMC` magic and version, so a cell
changed after signing still read as present. `avm-manifest` now exports the
shared raw ML-DSA-65 primitives `sign_raw_ml_dsa65` / `verify_raw_ml_dsa65`,
and `scripts/install-umbrella --cell-signer HEX` (repeatable) validates a
hex-encoded 1952-byte ML-DSA-65 verifying key and stages it at
`<prefix>/share/umbrella/trust/<first-16-hex>.pub`; a malformed key exits 2
before anything is written.

When a signer key is staged, `doctor` splits each v2/v3 cell's 3309-byte
trailer and requires the signature to verify under at least one staged key; a
tampered cell makes the required `cells` check fail with `signature does not
verify under any staged signer`. With no signer key staged, the shape check is
reported as a non-required gap (`signature not checked: no signer key staged
under ...`), never as a verified cell.

The release-gate package check takes the verifying key `avm-pkg build` reports,
passes it as `--cell-signer`, requires the moved prefix's `doctor` to report
`signature verified`, and builds a second prefix whose staged cell is edited
after signing and requires `doctor` to exit non-zero naming the signature
refusal. The selftest gained the unverified-cell, accepted-tamper and
unnamed-refusal cases and now reports **33/33**.

Measured: `cargo test --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-manifest a_raw_ml_dsa65_signature` → 1 passed;
`cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
doctor::` → **13 passed**; `--test install_prefix` → **6 passed** (moved prefix,
staged signer verifies a real cell, tampered cell refused, malformed signer
refused); `python3 scripts/umbrella-release-gate --selftest` → **33/33**;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** trust is a staged key file under the
prefix, not a path-anchored trust store, and the `.avm` cell is still built by
`avm-pkg`, not by umbrella.

## U23 — mTLS client authentication (2026-12-16)

The bridge's TLS client config was built with `with_no_client_auth()`, so a
worker dial could not present a client certificate when a peer demanded one.
`netstd_mod` now defines `ClientIdentity` (a certificate chain plus PKCS#8 key,
PEM or single DER, parsed at policy construction) and
`NetPolicy::with_client_identity`. The client config uses
`with_client_auth_cert` when an identity is given; an identity without a trust
anchor is refused, never sent to an unverified server.

The project document's `capabilities.network` accepts paired `client_cert` and
`client_key` paths (relative to the document); one without the other, an empty
path, or a client identity without `ca` is refused by field. The manifest's
`[grants]` accepts `net_cert` and `net_key` (relative to the module directory);
a swap that changes the client identity is refused like a trust-anchor change.

`umbrella/tests/supervised.rs` adds
`a_supervised_project_run_presents_a_client_certificate_when_the_peer_demands_it`:
a server whose rustls config requires a client certificate from the document's
CA accepts a TLS dial from the supervised worker, reads `PING` and replies
`PONG` (`RESULT 4`). The control removes only the identity pair from the same
document and dials the same demanding peer: the TLS 1.3 client finishes its own
flight before the server's alert arrives, so the missing identity surfaces on
the first read as an error or EOF (never `RESULT 4`) and the peer's own read
fails.

Measured: `cargo test --locked --offline --manifest-path umbrella/Cargo.toml
--test supervised` → **28 passed**, exit 0 (host aarch64); `--lib -- project::`
→ **24 passed**; `cargo test --locked --offline --manifest-path
safestos/cranelift/Cargo.toml --lib -- netstd_mod::tests::a_client_identity` →
1 passed and `-- a_swap_may_narrow_but_not_widen_network_grants` → 1 passed.
`scripts/test-umbrella` pin `SUITE_UMBRELLA_SUPERVISED` 27 → 28. **Limit:** a
missing client identity in TLS 1.3 is observed at the first application read
(EOF/IO error), not as `CAP_ERR_TLS` at dial time; the manifest path is
measured by the policy parse/swap unit tests, not by a separate live
manifest-run fixture.

## U25 — umbrella builds and signs the .avm cell (2026-12-16)

Umbrella used to emit only the D24 claim payload and leave `.avm` cell
construction to another tool. The shared cell layout moved from
`avm-exec` to `avm-manifest` (`safestos/pkg/avm-manifest/src/cell_builder.rs`).
`avm-exec` re-exports it, so existing callers and tests keep the
`avm_exec::cell_builder` path. The layout now sits with the ML-DSA-65
signature layer umbrella already uses.

Umbrella accepts `--emit-cell <file>` with `--cell-seed <hex32>`,
`--cell-drv <hex32>`, optional `--cell-caps <json>` and optional
`--cps2cell <bin>`. It requires an admitted project run. It writes the bundle
CPS to a private work directory, runs `cps2cell --allow-all` to capture the
AVCE container, and calls the shared `build_cell` to lay out and sign a
version-3 cell. `--allow-all` is a new explicit flag on `cps2cell`: the helper
only emits code bytes and never executes a module, so execution grants stay
with the host. The success line names the cell size, function/import/reloc
counts, derivation hash and ML-DSA-65 verifying key.

`umbrella/tests/entry.rs` adds
`umbrella_builds_and_signs_a_cell_from_the_admitted_bundle`. The test parses
the emitted cell with `CellView::parse`, checks the version, derivation hash,
capability table and `compute` symbol, requires the signature to verify under
the seed's key, requires a flipped trailer byte not to verify, and requires
`--emit-cell` without `--project` to exit 2. The release-gate package check
now has the moved prefix emit its cell from the real Demo run, copies that cell
into a second prefix, and requires the installed `doctor` to report
`signature verified`. Its selftest checks missing emission and an unverified
detail as red.

Measured (2026-12-16, host aarch64): `cargo test --locked --offline
--manifest-path safestos/pkg/Cargo.toml -p avm-manifest cell_builder` → 4
passed; `cargo check --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-exec` → exit 0; `cargo test --locked --offline
--manifest-path umbrella/Cargo.toml --lib -- cli::` → 25 passed; `--test entry`
→ 15 passed; `python3 scripts/umbrella-release-gate --selftest` → 35/35;
`python3 scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`, umbrella-built cell verified by the installed
doctor). Harness pin `SUITE_UMBRELLA_ENTRY` 12 → 15. **Limit:** umbrella needs
a project document and explicit seed and derivation hash; trust remains staged
key files; `avm-pkg build` still invokes `cps2cell` without `--allow-all`, so
its gated-call behavior is unchanged.

## U25 — path-anchored cell trust store (2026-12-16)

`doctor` trusted any hex `.pub` file under `<prefix>/share/umbrella/trust/`
for every staged cell. Trust is now anchored to a cell's path inside the
prefix. `scripts/install-umbrella` writes
`<prefix>/share/umbrella/trust/store` with one line per staged cell and
signer, `cells/<name>.avm <hex-key>`, stages no `.pub` file, refuses a
`--cell-signer` that has no `--cell` (exit 2), and refuses two `--cell`
arguments with the same basename.

`doctor` parses the store strictly: comments (`#`) and blank lines are
ignored, every other line must be exactly `<cells/NAME> <hex-key>` with one
path component under `cells/` and a 1952-byte ML-DSA-65 verifying key. The
store and every cell must be regular files (symbolic links are refused). A
staged cell with no entry for its own path fails with `has no trust-store entry
for cells/<name>`. A signature is verified only with the key(s) bound to that
cell's path, so a key trusted for one cell does not vouch for another; a loose
`.pub` file grants nothing, and no store keeps the shape check as a
non-required gap (`signature not checked: no path-anchored trust store at
...`). The refusal detail now names the path:
`signature does not verify under the trust-store signer for cells/<name>`.

`umbrella/tests/install_prefix.rs` adds three cases: a key bound to
`cells/signed.avm` does not verify an unlisted `cells/other.avm`; a loose
`.pub` file grants no trust; and `--cell-signer` without `--cell` exits 2. The
release-gate package check copies the umbrella-built cell into a prefix copy,
requires `doctor` to refuse it before its store entry exists, appends the entry
with the key umbrella printed, and requires the second `doctor` run to report
`signature verified`; two selftest cases cover the unrefused unbound cell and
a missing key binding, for **37/37**.

Measured (2026-12-16, host aarch64): `bash -n scripts/install-umbrella` exit
0; `python3 -m py_compile scripts/umbrella-release-gate` exit 0; `cargo test
--locked --offline --manifest-path umbrella/Cargo.toml --lib -- doctor::` →
**13 passed**; `--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**; `python3
scripts/umbrella-release-gate --package` → `[pass]` (Demo result
`-1781872834555808882`). **Limit:** the store is a plain text file in the
prefix, so an attacker who can write the prefix can still grant trust; the
anchor stops cross-path reuse and refuses symlinks, but it does not record
ownership or file modes.

## U25 — `avm-pkg build` capture grant (2026-12-16)

`avm-pkg build` spawned `cps2cell` without `--allow-all`, so capturing a cell
whose CPS calls a gated symbol failed even though `cps2cell` only emits code
bytes and never executes a module. `safestos/pkg/avm-cli/src/main.rs` now passes
`--allow-all` first, followed by the input and output paths; execution grants
stay with the host that loads the cell. The CLI test's fake `cps2cell` records
its arguments and handles the flag, and
`build_compiles_an_austral_source_through_plan_and_cps` requires `--allow-all`
to be the first argument.

Measured: `cargo test --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-cli build_compiles_an_austral_source_through_plan_and_cps`
→ 1 passed; the `build_` filter ran 15 passed and 1 failed, the failure being
the pre-existing host hermetic-root error (`/usr/bin/sh: cannot execute:
required file not found`).

## U25 — trust-store file mode and owner check (2026-12-16)

`doctor` now also refuses a path-anchored trust store on Unix that is
group- or world-writable (it names the mode) or owned by another uid than the
effective user. The installer writes the store mode 0644 explicitly, so a
permissive umask cannot produce a store that `doctor` then refuses.
`umbrella/src/doctor.rs` adds two cases to the staged-cell test: a 0666 store
is refused with `is group- or world-writable (mode 666)` and verifies again
after 0644 is restored, and the pure owner check names
`owned by uid 1234, not the effective user uid 5678`.

Measured (2026-12-16, host aarch64): `bash -n scripts/install-umbrella` exit
0; `cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
doctor::` → **13 passed**; `--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the owner
mismatch branch is unit-tested on the pure helper only (the host cannot chown
to another uid without root).

A later slice added the same checks for the trust directory. **Limit:** a
prefix whose parent directories (above `share/umbrella/trust`) are writable by
others is still not checked; `doctor` checks the trust directory and the store
file only.

## U25 — trust-directory mode, owner and symlink check (2026-12-16)

`doctor` now checks `<prefix>/share/umbrella/trust` before it reads the store.
On Unix it refuses a trust directory that is group- or world-writable (it
names the mode) or owned by another uid than the effective user, using the
same owner check as the store. A trust directory that is a symbolic link or
not a directory is refused, and the store is not read through it. The
installer now writes the trust directory mode 0755 explicitly, so a permissive
umask cannot produce a directory that `doctor` then refuses.

`umbrella/src/doctor.rs` adds two cases to the staged-cell test: a 0777 trust
directory is refused with `trust directory ... is group- or world-writable
(mode 777)` and verifies again after 0755 is restored; a symlinked trust
directory is refused with `is a symbolic link (symbolic links are refused)`,
and restoring the real directory verifies the cell again.

Measured (2026-12-16, host aarch64): `bash -n scripts/install-umbrella` exit
0; `cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
doctor::` → **13 passed**; `--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the trust
directory owner mismatch is unit-tested on the pure helper only (the host
cannot chown to another uid without root); parent directories above the trust
directory are still not checked.

## U25 — trust-path prefix directory check (2026-12-16)

`doctor` now checks every directory between `<prefix>` and the trust store:
`<prefix>`, `<prefix>/share`, `<prefix>/share/umbrella` and
`<prefix>/share/umbrella/trust`. Each must be a real directory (not a symbolic
link), owned by the effective user, and not group- or world-writable. The first
bad component refuses the check and the store is not read. The installer now
writes the three directories above the store mode 0755 too. The middle
directories are named `prefix directory ...` in the detail; the trust
directory keeps the existing `trust directory ...` wording.

`umbrella/src/doctor.rs` adds cases to the staged-cell test: a 0777
`share/umbrella` is refused with `prefix directory ... is group- or
world-writable (mode 777)` and verifies again after 0755; a symlinked
`share` is refused with `prefix directory ... is a symbolic link (symbolic
links are refused)` and verifies again after it is restored; the generic owner
helper names `prefix directory is owned by uid 1234, not the effective user
uid 5678`.

Measured (2026-12-16, host aarch64): `bash -n scripts/install-umbrella` exit
0; `cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
doctor::` → **13 passed**; `--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the owner
mismatch branch is unit-tested on the pure helper only (the host cannot chown
to another uid without root); directories above `<prefix>` (for example
`/tmp` or the parent of the prefix) are still not checked.

## U25 — cells directory and cell file check (2026-12-16)

`doctor` now checks the cells directory `<prefix>/share/umbrella/cells` before
listing it: a symbolic link or a non-directory is a refusal (`cells directory
... is a symbolic link` / `is not a directory`). On Unix a group- or
world-writable cells directory or staged cell file is refused (mode named),
and the same owner check applies to both (`cells directory is owned by uid ...`
/ `staged cell is owned by uid ...`). The installer writes `share`,
`share/umbrella` and `share/umbrella/cells` mode 0755 when it stages a cell.

`umbrella/src/doctor.rs` adds three cases to the staged-cell test: a 0777
cells directory, a 0666 cell file (each refused and then verified after 0755 /
0644 is restored), and a symlinked cells directory (refused and verified after
restoration). The generic owner helper is checked with `staged cell`.

Measured (2026-12-16, host aarch64): `bash -n scripts/install-umbrella` exit
0; `cargo test --locked --offline --manifest-path umbrella/Cargo.toml --lib --
doctor::` → **13 passed**; `--test install_prefix` → **9 passed**; `python3
scripts/umbrella-release-gate --selftest` → **37/37**. **Limit:** the owner
mismatch is unit-tested on the helper only (no root to chown); directories
above `<prefix>` are still not checked.

## U25 — installed doctor refuses a writable trust store (2026-12-17)

`scripts/umbrella-release-gate --package` now measures the trust store mode
check with the installed binary. It copies the moved prefix and makes
`<prefix>/share/umbrella/trust/store` mode 0666, then requires the installed
`doctor` to exit non-zero, report `ok: false` with a failing `cells` check, and
name `is group- or world-writable (mode 666)`. It then restores mode 0644 and
requires the same installed `doctor` to exit 0 and verify the staged cell
signature again. The selftest gained three cases (an accepted writable store, a
refusal that does not name the mode, and a restored store that still refuses)
and now reports **40/40**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **40/40**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the new control
changes the store mode only; a group- or world-writable trust directory or
cells directory is still measured in `doctor` unit tests only.

## U25 — installed doctor refuses writable trust and cells directories (2026-12-17)

The package check's mode controls now cover all three trust-path targets.
Copies of the moved prefix make the trust store 0666, the trust directory 0777
and the cells directory 0777. Each copy's installed `doctor` must exit
non-zero, report `ok: false` with a failing `cells` check, and name the
matching `trust store`, `trust directory` or `cells directory` with its mode
refusal (`is group- or world-writable (mode 666/777)`). Each copy's mode is
then restored (0644 / 0755 / 0755), and the installed `doctor` must exit 0 and
verify the staged cell signature again. The selftest gained four cases
(accepted trust directory, accepted cells directory, a cells-directory refusal
naming another path, and a staged-cell package with no mode controls) and now
reports **44/44**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **44/44**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches still depend on the pure helper unit tests, because the host cannot
chown to another uid.

## U25 — installed doctor refuses symlinked trust and cells directories (2026-12-17)

The package check now makes two prefix copies in which
`<prefix>/share/umbrella/trust` or `<prefix>/share/umbrella/cells` is a
symbolic link to the real directory beside it. The target directory still
holds a valid store and cell. Each copy's installed `doctor` must exit
non-zero, report `ok: false` with a failing `cells` check, and name the
matching `trust directory` or `cells directory` and `is a symbolic link
(symbolic links are refused)`. Then the real directory is put back, and the
installed `doctor` must exit 0 and verify the staged cell again. The selftest
gained four cases (accepted symlinked trust directory, a symlinked cells
directory refusal naming another path, a restored symlinked trust directory
that still refuses, and a staged-cell package with no symlink controls) and now
reports **48/48**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **48/48**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** symlinks above
`<prefix>` (for example a symlinked `<prefix>/share`) are still measured in
`doctor` unit tests only.

## U25 — installed doctor refuses symlinked prefix share directories (2026-12-17)

The package check's symlink controls now also cover `<prefix>/share` and
`<prefix>/share/umbrella`. Copies of the moved prefix make each one a symbolic
link to the real directory beside it. Each copy's installed `doctor` must exit
non-zero, report `ok: false` with a failing `cells` check, and name
`prefix directory` with that link path and `is a symbolic link (symbolic links
are refused)`. Then the real directory is put back, and the installed `doctor`
must exit 0 and verify the staged cell again. The selftest gained three cases
(accepted symlinked `share`, a symlinked `share` refusal that does not name the
symlink, and accepted symlinked `share/umbrella`) and now reports **51/51**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **51/51**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the prefix root
itself, a symbolic-link trust store file and a symbolic-link cell file are not
yet measured by the package check.

## U25 — installed doctor refuses symlinked trust store and cell files (2026-12-17)

The package check now makes two prefix copies in which
`<prefix>/share/umbrella/trust/store` or the staged cell file is a symbolic
link to the real file beside the prefix. The target file still holds a valid
store or cell. The store copy's installed `doctor` must exit non-zero, report
`ok: false` with a failing `cells` check, and name `trust store` and `is not a
regular file`. The cell copy's installed `doctor` must exit non-zero, report
`ok: false`, and name the cell file and `is not a regular staged cell file
(symbolic links are refused)`. Then the real file is put back, and the
installed `doctor` must exit 0 and verify the staged cell again. The selftest
gained four cases (accepted symlinked store file, a symlinked cell file that
names another file, a restored symlinked cell file that still refuses, and a
staged-cell package with no file controls) and now reports **55/55**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **55/55**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the prefix root
itself (a symlinked `<prefix>` path) is still measured in `doctor` unit tests
only.

## U25 — installed doctor refuses a symlinked prefix root (2026-12-17)

The package check now copies the moved prefix to a real directory and makes a
symbolic link to it beside it. It runs the real installed `doctor` with
`--austral <linked-prefix>/bin/austral`, so the prefix resolves through the
link. That run must exit non-zero, report `ok: false` with a failing `cells`
check, and name `prefix directory` with the linked root path and `is a
symbolic link (symbolic links are refused)`. The link is then removed, and the
installed `doctor` on the real prefix must exit 0 and verify the staged cell
again. The selftest gained four cases (accepted symlinked prefix root, a
refusal naming another root, a failed restore, and a staged-cell package
without its symlinked-root control) and now reports **59/59**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **59/59**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured on pure helper unit tests only, because the host
cannot chown to another uid.

## U25 — installed doctor refuses a writable staged cell file (2026-12-17)

The package check's mode controls now also cover the staged cell file. A copy
of the moved prefix makes the staged `.avm` cell mode 0666, and that copy's
installed `doctor` must exit non-zero, report `ok: false` with a failing
`cells` check, and name the cell file with `is group- or world-writable (mode
666)`. The copy is then restored to 0644, and the installed `doctor` must exit
0 and verify the staged cell again. The selftest pins the file name as well as
the mode wording, so a refusal naming another cell file is red. It gained three
cases (accepted writable cell file, wrong cell file name, and failed restore)
and now reports **62/62**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **62/62**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured on pure helper unit tests only, because the host
cannot chown to another uid.

## U25 — installed doctor refuses writable prefix directories (2026-12-17)

The package check's mode controls now also cover the prefix directory, the
`share` directory and the `share/umbrella` directory. A copy of the moved
prefix makes one of those directories mode 0777, and that copy's installed
`doctor` must exit non-zero, report `ok: false` with a failing `cells` check,
and name `prefix directory`, that directory's path with `is group- or
world-writable (mode 777)`. The copy is then restored to 0755, and the
installed `doctor` must exit 0 and verify the staged cell again. The selftest
pins the directory path as well as the mode wording, so a refusal naming
another path is red. `scripts/install-umbrella` now sets the prefix root mode
to 0755 explicitly, so the installed layout is deterministic. The selftest
gained nine cases (for each directory: accepted writable mode, a refusal
naming another path, and a failed restore) and now reports **71/71**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **71/71**; `python3 scripts/umbrella-release-gate --package` →
`[pass]` (Demo result `-1781872834555808882`). **Limit:** the non-directory
and owner-mismatch branches are still measured in `doctor` unit tests only.

## U25 — installed doctor refuses non-directory and non-regular trust paths (2026-12-17)

The package check now has six shape controls. In copies of the moved prefix,
the `share` directory, the `share/umbrella` directory, the trust directory
and the cells directory are each replaced by a regular file. The trust store
and the staged cell file are each replaced by a directory. Each copy's
installed `doctor` must exit non-zero, report `ok: false` with a failing
`cells` check, and name the replaced path with the shape refusal (`is not a
directory`, `is not a regular file`, or `is not a regular staged cell file
(symbolic links are refused)`). The real entry is then put back, and the
installed `doctor` must exit 0 and verify the staged cell again. The selftest
pins the replaced path as well as the wording, so a refusal naming another
path is red. `umbrella/src/doctor.rs` now checks the prefix, share, umbrella
and trust directories before it looks up the cells directory, so a bad
ancestor reports its own path instead of a generic cells-directory error. The
selftest gained nineteen cases (six accepted refusals, six wrong-path
refusals, six failed restores, and one missing shape-control list) and now
reports **90/90**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **90/90**; `cargo build --locked --offline --manifest-path
umbrella/Cargo.toml` exit 0; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only, and a non-directory
prefix root is not controlled because the installed binary cannot run from
inside a file.

## U25 — installed doctor reports absent bridge, front-end, adapter runtime and trust store (2026-12-17)

The package check now has four absence controls. In copies of the moved prefix
it removes the bridge, the front-end, the adapter runtime, or the trust store.
A missing bridge or front-end must make the installed `doctor` exit non-zero,
report `ok: false` with a failing required check, and name the missing piece.
The front-end control passes the missing path with `--austral`, because the
development binary falls back to the checkout front-end when its sibling is
absent. A missing adapter runtime or trust store must leave the installed
`doctor` exit 0: the adapter runtime check is reported `ok: false` but not
required, and the cells check must report `signature not checked: no
path-anchored trust store at <path>` with no `signature verified` claim. The
selftest pins the reported path as well as the wording, so a refusal naming
another path is red. Each piece is then restored, and the installed `doctor`
must exit 0 and verify the staged cell again. The selftest gained thirteen
cases and now reports **103/103**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **103/103**; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only.

## U25 — installed doctor reports absent cell helpers (2026-12-17)

The package check now also has absence controls for the optional cell helpers
when they are staged. In copies of the moved prefix it removes `bin/cps_worker`
or `bin/cps2cell` and runs the installed `doctor` with `PATH=/usr/bin:/bin` and
`AVM_CPS2CELL` unset, so no host copy can stand in. Each copy must exit 0,
report `ok: true`, and carry the helper check with `required: false`,
`ok: false`, and the full `not found (...)` hint naming how to build it or find
it. The helper is then restored, and the installed `doctor` must exit 0 and
verify the staged cell again. The selftest gained six cases (for each helper:
accepted absence, wrong wording, and failed restore) and now reports
**109/109**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **109/109**; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only.

## U25 — installed doctor refuses malformed trust-store entries (2026-12-17)

The package check now has four trust-store entry controls. In copies of the
moved prefix it rewrites the staged cell's store line in four ways: a malformed
line with one field, a path outside `cells/` (`other/<name>.avm`), a 32-byte key
(the first 64 hex characters), and a key with a non-hex character. Each copy's
installed `doctor` must exit non-zero, report `ok: false` with a failing `cells`
check, name the store path and line number, and carry the matching refusal
wording: "expects <cells/NAME> <hex-key>", "names ... not a cell path
cells/<name>.avm", "holds 32 bytes ... not a 1952-byte ML-DSA-65 verifying
key", or "holds a non-hex key". The original store text is then written back,
and the installed `doctor` must exit 0 and verify the staged cell again. The
selftest gained thirteen cases (one missing entry-control list, and for each
entry shape: accepted exit 0, wrong store path, and failed restore) and now
reports **122/122**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **122/122**; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only.

## U25 — installed doctor refuses malformed cell headers (2026-12-17)

The package check now has four staged-cell header controls. In copies of the
moved prefix it rewrites the staged cell to: a 3-byte short header, magic `XXXX`
with the rest unchanged, AVMC version 9 with the rest unchanged, or the valid
6-byte header plus 10 zero bytes (a truncated signature trailer). Each copy's
installed `doctor` must exit non-zero, report `ok: false` with a failing `cells`
check, name the cell path, and carry the matching refusal wording: "is too
short for an AVMC header", "has no AVMC magic", "names AVMC version 9 (known:
2, 3)", or "is too short for a v<version> ML-DSA-65 signature trailer". The
original cell bytes are then written back, and the installed `doctor` must exit
0 and verify the signature again. The selftest gained thirteen cases (one
missing header-control list, and for each shape: accepted exit 0, wrong cell
path, and failed restore) and now reports **135/135**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **135/135**; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only.

## U25 — installed doctor refuses trust-store path traversal (2026-12-17)

The package check now has two more trust-store entry controls. In copies of the
moved prefix it rewrites the staged cell's store line path to
`cells/../<name>.avm` and to `cells/sub/<name>.avm`. Each copy's installed
`doctor` must exit non-zero, report `ok: false` with a failing `cells` check,
name the store path and line number, and carry the matching refusal wording:
"names `cells/../<name>.avm`, not a cell path `cells/<name>.avm`" or "names
`cells/sub/<name>.avm`, not a cell path `cells/<name>.avm`". The original store
text is then written back, and the installed `doctor` must exit 0 and verify
the staged cell again. The selftest gained six cases (for each path: accepted
exit 0, wrong store path, and failed restore) and now reports **141/141**.

Measured (2026-12-17, host aarch64): `python3 -m py_compile
scripts/umbrella-release-gate` exit 0; `python3 scripts/umbrella-release-gate
--selftest` → **141/141**; `python3 scripts/umbrella-release-gate --package`
→ `[pass]` (Demo result `-1781872834555808882`). **Limit:** the owner-mismatch
branches are still measured in `doctor` unit tests only.

## U26 — host `cap-std` write, list and stat verbs for guest cells (2026-12-18)

The guest-cell capability table had one verb (`au_cap_read`). It now has the
three filesystem verbs the U26 row names:

- `au_cap_write(handle, name_ptr, name_len, data_ptr, data_len) -> i64`: the
  data may live in the mapped image (a string literal) or a host `--alloc`
  buffer; the host resolves the name through the capability set, so `write` and
  `create` stay separate rights and the quota is charged before the target is
  touched. A refusal is `-1`, never a zero-length success.
- `au_cap_list(handle, name_ptr, name_len, out_ptr, out_cap) -> i64`: writes
  the newline-separated, sorted listing to a host-allocated buffer and returns
  its byte length; a buffer too small for the whole listing is `-1` (refused,
  not truncated).
- `au_cap_stat(handle, name_ptr, name_len, out_ptr) -> i64`: writes `size` and
  `kind` as two little-endian `u64` words (1 file, 2 directory, 3 other) and
  returns 0; `.` or an empty name reports the handle's root directory, and a
  symlink is refused as an escape.

`InstanceCaps::stat` is the host half (`capstd_mod.rs`), needing `read` or
`list` on the handle. `cps_worker` grows `--cap-write`, `--cap-list`,
`--cap-stat` and `--cap-rights RIGHTS` (repeatable, paired in order with
`--cap-root`; the default stays `read,list`, so a root is not writable unless
the caller names `write`/`create`). Input names and data are range-checked
against the mapped image or a host allocation; output buffers must be host
allocations (the mapped image is read-only). `avm-pkg load` resolves
`au_cap_write`/`au_cap_list`/`au_cap_stat` through `--cap-write`/`--cap-list`/
`--cap-stat`, refuses a conflicting `--resolve`, forwards `--cap-rights`, and
requires `--exec`.

Measured (2026-12-18, host aarch64): `cargo test --offline --test
cps_worker_image` → **13 passed** (the four new cases: a write of 7 bytes that
reads back `payload`; the same write refused `-1` under the default
`read,list`; a list of two files returning 18 joined bytes; a stat of a 5-byte
file returning `4294967301` and of the root returning `8589934592`);
`cargo test --offline --lib -- stat_reports_size_and_kind` → **1 passed**;
`cargo test --locked --offline --manifest-path safestos/pkg/Cargo.toml -p
avm-cli -- cap` → **2 passed**; `-- top_level` → **1 passed**.
**Limit:** the network verbs (`au_cap_net_*`) remain open: the worker has no
`NetPolicy` construction for a guest cell yet. `delete`/`rename` have no guest
verb either.

## U26 — host `cap-std` delete and rename verbs for guest cells (2026-12-18)

The guest-cell capability table gains the last two filesystem verbs:

- `au_cap_delete(handle, name_ptr, name_len) -> i64`: deletes one regular file
  and returns 0; a refusal is -1. It needs `delete` on the handle and a
  directory is refused, as `InstanceCaps::delete` already did.
- `au_cap_rename(handle, from_ptr, from_len, to_ptr, to_len) -> i64`: renames
  one entry inside the handle's root and returns 0; a refusal is -1. It needs
  `rename`, and an existing destination is refused (no overwrite).

Both names use the existing range-checked `guest_name`, so a name must be in
the mapped image or a host `--alloc` buffer. `cps_worker` grows `--cap-delete`
and `--cap-rename`; `avm-pkg load` resolves `au_cap_delete`/`au_cap_rename`
through them, refuses a conflicting `--resolve`, and requires `--exec`.

Measured (2026-12-18, host aarch64): `cargo test --offline --test
cps_worker_image` → **16 passed** (the three new cases: `au_cap_delete` removes
a file and returns `x0=0`; the same delete under the default `read,list`
returns `x0=-1` and leaves the file; `au_cap_rename` moves `from.txt` to
`to.txt` and returns `x0=0` with `payload` preserved); `cargo test --locked
--offline --manifest-path safestos/pkg/Cargo.toml -p avm-cli -- cap` → **2
passed** (both new flags added to the no-executor refusal case).
**Limit:** the network verbs (`au_cap_net_*`) remain open: the worker has no
`NetPolicy` construction for a guest cell yet.

## U26 — host `cap-std` network verbs for guest cells (2026-12-18)

The guest-cell capability table gains the network verbs the U26 row names,
each keyed by the root index like the filesystem verbs and backed by the
existing `InstanceCaps`/`NetPolicy` checks:

- `au_cap_net_dial(handle, host_ptr, host_len, port, tls) -> 0`: the host
  re-checks the endpoint and the resolved address range through the policy;
  a refusal is `-1`.
- `au_cap_net_write(handle, data_ptr, data_len) -> bytes written`: the data may
  live in the mapped image or a host `--alloc` buffer; a refusal is `-1`.
- `au_cap_net_read(handle, out_ptr, out_cap) -> bytes read`: 0 is EOF; the
  output buffer must be a host allocation; a refusal is `-1`.
- `au_cap_net_shutdown(handle) -> 0`: half-closes the write side of a dialed
  connection; a refusal is `-1`.
- `au_cap_net_unsupported(handle, op_ptr, op_len) -> -11`: names UDP, listen
  and raw sockets as unsupported; any other refusal is `-1`.

There is no ambient socket. `cps_worker` builds a `netstd_mod::NetPolicy` only
from `--cap-net-endpoint HOST:PORT` (repeatable), `--cap-net-range CIDR`
(repeatable), `--cap-net-ca FILE` and `--cap-net-timeout MS` (default 5000);
without `--cap-net-endpoint` no policy is issued and every network verb
refuses. `avm-pkg load` resolves the five imports through `--cap-net-dial`,
`--cap-net-read`, `--cap-net-write`, `--cap-net-shutdown` and
`--cap-net-unsupported`, refuses a conflicting `--resolve`, forwards the policy
flags, and requires `--exec`.

Measured (2026-12-18, host aarch64): `cargo test --offline --test
cps_worker_image` → **20 passed** (the four new cases: a guest dials loopback,
writes `ping`, half-closes and reads the 4-byte `pong` reply; a dial to an
endpoint outside the grant returns `-1`; network verbs without a policy return
`-1`; `au_cap_net_unsupported("udp")` returns `-11`); `cargo test --locked
--offline --manifest-path safestos/pkg/Cargo.toml -p avm-cli -- cap` → **2
passed** (the nine new flags added to the no-executor refusal case).
**Limit:** the worker does not expose mTLS client identity flags
(`ClientIdentity`), and optional OS/VM wrapping remains open.

## U26 — optional mTLS client identity for guest network cells (2026-12-18)

The network verbs now accept a client identity for peers that request mutual
TLS. `cps_worker` reads `--cap-net-client-cert FILE` and
`--cap-net-client-key FILE` (both or neither) into a
`netstd_mod::ClientIdentity` and builds the policy with
`NetPolicy::with_client_identity`; the policy refuses an identity without a
`--cap-net-ca` trust anchor rather than presenting a certificate to an
unverified server. The two flags need `--cap-net-endpoint`, like the other
network policy flags. `avm-pkg load` forwards them to the executor through
`--exec` (the files must be reachable inside the hermetic root, named by
`--exec-bind`), refuses them without `--exec`, and the no-executor refusal
case now covers both.

Measured (2026-12-18, host aarch64): `cargo test --offline --test
cps_worker_image` → **24 passed** (the four new cases: a real mutual-TLS
loopback exchange where the server requires a client certificate signed by the
same CA and the guest dials with `tls=1`, returning the 4-byte `pong`; a lone
`--cap-net-client-cert` refused as a pair; an identity without `--cap-net-ca`
refused for the missing trust anchor; client identity flags without
`--cap-net-endpoint` refused); `cargo test --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-cli -- cap` → **2 passed**.
**Limit:** `--cap-net-shutdown` was still a no-op for TLS streams at this
point; that is fixed in the next entry. Optional OS/VM wrapping remains open.

## U25/D24 — deployment gate signer binding (2026-12-18)

`avm-pkg deploy` now checks the deployed manifest before touching the root:
it fetches the manifest, checks that it hashes to the requested id, verifies
its own ML-DSA-65 signature (`check_manifest_trust`, with `--allow-signer` and
`--require-signatures` accepted by deploy), and only then calls
`Deployment::deploy`. `verify_bundle_claim`'s JSON report now includes
`signer`, the hex verifying key that passed the trust check. `deploy --claim`
and `install --claim` require that signer to equal the manifest's signing key
(`bind_claim_to_manifest`): a claim cannot authorize an unsigned manifest
(`unsigned manifest`) or one signed by a different key (`does not match
manifest signer`). Both refusals happen before `current` or the prefix is
touched. The operator runbook (`docs/distributed/CLAIMS.md`) and the CLI help
say so.

Measured (2026-12-18, host aarch64): `cargo test --locked --offline
--manifest-path safestos/pkg/Cargo.toml -p avm-cli -- deploy_ cap` → **4
passed** (including the updated deploy claim case: signed manifests with the
same signer pass; unsigned and foreign-signed manifests are refused with the
claim still active); `-- deploy_signs install_runs` → **2 passed** (the install
claim case now signs the package manifest with the claim key and adds the
unsigned and foreign-signed refusals); `bash scripts/check-claim-manifest
--pkg safestos/pkg/target/debug/avm-pkg` → **13 passed, 0 failed**.
**Limit:** this binds the claim and manifest to one signer key, not the
payload's measured digests to the artifact bytes; a signer can still attach a
claim for one bundle to another artifact it signed. The full per-field
mutation matrix of D24 item 3 remains open.

## U26 — TLS write flush and half-close (2026-12-18)

`netstd_mod::Connection::write` now flushes the TLS stream after `write_all`, so
a written frame leaves the record buffer before the next call. `shutdown_write`
handles TLS by sending `close_notify`, flushing it with `write_tls`, then
shutting down the TCP write side; a peer now sees a clean end of stream instead
of hanging until its timeout. `ClientIdentity` mTLS test's server reads the
request to EOF again, so `--cap-net-shutdown` over TLS is exercised rather than
worked around.

Measured (2026-12-18, host aarch64): `cargo test --offline --test
cps_worker_image` → **24 passed** (the mTLS case reads `ping` to TLS EOF and
replies `pong`); `cargo test --offline --lib -- netstd` → **7 passed**.
**Limit:** optional OS/VM wrapping remains open.

## U28 — the `isolated` lane (2026-12-18)

The `isolated` lane had no cases (so selecting it was a usage error). `ISO01`
is now its required case. It runs `scripts/lfi-acceptance` (the six LFI
fixtures compiled by this tree's `austral` and run under `modhost` / the exec'd
`cps_worker`), requires all nine `[pass] L8` detail lines and the closing
summary, treats exit 2 with `[gap] lfi-acceptance` as an explained
prerequisite gap, and rejects a summary-only transcript as its negative
control. The required-case census moves to 59 across 9 lanes, and
`nightly-gate`'s umbrella lanes step now selects `--lane isolated`.

Measured (2026-12-18, host aarch64): `python3 scripts/test-umbrella --census`
→ pinned, 59 required cases across 9 lanes; `python3 scripts/test-umbrella
--case ISO01 --strict --json` → **1 pass** in 56.7 s (9 transcript lines,
transcript-only control rejected); `--lane cli --strict --json` → **2 passed**.
**Limit:** the scheduled CI step itself is unmeasured here; the lane needs a
built `austral`, `modhost`, bridge `.so` and `cps_worker`, and reports a gap
when one is absent.

## D24 item 3 — field-shape gate and one-field mutation matrix (2026-12-18)

`avm-manifest::evidence::verify_payload` now validates the declared shape of
every measured field before trusting its evidence class: non-empty
`module`/`profile`, unsigned `schema`, sorted unique `sources` with a
64-lowercase-hex SHA-256, sorted unique `features`/`grants`/`provider.needed`,
exact-key `cps`/`provider`/`adapters`, sorted unique `exports`, and no unknown
root field. The umbrella emitter dedups sorted lists so its own output cannot
be refused. `scripts/check-claim-manifest` adds one-field mutations for each
measured field plus an unknown root field, re-signs each, and requires the
shape gate to refuse it.

Measured (2026-12-18, host aarch64): `cargo test --offline --locked
--manifest-path safestos/pkg/Cargo.toml -p avm-manifest` → **46 passed**;
`scripts/check-claim-manifest --pkg safestos/pkg/target/debug/avm-pkg` →
**26 passed, 0 failed**; avm-cli focused `deploy_`/`install_runs_the_d24_claim_gate`
→ **3 passed**; `cargo test --offline --locked --manifest-path
umbrella/Cargo.toml --lib trust::tests` → **13 passed**. **Limit:** this
refuses malformed fields; a changed valid field is a different signed claim
identity, not a semantic refusal. The gate still does not compare the payload's
measured digests with the deployed artifact bytes.

## D24 item 3 — payload-digest-to-artifact binding (2026-12-19)

The deployment gate now binds the signed claim payload to the deployed bytes,
not only to the signer. `umbrella --emit-cell` writes the bundle's
`cps.sha256` digest into the `.avm` cell's derivation-hash field; `--cell-drv`
is optional and an explicit value must equal that digest (a mismatch is
refused). `avm-pkg deploy`/`install --claim` reassemble the deployed artifact
before anything moves, parse it as an `.avm` cell, require its derivation hash
to equal the payload's `cps.sha256` (`does not match the deployed cell
derivation`), and verify the cell trailer under the claim signer
(`signature does not verify under the claim signer`). A channel claim carries
no bundle digest and is refused for deployment. `PayloadSummary` now exposes
`cps_sha256` and `claim verify` reports it.

Measured (2026-12-19, host aarch64): `cargo test --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-manifest --lib -- evidence` → **18 passed**;
`cargo test --locked --offline --manifest-path safestos/pkg/Cargo.toml -p
avm-cli -- deploy_ install_runs_the_d24_claim_gate` → **3 passed** (claim
deploy, wrong-derivation refusal, wrong-cell-signature refusal, install claim
and wrong-derivation refusal); `cargo build --locked --offline --manifest-path
safestos/pkg/Cargo.toml -p avm-cli` → debug `avm-pkg` rebuilt; `bash
scripts/check-claim-manifest --pkg safestos/pkg/target/debug/avm-pkg` → **26
passed, 0 failed**; `cargo test --locked --offline --manifest-path
umbrella/Cargo.toml --lib -- cli::` → **25 passed**; `cargo test --locked
--offline --manifest-path umbrella/Cargo.toml --test entry --
umbrella_builds_and_signs_a_cell_from_the_admitted_bundle
the_emitted_bundle_manifest_signs_into_a_d24_claim
the_bundle_identity_is_normalized_across_project_roots` → **3 passed**;
`python3 scripts/umbrella-release-gate --selftest` → **151 selftest check(s),
all hold**; `python3 scripts/umbrella-release-gate --package` → `[pass] package:
the moved prefix ran the Demo module from outside the checkout` (exit 0);
`bash scripts/check-lockfiles` → **4/4 `[pass]`** (umbrella, fuzz, adapter-rt,
pkg). **Limit:** the binding covers the compiled cell (CPS digest via its
derivation hash and the cell signature); source, provider-library and
descriptor digests are build-time identities that cannot be reconstructed from
cell bytes, and a package archive is refused a bundle claim because it is not
a cell. On a host without a warm cargo registry, `safestos/pkg` still reports
`[gap]` in `check-lockfiles`.

## U26 — optional OS sandbox for `cps_worker` (2026-12-19)

`cps_worker --os-sandbox` re-execs the worker under
`austral_cranelift_bridge::sandbox` (unprivileged user/network/IPC namespaces,
`no_new_privs`, seccomp deny-list and Landlock), inheriting the worker's
image/CPS/arena/result descriptors so the handoff is unchanged. The profile
follows the worker's own flags: readable system/runtime directories, the
`--image` file's directory, the `--cap-root` directories and the network
CA/client-cert/client-key directories; only a root granted
`write`/`create`/`delete`/`rename` is writable. The confined image run adds
`sandbox=os` to its report line. L7's `isolation::call_exec` passes the flag
when `AUSTRALVM_CPS_WORKER_OS_SANDBOX=1`. The `sandbox` module is now compiled
unconditionally (it was behind a non-default feature), and its seccomp
deny-list omits the x86-only `ioperm`/`iopl` entries on other architectures so
it builds on aarch64. An explicit `--os-sandbox` on a host without
unprivileged user namespaces refuses (`LFI-7003`) rather than running
unconfined.

Measured (2026-12-19, host aarch64): `cargo test --offline --test
cps_worker_image` → **27 passed** (the new cases: the confined image run
returns `entry=main x0=42` and `sandbox=os`; the same image passed as
`/dev/fd/<memfd>` also runs; a granted `--cap-root` capability
read still returns `x0=11` inside the sandbox); `cargo test --offline --test
isolation` → **7 passed** (the new case runs the L7 handoff through
`AUSTRALVM_CPS_WORKER_OS_SANDBOX=1`); `--lib -- sandbox::tests` → **3 passed**.
**Limit:** the OS sandbox is opt-in; without a network grant its empty network
namespace has no reachable endpoint. Legacy native worker OS wrapping landed
below (2026-12-19); the separate VM extension point landed for `cps_worker`
(2026-12-19) and `umbrella_worker` (2026-12-20), with no VMM launcher shipped
in this tree.

## U26 — network grants inside the OS sandbox (2026-12-19)

`SandboxProfile` now carries `share_network`. It defaults to `false` in
`ecma.rs` (the empty network namespace stays the default), and
`cps_worker --os-sandbox` sets it only when `--cap-net-endpoint` is present,
so an explicit `NetPolicy` can reach its granted endpoint through the host
network namespace while a worker with no grant still unshares `CLONE_NEWNET`.
The `NetPolicy` checks remain the authority for every dial.

Measured (2026-12-19, host aarch64): `cargo test --offline --test
cps_worker_image` → **28 passed**, adding
`the_os_sandbox_option_keeps_a_granted_network_exchange_working` (the guest
dials loopback through the host capability, writes `ping`, half-closes and
reads the 4-byte `pong` reply with `x0=4` and `sandbox=os`); `cargo test
--offline --test isolation` → **7 passed**. **Limit:** this requires
unprivileged user namespaces on the host; VM/hypervisor wrapping remains open.

## U26 — OS sandbox wrapper for the legacy native worker (2026-12-19)

`umbrella_worker --os-sandbox` re-execs the worker under the same
`sandbox.rs` profile (user/network/IPC namespaces, `no_new_privs`, seccomp and
Landlock) before authority parsing, mapping or compilation; the outer process
waits and propagates the child's exit. The driver adds the flag when
`AUSTRALVM_UMBRELLA_WORKER_OS_SANDBOX=1` is set. The profile allows reading the
runtime, library and executable directories, the input file directories, and
the project document's capability roots. Only capability roots whose rights
include a mutating operation are writable. A private `TMPDIR` scratch directory
is writable for temporary descriptor-mapping files and is removed when the
worker exits. An explicit `--os-sandbox` on a host without unprivileged user
namespaces refuses with `--os-sandbox needs unprivileged user namespaces`.
The inner worker prints `sandbox=os` on stderr.

Measured (2026-12-19, host aarch64): `cargo test --offline --manifest-path
umbrella/Cargo.toml --test worker_ipc --test supervised` → **30 passed** in
`supervised` (including `the_os_sandbox_env_wraps_the_supervised_worker` and
a provider/capability project run under the sandbox) and **21 passed** in
`worker_ipc` (including `the_os_sandbox_option_runs_the_worker_under_the_sandbox`).
**Limit:** the wrapper is opt-in and needs unprivileged user namespaces; it
was measured on this host only. The separate `--vm-sandbox` extension point is
described below; no VMM launcher ships in this tree.

**Probe fix (2026-12-20).** `sandbox::supported()` probed only
`unshare(CLONE_NEWUSER)`, so a host that allows the unshare but refuses the
identity-map writes (this shell's container policy: `unshare -Ur true` fails
with `write failed /proc/self/uid_map: Operation not permitted`) reported
support and the three `cps_worker_image` OS-sandbox cases then failed with
`LFI-7003 … Invalid argument (os error 22)`. The child probe now performs the
same namespace setup as `setup_sandbox` steps 1–3 in its forked child — user
namespace, `setgroups` deny, uid/gid map writes, net/IPC namespace unshare,
`no_new_privs` — using only prebuilt buffers and syscalls after the fork.
Measured on this host: `cargo test --offline -j 1 -p austral_cranelift_bridge
--test cps_worker_image the_os_sandbox` → 3 passed (each prints the explained
gap line), the VM wrapper cases → 2 passed, `--test isolation` → 8 passed
(including `an_exec_worker_can_run_through_the_os_sandbox`), and the release
bridge was rebuilt with `make bridge` (22m13s, exit 0) and staged to the root
and `~/.local/lib/` copies. On a host with usable unprivileged user
namespaces the probe still returns true and the cases run as before (the
2026-12-19 27-passed measurement).

**VM extension point (2026-12-19).** `cps_worker --vm-sandbox WRAPPER`
re-execs through an operator-supplied hypervisor launcher as `<WRAPPER>
<worker-exe> [worker args...]` with descriptors 0..5 preserved and
`AVM_VM_SANDBOX_ACTIVE=1`. The flag pair is stripped before forwarding, the
child reports `sandbox=vm`, and a missing or failing wrapper refuses `LFI-7007`
rather than running unconfined. L7's `isolation::call_exec` passes it when
`AUSTRALVM_CPS_WORKER_VM_WRAPPER` is set. No VMM launcher ships in this tree
(no KVM or guest image here), so a real VM launch is a host input.

Measured (2026-12-19, host aarch64; re-checked 2026-12-20): the two
`cps_worker_image` VM cases (a missing wrapper is refused with `LFI-7007` and no
`entry=` line; the wrapper receives `<worker-exe> [args...]` with the flag
stripped and the run reports `entry=main x0=42 sandbox=vm`) and
`isolation::an_exec_worker_can_run_through_the_vm_wrapper` pass.

**Legacy worker VM wrapping (2026-12-20).** `umbrella_worker --vm-sandbox
WRAPPER` carries the same extension point to the trusted-native worker: it
re-execs as `<WRAPPER> <worker-exe> [worker args...]` with descriptors 0..2
preserved and `AVM_VM_SANDBOX_ACTIVE=1`, strips the flag pair before
forwarding, and exits 1 with a `--vm-sandbox` message when the launcher is
missing or fails. The worker maps or compiles nothing before the re-exec.
Measured on this host: `cargo test --offline -j 1 --manifest-path
umbrella/Cargo.toml --test worker_ipc` → **23 passed** (the OS-sandbox case plus the two VM cases:
`the_vm_sandbox_option_refuses_when_the_wrapper_is_missing` and
`the_vm_sandbox_option_runs_the_worker_through_the_wrapper`, where the wrapper
sees `AVM_VM_SANDBOX_ACTIVE=1`, `--instance`, and no `--vm-sandbox` while the
worker still answers `status`). `scripts/test-umbrella`'s
`SUITE_UMBRELLA_WORKER_IPC` and `ASAN_UMBRELLA_WORKER_IPC` pins moved 20 → 23.
**Limit:** still no shipped VMM launcher or guest image; OS-sandbox wrapping of
`umbrella_worker` is covered by the 2026-12-19 section above.

## U27 — native aarch64 runner in the nightly umbrella matrix (2026-12-19)

`nightly-gate.yml`'s `umbrella-fast-lanes` job now uses a matrix
(`ubuntu-latest`, `ubuntu-24.04-arm`) with one shared job definition, so the
same `cli`/`build`/`abi`/`capability`/`e2e`/`package`/`isolated` lanes run
natively on x86_64 and aarch64. This is the CI runner-matrix wiring, not a
hosted run: no hosted run of the aarch64 leg has been observed from this
checkout, so U27 remains `implemented with gaps` until both legs are recorded
green.

**Measured locally (2026-12-19, host aarch64):**

- `LD_LIBRARY_PATH="$PWD/safestos/cranelift/target/release" python3
  scripts/test-umbrella --lane e2e --strict` → **2 passed** (`E2E01` 8.3 s,
  `FS09` 42.1 s), exit 0.
- `--lane cli --lane capability --lane package --lane isolated --strict` →
  **5 passed** (`HAR01` 0.8 s, `HAR03` 0.5 s, `HAR02` 39.4 s, `PKG05` 252.1 s,
  `ISO01` 57.1 s), exit 0.
- `--lane build --lane abi --strict` → **31 selected, 31 pass, 0 fail, 0 gap**,
  exit 0 (4,523,428 ms case time; slowest cases `SUITE_CAPSTD` 1,066,254 ms and
  `SUITE_SCALAR_ABI` 1,052,643 ms). All seven lanes therefore passed locally on
  `aarch64`.

**Limit:** the workflow YAML was syntax-checked only; the hosted
`ubuntu-24.04-arm` runner and its Nix cache build were not exercised here, and
no `x86_64` lane result was measured.

## Shared seams — EX1/EX2 Liquid cache and L3/L5 non-elision (2026-12-19)

The prebuilt `./austral` was dated 2026-12-15 and predated `LiquidWhy3.ml`'s
`EX1` cache code, so the first run of the new control failed with
`unchanged declaration hits the cache: expected 1 prover call(s), got 2`. The
compiler was rebuilt from the current tree with `NIX_REMOTE=daemon nix develop
"git+file://$PWD#ocaml" -c dune build lib/ bin/` (the Makefile's
`check-bridge-fresh` guard refused because the prebuilt bridge `.so` is older
than a committed Rust source; no Rust source was changed here) and the binary
was installed by the Makefile's atomic rename step.

Measured (2026-12-19, host aarch64):

- `bash scripts/check-liquid-cache` → **all 9 checks `[ok]`** (first build
  proves and stores, unchanged declaration hits the cache, mutated contract /
  `Liquid_Profile` / `trusted_edges.json` / prover version each invalidate the
  key, emitted ledger accepted by `check-trusted-edges`, tampered ledger
  refused), exit 0.
- `AdjacentPair`/`AdjacentRunner` compiled with `--target-type=tc
  --use-cps-jit --emit-cps-only --lfi-sandbox` in both modes → identical 8,759 B
  CPS with 10 `__sandbox_load` and 1 `__sandbox_store` occurrences, with and
  without `--egison-specialize` (**L3/L5 non-elision measured at CPS level**).
- `umbrella/src/frontend.rs` has no `--egison-specialize` option, and
  `safestos/{cranelift,adapter-rt,pkg}` manifests and lock files name no
  Why3/Z3/CVC5/`antt` dependency.
- `bash scripts/check-lockfiles` → **4/4 `[pass]`**; `python3
  scripts/test-umbrella --census` → **59 required cases across 9 lanes —
  pinned**; both exit 0.

**Limit:** the non-elision measurement compares emitted CPS; the JIT
`select_spectre_guard`/`csdb` lowering and `LFI-5001` audit are not separately
instrumented in this run, and no hosted or `x86_64` result was measured.

## U26/U30 — hosted-CI failures, sandbox probe, x86 stat codegen (2026-12-20)

The hosted `CI` run `50528115191` on `5a1bf745d` and the `build-and-test-linux`
and `jit-stack` jobs failed in four places that the local aarch64 host did not
hit:

- `a_guest_stats_a_file_through_the_host_capability` read the stat output
  pointer from `rcx` after `CAP_STAT`. `rcx` is caller-saved in SysV, so the
  host call clobbered it on x86_64. The emitted guest now saves the out pointer
  in `r12`, a callee-saved register; the single push also leaves `rsp`
  16-byte aligned at each call. The emitted stat code was disassembled with `objdump`
  to check the registers and stack adjustment.
- Three `the_os_sandbox_option_*` tests failed on `ubuntu-latest`. Ubuntu 24.04
  (kept by the GitHub runner) allows `unshare(CLONE_NEWUSER)` under its AppArmor
  restriction but denies the capabilities inside the new user namespace, so
  `unshare(CLONE_NEWNET|CLONE_NEWIPC)` failed after `sandbox::supported()` had
  said yes. `supported()` now probes the whole sequence in a forked child with
  async-signal-safe calls only (setgroups deny, uid/gid maps, net+ipc
  namespaces, `no_new_privs`, and creating and restricting with a Landlock ruleset with the handled
  access bits). A restricted host is now an explained skip, and `--os-sandbox`
  refuses with `LFI-7003`; the message names the namespace capabilities and
  Landlock. `userns_ok`'s child uses no heap allocation or locks.
- `residual unsafe inventory (U30)` named `umbrella/src/doctor.rs`;
  `docs/umbrella/TROUBLESHOOTING.md` now lists its `libc::geteuid` ownership
  site.
- The avm-pkg census gate reported the log had 424 passed / 6 ignored / 0
  failed over 22 binaries while the declared total was 417; the CI step name,
  README banner and `PLAN_avm_pkg.md` §3 now say 424 passed / 6 ignored (measured
  2026-12-19).

`make lint` also found `clippy::collapsible_if` in `netstd_mod.rs` and
formatting drift in `safestos/cranelift`; the nested check is collapsed and the
workspace was formatted with the flake's `cargo fmt`.

## U27 — hosted x86_64 lane result, arm64 bridge termination (observed 2026-12-20)

The nightly `umbrella-fast-lanes` matrix in run `50525446713` (2026-12-19,
commit `f31d8701b`) completed:

- `ubuntu-latest` (x86_64): success. `make bridge` passed (step 8, 28m52s) and
  the seven-lane step passed (step 9, 91m19s).
- `ubuntu-24.04-arm` (aarch64): failure in `make bridge` (step 8, 30m47s,
  `make[1]: *** [Makefile:154: bridge-build] Terminated` after the last crate's
  warning), so the lane step was skipped. The job now sets `CARGO_JOBS=2` on the
  arm64 runner so four bridge target crates are not linked at once; no hosted
  run has confirmed that change yet.
- The same job's seven-lane step includes `--lane isolated` (`ISO01`), and it
  completed success on the `ubuntu-latest` leg (step 9), so the scheduled
  isolated lane is observed green on hosted x86_64; the ARM leg stayed skipped.

Measured locally (2026-12-20, host aarch64):

- `cargo test --offline -j 2 --manifest-path safestos/cranelift/Cargo.toml
  --test cps_worker_image` → **30 passed**, 0 failed; the sandbox tests still
  run (the new probe returns true on this host).
- `python3 scripts/check-umbrella-unsafe` → `[pass] ... all 9 file(s) ...`;
  `--selftest` → **4 selftest check(s), all hold**.
- `./scripts/avm-test-census declared` → **424 passed / 6 ignored / 0 failed**
  across the three sites; exit 0.
- `NIX_REMOTE=daemon make lint CARGO_JOBS=2` → clippy `-D warnings` and
  `fmt --check` clean (`--- lint clean: ...`).
- `cargo test --offline -j 2 --manifest-path umbrella/Cargo.toml --test
  worker_ipc --test supervised` → `worker_ipc` **23 passed**, `supervised`
  **30 passed**, 0 failed; both sandbox-wrapped worker tests still pass on this
  host.
- `qemu-x86_64` check of the x86_64 `stat` guest code (2026-12-20, Nix store
  `qemu-11.1.2`): a no_std x86_64 harness mapped the exact bytes of
  `cap_verb_image("stat", b"alpha.txt", b"", 16)` at `0x10000000` and stubs at
  `CAP_ALLOC`/`CAP_STAT` that check argument registers and 16-byte stack
  alignment, write size 10 / kind 2, and set `rcx = 0` after the call. The new
  code returned `0x000000020000000a` with `r12`/`r13`/`rsp` intact (exit 0);
  the old `rcx`-based image segfaulted (exit 139). This is emulated x86_64
  codegen evidence, not a native x86_64 worker or full test-suite run.

## avm-pkg workspace test count (measured 2026-12-20, host aarch64)

`cargo test --offline -j 2 --manifest-path safestos/pkg/Cargo.toml --workspace
--no-fail-fast` ran all 22 test binaries: **417 passed, 7 failed, 6 ignored**.
The 7 failures are all hermetic-root tests (`avm-cli` 2, `avm-exec` 5) on this
host: the hermetic root binds `/nix/store`, the program and `/bin/sh`, but this
host's `/bin/sh` (`/usr/bin/bash`) and `/usr/bin/tar` need
`/lib/ld-linux-aarch64.so.1`, so the child stops with "required file not found".
The per-binary counts in `PLAN_avm_pkg.md` now read avm-cas 71, avm-cli 72,
avm-exec 111, avm-manifest 46, avm-termux 9 (plus the unchanged 4/25/19/29/37/1)
and sum to the CI total 424. This is a host limitation, not a change from this
working tree; the CI run `50528115191` (Ubuntu runner) passed all 424.

Re-measured the same workspace with the Nix store `bash` and `gnutar` bin
directories first on `PATH` (so `host_shell()` resolves a store shell and
tar inside `/nix/store`): **424 passed, 0 failed, 6 ignored**, exit 0, across
the same 22 binaries. The earlier 7 failures came only from this host resolving
`/usr/bin/sh` and `/usr/bin/tar`, whose loader `/lib/ld-linux-aarch64.so.1` is
not bound in the hermetic root. The store-tool run matches the CI total and
the per-binary counts in `PLAN_avm_pkg.md`.

## Nightly lane pin repair after the U25 doctor tests (2026-12-20)

The push of `7a612a8fa` touched the weekly lane's paths and the
`Miri and AddressSanitizer lane` job failed on `ASAN_UMBRELLA_LIB`: the pin was
235 while the tree now runs 237 library tests. The two tests arrived with commit
`69fb88d2b`'s `umbrella/src/doctor.rs` additions after the 2026-12-16
measurement, and the weekly path filter did not run for that commit. Measured
with `cargo test --manifest-path umbrella/Cargo.toml --no-default-features --lib
--offline --locked -- --list` → **237 tests, 0 benchmarks** (host aarch64); the
other nightly lists are unchanged: `adapter-rt` 37 unit + 2 + 2 = 41,
`umbrella --test worker_ipc` 20, `--test fuzz_frames` 3. The pin in
`scripts/test-umbrella` moved 235 → 237. **Limit:** the Miri/ASan runs were not
re-run on this host (no nightly toolchain); the count was measured from the
test list, not from a new sanitizer run.

## Post-merge verification and clippy fix (2026-12-20)

After merge `6a16403dc` kept both sandbox extension points, measured on this
host aarch64:

- `NIX_REMOTE=daemon nix develop "git+file://$PWD#ocaml" -c make lint CARGO_JOBS=2`
  failed clippy `-D warnings` on `safestos/cranelift/tests/cps_worker_image.rs`
  lines 424 and 428 (`clippy::manual_contains`: `lines.iter().any(|a| *a == …)`).
  Changed to `lines.contains(&…)`; the rerun ended with `--- lint clean: clippy
  -D warnings and fmt --check (safestos/cranelift)`.
- `cargo test --offline -j 2 --manifest-path safestos/cranelift/Cargo.toml
  --test isolation` → **8 passed**, 0 failed (including the VM-wrapper handoff
  case); `--lib sandbox::tests` → **3 passed**.
- `cargo test --offline -j 2 --manifest-path safestos/cranelift/Cargo.toml
  --test cps_worker_image` → **30 passed** (post-merge); the changed assertion
  case alone → 1 passed.
- `bash scripts/lfi-acceptance` → exit 0, L8 (a)–(f) **9 transcripts**, the
  sealed-arena device half printed as an explained `[gap]`.
- `bash scripts/lfi-object-check` → exit 2 explained gap: the verifier selftest
  held **211 cases**, and one stale local build artifact
  (`target/cps-worker-cell/constant.avm`) was refused for a missing `bti c`
  landing pad (not a tracked file).
- `python3 scripts/check-umbrella-unsafe` → pass (9 files); nightly test-list
  pins match the merged tree: `worker_ipc` 23, `--no-default-features --lib`
  237, `fuzz_frames` 3.
