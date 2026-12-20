# umbrella troubleshooting — the stage decision tree (U29)

This is the operator's first document. It assumes a clean checkout and no
checkout-internal paths: every command below is relative to the tree root, and
every "expected" line is one this binary prints, not a claim about what should
happen.

Two properties decide every branch:

- **Exit status is the contract.** `0` success, `1` an operational refusal or
  failure (the message names the stage), `2` a usage error (nothing was parsed,
  built, mapped or executed). A `2` means no stage ran; do not read it as a
  build failure.
- **`--json` separates reading from running.** With `--json`, stdout carries one
  typed event per line (`error`, `artifact`, `wrappers`, `wrappers_built`,
  `doctor`, `done`) and all human text goes to stderr. Scripts should read the
  events; an `error` event carries the same message `die` printed.

`umbrella doctor` is always the first command. It spawns nothing — not the
front-end, not cargo, not target code — so it answers on exactly the machine
whose toolchain is in doubt:

```sh
cargo run --release -- doctor          # or: ./umbrella doctor
```

Each check prints `ok`, `MISSING` (required, decides exit 1) or `missing`
(optional). The checks are `front-end`, `bridge`, `adapter-runtime`,
`bridge-freshness`, `adapter-freshness`, `abi`, `abi-on-disk`, `cps-worker` and
`cps2cell`. Fix every `MISSING` before running anything else: the stage tree
below never reaches `cargo` with a missing required piece, and a run refuses
earlier with a less specific message.

## The tree

```text
parse ──exit 2──────────────► usage text; no stage ran
  │
preflight ──────────────────► project document / policy / trust pins
  │
cargo ──────────────────────► metadata, selection, build
  │
artifact ───────────────────► ELF platform, sha256, DT_NEEDED, held inode
  │
frontend ───────────────────► staging, Kahn order, CPS bundle
  │
descriptor ─────────────────► adapter descriptors and generated wrappers
  │
load ───────────────────────► RTLD_LOCAL provider admission
  │
auth ───────────────────────► per-call grants (UK-4001)
  │
worker/JIT ─────────────────► compile, execute (optionally supervised)
  │
IO ─────────────────────────► capability-scoped fs/net calls
  │
cleanup ────────────────────► generations drained, workers reaped
```

## Stage table

| Stage | First symptom | Narrow it with | Expected evidence |
|---|---|---|---|
| parse | exit `2`, usage text on stderr | `umbrella --help`; `umbrella --json --bad` | the same usage text, still exit `2`; no `error` event about a stage |
| preflight | `policy: profile=… build=… load=… call=…` then a refusal | `umbrella --project P --deny-build-overrides …` | the scope sentence that follows the policy line names which decision refused |
| cargo | `umbrella: cargo will build package … target … profile …` then a cargo diagnostic | `umbrella --offline --locked …` | `umbrella: built <path> (sha256 …)` |
| artifact | refusal naming ELF facts before any `dlopen` | `file <artifact>` | `umbrella: artifact <path> is ELF64 … — matches this host` |
| frontend | a staging or bundle error naming a module | `--cache-dir <dir>` to see cache hit/miss lines | `front-end cache miss`/`hit` and the CPS artifact |
| descriptor | a wrapper/typecheck error, or `the module needs no adapters` | `--descriptor-document` | `wrappers` / `wrappers_built` events |
| load | `load is not authorized` or a provider identity refusal | `--project` with the `load` grant; `doctor`'s `adapter-runtime` | the `artifact` event with `provider{path,sha256,needed}` |
| auth | `UK-4001: Authorization denied — '<symbol>' is not granted '<resource>'` | `--manifest module.toml` (granted) versus none (denied) | the same call prints `RESULT …` when the grant is present |
| worker/JIT | `JIT-compiled entry failed: …` or a deadline kill | `--supervised --deadline-ms N --worker-memory-mb M` | `RESULT …` (or a `done` event), exit `0` |
| IO | a capability error naming the root, host or policy | `--project` with the narrowed `capabilities` entry | the call completes inside the declared root/policy |
| cleanup | a lingering worker or a second run refusing state | rerun; `doctor` | a clean second run with the same result |

