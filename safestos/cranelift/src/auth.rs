use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
}

pub trait AuthorizationEngine: Send + Sync {
    fn authorize(&self, principal: &str, action: &str, resource: &str) -> Result<Decision, String>;
}

#[derive(Debug, Clone, Default)]
pub struct AllowAll;

impl AuthorizationEngine for AllowAll {
    fn authorize(
        &self,
        _principal: &str,
        _action: &str,
        _resource: &str,
    ) -> Result<Decision, String> {
        Ok(Decision::Allow)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestAuthEngine {
    // Sorted, not hashed: the grant tables are tiny, and a `HashMap`'s
    // per-process random seed made the branches in `hashbrown`'s probe loops
    // differ between runs, which showed up as a wobbling libFuzzer edge count
    // on an unchanged input (`fuzz/README.md`). Sorted maps also make
    // `primary_principal` and `merge` order stable instead of arbitrary.
    grants: BTreeMap<String, BTreeSet<String>>,
    effects: BTreeMap<String, BTreeSet<String>>,
    /// EX7d: the principals that own a parsed manifest (the `[module] name` of
    /// each manifest merged into this engine). Only a root may invoke a host
    /// `cap-std` verb directly, and only a root's own `allow_callbacks` list
    /// authorizes a callback export.
    roots: BTreeSet<String>,
    /// EX7d: explicit `[grants] delegation` chains. A transitive dependency may
    /// invoke a `au_cap_*`/`rs_cap_*` verb only when a root that itself holds
    /// that grant declared a chain ending at the caller that lists the verb.
    delegations: Vec<Delegation>,
    /// EX7d: per-root `[grants] allow_callbacks` allowlist.
    callbacks: BTreeMap<String, BTreeSet<String>>,
    /// PLAN_liquid_types.md L8: the `[verify]` posture, carried alongside the
    /// grants rather than in a second parse of the same file.
    liquid: LiquidMode,
    qualifiers: Vec<String>,
}

/// One root-declared transitive delegation chain (EX7d). `via` is the ordered
/// principal path after the root; `caps` names the host capability verbs the
/// path may use. Only a chain whose last hop is the caller grants anything.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Delegation {
    root: String,
    via: Vec<String>,
    caps: BTreeSet<String>,
}

/// EX7d: a symbol counts as a callback export when it uses the explicit
/// `cb_`/`callback_` prefix or the `__callback` suffix. Internal lowering
/// symbols (`au_*`, `__*`) and ordinary entrypoints are not callbacks.
pub fn is_callback_symbol(name: &str) -> bool {
    name.starts_with("cb_") || name.starts_with("callback_") || name.ends_with("__callback")
}

fn is_cap_verb(resource: &str) -> bool {
    resource.starts_with("au_cap_") || resource.starts_with("rs_cap_")
}

impl ManifestAuthEngine {
    pub fn new() -> Self {
        Self {
            grants: BTreeMap::new(),
            effects: BTreeMap::new(),
            roots: BTreeSet::new(),
            delegations: Vec::new(),
            callbacks: BTreeMap::new(),
            liquid: LiquidMode::Off,
            qualifiers: Vec::new(),
        }
    }

    pub fn from_toml_str(s: &str) -> Result<Self, String> {
        let manifest: ManifestToml =
            toml::from_str(s).map_err(|e| format!("TOML parse error: {}", e))?;
        let module_name = manifest.module.name.clone();
        let mut engine = Self::new();
        let mut callables: BTreeSet<String> = manifest.grants.kernel.into_iter().collect();
        // Fold `[grants] zenodo = [...]` (`uz_*` calls) into the module's grant
        // set: they are ordinary Call actions on the kernel-interface boundary,
        // exactly like `uk_*` symbols. Without this the zenodo module's positive
        // test can never pass (uz_init/uz_manifest_json would be ungranted).
        callables.extend(manifest.grants.zenodo);
        engine.grants.insert(module_name.clone(), callables);
        let effects: BTreeSet<String> = manifest.grants.effects.into_iter().collect();
        engine.effects.insert(module_name.clone(), effects);
        // EX7d: record the manifest as a root, its callback allowlist, and its
        // explicit delegation chains. Malformed chains are refused rather than
        // read as empty authority.
        engine.roots.insert(module_name.clone());
        let callbacks: BTreeSet<String> = manifest.grants.allow_callbacks.into_iter().collect();
        engine.callbacks.insert(module_name.clone(), callbacks);
        for delegation in manifest.grants.delegation {
            if delegation.via.is_empty() || delegation.via.iter().any(|p| p.trim().is_empty()) {
                return Err("manifest delegation `via` must be a non-empty principal chain".into());
            }
            let caps: BTreeSet<String> = delegation.caps.into_iter().collect();
            if caps.is_empty() || caps.iter().any(|c| c.trim().is_empty()) {
                return Err("manifest delegation `caps` must be a non-empty verb list".into());
            }
            engine.delegations.push(Delegation {
                root: module_name.clone(),
                via: delegation.via,
                caps,
            });
        }
        // `[verify]` is additive and defaults to `off`; a malformed value is a
        // hard error rather than a silent downgrade, because silently
        // downgrading `required` to `off` would disable exactly the check the
        // module author asked for.
        engine.liquid = match manifest.verify.liquid.as_deref() {
            None => LiquidMode::Off,
            Some(s) => LiquidMode::parse(s)?,
        };
        engine.qualifiers = manifest.verify.qualifiers;
        Ok(engine)
    }

