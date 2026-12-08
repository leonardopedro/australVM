#!/usr/bin/env bash
#
# A real `.avm` cell, built here and executed by `cps_worker`.
#
# The executor mode (`cps_worker --image`) was written against synthesized
# images (`safestos/cranelift/tests/cps_worker_image.rs`). This script closes
# that gap with the real path:
#
#   Constant.aum
#     → austral (CPS lowering)
#     → cps2cell (AVCE container, relocations)
#     → avm-pkg build (LFI verification, signature, store)
#     → avm-pkg load (Cedar Execute gate, `link_cells` relocation, rendered
#        image over a memfd)
#     → cps_worker --image (map text at the loaded base, call `main`)
#
# and requires `main` to return 42. `main` is a constant on purpose: the CPS
# arithmetic primitives are host imports resolved to stub addresses, and this
# example measures the cell path, not the helper ABI.
#
#   examples/cps-worker-cell/run.sh
#
# Requirements: austral, cps2cell, avm-pkg and cps_worker (this repo). Paths
# can be overridden with AVM_AUSTRAL, AVM_CPS2CELL, AVM_PKG, AVM_CPS_WORKER and
# AVM_CELL_WORK. AVM_EXEC names the executor handed to `load --exec` (default
# the worker): a host whose hermetic root cannot run a checkout-linked binary
# (no `/lib`, a stale store interpreter) can pass a wrapper without changing
# the worker under test.
#
set -euo pipefail

DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$DIR/../.." && pwd)

pick() { # what, then candidates; print the first that exists
  local what=$1
  shift
  local p
  for p in "$@"; do
    if [ -x "$p" ]; then
      printf '%s\n' "$p"
      return 0
    fi
  done
  echo "run.sh: no $what found (tried: $*)" >&2
  return 1
}

AVM_AUSTRAL=${AVM_AUSTRAL:-$(pick austral "$ROOT/austral")}
AVM_CPS2CELL=${AVM_CPS2CELL:-$(pick cps2cell \
  "$ROOT/safestos/cranelift/target/release/cps2cell" \
  "$ROOT/safestos/cranelift/target/debug/cps2cell")}
AVM_PKG=${AVM_PKG:-$(pick avm-pkg \
  "$ROOT/safestos/pkg/target/release/avm-pkg" \
  "$ROOT/safestos/pkg/target/debug/avm-pkg")}
AVM_CPS_WORKER=${AVM_CPS_WORKER:-$(pick cps_worker \
  "$ROOT/safestos/cranelift/target/release/cps_worker" \
  "$ROOT/safestos/cranelift/target/debug/cps_worker" \
  "$ROOT/cps_worker")}

AVM_EXEC=${AVM_EXEC:-$AVM_CPS_WORKER}

WORK=${AVM_CELL_WORK:-$ROOT/target/cps-worker-cell}
SEED=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
ALLOW=$ROOT/safestos/pkg/policies/allow.cedar
DENY=$DIR/deny.cedar

rm -rf "$WORK"
mkdir -p "$WORK"

# The front-end loads the bridge beside it; a staged run may need the release
# copy too. The compiler's own environment decides the rest.
export LD_LIBRARY_PATH="$ROOT:$ROOT/safestos/cranelift/target/release${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

# One derivation whose source digest is this example's module: the plan is how
# `build` learns the name and the closure, and `--for` selects the root.
digest=$(sha256sum "$DIR/Constant.aum" | cut -d' ' -f1)
cat > "$WORK/plan.json" <<EOF
{"derivations":[
  {"name":"constant","version":"1.0.0","builder_symbol":"austral.translate",
   "dependencies":[],"sources":["$digest"],"env_vars":[],"totality":"proven"}
]}
EOF

echo "== build (austral -> cps2cell -> avm-pkg build)"
"$AVM_PKG" --store "$WORK/store" --prefix "$WORK/prefix" init >/dev/null
build=$("$AVM_PKG" --store "$WORK/store" build "$DIR/Constant.aum" \
  --plan "$WORK/plan.json" --for constant --name constant --version 1.0.0 \
  --sign "$SEED" -o "$WORK/constant.avm" \
  --austral "$AVM_AUSTRAL" --cps2cell "$AVM_CPS2CELL")
drv=$(printf '%s' "$build" | sed -n 's/.*"drv_hash":"\([0-9a-f]\{64\}\)".*/\1/p')
bytes=$(printf '%s' "$build" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
[ -n "$drv" ] && [ -n "$bytes" ] || {
  echo "run.sh: build output unparsed: $build" >&2
  exit 1
}
echo "  [ok] constant.avm ($bytes B), drv=$drv"

echo "== execute (avm-pkg load --exec $AVM_EXEC)"
report=$("$AVM_PKG" --store "$WORK/store" load "$WORK/constant.avm" \
  --policy "$ALLOW" --base 0x10000000 --exec "$AVM_EXEC")
value=$(printf '%s' "$report" | grep -o 'x0=-\{0,1\}[0-9]*' | head -1 | cut -d= -f2)
[ -n "$value" ] || { echo "run.sh: the load report carries no x0: $report" >&2; exit 1; }
if [ "$value" != 42 ]; then
  echo "  [fail] the cell executed to $value, main returns 42" >&2
  printf '%s\n' "$report" >&2
  exit 1
fi
printf '  [ok] main returned %s through cps_worker\n' "$value"

echo "== negative control (deny.cedar refuses before the executor)"
set +e
denied=$("$AVM_PKG" --store "$WORK/store" load "$WORK/constant.avm" \
  --policy "$DENY" --base 0x10000000 --exec "$AVM_EXEC" 2>&1)
status=$?
set -e
if [ "$status" -eq 0 ]; then
  echo "  [fail] deny.cedar permitted the load: $denied" >&2
  exit 1
fi
case $denied in
  *"EPERM"*|*"denied"*) ;;
  *)
    echo "  [fail] the refusal does not name the capability gate: $denied" >&2
    exit 1
    ;;
esac
echo "  [ok] deny.cedar refused the load (exit $status) before any executor ran"

echo
echo "cell: $WORK/constant.avm   store: $WORK/store"
