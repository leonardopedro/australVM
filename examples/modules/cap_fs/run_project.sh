#!/usr/bin/env bash
# U22 — the capability workflow through `umbrella --project`.
#
# `run.sh` drives the module through `modhost`; this script drives the same
# compiled Austral module through the production driver instead:
#
#   1. the fs workflow (granted read/write, traversal refusal) with the
#      project's roots as the authority, matching the `rustc` reference;
#   2. a pinned provider library admitted by `ProviderSet` (its digest is in
#      the project document, so the run measures the admission, not just the
#      call);
#   3. the ungranted `rs_cap_write` manifest still refused;
#   4. a capability-aware loopback dial (`NetProbe.aum`) with a granted
#      endpoint, and the same dial refused when no network block is granted.
#
# Not covered: callbacks. No module-facing callback ABI exists yet (the
# callback machinery is adapter-rt's, exercised by the umbrella tests), so a
# scoped callback cannot be written in an Austral module and this script does
# not pretend otherwise.
#
# Exit: 0 all checks hold, 1 a check failed, 2 a required tool is absent.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
AUSTRAL="${AUSTRAL:-$ROOT/austral}"
BRIDGE="${BRIDGE:-$ROOT/safestos/cranelift/target/release/libaustral_cranelift_bridge.so}"
UMBRELLA="${UMBRELLA:-$ROOT/umbrella/target/debug/umbrella}"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/cap-fs-project.XXXXXX")"
KEEP="${KEEP:-0}"
# `--offline` is this development host's default: a crates.io index refresh
# never completes here, while the same build offline finishes. A CI runner has
# no warm registry on a cold cache, so offline resolution there fails with
# "no matching package named `libc` found" and takes this case down with it.
# `CARGO_FLAGS` is therefore defined-but-empty in CI (see
# `.github/workflows/build-and-test.yml`), and the `-` form is load-bearing:
# `:-` would treat empty as unset and put `--offline` back on a cold runner.
CARGO_FLAGS="${CARGO_FLAGS---offline}"

cleanup() {
    if [ -n "${SERVER_PID:-}" ]; then
        kill "$SERVER_PID" 2>/dev/null || true
        wait "$SERVER_PID" 2>/dev/null || true
    fi
    if [ "$KEEP" = "1" ]; then
        echo "cap_fs project: scratch kept at $SCRATCH"
    else
        rm -rf "$SCRATCH"
    fi
}
trap cleanup EXIT

fail() {
    echo "cap_fs project: $*" >&2
    exit 1
}

[ -x "$AUSTRAL" ] || fail "$AUSTRAL is not built (run: make all)"
[ -f "$BRIDGE" ] || fail "$BRIDGE is not built (run: make bridge)"
command -v rustc >/dev/null 2>&1 || fail "rustc is not on PATH"
command -v sha256sum >/dev/null 2>&1 || fail "sha256sum is not on PATH"

if [ ! -x "$UMBRELLA" ]; then
    echo ">> building umbrella (debug)"
    # shellcheck disable=SC2086 # CARGO_FLAGS is a deliberately split flag list
    cargo build $CARGO_FLAGS --manifest-path "$ROOT/umbrella/Cargo.toml" --bin umbrella \
        || fail "umbrella could not be built"
fi

export LD_LIBRARY_PATH="$(dirname "$BRIDGE"):$ROOT${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

# --- the pinned provider ------------------------------------------------------
rustc -O --crate-type=cdylib "$HERE/provider.rs" -o "$SCRATCH/libprovider.so" \
    || fail "the provider did not compile"
PROVIDER_SHA="$(sha256sum "$SCRATCH/libprovider.so" | cut -d' ' -f1)"

# The reference is the independent oracle, compiled every run.
rustc -O "$HERE/reference.rs" -o "$SCRATCH/reference" || fail "the reference did not compile"
rustc -O "$HERE/loopback.rs" -o "$SCRATCH/loopback" || fail "the loopback fixture did not compile"

