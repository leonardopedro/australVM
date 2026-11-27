//! The Typst/comemo-style memoization layer (Sprint 2, Task 2.3).
//!
//! Two tiers, both of which can only ever *skip work*, never change a
//! result (evaluation stays referentially transparent):
//!
//! * **L0 — closure-guarded name lookup (freshness-carrying)**: a store
//!   manifest may record, beside `drv_hash`, the *input-closure digest* of
//!   the derivation subtree it built. This tier computes the plan-side
//!   closure for a node and, when the store's record matches, adopts the
//!   recorded id **without descending into dependencies**. Adopting by
//!   name alone would be unsound (edit a source, keep the name, and warm
//!   evaluation would return a different id than cold evaluation); the
//!   closure is the guard, and `closure(a) == closure(b) ⇒ id(a) == id(b)`
//!   is what makes adoption referentially transparent.
//! * **L1 — session memo**: name -> id within one process; a second warm
//!   evaluation of the same target does no hashing at all.
//! * **L2 — store presence (id-keyed)**: after a node's id is known, ask
//!   the cold CAS whether a built cell for that exact content-derived id
//!   already exists. Reported as a `store_hits` entry: an executor skips
//!   the *build*, never the derivation of the id.
//! * **L3 — remote presence**: a remote binary cache's id set (spec §3.3).
//!
//! **Why L2 is id-keyed and L0 is closure-guarded** (the obvious "look up
//! by name and skip the subtree" shape is unsound): adopting an id under a
//! name means adopting whatever inputs the store happened to build. If the
//! plan's sources or dependencies changed while the name stayed put, warm
//! evaluation would return a *different target id than cold evaluation* —
//! a referential-transparency violation that would poison every downstream
//! derivation. L0 fixes that with a recorded closure: a stale entry cannot
//! match, and a matching entry is provably the same id. The closure is
//! still computed by walking the subtree (one hash per node), so what L0
//! skips is the dependency-id chain plus per-node memo/store bookkeeping,
//! not the plan walk itself; a true traversal skip would need ids carried
//! in the plan (a lock file).
//!
//! Cost note: skipping *hashing* was never where the seconds go — hashing
//! 5,000 nodes is milliseconds (measured in
//! `acceptance_warm_eval_5000_nodes_under_20ms`). The cache tier that
//! matters for build time is exactly the one this reports.

use crate::graph::{EvalError, Plan};
use crate::hash::DerivationId;
use dashmap::DashMap;
use std::collections::BTreeMap;
use std::sync::Arc;

/// "The cold CAS already holds a built cell for this exact derivation id"
/// oracle. Ids are content-derived, so there is no freshness hazard in
/// this contract; implemented by the CLI over the store's manifests.
pub trait Presence: Send + Sync {
    fn contains_id(&self, id: &DerivationId) -> bool;
}

/// "The store recorded a finished build under this name, together with the
/// input closure it was built from." A lookup may only be adopted when the
/// caller's plan-side closure equals `closure`; the manifest format carries
/// that pair (see `avm_cas::Manifest::closure`).
///
/// An index that returns a stale pair is harmless: a stale closure cannot
/// match, so the node falls back to hashing. The trust boundary is the
/// same as [`Presence`] — a local store is not adversarial; a hostile one
/// could lie about both fields, which is why nothing here replaces the
/// content-derived id in reports that matter.
pub trait ClosureIndex: Send + Sync {
    /// Every `(derivation id, input-closure digest)` recorded for `name`.
    ///
    /// A *list*, not one entry (Sprint 6.5): a store can hold several
    /// versions or configurations of one package, and keeping only the
    /// first record (the old shape, picked by manifest-hex sort order) broke
    /// L0 hits for whichever version lost the race. The tier tries each
    /// record and adopts the one whose closure matches.
    fn lookup(&self, name: &str) -> Vec<(DerivationId, DerivationId)>;
}

