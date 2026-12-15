#!/usr/bin/env bash
#
# Multi-cell images: the owner cell calls a function that lives in a separate
# provider cell, and the loader links the two at load time.
#
# `run.sh` links one cell at a time against runtime stubs. Here `DoubleApp`
# imports `double` from `MathLib`: its cell carries that import and one call
# relocation, so loading it alone must fail with an unresolved symbol. Loading
# resolving the owner's plan dependency (`--plan … --for doubleapp`) reads
# `mathlib`'s cell from the store by the derivation id the plan resolved,
# verifies it against the builder key from the build report, and the call
# resolves to the provider's real image base (owner
# base + 0x01000000); both texts are mapped in the executor and it returns 84.
#
# A provider without `--key`, and one signed by another builder, are refused.
#
# The second half compiles a mutually-referencing pair: the owner's `tick` is
# called back from the provider's `compute`, so loading either cell alone
# misses a symbol and only the linked image returns 53.
#
# The modules are compiled separately on purpose. The CPS emitter writes the
# functions of one module per output, so building the provider and the owner
# from separate `.cps` files is what puts `double` in a different cell; a
# single compile of both would inline/carry it in the owner.
#
# Requirements: avm-pkg + austral + cps2cell (this repo), rustc (executor).
# Paths can be overridden with AVM_PKG, AVM_AUSTRAL, AVM_CPS2CELL,
# AVM_NIXPKG_WORK, AVM_NIXPKG_STORE.
#
#   examples/nix-pkg/multi-cell.sh
#
set -euo pipefail

DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$DIR/../.." && pwd)

pick() { # name, then candidates; print the first that exists
  local what=$1
  shift
  for p in "$@"; do
    if [ -x "$p" ]; then
      printf '%s\n' "$p"
      return 0
    fi
  done
  echo "multi-cell.sh: no $what found (tried: $*)" >&2
  return 1
}

AVM_PKG=${AVM_PKG:-$(pick avm-pkg \
  "$ROOT/safestos/pkg/target/release/avm-pkg" \
  "$ROOT/safestos/pkg/target/debug/avm-pkg")}
AVM_AUSTRAL=${AVM_AUSTRAL:-$(pick austral "$ROOT/austral")}
AVM_CPS2CELL=${AVM_CPS2CELL:-$(pick cps2cell \
  "$ROOT/safestos/cranelift/target/release/cps2cell" \
  "$ROOT/safestos/cranelift/target/debug/cps2cell")}
for tool in "$AVM_PKG" "$AVM_AUSTRAL" "$AVM_CPS2CELL"; do
  [ -x "$tool" ] || { echo "multi-cell.sh: not executable: $tool" >&2; exit 1; }
done

WORK=${AVM_NIXPKG_WORK:-$ROOT/target/nix-pkg}/multi-cell
STORE=${AVM_NIXPKG_STORE:-$WORK/store}
# `init` creates the prefix layout too (§11.2); `/usr/local` is the profile
# default and is not this script's to write.
PREFIX=${AVM_NIXPKG_PREFIX:-$WORK/prefix}
SEED=${AVM_NIXPKG_SIGN_SEED:-1111111111111111111111111111111111111111111111111111111111111111}
POLICY=$ROOT/safestos/pkg/policies/allow.cedar
BASE=0x10000000
PROVIDER_BASE=0x11000000
# The provider's `x * 2` calls the Pervasive helper; the owner cell's import
# of `double` is resolved by the provider, not by the runtime. The stub's
# address is not written here: it is read from the executor's own `--stubs`
# table after the executor is built, because the two tables lay the stubs out
# differently (the x86_64 page puts `trappingMultiply` at 0x10, the AArch64 one
# at 0x80) and a hard-coded address is how the AArch64 run resolved a call into
# the middle of `trappingAdd`'s stub — a word that is not a `bti c` pad.
RESOLVE_MUL=
# The one word the ABI carries (`x0=` on AArch64, `rax=` on x86_64); the value
# is the same word on both hosts, only its register name differs.
word_of() { # the report's one-word ABI value: `x0=` on AArch64, `rax=` on x86_64
  printf '%s' "$1" | sed -n 's/.*"stdout":"\([^"]*\)\(x0\|rax\)=\(-\{0,1\}[0-9]*\).*/\3/p'
}