    /// Build an engine for one principal from symbols already in memory, rather
    /// than rendering and re-parsing a TOML manifest. `from_toml_str` stays the
    /// entry point for a manifest file; this is for a caller that holds the
    /// validated grant list (the project schema). Besides skipping a redundant
    /// parse, it keeps the build free of `toml`'s `IndexMap`, whose per-process
    /// hash seed made the instrumented coverage of an accepted document vary
    /// between processes (`fuzz/README.md`).
    pub fn from_grants(
        principal: impl Into<String>,
        symbols: impl IntoIterator<Item = String>,
    ) -> Self {
        let principal = principal.into();
        let mut engine = Self::new();
        engine
            .grants
            .insert(principal.clone(), symbols.into_iter().collect());
        // An empty effect set, not an absent entry: `from_toml_str` inserts the
        // principal's effects table even when the manifest lists none, and the
        // two constructors must describe the same engine.
        engine.effects.insert(principal.clone(), BTreeSet::new());
        engine.roots.insert(principal.clone());
        engine.callbacks.insert(principal, BTreeSet::new());
        engine
    }

    /// The `[verify] liquid` posture of this manifest.
    pub fn liquid_mode(&self) -> LiquidMode {
        self.liquid
    }

    /// The `[verify] qualifiers` list: the refinement predicates the module's
    /// prover was given. Recorded in the attestation so a host can tell which
    /// theory a verdict was proved against.
    pub fn liquid_qualifiers(&self) -> &[String] {
        &self.qualifiers
    }

    /// The principal this parsed manifest grants to. A single manifest names one
    /// module; a merged engine's first key is the lexicographically smallest
    /// module name (the table is sorted), which is only used as a fallback by a
    /// host that has no module document.
    pub fn primary_principal(&self) -> Option<&str> {
        self.grants.keys().next().map(String::as_str)
    }

    pub fn merge(&mut self, other: Self) {
        for (module, callables) in other.grants {
            self.grants
                .entry(module.clone())
                .or_default()
                .extend(callables);
            self.effects.entry(module).or_default();
        }
        for (module, effects) in other.effects {
            self.effects.entry(module).or_default().extend(effects);
        }
        self.roots.extend(other.roots);
        for delegation in other.delegations {
            if !self.delegations.contains(&delegation) {
                self.delegations.push(delegation);
            }
        }
        for (module, symbols) in other.callbacks {
            self.callbacks
                .entry(module)
                .or_default()
                .extend(symbols);
        }
        // Merging takes the *stricter* liquid posture. Merging is used when
        // several manifests compose into one deployment, and the safe
        // direction for a verification requirement is upward: a deployment
        // that includes one `required` module must not become `optional`
        // because another manifest said so.
        self.liquid = match (self.liquid, other.liquid) {
            (LiquidMode::Required, _) | (_, LiquidMode::Required) => LiquidMode::Required,
            (LiquidMode::Optional, _) | (_, LiquidMode::Optional) => LiquidMode::Optional,
            _ => LiquidMode::Off,
        };
        for q in other.qualifiers {
            if !self.qualifiers.contains(&q) {
                self.qualifiers.push(q);
            }
        }
    }

    pub fn grant(&mut self, module: &str, callable: &str) {
        self.grants
            .entry(module.to_string())
            .or_default()
            .insert(callable.to_string());
    }

    /// Grant an effect (S4 `effects` namespace) to a module.
    pub fn grant_effect(&mut self, module: &str, effect: &str) {
        self.effects
            .entry(module.to_string())
            .or_default()
            .insert(effect.to_string());
    }

    pub fn is_granted(&self, module: &str, callable: &str) -> bool {
        self.grants
            .get(module)
            .is_some_and(|set| set.contains(callable))
    }

    pub fn is_effect_granted(&self, module: &str, effect: &str) -> bool {
        self.effects
            .get(module)
            .is_some_and(|set| set.contains(effect))
    }

    /// EX7d: is `principal` a root (a parsed manifest's own module name)?
    pub fn is_root(&self, principal: &str) -> bool {
        self.roots.contains(principal)
    }

    /// EX7d: root-only host capability check. A root needs its own grant. A
    /// transitive dependency needs a root-declared chain whose final hop is
    /// the caller and whose `caps` lists the verb, and the root itself must
    /// hold the verb: a chain cannot lend a grant the root does not have.
    fn cap_call_allowed(&self, principal: &str, resource: &str) -> bool {
        if self.roots.contains(principal) {
            return self.is_granted(principal, resource);
        }
        self.delegations.iter().any(|d| {
            self.roots.contains(&d.root)
                && self.is_granted(&d.root, resource)
                && d.caps.contains(resource)
                && d.via.last().map(String::as_str) == Some(principal)
        })
    }

    /// EX7d: is `symbol` allowlisted as a callback export for `principal`?
    /// A root uses its own `allow_callbacks`; a transitive dependency must be
    /// the end of a root-declared chain, and the root's allowlist must name the
    /// callback. An absent list allows nothing.
    pub fn callback_allowed(&self, principal: &str, symbol: &str) -> bool {
        if self.roots.contains(principal) {
            return self
                .callbacks
                .get(principal)
                .is_some_and(|set| set.contains(symbol));
        }
        self.delegations.iter().any(|d| {
            d.via.last().map(String::as_str) == Some(principal)
                && self.roots.contains(&d.root)
                && self
                    .callbacks
                    .get(&d.root)
                    .is_some_and(|set| set.contains(symbol))
        })
    }

