#!/usr/bin/env bash
#
# Translate → verify → package → execute, end to end.
#
# Each pair in this directory is one Nix expression and the AustralVM module
# it was translated to. The script (1) has dnx-verify reduce both sides to
# their canonical DeltaNets and refuse any pair that is not equivalent (one
# pair, `precedence`, is a *declared* mismatch: the manifest requires it to
# differ), (2) turns each correct module into a signed `.avm` cell in a real
# avm-pkg store, under a derivation whose `sources` field is the verified Nix
# net digest, (3) hydrates every cell back out and compares it byte for byte,
# and (4) loads each cell through `avm-pkg load --exec` — the Cedar gate, the
# relocation and the sandboxed executor — and checks the value `main` returns
# against the Nix value. `precedence` is verified but never packaged: it is
# the control that shows the verifier reports a real mismatch.
#
# Requirements: dnx-verify (../dnx), avm-pkg + austral + cps2cell (this
# repo), rustc (for the executor). Paths can be overridden with DNX_VERIFY,
# AVM_PKG, AVM_AUSTRAL, AVM_CPS2CELL, AVM_NIXPKG_WORK, AVM_NIXPKG_STORE. The
# digest table is also written as TSV (AVM_NIXPKG_DIGESTS, default
# target/nix-pkg/digests.tsv), so a CI run's numbers are readable from its
# artifacts instead of only from the job log; when the runner sets
# GITHUB_STEP_SUMMARY the same table is appended there as markdown, which is
# the copy readable without downloading the artifact or the run's log.
#
#   examples/nix-pkg/run.sh
#
# `--digests-only` stops after the pair-digest table, which is computed from the
# pair *sources* by dnx-verify and needs neither `austral` nor the bridge. That
# is the mode CI runs before the bridge build, so a failed `make bridge` still
# leaves the table in the job summary and the annotation (`target/nix-pkg/
# digests.tsv` is what the artifact upload then picks up).
DIGESTS_ONLY=0
case ${1:-} in
  --digests-only) DIGESTS_ONLY=1 ;;
  "") ;;
  *) echo "usage: run.sh [--digests-only]" >&2; exit 64 ;;
esac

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
  echo "run.sh: no $what found (tried: $*)" >&2
  return 1
}

DNX_ROOT=${DNX_ROOT:-$(cd "$ROOT/.." && pwd)/dnx}
DNX_VERIFY=${DNX_VERIFY:-$(pick dnx-verify \
  "$DNX_ROOT/target/release/dnx-verify" \
  "$DNX_ROOT/target/debug/dnx-verify")}
# The three package/execute tools are resolved only in full mode: in
# `--digests-only` mode their absence (a bridge that did not build) is the
# normal case, not a reason to stop before the table.
if [ "$DIGESTS_ONLY" = 0 ]; then
  AVM_PKG=${AVM_PKG:-$(pick avm-pkg \
    "$ROOT/safestos/pkg/target/release/avm-pkg" \
    "$ROOT/safestos/pkg/target/debug/avm-pkg")}
  AVM_AUSTRAL=${AVM_AUSTRAL:-$(pick austral "$ROOT/austral")}
  AVM_CPS2CELL=${AVM_CPS2CELL:-$(pick cps2cell \
    "$ROOT/safestos/cranelift/target/release/cps2cell" \
    "$ROOT/safestos/cranelift/target/debug/cps2cell")}

  for tool in "$DNX_VERIFY" "$AVM_PKG" "$AVM_AUSTRAL" "$AVM_CPS2CELL"; do
    [ -x "$tool" ] || { echo "run.sh: not executable: $tool" >&2; exit 1; }
  done
else
  [ -x "$DNX_VERIFY" ] || { echo "run.sh: not executable: $DNX_VERIFY" >&2; exit 1; }
fi

WORK=${AVM_NIXPKG_WORK:-$ROOT/target/nix-pkg}
STORE=${AVM_NIXPKG_STORE:-$WORK/store}
# `init` also creates the prefix layout (PLAN_avm_pkg.md §11.2), and the
# profile default is `/usr/local`, which this script must not write to.
PREFIX=${AVM_NIXPKG_PREFIX:-$WORK/prefix}
SEED=${AVM_NIXPKG_SIGN_SEED:-1111111111111111111111111111111111111111111111111111111111111111}
POLICY=$ROOT/safestos/pkg/policies/allow.cedar

export LD_LIBRARY_PATH=$ROOT/safestos/cranelift/target/release${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
export AVM_AUSTRAL=${AVM_AUSTRAL:-} AVM_CPS2CELL=${AVM_CPS2CELL:-}

[ "$DIGESTS_ONLY" = 1 ] || mkdir -p "$WORK/cells" "$WORK/hydrated" "$WORK/negative"

# Packages, in build order. Keep in step with pairs.json (which also carries
# `precedence`, the declared mismatch that is never packaged).
names=(arith apply bool float let version sub mul nested not and multilet neg)
nix_file() { case $1 in
  arith) echo arith.nix ;; apply) echo apply.nix ;; bool) echo bool.nix ;;
  float) echo float.nix ;; let) echo let.nix ;; version) echo version.nix ;;
  sub) echo sub.nix ;; mul) echo mul.nix ;; nested) echo nested.nix ;;
  not) echo not.nix ;; and) echo and.nix ;; multilet) echo multilet.nix ;;
  neg) echo neg.nix ;; precedence) echo precedence.nix ;;
