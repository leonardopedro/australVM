#!/usr/bin/env bash
# L10 stage B, end to end: a real Austral module pushes a tree into the page a
# host handed it, and the host's own drain decodes it.
#
# The two walls this closes, in order:
#   1. the handoff reaches no Austral entry (`lib/Entrypoint.ml` takes a
#      `RootCapability` or nothing), so the page travels as the runtime symbol
#      `au_ring_page` instead — `ModuleHost::hand_ring_page` records the page
#      against the arena it allocated it in, and `modhost --ring-page` hands one
#      out;
#   2. the frame writer needs byte-wide stores, the span accessors and casts,
#      which had no CPS arm. `au_store8`, the `$1.size`/`$1.data` loads and the
#      `(size_t)`/`(uint64_t)`/`(int64_t)`/`(uint8_t)` casts now lower, and the
#      `rem` the writer divides with is the `au_rem` symbol (this ISA has `div`
#      and no `rem` opcode).
#
# This script compiles `examples/lfi-ring` to CPS with the tree's own front end,
# loads it through `modhost` with a ring page, and requires the host to report
# the mount and the patch the module pushed:
#
#   ui_mount nodes=2   the description frame became a two-node tree
#   ui_patch id=1      the patch named a node the mount had issued
#
# Then two negative legs on the same page:
#   - a deployment with no style rule for the token the tree asks for
#     (`--ui-style`/`--ui-theme` both absent) must refuse the mount with
#     `LFI-7140` and report no `ui_mount`;
#   - `RingFrameBadPatch.aum` (entry `badMain`) pushes a valid description and a
#     patch for node 11, which the mount never issues: the host must refuse the
#     patch with `LFI-7141` and report no `ui_patch`.
#
# Exit: 0 every leg holds, 1 a check failed, 2 a required tool is absent.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
AUSTRAL="${AUSTRAL:-$ROOT/austral}"
MODHOST="${MODHOST:-$ROOT/safestos/cranelift/target/release/modhost}"
BRIDGE="${BRIDGE:-$ROOT/safestos/cranelift/target/release/libaustral_cranelift_bridge.so}"

if [ ! -x "$AUSTRAL" ]; then
    echo "lfi-ring: $AUSTRAL is not built (run: make all)" >&2
    exit 2
fi
if [ ! -x "$MODHOST" ]; then
    echo "lfi-ring: $MODHOST is not built (run: make bridge)" >&2
    exit 2
fi
if [ ! -f "$BRIDGE" ]; then
    echo "lfi-ring: $BRIDGE is not built (run: make bridge)" >&2
    exit 2
fi

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/lfi-ring-jit.XXXXXX")"
trap 'rm -rf "$SCRATCH"' EXIT

cat > "$SCRATCH/module.toml" <<'TOML'
[module]
name = "RingFrameDemo"
version = "0.1.0"
archetypes = ["austral_cps"]
archetype = "austral_cps"
entry = "Example.RingFrameDemo:main"

[limits]
ipc = "ring"

[grants]
kernel = []
TOML

# One artifact holding every module (`--emit-cps-bundle`): the demo calls
# `Ring`'s functions and both call `Austral.Memory`, so a per-module artifact
# would leave the calls to the other modules unresolved. The sandbox numbers are
# a compile-time placeholder — the emission JIT-compiles the artifact once, and
# `modhost` compiles it again against the manifest's own arena.
AVM_SANDBOX_BASE="${AVM_SANDBOX_BASE:-268435456}" \
AVM_SANDBOX_LIMIT="${AVM_SANDBOX_LIMIT:-8388608}" \
LD_LIBRARY_PATH="$(dirname "$BRIDGE"):$ROOT${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
    "$AUSTRAL" compile "$HERE/Ring.aui,$HERE/Ring.aum" "$HERE/RingFrameDemo.aum" "$HERE/RingFrameBadPatch.aum" \
    --entrypoint=Example.RingFrameDemo:main \
    --use-cps-jit --emit-cps-only --emit-cps-bundle \
    --emit-cps="$SCRATCH/module.cps" \
    --allow-all --lfi-sandbox --target-type=c \
    --output="$SCRATCH/module.c" > "$SCRATCH/compile.log" 2>&1 || {
    echo "lfi-ring: the demo did not compile to CPS" >&2
    tail -20 "$SCRATCH/compile.log" >&2
    exit 1
}

