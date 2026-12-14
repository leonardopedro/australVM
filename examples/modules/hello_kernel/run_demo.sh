#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CL_DIR="$ROOT/safestos/cranelift"
MODHOST="$CL_DIR/target/release/modhost"

if [ ! -f "$MODHOST" ]; then
    echo ">> Building modhost (release, tidepool feature)"
    (cd "$CL_DIR" && cargo build --release --features "test-stubs,tidepool" --bin modhost)
fi

echo ">> POSITIVE: modhost host hello_kernel --call main"
"$MODHOST" host "$HERE" --call main

echo ">> NEGATIVE: grant removal → UK-4001"
# The stripped manifest has to be the one the host is asked to load. This used
# to write it to a scratch file and then run `host "$HERE"` — the same command
# as the positive — so PASS meant only that the positive had already worked.
STRIPPED_DIR="$(mktemp -d)"
trap 'rm -rf "$STRIPPED_DIR"' EXIT
cp -a "$HERE"/. "$STRIPPED_DIR/"
grep -v 'effects' "$HERE/module.toml" > "$STRIPPED_DIR/module.toml"
if grep -q '^effects' "$STRIPPED_DIR/module.toml"; then
    echo "FAIL: the stripped manifest still grants effects" >&2
    exit 1
fi
if "$MODHOST" host "$STRIPPED_DIR" --call main 2>/dev/null; then
    echo "FAIL: module without effects grant should fail" >&2
    exit 1
else
    echo "PASS: missing effects grant denied"
fi

echo "============================================================"
echo " hello_kernel: 2 check(s) passed (granted call, ungranted refusal)"
echo "============================================================"