/// A `plan.lock` pin: "this name is this derivation, without walking the
/// subtree". The lock file is the assertion about inputs, exactly like any
/// other lock file; the memo cannot verify it without doing the walk it
/// exists to avoid, so it reports pins separately in
/// [`EvalReport::lock_hits`].
pub trait PinnedIndex: Send + Sync {
    fn pinned(&self, name: &str) -> Option<DerivationId>;
}

/// What one evaluation did (and, crucially, what it did *not* do).
#[derive(Debug, Clone)]
pub struct EvalReport {
    pub target_id: DerivationId,
    pub resolved: BTreeMap<String, DerivationId>,
    /// Dependency-first order of everything reached this run.
    pub order: Vec<String>,
    /// Nodes whose hash was actually computed this run (the L1 miss set).
    pub visited: Vec<String>,
    /// Nodes answered by the session memo (L1).
    pub session_hits: Vec<String>,
    /// Nodes whose built cell already exists in the store (L2): a future
    /// executor skips these builds.
    pub store_hits: Vec<String>,
    /// Nodes answered by the closure-guarded name tier (L0): their subtree
    /// was adopted from a store build whose recorded closure matched.
    pub closure_hits: Vec<String>,
    /// Nodes answered by a `plan.lock` pin (L0p): adopted without hashing
    /// or walking the subtree. A lock is the caller's assertion about
    /// inputs — see [`PinnedIndex`].
    pub lock_hits: Vec<String>,
    /// Nodes the *remote* binary cache already holds pre-built (L3): an
    /// executor hydrates these instead of building them (spec §3.3).
    pub remote_hits: Vec<String>,
}

/// The memo table. `presence: None` disables L2 (pure in-memory memo);
/// `remote: None` disables L3 (no remote binary cache configured).
pub struct MemoTable {
    l1: DashMap<String, DerivationId>,
    presence: Option<Arc<dyn Presence>>,
    remote: Option<Arc<dyn Presence>>,
    closures: Option<Arc<dyn ClosureIndex>>,
    pinned: Option<Arc<dyn PinnedIndex>>,
    /// Closures already computed for this evaluation's immutable plan, so
    /// repeated `closure_digest` calls share one walk (Sprint 6.5).
    closure_memo: std::sync::Mutex<BTreeMap<String, DerivationId>>,
}

impl MemoTable {
    pub fn new(presence: Option<Arc<dyn Presence>>) -> Self {
        MemoTable {
            l1: DashMap::new(),
            presence,
            remote: None,
            closures: None,
            pinned: None,
            closure_memo: std::sync::Mutex::new(BTreeMap::new()),
        }
    }

    /// L3 variant: also consult a remote binary-cache oracle (spec §3.3).
    /// L2 is checked first — a local store hit never pays a network
    /// consult, and each node is recorded in exactly one tier.
    pub fn with_remote(
        presence: Option<Arc<dyn Presence>>,
        remote: Option<Arc<dyn Presence>>,
    ) -> Self {
        MemoTable {
            l1: DashMap::new(),
            presence,
            remote,
            closures: None,
            pinned: None,
            closure_memo: std::sync::Mutex::new(BTreeMap::new()),
        }
    }

    /// L0 variant: enable the closure-guarded name tier. L0 is consulted
    /// before dependencies are resolved; a hit adopts the stored id and
    /// returns without descending.
    pub fn with_closure_index(mut self, closures: Arc<dyn ClosureIndex>) -> Self {
        self.closures = Some(closures);
        self
    }

    /// Enable the `plan.lock` pin tier. Consulted before the closure tier:
    /// a lock answers without hashing anything.
    pub fn with_pinned_index(mut self, pinned: Arc<dyn PinnedIndex>) -> Self {
        self.pinned = Some(pinned);
        self
    }