export LD_LIBRARY_PATH=$ROOT/safestos/cranelift/target/release${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
export AVM_CPS2CELL

mkdir -p "$WORK"

echo "== compile (two modules, two CPS images)"
"$AVM_AUSTRAL" compile "$DIR/MathLib.aui,$DIR/MathLib.aum" \
  --target-type=c --no-entrypoint --output="$WORK/math.c" \
  --use-cps-jit --allow-all --emit-cps="$WORK/math.cps" >/dev/null
"$AVM_AUSTRAL" compile "$DIR/MathLib.aui,$DIR/MathLib.aum" "$DIR/DoubleApp.aum" \
  --target-type=c --no-entrypoint --output="$WORK/app.c" \
  --use-cps-jit --allow-all --emit-cps="$WORK/app.cps" >/dev/null
echo "  [ok] math.cps (provider) and app.cps (owner)"

echo "== derivations (owner depends on the provider)"
{
  printf '{ "derivations": [\n'
  printf '  { "name": "mathlib", "version": "1.0.0", "builder_symbol": "austral.translate",\n'
  printf '    "dependencies": [], "sources": ["%s"], "env_vars": [], "totality": "proven" },\n' \
    "$(sha256sum "$DIR/MathLib.aum" | cut -d' ' -f1)"
  printf '  { "name": "doubleapp", "version": "1.0.0", "builder_symbol": "austral.translate",\n'
  printf '    "dependencies": ["mathlib"], "sources": ["%s"], "env_vars": [], "totality": "proven" }\n' \
    "$(sha256sum "$DIR/DoubleApp.aum" | cut -d' ' -f1)"
  printf '] }\n'
} > "$WORK/plan.json"

echo "== images (avm-pkg build from each CPS image)"
"$AVM_PKG" --store "$STORE" --prefix "$PREFIX" init >/dev/null
# The build report names the public half of the signing key. `load` verifies
# provider cells against it, so a provider cannot be swapped by layout alone.
math_out=$("$AVM_PKG" --store "$STORE" build "$WORK/math.cps" \
  --plan "$WORK/plan.json" --for mathlib --sign "$SEED" \
  -o "$WORK/mathlib.avm")
# The key is an ML-DSA-65 verifying key (3904 hex chars), longer than a digest,
# so it is taken whole and `--key` re-checks its length; only `drv_hash` is 32 bytes.
KEY=$(printf '%s' "$math_out" | sed -n 's/.*"pubkey":"\([0-9a-f]*\)".*/\1/p')
MATH_DRV=$(printf '%s' "$math_out" | sed -n 's/.*"drv_hash":"\([0-9a-f]\{64\}\)".*/\1/p')
[ "${#KEY}" -ge 64 ] && [ "${#MATH_DRV}" -eq 64 ] || {
  echo "multi-cell.sh: build did not report a pubkey/drv_hash: $math_out" >&2
  exit 1
}
"$AVM_PKG" --store "$STORE" build "$WORK/app.cps" \
  --plan "$WORK/plan.json" --for doubleapp --sign "$SEED" \
  -o "$WORK/app.avm" >/dev/null
echo "  [ok] mathlib.avm (provider) and app.avm (owner)"

# The executor is per-architecture: the two files map the same stub names at
# different offsets, so each executor is asked for its own table below.
case $(uname -m) in
  x86_64) EXEC_SRC=exec-image.rs ;;
  aarch64|arm64) EXEC_SRC=exec-image-aarch64.rs ;;
  *) echo "multi-cell.sh: no executor for $(uname -m)" >&2; exit 1 ;;
esac
rustc -O -o "$WORK/exec-image" "$DIR/$EXEC_SRC"
# The one symbol this half resolves, at the address the executor publishes.
RESOLVE_MUL=$("$WORK/exec-image" --stubs | sed -n 's/^\(Austral\.Pervasive::trappingMultiply=0x[0-9a-f]*\)$/\1/p')
[ -n "$RESOLVE_MUL" ] || {
  echo "multi-cell.sh: the executor's --stubs table has no trappingMultiply entry" >&2
  exit 1
}