esac; }
aum_file() { case $1 in
  arith) echo Arith.aum ;; apply) echo Apply.aum ;; bool) echo BoolCheck.aum ;;
  float) echo FloatSum.aum ;; let) echo LetExpr.aum ;; version) echo Version.aum ;;
  sub) echo Sub.aum ;; mul) echo Mul.aum ;; nested) echo Add2.aum ;;
  not) echo Not.aum ;; and) echo And.aum ;; multilet) echo MultiLet.aum ;;
  neg) echo Neg.aum ;; precedence) echo Precedence.aum ;;
esac; }
# The value `main` must return. Int64/Bool are read from `rax=`; Float64 is
# carried as its IEEE bit pattern in the same word under the engine's
# one-word ABI, so the executor also prints `f64_bits=` and float is checked
# there.
expected() { case $1 in
  arith) echo 20 ;; apply) echo 42 ;; bool) echo 1 ;; let) echo 42 ;;
  version) echo 212 ;; sub) echo 6 ;; mul) echo 42 ;; nested) echo 7 ;;
  not) echo 0 ;; and) echo 1 ;; multilet) echo 3 ;; neg) echo -2 ;;
  float) echo 3.75 ;;
esac; }

# The digests come before the gate on purpose: when the pinned translator's
# encoding moves, the batch reports every pair as different and this table is
# what says which digest moved and to what, pair by pair, in the log.
echo "== digests (canonical nets, per pair)"
digest() { # name, side; print the digest, or `error` when it cannot compare
  local name=$1 side=$2 out d
  if [ "$side" = nix ]; then
    out=$("$DNX_VERIFY" nix-hash --file "$DIR/$(nix_file "$name")" --json 2>&1)
  else
    out=$("$DNX_VERIFY" austral-hash --file "$DIR/$(aum_file "$name")" --json 2>&1)
  fi
  d=$(printf '%s' "$out" |
    sed -n 's/.*"unf_hash":"\([0-9a-f]\{64\}\)".*/\1/p' | head -n1)
  printf '%s' "${d:-error}"
}
DIGESTS=${AVM_NIXPKG_DIGESTS:-$WORK/digests.tsv}
mkdir -p "$(dirname "$DIGESTS")"
# CI runs the digests as their own step before the bridge build, and then the
# full run below recomputes the same table. Publish only the first copy: a
# table already on disk is this job's digests step, already in the summary and
# the annotations, and a second identical block would only read as two runs.
had_table=0
[ -s "$DIGESTS" ] && had_table=1
printf 'pair\tnix\taustral\tequal\n' > "$DIGESTS"
for name in "${names[@]}" precedence; do
  nix_digest=$(digest "$name" nix)
  austral_digest=$(digest "$name" austral)
  printf '  %-10s nix=%s austral=%s\n' "$name" "$nix_digest" "$austral_digest"
  equal=no
  [ "$nix_digest" = "$austral_digest" ] && equal=yes
  printf '%s\t%s\t%s\t%s\n' "$name" "$nix_digest" "$austral_digest" "$equal" >> "$DIGESTS"
done
echo "  digest table: $DIGESTS"

# The artifact and the log are both gated in CI (a download, or admin rights for
# a failed run's log), so put the table where a reader already lands. Same rows
# as the TSV, read back from it — not a second computation that could disagree.
if [ "$had_table" = 0 ] && [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo '## nix-pkg pair digests'
    echo
    echo '| pair | nix | austral | equal |'
    echo '| --- | --- | --- | --- |'
    tail -n +2 "$DIGESTS" | while IFS=$'\t' read -r pair nix aus equal; do
      printf '| %s | `%s` | `%s` | %s |\n' "$pair" "$nix" "$aus" "$equal"
    done
  } >> "$GITHUB_STEP_SUMMARY"
fi

# The summary is still behind a GitHub session, while an annotation is readable
# anonymously (`check-runs/<id>/annotations`). Same rows, read back from the
# TSV again, one `pair=nix|austral|equal` per line (`%0A` is the annotation
# newline escape; a literal newline would end the workflow command).
if [ "$had_table" = 0 ] && [ -n "${GITHUB_ACTIONS:-}" ]; then
  rows=$(tail -n +2 "$DIGESTS" |
    awk -F'\t' '{printf "%s%s=%s|%s|%s", (NR>1?"%0A":""), $1, $2, $3, $4}')
  echo "::notice title=nix-pkg pair digests ($(( $(wc -l < "$DIGESTS") - 1 )) rows)::$rows"
fi

if [ "$DIGESTS_ONLY" = 1 ]; then
  echo "run.sh: --digests-only, stopping after the table"
  exit 0
