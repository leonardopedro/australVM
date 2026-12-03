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
re-runs of the two targets a crash changed (6 513 files, 722 794 B after every
corpus was re-minimized to the deterministic build on 2026-12-02, and
`cache_key` re-minimized again against its own fixed-point signal on
2026-12-03 — see "Coverage determinism"). A second `cmin` pass after the two later crashes left their inputs in the set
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

## Coverage determinism

A coverage signal is only useful if the same bytes produce the same counters.
`project_json` did not: repeated merges of the unchanged corpus reported
3 764–3 768 edges and 7 640–7 654 features, and one 8-byte input (`{\n"c ":5`)
flipped an edge in about 40 % of processes (`-merge=1 <empty>
corpus/project_json`, 2026-12-02).

The cause is a hash seed, not a parser defect. `cedar-policy-core` 4.15 declares
`serde_json = { features = ["preserve_order"] }` unconditionally, and the bridge's
`cedar` feature — which `umbrella` requested in its dependency spec — pulled that
crate in. With `preserve_order`, `serde_json::Map` is an `IndexMap`, i.e.
`hashbrown` under a per-process `RandomState`; the probe loops inside it are
instrumented, so which branches run varies with the seed even when the parse
result does not. The same argument applied to the grant tables in
`ManifestAuthEngine` and the signature-name set in `validate`.

Measured fixes (2026-12-02, x86_64 host):

- `umbrella/Cargo.toml` names `cedar` as its own feature and keeps it in
  `default`, so the production profile is unchanged; this crate already builds
  umbrella with `default-features = false`, so the fuzz build no longer compiles
  `cedar-policy-core` at all (`cargo tree | grep cedar` is empty and
  `serde_json` has no `preserve_order`). The reduced umbrella profile therefore
  uses the bridge's `AllowAll` authorizer, which is why `project_json`
  instruments 455 697 PCs where the earlier build instrumented about 1.07 M.
- The grant/effect tables and the duplicate-name set are `BTreeMap`/`BTreeSet`:
  tiny, and sorted iteration is stable (it also makes `primary_principal` pick
  the same module name in every process).
- Effect: one accepted document reports 1 701 edges in 10/10 runs (from
  1 738–1 740), the corpus reports 3 606 edges in 11 of 12 runs, and all 12
  merges select the same 847 files.
- `auth_engine` used to render the document as TOML and call
  `from_toml_str`, whose `toml` 0.8.23 → `toml_edit` 0.22.27 tables
  (`KeyValuePairs = IndexMap<Key, Item>`) also use the default `RandomState`.
  It now calls the new `ManifestAuthEngine::from_grants`, which takes the
  principal and the already-validated symbol list; `from_toml_str` remains the
  manifest-file entry point. That removed the last hash-seeded parse from the
  accepted path, and after it the same input reports 966 edges in 100/100 runs,
  the corpus reports 2 630 edges in 12/12, and 12/12 merges select the same 834
  files with 2 641 edges. Only `ft` still moves, by one in 6 of 12 corpus runs:
  libFuzzer's hit-count buckets, not the edge set the equivalence argument
  uses. The edge total is lower than before (3 606 → 2 630) because the target
  no longer executes the TOML parser at all.

Every corpus was re-minimized against that build to a fixed point (three
`-merge=1` passes; the last two add 0 files / 0 features / 0 edges), then the
symmetric test — each set merged into the other — reports **0 new coverage edges
in both directions** for all ten, and each set replays clean:

| target | before (files / B) | now (files / B) | edges |
|---|---|---|---|
| `project_json` | 930 / 153 247 | 834 / 111 698 | 2 630 |
| `cargo_stream` | 834 / 107 028 | 800 / 90 215 | 1 402 |
| `capabilities` | 1 009 / 52 897 | 1 006 / 52 880 | 1 306 |
| `net_policy` | 1 598 / 301 789 | 1 586 / 301 493 | 1 832 |
| `preflight` | 1 287 / 52 173 | 1 281 / 52 112 | 1 302 |
| `descriptor` | 498 / 56 028 | 497 / 56 018 | 665 |
| `cli` | 336 / 47 529 | 335 / 47 505 | 700 |
| `trust_record` | 153 / 8 580 | 151 / 8 577 | 491 |
| `cache_key` | 26 / 3 437 | 14 / 2 127 | 235 |
| `frames` | 9 / 169 | 9 / 169 | 66 |

The one residue is a feature counter: merging the old `cargo_stream` set into
the new one adds one file with one feature and 0 edges, the same class as the
`trust_record` counters noted above. The two *named* `net_policy` regression
seeds (`bare-ipv4-endpoint`, `bare-host-with-colon`) cover no edge another seed
does not, so a greedy merge drops them; they are restored by name afterwards,
which is why that row is 1 586 and not 1 584.