echo "== negative control (the owner alone must not link)"
set +e
alone=$("$AVM_PKG" --store "$STORE" load "$WORK/app.avm" \
  --policy "$POLICY" --base "$BASE" --resolve "$RESOLVE_MUL" \
  --exec "$WORK/exec-image" 2>&1)
alone_rc=$?
set -e
if [ "$alone_rc" -eq 0 ] || ! printf '%s' "$alone" | grep -q 'unresolved symbol "double"'; then
  echo "  [fail] owner without its provider did not fail on the import (exit $alone_rc):" >&2
  printf '%s\n' "$alone" >&2
  exit 1
fi
echo "  [ok] without --provider: unresolved symbol \"double\" (exit $alone_rc)"

# The provider set is the plan closure: `--for doubleapp` names `mathlib`,
# and its cell is looked up in the store by derivation id.
echo "== execution (owner + provider cell, resolved from the plan)"
report=$("$AVM_PKG" --store "$STORE" load "$WORK/app.avm" \
  --policy "$POLICY" --base "$BASE" \
  --plan "$WORK/plan.json" --for doubleapp \
  --key "$KEY" \
  --resolve "$RESOLVE_MUL" \
  --exec "$WORK/exec-image")
got=$(word_of "$report")
[ -n "$got" ] || { echo "multi-cell.sh: no value in: $report" >&2; exit 1; }
if [ "$got" != 84 ]; then
  echo "  [fail] owner calls provider's double(42) and should get 84, got $got" >&2
  printf '%s\n' "$report" >&2
  exit 1
fi
printf '%s' "$report" | grep -q "\"base\":\"$PROVIDER_BASE\"" ||
  { echo "  [fail] provider was not linked at $PROVIDER_BASE: $report" >&2; exit 1; }
# The provider report is the evidence, so pin every field it promises rather
# than only the return value: origin, the derivation id the lookup used, the
# declared imports, the gated calls, and the address each call resolved to.
for want in \
  '"source":"store"' \
  '"path":"store:mathlib"' \
  '"derivation":"'"$MATH_DRV"'"' \
  '"imports":["Austral.Pervasive::trappingMultiply"]' \
  '"calls":["Austral.Pervasive::trappingMultiply"]' \
  '"resolved":[{"symbol":"Austral.Pervasive::trappingMultiply","address":"'"${RESOLVE_MUL#*=}"'"}]'; do
  printf '%s' "$report" | grep -qF -- "$want" || {
    echo "  [fail] provider report is missing $want: $report" >&2
    exit 1
  }
done
echo "  [ok] double(42) resolved in the provider image (base $PROVIDER_BASE) and returned 84"
echo "        [ok] report names the store-derived provider, its imports, calls and resolved address"

echo "== negative control (a provider without a key is refused)"
set +e
no_key=$("$AVM_PKG" --store "$STORE" load "$WORK/app.avm" \
  --policy "$POLICY" --base "$BASE" \
  --plan "$WORK/plan.json" --for doubleapp \
  --resolve "$RESOLVE_MUL" 2>&1)
no_key_rc=$?
set -e
if [ "$no_key_rc" -eq 0 ] || ! printf '%s' "$no_key" | grep -q -- '--key'; then
  echo "  [fail] a provider was accepted with no key (exit $no_key_rc):" >&2
  printf '%s\n' "$no_key" >&2
  exit 1
fi
echo "  [ok] provider without --key refused (exit $no_key_rc)"

echo "== negative control (a provider signed by another builder is refused)"
# A separate store holding the same derivation signed by a different builder:
# the lookup by id finds it, and the signature check refuses it.
OTHER=$WORK/other/store
"$AVM_PKG" --store "$OTHER" --prefix "$WORK/other/prefix" init >/dev/null
"$AVM_PKG" --store "$OTHER" build "$WORK/math.cps" \
  --plan "$WORK/plan.json" --for mathlib \
  --sign 2222222222222222222222222222222222222222222222222222222222222222 \
  >/dev/null
set +e
wrong_key=$("$AVM_PKG" --store "$OTHER" load "$WORK/app.avm" \
  --policy "$POLICY" --base "$BASE" \
  --plan "$WORK/plan.json" --for doubleapp \
  --key "$KEY" \
  --resolve "$RESOLVE_MUL" 2>&1)
