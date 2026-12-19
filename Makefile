BIN := austral
SRC := lib/*.ml lib/*.mli lib/*.mll lib/*.mly lib/dune bin/dune bin/*.ml lib/BuiltInModules.ml
PREFIX ?= /usr/local

# Cranelift bridge location: relative to repo root.
#
# Deliberately NOT named `BRIDGE_DIR`: that name belongs to the `test` staging
# directory below (`$(HOME)/.local/lib`), and sharing one name for two
# directories is what silently broke this target — `AUSTRAL_BRIDGE_DIR`
# expanded to `<repo>//$(HOME)/.local/lib` and ld could not find
# `-laustral_cranelift_bridge`. Two directories, two names.
BRIDGE_CARGO_DIR = safestos/cranelift/target/release

.PHONY: all
all: $(BIN)

# ── Bridge freshness gate (A15) ─────────────────────────────────────────────
# The OCaml side LINKS the release artifact (lib/dune: -laustral_cranelift_bridge),
# so staleness is not a performance detail: a stale lib silently misses the
# symbols added since the last `make bridge` — the failure mode AGENTS.md
# names as "may miss uk_* symbols". This gate runs before anything that links
# it and turns that silence into an actionable error.
#
# Sources checked: the bridge crate itself (src/*.rs, Cargo.toml, Cargo.lock).
# The statically linked unfer_ffi is deliberately out of scope — ../unfer's
# tree moves on independently, and "rebuild after pulling a new unfer commit"
# stays the documented `make bridge` step (see the comment above that target).
BRIDGE_RUST_SRC := $(wildcard safestos/cranelift/src/*.rs safestos/cranelift/src/*/*.rs) \
	safestos/cranelift/Cargo.toml safestos/cranelift/Cargo.lock

.PHONY: check-bridge-fresh
check-bridge-fresh:
	@test -f "$(BRIDGE_SRC)" || { \
	  echo "error: $(BRIDGE_SRC) does not exist." >&2; \
	  echo "       The OCaml side links it; build it first: make bridge" >&2; \
	  exit 1; \
	}
	@stale=$$(find $(BRIDGE_RUST_SRC) -newer "$(BRIDGE_SRC)" 2>/dev/null | head -n 1); \
	if [ -n "$$stale" ]; then \
	  echo "error: stale bridge — $$stale is newer than $(BRIDGE_SRC)." >&2; \
	  echo "       Linking it would silently miss symbols (the uk_* drift AGENTS.md names)." >&2; \
	  echo "       Rebuild it: make bridge" >&2; \
	  exit 1; \
	fi

# The root `.so` is a *deploy* of the release artifact, and the gate loads it.
# A `make bridge` in another shell can rebuild the artifact while this copy
# still holds the previous build; `verify-invariants` then fails W5 with three
# digests and a bare `cp`, which reads like drifted code rather than a deploy
# that has not happened. Comparing the two bytes here (where the deploy belongs,
# not comparing mtimes, which a checkout or a no-op cargo rebuild falsifies)
# names the situation and its fix: `make stage-bridge`, not a rebuild. Measured
# 2026-12-08: a gate run held the root copy at `07915fdb…` while a concurrent
# `make bridge` left `88084cf0…` in `target/release`, and W5's message said
# nothing about the deploy.
#
# A separate target, not part of `check-bridge-fresh`: the bridge recipe reaches
# `check-bridge-fresh` through `stage-bridge`, and there a difference is the
# normal state between the rebuild and the deploy. This check belongs to the
# path that *links* the copy — `$(BIN)` — so `make bridge` can always recover.
.PHONY: check-bridge-copy
check-bridge-copy:
	@if [ -f ./libaustral_cranelift_bridge.so ] \
	    && ! cmp -s "$(BRIDGE_SRC)" ./libaustral_cranelift_bridge.so; then \
	  echo "error: the loaded bridge copy is a different build from $(BRIDGE_SRC)." >&2; \
	  echo "       A concurrent bridge rebuild produced a new artifact while this copy kept the old one," >&2; \
	  echo "       so the gate and every compiler in this tree would load a build that is not in target/release." >&2; \
	  echo "       Restage it from the artifact (no rebuild needed): make stage-bridge" >&2; \
	  exit 1; \
	fi

