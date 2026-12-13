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
#   examples/nix-pkg/run.sh --x86-only
#
# `--x86-only` measures the x86_64 half on a machine with no `../dnx`: the
# equivalence and digest stages are `dnx-verify`'s, so they are skipped and said
# to be skipped, and the cells are built from the Austral sources under a local
# plan whose `sources` are those files' own sha256 (`scripts/check-nix-pkg-x86`
# runs this mode as a check). It needs `avm-pkg`, `austral` and `cps2cell`, and
# an x86_64 host or an emulator + the musl std.
#
# `--digests-only` stops after the pair-digest table, which is computed from the
# pair *sources* by dnx-verify and needs neither `austral` nor the bridge. That
# is the mode CI runs before the bridge build, so a failed `make bridge` still
# leaves the table in the job summary and the annotation (`target/nix-pkg/
# digests.tsv` is what the artifact upload then picks up).
DIGESTS_ONLY=0
X86_ONLY=0
case ${1:-} in
  --digests-only) DIGESTS_ONLY=1 ;;
  --x86-only) X86_ONLY=1 ;;
  "") ;;
  *) echo "usage: run.sh [--digests-only|--x86-only]" >&2; exit 64 ;;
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
# `--x86-only` exists so the other host's path can be measured by a machine that
# has no `../dnx` checkout: it links and executes the same x86_64 cells, and
# makes no equivalence claim (the digests above come from `dnx-verify`, and a
# substitute that hashed files itself would be a second opinion, not the same
# one).
if [ "$X86_ONLY" = 0 ]; then
  DNX_VERIFY=${DNX_VERIFY:-$(pick dnx-verify \
    "$DNX_ROOT/target/release/dnx-verify" \
    "$DNX_ROOT/target/debug/dnx-verify")}
else
  DNX_VERIFY=
fi
# The three package/execute tools are resolved only in full mode: in
# `--digests-only` mode their absence (a bridge that did not build) is the
# normal case, not a reason to stop before the table.
if [ "$DIGESTS_ONLY" = 0 ] || [ "$X86_ONLY" = 1 ]; then
  AVM_PKG=${AVM_PKG:-$(pick avm-pkg \
    "$ROOT/safestos/pkg/target/release/avm-pkg" \
    "$ROOT/safestos/pkg/target/debug/avm-pkg")}
  AVM_AUSTRAL=${AVM_AUSTRAL:-$(pick austral "$ROOT/austral")}
  AVM_CPS2CELL=${AVM_CPS2CELL:-$(pick cps2cell \
    "$ROOT/safestos/cranelift/target/release/cps2cell" \
    "$ROOT/safestos/cranelift/target/debug/cps2cell")}

  for tool in "$AVM_PKG" "$AVM_AUSTRAL" "$AVM_CPS2CELL"; do
    [ -x "$tool" ] || { echo "run.sh: not executable: $tool" >&2; exit 1; }
  done
  if [ "$X86_ONLY" = 0 ]; then
    [ -x "$DNX_VERIFY" ] || { echo "run.sh: not executable: $DNX_VERIFY" >&2; exit 1; }
  fi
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
# The value `main` must return. Float64 is carried as its IEEE bit pattern in
# the same one-word ABI as an Int64, so `expected_word` below packs it.
expected() { case $1 in
  arith) echo 20 ;; apply) echo 42 ;; bool) echo 1 ;; let) echo 42 ;;
  version) echo 212 ;; sub) echo 6 ;; mul) echo 42 ;; nested) echo 7 ;;
  not) echo 0 ;; and) echo 1 ;; multilet) echo 3 ;; neg) echo -2 ;;
  float) echo 3.75 ;;
esac; }
# The one word the ABI carries (`x0=` on AArch64, `rax=` on x86_64). A Float64
# result *is* its IEEE bit pattern in that word, so the float case compares the
# packed bits rather than a decimal reading (each executor prints `f64_bits=`
# differently — hex on one, decimal on the other).
word_of() { # the report's one-word ABI value: `x0=` on AArch64, `rax=` on x86_64
  printf '%s' "$1" | sed -n 's/.*"stdout":"\([^"]*\)\(x0\|rax\)=\(-\{0,1\}[0-9]*\).*/\3/p'
}
expected_word() { # name
  if [ "$1" = float ]; then
    python3 -c 'import struct,sys;print(int.from_bytes(struct.pack("<d", float(sys.argv[1])), "little"))' \
      "$(expected "$1")"
  else
    expected "$1"
  fi
}

