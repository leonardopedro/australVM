# umbrella ABI and schema compatibility (U29)

This is the operator's document for the four contracts that can disagree
between a running `umbrella`, the front-end it spawns, and the native code it
loads. It is written against the constants this tree carries; when a constant
changes, this table changes in the same patch. The stage-by-stage diagnostic
tree is [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md); this document narrows the
*version* half of a refusal.

## What "ABI" covers here

Four independent contracts, each versioned separately:

| Contract | Where it is declared | Current value | Compared by |
|---|---|---|---|
| Project document schema | `umbrella/src/project.rs` `SCHEMA_VERSION` | `1` | `parse`/preflight, strict equality |
| Descriptor schema | `umbrella/src/interface.rs` `DESCRIPTOR_SCHEMA` | `1` | descriptor stage, strict equality |
| Scalar encoding | `safestos/adapter-rt/src/adapters.rs` `SCALAR_ABI_VERSION`, re-exported as `ADAPTER_ABI_VERSION` | `1` | `doctor` (`abi`), run before linking adapters |
| Buffer transport | `interface.rs` `BUFFER_ABI_VERSION` | `1`–`2` (range) | descriptor stage |
| Text transport | `interface.rs` `TEXT_ABI_VERSION` | `1` | descriptor stage |
| Handle transport | `interface.rs` `HANDLE_ABI_VERSION` | `1` | descriptor stage |
| On-disk scalar marker | symbol `au_scalar_abi_v<n>` in the bridge/adapter runtime | `v1` | `doctor` (`abi-on-disk`) and the run before use |
| Worker frame | `umbrella/src/worker.rs` `VERSION` | `1` | worker IPC, exact match |
| Front-end cache | `umbrella/src/cache.rs` `SCHEMA` | `umbrella.frontend-cache/2` | cache key; a mismatch is a miss |

These are not interchangeable. A matching project schema says nothing about the
scalar encoding; a descriptor that parses says only that its four header lines
are well-formed. The load-time marker check is the last of them, and the only
one read from the artifact bytes rather than from a linked constant.

## Compatibility rules

- **Project schema is strict equality.** `schema: 2` is refused with
  `unsupported \`schema\`: 2 (this umbrella understands 1)`. Unknown fields are
  refused too, so a document written for a newer umbrella fails closed instead
  of being read as a different deployment. There is no forward-compatible
  subset and no downgrade path in the binary.
- **Descriptor schema and scalar encoding are strict equality.** A wrapper
  generated for another encoding must not be used; the refusal says
  `descriptor claims scalar encoding version N, this build knows 1`.
- **Buffer/text/handle transports accept a range where the parser does.**
  Buffer version `1` may not carry `scalars` blocks; version `2` may. A version
  outside the accepted range is refused, never coerced.
- **The on-disk marker is a name, not a call.** `doctor` and the run read
  `au_scalar_abi_v<n>` from the ELF/archive symbol table without mapping or
  executing the file. A file naming another `n` is a mismatch naming the
  rebuild; a file naming none predates the marker and is reported as
  `unversioned` (a run proceeds, `doctor` fails it).
- **Worker frames are exact.** A frame whose version is not `1` is
  `UnsupportedVersion`, refused before any payload is allocated.
- **A cached entry is keyed by the version that produced it.** The front-end
  cache key includes `umbrella.frontend-cache/2` and the hardening posture, so
  a cache entry from another schema is a miss, not a hit with stale bytes.

## Migrating a version

There is no in-place migration tool, and this document does not invent one.
The supported procedure is regenerate-or-refuse:

1. **Read the refusal.** Every version refusal names both numbers (what the
   artifact/document says, what this binary knows). Do not edit a version
   marker to match: the marker is the thing a rebuild must produce.
2. **Project document.** Edit the document's `schema` only after reading the
   newer binary's field list; an unknown field is a refusal, not a warning.
   Keep the old document under version control — it is the record that the
   deployment changed.
3. **Descriptions and wrappers.** Regenerate them from the current compiler
   (`--descriptor-document` and `--emit-wrappers`/`--build-wrappers`). Wrappers
   are derived artifacts; never patch generated Rust or a `.golden` by hand.
   The compiler-side contract is pinned by
   `scripts/check-adapter-descriptors`, which the PR job runs.
4. **Bridge and adapter runtime.** Rebuild both (`make bridge`, and the
   adapter-runtime crate), then confirm with `umbrella doctor`: `abi` and
   `abi-on-disk` must both be `ok`. Rebuild the release bridge before the
   OCaml binary, or the `austral` child loads a stale library.
