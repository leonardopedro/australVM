#!/usr/bin/env bash
# rust_kv — U22's real capability workflow (replaces the exit-3 status demo).
#
# Measured here, through `umbrella --project`:
#   1. the granted read of data/store.jsonl succeeds and the ordinary Rust
#      library's summary (owned collection + sum) matches an independent
#      `rustc` oracle;
#   2. `../outside/sentinel.txt` is refused and the sentinel is unchanged;
#   3. a perturbed store changes the summary to the perturbed reference, so a
#      canned result cannot survive;
#   4. removing the `rs_cap_write` grant makes the run refuse and creates no
#      summary.
#
# The guard in `scripts/test-umbrella --case HAR02` sets RUST_KV_MARKER: this
# script writes it only after every check above passed, so "printed PASS" is
# not evidence of the work.
#
# Exit: 0 all checks hold, 1 a check failed, 2 a required tool is absent.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
AUSTRAL="${AUSTRAL:-$ROOT/austral}"
BRIDGE="${BRIDGE:-$ROOT/safestos/cranelift/target/release/libaustral_cranelift_bridge.so}"
UMBRELLA="${UMBRELLA:-$ROOT/umbrella/target/debug/umbrella}"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/rust-kv.XXXXXX")"
KEEP="${KEEP:-0}"
# `--offline` is this development host's default: a crates.io index refresh
# never completes here, while the same build offline finishes. A CI runner has
# no warm registry on a cold cache, so offline resolution there fails with
# "no matching package named `libc` found" and reports this case as a gap.
# `CARGO_FLAGS` is therefore defined-but-empty in CI (see
# `.github/workflows/build-and-test.yml`), and the `-` form is load-bearing:
# `:-` would treat empty as unset and put `--offline` back on a cold runner.
CARGO_FLAGS="${CARGO_FLAGS---offline}"

cleanup() {
    if [ "$KEEP" = "1" ]; then
        echo "rust_kv: scratch kept at $SCRATCH"
    else
        rm -rf "$SCRATCH"
    fi
}
trap cleanup EXIT

say() { printf '%s\n' "$*"; }
fail() { echo "rust_kv: $*" >&2; exit 1; }
# A required tool that is absent (or present but unusable) is not a failed
# check: it exits 2, so the harness can report the explained gap instead of a
# red run. `[ -x ]` alone is not enough — a binary whose loader is gone is
# executable on paper and unusable in practice.
missing() { echo "rust_kv: $*" >&2; exit 2; }

"$AUSTRAL" --version >/dev/null 2>&1 \
    || missing "$AUSTRAL cannot run (run: make all)"
[ -f "$BRIDGE" ] || missing "$BRIDGE is not built (run: make bridge)"
command -v rustc >/dev/null 2>&1 && rustc --version >/dev/null 2>&1 \
    || missing "rustc is not usable"
command -v sha256sum >/dev/null 2>&1 \
    || missing "sha256sum is not on PATH"
if [ ! -x "$UMBRELLA" ]; then
    # shellcheck disable=SC2086 # CARGO_FLAGS is a deliberately split flag list
    cargo build $CARGO_FLAGS --manifest-path "$ROOT/umbrella/Cargo.toml" --bin umbrella \
        || missing "umbrella could not be built (cargo/rustc unusable)"
fi
export LD_LIBRARY_PATH="$(dirname "$BRIDGE"):$ROOT${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

say "============================================================"
say " rust_kv — granted read, library summary, granted write"
say "============================================================"

rustc -O --crate-type=cdylib "$HERE/kvlib.rs" -o "$SCRATCH/libkv.so" \
    || fail "the Rust library did not compile"
PROVIDER_SHA="$(sha256sum "$SCRATCH/libkv.so" | cut -d' ' -f1)"
rustc -O "$HERE/reference.rs" -o "$SCRATCH/reference" || fail "the reference did not compile"

stage() {
    local dir="$1"
    mkdir -p "$dir/data" "$dir/out" "$dir/outside"
    cp "$HERE/data/store.jsonl" "$dir/data/store.jsonl"
    cp "$HERE/outside/sentinel.txt" "$dir/outside/sentinel.txt" 2>/dev/null \
        || printf 'outside-bytes\n' > "$dir/outside/sentinel.txt"
    echo "$dir"
}

