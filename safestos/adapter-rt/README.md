# avm-adapter-rt — the pure adapter runtime

The runtime a generated wrapper calls: scalar/handle codecs (`src/adapters.rs`,
`src/handles.rs`), call scopes and thread affinity (`src/callbacks.rs`). It has
no Cranelift, Cedar, rustls or `unfer_*` dependency on purpose (see
`Cargo.toml`), so a generated adapter cdylib links this crate and nothing else.

## Fuzzing

Two fixed-seed suites in `tests/` hold the two boundaries a wrapper exercises:

- `tests/fuzz_status.rs` — 4 096 status words: only `0`/`1`/`2` decode and
  round-trip; every other value is `Err(word)` carrying the word (`-1`,
  `i64::MIN`, `i64::MIN+1`, `i64::MAX`, `i64::MAX-1` and `3` are results,
  not statuses).
- `tests/fuzz_handle_words.rs` — 4 000 handle-word pairs: a null pair is
  `Malformed`, a foreign owner `ForeignOwner`, an unloaded provider
  `StaleProvider`, an untouched slot `Stale`; only a pair minted for a live slot
  reads that value, `handle_from_words` preserves both words exactly, and a read
  never changes `live()`.

Both are required members of the `robustness` lane (`python3
scripts/test-umbrella --lane robustness --json`) and are pinned to their test
counts there:

```bash
cargo test --offline --manifest-path safestos/adapter-rt/Cargo.toml \
  --test fuzz_status --test fuzz_handle_words   # 2 + 2 passed
```

The suites are not coverage-guided: a failure prints seed, iteration, shape and
the input. The coverage-guided targets in `../fuzz/` are bounded smoke runs, and
`.github/workflows/umbrella-weekly.yml` (Mondays 04:00 UTC) also runs this
crate under Miri for its UB check. The run that picked up this state was green:
`47049659030` at `cdb954f7` — both jobs `success`, including the run of the
`Miri and AddressSanitizer lane` (which runs this crate's Miri suites) and all
ten per-target 120 s fuzz steps. `workflow_dispatch` is unexercised here: the dispatch API
needs a token this environment does not have (HTTP 401).