# One project document per module. Paths are absolute so the document can live
# in the scratch directory without changing the meaning of a source or grant.
write_project() {
    local path="$1" name="$2" sources="$3" state="$4" caps="$5"
    python3 - "$path" "$name" "$sources" "$state" "$caps" "$SCRATCH/libprovider.so" "$PROVIDER_SHA" <<'PY'
import json, sys
path, name, sources, state, caps, provider, sha = sys.argv[1:8]
doc = {
    "schema": 1,
    "profile": "dev",
    "module": {"name": name, "sources": [sources]},
    "build": {"allowed": False},
    "load": {"allowed": True, "providers": [provider]},
    "grants": [{"symbol": s} for s in caps.split(",") if s],
    "trusted": {
        "lock_sha256": "0" * 64,
        "features": [],
        "library_sha256": sha,
        "exports": ["rs_cap_fs_provider"],
    },
    "capabilities": {"state_dir": state, "rights": ""},
}
json.dump(doc, open(path, "w"), indent=2)
PY
}

# Adds capabilities.roots or capabilities.network without rewriting the base
# document by hand, so both documents keep the same pinned artifact.
add_roots() {
    python3 - "$1" <<'PY'
import json, sys
path = sys.argv[1]
doc = json.load(open(path))
doc["capabilities"]["roots"] = [
    {"path": "data", "rights": "read"},
    {"path": "out", "rights": "create,write"},
]
json.dump(doc, open(path, "w"), indent=2)
PY
}

add_network() {
    python3 - "$1" "${2:-}" <<'PY'
import json, sys
path = sys.argv[1]
doc = json.load(open(path))
if sys.argv[2] == "none":
    doc["capabilities"].pop("network", None)
else:
    doc["capabilities"]["network"] = {
        "endpoints": ["127.0.0.1:39517"],
        "allow_ips": ["127.0.0.1"],
        "timeout_ms": 2000,
    }
json.dump(doc, open(path, "w"), indent=2)
PY
}

stage_fs() {
    local dir="$1"
    mkdir -p "$dir/data" "$dir/out" "$dir/outside"
    cp "$HERE/data/records.txt" "$dir/data/records.txt"
    cp "$HERE/outside/sentinel.txt" "$dir/outside/sentinel.txt"
    echo "$dir"
}

run_umbrella() {
    # One policy source: the project document's `grants` are the call
    # authority (U08/U22), and its `capabilities` block is the capability
    # authority. Passing a manifest as well is refused by the CLI precisely so
    # the two cannot disagree.
    "$UMBRELLA" --project "$1" --austral "$AUSTRAL" --entry compute -- "$2"
}

rewrite_grants() {
    python3 - "$1" "$2" <<'PY'
import json, sys
path, granted = sys.argv[1:3]
doc = json.load(open(path))
doc["grants"] = [{"symbol": s} for s in granted.split(",") if s]
json.dump(doc, open(path, "w"), indent=2)
PY
}

# --- 1. fs workflow through --project ----------------------------------------
FS_STATE="$(stage_fs "$SCRATCH/fs")"
FS_PROJECT="$SCRATCH/fs-project.json"
write_project "$FS_PROJECT" CapFs "$HERE/CapFs.aum" "$FS_STATE" \
    "rs_cap_open_root,rs_cap_read,rs_cap_write"
add_roots "$FS_PROJECT"
fs_out="$(run_umbrella "$FS_PROJECT" "$HERE/CapFs.aum" 2>"$SCRATCH/fs.log")" \
    || { sed -n '1,20p' "$SCRATCH/fs.log" >&2; fail "the fs project run exited non-zero"; }
case "$fs_out" in
    *"RESULT 23"*) ;;
    *) fail "the fs project run reported '$fs_out', expected RESULT 23" ;;
esac
"$SCRATCH/reference" "$FS_STATE/data/records.txt" "$SCRATCH/expected.txt" \
    || fail "the reference oracle failed"
cmp -s "$SCRATCH/expected.txt" "$FS_STATE/out/result.txt" \
    || fail "the project output differs from the independent reference"
cmp -s "$HERE/outside/sentinel.txt" "$FS_STATE/outside/sentinel.txt" \
    || fail "the outside sentinel changed across the project run"
echo "fs: --project read data/records.txt and wrote out/result.txt through the granted roots"

# --- 2. ungranted write still refused ----------------------------------------
DENIED_STATE="$(stage_fs "$SCRATCH/denied")"
DENIED_PROJECT="$SCRATCH/denied-project.json"
write_project "$DENIED_PROJECT" CapFs "$HERE/CapFs.aum" "$DENIED_STATE" \
    "rs_cap_open_root,rs_cap_read,rs_cap_write"