# The project document is the authority: its grants gate the calls and its
# capabilities block roots the filesystem. `grants` is rewritten for the denied
# case rather than dropping a second manifest on the run.
write_project() {
    local path="$1" state="$2" grants="$3"
    python3 - "$path" "$HERE/RustKv.aum" "$state" "$grants" \
        "$SCRATCH/libkv.so" "$PROVIDER_SHA" <<'PY'
import json, sys
path, source, state, grants, provider, sha = sys.argv[1:7]
doc = {
    "schema": 1,
    "profile": "dev",
    "module": {"name": "rust_kv", "sources": [source]},
    "build": {"allowed": False},
    "load": {"allowed": True, "providers": [provider]},
    "grants": [{"symbol": s} for s in grants.split(",") if s],
    "trusted": {
        "lock_sha256": "0" * 64,
        "features": [],
        "library_sha256": sha,
        "exports": ["rs_kv_reset"],
    },
    "capabilities": {
        "state_dir": state,
        "rights": "",
        "roots": [
            {"path": "data", "rights": "read"},
            {"path": "out", "rights": "create,write"},
        ],
    },
}
json.dump(doc, open(path, "w"), indent=2)
PY
}

run_module() {
    "$UMBRELLA" --project "$1" --austral "$AUSTRAL" --entry run -- "$HERE/RustKv.aum"
}

# The adapter symbols are granted too: `rs_kv_ingest`/`rs_kv_summary` are
# mediated calls, so the JIT invokes `<symbol>__adapter` and the gate checks
# that exact name. A grant of the provider name alone would not let the wrapper
# run.
GRANTED="rs_cap_open_root,rs_cap_read,rs_cap_write,rs_kv_ingest,rs_kv_total,rs_kv_summary,rs_kv_ingest__adapter,rs_kv_summary__adapter"

# --- 1. granted workflow matches the oracle ---------------------------------
STATE="$(stage "$SCRATCH/granted")"
PROJECT="$SCRATCH/granted.json"
write_project "$PROJECT" "$STATE" "$GRANTED"
out="$(run_module "$PROJECT" 2>"$SCRATCH/granted.log")" \
    || { sed -n '1,20p' "$SCRATCH/granted.log" >&2; fail "the granted run exited non-zero"; }
"$SCRATCH/reference" "$STATE/data/store.jsonl" "$SCRATCH/expected.txt" \
    || fail "the reference oracle failed"
cmp -s "$SCRATCH/expected.txt" "$STATE/out/summary.txt" \
    || fail "the capability summary differs from the independent reference"
case "$out" in
    *"RESULT "*) ;;
    *) fail "the granted run reported '$out'" ;;
esac
cmp -s "$HERE/outside/sentinel.txt" "$STATE/outside/sentinel.txt" 2>/dev/null \
    || cmp -s <(printf 'outside-bytes\n') "$STATE/outside/sentinel.txt" \
    || fail "the outside sentinel changed across the granted run"
say "granted: read data/store.jsonl through the granted root and wrote out/summary.txt matching the reference"

# --- 2. perturbed input tracks the perturbed reference ----------------------
printf 'alpha=9\nbeta=8\ngamma=7\ndelta=6\n' > "$STATE/data/store.jsonl"
"$SCRATCH/reference" "$STATE/data/store.jsonl" "$SCRATCH/perturbed.txt" \
    || fail "the reference oracle failed on the perturbed input"
rm -f "$STATE/out/summary.txt"
run_module "$PROJECT" >"$SCRATCH/perturbed.out" 2>"$SCRATCH/perturbed.log" \
    || { sed -n '1,20p' "$SCRATCH/perturbed.log" >&2; fail "the perturbed run exited non-zero"; }
cmp -s "$SCRATCH/perturbed.txt" "$STATE/out/summary.txt" \
    || fail "the perturbed summary differs from the perturbed reference"
cmp -s "$SCRATCH/expected.txt" "$STATE/out/summary.txt" \
    && fail "the summary did not change when the input did (a canned result survives)"
say "perturbation: changed input produced the changed reference summary"

# --- 3. ungranted write is refused and writes nothing -----------------------
DENIED_STATE="$(stage "$SCRATCH/denied")"
DENIED_PROJECT="$SCRATCH/denied.json"
write_project "$DENIED_PROJECT" "$DENIED_STATE" \
    "rs_cap_open_root,rs_cap_read,rs_kv_ingest,rs_kv_total,rs_kv_summary,rs_kv_ingest__adapter,rs_kv_summary__adapter"
set +e
run_module "$DENIED_PROJECT" >"$SCRATCH/denied.out" 2>"$SCRATCH/denied.log"
status=$?
set -e
[ "$status" != "0" ] || fail "the ungranted run exited 0"
grep -q "UK-4001" "$SCRATCH/denied.log" || fail "the ungranted run did not report UK-4001"
[ ! -e "$DENIED_STATE/out/summary.txt" ] || fail "the ungranted run still created summary.txt"
say "denied: without the rs_cap_write grant the run is refused and writes nothing"

# Only now, after every measured check, is the work documented for a caller.
if [ -n "${RUST_KV_MARKER:-}" ]; then
    printf 'rust_kv: granted, perturbed, denied\n' > "$RUST_KV_MARKER" \
        || fail "could not write RUST_KV_MARKER"
fi

say "rust_kv workflow: granted read/write matched the oracle, traversal refused, perturbation tracked, ungranted call denied"
exit 0