Re-measured 2026-12-03 after only docs and CI-pin commits had landed (nothing
under `fuzz/`, `umbrella/src`, `umbrella/Cargo.toml` or
`safestos/cranelift/src` since the 2026-12-02 re-minimization): every row was
byte-identical — 6 513 files / 722 794 B and 10 623 edges across the ten. Then
the contended-lock self-check was added to `cache_key` itself, which is a target
change: that one row's edge count rose 229 → 235 and `ft` 273 → 279 (the new
`contended_once` and `two_processes_once` paths are instrumented and are hit by
every process), so the table above and the 10 629-edge total are the post-change
numbers. The corpus needed
no change, measured rather than assumed: a `-merge=1` of the 14 files into a
populated copy reports `0 new files with 0 new features added; 0 new coverage
edges`, in both directions, and a second pass leaves 14 files. (A merge into an
*empty* directory reports 273 edges because every input is new to it; that number
is not the signal, only the "0 new" line is.) The rule is to run this again
after any change that touches a fuzz signal, i.e. the targets, the crates they
call, the bridge or their dependencies: the replay is
`setarch -R <target> -runs=0 corpus/<target>` and must reproduce the table, or
the changed signal is the finding.

What still moves is `ft` (hit-count buckets) and `corp` (libFuzzer's
deduplicated set), never the edge total. Two causes were measured, both outside
the parsers. `cli` reports 700 edges every time but `ft` 1 700 or 1 701; with
`setarch -R` (ASLR off) it is 1 700 in 20/20, and `cli.rs` has no hash
containers, so that is libFuzzer's address-layout-dependent bookkeeping — the
same effect accounts for `project_json`'s last ±1 (5 428 in 10/10 with ASLR
off). Re-measured 2026-12-03: it is not the hit-count buckets and not the value
profile, since `-use_counters=0` still gives `ft` 1 700/1 701 (`cli`) and
2 658/2 659 (`project_json`), and `-use_value_profile=0` still gives
1 700/1 701 and 5 427/5 428, while `setarch -R` pins each at 1 700 and
5 428 in 20/20. Neither target reads a path, a pid or a hash container, so
unlike `cache_key` there is no byte in the input to fix: nothing in the target
can remove it, and the edge total (700 / 2 630) is stable either way.

`cache_key` had a removable cause, and it is removed (2026-12-02): its scratch
directory embedded the process id, and `cache::key` hashes each module's *path*
as well as its bytes, so every process hashed a different string, and sha2's
instrumented loops took different hit counts over it. The target now writes into
one fixed directory and isolates workers with an exclusive lock (`Lock`, an
advisory `flock` held across each check's writes and key derivations), so
concurrent `-jobs` workers take turns instead of rewriting each other's files
mid-read: four concurrent replays of the corpus all report the same totals.
Measured with the default flags: 235 edges / `ft` 279 / `corp` 14/2 127 B in
20/20 runs, in `-jobs=8` and `-jobs=16` runs (exit 0, no diagnostic), and every
input alone is stable in 12/12. The edge total rose from 219 because the lock path is instrumented, and
again from 229 when the contended-lock self-check (`contended_once`) was added to
the target: while the lock is held a second handle must `WouldBlock`, and an
unlocked `std::fs::write` must still succeed, which is the executable statement
of the lock being advisory rather than mandatory.

That self-check originally asserted that a released lock can be `try_lock`ed
immediately, and eight simultaneous processes showed the assertion itself was
the crash (`the released scratch lock must not contend: "WouldBlock"`): another
process can legitimately take the lock between the `drop` and the retry. The
release half now **blocks** until the lock is free, so a real non-release still
fails while ordinary contention does not. Each process also checks the
cross-process half directly: `two_processes_once` spawns this same binary twice
(child mode is the `AVM_CACHE_KEY_PROBE` variable, and each child records the
hold and release it takes), then requires the log to read strictly
`held, released, held, released` with two different pids. Two handles in one
process cannot show that, because an advisory `flock` is per open file
description; two processes can. The child replays the committed corpus at
startup, so its probe is guarded to run once per process, and each parent logs
to its own file so simultaneous `-jobs` parents cannot interleave their pairs.

The 14-file corpus still covers
that path (every input runs the self-check), so the re-minimization did not move. Re-minimizing the corpus against the
new signal drops five seeds that now add no feature any other seed does (0 new
files / 0 new features / 0 edges, both directions; no two of the old 19 files
were byte-identical, so the drop is redundancy, not duplication). The ten units
found by a 30 s window while fixing this are not committed: they add no coverage
edge (314 features / 252 edges against 296 / 252 for the 14) and, in a set, they
make libFuzzer's `ft`/`corp` move by one, because a seed that adds no new
coverage is not kept. As everywhere above, the edge total is the number the
equivalence argument rests on; for `cache_key` the other counters now agree with
it.

## CI

`.github/workflows/umbrella-weekly.yml` runs each of the ten targets for 60 s
weekly and on changes to this directory or the parsers (Markdown here is excluded:
those pushes cannot change what the lane executes). It is a bounded smoke run,
not a claim of exhaustive coverage: a green weekly job says no crash was found in
that window. The window was 120 s while docs-only pushes still bought runs; at
60 s `cache_key` runs 20 366 units in 61 s, reaches the full committed signal
(`cov: 235`, the table's edge total) and adds 46 units, which are dropped from
the committed set rather than appended — the committed corpus stays the
minimized fixed point. The first runner run at the new budget
(`47132904212`, 2026-12-03) is green: all ten windows `success` and the `fuzz`
job takes 14m45s, down from ~24 minutes.

Remaining known limit: halving the window halves the inputs libFuzzer draws, so a
defect that needs more than 60 s of exploration can now be found only by a longer
local run; the weekly lane is not a substitute for one.