wrong_key_rc=$?
set -e
if [ "$wrong_key_rc" -eq 0 ] || ! printf '%s' "$wrong_key" | grep -q 'signature'; then
  echo "  [fail] a provider signed by another builder was accepted (exit $wrong_key_rc):" >&2
  printf '%s\n' "$wrong_key" >&2
  exit 1
fi
echo "  [ok] provider signed by another builder refused (exit $wrong_key_rc)"

# ── callback: the provider calls back into the owner ─────────────────────
#
# Owner `Callback` defines `tick` and `main`, and calls `compute`; provider
# `Wave` defines `compute` and calls `tick`. They reference each other, so
# each cell's text is relocated against the other's symbols at load.
#
# Module-level imports have to be acyclic, so each side declares its callee as
# a foreign symbol (`@@ Foreign_Import`) with the symbol name the other cell
# exports, and each cell is compiled on its own. C code generation binds a
# symbol the JIT cannot resolve to a trap thunk (`set_link_time_imports`): the
# import is emitted in the CPS and resolved by the loader, and nothing can run
# through the unresolved address. The script checks that no unresolved-symbol
# diagnostic is logged.
CB=$WORK/callback
mkdir -p "$CB"
echo "== callback: compiling the mutually-referencing pair"
"$AVM_AUSTRAL" compile "$DIR/Callback.aui,$DIR/Callback.aum" \
  --target-type=c --no-entrypoint --output="$CB/owner.c" \
  --use-cps-jit --allow-all --emit-cps="$CB/owner.cps" >/dev/null 2>"$CB/owner.err"
"$AVM_AUSTRAL" compile "$DIR/Wave.aui,$DIR/Wave.aum" \
  --target-type=c --no-entrypoint --output="$CB/wave.c" \
  --use-cps-jit --allow-all --emit-cps="$CB/wave.cps" >/dev/null 2>"$CB/wave.err"
for f in "$CB/owner.cps" "$CB/wave.cps"; do
  [ -s "$f" ] || { echo "  [fail] no CPS emitted at $f" >&2; exit 1; }
done
if grep -q "can't resolve symbol" "$CB/owner.err" "$CB/wave.err"; then
  echo "  [fail] the compiler still logs an unresolved-symbol diagnostic:" >&2
  grep -h "can't resolve symbol" "$CB/owner.err" "$CB/wave.err" >&2
  exit 1
fi
printf '  [ok] owner.cps (imports compute) and wave.cps (imports tick)\n'
printf '        [ok] cross-cell imports bound at compile time, no diagnostic logged\n'

{
  printf '{ "derivations": [\n'
  printf '  { "name": "wave", "version": "1.0.0", "builder_symbol": "austral.translate",\n'
  printf '    "dependencies": [], "sources": [], "env_vars": [], "totality": "proven" },\n'
  printf '  { "name": "callback", "version": "1.0.0", "builder_symbol": "austral.translate",\n'
  printf '    "dependencies": ["wave"], "sources": [], "env_vars": [], "totality": "proven" }\n'
  printf '] }\n'
} > "$CB/plan.json"

"$AVM_PKG" --store "$STORE" build "$CB/wave.cps" \
  --plan "$CB/plan.json" --for wave --sign "$SEED" \
  -o "$CB/wave.avm" >/dev/null
"$AVM_PKG" --store "$STORE" build "$CB/owner.cps" \
  --plan "$CB/plan.json" --for callback --sign "$SEED" \
  -o "$CB/callback.avm" >/dev/null

echo "== callback negative control (owner alone misses compute)"
set +e
cb_alone=$("$AVM_PKG" --store "$STORE" load "$CB/callback.avm" \
  --policy "$POLICY" --base "$BASE" --key "$KEY" \
  --resolve 'Austral.Pervasive::trappingAdd=0x20000000' 2>&1)
cb_alone_rc=$?
set -e
if [ "$cb_alone_rc" -eq 0 ] || ! printf '%s' "$cb_alone" | grep -q 'unresolved symbol "compute"'; then
  echo "  [fail] owner without the provider did not miss compute (exit $cb_alone_rc):" >&2
  printf '%s\n' "$cb_alone" >&2
  exit 1