    /// EX7d: pre-load callback admission. Every callback-shaped export in
    /// `names` must be on the principal's explicit allowlist, or admission is
    /// refused with `EPERM`.
    pub fn check_exported_callbacks<'a, I>(&self, principal: &str, names: I) -> Result<(), String>
    where
        I: IntoIterator<Item = &'a str>,
    {
        for name in names {
            if is_callback_symbol(name) && !self.callback_allowed(principal, name) {
                return Err(format!(
                    "EPERM: UK-4001: module '{principal}' exports callback '{name}', which the \
                     manifest's [grants] allow_callbacks does not list"
                ));
            }
        }
        Ok(())
    }

    /// PLAN_lfi.md L6: keep only the kernel grants `allowed` names and return
    /// the ones this removed. An allowlist file is host policy, so it narrows
    /// what the manifest asked for and can never add a symbol; the effects
    /// table is untouched because the file names kernel symbols.
    pub fn retain_kernel_grants(&mut self, allowed: &BTreeSet<String>) -> Vec<String> {
        let mut dropped = Vec::new();
        for set in self.grants.values_mut() {
            dropped.extend(set.iter().filter(|c| !allowed.contains(*c)).cloned());
            set.retain(|c| allowed.contains(c));
        }
        dropped.sort();
        dropped.dedup();
        dropped
    }
}

impl AuthorizationEngine for ManifestAuthEngine {
    fn authorize(&self, principal: &str, action: &str, resource: &str) -> Result<Decision, String> {
        match action {
            // Kernel symbol call: `[grants] kernel = [...]`. EX7d: host
            // `cap-std` verbs (`au_cap_*`/`rs_cap_*`) additionally require the
            // caller to be a root or the end of an explicit root-declared
            // delegation chain.
            "Call" => Ok(if is_cap_verb(resource) {
                if self.cap_call_allowed(principal, resource) {
                    Decision::Allow
                } else {
                    Decision::Deny
                }
            } else if self.is_granted(principal, resource) {
                Decision::Allow
            } else {
                Decision::Deny
            }),
            // EX7d: explicit callback allowlist.
            "Callback" => Ok(if self.callback_allowed(principal, resource) {
                Decision::Allow
            } else {
                Decision::Deny
            }),
            // Side-effecting op (S4): `[grants] effects = [...]`. The effect name is the
            // resource; only modules holding it may submit the corresponding action.
            "Effect" => Ok(if self.is_effect_granted(principal, resource) {
                Decision::Allow
            } else {
                Decision::Deny
            }),
            _ => Ok(Decision::Deny),
        }
    }
}

#[derive(serde::Deserialize)]
struct ManifestToml {
    module: ModuleToml,
    #[serde(default)]
    grants: GrantsToml,
    /// PLAN_liquid_types.md L8: additive `[verify]` section. Defaults to
    /// `LiquidMode::Off`, so a manifest written before this section behaves
    /// exactly as it did — the frozen vocabulary is untouched.
    #[serde(default)]
    verify: VerifyToml,
}

/// `[verify]` — how much liquid-type checking a module claims to have passed.
///
/// `Off` is the default and means "this module says nothing about liquid
/// types". `Optional` means a `liquid.ok` sidecar is honoured if present.
/// `Required` means the host refuses the module unless the sidecar is present
/// *and* its recorded hashes match what is on disk.
#[derive(serde::Deserialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidMode {
    #[default]
    Off,
    Optional,
    Required,
}

impl LiquidMode {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "off" => Ok(LiquidMode::Off),
            "optional" => Ok(LiquidMode::Optional),
            "required" => Ok(LiquidMode::Required),
            other => Err(format!(
                "[verify] liquid must be \"off\", \"optional\" or \"required\", got {:?}",
                other
            )),
        }
    }
}

#[derive(serde::Deserialize, Default)]
struct VerifyToml {
    /// Raw string so a bad value produces our own message rather than a serde
    /// enum error that does not say which field was wrong.
    #[serde(default)]
    liquid: Option<String>,
    #[serde(default)]
    qualifiers: Vec<String>,
}

#[derive(serde::Deserialize)]
struct ModuleToml {
    name: String,
}

#[derive(serde::Deserialize, Default)]
struct GrantsToml {
    #[serde(default)]
    kernel: Vec<String>,
    #[serde(default)]
    effects: Vec<String>,
    #[serde(default)]
    zenodo: Vec<String>,
    // EX7d: root-only transitive delegation chains and callback allowlist.
    #[serde(default)]
    delegation: Vec<DelegationToml>,
    #[serde(default)]
    allow_callbacks: Vec<String>,
}

#[derive(serde::Deserialize, Default, Debug, Clone)]
struct DelegationToml {
    #[serde(default)]
    via: Vec<String>,
    #[serde(default)]
    caps: Vec<String>,
}

static AUTH_ENGINE: OnceLock<RwLock<Option<Box<dyn AuthorizationEngine>>>> = OnceLock::new();

static MANIFEST_ENGINE: OnceLock<RwLock<ManifestAuthEngine>> = OnceLock::new();

/// The deployment principal: the `[module] name` of the most recently loaded
/// manifest. The JIT attributes every gated `uk_*`/`uz_*` kernel call to this
/// principal (not to the per-Austral-module name in a CPS header), so grants
/// keyed by the manifest name authorize calls made from any module in the
/// compiled program, including kernel-interface libraries.
static DEPLOYMENT_PRINCIPAL: OnceLock<RwLock<Option<String>>> = OnceLock::new();