# The helper addresses the loader patches call sites with. `exec-image.rs` kept
# its first five offsets, and every comparison sits at the same address as on
# AArch64, so one list serves both hosts.
resolve_args=(
  --resolve 'Austral.Pervasive::trappingAdd=0x20000000'
  --resolve 'Austral.Pervasive::trappingMultiply=0x20000010'
  --resolve 'au_fadd=0x20000020' --resolve 'au_fsub=0x20000040'
  --resolve 'au_fmul=0x20000060' --resolve 'au_fdiv=0x20000080'
  --resolve 'au_f64_add=0x20000020' --resolve 'au_f64_subtract=0x20000040'
  --resolve 'au_f64_multiply=0x20000060' --resolve 'au_f64_divide=0x20000080'
)

# The x86_64 half: capture each pair's cell for the other architecture, link it
# in the store, and execute it — natively where this is an x86_64 host, through
# `qemu-x86_64` otherwise. Both `--x86-only` and the full run use this one
# function, so the mode that can run without `dnx-verify` measures the same code
# the full run does.
#
# `cps2cell <in> <out> x86_64-unknown-linux-gnu` captures text for the other
# architecture, so these are real x86_64 cells; only the run needs an emulator.
# The executor is linked statically because this host has no x86_64 libc.
x86_64_half() {
  local name cps drv report got
  local qemu executor host_kind
  local native=0
  case $(uname -m) in x86_64) native=1 ;; esac
  if [ "$native" = 1 ]; then
    # A native x86_64 host runs the page as it is: no emulator, no cross std.
    rustc -O -o "$WORK/exec-image-x86_64" "$DIR/exec-image.rs" 2>"$WORK/x86-exec.err" || {
      echo "run.sh: could not build the x86_64 executor ($(cat "$WORK/x86-exec.err"))" >&2
      exit 1
    }
    executor=$WORK/exec-image-x86_64
    host_kind="natively"
  else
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
    # The host has no x86_64 libc, so the executor is linked statically.
    if ! rustc --target x86_64-unknown-linux-musl -O -C linker=rust-lld \
        -C link-self-contained=yes -o "$WORK/exec-image-x86_64" \
        "$DIR/exec-image.rs" 2>"$WORK/x86-exec.err"; then
      echo "  note: no static x86_64 build of the executor; the x86_64 half is unmeasured."
      echo "        (\`rustup target add x86_64-unknown-linux-musl\` installs the std it needs.)"
      return 0
    fi
    # `load --exec` spawns the program it is given, so the wrapper is what puts the
    # emulator in front of the x86_64 executor.
    printf '#!/bin/sh\nexec %s %s "$@"\n' "$qemu" "$WORK/exec-image-x86_64" \
      > "$WORK/exec-x86_64.sh"
    chmod +x "$WORK/exec-x86_64.sh"
    executor=$WORK/exec-x86_64.sh
    host_kind="under qemu"
  fi
  mkdir -p "$WORK/x86_64"
  for name in "${names[@]}"; do
    cps=$WORK/x86_64/$name.cps
    "$AVM_AUSTRAL" compile "$DIR/$(aum_file "$name")" \
      --target-type=c --no-entrypoint --output="$WORK/x86_64/$name.c" \
      --use-cps-jit --allow-all --emit-cps="$cps" >/dev/null 2>&1
    if ! "$AVM_CPS2CELL" "$cps" "$WORK/x86_64/$name.avce" \
        x86_64-unknown-linux-gnu 2>"$WORK/x86_64/$name.err"; then
      echo "  note: cps2cell cannot capture x86_64 ($(cat "$WORK/x86_64/$name.err")):"
      echo "        build the bridge with cranelift-codegen's \`x86\` feature; the"
      echo "        x86_64 half is unmeasured."
      return 0
    fi
    # The derivation id the plan resolves, so the x86_64 cell is the same
    # derivation as its host counterpart rather than a second identity.
    drv=$("$AVM_PKG" drv-hash "$plan" "$name" |
      sed -n 's/.*"target":"\([0-9a-f]\{64\}\)".*/\1/p')
    [ -n "$drv" ] || { echo "run.sh: no derivation id for $name" >&2; exit 1; }
    "$AVM_PKG" --store "$STORE" build "$WORK/x86_64/$name.avce" \
      --drv "$drv" --name "$name" --version 1.0.0 --sign "$SEED" \
      -o "$WORK/x86_64/$name.avm" >/dev/null
    report=$("$AVM_PKG" --store "$STORE" load "$WORK/x86_64/$name.avm" \
      --policy "$POLICY" --base 0x10000000 "${resolve_args[@]}" \
      --exec "$executor")
    got=$(word_of "$report")
    [ -n "$got" ] || { echo "run.sh: $name produced no value in: $report" >&2; exit 1; }
    if [ "$got" != "$(expected_word "$name")" ]; then
      echo "  [fail] $name executed to $got on x86_64, Nix value is $(expected "$name")" >&2
      printf '%s\n' "$report" >&2
      exit 1
    fi
    echo "  [ok]   $name executes to $got (x86_64 cell, $host_kind)"
  done
}

