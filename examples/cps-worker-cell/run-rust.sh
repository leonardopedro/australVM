#!/usr/bin/env bash
#
# A Rust object as a `.avm` cell, executed by `cps_worker` (U26).
#
# The CPS example in `run.sh` starts from Austral source. This one starts from
# a relocatable object an external toolchain produced — the first half of
# "Rust+`cap-std` modules compile to LFI `.avm` cells":
#
#   RustConst.rs
#     → rustc --emit=obj (a single `extern "C"` function, no relocations)
#     → avce-from-object (AVCE container: bodies, symdefs, imports, relocs)
#     → avm-pkg build (LFI verification, ML-DSA-65 signature, cold store)
#     → avm-pkg load (Cedar Execute, `link_cells`, image over a memfd)
#     → cps_worker --image (map the text, call `main`)
#
# and requires `main` to return 42.
#
# Branch protection follows the same opt-in as the CPS path. By default the
# object is *not* padded: an unpadded entry loads and runs with `bti=off`.
# With `AVM_LFI_BTI=1` the object is built with `-Z branch-protection=bti`
# (which needs `RUSTC_BOOTSTRAP=1`) and the run must report `bti=on`. A host
# that cannot enforce `PROT_BTI` degrades to `bti=off (requested but
# unavailable: <reason>)`; that is the explained gap, never a pass. This host's
# `/proc/cpuinfo` has no `bti` feature, so the default is unpadded here.
#
# The second half resolves an object's capability import. `RustCapRead.rs`
# calls `au_cap_read`; the translator records the undefined symbol as the
# cell's import, and `avm-pkg load --cap-read ADDR` resolves it to the worker's
# capability-read thunk while `--cap-root DIR` grants the root and `--cap-name
# TEXT` passes a host-allocated name. The run must return 11 (the file's
# length); a name the root does not hold returns -1; and a Cedar policy that
# withholds `Call:au_cap_read` is refused by name before any executor exists.
#
# A third object, `RustStr.rs`, names the file with its **own string
# literal**. rustc puts the literal in `.rodata` and refers to it with the
# `ADRP`/`ADD` pair, which the translator now carries as one data symbol in
# the cell (`data=1`, three relocations). The load is given no `--cap-name`:
# the name pointer is inside the mapped cell, which is what proves the data
# region reached the image.
#
# A fourth object, `RustPtrTable.rs`, is a **pointer table**: a `.rodata`
# array of `&str` whose entries are `R_AARCH64_PREL32` offsets. The table
# carries its own relocations, which the translator now applies (three data
# symbols, four relocations) and the cell entry reads `'a'` back through it.
#
# A fifth is the `x86_64` string literals, `RustStrX86.rs`: rustc emits
# `lea reg, [rip + .lit]` instead of `ADRP`/`ADD`, so the same data path is
# exercised through `R_X86_64_PC32`/`X86PCRel4`. It carries **two** literals, so
# the cell must hold two data symbols and patch two independent disp32 fields.
# It is translated, built and linked here, but executed only on an `x86_64`
# host — this aarch64 host reports that half as an explained gap, never as a
# pass.
#
# An executor that cannot start at all (a loader error naming the worker, e.g.
# a missing interpreter) is reported per executor step as `[gap]` as well, so
# the translation, cell build and executor-free link checks still measure on
# such a host; a cell that ran to the wrong value, or any other load refusal,
# stays a failure.
#
# Two negative controls bound the translator: an ELF that is not a relocatable
# object (the worker executable) is refused by name, and an object whose
# relocations a flat cell cannot express (`BadReloc.rs` reads a GOT-mediated
# extern static) is refused with the ELF relocation type.
#
#   examples/cps-worker-cell/run-rust.sh
#
# Requirements: rustc, avce-from-object, avm-pkg and cps_worker (this repo).
# Paths can be overridden with AVM_RUSTC, AVM_AVCE_FROM_OBJECT, AVM_PKG,
# AVM_CPS_WORKER and AVM_CELL_WORK. `AVM_EXEC` names the executor handed to
# `load --exec` (default the worker); a host whose hermetic root cannot run a
# checkout-linked binary can pass a wrapper without changing the worker under
# test, exactly as in `run.sh`.
#
set -euo pipefail

DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$DIR/../.." && pwd)

# Check a translation report's shape. The object's arch is the host's, so the
# fields after `arch=` are what is pinned; the two arch names are the ones the
# translator knows. A count that legitimately differs by arch is passed in by
# the caller, measured on each side rather than assumed equal.
expect_translation() { # label, expected fields after `arch=`, report
  local label=$1 expected=$2 report=$3
  case $report in
    *"arch=aarch64 $expected"* | *"arch=x86_64 $expected"*) return 0 ;;
  esac
  printf '  [fail] %s: expected "%s" for aarch64 or x86_64, got: %s\n' \
    "$label" "$expected" "$report" >&2
  return 1
}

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
  echo "run-rust.sh: no $what found (tried: $*)" >&2
  return 1
}

# Run one load with the executor and check the entry's x0. A load that fails
# because the executor cannot start (the host's loader names the worker) is an
# explained gap: the stages that need no executor still measure, and the gap is
# never read as a pass. A cell that ran to the wrong value, or a load refused
# for any other reason, is still a failure.
LOAD_REPORT=
LOAD_GAP=0
expect_x0() { # expected label, then the load arguments
  local expected=$1 label=$2
  shift 2
  local report status value
  set +e
  report=$("$AVM_PKG" --store "$WORK/store" load "$@" --exec "$AVM_EXEC" 2>&1)
  status=$?
  set -e
  case $report in
    *"$AVM_EXEC"*"cannot execute"*|*"$AVM_EXEC"*"required file not found"*|*"Exec format error"*)
      if [ "$status" -ne 0 ]; then
        printf '  [gap] %s: the executor cannot start on this host (%s)\n' \
          "$label" "$(printf '%s\n' "$report" | head -1)"
        LOAD_REPORT=
        LOAD_GAP=1
        return 0
      fi
      ;;
  esac
  if [ "$status" -ne 0 ]; then
    printf '  [fail] %s: the load failed (exit %s)\n%s\n' \
      "$label" "$status" "$report" >&2
    return 1
  fi
  value=$(printf '%s' "$report" | grep -o 'x0=-\{0,1\}[0-9]*' | head -1 | cut -d= -f2)
  if [ -z "$value" ]; then
    printf '  [fail] %s: the load report carries no x0: %s\n' "$label" "$report" >&2
    return 1
  fi
  if [ "$value" != "$expected" ]; then
    printf '  [fail] %s: the cell executed to %s, expected %s\n%s\n' \
      "$label" "$value" "$expected" "$report" >&2
    return 1
  fi
  LOAD_REPORT=$report
  LOAD_GAP=0
  printf '  [ok] %s: x0=%s\n' "$label" "$value"
}

AVM_RUSTC=${AVM_RUSTC:-$(pick rustc "$(command -v rustc || true)")}
AVM_AVCE_FROM_OBJECT=${AVM_AVCE_FROM_OBJECT:-$(pick avce-from-object \
  "$ROOT/safestos/pkg/target/release/avce-from-object" \
  "$ROOT/safestos/pkg/target/debug/avce-from-object")}
AVM_PKG=${AVM_PKG:-$(pick avm-pkg \
  "$ROOT/safestos/pkg/target/release/avm-pkg" \
  "$ROOT/safestos/pkg/target/debug/avm-pkg")}
AVM_CPS_WORKER=${AVM_CPS_WORKER:-$(pick cps_worker \
  "$ROOT/safestos/cranelift/target/release/cps_worker" \
  "$ROOT/safestos/cranelift/target/debug/cps_worker")}
AVM_EXEC=${AVM_EXEC:-$AVM_CPS_WORKER}

WORK=${AVM_CELL_WORK:-$ROOT/target/cps-worker-cell-rust}
SEED=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
ALLOW=$ROOT/safestos/pkg/policies/allow.cedar
DENY_CALL=$DIR/deny-call-cap-read.cedar

