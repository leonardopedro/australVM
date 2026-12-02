# Coverage-guided fuzz targets (U24)

These five libFuzzer targets complement — they do not replace — the
fixed-seed corpora under `umbrella/tests/fuzz_*.rs` and
`safestos/adapter-rt/tests/fuzz_*.rs`. The fixed-seed suites are the
deterministic lane evidence; these targets use coverage feedback to reach
shapes the generators do not name.

| Target | Boundary | Contract asserted in the target |
|---|---|---|
| `cargo_stream` | `umbrella::cargo::select_shared_artifact` | `Ok`/`Err` only, deterministic, an accepted path is a `cdylib` filename the matching artifact line offered (checked against the decoded JSON, not the raw text) |
| `descriptor` | `umbrella::interface::Adapter::{parse_descriptor,parse_descriptors}` | schema/ABI/Unit/tag/union invariants, canonical round-trip, one block per symbol |
| `frames` | `umbrella::worker::decode` | a decoded frame consumes exactly header+payload and re-decodes from that extent; every refusal is decidable from the bytes |
| `project_json` | `umbrella::project::parse` | `Ok`/`Err` only, deterministic, a refusal names the document path, an accepted document satisfies `validate`'s invariants and still builds its `auth_engine` |
| `cli` | `umbrella::cli::parse` | `Ok`/`Err` only, deterministic, non-empty diagnostics, `--help`/`--version` win only before `--`, tokens after `--` stay module paths |

The crate builds `umbrella` with `default-features = false` (no kernel feature),
but `umbrella` still takes the Cranelift bridge unconditionally, so the bridge's
sibling `../unfer` checkout must exist, as it does for the other umbrella
suites.

## Run

```bash
cargo install cargo-fuzz --locked      # once; cargo-fuzz is not vendored
# from the repository root: cargo-fuzz needs a cargo project above the fuzz dir
cargo +nightly fuzz run cargo_stream --fuzz-dir fuzz
cargo +nightly fuzz run descriptor   --fuzz-dir fuzz
cargo +nightly fuzz run frames       --fuzz-dir fuzz
cargo +nightly fuzz run project_json --fuzz-dir fuzz
cargo +nightly fuzz run cli          --fuzz-dir fuzz
```

A crash writes `crash-*` under `fuzz/artifacts/<target>/` and the input is
already in `fuzz/corpus/<target>/`. Reproduce with:

```bash
cargo +nightly fuzz run <target> --fuzz-dir fuzz artifacts/<target>/<crash-file>
```

`corpus/<target>/` carries the minimized output of a longer local run — one
coverage-equivalent set per target, produced with `cargo +nightly fuzz cmin
<target> --fuzz-dir fuzz` after 180 s of fuzzing each target, plus 120 s
re-runs of the two targets a crash changed (2 624 files, 367 970 B in total).
A second `cmin` pass after the two later crashes left their inputs in the set
and dropped 17 files whose features other seeds already cover — 498 files for
`descriptor`, 930 for `project_json`.
New corpus entries found locally are safe to commit;
`artifacts/` is ignored.

## CI

`.github/workflows/umbrella-weekly.yml` runs each of the five targets for 120 s
weekly and on changes to this directory or the parsers. It is a bounded smoke
run, not a claim of exhaustive coverage: a green weekly job says no crash was
found in that window.