## Captured stage transcripts (2026-12-07)

Each block below is output copied from a run, not retyped prose. The captures
were made with `umbrella/target/debug/umbrella` (`umbrella 0.1.0`, Rust
1.99.0) on Linux `aarch64`, a checkout at `$TREE` and scratch at `$SCRATCH`.
Only those two absolute prefixes are substituted; every other character of the
shown line is what the binary printed. A line consisting of `…` marks setup
output elided from the block. The exit status was read from the process, not
inferred.

```text
stage        exit  command (abridged)
parse          2  umbrella --json --bad
preflight      1  umbrella --project untrusted.json
cargo          1  umbrella --cratedir $SCRATCH/nocdylib M.aum
artifact       1  umbrella --project art.json
frontend       1  umbrella --cratedir $TREE/umbrella/modules/rscrate A.aum B.aum
descriptor     1  umbrella --descriptor-document empty.txt --emit-wrappers out-w
load           1  umbrella --project load.json M.aum
auth           1  umbrella modules/Demo.aum
worker/JIT     1  umbrella --manifest module.toml --entry does_not_exist modules/Demo.aum
IO             1  umbrella --project io2.json
cleanup        1→0  umbrella --supervised --deadline-ms 1 …, then --deadline-ms 5000
```

### parse — exit 2, nothing ran

`--json` still writes the usage error to stderr and emits no `error` event, so
stdout is empty and no stage line can be mistaken for the cause.

```text
$ umbrella --json --bad
umbrella: unknown option `--bad` (unknown strict fields are not ignored)
usage: umbrella [--project <json>] [--manifest <toml>] [--entry <name>]
…
       umbrella --help | --version
[exit 2; stdout empty]
```

### preflight — an unimplemented profile is refused before any stage

```text
$ umbrella --project untrusted.json
umbrella: profile `untrusted-native` is not implemented (U26 supplies its build/native isolation); refusing before any stage
[exit 1]
```

A malformed document is refused at the same stage, with the field named:
`umbrella: project badfield.json: unknown field `modl`` (exit 1).

### cargo — the selection, not the compiler, refused

A crate directory with a library but no `cdylib` target; cargo itself exits 0,
and umbrella refuses the selection before any artifact is read.

```text
$ umbrella --cratedir $SCRATCH/nocdylib M.aum
umbrella: build environment: none of the build-affecting variables are set
umbrella: cargo metadata package `nocdylib` declares no cdylib target; umbrella can only load a shared library
[exit 1]
```

### artifact — identified before it is mapped

A prebuilt provider path that does not hold an ELF image. Build was denied, so
no cargo process ran; the identity read is what refused.

```text
$ umbrella --project art.json
policy: profile=trusted-native build=denied (project does not authorize building native source) load=allowed (project authorizes loading 1 provider(s)) call=denied (no extern call grants are declared)
policy: scope: build/load authorization was exercised above; the call grant is separate, so a denied call does not mean the build or library initializer was contained
umbrella: build not authorized; using prebuilt provider $SCRATCH/fake.so
umbrella: cannot read the identity of $SCRATCH/fake.so: not an ELF image
[exit 1]
```

### frontend — the import graph is refused before the compiler runs

Two modules that import each other. The build and provider map above it did
run, which is why the stage boundary matters when reading the log.

```text
$ umbrella --cratedir $TREE/umbrella/modules/rscrate A.aum B.aum
…
umbrella: the module list has an import cycle (`A` -> `B` -> `A`); no dependency order exists for it, so pass a list without one
[exit 1]
```

### descriptor — a document with no adapter blocks

`--descriptor-document` is a bounded start: nothing is built, mapped or
compiled.

```text
$ umbrella --descriptor-document empty.txt --emit-wrappers out-w
umbrella: empty.txt contains no adapter blocks (`abi scalar`, `abi buffer`, `abi handle` or `abi text`)
[exit 1]
```

### load — build ran, mapping was refused

The project authorizes the build but not loading. The build output and the
cache copy are both named, then the map is refused; this is the ordering the
policy scope sentence describes.