5. **Front-end cache.** Leave it. A key mismatch is a miss; a cache entry that
   fails its own checks is refused, never reused. Deleting the directory is
   safe but not required.

A half-migrated tree is the expected failure: project schema updated but
descriptor goldens not, or bridge rebuilt but adapter runtime not. `doctor`
reports each piece separately, which is why it is the first command after any
version change.

## Provider reload and generations

A provider is admitted `RTLD_LOCAL` from a read-only, content-addressed copy of
the verified bytes (`<cache>/providers/<sha256>.so`), through a descriptor held
on the inode. The identity printed at load is `sha256` plus `DT_NEEDED`; a
replacement between identification and `dlopen` is refused.

Adapters are built per provider **generation** into a fresh
`libumbrella_adapters_<generation>.so` with a fresh registry, so a handle from
an older generation carries the older tag and is not accepted by the new one.
On reload, older generations are drained: callbacks are retired and the old
tables are released rather than left holding values for the process lifetime.
The generated wrapper comment on the registry tag says this explicitly. The
remaining limit is measured, not hidden: each generation links the bridge
(~585 MB) until `avm-adapter-rt` is extracted, so repeated reloads are bounded
in correctness but expensive in memory.

Operator rule: reload by starting a new generation, then let the drain finish;
do not unmap or overwrite a provider file in place. The content-addressed copy
is what makes "the path changed" a refusal rather than a silent rebind.

## Revocation

Two capability families revoke, and both are checked before the syscall, not
after:

- **Filesystem.** `revoke(handle)` marks one handle refused; `revoke_all()`
  makes every handle, including future opens, refuse. A revoked handle returns
  `CAP_ERR_REVOKED` (`-8`); an open handle after revocation is refused at its
  next operation. The bytes already written stay written.
- **Network.** Revocation drops the socket owned by the handle and refuses
  reconnects under that handle; the policy is re-checked per declared lifetime,
  not once at dial time.

Refresh the descriptor's documented policy when revocation changes; the
revocation is a runtime decision, not a grant. Revocation does **not** undo
effects, does not unmap a loaded provider, and does not stop native code that
is already executing — in supervised mode the process-group kill is what
stops that, and it is still after the effect boundary described below.

## Rollback

There is no effect rollback and no process-state snapshot. What the tree
provides is artifact rollback:

- Provider and adapter artifacts are content-addressed; an older image can be
  mapped again from its copy, and the load path verifies it as it does any
  other image.
- The front-end cache is content-addressed by inputs; re-running with older
  sources recomputes a new key rather than reusing a newer entry.
- A project document is the rollback unit an operator actually edits; keep the
  previous one so the decision is reviewable.

What rollback cannot do: revert filesystem writes, network messages, or any
other external effect already performed by a generation. The honest operator
procedure is therefore **stop, restart with the older artifact, then reconcile
externally**; the runtime will not claim the effects were undone.

## Effect-uncertain recovery

This is the one place the runtime distinguishes "failed" from "may have
happened", and it does so only in supervised mode.

The worker writes one line to stderr immediately before it enters the loaded
generation:

```text
umbrella-worker: entered generation
```

(`ENTERED_MARKER` in `umbrella/src/worker.rs`). The parent records whether it
saw that line, and the three outcomes carry it:

- `Timeout { entered: false }` — the deadline expired before the generation was
  entered, so no effect can have been applied; retrying is safe.
- `Timeout { entered: true }` — the generation had begun when the group was
  killed; an effect may have been applied and the result is unknown.
- `Exit { entered, … }` — the worker ended without a reply; `entered` gives the
  same boundary, and the captured stderr is the only diagnostic.

Seeing the marker does not prove an effect happened; **not** seeing it proves
the generation was not entered. That asymmetry is the whole accounting rule.
For `entered: true` the runtime returns an error, not a fabricated result and
not a retry. The application must treat the call as possibly applied:
idempotency keys, compensation, or a read-back of the external state are the
only correct recoveries. In-process execution has no such boundary — a panic is
reported through the bridge's error channel, but a partially applied effect is
indistinguishable from a completed one.

## What is not covered

- `untrusted-native` is refused at preflight, so none of the isolation
  contracts in the plan's U26 are exercised by this document.
- Cross-platform ABI parity is not claimed: the version numbers above are
  target-independent, but only the host this tree was built and run on has
  measured them. A second native platform is U27's work.
- The runbook has no captured transcript of a forced failure per version
  mismatch; each branch names the command and the line this code prints.
