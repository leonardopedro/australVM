#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
CL_DIR="$ROOT/safestos/cranelift"
MODHOST="$CL_DIR/target/release/modhost"

GHC_ENV="${GHC_ENV:-/nix/store/1ir89h874mwag82kkryrrp52f10sc7y9-ghc-9.10.3-with-packages}"

echo ">> Compiling fock_match Haskell module (sweet-egison TH quasiquoters)"
export PATH="$GHC_ENV/bin:$PATH"
ghc -O2 -main-is FockMatch.main -o "$HERE/fock_match" "$HERE/haskell/FockMatch.hs"

echo ">> Running fock_match directly (GHC-compiled binary)"
"$HERE/fock_match"

# This module is `archetype = "haskell_effect"`. The loader has no adapter for
# that archetype, so `modhost host` refuses it with UK-4001 before any code
# runs. The modhost half therefore checks only the manifest's capability gate,
# which `modhost authorize` answers from the manifest path without a loader.
#
# Counted, because the closing line used to say "ALL TESTS PASSED" whether or
# not the modhost half ran: a checkout without the host binary printed SKIP and
# then the same verdict.
passed=1
skipped=0
if [ -f "$MODHOST" ]; then
    echo ">> POSITIVE: manifest grants uk_model_create to 'fock_match'"
    "$MODHOST" authorize "$HERE/module.toml" fock_match uk_model_create
    passed=$((passed + 1))

    echo ">> NEGATIVE: a symbol the manifest does not grant -> UK-4001 CallDenied"
    if "$MODHOST" authorize "$HERE/module.toml" fock_match uk_secret_put >/dev/null 2>&1; then
        echo "FAIL: module without the grant should be denied" >&2
        exit 1
    else
        echo "PASS: ungranted 'uk_secret_put' denied (deny-by-default)"
        passed=$((passed + 1))
    fi
else
    echo ">> SKIP: modhost not built (run cargo build --release --features test-stubs,tidepool)"
    skipped=1
fi

echo "============================================================"
if [ "$skipped" = 1 ]; then
    echo " fock_match: $passed check(s) passed; the modhost half was SKIPPED — not all checks ran"
else
    echo " fock_match: $passed check(s) passed (manifest capability gate only)"
    echo " not run: the hosted call — the loader has no 'haskell_effect' adapter"
fi
echo "============================================================"
