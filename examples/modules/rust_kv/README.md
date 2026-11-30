# rust_kv — a real capability workflow (U22)

`run_demo.sh` drives `RustKv.aum` through `umbrella --project`. The module reads
`data/store.jsonl` under a granted read root, hands those bytes to an ordinary
Rust library (`kvlib.rs`: an owned `Vec<u64>`, an inherent method and a `Drop`),
renders a `count=<n> total=<t>` summary into a caller buffer and writes it under
a granted create/write root. It also attempts `../outside/sentinel.txt`; a
non-negative answer means the grant was bypassed and the module fails instead of
writing.

```
./run_demo.sh
granted: read data/store.jsonl through the granted root and wrote out/summary.txt matching the reference
perturbation: changed input produced the changed reference summary
denied: without the rs_cap_write grant the run is refused and writes nothing
rust_kv workflow: granted read/write matched the oracle, traversal refused, perturbation tracked, ungranted call denied
```

The oracle is `reference.rs`, a separate program compiled by `rustc` on every
run; it shares no code with `kvlib.rs`. The staged instance is a scratch copy,
so the committed `data/store.jsonl` is never modified.

The project document is the authority: its `grants` gate the calls (including
the generated `<symbol>__adapter` names, because mediated calls invoke those),
and its `capabilities` block roots `data/` read-only and `out/` create+write.
The ungranted case rewrites only the grant list, so it measures the gate rather
than a different manifest.

`RUST_KV_MARKER`, when set, is written only after every check above passes.
`scripts/test-umbrella --case HAR02` uses that marker: the case requires exit 0,
the measured lines, the marker, and that an `echo PASS` mutant produces neither
the work nor the marker. The old printed transcript stays in
`fixtures/printed_success.txt` so the success-claim oracle still has a fixture
it must reject.

Exit codes: 0 all checks hold, 1 a check failed, 2 a required tool is absent.
`KEEP=1` retains the scratch directory and prints its path.