fn deployment_lock() -> &'static RwLock<Option<String>> {
    DEPLOYMENT_PRINCIPAL.get_or_init(|| RwLock::new(None))
}

pub fn set_deployment_principal(name: String) {
    *deployment_lock().write().unwrap_or_else(|e| e.into_inner()) = Some(name);
}

pub fn deployment_principal() -> Option<String> {
    deployment_lock()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn auth_lock() -> &'static RwLock<Option<Box<dyn AuthorizationEngine>>> {
    AUTH_ENGINE.get_or_init(|| RwLock::new(None))
}

fn manifest_lock() -> &'static RwLock<ManifestAuthEngine> {
    MANIFEST_ENGINE.get_or_init(|| RwLock::new(ManifestAuthEngine::new()))
}

pub fn set_auth_engine(engine: Box<dyn AuthorizationEngine>) {
    *auth_lock().write().unwrap_or_else(|e| e.into_inner()) = Some(engine);
}

/// DenyAll engine — default when no manifest or Cedar is loaded.
#[derive(Debug, Clone, Default)]
pub struct DenyAll;

impl AuthorizationEngine for DenyAll {
    fn authorize(
        &self,
        principal: &str,
        _action: &str,
        resource: &str,
    ) -> Result<Decision, String> {
        eprintln!(
            "safestos: no authorization engine installed for '{}' calling '{}' — DENYING by default. \
             Load a manifest with safestos_load_auth_manifest or pass --allow-all for AllowAll.",
            principal, resource
        );
        Ok(Decision::Deny)
    }
}

/// Set the engine that `check()` uses. If never called, `check()` uses
/// [`DenyAll`] by default (secure). Call [`set_allow_all`] or pass
/// `--allow-all` to override.
pub fn set_deny_all() {
    *auth_lock().write().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(DenyAll));
}

/// Override to AllowAll (for `--allow-all` flag or test helpers).
pub fn set_allow_all() {
    *auth_lock().write().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(AllowAll));
}

pub fn check(principal: &str, action: &str, resource: &str) -> Result<(), String> {
    if let Ok(read) = auth_lock().read() {
        if let Some(engine) = read.as_ref() {
            return match engine.authorize(principal, action, resource) {
                Ok(Decision::Allow) => Ok(()),
                Ok(Decision::Deny) => Err(format!(
                    "UK-4001: Authorization denied — '{}' is not granted '{}'",
                    principal, resource
                )),
                Err(e) => Err(e),
            };
        }
    }

    // No engine installed at all → use DenyAll by default (secure).
    // Install a singleton DenyAll so subsequent calls skip this branch.
    {
        let mut write = auth_lock().write().unwrap_or_else(|e| e.into_inner());
        if write.is_none() {
            *write = Some(Box::new(DenyAll));
        }
    }
    check(principal, action, resource)
}

/// Load a TOML auth manifest. Returns 1 on success, 0 on failure.
///
/// # Safety
///
/// `ptr` must point to `len` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn safestos_load_auth_manifest(ptr: *const u8, len: usize) -> i64 {
    if ptr.is_null() || len == 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    let toml_str = match std::str::from_utf8(slice) {
        Ok(s) => s,
        Err(_) => return 0,
    };
    let new_engine = match ManifestAuthEngine::from_toml_str(toml_str) {
        Ok(e) => e,
        Err(_) => return 0,
    };
    {
        let mut engine = manifest_lock().write().unwrap_or_else(|e| e.into_inner());
        engine.merge(new_engine);
        let cloned = engine.clone();
        set_auth_engine(Box::new(cloned));
    }
    set_deployment_principal(new_engine_principal(toml_str));
    1
}

/// Extract the manifest's `[module] name` for use as the deployment principal.
/// On any parse failure, falls back to an empty principal so the JIT's
/// per-module fallback still applies.
fn new_engine_principal(toml_str: &str) -> String {
    #[derive(serde::Deserialize)]
    struct NameOnly {
        module: ModuleToml,
    }
    match toml::from_str::<NameOnly>(toml_str) {
        Ok(n) => n.module.name,
        Err(_) => String::new(),
    }
}

// ---------------------------------------------------------------------------
// D08: immutable per-instance caller context
// ---------------------------------------------------------------------------
//
// Before this block the JIT answered "who is calling?" with a process-global:
// whichever manifest loaded most recently set `DEPLOYMENT_PRINCIPAL` and
// replaced the whole authorization engine. With two modules loaded, module A's
// calls were attributed to module B, so A borrowed B's grants — and A's own
// grants disappeared the moment B loaded. Loading a module that then failed to
// compile left the new engine installed anyway.
//
// An [`InstanceContext`] is bound once, at load, and immutable for the life of
// the loaded module. It keeps the three identities the plan requires *distinct*:
//
// * `module`     — the deployment module the manifest grants by;
// * `delegator`  — the user (or the module) on whose behalf it acts;
// * `node`       — the remote node it is executing for, if any.
//
// `instance` + `epoch` are the identity the host validates: a context is live
// only while its id is registered with the same epoch, so revocation and
// hot-swap invalidate an already-compiled module's authority without touching
// the code that was generated.

