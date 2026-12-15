# 034-lfi-ring

L9's module-side binding: the host's ring control page handed to a module as a
**linear** value (`examples/lfi-ring/Ring.aui`/`.aum`, PLAN_lfi.md §L9).

`Ring` is a record in the `Linear` universe holding the page's `Address[Nat8]`
plus the layout the host installed (`slots`, `slotBytes`, `generation`).
`attachRing` is the only constructor and `detachRing` the only consumer, so both
ways of getting the capability wrong are compile errors rather than checks the
host has to make:

- `000-attach-and-detach` (compile-only): attach once, read the layout through
  borrowed accessors, detach once on the single path out of `main`. Codegen
  stops at C — the page address here is a stand-in, not a real arena offset.
- `001-use-after-detach`: the second `detachRing(ring)` uses a value that was
  already consumed, refused with `The variable `ring` has already been
  consumed.`
- `002-forget-the-ring`: `detachRing` never runs, so the page is never given
  back, refused with `The variable `ring` is not consumed by the time of the
  return statement.`
- `003-push-a-tree` (run, not compile-only): L10 stage B's module side. It
  compiles `Ring.aui`/`Ring.aum` with `RingFrameDemo.aum`, installs the control
  page `ipc::ring_init` would install in an allocated region, calls
  `pushDescribe`/`pushPatch`, and decodes the bytes it wrote — frame lengths,
  both `UI_TAG_*` tags, the node/kind/text/int productions, the slot headers
  and `head` — exiting `ExitSuccess` only if every byte is the wire
  `safestos/cranelift/src/ui.rs` reads.

`003-push-a-tree` compiles to C, where the same module code is a byte-exact
check against the module's own page. The *host's* end of the same frames is
`examples/lfi-ring/run_frame_jit.sh`: the demo also pushes into the page a
host handed it (`au_ring_page`), and that script compiles the example to CPS
and requires `modhost` to report `ui_mount nodes=2` and `ui_patch id=1`.
It also measures two refusals on the same host and page: no style rule for
`fg` refuses the mount (`LFI-7140`), and `RingFrameBadPatch.aum`'s patch for
node 11 — which the mount did not issue — refuses the drain (`LFI-7141`).

Each case carries a `cli.txt` because the binding is a separate module: the
command compiles `examples/lfi-ring/Ring.aui,Ring.aum` alongside `$DIR/Test.aum`,
and the sources must be listed in that order (the compiler resolves an import
from a module it has already been given).

Expected stderr holds the JSON error alone. The hardware build gate's
`HW GATE: … admitted … LRAT /tmp/austral-hw-certs-<pid>/…` lines name a
per-run path, so `test-programs/runner.py` strips them before comparing —
pinning them would tie the fixture to one process.
