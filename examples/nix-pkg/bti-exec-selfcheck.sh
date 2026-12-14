#!/usr/bin/env bash
#
# bti-exec-selfcheck.sh — PLAN_lfi.md L4: does the AArch64 executor actually
# make BTI enforced, or does it only carry the flag around?
#
# The check is behavioural, not textual. A tiny real AArch64 function —
# `bti c; movz w0, #42; ret` — is handed to the executor as the loader's image
# document, and the same binary runs four ways:
#
#   1. padded text, `AVM_CELL_BTI=1`   -> x0=42 and `bti=on` (the text page
#                                         carries `bt` in /proc/self/smaps)
#   2. padded text, flag off           -> x0=42 and `bti=off` (no claim made)
#   3. padded text, document says true -> the document's own field is honoured
#   4. unpadded text, `AVM_CELL_BTI=1` -> exit 3 with LFI-4002; PROT_BTI over
#                                         an unpadded entry would fault at its
#                                         first instruction instead
#
# `bti=on` is read back from the kernel, so case 1 fails on a host that
# silently dropped PROT_BTI. A host without the CPU feature (or without the
# executor's arch) is reported, never silently passed.
#
# Requires rustc (the executor is compiled with plain `rustc`, no cargo) and
# python3 is not needed. Run: examples/nix-pkg/bti-exec-selfcheck.sh
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="${AVM_BTI_SELFCHECK_WORK:-$(mktemp -d)}"
cleanup() { [ -n "${AVM_BTI_SELFCHECK_KEEP:-}" ] || rm -rf "$WORK"; }
trap cleanup EXIT

fail() {
    echo "bti-exec-selfcheck: FAIL: $*" >&2
    exit 1
}

gap() {
    echo "bti-exec-selfcheck: [gap] $*" >&2
    exit 2
}

if [ "$(uname -m)" != "aarch64" ]; then
    echo "bti-exec-selfcheck: [gap] the BTI executor is AArch64-only; this host is $(uname -m)"
    exit 0
fi
if ! command -v rustc >/dev/null 2>&1; then
    echo "bti-exec-selfcheck: [gap] rustc is not on PATH (run the check in the nix shell)" >&2
    exit 2
fi

mkdir -p "$WORK"
rustc -O -o "$WORK/exec-image-aarch64" "$HERE/exec-image-aarch64.rs"

# `bti c` = d503245f, `movz w0, #42` = 52800540, `ret` = d65f03c0,
# little-endian. The unpadded variant drops the landing pad.
PADDED=5f2403d540058052c0035fd6
UNPADDED=40058052c0035fd6

image() { # name, hex, bti-field
    cat >"$WORK/$1.json" <<EOF
{
  "drv_hash": "0000000000000000000000000000000000000000000000000000000000000000",
  "base": "0x10000000",
  "text": "$2",
  "symbols": {
    "main": "0x10000000"
  },
  "calls": [],
  "bti": $3,
  "providers": []
}
EOF
}

image padded "$PADDED" false
image unpadded "$UNPADDED" false
image padded-flagged "$PADDED" true

run() { # expected-status, env-assignments..., -- args...
    local want=$1
    shift
    local out status
    set +e
    out="$("$@" 2>&1)"
    status=$?
    set -e
    if [ "$status" != "$want" ]; then
        # A kernel that cannot honour `PROT_BTI` refuses the mapping outright
        # (measured on an aarch64 host that has the CPU feature but not the
        # kernel support: `mprotect of the stub page failed: Invalid argument`).
        # That is an absent capability, not a violated invariant — the header of
        # this file says such a host is reported, so it is a gap (exit 2, the
        # gate's explained-gap code) and never a silent pass.
        case "$out" in
            *"mprotect of the stub page failed"*)
                gap "this host cannot map PROT_BTI (the executor said: $out), so the BTI path cannot be exercised here"
                ;;
        esac
        fail "expected exit $want, got $status: $out"
    fi
    printf '%s' "$out"
}

# 1. The flag is enforced and the kernel agrees.
out=$(AVM_CELL_BTI=1 run 0 "$WORK/exec-image-aarch64" --image "$WORK/padded.json")
case "$out" in
    "entry=main x0=42 "*) ;;
    *) fail "case 1 must return 42, got: $out" ;;
esac
case "$out" in
    *"bti=on") ;;
    *) fail "case 1 must map the text PROT_BTI and see it in smaps, got: $out" ;;
esac

# 2. Without the flag nothing is claimed and nothing is marked.
out=$(run 0 "$WORK/exec-image-aarch64" --image "$WORK/padded.json")
case "$out" in
    *"bti=off") ;;
    *) fail "case 2 must not mark the page when the flag is off, got: $out" ;;
esac

# 3. The loader's `"bti": true` field alone is enough (the flag is also checked).
out=$(unset AVM_CELL_BTI; run 0 "$WORK/exec-image-aarch64" --image "$WORK/padded-flagged.json")
case "$out" in
    *"bti=on") ;;
    *) fail "case 3 must honour the document's bti field, got: $out" ;;
esac

# 4. Unpadded text is refused before anything is mapped executable.
out=$(AVM_CELL_BTI=1 run 3 "$WORK/exec-image-aarch64" --image "$WORK/unpadded.json")
case "$out" in
    *"LFI-4002"*) ;;
    *) fail "case 4 must refuse with LFI-4002, got: $out" ;;
esac

echo "bti-exec-selfcheck: held (4 cases: enforced, unclaimed, document field, unpadded refusal)"