fi

echo "== equivalence (dnx-verify, shared kernel UNF serializer)"
"$DNX_VERIFY" check --manifest "$DIR/pairs.json"

# Negative control: the verifier must report a real mismatch, not an error.
sed 's/41/42/' "$DIR/Apply.aum" > "$WORK/negative/Apply-42.aum"
set +e
"$DNX_VERIFY" check --nix-file "$DIR/apply.nix" \
  --austral-file "$WORK/negative/Apply-42.aum" >"$WORK/negative/report.txt" 2>&1
neg=$?
set -e
if [ "$neg" -ne 1 ]; then
  echo "  [fail] negative control expected exit 1 (different), got $neg" >&2
  cat "$WORK/negative/report.txt" >&2
  exit 1
fi
echo "  [ok] negative control: 41 -> 42 is reported different (exit 1)"

echo "== derivations (sources = the verified Nix net digest)"
plan=$WORK/plan.json
{
  printf '{ "derivations": [\n'
  first=1
  for name in "${names[@]}"; do
    digest=$("$DNX_VERIFY" nix-hash --file "$DIR/$(nix_file "$name")" --json |
      sed -n 's/.*"unf_hash":"\([0-9a-f]\{64\}\)".*/\1/p')
    [ -n "$digest" ] || { echo "run.sh: no unf_hash for $name" >&2; exit 1; }
    [ "$first" = 1 ] || printf ',\n'
    first=0
    printf '    { "name": "%s", "version": "1.0.0", "builder_symbol": "austral.translate",\n' "$name"
    printf '      "dependencies": [], "sources": ["%s"], "env_vars": [], "totality": "proven" }' "$digest"
  done
  printf '\n  ] }\n'
} > "$plan"

echo "== images (avm-pkg build: Austral source -> signed cell in the store)"
"$AVM_PKG" --store "$STORE" --prefix "$PREFIX" init >/dev/null
for name in "${names[@]}"; do
  aum=$DIR/$(aum_file "$name")
  out=$("$AVM_PKG" --store "$STORE" build "$aum" \
    --plan "$plan" --for "$name" --name "$name" --version 1.0.0 \
    --sign "$SEED" -o "$WORK/cells/$name.avm")
  identity=$(printf '%s' "$out" | sed -n 's/.*"identity":"\([0-9a-f]\{64\}\)".*/\1/p')
  drv=$(printf '%s' "$out" | sed -n 's/.*"drv_hash":"\([0-9a-f]\{64\}\)".*/\1/p')
  bytes=$(printf '%s' "$out" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
  [ -n "$identity" ] && [ -n "$drv" ] || { echo "run.sh: build output unparsed: $out" >&2; exit 1; }
  printf '  %-9s drv=%s  cell=%s (%s B)\n' "$name" "$drv" "$identity" "$bytes"

  "$AVM_PKG" --store "$STORE" get "$identity" -o "$WORK/hydrated/$name.avm" >/dev/null
  cmp -s "$WORK/cells/$name.avm" "$WORK/hydrated/$name.avm" ||
    { echo "run.sh: $name did not round-trip through the store" >&2; exit 1; }
done
echo "  [ok] all ${#names[@]} cells hydrated byte-identically"

echo "== execution (avm-pkg load --exec: gate, relocate, sandbox, call main)"
rustc -O -o "$WORK/exec-image" "$DIR/exec-image.rs"
for name in "${names[@]}"; do
  win=$(expected "$name")
  report=$("$AVM_PKG" --store "$STORE" load "$WORK/cells/$name.avm" \
    --policy "$POLICY" --base 0x10000000 \
    --resolve 'Austral.Pervasive::trappingAdd=0x20000000' \
    --resolve 'Austral.Pervasive::trappingMultiply=0x20000010' \
    --resolve 'au_fadd=0x20000020' --resolve 'au_fsub=0x20000040' \
    --resolve 'au_fmul=0x20000060' --resolve 'au_fdiv=0x20000080' \
    --resolve 'au_f64_add=0x20000020' --resolve 'au_f64_subtract=0x20000040' \
    --resolve 'au_f64_multiply=0x20000060' --resolve 'au_f64_divide=0x20000080' \
    --exec "$WORK/exec-image")
  if [ "$name" = float ]; then
    got=$(printf '%s' "$report" | grep -o 'f64_bits=[0-9.eE+-]*' | cut -d= -f2)
  else
    got=$(printf '%s' "$report" | sed -n 's/.*"stdout":"rax=\(-\{0,1\}[0-9]*\) f64_bits=.*/\1/p')
  fi
  [ -n "$got" ] || { echo "run.sh: $name produced no value in: $report" >&2; exit 1; }
  if [ "$got" != "$win" ]; then
    echo "  [fail] $name executed to $got, Nix value is $win" >&2
    printf '%s\n' "$report" >&2
    exit 1
  fi
  echo "  [ok]   $name executes to $got"
done

echo
echo "store: $STORE   plan: $plan   cells: $WORK/cells"