HOST_ARCH=$(uname -m)
# On x86_64 the default PIC model routes the extern through the GOT
# (`R_X86_64_GOTPCRELX`), which a flat cell does not apply. The capability
# fixtures are position-dependent (their cell is linked at `--base`), so they
# are built with the static model there; aarch64 keeps the toolchain default
# and every recorded shape it already had.
x86_static_args=()
[ "$HOST_ARCH" = x86_64 ] && x86_static_args=(-C relocation-model=static)

rm -rf "$WORK"
mkdir -p "$WORK"

echo "== compile (rustc --emit=obj)"
rustc_args=(--edition 2021 --crate-type=lib -C panic=abort -C opt-level=2 --emit=obj)
if [ "${AVM_LFI_BTI:-}" = 1 ]; then
  # `-Z branch-protection=bti` is nightly-gated and changes the ABI; the std
  # this object does not use is built without it, hence the explicit
  # acknowledgement. This is the same posture the bridge takes for CPS cells.
  export RUSTC_BOOTSTRAP=1
  rustc_args+=(-Z branch-protection=bti -Cunsafe-allow-abi-mismatch=branch-protection)
fi
"$AVM_RUSTC" "${rustc_args[@]}" -o "$WORK/RustConst.o" "$DIR/RustConst.rs"
echo "  [ok] RustConst.o ($(stat -c%s "$WORK/RustConst.o") B)"

echo "== translate (avce-from-object)"
report=$("$AVM_AVCE_FROM_OBJECT" "$WORK/RustConst.o" -o "$WORK/RustConst.avce")
printf '  %s\n' "$report"
expect_translation "the object did not translate to one import-free body" \
  "functions=1 data=0 imports=0 relocations=0" "$report" || exit 1

echo "== build (avm-pkg build)"
"$AVM_PKG" --store "$WORK/store" --prefix "$WORK/prefix" init >/dev/null
drv=$(sha256sum "$WORK/RustConst.avce" | cut -d' ' -f1)
build=$("$AVM_PKG" --store "$WORK/store" build "$WORK/RustConst.avce" \
  --sign "$SEED" --drv "$drv" --name rust-const --version 1.0.0 \
  -o "$WORK/rust-const.avm")
bytes=$(printf '%s' "$build" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
[ -n "$bytes" ] || { echo "run-rust.sh: build output unparsed: $build" >&2; exit 1; }
echo "  [ok] rust-const.avm ($bytes B), drv=$drv"

echo "== execute (avm-pkg load --exec cps_worker)"
expect_x0 42 "main returned through cps_worker" "$WORK/rust-const.avm" \
  --policy "$ALLOW" --base 0x10000000
report=$LOAD_REPORT

if [ "$LOAD_GAP" = 1 ]; then
  echo "  [gap] the bti posture is not measured: the entry did not run"
elif [ "${AVM_LFI_BTI:-}" = 1 ]; then
  case $report in
    *"bti=on"*) echo "  [ok] the padded entry ran under PROT_BTI" ;;
    *"bti=off (requested but unavailable: "*)
      echo "  [ok] the padded entry ran, BTI degraded with a reported reason (explained gap, not a pass)" ;;
    *)
      echo "  [fail] AVM_LFI_BTI=1 but the run neither reported bti=on nor a degradation reason" >&2
      printf '%s\n' "$report" >&2
      exit 1
      ;;
  esac
else
  case $report in
    *"bti=off"*) echo "  [ok] unpadded entry ran with bti=off (no opt-in)" ;;
    *)
      echo "  [fail] the default posture reported something other than bti=off" >&2
      printf '%s\n' "$report" >&2
      exit 1
      ;;
  esac
fi