# The style vocabulary the deployment draws with. `fg` is themed, so the module's
# own `set` rule for it survives; a token with no rule would refuse the mount.
"$MODHOST" host "$SCRATCH" --allow-ring --ring-page --call main \
    --ui-style fg=7 --ui-theme fg --json > "$SCRATCH/out.json" 2> "$SCRATCH/err.log" || {
    echo "lfi-ring: the host refused the run" >&2
    cat "$SCRATCH/out.json" >&2
    cat "$SCRATCH/err.log" >&2
    exit 1
}

if ! grep -q '"event":"ui_mount","nodes":2' "$SCRATCH/out.json"; then
    echo "lfi-ring: the host did not mount the tree the module described" >&2
    cat "$SCRATCH/out.json" >&2
    exit 1
fi
if ! grep -q '"event":"ui_patch","id":1' "$SCRATCH/out.json"; then
    echo "lfi-ring: the host did not apply the patch the module pushed" >&2
    cat "$SCRATCH/out.json" >&2
    exit 1
fi

# Negative control: the same module bytes under a deployment that names no rule
# for the token the tree asks for. The mount boundary is the last writer, and an
# unknown token refuses the whole mount (`LFI-7140`), so the acceptance above is
# the host's decision on the module's bytes and not a rubber stamp.
if "$MODHOST" host "$SCRATCH" --allow-ring --ring-page --call main \
    --json > "$SCRATCH/refused.json" 2> "$SCRATCH/refused.log"; then
    echo "lfi-ring: the host accepted a token its policy does not resolve" >&2
    cat "$SCRATCH/refused.json" >&2
    exit 1
fi
if ! grep -q 'LFI-7140' "$SCRATCH/refused.json"; then
    echo "lfi-ring: the refused run did not name LFI-7140" >&2
    cat "$SCRATCH/refused.json" >&2
    cat "$SCRATCH/refused.log" >&2
    exit 1
fi
if grep -q '"event":"ui_mount"' "$SCRATCH/refused.json"; then
    echo "lfi-ring: a refused mount still reported a mounted tree" >&2
    cat "$SCRATCH/refused.json" >&2
    exit 1
fi

# Negative leg 2: the same host and page, but the module pushes a patch for a
# node the mount did not issue. The drain is refused as a whole (`LFI-7141`):
# neither the patch nor the description ahead of it is reported as applied.
if "$MODHOST" host "$SCRATCH" --allow-ring --ring-page --call badMain \
    --ui-style fg=7 --ui-theme fg --json > "$SCRATCH/badpatch.json" 2> "$SCRATCH/badpatch.log"; then
    echo "lfi-ring: the host applied a patch for a node it never issued" >&2
    cat "$SCRATCH/badpatch.json" >&2
    exit 1
fi
if ! grep -q 'LFI-7141' "$SCRATCH/badpatch.json"; then
    echo "lfi-ring: the bad-patch run did not name LFI-7141" >&2
    cat "$SCRATCH/badpatch.json" >&2
    cat "$SCRATCH/badpatch.log" >&2
    exit 1
fi
if grep -q '"event":"ui_patch"' "$SCRATCH/badpatch.json"; then
    echo "lfi-ring: a refused patch still reported an applied patch" >&2
    cat "$SCRATCH/badpatch.json" >&2
    exit 1
fi
if grep -q '"event":"ui_mount"' "$SCRATCH/badpatch.json"; then
    echo "lfi-ring: a refused drain still reported a mounted tree" >&2
    cat "$SCRATCH/badpatch.json" >&2
    exit 1
fi

echo "ui_mount nodes=2, ui_patch id=1 (no style rule: refused LFI-7140; bad node 11: refused LFI-7141)"