lib/BuiltInModules.ml: lib/builtin/*.aui lib/builtin/*.aum lib/prelude.h lib/prelude.c
	python3 concat_builtins.py

# dune is not installed on the host: it comes from the flake's `ocaml`
# devShell (`devShells.default` carries why3/alt-ergo and cannot be built on an
# aarch64 host — see AGENTS.md). Running `make` outside that shell used to fail
# with a bare `dune: command not found` *after* `make bridge` had spent five
# minutes in cargo, so the check runs first and names the command to use.
.PHONY: check-dune
check-dune:
	@command -v dune >/dev/null 2>&1 || { \
	  echo "error: dune is not on PATH." >&2; \
	  echo "       dune is provided by the flake's ocaml shell, not by this host:" >&2; \
	  echo "       nix develop \"git+file://\$$PWD#ocaml\" -c make $(MAKECMDGOALS)" >&2; \
	  exit 1; \
	}

# Order-only: the freshness gate must RUN whenever the binary is considered,
# but a phony check must never make the binary rebuild by itself.
$(BIN): $(SRC) | check-bridge-fresh check-bridge-copy check-dune
	dune build lib/ bin/
# Rename, not an in-place `cp`: `./austral` is the binary concurrent gate runs
# execute, and copying onto a running executable fails with ETXTBSY (measured
# 2026-12-08 against a `verify-invariants` in another shell).
	cp -f _build/default/bin/austral.exe $(BIN).tmp && mv -f $(BIN).tmp $(BIN)

# ── Bridge rebuild ──────────────────────────────────────────────────
# Builds the Rust cranelift bridge, redeploys the .so, and rebuilds the
# OCaml binary. Run after touching safestos/cranelift/src/*.rs or after
# pulling a new unfer commit (the bridge statically links unfer_ffi).
#
# `--offline` because a plain build first refreshes the crates.io index, and
# on this host that fetch never completes: the build prints nothing for tens
# of minutes (it looks like linking, since output is buffered) and eventually
# dies, while the same build offline finishes in ~7 min. Every dependency is
# either in the cargo cache or a path dep into ../unfer, so the network is not
# needed; if a *new* crate is ever added, run `make bridge CARGO_FLAGS=` once.
CARGO_FLAGS ?= --offline
# rustc parallelism is this tree's peak-memory step, and it is what the global
# measured 2026-12-09 on a 30 GiB host (re-measured 2026-12-12: this host
# reports MemTotal 15636936 kB, about 14.9 GiB, so the 12/18 GiB defaults
# below do not fit it — see AGENTS.md), four global
# OOMs in one hour each ended with `Out of memory: Killed process … (rustc)
# anon-rss:3568924kB` while `cargo build --release` runs were in flight (and one
# took the coding session with it). Cargo spawns one job per core (12 here) and
# the release profile's `lto = true` adds a single large link process on top.
# `-j` changes scheduling only, never the emitted bytes, so the W5 object digest
# and the certificate pins are untouched; the default is capped at 4 jobs and a
# bigger host raises it:
#   make bridge CARGO_JOBS=8
# What the cap is worth, measured 2026-12-10 on this same 30 GiB host
# (see the 14.9 GiB re-measurement above)
# (`docs/data/build/2026-12-10-cargo-jobs-memory.tsv`): a cold `-j 4` build peaks
# at 15.2 GiB and finishes in 12m48s; `-j 12` reaches the 20 GiB cap it was given
# and is OOM-killed inside that cgroup, so it cannot finish here at all. The
# largest single `rustc` is about the same in both (3.8 vs 3.1 GiB) — it is the
# sum that scales, which is why the aggregate needs the cap and a per-process
# limit would not have stopped the kills above. 4 is that measurement's result,
# not a guess.
CARGO_JOBS ?= $(shell n=$$(nproc 2>/dev/null || echo 2); echo $$(( n > 4 ? 4 : n )))
# The cap above bounds *one* build. Two of them at once still took this host
# down: 2026-12-10 11:33, a `-j 4` bridge build beside a concurrent link and
# the gate's Lean runs, kernel `constraint=CONSTRAINT_NONE … task=rustc
# anon-rss:2891316kB` — a *global* OOM, which killed the build with nothing
# local to attribute it to (an earlier one at 11:24 killed an `ld`). So a
# bridge build is also (a) serialized on its own lock, because two sessions
# share this checkout, and (b) run through `scripts/mem-guard`, which waits for
# headroom and confines the build to a `MemoryMax` scope so a kill lands there.
# The cap is above the measured cold peak (15.16 GiB at `-j 4`,
# `docs/data/build/2026-12-10-cargo-jobs-memory.tsv`) and below what the host
# has once the desktop and a Lean run are resident. On a 14.9 GiB host none
# of that fits: use `make bridge BRIDGE_MIN_AVAIL_GIB=4 BRIDGE_MEM_MAX_GIB=10
# CARGO_JOBS=1` (measured 2026-12-12, about 22 minutes, green).
BRIDGE_LOCK := .bridge.lock
BRIDGE_MEM_MAX_GIB ?= 18
BRIDGE_MIN_AVAIL_GIB ?= 12
.PHONY: bridge
bridge: lib/BuiltInModules.ml | check-dune
	@flock --timeout 3600 $(BRIDGE_LOCK) $(MAKE) --no-print-directory bridge-build

.PHONY: bridge-build
bridge-build:
	@scripts/mem-guard $(BRIDGE_MIN_AVAIL_GIB) $(BRIDGE_MEM_MAX_GIB) -- \
	  cargo build --release -j $(CARGO_JOBS) $(CARGO_FLAGS) --manifest-path safestos/cranelift/Cargo.toml
# `check-bridge-fresh` compares mtimes, but cargo compares fingerprints: after a
# no-op rebuild it leaves the `.so` older than a source whose bytes it has
# already seen, and the gate then refuses a link that is in fact current. The
# touch records what actually happened — a bridge build ran against these
# sources — instead of asking the `.so` to lie about its age.
	@touch $(BRIDGE_SRC)
	AUSTRAL_BRIDGE_DIR=$(CURDIR)/$(BRIDGE_CARGO_DIR) dune build lib/ bin/
	cp -f _build/default/bin/austral.exe $(BIN).tmp && mv -f $(BIN).tmp $(BIN)
	@$(MAKE) --no-print-directory stage-bridge
	@echo "--- Bridge rebuilt: $(CURDIR)/$(BRIDGE_CARGO_DIR)/libaustral_cranelift_bridge.so"

# Deploy both derived copies of the release artifact.
#
# Two things read a *copy*, not the cargo output: `scripts/verify-invariants`
# W5 compares the repository-root `.so` (the one the gate loads) with the release
# artifact, and `test-locked` stages the artifact in $(BRIDGE_DIR) for the test
# binaries. Both used to be deployed inside recipes that run *after* the drift
# controls, but the controls run a full gate over the tree as an order-only
# prerequisite — so any release rebuild left them looking at a stale root copy
# and failing on a tree that was in fact current. Deploying here, from `bridge`
# and from the controls' own prerequisites, makes "rebuilt" and "staged" the same
# event instead of two the caller has to remember to order.
#
# Stage the two copies atomically (a temporary beside each destination, then a
# rename). `cp -f` truncates the destination in place, and a compiler running
# from another shell has the root copy dlopen-mapped: truncating it under a live
# mapping is a SIGBUS on the next page fault past the new end of file. Measured
# 2026-12-07 — a concurrent `make bridge` rewrote `./libaustral_cranelift_bridge.so`
# at 21:23:57 while a gate run had it loaded, and the LFI L8 fuel-module compile
# died with `Bus error (core dumped)`; truncating a mapped copy reproduces the
# signal (exit 135) in isolation. A rename swaps the inode instead, so an
# already-running process keeps reading the old, intact file.
# No `| check-bridge-fresh` here: staging never links the bridge, and the third
# check in that gate fires exactly when the root copy is a different build from
# the release artifact — the situation this target exists to fix. A dependency on
# it made the gate refuse its own remedy, and `bridge` calls this target after a
# rebuild, so every incremental `make bridge` in a tree that already had a root
# `.so` failed at the last step.
.PHONY: stage-bridge
stage-bridge:
	@mkdir -p $(BRIDGE_DIR)
	@cp -f $(BRIDGE_SRC) ./libaustral_cranelift_bridge.so.tmp
	@mv -f ./libaustral_cranelift_bridge.so.tmp ./libaustral_cranelift_bridge.so
	@cp -f $(BRIDGE_SRC) $(BRIDGE_DIR)/libaustral_cranelift_bridge.so.tmp
	@mv -f $(BRIDGE_DIR)/libaustral_cranelift_bridge.so.tmp $(BRIDGE_DIR)/libaustral_cranelift_bridge.so
# L7: a hosted module with `[limits] isolate = "process"` looks for its worker
# beside the running binary first (`isolation::worker_path`), then in the
# bridge's release directory. Staging `cps_worker` next to `./austral` is what
# makes a deployment that copies the tree's binaries and the `.so` run a hosted
# module without also carrying the cargo layout. `modhost` is staged for the
# host half of the same layout (it is what loads a module dir). A tree that has
# not built the bins yet keeps working through the release-dir probe, so a
# missing bin is skipped here rather than failing the `.so` copy. Both bins are
# staged by the same temp+rename as the `.so`: `cps_worker` can be running while
# `make stage-bridge` replaces it, and a `cp` straight onto it would truncate the
# file under that process.
	@for bin in cps_worker modhost; do \
	  if [ -x $(BRIDGE_CARGO_DIR)/$$bin ]; then \
	    cp -f $(BRIDGE_CARGO_DIR)/$$bin ./$$bin.tmp && mv -f ./$$bin.tmp ./$$bin; \
	  fi; \
	done

# X4(b): one entry point that works out how to load the bridge, instead of every
# caller having to know.
#
# Two situations, and they need opposite answers:
#
#   * the bridge was built by the *nix* toolchain -> its dependencies resolve from
#     the store, so LD_LIBRARY_PATH is enough;
#   * the bridge was built by *host rustup* against a newer glibc than the nix
#     dev-shell provides -> the dev-shell loader refuses it, and the test binary
#     has to be launched by the host loader instead.
#
# Detecting which one you have is the whole point. Getting it wrong produces
# `error while loading shared libraries: libaustral_cranelift_bridge.so`, which
# reads like a missing build rather than a loader mismatch.
BRIDGE_SRC = safestos/cranelift/target/release/libaustral_cranelift_bridge.so
BRIDGE_DIR = $(HOME)/.local/lib
HOST_LOADER = /lib64/ld-linux-x86-64.so.2

# The whole-gate drift controls. Each one builds a scratch copy, drifts exactly
# one claim in it, runs `scripts/verify-invariants` against that copy and
# requires the gate to refuse the drift — so each control costs one full gate
# run (~4.5 min here), and this is the long half of `make test-all`/`make
# test-drift` (never of `make test`, which is the suite alone). They are here as
# a target of their own so they can be run alone (`make drift-controls`) without
# rebuilding the compiler, and so their cost is visible rather than hidden
# inside the test target. `scripts/w3-drift-controls all` covers the checks the
# census classified `copy`; the `*-drift-control` scripts cover the rest.
#
# Both halves run `DRIFT_JOBS` gate runs at a time (default: one per core).
# Concurrency is sound because the controls are independent: each writes only
# its own scratch copy, takes its own `TMPDIR` for the gate's `mktemp -d` roots,
# and reads the repository without writing it. The exceptions are
# `w5-resample-drift-control`, which moves the root bridge copy aside for a
# second to exercise the W5 re-sample (a parallel gate would read that as a
# missing bridge), and `obj-drift-control` and `subst-obligation-drift-control`,
# which edit the tree and rebuild, so those three stay last and serial. Measured 2026-11-18 on a two-core host, everything
# holding either way: the then-14 `w3-drift-controls` cases take 62m43s at -j 1
# and 44m9s at -j 2 (`mm0-toolchain-gap` joined as the 15th afterwards; 15/15 in
# 18m49s at -j 12 on 2026-11-20), the read-only controls 22m44s serial and
# 17m22s at -P 2 (that figure measured with five of them; the two L11 controls
# joined the list later) —
# 1h25m27s against 1h01m31s for the two halves, 23m56s (28%) off. Each core is
# worth ~1.4x, not 2x, because a gate run is itself mostly serial. The first half
# writes a row per run to `docs/data/w3/drift-timings.tsv` when
# `W3_DRIFT_RECORD` names it, so those numbers are quoted rather than retyped.
DRIFT_JOBS ?= $(shell nproc 2>/dev/null || echo 1)
READ_ONLY_CONTROLS = scripts/w3-emitter-drift-control \
                     scripts/w5-arch-gap-control \
                     scripts/w93-composition-drift-control \
                     scripts/w93-closure-drift-control \
                     scripts/w93-certification-drift-control \
                     scripts/w3-approval-state-drift-control \
                     scripts/l11a-ordering-drift-control \
                     scripts/l11b-conversion-drift-control \
                     scripts/tree-law-drift-control \
                     scripts/egison-gen-drift-control \
                     scripts/egison-conformance-drift-control \
                     scripts/mathed-replay-drift-control

# ── Emitter byte-identity gate (docs/lean4mm0.md §13.39) ─────────────────────
# Every rewrite since §13.30 is justified by "the artifacts do not move", and
# each was proved once, by hand, with `cmp`. This gate is that proof as a check:
# FockPair in its three modes, sizes and sha256 against
# `scripts/lean-typing-proof.golden.tsv`. It needs the corpus, and `mm0/exports/`
# is gitignored, so a corpus-less checkout gets an explained gap and exit 0 —
# never a silent pass. Re-record deliberately after an intended byte change:
# `make check-typing-proof RECORD=1`.
.PHONY: check-typing-proof
check-typing-proof:
	@python3 scripts/check-lean-typing-proof $(if $(RECORD),--record,)

# ── The plan's check census ─────────────────────────────────────────────────
# `scripts/check-census` counts the gate's `check` statements against the
# evidence the plan records for them. It reads the plan's prose, so it is not a
# prerequisite of anything here: run it after adding a check to
# `scripts/verify-invariants`, or after editing the census paragraph.
.PHONY: check-census
check-census:
	@bash scripts/check-census

# ── The avm-pkg job's annotation paths, without CI ──────────────────────────
# That job reports through annotations because a failed step's log needs admin
# rights: the per-binary test census (`scripts/avm-test-census`) and the
# hot-store smoke's error/warning split (`scripts/avm-hot-bench-report`). Both
# scripts carry a `selftest` that diffs its output against a checked-in golden
# file (`scripts/*.golden`), and the job runs each one before the step that
# depends on it; this target is the same two commands on a host where the runner
# is not available. The third is `scripts/nightly-record selftest`: it extracts
# the nightly notice awk from the workflow and feeds it through the row reader,
# so the emitter and the parser cannot drift apart silently. Plain bash except
# that last one, which needs python3 (the devshell carries it).
.PHONY: annotation-selftests
annotation-selftests:
	@bash scripts/avm-test-census selftest
	@bash scripts/avm-hot-bench-report selftest
	@python3 scripts/nightly-record selftest

# ── Lint: the CI `clippy (deny warnings)` step, locally ──────────────────────
# Two reasons this enters the shell itself instead of trusting the caller's
# PATH. clippy is not implied by `cargo`, so a shell without it resolves
# `clippy-driver` from the host profile — measured 2026-11-26 as 1.99.0 against
# the devshell's rustc 1.99.1, which fails with `E0514: found crate … compiled by
# an incompatible version of rustc` before it lints a single line. And both
# `clippy` and `rustfmt` are shell inputs now (flake.nix), so `nix develop` is
# what makes the pair match this checkout. Claims nothing about the tree: it
# checks the crate CI checks, with CI's flags.
.PHONY: lint
lint:
	@nix develop "git+file://$(CURDIR)#ocaml" -c bash -c '\
	  set -o pipefail; set -e; \
	  cargo clippy -j $(CARGO_JOBS) --manifest-path safestos/cranelift/Cargo.toml --all-targets -- -D warnings; \
	  cargo fmt --manifest-path safestos/cranelift/Cargo.toml -- --check; \
	  echo "--- lint clean: clippy -D warnings and fmt --check (safestos/cranelift)"'

# The sweep in two halves, which is also how the nightly runs it: the parallel
# half (the read-only controls, then the w3 cases) and the serial half (the
# three controls that move the root bridge copy aside or edit the tree and
# rebuild). The split is a measurement, not a preference: a red anywhere in the
# parallel half used to end this recipe before the serial controls started, and
# both 2026-12 runs did exactly that — `48845272438` at 18194 s on
# `w5-arch-gap-control`, `48945714629` at 13373 s on
# `egison-conformance-drift-control` — so neither serial control has ever run in
# CI. As separate jobs each half gets its own step bound and neither can starve
# the other; `drift-controls` still runs both, in order, for a local sweep.
#
# Inside the parallel half the read-only controls run *first*, and neither half
# of it aborts the other. Both were bought by run 49000688847 (2026-12-12): the
# w3 sweep died red on `pinned-export-gap`, make stopped at the recipe line, and
# 12 read-only controls — `w5-arch-gap-control` among them, the very control the
# previous night had died on — never ran at all. Each half's status is kept and
# both are reported at the end, so a red in one still leaves the other's
# transcripts in the step log.
.PHONY: drift-parallel
drift-parallel: | check-bridge-fresh stage-bridge
	@echo "--- drift controls: the parallel half, one full gate run each, $(DRIFT_JOBS) at a time"
	@ro_rc=0; w3_rc=0; \
	  printf '%s\n' $(READ_ONLY_CONTROLS) \
	  | xargs -P $(DRIFT_JOBS) -I{} bash -c ' \
	      echo "--- {}"; \
	      log="$$(mktemp)"; \
	      bash {} 2>&1 | tee "$$log"; rc=$${PIPESTATUS[0]}; \
	      if [ "$$rc" -eq 0 ]; then \
	        echo "[pass] {}"; \
	      elif [ "$$rc" -eq 2 ] && grep -qF ": [gap] " "$$log"; then \
	        echo "[gap] {}: not exercised in this shell (the control said why above)"; \
	      else \
	        echo "[FAIL] {} exited $$rc" >&2; rm -f "$$log"; exit 1; \
	      fi; \
	      rm -f "$$log"' || ro_rc=$$?; \
	  echo "--- scripts/w3-drift-controls -j $(DRIFT_JOBS) all (after the read-only controls)"; \
	  bash scripts/w3-drift-controls -j $(DRIFT_JOBS) all || w3_rc=$$?; \
	  if [ "$$ro_rc" -ne 0 ] || [ "$$w3_rc" -ne 0 ]; then \
	    echo "--- drift controls: read-only half exit $$ro_rc, w3 cases exit $$w3_rc" >&2; \
	    exit 1; \
	  fi
# Each read-only control reports through the wrapper above so the parallel half
# names its verdicts: without it a failure here was only xargs' `Error 123`, which
# is how run 48845272438's annotation ended without saying which control refused.
# A control that exits 2 *and* says `[gap]` itself is "not exercised in this
# shell" (no interpreter, no bridge, a host that cannot derive a digest) and is
# reported as a gap, the same verdict `w3-drift-controls` gives its own cases
# and `drift-controls` already maps for `obj-drift-control`. Exit 2 without that
# `[gap]` line — the `fail …; exit 2` setup paths — and every other non-zero
# code stay red, so a broken control cannot pass as an explained gap.
# The control's output is streamed, not buffered: a step timeout kills this
# shell, and swallowed output would leave the killed run with no transcript of
# the control it died in. `tee` keeps a copy only for the verdict grep.

# The three tree-moving controls share the parallel half's baseline guard: one
# unperturbed `scripts/gate-baseline` run first, so a red tree stops them with a
# single named verdict instead of three failures inherited from the same checks.
.PHONY: drift-serial
drift-serial: | check-bridge-fresh stage-bridge
	@if [ "$${W3_DRIFT_BASELINE:-1}" != 0 ]; then \
	  echo "--- baseline: one unperturbed gate before the tree-moving controls"; \
	  scripts/gate-baseline || exit $$?; \
	fi
	@echo "--- scripts/w5-resample-drift-control (holds the root bridge copy aside: serial)"
	@bash scripts/w5-resample-drift-control
	@echo "--- scripts/obj-drift-control (edits the tree, rebuilds: serial)"
	@obj_log="$$(mktemp)"; \
	  AVM_TREE_LOCK_HELD=1 OBJ_DRIFT_GATE_LOG="$$obj_log" bash scripts/obj-drift-control; rc=$$?; \
	  if [ "$$rc" -eq 2 ]; then \
	    echo "obj-drift-control: [gap] not exercised on this host (see above)"; \
	    rc=0; \
	  else \
	    bash scripts/obj-drift-control --check-gate-log "$$obj_log" || rc=1; \
	    grep -vF "[pass] W3: every §W3 emitter cell names a real command" "$$obj_log" \
	      > "$$obj_log.stripped"; \
	    if bash scripts/obj-drift-control --check-gate-log "$$obj_log.stripped" >/dev/null 2>&1; then \
	      echo "obj-drift-control: FAIL its green assertions held on a log with the line removed" >&2; \
	      rc=1; \
	    fi; \
	  fi; \
	  rm -f "$$obj_log" "$$obj_log.stripped"; exit "$$rc"
	@echo "--- scripts/subst-obligation-drift-control (edits the tree, rebuilds: serial)"
	@bash scripts/subst-obligation-drift-control

# Both halves, the order `make test-drift` has always used. A recipe that only
# recursed would lose the prerequisite check on the sub-makes' behalf, so the
# guard stays here too.
.PHONY: drift-controls
# The parallel half runs the baseline guard; when both halves run in one
# invocation the serial half skips its own copy of that gate, because the tree it
# would check is the one just measured. The standalone serial job (and
# `make test-drift-serial`) still runs it.
drift-controls: | check-bridge-fresh stage-bridge
	@$(MAKE) --no-print-directory drift-parallel
	@W3_DRIFT_BASELINE=0 $(MAKE) --no-print-directory drift-serial

# ── Drift controls in both shells ───────────────────────────────────────────
# `drift-controls` runs in whatever shell it is invoked from, and one of its
# cases — `liquid-golden` — needs why3, which `.#ocaml` does not carry. That case
# then reports itself as an explained `[gap]`, which is honest but leaves the
# caller to remember a second command. This target is that second command folded
# in: the sweep as usual, then `liquid-golden` alone under the `default`
# devShell, which is the shell with the prover. A host where that shell will not
# build (see AGENTS.md) gets the `[gap]` line and its reason, never a green.
# The case is required to report `holds`, not merely to exit 0, because the
# runner exits 0 for a case it skipped — the same `[gap]` this target exists to
# remove would otherwise read as a pass. It is a target of its own so the split
# halves can both fold it in: `liquid-golden` is a w3 case, so it rides with the
# parallel half in CI and must not be lost when the serial half moves to its own
# job.
.PHONY: liquid-golden-check
liquid-golden-check:
	@if command -v why3 >/dev/null 2>&1; then \
	  echo "liquid-golden: covered by the sweep above (this shell carries why3)"; \
	elif ! command -v nix >/dev/null 2>&1; then \
	  echo "liquid-golden: [gap] no nix on PATH, so the default devShell cannot be entered"; \
	elif ! nix develop "git+file://$(CURDIR)" -c bash -c 'command -v why3' >/dev/null 2>&1; then \
	  echo "liquid-golden: [gap] the default devShell did not provide why3 on this host (see AGENTS.md)"; \
	else \
	  out="$$(nix develop "git+file://$(CURDIR)" -c bash scripts/w3-drift-controls -j 1 liquid-golden 2>&1)"; \
	  rc=$$?; printf '%s\n' "$$out"; \
	  [ "$$rc" -eq 0 ] || exit "$$rc"; \
	  printf '%s\n' "$$out" | grep -q "  holds" \
	    || { echo "liquid-golden: FAIL the case did not report holding" >&2; exit 1; }; \
	fi

.PHONY: drift-controls-all
drift-controls-all: | check-bridge-fresh stage-bridge
	@$(MAKE) --no-print-directory drift-controls
	@$(MAKE) --no-print-directory liquid-golden-check

# The parallel half with the prover case folded in, which is what the nightly's
# read-only job runs.
.PHONY: drift-parallel-all
drift-parallel-all: | check-bridge-fresh stage-bridge
	@$(MAKE) --no-print-directory drift-parallel
	@$(MAKE) --no-print-directory liquid-golden-check

# ── The tree lock ───────────────────────────────────────────────────────────
# `make test-drift` runs controls that patch the tree in place (obj-drift-control
# rewrites `lib/CpsGen.ml` for the length of its run) while others run full
# gates over that same tree, so two concurrent runs interfere: the second one's
# gates see the first one's patch and fail on it, and a commit made in the
# patched window captures the patch (commit 1f8ce68f did, and HEAD then carried
# `List.rev`). Every entry that runs the suite or edits the tree takes this
# lock; obj-drift-control reuses it when the sweep hands it over.
TREE_LOCK := .tree.lock

# ── L14.2's live/erased model ───────────────────────────────────────────────
# Plain python3, no dune and no bridge, so it runs on any host. `make test-drift`
# depends on it: a model that is only described in docs and never executed is
# the failure mode this script exists to avoid. It decides its own cases, two
# controls and the relation to `LinearityCheck`'s exact-consumption rule.
.PHONY: live-erased
# The model decides its cases and its falsification controls; the Lean prototype
# (`mm0/live_erased/Boundary.lean`) mechanizes the usage core, the erasure step,
# and the typed core's progress and preservation. Both run here: a model that is
# only described in docs and never executed is the failure mode the script
# exists to avoid, and a prototype that is never checked is the same failure one
# level down. `check-live-erased-lean` reports a `[gap]` when no lean and no nix
# can be found, never a pass.
live-erased:
	@python3 scripts/live-erased-check
	@scripts/check-live-erased-lean

# Every case a control runs is one whole `verify-invariants` run, so a gate that
# stops making progress used to stop the sweep. `scripts/w3-drift-controls`
# bounds each one (`W3_DRIFT_CASE_TIMEOUT`, 2700 s; run 49073037852 measured ten
# CI gate runs at 1663–1745 s each on 2026-12-13, and 2400 s — which had
# replaced the 900 s bound from a 222 s measurement — killed `pinned-export-gap`
# on the runner under `-j 4`, so 2700 s is 1.55x the slowest measured case and
# clear of the point a contended run is known to reach) and reports it
# as that case's failure, naming the bound, the elapsed clock and the section
# the gate was inside when it fires.
#
# `make test` is the suite alone, which is minutes. The controls are the gate's
# own self-tests: 23 whole `verify-invariants` runs (each ~5 min; the 15-case W3
# half alone measured 62m43s at -j 1, 44m9s at -j 2 on a two-core host — see
# scripts/w3-drift-controls) plus `obj-drift-control`'s two compiler rebuilds,
# measured 101-121 min in CI on 2026-12-06. Sharing one target with the suite
# meant a suite verdict could not appear until every control had run, which is
# how a stuck gate held the whole `build-and-test-linux` run for hours. They are
# now `make test-drift`, with their own bounded step and CI job
# (`.github/workflows/drift-controls.yml`, nightly plus on demand since
# 2026-12-07 — the sweep took 1 h 43 m on every push, and pinned expectations
# drift over days); `make test-all` is both halves, controls first and the
# suite after. `make test` is still the per-push suite, and `verify-invariants`
# still runs per push in `build-and-test-linux` and in its own job, so the
# gate's checks are measured on every commit; only the sweep that re-runs the
# gate under 23 perturbations is nightly.
.PHONY: test
test: test-suite

# The suite: the compiler, `@runtest` and the 18 suites, with none of the drift
# controls. Cold `dune build lib/ bin/ test/` measured 4.8 s on 12 cores
# (2026-12-04), so this lands in minutes — the fast verdict.
.PHONY: test-suite
test-suite:
	@flock --timeout 3600 $(TREE_LOCK) $(MAKE) --no-print-directory test-suite-locked

.PHONY: test-suite-locked
test-suite-locked: $(BIN) | check-bridge-fresh stage-bridge
	@$(MAKE) --no-print-directory run-suites

# The gate's self-tests on their own: the L14.2 model, the W3 sweep and the
# read-only controls, then the two tree-editing controls. They need a built
# compiler and bridge (`obj-drift-control` rebuilds the compiler) but not the
# suite, which is why CI runs them in their own bounded job rather than behind
# `make test`.
.PHONY: test-drift
test-drift:
	@flock --timeout 3600 $(TREE_LOCK) $(MAKE) --no-print-directory test-drift-locked

.PHONY: test-drift-locked
test-drift-locked: live-erased $(BIN) drift-controls-all | check-bridge-fresh stage-bridge

# One half each, for the two nightly jobs. `live-erased` rides with the parallel
# half (it is quick and needs no rebuild), so the halves together still run
# everything `make test-drift` runs.
.PHONY: test-drift-parallel
test-drift-parallel:
	@flock --timeout 3600 $(TREE_LOCK) $(MAKE) --no-print-directory test-drift-parallel-locked

.PHONY: test-drift-parallel-locked
test-drift-parallel-locked: live-erased $(BIN) drift-parallel-all | check-bridge-fresh stage-bridge

.PHONY: test-drift-serial
test-drift-serial:
	@flock --timeout 3600 $(TREE_LOCK) $(MAKE) --no-print-directory test-drift-serial-locked

.PHONY: test-drift-serial-locked
test-drift-serial-locked: $(BIN) drift-serial | check-bridge-fresh stage-bridge

# Both halves, in the order `make test` used to run them.
.PHONY: test-all
test-all:
	@flock --timeout 3600 $(TREE_LOCK) $(MAKE) --no-print-directory test-locked

.PHONY: test-locked
test-locked: test-drift-locked $(BIN) | check-bridge-fresh stage-bridge
	@$(MAKE) --no-print-directory run-suites

# ── The bootstrap chain, at two work roots ──────────────────────────────────
# `.github/workflows/pkg-chain.yml` runs the four-stage chain at two roots and
# checks the pair, but its verdict needs a runner and a workflow log. This
# target reproduces the same experiment locally: work-a must build (`cached:
# false`), work-b must hydrate (`cached: true`) with identical digests, and the
# two reports must name the same prefix and profile. Inputs are the ones the
# job fetches — `target/pkg-sources` plus a release `avm-pkg` — and absent
# inputs make the chain exit 2 naming them, never a silent skip. The chain
# needs `cc`/`patch`/`make`/`tar` and `python3` for the checker, so run it in
# `nix develop` like the Rust suites (AGENTS.md, shell discipline). The chain
# never installs, so both roots share one prefix; a same-profile pair naming
# two prefixes is refused (§11.5).
#   make chain-pair                                   # work-a then work-b
#   make chain-pair CHAIN_WORK_ROOT=/tmp/chain        # elsewhere
#   make chain-pair CHAIN_JOBS=6                      # more compilers, same cells
# `--non-reference-host` is right here for the same reason it is right on any
# non-reference runner: the pinned digest table names the reference host's
# compiler, and stages 1 and 4 embed host-built bytes.
#
# The pair starts from an empty store and clean roots, because its first claim
# is that work-a *builds*; a store left by an earlier run would make work-a
# hydrate and the checker would refuse the pair ("the first root reused a
# manifest instead of building"). The store is content-addressed and rebuilt
# from the pinned tarballs, so clearing it loses nothing but time.
# `JOBS` is pinned so repeated runs are the same experiment: the chain still
# exports it to every stage (it is not part of the derivation key, so a width
# change cannot miss the store), and the pair's two roots agree on it.
CHAIN_WORK_ROOT ?= target/pkg-chain
CHAIN_JOBS ?= 4
CHAIN_REPORT_FLAGS ?= --non-reference-host
.PHONY: chain-pair
chain-pair:
	@rm -rf "$(CHAIN_WORK_ROOT)/work-a" "$(CHAIN_WORK_ROOT)/work-b" target/pkg-store
	@mkdir -p "$(CHAIN_WORK_ROOT)"
	@JOBS=$(CHAIN_JOBS) bash -o pipefail -c './scripts/pkg-bootstrap-chain --work "$(CHAIN_WORK_ROOT)/work-a" 2>&1 | tee "$(CHAIN_WORK_ROOT)/chain.log"'
	@JOBS=$(CHAIN_JOBS) bash -o pipefail -c './scripts/pkg-bootstrap-chain --work "$(CHAIN_WORK_ROOT)/work-b" 2>&1 | tee "$(CHAIN_WORK_ROOT)/chain-b.log"'
	@nix-shell -p python3 --run 'python3 scripts/pkg-chain-report-check "$(CHAIN_WORK_ROOT)/chain.log" "$(CHAIN_WORK_ROOT)/chain-b.log" --write "$(CHAIN_WORK_ROOT)" $(CHAIN_REPORT_FLAGS)'

# ── A clean worktree, prepared for a gate run ───────────────────────────────
# A gate transcript that names a commit has to come from a tree that only holds
# that commit, so the run is made in a detached worktree instead of the shared
# checkout another session is editing. Preparing one by hand is four commands in
# the wrong order for one of them to be remembered (`git worktree add`, the two
# sibling links, `make bridge`, `make all`) plus the two Rust binaries the LFI
# and GPU checks execute (`lfi-verify`, `avm-gpu`, `avm-target`); forgetting the
# links fails `make bridge` with `no matching package named 'arctic'`, and
# forgetting the binaries turns two gate checks into setup failures that read
# like drift. `avm-gpu`/`avm-target` are **release** builds because that is the
# path G16b/G18/G21a/PC10 look for a checker at: measured 2026-12-13, a debug
# `avm-gpu` left those four as `[gap]` "not built" on a worktree that had one,
# and a release `avm-gpu`/`avm-target` still left G21a and PC10 asking for
# `avm-nvlaunch`, so the device-launch binary is built here too (`nvidia` is a
# dlopen path, no CUDA toolkit needed at build time).
#
# `avm-gpu` carries `--features device` because without it `avm-gpu run` answers
# "device execution is not built into this crate" and `G16b device` can never
# run, whatever the host has; with it the dispatch is attempted and the gap (if
# any) names why — measured 2026-12-13 on the aarch64 host here, the message
# moved from "feature `device`, G10" to one host-capability sentence,
# "no GPU adapter on this host: vulkan and gl driver libraries could not be
# loaded; metal and dx12 support is not compiled in" (wgpu's per-backend
# verdicts regrouped in `device.rs`), i.e. the shell's missing loader rather
# than the build. It costs about a minute of cargo and leaves the CPU/profile
# checks unchanged.
#
# The links go *beside* the worktree, not inside it: `safestos/cranelift`
# resolves its path dependencies as `../../../unfer` and `../../../dynamic-arctic`,
# so from `<parent>/australVM` the sibling must sit at `<parent>/unfer`. A link
# inside the worktree gives cargo the same `no matching package` error.
#
# The whole recipe runs inside the flake's `ocaml` shell, because dune exists
# only there (AGENTS.md) and so does the rust that must match this tree. It is
# safe to re-run: an existing worktree is reused after checking it is clean —
# never reset, since that would delete work a caller left there — and moved to
# the requested ref. `make bridge`'s mem guard still applies; pass its knobs on
# the command line when this host needs them (`CARGO_JOBS=1`,
# `BRIDGE_MIN_AVAIL_GIB=4 BRIDGE_MEM_MAX_GIB=10`, measured 2026-12-12).
GATE_WORKTREE ?= /var/tmp/avm-gate/australVM
GATE_WORKTREE_REF ?= HEAD
.PHONY: gate-worktree
gate-worktree:
	@nix develop "git+file://$(CURDIR)#ocaml" -c bash -c '\
	  set -euo pipefail; \
	  root="$(CURDIR)"; wt="$(GATE_WORKTREE)"; ref="$(GATE_WORKTREE_REF)"; \
	  parent="$$(dirname "$$wt")"; \
	  if [ -e "$$wt/.git" ]; then \
	    if [ -n "$$(git -C "$$wt" status --porcelain)" ]; then \
	      echo "error: $$wt holds uncommitted work; refusing to reuse it as a gate worktree." >&2; \
	      echo "       Move that work out first (the recipe never resets a worktree)." >&2; \
	      exit 1; \
	    fi; \
	    git -C "$$wt" checkout --detach "$$(git -C "$$root" rev-parse "$$ref")"; \
	  else \
	    mkdir -p "$$parent"; \
	    git -C "$$root" worktree add --detach "$$wt" "$$ref"; \
	  fi; \
	  ln -sfn "$$root/../unfer" "$$parent/unfer"; \
	  ln -sfn "$$root/../dynamic-arctic" "$$parent/dynamic-arctic"; \
	  make -C "$$wt" bridge; \
	  make -C "$$wt" all; \
	  ( cd "$$wt/safestos/pkg" && cargo build -p avm-exec --bin lfi-verify ); \
	  ( cd "$$wt/safestos/gpu" && cargo build --release --features device --bin avm-gpu && \
	    cargo build --release --features nvidia --bin avm-target --bin avm-nvlaunch ); \
	  echo "--- gate worktree ready: $$wt at $$(git -C "$$wt" rev-parse --short HEAD)"; \
	  echo "---   bridge: $$wt/libaustral_cranelift_bridge.so"; \
	  echo "---   lfi-verify: $$wt/safestos/pkg/target/debug/lfi-verify"; \
	  echo "---   avm-gpu: $$wt/safestos/gpu/target/release/avm-gpu"; \
	  echo "---   avm-target: $$wt/safestos/gpu/target/release/avm-target"; \
	  echo "---   avm-nvlaunch: $$wt/safestos/gpu/target/release/avm-nvlaunch"; \
	  echo "--- run the gate there:"; \
	  echo "---   ( cd $$wt && nix develop \"git+file://$$wt#ocaml\" -c bash scripts/verify-invariants )"'

# ── Record a gate transcript ────────────────────────────────────────────────
# The last step of `gate-worktree` is a gate run, and its output is evidence for
# one commit: it belongs in `docs/data/gate/` with a README row whose numbers are
# read off the run. Doing that by hand is how a transcript ends up named for a
# different commit than the one it measured, so this target runs the gate in the
# prepared worktree and writes both (`scripts/gate-transcript`). The worktree is
# refreshed first, which is what keeps the recorded commit the tree's HEAD.
#
#   make gate-transcript                      # today's file, no suffix
#   make gate-transcript GATE_SUFFIX=head     # a second run at the same commit
#
# The recipe exits with the gate's status: a red run still records its transcript
# and row, because that is the run whose record matters. A named file is never
# overwritten — a transcript is evidence for one run.
GATE_SUFFIX ?=
GATE_TMPDIR ?= $(dir $(GATE_WORKTREE))tmp
.PHONY: gate-transcript
gate-transcript: | gate-worktree
	@bash scripts/gate-transcript --worktree "$(GATE_WORKTREE)" --tmpdir "$(GATE_TMPDIR)" $(if $(GATE_SUFFIX),--suffix "$(GATE_SUFFIX)",)

# ── The bridge crate's Rust suites ─────────────────────────────────────────
# A bare `cargo test` is the same peak-memory step `CARGO_JOBS` caps for
# `make bridge`, only worse: it spawns one `rustc` per core *and* links the
# crate's 23 test binaries. Measured 2026-12-10 on this 30 GiB host, a bare
# `cargo test` at cargo's default 12 jobs was OOM-killed; `-j 4` finishes
# green, peaking at 11.05 GiB (`docs/data/build/2026-12-10-cargo-test-memory.tsv`).
# Re-measured 2026-12-12: this host reports MemTotal 15636936 kB (about
# 14.9 GiB), so an 11.05 GiB peak leaves almost no room — run `CARGO_JOBS=1`
# here, and expect the OCaml suite the same way (see AGENTS.md).
# So the suites have their own entry point, and it passes the cap:
#   make test-rust                                    # every test target
#   make test-rust CARGO_TEST_FLAGS=--lib             # one target
#   make test-rust CARGO_TEST_FLAGS='--test cps_tests --test module_tests'
# Run it inside `nix develop` like any other cargo command (AGENTS.md, shell
# discipline). The lock is the same one tree-editing runs take, because a
# concurrent `make bridge` would otherwise rebuild the same target dir.
CARGO_TEST_FLAGS ?=
.PHONY: test-rust
test-rust:
	@flock --timeout 3600 $(TREE_LOCK) $(MAKE) --no-print-directory test-rust-locked

.PHONY: test-rust-locked
test-rust-locked:
	cargo test --offline -j $(CARGO_JOBS) --manifest-path safestos/cranelift/Cargo.toml $(CARGO_TEST_FLAGS)

# The suite body itself: one place, so `make test`, `make test-suite` and
# `make test-all` cannot drift apart on what "the suite" is.
.PHONY: run-suites
run-suites:
	@LD_LIBRARY_PATH=$(BRIDGE_DIR) dune build @runtest
	@if LD_LIBRARY_PATH=$(BRIDGE_DIR) ./_build/default/test/JitTest.exe >/dev/null 2>&1; then \
	  echo "loader: dev-shell loader can load the bridge (LD_LIBRARY_PATH)"; \
	  LD_LIBRARY_PATH=$(BRIDGE_DIR) dune runtest; \
	elif [ -x "$(HOST_LOADER)" ]; then \
	  echo "loader: dev-shell loader refused the bridge; re-execing under $(HOST_LOADER)"; \
	  echo "        (the .so was built against a newer glibc than this shell provides)"; \
	  failed=0; \
	  for t in ./_build/default/test/*.exe; do \
	    if LD_LIBRARY_PATH=$(BRIDGE_DIR) $(HOST_LOADER) "$$t" >/dev/null 2>&1; then \
	      echo "  ok   $$(basename $$t)"; \
	    else \
	      echo "  FAIL $$(basename $$t)"; \
	      failed=1; \
	    fi; \
	  done; \
	  exit $$failed; \
	else \
	  echo "loader: the dev-shell loader refused the bridge and no host loader was found." >&2; \
	  echo "        Rebuild the bridge with the nix toolchain: make -C safestos/cranelift" >&2; \
	  exit 1; \
	fi

# ── W9: the external ISA model (lean shell) ─────────────────────────
# W9.1 re-converts the two pinned RV64 models and W9.3 refutes the
# "the JIT's memory op lowers to execute_LOAD/execute_STORE" shortcut. Both
# need one PATH carrying lean, lean4export, mm0 and python3 with the model
# trees on it, i.e. the flake's `lean` shell — and *entering* that shell builds
# the derivations, the Sail one taking ~28 min cold (store-cached afterwards).
# That cost is why `scripts/verify-invariants` reports both as `[gap]` when it
# runs anywhere else, and why this target exists: the gap says "not checked
# here", which is only honest if some entry point does check it.
#
# The acceptance lines are asserted, not just the exit codes: a converter that
# silently stops emitting an opcode (`0 not covered`), or a lowering that grows
# the model's signature so the refutation no longer holds (`REFUTED as
# stated`), has to fail here instead of reading as a documented gap.
.PHONY: w9
w9:
	nix develop "git+file://$(CURDIR)#lean" -c bash -c '\
	  set -o pipefail; \
	  scripts/rv64-model-mm0 check 2>&1 | tee /tmp/w9-rv64.log; \
	  grep -q "check: 2 stem(s) match" /tmp/w9-rv64.log \
	    || { echo "w9: expected both stems (ALU + memory) to be checked" >&2; exit 1; }; \
	  grep -q "0 not covered" /tmp/w9-rv64.log \
	    || { echo "w9: ISA_REGISTRY coverage regressed (an opcode is not covered)" >&2; exit 1; }; \
	  scripts/mem-refines 2>&1 | tee /tmp/w9-mem.log; \
	  grep -q "REFUTED as stated" /tmp/w9-mem.log \
	    || { echo "w9: load/store now agree with the model — re-argue the correspondence" >&2; exit 1; }'

# ── E7.2: Egison rules as signed `.avm` cells ───────────────────────────────
# `scripts/egison-cell all` packages all 17 generated rule modules as signed
# `.avm` v3 cells, admits each through `lfi-verify`, refuses a tampered cell by
# signature, and runs it through `avm-pkg load --exec cps_worker --image`.
# Each cell result is compared with the CPS/JIT reference for the same entry;
# the ListPairs entry also reuses one cursor across two scans through `rewind`.
# Needs a built `austral`, `cps2cell`, `cps_worker`, `avm-pkg` and `lfi-verify`;
# a missing tool is the script's exit 2 `[gap]`, never a pass.
EGISON_CELL_RULES ?= all
.PHONY: egison-cell
egison-cell:
	scripts/egison-cell $(EGISON_CELL_RULES)

# ── Dispatch the tier-0 build farm job ──────────────────────────────────────
# `build-tier0-aarch64` runs only on `workflow_dispatch` (a cold tier-0 build
# compiles fifteen packages inside Termux's builder image), and a dispatch is an
# authenticated REST call: a push cannot start it, and a token is the one thing
# this repository must not hold. So the token comes from the environment and
# from nowhere else — `GH_TOKEN`, or `GITHUB_TOKEN` for a shell that already
# exports it. Not a file and not an argument, both of which put it in the shell
# history and in `ps`.
#
# The PAT (fine-grained, scoped to this repository) needs
#   Actions: Read and write  — to dispatch the workflow
#   Contents: Read           — the API resolves a workflow by path
#
#   GH_TOKEN=… make dispatch-pkg-termux-avm
#   GH_TOKEN=… make dispatch-pkg-termux-avm REF=my-branch
#
# It prints the run URL when GitHub's API answers with one, and otherwise the
# workflow's runs page. What each step of the job proves, in order, and the
# message each one fails with, is in `docs/pkg-termux-avm.md`: triage a red run
# against that document instead of re-deriving the job's expectations.
#
# Reading that run is `make triage-pkg-termux-avm` (`RUN=<id>` for an older one):
# the run's job log answers 403 without admin rights, so it prints the job and
# step table and the annotations each red step published — the only readable
# view of the failure, and the one `docs/pkg-termux-avm.md` is written against.
REPO ?= leonardopedro/australVM
PKG_WORKFLOW ?= pkg-termux-avm.yml
REF ?= master

.PHONY: dispatch-pkg-termux-avm
dispatch-pkg-termux-avm:
	@token="$${GH_TOKEN:-$${GITHUB_TOKEN:-}}"; \
	if [ -z "$$token" ]; then \
	  echo "error: no token in GH_TOKEN (or GITHUB_TOKEN)." >&2; \
	  echo "       GitHub requires a PAT with Actions: Read and write on $(REPO) to dispatch:" >&2; \
	  echo "         GH_TOKEN=<pat> make dispatch-pkg-termux-avm" >&2; \
	  exit 1; \
	fi; \
	api="https://api.github.com/repos/$(REPO)/actions/workflows/$(PKG_WORKFLOW)"; \
	body="$$(mktemp)"; trap 'rm -f "$$body"' EXIT; \
	code="$$(curl -sS -o "$$body" -w '%{http_code}' -X POST \
	  -H "Authorization: Bearer $$token" \
	  -H "Accept: application/vnd.github+json" \
	  -H "X-GitHub-Api-Version: 2022-11-28" \
	  --data '{"ref":"$(REF)"}' "$$api/dispatches")" \
	  || { echo "error: the dispatch request failed (network or TLS)." >&2; exit 1; }; \
	case "$$code" in \
	  204) echo "dispatched $(PKG_WORKFLOW) on $(REF)" ;; \
	  401) echo "error: HTTP 401 — the token was rejected: expired, revoked, or not a PAT." >&2; \
	       sed 's/^/       /' "$$body" >&2; exit 1 ;; \
	  403) echo "error: HTTP 403 — the token is valid but may not dispatch here." >&2; \
	       echo "       Actions: Read and write is required on $(REPO); a fork's token cannot dispatch upstream." >&2; \
	       sed 's/^/       /' "$$body" >&2; exit 1 ;; \
	  404) echo "error: HTTP 404 — no workflow file $(PKG_WORKFLOW) on $(REF), or the token cannot see the repo." >&2; \
	       sed 's/^/       /' "$$body" >&2; exit 1 ;; \
	  422) echo "error: HTTP 422 — the workflow exists but refused the dispatch (bad ref: $(REF)?)." >&2; \
	       sed 's/^/       /' "$$body" >&2; exit 1 ;; \
	  *)   echo "error: the dispatch answered HTTP $$code." >&2; \
	       sed 's/^/       /' "$$body" >&2; exit 1 ;; \
	esac; \
	sleep 2; \
	run="$$(curl -sS -H "Authorization: Bearer $$token" \
	  -H 'Accept: application/vnd.github+json' \
	  "$$api/runs?event=workflow_dispatch&per_page=1" \
	  | sed -n 's/^ *"id": \([0-9][0-9]*\),.*/\1/p' | head -n 1)"; \
	if [ -n "$$run" ]; then \
	  echo "run: https://github.com/$(REPO)/actions/runs/$$run"; \
	  echo "triage: make triage-pkg-termux-avm RUN=$$run"; \
	else \
	  echo "run: https://github.com/$(REPO)/actions/workflows/$(PKG_WORKFLOW)"; \
	  echo "triage: make triage-pkg-termux-avm"; \
	fi