echo "== capability import (a Rust object resolved to the host handle)"
"$AVM_RUSTC" "${rustc_args[@]}" "${x86_static_args[@]}" -o "$WORK/RustCapRead.o" "$DIR/RustCapRead.rs"
echo "  [ok] RustCapRead.o ($(stat -c%s "$WORK/RustCapRead.o") B)"
report=$("$AVM_AVCE_FROM_OBJECT" "$WORK/RustCapRead.o" -o "$WORK/RustCapRead.avce")
printf '  %s\n' "$report"
expect_translation "the capability call did not translate to one import" \
  "functions=1 data=0 imports=1 relocations=1" "$report" || exit 1
capdrv=$(sha256sum "$WORK/RustCapRead.avce" | cut -d' ' -f1)
build=$("$AVM_PKG" --store "$WORK/store" build "$WORK/RustCapRead.avce" \
  --sign "$SEED" --drv "$capdrv" --name rust-cap-read --version 1.0.0 \
  -o "$WORK/rust-cap-read.avm")
bytes=$(printf '%s' "$build" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
[ -n "$bytes" ] || { echo "run-rust.sh: build output unparsed: $build" >&2; exit 1; }
echo "  [ok] rust-cap-read.avm ($bytes B), drv=$capdrv"

# The import's address is the one flag: `--cap-read` puts `au_cap_read` in the
# runtime symbol table and forwards the same address to the executor, which
# installs the trampoline there. `--cap-root` is the capability handle the
# entry receives (as index 0), bound into the executor's root as well.
CAP_READ=0x10400000
mkdir -p "$WORK/caproot"
printf 'hello world' > "$WORK/caproot/probe.txt"
caproot=$(realpath "$WORK/caproot")
expect_x0 11 "probe.txt read through the host" "$WORK/rust-cap-read.avm" \
  --policy "$ALLOW" --base 0x10000000 \
  --cap-read "$CAP_READ" --cap-root "$caproot" --cap-name probe.txt

expect_x0 -1 "a missing name was refused" "$WORK/rust-cap-read.avm" \
  --policy "$ALLOW" --base 0x10000000 \
  --cap-read "$CAP_READ" --cap-root "$caproot" --cap-name missing.txt

echo "== data region (a Rust string literal read from the cell)"
# The name is this object's own `.rodata` literal, so the ADRP/ADD pair is a
# data-section relocation the cell now carries (`data=1`). The pointer the
# entry passes to `au_cap_read` therefore names bytes inside the mapped cell,
# not a host allocation: no `--cap-name` is given to the loader.
"$AVM_RUSTC" "${rustc_args[@]}" "${x86_static_args[@]}" -o "$WORK/RustStr.o" "$DIR/RustStr.rs"
echo "  [ok] RustStr.o ($(stat -c%s "$WORK/RustStr.o") B)"
report=$("$AVM_AVCE_FROM_OBJECT" "$WORK/RustStr.o" -o "$WORK/RustStr.avce")
printf '  %s\n' "$report"
# aarch64 carries ADRP+ADD for the literal; the x86 `lea` is one disp32.
str_relocations=3
[ "$HOST_ARCH" = x86_64 ] && str_relocations=2
expect_translation "the string literal did not translate to one data symbol" \
  "functions=1 data=1 imports=1 relocations=$str_relocations" "$report" || exit 1
strdrv=$(sha256sum "$WORK/RustStr.avce" | cut -d' ' -f1)
build=$("$AVM_PKG" --store "$WORK/store" build "$WORK/RustStr.avce" \
  --sign "$SEED" --drv "$strdrv" --name rust-str --version 1.0.0 \
  -o "$WORK/rust-str.avm")
bytes=$(printf '%s' "$build" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
[ -n "$bytes" ] || { echo "run-rust.sh: build output unparsed: $build" >&2; exit 1; }
echo "  [ok] rust-str.avm ($bytes B), drv=$strdrv"
expect_x0 11 "probe.txt named by the cell's .rodata literal" "$WORK/rust-str.avm" \
  --policy "$ALLOW" --base 0x10000000 \
  --cap-read "$CAP_READ" --cap-root "$caproot"

echo "== data relocations (a pointer table in .rodata)"
# The array entries are relative offsets between two data symbols, so this
# exercises a carried section's *own* relocations rather than a function's
# reference to a blob.
"$AVM_RUSTC" "${rustc_args[@]}" -o "$WORK/RustPtrTable.o" "$DIR/RustPtrTable.rs"
echo "  [ok] RustPtrTable.o ($(stat -c%s "$WORK/RustPtrTable.o") B)"
report=$("$AVM_AVCE_FROM_OBJECT" "$WORK/RustPtrTable.o" -o "$WORK/RustPtrTable.avce")
printf '  %s\n' "$report"
# The three PREL32 entries plus the entry's reference on aarch64; x86_64's
# RIP-relative table needs three in total (`R_X86_64_PC32` each).
table_relocations=4
[ "$HOST_ARCH" = x86_64 ] && table_relocations=3
expect_translation "the pointer table did not translate to three data symbols" \
  "functions=1 data=3 imports=0 relocations=$table_relocations" "$report" || exit 1
tabdrv=$(sha256sum "$WORK/RustPtrTable.avce" | cut -d' ' -f1)
build=$("$AVM_PKG" --store "$WORK/store" build "$WORK/RustPtrTable.avce" \
  --sign "$SEED" --drv "$tabdrv" --name rust-ptr-table --version 1.0.0 \
  -o "$WORK/rust-ptr-table.avm")
bytes=$(printf '%s' "$build" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
[ -n "$bytes" ] || { echo "run-rust.sh: build output unparsed: $build" >&2; exit 1; }
echo "  [ok] rust-ptr-table.avm ($bytes B), drv=$tabdrv"
expect_x0 97 "NAMES[0] read through the table" "$WORK/rust-ptr-table.avm" \
  --policy "$ALLOW" --base 0x10000000

echo "== x86_64 PC-relative data (two string literals through lea)"
# The `x86_64` core is not installed for the host target here, so the object
# is built for the one `x86_64` core the toolchain carries. It is a plain
# SysV `ET_REL` object with no C-library dependency; only `.text` and
# `.rodata` reach the cell.
x86_target=x86_64-linux-android
x86_libdir=$("$AVM_RUSTC" --print target-libdir --target "$x86_target" 2>/dev/null || true)
if [ -z "$x86_libdir" ] || ! ls "$x86_libdir"/libcore*.rlib >/dev/null 2>&1; then
  echo "  [gap] no x86_64 core for rustc (target $x86_target); the PC-relative data path is not measured"
else
  "$AVM_RUSTC" --edition 2021 --crate-type=lib -C panic=abort -C opt-level=2 \
    --target "$x86_target" --emit=obj -o "$WORK/RustStrX86.o" "$DIR/RustStrX86.rs"
  echo "  [ok] RustStrX86.o ($(stat -c%s "$WORK/RustStrX86.o") B, $x86_target)"
  report=$("$AVM_AVCE_FROM_OBJECT" "$WORK/RustStrX86.o" -o "$WORK/RustStrX86.avce")
  printf '  %s\n' "$report"
  case $report in
    *"arch=x86_64 functions=1 data=2 imports=0 relocations=2"*) ;;
    *)
      echo "  [fail] the x86_64 literals did not become two PC-relative data symbols" >&2
      exit 1
      ;;
  esac
  x86drv=$(sha256sum "$WORK/RustStrX86.avce" | cut -d' ' -f1)
  build=$("$AVM_PKG" --store "$WORK/store" build "$WORK/RustStrX86.avce" \
    --sign "$SEED" --drv "$x86drv" --name rust-str-x86 --version 1.0.0 \
    -o "$WORK/rust-str-x86.avm")
  case $build in
    *'"arch":"x86_64"'*) ;;
    *)
      echo "  [fail] the cell did not record arch=x86_64: $build" >&2
      exit 1
      ;;
  esac
  bytes=$(printf '%s' "$build" | sed -n 's/.*"cell_bytes":\([0-9]*\).*/\1/p')
  [ -n "$bytes" ] || { echo "run-rust.sh: build output unparsed: $build" >&2; exit 1; }
  echo "  [ok] rust-str-x86.avm ($bytes B), drv=$x86drv"
  # Linking resolves the data symbol and patches the disp32; it needs no
  # executor and no x86_64 host.
  report=$("$AVM_PKG" --store "$WORK/store" load "$WORK/rust-str-x86.avm" \
    --policy "$ALLOW" --base 0x10000000)
  case $report in
    *'"symbols":3'*'"spawned":false'*) ;;
    *)
      echo "  [fail] the x86_64 cell did not link its literals: $report" >&2
      exit 1
      ;;
  esac
  echo "  [ok] linked without an executor: both PC32 fields name .rodata symbols"
  if [ "$HOST_ARCH" = x86_64 ]; then
    expect_x0 158 "both literals read through lea" "$WORK/rust-str-x86.avm" \
      --policy "$ALLOW" --base 0x10000000
  else
    echo "  [gap] not executed: this host is $HOST_ARCH, and cps_worker is host-native"
  fi
