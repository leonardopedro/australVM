# Coverage-guided fuzz targets (U24)

These three libFuzzer targets complement — they do not replace — the
fixed-seed corpora under `umbrella/tests/fuzz_*.rs` and
`safestos/adapter-rt/tests/fuzz_*.rs`. The fixed-seed suites are the
deterministic lane evidence; these targets use coverage feedback to reach
shapes the generators do not name.

| Target | Boundary | Contract asserted in the target |
|---|---|---|
| `cargo_stream` | `umbrella::cargo::select_shared_artifact` | `Ok`/`Err` only, deterministic, an accepted path is a shared-library filename offered by the stream |
| `descriptor` | `umbrella::interface::Adapter::{parse_descriptor,parse_descriptors}` | schema/ABI/Unit/tag/union invariants, canonical round-trip, one block per symbol |
| `frames` | `umbrella::worker::decode` | a decoded frame consumes exactly header+payload and re-decodes from that extent; every refusal is decidable from the bytes |

The crate builds `umbrella` with `default-features = false` (no kernel feature),
but `umbrella` still takes the Cranelift bridge unconditionally, so the bridge's
sibling `../unfer` checkout must exist, as it does for the other umbrella
suites.

## Run

```bash
cargo install cargo-fuzz --locked      # once; cargo-fuzz is not vendored
cd fuzz
cargo +nightly fuzz run cargo_stream   # Ctrl-C to stop; a crash exits non-zero
cargo +nightly fuzz run descriptor
cargo +nightly fuzz run frames
```

A crash writes `crash-*` under `fuzz/artifacts/<target>/` and the input is
already in `fuzz/corpus/<target>/`. Reproduce with:

```bash
cargo +nightly fuzz run <target> artifacts/<target>/<crash-file>
```

`corpus/<target>/` carries one small seed per target so a cold run reaches the
parsers' structure immediately. New corpus entries found locally are safe to
commit; `artifacts/` is ignored.

## CI

`.github/workflows/umbrella-weekly.yml` runs each target for 120 s weekly and
on changes to this directory or the parsers. It is a bounded smoke run, not a
claim of exhaustive coverage: a green weekly job says no crash was found in
that window.