```text
$ umbrella --project load.json M.aum
policy: profile=trusted-native build=allowed (project authorizes building $TREE/umbrella/modules/rscrate) load=denied (project does not authorize loading a provider) call=denied (no extern call grants are declared)
…
umbrella: built ./.umbrella-cache/cb9e19e8d2d0cd27483dcee511aa471f6212a0989d722938b58a1fc13d250a6c/provider/librscrate.so (sha256 3ec6eda06d039286497c21869730f415b4d0de9f48e70734c4db18e36337ec1b, DT_NEEDED: libgcc_s.so.1, libc.so.6)
umbrella: load is not authorized by the project; refusing to map ./.umbrella-cache/providers/3ec6eda06d039286497c21869730f415b4d0de9f48e70734c4db18e36337ec1b.so (any build above already ran)
[exit 1]
```

### auth — a denied call after build and load

`modules/Demo.aum` with no manifest. The denial names the principal (`anon`,
because no manifest supplied the module name) and the adapter symbol.

```text
$ umbrella modules/Demo.aum
…
umbrella: built and loaded 1 adapter wrapper(s) (rs_demo_checksum__adapter) from /tmp/umbrella-adapters-3409959-2-1796650905174286008/libumbrella_adapters_1.so
umbrella: Compilation error: UK-4001: Authorization denied — 'anon' is not granted 'rs_demo_checksum__adapter'
[exit 1]
```

### worker/JIT — the compiled entry name does not exist

```text
$ umbrella --manifest module.toml --entry does_not_exist modules/Demo.aum
…
umbrella: Function 'does_not_exist' not found. Available: [main, compute]
[exit 1]
```

A supervised deadline is the same stage's other refusal:

```text
$ umbrella --supervised --deadline-ms 1 --manifest module.toml modules/Demo.aum
…
umbrella: entry `compute` runs in a supervised worker (deadline 1ms)
umbrella: worker did not reply within 1ms; its group was killed
[exit 1]
```

### IO — capability construction fails before any effect

The entry compiled; the capability set could not be installed because the
document's `state_dir` is an existing regular file. This is the IO stage: the
call grant and the provider were both admitted, and execution never started.

```text
$ umbrella --project io2.json
…
umbrella: entry `compute` compiled, executing
umbrella: cannot construct capabilities: cannot create state dir $SCRATCH/state-file: File exists (os error 17)
[exit 1]
```

### cleanup — the rerun after a killed group

The deadline kill above is also the cleanup evidence: the group was killed and
reaped, and the same command with a normal deadline succeeds. There is no
separate cleanup error message in this build.

```text
$ umbrella --supervised --deadline-ms 5000 --manifest module.toml modules/Demo.aum
RESULT -1781872834555808882
[exit 0]
```

## Stage notes

### parse (exit 2)

Options are exact: `--name` or `--name=value`, no prefix matching. `--` ends
option parsing, so a module named `--x.aum` is reachable. A repeated
single-valued option is an error, not "last wins", and a value is never taken
from a following token that looks like an option (`--entry --expect 7`). None of
these paths spawn anything.

### preflight (policy, project document, trust pins)

`--project <json>` is strict: `schema: 1`, unknown fields refused with the
section named. `untrusted-native` is refused outright at this stage — the
supported profiles are `dev` and `trusted-native`. The policy report is part of
the evidence:

```text
policy: profile=trusted-native build=allowed (…) load=allowed (…) call=denied (…)
policy: scope: …
```

The scope sentence is load-bearing: when build or load ran, a denied call does
**not** mean the build or the library initializer was contained — a `dlopen`
can run `.init_array`. Read the three decisions separately.

`--deny-build-overrides` refuses `RUSTFLAGS`, `RUSTC`, `CARGO_BUILD_TARGET` and
a `.cargo/config{,.toml}` before cargo is spawned. Without it, those inputs are
recorded, not restricted: the log names every applicable config and variable,
but only compiler wrappers are refused.

### cargo

The build line names the package, target and profile the selection resolved
(`cargo metadata --no-deps` plus the JSON stream). Two refusals happen here
without touching a linked artifact:

- `cargo metadata` found no `cdylib`, or more than one;
- the package identity, `Cargo.lock` sha256 or requested feature set disagrees
  with a `trusted` pin.

