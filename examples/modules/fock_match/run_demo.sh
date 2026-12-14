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

# Counted, because the closing line used to say "ALL TESTS PASSED" whether or
# not the modhost half ran: a checkout without the host binary printed SKIP and
# then the same verdict.
passed=1
skipped=0
if [ -f "$MODHOST" ]; then
    echo ">> POSITIVE: modhost host fock_match --call main"
    "$MODHOST" host "$HERE" --call main
    passed=$((passed + 1))
else
    echo ">> SKIP: modhost not built (run cargo build --release --features test-stubs,tidepool)"
    skipped=1
fi

echo "============================================================"
if [ "$skipped" = 1 ]; then
    echo " fock_match: $passed check(s) passed; the modhost half was SKIPPED — not all checks ran"
else
    echo " fock_match: $passed check(s) passed"
fi
echo "============================================================"