fi

echo "== negative control (the import is gated by name)"
set +e
denied=$("$AVM_PKG" --store "$WORK/store" load "$WORK/rust-cap-read.avm" \
  --policy "$DENY_CALL" --base 0x10000000 \
  --cap-read "$CAP_READ" --cap-root "$caproot" --cap-name probe.txt \
  --exec "$AVM_EXEC" 2>&1)
status=$?
set -e
if [ "$status" -eq 0 ]; then
  echo "  [fail] deny-call-cap-read.cedar permitted the load: $denied" >&2
  exit 1
fi
case $denied in
  *"EPERM"*"Call:au_cap_read"*) ;;
  *)
    echo "  [fail] the refusal does not name Call:au_cap_read: $denied" >&2
    exit 1
    ;;
esac
case $denied in
  *"entry="*)
    echo "  [fail] an executor ran despite the denied import: $denied" >&2
    exit 1
    ;;
esac
echo "  [ok] Call:au_cap_read denied by name (exit $status), before any executor"

echo "== negative control (a linked ELF is refused by name)"
set +e
refused=$("$AVM_AVCE_FROM_OBJECT" "$AVM_CPS_WORKER" -o "$WORK/never.avce" 2>&1)
status=$?
set -e
if [ "$status" -eq 0 ] || [ -e "$WORK/never.avce" ]; then
  echo "  [fail] the translator accepted an executable: $refused" >&2
  exit 1
