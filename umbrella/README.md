# umbrella

Umbrella is australVM's Rust-interop and capability-runtime orchestrator.
All planning for Valen-inspired Rust interop, versioned adapters, capability
enforcement, and production hardening is consolidated in
[`../PLAN_umbrella_production.md`](../PLAN_umbrella_production.md), alongside the
[source review](../docs/UMBRELLA_PRODUCTION_REVIEW.md),
[acceptance matrix](../docs/umbrella/TEST_MATRIX.md), and
[execution record](../docs/umbrella/EXECUTION.md). When a run fails, start with
the [stage-by-stage troubleshooting guide](../docs/umbrella/TROUBLESHOOTING.md):
`umbrella doctor` first, then the stage the message names. Version, reload,
revocation, rollback and effect-uncertain decisions are in the
[ABI compatibility runbook](../docs/umbrella/ABI_COMPAT.md).

> **Paused work:** Bend-language integration
> ([`../PLAN_umbrella_bend.md`](../PLAN_umbrella_bend.md)) is paused and out of
> scope for current Umbrella development.

Historically derived from [`../PLAN_valen.md`](../PLAN_valen.md) (`P3`,
integrated out of its submodule form on 2026-10-18), `umbrella` treats
australVM as (a) a library (`austral_cranelift_bridge`) and (b) a compile-only
front-end subprocess (`austral --use-cps-jit --emit-cps-only --emit-cps-bundle`),
while owning Cargo builds, generated Rust adapters, explicit `RTLD_LOCAL`
provider admission, and host capability injection.

## Current pipeline (2026-11-27, U00–U22)

1. **Strict project preflight (`project.rs`, `policy.rs`):** `--project <json>`
   (`schema: 1`, `deny_unknown_fields`) separates build, load, and call
   authorizations, refuses `untrusted-native` (pending U26), and validates
   capability roots and network policies before spawning any tool.
2. **Exact Cargo artifact build (`cargo.rs`, `trust.rs`):** `cargo metadata --no-deps`
   and `--message-format=json` select the exact `(package_id, target)` cdylib;
   `trusted` pins check `Cargo.lock` sha256 and requested features before Cargo
   runs, and `library_sha256` + `nm` exports before `dlopen`.
3. **Compile-only CPS bundle (`frontend.rs`, `staging.rs`, `cache.rs`):**
   Reads module imports, detects cycles/duplicates, derives leaf-first Kahn
   build order, runs `austral` with `--emit-cps-only --emit-cps-bundle` in a
   private staging directory (no `--allow-all`, no `CPS_JIT_ADVISORY`), and
   verifies `trusted.signatures` and `descriptor_sha256`. A content-addressed
   `--cache-dir` (defaulting to `<project dir>/.umbrella-cache` for `--project`)
   caches front-end, provider, and adapter artifacts.
4. **Explicit provider & adapter linkage (`provider.rs`, `interface.rs`, `adapters.rs`):**
   Admits the provider `RTLD_LOCAL` (`ProviderSet::load`), renders/compiles
   checked wrappers (`abi scalar 1`, `abi buffer 1/2`, `abi handle 1`,
   `Option`/`Either`/`Result` `__checked` + `__free`, and `abi text 1` via
   `--descriptor-document`), links the provider by absolute `DT_NEEDED`, and
   drains/retires older generations on reload.
5. **Instance-scoped JIT & capabilities (`main.rs`):** Binds an immutable
   `InstanceContext` + caller scope, injects rooted `openat`/`O_NOFOLLOW`
   filesystem grants and `NetPolicy` (`rustls`) network grants, compiles the
   CPS bundle with `compile_entry_i64`, and executes the entry.

## Run

```sh
# Granted path: Result should be RESULT -1781872834555808882
cargo run --release -- \
    --manifest module.toml \
    modules/Demo.aum

# Denied target-call path: exits 1; stderr names UK-4001
cargo run --release -- modules/Demo.aum

# Diagnose the pieces a run needs: front-end, bridge, adapter runtime, ABI
# versions. Nothing is spawned; a missing required piece exits 1.
cargo run --release -- doctor
```