Both name the conflicting item. `--offline` and `--locked` are the operator's
pins; a lock drift is reported as a lock disagreement, not as a missing crate.

### artifact (before anything maps it)

The selected file is read, not trusted by extension. A Linux host requires an
ELF with this machine, this pointer width, little-endian and a loadable
`EI_OSABI` (System V or GNU). A refusal names the fact that disagreed; a pass
records what was checked:

```text
umbrella: artifact …/libfoo.so is ELF64 little-endian AArch64, ABI System V (e_machine 183) — matches this host
```

The artifact's sha256 and `DT_NEEDED` names are printed next; they are read from
the bytes that will be mapped. The provider is then mapped from a read-only
content-addressed copy (`<cache>/providers/<sha256>.so`) through a descriptor
held on the verified inode, so a rename between identification and `dlopen` is
refused rather than quietly bound.

A foreign-target artifact is expected to fail here, before `dlopen`. That is a
refusal, not a gap: the test `umbrella/tests/cross_target.rs` builds the fixture
workspace for the other Linux triple and requires this exact refusal.

### frontend (stock `austral`, compile-only)

The front-end runs in a private staging directory with `--emit-cps-only
--emit-cps-bundle`; it never receives `--allow-all`. Module imports are ordered
leaf-first (Kahn), and a cycle, a duplicate or a self-import is refused before
the compiler runs. With `--cache-dir` (default `<project dir>/.umbrella-cache`
for `--project`), the run says whether the front-end ran:

```text
umbrella: front-end cache hit (<key>); the compiler did not run
```