fi
echo "  [ok] without the provider: unresolved symbol \"compute\" (exit $cb_alone_rc)"

echo "== callback execution (owner -> provider -> owner)"
cb=$("$AVM_PKG" --store "$STORE" load "$CB/callback.avm" \
  --policy "$POLICY" --base "$BASE" \
  --plan "$CB/plan.json" --for callback --key "$KEY" \
  --resolve 'Austral.Pervasive::trappingAdd=0x20000000' \
  --exec "$WORK/exec-image")
cb_got=$(word_of "$cb")
[ -n "$cb_got" ] || { echo "multi-cell.sh: no value in: $cb" >&2; exit 1; }
if [ "$cb_got" != 53 ]; then
  echo "  [fail] tick(42)=52 in the owner and +1 in the provider should be 53, got $cb_got" >&2
  printf '%s\n' "$cb" >&2
  exit 1
fi
echo "  [ok] provider's compute(42) called owner's tick and returned 53"

# ── x86_64: the same two linked images, captured for the other host ───────
#
# `cps2cell <in> <out> x86_64-unknown-linux-gnu` captures the text for the other
# architecture, so the linking question (does the owner's import of `double`
# resolve to the provider's image?) is asked of real x86_64 cells; only the run
# needs an emulator. The plan gets its own names because the store resolves a
# provider *by derivation id*: reusing `mathlib` would hand the loader the host
# cell that already holds that id.
x86_half() {
  local executor report got cb cb_got qemu
  X86=$WORK/x86_64
  # On an x86_64 host the page is native: no emulator and no cross std, which is
  # what lets a CI runner execute this half at all.
  case $(uname -m) in
    x86_64)
      rustc -O -o "$WORK/exec-image-x86_64" "$DIR/exec-image.rs" 2>"$WORK/x86-exec.err" || {
        echo "multi-cell.sh: could not build the x86_64 executor ($(cat "$WORK/x86-exec.err"))" >&2
        exit 1
      }
      executor=$WORK/exec-image-x86_64
      ;;
    *)
      qemu=${AVM_QEMU:-$(command -v qemu-x86_64 || true)}
      if [ -z "$qemu" ] && [ -x "$ROOT/../unfer/target/synth-tools/qemu-user/usr/bin/qemu-x86_64" ]; then
        qemu=$ROOT/../unfer/target/synth-tools/qemu-user/usr/bin/qemu-x86_64
      fi
      if [ -z "$qemu" ]; then
        echo "  note: no qemu-x86_64, so the x86_64 half is unmeasured here."
        echo "        (set AVM_QEMU, or run scripts/check-synthesis-verify in ../unfer,"
        echo "         which provisions one under target/synth-tools.)"
        return 0
      fi
      if ! rustc --target x86_64-unknown-linux-musl -O -C linker=rust-lld \
          -C link-self-contained=yes -o "$WORK/exec-image-x86_64" \
          "$DIR/exec-image.rs" 2>"$WORK/x86-exec.err"; then
        echo "  note: no static x86_64 build of the executor; the x86_64 half is unmeasured."
        echo "        (\`rustup target add x86_64-unknown-linux-musl\` installs the std it needs.)"
        return 0
      fi
      printf '#!/bin/sh\nexec %s %s "$@"\n' "$qemu" "$WORK/exec-image-x86_64" \
        > "$WORK/exec-x86_64.sh"
      chmod +x "$WORK/exec-x86_64.sh"
      executor=$WORK/exec-x86_64.sh
      ;;
  esac
  # The x86_64 executor's table is its own: 0x10 here, 0x80 on AArch64.
  local x86_mul
  x86_mul=$("$executor" --stubs | sed -n 's/^\(Austral\.Pervasive::trappingMultiply=0x[0-9a-f]*\)$/\1/p')
  [ -n "$x86_mul" ] || {
    echo "multi-cell.sh: the x86_64 executor's --stubs table has no trappingMultiply entry" >&2
    exit 1
  }
  mkdir -p "$X86"
  # `sources` are carried over unchanged: only the names differ, so the x86_64
  # derivations are separate ids over the same inputs.
  sed -e 's/"mathlib"/"mathlib-x86_64"/' -e 's/"doubleapp"/"doubleapp-x86_64"/' \
    "$WORK/plan.json" > "$X86/plan.json"
  if ! "$AVM_CPS2CELL" "$WORK/math.cps" "$X86/math.avce" x86_64-unknown-linux-gnu 2>"$X86/math.err" ||
     ! "$AVM_CPS2CELL" "$WORK/app.cps" "$X86/app.avce" x86_64-unknown-linux-gnu 2>"$X86/app.err"; then
    echo "  note: cps2cell cannot capture x86_64 ($(cat "$X86/math.err" "$X86/app.err")):"
    echo "        build the bridge with cranelift-codegen's \`x86\` feature; the x86_64"
    echo "        half is unmeasured."
    return 0
  fi
  "$AVM_PKG" --store "$STORE" build "$X86/math.avce" \
    --plan "$X86/plan.json" --for mathlib-x86_64 --sign "$SEED" \
    -o "$X86/mathlib.avm" >/dev/null
  "$AVM_PKG" --store "$STORE" build "$X86/app.avce" \
    --plan "$X86/plan.json" --for doubleapp-x86_64 --sign "$SEED" \
    -o "$X86/app.avm" >/dev/null
  report=$("$AVM_PKG" --store "$STORE" load "$X86/app.avm" \
    --policy "$POLICY" --base "$BASE" \
    --plan "$X86/plan.json" --for doubleapp-x86_64 \
    --key "$KEY" --resolve "$x86_mul" \
    --exec "$executor")
  got=$(word_of "$report")
  [ -n "$got" ] || { echo "multi-cell.sh: no value in: $report" >&2; exit 1; }
  if [ "$got" != 84 ]; then
    echo "  [fail] the x86_64 owner's double(42) should return 84, got $got" >&2
    printf '%s\n' "$report" >&2
    exit 1
  fi
  printf '%s' "$report" | grep -q "\"base\":\"$PROVIDER_BASE\"" ||
    { echo "  [fail] the x86_64 provider was not linked at $PROVIDER_BASE: $report" >&2; exit 1; }
  echo "  [ok] x86_64 cells: double(42) resolved in the provider image and returned 84"

  sed -e 's/"wave"/"wave-x86_64"/' -e 's/"callback"/"callback-x86_64"/' \
    "$CB/plan.json" > "$X86/cb-plan.json"
  if ! "$AVM_CPS2CELL" "$CB/wave.cps" "$X86/wave.avce" x86_64-unknown-linux-gnu 2>"$X86/wave.err" ||
     ! "$AVM_CPS2CELL" "$CB/owner.cps" "$X86/owner.avce" x86_64-unknown-linux-gnu 2>"$X86/owner.err"; then
    echo "  note: cps2cell cannot capture the callback pair for x86_64; unmeasured."
    return 0
  fi
  "$AVM_PKG" --store "$STORE" build "$X86/wave.avce" \
    --plan "$X86/cb-plan.json" --for wave-x86_64 --sign "$SEED" \
    -o "$X86/wave.avm" >/dev/null
  "$AVM_PKG" --store "$STORE" build "$X86/owner.avce" \
    --plan "$X86/cb-plan.json" --for callback-x86_64 --sign "$SEED" \
    -o "$X86/callback.avm" >/dev/null
  cb=$("$AVM_PKG" --store "$STORE" load "$X86/callback.avm" \
    --policy "$POLICY" --base "$BASE" \
    --plan "$X86/cb-plan.json" --for callback-x86_64 --key "$KEY" \
    --resolve 'Austral.Pervasive::trappingAdd=0x20000000' \
    --exec "$executor")
  cb_got=$(word_of "$cb")
  if [ "$cb_got" != 53 ]; then
    echo "  [fail] the x86_64 callback should return 53, got ${cb_got:-nothing}" >&2
    printf '%s\n' "$cb" >&2
    exit 1
  fi
  echo "  [ok] x86_64 callback: provider's compute(42) called the owner's tick and returned 53"
}

echo "== x86_64 execution (owner + provider captured for the other host)"
x86_half

echo
echo "store: $STORE   cells: $WORK/{mathlib,app}.avm and $CB/{wave,callback}.avm"
