# Coverage-guided fuzz targets (U24)

These ten libFuzzer targets complement — they do not replace — the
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
| `capabilities` | `umbrella::project::Capabilities` and its derived views (`state_rights`, `root_grants`, `net_policy`) | one grant per root from the same rights parser, `state_rights` is what `rights` names (absent = all), an unreadable `ca` is a refusal, the built policy is exactly the block's endpoints |
| `cache_key` | `umbrella::cache::key` | 64 hex digits, stable for the same inputs, and every documented input (compiler bytes, each module source, the liquid flag) moves it; inputs are file *contents* written to a scratch dir, so a fuzz input never chooses a path |
| `preflight` | `umbrella::policy::preflight` | a reserved profile and a document authorizing neither stage are refused with a reason; an accepted document decides `build`/`load` exactly as it states and `call` exactly as its grants do; the report carries each decision and U02's scope sentence |
| `trust_record` | `umbrella::trust::trust_record` | one signature per export sorted by name with its own params/return, the descriptor pin is `sha256_bytes` of the admitted document, and the record is stable for the same artifact |
| `net_policy` | `umbrella::project::NetworkCapability` → `NetPolicy::new` | `new` accepts exactly what its element parsers accept, one rule per distinct spelling in document order, a wildcard admits a subdomain and not the bare suffix, a range admits its own network address and not the other address family, `udp`/`listen`/`raw` are `Unsupported` and `tcp` is `Denied` |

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
cargo +nightly fuzz run capabilities --fuzz-dir fuzz
cargo +nightly fuzz run net_policy   --fuzz-dir fuzz
cargo +nightly fuzz run cache_key    --fuzz-dir fuzz
cargo +nightly fuzz run preflight    --fuzz-dir fuzz
cargo +nightly fuzz run trust_record --fuzz-dir fuzz
```

A crash writes `crash-*` under `fuzz/artifacts/<target>/` and the input is
already in `fuzz/corpus/<target>/`. Reproduce with:

```bash
cargo +nightly fuzz run <target> --fuzz-dir fuzz artifacts/<target>/<crash-file>
```

`corpus/<target>/` carries the minimized output of a longer local run — one
coverage-equivalent set per target, produced with `cargo +nightly fuzz cmin
<target> --fuzz-dir fuzz` after 180 s of fuzzing each target, plus 120 s
re-runs of the two targets a crash changed (6 680 files, 782 877 B in total).
A second `cmin` pass after the two later crashes left their inputs in the set
and dropped 17 files whose features other seeds already cover — 498 files for
`descriptor`, 930 for `project_json`. The two capability targets were harvested
the same way: 180 s each, then `cmin` to a fixed point (1 021 → 1 015 and
964 → 953; two further passes drop nothing) at identical feature and edge
counts (a final pass leaves 1 009 files / 52 897 B for `capabilities` and
1 598 / 301 789 B for `net_policy` — which the seed sweep had re-grown to
2 579 files before that pass); re-merging either set into the other adds 0 files / 0 features /
0 edges in both directions. The last three boundaries were harvested at 120–180 s
and minimized to a fixed point: `cache_key` 26 files / 3 437 B, `preflight`
1 287 / 52 173 B (a second harvest found 63 edges the first pass lacked, so the
union was minimized and now absorbs that harvest with 0 new edges) and
`trust_record` 153 / 8 580 B. Every minimized set was checked for coverage
equivalence against the set it replaced, in both directions: 0 new files / 0 new
edges (three files in `trust_record` differ only in feature counters, which are
not stable). The three pure parse boundaries were re-minimized the same way to a
fixed point: `cargo_stream` 848 → 834 files / 107 028 B, `frames` 9 / 169 B
(unchanged) and `cli` 339 → 336 / 47 529 B. Their per-set round trips show a
few residual edges, because the greedy merge can drop a file whose edge another
selection recovers; the symmetric union test (each set merged into the other)
then adds **0 new coverage edges in both directions**, and the remaining
difference is only 3–14 feature counters.

`net_policy` earned its size: the weekly runner failed it four times (see
`docs/umbrella/EXECUTION.md`, step 14), first on a bare `::1` endpoint, then on
`[]` (accepted as an endpoint with an empty host), then on an untrimmed host
(`example.com :55`), and then twice on a new one after the corpora were
re-minimized: the target's own oracle bracketed an IPv4 host as `[10.0.0.1]:443`,
which the parser rightly refuses, and the parser accepted a bare host carrying a
colon (`66: :606`), whose canonical spelling `66::606` is an unrelated IPv6
literal. The first three were parser defects, fixed in `netstd_mod.rs` (the
bracket form must bracket an IPv6 address; the host is trimmed; a bare host may
not contain a colon), and the fourth was an oracle defect in the target, which
now brackets only an IPv6 host. The corpus carries every regression input: a bare IPv6 literal, `[]`, `[]:80`, `[example.com]:443`, a host with a
space before its port (`example.com :55` granted a host that could never match
itself, and ` :55` smuggled an empty host past the guard), and a document
granting `*.*` next to `*` (where a policy-wide question about the bare suffix
would be answered by the other rule, so the wildcard claims are made against
the rule itself), a bare IPv4 host (`10.0.0.1`) and a bare host with a colon
(`66: :606`).
New corpus entries found locally are safe to commit;
`artifacts/` is ignored.

## CI

`.github/workflows/umbrella-weekly.yml` runs each of the ten targets for 120 s
weekly and on changes to this directory or the parsers. It is a bounded smoke
run, not a claim of exhaustive coverage: a green weekly job says no crash was
found in that window.
