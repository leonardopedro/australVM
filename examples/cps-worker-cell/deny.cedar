// deny.cedar — the refusal half of the cps-worker-cell control.
//
// The same cell that runs under allow.cedar must be refused here *before* the
// executor is spawned: `load --policy` gates `Execute`, so a denied cell never
// reaches `cps_worker`.
forbid(principal, action, resource);
