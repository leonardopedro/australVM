#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CL_DIR="$ROOT/safestos/cranelift"
MODHOST="$CL_DIR/target/release/modhost"

GHC_ENV="${GHC_ENV:-/nix/store/1ir89h874mwag82kkryrrp52f10sc7y9-ghc-9.10.3-with-packages}"

echo ">> Compiling mathed_kernel Haskell module (fock_match-style)"
export PATH="$GHC_ENV/bin:$PATH"
ghc -O2 -main-is MathedKernel.main -o "$HERE/mathed_kernel" "$HERE/haskell/MathedKernel.hs"

echo ">> POSITIVE: the wire contract answers Jupyter-shaped outputs"
OUT="$("$HERE/mathed_kernel" <<'EOF'
{"module": "mathed_kernel", "language": "mathed", "code": "echo 2 + 2"}
EOF
)"
echo "$OUT"
case "$OUT" in
  *'ran on mathed_kernel: echo 2 + 2'*) echo "PASS: code echoed in a stdout stream output" ;;
  *) echo "FAIL: unexpected module output: $OUT" >&2; exit 1 ;;
esac

# Counted, because the closing line used to say "ALL TESTS PASSED" whether or
# not the manifest half ran: a checkout without the host binary printed SKIP and
# then the same verdict. The manifest half is `modhost authorize`, which reads
# the manifest path and needs no loader: this module is `haskell_effect`, and
# the loader has no adapter for that archetype, so `modhost host` would refuse
# it with UK-4001. The closing line names that half as not run.
passed=1
skipped=0
if [ -f "$MODHOST" ]; then
    echo ">> POSITIVE: manifest grants uk_model_create to 'mathed_kernel'"
    "$MODHOST" authorize "$HERE/module.toml" mathed_kernel uk_model_create

    echo ">> NEGATIVE: grant removal -> UK-4001 CallDenied"
    STRIPPED="$(mktemp)"
    trap 'rm -f "$STRIPPED"' EXIT
    sed '/uk_model_create/d' "$HERE/module.toml" > "$STRIPPED"
    if "$MODHOST" authorize "$STRIPPED" mathed_kernel uk_model_create >/dev/null 2>&1; then
        echo "FAIL: module without the grant should be denied" >&2
        exit 1
    else
        echo "PASS: missing grant denied (deny-by-default)"
    fi
    passed=$((passed + 2))
else
    echo ">> SKIP: modhost not built (run: cargo build --release --features test-stubs,tidepool --bin modhost in $CL_DIR)"
    skipped=1
fi

echo "============================================================"
if [ "$skipped" = 1 ]; then
    echo " mathed_kernel: $passed check(s) passed; the modhost half was SKIPPED — not all checks ran"
else
    echo " mathed_kernel: $passed check(s) passed (manifest capability gate only)"
    echo " not run: the hosted call — the loader has no 'haskell_effect' adapter"
fi
echo "============================================================"
