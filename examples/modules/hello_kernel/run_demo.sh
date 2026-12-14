#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CL_DIR="$ROOT/safestos/cranelift"
MODHOST="$CL_DIR/target/release/modhost"

# This module is `archetype = "haskell_effect"`. The loader has no adapter for
# that archetype, so `modhost host` refuses it with UK-4001 before any code
# runs. The demo therefore checks only the manifest's capability gate, which
# `modhost authorize` answers from the manifest path without a loader. The
# closing line says so instead of claiming a hosted call.
if [ ! -f "$MODHOST" ]; then
    echo ">> Building modhost (release, tidepool feature)"
    (cd "$CL_DIR" && cargo build --release --features "test-stubs,tidepool" --bin modhost)
fi

passed=0

echo ">> POSITIVE: manifest grants uk_model_create to 'hello_kernel'"
"$MODHOST" authorize "$HERE/module.toml" hello_kernel uk_model_create
passed=$((passed + 1))

echo ">> NEGATIVE: a symbol the manifest does not grant -> UK-4001 CallDenied"
if "$MODHOST" authorize "$HERE/module.toml" hello_kernel uk_secret_put >/dev/null 2>&1; then
    echo "FAIL: module without the grant should be denied" >&2
    exit 1
else
    echo "PASS: ungranted 'uk_secret_put' denied (deny-by-default)"
    passed=$((passed + 1))
fi

echo ">> NEGATIVE: grant removal -> UK-4001 CallDenied"
# The stripped manifest has to be the one modhost is asked about. This used to
# write it to a scratch file and then ask about "$HERE" — the same manifest as
# the positive — so PASS meant only that the positive had already worked.
STRIPPED="$(mktemp)"
trap 'rm -f "$STRIPPED"' EXIT
sed '/uk_model_create/d' "$HERE/module.toml" > "$STRIPPED"
if grep -q 'uk_model_create' "$STRIPPED"; then
    echo "FAIL: the stripped manifest still grants uk_model_create" >&2
    exit 1
fi
if "$MODHOST" authorize "$STRIPPED" hello_kernel uk_model_create >/dev/null 2>&1; then
    echo "FAIL: module without the grant should be denied" >&2
    exit 1
else
    echo "PASS: missing grant denied (deny-by-default)"
    passed=$((passed + 1))
fi

echo "============================================================"
echo " hello_kernel: $passed check(s) passed (manifest capability gate only)"
echo " not run: the hosted call — the loader has no 'haskell_effect' adapter"
echo "============================================================"