A cache entry that fails its own checks is refused, never reused silently.
`--liquid-required` (or a manifest's `[verify] liquid = "required"`) makes the
refinement check a compiler input rather than an advisory.

### descriptor (adapter contract)

The compiler decides which foreign calls need a wrapper and emits the
descriptor text; `umbrella/src/interface.rs` parses it, validates the schema and
ABI versions, and renders the wrapper. A module that needs no adapter says so
(`umbrella: the module needs no adapters`). A descriptor that is malformed,
names an unsupported type (records, references, `Span`, `Unit` in either
position) or disagrees with the pinned `descriptor_sha256` is refused here.

The compiler-side goldens are `test-programs/adapters/*.golden`; drift in the
CPS lowering is caught by `scripts/check-adapter-descriptors`, which the PR job
runs against a freshly built `austral`.

### load (provider admission)

The provider is admitted `RTLD_LOCAL`; nothing becomes globally visible. A
refusal here is one of: the project does not authorize loading, the declared
exports are empty, the on-disk ABI marker disagrees with this binary, or the
held inode no longer matches the path (a replacement). All four name the piece
to rebuild or the grant to add; `doctor`'s `adapter-runtime`, `bridge` and
`abi-on-disk` checks are the same facts without a run.

### auth (the call gate)

Every gated call passes `check_call_permission`. `__`, `au_` and self calls are
free; everything else (`uk_*`, `uz_*`, `rs_*` adapters, other modules) needs a
grant, and a denial is:

```text
UK-4001: Authorization denied — '<symbol>' is not granted '<resource>'
```

A denied call exits `1` **after** build and load have already run. That ordering
is the point of the policy scope sentence above: the denial is not a sandbox
boundary around the native initializer.

### worker and JIT execution

In-process execution is the default. `--supervised` moves execution into
`umbrella_worker`, with `--deadline-ms` and `--worker-memory-mb` bounding it;
one generation per process, killed as a process group. A JIT panic is reported
through the bridge's error channel, not as a sentinel result, and `--expect`
then compares the returned value (a mismatch names both numbers). A deadline
kill is reported as such, not as a wrong result.

### IO (capabilities)

Filesystem roots are opened with `openat` + `O_NOFOLLOW` and per-root rights;
network policy is a CIDR allowlist with deadlines and revocation. An IO refusal
names the root or policy it violated. The grant is orthogonal to the call grant:
a granted `uk_*` call does not imply IO access, and vice versa.

### cleanup

Generations are drained and retired on reload; a supervised worker is reaped
with its process group. A second run that refuses state is a cleanup finding,
not a build finding — rerun `doctor` and the same command; the result should be
identical.

## Supported types, targets and build trust

- **Profiles.** `dev` and `trusted-native` run; `untrusted-native` is refused
  at preflight, so no command here claims isolation the binary does not
  implement. `trusted-native` documents bypass: a provider may use raw
  `std::fs`/sockets, and a build script runs with the caller's authority.
- **Targets.** The loader accepts a Linux ELF of this host's machine, pointer
  width and byte order, with `EI_OSABI` System V or GNU. Both native Linux
  platforms are release targets, but only the host this tree was built on has
  measured them; a foreign artifact is refused before `dlopen`
  ([`ABI_COMPAT.md`](ABI_COMPAT.md)).
- **Adapter types.** Scalars (`Unit`, `Bool`, `I32`, `U32`, `I64`, `U64`,
  `F32`, `F64`), caller-owned buffers with a declared direction, text
  (`&str` in / owned `String` out), owned-value handles with a destructor, and
  the checked `Option`/`Either`/`Result` scalar forms. Records, references,
  `Span` and `Unit` in a parameter or return position are refused by the
  descriptor validator rather than guessed.
- **Build trust.** `--deny-build-overrides` refuses `RUSTFLAGS`, `RUSTC`,
  `CARGO_BUILD_TARGET` and an applicable `.cargo/config{,.toml}` before cargo
  is spawned. Without it those inputs are recorded in the log, not restricted —
  a build script still runs as the invoking user, and no call grant applies to
  it.

## Residual unsafe seams

`unsafe` in the driver is confined to the FFI boundary; there is no unsafe
abstraction over module data. The sites an operator can reason about are
(`scripts/check-umbrella-unsafe` fails if a source file grows `unsafe` without
a row here):

| Area | Sites | Contract they rely on |
|---|---|---|
| Process control (`process.rs`) | `libc::kill(-pid, SIGKILL)`, `waitpid` | the worker was started in its own process group; the pid was not reused while the group was live |
| Trust-store checks (`doctor.rs`) | `libc::geteuid` for the owner comparison on stores, cells and staged cells | `geteuid` has no preconditions, reads no memory and returns the caller's effective uid; the owner uid comes from the directory entry's metadata |
| Worker supervision (`worker.rs`) | `pre_exec` + `setrlimit(RLIMIT_AS)`, `kill(-pid, SIGKILL)` | the limit is set between fork and exec (one async-signal-safe syscall, no allocation) and cannot be raised by the worker; the killed pid is this worker's process-group leader |
| Provider admission (`policy.rs`, `provider.rs`) | `dlopen`, `dlsym` | the path is the verified content-addressed copy, the handle is held, and the name was validated before the call |
| Adapter binding (`adapters.rs`) | `dlopen`/`dlsym`, `transmute` to `extern "C"` fns, generation retire/drain calls | the symbol's descriptor declares its signature and the generation it belongs to; a retired generation is drained before a new table is visible |
| Generated wrappers (`interface.rs` renders these) | the `unsafe extern "C"` blocks and `Box::from_raw` in the emitted Rust | the descriptor fixes scalar classes, buffer direction and length, and the handle destructor; a value is freed exactly once by the registry that minted it |
| Bridge calls (`main.rs`, `umbrella_worker.rs`) | `cranelift_last_error`/`cranelift_free_string`, `safestos_load_auth_manifest` | the pointers are the bridge's own NUL-terminated/free pair and the manifest bytes live for the call |
| Trust-store ownership (`doctor.rs`) | `libc::geteuid` | no preconditions, takes no pointer, and only compares the effective uid with the owner of a path that is already open or statted |

The unsafe blocks in emitted wrapper source are text until the wrapper crate is
compiled; `scripts/check-adapter-descriptors` pins the shape that text is
rendered from. This inventory is code-level, not a proof: no Miri run covers
the `dlopen` path, and a panic across a generated `extern "C"` boundary is
reported through the bridge's error channel rather than proven unreachable.

## Common questions

**`doctor` says `MISSING front-end` but `austral` is in the tree.**
`doctor` resolves the front-end beside the binary, `--austral`, or
`AUSTRAL_BIN`. A relocated prefix finds its own `bin/austral`; a bare checkout
finds `./austral` only after `make all`.

**`abi-on-disk` fails but the run worked in another tree.**
The marker is read from the bridge and adapter-runtime bytes without mapping
them. The message names the version each side declares; rebuild both
(`make bridge` and the adapter-runtime crate) rather than editing a marker.

**A run is green locally and red in CI.**
The PR job runs the same binary against the bridge and `austral` it just built,
with `scripts/test-umbrella --strict`: a required case's explained gap is a
failure, not a skip. Read the case id in the annotation, then reproduce it with
`python3 scripts/test-umbrella --case <ID> --strict`.

**An `e2e` case is not selected.**
`E2E01` is selected either by `--lane e2e` or by `--touched-from <file>` when a
listed path matches its declared `touches` prefixes. A touched run with no
match prints `test-umbrella: touched selection matched no case; nothing to run`
and exits 0, which is "nothing to run", not a pass; `--lane e2e --strict` runs
it unconditionally, and `HAR02` remains the `rust_kv` capability-lane case.

**A required case disappeared after a refactor.**
The PR census (`python3 scripts/test-umbrella --census`) compares the required
inventory per lane with its pinned counts. Restoring the case is the fix; if the
removal is intended, edit `REQUIRED_CASE_CENSUS` and this document's sibling
record (`docs/umbrella/EXECUTION.md`) in the same patch, so the decision is
reviewable.

## Releasing: the fault refusals and the relocatable package

A release decision is `scripts/umbrella-release-gate`, not the PR lane. It runs
the pinned census, `test-umbrella --all --strict --json`, and the package check:

```sh
bash scripts/umbrella-release-gate             # all three
bash scripts/umbrella-release-gate --package   # the package half alone
bash scripts/umbrella-release-gate --selftest  # prove the verifier can fail
```

A required case's explained gap is red here even where `--strict` would accept
an optional one, and the mutation lane must be exactly `MUT01`–`MUT10`. The
`release-gate` CI job is behind the `release_gate` dispatch input and is
unexecuted in this tree, so its first dispatch is the runner measurement; the
lines below are this host's (`aarch64`, 2026-12-08).

### Clean fault refusals

The gate's fault half is the installed driver's *refusals*: a refused request
must exit with its documented status, write nothing to stdout in `--json` mode,
and report a typed `error` event on stdout where the contract says so. Both are
run from the moved prefix, with the checkout's environment variables removed:

| Case | Command (from the copied project) | Required outcome |
|---|---|---|
| usage error | `umbrella --json --no-such-flag` | exit `2`, empty stdout, text on stderr — nothing was parsed, built or mapped |
| missing entry | `umbrella --json --manifest module.toml --cratedir rscrate --entry no_such_entry Demo.aum` | exit `1`, an `{"event":"error",…}` line on stdout |

The third fault check is the absence of a leak: the run's private `TMPDIR`
must hold no `umbrella-*` scratch entry afterwards. A refusal that exits 0, a
usage error that prints to stdout, or a leftover scratch directory is red.

### The relocatable package

The package check installs a real prefix with `scripts/install-umbrella`, moves
that directory, and runs only the moved copy, with `AUSTRAL_BIN`,
`UMBRELLA_ADAPTER_RT_RLIB`, `LD_LIBRARY_PATH` and `LD_PRELOAD` removed, so a
pass cannot come from the checkout:

1. `doctor` exits 0 with `ok: true` and names no path from the old location;
2. the `Demo` module runs from a project copied outside the checkout, with its
   own `rscrate` provider beside it (`--cratedir rscrate`), and reports `done`
   with result `-1781872834555808882`;
3. the two refusals above hold, and the private `TMPDIR` is clean.

`--package` needs a built driver, front-end, bridge and `avm-adapter-rt` rlib;
missing pieces are a red `package: not measured` line naming the build, never a
skip. `--census-file`/`--run-file` replay a saved run and report the package as
**not covered**, because it measures the filesystem: replay mode can verify the
census and transcript, not the package.

**Limit.** The fault half is those two refusal paths, not the injected-crash
fixtures the `robustness` lane already runs, and the prefix still carries no
`avm-manifest` signature or `.avm` cell (U25/U26).