# The dispatch's other half, and it needs no token: the job list and a step's
# annotations are readable on a public repository, while `…/logs` is not. The
# script owns the API shapes; this target only names the repo and the run.
.PHONY: triage-pkg-termux-avm
triage-pkg-termux-avm:
	@command -v python3 >/dev/null 2>&1 || { \
	  echo "python3 is not on PATH here; the repo runs it through the wrapper:" >&2; \
	  echo "  nix-shell -p python3 --run \"python3 scripts/pkg-termux-avm-triage [--run ID]\"" >&2; \
	  exit 2; \
	}
	@python3 "$(CURDIR)/scripts/pkg-termux-avm-triage" --repo "$(REPO)" $(if $(RUN),--run $(RUN),)

.PHONY: loader
loader:
	@echo "bridge:  $(BRIDGE_SRC)"
	@echo "staged:  $(BRIDGE_DIR)"
	@echo -n "dev-shell loader can load it: "
	@LD_LIBRARY_PATH=$(BRIDGE_DIR) ./_build/default/test/JitTest.exe >/dev/null 2>&1 \
	  && echo yes || echo no
	@echo -n "host loader present:          "
	@[ -x "$(HOST_LOADER)" ] && echo "$(HOST_LOADER)" || echo no

.PHONY: budget
budget:
	python3 scripts/umbrella-budget measure

.PHONY: budget-check
budget-check:
	python3 scripts/umbrella-budget check

.PHONY: budget-selftest
budget-selftest:
	python3 scripts/umbrella-budget selftest

.PHONY: umbrella-unsafe
umbrella-unsafe:
	scripts/check-umbrella-unsafe

.PHONY: release-gate
release-gate:
	python3 scripts/umbrella-release-gate

.PHONY: release-gate-selftest
release-gate-selftest:
	python3 scripts/umbrella-release-gate --selftest

.PHONY: install
install: $(BIN)
	install -D -m 755 austral $(PREFIX)/bin/austral

.PHONY: uninstall
uninstall:
	sudo rm $(PREFIX)/bin/austral

.PHONY: clean
clean:
	rm -f $(BIN); rm -rf _build; rm -f lib/BuiltInModules.ml