    /// Evaluate `target` with memoized short-circuits. `target: None`
    /// resolves the whole plan deterministically (sorted name order).
    pub fn evaluate(&self, plan: &Plan, target: Option<&str>) -> Result<EvalReport, EvalError> {
        let mut report = EvalReport {
            target_id: [0u8; 32],
            resolved: BTreeMap::new(),
            order: Vec::new(),
            visited: Vec::new(),
            session_hits: Vec::new(),
            store_hits: Vec::new(),
            closure_hits: Vec::new(),
            lock_hits: Vec::new(),
            remote_hits: Vec::new(),
        };
        let roots: Vec<String> = match target {
            Some(t) => {
                if plan.get(t).is_none() {
                    return Err(EvalError::Unknown(t.to_string()));
                }
                vec![t.to_string()]
            }
            None => plan.all_names(),
        };

        let mut stack: Vec<String> = Vec::new();
        let mut last_id: DerivationId = [0u8; 32];
        for r in roots {
            last_id = self.resolve(plan, &r, &mut report, &mut stack)?;
        }
        report.target_id = match target {
            Some(t) => *report.resolved.get(t).expect("root was resolved"),
            None => last_id,
        };
        Ok(report)
    }

    fn resolve(
        &self,
        plan: &Plan,
        name: &str,
        report: &mut EvalReport,
        stack: &mut Vec<String>,
    ) -> Result<DerivationId, EvalError> {
        // L1 fast path: a node already hashed in this session. Hit lists
        // record each node at most once per run (first reach), so reports
        // stay set-like instead of counting every repeated consult.
        if let Some(id) = self.l1.get(name).map(|e| *e) {
            if report.resolved.insert(name.to_string(), id).is_none() {
                report.session_hits.push(name.to_string());
                report.order.push(name.to_string());
                self.check_store(name, &id, report);
            }
            return Ok(id);
        }
        // L0p: a `plan.lock` pin answers without hashing or descending.
        if let Some(pinned) = &self.pinned {
            if let Some(id) = pinned.pinned(name) {
                self.l1.insert(name.to_string(), id);
                if report.resolved.insert(name.to_string(), id).is_none() {
                    report.lock_hits.push(name.to_string());
                    report.order.push(name.to_string());
                }
                self.check_store(name, &id, report);
                return Ok(id);
            }
        }
        // L0: closure-guarded name lookup. The plan-side closure covers the
        // *whole* subtree (local fields of every node plus every edge), so
        // equality with a stored record proves that record's id is this
        // plan's id. A stale or foreign record simply does not match, and
        // with several records for one name (multiple versions in the
        // store) each is tried instead of only the first.
        if let Some(closures) = &self.closures {
            // Lookup first: with no store record for this name there is
            // nothing to guard, so the closure is not computed at all.
            let records = closures.lookup(name);
            if !records.is_empty() {
                let plan_closure = {
                    let mut memo = self.closure_memo.lock().unwrap();
                    plan.closure_digest_with(name, &mut memo)?
                };
                for (stored_id, stored_closure) in records {
                    if stored_closure != plan_closure {
                        continue;
                    }
                    self.l1.insert(name.to_string(), stored_id);
                    if report
                        .resolved
                        .insert(name.to_string(), stored_id)
                        .is_none()
                    {
                        report.closure_hits.push(name.to_string());
                        report.order.push(name.to_string());
                    }
                    return Ok(stored_id);
                }
            }
        }
        if stack.iter().any(|n| n == name) {
            let start = stack.iter().position(|n| n == name).unwrap_or(0);
            let mut loop_names = stack[start..].to_vec();
            loop_names.push(name.to_string());
            return Err(EvalError::Cycle(loop_names));
        }
        let drv = plan
            .get(name)
            .ok_or_else(|| EvalError::Unknown(name.to_string()))?;
        stack.push(name.to_string());
        let mut dep_ids = Vec::with_capacity(drv.dependencies.len());
        for dep in &drv.dependencies {
            dep_ids.push(self.resolve(plan, dep, report, stack)?);
        }
        stack.pop();

        let id = crate::hash::calculate_derivation_hash(drv, &dep_ids);
        self.l1.insert(name.to_string(), id);
        report.visited.push(name.to_string());
        if report.resolved.insert(name.to_string(), id).is_none() {
            report.order.push(name.to_string());
        }
        self.check_store(name, &id, report);
        Ok(id)
    }