fi
case $refused in
  *"ET_REL"*) ;;
  *)
    echo "  [fail] the refusal does not name ET_REL: $refused" >&2
    exit 1
    ;;
esac
echo "  [ok] a linked ELF was refused (exit $status)"

echo "== negative control (an unsupported relocation is refused)"
"$AVM_RUSTC" "${rustc_args[@]}" -o "$WORK/BadReloc.o" "$DIR/BadReloc.rs"
set +e
refused=$("$AVM_AVCE_FROM_OBJECT" "$WORK/BadReloc.o" -o "$WORK/never-bad.avce" 2>&1)
status=$?
set -e
if [ "$status" -eq 0 ] || [ -e "$WORK/never-bad.avce" ]; then
  echo "  [fail] the translator accepted an unsupported relocation: $refused" >&2
  exit 1
fi
case $refused in
  *"ELF relocation type"*"not one the cell linker applies"*) ;;
  *)
    echo "  [fail] the refusal does not name the relocation type: $refused" >&2
    exit 1
    ;;
esac
echo "  [ok] an unsupported relocation was refused (exit $status)"

echo
echo "object: $WORK/RustConst.o   cell: $WORK/rust-const.avm   store: $WORK/store"
echo "object: $WORK/RustCapRead.o  cell: $WORK/rust-cap-read.avm"
echo "object: $WORK/RustStr.o      cell: $WORK/rust-str.avm"
echo "object: $WORK/RustPtrTable.o cell: $WORK/rust-ptr-table.avm"
echo "object: $WORK/RustStrX86.o  cell: $WORK/rust-str-x86.avm"