/// The identity one loaded module instance acts as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceContext {
    /// Allocated once per `load`; never reused, never guessed.
    pub instance: u64,
    /// The manifest's `[module] name` — the principal grants are keyed by.
    pub module: String,
    /// The user on whose behalf the module acts, when a host supplied one.
    pub delegator: Option<String>,
    /// The remote node this instance serves, when it is a distributed endpoint.
    pub node: Option<String>,
    /// Bumped when the instance is reloaded or its policy is replaced.
    pub epoch: u64,
    /// D08 strict profile: only declared ABI registry entries are callable.
    pub strict: bool,
    /// U09: the grants this instance was loaded with, snapshotted at bind.
    /// `None` keeps the legacy process-global engine for binaries compiled
    /// outside a module host; `Some` makes this instance's own policy the
    /// authority, so loading or reloading another manifest cannot widen it.
    pub policy: Option<Arc<ManifestAuthEngine>>,
}

impl InstanceContext {
    /// A context with no delegator and no remote node (a local module).
    pub fn local(instance: u64, module: impl Into<String>, strict: bool) -> Self {
        Self {
            instance,
            module: module.into(),
            delegator: None,
            node: None,
            epoch: 0,
            strict,
            policy: None,
        }
    }

    /// The same context acting for a user and/or a remote node.
    pub fn delegated(mut self, delegator: Option<String>, node: Option<String>) -> Self {
        self.delegator = delegator;
        self.node = node;
        self
    }

    /// A one-line description for diagnostics; never a rendered grant list.
    pub fn label(&self) -> String {
        match (&self.delegator, &self.node) {
            (None, None) => format!("{}#{}@{}", self.module, self.instance, self.epoch),
            (Some(user), None) => format!(
                "{}#{}@{} for {user}",
                self.module, self.instance, self.epoch
            ),
            (None, Some(node)) => {
                format!("{}#{}@{} at {node}", self.module, self.instance, self.epoch)
            }
            (Some(user), Some(node)) => format!(
                "{}#{}@{} for {user} at {node}",
                self.module, self.instance, self.epoch
            ),
        }
    }
}

static INSTANCES: OnceLock<RwLock<HashMap<u64, InstanceContext>>> = OnceLock::new();
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

fn instance_registry() -> &'static RwLock<HashMap<u64, InstanceContext>> {
    INSTANCES.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Bind a fresh immutable instance identity. The context returned is the one the
/// host attaches to the compiled module; nothing else can change its module.
pub fn bind_instance(module: impl Into<String>, strict: bool) -> InstanceContext {
    bind_instance_for_node(module, strict, None)
}

/// Bind a fresh identity for a module that serves a remote node (`[module]
/// node = "…"`). The `node` recorded here is the one a receiver compares with
/// the peer its transport authenticated: it is configuration, never something
/// the calling peer supplies about itself.
pub fn bind_instance_for_node(
    module: impl Into<String>,
    strict: bool,
    node: Option<String>,
) -> InstanceContext {
    register_instance(
        InstanceContext::local(next_instance_id(), module, strict).delegated(None, node),
    )
}

/// Bind an instance with an immutable snapshot of the grants it was loaded
/// with. The snapshot is what `check_instance_call` consults, so a later load
/// that merges more grants under the same module name cannot widen this
/// instance, and a narrowed reload does not inherit the earlier set.
pub fn bind_instance_with_policy(
    module: impl Into<String>,
    strict: bool,
    node: Option<String>,
    policy: ManifestAuthEngine,
) -> InstanceContext {
    bind_instance_with_identity(module, strict, None, node, policy)
}

/// Bind an instance with all three identities: the grant principal (`module`),
/// the delegating `user`, and the fresh `instance` id. `user` is recorded on the
/// context and in diagnostics; it never becomes the grant principal, so a user
/// cannot acquire a module's grants by being named here, nor the reverse.
pub fn bind_instance_with_identity(
    module: impl Into<String>,
    strict: bool,
    user: Option<String>,
    node: Option<String>,
    policy: ManifestAuthEngine,
) -> InstanceContext {
    let mut context =
        InstanceContext::local(next_instance_id(), module, strict).delegated(user, node);
    context.policy = Some(Arc::new(policy));
    register_instance(context)
}

fn next_instance_id() -> u64 {
    NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed)
}

fn register_instance(context: InstanceContext) -> InstanceContext {
    instance_registry()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(context.instance, context.clone());
    context
}

/// The same instance identity with a different policy snapshot (a reload's
/// compile-time view). The returned context is not registered; call
/// [`rebind_instance_with_policy`] when the load succeeds.
pub fn replace_policy(context: &InstanceContext, policy: ManifestAuthEngine) -> InstanceContext {
    let mut replacement = context.clone();
    replacement.policy = Some(Arc::new(policy));
    replacement
}

/// Whether this context is still the registered one for its instance id. A
/// revoked instance, or one whose epoch moved (reload/hot-swap), is not live:
/// the caller must stop trusting authority it obtained before the change.
pub fn is_live(context: &InstanceContext) -> bool {
    instance_registry()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&context.instance)
        .is_some_and(|registered| registered.epoch == context.epoch)
}

/// Revoke an instance's authority. Returns whether it was live. Already-compiled
/// code keeps its bytes; what stops is the authority those bytes carried.
pub fn revoke_instance(instance: u64) -> bool {
    instance_registry()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&instance)
        .is_some()
}

/// Move an instance to a new epoch (reload/hot-swap), returning the replacement
/// context. The old one stops being live immediately.
pub fn rebind_instance(context: &InstanceContext, module: impl Into<String>) -> InstanceContext {
    let policy = context.policy.as_deref().cloned();
    rebind_instance_with_policy(context, module, policy)
}