Key flags: `--project <json>` (strict deployment document, mutually exclusive
with `--manifest`), `--manifest <toml>`, `--entry <name>` (default `compute`),
`--austral <bin>` (defaults to `../austral` or `AUSTRAL_BIN`), `--cratedir <dir>`
(default `modules/rscrate`), `--cargo-package <name>`, `--target-dir <dir>`,
`--profile dev|release`, `--features <list>` (repeatable), `--locked`,
`--offline`, `--deny-build-overrides`, `--liquid-required`, `--cache-dir <dir>`, `--emit-trust-record <json>`,
`--descriptor-document <file>` (`--emit-wrappers <dir>` | `--build-wrappers <dir> --provider <lib>`),
`--expect <i64>`, `--json`.

`umbrella doctor` is a subcommand, accepted only as the last argument (so
`doctor.aum`, `./doctor` and `mods/doctor` remain module paths); `--austral`,
`AUSTRAL_BIN` and `--json` apply to it. It reports the installed ABI/schema
versions, not just paths, and never runs the front-end, cargo or target code.
It also resolves the bridge at `<prefix>/lib/` first and reports
`bridge-freshness`/`adapter-freshness`: an on-disk artifact older than the
sources beside it fails (naming the newer source and the rebuild), while an
installed prefix, which has no sources, says freshness is not comparable.
`abi-on-disk` reads the `au_scalar_abi_v<n>` marker out of the bridge and the
adapter-runtime rlib without mapping either: a different version, or an
artifact that predates the marker, exits 1 naming the rebuild, and a file that
is neither ELF nor an archive is reported as not comparable. It also reports the
two helpers a run may spawn — `cps-worker` (`plan_lfi.md` L7's exec child) and
`cps2cell` (the CPS converter) — resolved beside the front-end, in the bridge's
release directory, on `PATH`, or through `AVM_CPS2CELL`, by presence only: it
never runs either, because the worker executes target code and `cps2cell`
builds a cell.

A run checks the same marker before it uses an artifact, not just in `doctor`:
the adapter-runtime rlib is checked before `rustc` links it, and the bridge the
loader will find is checked before the `austral` child is spawned. A version
that disagrees with this binary's is refused there and names the rebuild. An
artifact that predates the marker names no version to disagree with, so the run
proceeds and `doctor` remains the check that fails it.

A run prints the selected provider's identity — `sha256` and `DT_NEEDED` — and
carries it in the `artifact` JSON event as `provider{path,sha256,needed}`. It
maps that identity from a read-only, content-addressed copy (`<sha256>.so` under
`<cache>/providers/`, or private staging without a cache) rather than the build
path, and maps it through a descriptor held open on the bytes it verified, so a
rename over the copy between identification and loading cannot change the image.
The generated adapters record the copy's path in `DT_NEEDED`; the path's device
and inode are checked against the held image before the adapter is built and
after it is mapped, so a replacement is refused rather than quietly bound.
`scripts/install-umbrella --prefix DIR` stages a relocatable prefix
(`bin/umbrella`, `bin/austral`, `lib/libaustral_cranelift_bridge.so`,
`lib/libavm_adapter_rt.rlib`); the driver finds its front-end beside itself, so
the prefix keeps working after it is moved.

## Known remaining limits (see `../PLAN_umbrella_production.md` §3 & §6)

- **Adapter link bloat (`U10b` / UR15):** Generated adapter crates currently
  link `austral_cranelift_bridge` (~585 MB per generation) until
  `avm-adapter-rt` is extracted.
- **In-process execution (`U23` / UR20):** No supervised worker process or hard
  native execution deadline yet; legacy global manifest/symbol registry state
  remains in-process.
- **Unfinished driver & supervision wiring (`U06b`, `U15`):** `cargo_build`
  and `adapters::build_at` still buffer their child's output instead of
  streaming it, so a long build reports nothing until it finishes.
- **Capability isolation (`U26`):** `untrusted-native` remains refused until
  U26 escape controls pass.

Implemented and covered since (kept out of the list above so it cannot be
re-read as a gap): UR17's `run_entry_checked` clears the bridge error slot
before `execute_function` and refuses `JIT_PANIC`, so a JIT panic is an error
and a genuine `i64::MIN` result is still a result; `TextAdapter` descriptors
are parsed and wired into the run path (`DescriptorDocument::adapters`); and a
runtime call-grant denial exits `1` (operational failure), leaving `2` for
usage errors. `../examples/modules/rust_kv/run_demo.sh` implements the
capability workflow and exits `2` when a required tool cannot run, which
`HAR02` reports as an explained gap.
