# PLAN_avm_pkg — `avm-pkg`, the content-addressed package engine

**Status (2026-12-19): Sprints 1–5 shipped and Sprints 6–9 + §11–§12 shipped (`§9.2`–`§9.14`, `§11`, `§12`).** Landed across Sprints 6–9 and follow-on work:
- **Sprint 6 (`§9.2`):** L3 `eval --remote` derivation-index lookup, crash-safe
  `gc`/flock, `HotStore` singleflight/atomic budget/clock index/mandatory
  `--allow-signer` allowlist checks, streaming I/O + zstd, and `plan.lock`.
- **Sprint 7 (`§9.3`):** `safestos/pkg/avm-manifest` (v1–v4 +
  `CHUNKER_PROFILE_FASTCDC_2020 = 2`; v4 and the `.avm` cell trailer are
  ML-DSA-65 since 2026-12-06, v1–v3 remain readable legacy Ed25519 encodings;
  also the post-quantum `D24` claim envelope), `StoreBackend`/`RemoteTransport`,
  immutable `GAVMPK02` packfile support (ML-DSA-65, `avm-cas/src/pack.rs`),
  `deploy.rs`, and SigV4.
- **Sprint 8 (`§9.4`–`§9.6`):** per-ref causal concurrency, LSM pack covers
  (`avm-cas/src/cover.rs`), HTTP/2 + HTTP/3 range fetch, and regional cache
  proxy (`serve.rs`, `regional.rs`, `legacy.rs`).
- **Sprint 9 (`§9.7`–`§9.14`):** `CaptureModule::for_target` + `Arm64Call`,
  `memfd` `--image /dev/fd/<n>` handoff + probed `pivot_root` hermetic runner,
  helper folding (`PkgHelper.is_pure`), structural self-recursion and
  fold-based iteration in `lib/Totality.ml` (the counting-`while` admission
  was withdrawn 2026-12-06, §9.11), `stdenv.build` executor, and the
  hermetic four-stage bootstrap chain (`tcc` → `musl` → `busybox` → `hello`,
  `.github/workflows/pkg-chain.yml`, `scripts/pkg-chain-report-check`).
- **§12 (2026-12-14, M1–M4 built 2026-12-19; 227 selftest rows): Rust ↔ AustralVM translation, LLM-assisted and Δ-Net-checked.**
  `scripts/llm-translate` and `examples/rust-translate/` shipped the loop and
  its gates (`§12.1b`, 227 selftest rows) plus a MIR reader and recursive
  counted-loop lowering in `../unfer/logos`. Nothing in this tree calls a model.
  **Do NOT add further combinatorial `Loop*`/`While*`/`If*`/`Let*` nesting
  fixtures to `scripts/llm-translate` or `examples/rust-translate/`** (M1–M3
  are closed; see the hard stop rule below).
- **Active Next Queue & Hard Stop Rules (2026-12-19):**
  - **HARD STOP — `§12 M1–M3` `CLOSED / FROZEN` (227 selftest rows):** Do NOT
    add any more `LoopWhile*` / `LoopFor*` / nested-`if`/`let` fixtures to
    `scripts/llm-translate` or `examples/rust-translate/`. `rust_front.rs`
    already lowers counted loops recursively and `lib/Totality.ml` withdrew
    `while` on 2026-12-06 (`fold` only); adding triple-/quadruple-nested
    permutations tests zero new code paths. **M4 is built (2026-12-19);**
    reopen `§12` only for a live `--generator` model run (not made here) or
    when a real-world Rust function fails translation.
  - **Sprint 10 (`§11.7` Tasks 10.1–10.4) shipped (2026-12-19):** prefix
    resolution (`--prefix`/`AVM_PREFIX`/`plan.json`/profile default) and
    `<prefix>/store`, `avm-pkg install` (`0700` projection, placeholder rewrite,
    `$ORIGIN` `DT_RUNPATH`), `Manifest` `FORMAT_V5` (`prefix_profile`/
    `prefix_mode`), the Android/Suzuri profiles and isolated layout, and the
    chain prefix reporting. `scripts/pkg-chain-report-check` also refuses two
    same-profile logs that name different prefixes. Gate 11.9 measured
    2026-12-19 with `make chain-pair` (both roots name
    `target/pkg-prefix`, all four stages hermetic, same digests as §9.14; see
    §11.7).
  - **`../graft` `GAVMPK02` sync landed (2026-12-19):** the local
    `../graft` checkout is synced past `ac50446` (with
    `crates/graft-avm`) and its pack codec is now `GAVMPK02` with
    ML-DSA-65, matching `avm-cas/src/pack.rs` byte-for-byte for unsigned
    packs (`84679c8b…26a69`, pinned in both suites); `graft-avm` 61 tests
    and `avm-uploadd` 13 tests pass.
  - **`§12 M4` built (2026-12-19):** `../dnx/crates/dnx-verify` now reports a
    node-level counterexample for `Verdict::Different` (text and JSON), and
    `scripts/llm-translate` feeds that diff back into the next prompt for both
    the closed-value and open-body gates (selftest rows 226–227; 229 pass
    lines, 0 gaps, exit 0 on this host, and `dnx-verify`'s 37 tests pass). The
    CI pin `5438304` predates M4, so those two rows report `[gap]` on the
    pinned host until the pin moves; this host's `../dnx` main passes them. A live
    `--generator` model run is still **not made** in this tree: no model
    endpoint is configured here, so it stays a gap, not a pass.
  - **Active next work:** none in this plan; `§12` remains closed except for a
    real-world Rust function that fails translation.
- **Cross-plan status & checkout sync caveats:**
  1. `avm-exec` carries **`.avm` cell v3** (`data_start` rodata boundary +
     ML-DSA-65 trailer; v2 without data still executes, v1 refused at verify),
     `load_with_bti` (`LFI-4002`, `AVM_CELL_BTI=1`, `examples/nix-pkg/exec-image-aarch64.rs`),
     `lfi-verify` (`verify.rs`, `LFI-4003` scanning `0..data_start` before
     `link_cells`), `avce-from-object` (`object_avce.rs`, packing flat
     `ET_REL` objects into `.avm` v3 cells), and `elf_audit.rs` (§11).
     Under the reconciled WASM/WASI architecture (`scripts/capstd-probe`
     2026-12-08): **`cap-std` lives on the host side** (`capstd_mod.rs` /
     `InstanceCaps`), while untrusted LFI Rust guest objects compile without
     libc/`std` staticlib (`no_std` flat `ET_REL` → `avce-from-object` → `.avm`
     v3 cells) and invoke the full landed host `cap-std` capability-verb table
     (`au_cap_read`, `au_cap_write`, `au_cap_list`, `au_cap_stat`, `au_cap_delete`,
     `au_cap_rename`, `au_cap_net_*` + optional mTLS client identity flags,
     2026-12-18) through `cps_worker --image` (opt-in `--os-sandbox` landed
     2026-12-19), alongside `§12` (M1–M3 frozen) for pure-Rust→Austral
     translation ([`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) §2.7,
     [`plan_lfi.md`](plan_lfi.md) §2c).
  2. The local `../graft` checkout is synced past `ac50446` and carries
     `crates/graft-avm`. Its pack codec moved to `GAVMPK02` (ML-DSA-65,
     v1 refused as `BadMagic`) on 2026-12-19, matching
     `safestos/pkg/avm-cas/src/pack.rs`; an unsigned three-chunk pack has
     the same id `84679c8b…26a69` in both tests. The cover format
     `GAVMCV01` still uses Ed25519 signing on the writer side and a
     read-only parser on the `avm-cas` side.

**Historical milestone baselines (preserved below):** On 2026-11-18 Sprints 1–5
shipped the capability row (`avm-pkg build --policy` Cedar preflight and
`avm-pkg load` per-symbol `Execute` / `Call:<symbol>` checks), `lib/Totality.ml`,
manifest v2 closures, `cps2cell` → signed `.avm` cells, bootstrap payload
digests, hot-store latency probes, and Nix comparisons (§3–§4). On 2026-11-27
a full code review (§7) designed the v2 Graft-backed & Pando-inspired
architecture (§8–§9) unifying cold storage onto `../graft/` (`graft`,
`cdc-volume`, `graft-workspace`, shaped by OpenAI's Pando
["Scaling Git at OpenAI"](https://openai.com/index/scaling-git-at-openai/)).

This document is the execution record for the owner's avm-pkg engineering
spec (received 2026-10-17). It tracks what was built, what was measured,
what was deliberately designed differently and why, and exactly where the
next agent picks up. Honesty rule from PLAN_valen §5 applies verbatim: a
task that cannot run is recorded as *not covered*, never as passing.

Provenance: everything here is implemented from the written spec — now
in-repo as `docs/pkg_manager_plan.md`. No external source tree was
available in this workspace (the packfile-engine prior art the spec names,
Vykar, has no checkout here), so `avm-cas` is an original implementation
of the spec's documented design; no external code was read or copied.
Per workspace policy #4 both provenance claims are rowed in this repo's
`ATTRIBUTION.md`: the *design-level* Vykar adaptation (spec §3.2's "Vykar
Adaptation") and the one algorithm-level row, the SplitMix64 mixer behind
the gear table (§4.1).

## §1 What exists

```text
safestos/pkg/                    cargo workspace (offline-only deps; own Cargo.lock)
├── avm-manifest/ shared root manifest v1–v4 + ML-DSA-65 sign/verify + chunker profile
│                 + cell_builder.rs (.avm v3 layout) + D24 claim envelope/gate + evidence/unbound gate
├── avm-cas/      dual-tier storage: cold CAS + ephemeral hot store
│   ├── chunker.rs     FastCDC-style CDC, min 16K/avg 64K/max 256K, deterministic gear table
│   ├── engine.rs      append-only packfiles, manifests (via avm-manifest), atomic index, GC
│   ├── pack.rs        immutable GAVMPK02 pack codec (ML-DSA-65; v1 layout refused)
│   ├── cover.rs       LSM pack covers
│   ├── compression.rs LZ4 / zstd (size-prefixed) with STORE fallback; unknown codec = hard error
│   ├── crypto.rs      delegates ML-DSA-65 signing/allowlist checks to avm-manifest
│   ├── hot_store.rs   mmap-backed "read-only swap" page cache, LRU, zero-writeback eviction
│   └── remote.rs      REST/S3/SigV4/HTTP2+HTTP3 range binary cache + regional cache (`serve`/`regional`)
├── avm-eval/     pure derivation-DAG evaluation
│   ├── hash.rs        BLAKE3 input-hash calculus (length-prefixed, sorted fields)
│   ├── graph.rs       Plan / Merkle resolution / topo order / cycle detection
│   └── memo.rs        L0 closure-guarded name lookup + L1 session memo
│                      + L2 id-keyed store presence + L3 remote derivation-index tier
├── avm-exec/     Sprint 3 / Sprint 9 / Sprint 10 executor & verifiers
│   ├── cell_builder.rs re-exports avm_manifest::cell_builder (AVCE -> `.avm` v3, `data_start`)
│   ├── object_avce.rs  ELF64 `ET_REL` -> AVCE v3 (`STT_FUNC` + reachable `.rodata`/`.data.rel.ro`)
│   ├── verify.rs       AArch64 LFI cell verifier (`LFI-4003`: text `0..data_start`, BTI, branches, copies)
│   ├── elf_audit.rs    Android Bionic / prefix ELF role & `p_align >= 0x4000` audit (§11.4)
│   ├── loader.rs       Cedar Execute / Call:<symbol> + `load_with_bti` (`LFI-4002`) + `verify_cell` (`LFI-4003`)
│   ├── runner.rs       Cedar-gated, `unshare` + probed `pivot_root` + `memfd` builder/executor spawn
│   ├── builder.rs      prefix-aware `stdenv.build` derivation executor (`§9.13`/`§11`)
│   ├── linker.rs       relocations against hot-store cells (`Arm64Call`/`AdrPrelPgHi21`/`AddAbsLo12Nc`/`Prel32`, x86 PC32)
│   └── bin/            `lfi-verify` (`--selftest`, `--dump-text`, `--emit-fixtures`), `avce-from-object`
└── avm-cli/      `avm-pkg` binary: init, put, get, stat, store-stats, hot-stats,
                  gc, drv-hash, eval, build, push, pull, load, hot-bench, serve, pack-repo, deploy, claim, install
```

Also in this tree but not part of this plan's surface: `avm-virtio` and
`avm-vmm` (VMM/device integration), and the Cranelift helper
`safestos/cranelift/src/bin/cps2cell.rs`, which `avm-pkg build` spawns
(spec §6.2 workspace separation: a process, not a linked crate).

Bootstrap recipes live as `stdlib/pkg/{Derivation,Stdenv,Bootstrap}.au*`;
the totality pass shipped as a flat `lib/Totality.ml` — see §2 and §4.8.

## §2 Task status

| spec task | status | evidence |
|---|---|---|
| 1.1 FastCDC chunker | **done** | `chunker.rs`; 64 MiB single-byte mutation acceptance in the default suite |
| 1.2 Packfile engine & manifests & LZ4 | **done** | `engine.rs` + `compression.rs`; roundtrip, dedup, reopen, GC tests |
| 1.3 ML-DSA-65 signatures | **done** | `crypto.rs`; manifest v4, sign/verify/tamper/wrong-key/unsigned-fails-closed tests; legacy v1–v3 Ed25519 encodings parse but are refused at verify with a migration message |
| 1.4 Ephemeral hot store | **done** | `hot_store.rs`; LRU test, 2 GiB/1 GiB zero-writeback acceptance, and the two §3 latency rows (30 ns acquire, 6.5 ms 50 MB fault-in) |
| 2.1 Totality pass (OCaml) | **done** | `lib/Totality.ml` (rules 1–5), gated on `--pkg-totality=true` at `Compiler.ml` between linearity and derivation export; `test/TotalityTest.ml` 10/10; flag matrix: no flag/`=false` pass, `=true` rejects while (rule 1) and recursion (rule 2), `=yes` fails loudly; `lib/DerivAst.ml` export + `test/DerivAstTest.ml` 11/11 incl. the `totality` plan record; end-to-end plan: 4 seed derivations `proven`, byte-identical on rerun, `drv-hash` byte-stable |
| 2.2 Merkle DAG engine | **done** | `graph.rs` + `hash.rs`; declaration/dep/source/env order-independence, cycle detection |
| 2.3 Memoization engine | **done** | `memo.rs`; warm/cold/id-keyed-presence tests, the L0 closure-guarded name tier (§4.2) and the 5,000-node acceptance |
| 3.1 Capability-checked sandbox | **done** | `runner.rs`; Cedar refusal is a real `EPERM` before any process (test `missing_network_cap_connect_is_ephem`), namespace entry is probed not assumed (`Isolation`), plus `sandboxed_child_cannot_reach_outside` / `permitted_builder_sees_staged_inputs`. Live on both paths: `avm-pkg build --policy` judges the cell's own capability table and runs the compiler/cps2cell through the runner (`a_cedar_denied_build_dies_with_eperm_before_any_tool_runs`, §4.13); `avm-pkg load` gates the cell's own calls one by one and runs the image through the runner (`load_refuses_a_denied_call_by_name`, `load_links_and_runs_the_image_through_the_runner`, §4.14) |
| 3.2 Cranelift `.avm` cell builder | **done** | `cell_builder.rs` (AVMC layout, cell version 3 with a mandatory ML-DSA-65 trailer and a `data_start` boundary for the read-only data region; v2 cells without data still parse and execute, v1 parses for inspection but refuses verification) + `cps2cell` in the bridge; CLI `build` ingests AVCE (or spawns the helper for `.cps`) and stores the cell under its derivation. `build_and_verify_cell_layout`, `avce_roundtrip_and_bounds` |
| 3.3 Hot-store dynamic linking | **done** | `linker.rs`; `resolves_symbol_from_mapped_provider_cell`, and the refusal paths (`unresolved_symbol_is_a_hard_error`, `unsupported_reloc_kind_is_a_hard_error`) |
| 4.1 CLI | **done** | all 12 spec subcommands real: `build`, `push`, `pull` wired in `main.rs`, plus `load` (the cell loader, §4.14) and `hot-bench` for the two latency rows (22 CLI tests, including the loopback-remote paths, both probe modes, `--require`, the CI smoke gate, and the shipped policy fixtures) |
| 4.2 Bootstrap package set | **done** | `stdlib/pkg/Bootstrap.aum` pins the four-recipe dependency graph (`bootstrap_seed` → `musl` → `busybox`/`hello`), `Stdenv.aum` the builder, and each recipe's real source-cell identity (tcc 0.9.27, musl 1.2.5, busybox 1.36.1, hello 2.12; ingested, round-tripped, and exported into plan.json with `totality: proven` — §3, §4.10). Hermetic test `avm-cas/tests/bootstrap_recipes.rs` parses the module, checks the four pinned ids are distinct 32-byte identities, exercises the name+version+content contract on generated payloads, and (ignored, real data) hydrates each pinned cell and compares it to its tarball |
| 5.1 Remote S3/REST sync | **done (HTTP shape)** | `remote.rs`; missing-only push/pull, tampered-cache rejection, fail-closed manifest order; CLI `push`/`pull` and `eval --remote` (L3). SigV4/TLS deferred (§4.11) |
| 5.2 Memory-pressure stress | **done (as spec'd shape)** | 2 GiB mapped vs 1 GiB budget acceptance, `--ignored` release test |
| 5.3 Benchmarks vs Nix | **done** | 1,000-node warm evaluation **4.33 ms** vs `nix-instantiate --eval --strict` **36.68 ms** (and **48.31 ms** for `nix-instantiate`); 10 one-byte rebuilds of a 1 MiB payload occupy **1.77 MB** vs Nix's **10.49 MB**. Method and caveats in §4.12 |

## §3 Acceptance measurements (this host, 2026-10-17; Nix rows 2026-11-18)

| criterion (spec §5) | target | measured | verdict |
|---|---|---|---|
| FastCDC dedup, minor source patch | ≥ 85 % chunks reused | **98.8 %** (79/80 on a 4 MiB payload, 1-byte edit) | pass |
| CDC resync, 64 MiB single-byte mutation | > 95 % chunks match | **99.9 %** (1218/1219 chunks kept, 1219 chunks ≈ 54.5 KiB avg) | pass |
| Warm evaluation, 5,000-node DAG | < 20 ms | **10.87 ms** store-warm / **2.07 ms** session-warm (release) | pass |
| Hot-store eviction, 2 GiB cells vs 1 GiB budget | 0 bytes cold writeback | pack sizes **and** mtimes byte-unchanged across the hydration/eviction storm; LRU victims dropped; every cell still reconstructible | pass |
| Hot cell acquire (fast path) | < 1 µs | **30–51 ns** mean over 100,000 acquisitions of a resident cell across runs (map hit + LRU tick + `Arc` clone only; no evictions) | pass |
| 50 MB evicted-cell fault-in | < 15 ms | **6.5 ms** median of five (6.46–6.51 ms across runs; samples 5.8–7.2 ms), after a prime pass; hydration only, cold pages warm | pass |
| Warm evaluation, 1,000-node DAG, **vs Nix** | < 20 ms and faster than Nix | **4.33 ms** median of 7 (3.03–4.79) vs `nix-instantiate --eval --strict` **36.68 ms** (34.20–41.37, **8.5×** slower) and `nix-instantiate` (evaluation + `.drv` writes) **48.31 ms** (43.17–62.75, **11.2×**) | pass |
| Disk after 10 minor rebuilds, **vs Nix** | no full-copy growth per rebuild | 1 MiB payload, one byte changed per version: store grows **1.05 MB → 1.77 MB** (78.6 KiB per rebuild, **92.3 %** of rebuild bytes reused), vs Nix's **10.49 MB** (10 full 1 MiB nars, no chunk reuse) — avm-pkg uses **83.1 % less** | pass |
| Capability gating (`EPERM` w/o `NetworkCap`) | blocked at type + OS level | **live build path**: `build --policy` on a policy that does not permit `Execute` exits 1 with `EPERM: capability denied for action Execute` and no builder process exists (a marker-writing stand-in compiler never runs; nothing is recorded in the store); the permit control reaches the compiler, so the refusal is Cedar's. A permitted build's compiler runs in the granted namespaces, where an outbound connect finds no route (`sandboxed_child_cannot_reach_outside`). **Live load path**: `avm-pkg load --policy` asks `Execute`, then one `Call:<symbol>` per declared import, against the cell's own table — a cell that may run but may not call `au_alloc` exits 1 with `EPERM: capability denied for action "Call:au_alloc"` before relocation, and the permit control links the image and runs it through the runner | pass (both paths; the loader's executor is named by the caller, §4.14) |
| Language totality | 100 % of unbounded constructs rejected at compile time | **pass for the shipped v1 rule set** (while / call cycles / foreign, embed, fptr): rejected at compile time under `--pkg-totality=true` — red probe `BadDrv.aum` (`rule 1`) leaves `rotten` absent from plan.json, control without the flag compiles and records `unproven` | pass |

Suite: `cargo test --workspace` → **424 passed, 0 failed, 6 ignored**, exit 0
(2026-12-20 CI log on `5a1bf745d`: 424 passed / 6 ignored / 0 failed over 22
binaries; the per-binary split below is the 2026-12-16 measurement, seven
tests fewer. 2026-12-16 run on this checkout: the LFI L4 verify work since the
2026-12-15 measurement of 408 added four tests in `avm-exec`; the
LFI ring-page and tick work since the 2026-12-14 measurement of 401
added seven tests in `avm-exec`, `avm-pkg` and `avm-manifest`; at that
measurement `e2da074c9` had
removed three `avm-exec` builder tests, and the channel, evidence and
`avm-cli install` work added seven, so the figure was back at the 2026-12-12 number; it was 392 at the
2026-12-10 measurement, and 199 at the 2026-11-27
measurement below, and the Sprint 6 hardening added 16 tests and
Sprint 7's manifest/trait seams added 8 — see §9.2 and §9.3. Earlier runs:
158 after Sprint 6, 142 on 2026-11-26 (avm-vmm had gained the `EINTR`
retry test), 141 on 2026-11-21, 137 on 2026-11-18. Per test binary now
(22 of them):
avm-cas 71, avm-cli 72 (the `avm_pkg` binary), avm-exec 111 + its
`avce_from_object` binary 4, avm-manifest 46, avm-eval 25, avm-virtio 19,
avm-vmm 29, avm-termux 9, the ten `pack_*` suites 37, and the
`bootstrap_recipes` binary (1 passed, 1 ignored); `lfi_verify` and
`termux2avm` run no tests yet and still report `ok`;
(re-measured locally on Linux `aarch64` 2026-12-20 with the Nix store
`bash`/`gnutar` first on `PATH`: **424 passed, 0 failed, 6 ignored**, matching
CI and the per-binary counts above, which sum to 424. Without those store tools
on `PATH` the same run read 417 passed / 7 failed: the hermetic root bound
`/usr/bin/sh` and `/usr/bin/tar`, which need `/lib/ld-linux-aarch64.so.1`,
not `/nix/store`, so the 7 hermetic-root tests failed on this host);
the six ignored
are the heavy/timing acceptances: hot-store ×4, the 5,000-node warm-eval,
and the real-payload Bootstrap round trip, each exercised separately in
release mode per the commands below). The CLI suite covers
`build` (signed cell, derivation + closure from `--plan`, refusal without
`--sign`/`--drv`, and the Austral-source path against a stand-in compiler
that records its argv: the CPS/plan/totality flags, the emitted plan's
identity + closure, `--no-totality` omitting the pass, and a compiler
failure reported verbatim), `push`/`pull` against a loopback REST cache
(first push sends every chunk, a second sends 0; a fresh pull fetches
exactly the missing chunks and the bytes round-trip), `eval --remote` (L3
reports `base` while L2 stays empty) and the L0 path end to end (a built
cell is adopted under its name; a patched source makes the record stale
and the evaluation falls back to hashing). The loader is covered at both
levels: `avm-exec`'s four tests check the `EPERM` ordering, the per-symbol
refusal, the runtime-table link (and its hard error when the table is
empty), and that the executor sees the image with a scrubbed environment;
the CLI's two cover the same through `cmd_load`, including the "no
`--policy` is a usage error" rule.

**Re-run 2026-11-21.** The two gates above were re-run on this checkout
(`nix develop "git+file://$PWD#ocaml" -c cargo test --workspace`): 141
passed, 0 failed, 6 ignored, exit 0, and `avm-pkg hot-bench --require` on
the release build exited 0 with `acquire_mean_ns` **79.2** (100,000
acquisitions, 0 evictions, `acquire_under_1us`) and `fault_in_median_ms`
**14.90** (12.80–20.21 over five, `fault_in_under_15ms`) for the 50 MB
fault-in. Both rows still hold, but the fault-in row sat at 97 % of its
15 ms bound and is 2.3× the 6.5 ms median the 2026-10-17 row records, so
that figure is the dated measurement it says it is, not a current one. The
six `#[ignore]`d acceptances also ran together in release mode
(`--ignored --test-threads=1`, `AVM_HOT_DIR=/dev/shm`, exit 0): the
2 GiB-over-1 GiB and 10 GiB-eviction zero-writeback rows, the hot-store
latency pair, the 5,000-node warm evaluation and the real-payload bootstrap
round trip; they print their numbers only under `--nocapture`, so the rows
above keep their dated figures. The
suite has to be run inside the dev shell on this host: the rustup `cc` shim
points at a garbage-collected store path
(`…-rustup-1.29.3/nix-support/ld-wrapper.sh`), so a bare `cargo test` fails
at link time with exit 127 and never reaches a test binary.

The four heavy hot-store acceptances ran together in **4.93 s** (release,
`--test-threads=1`, `$AVM_HOT_DIR=/dev/shm`): 2 GiB mapped over a 1 GiB
budget with every cold pack byte- and mtime-unchanged, 10.19 GiB churned
through a 64 MiB budget (326 evictions, 41 rounds) with the same
zero-writeback proof, and the two latency rows above.

**End-to-end `build`, measured on this host (2026-11-17).** With the
bridge built (`make bridge`, 7m33s) and the existing `./austral` binary:

```sh
LD_LIBRARY_PATH=$PWD/safestos/cranelift/target/release \
AVM_AUSTRAL=$PWD/austral \
AVM_CPS2CELL=$PWD/safestos/cranelift/target/release/cps2cell \
./safestos/pkg/target/debug/avm-pkg --store /tmp/avm-e2e/store build \
  stdlib/pkg/Derivation.aui,stdlib/pkg/Derivation.aum \
  stdlib/pkg/Stdenv.aui,stdlib/pkg/Stdenv.aum stdlib/pkg/Bootstrap.aum \
  --for hello --name hello --version 2.12 --sign <seed-hex32>
```

produced a **6,632-byte** cell (`4 functions`, `1 import`, `64
relocations`, x86_64) stored as manifest
`bfcb5723…0f3b66` with `drv_hash 4ca0d69d…f35d23cf` and closure
`1f71fb11…5e0ed3be`; `stat` shows both hashes, `get` returns the cell
byte-exactly through the hot store (`cmp` clean), and `eval plan2.json
hello` reports `closure_hits:["hello"]` with `visited:[]` — the stored
build is adopted without re-hashing the derivation.

**Bootstrap payloads, measured (2026-11-18).** The four source tarballs
were fetched over TLS at the versions `Bootstrap.aum` names, ingested with
`avm-pkg put <tarball> --name <pkg> --version <ver>`, and then hydrated
back out of the store and compared byte-for-byte with the tarball's
sha256 — all four match:

| recipe | tarball (upstream sha256) | store cell |
|---|---|---|
| `bootstrap_seed` (tcc) | `tcc-0.9.27.tar.bz2` (`de23af78…ceb9c`) | `7dc71ad0…0609fa` |
| `musl` | `musl-1.2.5.tar.gz` (`a9a118bb…c75e4`) | `0a42487e…75967f` |
| `busybox` | `busybox-1.36.1.tar.bz2` (`b8cc24c9…de314`) | `a366c85f…3baf27` |
| `hello` | `hello-2.12.tar.gz` (`cf04af86…bad0ab`) | `a9ea00d9…b6a1f6` |

Recompiling the recipes with `--emit-derivations --pkg-totality=true`
yields a plan.json whose four entries carry those `sources` and
`totality: proven`; `avm-pkg drv-hash plan.json hello` resolves the chain
(`81ad6f11…9a495` for `hello`; it moved when `hello` gained its `busybox`
build dependency in §9.14). The tarballs live in `target/pkg-sources/`
and the populated store in `target/pkg-store/` (both git-ignored); the
cell digests are reproducible from the `put` commands because the
identity covers name+version+content. Checked, not assumed: repeating the
four `puts` into a **fresh** store printed exactly the four digests pinned
in `Bootstrap.aum` — re-measured 2026-11-18 on a store rebuilt from scratch
by the commands below, where the four upstream `sha256sum`s also match the
prefixes above (`de23af78…`, `a9a118bb…`, `b8cc24c9…`, `cf04af86…`). The
`#[ignore]`d acceptance fails loudly with `NOT COVERED (never a pass)` when
those payloads are absent, rather than returning: a returning test is
reported `ok` by the harness, which would record an unrun check as a pass.

**Identity moved with the ML-DSA migration (re-measured 2026-12-08).** The
post-quantum signature change made the manifest format part of the unsigned
encoding (`FORMAT_V4`), which moves every cell identity in the store, so the
four `sources` recorded above on 2026-11-18 stopped resolving and the chain
stopped at its first stage with `source 55b85fce… not found` (run
`47999517834`, step 13). The four tarballs still match their upstream
`sha256` pins (`de23af78…`, `a9a118bb…`, `b8cc24c9…`, `cf04af86…`), and
ingesting them into two fresh stores printed the same four identities each
time — `7dc71ad0…0609fa`, `0a42487e…75967f`, `a366c85f…3baf27`,
`a9ea00d9…b6a1f6` — which are the values `Bootstrap.aum` named then.

**Identity moved again with the packaging change (re-measured 2026-12-14).**
The four upstream `sha256` pins still hold (`de23af78…`, `a9a118bb…`,
`b8cc24c9…`, `cf04af86…`), the four tarballs were re-fetched and hashed, and
two fresh stores printed the same four identities each time — but none of them
was the pinned one, so the chain stopped at its first stage with
`source 7dc71ad0… not found` (run `49240389338`, step 13). The `#[ignore]`d
`real_bootstrap_payloads_resolve_and_round_trip` reproduced that with the real
payloads in `target/pkg-sources` and `target/pkg-store` before the re-pin and
passes after it. `Bootstrap.aum` now names `d68aa181…7e7db6` (tcc),
`3fcd1907…dbcb39` (musl), `dc1d7523…29b757` (busybox) and `e6e7a109…0281ff`
(hello).

```sh
# from the repo root
mkdir -p target/pkg-sources target/pkg-store
# tcc is savannah-only upstream. Two of savannah's own mirrors carry the same
# file and were checked against the pinned sha256 on 2026-12-02, when
# download.savannah.gnu.org itself was answering 502/504:
#   https://ftp.acc.umu.se/mirror/gnu.org/savannah/tinycc/tcc-0.9.27.tar.bz2
#   https://www.mirrorservice.org/sites/download.savannah.gnu.org/releases/tinycc/tcc-0.9.27.tar.bz2
curl -sSL -o target/pkg-sources/tcc-0.9.27.tar.bz2 \
  https://download.savannah.gnu.org/releases/tinycc/tcc-0.9.27.tar.bz2
curl -sSL -o target/pkg-sources/musl-1.2.5.tar.gz \
  https://musl.libc.org/releases/musl-1.2.5.tar.gz
curl -sSL -o target/pkg-sources/busybox-1.36.1.tar.bz2 \
  https://busybox.net/downloads/busybox-1.36.1.tar.bz2
curl -sSL -o target/pkg-sources/hello-2.12.tar.gz \
  https://ftp.gnu.org/gnu/hello/hello-2.12.tar.gz
A=safestos/pkg/target/release/avm-pkg
$A --store target/pkg-store init
$A --store target/pkg-store put target/pkg-sources/tcc-0.9.27.tar.bz2     --name tcc     --version 0.9.27
$A --store target/pkg-store put target/pkg-sources/musl-1.2.5.tar.gz      --name musl    --version 1.2.5
$A --store target/pkg-store put target/pkg-sources/busybox-1.36.1.tar.bz2 --name busybox --version 1.36.1
$A --store target/pkg-store put target/pkg-sources/hello-2.12.tar.gz      --name hello   --version 2.12
LD_LIBRARY_PATH=$PWD/safestos/cranelift/target/release ./austral compile \
  stdlib/pkg/Derivation.aui,stdlib/pkg/Derivation.aum stdlib/pkg/Bootstrap.aum \
  --target-type=c --no-entrypoint --output=target/pkg-sources/bootstrap.c \
  --use-cps-jit --allow-all --emit-derivations=target/pkg-sources/plan.json \
  --pkg-totality=true
```

Reproduce every number:

```sh
./examples/nix-pkg/run.sh          # Nix→AustralVM pairs: verify, package, execute
cd safestos/pkg
cargo test --workspace                                            # 142 passed / 6 ignored
AVM_HOT_DIR=/dev/shm CARGO_NET_OFFLINE=true \
  cargo test --workspace --release -- --ignored --test-threads=1  # all heavy/timing acceptances (hot-store ×4 + warm-eval + bootstrap payloads)
cargo test -p avm-cas  --release minor_edit   -- --nocapture      # 98.8 % dedup
cargo test -p avm-cas  --release acceptance_64mib -- --nocapture  # 99.9 % resync
cargo test -p avm-eval --release -- --ignored warm_eval --nocapture  # 10.9 ms / 2.1 ms
AVM_HOT_DIR=/dev/shm cargo test -p avm-cas --release \
  -- --ignored hot_acquire_under_1us --nocapture                    # 30–51 ns
AVM_HOT_DIR=/dev/shm cargo test -p avm-cas --release \
  -- --ignored fault_in_50mb --nocapture                            # 6.5 ms
AVM_HOT_DIR=/dev/shm ./target/release/avm-pkg hot-bench             # both rows as JSON
# Nix comparison (§4.12); target/nixbench is a generated, git-ignored dir:
python3 scripts/nixbench-fixtures --storage                             # regenerate (not on PATH in a bare shell)
./target/release/avm-pkg eval target/nixbench/plan1000.json n999    # 4.3 ms
nix-instantiate --eval --strict target/nixbench/graph1000.nix       # 36.7 ms
```

**Re-run on the merged tree (2026-11-22).** Every command above was run
again on `ec115e21` (the merge of `b3c78130` with `origin/master`), with
`austral` rebuilt from the merged `lib/` first (`make all` under `nix
develop "git+file://$PWD#ocaml"`) and the release bridge still
`check-bridge-fresh`-clean. Results, all measured rather than carried
forward:

* `cargo test --workspace` — **142 passed, 6 ignored, 0 failed**
  (31 + 1 + 23 + 22 + 17 + 19 + 29); avm-vmm gained the `EINTR` retry test on
  2026-11-26.
* `hot-bench --require` — exit 0, `acquire_mean_ns` **30.98** (0 evictions,
  `acquire_under_1us: true`), `fault_in_median_ms` **6.4867**
  (`fault_in_under_15ms: true`), inside the 30–51 ns and 6.5 ms rows.
* `--ignored --test-threads=1` — all six acceptances `ok` (the four
  hot-store rows in 4.65 s; `real_bootstrap_payloads_resolve_and_round_trip`
  `ok` against `target/pkg-sources` + `target/pkg-store`), exit 0.
* OCaml side: `make test` exit 0 — 163 test cases across 18 suites, plus
  the drift controls, each failing on exactly the mutated row it targets
  (`[FAIL] Phase D: …` / `holds`), with the real tree at 171 passed, 4
  gap, 0 failed.
* `./examples/nix-pkg/run.sh` — exit 0: **14 pairs, 13 equivalent, 1
  different (`precedence`, the declared mismatch), 0 errors**; all 14 packaged
cells execute to their expected values (`arith` 20 … `neg` −2), and the
negative control (`41 -> 42` reported different) exits 1.
* Bootstrap `put`s into a **fresh** store (`/tmp/avm-fresh-store`) printed
  `55b85fce…e4da11`, `40532f98…bfcad3`, `bf28e188…9876d`, `3321eda4…04f1` —
  the four digests then pinned in `Bootstrap.aum`, byte-identical at that
  measurement (the ML-DSA migration moved every store identity since — see
  §3's 2026-12-08 re-measurement).
* The §3 `build` command reproduces `drv_hash 81ad6f11…9a495` (the
table's `hello` plan hash, after `hello` gained its `busybox` dependency in
§9.14). Its output cell is now **11,160 bytes**
(`1 chunk`) against the 6,632 bytes recorded 2026-11-17: the CPS/JIT path
changed since (memory opcodes lowered from source, the `uk_*` kernel
symbols registered), so the size row is a dated measurement, not a
constant. The new cell stores and hydrates through the hot store
(`get -o` wrote 11,160 bytes).
* Nix comparison (§4.12), median of 7, this host idle: `avm-pkg eval`
  **5 ms**, `nix-instantiate --eval --strict` **35 ms**, plain
  `nix-instantiate` **51 ms** — the recorded 4.3 / 36.7 / 48.3 ms hold
  within run-to-run noise, and the ratio is ~7–10×.
* Storage row: ten 1 MiB versions differing in one byte, `avm-pkg put`
  grew the store **1,504,379 bytes total** (first copy + 9 × 49.5 KiB),
  `nix-store --add` produced **10,486,880 nar bytes** (one full nar each) —
  ~7×, the direction the 2026-11-18 row recorded (then 78.6 KiB per
  rebuild).

**Offline-cache caveat (2026-11-17).** `CARGO_NET_OFFLINE=true` now fails
before compiling anything: `ar_archive_writer v0.5.3` (a transitive
dependency of `psm`, pulled in through Cedar) is absent from this machine's
crate cache, so the suite was run without the flag. The workspace still
adds no new registry dependency — the CLI's `avm-exec` is a path dep, and
`ed25519-dalek` is the already-cached dev-dep.

## §4 Design decisions and deviations

**4.1 In-house FastCDC, not the `fastcdc` crate.** The crate is not in this
machine's offline cargo cache; the algorithm is fully specified by its
acceptance test instead. The gear table is SplitMix64-derived from the
fixed seed in `chunker.rs` (`GEAR_SEED`) and pinned by a test, so the
chunking is reproducible across builds — a deliberate, store-format-level
constant. Chunk digests are BLAKE3 of the *plaintext*, per spec §3.2.

**4.2 The name-keyed tier is closure-guarded, not bare (the spec's shape
made sound).** The spec says: *if a derivation hash exists in avm-cas, skip
traversing its sub-dependencies.* Adopting a stored id under a **name**
alone is unsound: edit a source, keep the name, and warm evaluation returns
a different target id than cold evaluation — a referential-transparency
violation that would poison every downstream derivation. Shipped (2026-11-17):

* **L2 stays id-keyed.** After a node's id is computed the store is asked
  `contains_id(id)`; hits are `store_hits` — the tier that skips *builds*.
* **L0 is the safe name-keyed tier.** A manifest written by `build --plan`
  records an input-**closure digest** beside `drv_hash`: BLAKE3 over the
  node's local fields plus its dependencies' *(name, closure)* pairs,
  recursively (`avm_eval::calculate_closure_digest`, computed by
  `Plan::closure_digest`). Warm evaluation computes the plan-side closure
  for a node and adopts the stored id **without descending into the
  subtree** only on an exact match. The contract that makes it sound is
  one-directional: `closure(a) == closure(b) ⇒ id(a) == id(b)` (induction
  over the subtree; the converse is never claimed, so a stale closure can
  only fail to match). A patched source, env pair, version, or dependency
  moves the closure and the node falls back to hashing.

Manifest format 2 carries the optional field; format-1 files still decode
and keep their byte-identical identity encoding (a `Manifest` remembers the
format it was read as), so existing stores stay valid — and a format-1
manifest has no closure, so it can never serve as an L0 hit. The honest
limit: the guard's own closure computation walks the subtree (one hash per
node). What L0 skips is the dependency-id chain and the per-node
memo/store bookkeeping, not the plan walk; a true traversal skip would
need ids carried in the plan (a lock file), which the spec does not define.

**4.3 Hot store backing: one anonymous mapping, frozen read-only (2026-11-17).**
Hydration reserves `total_size` bytes with `memmap2`'s **safe**
`MmapMut::map_anon`, fills the pages from the cold store, then freezes them
with the safe `make_read_only`. There is no backing file: eviction is a pure
drop, zero writeback holds by construction, no scratch file can leak, and
the mapping is page-aligned (4 KiB asserted). Contract kept: page-aligned,
zero writeback on eviction, cold store untouched; `$AVM_HOT_DIR` is now the
store's scratch/accounting directory (`hot-stats`), not a hydration target.

This replaces the earlier "tempfile + `MAP_PRIVATE` + immediate unlink"
design, chosen at the time to avoid an extra unsafe site. The first real
measurement of the spec's 50 MiB fault-in row showed that design at
**16.1 ms** median against a 15 ms target: the scratch write through
`write_all` was the floor (~15 ms for 50 MiB; parallel `write_all_at` did
not help, tmpfs serializes the copy). Writing through a mapping instead
measured ~6 ms, so the scratch file is gone — and with it the subsystem's
only `unsafe` block, since both `map_anon` and `make_read_only` are safe
APIs. Spec §6.3 is now satisfied by having zero `unsafe` in `pkg/`.
A second fix came with it: chunk reads go through
`ChunkStore::for_each_chunk`, which opens each packfile once and reads each
chunk with one positional read (the per-chunk `open`/`seek`/3-read shape
was measurable syscall overhead), while handing each decoded chunk straight
to the caller instead of retaining the cell in a `Vec<Vec<u8>>` (retention
cost a page fault per fresh page and was slower than streaming).

Profiling the remaining ~6 ms (2026-11-18) split it as: index lookup +
mapping reservation ~0.08 ms; one single-threaded read+decompress+verify
pass over the cell 11.8–12.5 ms (so the 16-way split is worth ~2×); a
single-threaded 50 MiB memcpy into a fresh mapping 10–14 ms (page faults
dominate); full parallel hydrate 5.0–6.0 ms. That rules out the obvious
next step: an interleaved A/B of “decompress into a `Vec`, then memcpy into
the mapping” against “decompress and verify directly in the mapping”
(added, measured, then reverted) showed **no** difference — 5.62/5.75 ms,
6.24/6.11 ms, 5.66/5.70 ms for old/new — because the copy overlaps other
workers' reads and faults rather than adding serial time. Hydration is
memory- and fault-bound, not copy-bound, so the plain `for_each_chunk`
path stays (no unmeasured code shipped).

**4.4 Determinism everywhere (spec §6.4).** Manifests and the chunk index
encode through fixed-order canonical binary (hand-rolled, bounds-checked),
never through unordered iteration; GC compacts in sorted-digest order;
plans iterate `BTreeMap`s; env/sources/deps are sorted before BLAKE3. The
test `declaration_order_is_irrelevant` and `drv-hash` byte-stability pin
it. Identity excludes the signature, so signing never moves a cell's hash.

**4.5 Compression split as spec'd; zstd deferred with the remote.** LZ4
(size-prefixed) for local packs, STORE fallback for incompressible chunks;
zstd level 3/19 was scoped by the spec to cold/remote archival (Sprint 5)
and is not stubbed — an unknown codec id fails loudly at decode.

**4.6 Offline dependency set.** blake3, dashmap, ed25519-dalek, lz4_flex,
memmap2, tempfile, serde/serde_json — all already in the machine's cargo
cache; no network was used (`CARGO_NET_OFFLINE=true`), and the workspace
carries its own `Cargo.lock`.

**4.7 CLI honesty (spec §6).** Every subcommand is now wired, and the
refusal paths that remain are input-shaped, not stubs: `build` refuses
without a signature seed or a derivation identity, and without a runnable
`cps2cell` for `.cps` input it names the helper it looked for and how to
build it. `hot-stats` reports budget/hot-dir/scratch and says plainly that
live residency is per-process (the CLI hydrates and exits), rather than
inventing a number.

**4.8 Totality scheduling + plan record (release contract).** The v1
checker is heuristic (rules 1–5 are sound over-approximations: they reject
what they cannot *prove* bounded), so the requirement is scoped — the
relaxation lives at exactly one place, the `if !pkg_totality` call in
`Compiler.ml` immediately after linearity and before derivation export.
Nothing else runs it: ordinary typechecking is untouched (probe matrix:
no flag / `=false` → rc 0; `=true` → rules 1–2 reject; bare spelling still
works; `=yes` fails loudly), the liquid totality gate only examines
pragma-carrying functions, and `lib/Linear/` was never touched (spec §6.2).
Flag default is off in both the parser and `Compiler.pkg_totality =
ref false`. Running with `--pkg-totality=true` *selects* the compilations
into the vetted non-recursive set; everything not selected leaks into the
plan deterministically: `DerivAst` stamps each derivation
`"totality": "proven" | "unproven"` (pure function of invocation + module,
byte-identical reruns, last declaration of a name wins the merge, v0 plans
without the field decode as `unproven`, unknown values fail loudly).
`avm-eval::Derivation` carries the same record (`Option<Totality>`,
`is_proven()` false for absent) and deliberately keeps it **out of** the
Merkle id calculus, so recording status never re-hashes a plan — pinned by
`plan_totality_record_is_kept_but_never_rehashes`. Deviation from the
spec: the pass lives at flat `lib/Totality.ml`, not `lib/Pkg/Totality.ml`
(`lib/dune` uses an explicit module list; a subpackage would need its own
stanza for no gain). Non-goal per the contract: no per-`.aum` caches —
plan.json is the only carrier of this information.

**4.9 CLI completion (2026-11-17).** `build`, `push`, `pull` are wired to
the subsystems that already existed; nothing is stubbed. `build` accepts
Austral sources (`mod.aum`, or `mod.aui,mod.aum` — one or more, imports
listed *before* their importers because that is the order the compiler
resolves modules in), `.cps` IR, or an `.avce` container. For sources it
runs the compiler as
`austral compile … --target-type=c --no-entrypoint --use-cps-jit
--allow-all --emit-cps=… --emit-derivations=… [--pkg-totality=true]`
(flag, env `AVM_AUSTRAL`, or `austral` on `PATH`), takes the identity and
closure from the emitted plan (or `--plan`/`--drv`), converts the CPS with
`cps2cell` (flag, `AVM_CPS2CELL`, or `PATH`; a separate process, so the
pkg workspace keeps its pure-crate separation), requires an explicit
`--sign` seed (the cell trailer is mandatory), and stores the cell under
`drv_hash`. The totality pass runs by default and its record is reported;
`--no-totality` opts out and reports `unproven`.

Two recorded limits of the current compiler surface: `--emit-cps` names a
single path and each module with functions overwrites it, so a
multi-module build's cell carries the function bodies of the **last**
module that defines functions (list the target module last); and a module
that defines no functions at all emits no CPS (`build` says so instead of
storing an empty cell). `push` uploads only the chunks the cache lacks (one
`POST /chunks/missing` round-trip) then the manifest; `pull` fetches the
manifest first *without persisting it* (new `Remote::fetch_manifest`)
because its chunk list is what the missing-only fetch needs, then
installs it only after every chunk is present — `put_manifest` stays the
fail-closed gate. `eval --remote` asks one `HEAD /manifests/<id>` per plan
node and reports L3 hits separately from L2, with ids bit-identical
whichever tier answers. `build --plan` also records the input closure, so
the cell can serve as an L0 hit later (§4.2); the manifest format moved to
2 for that optional field, and format-1 files remain readable with their
original identities.

**4.10 Bootstrap recipes pin the graph and their payloads.**
`stdlib/pkg/Bootstrap.aum` declares the four seed `Derivation` constants,
their literal dependency edges, and each recipe's source-cell identity.
The digests are the manifest identities `avm-pkg put` printed for the four
upstream tarballs at the versions the recipes name (tcc 0.9.27, musl
1.2.5, busybox 1.36.1, hello 2.12), and the digest covers
name+version+content, so re-ingesting with the same name and version
reproduces it exactly. Every digest was hydrated back out of the store and
its bytes compared to the tarball's sha256 (all four match), and the
recipes compile to a plan.json whose entries carry those sources and
`totality: proven`. What the recipes still do not do is *execute* the
builders: `stdenv.build` is pinned by name, and the sandbox runner is
exercised separately (§4.7).

**4.11 Remote transport is plain HTTP for now.** The REST protocol maps
1:1 onto S3 object verbs, but TLS/SigV4 are deferred as client features:
the client is built without TLS and the acceptance tests run against a
loopback mock. (The earlier recording said this machine had no egress;
that stopped being true — the bootstrap payloads and the Nix comparisons
were downloaded — but it does not change the client's feature set.) A
pull re-verifies every chunk digest and the manifest identity before
anything reaches the store, so a lying cache is refused rather than
trusted.

**4.12 The Nix comparison (task 5.3), method and what it does not say.**
Nix 2.34.9 on the same host, warm file cache, median of 7 whole-command
runs. *Evaluation:* `target/nixbench/plan1000.json` is a 1,000-node chain
(`n0` … `n999`, each depending on the previous) fed to `avm-pkg eval
… n999`; the Nix side is `target/nixbench/graph1000.nix`, the same chain as
`builtins.derivation`s (each taking the previous `outPath` in its
environment), evaluated with `nix-instantiate --eval --strict` and, to
include the `.drv` writes a real build performs, plain `nix-instantiate`.
Both numbers are end-to-end process wall time, so each includes its tool's
startup; the derivation hashes and the memo table are not run in
isolation. The builders are never executed (instantiation only), so this
measures evaluation, not compilation — which is what the spec's row asks
for. *Storage:* ten versions of one 1 MiB incompressible payload, one byte
changed per version, through `avm-pkg put` and — because a sandboxed Nix
rebuild needs a store bash this machine does not have staged for that
purpose — `nix-store --add` of the same ten files. Both measure the same
property: what one 1 MiB output version costs to keep. Nix's answer is one
full nar per version (10,485,760 bytes; its store does not deduplicate
file contents at chunk granularity), avm-pkg's is the first copy plus
78.6 KiB per rebuild (chunk reuse). The generated inputs live in
`target/nixbench/` and are not committed; `scripts/nixbench-fixtures`
emits them byte-reproducibly from one description (same arguments, same
bytes), and §3's commands *consume* them. `plan1000.json` is a
1,000-entry `derivations` list, `n_i` depending on `n_{i-1}` (synthetic
32-byte source digest = the index, `builder_symbol` `stdenv.build`);
`graph1000.nix` is a `let` chain of the same depth ending in `n999`, so
`nix-instantiate` writes the whole 1,000-path `.drv` closure (checked
with `nix path-info -r`, 1,000); `--storage` adds `storage/v0.bin` …
`v9.bin`, ten 1 MiB SplitMix64 payloads that differ in one distinct byte
per version (same-byte flips would return v2 to v0 and halve what the
stores must deduplicate). The 2026-11-22 re-run rebuilt both ad hoc from
this description; the generator was committed afterwards and reproduces
the eval fixtures byte-for-byte (the only difference from those ad-hoc
files is the trailing newline `plan1000.json` was missing).

**4.13 The live capability gate: what `--policy` actually enforces.**
`avm-exec`'s runner was written before anything called it: its Cedar check,
its probed `unshare` tiers and its scrubbed staging cwd were exercised only
by its own tests, so "a denied build dies with EPERM" was a library
property, not a CLI one. `build --policy <cedar.txt>` closes that gap
(2026-11-18):

* the cell's `--caps` table is parsed as Cedar entities and judged against
the policy *before* the input is read — the request is `Execute` on
  `Sandbox::"host"` for principal `Cell::"builder"`, i.e. the runner's own
  question;
* when the policy does not permit it, the command exits 1 with
  `avm-pkg: EPERM: capability denied for action Execute` and **no builder
  process exists** — the test's stand-in compiler writes a marker file and
  the marker is absent; nothing is written to the store either;
* when it does, the compiler and `cps2cell` are spawned *through* the
  runner: paths are made absolute (the child's cwd is now the staging
dir), the environment is scrubbed except `LD_LIBRARY_PATH` (the compiler's
  shared library is outside its loader's default path), and the child runs
  in whichever namespaces `Isolation::probe` measured. The test's control
  run uses the same fixture with a permitting policy and the compiler does
  run, so the refusal is the policy's, not a broken setup.

Deliberate limits, so the row is not over-claimed: (a) without `--policy`
there is no gate — a policy set cannot be guessed, and the CLI says so
rather than pretending; (b) a `--caps` table that is not Cedar entities
(`["net"]` in the older cells) is refused when a policy is present, since a
capability the authorizer cannot read is not an authorizable capability;
(c) this gates *builder* processes. Gating an executed cell's own calls is
the loader's job and still outstanding (§5 item 7).

Measured on this host with the real compiler, 2026-11-18:

```sh
printf '[{"uid":{"type":"ExecCap","id":"exec"},"attrs":{},"parents":[]}]' > /tmp/avm-caps.json
printf 'forbid(principal, action, resource);\n' > /tmp/avm-deny.cedar
LD_LIBRARY_PATH=$PWD/safestos/cranelift/target/release \
./safestos/pkg/target/release/avm-pkg --store /tmp/avm-e2e/store build \
  stdlib/pkg/Derivation.aui,stdlib/pkg/Derivation.aum stdlib/pkg/Bootstrap.aum \
  --for hello --sign <seed-hex32> \
  --caps /tmp/avm-caps.json --policy /tmp/avm-deny.cedar \
  --austral $PWD/austral --cps2cell $PWD/safestos/cranelift/target/release/cps2cell
# avm-pkg: EPERM: capability denied for action "Execute"        (exit 1)
```

Swapping only the policy for `permit(principal, action, resource);` and the
store path for a fresh one makes the same build succeed *inside* the
runner: 4 functions, 1 import, 76 relocations, `drv_hash 81ad6f11…` (the
same derivation as the ungated bootstrap export, §4.10; the id moved when
§9.14 made `hello` depend on `busybox`). The pair is the
row: the gate is the only difference between the two runs.

**4.14 The loader: gating a cell's own calls.** §4.13 fences the processes
that *build* a cell; a cell that is later loaded still has its own calls.
`avm-exec/src/loader.rs` and `avm-pkg load <cell.avm> --policy <cedar.txt>`
(2026-11-18) close that half:

* the cell is parsed from its own bytes and judged with **its own**
  capability table — nothing is read from a side file, so the table that
  ships inside the `.avm` is the table that decides;
* `Execute` is asked first, then **one request per declared import**
  (`Call:<symbol>`), deduplicated and sorted. Allowing one symbol is not
  allowing the others, and the refusal names the symbol:
  `EPERM: capability denied for action "Call:au_alloc"`, exit 1, thrown
  before any relocation is applied and before any process exists;
* only then is the image linked. `--resolve SYM=HEX` supplies the runtime
  symbol table a JIT hands its loader (`uk_*`/`uz_*` addresses); an import
  with no entry is the linker's hard "unresolved symbol" error, never a
  silent zero. `linker::link_with` is the new entry point that takes that
  table (owner definitions win, then provider cells, then externs);
* with `--exec <program>` the linked image is rendered to JSON, written to
  an anonymous `memfd` and handed to the program as `--image /dev/fd/<n>`
  (nothing is staged on disk), and the program is spawned **through the
  runner**: granted namespaces, scrubbed environment, staging dir as cwd,
  derivation hash in `AVM_IMAGE_DRV`. On a host with the pivot tier the
  child is also hermetic (a tmpfs root with only `/nix/store`, the staging
  dir, the program and its interpreter). The program is named absolutely
  for the same reason the gated build's tools are.

What it does *not* do, stated so nobody reads more into it: this crate has
no `unsafe`, so the loader never jumps into the cell's machine code itself —
the executor is the caller's program (a JIT, an emulator, a test harness),
and the property the loader enforces is that a forbidden call cannot be
reached, not that the executor is trustworthy. Multi-cell images are
and provider linking is part of the loader now: `load_with` takes
`--provider` cells, gates each by its own table, and `linker::link_cells`
relocates the whole image (§4.17). What remains the caller's job is the
mapping and the call — the executor that does that in this repo is
`examples/nix-pkg/exec-image.rs`.

Measured on this host, 2026-11-18, against the real bootstrap cell built in
§4.13 (4 functions, 1 import, 76 relocations):

```sh
printf 'permit(principal, action, resource);\nforbid(principal, action == Action::"Call:au_alloc", resource);\n' > /tmp/avm-deny-call.cedar
LD_LIBRARY_PATH=$PWD ./safestos/pkg/target/release/avm-pkg load /tmp/hello.avm --policy /tmp/avm-deny-call.cedar
# avm-pkg: EPERM: capability denied for action "Call:au_alloc"   (exit 1)
printf 'permit(principal, action, resource);\n' > /tmp/avm-allow.cedar
LD_LIBRARY_PATH=$PWD ./safestos/pkg/target/release/avm-pkg load /tmp/hello.avm --policy /tmp/avm-allow.cedar --base 0x400000 --resolve au_alloc=0x7f0000000000
# {"calls":["au_alloc"],"symbols":5,"text_bytes":4311,"spawned":false,…}
```

The same cell without `--resolve` reaches the link step and fails with
`unresolved symbol "au_alloc" (owner defines 4 symbol(s), providers supply 0,
the runtime table has 0)` — the call gate passed, the link honestly could
not. That is the shape of the whole feature: each question answers for
itself.

**4.15 Copyable policy fixtures (deny/allow).** The commands in §4.13 and
§4.14 used `/tmp` files; a reader should not have to reconstruct them. Four
files ship under `safestos/pkg/policies/`, and the CLI suite pins every one
of them (`shipped_policy_fixtures_parse_and_decide_what_they_say`), so an
example that drifts from its files goes red instead of misleading:

| file | what it says |
|---|---|
| `caps-exec.json` | Cedar entities: an `ExecCap` and a `NetworkCap` — the table shape a cell carries |
| `allow.cedar` | `permit(principal, action, resource);` — the control run |
| `deny-execute.cedar` | `forbid(…);` — refuses `Execute`, so the build never starts |
| `deny-call-au-alloc.cedar` | permits everything except `Action::"Call:au_alloc"` — the loader's per-call case |

The deny/allow **build** pair, run from the repository root (the second
command is the first with one flag changed):

```sh
LD_LIBRARY_PATH=$PWD/safestos/cranelift/target/release \
./safestos/pkg/target/release/avm-pkg --store /tmp/avm-demo/store build \
  stdlib/pkg/Derivation.aui,stdlib/pkg/Derivation.aum stdlib/pkg/Bootstrap.aum \
  --for hello --sign <seed-hex32> \
  --caps safestos/pkg/policies/caps-exec.json \
  --policy safestos/pkg/policies/deny-execute.cedar \
  --austral $PWD/austral --cps2cell $PWD/safestos/cranelift/target/release/cps2cell
# avm-pkg: EPERM: capability denied for action "Execute"          (exit 1)
# … swap deny-execute.cedar for allow.cedar and the same build succeeds.
```

And the loader's per-call case, on a cell built with `allow.cedar`
(`-o /tmp/hello.avm`):

```sh
LD_LIBRARY_PATH=$PWD ./safestos/pkg/target/release/avm-pkg load /tmp/hello.avm \
  --policy safestos/pkg/policies/deny-call-au-alloc.cedar
# avm-pkg: EPERM: capability denied for action "Call:au_alloc"   (exit 1)
LD_LIBRARY_PATH=$PWD ./safestos/pkg/target/release/avm-pkg load /tmp/hello.avm \
  --policy safestos/pkg/policies/allow.cedar --resolve au_alloc=0x7f0000000000
# {"calls":["au_alloc"],"symbols":5,"text_bytes":4311,…}      (exit 0)
```

**4.16 Joint test with the Nix→AustralVM verifier (2026-11-18).**
`examples/nix-pkg/` is the end-to-end test of this engine against
`dnx-verify` (`../dnx/crates/dnx-verify`), the tool that reduces a Nix
expression and an AustralVM fragment to DeltaNets and compares their
canonical kernel UNF digests. Fourteen translation pairs are authored
independently on each side: arithmetic, application (direct and curried),
booleans (`<`, `not`, `and`), float, `let` (single and multiple bindings),
negative arithmetic, a version computation, and one **declared mismatch**
(`1 + 2 * 3` against the left-to-right `((1 + 2) * 3)`, 7 vs 9) that the
manifest requires to differ and that is never packaged. `run.sh`
1. requires every expectation to be met (`13 equivalent, 1 different`),
2. requires a one-literal mutation to be reported **different** (exit 1,
   not the exit-2 "could not compare" path),
3. writes a derivation per package whose `sources` field is the *verified*
   Nix net digest,
4. builds each module into a signed cell with `build --plan --for`, and
   hydrates every cell back out byte-identically, and
5. **executes** each cell through `avm-pkg load --exec`: the call gate, the
   relocation and the sandboxed runner, with `examples/nix-pkg/exec-image.rs`
   (a caller-supplied executor compiled by the script) mapping the image and
   calling `main`. All thirteen cells return their Nix value (20, 42, 1,
   3.75, 42, 212, 6, 42, 7, 0, 1, 3, −2). Float64 is an IEEE-754 bit pattern
   in the same 64-bit word every CPS value uses: `CpsGen` writes
   `Int64.bits_of_float` (exact, not rounded), and `Compiler_cps` lowers
   Float64 `+ - * /` to the `au_f64_add`/`au_f64_subtract`/`au_f64_multiply`/
   `au_f64_divide` bridge primitives, which bitcast, compute in `f64` and
   bitcast back (the stub page maps them at the same addresses as `au_f*`,
   and the scripts resolve both spellings). The bridge test
   `float_helpers_bitcast_and_compute` pins the helpers. The execution step
   carries its own negative control (`examples/nix-pkg/linker-control.sh`):
   it requires the Cedar `Execute` denial to refuse the cell, then reverts
   `link_with`'s rel32 fix, rebuilds `avm-pkg`, and requires `load --exec` to
   stop returning 42 before restoring the source and rebuilding. CI runs it
   after `run.sh`, so the job cannot stay green on a broken linker or a gate
   wired to nothing.

The derivation identity is the engine's own: `avm-pkg drv-hash` / `build`
compute it from the plan's name/version/source fields (e.g. `apply` →
`753c4701…c3f774c5`), and the recorded closure is what makes the stored build
an L0 hit later. Writing the execution half found three engine defects, all
fixed at the cause: `link_with` subtracted the rel32 field size in addition
to Cranelift's `-4` addend, so every intra-cell call jumped four bytes past
its target (`apply`, `nested`, `version` segfaulted); and opcode `0x19`
(`not`) used a bitwise `bnot`, returning `-2` for `not true` — now `bxor 1`,
pinned by `not_opcode_complements_zero_and_one`. A third surfaced when the
float cell was executed: literals were rounded into the integer literal
opcode and Float64 `+` called the integer helper; both are fixed as above.
Remaining limits: the
verifier's fragment is closed terms over `Int64`/`F64`/`Bool`, so an
attribute-set derivation cannot be compared this way; the kernel translator
accepts `let x: T = e;` while this compiler requires `:=`, so the modules use
`:=` for both; and the kernel translator's statement grammar has no `if`,
so conditionals are absent from the set. Details are in
`examples/nix-pkg/README.md`; CI runs the script in the `nix-pkg` job.

**4.17 Multi-cell images with provider cells (2026-11-18).** A cell's import
no longer has to resolve to a runtime stub: `avm-pkg load <owner> --provider
<cell>` links the owner against a provider cell's exported symbols, gated by
the provider's own capability table (it runs in the same process, so its
calls are judged too). `linker::link_cells` builds one symbol table for the
whole image and applies every cell's relocations — owner *and* providers —
at each cell's base, which is what makes a provider that calls the owner or
the runtime work; `link_with` remains the owner-only entry point. Bases are
assigned deterministically by the CLI (owner base + 0x01000000, +0x02000000,
…), recorded per provider in the image document, and the executor maps each provider
text there after checking it is page-aligned and does not overlap the owner
or the stub page.

The provider set can also come from the derivation plan: `--plan <json> --for
<name>` adds every derivation `<name>` depends on, dependency-first, looked up
in the store **by the derivation id the plan resolved** (a manifest records
its cell's `drv_hash`, so the id is the lookup key and there is no filename to
substitute). An explicit `--provider` whose file stem names that derivation
wins; a missing cell fails the load naming the derivation and id, and more
than one cell for the same derivation is refused as ambiguous. The plan is
metadata, not a payload — a `.avm` cell still does not carry its dependencies.

A provider contributes executable text, so structure is not a trust decision:
`load` requires `--key <ml-dsa-65-pubkey-hex>` whenever a provider is supplied
and checks the ML-DSA-65 trailer of every provider (and of the owner) before
linking; `build` reports `"pubkey"` so a caller can verify what it just built.
A provider with no key is refused, and one signed by another builder fails the
signature check. Provider text and the owner are verified, never trusted by
layout alone. Each provider's report entry also lists `imports` (declared in
cell order), `calls` (what the gate judged, sorted de-duplicated) and
`resolved` (each call with the address it resolved to in the shared symbol
table, `null` if no reloc/definition supplied one); the owner's `calls` field
keeps its existing meaning.

`examples/nix-pkg/missing-provider.sh` pins the refusal for a dependency that
was never built: the load exits non-zero naming the derivation and the id the
plan resolved, before reading any owner cell (it needs no compiler; the owner
path is deliberately absent). CI runs it right after the multi-cell step.

`examples/nix-pkg/multi-cell.sh` is the end-to-end check. `MathLib` exports
`double`, `DoubleApp` imports it, the owner cell alone fails with `unresolved
symbol "double"`, and the plan closure resolves it so `double(42)` runs in
the provider's image and returns 84. The second half is a mutually-referencing
pair — owner `Callback` defines `tick` and calls `compute`, provider `Wave`
defines `compute` and calls `tick` — where module imports must be acyclic, so
both sides use `Foreign_Import` and are compiled separately; the owner alone
misses `compute`, and the linked image runs 42 → provider → owner `tick` →
`+1` = 53. C code generation sets `set_link_time_imports`: a symbol the JIT
cannot resolve is bound to a trap thunk instead of failing the compile, so a
cross-cell import is emitted in the CPS for the loader to resolve and no
unresolved-symbol diagnostic is logged; the thunk aborts if called, so
nothing can run through an unresolved address. JIT execution targets keep the
strict resolution. The provider and owner are compiled separately because
one CPS emission carries one module's functions — that separation is what
puts the callee in another cell. CI runs the script after the linker control.

## §5 Not covered — next steps in order

1. ~~**Totality pass (spec task 2.1)**~~ **DONE** (flat `lib/Totality.ml`,
   not the spec's `lib/Pkg/` — recorded as a deviation in §4.8). Shipped:
   rule 1–5 syntactic checks behind `--pkg-totality=true` (default off,
   both spellings accepted), derivation export in `lib/DerivAst.ml` with a
   per-entry `totality` plan record, tests in `test/TotalityTest.ml` +
   `test/DerivAstTest.ml`, and the §3 acceptance row. Integral to it:
   fixes behind the same gate — a cycle guard in `CodeGen.ml`'s
   declaration sort (self-referential structs used to hang) and a `MonoTy`
   universe escape in `TypeSystem.ml`'s `replace_variables` (crashed while
   instantiating monomorphs whose type arguments were themselves
   monomorphs). Constraint from spec §6.2 was honored: `lib/Linear/` is
   untouched.
2. ~~**Freshness-carrying manifest + guarded name lookup**~~ **DONE** —
   manifest format 2 records the input-closure digest beside `drv_hash`
   (`Manifest::closure`, `put_buffer_with_closure`), `Plan::closure_digest`
   computes the plan side, and `MemoTable`'s L0 tier adopts a stored id
   only on an exact closure match (§4.2). Recorded limit: the guard walks
   the subtree to hash its closure, so this skips the id chain and the
   per-node bookkeeping, not the plan walk itself.
3. ~~**`.avm` cell format + cell builder (task 3.2)**~~ **DONE — end to
   end** — `avm-exec/src/cell_builder.rs`, the bridge's `cps2cell`, and the
   CLI `build` path from Austral source through plan.json + CPS (§4.9,
   §3 measurement).
4. ~~**Hermetic runner (task 3.1)**~~ **DONE** — `avm-exec/src/runner.rs`
   probes namespace availability instead of assuming it and reports the
   exact isolation it entered; Cedar refusal surfaces a real `EPERM`
   before any process exists. *(Update 2026-11-29: the non-pivot mount-namespace
   caveat was closed on capable hosts in `§9.8`/`§9.14` by probed `pivot_root` +
   tmpfs root + `memfd` handoff; hosts lacking user/mount/umount capability
   degrade explicitly via `Isolation` rather than silently.)*
5. ~~**Remote sync (5.1)**~~ **DONE (HTTP shape)** — `avm-cas/src/remote.rs`
   plus the CLI `push`/`pull`/`eval --remote` wiring; TLS/SigV4 and zstd
   remain deferred (§4.5, §4.11).
6. ~~**Bootstrap payloads (4.2)**~~ **DONE** — tcc 0.9.27, musl 1.2.5,
   busybox 1.36.1 and hello 2.12 ingested, digests pinned in
   `Bootstrap.aum`, each hydrated back and byte-compared, plan export
   re-run (§3, §4.10); `avm-cas/tests/bootstrap_recipes.rs` keeps the
   digest set and the round-trip contract under test (hermetic shape +
   ignored real-payload acceptance).
7. ~~**Cell-loader capability gating (§3 row, remaining half)**~~
   **DONE (gate; executor supplied by the caller)** — `avm-exec/src/loader.rs`
   asks `Execute`, then one `Call:<symbol>` per declared import, against the
   cell's own table, and refuses with `EPERM` naming the symbol before any
   relocation or process (§4.14). The linked image runs through the runner
   via a caller-named `--exec` program, because this crate carries no
   `unsafe` and therefore never jumps into cell text itself. Provider-cell
   linking is wired into the loader (`load_with`, `linker::link_cells`,
   §4.17) and exercised by `examples/nix-pkg/multi-cell.sh`.
8. ~~**Nix comparison (5.3)**~~ **DONE** — 1,000-node warm evaluation
   4.33 ms vs Nix's 36.68 ms (8.5×), ten rebuilds 1.77 MB vs 10.49 MB
   (83.1 % less); method and caveats in §4.12, rows in §3.
9. **One configurable install prefix, Android-compatible layout (§11)** — the
   store root is still a per-shell choice (`--store`, else `AVM_PKG_STORE`,
   else `./avm-store`; `avm-cli/src/main.rs:245-249`), so a package cannot
   name another at a fixed path and nothing can be installed where Android
   allows it (the app's private directory; `/usr`, `/tmp` and shared storage
   do not work there). §11 fixes one prefix per deployment, keeps that path
   out of the hashed bytes, and adds the `android-*` profiles with their ELF
   audits, measured against the `../termux-app` installer's own checks.
10. **Rust ↔ AustralVM translation, LLM-assisted (§12)** — the equivalence
   oracle exists (`dnx-verify`, §4.16) but the Rust side of it does not: this
   workspace has no `charon`, no `aeneas` and no MIR reader, so a Rust
   function cannot currently reach a net at all. §12 fixes the order of work,
   the adapted canonical form (CPS + TED, not Church-encoded bit-tuples), and
   the gates that keep a green run from meaning "a model wrote something".
   *(Update 2026-12-15: the loop and its three gates shipped for the
   straight-line Int64 fragment — §12.1b. The Rust→net frontend is still the
   missing half.)*

## §6 CI

`build-and-test.yml` carries a `nix-pkg` job (`examples/nix-pkg/run.sh`: verify →
package → round-trip → execute, §4.16) and an `avm-pkg` job running
`cargo test --workspace`, `scripts/avm-test-census` (pinned by `selftest` +
`scripts/avm-test-census.golden`), `avm-pkg hot-bench --require`, and
`scripts/avm-hot-bench-report` (pinned by `selftest` +
`scripts/avm-hot-bench-report.golden`), plus `capstd-probe` (measuring why
`cap-std 3.4.6` staticlibs fail `avce-from-object` and must remain on the
host) and `x86_64 cell execution (U26)` (running `avce-from-object` +
`avm-pkg` + `cps_worker` on `ubuntu-latest`). Additionally
`.github/workflows/pkg-chain.yml` runs the scheduled two-root four-stage
bootstrap chain (`scripts/pkg-bootstrap-chain`) checked by
`scripts/pkg-chain-report-check`. Everything else in this plan stays a
local-gate claim with the reproduction commands in §3 and §9; the workspace
aggregate gate covers this tree's docs.

## §7 Implementation review (2026-11-27)

Code audit of Sprints 1–5 (`safestos/pkg/`, `lib/Totality.ml`,
`lib/DerivAst.ml`, `stdlib/pkg/`, and the existing downstream bridge in
`../graft/crates/avm-uploadd/` and `../graft/integrations/openshell/`).
Everything recorded below is directly observed in the current files;
none of the v2 work in §§8–9 is implemented yet.

### §7.1 Correctness, crash-safety, and trust defects

1. **L3 `eval --remote` key mismatch and per-node Tokio runtime
   (`safestos/pkg/avm-cli/src/main.rs:666-679` vs
   `safestos/pkg/avm-cas/src/remote.rs:207, 285-291`).**
   `cmd_eval` probes `HEAD /manifests/<drv_hash>` for every value in
   `graph.ids.values()`, whereas `cmd_push` (`main.rs:1341`) and
   `Remote::push_manifest` (`remote.rs:205-207`) upload manifests under
   `manifest.identity_digest()` (which hashes `name`, `version`,
   `total_size`, `drv_hash`, `closure`, and `chunks`). Against any real
   remote cache—including `../graft/crates/avm-uploadd/`—L3 lookups
   always return 404. The CLI test (`main.rs:2787-2789`) masked the
   mismatch by seeding the mock directly under `base_id` (`drv_hash`).
   In addition, `cmd_eval` calls `block_on(...)` inside the per-node
   loop (`main.rs:672`), constructing and tearing down a multi-threaded
   Tokio runtime on every derivation node.
2. **`ChunkStore::gc()` crash-window data loss and non-idempotent
   recovery (`safestos/pkg/avm-cas/src/engine.rs:815-860`).**
   `gc()` compacts live chunks into a fixed sibling path
   `packs/.tmp-compaction.pack` opened with `create_new(true)` (line
   819), persists `index/chunks.idx` pointing at `pack_id = 0`
   (`p-00000000.pack`) at line 849, deletes every `p-00000001..N` pack at
   lines 855–859, and only renames `.tmp-compaction.pack` over
   `p-00000000.pack` at line 860. A crash between lines 849 and 860
   leaves `chunks.idx` referencing the *old* `p-00000000.pack` with
   wrong offsets after the other packs have already been unlinked, and
   the leftover `.tmp-compaction.pack` causes every subsequent `gc()` to
   fail with `EEXIST`. In addition, `gc()` decompresses and
   re-compresses every live chunk one at a time via `self.get_chunk`
   (`engine.rs:824`) instead of copying raw framed pack records.
3. **Multi-process writer races (`safestos/pkg/avm-cas/src/engine.rs:586-595, 909-918`).**
   `ChunkStore` holds only an in-process `Mutex` and takes no OS file
   lock (`flock`). `scan_next_pack_id` + `OpenOptions::create_new(true)`
   races across concurrent writer processes, and `atomic_write` uses a
   fixed sibling `.tmp-write` path (no PID/nonce) without `fsync`ing the
   parent directory after `rename`. Because `avm-pkg` mutates packfiles
   and `chunks.idx` without an advisory lock,
   `../graft/integrations/openshell/graft-avm-sync` (lines 118–146)
   cannot hardlink or read in place and has to copy the entire store and
   retry up to three times while polling file sizes and mtimes.
4. **`HotStore::hydrate` concurrency and budget-accounting leaks
   (`safestos/pkg/avm-cas/src/hot_store.rs:128-135, 267-302`).**
   Concurrent `acquire()` calls for the same uncached `manifest_hash`
   have no singleflight deduplication: both enter `hydrate()`, both
   allocate and copy the full anonymous mapping, both increment
   `self.usage.fetch_add(total)` (line 267), and the second
   `self.cells.insert(...)` (line 274) silently overwrites the first map
   entry—permanently leaking `total` bytes in `usage`. Furthermore,
   `make_room()` (lines 280–302) checks and evicts *before* hydration
   without reserving capacity, so concurrent hydrations can overshoot
   `self.capacity`, and each eviction performs an $O(N)$ linear scan over
   `DashMap`.
5. **Incomplete signature trust enforcement
   (`safestos/pkg/avm-cli/src/main.rs:919-938, 1355-1390, 1451`).**
   `hydrate_get` hardcodes `enforce_signatures = false` (line 1451),
   `cmd_pull` checks `identity_digest` only and provides no
   `--allow-signer` Ed25519 allowlist check (forcing
   `../graft/crates/avm-uploadd/src/main.rs:216-362` to duplicate
   `avm-cas`'s binary manifest v1/v2 parser), and `cmd_load` only
   requires `--key` when `--provider` is passed (line 932), leaving
   single-cell `load` unverified unless the caller remembers `--key`.
6. **`DerivAst.write_json` silent corruption fallback and non-atomic
   write (`lib/DerivAst.ml:214-237`).**
   When merging into an existing `plan.json`, `write_json` catches
   `Yojson.Json_error` and `Yojson.Safe.Util.Type_error` and silently
   treats the file as `[]`—discarding existing plan entries on a parse
   error instead of failing loudly—and writes the output directly with
   `open_out` rather than atomic temp-file + rename. (Minor code typo:
   field `totalitity_status` at line 70.)

### §7.2 Scalability, transport, and Graft impedance mismatches

1. **Monolithic `chunks.idx` rewrite amplification and unbounded L0 pack
   growth (`safestos/pkg/avm-cas/src/engine.rs:427-445, 585-629, 803`).**
   Every `put_buffer` or `put_chunk_batch` creates a new
   `p-XXXXXXXX.pack` and rewrites the entire sorted `index/chunks.idx`
   ($O(N \log N)$ write amplification as the store grows). Because `gc()`
   returns immediately when `dead == 0` (line 803), append-heavy stores
   accumulate thousands of small L0 packfiles with no non-GC compaction.
2. **$O(M)$ manifest directory scans and $O(N^2)$ closure recomputation
   (`avm-cli/src/main.rs:646-657, 1420-1425`,
   `avm-eval/src/graph.rs:151-156`, `avm-eval/src/memo.rs:190-208`).**
   Both `cmd_eval` and `store_cell_by_derivation` linearly read and
   decode every `manifests/*.mfx` file on disk. L0 `StoreClosures` keeps
   only one `(drv_hash, closure)` per package name
   (`entry(...).or_insert(...)`, picking whichever manifest hex sorts
   first), so having two versions or configurations of the same package in
   the store breaks L0 hits for one of them. Each L0 check calls
   `plan.closure_digest(name)` with a fresh `BTreeMap` memo (`graph.rs:152`),
   making multi-miss evaluations $O(N^2)$ over deep DAGs, and true
   $O(1)$ subtree-skipping still lacks a `plan.lock` carrying pinned
   inputs/ids.
3. **Whole-payload RAM buffering and non-resumable transfers
   (`avm-cli/src/main.rs:323`, `avm-cas/src/engine.rs:549`,
   `avm-cas/src/remote.rs:148-182`).**
   `cmd_put` reads entire files into RAM with `std::fs::read`, and
   `pull_chunks` buffers all downloaded chunks in `Vec<Vec<u8>>` before
   calling `put_chunk_batch`, losing all downloaded progress if the
   transfer is interrupted.
4. **Serial, uncompressed, plain-HTTP/1.1 remote sync
   (`safestos/pkg/avm-cas/src/remote.rs:33, 118-131, 149-179`).**
   `push_chunks` and `pull_chunks` issue sequential `PUT`/`GET` requests
   one chunk at a time without pipelining or concurrency, send
   uncompressed plaintext on the wire (`zstd` level 3/19 remains
   deferred, §4.5), and use plain HTTP with no TLS, SigV4, or
   `Authorization` header support. That forced
   `../graft/crates/avm-uploadd/src/main.rs:3-8` to place a 64-hex
   bearer token inside the URL path prefix (which `cmd_push`/`cmd_pull`
   echo back in JSON via `remote.base()`).
5. **Double-chunking and triple-copying in the current Graft OpenShell
   bridge (`../graft/integrations/openshell/graft-avm-sync`,
   `README.md:272-273`).**
   Today `avm-pkg` chunks payloads with in-house FastCDC (16/64/256 KiB,
   SplitMix64 gear table) + LZ4 into mutable packfiles; `graft-avm-sync`
   takes a full copy of the store directory; `workspace update publish`
   then re-chunks the already-LZ4-compressed packfiles and rewritten
   `chunks.idx` with `cdc-volume`'s FastCDC v2020 (8/32/128 KiB) +
   optional zstd; and `workspace update deploy` materializes a third tree
   for virtiofs. Because LZ4 framing shifts and monolithic `chunks.idx`
   rewrites do not align with Graft's chunker (and `bin/avm-pkg` shares
   the release tree), adding a 30-byte signed guest package uploaded 283
   Graft chunks (11,914,812 bytes) with only 2 chunks reused
   (`../graft/integrations/openshell/README.md:272-273`).

### §7.3 Remaining executor, CLI, and frontend gaps

1. **`Isolation::probe()` overhead (`safestos/pkg/avm-exec/src/runner.rs:99-132, 187-192`).**
   `Runner::new` runs `Isolation::probe()` on every instantiation,
   spawning up to three throwaway `unshare` child processes instead of
   caching the host capability probe in a process-wide `OnceLock`.
2. **Incomplete mount-namespace surgery, JSON text handoff, and
   single-arch linking (`runner.rs:21-28`, `loader.rs:210-245`,
   `linker.rs:69-105`).**
   Inside the mount namespace, host `/usr`, `/bin`, and `/tmp` remain
   visible rather than hidden behind `pivot_root` + minimal input bind
   mounts; `loader::render_image` hex-encodes machine code into
   `cell.json` (2× size + copy) instead of handing off `HotStore` /
   `memfd` mappings; and    `linker.rs` implements x86_64 relocations only
   (no `aarch64` relocation kinds despite `ARCH_AARCH64` in
   `cell_builder.rs:43`).
   *(All three parts shipped 2026-11-29 — `aarch64` linking in §9.7, the
   memfd handoff and `pivot_root` isolation in §9.8.)*
3. **CLI flag parser quirks (`safestos/pkg/avm-cli/src/main.rs:257-277, 329, 351, 1458`).**
   `VALUE_FLAGS` omits `--acquire`, `--fault-ins`, and `--size`;
   `cmd_stat` and `cmd_get` read `args.first()` instead of
   `positionals(args)` (failing if flags precede the manifest hash); and
   `cmd_put` reports `"bad --seed"` for `--sign`.
4. **Bootstrap recipe execution and totality expressiveness
   (`stdlib/pkg/Bootstrap.aum`, `lib/DerivAst.ml`, `lib/Totality.ml`).**
   `Bootstrap.aum` pins source digests and exports `plan.json`, but
   cannot invoke `Stdenv.stdenv(...)` in constant initializers (since
   `DerivAst.ml` only decodes literal record constructors), `Totality.ml`
   v1 rejects all `while` loops and all recursion including structurally
   descending folds, and the four bootstrap C packages (`tcc` → `musl` →
   `busybox` → `hello`) build end to end on the host but are not yet driven
   as one hermetic derivation chain.

---

## §8 Target v2 architecture: Graft-backed storage & Pando-inspired package sync

To resolve §7 cleanly and eliminate the copy/re-chunking boundary with
`../graft/`, v2 replaces `avm-pkg`'s bespoke mutable pack/index store and
serial plain-HTTP sync with a **Graft-backed storage and sync layer**
designed around the scaling principles of OpenAI's **Pando**
(["Scaling Git at OpenAI"](https://openai.com/index/scaling-git-at-openai/),
November 2026).

### §8.1 Architectural synthesis (Pando → `../graft/` → `avm-pkg` v2)

| Pando principle ("Scaling Git at OpenAI") | `../graft/` primitive | `avm-pkg` v2 design |
|---|---|---|
| **Decouple negotiation/control plane from immutable byte delivery (`packfile-uris`)** | `graft` volume + `graft-sqlite` metadata catalog (`crates/graft-sqlite`, `graft-workspace/src/catalog.rs`); `UpdateRepo` over `fs:` / `s3:` / `http2:` / `https:` / `quic:`/`h3:` with HTTP `Range` (`update.rs`) | Metadata lookup and derivation resolution happen in a small Graft catalog volume; clients never ask a server to assemble bespoke packs on the fly—they fetch pre-built immutable pack covers by URI + byte range. |
| **Per-reference serializability & causal consistency (no global repo lock)** | Graft single-writer SSI transactions (`VolumeWriter::commit` / `VolumeConcurrentWrite`) + append-only "bytes before rows" (`WORKSPACE_LANES_PLAN.md §1`) | Package publishing updates per-channel / per-agent refs (`refs/<channel>/<pkg>`, `refs/agents/<id>/<pkg>`) with conditional CAS commits. Concurrent builds on unrelated refs never contend or lock the store; readers see causally complete closures. |
| **Zero-unpacking L0 pushes + LSM geometric background compaction (`L0 → L1 → … → L4`)** | Immutable FastCDC objects + `UpdateRepo` `publish`/`gc --grace-secs` (`update.rs`) + `cdc-volume` reachability GC (`gc.rs`) | Each push/build lands as one immutable content-addressed L0 pack (`<blake3>.pack`) without rewriting a global `chunks.idx`. Background workers compact L0 packs into geometrically larger zstd-compressed covers (`L1..L3`) with sorted indexes, compact chunk filters (Bloom/XOR), and grace-period retirement—turning fetch planning into $O(\log \Delta)$ cover selection. |
| **Regional consistent-hashing caches ("Express")** | Immutable content-addressed pack covers + `UpdateRepo` static HTTP/2 & HTTP/3 range client (`http2:`/`https:`/`quic:`/`h3:` + `--ca-file`) | Because pack covers and chunks are immutable and content-addressed, consistent-hashing regional HTTP caches / CDNs can serve 99%+ of CI and OpenShell fleet reads straight from cache without hitting origin S3 or unpacking. |
| **Bounded ref advertisement + skip-list / lazy index reads** | Graft `volume_pull` (advances `SyncPoint` only; `CDC_STORE_PLAN.md §2`) + contiguous index-frame placement (`cdc-volume` ~285 KiB cold range read in 2 requests) | Clients subscribe to scoped channel refs + `plan.lock` rather than scanning every manifest in the store; edge evaluators pull only the Graft catalog pages they touch lazily on demand. |
| **Zero-downtime read/write-through proxy rollout** | `StoreBackend` + `RemoteTransport` trait boundary in `avm-cas`, plus `avm-uploadd` staging seam | Existing v1 local stores keep working; a proxy/adapter layer reads and writes through to Graft-backed stores without a flag-day migration. |

### §8.2 Three-layer topology

```text
  [ Austral / DerivAst / plan.lock ]
                 │
                 ▼
  ┌─────────────────────────────────────────────────────────────────────┐
  │ Layer 1: Ephemeral Hot Store (avm-cas/src/hot_store.rs)             │
  │  - Anonymous read-only mmap, singleflight hydration, atomic budget  │
  │  - < 1 µs acquire, < 15 ms 50 MiB fault-in, 0 bytes cold writeback  │
  │  - Mandatory ML-DSA-65 allowlist check before mapping               │
  └──────────────────────────────▲──────────────────────────────────────┘
                                 │ hydrate (verified chunks / ranges)
  ┌──────────────────────────────┴──────────────────────────────────────┐
  │ Layer 2: Control Plane — Graft Transactional Catalog                │
  │  (`../graft/crates/graft` + `graft-sqlite`, lazy `volume_pull`)     │
  │  - `refs`:       (channel/agent, pkg) -> manifest_id (per-ref CAS)  │
  │  - `derivations`: (drv_hash, closure) -> (manifest_id, signer)      │
  │  - `manifests`:  manifest metadata + Ed25519 signature              │
  │  - `pack_covers`: (level, pack_hash, chunk_filter, index_range)     │
  └──────────────────────────────▲──────────────────────────────────────┘
                                 │ immutable pack covers + byte ranges
  ┌──────────────────────────────┴──────────────────────────────────────┐
  │ Layer 3: Data Plane — `../graft` Unified Object & Sync Engine       │
  │  - Unified chunker profile (Manifest v3):                           │
  │      profile 1: legacy splitmix-16-64-256 (v1/v2 read compat)       │
  │      profile 2: fastcdc-v2020-8-32-128 (`cdc-volume/src/chunker.rs`)│
  │  - Public/shared cache (`UpdateRepo`): unkeyed BLAKE3, zstd packs,  │
  │    `fs:` / `s3:` / `http2:` / `https:` / `quic:`/`h3:` + `Deployment`│
  │    immutable symlink trees for OpenShell virtiofs DAX shares        │
  │  - Private/encrypted profile (`cdc-volume`): keyed BLAKE3 +         │
  │    per-page XChaCha20-Poly1305 AEAD for proprietary/firmware cells  │
  └─────────────────────────────────────────────────────────────────────┘
```

Key v2 storage decisions:

1. **Manifest v3 chunker-profile unification (zero double-chunking).**
   Introduce Manifest format 3 adding a `chunker_profile: u8` field:
   profile `1` preserves v1/v2 `splitmix-16-64-256` (`avm-cas/src/chunker.rs`)
   for existing stores and digests; profile `2` uses
   `fastcdc-v2020-8-32-128`, matching `../graft/crates/cdc-volume/src/chunker.rs`
   (`MIN_CHUNK = 8 KiB`, `AVG_CHUNK = 32 KiB`, `MAX_CHUNK = 128 KiB`).
   Because `avm-pkg` and `graft-workspace`'s `UpdateRepo` then compute
   the exact same chunk boundaries and plaintext BLAKE3 hashes,
   publishing a store into Graft or OpenShell requires zero re-chunking
   and zero LZ4 packfile copying.
2. **Immutable L0 packs + LSM covers (no global `chunks.idx` rewrite).**
   Every `put` or `build` emits one immutable pack object
   `packs/L0/<pack-blake3>.pack` containing zstd/LZ4/raw chunk frames
   plus a sorted trailing chunk offset index and Ed25519 signature, then
   atomically commits its metadata row into the Graft catalog (bytes
   before rows). Unrelated agents/builders commit to their own refs in
   $O(1)$ without locking a global index. Background compaction merges
   small L0 packs into `L1 → L2 → L3` covers with Bloom/XOR presence
   filters so fetch planners can cover a causal delta in $O(\log \Delta)$
   pack URIs instead of per-chunk HTTP round-trips.
3. **Two storage profiles, one `StoreBackend` contract.**
   *Public / shared binary caches* use unkeyed BLAKE3 chunks and
   immutable pack covers over `graft-workspace`'s `UpdateRepo` (`fs:`,
   `s3:`, `http2:`/`h2c:`, `https:`, `quic:`/`h3:` with `--ca-file`) and
   `deployment.rs` atomic `current` symlinks for OpenShell virtiofs DAX
   shares. *Private / encrypted cells* (e.g., proprietary firmware or
   private workspace artifacts) use `cdc-volume`'s keyed BLAKE3 +
   per-page XChaCha20-Poly1305 AEAD over Graft volumes with zero change
   to `HotStore` or `avm-exec`.

### §8.3 Workspace separation & integration seam

`safestos/pkg/Cargo.toml` is deliberately standalone (Cargo resolver 2,
offline crate cache, no external path deps) and CI runs its `avm-pkg` job
without `../graft/`. `../graft/` currently uses Cargo resolver 3 and
pulls `opendal` from git (`../graft/Cargo.toml:2, 67-71`). To get full
Graft integration without breaking standalone CI:

1. **Shared wire crate (`avm-manifest`).** Extract Manifest v1/v2/v3
   binary encoding/decoding, immutable pack trailer parsing, and Ed25519
   signature verification into a zero-heavy-dep crate usable by both
   `safestos/pkg` and `../graft/`, retiring the duplicated parser in
   `../graft/crates/avm-uploadd/src/main.rs:216-362`.
   **Status (2026-11-27):** item 1 is realized as
   `safestos/pkg/avm-manifest` (v1/v2/v3 + Ed25519, §9.3); the immutable
   pack trailer parser lives in `../graft/crates/graft-avm` and
   `avm-uploadd`'s copy is retired with 7.3.
2. **Seam A — Out-of-process Graft driver (`graft-avm` in
   `../graft/crates/graft-avm/`).** Mirroring `cps2cell` (`AVM_GRAFT_DRIVER`
   or Unix-domain socket RPC), `avm-pkg` keeps zero external Cargo path
   dependencies in default builds while delegating remote sync, Graft
   catalog transactions, LSM pack compaction, S3/HTTP2/HTTP3 transfers,
   and OpenShell deployment publishing to `graft-avm`. Read-only
   OpenShell guests still read immutable packs and a read-only catalog
   snapshot straight off the virtiofs DAX share without needing the
   driver running in the guest. This directly replaces `avm-uploadd`'s
   URL-token cache and `graft-avm-sync`'s store-copy retry loop.
3. **Seam B — Optional in-process backend (`--features graft-store`).**
   Once `../graft` pins `opendal` to a crates.io release and aligns
   Cargo resolver/MSRV, an optional feature-gated backend can embed the
   driver in-process behind `avm-cas`'s `StoreBackend` + `RemoteTransport`
   traits, tested in a dedicated cross-repo CI job alongside `graft`'s
   existing `australVM` checkout smoke.

---

## §9 Phased v2 execution roadmap (Sprints 6–9) & acceptance gates

### Sprint 6–9 Execution Index (2026-12-04)

Note: sections `§9.2`–`§9.14` below were appended chronologically as each task
landed (leaving `§9.3`..`§9.9`, `§9.12`..`§9.14`, `§9.10`..`§9.11`, `§9.2` in
execution order rather than strict numerical order). All section anchors are
preserved; use this index to jump directly:

| Sprint / Scope | Section(s) | Status (2026-12-04) | Notes / remaining gaps |
|---|---|---|---|
| **Sprint 6** (L3 `eval --remote`, crash-safe `gc`/flock, `HotStore` accounting + signer allowlist, streaming/zstd, `plan.lock`) | [`§9.2`](#92-sprint-6-execution-record-2026-11-27) | **Shipped** | Original commit predated the `Compiler_cps.ml` store fix; fixed subsequently in `U10b`/`U22` |
| **Sprint 7** (`avm-manifest` v1–v3, `StoreBackend`/`RemoteTransport`, `GAVMPK01` pack codec, `deploy`, SigV4) | [`§9.3`](#93-sprint-7-record--started-2026-11-27) | **Shipped (local `avm-cas` / `avm-manifest` / `avm-cli`)** | Local `../graft` checkout on this host (`74f4a2e`, 2026-11-24) predates `crates/graft-avm`; sync `../graft` before running live Seam A cross-repo checks |
| **Sprint 8** (per-ref causal concurrency, LSM pack covers, pack-URI HTTP/2+3 range fetch, regional cache proxy) | [`§9.4`](#94-sprint-81-record--started-2026-11-28), [`§9.5`](#95-sprint-82-record--started-2026-11-28), [`§9.6`](#96-sprint-83-record--started-2026-11-28) | **Shipped** | Cross-crate `graft-avm` interop checks depend on syncing `../graft` |
| **Sprint 9.1** (`CaptureModule::for_target` + `Arm64Call`, `memfd` handoff + probed `pivot_root` runner) | [`§9.7`](#97-sprint-91-record--started-2026-11-29), [`§9.8`](#98-task-91-continued--memfd-handoff-and-pivot_root-isolation-2026-11-29) | **Shipped** | Cross-arch cell load/link also carries LFI L4 `load_with_bti` (§10) |
| **Sprint 9.2** (`Totality.ml` helper folding, structural recursion, counting loops — withdrawn 2026-12-06, §9.11 — `stdenv.build`, hermetic 4-stage chain) | [`§9.9`](#99-task-92--helper-folded-recipes-2026-11-29), [`§9.10`](#910-task-92--structurally-descending-self-recursion-2026-11-29), [`§9.11`](#911-task-92--counting-loops-2026-11-29), [`§9.12`](#912-task-92--the-four-stage-bootstrap-build-measured-2026-11-29), [`§9.13`](#913-task-92--the-stdenvbuild-executor-2026-11-29), [`§9.14`](#914-task-92--the-four-stage-chain-runs-hermetically-2026-11-30) | **Shipped** | Wired into `.github/workflows/pkg-chain.yml` (`scripts/pkg-chain-report-check`) |

### Sprint 6 — Correctness, crash-safety, and security hardening (standalone `safestos/pkg` + `lib/DerivAst.ml`)

- **Task 6.1: Fix L3 `eval --remote` and async runtime reuse.**
  Add derivation-index lookup (`HEAD`/`GET /derivations/<drv_hash>` and
  batched `POST /derivations/lookup`) returning the canonical
  `manifest_id`, reuse a single Tokio runtime with bounded concurrency in
  `cmd_eval`, and replace the `drv_hash`-seeded mock test
  (`main.rs:2787-2789`) with an end-to-end `build`/`put --drv` → `push`
  → `eval --remote` test against a real manifest-id-keyed cache.
- **Task 6.2: Crash-safe `ChunkStore` and `gc()`.**
  Write compacted chunks to a fresh `pack_id` (or unique nonce pack) via
  raw framed copy (no decompress/recompress), `sync_data()` the new pack
  and its parent directory, atomically swap `chunks.idx` using a
  PID+nonce temp file + parent-dir `fsync`, and unlink superseded packs
  *only after* the new index is durable. Add advisory `flock` locking
  for multi-process writers and support non-GC pack consolidation when
  many small packs accumulate even with `dead == 0`.
- **Task 6.3: `HotStore` singleflight, atomic budget, and mandatory signer trust.**
  Deduplicate concurrent `hydrate()` calls per `manifest_hash` via an
  in-flight singleflight map so `usage` is incremented exactly once;
  reserve budget atomically before hydrating; replace the $O(N)$ victim
  scan with a Clock / indexed-LRU structure. Wire `--allow-signer` /
  `--key` / `enforce_signatures` across `get`, `pull`, and single-cell
  `load`.
- **Task 6.4: Streaming I/O, concurrent compressed transport, and CLI/OCaml fixes.**
  Stream `put` from `std::io::Read` (fixing whole-file RAM buffering);
  persist `pull_chunks` in bounded incremental batches with resume; add
  zstd wire codec + bounded concurrent HTTP transfers + `Authorization:
  Bearer` header support (retiring URL-path tokens). Fix `VALUE_FLAGS`
  and `positionals(args)` in `avm-cli`, fix `cmd_put` `--sign` error
  wording, cache `Isolation::probe()` in `OnceLock`, and make
  `DerivAst.write_json` fail loudly on malformed existing `plan.json`
  with atomic temp+rename (and fix the `totalitity_status` field name).
- **Task 6.5: `avm-eval` scaling and `plan.lock`.**
  Support multi-version `(name, closure) -> drv_hash` entries in
  `ClosureIndex`, share the memo table across `Plan::closure_digest`
  calls in one evaluation (removing $O(N^2)$ re-walks), and introduce an
  explicit `plan.lock` pinning `(name, drv_hash, manifest_id, closure)`
  for $O(1)$ subtree-skipping warm evaluation.

### Sprint 7 — Graft storage unification & zero-double-chunking (`avm-cas` traits + `../graft/crates/graft-avm`)

- **Task 7.1: Storage/transport traits, `avm-manifest`, and Manifest v3.**
  Factor `StoreBackend` and `RemoteTransport` traits out of `avm-cas`;
  extract `avm-manifest` for shared v1/v2/v3 parsing and Ed25519 checks;
  add Manifest v3 `chunker_profile = 2` (`fastcdc-v2020-8-32-128`,
  matching `../graft/crates/cdc-volume/src/chunker.rs`).
- **Task 7.2: Immutable L0 packs and Graft catalog volume.**
  Implement immutable content-addressed L0 pack files (`<blake3>.pack`
  with sorted trailing index + signature) and the `graft-avm` catalog
  SQLite schema (`refs`, `derivations`, `manifests`, `pack_covers`) over
  `graft-sqlite` with lazy `volume_pull` read replicas.
- **Task 7.3: Unified `UpdateRepo` sync & zero-copy OpenShell deployment.**
  Route `push`/`pull`/`eval --remote` through `graft-avm` over
  `UpdateRepo` (`fs:`, `s3:`, `http2:`, `https:`, `quic:`/`h3:` +
  `--ca-file`) and optional `cdc-volume` encrypted volumes. Replace
  `avm-uploadd` + `graft-avm-sync`'s store-copy retry loop with direct
  authenticated pack upload + atomic `deployment.rs` symlink switching
  over immutable packs (zero store copy, zero double-chunking).

### Sprint 8 — Pando-inspired horizontal sync (per-ref concurrency, LSM covers, pack-URI caches)

- **Task 8.1: Per-ref concurrency and causal closure validation.** *(shipped
  2026-11-28, §9.4)*
  Coordinate publishes per ref (`refs/<channel>/<pkg>`,
  `refs/agents/<id>/<pkg>`) with conditional CAS updates and causal
  closure verification (every referenced dependency manifest/pack must be
  committed before the ref moves), keeping ref advertisement scoped to
  subscribed channels + `plan.lock`.
- **Task 8.2: Background LSM geometric pack compaction (`L0 → L1 → L2 → L3`).**
  *(shipped 2026-11-28, §9.5)*
  Add an asynchronous compactor that merges L0 packs into geometrically
  sized zstd-compressed covers (`L1..L3`) with sorted chunk indexes,
  compact Bloom/XOR filters, and grace-period cleanup (`--grace-secs`),
  keeping lower covers available for $O(\log \Delta)$ fetch planning.
- **Task 8.3: Fetch planner, `packfile-uris`-style range fetch, and Express cache.**
  *(started 2026-11-28, §9.6: the server half — the range planner and
  byte-range GETs — the client's cover reader with its HTTP/2 and HTTP/3
  range fetch, parallel range streaming over one HTTP/2 connection, the
  consistent-hashing regional cache proxy and its h2c listener (`avm-pkg
  serve`), the legacy v1 transport with its HTTP/1.1 wire front
  (`--legacy-listen`), the adapter's shipped CLI caller (`push|pull --legacy`),
  TLS termination in the listener (`--tls-cert`/`--tls-key`), per-request
  logging, a `GET /stats` scrape route, the manifest route a full pull
  needs, and bearer-token authentication on both fronts
  (`--token`/`AVM_FRONT_TOKEN`) are shipped)*
  Return minimal pack-cover URIs + byte ranges for a client's causal
  delta (`have`/`want` over ref versions); stream ranges in parallel over
  HTTP/2 and HTTP/3; add a consistent-hashing regional cache proxy
  (plus a read/write-through proxy adapter over legacy v1 caches).

### Sprint 9 — Sandbox, multi-arch, and end-to-end bootstrap completion

- **Task 9.1: Hermetic root isolation, zero-copy image handoff, and `aarch64` linking.**
  *(shipped 2026-11-29: `aarch64` capture and `Arm64Call` linking in
  §9.7; the memfd image handoff and probed `pivot_root` isolation in
  §9.8)*
  Add `pivot_root` + minimal read-only input bind mounts inside the
  mount namespace (closing the `/usr`/`/bin`/`/tmp` visibility caveat in
  `runner.rs:21-28`), replace hex JSON `cell.json` with `memfd` /
  `HotStore` descriptor handoff, and implement `aarch64` relocations in
  `avm-exec/src/linker.rs`.
- **Task 9.2: Helper-folded recipes, bounded recursion totality, and live bootstrap builds.**
  *(2026-11-30: §9.9 helper folding, §9.10 structurally descending
  self-recursion, §9.11 counting loops (a variable bound with a step of 1
  included; withdrawn 2026-12-06 in favour of fold-only iteration) and §9.13
  the `stdenv.build` executor ship; §9.12 builds the
  bootstrap sysroot and measures the four stages completing on the host, and
  §9.13 binds the sysroot and tool closure into the pivot root for a
  `--hermetic` build)*
  Evaluate pure `Stdenv.stdenv(...)` helpers in `DerivAst.ml` (or a
  compile-time constant evaluator), add structurally descending fold /
  bounded-loop verification to `Totality.ml`, and execute the full
  four-stage `Bootstrap.aum` build (`tcc` → `musl` → `busybox` → `hello`)
  inside the hermetic runner.

### §9.1 v2 Acceptance criteria

All §3 v1 acceptance gates remain mandatory (with `HotStore` acquire < 1 µs
and 50 MiB fault-in < 15 ms). Sprints 6–9 add the following falsifiable gates:

| Subsystem | Metric | v2 Acceptance Target |
|---|---|---|
| **L3 Remote Eval** | Correctness & latency | `build`/`put --drv` → `push` → `eval --remote` returns `remote_hits` matching cold `drv_hash` without pre-seeding `drv_hash` keys; 1,000-node remote probe uses 1 runtime and batched lookup. |
| **Crash-Safety (`gc` / compaction)** | Zero data loss | `SIGKILL` injected at any point during `gc()` / LSM compaction / `push` loses 0 committed manifests or refs; subsequent open and compaction succeed without manual `.tmp` cleanup. |
| **HotStore Concurrency** | Accounting exactness | 16 concurrent threads calling `acquire()` on overlapping uncached and evicting cells produce 0 `usage` budget leaks (`usage == sum(resident cell sizes)`) and `usage <= capacity`. |
| **Zero Double-Chunking (OpenShell)** | Sync efficiency | Adding a 30-byte signed cell to a 12 MiB store and running Graft sync uploads **< 64 KiB** of new chunk data (vs. 11.9 MB in v1) with zero store-copy retries. |
| **Pando-style Concurrency** | Per-ref throughput | 16 concurrent agents pushing distinct `refs/agents/<id>/<pkg>` experience **0** cross-ref lock conflicts; each ref commit is $O(1)$ metadata work. |
| **Remote Sync & Caching** | Latency & hit rate | Cold 50 MiB pull over 60 ms emulated RTT via pack-URI HTTP/2 + HTTP/3 range fetch improves materially over serial HTTP/1.1 baseline; regional consistent-hashing cache achieves **≥ 99 %** byte hit rate across repeated CI/fleet pulls. |
| **Lazy Catalog Scale** | Edge metadata bytes | Cold edge `eval` of a single target against a 10,000-package Graft catalog pulls **< 512 KiB** of catalog/index pages via lazy `volume_pull`. |
| **Bootstrap End-to-End** | Live hermetic build | `tcc` → `musl` → `busybox` → `hello` build cleanly inside the capability-gated runner (`Execute` + no `NetworkCap` after fetch), yielding verifiable signed `.avm` / output cells. |

## §9.3 Sprint 7 record — started 2026-11-27

**Task 7.2, storage half:** new crate `../graft/crates/graft-avm`
(`0.1.0`) with the immutable L0 pack format — `GAVMPK01`, records laid
out *and indexed* in hash order (so the bytes depend on the chunk set, not
insertion order, and the pack id is a stable content address), a
trailing sorted index `(hash, offset, len, codec)`, a `coverage` digest
over the index's hashes, and an optional Ed25519 signature over every
byte before the signature field. `Pack::open` refuses a bad magic, a
trailer inconsistent with the length, an unsorted or out-of-range index,
a record/index mismatch, an unknown codec, and a coverage mismatch;
`verify_signature` refuses an unsigned pack rather than treating it as
verified. 11 unit tests (round trip, dedup, order independence, coverage,
truncation, edited index, edited chunk → different id, signature/wrong
key/unsigned, file naming, arbitrary bytes), `cargo clippy -D warnings`
clean.

**Task 7.1 — shared manifest and the storage/transport seams.** New crate
`safestos/pkg/avm-manifest` (`0.1.0`) owns the formats and the Ed25519
checks. v3 adds `chunker_profile` (`CHUNKER_PROFILE_FASTCDC_2020 = 2`, i.e.
`fastcdc-v2020-8-32-128`, matching `graft/crates/cdc-volume/src/chunker.rs`),
and a v3 file that carries no profile is refused on read. A manifest
re-encodes in the format it was read as, so a format-1 file keeps its
byte-identical identity and its old address; signing is still over the
unsigned encoding. `avm-cas` re-exports the type (`avm_cas::Manifest`), keeps
its `crypto` API as a thin delegate, and maps `ManifestError` onto `CasError`,
so every existing call site compiled unchanged.

`avm-cas::backend` adds the two seams: `StoreBackend` (probe/read/write
chunks, batch append, read/write manifests) and `RemoteTransport`
(has/missing/push/pull, per object, with the store as a parameter rather
than a field). `Remote`'s transfer methods are now generic over
`S: StoreBackend`; a test pushes, fetches and pulls through a `HashMap`
backend that is not a `ChunkStore`, so the loop provably never reaches into
store internals. 6 manifest tests + 2 seam tests (avm-cas 44, workspace
158 → **166 passed / 6 ignored, 8 binaries** as shipped by 7.1).

**Task 7.2, catalog half:** `graft-avm` gained `sql/catalog.sql` (version 1,
all tables `STRICT`: `refs`, `derivations`, `manifests`, `pack_covers`) and
`catalog.rs`: manifest rows are recorded once and never reinterpreted,
derivation lookups batch into one statement, `refs` moves by compare-and-set
(create-once, then `UPDATE … WHERE revision = ?`; a stale writer gets
`RefConflict` carrying the current revision, never a clobber), and
`packs_may_cover` narrows by the recorded `first_hash`/`last_hash` range while
documenting that a range hit is a candidate the caller confirms against pack
bytes. `volume.rs` registers a per-open Graft VFS, opens the database under
the `avm-catalog` tag, and `hydrate` pulls only when
`snapshot_missing_pages` is non-empty; `open_catalog` refuses a tag the data
directory does not hold instead of creating an empty catalog over a remote
one. 13 catalog tests + 2 volume tests — 24 in the crate with the L0 pack
suite — `cargo clippy -p graft-avm --all-targets --no-deps -D warnings`
clean. The VFS path needs `LIBCLANG_PATH`/`LD_LIBRARY_PATH` because
`sqlite-plugin`'s build script links libclang; on this host that is
`/nix/store/7wxvhkgxnzarwzbc2vp1yzzwh2741xfn-clang-21.1.8-lib/lib`.

**Task 7.3 — pack sync, locator routing, and atomic deployment.**

`avm-cas::pack` is the L0 pack (`GAVMPK02` since 2026-12-06: sorted records +
trailing sorted index, coverage digest, optional ML-DSA-65 signature). The
Sprint-7 `GAVMPK01` layout was byte-for-byte the `graft-avm` one; v2 signs
with ML-DSA-65 and is deliberately not readable as v1. 11 tests (round trip, dedup, order
independence, coverage, truncation, edited index/chunk, signature, wrong key,
unsigned, file naming, arbitrary bytes).

`avm-cas::pack_repo` is the repository a sync talks to. `PackRepo::open`
routes `fs:<dir>`, `http://`, `https://`, `http2:`/`h2c:` (cleartext prior
knowledge), and `quic:`/`h3:`/`https+quic:` (HTTP/3 over QUIC), with
`--ca-file` adding a PEM CA for HTTPS/QUIC and `--token` sending
`Authorization: Bearer` (the token never enters the URL). `s3:` was a named
gap at 7.3 and is implemented in §9.4 (SigV4 object PUT/GET + range index
reads). The
wire adds `GET/PUT/HEAD /packs/<hex>`, `GET /packs`, `POST /packs/lookup`
(which packs cover a chunk set, which chunks none does), and
`GET/PUT /derivations/<hex>` + `POST /derivations/lookup`; manifests and
derivations keep the Sprint 5/6 object layout, so `eval --remote` is one
batched call as before.

`avm-cas::deploy` is the deployment switch: immutable packs land once in
`<root>/packs/`, a deployment is `deployments/<name>-<version>-<12 hex>/`
with `manifest.mfx` and `.avm-deployment.json`, and `current`/`previous` are
symlinks replaced by one `rename` — a reader sees the old tree or the new
one, never a partial one. Redeploying a manifest reuses its directory and
only downloads packs the root lacks. 3 tests (fetch/switch/read-back,
rollback + reuse, refusal of a manifest no pack covers, id sanitising).

CLI: `push`/`pull`/`eval --remote` route to a pack repository for `fs:`,
`s3:`, `http2:`, `h2c:`, `quic:`, `h3:`, `https+quic:` locators, or for a
bare `http(s)://` URL with `--packs`; a plain URL without it keeps the
Sprint 5/6 chunk protocol (the deployed edge caches still speak it). New
`deploy`, `rollback` and `deployment-status` commands. `push --pack-key`
signs the pack. 3 CLI tests (pack push/pull travels only missing chunks and
one pack, the derivation index is written, deploy/redeploy/rollback switch
`current`).

The workspace stays standalone: it does **not** path-depend on `../graft`
(that would drag `opendal` and the graft graph into this workspace's lock and
into the `avm-pkg` CI job, which checks out no siblings). The shared surface
is the pack format plus the server: `../graft/crates/avm-uploadd` gained the
pack, manifest, derivation and lookup endpoints, verifies every uploaded
pack with `graft_avm::Pack` before writing it, and accepts either the legacy
path token or a bearer header. Its suite is 10 tests (2 new).

`avm-cas/tests/pack_http.rs` drives the same client over real sockets: a
loopback HTTP server (asserting every request carried `Authorization:
Bearer`, never a URL credential) and a loopback HTTPS server with a
self-signed certificate, where `--ca-file` succeeds and the same repository
opened without it is refused — the CA argument is tested, not assumed. 2
tests. HTTP/3 had no loopback server at 7.3; §9.4 adds one (`pack_h3.rs`).

Measured 2026-11-27, real server + real client: a 300 000-byte blob (6
chunks) pushed to a loopback `avm-uploadd` as **one** pack, pulled into a
fresh store as **one** pack fetch, `cmp` byte-identical. Workspace:
`cargo test --workspace` → **199 passed / 6 ignored / 0 failed** at that
measurement, **392 passed / 6 ignored / 0 failed** re-measured 2026-12-10
(per binary in §9.5);
`cargo clippy -p avm-cas --all-targets -D warnings` clean, and
`cargo clippy -p avm-uploadd -p graft-avm --no-deps -D warnings` clean.
`../graft` remains uncommitted by that repo's policy ("never commit without
being asked").

## §9.4 Sprint 8.1 record — started 2026-11-28

**Per-ref concurrency and causal closure (`graft-avm::catalog`).**

`Catalog::publish_ref(name, expected, target, &Closure, updated_at)` verifies
the closure and moves the ref **in one `BEGIN IMMEDIATE` transaction**: the
target manifest, every manifest the closure names and every pack a client
would fetch must be committed already, and the compare-and-set runs inside
the same transaction, so a stale publisher rolls the whole move back. An
advertisement therefore cannot show a ref naming a manifest the catalog
lacks, which is the property the old `set_ref`-then-check order could not
offer.

Two things were measured rather than assumed:

* `journal_mode = WAL` is **not** usable here: graft-sqlite's VFS panics with
  `bug: invalid lock request Exclusive in state Shared` when the pragma asks
  for the exclusive lock. The catalog keeps SQLite's rollback journal and
  relies on `busy_timeout` plus the per-ref CAS.
* a *deferred* transaction deadlocks the 16-publisher case: its first `SELECT`
  takes SHARED and the later write cannot wait for RESERVED, so SQLite returns
  `SQLITE_BUSY` without calling the busy handler. `BEGIN IMMEDIATE` at the top
  is what makes `sixteen_agents_publish_distinct_refs_without_conflicts`
  (16 threads, separate connections to one file catalog, released by a
  barrier) pass with every ref created exactly once and no `RefConflict`.

`Catalog::advertise(&prefixes)` unions the subscribed prefixes (path-prefix
matched, so `refs/agents/a/` never matches `refs/agents/ab/`) and dedups by
name — the §3 gate's "ref advertisement scoped to subscribed channels".
`plan.lock` remains `avm_eval::PlanLock`'s pin file (§9.2 6.5); the catalog
scopes by prefix only. graft-avm: **29 tests** (was 24).

**`s3:` pack repositories (`avm-cas::sigv4`, `pack_repo::S3Store`).**

`avm-cas::sigv4` is the S3 header-signing half of SigV4 as a pure function
(`authorization(SigningRequest, &Credentials)`), pinned to AWS's published
`GET Object` worked example: the signature must be
`f0e8bdb8…6bdb41` for that request, so the test fails if the canonical
request, the key derivation or the header ordering drifts. `--ca-file` is
honoured, a session token is signed as `x-amz-security-token`, and
`Debug for Credentials` redacts the secret.

`S3Config::from_env` reads `AWS_ACCESS_KEY_ID`/`AWS_SECRET_ACCESS_KEY`
(+`AWS_SESSION_TOKEN`), `AWS_REGION`/`AWS_DEFAULT_REGION` (default
`us-east-1`), `AWS_ENDPOINT_URL[_S3]` and `AWS_S3_FORCE_PATH_STYLE`; a custom
endpoint implies path style. Missing credentials are a named refusal, not an
anonymous request. `PackRepo::s3(config, ca)` takes the same configuration
explicitly, so tests never mutate process environment.

A lookup never downloads pack bodies: it lists `packs/` (ListObjectsV2),
reads the last 109 bytes for the trailer, then the index region the trailer
names, both by `Range` — two small signed requests per pack. A pack whose
index cannot be read is skipped, because a lookup is a fetch plan and a
false "missing" costs only a re-upload. `403` is an error, never "absent".
3 tests against a loopback S3-shaped server (layout under the prefix, body
payload hash, range reads, session-token and 403 handling).

**HTTP/3 is now exercised, not just routed.** `avm-cas/tests/pack_h3.rs`
serves the pack endpoints over a loopback QUIC endpoint (`quinn` + `h3`) with
a self-signed certificate: PUT body, GET, list, lookup, manifests and
derivations all round-trip; the same repository opened without `--ca-file`
is refused. `pack_http.rs` and `pack_h3.rs` share `tests/support/mod.rs`, so
the two transports serve one repository implementation.

Measured 2026-12-10 (the 2026-11-28 figure was 199): `cargo test --workspace` →
**392 passed / 6 ignored / 0 failed** (avm-cas 70 + bootstrap 1, pack_h3 3,
pack_http 3, pack_s3 4, avm-cli 67, avm-eval 25, avm-exec 97 + 4, avm-manifest
37, avm-virtio 19, avm-vmm 29, avm-termux 7; the remaining `pack_*` suites
make up the difference); `cargo clippy -p avm-cas --all-targets -D warnings` clean;
graft-avm **29 passed**, `cargo clippy -p graft-avm --all-targets --no-deps -D
warnings` clean. Not covered: a real S3 endpoint (no credentials here) and a
public HTTP/3 server; both are exercised only against loopback mocks, and the
signer's correctness rests on the published vector.

## §9.5 Sprint 8.2 record — started 2026-11-28

**Geometric LSM compaction (`graft-avm::cover`, `graft-avm::compact`).**

`GAVMCV01` is a leveled cover: the header names its level and chunk count,
records are laid out in hash order and zstd-compressed, the index carries
`(stored_len, raw_len, codec)`, and a compact Bloom filter (10 bits per chunk,
3 probes) sits between the index and the trailer. `Cover::open` refuses a bad
level, an index/filter layout that disagrees with the trailer, a filter that
rejects a hash its own index holds (`FilterMissesOwnChunk` — a planner would
otherwise skip the very cover holding the chunk), unsorted or out-of-range
entries, an unknown codec, and a coverage mismatch. The trailer keeps a pack's
signature discipline: an Ed25519 signature covers every byte before the
signature field, and `verify_signature` refuses an unsigned cover. Chunks
decompress on read (`Cover::chunk` borrows raw records, owns zstd ones).

`compact::Policy` is size-tiered: the shallowest level holding `fanout`
(default 8) covers merges its **oldest** run into one cover at the next level,
and `MAX_LEVEL = 3` is never a source, so `level_span(n) = fanout^n`. Tests
pin the geometry (8 L0 packs × 4 chunks → one 32-chunk L1 cover; two 2-pack
L1 covers → one 4-chunk L2 cover), overlap dedup (9 chunks, not 16), and that a
level one short of `fanout` plans nothing. `compact_once` reads level-0 inputs
as packs and deeper inputs as covers, re-adds every chunk to a fresh writer,
and returns the input ids without deleting them. `Compactor::step` is one
background tick (a daemon drives it from its loop): at most one merge, then a
sweep. Inputs are retired with the timestamp of their replacement and stay
readable for `grace_secs` (default 3600; `--grace-secs` on a caller), so a
client that resolved an old cover just before a merge can finish.

Crash safety lives in the store: `DirStore::put` writes a hidden
`.<id>.cover.tmp` and renames it into place, `ids()` ignores temp files, and
`clean_tmp()` is the only restart cleanup — a killed compactor leaves garbage,
never a truncated `<id>.cover`. A missing input is an error, not a skip.
`DirStore` resolves an id to either form (an L0 `.pack` or a deeper `.cover`),
which is what lets one store hold both levels.

The crash window is injected for real, not inferred from the code shape: two
`#[cfg(unix)]` tests re-exec the test binary (`AVM_COMPACT_CRASH=before-rename`
or `after-rename`) and the child `kill -KILL`s itself inside `DirStore::put`;
the parent asserts the child died by **signal 9**. Before the rename nothing
becomes visible, exactly one temp file is left and `clean_tmp` removes it
(idempotently), a committed ref in a separate SQLite catalog still reads back,
and a retry produces a readable L1 cover. After the rename the cover is
complete and visible, no temp is left, the catalog still reads, and the retry
reproduces the **identical** cover id — output depends on the input set, not
on how far the killed run got. The child exits cleanly if the hook never
fires, so a no-op injection fails the signal assertion instead of passing.

Catalog schema **v2**: `pack_covers.level` (0 = uploaded L0 pack, 1..=3 =
cover) with a v1→v2 migration that leaves every existing row at level 0.
`packs_at_level(level)` is the compactor's input and `remove_pack(id)` retires
a row after the sweep. `Catalog::plan_fetch(hashes)` is the level-aware fetch
planner: per hash it picks the **deepest** recorded object whose range covers
it (then the largest), returns the union deepest-first, and lists an absent
hash once. The range is candidate narrowing — the caller still confirms with
the chosen cover's index/filter.

**Daemon wiring.** After every verified pack PUT, `avm-uploadd` runs one
compaction tick over its staged `packs/` and `covers/` (`--compact-fanout`,
default 8; `--grace-secs`, default 3600), writing covers through the same
atomic path and retiring inputs only after the grace period. `GET /covers`
lists them (id, chunks, level), `GET /covers/<id>` serves one, and
`POST /packs/lookup` answers covers **first** and offers an L0 pack only for
hashes no cover answers, so a client never fetches both. A compaction failure
is logged and never fails an upload: the L0 pack is already complete.

Measured 2026-11-28: graft-avm **60 tests** (was 29), avm-uploadd **11** (was
10), and `cargo clippy -p graft-avm -p avm-uploadd --all-targets --no-deps --
-D warnings` clean.

**The `s3:` backend against a real MinIO.** `avm-cas/tests/pack_minio.rs`
starts `minio server` from `MINIO_BIN` (or `PATH`) on a loopback port, creates
the bucket with a signed `PUT /<bucket>` built from `avm_cas::sigv4` itself,
then exercises pack put/get/list, the trailer+index range lookup, manifest
put/get, the derivation index and the absent answer. A wrong secret must be
refused with **403** — MinIO verifies the signature, so this fails if the
backend is only self-consistent. No binary prints a skip (a pass) unless
`AVM_REQUIRE_MINIO=1`, which makes a missing MinIO a failure rather than a
silent gap. Measured 2026-11-28 with nixpkgs
`minio-2025-10-15T17-29-55Z` (insecure package, allowed explicitly): **1
passed**, 0.35 s including bucket creation, and the loopback mock's three
tests still pass unchanged. Workspace: **392 passed / 6 ignored / 0 failed**
(re-measured 2026-12-10; 199 on 2026-11-28; graft-avm and avm-uploadd
are `../graft` and counted separately, above).

## §9.6 Sprint 8.3 record — started 2026-11-28

**Pack-URI range fetch, server half (`graft-avm::{cover,pack}`,
`avm-uploadd`).**

A plan is only useful if the client can read the bytes it names, so the
readers now expose where a chunk lives: `Cover::locate` and `Pack::locate`
return a `ChunkSpan { offset, stored_len, raw_len, codec }` straight from the
object's own index. Nothing is inferred from the layout — `chunk()` still
decodes from a whole file, `locate()` is the same lookup without the read.

`POST /packs/plan` is the range-carrying twin of `POST /packs/lookup`, with
the same order: covers deepest-first, then an L0 pack only for hashes no
cover answers, so a client never fetches the same chunk twice. Each object is
reported once with its `kind`, `id`, `level`, a `uri` (`covers/<hex>` or
`packs/<hex>`) and one range per chunk (`hash`, `offset`, `stored_len`,
`raw_len`, `codec`); the cover's Bloom filter is only a cheap skip *before*
the index, so a false positive falls through to the next candidate instead of
mis-planning. `missing` lists hashes no stored object holds. The daemon's
`lookup_packs` and `plan_packs` now share one body parser
(`requested_hashes`), so the two answers cannot disagree about what a valid
request is.

`GET /packs/<hex>` and `GET /covers/<hex>` honour a single
`Range: bytes=start-end` (or open-ended `bytes=start-`): a satisfiable range
is `206` with `Content-Range`, a last byte past the end is clamped as
RFC 7233 allows, and a first byte past the end is `416` with
`Content-Range: bytes */<len>` rather than an empty `206`. `Accept-Ranges:
bytes` is announced on the full-file answer too. Routing now returns a small
`Response` (status, headers, body) instead of a bare tuple, because a range
answer carries headers the old path had no way to send.

Measured 2026-11-28: graft-avm **60 tests** (unchanged; the new locators are
exercised through the daemon's HTTP tests), avm-uploadd **13 tests** (was 11),
`cargo clippy -p graft-avm -p avm-uploadd --all-targets --no-deps --
-D warnings` clean. The two new tests fetch, for a two-pack→L1-cover case,
every range the plan names and compare the bytes with the cover file's own
slice of that range, then check the 416; for an uncompacted pack (where
records are raw) the fetched range must equal the chunk itself, so the plan's
offset and length are measured against the payload rather than trusted.

**Pack-URI range fetch, client half (`avm-cas::cover`, `pack_repo`).**

`avm-cas` now reads the format the daemon writes. `cover::Cover::open`
parses `GAVMCV01` and checks every invariant its writer guarantees — the
trailer describes the file exactly, the index is sorted and points at records
that agree with it, the Bloom filter admits every hash in the index, and
`coverage` is the digest of the index's hashes — then `locate` answers the
same `ChunkSpan` the plan is built from, `chunk` decodes one record, and
`ChunkSpan::{range_header, decode}` is what a range fetch needs on the bytes
it got back. `Pack::locate` is the L0 twin, so a plan can be checked against
the object on either side. The format is defined in `../graft` and repeated
here; §9.3's no-cross-repo-dependency rule still holds, so the reader is a
second implementation rather than a link.

`PackRepo::plan_fetch` asks the repository (`POST /packs/plan`) over
`http:`/`https:`/`http2:`/`h3:`; `fs:` computes the same plan locally from
its `covers/` and `packs/` directories, and `s3:` refuses by name — that
backend has no plan endpoint and a guess would be worse than an error.
`fetch_plan` then reads each range with one `Range` request and verifies every
chunk against the digest it was planned for (and against its `raw_len`), so a
wrong, short or substituted answer is a corrupt read rather than a silent
substitution; `fetch_planned` is plan-plus-fetch in one call. On the transport
side, `HttpStore`'s request path is split into a status-and-body `send` (with
an extra-header slice) plus `request`/`request_with`, and `h3_send` now
carries those headers too — one code path for a plain GET, a batched POST and
a range.

Measured 2026-11-28: `cargo test -p avm-cas` **79 passed, 0 failed, 5
ignored** (was 75; the four new tests are in `tests/pack_ranges.rs`: the
reader locates and decodes every record and rejects a flipped record byte; a
plan over **h2c** (`http2:`, real HTTP/2 prior knowledge against a loopback
`h2` server) names the ranges that hold each chunk and `fetch_plan` returns
exactly those bytes, with the plan's spans compared against the cover's own
index; `fetch_planned` does both in one call; and an endpoint that answers
`200` instead of `206` is refused rather than sliced at the wrong offset).
`cargo clippy -p avm-cas --all-targets --no-deps -- -D warnings` clean. The
reader was also checked once against a cover written by `graft-avm`'s own
`CoverWriter` (level 2, three zstd records: opened, located, decoded; that
one-off check is not committed).

**Consistent-hashing regional caches (`avm-cas::regional`).**

`Ring` is the routing primitive: 256 virtual points per region at
`blake3(name#replica)[..8]`, and an object's owner is the first point
clockwise from `blake3(uri)`. Because the points do not depend on how many
regions exist, a membership change only moves the keys the changed region
owned — the property the test asserts key-by-key for 512 keys over
`{alpha, beta, gamma}`, then over `{alpha, beta}` (a key may only move if
`gamma` owned it) and over `{alpha, beta, gamma, delta}` (a key may only move
*to* `delta`). `order` is the same walk restricted to distinct regions, and
it is the failover order.

`RegionalProxy` puts that ring in front of a set of regional repositories with
one `origin` behind them. `get_object` asks the owner; a **miss** goes to the
origin and the bytes are written into the owner with
`PackRepo::put_object` — which verifies the bytes against their format *and*
the id in the uri before they can become another client's hit — so a cold
region is filled rather than shadowed by asking a neighbouring region. A
**failure** (a transport error, not an absence) walks the ring, so one bad
node costs a retry; that answer is counted as a fallback, not a hit on the
owner. `get_pack` additionally re-parses the pack and checks it names its own
digest. `fetch_planned` plans against the origin (the only party that knows
every object) and reads each planned range from the owning region; on a
region miss it fills the whole object once and slices from the verified bytes,
so a second range in the same object is a region hit. A rejected fill is
counted in `fill_failures` and the fetch still returns: a cache that cannot
be warmed is a performance problem, not a failed read, but it is not silent
either. `ProxyStats::{hits, fallbacks, misses, fills, fill_failures,
lookup rate}` is the measured hit rate the acceptance criterion asks for.

Measured 2026-11-28: `cargo test -p avm-cas` **84 passed, 0 failed, 5 ignored**
(was 79; five new tests in `tests/pack_regional.rs`, over real `fs:`
repositories): the ring's minimal-movement and failover-order properties; a
miss filling only the owning region (`(hits, misses, fills) == (0, 1, 1)`,
then `(1, 1, 1)` with `hit_rate == 0.5`, and the other two region directories
still cold); a broken owner (a root that is a regular file, so an I/O error,
not an absence) falling over to the next region with `fallbacks == 1` and a
clean origin; a planned fetch filling one object for two ranges (one miss +
one hit) and serving both from the region on the next call (three hits over
four lookups); and absent hashes reported `missing` without a region lookup.
`cargo clippy -p avm-cas --all-targets --no-deps -- -D warnings` clean.

**The same plan travels over HTTP/3.** The h3 test server predated both
endpoints, so the transport carried a `Range` header that nothing measured.
The shareable mock (`tests/support/mod.rs`) now answers `POST /packs/plan` and
a `Range` GET (206 with `content-range`, 416 when the range does not fit) from
one implementation, and `pack_ranges.rs` (h2c) and `pack_h3.rs` both serve
from it — so a protocol difference cannot hide behind a second repository.
`a_plan_and_its_ranges_are_served_over_http3` plans two chunks of a level-2
cover over `h3:`, asserts the plan names that cover at level 2 with two
ranges, fetches both, and checks the decoded bytes equal the chunks (the
records are zstd-compressed, so the range has to be sliced and decoded rather
than returned whole) and that every request on that connection carried the
bearer token. Measured 2026-11-28: `cargo test -p avm-cas` **85 passed, 0
failed, 5 ignored**; clippy clean.

**Planned ranges are streamed in parallel over one HTTP/2 connection
(`PackRepo::fetch_plan_with`).** A plan is range-addressable, so the ranges do
not have to be read one after another; they are now read up to
`RANGE_CONCURRENCY` (8) at a time and, over `http2:`/`h2c:`, as concurrent
streams on the one connection the plan request already opened — `reqwest`
keeps one HTTP/2 connection per origin, and its `send` path takes only a
`Range` header, so nothing client-side serialises them. `https://` gets the
same treatment when ALPN yields HTTP/2. `fetch_plan` is the default entry
point (`fetch_plan_with(plan, RANGE_CONCURRENCY)`); `fetch_plan_with` is the
honest knob. At the time of this commit `concurrency` was a **ceiling, not a
promise**: `h3:` still opened a QUIC connection per request in `h3_send` and
the `fs:` store reads inline on the runtime thread, so both stayed at one lane
(the H3 half was closed later in the sprint — see "The HTTP/3 range fetch is
multiplexed too" below; `fs:` is still one lane by design). Verification is
unchanged and still per range: each answer is decoded from its `ChunkSpan`
and re-hashed against the digest it was planned for, and the first failure
aborts the fetch, dropping the ranges still in flight (cancelling their
streams) rather than storing an unverified chunk, so a corrupt answer cannot
hide behind an earlier success.

The measurement is structural rather than a wall-clock comparison, because a
timing assertion would be a flake and an overlap counter is not: the h2c
test server (`serve_h2_counted`, `pack_ranges.rs`) now counts accepted TCP
connections and the peak number of `Range` responses it was writing at one
moment, holding every range response for 100 ms so a sequential reader cannot
overlap by scheduling luck. `planned_ranges_are_read_in_parallel_over_one_
http2_connection` serves one 8-chunk L0 pack, plans all eight, fetches them,
and requires `peak == 8` and `connections == 1` — the batch overlapped, and
it did so without a connection per range. The same test then fetches the same
plan from a second counted server with `fetch_plan_with(&plan, 1)` and
requires `peak == 1`, so the counter is shown to be able to report the
negative. The check bites: mutating `fetch_plan`'s default to one lane makes
the test fail with `the ranges were not read in parallel` (`left: 1, right:
8`), and restoring it passes. Measured 2026-11-28: `cargo test -p avm-cas`
**86 passed, 0 failed, 5 ignored** (was 85); `cargo clippy -p avm-cas
--all-targets --no-deps -- -D warnings` clean.

**The ring answers the wire protocol (`avm-cas::serve`, `avm-pkg serve`).**
The proxy was a library front with nothing listening; `RegionalServer` is now
the listener. `bind(listen, Arc<RegionalProxy>)` returns the bound address
(port `0` picks one) so a caller can print where to point a client before
serving, and the proxy is shared rather than consumed so the daemon reads
`ProxyStats` from the object it serves from. `serve()` is h2c prior knowledge
— the same transport a `http2:`/`h2c:` locator speaks — and it routes the
origin daemon's read surface: `POST /packs/plan`, `POST /packs/lookup`,
`GET /packs`, and `GET`/`HEAD` on `packs/<hex>` and `covers/<hex>` with an
optional `Range`. The *plan*, the *lookup* and the *listing* come from the
origin, because only the origin knows every object (a region is a subset of
it); the **bytes** come through `RegionalProxy`, so a cold owner is filled
once and every later range is a region hit. Writes are refused: `PUT` and
`DELETE` answer `405` naming the origin, since a regional cache is a fetch
front, not a second place to publish packs (a fill is the proxy's own verified
`put_object`).

Ranges follow the origin daemon's RFC 7233 reading: `206` with `Content-Range`
for a satisfiable single range, a last byte past the end clamped, a first byte
past the end `416` with `Content-Range: bytes */<len>` (not an empty `206`),
and a form this server does not implement — a multi-range list, another unit —
*ignored* (`200`, the whole object) rather than answered wrongly, which is what
the RFC allows and what a client can verify against its plan. Concurrent
ranges of one object are serialised behind one object read (`ObjectLocks`, a
per-uri async lock whose entry is dropped when nobody waits, so the map is
bounded by objects in flight): a plan fans out to one range per chunk and the
parallel client would otherwise start one cold read per range and fill the
same object from the origin several times. Different objects still read in
parallel. `avm-pkg serve --origin LOCATOR --region NAME=LOCATOR… [--listen
HOST:PORT] [--ca-file PEM]` constructs exactly that and prints the bound
address before blocking on `serve()`; it refuses a missing `--origin`, a
missing `--region`, and a `--region` without `NAME=LOCATOR` before it binds.

Measured 2026-11-28: `cargo test -p avm-cas` **91 passed, 0 failed, 5 ignored**
(was 86; three integration tests in `tests/pack_serve.rs` over a real
`http2://` client and three `fs:` regions, plus two unit tests for the `Range`
parser and slicer), and `cargo test -p avm-cli` **29 passed** (was 28; the
refusal test above). The serving test is deliberately measured against a
broken origin: after the first plan-and-fetch fills the owner,
`origin/packs` is renamed away and the *same* plan is fetched again — the
bytes still arrive and the counters move from `(hits, misses, fills) ==
(1, 1, 1)` to `(3, 1, 1)` with `hit_rate == 0.75`, which is only possible if
the range answers came from the ring. Only the region the ring names holds
the pack, which is the same claim from the filesystem's side; a write to the
front is refused with `405` and leaves every region empty; a range starting
at end-of-object is `416` and an absent object is `404` through the client's
own `get_range`/`get_object`. `cargo clippy -p avm-cas --all-targets
--no-deps -- -D warnings` clean (`avm-cli` still carries pre-existing lints at
`main.rs:329`/`:1055` — this change adds none of them).

**The legacy v1 transport runs on packs (`avm-cas::legacy`).** Sprint 7.1 put
the v1 transfer logic behind `StoreBackend`/`RemoteTransport` *so that* the
backing could be substituted, and `LegacyAdapter` is that substitution for the
remote side: it implements `RemoteTransport` over a `PackRepo`, so
`has_chunk`, `missing_chunks`, `push_chunks`, `pull_chunks`, `push_manifest`,
`fetch_manifest` and `pull_manifest` keep their v1 contracts with the bytes in
packs. Writes are read/write-through in one direction — the adapter asks
`lookup` which ids no pack holds, reads only those from the store, refuses a
local chunk that does not hash to its id, and writes **one immutable L0 pack**
per push (a pack is the repository's write unit, so N chunks are one object,
not N). Reads go through `fetch_planned`, so each chunk is decoded from its
planned range and re-hashed against the digest it was planned for, and a chunk
no pack holds fails the call (`chunk <hex> is in no pack`) instead of
shortening it — the same refusal the v1 client makes when a chunk vanishes
between listing and fetch. Manifests keep the v1 fail-closed order:
`put_manifest` accepts bytes only if they reproduce the identity they are
addressed by, the derivation-index entry is written *after* the manifest so a
half-finished push cannot advertise a derivation, `pull_manifest` persists
only after the identity check, and `StoreBackend::put_manifest` still refuses
a manifest whose chunks are absent. `pull_chunks` needs a plan-capable
repository (`fs:` or an HTTP endpoint); `push_*` works on every backend,
`s3:` included.

What it is not: a **v1 wire listener**. An old client process still speaks the
REST protocol to a server; this is the transport seam, so the sync logic runs
unmodified on packs in-process, and a network front for legacy clients is the
remaining step (see below).

Measured 2026-11-28: `cargo test -p avm-cas` **94 passed, 0 failed, 5 ignored**
(was 91; three tests in `tests/pack_legacy.rs`). A two-chunk cell pushed into
an `fs:` repository is exactly **one** `.pack` with **no `chunks/`
directory**; pushing the same ids again travels nothing and writes nothing
(the packs are the index); a **fresh** `ChunkStore` pulls both chunks and the
manifest back through the plan, with the values, the chunk list and the
`drv_hash` equal and `lookup_derivations` answering the manifest id; the
probes agree with the packs before and after a push; and a chunk no pack holds
fails the pull (as does an absent manifest, with `NotFound`).
`cargo clippy -p avm-cas --all-targets --no-deps -- -D warnings` clean.

**The HTTP/3 range fetch is multiplexed too (`H3Session`).** `h3_send` used to
build a QUIC endpoint, handshake and driver task per *request* and close the
connection when it answered — so a plan's ranges paid one handshake each and
`range_lanes` deliberately kept `h3:` at one lane, which meant H3 was the one
transport that could not stream a plan. The store now keeps **one session**
behind a `futures::lock::Mutex<Option<Arc<H3Session>>>`: DNS, TLS, the QUIC
handshake and the driver task happen once, and every request clones `h3`'s
`SendRequest`, which opens its own bidirectional stream on that connection.
The session struct holds the quinn `Endpoint` (the UDP socket must outlive the
connection) and the `Connection`, so a session that has died is noticed with
`close_reason()` before a request is sent into it; any request that still fails
at the transport drops the cached session, so the next call handshakes again
instead of a dead connection poisoning the repository for the process. Because
the last `SendRequest` clone is what closes an h3 connection, the cached handle
is also what keeps the session open between calls. `range_lanes` no longer
excludes `H3`, so `h3:` gets the same `RANGE_CONCURRENCY` lanes as `http2:`, and
`pack_ranges.rs`'s HTTP/2 measurement still stands as the h2 half.

Measured 2026-11-28: the h3 test server (`pack_h3.rs`) now counts accepted QUIC
connections and the peak number of `Range` responses it was writing at one
moment, holding each for 100 ms so a sequential reader cannot overlap by
scheduling luck. `planned_ranges_are_streamed_over_one_http3_connection`
serves one 8-chunk L0 pack, plans all eight ranges, fetches them, and requires
`peak == 8` and `connections == 1`. Both counters bite: excluding `H3` from
`range_lanes` fails the peak assertion (`left: 1, right: 8`), and removing the
session cache (a fresh `connect_h3` per request) fails the connection
assertion (`left: 9, right: 1` — the plan plus eight ranges). With the change
restored the test passes. `cargo test -p avm-cas` **95 passed, 0 failed, 5
ignored** (was 94); `cargo clippy -p avm-cas --all-targets --no-deps --
-D warnings` clean.

**The v1 wire front: `LegacyServer`, on the same proxy
(`--legacy-listen`).** The transport above moves bytes for code that calls
`RemoteTransport` in process; a client *binary* from before the pack protocol
still speaks the v1 REST protocol over the network, so `LegacyServer` answers
that protocol from the *same* `RegionalProxy`. It listens on **HTTP/1.1**
because that is what `Remote` and every older client speak (`reqwest` without
prior knowledge), so the workspace gained `hyper`/`hyper-util`/`http-body-util`
— all three were already in the lock as reqwest's own dependencies, no new
transitive graph.

The two directions are the ones the acceptance row names:

* **Read-through.** `GET /chunks/<hex>` plans against the origin and reads the
  range through the regions, exactly as a `http2:` client of `RegionalServer`
  does, so the first pull fills the owner and the next one is a region hit.
  `HEAD`/`POST /chunks/missing` answer from `lookup` (plus the spool, below);
  manifests and derivations are the origin's, since regions cache pack bytes
  only.
* **Write-through.** `PUT /chunks/<hex>` decodes a `Content-Encoding: zstd`
  body the way the v1 client sends it (raw bodies are legal too) and refuses a
  body that does not hash to its id with `409` before anything is stored. The
  chunk is then **spooled**: the v1 protocol has no batch write, and one pack
  per chunk would make every small chunk an object, so spooled chunks become
  **one immutable pack** at `FLUSH_CHUNKS` (64) / `FLUSH_BYTES` (8 MiB) or —
  the load-bearing one — *before a manifest PUT is accepted*, which is the
  point at which a v1 push is complete. A manifest therefore can only land
  naming chunks the origin holds. A failed flush puts the chunks back in the
  spool (the `201`s already sent describe bytes the front owes, so a retried
  push must find them spooled, not acknowledged twice), a repeated PUT of a
  chunk already in a pack is a `201` no-op, and `POST /chunks/missing` counts
  the spool so a second push travels nothing. The window this leaves: a push
  that stops before its manifest can leave spooled chunks behind, and a
  restart drops them — the client's missing-only retry then re-sends them.

`avm-pkg serve` grew `--legacy-listen HOST:PORT`, so one process fronts both
protocols: plan/range over h2c on `--listen`, the v1 REST protocol on
HTTP/1.1 on `--legacy-listen`, both over the same ring and origin.

Measured 2026-11-28: `cargo test -p avm-cas` **98 passed, 0 failed, 5 ignored**
(was 95; three tests in `tests/pack_v1.rs` driven by the real `Remote` v1
client over plain HTTP/1.1, against three `fs:` regions and an `fs:` origin).
A three-chunk cell pushed through the front is spooled (the origin still holds
no pack) and can be **pulled from the spool** before it is flushed; pushing
the manifest flushes it into **exactly one** `.pack`; a fresh store then pulls
all three chunks through the ring with `(hits, misses, fills) == (2, 1, 1)`
(one miss filled the owner, the next two were region hits) and only the ring's
owner region holds the pack; `pull_manifest`, `derivation_manifest` and
`lookup_derivations` all answer from the origin. A chunk body that does not
hash to its id is `409` and is not stored, and an unknown v1 route is `404`
rather than a silent success. `cargo clippy -p avm-cas --all-targets
--no-deps -- -D warnings` clean. As a CLI smoke (not committed): `avm-pkg
push --remote http://127.0.0.1:…` of a 200,000-byte, five-chunk cell wrote
**one** pack to the origin and left both regions cold; `avm-pkg pull --remote
http://…` into an empty store fetched all five and reproduced the file
byte-for-byte, leaving the pack in exactly the region the ring names.

**TLS terminates in the listener (`RegionalServer::bind_tls`).** The h2c front
from before left an `https://` client to whatever reverse proxy happened to sit
in front of the daemon; `avm-pkg serve --tls-cert PEM --tls-key PEM` now does
the termination itself, so an `https://` client reaches the ring with nothing
in the way. TLS is the *transport*, not a second front: `bind_tls` sets the
rustls configuration on the same `RegionalServer`, the accept loop wraps each
socket in a `tokio_rustls` acceptor and hands the resulting stream to the same
`h2::server::handshake`, and the route table, `ObjectLocks`, ring lookups and
range answers are unchanged — the connection function became generic over
`AsyncRead + AsyncWrite` and nothing else moved. ALPN offers **`h2` only**:
the pack routes have only ever been served over HTTP/2, and a front that also
negotiated HTTP/1.1 would hand the pack protocol to a client that cannot read
it. The pair is read (PEM chain, PEM private key) at bind time, so a missing or
mismatched file is refused before a port is reported as ready, and the CLI
refuses half a pair rather than starting on cleartext. `serve` reports the
scheme it bound (`https://…`) from `RegionalServer::scheme()`.

**`avm-pkg serve` logs every request and answers a `/stats` scrape.** The ring
already counted `ProxyStats` (`hits`/`fallbacks`/`misses`/`fills`/
`fill_failures`, and `hit_rate()`), but nothing read them while serving, and no
listener counted connections — so "is this front doing its job" needed a
profiler. Both listeners now share a `ServerStats`
(`RegionalServer::stats()`, `LegacyServer::stats()`): accepted connections and
open ones, two relaxed atomic counters behind a guard that decrements on drop,
so a client whose TLS handshake fails is counted as taken and a closed
connection is not left open. Each request is one stderr line — `avm serve:
<peer> <METHOD> /<path> <status> <bytes>B <ms>ms` from the h2 front, `avm v1:
…` from the v1 front — because a fetch front's traffic is what an operator
looks at per request, not as a summary printed later. `GET /stats` answers the
same numbers as JSON (`hits`, `fallbacks`, `misses`, `fills`, `fill_failures`,
`lookups`, `hit_rate`, `pack_connections`, `pack_open`, `v1_connections`,
`v1_open`): `hit_rate` is a fraction (or `null` before the first lookup) and
the v1 pair is `null` when that front is not running. `RegionalServer::
watch_v1()` shares the v1 counters, so one scrape of the pack listener covers
both protocols. The route speaks the listener's transport — h2c, or h2 behind
TLS — which is the only protocol this front serves.

**A full pull goes through the front.** `GET /manifests/<hex>` answers the
origin's manifest bytes: a manifest is identity-addressed metadata, not a pack
or cover, so `put_object` refuses it and a ring lookup could only miss — the
read goes to the origin deliberately, and no region gains a manifest. The
front also maps the wire's extensionless object names onto the repository's
stored form: a client's whole-object read asks `GET /packs/<hex>` (and
`covers/<hex>`), while the repository holds `packs/<hex>.pack`
(`covers/<hex>.cover`), so `read_object` derives the stored path; plans
already name that stored form and both are answered. Without that mapping a
whole-pack GET was a `404` even though the range path worked, and without the
manifest route `avm-pkg pull --packs` reached the front, planned, and then
could not fetch the manifest. `a_full_pull_is_answered_through_the_served_ring`
now drives `cmd_pull` over `http2://` against a real `RegionalServer` and
asserts three chunks and one pack, with every chunk in the store.

**Both fronts can be closed with a bearer token.** `RegionalServer::
require_token` and `LegacyServer::require_token` set one credential (CLI:
`serve --token` or `AVM_FRONT_TOKEN`), and a request that does not carry
exactly `Authorization: Bearer <token>` — an absent header, a wrong token, or
another scheme — is answered `401` with `WWW-Authenticate: Bearer` before any
route runs, `GET /stats` included. So a scraper needs the credential too, and
no ring work (no plan, no region read, no fill) happens for an unauthorized
request. The same setting closes both fronts, so `--legacy-listen` cannot stay
open beside a closed pack listener; the whole header value is compared, so a
URL or query credential is not a substitute, and the token is never echoed in
the refusal or the log. Without `--token` the front is exactly what it was —
open, which is what the existing tests and the demo use — and the startup line
says which mode it is in (`auth: bearer token required` / `auth: open`).

Measured 2026-11-29: `cargo test -p avm-cas -p avm-cli` **135 passed
(102 + 33), 5 ignored**, 0 failed. `pack_serve.rs` gained
`an_https_client_reaches_the_ring_through_the_tls_front`: a real rcgen
self-signed certificate for `127.0.0.1`, served by `bind_tls`, and a real
`https://` `PackRepo` — one plan, two ranges read through the ring with
`(hits, misses, fills) == (1, 1, 1)`, then `(3, 1, 1)` after the origin's packs
are parked (so the bytes are the ring's, not a pass-through). Three claims
carry it: a client that does **not** trust the certificate never gets a plan
(the CA file is load-bearing), the same port refuses an `http2://` client
without any HTTP status (a cleartext client meets the handshake, not the
routes), and making the ALPN list `http/1.1` fails the test at the trusted
client's first request — so `h2` is measured rather than assumed. CLI smoke
(not committed): `serve --tls-cert cert.pem --tls-key key.pem` printed
`serving packs on https://127.0.0.1:18443`; `openssl s_client -alpn h2
-CAfile ca.pem -verify_return_error` reported `Verification: OK`, `ALPN
protocol: h2`; an `http2://` pull against that port failed as a transport
error, and an `https://localhost` pull passed TLS and reached routing. The stats route is measured by
`the_stats_route_answers_the_ring_and_connection_counters`: after one plan and
its two ranges, `GET /stats` answered `hits: 1, misses: 1, fills: 1,
lookups: 2, hit_rate: 0.5, pack_connections: 1, v1_connections: null` — the
second range was a region hit, and the scrape rode the client's one h2
connection rather than opening a second. The request log is the same run's
stderr: one line per request, e.g. `avm serve: <peer> GET /manifests/<hex> 200
135B 0ms`, then `POST /packs/lookup 200 91B 0ms` and `GET /packs/<hex> 200 …`
— the manifest, lookup and pack a full pull asks for in order. Authentication
is measured on both fronts:
`a_front_with_a_token_refuses_a_request_that_does_not_carry_it` gets `401` for
the scrape and for a plan with no header and with a wrong token, then a plan,
its bytes and the scrape with the right one (`hits: 0, misses: 1, fills: 1`),
and `a_v1_front_with_a_token_refuses_a_request_that_does_not_carry_it` checks a
raw `GET /chunks/<hex>` is `401` with `WWW-Authenticate: Bearer`, then drives
the real `Remote` client with the token through a push and a pull. CLI smoke
(not committed): `serve --token s3cr3t` printed `auth: bearer token required`;
`curl --http2-prior-knowledge /stats` was `401` with `www-authenticate: Bearer`,
`Bearer nope` was `401`, and `Bearer s3cr3t` was `200` with the counters
(`hit_rate: null`, no lookup yet), each logged as one `avm serve:` line.

Nothing in 8.3 is left open in these listeners: the planner, the range fetch,
the ring and its v1 transport, TLS, per-request logging, `GET /stats`, the
manifest route and bearer authentication are all shipped above. What remains
is outside them: `avm-uploadd`'s staging seam is in `../graft`, not here, and a
shared bearer token is one secret for the whole front rather than per-client
authorization, so an exposed front still wants a network boundary (and a
secret with real rotation) in front of it. Nothing here reports those as
delivered.

**The adapter has a shipped caller: `avm-pkg push|pull --legacy`.** A trait
implementation nobody calls is a seam with no evidence it fits, so the flag
drives the same two commands through `LegacyAdapter` instead of the pack-native
path. It is accepted only over a **pack** locator (`fs:`, `http2:`, `h2c:`,
`quic:`, `h3:`, `https+quic:`, or `--packs`); a plain `http(s)` URL — which is
the Sprint 5/6 chunk REST cache, not a pack repository — is refused with a
message naming the pack locators rather than silently ignored, since running
the v1 transport against the v1 protocol would prove nothing. `push --legacy`
calls `push_chunks` and `push_manifest` on the adapter: the write is the same
one immutable L0 pack the pack path writes, so the report keeps its keys and
adds `via: legacy-adapter`; the adapter's inherent
`push_chunks_reporting` returns the pack id alongside the count, so `--legacy`
reports `pack` too instead of leaving it null. `--legacy` writes an **unsigned**
pack (the v1 transport has no signing step), so `--legacy --pack-key` is
refused rather than quietly dropping the key. `pull --legacy` calls
`fetch_manifest` (the adapter verifies the manifest against the id it was
asked for), then decides trust *before* a byte is fetched, then `pull_chunks`
— planned ranges, missing chunks only — and persists the manifest last, the
same fail-closed order as the pack path. Its report says `packs_fetched: null`
because no whole pack is downloaded for a few wanted chunks; the bytes come
from the ranges the plan named, which is the claim the `fs:`/`h2c:` counters in
`pack_legacy.rs`/`pack_v1.rs` measure from the server side.

Measured 2026-11-29: `cargo test -p avm-cli` **31 passed** (was 29).
`legacy_flag_runs_the_v1_transport_over_a_pack_repository` puts a 300 KB cell,
pushes it with `--legacy` (one `.pack` in the repository, `pack` non-null), and
pushes again (`chunks_sent: 0` — the adapter asks before it reads); a fresh
store then pulls with `--legacy` and reproduces the file byte-for-byte, and a
second pull from the same store fetches nothing. The same test's
`via: legacy-adapter` assertions are what fail if the branch ever falls through
to the pack-native path.
`legacy_flag_refuses_a_chunk_cache_url_and_pack_signing` pins the two refusals
above. `cargo test -p avm-cas -p avm-cli` **129 passed (98 + 31), 5 ignored**
across the suites; `cargo clippy -p avm-cas --all-targets --no-deps -- -D warnings`
clean (`avm-cli`'s pre-existing lints are unchanged by this: the two files carry
the same six test-lane lints before and after).

## §9.7 Sprint 9.1 record — started 2026-11-29

**aarch64 cells link: the one relocation they carry is measured, not
imputed.** Cranelift's capture backend was host-only (`CaptureModule::new`
takes `cranelift_native`), so no aarch64 cell could be produced and the linker
could not be written against real kind names. `CaptureModule::for_target`
builds the same backend for an explicit triple (`isa::lookup`, behind the
`cranelift-codegen` `arm64` feature) and `cps2cell` takes an optional third
argument for it. Capturing the CPS call fixture for
`aarch64-unknown-linux-gnu` measures **`Arm64Call`**, addend **0**, at the `BL`
site — that literal is what the cell's K region carries, and it is what the
linker now applies (`arm64_call_is_a_bl_with_a_word_offset`): imm26 =
(S + A − P)/4 with the `0x94` opcode preserved, the trailing `ret` untouched, a
negative offset kept signed, and a target outside ±128 MiB refused rather than
truncated (a veneer is not in the cell format).
`aarch64_capture_emits_the_call_reloc_the_linker_applies` pins the producer
side — the kind string and the `0x94` opcode in the captured bytes — with no
aarch64 hardware involved.

The header's `arch` is now load-bearing in the linker, not merely parsed. A
kind belongs to one instruction set (`Abs4`/`Abs8` are neutral), so an x86 rule
in an `aarch64` cell or `Arm64Call` in an `x86_64` cell is refused with both
names in the message; patching bytes a rule does not describe would be a
mis-link that only surfaces at run time. An unknown kind is still a hard error,
so an aarch64 form this coverage does not know fails loudly instead of linking.

Measured 2026-11-29: `cargo test -p avm-exec` **20 passed**, `cargo test
--test cell_capture` (bridge) **4 passed**, both 0 failed; `cargo clippy -p
avm-exec --all-targets --no-deps -- -D warnings` clean. CLI smoke (not
committed): `cps2cell in.cps out.avce aarch64-unknown-linux-gnu` printed `arch
aarch64` and wrote an AVCE whose arch field is `aarch64`, with 8 text bytes
against the host's 14 for the same CPS — real cross codegen, not a relabelled
host cell.

Still open in 9.1, and why: the other two parts are untouched. `pivot_root`
plus read-only input bind mounts need in-namespace mount surgery through
`unshare(1)` (the runner keeps its zero-`unsafe` policy), and the mount
namespace is still "host tree visible, scrubbed env + staged cwd"; a host that
blocks userns degrades to capability gating and says so. The `cell.json`/memfd
handoff is likewise unchanged — the builder still stages hex JSON. Nothing
here reports those as delivered, and no aarch64 cell *runs* on this host:
linking is measured on bytes, execution is not. The bridge change also means
the release `.so` must be rebuilt (`make bridge`) before the OCaml `austral`
binary picks up the new emission path.

## §9.8 Task 9.1 continued — memfd handoff and `pivot_root` isolation (2026-11-29)

**The image is a descriptor, not a staged file.** `run_image` renders the
linked image, writes it to an anonymous `memfd` (`rustix::fs::memfd_create`,
no `CLOEXEC`, so the child inherits it) and spawns the executor with
`--image /dev/fd/<n>`; the loader keeps the descriptor open until the child
exits, then drops it. There is no `cell.json` in the staging directory and no
copy that outlives the run: the two tests that drive a real child now assert
`--image /dev/fd/` **and** that a `cell.json` probe in the child's cwd finds
nothing, so the absence is measured rather than assumed. The format is
unchanged — `render_image` still emits the same JSON — so the executor
contract (`exec-image.rs`, `examples/nix-pkg`) is untouched; only its
transport changed.

**A probed pivot tier makes the root hermetic.** `Isolation` gained
`pivot_root`, probed by performing the same operations the runner will: the
full namespace tier, `/nix/store`, a util-linux `umount` in the store, a
tmpfs root, a fresh `/proc`, `pivot_root` and the old root detached. It is
`false` unless all of that works, and the probe itself was the bug that made
the tier read false at first: pivoting into a bare tmpfs left the store
`umount` unreachable, so the probe now binds `/nix/store` exactly as the
prelude does. `Runner::hermetic(true)` is opt-in and can only turn on when
the probe holds; `run_image` opts in, and so does a build that declares a
host toolchain (§9.13).

The prelude (`HERMETIC_PRELUDE`) is one `sh` script: a tmpfs root, `/nix/store`
read-only, the staging directory mounted at its own path, the program and
(for a `#!` script) its interpreter resolved to its store path, `/proc` and a
`/dev/fd` symlink, then `pivot_root("$root", "$root/oldroot")`, the old root
detached, `cd` to the staging path and `exec`. `/usr`, `/etc`, `/home` and the
host's `/tmp` are simply not in that root. Only the bound interpreter may
live under `/bin`, which is what lets the same `#!/bin/sh` fixtures run in
both modes.

Measured 2026-11-29: `cargo test -p avm-exec` **21 passed**, `cargo test -p
avm-cli` **33 passed**, both 0 failed; `cargo clippy -p avm-exec --all-targets
--no-deps -- -D warnings` and `cargo fmt --check` clean. The new
`a_hermetic_child_sees_no_host_tree` asserts `/usr=[/usr/*]`, `/etc=[/etc/*]`
and `/home=[/home/*]` (absent), `bin=[/bin/sh]`, `store=yes`, the staged input
readable from the cwd, and a marker file in the host's `/tmp` **absent** —
while the staging directory (which lives under `/tmp`) is mounted by its own
path. On a host without the tier it records the degradation instead of
asserting. `examples/nix-pkg/run.sh` ran end to end: **13 cells executed**
through `avm-pkg load --exec` (gate, relocation, memfd handoff, pivot, call),
so the descriptor path is exercised by the real executor binary, not only by
shell fixtures.

**`make lint` is green again.** The four pre-existing clippy findings in
`safestos/cranelift/src/capstd_mod.rs` (`err().expect(..)` twice, a `&PathBuf`
argument, a `let _ =` on a unit value) are fixed for their own sake —
`map(|_| ()).expect_err(..)`, `&Path`, a plain call — and the three files whose
formatting had drifted (`capstd_mod.rs`, `module.rs`, `tests/capstd_tests.rs`)
are formatted. `cargo clippy --all-targets -- -D warnings` and `cargo fmt
--check` both pass for the bridge.

Still open, and why: the hermetic root exposes all of `/nix/store` read-only,
not a per-cell closure — it is the runtime the executor needs, and computing a
minimal closure is a different problem. A build reaches the pivot tier only
when the caller opts in (`--hermetic`) *and* names the toolchain it needs
(§9.13); without that it keeps the non-pivot runner and sees the host tree.
The probe leaves one throwaway temp directory per process (the tools that
could remove it are inside the root being detached). And `aarch64` linking is
still byte-level: nothing aarch64 executes on this host.

## §9.9 Task 9.2 — helper-folded recipes (2026-11-29)

**Folding the helper needs two passes, not one.** `DerivAst` could be taught
to fold `Stdenv.stdenv(...)`, but a real compile never reached it: the typed
constant-expression validator (`TypingPass.is_constant`) rejects every
`TFuncall`, so the module failed with `The expression is not a valid constant
expression` before the exporter ran. The fix is a single shared predicate,
`PkgHelper.is_pure` (module `Stdenv`, name `stdenv`), used by both: the
validator accepts a call only when the predicate holds **and** every argument
is itself constant, and the exporter folds exactly that call. A second helper
cannot be admitted by one and refused by the other, and any other call is
still a hard error naming it.

The fold decodes the helper's five positional arguments (`name`, `version`,
`sources`, `deps`, `env`) into the same `derivation` a literal record builds,
with `builder_symbol = "stdenv.build"` — the value `avm-eval` keys the
standard build on, and the reason the stdlib helper and this fold must change
together. Arity is checked, so a short call is a compilation error rather than
a partially built recipe. `stdlib/pkg/Bootstrap.aum` keeps its literal records
(the Rust text reader pins each field), and its docstring no longer says the
call is impossible.

Measured 2026-11-29: `dune runtest --force` **333 tests in 34 suites**, all
passing; `test/DerivAstTest.exe` **15 tests** (three new: the fold equals the
literal plan, a four-argument call is rejected, an unknown helper is
rejected). A real compile of a module whose constant is
`stdenv(name => "folded", version => "1.0", sources => Cons("aa11", Nil()), deps => Nil(), env => Cons(Pair("CFLAGS", "-O2"), Nil()))`
— after `Derivation` and `Stdenv`, with `--pkg-totality=true
--emit-derivations=plan.json` — exported exactly
`{"name":"folded","version":"1.0","builder_symbol":"stdenv.build",
"dependencies":[],"sources":["aa11"],"env_vars":[["CFLAGS","-O2"]],
"totality":"proven"}`, so the relaxation is exercised through the type
checker, the totality pass and the exporter, not only on hand-built AST.

Still open in 9.2: the four-stage `tcc` → `musl` → `busybox` → `hello` build
*inside the hermetic runner*. On the host it now runs end to end; §9.12
records that measurement and what the pivot root would still need.

## §9.12 Task 9.2 — the four-stage bootstrap build, measured (2026-11-29)

**The chain now completes on the host; it still does not run inside the
hermetic runner.** Measured 2026-11-30: stage 1 builds and runs tcc, stage 2
builds musl with a hybrid compiler, and stages 3 and 4 build and run
statically linked busybox and hello. Two findings changed the shape:

1. **The executor now exists.** `avm-exec::builder` implements
   `builder_symbol = "stdenv.build"` — fetch each source by content address,
   unpack it, run the stage script with `$out`, and content-address the output
   tree — and `avm-pkg build-derivation` drives it (§9.13). It cannot yet run
   *this* bootstrap because the stages need a host toolchain, and the build
   path is the non-pivot runner: the hermetic-root question below is
   unchanged.
2. **The sysroot exists and the tcc stage links.**
   `scripts/pkg-bootstrap-sysroot` builds `musl-1.2.5` with the host `cc`
   (15.3.0) into `target/pkg-sources/sysroot`: `crt1.o`, `crti.o`, `crtn.o`,
   `libc.a`, the headers and a working `musl-gcc`. It checks itself by linking
   and running a static program, so a directory is not reported as a sysroot
   unless it works. The probe configures tcc with `--config-musl` (bcheck is
   glibc-only and does not compile against musl headers) plus
   `--sysincludepaths`, `--libpaths` and `--crtprefix`, and stage 1 now reports
   `[ok] built tcc against the sysroot` and `[ok] tcc links a static program`.
   The linked program *runs*, and the journal entry for why it did not before
   is worth keeping because it was first read as a TLS failure: it exited 139
   at a PLT stub, before `__init_tp` ran. The cause was tcc's static link, not
   its missing `PT_TLS` segment: in `--config-musl` builds
   `final_sections_reloc` skips `.got` relocation and `tcc_output_elf` only
   calls `relocate_plt` when it emits a `.dynamic` section, so every PLT
   slot stayed zero and the unadjusted rip-relative jump left the stub
   pointing into the code it follows. `scripts/pkg-stages/tcc-static-plt.patch`
   (two hunks, applied by the probe before `configure`) restores both, after
   which a static program runs — including one calling `printf` and reading
   `errno`, which go through the thread pointer — and `readelf -l` still shows
   **no** `PT_TLS` segment and no interpreter. The missing TLS segment is not
   a blocker for a static musl program; musl's `static_init_tls` falls back to
   `builtin_tls` and installs the thread pointer with `arch_prctl`.
   Stage 2 no longer stops: see the next point.
2. **Stage 2 builds musl with an explicit hybrid compiler.** musl's
   `configure` still needs its target named (`$CC -nostdlib -shared` crashes
   tcc), so the probe wraps tcc in a policy compiler: `.s`/`.S` are tried
   with tcc first and only the SSE/`.intel_syntax` files go to the host
   assembler, anything tcc rejects is retried with the host `cc`, and
   everything else goes to tcc (the varargs units joined tcc when the
   `va_list` shim widened in §9.14). `src/complex` is removed rather than
   compiled by either compiler. Source
   adaptations widen what compiles: `[static N]` array parameters lose the
   keyword, the `va_list` shim names tcc's x86_64 syscall type and helpers,
   the syscall wrappers name their pinned registers `%r10`/`%r8`/`%r9` under
   `__TINYC__`, and the 16 x86_64 `src/math` overrides are removed so musl
   builds their portable C counterparts. The measured split is printed, so
   "musl built by tcc" is never claimed for work tcc did not do: **1279
   objects by tcc, 3 by the host cc** (§9.14 has the buckets). The resulting
   `musl-gcc` links and runs a static program, which is what stage 2 reports.
3. **Stages 3 and 4 build and run.** Both are linked `-static` (musl's
   `musl-gcc` specs are `-nostdlib`, so otherwise `ld` would resolve against
   host glibc), busybox is built with `LDLIBS=-lc` and the discovered kernel
   headers on `-I`, and its `tc` applet is disabled because the available
   kernel headers no longer carry the CBQ UAPI. busybox runs, and hello
   prints `Hello, world!`; `readelf -l` shows no interpreter.

What it takes, concretely (updated 2026-11-30):

- ~~a sysroot with `crt1.o`, `crti.o`, `crtn.o`, `libc.a` and headers~~ —
  `scripts/pkg-bootstrap-sysroot`, measured above;
- ~~a builder that turns a derivation into commands~~ — `avm-exec::builder` and
  `avm-pkg build-derivation` (§9.13);
- ~~a way for the hermetic root to run that *host* toolchain~~ —
  `Runner::run_in_with` binds the work tree, sysroot and tool directories into
  the pivot root, and `avm-pkg build-derivation --hermetic --sysroot DIR
  --tool-path DIR` is measured compiling a C program there (§9.13);
- ~~`busybox`'s stage needs a `sh` and `tar` inside the root — the thing the
  stage itself produces~~ — decided and measured in §9.14: **stage 3's
  busybox supplies both to stage 4**, while stages 1–3 and every unpack of a
  stage's own source use the declared host closure (a stage cannot unpack
  itself with a tool it has not built yet);
- ~~a tcc whose static link binds its PLT/GOT~~ — `scripts/pkg-stages/tcc-static-plt.patch`,
  measured above (and no `PT_TLS` segment is needed);
- ~~a compiler that can assemble musl's SSE `.s` files and parse the rest of
  its C~~ — the hybrid policy compiler described above, now at 1279 tcc /
  3 host objects; the remaining host units are three SSE assembly files, the
  x86_64 math overrides build from musl's portable C sources, the varargs
  units compile through the shim, and `_Complex` leaves the library (§9.14);

The probe is reproducible (`scripts/pkg-bootstrap-probe [--work DIR]
[--sysroot DIR]`), and a relative `--work` *and* a relative `--sysroot` are
both resolved to absolute paths before any stage `cd`s into the tree, so the
paths musl's configure and `make install` record point at the work root and
the sysroot is not re-resolved relative to a stage's source directory. It attempts every stage in order, reports each as
`[ok]`/`[gap]` with the first error, exits 2 when the sources, host tools or
the sysroot are missing and 1 when any stage stopped, and is deliberately
**not** wired into `verify-invariants`: it needs host toolchain tools and the
cached tarballs, and its non-zero exit is today's expected finding, not a test
failure. Its measurements above are from a run on 2026-11-30 (third
measurement; the first recorded no sysroot and no executor, the second a
static link that did not run and a stage 2 that stopped at `stmxcsr`).

## §9.13 Task 9.2 — the `stdenv.build` executor (2026-11-29)

`avm-exec::builder` is the thing `builder_symbol` names. A build is four
steps, each one visible to the caller:

1. **fetch** every source through a `BuildStore` — `ChunkStore` reads a root
   manifest and reassembles its payload by content address;
2. **unpack** it into a fresh tree: `tar -xf` for an archive (plain, gzip,
   bzip2 or xz, detected by magic), a plain file under a digest-derived name
   otherwise; the unpack runs through the Cedar-gated runner too;
3. **run** the stage script with `sh -c`, cwd the unpacked tree, `$out`
   naming a fresh output directory, and the derivation's `env_vars` exported;
4. **content-address the output**: the tree is packed into a *canonical*
   ustar archive — entries sorted by path, mtime/uid/gid zeroed, modes
   reduced to 0644/0755 — and that archive is hashed with BLAKE3 (the
   `tree_digest`) and, for a successful stage, stored as a new manifest (the
   `stored_digest`, retrievable with `avm-pkg get`). Canonical form is what
   makes the address meaningful: two builds of the same bytes at different
   times are the same digest. A failed script still reports its exit status,
   stdout/stderr, files and a (partial) tree digest, but its output is **not**
   stored as the derivation's result.

The executor borrows a `Runner`, so the build goes through the same capability
gate as every other spawn; `Runner::run_in` is the new entry point for a
caller-owned working directory (the existing `run` stages files into a
throwaway cwd, which would hide the tree).

**A hermetic build binds its toolchain (2026-11-30).** `Runner::run_in_with`
takes extra `(source, target)` binds; on the pivot tier it binds the caller's
`cwd` at its own path read-write (so `$out` and the sources are reachable),
the program, and every extra path. `Builder::with_host_toolchain`
(`HostToolchain { sysroot, path }`) supplies those: the work tree, the sysroot
and each tool directory, with the tool directories becoming the child's
`PATH`. Two details are load-bearing and were found by running it:

- the prelude itself needs the host's `PATH` for `mount`, `umount` and
  `mkdir`, so a toolchain `PATH` is carried as `AVM_HERMETIC_PATH` and applied
  only after `pivot_root`, immediately before `exec`;
- a bare program name (`tar`, `sh`) is resolved to its absolute path *before*
  the child environment replaces `PATH` — std resolves the program to spawn
  through the command's own environment, so an absolute `unshare` is what the
  toolchain `PATH` cannot hide.

The prelude also stopped `touch`ing bind targets that already exist inside an
already-bound tree (`/nix/store` is mounted first), which failed read-only.
A tool whose closure lives in `/nix/store` needs no extra bind: the pivot root
already carries the store.

Measured 2026-11-30: `cargo test -p avm-exec` **28 passed** (the new
`a_hermetic_build_binds_its_toolchain` reads a marker through the bound
sysroot, writes `$out`, and asserts `/usr` and `/etc` are absent; it records
the degradation on a host without the tier), `cargo test -p avm-cli` **34
passed**, `cargo clippy -p avm-exec --all-targets` clean. End to end,
`avm-pkg build-derivation --hermetic --sysroot target/pkg-sources/sysroot`
built a derivation whose script reads the sysroot and reports
`"hermetic": true`, and with
`--tool-path $(dirname $(command -v cc))` a script compiled and ran a C
program **inside the pivot root** (`cc`, exit 7, `/usr` absent) and stored the
output, so the host toolchain path is exercised by the real binary rather
than a fixture.

Measured 2026-11-29 (before the hermetic build path): `avm-exec` **27 tests**
(six new in `builder`: unpack +
script + address, deterministic/content-sensitive address, a failing script's
status and stderr, a missing source, an unimplemented builder symbol, a plain
source), `avm-cli` **34 tests** (one new end-to-end: `put` a tar source, run
`build-derivation` against a plan, read the stored archive back, and rebuild
to the same digest). `cargo clippy -p avm-exec --all-targets -- -D warnings`
is clean; `avm-cli` still has two pre-existing clippy findings (`positionals`'
needless lifetime, a `try_into` on an already-`[u8; 32]`) that this change did
not introduce.

## §9.14 Task 9.2 — the four-stage chain runs hermetically (2026-11-30)

`avm-pkg build-chain <plan.json> --scripts DIR` runs the plan's derivations
dependency-first in one hermetic session, and the four-stage bootstrap now
completes there. It is the executor from §9.13 plus three rules:

1. **A dependency edge is a content address.** Each dependent additionally
   receives the manifest digest its dependency just stored, ahead of its own
   `sources`, so the dependency's output tree is unpacked into the build tree
   (`AVM_<NAME>_OUT` also names the bound output directory, because musl's
   `musl-gcc` bakes its prefix into the generated specs: the tree is not
   relocated into the dependent, it is bound at the path it was built with).
   The order is `Plan::resolve`, so `--target hello` builds
   `bootstrap_seed` → `musl` → `busybox` → `hello`.
2. **The first dependency output with `bin/sh` and `bin/tar` becomes the
   stage's userland.** That is the answer to which stage supplies them:
   **stage 3 (busybox) supplies `sh` and `tar` to stage 4.** Stage 4's source
   archive is unpacked by `bin/tar`, its script runs under `bin/sh`, and the
   canonical busybox binary is bound at `/bin/sh` so the `#!/bin/sh` in
   `configure`, `Makefile` recipes and `install.sh` all reach it. Stages 1–3
   bind the host `/bin/sh`; every stage's *own* archive is unpacked by the
   executor's host `tar`, since a stage cannot use a tool it has not built.
   `stdlib/pkg/Bootstrap.aum` gained the `hello → busybox` edge for exactly
   this reason, which moved `hello`'s Merkle id to `81ad6f11…9a495`.
3. **The report names the supplier per stage** (`"sh":"host"` or
   `"busybox"`, `"hermetic":true`) instead of leaving the decision implicit.
   It is `{"work_root", "guest_work_root", "stages": [...]}`: the run names
   its host and guest root once, and every stage names its own `work_root` and
   `guest_work_root` (`/avm/work/stages/<name>` when hermetic, `null` when the
   host degraded), so a reader can see where a build really ran rather than
   inferring it from the digests,
   and carries `"support_digest"` — the value the stage's `drv_hash` folded in
   — so a `"cached": false` entry can be read against the support files it was
   hashed with without re-running anything.
   `build_chain_rebuilds_when_a_stage_support_file_changes` asserts the
   reported digest is the one `stage_support_digest` computed and that it
   changes when the helper does.
4. **A stage already in the store is not rebuilt.** Each output manifest
   records the derivation's input hash — builder symbol, name, version,
   sources (a dependency's stored output is one), environment, stage script,
   the stage-support files that script can call (every file in `--scripts`
   that is not a `<stage>.sh`) — as its `drv_hash`; the build directory is
   **not** an input. `build-chain` asks
   `BuildStore::find_output` before running the script and, on a hit,
   materializes the stored archive and reports `"cached": true`. A hermetic
   run normalizes a dependency's `AVM_<NAME>_OUT` to the guest work root
   before the environment enters the hash, so the same inputs at any `--work`
   root are one derivation: the second root hydrates the first root's
   manifest, and a rebuild (after a genuine input change) has the same
   `tree_digest`. Stages build in a stable `--work`-relative directory rather
   than a fresh tempdir, and a cached tree is hydrated at that same path.
   Editing a stage script, changing `--env`, re-ingesting a source or adding a
   support file changes the hash and rebuilds.
   The support files are in it because the script text is not the stage's
   whole input: stage 2 runs `complex-census`, `libm-conformance` and
   `va-abi-test`, copies `tcc-va.h` and applies `tcc-static-plt.patch`, so a
   stricter check must not leave a cached `success` standing for a build it
   never ran on. Editing any one of them therefore invalidates every stage
   that can reach it (`build_chain_rebuilds_when_a_stage_support_file_changes`
   in `avm-cli`), while the stage scripts themselves stay per-stage inputs so
   editing `busybox.sh` still leaves `musl` cached.

Four hermetic-only facts were found by running it, and each is why the run is
now green rather than a claim:

- GNU tar restores the tarball's uid/gid and fails `EINVAL` as userns root,
  so the executor extracts with `-o` (`--no-same-owner`; busybox tar spells
  it the same way);
- `configure`/`make` redirect to `/dev/null` (and `/dev/zero`), which a bare
tmpfs root lacks; the prelude now binds those device nodes;
- an absolute program path must keep the name it was invoked by: canonicalizing
  `bin/tar` (a busybox symlink) made `argv[0]` the multiplexer and busybox
  read `-xof` as an applet name. Absolute programs are now left as given.
- the declared host compiler may carry a `libatomic_asneeded` stub outside its
  search path (GCC 16 in this devshell), so the chain passes that directory
  when it exists; GCC 15 has no such marker.

Two relocatability fixes belong to the stages: `musl-gcc` must default to the
host `gcc`, not the stage-2 policy wrapper (which lives under the stage's
unpacked tree and is gone by stage 3), and GNU hello's release tarball must be
kept from re-running `aclocal`/`autoheader`/`gperf` after the canonical
archive's zero mtimes (a uniform old time before `configure`, then the
shipped `*.h` files newer than `config.status`).

One stage output was not reproducible, which only showed once the hash above
forced a rebuild and the old cell could be compared with the new one: busybox
prints the wall clock kconfig writes into `include/autoconf.h`
(`BusyBox v1.36.1 (2026-11-30 12:24:09 UTC)`), so two builds of identical
inputs had different `tree_digest`s and a re-published cell got a new address
every time. Its own `KCONFIG_NOTIMESTAMP` switch leaves the timestamp out, so
the banner is `BusyBox v1.36.1` and two builds at different `--work` roots
produce the same `tree_digest`. The *manifest* digest (`stored_digest`) still
changes whenever `drv_hash` does, because a stored output records the hash
that produced it — that is the lookup key, not the output's address.

That second root is also where a relative `--work` failed: `--work
target/avm-build-chain-b` reached `mount` as `<tmpdir>target/avm-build-chain-b`
inside the pivot root ("special device … does not exist"), the same class of
bug the probe had. `build-chain` and `build-derivation` now pass the root
through `absolute_work`, which creates and canonicalizes it before it names a
directory or enters the hash, so the caller's spelling cannot change a
stage's identity.

Measured 2026-11-30, `scripts/pkg-bootstrap-chain` under
`nix develop "git+file://$PWD#ocaml"` (all four stages `status: success`,
`"hermetic": true`; the run shown rebuilt after the complex census was added
to stage 2 — the removal, the census line and the record in the output tree
are all in the stored cell, which is why musl's file count went 234 → 235).
`avm-cli` runs the same invalidation rule in a hermetic variant:
`build_chain_rebuilds_only_the_changed_stage_inside_the_hermetic_root` builds
two stages with builtins-only scripts under `--hermetic`, re-runs to hydrate
both from the store, edits the dependent's script, and asserts the dependency
stays cached while the edited stage rebuilds. A host without the pivot tier
records the degradation instead of asserting it away. `cargo test -p avm-cli`
**38 passed** (2026-11-30; the new one is
`build_chain_rebuilds_when_a_stage_support_file_changes`), and
`cargo test -p avm-exec` **31 passed** (the new one is
`a_hermetic_build_is_addressed_independently_of_its_work_root`: two builds
with the same inputs at two roots write `$out` and `$PWD` into the tree and
must have the same address).

| stage | stored output | tree digest | sh / tar |
|---|---|---|---|
| `bootstrap_seed` (tcc) | `7e0c14c3…4e38ee` | `e56996e7…73894a5` | host / host |
| `musl` | `2449b5a6…72a80c` | `58b407af…707df8` | host / host |
| `busybox` | `6c682f2a…d49172` | `c383ab38…ebc492c2` | host / host |
| `hello` | `feff8c14…2b154c` | `f05a2d87…694f351e` | busybox / busybox |

Both columns are the **reference host's** measurement, and only that host can
reproduce them, because two of the chain's inputs are not machine-independent:
every `stored_digest` is a manifest identity over the derivation key, and the
key carries `AVM_HOSTCC`/`AVM_HOSTCC_LIB` — absolute paths from the calling
environment — so a stage whose output bytes are identical still addresses
differently elsewhere; and the `bootstrap_seed` tree contains the `bin/tcc` the
host compiler produced, while `hello`'s `configure` probes the running host.
Measured 2026-12-02 on the CI runner (GitHub's `ubuntu-latest`): run 11 built
four hermetic stages, `cached: false` then `cached: true`, agreed with itself at
both work roots, and disagreed with the table in every pinned cell; its tree
digests for `musl` and `busybox` *did* match, which is the same finding from the
other side — those two trees are the chain's own compilers' output over the
same sources. Run 12, `--non-reference-host`, was green.

All four tree digests are the same at every `--work` root, not just across a
rebuild at the same one. tcc, musl and hello had named their build or
`musl-gcc` prefix in generated files (`tcc` embeds `$out/lib/tcc`,
`musl-gcc.specs` names `$out/include` and `$out/lib`, hello embeds
`$out/share/locale`), so the path leaked into the tree address. A hermetic
build now binds the whole chain work tree at a fixed guest root
(`builder::HERMETIC_WORK_ROOT`, `/avm/work`) in addition to its host path, and
every path the child sees under it — `$out`, `$PWD`, `HOME`/`TMPDIR`, a
dependency's `AVM_<NAME>_OUT`, the toolchain `PATH`, and the `tar` arguments
`unpack`/`materialize` pass — is expressed at that root. The generated files
therefore name `/avm/work/...` at any caller path, and no host work path
appears in an output (checked with `grep -r` over the text files and
`strings` on the binaries). The derivation key then no longer needs the
directory either: the caller normalizes `AVM_<NAME>_OUT` to the guest root
before hashing, so the second root is a cache hit on the first root's
manifest rather than a rebuild, with the same `stored_digest` and
`tree_digest`.

Measured 2026-11-30 at `--work target/avm-build-chain-e` and again at
`target/avm-build-chain-f`: the first root builds all four
(`cached: false`), the second hydrates all four (`cached: true`) and reports
the same `stored_digest` and `tree_digest` for each, which is the table below.
A re-run at either root is also all-cached. Both columns are therefore
properties of the inputs, not of `--work`. Measured again with the store
emptied: the first root built all four is genuinely a build (`cached: false`,
no manifest to reuse), and the second root hydrated all four from it with the
same digests, so the cached:false branch is exercised, not assumed.

`.github/workflows/pkg-chain.yml` runs this chain weekly (and on changes to
its own machinery): it builds the bridge and `avm-pkg`, verifies the four
tarballs' full sha256 digests, builds the sysroot, emits `plan.json`, and runs
the chain at **two** work roots. The first must build (`cached: false`), the
second must hydrate (`cached: true`) with the same `stored_digest` and
`tree_digest` — the paragraph above as a check, not a prose claim. The job runs
`scripts/pkg-chain-report-check` with `--non-reference-host`, because the
runner is not the host the table below was measured on: that mode keeps every
assertion the chain makes on any machine (four hermetic stages, a build then a
hydrate, equal digests across the two roots) and drops only the comparison
against the pinned cells, which it prints instead of asserting, so the job
records what it measured and the table stays the reference measurement. The
default mode — no flag — is what asserts the table, and `--selftest` proves the
flag cannot disable the cross-root claim: a digest that differs between
`work-a` and `work-b` is still refused under it. Both
reports must be four `status: success` entries with `"hermetic": true`; the
runner degrades to host paths instead of failing when a host denies user
namespaces, so the report, not the exit status, is the evidence. Each report's
run half must name the root pair (`guest_work_root` is `/avm/work`, the host
`work_root` ends in the `work-a`/`work-b` the step passed, and the two runs'
host roots differ), and each stage's `guest_work_root` must be
`/avm/work/stages/<name>` with a host `work_root` that is that stage's
directory. Both logs and the two extracted reports are uploaded as
`pkg-chain-report`.

The assertions are `scripts/pkg-chain-report-check`, not a heredoc inside the
workflow: the step runs it over the two logs and it writes the uploaded
envelopes. `scripts/verify-invariants` runs its `--selftest`, which hands it a
valid build-then-hydrate pair and then drifts that pair one field at a time
(the run-level host and guest roots, and a stage's host and guest roots) and
requires each refusal, so the work-root checks cannot pass by being unable to
fail; it also requires `--non-reference-host` to refuse a digest that differs
across the two roots while accepting a pair whose digests moved *together*. `scripts/pkg-bootstrap-chain` itself refuses a report whose run-level
`work_root` is not the `--work` it passed (compared after `realpath -m`), so a
report about some other directory cannot read as this run's.

Stage 2's split is counted strictly by **object**: a `-c` invocation whose
`-o` target is under `obj/`. A link, or a configure probe that writes its
throwaway file elsewhere, is not a unit of the library. The result is **1279
objects by tcc, 3 by the host cc** — three SSE/`.intel_syntax` assembly
files, with **no** varargs and **no** rejected units left; the 68 `_Complex`
units are removed from the library instead of being compiled by anything
(`_Complex` below), so they are not in either bucket. The removal is checked
by `scripts/pkg-stages/complex-census`, which stage 2 and the probe both run
against the installed archive and which writes the list into the stage's own
output (`share/avm/narrowing.txt`), so the store cell says what the libc does
not have: `complex math: 68 units removed, 66 declared symbols absent` and
`units-still-in-libc.a: 0`, `symbols-defined-in-libc.a: 0`.
`.s`/`.S` stays tcc-first: 28 of musl's 31 x86_64 assembly files assemble with
tcc, and only `expl.s`, `fenv.s` and `sigsetjmp.s` fall back to the host
assembler.

The 40 varargs units moved to tcc with a stronger `va_list` shim. They were
never rejected by tcc: the old policy wrapper sent any source matching
`va_(start|arg|copy|end)` straight to the host `cc`. Measured directly, tcc
accepts 23 of the 41 matching sources (40 counted objects; `ldso/dynlink.c`
is not built for the static library) with the old shim but leaves
`__builtin_va_start`/`__builtin_va_end` undefined, and the other 18 fail with
`identifier expected` on `va_arg(ap, type)` — musl spells the operations as
`__builtin_va_*`, which tcc 0.9.27 implements only for arm64. Its x86_64
backend instead has `__va_start`/`__va_arg` helpers in `libtcc1.a`, driven by
`__builtin_frame_address(0)`. The shim now suppresses musl's `stdarg.h`
(`_STDARG_H`), declares the same SysV `__va_list_struct`, and provides those
helpers as `static inline` functions, so every object carries its own copy
and a libc linked later by the host compiler needs no `libtcc1.a`. All 40
compile. The layout is checked by the committed
`scripts/pkg-stages/va-abi-test`, which compiles
`scripts/pkg-stages/tcc-va-test.c` twice per direction (the variadic callee,
then the caller) and links them into one static program: an int, a `double`, a
`long long`, a pointer, a `long double` and eight more ints, so arguments land
in both register save areas and in the overflow area, and `va_copy` must see
the same first argument. One side is tcc with the shim, the other is the
stage's `musl-gcc` with the real `<stdarg.h>`; both directions report
`va_list ABI: 2 checks, 0 failures` in stage 2 and in the probe. The end-to-end
proof is stage 4: GNU hello prints `Hello, world!` while its `printf` path,
including `vfprintf`, is tcc-compiled code in this libc.

`scripts/pkg-stages/libm-conformance` is the value check for the math
overrides removed above. It compiles a 26-check program with the stage's own
`musl-gcc` (`-static`, the declared host compiler's stub directory when it has
one) and runs it: exact values for the 16 generic functions, `fabs`/`fabsl`
of `-0.0` keeping the sign clear, `sqrtl(2)` compared at `1e-18` so a
`sqrtl` rounded through `double` fails, `remquol`'s quotient low bits,
`rintl`/`llrint` half-to-even in both signs, and `rint`/`rintl` following
`FE_UPWARD` when `fesetround` accepts it. Stage 2 runs it after its static
smoke test and fails on a mismatch; a compiler or runner that cannot be
reached is exit 2 and reported as a gap. The host probe mirrors the call and
prints the same `26 checks, 0 failures` line.

The 68 `_Complex` units are gone from the library, and nothing compiles them.
They cannot move with tcc 0.9.27 (measured 2026-11-30, not assumed), and
unlike the math overrides there is no counterpart to route them to:
`src/complex` *is* musl's generic implementation (there is no
`src/complex/$(uname -m)` to delete, and `include/complex.h` is the only
declaration), and every one of the 68 sources uses the C99 type. Compiled
directly with tcc and musl's own include flags, **0 of 68 succeed**, the first
failing at `./include/complex.h:16: error: ';' expected (got "cacos")`; a
vector-type stand-in was measured too and is not one: tcc's `vector_size`
arithmetic fills only the first element (`(2,3) + (4,5)` gives `(6,0)`) and
`v[0]` does not parse, so the operators a complex type needs are not there.
The remedy the upstream projects use is to remove `src/complex`, which
removes complex math from the libc (live-bootstrap does that, and musl's FAQ
names the same fix), so stage 2 removes the directory and neither bucket
counts it. `complex-census` then measures the result instead of describing
it: no removed member (`cabs.o`, `__cexp.o`, …) may appear in the installed
`libc.a`, and none of the 66 functions the shipped `include/complex.h`
declares may be defined there — it exits 1 naming whatever came back, and on
a host with no `nm` it says `symbols-defined-in-libc.a: … (not measured (no nm
on this host))` rather than claiming zero. Its two counts are pinned before a
record is written (**68** units, **66** declared symbols, musl 1.2.5): a
truncated unit list or a changed `<complex.h>` used to read as a *wider*
narrowing, so a mismatch now exits 1 with `pins say 68 units / 66 declared
symbols, measured X / Y; re-measure musl and update the pins`, and the probe
reports it as `the stage-2 complex census does not hold`. Its record in
`$out/share/avm/narrowing.txt` lists the 68 units and the 66 names. The removal is guarded by a measurement made first: **0 of the
1277 non-complex objects** in the built library referenced any of the 68
symbols, and no `.c` file outside `src/complex` calls one or includes
`complex.h` (only the headers declare them), so nothing in the libc, in
busybox or in hello loses a symbol it needs; stage 2 re-checks the sources
before deleting and names the file if one does, and the static smoke test
links the result. `include/complex.h` stays, so a program that only includes
it still builds while one that calls a complex function fails at link
instead of being quietly wrong. This is the one place the stage is narrower
than full musl: the stage's libc has no complex math.

The last 16 host units were `src/math/x86_64`'s overrides for `fabs`,
`fabsf`, `fabsl`, `fmodl`, `llrint`, `llrintf`, `llrintl`, `lrint`, `lrintf`,
`lrintl`, `remainderl`, `rintl`, `sqrt`, `sqrtf`, `sqrtl` and `remquol`, whose
inline asm needs x87 stack registers (`"t"`), SSE registers (`"x"`) or an `st`
clobber — operand classes tcc's codegen has no instructions for. Each has a
portable C implementation in `src/math`, and musl's Makefile drops that
generic object only while the override exists (`REPLACED_OBJS`), so deleting
the override compiles the generic source into the same symbol; the stage
asserts the counterpart is present before removing anything and fails
otherwise. They are ordinary tcc objects now, not a policy exception.

Three fixes moved **55** units from the host bucket since §9.12's accounting:

- the `va_list` shim now undoes tcc's `--config-musl` predefines and names
  `__isoc_va_list` as the same array type, so stdio's `v*printf` declarations
  and definitions agree (11 units);
- `[static N]` array parameters are parsed after dropping the keyword (11
  resolver units in `src/network/lookup.h` and its callers);
- tcc honours a `register ... __asm__("rN")` pin only when the name starts
  with `%`; musl's 5- and 6-argument syscall wrappers get `%r10`/`%r8`/`%r9`
  under `__TINYC__`, so the header stops exhausting tcc's asm registers (33
  units). The emitted `__syscall6` moves a4/a5/a6 into r10/r8/r9 before
  `syscall` (checked by disassembly), and the stage's static-program smoke
  test links and runs through it.

The stronger `va_list` shim moved the other **40** host units (the wrapper no
longer pre-empts a varargs source), which is the 111 → 71 host drop; removing
`src/complex` is the final 71 → 3, since those units are deleted rather than
handed to another compiler.

The earlier “1222 tcc / 183 host” figure is not comparable: it also counted
54 configure probes tcc compiled and one it rejected (configure runs through
the same wrapper). Counted by object, that run was **1168 tcc / 182 host**, so
the three fixes (55), the math-override removal (16) and the varargs shim (40)
account for all 111 units: the rejected bucket went from 71 to 16, then to
**0**.

## §9.10 Task 9.2 — structurally descending self-recursion (2026-11-29)

`Totality.ml` no longer rejects *every* self-call. A direct self-call is
admitted when it is **structurally descending**: for every parameter position
k the argument is either parameter k itself, or a `case`/`destructure`
binding whose type is *equal* to parameter k's type (the inductive
occurrence), and at least one position is a strict subterm. The argument
vector then decreases componentwise in the subterm order with one strict
decrease, and a value is a finite tree, so a chain of such calls cannot be
infinite. Everything else keeps the old answer: mutual recursion, a method
self-call (the dispatch slot is implicit, so an argument vector is not the
parameter vector), and any call that passes a constructor, a call result, a
record field, a cast, or an unchanged parameter where descent is needed.

The subtlety worth recording is the shape the typed AST actually has. The
parser rewrites `case xs of` as `let _t = xs; case _t of` (and an `if`
condition the same way), so the scrutinee is a `TTemporary`, never the
`TParamVar`. The checker therefore threads an environment through statements:
`TLetTmp`/`TAssignTmp` bind a temporary to whatever its initialiser was,
assignments (`TAssignTmp`, `TAssignVar`, `TInitialAssign`) replace that fact,
a declaration (`TLet`, `TBorrow`, a `for` index) shadows it, and at every join
(`if`, each `case` branch, a loop or borrow body) only facts both sides agree
on survive. Without that last rule a branch could overwrite the subterm and
the check would accept a growing call: the negative control below exists for
exactly that, and it fails one test when the join is replaced by "keep the
incoming environment". Types are compared structurally through their sexp
form, not by printed name, so two instantiations cannot pass for each other.

Measured 2026-11-29: `test/TotalityTest.ml` **20 tests** (from 10: the
parser spill accepted, an unchanged parameter in a second position accepted,
the same parameter rejected, a constructor argument rejected, second-position
growth rejected, a shadowing declaration rejected, a branch reassignment
rejected, a branch without assignment accepted, a method self-call rejected);
the mutation control above fails exactly `branch reassignment drops the
descent fact`; `dune runtest --force` **343 tests in 34 suites**. On a real
module — `union IntList: Free { case Nil; case Cons(value: Bool, rest:
IntList) }` with
`any(xs) = case xs of Cons(value, rest) -> if value then true else any(rest)`
— `austral compile … --pkg-totality=true --target-type=c` exits 0 and emits
the C, while the same module with `any(xs)` in that position is rejected with
`recursive call to `any` is not structurally descending: no argument is a
case-bound subterm of its own parameter`; the stdlib
`Derivation`/`Stdenv`/`Bootstrap` modules still compile and export their four
derivations. `while` is rejected outright again as of 2026-12-06: package iteration is
fold-based (structural descent or a finite-range `for`), see §9.11's
withdrawal note.

The rule now has an outside-the-unit-test measurement too. Suite
`test-programs/suites/029-pkg-totality` compiles a package module with
`--pkg-totality=true` end to end: `001-recursive-fold` is accepted and C is
written, `002-refuse-same-parameter` and `003-refuse-mutual` are refused
before codegen with their messages pinned. The acceptance fixture is
*compile-only* — a new `compile-only.txt` mode in `test-programs/runner.py`
that checks the compiler's exit status and that the output is non-empty, and
refuses to be combined with an expected stdout or stderr. It has to be that
way: a by-value recursive union has no C representation, so gcc rejects the
emitted `typedef` (the same limit suite 027 records), and gcc's failure would
read like a compiler result. The mode's own control was run — changing the
fold to recurse on `xs` makes the fixture fail, and restoring it passes — and
suites 027 and 028 still pass with the runner change in place.

## §9.11 Task 9.2 — counting loops (2026-11-29)

Rule 1 now admits one `while` shape. The compiler lifts `while e do s end`
to `let t = e; while t do (s; t := e) end` (`lib/LiftControlPass.ml`), so the
guard is the *last statement of the loop body* and `TWhile`'s condition is
only the spilled temporary — a detail the pass has to follow rather than
assume. A loop is admitted when:

- the guard is `v < N` or `v <= N` with `N` an integer literal;
- `v` is a fixed-width integer (`WidthByteSize`/`WidthIndex` are refused: the
  width, and so the range, is machine-dependent);
- exactly one statement on the body's spine assigns `v`, and its value is
  `Austral.Pervasive::trappingAdd(v, k)` with `k` a positive literal — the
  shape `v := v + k` types to, spill temporary and casts included;
- no other spine statement assigns `v`, binds a name `v`, or performs a store
  (`TAssign`, whose borrow could alias `v`);
- `N + k` fits the integer's maximum.

Then `v` strictly increases every iteration, cannot wrap before the guard
fails, and the loop stops at the literal: a variant toward a fixed bound.
Everything else keeps the old answer, and the refusal says which part failed
(a variable bound, a zero step, an increment inside a branch, a wrap, a
store). The narrowness is deliberate — a decrementing loop, a variable bound
with `<=` or a step other than 1, or any store in the body would need aliasing
or range reasoning this pass does not have, so they stay `[gap]` rather than
become guesses. (The variable-bound case with a step of 1 was widened below,
because the strict guard replaces the missing range reasoning.)

Measured 2026-11-29: `test/TotalityTest.ml` **28 tests** (from 20: counting
loop accepted, `<=` with a larger step accepted, no increment, zero step,
bound-plus-step wrap, store in the body, variable bound, increment inside a
branch rejected); the store guard has its own control — making `has_store`
return `false` fails exactly `loop with a store rejected`, and the file was
restored and re-run. On real modules: the counting loop compiles under
`--pkg-totality=true` (exit 0), a variable bound was then refused with `the
guard's upper bound is not an integer literal` (widened below), an `Int8` bound
of 127 with a step of 2 is refused for the wrap, and an increment inside an
`if` is refused as “not on the spine”. Suite `029-pkg-totality` grew
`004-bounded-loop` (compiled, gcc'd and **run**: `main` fails unless the fold
of 0..9 is 45; changing the bound to 9 makes the fixture fail, so the run is
load-bearing) and `005-refuse-variable-bound`. `dune runtest --force` **351
tests in 34 suites**, no failures.

**Widened: a variable upper bound with a step of exactly 1.** A bound supplied
by the caller is now admitted when the guard is strict (`<`) and the step is
1. The argument is a variant toward the bound itself, not a static range: if
`v < N` holds, then `v < N` and `N` is of `v`'s type, so `v + 1` fits the
type — the increment cannot wrap on the iteration that leaves the loop,
whatever `N` is. `<=` keeps being refused because `N` could be the type's
maximum, where `v = N` passes the guard and `v + 1` wraps; a step larger than
1 reopens the same gap between the last passing value and the bound. Two side
conditions are load-bearing and checked: the bound must have *structurally the
same type* as `v` (a narrower bound would compare by conversion), and the body
must not reassign the bound (a widened bound would no longer count down; a
store is already refused outright). `TParamVar` had to be recognised as a
bound: a caller-supplied bound is a value parameter, and the earlier check
only looked at locals and temporaries.

Measured 2026-11-29: `test/TotalityTest.ml` **32 tests** (from 28: strict `<`
with a parameter bound accepted; `<=`; a step of 2; a reassigned bound; a
bound of another type rejected). Suite `029-pkg-totality` now has
`006-variable-bound-loop` — the accepted loop is compiled, gcc'd and **run**,
with `main` failing unless `sumTo(10)` is 45 — and `005-refuse-variable-bound`
became the step-of-two refusal (its old variable-bound expectation would now
be a pass). `python3 test-programs/runner.py 029` reports **6/6 pass**.

**Withdrawn 2026-12-06: every `while` is refused (owner decision).** The
counting-loop admission above made termination rest on a mutable variant this
pass had to track through the body's spine, which is a runtime fuel budget —
bound the loop by aborting — and not a structural measure. Package iteration
is now *fold-based only*, matching the Dhall-shaped discipline the
refinement-level fragment already enforces (`lib/liquid/TotalityCheck.ml` T2):

- a structurally descending recursion (rule 2, the `Liquid_Fold` extension),
  or
- a `for` loop, whose bounds are a finite range rather than a counter. `TFor`
  is still admitted; only `TWhile` is rejected, with a message that names the
  fold as the replacement.

The rule-1 machinery (`check_bounded_while` and its guard/variant helpers)
is deleted rather than left dormant, so there is no code path that could
re-admit a counting loop by accident. Measured: `test/TotalityTest.ml` drops
the eight counting-loop shape tests and the two acceptances, keeping three
rejection tests — a `while` with a constant guard, the *former* literal-bound
counting loop, and the *former* variable-bound one — because the withdrawn
shapes are the regression, not a re-derivation of `true`. Suite
`029-pkg-totality`: `004-bounded-loop` is now a runnable `for` fold over
`0..9` (`main` fails unless it ran ten times), `006-variable-bound-loop`
expects the new refusal, and `005-refuse-variable-bound`'s expectation moves
to the same message (its step-of-two nuance no longer exists).

## §9.2 Sprint 6 execution record (2026-11-27)

Sprint 6 is **shipped** in `safestos/pkg` + `lib/DerivAst.ml`. Sprints 8–9 are
not started; Sprint 7's first slice is described in §9.3.

### Task 6.1 — L3 `eval --remote` and runtime reuse

* The L3 probe asks the cache's **derivation index**, not its manifests:
  `POST /derivations/lookup` (batched, one round-trip for a whole plan),
  `GET /derivations/<drv>` and `PUT /derivations/<drv>`. `push_manifest`
  records the index entry after the manifest lands, so a push that failed
  half-way cannot advertise a missing manifest. The old probe
  (`HEAD /manifests/<drv_hash>`) could never answer: a manifest is
  addressed by its identity digest, not by the derivation the plan
  resolves. The old CLI test had hidden this by seeding the mock *under*
  `drv_hash`; it is replaced by `eval_remote_reads_the_derivation_index_end_to_end`,
  which does `put --drv` → `push` → `eval --remote` and also asserts the
  mock never saw a `HEAD /manifests/<drv_hash>`.
* `avm_cas::remote::block_on` now drives a process-wide `OnceLock<Runtime>`;
  `cmd_eval` issues the whole plan's lookup in one `block_on` instead of
  building and tearing down a multi-thread runtime per node.

### Task 6.2 — crash-safe store and `gc`

* Every mutating operation takes an advisory writer lock (`File::lock` on
  `index/store.lock`) and **reloads `chunks.idx` from disk** first, so two
  processes cannot pick the same pack id or clobber each other's index
  (`concurrent_writers_keep_every_chunk`).
* `atomic_write` uses a PID+sequence temp name and fsyncs the parent
  directory after `rename`; new packs are `sync_data`'d and their directory
  fsynced before the index names them.
* `gc` copies live frames **raw** (no decompress/recompress), writes a fresh
  `p-<id>.pack`, makes the index name it durably, and only then unlinks the
  superseded packs. The fixed `.tmp-compaction.pack` path (which made a
  crash permanently break every later `gc` with `EEXIST`) is gone.
  `gc_crash_windows_are_recoverable` re-execs the test binary, aborts it at
  `before-index` and `after-index`, and proves the manifest still reads and
  the next compaction succeeds with no `.tmp` cleanup.
* Consolidation also runs with `dead == 0` once the store holds more than
  `MAX_LIVE_PACKS` (8) packs (`gc_consolidates_packs_without_dead_chunks`:
  20 puts → 20 packs → 1).

### Task 6.3 — HotStore singleflight, atomic budget, clock index, signer trust

* Concurrent `acquire` of one uncached hash is a singleflight (`Flight`);
  followers receive the leader's result, so `usage` is charged once and no
  insert can overwrite another.
* `reserve` charges `reserved` bytes atomically with eviction and waits on a
  condvar when in-flight reservations hold the room; `usage` therefore never
  exceeds `capacity` (`concurrent_acquires_keep_accounting_exact`: 16
  threads × overlapping 1 MiB cells, `usage == Σresident`, 6 of 8 resident).
* The O(N) victim scan is a CLOCK index: per-cell reference bit (one atomic
  store on a hit, no lock), hand + ring + lazy deletion, O(1) eviction.
  Release-mode fast path measured **31 ns** (100,000 acquisitions).
* `TrustPolicy` is wired through `get`, `pull` and single-cell `load`
  (`--allow-signer`, repeated, and `--require-signatures`): a configured
  allowlist refuses unsigned cells and cells signed by another key, and
  `load` verifies the owner even with no provider
  (`get_and_pull_enforce_the_signer_allowlist`,
  `allowed_signers_are_the_only_trusted_builders`).

### Task 6.4 — streaming I/O, concurrent compressed transport, CLI/frontend fixes

* `ChunkStore::put_reader` streams a payload with O(max-chunk) memory and
  **byte-identical chunk boundaries** (`streaming_ingest_matches_buffer_ingest`
  feeds it 4,093-byte reads); `put` uses it, so a 2 GiB cell no longer needs
  2 GiB of RAM.
* `pull_chunks` transfers bounded concurrent groups and persists each group
  before requesting the next, so an interrupted transfer keeps what arrived
  and the retry asks only for the gap
  (`interrupted_pull_keeps_progress_and_resumes`); `push_chunks` uses the same
  bounded concurrency.
* Chunk bodies travel `Content-Encoding: zstd` (level 3) when smaller, and
  `Accept-Encoding: zstd` on the way back; the receiver decodes and re-hashes
  the **plaintext**, so a lying cache is still caught
  (`wire_zstd_compresses_and_still_verifies_plaintext`). Raw bodies remain
  legal, so an older cache interoperates.
* Remote credentials are `Authorization: Bearer` (`--token` /
  `AVM_REMOTE_TOKEN`), never a URL path segment (`bearer_token_authorizes_every_request`).
  `--jobs` sets the concurrency.
* CLI: `VALUE_FLAGS` now lists `--acquire`, `--fault-ins`, `--size`,
  `--allow-signer`, `--token`, `--jobs`, `--lock`; `stat`/`get` read
  `positionals(args)`; `put` reports `bad --sign seed`.
* `Isolation::probe()` is cached in a `OnceLock` (it spawned up to three
  throwaway `unshare` children per `Runner::new`).
* `DerivAst.write_json` rejects a non-empty undecodable `plan.json` instead
  of silently treating it as `[]` (which discarded earlier modules'
  derivations), writes via same-directory temp + `rename`, and the field typo
  `totalitity_status` is now `totality_status` (`test/DerivAstTest.ml`,
  "malformed plan refused without data loss"). An *empty* existing file is
  still accepted: it carries nothing to lose, and temp-file callers create
  one.

### Task 6.5 — multi-version closure index, shared memo, `plan.lock`

* `ClosureIndex::lookup` returns **every** `(drv, closure)` record for a
  name; the memo tries each instead of only the first (which used to break
  L0 for whichever version lost the manifest-hex sort).
  `every_record_for_a_name_is_tried`.
* `MemoTable` shares one closure memo across the evaluation
  (`Plan::closure_digest_with`), removing the O(N²) re-walk on deep DAGs.
* `avm_eval::PlanLock` + `avm-pkg lock <plan> [target] [-o plan.lock]`
  writes `(name, drv_hash, manifest_id, closure)` from the store, refusing a
  derivation with two candidate cells. `eval --lock` consults it as an L0p
  tier *before* the closure tier: the id is adopted without hashing or
  walking the subtree, and the hits are reported separately as `lock_hits`
  (a lock is the caller's assertion about inputs, like any lock file).
  `lock_pins_a_derivation_and_eval_skips_its_subtree`,
  `pinned_index_skips_the_walk_and_reports_lock_hits`,
  `lock_round_trips_and_validates_digests`.

### Sprint 6 measurements (this host, 2026-11-27)

| check | result |
|---|---|
| `cargo test --workspace` | **158 passed, 0 failed, 6 ignored** (avm-cas 42 + bootstrap 1, avm-cli 25, avm-eval 25, avm-exec 17, avm-virtio 19, avm-vmm 29), 7 binaries; +16 tests vs the 2026-11-26 run |
| `cargo clippy --workspace --all-targets -- -D warnings` | the four Sprint-6 files add no diagnostics; six pre-existing lints remain in `avm-cli` (lifetime elision, a redundant `try_into`, test-side `[x.clone()]`), untouched here |
| release `--ignored --test-threads=1` (4 hot-store rows) | all ok: acquire **31 ns** (100k), 50 MiB fault-in median **6.353 ms** (5.42–7.44), 10.19 GiB churned through a 64 MiB budget (**326 evictions**, 41 rounds), 2 GiB over a 1 GiB budget with cold packs byte- and mtime-unchanged |
| `avm-pkg hot-bench --require` (release, 50 MiB) | exit 0: `acquire_mean_ns` **28.85**, `fault_in_median_ms` **6.205**, both rows true |
| warm eval 5,000 nodes (release) | **9.19 ms** store-warm / **2.85 ms** session-warm (budget 20 ms) |
| `dune exec test/DerivAstTest.exe` | **12/12 ok** (11 existing + the malformed-plan case) |

Not covered, and why: `dune build @runtest` / `make test` cannot run at this
commit. `lib/Compiler_cps.ml:1135` binds `Store (ptr, v)` — a `cps_stmt`
constructor — inside `convert_expr`, which returns `cps_expr`, so the compiler
library does not build:

```text
File "lib/Compiler_cps.ml", line 1135, characters 41-46:
Error: This variant expression is expected to have type cps_expr
       There is no constructor Store within type cps_expr
```

That line predates this sprint (commit `d3578dab`, HEAD `e06dc319`) and was not
touched here; `lib/DerivAst.ml` builds and its suite passes on its own. The
full OCaml gate therefore stays a **gap** until that lowering is fixed (the
store needs a statement position — `convert_stmt` — since `AU_STORE($1,$2)`
cannot be an expression). Sprints 7–9 likewise stay unstarted. *(Resolved in
subsequent commits: `Compiler_cps.ml` store lowering was fixed and Sprints 7–9
landed in `§9.3`–`§9.14` above.)*

---

## §10 Cross-plan compatibility (`plan_lfi.md`, `PLAN_umbrella_production.md` & `../suzuri/PLAN_termux_avm_pkg.md`)

1. **WASM-analogous Rust+`cap-std` LFI cell linking through AustralVM (reconciled 2026-12-18):**
   Because no general umbrella compiler is needed and `cap-std` suffices on the
   **host** side (`safestos/cranelift/src/capstd_mod.rs` / `InstanceCaps`),
   `.avm` **v3** cells + `avm-exec` serve as the shared linking plane between
   Austral CPS modules (`cps2cell`) and untrusted `no_std` LFI Rust modules
   (`avce-from-object`), while `scripts/capstd-probe` establishes why `std`+`cap-std`
   staticlibs stay off guest cells (24.7 MiB `ET_REL`, 178 undefined libc
   symbols, 18 TLS, 1,572 GOT relocs, 971 writable sections):
   - Both Austral and `no_std` Rust guest modules distribute signed `.avm` **v3**
     cells (`avm-manifest` `FORMAT_V4` ML-DSA-65 + `data_start` rodata boundary +
     Cedar capability table + declared imports/exports).
   - `avm-exec` verifies signer allowlists (`--allow-signer`), enforces BTI and
     LFI admission (`load_with_bti` `LFI-4002` + `verify_cell` `LFI-4003` over
     `0..data_start`) and Cedar `Execute`/`Call:<symbol>` (`EPERM`), links cells
     across the hot store (`linker.rs`: `x86_64` relocations + `Arm64Call` /
     `Arm64AdrPrelPgHi21` / `Arm64AddAbsLo12Nc` / `Arm64Prel32`), and hands the
     relocated image via `memfd` (`AVM_CELL_BTI=1`) into `cps_worker --image`
     (with opt-in `--os-sandbox` and the full landed host `cap-std` verb
     table: `au_cap_read`, `au_cap_write`, `au_cap_list`, `au_cap_stat`,
     `au_cap_delete`, `au_cap_rename`, `au_cap_net_*` + mTLS flags, 2026-12-18/19)
     or `Runner::hermetic` (`pivot_root`), with host `cap-std` capabilities
     mediated as opaque root indices (analogous to WASI descriptors).
   - Pure Rust compute can alternatively lower directly into Austral via **§12**
     (`scripts/llm-translate` + `../unfer/logos` Rust→CoreIR/CPS + `dnx-verify`,
     M1–M4 built at 227 selftest rows, 2026-12-19 — no further
     combinatorial loop micro-fixtures), inheriting `lib/Totality.ml` `fold`
     termination and LFI natively.
2. **LFI L4 BTI & opcode verification cell-loader seam (landed):** `safestos/pkg/avm-exec/src/loader.rs`
   implements LFI L4 Branch Target Identification (`load_with_bti` / `LoadError::Bti`,
   `LFI-4002`) and invokes `verify::verify_cell` (`LFI-4003`, scanning
   `0..data_start` for owner and providers before `link_cells`): when
   `AVM_LFI_BTI=1` is active (or `require_bti = true`), every declared AArch64
   entry in the cell and its providers must begin with `bti c` (`0xD503245F`)
   or fail closed before any execution image is rendered. Accepted BTI images
   emit `bti: true` in JSON and pass `AVM_CELL_BTI=1` into the child
   environment so the executor maps text pages with `PROT_BTI`
   (`examples/nix-pkg/exec-image-aarch64.rs` and `bti-exec-selfcheck.sh`; see
   [`plan_lfi.md`](plan_lfi.md) L4).
3. **Shared ML-DSA-65 signing identity (`avm-manifest`):**
   `safestos/pkg/avm-manifest` (`FORMAT_V4` ML-DSA-65 FIPS 204; `FORMAT_V5`
   adds §11's `prefix_profile` + `prefix_mode`; legacy v1–v3 Ed25519 encodings
   parse but are refused at verification) + `--allow-signer` allowlist checks
   and shared `avm_manifest::cell_builder` (`.avm` v3) provide the single
   cryptographic layer in `australVM`.
   [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) `U25` builds
   and signs `.avm` cells directly via `--emit-cell` (2026-12-16), verifies
   them against path-anchored `share/umbrella/trust/store`, produces canonical
   unsigned `D24` claim payloads (`--emit-bundle-manifest`, checked by
   `avm-pkg claim verify`, while `avm-pkg deploy` checks the manifest signature,
   binds the `D24` claim to the manifest signer, and binds the payload
   `cps.sha256` to the deployed cell's derivation hash and signature as of
   2026-12-19), and [`plan_lfi.md`](plan_lfi.md) (§2c, Open Decision 6) reuses
   `avm-manifest` keys if optional third-party trust-tier attestation is added
   beyond host-enforced `[limits] ipc`.
4. **Layered isolation roles (distinct processes; `U26` simplified):**
   - `avm-exec` `Runner` (`runner.rs`): zero-`unsafe` `unshare(1)` + probed
     `pivot_root` + Cedar `EPERM` + `memfd` (`--image /dev/fd/<n>`) for hermetic
     package derivations (`stdenv.build`, four-stage bootstrap) and `.avm` cell execution.
   - [`plan_lfi.md`](plan_lfi.md) `cps_worker` (`--image` / L7) + `ipc.rs` (`LFIM` port/ring):
     fd-only fresh-image `exec` with fixed-base sealed memfd arena (`SHARED_ARENA_BASE`)
     and fuel/`--lfi-sandbox`/BTI/`x21` guards for untrusted Austral CPS cells
     and `no_std` LFI Rust `.avm` v3 cells calling host `cap-std` verbs.
   - [`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) `umbrella_worker`
     (`U23` `AWKR`) stays scoped to existing `trusted-native` adapters with
     host `cap-std`; `U26` routes untrusted Rust through `no_std` LFI `.avm` v3
     cells + host `cap-std` verbs (and §12 Rust→Austral translation) rather than
     building a general libc/std or untrusted-Cargo sandbox, and `U32` / `U31`
     are descoped. `sandbox.rs` and [`docs/spectrum_plan.md`](docs/spectrum_plan.md)
     VMs remain optional OS/hypervisor defense-in-depth.
5. **Workspace decoupling, Cranelift 0.138, & compiler-flag cache keys (landed):**
   `safestos/pkg` retains its own `Cargo.lock` and stays independent of Cranelift
   (spawning `cps2cell` out-of-process), so the Cranelift 0.131 → 0.138 bump in
   `safestos/cranelift` does not break `safestos/pkg` resolution;
   `scripts/check-lockfiles` now monitors all 4 locks (`umbrella`, `fuzz`,
   `safestos/adapter-rt`, `safestos/pkg`). On the front-end side (landed
   2026-12-06), `umbrella/src/frontend.rs` (`frontend::Hardening`) and
   `umbrella/src/cache.rs` (`cache::SCHEMA = "umbrella.frontend-cache/2"`) pass
   and key `--pkg-totality=true`, `--lfi-sandbox`, and `AVM_LFI_ALLOW`/`DENY`,
   deliberately excluding `AVM_FUEL_BUDGET` because bounded iteration uses
   `fold` (`Liquid_Fold` / `Totality.ml` rules 1–2, counting `while` withdrawn
   2026-12-06 in §9.11).
6. **Suzuri Android packaging, Composer tiers, & isolated Termux conversion ([`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md), [`../suzuri/composer.md`](../suzuri/composer.md)):**
   Suzuri (`app.suzuri`, official F-Droid-eligible, zero-blob `fdroid` APK
   `G8`) consumes §11's Android profile with per-package isolated store paths
   (`files/s/<26-char-b32>-<name>/` + atomic `profile/` via `deploy.rs`, relative
   `$ORIGIN/../../<dep-dir>/lib` `DT_RUNPATH`). With `avm-pkg` Sprint 10 (§11.7
   Gate 11.9) and `../graft` `GAVMPK02` sync landed alongside static-HTTPS R2
   `PackRepo` hydration (`https-static://linux.airma.de/suzuri/channel`,
   `FORMAT_V5`, `D24` `suzuri-channel/1` `G5`) and the RaTeX/GPUI `mathed`
   stack (`G11`–`G19`), the open critical-path blocker (`G1`/`G2`/`G7`/`G9`) is
   Sprint 2 (`termux2avm` + `$ORIGIN` linker wrapper building native
   `app.suzuri` Tier 0–1 + `foot`) ahead of Sprint 6's `stage0-posix` (357-byte
   `hex0`) → `gcc → clang/lld → AOSP Bionic` chain.
   [`../suzuri/composer.md`](../suzuri/composer.md) organizes Suzuri's host
   into tiered `tier0-hwc`..`tier3-ide` profiles (`profiles/sku/`), mounting
   Lane A native Bionic `avm-pkg` apps via optional `tier2-wayland` while
   keeping Lane B `.avm` v3 cells behind L10/L12. As of 2026-12-29, the slim
   Tier-0 APK (`app.suzuri.composer`, 22.7 MB, zero-blob 6-entry archive,
   `TOTAL PSS: 36,197–38,322 KB`) runs on Waydroid API 33 with real
   `ASurfaceControl` overlay planes and live `/system/bin/sh` PTY, and CG3
   `lfi-verify` on `MultisetHead` is resolved (`79 s`, `verify.rs` call/return
   edge classification). `safestos/pkg` remains strictly GUI-free, RaTeX-free,
   and Typst-free, and admission stays separated by runtime boundary (`avm-exec`
   `elf_audit` for native Bionic packages vs `load_with_bti` `LFI-4002` +
   `lfi-verify` `LFI-4003` + `cps_worker` for untrusted `.avm` v3 cells).
7. **Ultrafinitist Liquid compiler (`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`), `PLAN_egison.md`, `extended.md` (`EX1`–`EX8` implemented), [`plan_js.md`](plan_js.md), & read-only references (`` `../rattle/` ``, `` `../blood/` ``, `` `../Vx/` ``):**
   - **Shared `../unfer/logos` CoreIR/DeltaNet engine & JS/TS frontend:** [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) `UL7b` (Phase 1 `ocaml2coreir`, six anchors, and `UL7b.3` `scripts/check-synthesis-verify` landed; `UL7b.2b` direct Why3 `Mltree → CoreIR/DeltaNet` open) shares `../unfer/logos` CoreIR/DeltaNet and `avm-pkg build --plan --for` / `load --exec` with `§4.16` and `§12` (`M1–M3` **CLOSED / FROZEN**, `M4` built at 227 rows), with no duplicate OCaml DeltaNet generator. [`plan_js.md`](plan_js.md) (`crates/dnx-js`, out-of-process JS/TS → `dnx` Δ-Net; zero linkage into `safestos/pkg`) shares the same `dnx` Δ-Net engine.
   - **Egison `.avm` v3 cell packaging & totality boundary ([`PLAN_egison.md`](PLAN_egison.md)):** `E0–E6` are shipped (`0.27x` vs Sweet Egison GHC `-O2`, 2026-12-19 v1 follow-ups landed) and `E7`/`EX4b` landed on 2026-12-20 (`lib/CertifiedRewrite.ml`, `LiquidCanon.ml`, 5 `logos iso` rules, `scripts/mathed-rules-cell`). `stdlib/egison/` and generated `Egison.Rules.*` modules distribute as signed `.avm` **v3** cells (`cps2cell` + `avm-manifest` `FORMAT_V4`/`FORMAT_V5` ML-DSA-65). Finite v1 rule templates align with `lib/Totality.ml` / `--pkg-totality=true` (`fold`-only), whereas unbounded lazy stream rules (`stream_adjacent`) remain explicitly demand-bounded pull cursors with frontier/allocation limits rather than finite `fold`s.
   - **Proof-cache integrity, `EX6`–`EX8` seams, & subprocess-only provers ([`extended.md`](extended.md)):** `EX1` opaque declaration caching must never share untrusted caches across builds and must hash active axioms/profiles/library order (addressing the stale-cache/axiom-order hole in `` `../rattle/rattle/docs/THREAT_MODEL.md` ``); `EX6` enforces compile-time `Liquid_Sku` hardware admission (`E6009`–`E6052`); implemented `EX7d` adds root-only transitive `[grants] delegation` chains in `avm-manifest/src/grants.rs` (4/4 tests) and implemented `EX8d` reuses unchanged per-module `.avm` v3 cells via `--emit-cell-dir` + `avm-exec` `linker.rs`; `extended.md §2.8b` records the guaranteed-TCO vs Blood affine drop-glue audit. `safestos/pkg` remains strictly free of Cranelift, Why3, and `antt-core` linkage (all verifiers invoked out-of-process). `` `../rattle/` ``, `` `../blood/` ``, and `` `../Vx/` `` stay strictly read-only references, and all Bend-language plans remain paused. Re-measured 2026-12-19 on this host with a rebuilt bridge and `austral`: `scripts/check-liquid-cache` exits 0 (first build 1 prover call, unchanged hit 1, mutated contract 2, `Liquid_Profile` 3, `trusted_edges.json` 4, prover version 5; emitted ledger accepted, tampered ledger refused), `scripts/check-trusted-edges selftest` refuses 26/26 bad files, `scripts/egison-gen --check` exits 0, and `cargo tree --workspace --offline` in `safestos/pkg` (654 lines) names no Cranelift, Why3, `antt` or z3 edge. `scripts/check-liquid-cache` now runs inside `verify-invariants` as the `EX1:` check (through `check_py_gap_ok`, so a host with no built `./austral` reports an explained gap); it is a `check_py_gap_ok` statement rather than a `check "…"` one, because `scripts/check-census` counts only the latter and its counts in `PLAN_sota_kernel_verification.md` are pinned. With it wired in, the gate on this tree reads `313 passed, 21 explained gap(s), 0 failed` (exit 0) and prints `[pass] EX1: the Liquid proof cache keys every input and refuses a stale hit`; `scripts/check-census` still exits 0 (`434 statements, 270 distinct, 174 covered, 96 neither, copy 0`). `EX3`'s two stated controls also pass here: `test/LiquidVCTest.ml` 26/26 OK (its two `why3`-dependent cases skip because the prover is not on PATH in this shell) and `test/lrat_bv_check/LratBvCheckTest.ml` 7/7 OK, which includes the tampered-CNF refusal. The full gate on that rebuilt tree read `312 passed, 21 explained gap(s), 0 failed` before the EX1 check was wired in (exit 0, 2026-12-20, run in the `.#ocaml` shell so `cargo` is present; the same gate under a bare `nix-shell -p python3` fails U25's selftest because `cargo` is absent there, which is a shell property, not a tree one). `EX4`'s rule set and opt-in mode landed in `5a1bf745d`; on 2026-12-20 `PLAN_egison.md` `E7.1` also gained a module-level admission gate (`pragma Certified_Rewrite(<rule>)`, `lib/CertifiedRewrite.ml`, real-compiler test `test/certified_rewrite/`, 7/7 OK) that reads the same committed rule file `scripts/egison-certified-rewrites` proves. `EX5`'s two checks (`scripts/check-ultrafinitist-usmk`, `scripts/check-lfi-x86-diff`) pass their linkage half here and report the absent-tool gap (exit 2: `ANTT_CORE_BIN` and `X86_MODEL_RUN` are unset), never a pass.

## §11 Install prefix: one fixed, configurable location (and the Android profile)

**Why.** The store root is whatever the caller passed: `--store`, else
`AVM_PKG_STORE`, else `./avm-store` (`avm-cli/src/main.rs:245-249`). A
package's location is therefore a property of the shell that built it, and the
four-stage chain writes into a scratch `target/pkg-sources/…` tree. Two
consequences matter for anything beyond this repository's own measurements:

1. **Packages cannot name each other at a stable path.** A `hello` cell that
   wants the `busybox` `sh` has no fixed path to record, so every consumer has
   to be told where the tree landed — which is why `examples/nix-pkg/*.sh` and
   `scripts/pkg-bootstrap-chain` each carry their own `--store`/`--work`
   threading.
2. **Android has exactly one usable location: the app's private data
   directory.** `/usr`, `/usr/local`, `/opt`, `/bin`, `/etc` and `/tmp` do not
   exist or are not writable for an app, and shared storage is mounted
   `noexec`, so a binary placed there cannot run at all.

The reference for (2) is the sibling `../termux-app` checkout.
`TermuxConstants` derives every path from `TERMUX_PACKAGE_NAME`
(`com.termux`), giving `TERMUX_FILES_DIR_PATH = /data/data/com.termux/files`
and `TERMUX_PREFIX_DIR_PATH = …/files/usr`; the bootstrap zip is unpacked into
`$PREFIX` and executables live in `$PREFIX/bin`. The app's own installer stages
a binary at `$PREFIX/bin/herdr` at **mode `0700`** only after checking that the
ELF has a `/system/bin/linker*` interpreter and a non-zero entry point —
Android's loader refuses anything else (`../termux-app/README.md`, "Running the
built assets"). The same README makes the configuration point explicit:
changing the package name means rebuilding the bootstrap *and* every package
with the new `$PREFIX`, so the prefix is fixed per deployment and configurable
per fork, never per shell.

### §11.1 One resolved prefix (three knobs, one precedence order)

`prefix` is resolved once, before any build or load:

| precedence | source | notes |
|---|---|---|
| 1 | `--prefix DIR` | wins over everything; `--prefix=DIR` also accepted |
| 2 | `AVM_PREFIX` | what a container or the Termux app exports |
| 3 | `plan.json` → `"prefix"` | a plan that must land somewhere specific |
| 4 | the target profile's default (§11.4) | so a bare `avm-pkg` needs no flag |

`--store` keeps its meaning and still wins for the store alone; when neither it
nor `AVM_PKG_STORE` is set, the store is `<prefix>/store`, so `init` no longer
depends on the cwd. The resolved prefix is pushed into the build sandbox as
`$PREFIX` (with `$HOME=$PREFIX/home` and `$TMPDIR=$PREFIX/tmp`), named in every
run report, and is the only path a package may resolve at install time.

### §11.2 Layout inside the prefix

| path | content |
|---|---|
| `<prefix>/store/` | the content-addressed store (unchanged: `chunks/`, `manifests/`, LSM covers) |
| `<prefix>/bin/`, `<prefix>/libexec/` | projections of a cell's `bin/` entries (symlinks into the store) |
| `<prefix>/lib/` | shared objects a cell links; what `$ORIGIN/../lib` resolves to |
| `<prefix>/include/`, `<prefix>/share/` | headers and data a `stdenv.build` recipe installs |
| `<prefix>/etc/` | configuration; read at load, never written at load |
| `<prefix>/var/`, `<prefix>/tmp/` | writable state and scratch (Android has no `/tmp`) |
| `<prefix>/home/` | `$HOME` for the sandbox when the host has none |

`lib` and not `lib64`: Android has no `lib64` under `$PREFIX`, and one `lib`
keeps a single layout for every target. For POSIX flat deployments, symlinked
projections are the default (`--layout=linked`) so the store stays immutable,
while `--layout=merged` copies where symlinks are undesirable. For Android and
Nix-style multi-version isolation (`../suzuri/PLAN_termux_avm_pkg.md` §3.2/§3.4),
`--layout=isolated` streams verified chunks directly into
`<files>/s/<26-char-b32>-<name>/` (`0700`/`0600`) and switches `<files>/profile/`
atomically via `deploy.rs` without 2× flash duplication (`--layout=cached`
optionally retains `GAVMPK02` packs).

### §11.3 The prefix is deployment, not identity

A package's id must not depend on where it is installed, or the same recipe
built for `/usr/local` and for `$PREFIX` would be two artifacts and a cache
would never hit across them.

1. **Hashed bytes carry placeholders (`@PREFIX@`, `@STORE_ROOT@`, `@SELF@`), not the resolved path.**
   Text a recipe emits (shebangs, `.pc` files, generated specs, `musl-gcc`'s
   prefix baked into specs — §9.12) uses placeholders; substitution happens at
   projection, matching termux-packages rewriting without baking device paths
   into chunks. This is the analogue of the store-path rewriting Nix does, done
   once instead of per output.
2. **ELF is relocatable by construction.** Flat layouts emit
   `DT_RUNPATH=$ORIGIN/../lib`; isolated multi-package layouts emit purely
   relative `$ORIGIN` hops (`$ORIGIN/../lib:$ORIGIN/../../<dep-dir>/lib:...`,
   supported natively by Android Bionic `linker64` since API 24). `install`
   refuses any absolute `RPATH`/`RUNPATH`.
3. **The target profile is part of the derivation, the prefix is not.** An
   `android-aarch64` binary has a different `PT_INTERP` and is a different
   artifact; the same artifact installed at two prefixes is the same id unless
   `.rodata` itself embeds compile-time paths (`PrefixMode::Pinned`).
4. **`Manifest` format 5 (`FORMAT_V5`, ML-DSA-65) adds `prefix_profile` and `prefix_mode`.**
   `FORMAT_V4` is already occupied by the 2026-12-06 ML-DSA-65 migration
   (`avm-manifest/src/lib.rs`), so `FORMAT_V5` adds `prefix_profile`
   (`posix-generic`, `linux-aarch64`, `android-aarch64`, …) and `prefix_mode`
   (`Relocatable` vs `Pinned(path)`) under the same ML-DSA-65 encoding;
   `FORMAT_V4` stays verifiable, and v1–v3 remain readable legacy encodings.

### §11.4 Target profiles

| profile | default prefix | `PT_INTERP` | notes |
|---|---|---|---|
| `posix-generic` | `/usr/local` | host default | what `make`-style recipes assume today |
| `linux-x86_64`, `linux-aarch64` | `/usr/local` | `/lib64/ld-linux-x86-64.so.2`, `/lib/ld-linux-aarch64.so.1` | glibc; libraries under the prefix `lib` |
| `android-aarch64`, `android-x86_64` | `/data/data/<package>/files/s` + `profile/` (`app.suzuri`) | `/system/bin/linker64` (`ElfRole::Executable`) | configurable per app ID (`app.suzuri` for Suzuri; `com.termux` historical baseline); 32-bit variants use `linker` |
| `termux-host` | `$PREFIX` as the app exports it | as the device reports | no `/bin`, `/usr`, `/tmp`, `/etc`; no setuid |

Each Android rule is a refusal, not a warning:

- **Executables vs. shared libraries (`ElfRole::Executable` vs `ElfRole::SharedLibrary`).**
  Executables require `PT_INTERP` = `/system/bin/linker` or
  `/system/bin/linker64` and `e_entry != 0` — matching `../termux-app`'s loader
  check; shared libraries (`lib/*.so*`) are audited as `ET_DYN` without requiring
  `PT_INTERP` or `e_entry != 0`.
- **The executable lives inside the app directory.** Projections are mode
  `0700`; a cell staged outside the app's private directory is refused,
  because shared storage is `noexec`.
- **No setuid, no `/bin/sh`, no `/tmp`, no `/etc`.** Anything a recipe needs
  from those resolves to `@SELF@`/`@STORE_ROOT@`/`$PREFIX` or fails at install
  time; `.rodata` scans refuse `/data/data/com.termux` on non-Termux profiles
  and tag compile-time literals honestly as `PrefixMode::Pinned`.
- **Page size.** Newer Android arm64 builds require 16 KiB-aligned segments
  (`p_align = 0x4000`); the profile audits the **minimum** `p_align` across
  *every* `PT_LOAD` segment (`elf_audit.rs:236` must use `min`, not `max`) and
  refuses 4 KiB-aligned segments.

### §11.5 Where it lands

- `avm-cli/src/main.rs` — the global-option loop (`run`, `Ctx { store_dir }`,
  line 243) grows `prefix` and `profile`; `USAGE` documents `--prefix`,
  `--profile` and `install`; `install` resolves the prefix, opens the store,
  unpacks `canonical_archive` trees into flat or `--layout=isolated`
  (`s/<26-b32>-<name>/` + `profile/` via `deploy.rs`), runs `elf_audit` +
  `--allow-signer`, expands placeholders, and updates `<prefix>/etc/avm/installed.toml`
  under `flock`.
- `avm-manifest` — `FORMAT_V5`'s `prefix_profile` + `prefix_mode` under ML-DSA-65,
  leaving `FORMAT_V4` verifiable and v1–v3 parse-compatible.
- `avm-exec/src/{builder,elf_audit,loader}.rs` — PAX + streaming in
  `canonical_archive`, `ElfRole` split + `min(p_align)` + `.rodata` prefix scan,
  and relative `$ORIGIN` resolution against the resolved store root.
- `avm-cas/src/pack_repo.rs` — unauthenticated static HTTPS `Range` reads for
  public Cloudflare R2 buckets alongside `s3://` SigV4 writes.
- `plan.json` — an optional top-level `"prefix"`; `--for`/`--drv` unchanged.
- `scripts/pkg-bootstrap-chain` — `--work` stays the scratch root (stages under
  `<work>/stages/<name>`). The chain resolves **one** writable prefix (§11.1's
  precedence; today `target/pkg-prefix`, because the profile default
  `/usr/local` is not writable for an unprivileged user) and `init`s it; it is
  the same path for both roots because a same-profile pair must name one
  prefix (§11.5). The report gains `prefix` and `prefix_source` beside
  `work_root=`. The chain builds and hydrates cells in the store and never
  installs, so projection into the prefix is measured by gates 11.4/11.5, not
  by 11.9.
- `scripts/pkg-chain-report-check` — one more refusal: two logs produced with
  the same profile must name the same `prefix`.

### §11.6 Acceptance gates

| # | Gate | Command / evidence |
|---|---|---|
| 11.1 | Prefix independence | `avm-pkg --prefix /tmp/a build … -o a.avm` and `--prefix /tmp/b … -o b.avm` print the same `identity`; a differing id names the field that differed |
| 11.2 | One resolved prefix | `--prefix` beats `AVM_PREFIX` beats `plan.json` beats the profile default, in that order, each case reporting `prefix=` |
| 11.3 | Store follows the prefix | with no `--store`/`AVM_PKG_STORE`, `init` creates `<prefix>/store` whatever the cwd, and `--store` still overrides |
| 11.4 | Projection | `install` writes `<prefix>/bin/<name>` at mode `0700` as a symlink into the store, and `$PREFIX/bin/hello` runs |
| 11.5 | Relocation | the same cell installed at two prefixes runs from both; `readelf -d` shows `$ORIGIN/../lib` and no absolute `RPATH` |
| 11.6 | Placeholder rewrite | a recipe emitting `#!@PREFIX@/bin/sh` is projected with the resolved prefix while the stored bytes still say `@PREFIX@` |
| 11.7 | Android audit | a host binary relabelled `android-aarch64` is refused for its `PT_INTERP`; a `linker64` binary is accepted; `p_align` 0x4000 is required on arm64 |
| 11.8 | No baked prefix | a recursive search of a projected store for the resolved prefix finds it only in `etc/avm/installed.toml` and symlink targets |
| 11.9 | Chain under the layout | the four-stage chain builds and runs with `--profile posix-generic --prefix <dir>` (one resolved prefix the two roots share, §11.5), the report's `prefix`/`prefix_source` name the one passed, and the pair checker holds both roots to it |

### §11.7 Sprint 10 — the prefix and the Android profile

- **Task 10.1 (prefix resolution and layout).** `--prefix`/`AVM_PREFIX`/
  `plan.json` precedence, `<prefix>/store` default, `init` and `install`
  creating §11.2, `--store` and `AVM_PKG_STORE` unchanged. Gates 11.1–11.4.
- **Task 10.2 (identity under relocation).** `@PREFIX@`/`@STORE_ROOT@`/`@SELF@`
  substitution at projection, `$ORIGIN/../lib` + cross-package `$ORIGIN/../../<dep>/lib`,
  `Manifest` `FORMAT_V5` (`prefix_profile` + `prefix_mode`), `canonical_archive`
  PAX/streaming, and static-HTTPS `PackRepo` reads (`../suzuri/PLAN_termux_avm_pkg.md` Sprint 1).
  Gates 11.5, 11.6, 11.8.
- **Task 10.3 (Android profile & Termux conversion).** the `android-*` and
  `termux-host` profiles, the `ElfRole` split + `min(p_align)` + `.rodata`
  audit of §11.4, and `--layout=isolated` over `s/<26-b32>-<name>/` + `profile/`,
  exercised end-to-end via [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md)
  (Sprints 1–6). Gate 11.7.
- **Task 10.4 (chain and CI).** `scripts/pkg-bootstrap-chain` runs with one
  resolved `--prefix` (shared by both roots) and its report carries `prefix`
  and `prefix_source`; `scripts/pkg-chain-report-check` refuses two logs of the
  same profile that disagree. Gate 11.9, plus the scheduled `pkg-chain.yml`
  run.

**Gate 11.9 measured (2026-12-19, this x86_64 host).** First rebuilt the
release `avm-pkg` (`cargo build --release -p avm-cli`: the old binary predated
`avm-cli/src/main.rs`). Then `make chain-pair CHAIN_WORK_ROOT=target/pkg-chain-119`
(exit 0): root A built all four stages `cached:false`, root B hydrated all four
`cached:true`, all eight entries `hermetic:true`, and the digests are the §9.14
table's (`musl` tree `58b407af…`, `hello` tree `ddc6ae34…`). Both reports name
`"prefix":"/…/target/pkg-prefix"`, `"prefix_source":"flag"`,
`"profile":"posix-generic"` — the prefix the script passed — and
`scripts/pkg-chain-report-check` accepted the pair with
`--non-reference-host`. A single-root run (`--work target/avm-build-chain-g119`)
also printed `prefix=/…/target/pkg-prefix` and exited 0. Not claimed: the
chain never installs a package into the prefix; `init` only creates the §11.2
layout, and 11.4/11.5 cover projection.

Not claimed here: a run on a device. This host has no Android runtime, so 11.7
is measured on the ELF the profile ships — the same substitution
`../termux-app`'s `run-herdr-vm.sh` makes when it runs a staged asset on a
same-architecture Linux kernel instead of a device.

## §12 Rust ↔ AustralVM translation, LLM-assisted and net-checked

**Status (2026-12-19): M1–M3 are `CLOSED / FROZEN` and M4 is built at 227
selftest rows; the Rust→CoreIR and recursive counted-loop Rust→CPS lowerings
exist in `../unfer/logos`. M4's node-level counterexample is measured; a live
model run is not.**
> **HARD STOP RULE (2026-12-19):** Do NOT add any further combinatorial
> `LoopWhile*` / `LoopFor*` / nested-`if`/`let` fixtures to
> `scripts/llm-translate` or `examples/rust-translate/`. `rust_front.rs` already
> lowers counted loops recursively and `lib/Totality.ml` withdrew `while` on
> 2026-12-06 (`fold` only); adding further nesting permutations tests zero new
> code paths. **M4 is built (2026-12-19):** the node-level counterexample and
> the repair feedback are measured. Reopen `§12` only for a live `--generator`
> model run or when a concrete real-world Rust function fails translation.

`scripts/llm-translate` and
`examples/rust-translate/` implement §12.3's loop and pass a two-hundred-and-twenty-seven-row
selftest, and the runs settled one design question that the generic sketch got
wrong for this tree: the net layer's *closed* comparison is a value check, so
it needs an open-body comparison beside it (§12.1b). The Rust side is read from
`rustc -Zunpretty=mir`: its arithmetic, its `if` shape, its tuple return and
its one `&mut i64` parameter are named, and any
other construct — a `loop`, a `match`, a call — is refused (G12.7). The Rust
source is also lowered to CoreIR and to CPS and compared with the Austral
reference and with the compiler's CPS lowering (G12.10); M3's counted `for`
and bounded `while` lower to the compiler's finite-range loop and pass the
behavioural gate, the loop reference pair is compared by `rust-cps` and routed
through `run` at the CPS lowering with the MIR gate recorded as not covered,
while the structural gate still refuses loops (§12.1b), and an `if` inside a
counted loop body lowers to the compiler's `if` statement (rows 76–81).
The generic sketch this adapts treats the model as an untrusted code generator
and a normal-form comparison as the oracle. Those two roles are kept. Its
mechanisms are not, because this tree already has better ones for the same
job; §12.2 is the row-by-row translation.

### §12.1 What already exists, measured

* **The oracle: `../dnx/crates/dnx-verify`.** `check --nix` / `--austral`
  reduces both sides to DeltaNet normal form and compares SHA-256 digests
  through one shared kernel serializer; `austral-check --reference-file`
  compares two *Austral* sources structurally, entities included, which is
  exactly "a candidate translation against a known-good module"; `scan --dir`
  pairs `foo.nix` with `foo.aum` by stem and writes a starter manifest whose
  `expect` field can require a mismatch. Exit status is the whole protocol: 0
  equivalent, 1 not equivalent, 2 could not compare — and an unconvertible
  net is reported `unsupported`, never as a mismatch. §4.16 records the
  measured use: 14 pairs, 13 equivalent, 1 declared mismatch, 0 errors, and
  all 13 equivalent cells executed to their Nix value.
* **The AustralVM net side: `../unfer/logos`.** `translate_austral_module`
  translates every function **with its parameters as unknowns**
  (`ModuleTranslation.functions`) and links `main` for the closed case. Each
  translation carries `sym_expr` (structured readback, e.g. `Add64(x, 3)`),
  `infix`, `unf_hash`, the word-level `ted`/`ted_string`/`ted_hash` polynomial
  normal form over ℤ/2⁶⁴, and a `verified` self-check (a second reduction
  reproduces the same UNF). `compare_austral_sources` compares two sources
  directly.
  This is why §12.2 rejects Church-encoded bit-tuples: the problem they exist
  to solve (`x + 1` versus `1 + x`) is already solved one layer down. Both
  lower to the same `ted_string`, and a `Bool`/`F64` term that leaves the
  polynomial fragment still has a canonical `unf_hash`.
* **The limit of that frontend, read from its parser.**
  `../unfer/logos/src/austral_codegen/parser.rs` accepts statement bodies of
  `let` / `return` / `clone` / `destroy` only — no `if`, no `for`, no loop of
  any kind — and `translate_austral_function` rejects self-calls outright. So
  the net layer today compares **straight-line arithmetic and application**,
  not whole modules. §12.3 draws the consequence: loops are checked at a
  different layer, not pretended into this one.
* **A second Austral frontend exists here.** `lib/Compiler.ml` →
  `lib/Compiler_cps.ml` → CPS IR (`lib/Cps_codec.ml` is the opcode table,
  `scripts/cps-fingerprint` digests the bytes) is the compiler that produces
  the cells this engine stores. A module can therefore be accepted by one
  frontend and rejected by the other. That is the largest soundness risk in
  §12 and it is answered by §12.6's G12.2, not by prose.
* **Totality already enforces the fold discipline.** `lib/Totality.ml` rules
  1–5 (rule 1 rejects `while` outright; rule 2 admits only structurally
  descending self-recursion; a finite-range `for` iterates), gated at
  `--pkg-totality=true`, with `totality: proven | unproven` stamped into
  plan.json by `lib/DerivAst.ml` (§4.8). The counting-`while` admission was
  withdrawn on 2026-12-06 (§9.11).
* **The trap contract is a process abort, not a value.** `emit_trapping_arith`
  in `safestos/cranelift` aborts on overflow (`SIGABRT`, `Overflow in
  trappingSubtract/Multiply (Int64)`), pinned by
  `sub_opcode_traps_on_overflow` / `mul_opcode_traps_on_overflow`, which
  re-exec the test binary as a child because the abort cannot be caught.
* **Missing.** No `charon`, no `aeneas` — not in this workspace, not in
  `../dnx`, not in `../unfer`. A MIR *reader* exists since 2026-12-14 and needs
  no extra tool: the flake's stable `rustc` prints MIR with
  `RUSTC_BOOTSTRAP=1 -Zunpretty=mir`, which is what `scripts/llm-translate mir`
  reads (G12.7). Nothing in this repository calls a language model, and no
  credentials for one are configured in CI.

### §12.1b Shipped: the loop, the Rust read and its gates (2026-12-14)

`scripts/llm-translate` runs the loop of §12.3 for the fragment §12.1
measures, over the fixtures in `examples/rust-translate/`. The Rust file is the
*specification* the prompt carries; `AddPair.aum` is the human translation the
gates compare against, because no Rust→net frontend exists (§12.4 M2). A body
of `let` lines and one `return` is read as a statement list, so the two sides
may differ in shape and still compare. Before any gate runs, the Rust
reference is read from its MIR (row 18): a reference outside the fragment stops
`run` as a gap, because a loop or a call on the Rust side would otherwise be
"verified" against a straight-line Austral body. A loop reference is the one
exception: the MIR gate is recorded as not covered, the Rust side is read by
`rust-cps` as the reference gate, and the candidate is compared at the CPS
lowering (rows 58–60).

The gates, in order:

* **Static gate** — `austral compile --pkg-totality=true`. Types, linearity
  (an unused parameter is refused here) and the fold-only totality rules.
* **Closed-value gate** — `dnx-verify austral-check --reference-file` over the
  two modules: both `main`s reduce and their canonical nets are compared.
* **Body gate** — `dnx-verify austral-hash --expr` over each side's body: the
  function itself, parameters unknown, so the digests compare the program and
  not one of its values. A reference body that is one `if` used to be refused
  by that layer; the live `../unfer` translator now reads a statement `if`
  (measured 2026-12-19), but `run` still sends any `if` body to the CPS
  lowering gate (G12.9), skips the closed-value gate as `not-covered`, and does
  not need the net oracle for it.
* **Behavioural gate** — with `--inputs`, both functions are compiled and run
  on the same bounded input set (`behaviour`, G12.8); the Austral side prints
  through Pervasive `printLn`, and both sides stopping on an input counts as
  equal.

`scripts/llm-translate selftest` — two hundred and twenty-seven rows, all `[pass]` on this host
(rows 27–31, 34–35, 38–46, 51–53, 57, 58–62, 64, 67, 68, 75–79, 88–89, 91–92, 94–95, 97–98, 100–101, 103–104, 106–107, 109–110, 112–113, 115–116, 118–119, 121–122, 124–125, 127–128, 130–131, 133–134, 136–137, 139–140, 142–143, 145–146, 148–149, 157–158, 160–161, 163–164, 166–167, 169–170, 172–173, 175–176, 178–179, 181–182, 184–185 and 187–188 and 190–191 and 194–195 and 196–198 and 200–201 and 203–204 and 206–207 and 209–210 and 212–213 and 215–216 and 218–219 and 221–222 and 224–225 need the `../unfer` `logos`
binary; rows 41–46, 51–53, 58–62, 67, 75–79 and 80–81 also need `austral`; rows 82–86, 88–89, 91–92, 94–95, 97–98, 100–101, 103–104, 106–107, 109–110, 112–113, 115–116, 118–119, 121–122, 124–125, 127–128, 130–131, 133–134, 136–137, 139–140, 142–143, 145–146, 148–149, 157–158, 160–161, 163–164, 166–167, 169–170, 172–173, 175–176, 178–179, 181–182, 184–185 and 187–188 and 190–191 and 194–195 and 197–198 and 200–201 and 203–204 and 206–207 and 209–210 and 212–213 and 215–216 and 218–219 and 221–222 and 224–225 need `logos` and `austral`; rows 47–49, 54–56, 63,
65, 68, 69, 73, 74, 80, 81, 87, 90, 93, 96, 99, 102, 105, 108, 111, 114, 117, 120, 123, 126, 129, 132, 135, 138, 141, 144, 147, 150, 153, 156, 159, 162, 165, 168, 171, 174, 177, 180, 183, 186, 189, 192 and 193 and 196 and 199 and 202 and 205 and 208 and 211 and 214 and 217 and 220 and 223 need `rustc` and `austral`, rows 71–72 need `rustc`, row 50, 226 and 227 also
need `dnx-verify` (and `rustc` beside `austral`); rows 226–227 are `[gap]` when
that oracle predates M4's `--reference-expr`/node diff (the CI pin does), rows
66 and 70 need neither binary (input validation); they are `[gap]`
on a host without them, and rows 32–33 name an absent one on purpose); with
the 2026-12-16 `../unfer` main, rows 75–79, 82–86, 94–95, 97–98, 100–101, 106–107, 109–110, 115–116, 118–119, 121–122, 124–125, 130–131, 133–134, 136–137, 139–140, 142–143, 145–146, 148–149, 157–158, 160–161, 163–164, 166–167, 169–170, 172–173, 175–176, 178–179, 181–182, 184–185 and 187–188 and 200 and 203 and 206 and 209 and 212 and 218 report `[gap]` because
`logos rust-cps` lowers a statement `if` to `__if_expr` and refuses `if`, `&&`,
`||` and `!` in the Rust fragment:

| row | what it pins |
|---|---|
| 1 | no `--generator`: exit 2, `[gap]`, no candidate file written |
| 2 | clean candidate: verified, and the record names all three gates |
| 3 | one literal changed: refused by the closed-value gate |
| 4 | `((x - y) + 8)`: closed-value gate says equivalent, open-body gate refuses |
| 5 | syntax error: refused by the static gate |
| 6 | repair loop: refused once, verified on attempt 2 (record says `attempts: 2`) |
| 7 | oracle path absent: exit 2, `[gap]` |
| 8 | `let` + `return` body: read as one statement list, and a mutation statement refused |
| 9 | G12.2: the shipped fixture is accepted by both Austral frontends |
| 10 | G12.2 control: a counted-loop body is accepted by the compiler, refused by the net translator (the live translator now reads a statement `if`, measured 2026-12-19) |
| 11 | G12.5: the overflow pair stops both processes (SIGABRT on the Rust side, a non-zero stop with the message on the Austral side) |
| 12 | G12.5 control: the same pair with a factor that fits returns, and the gate reports it as a failure |
| 13 | G12.7: the Rust reference's MIR reads as one `add`, with no branch and no call |
| 14 | G12.7: an `if` body's MIR reads as one `cmp_gt` and one `if` |
| 15 | G12.7 control: a `while` body's MIR is refused with `loop` named (a back edge) |
| 16 | G12.7: a `bool` parameter is counted as a bool parameter (`0 i64 parameter(s), 1 bool parameter(s)`), not dropped from the count |
| 17 | a `let` + `return` candidate verifies, and the open-body gate says the nets are identical |
| 18 | the Rust read runs first: a reference outside the fragment (`LoopSum.rs`) stops `run` as a gap, and no candidate is compared |
| 19 | G12.8, measured: an `Int64` entrypoint is refused by name, and `ExitCode` has two payload-free cases; the output channel is stdout through `printLn` (rows 47–50) |
| 20 | G12.9: an `if` body lowers to the same CPS body in two modules (the second frontend comparing what the net layer refuses), and the module name does not enter the comparison |
| 21 | G12.9 control: swapped `if` arms are refused, with both bodies shown |
| 22 | G12.9 control: a candidate whose compared body matches and whose `main` differs is refused, so the check covers the whole lowering and not one function |
| 23 | G12.9 wired into `run`: an `if` reference is verified at the CPS lowering, with an absent oracle named, and the record says `body_gate` is the CPS gate and the closed-value gate is `not-covered` |
| 24 | G12.9 wiring control: `IfOther.aum` through `run` is refused (`body_gate` CPS, open-body `different`), so the wired gate compares the module and not one body |
| 25 | G12.7 tuple return: `TuplePair.rs` reads as `tuple` with the `(i64, i64)` return named — M2's `&mut T` as a returned pair |
| 26 | G12.7 control: `TupleWrong.rs` returns `(i64, bool)` and is refused with its type shown, though its body is in the fragment |
| 27 | G12.10: `coreir` lowers `AddPair.rs` through `logos iso-rust` and it has the same normal form as `AddPair.aum` (`(Add64 x y)`) |
| 28 | G12.10: the `if` fragment too — `IfChoose.rs` and `IfChoose.aum` both lower to `(ite (Lt64 n 2) 1 2)` |
| 29 | G12.10 control: one changed operator in the Austral body (`x - y`) is reported different, with both normal forms shown |
| 30 | G12.10 wired into `run`: an agreeing reference pair is compared before generation, and the record's `reference_gate` says `equivalent` |
| 31 | G12.10 wiring control: a Rust reference (`x - y`) that disagrees with the Austral reference stops `run` (exit 1) before any candidate is written |
| 32 | G12.10 in `run`: an absent logos binary is recorded as `not covered`, not a gap and not a silent pass |
| 33 | G12.10: an absent logos binary (`UNFER_LOGOS_BIN`) is exit 2, `[gap]`, not a pass |
| 34 | an expression-form `if` reference (`IfChoose.aum`) takes the CPS gate: `reference_gate` is `equivalent` through logos, `body_gate` is CPS, and the run no longer stops as a gap at the net hash of the `if` inside the return |
| 35 | control: the same expression-form `if` with swapped arms (`ifchoose-swap`) is refused by the CPS gate through `run` |
| 36 | G12.7 `&mut i64`: `BumpMut.rs`'s one `&mut i64` parameter reads as the returned `(i64, i64)` pair, with the write and the read through it accepted |
| 37 | G12.7 control: `MutWrong.rs`'s second `&mut` parameter is refused as `parameter`, not counted as zero `i64` parameters |
| 38 | G12.10 tuple return: `TuplePair.rs` and `TuplePair.aum` lower to the same `Tag200(y, x)` normal form through `coreir` |
| 39 | G12.10 `&mut i64` pair: `BumpMut.rs` and `BumpMut.aum` lower to the same `Tag200((Add64 …), (Add64 …))` normal form through `coreir` |
| 40 | G12.10 control: the tuple with its elements swapped (`Tag200(x, y)`) is reported different, with both normal forms shown |
| 41 | G12.10 `rust-cps`: `AddPair.rs` lowers to the same CPS body as the compiler lowers `AddPair.aum` to (`return (x + y)`) |
| 42 | G12.10 `rust-cps`: the expression `if` pair agrees (`return __if_expr((n < 2), one, two)`) |
| 43 | G12.10 `rust-cps`: the `let` pair agrees after `let`-local renaming (`let v1 = 0; v1 = (x + y); return (v1 * 2)`) |
| 44 | G12.10 `rust-cps`: the tuple return agrees (`__union_new(24, 0, y, x)`) |
| 45 | G12.10 `rust-cps`: the `&mut i64` pair agrees with Clone/Drop erased (`let v1 = 0; v1 = (x + y); return __union_new(24, 0, v1, v1)`) |
| 46 | G12.10 `rust-cps` control: a changed operator in the Austral reference (`x - y`) is reported different, with both CPS bodies shown |
| 47 | G12.8 behavioural gate: both sides agree on `0 0;1 2;3 4` (`0, 3, 7`, printed through `printLn` on the Austral side) |
| 48 | G12.8 control: the cheat body that agrees on `main`'s fixed call differs on `1 2` (rust 3, austral 7) and is refused |
| 49 | G12.8 trap: both sides stop on `9223372036854775807 2` (SIGABRT / status 134 and status 255), counted as equal |
| 50 | G12.8 wired into `run --inputs`: the behavioural gate runs and the record names the input set and `agreed on inputs` |
| 51 | M3 `rust-cps`: a counted Rust `for` (`LoopFor.rs`) lowers to the same CPS body as the compiler's Austral `for` (`LoopSum.aum`: `while (v4 <= v3)`, the appended increment, and the bounds' temporaries) |
| 52 | M3 `rust-cps`: a bounded Rust `while` (`LoopWhile.rs`, a `let mut` counter, guard `i <= 9`, body ending `i = i + 1;`) lowers to that same finite-range loop |
| 53 | M3 `rust-cps` control: a changed loop body in the reference (`total + 1` for `total + n`) is a different CPS body, with both shown |
| 54 | M3 behavioural gate: `LoopFor.rs` and `LoopSum.aum` agree on `0;1;4;-3` (`0, 10, 40, -30` through `printLn`) |
| 55 | M3 behavioural gate: the bounded `while` (`LoopWhile.rs`) agrees with `LoopSum.aum` on the same input set |
| 56 | M3 behavioural control: a reference one iteration short (`to 8`) is a counterexample on input 1 (`rust 10, austral 9`) |
| 57 | M3 structural gate control: the CoreIR lowering still refuses a loop and names the `for` keyword |
| 58 | M3 wired into `run`: a loop reference is verified at the CPS lowering, with `mir_gate` not covered (the MIR reader refuses a loop), `reference_gate` check by `rust-cps` (`equivalent (rust_front CPS vs Austral CPS)`), and `step_bound` naming the bounded fold |
| 59 | M3 `run` control: a loop candidate with a changed body (`total + 1`) is refused by the CPS gate, open-body `different` |
| 60 | M3 `run` reference-gate control: a Rust source and an Austral loop reference that lower to different CPS bodies are refused before generation, with no candidate written |
| 61 | M3 `rust-cps`: an exclusive Rust range (`LoopExclusive.rs`, `for i in 0..10`) lowers to the same CPS body as the compiler's `for i from 0 to 9` (`while (v4 <= v3)`) |
| 62 | M3 `rust-cps` control: an exclusive range with a variable end (`LoopExclusiveVar.rs`, `0..n`) is refused (exit 2), naming the positive-literal-end rule, not read as inclusive |
| 63 | M3 behavioural gate: the exclusive range matches `LoopSum.aum` on `0;1;4;-3` (`0, 10, 40, -30` through `printLn`) |
| 64 | M3 `rust-cps`: a variable inclusive bound (`LoopBound.rs`, `for i in 0..=m`) lowers to the same CPS body as the Austral `for i from 0 to m` with `m: Index` (`LoopBound.aum`: `while (v4 <= v3)`) |
| 65 | M3 behavioural gate with an `Index` parameter: `LoopBound.rs` (`i64` bound) and `LoopBound.aum` (`Index` bound) agree on `0 9;1 9;4 9;-3 4` (`0, 10, 40, -15` through `printLn`) |
| 66 | M3 behavioural control: a negative `Index` argument (`4 -1`) is refused (exit 2) naming parameter `m` and the non-negative rule, before either side is built |
| 67 | M3 `run` with the `Index`-bound loop reference: verified at the CPS lowering, the prompt names the reference's own signature `sum_to(n: Int64, m: Index): Int64` and loop header `for i from 0 to m do` |
| 68 | M3 `run --inputs` on that loop: verified, and the record says `agreed on inputs: 1 9;4 4` with the bounded-fold `step_bound` |
| 69 | G12.8 behavioural gate with a `Bool` parameter and `Bool` return: `BoolPick.rs` and `BoolPick.aum` agree on `true 3 0;false 0 -2;true -2 0;false 0 3` (`true, true, false, false` through `printLn`/`println!`) |
| 70 | G12.8 behavioural control: a non-boolean input token (`yes 3 0`) is refused (exit 2) naming Bool parameter `flag` and the `true`/`false` rule, before either side is built |
| 71 | G12.7: a `bool` parameter and return with `switchInt(copy)` (`BoolPick.rs`) reads as `cmp_lt, cmp_gt, if (2 i64 parameter(s), 1 bool parameter(s), bool return)` |
| 72 | G12.7 parameter control: a `u8` parameter (`U8Param.rs`) is refused as `parameter`, with the header shown |
| 73 | G12.7 wired into `run`: `BoolPick.rs` reads in the MIR gate (`in_fragment (cmp_lt, cmp_gt, if)`), the CPS gate verifies the candidate, and the logos reference gate is `equivalent (rust_front vs Austral parser)` (Bool parameters and return are lowered, statement `if` is parsed) |
| 74 | G12.7: a Bool literal (`const true` / `const false`) on a bool place reads as `bool_const` (`BoolLit.rs`: `cmp_gte, if, bool_const` with a `bool` return) |
| 75 | G12.10 `rust-cps`: a statement `if` whose arms return (`BoolPick.rs`/`BoolPick.aum`) lowers to the compiler's `if` statement (`let v1 = flag; skip; if v1 { return (x > 0) } else { return (y < 0) }`), not `__if_expr` |
| 76 | M3 `rust-cps`: an `if` with no `else` inside a counted loop body (`LoopIf.rs`/`LoopIf.aum`) lowers to the compiler's `if` statement with `else { skip }` (`let v5 = (v4 > 5); skip; if v5 { … } else { skip }`) |
| 77 | M3 `rust-cps`: both arms of an `if`/`else` inside a counted loop body (`LoopIfElse.rs`/`LoopIfElse.aum`) lower to the compiler's `if`/`else` statement |
| 78 | M3 `rust-cps` control: a changed comparison in a loop `if` (`i >= 5` in the reference) is reported different, with both bodies shown |
| 79 | M3 `rust-cps` control: `else if` inside a loop body is refused (exit 2), naming the nested-`if` rule, not lowered |
| 80 | M3 behavioural gate: a loop body with an `if` (`LoopIf.rs`/`LoopIf.aum`) agrees on `0;4` (`0, 16`) |
| 81 | M3 behavioural gate: a loop body with an `if`/`else` (`LoopIfElse.rs`/`LoopIfElse.aum`) agrees on `0;4` (`6, 22`) |
| 82 | G12.10 `rust-cps`: Rust `&&` (`BoolAnd.rs`/`BoolOps.aum`) lowers to the compiler's `return (a && b)` |
| 83 | G12.10 `rust-cps`: Rust `||` (`BoolOr.rs`/`BoolOps.aum`) lowers to the compiler's `return (a || b)` |
| 84 | G12.10 `rust-cps`: Rust `!` (`BoolNot.rs`/`BoolOps.aum`) lowers to the compiler's `return !a` |
| 85 | G12.10 `rust-cps`: nested Bool operators (`BoolMixed.rs`/`BoolOps.aum`) lower with the compiler's precedence (`return ((!a || b) && !c)`) |
| 86 | G12.10 `rust-cps` control: a changed Bool operator in the reference (`or` for `and`) is reported different, with both bodies shown |
| 87 | G12.8 behavioural gate: a Bool expression with `&&`/`||`/`!` (`BoolMixed.rs`/`BoolOps.aum`) agrees on four `Bool` inputs (`false, false, false, true`) |
| 88 | M3 `rust-cps`: a counted `for` nested inside another counted `for` (`NestedLoop.rs`/`NestedLoop.aum`) lowers to the compiler's nested `while` (`let v5 = 0; … while (v4 <= v3) { … while (v7 <= v6) { … }; v4 = (v4 + 1) }`) |
| 89 | M3 `rust-cps` control: a changed inner loop bound in the reference (`to 3`) is reported different, with both bodies shown |
| 90 | M3 behavioural gate: a nested counted loop (`NestedLoop.rs`/`NestedLoop.aum`) agrees on `0;4` (`0, 120`) |
| 91 | M3 `rust-cps`: two counted `for` loops in sequence (`SequentialLoop.rs`/`SequentialLoop.aum`) lower to the compiler's two `while` loops |
| 92 | M3 `rust-cps` control: a changed bound in the second loop of the sequence (`to 5`) is reported different, with both bodies shown |
| 93 | M3 behavioural gate: two sequential counted loops (`SequentialLoop.rs`/`SequentialLoop.aum`) agree on `0;4` (`5, 17`) |
| 94 | M3 `rust-cps`: an `if` inside the inner loop of a nested counted `for` (`NestedLoopIf.rs`/`NestedLoopIf.aum`) lowers to the compiler's body |
| 95 | M3 `rust-cps` control: a changed condition (`n > 1`) inside the inner loop is reported different, with both bodies shown |
| 96 | M3 behavioural gate: an `if` inside the inner loop of a nested counted loop (`NestedLoopIf.rs`/`NestedLoopIf.aum`) agrees on `0;4` (`0, 24`) |
| 97 | M3 `rust-cps`: a counted `for` inside an `if` arm (`LoopInIf.rs`/`LoopInIf.aum`) lowers to the compiler's body |
| 98 | M3 `rust-cps` control: a changed bound (`to 3`) inside the `if` arm is reported different, with both bodies shown |
| 99 | M3 behavioural gate: a counted loop inside an `if` arm (`LoopInIf.rs`/`LoopInIf.aum`) agrees on `0;4` (`0, 12`) |
| 100 | M3 `rust-cps`: a Bool `&&` condition in an `if`/`else` inside a counted loop (`LoopBoolIf.rs`/`LoopBoolIf.aum`) lowers to the compiler's body |
| 101 | M3 `rust-cps` control: a changed condition (`n < 5`) inside the loop is reported different, with both bodies shown |
| 102 | M3 behavioural gate: a Bool `&&` condition in an `if`/`else` inside a counted loop (`LoopBoolIf.rs`/`LoopBoolIf.aum`) agrees on `0;4;20` (`3, 12, 3`) |
| 103 | M3 `rust-cps`: a `let` local inside a counted loop (`LoopLet.rs`/`LoopLet.aum`) lowers to the compiler's body |
| 104 | M3 `rust-cps` control: a changed bound (`to 3`) in that loop is reported different, with both bodies shown |
| 105 | M3 behavioural gate: a `let` local inside a counted loop (`LoopLet.rs`/`LoopLet.aum`) agrees on `0;4` (`3, 15`) |
| 106 | M3 `rust-cps`: a counted loop inside an `else` arm (`LoopInElse.rs`/`LoopInElse.aum`) lowers to the compiler's body |
| 107 | M3 `rust-cps` control: a changed bound (`to 3`) in that loop is reported different, with both bodies shown |
| 108 | M3 behavioural gate: a counted loop inside an `else` arm (`LoopInElse.rs`/`LoopInElse.aum`) agrees on `-2;4` (`-6, 1`) |
| 109 | M3 `rust-cps`: two `if` statements in sequence inside a counted loop (`LoopTwoIf.rs`/`LoopTwoIf.aum`) lower to the compiler's body |
| 110 | M3 `rust-cps` control: a changed condition (`n > 2`) in the second `if` is reported different, with both bodies shown |
| 111 | M3 behavioural gate: two `if` statements in sequence inside a counted loop (`LoopTwoIf.rs`/`LoopTwoIf.aum`) agree on `0;1;4` (`0, 3, 15`) |
| 112 | M3 `rust-cps`: a counted loop whose start is not zero (`LoopStart.rs`/`LoopStart.aum`) lowers to the compiler's body |
| 113 | M3 `rust-cps` control: a changed start (`from 2`) is reported different, with both bodies shown |
| 114 | M3 behavioural gate: a counted loop whose start is not zero (`LoopStart.rs`/`LoopStart.aum`) agrees on `0;4` (`0, 12`) |
| 115 | M3 `rust-cps`: an `if`/`else` inside a bounded `while` loop (`LoopWhileIf.rs`/`LoopWhileIf.aum`) lowers to the compiler's body |
| 116 | M3 `rust-cps` control: a changed condition (`i > 4`) inside the bounded `while` is reported different, with both bodies shown |
| 117 | M3 behavioural gate: an `if`/`else` inside a bounded `while` loop (`LoopWhileIf.rs`/`LoopWhileIf.aum`) agrees on `0;4` (`6, 14`) |
| 118 | M3 `rust-cps`: a `let` local inside an `if` arm inside a counted loop (`LoopIfLet.rs`/`LoopIfLet.aum`) lowers to the compiler's body |
| 119 | M3 `rust-cps` control: a changed condition (`i > 2`) inside the counted loop is reported different, with both bodies shown |
| 120 | M3 behavioural gate: a `let` local inside an `if` arm inside a counted loop (`LoopIfLet.rs`/`LoopIfLet.aum`) agrees on `0;4` (`4, 12`) |
| 121 | M3 `rust-cps`: a `let` local inside a one-armed `if` inside a counted loop (`LoopIfLetArm.rs`/`LoopIfLetArm.aum`) lowers to the compiler's body |
| 122 | M3 `rust-cps` control: a changed condition (`i > 2`) inside the counted loop is reported different, with both bodies shown |
| 123 | M3 behavioural gate: a `let` local inside a one-armed `if` inside a counted loop (`LoopIfLetArm.rs`/`LoopIfLetArm.aum`) agrees on `0;4` (`2, 10`) |
| 124 | M3 `rust-cps`: a `let` local inside an `else` arm inside a counted loop (`LoopElseLet.rs`/`LoopElseLet.aum`) lowers to the compiler's body |
| 125 | M3 `rust-cps` control: a changed condition (`i > 2`) inside the counted loop is reported different, with both bodies shown |
| 126 | M3 behavioural gate: a `let` local inside an `else` arm inside a counted loop (`LoopElseLet.rs`/`LoopElseLet.aum`) agrees on `0;4` (`2, 18`) |
| 127 | M3 `rust-cps`: a second `let` local that uses the first inside a counted loop (`LoopTwoLet.rs`/`LoopTwoLet.aum`) lowers to the compiler's body |
| 128 | M3 `rust-cps` control: a changed bound (`0 to 2`) is reported different, with both bodies shown |
| 129 | M3 behavioural gate: a second `let` local that uses the first inside a counted loop (`LoopTwoLet.rs`/`LoopTwoLet.aum`) agrees on `0;4` (`4, 36`) |
| 130 | M3 `rust-cps`: a `let` local inside an `if` nested in an `if` inside a counted loop (`LoopNestedIfLet.rs`/`LoopNestedIfLet.aum`) lowers to the compiler's body |
| 131 | M3 `rust-cps` control: a changed inner condition (`n > 2`) is reported different, with both bodies shown |
| 132 | M3 behavioural gate: a `let` local inside an `if` nested in an `if` inside a counted loop (`LoopNestedIfLet.rs`/`LoopNestedIfLet.aum`) agrees on `0;4` (`0, 10`) |
| 133 | M3 `rust-cps`: a `let` local inside an `if` inside a bounded `while` loop (`LoopWhileIfLet.rs`/`LoopWhileIfLet.aum`) lowers to the compiler's body |
| 134 | M3 `rust-cps` control: a changed condition (`i > 3`) is reported different, with both bodies shown |
| 135 | M3 behavioural gate: a `let` local inside an `if` inside a bounded `while` loop (`LoopWhileIfLet.rs`/`LoopWhileIfLet.aum`) agrees on `0;4` (`6, 18`) |
| 136 | M3 `rust-cps`: a `let` local inside a counted `for` inside an `if` arm (`LoopInIfLet.rs`/`LoopInIfLet.aum`) lowers to the compiler's body |
| 137 | M3 `rust-cps` control: a changed condition (`n > 1`) is reported different, with both bodies shown |
| 138 | M3 behavioural gate: a `let` local inside a counted `for` inside an `if` arm (`LoopInIfLet.rs`/`LoopInIfLet.aum`) agrees on `0;4` (`0, 15`) |
| 139 | M3 `rust-cps`: a `let` local inside a counted `for` inside an `else` arm (`LoopInElseLet.rs`/`LoopInElseLet.aum`) lowers to the compiler's body |
| 140 | M3 `rust-cps` control: a changed bound (`0 to 1`) is reported different, with both bodies shown |
| 141 | M3 behavioural gate: a `let` local inside a counted `for` inside an `else` arm (`LoopInElseLet.rs`/`LoopInElseLet.aum`) agrees on `0;-1` (`3, 0`) |
| 142 | M3 `rust-cps`: two `let` locals inside an `if` arm inside a counted loop (`LoopIfTwoLet.rs`/`LoopIfTwoLet.aum`) lowers to the compiler's body |
| 143 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 144 | M3 behavioural gate: two `let` locals inside an `if` arm inside a counted loop (`LoopIfTwoLet.rs`/`LoopIfTwoLet.aum`) agrees on `0;4` (`2, 26`) |
| 145 | M3 `rust-cps`: two `let` locals inside an `else` arm inside a counted loop (`LoopIfElseTwoLet.rs`/`LoopIfElseTwoLet.aum`) lowers to the compiler's body |
| 146 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 147 | M3 behavioural gate: two `let` locals inside an `else` arm inside a counted loop (`LoopIfElseTwoLet.rs`/`LoopIfElseTwoLet.aum`) agrees on `0;4` (`2, 26`) |
| 148 | M3 `rust-cps`: a `let` local inside an `if` nested in an `else` arm inside a counted loop (`LoopElseNestedIfLet.rs`/`LoopElseNestedIfLet.aum`) lowers to the compiler's body |
| 149 | M3 `rust-cps` control: a changed inner condition (`n > 2`) is reported different, with both bodies shown |
| 150 | M3 behavioural gate: a `let` local inside an `if` nested in an `else` arm inside a counted loop (`LoopElseNestedIfLet.rs`/`LoopElseNestedIfLet.aum`) agrees on `0;4` (`2, 18`) |
| 151 | M3 `rust-cps`: a `let` local inside a bounded `while` loop body (`LoopWhileLet.rs`/`LoopWhileLet.aum`) lowers to the compiler's body |
| 152 | M3 `rust-cps` control: a changed bound (`to 4`) is reported different, with both bodies shown |
| 153 | M3 behavioural gate: a `let` local inside a bounded `while` loop body (`LoopWhileLet.rs`/`LoopWhileLet.aum`) agrees on `0;4` (`6, 30`) |
| 154 | M3 `rust-cps`: a second `let` local that uses the first inside a bounded `while` loop body (`LoopWhileTwoLet.rs`/`LoopWhileTwoLet.aum`) lowers to the compiler's body |
| 155 | M3 `rust-cps` control: a changed bound (`to 4`) is reported different, with both bodies shown |
| 156 | M3 behavioural gate: a second `let` local that uses the first inside a bounded `while` loop body (`LoopWhileTwoLet.rs`/`LoopWhileTwoLet.aum`) agrees on `0;4` (`6, 54`) |
| 157 | M3 `rust-cps`: a `let` local inside an `else` arm inside a bounded `while` loop (`LoopWhileElseLet.rs`/`LoopWhileElseLet.aum`) lowers to the compiler's body |
| 158 | M3 `rust-cps` control: a changed condition (`i > 3`) is reported different, with both bodies shown |
| 159 | M3 behavioural gate: a `let` local inside an `else` arm inside a bounded `while` loop (`LoopWhileElseLet.rs`/`LoopWhileElseLet.aum`) agrees on `0;4` (`3, 27`) |
| 160 | M3 `rust-cps`: a `let` local inside an `if` nested in an `else` arm inside a bounded `while` loop (`LoopWhileElseNestedIfLet.rs`/`LoopWhileElseNestedIfLet.aum`) lowers to the compiler's body |
| 161 | M3 `rust-cps` control: a changed inner condition (`n > 2`) is reported different, with both bodies shown |
| 162 | M3 behavioural gate: a `let` local inside an `if` nested in an `else` arm inside a bounded `while` loop (`LoopWhileElseNestedIfLet.rs`/`LoopWhileElseNestedIfLet.aum`) agrees on `0;4` (`2, 26`) |
| 163 | M3 `rust-cps`: two `let` locals inside an `else` arm inside a bounded `while` loop (`LoopWhileElseTwoLet.rs`/`LoopWhileElseTwoLet.aum`) lower to the compiler's body |
| 164 | M3 `rust-cps` control: a changed condition (`i > 3`) is reported different, with both bodies shown |
| 165 | M3 behavioural gate: two `let` locals inside an `else` arm inside a bounded `while` loop (`LoopWhileElseTwoLet.rs`/`LoopWhileElseTwoLet.aum`) agrees on `0;4` (`3, 39`) |
| 166 | M3 `rust-cps`: two `let` locals inside an `if` nested in an `else` arm inside a bounded `while` loop (`LoopWhileElseNestedIfTwoLet.rs`/`LoopWhileElseNestedIfTwoLet.aum`) lower to the compiler's body |
| 167 | M3 `rust-cps` control: a changed condition (`n > 2`) is reported different, with both bodies shown |
| 168 | M3 behavioural gate: two `let` locals inside an `if` nested in an `else` arm inside a bounded `while` loop (`LoopWhileElseNestedIfTwoLet.rs`/`LoopWhileElseNestedIfTwoLet.aum`) agrees on `0;4` (`2, 34`) |
| 169 | M3 `rust-cps`: an `if`/`else` nested in the `if` arm of a bounded `while` loop (`LoopWhileIfElseNestedIf.rs`/`LoopWhileIfElseNestedIf.aum`) lowers to the compiler's body |
| 170 | M3 `rust-cps` control: a changed condition (`n > 2`) is reported different, with both bodies shown |
| 171 | M3 behavioural gate: an `if`/`else` nested in the `if` arm of a bounded `while` loop (`LoopWhileIfElseNestedIf.rs`/`LoopWhileIfElseNestedIf.aum`) agrees on `0;4` (`2, 26`) |
| 172 | M3 `rust-cps`: two `if` statements in sequence inside a bounded `while` loop (`LoopWhileTwoIf.rs`/`LoopWhileTwoIf.aum`) lower to the compiler's body |
| 173 | M3 `rust-cps` control: a changed condition (`i < 3`) is reported different, with both bodies shown |
| 174 | M3 behavioural gate: two `if` statements in sequence inside a bounded `while` loop (`LoopWhileTwoIf.rs`/`LoopWhileTwoIf.aum`) agrees on `0;4` (`4, 16`) |
| 175 | M3 `rust-cps`: a `let` local in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileIfBothLet.rs`/`LoopWhileIfBothLet.aum`) lowers to the compiler's body |
| 176 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 177 | M3 behavioural gate: a `let` local in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileIfBothLet.rs`/`LoopWhileIfBothLet.aum`) agrees on `0;4` (`10, 34`) |
| 178 | M3 `rust-cps`: an `if`/`else` nested in the `else` arm of a bounded `while` loop (`LoopWhileElseNestedIf.rs`/`LoopWhileElseNestedIf.aum`) lowers to the compiler's body |
| 179 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 180 | M3 behavioural gate: an `if`/`else` nested in the `else` arm of a bounded `while` loop (`LoopWhileElseNestedIf.rs`/`LoopWhileElseNestedIf.aum`) agrees on `0;4` (`4, 16`) |
| 181 | M3 `rust-cps`: an `if`/`else` nested in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileBothArmsNestedIf.rs`/`LoopWhileBothArmsNestedIf.aum`) lowers to the compiler's body |
| 182 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 183 | M3 behavioural gate: an `if`/`else` nested in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileBothArmsNestedIf.rs`/`LoopWhileBothArmsNestedIf.aum`) agrees on `0;4` (`14, 16`) |
| 184 | M3 `rust-cps`: a `let` local in each nested `if` arm of an `if`/`else` nested in both arms inside a bounded `while` loop (`LoopWhileBothArmsNestedIfLet.rs`/`LoopWhileBothArmsNestedIfLet.aum`) lowers to the compiler's body |
| 185 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 186 | M3 behavioural gate: a `let` local in each nested `if` arm of an `if`/`else` nested in both arms inside a bounded `while` loop (`LoopWhileBothArmsNestedIfLet.rs`/`LoopWhileBothArmsNestedIfLet.aum`) agrees on `0;4` (`14, 34`) |
| 187 | M3 `rust-cps`: a `let` local in the `else` arm of an `if` nested in the `if` arm of a bounded `while` loop (`LoopWhileIfNestedIfElseLet.rs`/`LoopWhileIfNestedIfElseLet.aum`) lowers to the compiler's body |
| 188 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 189 | M3 behavioural gate: a `let` local in the `else` arm of an `if` nested in the `if` arm of a bounded `while` loop (`LoopWhileIfNestedIfElseLet.rs`/`LoopWhileIfNestedIfElseLet.aum`) agrees on `0;4` (`8, 12`) |
| 190 | M3 `rust-cps`: a `let` local in the `if` arm of an `if` nested in the `if` arm of a bounded `while` loop (`LoopWhileIfNestedIfLet.rs`/`LoopWhileIfNestedIfLet.aum`) lowers to the compiler's body |
| 191 | M3 `rust-cps` control: a changed condition (`i > 2`) is reported different, with both bodies shown |
| 192 | M3 behavioural gate: a `let` local in the `if` arm of an `if` nested in the `if` arm of a bounded `while` loop (`LoopWhileIfNestedIfLet.rs`/`LoopWhileIfNestedIfLet.aum`) agrees on `0;4` (`4, 14`) |
| 193 | M3 behavioural gate: a bounded `while` loop nested inside another bounded `while` loop (`LoopWhileNestedWhile.rs`/`LoopWhileNestedWhile.aum`) agrees on `0;4` (`0, 36`) |
| 194 | M3 `rust-cps`: a bounded `while` loop nested inside another bounded `while` loop (`LoopWhileNestedWhile.rs`/`LoopWhileNestedWhile.aum`) lowers to the compiler's body |
| 195 | M3 `rust-cps` control: a changed outer bound (`to 1`) is reported different, with both bodies shown |
| 196 | M3 behavioural gate: a `let` local inside a bounded `while` loop nested inside another bounded `while` loop (`LoopWhileNestedWhileLet.rs`/`LoopWhileNestedWhileLet.aum`) agrees on `0;4` (`9, 45`) |
| 197 | M3 `rust-cps`: a `let` local inside a bounded `while` loop nested inside another bounded `while` loop (`LoopWhileNestedWhileLet.rs`/`LoopWhileNestedWhileLet.aum`) lowers to the compiler's body |
| 198 | M3 `rust-cps` control: a changed inner bound (`to 1`) is reported different, with both bodies shown |
| 199 | M3 behavioural gate: a bounded `while` loop nested inside the `if` arm of a bounded `while` loop (`LoopWhileIfNestedWhile.rs`/`LoopWhileIfNestedWhile.aum`) agrees on `0;4` (`0, 24`) |
| 200 | M3 `rust-cps`: a bounded `while` loop nested inside the `if` arm of a bounded `while` loop (`LoopWhileIfNestedWhile.rs`/`LoopWhileIfNestedWhile.aum`) lowers to the compiler's body |
| 201 | M3 `rust-cps` control: a changed condition (`i > 1`) is reported different, with both bodies shown |
| 202 | M3 behavioural gate: a bounded `while` loop nested inside the `else` arm of a bounded `while` loop (`LoopWhileElseNestedWhile.rs`/`LoopWhileElseNestedWhile.aum`) agrees on `0;4` (`3, 11`) |
| 203 | M3 `rust-cps`: a bounded `while` loop nested inside the `else` arm of a bounded `while` loop (`LoopWhileElseNestedWhile.rs`/`LoopWhileElseNestedWhile.aum`) lowers to the compiler's body |
| 204 | M3 `rust-cps` control: a changed condition (`i > 1`) is reported different, with both bodies shown |
| 205 | M3 behavioural gate: a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileBothArmsNestedWhile.rs`/`LoopWhileBothArmsNestedWhile.aum`) agrees on `0;4` (`3, 27`) |
| 206 | M3 `rust-cps`: a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileBothArmsNestedWhile.rs`/`LoopWhileBothArmsNestedWhile.aum`) lowers to the compiler's body |
| 207 | M3 `rust-cps` control: a changed condition (`i > 1`) is reported different, with both bodies shown |
| 208 | M3 behavioural gate: a `let` local inside a bounded `while` loop nested inside the `if` arm of a bounded `while` loop (`LoopWhileIfNestedWhileLet.rs`/`LoopWhileIfNestedWhileLet.aum`) agrees on `0;4` (`6, 30`) |
| 209 | M3 `rust-cps`: a `let` local inside a bounded `while` loop nested inside the `if` arm of a bounded `while` loop (`LoopWhileIfNestedWhileLet.rs`/`LoopWhileIfNestedWhileLet.aum`) lowers to the compiler's body |
| 210 | M3 `rust-cps` control: a changed condition (`i > 1`) is reported different, with both bodies shown |
| 211 | M3 behavioural gate: a `let` local inside a bounded `while` loop nested inside the `else` arm of a bounded `while` loop (`LoopWhileElseNestedWhileLet.rs`/`LoopWhileElseNestedWhileLet.aum`) agrees on `0;4` (`3, 23`) |
| 212 | M3 `rust-cps`: a `let` local inside a bounded `while` loop nested inside the `else` arm of a bounded `while` loop (`LoopWhileElseNestedWhileLet.rs`/`LoopWhileElseNestedWhileLet.aum`) lowers to the compiler's body |
| 213 | M3 `rust-cps` control: a changed condition (`i > 1`) is reported different, with both bodies shown |
| 214 | M3 behavioural gate: two `let` locals inside a bounded `while` loop nested inside another bounded `while` loop (`LoopWhileNestedWhileTwoLet.rs`/`LoopWhileNestedWhileTwoLet.aum`) agrees on `0;4` (`18, 90`) |
| 215 | M3 `rust-cps`: two `let` locals inside a bounded `while` loop nested inside another bounded `while` loop (`LoopWhileNestedWhileTwoLet.rs`/`LoopWhileNestedWhileTwoLet.aum`) lower to the compiler's body |
| 216 | M3 `rust-cps` control: a changed inner bound (`to 1`) is reported different, with both bodies shown |
| 217 | M3 behavioural gate: a `let` local inside a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileBothArmsNestedWhileLet.rs`/`LoopWhileBothArmsNestedWhileLet.aum`) agrees on `0;4` (`15, 51`) |
| 218 | M3 `rust-cps`: a `let` local inside a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop (`LoopWhileBothArmsNestedWhileLet.rs`/`LoopWhileBothArmsNestedWhileLet.aum`) lowers to the compiler's body |
| 219 | M3 `rust-cps` control: a changed condition (`i > 0`) is reported different, with both bodies shown |
| 220 | M3 behavioural gate: a bounded `while` loop nested inside a bounded `while` loop nested inside a bounded `while` loop (`LoopWhileNestedWhileNestedWhile.rs`/`LoopWhileNestedWhileNestedWhile.aum`) agrees on `0;4` (`8, 40`) |
| 221 | M3 `rust-cps`: a bounded `while` loop nested inside a bounded `while` loop nested inside a bounded `while` loop (`LoopWhileNestedWhileNestedWhile.rs`/`LoopWhileNestedWhileNestedWhile.aum`) lowers to the compiler's body |
| 222 | M3 `rust-cps` control: a changed innermost bound (`to 0`) is reported different, with both bodies shown |
| 223 | M3 behavioural gate: a `let` local inside the innermost of three nested bounded `while` loops (`LoopWhileNestedWhileNestedWhileLet.rs`/`LoopWhileNestedWhileNestedWhileLet.aum`) agrees on `0;4` (`8, 40`) |
| 224 | M3 `rust-cps`: a `let` local inside the innermost of three nested bounded `while` loops (`LoopWhileNestedWhileNestedWhileLet.rs`/`LoopWhileNestedWhileNestedWhileLet.aum`) lowers to the compiler's body |
| 225 | M3 `rust-cps` control: a changed innermost bound (`to 0`) is reported different, with both bodies shown |
| 226 | M4 repair: a candidate refused by the closed-value gate sends `dnx-verify`'s node-level diff (`node 0 at root: left=7 right=8`) into the next prompt |
| 227 | M4 body repair: a cheat body sends the open-body comparison plus the node-level diff from `austral-check --reference-expr` into the next prompt |

Row 4 is the measurement that shaped the loop, and it corrects the sketch.
`((x - y) + 8)` returns the reference's `7` on `main`'s fixed call, and
`austral-check` reports it `equivalent (canonical nets identical)`: the closed
comparison reduces `main`, so it cannot see the function. The open-body
digests of the same two bodies differ (`a38c7b8e…` against the reference's
`a2c99368…`). The closed gate therefore stays as a cheap first filter and the
body gate is the one that decides; a loop with only the first would report a
wrong program as verified.

The same runs fix what the loop may claim. `(y + x)` is reported *different*
from `(x + y)` though both are the same function: the net layer does not
normalize commutativity, and a gate stricter than semantics is acceptable
where a weaker one is not. The record also says
`"inputs": "the fixed call in main"` and `"step_bound": "none"`, because this
fragment has no loop to bound.

One smaller fact from the same runs: this compiler needs parentheses around a
mixed-operator expression (`x - y + 8` is a parse error, `((x - y) + 8)` is
not).

Another fact became a capability: a `let` plus `return` body used to be outside
the loop's enforced shape, though the net translator accepted it and found it
equal to `(x + y)`. The body is now read as a statement list — `let NAME: TYPE
:= <expr>;` lines, then one `return <expr>;` — and hashed as that list, which
the net layer reduces to the same digest as the expression it names
(`a2c99368…` for both). A mutation (`x = y;`), a second `return` or an `if` is
still refused, because a half-parsed body could compare two different programs
and call them equal.

G12.2 has a command of its own, `scripts/llm-translate frontends FILE...`: it
runs the compiler and the net translator over each file and exits 1 when
exactly one accepts it. `examples/rust-translate/LoopSum.aum` is the control —
a counted-loop body the compiler accepts and the net translator refuses — and
it is measured, not assumed: the check that accepted everything was run over
it and reported exit 0, which row 10 refuses. `IfBranch.aum` is passed beside
it: the live translator now reads that statement `if` (measured 2026-12-19),
while the older pinned frontend still refuses it, so both constructs are in the
same run. The same run found a smaller
limit: the net translator refuses a module whose first line is a comment, so
the fixtures carry none.

The Rust side is no longer only prompt text. `scripts/llm-translate mir --rust
FILE [--function NAME]` runs the flake's `rustc` with `RUSTC_BOOTSTRAP=1
-Zunpretty=mir`, takes the function's block out of the dump, and classifies every
line against the compared fragment. `x + y` arrives as `AddWithOverflow` plus
its `assert`, and that pair reads as one `add`; `sub` and `mul` are the same
shape, which is what `examples/rust-translate/BranchSum.rs` produces: its `if`
is `Gt` and `switchInt` over a `bool` temporary, read as one `cmp_gt` and one
`if` — the `if` half of M2's subset. The classifier is a whitelist, so a
construct it does not know is refused with its line rather than admitted, and
that refinement was forced by a measurement: `examples/rust-translate/LoopSum.rs`
(a `while`) has the same comparison and the same `switchInt`, so shape alone
would read a loop as an `if`. Only a back edge separates them, and the reader
refuses one as `loop`, naming the `goto` that closes the cycle; a `switchInt` on
a value that is not a `bool` is refused as `match`. The header carries the same
kind of hole and now closes it: counting the `: i64` in it dropped every other
parameter, so `examples/rust-translate/BoolParam.rs` (`x: bool`) passed as `0
i64 parameter(s)`; a parameter may be `i64`, `bool` (counted as a bool
parameter, row 16) or one `&mut i64`, and any other type is refused as
`parameter` — `examples/rust-translate/U8Param.rs` (`x: u8`) is that control
(row 72). A Bool literal is admitted only on a bool place: `_0 = const true`
or `_N = const false` reads as one `bool_const` (`examples/rust-translate/BoolLit.rs`,
row 74), so a branch returning `true`/`false` is inside the fragment too. The header's return type has the same rule widened once: it must
be `i64`, `bool` or M2's returned pair `(i64, i64)` (`&mut T` becomes a
returned `(T, R)` pair), and `_0 = (copy _N, copy _M)` reads as one `tuple`. A tuple of
another shape is refused with its type shown — `examples/rust-translate/TupleWrong.rs`
(`(i64, bool)`) is that control, with a body that is otherwise in the fragment
(selftest rows 25 and 26). M2's `&mut T` convention has its own pair of rows:
one `&mut i64` parameter is accepted and reported as the returned pair
`(i64, i64)`, with `*x` and `*x = EXPR;` through that place named
(`examples/rust-translate/BumpMut.rs`, row 36), and a second `&mut` parameter
is refused as `parameter` (`MutWrong.rs`, row 37). The Rust→CoreIR lowering
implements the same convention: `*x` reads the current value, `*x = EXPR;`
rebinds it, and the returned pair is `(new x, Rust result)`; a write inside an
`if` arm is refused. That is the reader: the ops are *named* in the CPS
vocabulary, and no net is compared there. A stable `rustc` prints MIR only with
`RUSTC_BOOTSTRAP=1`, so the row says which compiler it used; no `rustc` makes
rows 11-16 gaps.

The lowering of that same fragment is `scripts/llm-translate coreir` (G12.10,
rows 27–29 and 38–40): it runs `logos iso-rust` in `../unfer/logos`, which lowers the Rust
source through `rust_front` and the Austral reference through the Austral
parser, and requires their CoreIR normal forms to match (`(Add64 x y)` for
`AddPair.rs`, `(ite (Lt64 n 2) 1 2)` for `IfChoose.rs`, `Tag200(y, x)` for
`TuplePair.rs`, and the `&mut i64` pair for `BumpMut.rs`). The Austral
references for the pair rows keep the wire form `Tag200(a, b)` and the clone
chain linearity needs for two uses, so they compare the same CoreIR term the
Rust lowering builds. `IfChoose.aum` is the `if` reference in the `let` + `return (if … then … else …)` form, which `austral
compile` accepts and the logos parser reads. The same check runs inside `run`
as stage 0c (rows 30–32, 34–35), so a candidate is not verified against a reference
that contradicts the Rust source.

The CPS half of that lowering is `scripts/llm-translate rust-cps` (G12.10,
rows 41–46, 75–86): `logos rust-cps` composes the Rust→CoreIR lowering with a
CoreIR→CPS lowering and prints the body in the compiler's `CPS_DEBUG` shape;
the gate compares that text with the compiler's own CPS body for the Austral
reference, after renaming `let`-bound locals. The conventions are measured on
the compiler's output: locals are zeroed then assigned, an expression `if` is
`__if_expr`, a statement `if` whose arms each `return` is the compiler's `if`
statement (`let v1 = flag; skip; if v1 { return (x > 0) } else { return (y < 0) }`,
row 75), an `if` inside a counted loop body is the same `let` + `if` statement
with `else { skip }` when there is no `else` (rows 76–79), a nested counted
loop is the compiler's nested `while` (rows 88–89), two loops in sequence are two
`while` loops (rows 91–92), an `if` inside the inner loop of a nested loop
lowers to the compiler's body (rows 94–95), a counted loop inside an `if` arm
lowers to the compiler's body (rows 97–98), a Bool `&&` condition in an `if`/`else`
inside a counted loop lowers to the compiler's body (rows 100–101), a `let` local
inside a counted loop lowers to the compiler's body (rows 103–104), a counted loop
inside an `else` arm lowers to the compiler's body (rows 106–107), two `if` statements
in sequence inside a counted loop lower to the compiler's body (rows 109–110), a counted
loop whose start is not zero lowers to the compiler's body (rows 112–113), an `if`/`else`
inside a bounded `while` loop lowers to the compiler's body (rows 115–116), a `let` local
inside an `if` arm inside a counted loop lowers to the compiler's body (rows 118–119), a `let` local
inside a one-armed `if` inside a counted loop lowers to the compiler's body (rows 121–122), a `let` local
inside an `else` arm inside a counted loop lowers to the compiler's body (rows 124–125), a second `let` local
that uses the first inside a counted loop lowers to the compiler's body (rows 127–128), a `let` local inside a
nested `if` inside a counted loop lowers to the compiler's body (rows 130–131), a `let` local inside an `if`
inside a bounded `while` loop lowers to the compiler's body (rows 133–134), a `let` local inside a counted `for`
inside an `if` arm lowers to the compiler's body (rows 136–137), a `let` local inside a counted `for`
inside an `else` arm lowers to the compiler's body (rows 139–140), two `let` locals inside an `if` arm
in a counted loop lower to the compiler's body (rows 142–143), two `let` locals inside an `else` arm
in a counted loop lower to the compiler's body (rows 145–146), a `let` local inside an `if` nested in an
`else` arm lowers to the compiler's body (rows 148–149), a `let` local directly in a bounded `while` body lowers to the compiler's body (rows 151–152), a second `let` local using the first in a bounded `while` body lowers to the compiler's body (rows 154–155), a `let` local in an `else` arm in a bounded `while` body lowers to the compiler's body (rows 157–158), a `let` local in an `if` nested in an `else` arm in a bounded `while` body lowers to the compiler's body (rows 160–161), two `let` locals in an `else` arm in a bounded `while` body lower to the compiler's body (rows 163–164), two `let` locals in an `if` nested in an `else` arm in a bounded `while` body lower to the compiler's body (rows 166–167), an `if`/`else` nested in the `if` arm of a bounded `while` body lowers to the compiler's body (rows 169–170), two `if` statements in sequence in a bounded `while` body lower to the compiler's body (rows 172–173), a `let` local in both arms of an `if`/`else` in a bounded `while` body lowers to the compiler's body (rows 175–176), an `if`/`else` nested in the `else` arm of a bounded `while` body lowers to the compiler's body (rows 178–179), an `if`/`else` nested in both arms of an `if`/`else` in a bounded `while` body lowers to the compiler's body (rows 181–182), a `let` local in each nested `if` arm of an `if`/`else` nested in both arms in a bounded `while` body lowers to the compiler's body (rows 184–185), a `let` local in the `else` arm of an `if` nested in the `if` arm of a bounded `while` body lowers to the compiler's body (rows 187–188), a bounded `while` loop nested inside another bounded `while` loop lowers to the compiler's body (rows 194–195), a `let` local inside a bounded `while` loop nested inside another bounded `while` loop lowers to the compiler's body (rows 197–198), a bounded `while` loop nested inside the `if` arm of a bounded `while` loop lowers to the compiler's body (rows 200–201), a bounded `while` loop nested inside the `else` arm of a bounded `while` loop lowers to the compiler's body (rows 203–204), a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop lowers to the compiler's body (rows 206–207), a `let` local inside a bounded `while` loop nested inside the `if` arm of a bounded `while` loop lowers to the compiler's body (rows 209–210), a `let` local inside a bounded `while` loop nested inside the `else` arm of a bounded `while` loop lowers to the compiler's body (rows 212–213), two `let` locals inside a bounded `while` loop nested inside another bounded `while` loop lower to the compiler's body (rows 215–216), a `let` local inside a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop lowers to the compiler's body (rows 218–219), a bounded `while` loop nested inside a bounded `while` loop nested inside a bounded `while` loop lowers to the compiler's body (rows 221–222), a `let` local inside the innermost of three nested bounded `while` loops lowers to the compiler's body (rows 224–225), Bool `&&`/`||`/`!`
are `(a && b)`/`(a || b)`/`!a` (rows 82–86), the returned pair is
`__union_new(24, 0, a, b)`, and linearity's
`Clone`/`Drop` are erased in CPS. The compiler-valid references are
`IfExpr.aum`, `LetSum.aum`, `TuplePairCps.aum`, `BumpMutCps.aum`,
`BoolPick.aum`, `LoopIf.aum`, `LoopIfElse.aum`, `NestedLoop.aum`, `SequentialLoop.aum`, `NestedLoopIf.aum`, `LoopInIf.aum`, `LoopBoolIf.aum`, `LoopLet.aum`, `LoopInElse.aum`, `LoopTwoIf.aum`, `LoopStart.aum`, `LoopWhileIf.aum`, `LoopIfLet.aum`, `LoopIfLetArm.aum`, `LoopElseLet.aum`, `LoopTwoLet.aum`, `LoopNestedIfLet.aum`, `LoopWhileIfLet.aum`, `LoopInIfLet.aum`, `LoopInElseLet.aum`, `LoopIfTwoLet.aum`, `LoopIfElseTwoLet.aum`, `LoopElseNestedIfLet.aum`, `LoopWhileLet.aum`, `LoopWhileTwoLet.aum`, `LoopWhileElseLet.aum`, `LoopWhileElseNestedIfLet.aum`, `LoopWhileElseTwoLet.aum`, `LoopWhileElseNestedIfTwoLet.aum`, `LoopWhileIfElseNestedIf.aum`, `LoopWhileTwoIf.aum`, `LoopWhileIfBothLet.aum`, `LoopWhileElseNestedIf.aum`, `LoopWhileBothArmsNestedIf.aum`, `LoopWhileBothArmsNestedIfLet.aum`, `LoopWhileIfNestedIfElseLet.aum`, `LoopWhileIfNestedIfLet.aum`, `LoopWhileNestedWhile.aum`, `LoopWhileNestedWhileLet.aum`, `LoopWhileIfNestedWhile.aum`, `LoopWhileElseNestedWhile.aum`, `LoopWhileBothArmsNestedWhile.aum`, `LoopWhileIfNestedWhileLet.aum`, `LoopWhileElseNestedWhileLet.aum`, `LoopWhileNestedWhileTwoLet.aum`, `LoopWhileBothArmsNestedWhileLet.aum`, `LoopWhileNestedWhileNestedWhile.aum` and `LoopWhileNestedWhileNestedWhileLet.aum`; row 46 changes an operator
and requires both bodies shown. The
loop's own body gate still compares a human-written candidate module, not this
lowering.

The selftest is a CI step since 2026-12-14: `build-and-test-linux` (the job
that already built `austral` and the pinned `dnx-verify`) runs
`scripts/llm-translate selftest` with `DNX_VERIFY` naming the pin, right after
the translation-pair step. The pin's `austral-hash`/`austral-check` are the
same subcommands the script calls, so no second checkout is needed and no
credential exists for a model the step does not use.

What is *not* shipped: nothing here calls a model, so row 2's "generator" is a
fixture that ignores its prompt, and no CI job runs the selftest against a
pinned host other than the one above — a host without the oracle reports rows
2–6 as gaps, which is what the step's own text says.

### §12.2 The generic pipeline, adapted row by row

| generic proposal | what this tree does instead | why |
|---|---|---|
| Canonical λ-calculus with Church-encoded `BitVec<N>` for `u8`–`u64` | **Two canonical forms at two layers**: CPS IR (the compiler's own, opcode-tabled) and the net layer's `unf_hash`/`ted_string` | The bit-tuple encoding exists to make `x+1` and `1+x` identical. `ted` is already a canonical polynomial, and CPS is what the cell actually runs — encoding integers as booleans would add a translation step whose only check would be another translation |
| `Step<Done, Cont>` + a shared `fold` combinator + `FuelExhausted` | `lib/Totality.ml`: `while` rejected, structural recursion or finite-range `for` admitted, result recorded in plan.json | There is no `FuelExhausted` constructor in the VM and no fuel in the JIT; inventing one would model a runtime that does not exist. Boundedness is a *compile-time admission* here, which is stronger: a function is either proven total or not compared |
| `Result::Err(Overflow)` shared by both sides | Both sides must **abort**: the VM traps as above; the Rust side is built with `overflow-checks=on` so its panic aborts too | Mapping a trap to a returned value would compare two programs that behave differently at the only interesting input |
| Aeneas `foo_fwd`/`foo_back` tuple pairing for `&mut` | One rule on the Rust side: `&mut T` becomes a returned `(T, R)` pair; Austral threads the same value linearly | Aeneas is not installed and is a large dependency; the *shape* it produces is what matters and can be required by the prompt and checked by the gate |
| Symbolic input injection | Already present: `translate_austral_module` keeps parameters as unknowns and reads back `sym_expr` | No new code |
| Parallel optimal β-reduction + α-equivalence readback | Already present: `translate_coreir`'s reducer, `isomorphism_witness`, `verified` | No new code |
| Counterexample extraction from the differing subgraph | **Built (M4).** `dnx-verify` walks both nets in canonical first-visit order and reports up to eight differing node positions with slot paths and both labels; when every label agrees it names the first differing canonical wiring byte. `Verdict::Different` still carries each side's digest, live-agent count, value and entity list | The walk reuses the serializer's order, so position `i` pairs node `i` without depending on allocation order; it is a diagnosis, never a verdict change |
| LLM controller with retries | A script with a `--generator` command (stdin = prompt, stdout = source), no vendor SDK | The repo's other tools are wired the same way (`AVM_AUSTRAL`, `AVM_CPS2CELL`); a model choice must not become a build dependency, and CI must run the loop with a stub generator |

### §12.3 The loop, as it would run

One function at a time, in one direction, with the model untrusted at every
step:

1. **Describe the target.** Emit a prompt with the reference body, the
   totality rules (no `while`, folds only, explicit `Int64`), the linear
   return-tuple convention for `&mut`, and the build flags the gates will use.
2. **Generate.** `scripts/llm-translate` runs the generator command and writes
   the candidate `Candidate.aum`. With no generator set the script exits 2 and
   says so; it does not fall back to anything.
3. **Static gate.** `austral compile` the candidate with `--pkg-totality=true`
   (linearity is the compiler's own) and `rustc --emit=metadata
   -C overflow-checks=on` for the Rust side. A rejection is fed back verbatim.
4. **Structural gate.** `dnx-verify austral-check --reference-file
   Ref.aum --austral-file Candidate.aum`. Today this compares straight-line
   `Int64`/`F64`/`Bool` bodies; a candidate outside that fragment comes back
   exit 2 / `unsupported`, which the loop reports as *not covered*, never as
   a pass.
5. **Behavioural gate (the one that covers loops).** Both functions are
   compiled and executed on the same bounded input set: the Rust side through
   `rustc`, the Austral side as a cell through `avm-pkg load --exec` (the
   shape `examples/nix-pkg/run.sh` already uses). An input whose outputs differ
   — including "both abort" for the trap cases — is a counterexample. The step
   bound and the input list are part of the record, so the result reads
   "equivalent on N inputs up to step bound B", never "equivalent".
6. **Repair.** A failure from 3, 4 or 5 goes back to step 2 as a new prompt,
   at most three times; a run that ends on a refusal is recorded as a refusal.

Shipped today (§12.1b): steps 1–3 and the repair loop, plus a fourth gate that
compares the two *bodies* rather than the two `main` values. Before step 1 the
reference is read from its MIR (G12.7), so the Rust file is read rather than
quoted and a body outside the fragment stops the run. An `if` body, which the
net layer refuses, is compared at the CPS lowering (G12.9), and `run` selects
that gate itself for such a reference. Step 5 — the behavioural gate — is now
 shipped as `scripts/llm-translate behaviour --rust … --austral … --function …
 --inputs "A B; C D"`, and through optional `--inputs` on `run` (G12.8). The
 output channel is stdout through Pervasive `printLn`: the compiler refuses an
 `Int64` `main` (selftest row 19), and `ExitCode` has two payload-free cases,
 but an `ExitCode` entrypoint that calls `printLn` on a computed `Int64`
 compiles and prints it in the JIT. The Rust side is an `include!` driver built
 with `-C overflow-checks=on -C panic=abort`; the Austral side is a driver
 module that imports the function. The two output lists must match; both sides
 stopping on the input set (a trap) counts as equal. The gate covers
 `i64`/`Int64`, `i64`/`Index` and `bool`/`Bool` parameters and an `Int64` or
 `Bool` return (an `Index` argument must be non-negative, a `Bool` argument is
 `true` or `false`); other signatures are a gap.
 Without `--inputs` the record still says `not covered`, never a pass
 (selftest rows 47–50).

### §12.4 Milestones (`M1–M3 CLOSED / FROZEN`, `M4` built 2026-12-19; 227 rows)

| milestone | content | status |
|---|---|---|
| M1 | loop-free `Int64`/`Bool` Rust function → candidate Austral, structural gate only; the shipped §4.16 `add`/`apply` pairs are the fixtures | **CLOSED / FROZEN (`shipped 2026-12-14`)**: the fixtures, the three gates and the repair loop exist; the Rust file is prompt text, not a lowered net |
| M2 | the Rust frontend: a *bounded* subset (`let`, arithmetic, `if`, tuple return, `&mut` as a returned pair) lowered to CoreIR and to CPS, with a differential test against the compiler on the same source | **CLOSED / FROZEN (`built 2026-12-15`)**: `scripts/llm-translate mir` (`G12.7`), `logos/src/rust_front.rs` (`lower_rust_function`), `scripts/llm-translate coreir` (`G12.10`, rows 38–40), and `scripts/llm-translate rust-cps` (rows 41–46) cover the bounded subset (`i64`, `bool`, `(i64, i64)`, `&mut i64`) |
| M3 | loops: `for`/bounded `while` on the Rust side lowered to the same finite-range fold, checked by the behavioural gate; the structural gate still refuses loops and says so | **CLOSED / FROZEN (2026-12-19; its fixtures are selftest rows 51–225) — HARD STOP:** `rust_front` recursively lowers counted `for i in A..=B` / `A..B` / bounded `while` + nested `if`/`else`/`let`/loops to Austral `for` CPS (`LoopSum.aum`..`LoopWhileNestedWhileNestedWhileLet.aum`, rows 51–225). **Do NOT add further nested `while`/`for`/`if`/`let` permutations** (recursive composition is covered and `lib/Totality.ml` withdrew `while` on 2026-12-06); next work is **Sprint 10 (`§11.7`)** or M4 |
| M4 | counterexample diff in `dnx-verify` (node-level, for `Verdict::Different`) plus the repair loop over it | **BUILT (2026-12-19)** — `Counterexample`/`NodeDiff` in `dnx-verify` (text and JSON, canonical position + slot path + both labels, or the first differing canonical byte when labels agree), `austral-check --reference-expr/--austral-expr`, and `scripts/llm-translate` sends the diff into the next prompt for both gates (rows 226–227, `[gap]` on the old CI pin). A live `--generator` model run is **not made** |

### §12.5 Boundaries (enforced, not promised)

| feature | handling |
|---|---|
| `Int64`/`Float64`/`Bool` straight-line bodies | comparable at the net layer today |
| `u8`–`u32`, tuples, enums | a compile-level concern first: `austral` must accept the candidate, then M2's lowering decides whether the net layer sees it; today it does not |
| loops | behavioural gate only; the structural gate refuses (exit 2, `unsupported`) |
| `&mut T` | returned `(T, R)` tuple; a candidate that leaves it borrowed fails the static gate |
| `Vec`/`Box`, heap, I/O, FFI | out of scope. FFI is refused twice over: `Totality` rule 3 rejects foreign calls in package modules, and the loader's per-symbol `Call:<symbol>` gate refuses the call at load time (§4.14) |

### §12.6 Files, and the gates that keep it honest

Proposed placement, following the existing seams: the Rust→CoreIR lowering
belongs beside the Austral one in `../unfer/logos` (it owns `CoreIR`; the
`dnx-verify` path dep already versions that crate), while the orchestrator
belongs here as `scripts/llm-translate` with its fixtures under
`examples/rust-translate/`.

* **G12.1** the orchestrator with **no** generator exits 2 and writes nothing —
  a model that is absent is not a model that agreed. *Shipped; selftest row 1.*
* **G12.2** the two Austral frontends agree: every fixture is fed to both
  `austral compile --pkg-totality=true` and `translate_austral_module`; a
  fixture one accepts and the other rejects fails the gate, so a widening
  subset cannot go unnoticed. *Shipped as `scripts/llm-translate frontends`;
  selftest rows 9 and 10 — row 10 is `LoopSum.aum`, which the compiler accepts
  and the net translator refuses, so a check that accepted everything reads
  red.*
* **G12.3** the stub generator's control: a candidate with one literal changed
  must be reported exit 1 by the closed-value gate; a candidate with the same
  value and a different body must be reported exit 1 by the body gate. *Shipped;
  selftest rows 3 and 4 — row 4 is the one that fails if the body gate is
  unwired.*
* **G12.4** `dnx-verify` absent (`../dnx` not checked out) → the net stages
  report `[gap]`, exit 2, and the record says not covered. This is the same rule
  as `examples/nix-pkg/run.sh --x86-only`. *Shipped; selftest rows 7 and the
  `can_net=0` path, which turns rows 2-6 into gaps rather than failures.*
* **G12.5** the trap pair: a `u64`-overflow fixture must abort on both sides and
  the gate must assert the abort and the message, out of process (the shape of
  the two `cps_tests.rs` re-exec tests), not a returned error value. *Shipped as
  `scripts/llm-translate trap`; selftest rows 11 and 12 — row 12 changes the
  factor so the product fits, and the gate must report the return as a failure.
  The pair is `examples/rust-translate/OverflowMul.{rs,aum}`: the Rust side is
  built with `-C panic=abort` and dies by SIGABRT, the Austral side is built
  with `--target-type=exe` and stops the process with status 255 after
  `trappingMultiply`'s message. Both fixtures carry an `unreachable` marker, so
  a trap and a returned value cannot be confused; the gate refuses a fixture
  without it (exit 2). The JIT's own uncatchable abort is still pinned by the
  `cps_tests.rs` re-exec tests — this gate measures the two executables.*
* **G12.6** every recorded run names its bounds: generator command, retry
  count, input set and step bound. A run that does not name them is not a
  result. *Shipped; the record carries `inputs`, `step_bound`, `attempts` and
  `max_retries`.*
* **G12.7** the Rust side is read, not quoted: the reference function's MIR must
  be inside the compared fragment, and every other construct is refused with the
  line that carries it. *Shipped as `scripts/llm-translate mir`; selftest rows
  13-16 and 18 — row 14 is `BranchSum.rs`, whose `if` must read `cmp_gt` and `if`, and
  row 15 is `LoopSum.rs`, whose `while` must be refused as `loop` because its
  back edge is the only thing that separates it from that `if`, row 16 is
  `BoolParam.rs`, whose `bool` parameter must be counted as a bool parameter
  (not dropped as `0 i64 parameter(s)`), row 71 reads `BoolPick.rs`'s `bool`
  parameter and return as `cmp_lt, cmp_gt, if`, row 72 refuses `U8Param.rs`'s
  `u8` parameter as `parameter`, row 73 runs `BoolPick` through `run` with the
  MIR gate in the fragment, the CPS gate verifying and the logos reference
  gate equivalent, and
  row 18 wires the read into `run` itself: a reference outside the fragment
  stops the run as a gap before a candidate is compared; rows 36 and 37 are the
  `&mut i64` pair — `BumpMut.rs`'s one `&mut i64` parameter reads as the
  returned `(i64, i64)` pair, with `*x` and `*x = EXPR;` accepted, and
  `MutWrong.rs`'s second `&mut` parameter is refused as `parameter`.*
  A stable `rustc` prints MIR only with `RUSTC_BOOTSTRAP=1`, so the gate sets it
  and says which compiler it used; this names the ops, it does not lower them.*
* **G12.8** a comparison this loop cannot run is *recorded as not covered*, not
  left out; when an input set is given, step 5 compares outputs:
  `scripts/llm-translate behaviour --rust … --austral … --function … --inputs
  "A B; C D"` compiles both sides, runs them on the same bounded input set and
  requires the output lists to match, with both sides stopping counting as
  equal. The output channel is Pervasive `printLn` (stdout): row 19 measures
  that an `Int64` entrypoint is refused and `ExitCode` has two payload-free
  cases, while rows 47–49 measure that an `ExitCode` driver can print a
  computed `Int64`, that a differing input is a counterexample and that both
  sides stopping is accepted. `run --inputs` runs the gate and records
  `agreed on inputs: …`; without `--inputs` the record says `not covered`, and
  `inputs`/`step_bound` describe a body comparison. The gate covers
  `i64`/`Int64`, `i64`/`Index` and `bool`/`Bool` parameters and an `Int64` or
  `Bool` return; an `Index` argument must be a non-negative integer (row 66
  refuses a negative one by name), and a `Bool` argument is `true` or `false`
  (row 69 gives a `Bool` pair, row 70 refuses a non-boolean token by name);
  other signatures are a gap.
  *Shipped; selftest rows 47–50, with row 48 the cheat body control and row 49
  the trap case. Rows 54–56 apply the same gate to M3's loops: the Rust `for`
  and bounded `while` agree with `LoopSum.aum` on `0;1;4;-3`, and a reference
  one iteration short is refused with `input 1: rust 10, austral 9`.*
* **G12.10** the Rust reference is lowered, not only named: `scripts/llm-translate
  coreir --rust … --austral … --function …` runs `logos iso-rust` (the
  `rust_front` lowering in `../unfer/logos`) over both sources and requires the
  two CoreIR normal forms to match by UNF hash plus the isomorphism witness.
  `IfChoose.aum` is the `if` reference in the `let` + `return (if … then … else
  …)` form that both `austral` and the logos parser accept. This compares the
  two CoreIR front ends; the Rust→CPS lowering and its differential against the
  compiler's CPS body are `scripts/llm-translate rust-cps` (rows 41–46), which
  composes `logos rust-cps` with the compiler's `CPS_DEBUG` body for
  `AddPair.aum`, `IfExpr.aum`, `LetSum.aum`, `TuplePairCps.aum` and
  `BumpMutCps.aum`, comparing after renaming `let`-bound locals (the Rust
  lowering picks its own local names).   Row 46 changes an operator and expects
  both bodies shown; a missing `logos` or `austral` is exit 2, `[gap]`. Rows
  51–53 extend the differential to M3's finite-range loops: a counted `for`
  (`LoopFor.rs`) and a bounded `while` (`LoopWhile.rs`) both lower to the CPS
  body the compiler emits for `LoopSum.aum`'s `for i from 0 to 9`, and a
  changed loop body is refused with both sides shown. Rows 61–62 add the
  exclusive range: `for i in 0..10` folds to the same bound `9`, and a variable
  end (`0..n`) is refused, not read as inclusive; row 63 checks it through the
  behavioural gate. Row 64 adds a variable inclusive bound (`0..=m`) against
  the Austral `Index`-bound `for`; the behavioural gate now takes `Int64` and
  `Index` parameters (an `Index` argument must be non-negative, row 65, and a
  negative one is refused by name, row 66). Row 67 routes that `Index`-bound
  reference through `run`: the loop prompt now takes the target signature and
  loop header from the reference module instead of a fixed example, and the
  run verifies at the CPS lowering with no oracle; row 68 adds `--inputs` to
  that run so the behavioural gate passes too. Rows 58–60 route a loop
  reference through `run`: the reference pair is compared by `rust-cps`, the
  MIR gate and closed-value gate are recorded as not covered, a changed loop
  candidate is refused, and a disagreeing loop reference pair stops the run
  before generation. Rows 76–79 add an `if` inside a counted loop body to the
  CPS lowering: an `if` (no `else`) lowers to the compiler's `let` + `if`
  statement with `else { skip }` (row 76), an `if`/`else` lowers to both arms
  (row 77), a changed comparison in the reference is reported different with
  both bodies shown (row 78), and `else if` inside a loop body is refused by
  name (row 79). Rows 80–81 check both pairs on the behavioural gate (`0;4`
  gives `0, 16` and `6, 22`).

  `run` calls the same comparison as its stage 0c, before the generator: an
  agreeing pair is recorded in `reference_gate` as `equivalent`, a pair that
  disagrees stops the run (exit 1) before any candidate is written, and a host
  without the binary records `not covered` (the same convention as
  `behavioural_gate`, G12.8). *Shipped; selftest rows 27–33 and 38–40 — row 29 changes
  the operator to `x - y` and must read `different` with both forms shown, row
  31 is the same disagreement through `run`, row 32 records the missing binary,
  and row 33 pins it as a gap for `coreir`. Rows 38–40 extend the differential
  to M2's tuple pair: `TuplePair.aum` and `BumpMut.aum` match the Rust lowering
  on `Tag200` terms, and a swapped pair is refused (row 40). Rows 41–46 are the
  Rust→CPS differential against the compiler, described above. The binary is found through
  `UNFER_LOGOS_BIN` or `../unfer/target/{release,debug}/logos`.*
* **G12.9** an `if` body is compared one layer below the nets: `scripts/llm-translate
  cps --reference … --candidate … --function …` lowers both modules with
  `--use-cps-jit --emit-cps-only`, reads each function's CPS body from the
  compiler's own `CPS_DEBUG` text, and requires the two bodies to be identical —
  and the two whole lowerings too, every function's signature and body. This is
  the only comparison an `if` body has — the net layer refuses it (row 10) and
  the body gate cannot hash it. *Shipped; selftest rows 20, 21 and 22 — row 21
  is `IfSwapped.aum`, whose swapped arms must read `different`, so a comparison
  that always agreed is red, and row 22 is the hole measured on the gate as
  first written: `IfOther.aum`'s `choose` is identical to `IfSame.aum`'s and its
  `main` calls it with another constant, which a body-only comparison passed.*
  The limit is stated in the gate: the module name does not enter the text and a
  rename leaves it unchanged (`IfRenamed.aum`, row 20), so the check is
  structural equality and it refuses an equivalent body written another way.
  `run` now selects this gate itself: a reference body that contains an `if`
  used to stop the run as a gap — at the body extraction for the statement
  form, and at the net hash for the expression form, which passes the
  `let`/`return` shape and then has the `if` inside its return refused
  (`expected )` at byte 59). The `if` test comes first now, so both forms are
  compared at the CPS gate, with the record naming `body_gate` and the
  closed-value gate `not-covered`. The net oracle is not consulted for it, so a
  host without `dnx-verify` gets a verdict — rows 23 and 24 for the statement
  form, rows 34 and 35 for the expression form (an agreeing `IfChoose.aum` run
  with `reference_gate` `equivalent` through logos, and its swapped-arms
  control refused by the CPS gate).

### §12.7 What this section does not claim

§12.1b's rows are measured; the translation itself is not. The oracle's
coverage is narrow (straight-line `Int64`/`F64`/`Bool`), so a green run says
two bodies agree in that fragment and the candidate compiles linearly. G12.7
reads the Rust side's MIR but does not lower it: a `[pass]` there says the body
is one arithmetic op or one `if`, not that any net describes it. The CoreIR
lowering of that fragment exists in `../unfer/logos` (`rust_front.rs`, 2026-12-15)
for the same shapes, and `coreir` (G12.10) puts the Rust source and that
reference through `logos iso-rust` to compare their normal forms. `rust-cps`
composes that lowering with a CoreIR→CPS lowering and compares the body with
the compiler's own CPS body (`IfExpr.aum`, `LetSum.aum`, `TuplePairCps.aum`,
`BumpMutCps.aum`) after renaming `let`-bound locals. That checks the bounded
fragment's lowering against the compiler, but the loop's `run` stage still
compares a human-written reference module, not the Rust lowering's output, and
no model has been run. Loops,
`u8`/`u32` widths and enums have no net-level check at all, an `if` is named by
the reader and refused by the net layer; G12.9 compares it one layer down, at
the CPS lowering, over the whole module's lowering, and that comparison is
structural — a differently shaped but
equivalent `if` is refused, not judged, and the run takes that gate by itself
when the reference body is one `if` — the
behavioural gate of §12.3 step 5 exists (`behaviour`, `run --inputs`; G12.8)
for `i64`/`Index`/`bool` parameters and an `i64`/`Bool` return, with the output read from stdout
through `printLn`, but no run here has passed `--inputs` with a model. M3's
counted `for` (inclusive, or exclusive with a positive literal end) and bounded
`while` lower in the Rust→CPS path to the compiler's finite-range loop and are
checked by `rust-cps`, `behaviour` and `run` at the CPS lowering (rows 51–68);
a loop body's `if` lowers to the compiler's `if` statement and agrees on the
behavioural inputs (rows 76–81), while `else if` in a loop body is refused; a
variable exclusive end is refused and an `Index` parameter is covered by the
behavioural gate on non-negative inputs; the loop prompt follows the
reference's own signature and loop header and `run --inputs` works for it; the
behavioural gate also takes `Bool` parameters and returns (`true`/`false`
tokens, rows 69–70); the
CoreIR lowering, the net body gate and the MIR
reader still refuse loops (so `run` records the MIR gate as not covered for a
loop reference and reads the Rust side with `rust-cps`), and no model has been
run on a loop, and
every "verified" here compared a human-written reference against a fixture. The model's role stays
what the generic sketch says it is: an untrusted source of candidates whose
only standing is what the gates say about them.