/// Move an instance to a new epoch with a new policy snapshot. `None` keeps the
/// legacy global-engine behaviour (no per-instance policy).
pub fn rebind_instance_with_policy(
    context: &InstanceContext,
    module: impl Into<String>,
    policy: Option<ManifestAuthEngine>,
) -> InstanceContext {
    let replacement = InstanceContext {
        instance: context.instance,
        module: module.into(),
        delegator: context.delegator.clone(),
        node: context.node.clone(),
        epoch: context.epoch + 1,
        strict: context.strict,
        policy: policy.map(Arc::new),
    };
    register_instance(replacement)
}

thread_local! {
    /// The context of the module instance whose code is being compiled or run on
    /// this thread. A stack, so a nested host call restores its caller's context.
    static CALLER_STACK: RefCell<Vec<Arc<InstanceContext>>> = const { RefCell::new(Vec::new()) };
}

/// The guard that pops the caller context when it goes out of scope.
pub struct CallerScope {
    _private: (),
}

impl Drop for CallerScope {
    fn drop(&mut self) {
        CALLER_STACK.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

/// Enter `context` as the current caller for the rest of this scope.
pub fn enter_caller(context: &InstanceContext) -> CallerScope {
    CALLER_STACK.with(|stack| stack.borrow_mut().push(Arc::new(context.clone())));
    CallerScope { _private: () }
}

/// The current caller, if a host entered one.
pub fn current_caller() -> Option<Arc<InstanceContext>> {
    CALLER_STACK.with(|stack| stack.borrow().last().cloned())
}

/// Why this context may not act right now, if it may not. Separate from a grant
/// check so the two refusals stay distinguishable in a diagnostic.
pub fn context_refusal(context: &InstanceContext) -> Option<String> {
    if context.module.trim().is_empty() {
        return Some("UK-4001: the caller context names no module".to_string());
    }
    if !is_live(context) {
        return Some(format!(
            "UK-4001: the caller context {} is no longer live (revoked or replaced); \
             already-compiled code may not keep using authority it obtained earlier",
            context.label()
        ));
    }
    None
}

// ── strict profile: the declared ABI registry ───────────────────────
//
// A prefix is not a grant. `uk_`/`uz_`/`rs_` name *namespaces*, and the old gate
// admitted any symbol in them that a manifest happened to list. The strict
// profile additionally requires the symbol to be one the bridge actually
// declared (the same tables the JIT builder registers from), so a typo, a symbol
// from another build, or a name a manifest invented cannot become a call.

static STRICT_PROFILE: AtomicBool = AtomicBool::new(false);

static DECLARED_ABI: OnceLock<RwLock<Option<HashSet<String>>>> = OnceLock::new();

/// Every ABI symbol name the bridge declares, derived from the tables the JIT
/// registers (`UNFER_SYMBOLS`, `ZENODO_SYMBOLS`, `RS_FFI_SYMBOLS`) plus the
/// `au_*`/`__*` runtime builtins. One source of truth: a symbol the JIT can
/// resolve is a symbol the strict profile can name.
fn declared_abi() -> &'static RwLock<Option<HashSet<String>>> {
    DECLARED_ABI.get_or_init(|| {
        let mut names: HashSet<String> = HashSet::new();
        #[cfg(feature = "unfer-kernel")]
        for symbol in crate::UNFER_SYMBOLS {
            names.insert(symbol.name.to_string());
        }
        #[cfg(feature = "zenodo-store")]
        for symbol in crate::ZENODO_SYMBOLS {
            names.insert(symbol.name.to_string());
        }
        #[cfg(feature = "tier1-rs")]
        for symbol in crate::RS_FFI_SYMBOLS {
            names.insert(symbol.name.to_string());
        }
        for name in [
            "au_print_int",
            "au_exit",
            "au_alloc",
            "au_calloc",
            "au_free",
            "__union_new",
            "__record_new",
            "__slot_get",
        ] {
            names.insert(name.to_string());
        }
        RwLock::new(Some(names))
    })
}

/// Turn the strict profile on or off for callers without an instance context
/// (legacy binaries and `modhost authorize`). A host-loaded module uses the
/// profile recorded in its own [`InstanceContext`] instead.
pub fn set_strict_profile(on: bool) {
    STRICT_PROFILE.store(on, Ordering::Relaxed);
}

pub fn strict_profile() -> bool {
    STRICT_PROFILE.load(Ordering::Relaxed)
}

/// Declare an ABI symbol beyond the built-in tables (a host-provided adapter).
pub fn declare_abi_symbol(name: &str) {
    let mut guard = declared_abi().write().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(HashSet::new)
        .insert(name.to_string());
}

/// Whether `name` is a declared ABI symbol.
pub fn is_declared_abi_symbol(name: &str) -> bool {
    declared_abi()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|names| names.contains(name))
}

/// Check one gated call for an instance context: liveness first (stale authority
/// is refused before any grant is consulted), then the strict ABI check, then the
/// grant for this context's own module.
pub fn check_instance_call(context: &InstanceContext, callee: &str) -> Result<(), String> {
    if let Some(refusal) = context_refusal(context) {
        return Err(refusal);
    }
    if context.strict && !is_declared_abi_symbol(callee) {
        return Err(format!(
            "UK-4001: strict profile refuses '{}' — it is not a declared ABI symbol \
             (a prefix is not a grant)",
            callee
        ));
    }
    match &context.policy {
        Some(policy) => match policy.authorize(&context.module, "Call", callee) {
            Ok(Decision::Allow) => Ok(()),
            Ok(Decision::Deny) => Err(format!(
                "UK-4001: Authorization denied — '{}' is not granted '{}'",
                context.module, callee
            )),
            Err(e) => Err(e),
        },
        None => check(&context.module, "Call", callee),
    }
}