    fn check_store(&self, name: &str, id: &DerivationId, report: &mut EvalReport) {
        if let Some(presence) = &self.presence {
            if presence.contains_id(id) {
                report.store_hits.push(name.to_string());
                return;
            }
        }
        // L3 (spec §3.3): only ids the local store *lacks* consult the
        // remote oracle, and a hit lands in its own tier bucket.
        if let Some(remote) = &self.remote {
            if remote.contains_id(id) {
                report.remote_hits.push(name.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Derivation;
    use std::collections::HashSet;

    fn leaf(name: &str) -> Derivation {
        Derivation {
            name: name.into(),
            version: "1".into(),
            builder_symbol: "stdenv.build".into(),
            dependencies: vec![],
            sources: vec![],
            env_vars: vec![],
            totality: None,
        }
    }

    fn node(name: &str, deps: &[&str]) -> Derivation {
        Derivation {
            dependencies: deps.iter().map(|s| s.to_string()).collect(),
            ..leaf(name)
        }
    }

    fn plan3() -> Plan {
        let mut p = Plan::new();
        p.insert(leaf("base")).unwrap();
        p.insert(node("mid", &["base"])).unwrap();
        p.insert(node("app", &["mid"])).unwrap();
        p
    }

    struct SetPresence(HashSet<DerivationId>);
    impl Presence for SetPresence {
        fn contains_id(&self, id: &DerivationId) -> bool {
            self.0.contains(id)
        }
    }

    struct ClosureSet(std::collections::HashMap<String, Vec<(DerivationId, DerivationId)>>);
    impl ClosureIndex for ClosureSet {
        fn lookup(&self, name: &str) -> Vec<(DerivationId, DerivationId)> {
            self.0.get(name).cloned().unwrap_or_default()
        }
    }

    struct Pins(std::collections::HashMap<String, DerivationId>);
    impl PinnedIndex for Pins {
        fn pinned(&self, name: &str) -> Option<DerivationId> {
            self.0.get(name).copied()
        }
    }

    /// The whole point of §4.2's freshness guard: a store build whose
    /// recorded closure matches the plan's subtree is adopted under its
    /// name, and the subtree is never hashed.
    #[test]
    fn closure_guarded_lookup_adopts_a_matching_subtree() {
        let plan = plan3();
        let cold = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();

        let mut records = std::collections::HashMap::new();
        records.insert(
            "app".to_string(),
            vec![(cold.resolved["app"], plan.closure_digest("app").unwrap())],
        );
        let memo = MemoTable::new(None).with_closure_index(Arc::new(ClosureSet(records)));
        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert_eq!(warm.closure_hits, vec!["app"], "adopted at the root");
        assert!(
            warm.visited.is_empty(),
            "adoption must not hash the subtree: {:?}",
            warm.visited
        );
        assert_eq!(
            warm.target_id, cold.target_id,
            "adoption may not change the result"
        );
        assert_eq!(warm.order, vec!["app"], "no descendant was resolved");
    }

    /// `plan3` with a chosen base version and root sources, so a test can
    /// express "same names, changed inputs" without re-inserting names.
    fn plan3_with(base_version: &str, app_sources: &[&str]) -> Plan {
        let mut p = Plan::new();
        let mut base = leaf("base");
        base.version = base_version.into();
        p.insert(base).unwrap();
        p.insert(node("mid", &["base"])).unwrap();
        let mut app = node("app", &["mid"]);
        app.sources = app_sources.iter().map(|s| s.to_string()).collect();
        p.insert(app).unwrap();
        p
    }

    /// A record that is merely *stale* cannot be adopted: any change to a
    /// source, an env pair, a version, or a dependency moves the closure.
    #[test]
    fn stale_closures_are_never_adopted() {
        let plan = plan3_with("1", &[]);
        let cold = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();
        let record = (cold.resolved["app"], plan.closure_digest("app").unwrap());

        // Same DAG, one source patched on the root.
        let patched = plan3_with("1", &["cc"]);
        assert_ne!(
            patched.closure_digest("app").unwrap(),
            record.1,
            "a source patch must move the closure"
        );
        let memo = MemoTable::new(None).with_closure_index(Arc::new(ClosureSet(
            std::iter::once(("app".to_string(), vec![record])).collect(),
        )));
        let stale = memo.evaluate(&patched, Some("app")).unwrap();
        assert!(stale.closure_hits.is_empty(), "stale record was adopted");
        assert_eq!(stale.visited, vec!["base", "mid", "app"]);
        let fresh_cold = MemoTable::new(None)
            .evaluate(&patched, Some("app"))
            .unwrap();
        assert_eq!(stale.target_id, fresh_cold.target_id);
        assert_ne!(stale.target_id, cold.target_id, "the patch changes the id");

        // A dependency change is caught the same way (the closure is over
        // the whole subtree, not just the node's own fields).
        let deep = plan3_with("2", &[]);
        let memo = MemoTable::new(None).with_closure_index(Arc::new(ClosureSet(
            std::iter::once(("app".to_string(), vec![record])).collect(),
        )));
        let deep_eval = memo.evaluate(&deep, Some("app")).unwrap();
        assert!(
            deep_eval.closure_hits.is_empty(),
            "a dependency change must move the closure"
        );
    }

    /// The tier is name-keyed: a matching closure recorded under another
    /// name must not be adopted for this one.
    #[test]
    fn closure_records_are_name_keyed() {
        let plan = plan3();
        let cold = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();
        let records = std::iter::once((
            "other".to_string(),
            vec![(cold.resolved["app"], plan.closure_digest("app").unwrap())],
        ))
        .collect();
        let memo = MemoTable::new(None).with_closure_index(Arc::new(ClosureSet(records)));
        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert!(warm.closure_hits.is_empty());
        assert_eq!(warm.visited, vec!["base", "mid", "app"]);
        assert_eq!(warm.target_id, cold.target_id);
    }

    /// A cyclic plan is still refused when the L0 tier is enabled: the
    /// guard's own walk detects the cycle instead of recursing forever.
    #[test]
    fn closure_tier_still_detects_cycles() {
        let mut p = Plan::new();
        p.insert(node("a", &["b"])).unwrap();
        p.insert(node("b", &["a"])).unwrap();
        let memo = MemoTable::new(None)
            .with_closure_index(Arc::new(ClosureSet(std::collections::HashMap::new())));
        assert!(matches!(
            memo.evaluate(&p, Some("a")),
            Err(EvalError::Cycle(_))
        ));
    }

    /// Sprint 6.5: a store holding several versions of one package used to
    /// break L0 for all but the first record (selected by manifest-hex sort
    /// order). Every record is tried now, so the matching version is found
    /// regardless of which entry the index returned first.
    #[test]
    fn every_record_for_a_name_is_tried() {
        let plan = plan3();
        let cold = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();
        let app_closure = plan.closure_digest("app").unwrap();
        // Two versions in the store: the first record is a different
        // build's closure, the second is this plan's.
        let records = std::iter::once((
            "app".to_string(),
            vec![
                ([0xAAu8; 32], [0xBBu8; 32]),
                (cold.resolved["app"], app_closure),
            ],
        ))
        .collect();
        let memo = MemoTable::new(None).with_closure_index(Arc::new(ClosureSet(records)));
        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert_eq!(warm.closure_hits, vec!["app"]);
        assert_eq!(warm.target_id, cold.target_id);
        assert!(warm.visited.is_empty(), "subtree must be adopted");
    }

    /// A pin answers before anything is hashed — that is the O(1) subtree
    /// skip a `plan.lock` buys — and its hits are reported as their own tier
    /// so a caller can tell a pin from a computed result.
    #[test]
    fn pinned_index_skips_the_walk_and_reports_lock_hits() {
        let plan = plan3();
        let cold = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();
        let pins = Pins(std::iter::once(("app".to_string(), cold.resolved["app"])).collect());
        let memo = MemoTable::new(None).with_pinned_index(Arc::new(pins));
        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert_eq!(warm.lock_hits, vec!["app"]);
        assert!(warm.closure_hits.is_empty());
        assert!(warm.visited.is_empty(), "a pin must not hash the plan");
        assert_eq!(warm.order, vec!["app"], "no descendant was resolved");
        assert_eq!(warm.target_id, cold.target_id);
    }

    #[test]
    fn cold_run_visits_all_warm_run_visits_none() {
        let plan = plan3();
        let memo = MemoTable::new(None);
        let cold = memo.evaluate(&plan, Some("app")).unwrap();
        assert_eq!(cold.visited, vec!["base", "mid", "app"]);
        assert!(cold.session_hits.is_empty());

        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert!(warm.visited.is_empty(), "second run must do no hashing");
        // The memo answers at the root, so the traversal never descends:
        // `app` is consulted (and answered) from the session tier, while
        // `mid`/`base` are not consulted at all — that is the point.
        assert_eq!(warm.session_hits, vec!["app"]);
        assert!(warm.store_hits.is_empty());
        assert_eq!(
            warm.target_id, cold.target_id,
            "memo may not change results"
        );
    }

    /// Task 2.3: the store tier reports already-built nodes by their
    /// content-derived id, without changing a single resolved id.
    #[test]
    fn store_presence_reports_built_nodes_soundly() {
        let plan = plan3();
        let full = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();

        // Store holds `mid`'s cell (and nothing else).
        let presence = SetPresence(std::iter::once(full.resolved["mid"]).collect());
        let memo = MemoTable::new(Some(Arc::new(presence)));
        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert_eq!(
            warm.store_hits,
            vec!["mid"],
            "built node reported, id-keyed"
        );
        assert_eq!(
            warm.target_id, full.target_id,
            "warm and cold evaluation must agree bit-for-bit"
        );
        // A stale/hostile oracle (ids that are not in this plan) cannot
        // produce hits: nothing resolves to those ids.
        let hostile = SetPresence(std::iter::once([0xEEu8; 32]).collect());
        let memo2 = MemoTable::new(Some(Arc::new(hostile)));
        let h = memo2.evaluate(&plan, Some("app")).unwrap();
        assert!(h.store_hits.is_empty());
        assert_eq!(h.target_id, full.target_id);
    }

    /// Spec §3.3: the L3 (remote binary-cache) oracle is consulted only
    /// where the local store misses, its hits land in `remote_hits`, and
    /// resolved ids stay bit-identical whichever tier answers.
    #[test]
    fn remote_tier_reports_hits_only_when_store_misses() {
        let plan = plan3();
        let full = MemoTable::new(None).evaluate(&plan, Some("app")).unwrap();

        // Store holds `mid`, remote holds `base` — disjoint tiers.
        let store = SetPresence(std::iter::once(full.resolved["mid"]).collect());
        let remote = SetPresence(std::iter::once(full.resolved["base"]).collect());
        let memo = MemoTable::with_remote(Some(Arc::new(store)), Some(Arc::new(remote)));
        let warm = memo.evaluate(&plan, Some("app")).unwrap();
        assert_eq!(warm.store_hits, vec!["mid"], "L2 wins where it applies");
        assert_eq!(warm.remote_hits, vec!["base"], "L3 catches the store miss");
        assert_eq!(warm.target_id, full.target_id, "tiers never change ids");

        // No remote oracle configured: the tier is simply silent.
        let only_store = SetPresence(std::iter::once(full.resolved["mid"]).collect());
        let memo2 = MemoTable::new(Some(Arc::new(only_store)));
        let w2 = memo2.evaluate(&plan, Some("app")).unwrap();
        assert!(w2.remote_hits.is_empty());
    }

    #[test]
    fn cycle_still_detected_on_cold_path() {
        let mut p = Plan::new();
        p.insert(node("a", &["b"])).unwrap();
        p.insert(node("b", &["a"])).unwrap();
        let memo = MemoTable::new(None);
        assert!(matches!(
            memo.evaluate(&p, Some("a")),
            Err(EvalError::Cycle(_))
        ));
    }

    #[test]
    fn whole_plan_evaluation_is_deterministic() {
        let plan = plan3();
        let r1 = MemoTable::new(None).evaluate(&plan, None).unwrap();
        let r2 = MemoTable::new(None).evaluate(&plan, None).unwrap();
        assert_eq!(r1.order, r2.order);
        assert_eq!(r1.resolved, r2.resolved);
        assert_eq!(
            r1.order,
            vec!["base", "mid", "app"],
            "each node exactly once, dependency-first, roots walked in sorted name order"
        );
    }

    /// Spec §5 acceptance: warm evaluation of a 5,000-node derivation DAG
    /// resolves in < 20 ms. "Warm" in its harshest form: a *fresh* memo
    /// table (new process shape) over a store that already holds every
    /// cell (full L2). Run explicitly:
    /// `cargo test -p avm-eval --release -- --ignored warm_eval`.
    #[test]
    #[ignore]
    fn acceptance_warm_eval_5000_nodes_under_20ms() {
        // Layered DAG: 100 layers x 50 nodes; each node depends on three
        // deterministic earlier-layer nodes (acyclic by construction).
        let mut plan = Plan::new();
        for layer in 0..100 {
            for col in 0..50 {
                let name = format!("n{layer:03}-{col:02}");
                let drv = if layer == 0 {
                    leaf(&name)
                } else {
                    let d1 = format!("n{:03}-{:02}", layer - 1, col);
                    let d2 = format!("n{:03}-{:02}", layer - 1, (col + 7) % 50);
                    let d3 = format!("n{:03}-{:02}", layer - 1, (col + 23) % 50);
                    let mut deps: Vec<&str> = vec![&d1, &d2, &d3];
                    deps.sort();
                    deps.dedup();
                    node(&name, &deps)
                };
                plan.insert(drv).unwrap();
            }
        }
        assert_eq!(plan.len(), 5000);

        // Cold pass (fresh memo, no store): computes every id. Whole-plan
        // evaluation (the package set), which is what "warm evaluation of a
        // 5,000-node DAG" measures.
        let cold = MemoTable::new(None).evaluate(&plan, None).unwrap();
        assert_eq!(cold.visited.len(), 5000);

        // Fully warm store: every id built. Fresh memo table = new-process
        // warm evaluation — the measurement the spec asks for.
        let all: HashSet<DerivationId> = cold.resolved.values().copied().collect();
        let presence = Arc::new(SetPresence(all));
        let warm_memo = MemoTable::new(Some(presence));
        let start = std::time::Instant::now();
        let warm = warm_memo.evaluate(&plan, None).unwrap();
        let warm_dt = start.elapsed();
        assert_eq!(warm.target_id, cold.target_id);
        assert_eq!(
            warm.visited.len(),
            5000,
            "ids stay sound (computed), builds skipped"
        );
        assert_eq!(
            warm.store_hits.len(),
            5000,
            "store already holds everything"
        );

        // Second call on the same memo = in-process L1 warm.
        let start2 = std::time::Instant::now();
        let l1warm = warm_memo.evaluate(&plan, None).unwrap();
        let l1_dt = start2.elapsed();
        assert_eq!(l1warm.target_id, cold.target_id);
        assert!(l1warm.visited.is_empty());

        eprintln!(
            "warm eval 5000 nodes: store-warm {:?}, session-warm {:?} (budget 20ms)",
            warm_dt, l1_dt
        );
        assert!(
            warm_dt < std::time::Duration::from_millis(20),
            "store-warm evaluation took {:?}, budget 20ms",
            warm_dt
        );
    }
}