add_roots "$DENIED_PROJECT"
rewrite_grants "$DENIED_PROJECT" "rs_cap_open_root,rs_cap_read"
set +e
run_umbrella "$DENIED_PROJECT" "$HERE/CapFs.aum" \
    >"$SCRATCH/denied.out" 2>"$SCRATCH/denied.log"
denied_status=$?
set -e
[ "$denied_status" != "0" ] || fail "the ungranted run exited 0"
grep -q "UK-4001" "$SCRATCH/denied.log" || fail "the ungranted run did not report UK-4001"
[ ! -e "$DENIED_STATE/out/result.txt" ] || fail "the ungranted run still created result.txt"
echo "denied: without the rs_cap_write grant the --project run is refused and writes nothing"

# --- 3. capability-aware loopback dial ---------------------------------------
NET_STATE="$SCRATCH/net"
mkdir -p "$NET_STATE"
NET_PROJECT="$SCRATCH/net-project.json"
write_project "$NET_PROJECT" NetProbe "$HERE/NetProbe.aum" "$NET_STATE" \
    "rs_cap_net_open,rs_cap_net_dial,rs_cap_net_write,rs_cap_net_read,rs_cap_net_shutdown"
add_network "$NET_PROJECT" granted

rm -f "$SCRATCH/ready"
"$SCRATCH/loopback" "$SCRATCH/ready" &
SERVER_PID=$!
for _ in $(seq 1 100); do
    [ -f "$SCRATCH/ready" ] && break
    sleep 0.02
done
[ -f "$SCRATCH/ready" ] || fail "the loopback server did not bind 127.0.0.1:39517 (port busy?)"

net_out="$(run_umbrella "$NET_PROJECT" "$HERE/NetProbe.aum" 2>"$SCRATCH/net.log")" \
    || { sed -n '1,20p' "$SCRATCH/net.log" >&2; fail "the net project run exited non-zero"; }
case "$net_out" in
    *"RESULT 4"*) ;;
    *) fail "the loopback dial reported '$net_out', expected RESULT 4 (PONG)" ;;
esac
wait "$SERVER_PID" || fail "the loopback server did not observe PING"
unset SERVER_PID
echo "net: --project dialed the granted loopback endpoint and read PONG"

# --- 4. the same dial with no network grant is refused ------------------------
# A listener is running here too: if the ungranted dial reached the peer it
# would be accepted, so an untouched listener is what makes "no connection" a
# measurement rather than an inference from a printed error.
DENIED_NET_PROJECT="$SCRATCH/net-denied-project.json"
write_project "$DENIED_NET_PROJECT" NetProbe "$HERE/NetProbe.aum" "$NET_STATE" \
    "rs_cap_net_open,rs_cap_net_dial,rs_cap_net_write,rs_cap_net_read,rs_cap_net_shutdown"
add_network "$DENIED_NET_PROJECT" none
rm -f "$SCRATCH/ready-denied"
"$SCRATCH/loopback" "$SCRATCH/ready-denied" &
DENIED_SERVER_PID=$!
for _ in $(seq 1 100); do
    [ -f "$SCRATCH/ready-denied" ] && break
    sleep 0.02
done
[ -f "$SCRATCH/ready-denied" ] || fail "the denied-case listener did not bind 127.0.0.1:39517"
set +e
run_umbrella "$DENIED_NET_PROJECT" "$HERE/NetProbe.aum" \
    >"$SCRATCH/net-denied.out" 2>"$SCRATCH/net-denied.log"
net_denied_status=$?
set -e
[ "$net_denied_status" = "0" ] || fail "the ungranted run is an executed module, not a crashed driver (exit $net_denied_status)"
grep -q "RESULT -" "$SCRATCH/net-denied.out" \
    || fail "the ungranted dial did not return a refusal code: $(cat "$SCRATCH/net-denied.out")"
kill -0 "$DENIED_SERVER_PID" 2>/dev/null \
    || fail "the ungranted dial reached the listener"
kill "$DENIED_SERVER_PID" 2>/dev/null || true
wait "$DENIED_SERVER_PID" 2>/dev/null || true
echo "net denied: with no network block the dial returns a refusal and the listener accepts 0 connections"

echo "cap_fs project: fs workflow, ProviderSet admission, grant denial and loopback dial all measured"