/// The receiver side of the distributed/effect boundary.
///
/// A context arrives from another process, so the receiver must not trust it:
/// `from_peer` is the peer identity the transport *authenticated*, passed
/// separately from the token, and it must equal the context's `node`. The
/// context is then checked for liveness at the receiver (its own registry) and
/// for a grant — never by asking the sender.
pub fn check_remote_use(
    from_peer: &str,
    context: &InstanceContext,
    action: &str,
    resource: &str,
) -> Result<(), String> {
    match context.node.as_deref() {
        Some(node) if node == from_peer => {}
        Some(node) => {
            return Err(format!(
                "UK-4001: context {} claims node '{node}' but the authenticated peer is \
                 '{from_peer}': a context cannot certify its own node",
                context.label()
            ))
        }
        None => {
            return Err(format!(
                "UK-4001: context {} names no remote node and cannot be used across the \
                 distributed boundary",
                context.label()
            ))
        }
    }
    if let Some(refusal) = context_refusal(context) {
        return Err(refusal);
    }
    if context.strict && !is_declared_abi_symbol(resource) {
        return Err(format!(
            "UK-4001: strict profile refuses '{resource}' — it is not a declared ABI symbol"
        ));
    }
    // The grant is looked up by the *context's* module at the receiver's own
    // policy, so a sender's stale copy of its grants buys nothing here.
    check(&context.module, action, resource)
}