# `--x86-only`: the pair digests, the equivalence check and the host execution
# above all need `dnx-verify` (or a host cell to compare against), so this mode
# starts from the Austral sources instead. The plan is local and says so: its
# `sources` are the source files' own sha256, which is an identity for the build,
# not the verified Nix net digest.
if [ "$X86_ONLY" = 1 ]; then
  echo "== x86_64-only mode (no dnx-verify: equivalence and digests are not measured here)"
  plan=$WORK/plan.local.json
  {
    printf '{ "derivations": [\n'
    first=1
    for name in "${names[@]}"; do
      digest=$(sha256sum "$DIR/$(aum_file "$name")" | cut -d' ' -f1)
      [ "$first" = 1 ] || printf ',\n'
      first=0
      printf '    { "name": "%s", "version": "1.0.0", "builder_symbol": "austral.translate",\n' "$name"
      printf '      "dependencies": [], "sources": ["%s"], "env_vars": [], "totality": "proven" }' "$digest"
    done
    printf '\n  ] }\n'
  } > "$plan"
  "$AVM_PKG" --store "$STORE" --prefix "$PREFIX" init >/dev/null
  echo "== execution (the same pairs, captured for x86_64)"
  x86_64_half
  echo
  echo "store: $STORE   plan: $plan   cells: $WORK/x86_64"
  exit 0
fi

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
# The executor is per-architecture; the two files map the same stub names, and
# the arithmetic offsets this script resolves are identical in both tables, so
# one resolve list serves either host.
case $(uname -m) in
  x86_64) EXEC_SRC=exec-image.rs ;;
  aarch64|arm64) EXEC_SRC=exec-image-aarch64.rs ;;
  *) echo "run.sh: no executor for $(uname -m)" >&2; exit 1 ;;
esac
rustc -O -o "$WORK/exec-image" "$DIR/$EXEC_SRC"
for name in "${names[@]}"; do
  win=$(expected "$name")
  report=$("$AVM_PKG" --store "$STORE" load "$WORK/cells/$name.avm" \
    --policy "$POLICY" --base 0x10000000 "${resolve_args[@]}" \
    --exec "$WORK/exec-image")
  want=$(expected_word "$name")
  got=$(word_of "$report")
  [ -n "$got" ] || { echo "run.sh: $name produced no value in: $report" >&2; exit 1; }
  if [ "$got" != "$want" ]; then
    echo "  [fail] $name executed to $got, Nix value is $win ($want as a word)" >&2
    printf '%s\n' "$report" >&2
    exit 1
  fi
  if [ "$name" = float ]; then
    echo "  [ok]   $name executes to $got (the bits of $win)"
  else
    echo "  [ok]   $name executes to $got"
  fi
done

echo "== x86_64 execution (the same pairs, captured for the other host)"
x86_64_half

echo
echo "store: $STORE   plan: $plan   cells: $WORK/cells"