/// Snapshot the manifest engine so a failed load can be rolled back exactly
/// (D08: a load that fails must leave the previous authority untouched).
pub fn manifest_engine_snapshot() -> ManifestAuthEngine {
    manifest_lock()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Merge a module's grants into the live manifest engine instead of replacing it,
/// so loading module B does not forget module A's grants. Returns the previous
/// engine for [`restore_manifest_engine`].
pub fn install_module_grants(engine: ManifestAuthEngine) -> ManifestAuthEngine {
    let previous = manifest_engine_snapshot();
    let mut merged = manifest_lock().write().unwrap_or_else(|e| e.into_inner());
    merged.merge(engine);
    let live = merged.clone();
    drop(merged);
    set_auth_engine(Box::new(live));
    previous
}

/// Put back a snapshot from [`install_module_grants`] (used when the load that
/// installed the grants then failed).
pub fn restore_manifest_engine(previous: ManifestAuthEngine) {
    *manifest_lock().write().unwrap_or_else(|e| e.into_inner()) = previous.clone();
    set_auth_engine(Box::new(previous));
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_MANIFEST: &str = r#"
[module]
name = "demo_module"
version = "0.1.0"

[grants]
kernel = ["uk_version", "uk_model_create", "uk_evolve"]
"#;

    #[test]
    fn manifest_grant_deny() {
        let engine = ManifestAuthEngine::from_toml_str(VALID_MANIFEST).unwrap();
        assert_eq!(
            engine
                .authorize("demo_module", "Call", "uk_version")
                .unwrap(),
            Decision::Allow
        );
        assert_eq!(
            engine
                .authorize("demo_module", "Call", "uk_evolve")
                .unwrap(),
            Decision::Allow
        );
        assert_eq!(
            engine
                .authorize("demo_module", "Call", "uk_model_free")
                .unwrap(),
            Decision::Deny
        );
        assert_eq!(
            engine
                .authorize("evil_module", "Call", "uk_version")
                .unwrap(),
            Decision::Deny
        );
        assert_eq!(
            engine
                .authorize("demo_module", "Write", "uk_version")
                .unwrap(),
            Decision::Deny
        );
    }

    #[test]
    fn manifest_merge() {
        let mut engine = ManifestAuthEngine::from_toml_str(VALID_MANIFEST).unwrap();
        let other = ManifestAuthEngine::from_toml_str(
            r#"
[module]
name = "other_module"

[grants]
kernel = ["uk_version"]
"#,
        )
        .unwrap();
        engine.merge(other);
        assert_eq!(
            engine
                .authorize("demo_module", "Call", "uk_version")
                .unwrap(),
            Decision::Allow
        );
        assert_eq!(
            engine
                .authorize("other_module", "Call", "uk_version")
                .unwrap(),
            Decision::Allow
        );
    }

    #[test]
    fn manifest_missing_grants() {
        let engine = ManifestAuthEngine::from_toml_str(
            r#"
[module]
name = "no_grants_module"
"#,
        )
        .unwrap();
        assert_eq!(
            engine
                .authorize("no_grants_module", "Call", "uk_version")
                .unwrap(),
            Decision::Deny
        );
    }

    #[test]
    fn allow_all_permits_everything() {
        let engine = AllowAll;
        assert_eq!(
            engine.authorize("anyone", "Call", "anything").unwrap(),
            Decision::Allow
        );
    }

    #[test]
    fn manifest_bad_toml() {
        assert!(ManifestAuthEngine::from_toml_str("not valid toml = = }").is_err());
    }

    #[test]
    fn manifest_missing_module_section() {
        assert!(ManifestAuthEngine::from_toml_str(
            r#"
[grants]
kernel = ["uk_version"]
"#,
        )
        .is_err());
    }

    #[test]
    fn manifest_grant_method() {
        let mut engine = ManifestAuthEngine::new();
        engine.grant("my_module", "uk_version");
        assert!(engine.is_granted("my_module", "uk_version"));
        assert!(!engine.is_granted("my_module", "uk_evolve"));
        assert!(!engine.is_granted("other", "uk_version"));
    }

    #[test]
    fn manifest_effect_grant_namespace() {
        // S4: `[grants] effects = [...]` is a separate capability namespace from
        // `[grants] kernel = [...]`, gated by the "Effect" action.
        let engine = ManifestAuthEngine::from_toml_str(
            r#"
[module]
name = "client_module"

[grants]
effects = ["send_notification", "run_experiment"]
"#,
        )
        .unwrap();
        assert_eq!(
            engine
                .authorize("client_module", "Effect", "send_notification")
                .unwrap(),
            Decision::Allow
        );
        assert_eq!(
            engine
                .authorize("client_module", "Effect", "run_experiment")
                .unwrap(),
            Decision::Allow
        );
        assert_eq!(
            engine
                .authorize("client_module", "Effect", "unlisted_effect")
                .unwrap(),
            Decision::Deny
        );
        // Effects are not kernel grants and vice versa.
        assert_eq!(
            engine
                .authorize("client_module", "Call", "send_notification")
                .unwrap(),
            Decision::Deny
        );
        assert_eq!(
            engine
                .authorize("client_module", "Effect", "uk_version")
                .unwrap(),
            Decision::Deny
        );
        // A module without the effect grant is denied even for a listed effect name.
        let denied = ManifestAuthEngine::from_toml_str(
            r#"
[module]
name = "other_module"
"#,
        )
        .unwrap();
        assert_eq!(
            denied
                .authorize("other_module", "Effect", "send_notification")
                .unwrap(),
            Decision::Deny
        );
    }

    #[test]
    fn manifest_effect_merge() {
        let mut engine = ManifestAuthEngine::from_toml_str(
            r#"
[module]
name = "a"

[grants]
effects = ["x"]
"#,
        )
        .unwrap();
        engine.merge(
            ManifestAuthEngine::from_toml_str(
                r#"
[module]
name = "b"

[grants]
effects = ["y"]
"#,
            )
            .unwrap(),
        );
        assert!(engine.is_effect_granted("a", "x"));
        assert!(engine.is_effect_granted("b", "y"));
        assert!(!engine.is_effect_granted("a", "y"));
    }

    #[test]
    fn manifest_effect_grant_method() {
        let mut engine = ManifestAuthEngine::new();
        engine.grant_effect("my_module", "send_notification");
        assert!(engine.is_effect_granted("my_module", "send_notification"));
        assert!(!engine.is_effect_granted("my_module", "run_experiment"));
        assert!(!engine.is_effect_granted("other", "send_notification"));
    }

    fn engine(module: &str, grants: &[&str]) -> ManifestAuthEngine {
        let grants = grants
            .iter()
            .map(|g| format!("\"{g}\""))
            .collect::<Vec<_>>()
            .join(",");
        ManifestAuthEngine::from_toml_str(&format!(
            "[module]\nname = \"{module}\"\n[grants]\nkernel = [{grants}]\n"
        ))
        .expect("manifest")
    }

    #[test]
    fn two_instances_do_not_share_their_grant_snapshots() {
        let a = bind_instance_with_policy("u09_a", false, None, engine("u09_a", &["uk_version"]));
        let b =
            bind_instance_with_policy("u09_b", false, None, engine("u09_b", &["uk_model_free"]));
        assert!(check_instance_call(&a, "uk_version").is_ok());
        let err = check_instance_call(&a, "uk_model_free").expect_err("A cannot use B's grant");
        assert!(err.contains("UK-4001"), "{err}");
        assert!(check_instance_call(&b, "uk_model_free").is_ok());
        let err = check_instance_call(&b, "uk_version").expect_err("B cannot use A's grant");
        assert!(err.contains("UK-4001"), "{err}");
    }

    #[test]
    fn a_user_delegator_is_recorded_without_becoming_the_grant_principal() {
        let context = bind_instance_with_identity(
            "u09_user",
            false,
            Some("did:unfer:alice".to_string()),
            None,
            engine("u09_user", &["uk_version"]),
        );
        assert_eq!(context.module, "u09_user");
        assert_eq!(context.delegator.as_deref(), Some("did:unfer:alice"));
        assert!(
            context.label().contains("for did:unfer:alice"),
            "{}",
            context.label()
        );
        // The grant is the module's, not the user's; naming alice neither adds
        // nor moves a permission.
        assert!(check_instance_call(&context, "uk_version").is_ok());
        assert!(check_instance_call(&context, "uk_model_free").is_err());
    }

    #[test]
    fn a_narrowed_reload_does_not_inherit_the_old_grants() {
        let broad = bind_instance_with_policy(
            "u09_narrow",
            false,
            None,
            engine("u09_narrow", &["uk_version", "uk_model_free"]),
        );
        assert!(check_instance_call(&broad, "uk_model_free").is_ok());

        let narrow = rebind_instance_with_policy(
            &broad,
            "u09_narrow",
            Some(engine("u09_narrow", &["uk_version"])),
        );
        assert!(check_instance_call(&narrow, "uk_version").is_ok());
        let err = check_instance_call(&narrow, "uk_model_free")
            .expect_err("the narrowed snapshot must not retain the earlier grant");
        assert!(err.contains("UK-4001"), "{err}");
        assert!(
            check_instance_call(&broad, "uk_model_free").is_err(),
            "the replaced instance is no longer live"
        );
    }
}
