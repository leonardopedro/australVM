use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use crate::auth::{self, ManifestAuthEngine};
use crate::cps::CpsModule;
use crate::verification::VerificationRequirements;

/// S19 (F18): gatekeeper provisioning modes, a replica of cloudflare's `disabled|optional|
/// `enabled`. A side-effecting module archetype with `[gatekeeper] mode = "disabled"` has its
/// submissions refused up front; anything else defers the mediation to the human console.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GatekeeperMode {
    #[default]
    Enabled,
    Optional,
    Disabled,
}

impl GatekeeperMode {
    pub fn from_toml(v: &str) -> Self {
        match v {
            "disabled" => Self::Disabled,
            "optional" => Self::Optional,
            _ => Self::Enabled,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModuleManifest {
    pub name: String,
    pub version: String,
    pub archetypes: Vec<String>,
    pub archetype: String,
    pub entry: String,
    pub grants: Vec<String>,
    pub effects: Vec<String>,
    /// S21 (F20): `[grants] effects` entries may be tables `{ name = "x", effect_kind = "observe" }`
    /// carrying a trust annotation (`observe` never queues; everything else is a `mutate`). Plain
    /// string entries grant the effect without an annotation (the kernel defaults them to mutate).
    pub effect_kinds: Vec<(String, String)>,
    /// F8 `[grants] observers`: other principals this module may read (actions,
    /// audit entries). A module always observes its own principal.
    pub observers: Vec<String>,
    /// S18 (F17): `[grants] resources` — resource ids introduced to this module this session
    /// (`uk_resource_use`); the loopback installs them on the caller grant set.
    pub resources: Vec<String>,
    pub fs_grants: Vec<String>,
    /// U19: the same entries with the rights each one carries. A plain string
    /// entry is the historical all-rights grant; a `{ root, rights }` table
    /// names a narrower one. Capability handles are opened with exactly these
    /// rights, so `read` cannot imply `write` or `create`.
    pub fs_root_rights: Vec<(String, crate::capstd_mod::caps::FsRights)>,
    /// FS08: the live-usage quota each `[grants] fs` entry names, in the same
    /// order as `fs_root_rights` (so the two are read together). `None` means
    /// the root has no per-root live quota; the cumulative `max_write_bytes`
    /// still applies.
    pub fs_root_live: Vec<(String, Option<u64>)>,
    pub net_grants: Vec<String>,
    /// U20: the address ranges a dialed name must resolve into. Every resolved
    /// address is checked, so an endpoint name alone is not a permission to
    /// reach whatever it currently points at. Empty means every dial is
    /// refused even when an endpoint is listed.
    pub net_ranges: Vec<String>,
    /// U20: the trust anchor bundle (PEM or DER, relative to the module
    /// directory) TLS dials verify against. Absent means TLS is refused rather
    /// than downgraded.
    pub net_ca: Option<String>,
    /// U23: the client certificate chain (PEM or DER, relative to the module
    /// directory) a TLS dial presents when the peer asks for client
    /// authentication. Must be named together with `net_key`.
    pub net_cert: Option<String>,
    /// U23: the PKCS#8 private key for `net_cert` (PEM or DER, relative to the
    /// module directory). Must be named together with `net_cert`.
    pub net_key: Option<String>,
    /// `[limits] net_timeout_ms` — connect and per-IO deadline for a dialed
    /// connection (default 5 s).
    pub net_timeout_ms: Option<u64>,
    /// `[limits] max_ms` — per-call deadline for the host↔sidecar RPC (default 5 s).
    pub max_ms: Option<u64>,
    /// U19: `[limits] max_write_bytes` — cumulative bytes this instance may add
    /// through its filesystem capabilities. Absent means no quota.
    pub max_write_bytes: Option<u64>,
    /// `[limits] memory_bytes` — optional memory cap applied via cgroup where writable.
    pub memory_max_bytes: Option<u64>,
    /// PLAN_lfi.md L2: `[limits] fuel` — loop/self-tail iteration budget. A
    /// module-host load is untrusted, so a missing value gets
    /// `cps::DEFAULT_FUEL_BUDGET`; the compiler's own path stays unmetered.
    pub fuel: Option<u64>,
    /// PLAN_lfi.md L3/L6: `[limits] sandbox` — compile this module with
    /// checked memory. `true` (the default) makes the hosted compile refuse
    /// raw `Deref`/`Store`, `__slot_get` and `__deref` (`LFI-3002`) and run the
    /// module's heap out of the arena (`[limits] arena_bytes`). `false` is
    /// refused rather than read as "unchecked": a manifest author cannot opt
    /// out of the boundary, and the arena makes the checked form usable.
    pub sandbox: bool,
    /// PLAN_lfi.md L6: `[limits] arena_bytes` — the module's whole heap. Every
    /// `au_alloc`/`au_calloc` the module makes comes from this one bump arena,
    /// which is also the region the checked load clamps against, so the value
    /// bounds memory growth and the address range in one number. Absent uses
    /// `cps::DEFAULT_ARENA_BYTES`.
    pub arena_bytes: Option<u64>,
    /// PLAN_lfi.md L6: `[limits] allowlist = "host.txt"` — a file (relative to
    /// the module directory) naming the kernel symbols the host permits. It
    /// only narrows `[grants] kernel`/`zenodo`: a grant the file omits is a
    /// load-time refusal (`LFI-6002`), not a silent drop, and a symbol the file
    /// names but the manifest does not grant stays ungranted. Absent means the
    /// manifest's grants are the whole answer (the historical behaviour).
    pub allowlist: Option<String>,
    /// PLAN_lfi.md L7: `[limits] isolate = "process"` — run every entry in a
    /// fresh forked address space with its arena shared, instead of on this
    /// thread's. The module keeps its heap and its result; it cannot write the
    /// host's memory or reach another module's arena, and a fault it causes
    /// kills the child, not the host. Absent or `"thread"` keeps the in-process
    /// entry. Any other value is refused rather than read as "thread".
    pub isolate_process: bool,
    /// PLAN_lfi.md L9: `[limits] ipc = "ring"` — this module may exchange
    /// messages through a zero-copy ring inside its own sealed arena instead of
    /// the host's copy-on-send port (the default, `"port"`). The cell is the
    /// request; the host's policy is the grant, and a port-only host refuses a
    /// ring request at load (`LFI-7102`) rather than degrading it silently.
    /// Any value other than `"port"`/`"ring"` is refused, never read as the
    /// default.
    pub ipc_ring: bool,
    /// PLAN_lfi.md L12: `[limits] gpu = "batch"` — this module may send GPU
    /// batches (one L9 message field, decoded by `safestos/gpu/src/batch.rs`).
    /// The cell is the request; the host's policy is the grant, and a host that
    /// did not grant the tier refuses the manifest at load (`LFI-7155`) rather
    /// than leaving a batch path reachable. `"none"` (the default) states no
    /// GPU access; any other value is refused, never read as the default.
    pub gpu_batch: bool,
    /// S19 (F18): `[gatekeeper] mode` — side-effect provisioning for gatekeeper modules.
    pub gatekeeper_mode: GatekeeperMode,
    /// D08: `[module] profile = "strict"`. In the strict profile a gated call is
    /// admitted only when the symbol is a declared ABI registry entry *and* the
    /// manifest grants it; no prefix is an ambient grant. Absent or any other
    /// value means the historical (grant-list) profile.
    pub strict: bool,
    /// D08: `[module] node` — the remote node this module serves. A context with
    /// a node is the only kind a receiver will accept across the distributed
    /// boundary, and the value is configuration: a peer never supplies it.
    pub node: Option<String>,
    /// D18: the optional versioned `[verify]` requirements. A legacy L8 table
    /// (`liquid` only) keeps its old meaning; a versioned table is enforced
    /// against `verification.ok` at load.
    pub verification: VerificationRequirements,
}

impl ModuleManifest {
    pub fn from_toml_str(s: &str) -> Result<Self, String> {
        let v: toml::Value = toml::from_str(s).map_err(|e| format!("TOML parse error: {e}"))?;
        let module = v.get("module").ok_or("missing [module] section")?;
        let name = module
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or("missing module.name")?
            .to_string();
        let version = module
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("0.0.0")
            .to_string();
        let archetypes = module
            .get("archetypes")
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let entry = module
            .get("entry")
            .and_then(|e| e.as_str())
            .unwrap_or("run")
            .to_string();
        let grants = v
            .get("grants")
            .and_then(|g| g.get("kernel"))
            .and_then(|k| k.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let archetype = module
            .get("archetype")
            .and_then(|a| a.as_str())
            .unwrap_or("austral_cps")
            .to_string();
        let effects = v
            .get("grants")
            .and_then(|g| g.get("effects"))
            .and_then(|e| e.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        // S21 (F20): annotated effect entries `{ name = "...", effect_kind = "observe" }` grant the
        // name AND carry the trust annotation; plain strings grant without annotation (kernel
        // treats them as mutations). The annotation is host metadata — never a vetted claim.
        let effect_kinds = v
            .get("grants")
            .and_then(|g| g.get("effects"))
            .and_then(|e| e.as_array())
            .map(|a| {
                let mut out = Vec::new();
                for item in a {
                    if let toml::Value::Table(t) = item {
                        if let Some(name) = t.get("name").and_then(|n| n.as_str()) {
                            let kind = t
                                .get("effect_kind")
                                .and_then(|k| k.as_str())
                                .unwrap_or("mutate");
                            out.push((name.to_string(), kind.to_string()));
                        }
                    }
                }
                out
            })
            .unwrap_or_default();
        let observers = v
            .get("grants")
            .and_then(|g| g.get("observers"))
            .and_then(|o| o.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let max_ms = v
            .get("limits")
            .and_then(|l| l.get("max_ms"))
            .and_then(|m| m.as_integer())
            .map(|m| m as u64);
        let max_write_bytes = v
            .get("limits")
            .and_then(|l| l.get("max_write_bytes"))
            .and_then(|m| m.as_integer())
            .map(|m| m as u64);
        let memory_max_bytes = v
            .get("limits")
            .and_then(|l| l.get("memory_bytes"))
            .and_then(|m| m.as_integer())
            .map(|m| m as u64);
        let fuel = v
            .get("limits")
            .and_then(|l| l.get("fuel"))
            .and_then(|f| f.as_integer());
        if let Some(f) = fuel {
            if f <= 0 {
                return Err(
                    "[limits] fuel must be a positive iteration count (0/absent means the \
                     host default, not unlimited for a hosted module)"
                        .to_string(),
                );
            }
        }
        let sandbox = match v.get("limits").and_then(|l| l.get("sandbox")) {
            None | Some(toml::Value::Boolean(true)) => true,
            Some(toml::Value::Boolean(false)) => {
                return Err(
                    "[limits] sandbox cannot be false: a hosted module compiles with \
                     checked memory only"
                        .to_string(),
                )
            }
            Some(_) => return Err("[limits] sandbox must be a boolean".to_string()),
        };
        let arena_bytes = match v.get("limits").and_then(|l| l.get("arena_bytes")) {
            None => None,
            Some(toml::Value::Integer(a)) => Some(*a),
            // A string or float must not read as "absent": that would silently
            // give the module the default budget it did not ask for.
            Some(_) => return Err("[limits] arena_bytes must be an integer byte count".to_string()),
        };
        if let Some(a) = arena_bytes {
            if a <= 0 {
                return Err(
                    "[limits] arena_bytes must be a positive byte count (absent means \
                     the host default)"
                        .to_string(),
                );
            }
        }
        let arena_bytes = arena_bytes.map(|a| a as u64);
        let allowlist = parse_allowlist(v.get("limits").and_then(|l| l.get("allowlist")))?;
        let isolate_process = match v.get("limits").and_then(|l| l.get("isolate")) {
            None => false,
            Some(toml::Value::String(s)) if s == "thread" => false,
            Some(toml::Value::String(s)) if s == "process" => true,
            Some(toml::Value::String(_)) => {
                return Err("[limits] isolate must be \"thread\" or \"process\"".to_string())
            }
            Some(_) => {
                return Err(
                    "[limits] isolate must be a string (\"thread\" or \"process\")".to_string(),
                )
            }
        };
        let ipc_ring = match v.get("limits").and_then(|l| l.get("ipc")) {
            None => false,
            Some(toml::Value::String(s)) if s == "port" => false,
            Some(toml::Value::String(s)) if s == "ring" => true,
            Some(toml::Value::String(_)) => {
                return Err("[limits] ipc must be \"port\" or \"ring\"".to_string())
            }
            Some(_) => {
                return Err("[limits] ipc must be a string (\"port\" or \"ring\")".to_string())
            }
        };
        let gpu_batch = match v.get("limits").and_then(|l| l.get("gpu")) {
            None => false,
            Some(toml::Value::String(s)) if s == "none" => false,
            Some(toml::Value::String(s)) if s == "batch" => true,
            Some(toml::Value::String(_)) => {
                return Err("[limits] gpu must be \"none\" or \"batch\"".to_string())
            }
            Some(_) => {
                return Err("[limits] gpu must be a string (\"none\" or \"batch\")".to_string())
            }
        };
        let gatekeeper_mode = v
            .get("gatekeeper")
            .and_then(|g| g.get("mode"))
            .and_then(|m| m.as_str())
            .map(GatekeeperMode::from_toml)
            .unwrap_or_default();
        // An unknown profile is not silently downgraded to the permissive one: a
        // manifest that asks for a posture this loader does not implement is an
        // error, because silently ignoring it would disable exactly the check the
        // author asked for.
        let strict = match module.get("profile").and_then(|p| p.as_str()) {
            None | Some("default") => false,
            Some("strict") => true,
            Some(other) => {
                return Err(format!(
                    "[module] profile must be \"default\" or \"strict\", got {other:?}"
                ))
            }
        };
        let node = match module.get("node") {
            None => None,
            Some(v) => match v.as_str() {
                Some(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                _ => return Err("[module] node must be a non-empty string".to_string()),
            },
        };
        // U19: `[grants] fs` entries are either a path string (the historical
        // all-rights grant) or a `{ root, rights }` table. Unknown keys, a table
        // without `rights`, and an unknown right name are errors: a typo must
        // not silently widen or narrow what the module can do.
        let mut fs_grants: Vec<String> = Vec::new();
        let mut fs_root_rights: Vec<(String, crate::capstd_mod::caps::FsRights)> = Vec::new();
        let mut fs_root_live: Vec<(String, Option<u64>)> = Vec::new();
        if let Some(entries) = v
            .get("grants")
            .and_then(|g| g.get("fs"))
            .and_then(|f| f.as_array())
        {
            for (index, entry) in entries.iter().enumerate() {
                let (root, rights, live_quota) = match entry {
                    toml::Value::String(root) => {
                        (root.clone(), crate::capstd_mod::caps::FsRights::ALL, None)
                    }
                    toml::Value::Table(table) => {
                        for key in table.keys() {
                            if key != "root" && key != "rights" && key != "live_quota_bytes" {
                                return Err(format!(
                                    "[grants] fs[{index}] has unknown key {key:?} \
                                     (expected root, rights, live_quota_bytes)"
                                ));
                            }
                        }
                        let root = table
                            .get("root")
                            .and_then(|r| r.as_str())
                            .ok_or_else(|| format!("[grants] fs[{index}] needs a string `root`"))?
                            .to_string();
                        let text =
                            table
                                .get("rights")
                                .and_then(|r| r.as_str())
                                .ok_or_else(|| {
                                    format!(
                                        "[grants] fs[{index}] ({root}) needs `rights`; a root \
                                     without rights would be an implicit all-rights grant"
                                    )
                                })?;
                        let rights = crate::capstd_mod::caps::FsRights::parse(text)
                            .map_err(|e| format!("[grants] fs[{index}] ({root}): {e}"))?;
                        // FS08: an optional live-usage quota. A negative or
                        // non-integer value is refused rather than ignored.
                        let live_quota = match table.get("live_quota_bytes") {
                            None => None,
                            Some(value) => Some(
                                value
                                    .as_integer()
                                    .and_then(|n| u64::try_from(n).ok())
                                    .ok_or_else(|| {
                                        format!(
                                            "[grants] fs[{index}] ({root}) `live_quota_bytes` \
                                             must be a non-negative integer"
                                        )
                                    })?,
                            ),
                        };
                        (root, rights, live_quota)
                    }
                    other => {
                        return Err(format!(
                            "[grants] fs[{index}] must be a path string or a \
                             {{ root, rights }} table, got {other:?}"
                        ))
                    }
                };
                fs_grants.push(root.clone());
                fs_root_rights.push((root.clone(), rights));
                fs_root_live.push((root, live_quota));
            }
        }
        let net_grants = v
            .get("grants")
            .and_then(|g| g.get("net"))
            .and_then(|n| n.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        // U20: the address ranges and trust anchor complete the network grant.
        // A typo is refused when the policy is built, not ignored here.
        let net_ranges = v
            .get("grants")
            .and_then(|g| g.get("net_ips"))
            .and_then(|n| n.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let net_ca = v
            .get("grants")
            .and_then(|g| g.get("net_ca"))
            .and_then(|n| n.as_str())
            .map(String::from);
        let net_cert = v
            .get("grants")
            .and_then(|g| g.get("net_cert"))
            .and_then(|n| n.as_str())
            .map(String::from);
        let net_key = v
            .get("grants")
            .and_then(|g| g.get("net_key"))
            .and_then(|n| n.as_str())
            .map(String::from);
        let net_timeout_ms = v
            .get("limits")
            .and_then(|l| l.get("net_timeout_ms"))
            .and_then(|m| m.as_integer())
            .map(|m| m as u64);
        let resources = v
            .get("grants")
            .and_then(|g| g.get("resources"))
            .and_then(|r| r.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        // D18: parse the profile with its own strict reader. Unknown keys and
        // versioned fields without a version are errors, not ignored data.
        let verification = VerificationRequirements::from_toml_str(s)?;
        let profile_errors = verification.manifest_errors(strict);
        if !profile_errors.is_empty() {
            return Err(format!(
                "[verify] profile is inconsistent: {}",
                profile_errors.join("; ")
            ));
        }
        Ok(Self {
            name,
            version,
            archetypes,
            archetype,
            entry,
            grants,
            effects,
            effect_kinds,
            observers,
            resources,
            fs_grants,
            fs_root_rights,
            fs_root_live,
            net_grants,
            net_ranges,
            net_ca,
            net_cert,
            net_key,
            net_timeout_ms,
            max_ms,
            max_write_bytes,
            memory_max_bytes,
            fuel: fuel.map(|f| f as u64),
            sandbox,
            arena_bytes,
            allowlist,
            isolate_process,
            ipc_ring,
            gpu_batch,
            gatekeeper_mode,
            strict,
            node,
            verification,
        })
    }
}

/// Active execution backend for a loaded module. S1 upgrades this from the bare
/// `functions`/`cps_data`/`ecma` fields into a single runtime abstraction so a
/// `ModuleHandle` carries exactly one backend.
pub enum IrRuntime {
    /// CPS binary compiled to native IR via the Cranelift JIT (the default/legacy path).
    Jit {
        /// `name -> finalized function pointer` for each exported CPS function.
        functions: HashMap<String, usize>,
        /// Raw compiled CPS bytes (retained for introspection / rebuilds).
        cps_data: Vec<u8>,
        /// L6: the arena this module's compile reserved, if it compiled checked.
        /// The entry trampoline installs it as x21 and as the allocation heap,
        /// so a module never runs against a neighbour's region.
        arena_base: Option<u64>,
    },
    /// ECMAScript module served by a workerd sidecar (S1). Calls are JSON-RPC over a
    /// capability loopback rather than a native function pointer.
    #[cfg(feature = "ecmascript")]
    Ecma(crate::ecma::EcmaSidecar),
}

impl IrRuntime {
    pub fn is_ecmascript(&self) -> bool {
        #[cfg(feature = "ecmascript")]
        {
            matches!(self, IrRuntime::Ecma(_))
        }
        #[cfg(not(feature = "ecmascript"))]
        {
            false
        }
    }

    pub fn function_ptr(&self, name: &str) -> Option<usize> {
        match self {
            IrRuntime::Jit { functions, .. } => functions.get(name).copied(),
            #[cfg(feature = "ecmascript")]
            IrRuntime::Ecma(_) => None,
        }
    }

    /// L6: this module's own arena, or `None` for a compile that reserved none.
    pub fn arena_base(&self) -> Option<u64> {
        match self {
            IrRuntime::Jit { arena_base, .. } => *arena_base,
            #[cfg(feature = "ecmascript")]
            IrRuntime::Ecma(_) => None,
        }
    }

    /// L7: the CPS bytes this handle was compiled from, which is what the
    /// exec'd worker compiles for itself instead of inheriting the host's JIT.
    pub fn cps_data(&self) -> Option<&[u8]> {
        match self {
            IrRuntime::Jit { cps_data, .. } => Some(cps_data),
            #[cfg(feature = "ecmascript")]
            IrRuntime::Ecma(_) => None,
        }
    }

    pub fn entrypoint_ptr(&self, entry: &str) -> Option<usize> {
        self.function_ptr(entry)
            .or_else(|| self.function_ptr("run"))
            .or_else(|| self.function_ptr("main"))
            .or_else(|| match self {
                IrRuntime::Jit { functions, .. } => functions.values().next().copied(),
                #[cfg(feature = "ecmascript")]
                IrRuntime::Ecma(_) => None,
            })
    }
}

pub struct ModuleHandle {
    pub manifest: ModuleManifest,
    pub runtime: IrRuntime,
    pub call_count: u64,
    /// D08: this instance's immutable authority identity, bound at load. The
    /// host checks it before every call, so a revoked or replaced instance stops
    /// being callable even though its compiled code is still in memory.
    pub context: auth::InstanceContext,
}

impl ModuleHandle {
    #[cfg(feature = "ecmascript")]
    pub fn ecma(&self) -> Option<&crate::ecma::EcmaSidecar> {
        match &self.runtime {
            IrRuntime::Ecma(sidecar) => Some(sidecar),
            IrRuntime::Jit { .. } => None,
        }
    }

    /// True if this module is served by the workerd ECMAScript backend (S1).
    pub fn is_ecmascript(&self) -> bool {
        self.runtime.is_ecmascript()
    }

    /// Number of `uk_*` symbols / entrypoints in this module (JIT function count; 0 for
    /// ECMAScript, whose call surface is the granted capability set).
    pub fn function_count(&self) -> usize {
        match &self.runtime {
            IrRuntime::Jit { functions, .. } => functions.len(),
            #[cfg(feature = "ecmascript")]
            IrRuntime::Ecma(_) => 0,
        }
    }
}

pub struct ModuleHost {
    modules: HashMap<String, ModuleHandle>,
    /// Per-instance registry (S5/F3): each key is `"{module_name}@{instance_id}"`. Every
    /// instance owns its own workerd sidecar (own staging dir + unix sockets) and an optional
    /// kernel `Session` handle (from `instantiate_from_blueprint` / `restore_instance`).
    #[cfg(feature = "ecmascript")]
    instances: HashMap<String, ModuleInstance>,
    /// PLAN_lfi.md L9: whether this host grants the zero-copy ring tier. Off by
    /// default; the manifest asks, `set_ring_allowed` answers.
    ring_allowed: bool,
    /// PLAN_lfi.md L12: whether this host grants GPU batches. Off by default;
    /// the manifest asks (`[limits] gpu = "batch"`), `set_gpu_allowed` answers.
    gpu_allowed: bool,
}

/// One isolated instance of a module: a dedicated workerd sidecar + (optionally) a kernel
/// session handle. Created by [`ModuleHost::instantiate`] or [`ModuleHost::instantiate_from_blueprint`].
#[cfg(feature = "ecmascript")]
pub struct ModuleInstance {
    pub key: String,
    pub manifest: ModuleManifest,
    pub sidecar: crate::ecma::EcmaSidecar,
    pub dir: std::path::PathBuf,
    pub session: Option<i64>,
    pub call_count: u64,
}

#[cfg(feature = "ecmascript")]
impl ModuleInstance {
    pub fn session_handle(&self) -> Option<i64> {
        self.session
    }
}

/// PLAN_lfi.md L9: the page the host hands a module, and the address its
/// `attachRing` takes. `layout` and `generation` are the ones the host installed
/// in the page's first [`crate::ipc::RING_CONTROL_BYTES`] bytes; a module that
/// reads a different layout is refused (`LFI-7105`), not trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingPage {
    /// The page's address inside the module's arena — what `attachRing` wraps.
    pub base: u64,
    pub layout: crate::ipc::RingLayout,
    pub generation: u64,
}

impl Default for ModuleHost {
    fn default() -> Self {
        Self::new()
    }
}

impl ModuleHost {
    pub fn new() -> Self {
        Self {
            modules: HashMap::new(),
            #[cfg(feature = "ecmascript")]
            instances: HashMap::new(),
            ring_allowed: false,
            gpu_allowed: false,
        }
    }

    /// PLAN_lfi.md L9: permit `[limits] ipc = "ring"` on this host. The default
    /// is port-only, so a manifest cannot grant itself the zero-copy tier; a
    /// deployment that wants it says so here (`modhost` passes its policy).
    pub fn set_ring_allowed(&mut self, allowed: bool) {
        self.ring_allowed = allowed;
    }

    /// PLAN_lfi.md L12: permit `[limits] gpu = "batch"` on this host. Off by
    /// default, so a manifest cannot grant itself the GPU tier; a deployment
    /// that has a device and wants the batch path says so here (`modhost`
    /// passes its policy).
    pub fn set_gpu_allowed(&mut self, allowed: bool) {
        self.gpu_allowed = allowed;
    }

    /// The L12 GPU tier decision, in one place: a batch request is refused
    /// (`LFI-7155`) on a host that did not grant it, and never silently
    /// ignored — a loaded module whose manifest asked for GPU access it will
    /// not get is a policy error, not a module that quietly has no GPU.
    fn check_gpu_grant(&self, manifest: &ModuleManifest) -> Result<(), String> {
        if manifest.gpu_batch && !self.gpu_allowed {
            return Err(format!(
                "LFI-7155: module '{}' asks for [limits] gpu = \"batch\", but this host \
                 does not grant GPU batches; the GPU tier is granted by the host, not \
                 claimed by the manifest",
                manifest.name
            ));
        }
        Ok(())
    }

    /// The L9 tier decision, in one place: a ring request is refused (`LFI-7102`)
    /// on a port-only host, and never silently downgraded to a port.
    fn check_ipc_tier(&self, manifest: &ModuleManifest) -> Result<(), String> {
        if manifest.ipc_ring && !self.ring_allowed {
            return Err(format!(
                "LFI-7102: module '{}' asks for [limits] ipc = \"ring\", but this host is \
                 port-only; the ring tier is granted by the host, not claimed by the manifest",
                manifest.name
            ));
        }
        Ok(())
    }

    /// PLAN_lfi.md L9, host half of the `attachRing` ABI: hand `manifest`'s
    /// module its ring control page.
    ///
    /// The page is allocated inside the module's own installed arena (so it is
    /// the module's sealed region, not host heap the guest would have to trust),
    /// initialised with `layout` and stamped with `generation` by
    /// [`crate::ipc::ring_init`], and returned as the address the module's
    /// `attachRing(page, …)` receives — `examples/lfi-ring/Ring.aui` wraps that
    /// address as a linear `Ring`, whose `detachRing` is the module's half of
    /// the same handshake.
    ///
    /// Both directions of the tier decision are refusals rather than defaults: a
    /// manifest that did not ask for the tier does not get a page, and a
    /// port-only host does not hand one to a manifest that did (`LFI-7102`).
    pub fn hand_ring_page(
        &self,
        manifest: &ModuleManifest,
        layout: crate::ipc::RingLayout,
        generation: u64,
    ) -> Result<RingPage, String> {
        if !manifest.ipc_ring {
            return Err(format!(
                "LFI-7102: module '{}' does not ask for [limits] ipc = \"ring\", so this host \
                 does not hand it a ring page; the tier is a grant the manifest requests",
                manifest.name
            ));
        }
        self.check_ipc_tier(manifest)?;
        let span = layout.span();
        let base = match crate::cps::arena_alloc(span) {
            crate::cps::ArenaAlloc::Ok(ptr) => ptr as u64,
            crate::cps::ArenaAlloc::NotInstalled => {
                return Err(format!(
                    "LFI-7102: module '{}' has no installed arena, so there is no sealed \
                     region to place its ring page in",
                    manifest.name
                ))
            }
            crate::cps::ArenaAlloc::Exhausted => {
                return Err(format!(
                    "LFI-7102: the arena behind module '{}' has no room for a {span}-byte \
                     ring page",
                    manifest.name
                ))
            }
        };
        // SAFETY: `arena_alloc` handed out exactly `span` bytes at `base` inside
        // the installed arena and does not hand the same range out again, so the
        // page is unaliased for as long as the module holds it. The module's
        // `Ring` is linear, so `detachRing` is the only place it comes back.
        let page = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, span) };
        if let Err(error) = crate::ipc::ring_init(page, layout, generation) {
            return Err(format!(
                "LFI-7102: module '{}' cannot be given a {}x{} ring page: {error}",
                manifest.name, layout.slots, layout.slot_bytes
            ));
        }
        // L10: publish the page against the arena it lives in, so a module
        // written in the source language can name it (`au_ring_page`) without
        // an entry argument it cannot declare. A recorded page is what makes
        // the handoff a handoff: `ring_init` alone leaves bytes the module has
        // no way to reference.
        if let Err(error) = crate::cps::set_ring_page(base, span) {
            return Err(format!(
                "LFI-7102: module '{}' cannot be given a {}x{} ring page: {error}",
                manifest.name, layout.slots, layout.slot_bytes
            ));
        }
        Ok(RingPage {
            base,
            layout,
            generation,
        })
    }

    /// PLAN_lfi.md L10 stage B: pop and mount the UI subtree a ring module
    /// pushed into the page [`Self::hand_ring_page`] gave it.
    ///
    /// The page is the one the host installed: `page.base`/`page.layout` are
    /// the host's own values, and `page.generation` is checked by
    /// [`crate::ipc::ring_pop`] against the page's counter, so a stale slot
    /// from an earlier run is refused rather than mounted as this run's tree.
    pub fn mount_ui(
        &self,
        page: &RingPage,
        policy: &crate::ui::Policy,
    ) -> Result<crate::ui::Mount, String> {
        // SAFETY: `hand_ring_page` allocated exactly `layout.span()` bytes at
        // `base` inside the module's installed arena and returned them only as
        // this `RingPage`; the module's `Ring` is linear, so no other reference
        // to the range exists while the host reads a message out of it.
        let arena =
            unsafe { std::slice::from_raw_parts_mut(page.base as *mut u8, page.layout.span()) };
        crate::ui::mount_from_ring(arena, page.layout, page.generation, policy)
    }

    /// PLAN_lfi.md L10 stage B: pop and apply one patch a ring module pushed
    /// into its page. The patch names only ids `mount` issued, so a module
    /// cannot address a node it does not own.
    pub fn patch_ui(
        &self,
        page: &RingPage,
        mount: &crate::ui::Mount,
        policy: &crate::ui::Policy,
    ) -> Result<crate::ui::Mounted, String> {
        // SAFETY: as in `mount_ui` — this `RingPage` is the only reference to
        // the page's range, and it is the range `hand_ring_page` allocated.
        let arena =
            unsafe { std::slice::from_raw_parts_mut(page.base as *mut u8, page.layout.span()) };
        crate::ui::patch_from_ring(arena, page.layout, page.generation, mount, policy)
    }

    /// PLAN_lfi.md L12 stage B: pop and admit the GPU batch a ring module
    /// pushed into the page [`Self::hand_ring_page`] gave it.
    ///
    /// The host decides the tier here as well, in both directions: a manifest
    /// that did not ask for `[limits] gpu = "batch"` has no batch path, and one
    /// that asked gets `LFI-7155` unless the host granted it (as at load). The
    /// budget is the host's, never the message's, and the page is the one the
    /// host installed, so a batch is admitted from bytes the module can no
    /// longer reach.
    #[cfg(feature = "gpu-batch")]
    pub fn admit_gpu_batch(
        &self,
        manifest: &ModuleManifest,
        page: &RingPage,
        artifacts: &avm_gpu::batch::Artifacts,
        limits: &avm_gpu::run::LimitsView,
        budget: &avm_gpu::batch::BatchBudget,
    ) -> Result<avm_gpu::batch::AdmittedBatch, String> {
        if !manifest.gpu_batch {
            return Err(format!(
                "LFI-7155: module '{}' does not ask for [limits] gpu = \"batch\", so this \
                 host does not admit a GPU batch from it",
                manifest.name
            ));
        }
        self.check_gpu_grant(manifest)?;
        // SAFETY: `hand_ring_page` allocated exactly `layout.span()` bytes at
        // `base` inside the module's installed arena and gave them back only as
        // this `RingPage`; the module's `Ring` is linear, so no other reference
        // to the range exists while the host pops a message out of it.
        let arena =
            unsafe { std::slice::from_raw_parts_mut(page.base as *mut u8, page.layout.span()) };
        crate::gpu_batch::admit_from_ring(
            arena,
            page.layout,
            page.generation,
            artifacts,
            limits,
            budget,
        )
    }

    /// H8: resolve the module's runtime archetype through the registered
    /// harness resolver. `approved` is the module's own `[module] archetypes`
    /// allowlist (operator config may add to it); the module's `[module]
    /// archetype` is the request. Returns the resolved archetype id, or a
    /// non-retryable rejection (UK-4001 family) when the request is unapproved.
    pub fn resolve_runtime_choice(&self, manifest: &ModuleManifest) -> Result<String, String> {
        let approved: Vec<&str> = manifest.archetypes.iter().map(|s| s.as_str()).collect();
        let org = std::env::var("UNFER_HARNESS_ORG")
            .ok()
            .filter(|s| !s.is_empty());
        // No scope override wired in the loader yet; the module request is the
        // operative candidate, with `austral_cps` as the default fallback.
        match unfer_protocol::resolve_runtime_choice(
            &approved,
            org.as_deref(),
            None,
            "austral_cps",
            Some(&manifest.archetype),
        ) {
            unfer_protocol::RuntimeChoice::Profile(id) => Ok(id.to_string()),
            unfer_protocol::RuntimeChoice::Rejected { requested } => Err(format!(
                "UK-4001: archetype '{requested}' is not approved for module '{}'",
                manifest.name
            )),
        }
    }

    /// Instance key format: `"{module_name}@{instance_id}"`.
    #[cfg(feature = "ecmascript")]
    pub fn instance_key(module_name: &str, instance_id: &str) -> String {
        format!("{module_name}@{instance_id}")
    }

    pub fn load(&mut self, module_dir: &Path) -> Result<&ModuleHandle, String> {
        let manifest_path = module_dir.join("module.toml");
        let cps_path = module_dir.join("module.cps");

        let toml_str = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
        let manifest = ModuleManifest::from_toml_str(&toml_str)?;
        self.check_ipc_tier(&manifest)?;
        self.check_gpu_grant(&manifest)?;
        // D18: a versioned distributed profile is load-bearing. A required
        // profile without matching `verification.ok` fails before any code is
        // compiled, and an optional one leaves a loggable gap.
        let _verification_note = manifest
            .verification
            .check_evidence(module_dir, manifest.strict)?;

        let mut engine = ManifestAuthEngine::from_toml_str(&toml_str)
            .map_err(|e| format!("manifest auth error: {e}"))?;
        // PLAN_lfi.md L6: `[limits] allowlist` is host policy over the
        // manifest's grants, so it has to be applied to the engine that is
        // installed, not checked next to it.
        restrict_kernel_grants(&mut engine, module_dir, manifest.allowlist.as_deref())?;

        // D08: this module gets its own immutable identity and its grants are
        // merged with the modules already loaded, not swapped in over them. The
        // compile below runs inside this identity's caller scope, so the JIT gate
        // attributes each `uk_*` call to *this* module rather than to whichever
        // manifest happened to load last. The process-global deployment
        // principal is deliberately left alone: loading a module must not
        // redefine the authority of code compiled outside it.
        let context = auth::bind_instance_with_policy(
            manifest.name.clone(),
            manifest.strict,
            manifest.node.clone(),
            engine.clone(),
        );
        // EX7d: callback-export admission is checked against this manifest's
        // explicit allowlist before the compiled handle is kept.
        let callback_policy = engine.clone();
        let previous_grants = auth::install_module_grants(engine);

        let instance = context.instance;
        let loaded = {
            let _scope = auth::enter_caller(&context);
            // H8: resolve the runtime archetype through the registered harness
            // resolver (approval + org floor + fallback); reject the unapproved one
            // (UK-4001 family) instead of silently falling back.
            match self.resolve_runtime_choice(&manifest) {
                Err(e) => Err(e),
                Ok(resolved) if resolved != manifest.archetype => Err(format!(
                    "UK-4001: archetype '{}' resolved to '{resolved}' which the loader does not \
                     map; add an adapter for the resolved profile",
                    manifest.archetype
                )),
                Ok(_) if manifest.archetype == "ecmascript" => {
                    // ECMAScript archetype: serve the module's JS via a workerd
                    // sidecar (S1) instead of compiling a CPS binary into Cranelift IR.
                    #[cfg(feature = "ecmascript")]
                    {
                        let paths = crate::ecma::WorkerdPaths::from_env();
                        match paths {
                            Ok(paths) => {
                                let staging = module_dir.join(".unfer-ecma");
                                crate::ecma::EcmaSidecar::spawn(
                                    module_dir, &staging, &manifest, &paths,
                                )
                                .map(|sidecar| {
                                    let name = manifest.name.clone();
                                    (
                                        name,
                                        ModuleHandle {
                                            manifest,
                                            runtime: IrRuntime::Ecma(sidecar),
                                            call_count: 0,
                                            context,
                                        },
                                    )
                                })
                            }
                            Err(e) => Err(e),
                        }
                    }
                    #[cfg(not(feature = "ecmascript"))]
                    {
                        Err("archetype 'ecmascript' requires the 'ecmascript' feature \
                             (workerd sidecar)"
                            .to_string())
                    }
                }
                Ok(_) => std::fs::read(&cps_path)
                    .map_err(|e| format!("cannot read {}: {e}", cps_path.display()))
                    .and_then(|cps_data| {
                        compile_cps_binary(
                            &cps_data,
                            fuel_budget_for(&manifest),
                            manifest.sandbox,
                            arena_bytes_for(&manifest),
                            manifest.isolate_process,
                            None,
                        )
                        .map(|(functions, arena_base)| (cps_data, functions, arena_base))
                    })
                    .and_then(|(cps_data, functions, arena_base)| {
                        callback_policy
                            .check_exported_callbacks(
                                &manifest.name,
                                functions.keys().map(|s| s.as_str()),
                            )?;
                        let name = manifest.name.clone();
                        Ok((
                            name,
                            ModuleHandle {
                                manifest,
                                runtime: IrRuntime::Jit {
                                    functions,
                                    cps_data,
                                    arena_base,
                                },
                                call_count: 0,
                                context,
                            },
                        ))
                    }),
            }
        };

        match loaded {
            Ok((name, handle)) => {
                // D09: the host builds this instance's capabilities — a directory
                // rooted in its own state directory and the single peer it serves
                // — and installs them under its identity. A module receives
                // handles from here; it never receives a path it could re-root or
                // a network capability that can dial an arbitrary host. A load
                // that cannot get its capability set is a failed load.
                let state_dir = module_dir.join(".state");
                let peers: Vec<String> = handle.manifest.node.clone().into_iter().collect();
                // U19: the state-dir handle gets the union of the rights on the
                // grants rooted at it (`.`/`""`); with no `[grants] fs` at all it
                // keeps the historical all-rights grant. Extra roots are opened
                // only by index and carry exactly the rights the grant names.
                let state_rights = if handle.manifest.fs_root_rights.is_empty() {
                    crate::capstd_mod::caps::FsRights::ALL
                } else {
                    handle
                        .manifest
                        .fs_root_rights
                        .iter()
                        .filter(|(root, _)| {
                            let root = root.trim();
                            root.is_empty() || root == "."
                        })
                        .fold(
                            crate::capstd_mod::caps::FsRights::NONE,
                            |acc, (_, rights)| acc.union(*rights),
                        )
                };
                // FS08: a live quota named on a state-directory entry bounds
                // the state root; more than one is read as the tightest, since
                // a looser duplicate must not widen it.
                let live_at = |index: usize| {
                    handle
                        .manifest
                        .fs_root_live
                        .get(index)
                        .and_then(|(_, live)| *live)
                };
                let state_live_quota = handle
                    .manifest
                    .fs_root_rights
                    .iter()
                    .enumerate()
                    .filter(|(_, (root, _))| {
                        let root = root.trim();
                        root.is_empty() || root == "."
                    })
                    .filter_map(|(index, _)| live_at(index))
                    .min();
                let root_grants: Vec<crate::capstd_mod::caps::RootGrant> = handle
                    .manifest
                    .fs_root_rights
                    .iter()
                    .enumerate()
                    .filter(|(_, (root, _))| {
                        let root = root.trim();
                        !(root.is_empty() || root == ".")
                    })
                    .map(
                        |(index, (root, rights))| crate::capstd_mod::caps::RootGrant {
                            root: root.trim().to_string(),
                            rights: *rights,
                            live_quota: live_at(index),
                        },
                    )
                    .collect();
                // U20: the network grant becomes a policy, not an ambient
                // socket. An empty `[grants] net` issues no policy at all; a
                // listed endpoint without ranges still refuses every dial, and
                // an unreadable or malformed trust anchor is a failed load.
                let net_policy = if handle.manifest.net_grants.is_empty() {
                    None
                } else {
                    let built = (|| -> Result<crate::netstd_mod::NetPolicy, String> {
                        let ca = match &handle.manifest.net_ca {
                            Some(name) => {
                                let path = module_dir.join(name);
                                let bytes = std::fs::read(&path).map_err(|e| {
                                    format!(
                                        "cannot read network trust anchor {}: {e}",
                                        path.display()
                                    )
                                })?;
                                crate::netstd_mod::certs_from_pem(&bytes)?
                            }
                            None => Vec::new(),
                        };
                        let client = match (&handle.manifest.net_cert, &handle.manifest.net_key) {
                            (Some(cert_name), Some(key_name)) => {
                                let cert_path = module_dir.join(cert_name);
                                let cert_bytes = std::fs::read(&cert_path).map_err(|e| {
                                    format!(
                                        "cannot read network client certificate {}: {e}",
                                        cert_path.display()
                                    )
                                })?;
                                let key_path = module_dir.join(key_name);
                                let key_bytes = std::fs::read(&key_path).map_err(|e| {
                                    format!(
                                        "cannot read network client key {}: {e}",
                                        key_path.display()
                                    )
                                })?;
                                Some(crate::netstd_mod::ClientIdentity::from_bytes(
                                    &cert_bytes,
                                    &key_bytes,
                                )?)
                            }
                            (None, None) => None,
                            _ => {
                                return Err("network client certificate and key must be named \
                                            together (net_cert/net_key)"
                                    .to_string())
                            }
                        };
                        crate::netstd_mod::NetPolicy::with_client_identity(
                            &handle.manifest.net_grants,
                            &handle.manifest.net_ranges,
                            ca,
                            std::time::Duration::from_millis(
                                handle.manifest.net_timeout_ms.unwrap_or(5000),
                            ),
                            client,
                        )
                    })();
                    match built {
                        Ok(policy) => Some(policy),
                        Err(error) => {
                            crate::auth::restore_manifest_engine(previous_grants);
                            auth::revoke_instance(instance);
                            return Err(format!(
                                "UK-4001: cannot construct network policy: {error}"
                            ));
                        }
                    }
                };
                match crate::capstd_mod::caps::InstanceCaps::new_with_live_quotas(
                    handle.manifest.name.clone(),
                    &state_dir,
                    peers,
                    state_rights,
                    state_live_quota,
                    root_grants,
                    handle.manifest.max_write_bytes,
                ) {
                    Ok(caps) => {
                        let caps = match net_policy {
                            Some(policy) => caps.with_net_policy(policy),
                            None => caps,
                        };
                        crate::capstd_mod::caps::install(instance, caps)
                    }
                    Err(error) => {
                        crate::auth::restore_manifest_engine(previous_grants);
                        auth::revoke_instance(instance);
                        return Err(format!("UK-4001: cannot construct capabilities: {error}"));
                    }
                }
                self.modules.insert(name.clone(), handle);
                Ok(self.modules.get(&name).unwrap())
            }
            Err(error) => {
                // A failed load must leave the previous authority exactly as it
                // was: the grants this manifest added are rolled back and its
                // identity never becomes live.
                auth::restore_manifest_engine(previous_grants);
                auth::revoke_instance(instance);
                crate::capstd_mod::caps::uninstall(instance);
                Err(error)
            }
        }
    }

    pub fn call(
        &mut self,
        module_name: &str,
        entrypoint: &str,
        args: &[i64],
    ) -> Result<i64, String> {
        // D08: authority is checked at the host boundary before every call. The
        // compiled code cannot re-check itself, so this is where a revocation or
        // a hot-swap is enforced for a module that is already in memory.
        let context = {
            let handle = self
                .modules
                .get(module_name)
                .ok_or_else(|| format!("module '{module_name}' not loaded"))?;
            if let Some(refusal) = auth::context_refusal(&handle.context) {
                return Err(refusal);
            }
            handle.context.clone()
        };
        // Entered for the call so any gated helper invoked from compiled code (and
        // any nested host call) sees this module's identity, not a neighbour's.
        let _scope = auth::enter_caller(&context);

        // Resolve the runtime backend once; the ECMAScript path routes i64 args to the
        // sidecar's JSON RPC, otherwise we invoke the JIT function pointer directly.
        let is_ecma = {
            let handle = self
                .modules
                .get(module_name)
                .ok_or_else(|| format!("module '{module_name}' not loaded"))?;
            handle.is_ecmascript()
        };

        if is_ecma {
            #[cfg(feature = "ecmascript")]
            {
                // For the ECMAScript backend, `call` uses the JSON RPC path (args are JSON).
                // Convert the i64 slice to a JSON array for compatibility with the C ABI.
                let args_json = format!(
                    "[{}]",
                    args.iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                );
                let result = self.call_json(module_name, entrypoint, &args_json)?;
                // The kernel RPC returns a JSON body; extract the numeric `result` field.
                let v: serde_json::Value = serde_json::from_str(&result)
                    .map_err(|e| format!("bad kernel response: {e}"))?;
                if let Some(handle) = self.modules.get_mut(module_name) {
                    handle.call_count += 1;
                }
                return v
                    .get("result")
                    .and_then(|r| r.as_i64())
                    .ok_or_else(|| format!("kernel response has no numeric result: {result}"));
            }
            #[cfg(not(feature = "ecmascript"))]
            {
                return Err(
                    "module is ECMAScript but the 'ecmascript' feature is disabled".to_string(),
                );
            }
        }

        let (ptr, fuel, arena_base, isolate) = {
            let handle = self
                .modules
                .get(module_name)
                .ok_or_else(|| format!("module '{module_name}' not loaded"))?;
            let ptr = handle.runtime.function_ptr(entrypoint).ok_or_else(|| {
                format!("entrypoint '{entrypoint}' not found in module '{module_name}'")
            })?;
            (
                ptr,
                fuel_budget_for(&handle.manifest),
                handle.runtime.arena_base(),
                handle.manifest.isolate_process,
            )
        };
        // L2: the shared call budget is thread-local and was armed by the
        // compile, so without this every entry after the first would inherit
        // whatever the previous entry left behind (and eventually abort on a
        // budget it never spent). Re-arm it per invocation: one entry gets one
        // budget, and repeated entries do not multiply.
        crate::cps::set_global_fuel(Some(fuel));
        // L5/L6: this module's arena base is installed in x21 by the entry
        // trampoline and made the active allocation arena, so the checked
        // lowering and `au_alloc` both use *this* module's region. Without the
        // opt-in this is a plain call.
        // L7: with `[limits] isolate = "process"` the entry runs in a fresh
        // address space whose only reachable module mapping is this module's
        // shared arena; the result and the bump pointer come back over a pipe.
        let result = match (arena_base, isolate) {
            (Some(base), true) => {
                let (base, len, used) = crate::cps::arena_state(base)
                    .ok_or_else(|| format!("module '{module_name}' has no installed arena"))?;
                // L7: the entry runs in an exec'd worker, which compiles this
                // module's CPS for itself and maps the arena memfd at the
                // parent's address — no address space of the host's is
                // inherited at all, only the arena's pages.
                let cps = self
                    .modules
                    .get(module_name)
                    .and_then(|handle| handle.runtime.cps_data())
                    .ok_or_else(|| {
                        format!("module '{module_name}' has no CPS image to hand its worker")
                    })?;
                let (result, _) = crate::isolation::call_exec(
                    crate::isolation::WorkerImage {
                        cps,
                        entry: entrypoint,
                    },
                    base,
                    len,
                    used,
                    args,
                    fuel.max(0) as usize,
                    crate::isolation::DEFAULT_ISOLATION_BUDGET,
                )?;
                result
            }
            (Some(base), false) => unsafe { crate::enter_jit_in(base, ptr, args) },
            (None, _) => unsafe { crate::enter_jit(ptr, args) },
        };
        if let Some(handle) = self.modules.get_mut(module_name) {
            handle.call_count += 1;
        }
        Ok(result)
    }

    /// A call arriving across the distributed boundary.
    ///
    /// `peer` is the identity the transport authenticated for this connection —
    /// it is an argument of this method, never a field of the request, so a
    /// caller cannot name itself. `auth::check_remote_use` then requires the
    /// loaded instance to be bound to that same node (`[module] node`), to be
    /// live at this receiver, and to be granted the entrypoint here, before the
    /// call is dispatched. A local module (no node) is refused: it has no remote
    /// authority to lend.
    pub fn call_from_peer(
        &mut self,
        peer: &str,
        module_name: &str,
        entrypoint: &str,
        args: &[i64],
    ) -> Result<i64, String> {
        let context = self
            .modules
            .get(module_name)
            .ok_or_else(|| format!("module '{module_name}' not loaded"))?
            .context
            .clone();
        auth::check_remote_use(peer, &context, "Call", entrypoint)?;
        self.call(module_name, entrypoint, args)
    }

    /// ECMAScript-backend call path: RPC the workerd sidecar's entrypoint with a JSON payload.
    /// Returns the raw JSON response body from the worker.
    #[cfg(feature = "ecmascript")]
    pub fn call_json(
        &mut self,
        module_name: &str,
        entrypoint: &str,
        args_json: &str,
    ) -> Result<String, String> {
        let sidecar = {
            let handle = self
                .modules
                .get(module_name)
                .ok_or_else(|| format!("module '{module_name}' not loaded"))?;
            handle
                .ecma()
                .ok_or_else(|| format!("module '{module_name}' is not an ECMAScript module"))?
        };
        let result = sidecar.call(entrypoint, args_json)?;
        if let Some(handle) = self.modules.get_mut(module_name) {
            handle.call_count += 1;
        }
        Ok(result)
    }

    pub fn swap(&mut self, module_name: &str, new_module_dir: &Path) -> Result<(), String> {
        let old_handle = self
            .modules
            .get(module_name)
            .ok_or_else(|| format!("module '{module_name}' not loaded"))?;
        let old_name = old_handle.manifest.name.clone();

        let manifest_path = new_module_dir.join("module.toml");
        let cps_path = new_module_dir.join("module.cps");

        let toml_str = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
        let new_manifest = ModuleManifest::from_toml_str(&toml_str)?;
        new_manifest
            .verification
            .check_evidence(new_module_dir, new_manifest.strict)?;

        if new_manifest.name != old_name {
            return Err(format!(
                "swap rejected: module name mismatch ('{}' vs '{}')",
                old_name, new_manifest.name
            ));
        }

        let old_grants: std::collections::HashSet<&String> =
            old_handle.manifest.grants.iter().collect();
        for g in &new_manifest.grants {
            if !old_grants.contains(g) {
                return Err(format!(
                    "UK-4001 swap rejected: new module escalates grant '{g}'"
                ));
            }
        }

        // A grant is a path *and* the rights it carries; both must not grow.
        fs_grants_do_not_escalate(&old_handle.manifest, &new_manifest)?;

        // S4: the `effects` grant namespace must not escalate on swap either.
        let old_effects: std::collections::HashSet<&String> =
            old_handle.manifest.effects.iter().collect();
        for g in &new_manifest.effects {
            if !old_effects.contains(g) {
                return Err(format!(
                    "UK-4001 swap rejected: new module escalates effect grant '{g}'"
                ));
            }
        }

        // U20: the network grant is the endpoint list, the address ranges, the
        // trust anchor and the deadline. A swap may narrow any of them, never
        // widen: a new endpoint or range is a new authority, a dropped or
        // lengthened deadline is a looser one, and a different anchor is a
        // different set of peers trusted under the same name.
        net_grants_do_not_escalate(&old_handle.manifest, &new_manifest)?;

        // L2: fuel is a DoS bound, so a swap may narrow it but never widen
        // it or drop it back to the (finite) host default.
        match (old_handle.manifest.fuel, new_manifest.fuel) {
            (Some(old), None) => {
                return Err(format!(
                    "UK-4001 swap rejected: new module drops the {old}-iteration fuel budget"
                ))
            }
            (Some(old), Some(new)) if new > old => {
                return Err(format!(
                    "UK-4001 swap rejected: new module widens the fuel budget from {old} to \
                     {new} iterations"
                ))
            }
            _ => {}
        }

        // D08: a hot-swap may not relax the authority profile either. The new
        // binary keeps the identity it was loaded under, so a manifest that asks
        // for a different profile is a re-load, not a swap.
        if new_manifest.strict != old_handle.manifest.strict {
            return Err(
                "UK-4001 swap rejected: the replacement changes the module's authority profile \
                 (unload and load it again instead)"
                    .to_string(),
            );
        }
        // The served node is part of the identity too: a swap that points the
        // same instance at a different peer would let a remote caller change
        // which node it is talking to.
        if new_manifest.node != old_handle.manifest.node {
            return Err(
                "UK-4001 swap rejected: the replacement changes the module's served node \
                 (unload and load it again instead)"
                    .to_string(),
            );
        }
        // D18: evidence requirements are part of the module's posture, not a
        // property a hot-swap may silently widen.
        if new_manifest.verification != old_handle.manifest.verification {
            return Err(
                "UK-4001 swap rejected: the replacement changes the verification profile \
                 (unload and load it again instead)"
                    .to_string(),
            );
        }

        // L9: the IPC tier is posture like fuel and the authority profile — a
        // replacement may narrow it (ring → port) but not widen it (port →
        // ring), because widening needs the host's grant, not just a manifest.
        self.check_ipc_tier(&new_manifest)?;
        self.check_gpu_grant(&new_manifest)?;
        if new_manifest.gpu_batch && !old_handle.manifest.gpu_batch {
            return Err(
                "UK-4001 swap rejected: the replacement widens GPU access from none to a \
                 batch tier (unload and load it again instead)"
                    .to_string(),
            );
        }
        if new_manifest.ipc_ring && !old_handle.manifest.ipc_ring {
            return Err(
                "UK-4001 swap rejected: the replacement widens the IPC tier from a port to a \
                 ring (unload and load it again instead)"
                    .to_string(),
            );
        }

        let new_cps_data = std::fs::read(&cps_path)
            .map_err(|e| format!("cannot read {}: {e}", cps_path.display()))?;

        let mut engine = ManifestAuthEngine::from_toml_str(&toml_str)
            .map_err(|e| format!("manifest auth error: {e}"))?;
        // PLAN_lfi.md L6: the replacement's own allowlist narrows its grants,
        // and a file that omits a grant refuses the swap rather than letting
        // the replacement run under authority the host's file did not allow.
        restrict_kernel_grants(
            &mut engine,
            new_module_dir,
            new_manifest.allowlist.as_deref(),
        )?;
        // D08: the replacement compiles under the module's *current* identity
        // (same name, same profile), so the gate sees this module's grants. On a
        // failed swap the grants are rolled back and the old handle — and its
        // live identity — stay in place.
        let current_context = old_handle.context.clone();
        // U09: compile under the replacement's snapshot, so a narrowing swap
        // cannot have a call admitted by the old grants, and a widening swap
        // does not hand the old code the new authority.
        let compile_context = auth::replace_policy(&current_context, engine.clone());
        let policy = engine.clone();
        // EX7d: the swapped module's exports go through the same callback
        // allowlist admission as a cold load.
        let callback_policy = engine.clone();
        let previous_grants = auth::install_module_grants(engine);
        let built = {
            let _scope = auth::enter_caller(&compile_context);
            if new_manifest.archetype == "ecmascript" {
                #[cfg(feature = "ecmascript")]
                {
                    crate::ecma::WorkerdPaths::from_env().and_then(|paths| {
                        let staging = new_module_dir.join(".unfer-ecma");
                        crate::ecma::EcmaSidecar::spawn(
                            new_module_dir,
                            &staging,
                            &new_manifest,
                            &paths,
                        )
                        .map(|sidecar| ModuleHandle {
                            manifest: new_manifest,
                            runtime: IrRuntime::Ecma(sidecar),
                            call_count: 0,
                            context: current_context.clone(),
                        })
                    })
                }
                #[cfg(not(feature = "ecmascript"))]
                {
                    Err(
                        "archetype 'ecmascript' requires the 'ecmascript' feature (workerd \
                         sidecar)"
                            .to_string(),
                    )
                }
            } else {
                compile_cps_binary(
                    &new_cps_data,
                    fuel_budget_for(&new_manifest),
                    new_manifest.sandbox,
                    arena_bytes_for(&new_manifest),
                    new_manifest.isolate_process,
                    None,
                )
                .and_then(|(functions, arena_base)| {
                    callback_policy.check_exported_callbacks(
                        &new_manifest.name,
                        functions.keys().map(|s| s.as_str()),
                    )?;
                    Ok(ModuleHandle {
                        manifest: new_manifest,
                        runtime: IrRuntime::Jit {
                            functions,
                            cps_data: new_cps_data,
                            arena_base,
                        },
                        call_count: 0,
                        context: current_context.clone(),
                    })
                })
            }
        };

        let mut handle = match built {
            Ok(handle) => handle,
            Err(error) => {
                auth::restore_manifest_engine(previous_grants);
                return Err(error);
            }
        };
        // The swap really happened: the old identity stops being live, so a
        // request that was already past its check under the previous code cannot
        // present that authority again.
        handle.context = auth::rebind_instance_with_policy(
            &current_context,
            handle.manifest.name.clone(),
            Some(policy),
        );
        self.modules.insert(module_name.to_string(), handle);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&ModuleHandle> {
        self.modules.get(name)
    }

    pub fn loaded_modules(&self) -> Vec<&str> {
        self.modules.keys().map(|s| s.as_str()).collect()
    }

    // ── S5: per-instance isolation + blueprints ────────────────────────────

    /// Spawn a fresh, isolated instance of an ECMAScript module: its own workerd sidecar with a
    /// private staging dir + unix sockets, plus a new entry in the instance registry. Returns
    /// the instance key `"{name}@{instance_id}"`.
    #[cfg(feature = "ecmascript")]
    pub fn instantiate(
        &mut self,
        module_dir: &std::path::Path,
        instance_id: &str,
    ) -> Result<String, String> {
        let manifest_path = module_dir.join("module.toml");
        let toml_str = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("cannot read {}: {e}", manifest_path.display()))?;
        let manifest = ModuleManifest::from_toml_str(&toml_str)?;
        if manifest.archetype != "ecmascript" {
            return Err(format!(
                "instance isolation requires the 'ecmascript' archetype, got '{}'",
                manifest.archetype
            ));
        }

        let key = Self::instance_key(&manifest.name, instance_id);
        let staging = module_dir.join(format!(".unfer-ecma-{instance_id}"));
        let paths = crate::ecma::WorkerdPaths::from_env()?;
        let sidecar = crate::ecma::EcmaSidecar::spawn(module_dir, &staging, &manifest, &paths)?;

        self.instances.insert(
            key.clone(),
            ModuleInstance {
                key: key.clone(),
                manifest,
                sidecar,
                dir: module_dir.to_path_buf(),
                session: None,
                call_count: 0,
            },
        );
        Ok(key)
    }

    /// Call an instance's entrypoint over its own sidecar's JSON RPC (raw JSON response body).
    #[cfg(feature = "ecmascript")]
    pub fn call_json_instance(
        &mut self,
        key: &str,
        entrypoint: &str,
        args_json: &str,
    ) -> Result<String, String> {
        let instance = self
            .instances
            .get_mut(key)
            .ok_or_else(|| format!("instance '{key}' not found"))?;
        let result = instance.sidecar.call(entrypoint, args_json)?;
        instance.call_count += 1;
        Ok(result)
    }

    /// The kernel `Session` handle bound to an instance (from `instantiate_from_blueprint` or
    /// `restore_instance`). `None` for instances created by `instantiate` (worker-side models).
    #[cfg(feature = "ecmascript")]
    pub fn session_handle(&self, key: &str) -> Option<i64> {
        self.instances.get(key).and_then(|i| i.session)
    }

    /// Snapshot a kernel `Session` handle to its `SessionBlob` JSON string (F3 durable
    /// suspension). The handle may be host-held (an instance session) or worker-created.
    #[cfg(feature = "ecmascript")]
    pub fn snapshot_session(&self, handle: i64) -> Result<String, String> {
        let needed = unfer_ffi::uk_snapshot(handle, std::ptr::null_mut(), 0);
        if needed < 0 {
            return Err(read_kernel_error(needed));
        }
        let mut buf = vec![0u8; needed as usize];
        let n = unfer_ffi::uk_snapshot(handle, buf.as_mut_ptr(), needed);
        if n < 0 {
            return Err(read_kernel_error(n));
        }
        String::from_utf8(buf).map_err(|e| format!("snapshot is not UTF-8: {e}"))
    }

    /// Bind an existing session snapshot (a `SessionBlob` JSON string from [`Self::snapshot_session`])
    /// to an instance, so it can resume a suspended computation. Returns the kernel handle.
    #[cfg(feature = "ecmascript")]
    pub fn restore_instance(&mut self, key: &str, session_json: &str) -> Result<i64, String> {
        let handle = unfer_ffi::uk_restore(session_json.as_ptr(), session_json.len() as i64);
        if handle < 0 {
            return Err(read_kernel_error(handle));
        }
        let instance = self
            .instances
            .get_mut(key)
            .ok_or_else(|| format!("instance '{key}' not found"))?;
        instance.session = Some(handle);
        Ok(handle)
    }

    /// Instantiate a module from a `.cell` blueprint archive (S5/F4, `initialize_from_blueprint`).
    /// Materializes the archived files into `parent_dir/{name}-{instance_id}`, spawns a fresh
    /// per-instance sidecar, and — if the archive carries a session snapshot — restores it as the
    /// instance's session. Returns `(instance_key, session_handle)`.
    #[cfg(feature = "ecmascript")]
    pub fn instantiate_from_blueprint(
        &mut self,
        cell: &[u8],
        parent_dir: &std::path::Path,
        instance_id: &str,
    ) -> Result<(String, Option<i64>), String> {
        let parsed = unfer_protocol::Cell::parse(cell)
            .map_err(|e| format!("UK-4100: bad blueprint archive: {e}"))?;

        // Materialize the archived module files into a per-instance directory.
        let name = parsed.metadata().name.clone();
        let dir = parent_dir.join(format!("{name}-{instance_id}"));
        std::fs::create_dir_all(&dir).map_err(|e| format!("materialize dir: {e}"))?;
        for (rel, bytes) in parsed.files() {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel.split('/').any(|c| c == "..") {
                return Err(format!(
                    "UK-4001 blueprint rejected: path traversal in archive entry '{rel}'"
                ));
            }
            let dest = dir.join(&rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("materialize {rel}: {e}"))?;
            }
            std::fs::write(&dest, bytes).map_err(|e| format!("materialize {rel}: {e}"))?;
        }
        if !dir.join("module.toml").exists() {
            return Err("UK-4100 blueprint rejected: no module.toml in archive".to_string());
        }

        let toml_str = std::fs::read_to_string(dir.join("module.toml"))
            .map_err(|e| format!("cannot read materialized module.toml: {e}"))?;
        let manifest = ModuleManifest::from_toml_str(&toml_str)?;
        if manifest.archetype != "ecmascript" {
            return Err(format!(
                "instance isolation requires the 'ecmascript' archetype, got '{}'",
                manifest.archetype
            ));
        }

        let key = Self::instance_key(&name, instance_id);
        let staging = dir.join(".unfer-ecma");
        let paths = crate::ecma::WorkerdPaths::from_env()?;
        let sidecar = crate::ecma::EcmaSidecar::spawn(&dir, &staging, &manifest, &paths)?;

        let session = match parsed.session() {
            Some(session_bytes) => {
                let handle =
                    unfer_ffi::uk_restore(session_bytes.as_ptr(), session_bytes.len() as i64);
                if handle < 0 {
                    return Err(read_kernel_error(handle));
                }
                Some(handle)
            }
            None => None,
        };

        self.instances.insert(
            key.clone(),
            ModuleInstance {
                key: key.clone(),
                manifest,
                sidecar,
                dir,
                session,
                call_count: 0,
            },
        );
        Ok((key, session))
    }

    /// Access an instance (for tests: inspect staging dir / sidecar PID / session).
    #[cfg(feature = "ecmascript")]
    pub fn instance(&self, key: &str) -> Option<&ModuleInstance> {
        self.instances.get(key)
    }

    /// Drop an instance, killing its sidecar and releasing its kernel session.
    #[cfg(feature = "ecmascript")]
    pub fn drop_instance(&mut self, key: &str) -> Result<(), String> {
        let instance = self
            .instances
            .remove(key)
            .ok_or_else(|| format!("instance '{key}' not found"))?;
        if let Some(h) = instance.session {
            let ret = unfer_ffi::uk_model_free(h);
            if ret < 0 {
                return Err(read_kernel_error(ret));
            }
        }
        Ok(())
    }
}

#[cfg(feature = "ecmascript")]
fn read_kernel_error(ret: i64) -> String {
    let code = (-ret) as u32;
    let needed = unfer_ffi::uk_last_error(std::ptr::null_mut(), 0);
    if needed > 0 {
        let mut buf = vec![0u8; needed as usize];
        unfer_ffi::uk_last_error(buf.as_mut_ptr(), needed);
        if let Ok(s) = String::from_utf8(buf) {
            return format!("UK-{code}: {s}");
        }
    }
    format!("UK-{code}")
}

/// The budget a hosted module compiles with. A manifest that names `fuel`
/// gets exactly that; one that says nothing is still untrusted, so it gets
/// [crate::cps::DEFAULT_FUEL_BUDGET] rather than the compiler's unmetered
/// default.
fn fuel_budget_for(manifest: &ModuleManifest) -> i64 {
    match manifest.fuel {
        Some(n) => i64::try_from(n).unwrap_or(i64::MAX),
        None => crate::cps::DEFAULT_FUEL_BUDGET,
    }
}

fn arena_bytes_for(manifest: &ModuleManifest) -> usize {
    manifest
        .arena_bytes
        .and_then(|a| usize::try_from(a).ok())
        .unwrap_or(crate::cps::DEFAULT_ARENA_BYTES)
}

/// PLAN_lfi.md L6: `[limits] allowlist` is a path to the host's kernel-symbol
/// allowlist. A non-string value is refused rather than read as absent, and an
/// empty string names no file.
fn parse_allowlist(value: Option<&toml::Value>) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(toml::Value::String(s)) if s.trim().is_empty() => {
            Err("[limits] allowlist must name a file (an empty string names none)".to_string())
        }
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err("[limits] allowlist must be a path string".to_string()),
    }
}

/// The allowlist a manifest declares, read from the raw TOML. `modhost
/// authorize` decides one symbol from a manifest *path* rather than a loaded
/// module, and has to apply the same file the loader would.
pub fn allowlist_from_toml_str(s: &str) -> Result<Option<String>, String> {
    let v: toml::Value = toml::from_str(s).map_err(|e| format!("TOML parse error: {e}"))?;
    parse_allowlist(v.get("limits").and_then(|l| l.get("allowlist")))
}

/// Read a `[limits] allowlist` file: one kernel symbol per line, `#` starts a
/// comment, blank lines are ignored. A missing or empty file is an error — the
/// first cannot be told from a typo, and the second would silently forbid
/// every grant the manifest made.
fn read_allowlist(path: &Path) -> Result<BTreeSet<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        format!(
            "LFI-6002: cannot read [limits] allowlist {}: {e}",
            path.display()
        )
    })?;
    let mut symbols = BTreeSet::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        symbols.extend(line.split_whitespace().map(String::from));
    }
    if symbols.is_empty() {
        return Err(format!(
            "LFI-6002: [limits] allowlist {} names no symbol; an empty file is refused rather \
             than read as allow-nothing (or as no policy)",
            path.display()
        ));
    }
    Ok(symbols)
}

/// PLAN_lfi.md L6: narrow `engine`'s kernel grants to a `[limits] allowlist`,
/// resolved relative to `module_dir`. A grant the file does not name refuses
/// the load: dropping it silently would make a typo in the file
/// indistinguishable from a symbol the host meant to deny.
pub fn restrict_kernel_grants(
    engine: &mut ManifestAuthEngine,
    module_dir: &Path,
    allowlist: Option<&str>,
) -> Result<(), String> {
    let Some(rel) = allowlist else {
        return Ok(());
    };
    let path = module_dir.join(rel);
    let allowed = read_allowlist(&path)?;
    let dropped = engine.retain_kernel_grants(&allowed);
    if !dropped.is_empty() {
        return Err(format!(
            "LFI-6002: [limits] allowlist {} does not name {} granted kernel symbol(s) ({}); a \
             grant the host's allowlist omits is refused, not silently dropped",
            path.display(),
            dropped.len(),
            dropped.join(", ")
        ));
    }
    Ok(())
}

/// `(name -> entry pointer, arena base)`: the base is `None` only when the
/// caller asked for an unchecked compile, which the manifest parser no longer
/// allows for a hosted module.
/// L7's exec'd-worker entry point: compile `cps` in *this* process against the
/// arena already mapped at `arena_base`, run `entry`, and report the bump
/// pointer the run reached.
///
/// The worker is a fresh image, so it installs nothing of the host's: the
/// arena arrives as a sealed memfd (mapped by the caller), the module's code is
/// re-emitted from its CPS bytes, and the result goes back over a pipe. The
/// only state carried across the boundary is what this returns.
///
/// The fuel budget is mandatory here, not a caller option: `fuel <= 0` is the
/// compiler's "emit no metering" default, and a worker that accepted it would
/// run whatever module it was handed unbounded. The host already passes a
/// positive budget (`fuel_budget_for`), so this refusal is for the boundary
/// itself — a `--fuel 0` on the worker's command line, or a future caller —
/// not a narrowing of what a module can ask for.
pub fn run_guest_in_arena(
    cps: &[u8],
    entry: &str,
    arena_base: u64,
    args: &[i64],
    fuel: i64,
) -> Result<(i64, usize), String> {
    if fuel <= 0 {
        return Err(format!(
            "LFI-7006: the isolated worker refuses an unmetered module (the fuel budget \
             must be a positive iteration count, got {fuel})"
        ));
    }
    let (functions, base) = compile_cps_binary(cps, fuel, true, 0, false, Some(arena_base))?;
    let base = base.ok_or_else(|| "LFI-7004: the worker's arena was not installed".to_string())?;
    let ptr = functions.get(entry).copied().ok_or_else(|| {
        format!("LFI-7004: entrypoint '{entry}' not found in the worker's compile")
    })?;
    crate::cps::set_global_fuel(Some(fuel));
    let result = unsafe { crate::enter_jit_in(base, ptr, args) };
    let used = crate::cps::arena_state(base)
        .map(|(_, _, used)| used)
        .unwrap_or(0);
    Ok((result, used))
}

fn compile_cps_binary(
    data: &[u8],
    fuel: i64,
    require_sandbox: bool,
    arena_bytes: usize,
    arena_shared: bool,
    pre_installed: Option<u64>,
) -> Result<(HashMap<String, usize>, Option<u64>), String> {
    use cranelift_jit::{JITBuilder, JITModule};

    // L6: the checked lowering reads the region at emission time, so the arena
    // has to exist before the CLIF is built. Installing it is also what makes
    // `au_alloc` hand out addresses inside the region the clamp bounds.
    // L6: each compile reserves its own region; the returned base travels with
    // the module so entry can install exactly this one.
    // L7: a module whose entries run in their own address space needs its
    // arena shared across the fork; every other module keeps a private one.
    // L7's exec'd worker maps the parent's sealed arena *before* it compiles:
    // the clamp's base is baked into the CLIF, so the mapping has to exist (at
    // the parent's address) before emission. `pre_installed` is that handoff;
    // a hosted compile installs its own region as before.
    let arena_base = match pre_installed {
        Some(base) => Some(base),
        None if require_sandbox => Some(if arena_shared {
            crate::cps::install_shared_arena(arena_bytes)?
        } else {
            crate::cps::install_arena(arena_bytes)?
        }),
        None => None,
    };

    let mut target_builder =
        cranelift_native::builder().map_err(|e| format!("native builder: {e}"))?;
    crate::apply_isa_hardening(&mut target_builder, cfg!(target_arch = "aarch64"))?;
    let isa = target_builder
        .finish(crate::hardened_flags()?)
        .map_err(|e| format!("ISA finish: {e}"))?;
    let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
    crate::use_arena_memory(&mut builder)?;

    extern "C" {
        fn au_print_int(i: i64);
        fn au_printf(fmt: *const u8, value: i64) -> i64;
        fn au_print_bool(value: i64);
        fn au_print_span(span: *const u8, kind: i64);
        fn au_exit(code: i64);
        fn au_alloc(size: i64) -> *mut u8;
        fn au_calloc(elem_size: i64, count: i64) -> *mut u8;
        fn au_free(ptr: *mut u8);
        fn au_make_span(data: i64, size: i64) -> *mut u8;
        fn au_fuel_step();
        fn au_fuel_charge(steps: i64);
        fn au_fuel_exhausted();
    }
    builder.symbol("au_print_int", au_print_int as *const u8);
    builder.symbol("au_printf", au_printf as *const u8);
    builder.symbol("au_print_bool", au_print_bool as *const u8);
    builder.symbol("au_print_span", au_print_span as *const u8);
    // L2: the hosted path always compiles metered, so the shared step
    // `au_fuel_step` (spent by both calls and loop turns) must resolve here;
    // without it a hosted module failed to finalize with `can't resolve symbol
    // au_fuel_step`. `au_fuel_exhausted` stays registered because older
    // modules were compiled against it, but no lowering emits it any more.
    builder.symbol("au_fuel_step", au_fuel_step as *const u8);
    // L2: the host-work charge a metered kernel call spends before it runs.
    builder.symbol("au_fuel_charge", au_fuel_charge as *const u8);
    builder.symbol("au_fuel_exhausted", au_fuel_exhausted as *const u8);
    builder.symbol("au_exit", au_exit as *const u8);
    builder.symbol("au_alloc", au_alloc as *const u8);
    builder.symbol("au_calloc", au_calloc as *const u8);
    builder.symbol("au_free", au_free as *const u8);
    builder.symbol("au_make_span", au_make_span as *const u8);
    // L10: the page `hand_ring_page` hands this module, and the one-byte store
    // the ring's frame writer needs (the word store is opcode 0x30).
    builder.symbol("au_ring_page", crate::au_ring_page as *const u8);
    builder.symbol("au_store8", crate::au_store8 as *const u8);
    // The remainder `rem`'s `($1 % $2)` embed lowers to, and the unsigned
    // division/remainder the `Nat*`/`Index` instances need: the ISA has a signed
    // `div` and no `rem` opcode, so these carry the other half.
    builder.symbol("au_rem", crate::au_rem as *const u8);
    builder.symbol("au_udiv", crate::au_udiv as *const u8);
    builder.symbol("au_urem", crate::au_urem as *const u8);
    builder.symbol("__union_new", au_exit as *const u8);
    builder.symbol("__record_new", au_exit as *const u8);
    builder.symbol("__slot_get", au_exit as *const u8);
    crate::register_float_symbols(&mut builder);
    // CPS-lowered Int64 `+ - * /` call the Austral.Pervasive::trapping*
    // helpers by name; without them a module using arithmetic cannot
    // finalize (the compiler's own JIT path already registers them).
    crate::register_trapping_symbols(&mut builder);

    // L12 stage B: a hosted module's batch submission. Registration is not
    // permission — the tier was granted at load (`LFI-7155`) and the sink was
    // installed by the host — but without the symbol the module cannot
    // finalize at all, so this builder needs it as much as the compiler's.
    #[cfg(feature = "gpu-batch")]
    builder.symbol(
        "au_gpu_submit",
        crate::gpu_batch::au_gpu_submit as *const u8,
    );

    #[cfg(feature = "unfer-kernel")]
    {
        for sym in crate::UNFER_SYMBOLS {
            builder.symbol(sym.name, sym.addr);
        }
    }
    #[cfg(feature = "zenodo-store")]
    {
        for sym in crate::ZENODO_SYMBOLS {
            builder.symbol(sym.name, sym.addr);
        }
    }
    // `rs_*` was reachable only from the compiler's own builder, so a hosted
    // module calling an `rs_*` symbol failed to resolve (`can't resolve symbol`)
    // even when the manifest granted it. The D09 capability verbs are `rs_*`, so
    // this is where the host has to know them; registration is not permission —
    // the manifest gate still decides by name.
    #[cfg(feature = "tier1-rs")]
    {
        for sym in crate::RS_FFI_SYMBOLS {
            builder.symbol(sym.name, sym.addr);
        }
    }

    let mut jit = JITModule::new(builder);
    // The manifest decides: `[limits] sandbox = true` compiles checked, so raw
    // Deref/Store fail with LFI-3002 rather than running unguarded. It is a
    // request the manifest can make, not one it can drop — absent means the
    // unchecked lowering only until the L6 arena makes checked the default.
    //
    // L3/L6: the region handed to the lowering is *this* module's arena, not
    // whatever was installed last, so two hosted compiles cannot bake each
    // other's base (see `cps::REGION_OVERRIDE`).
    let region = arena_base
        .and_then(crate::cps::arena_state)
        .map(|(base, len, _)| (base, len as u64));
    let module: CpsModule = crate::cps::compile_cps_to_clif_checked_in_region(
        &mut jit,
        data,
        fuel,
        require_sandbox,
        region,
    )?;
    jit.finalize_definitions()
        .map_err(|e| format!("finalize: {e}"))?;

    let mut functions = HashMap::new();
    for (name, fid) in &module.name_map {
        let ptr = jit.get_finalized_function(*fid) as usize;
        functions.insert(name.clone(), ptr);
    }

    // Leak the JIT module so function pointers remain valid.
    std::mem::forget(jit);

    Ok((functions, arena_base))
}

/// The plain dispatch, with no register setup. Callers go through
/// [`crate::enter_jit`], which is this plus the L5 x21 installation.
pub(crate) unsafe fn raw_call_jit_function(ptr: usize, args: &[i64]) -> i64 {
    match args.len() {
        0 => {
            let f: unsafe extern "C" fn() -> i64 = std::mem::transmute(ptr);
            f()
        }
        1 => {
            let f: unsafe extern "C" fn(i64) -> i64 = std::mem::transmute(ptr);
            f(args[0])
        }
        2 => {
            let f: unsafe extern "C" fn(i64, i64) -> i64 = std::mem::transmute(ptr);
            f(args[0], args[1])
        }
        _ => {
            let f: unsafe extern "C" fn(i64, i64, i64, i64) -> i64 = std::mem::transmute(ptr);
            let mut a = [0i64; 4];
            for (i, v) in args.iter().take(4).enumerate() {
                a[i] = *v;
            }
            f(a[0], a[1], a[2], a[3])
        }
    }
}

/// U19: a replacement may narrow the filesystem grants and the write quota, never
/// widen them. A path that was not granted before is a new grant; a right the old
/// grant did not carry is an escalation. `None` quota means unlimited, so moving
/// from a quota to `None` widens it.
fn net_grants_do_not_escalate(old: &ModuleManifest, new: &ModuleManifest) -> Result<(), String> {
    let old_endpoints: std::collections::HashSet<&String> = old.net_grants.iter().collect();
    for endpoint in &new.net_grants {
        if !old_endpoints.contains(endpoint) {
            return Err(format!(
                "UK-4001 swap rejected: new module escalates net grant '{endpoint}'"
            ));
        }
    }
    let old_ranges: std::collections::HashSet<&String> = old.net_ranges.iter().collect();
    for range in &new.net_ranges {
        if !old_ranges.contains(range) {
            return Err(format!(
                "UK-4001 swap rejected: new module escalates network range '{range}'"
            ));
        }
    }
    if new.net_ca != old.net_ca {
        return Err(
            "UK-4001 swap rejected: the replacement changes the network trust anchor \
             (unload and load it again instead)"
                .to_string(),
        );
    }
    if new.net_cert != old.net_cert || new.net_key != old.net_key {
        return Err(
            "UK-4001 swap rejected: the replacement changes the network client identity \
             (unload and load it again instead)"
                .to_string(),
        );
    }
    match (old.net_timeout_ms, new.net_timeout_ms) {
        (Some(old), None) => Err(format!(
            "UK-4001 swap rejected: new module drops the {old}-ms network deadline"
        )),
        (Some(old), Some(new)) if new > old => Err(format!(
            "UK-4001 swap rejected: new module widens the network deadline from {old} to \
             {new} ms"
        )),
        _ => Ok(()),
    }
}

fn fs_grants_do_not_escalate(old: &ModuleManifest, new: &ModuleManifest) -> Result<(), String> {
    let old_fs: std::collections::HashMap<&str, crate::capstd_mod::caps::FsRights> = old
        .fs_root_rights
        .iter()
        .map(|(root, rights)| (root.as_str(), *rights))
        .collect();
    for (root, rights) in &new.fs_root_rights {
        match old_fs.get(root.as_str()) {
            None => {
                return Err(format!(
                    "UK-4001 swap rejected: new module escalates fs grant '{root}'"
                ))
            }
            Some(old_rights) if !old_rights.contains(*rights) => {
                return Err(format!(
                    "UK-4001 swap rejected: new module escalates fs rights on '{root}' \
                     from [{old_rights}] to [{rights}]"
                ))
            }
            Some(_) => {}
        }
    }
    // FS08: a live quota is a bound, so a swap may lower it but not raise or
    // drop it. Adding one where the old manifest had none is a narrowing.
    let old_live: std::collections::HashMap<&str, Option<u64>> = old
        .fs_root_live
        .iter()
        .map(|(root, quota)| (root.as_str(), *quota))
        .collect();
    for (root, live) in &new.fs_root_live {
        let old_live = old_live.get(root.as_str()).copied().flatten();
        match (old_live, *live) {
            (Some(old), None) => {
                return Err(format!(
                    "UK-4001 swap rejected: new module drops the {old}-byte live quota on '{root}'"
                ))
            }
            (Some(old), Some(new_live)) if new_live > old => {
                return Err(format!(
                    "UK-4001 swap rejected: new module widens the live quota on '{root}' from \
                     {old} to {new_live} bytes"
                ))
            }
            _ => {}
        }
    }
    match (old.max_write_bytes, new.max_write_bytes) {
        (Some(old), None) => Err(format!(
            "UK-4001 swap rejected: new module drops the {old}-byte write quota"
        )),
        (Some(old), Some(new)) if new > old => Err(format!(
            "UK-4001 swap rejected: new module widens the write quota from {old} to \
             {new} bytes"
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{ModuleHost, ModuleManifest};

    #[test]
    fn parses_limits_table() {
        let toml = r#"
[module]
name = "m"
[grants]
kernel = ["uk_audit"]
[limits]
max_ms = 2500
memory_bytes = 134217728
"#;
        let m = ModuleManifest::from_toml_str(toml).expect("parse");
        assert_eq!(m.max_ms, Some(2500));
        assert_eq!(m.memory_max_bytes, Some(134217728));
        assert_eq!(m.fuel, None, "an absent fuel key stays absent");
    }

    #[test]
    fn parses_fuel_and_refuses_a_non_positive_budget() {
        let manifest = |limits: &str| {
            ModuleManifest::from_toml_str(&format!("[module]\nname = \"m\"\n\n[limits]\n{limits}"))
        };
        let ok = manifest("fuel = 5000").expect("positive fuel parses");
        assert_eq!(ok.fuel, Some(5000));
        let reason = manifest("fuel = 0").expect_err("zero is not a budget");
        assert!(reason.contains("positive iteration count"), "got: {reason}");
        assert!(manifest("fuel = -1").is_err());
    }

    #[test]
    fn a_hosted_compile_refuses_raw_memory() {
        // v1 CPS, one function `run`, body: return *(i64*)8 (raw Deref 0x20).
        let mut cps = Vec::new();
        cps.extend_from_slice(&0x43505331u32.to_le_bytes());
        cps.extend_from_slice(&1u32.to_le_bytes());
        cps.extend_from_slice(&3u32.to_le_bytes());
        cps.extend_from_slice(b"run");
        cps.extend_from_slice(&0u32.to_le_bytes()); // param_count
        cps.push(0); // ret_type
        let body: [u8; 11] = [0x07, 0x20, 0x01, 8, 0, 0, 0, 0, 0, 0, 0];
        cps.extend_from_slice(&(body.len() as u32).to_le_bytes());
        cps.extend_from_slice(&body);
        let reason =
            super::compile_cps_binary(&cps, 0, true, crate::cps::DEFAULT_ARENA_BYTES, false, None)
                .expect_err("raw Deref is refused");
        assert!(reason.contains("LFI-3002"), "got: {reason}");
    }

    /// Checked memory is the default again now that L6 gives the checked form
    /// an arena to clamp against, and a manifest still cannot switch it off.
    #[test]
    fn a_hosted_module_cannot_disable_checked_memory() {
        let manifest = |limits: &str| {
            ModuleManifest::from_toml_str(&format!("[module]\nname = \"m\"\n\n[limits]\n{limits}"))
        };
        assert!(manifest("").expect("absent sandbox").sandbox);
        assert!(manifest("sandbox = true").expect("explicit true").sandbox);
        let reason = manifest("sandbox = false").expect_err("false is refused");
        assert!(reason.contains("checked memory only"), "got: {reason}");
        assert!(manifest("sandbox = \"no\"").is_err());
    }

    /// `[limits] arena_bytes` is the module's whole heap: absent means the
    /// host default, and a non-positive value is refused rather than read as
    /// "unlimited".
    #[test]
    fn the_manifest_sizes_the_arena() {
        let manifest = |limits: &str| {
            ModuleManifest::from_toml_str(&format!("[module]\nname = \"m\"\n\n[limits]\n{limits}"))
        };
        let dflt = manifest("").expect("manifest parses");
        assert_eq!(dflt.arena_bytes, None);
        assert_eq!(
            super::arena_bytes_for(&dflt),
            crate::cps::DEFAULT_ARENA_BYTES
        );
        let sized = manifest("arena_bytes = 65536").expect("manifest parses");
        assert_eq!(super::arena_bytes_for(&sized), 65536);
        assert!(manifest("arena_bytes = 0").is_err());
        assert!(manifest("arena_bytes = \"64k\"").is_err());
    }

    /// PLAN_lfi.md L6: `[limits] allowlist` is host policy over the manifest's
    /// grants. It narrows them, never widens them; a grant the file omits
    /// refuses the load instead of being dropped; and a missing or empty file
    /// is an error rather than an empty policy.
    #[test]
    fn the_allowlist_file_narrows_kernel_grants() {
        use super::{read_allowlist, restrict_kernel_grants};
        use crate::auth::ManifestAuthEngine;

        let dir = std::env::temp_dir().join(format!("avm-allowlist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        let manifest = |limits: &str| {
            ModuleManifest::from_toml_str(&format!(
                "[module]\nname = \"m\"\n\n[grants]\nkernel = [\"uk_version\", \"uk_alloc\"]\n\n\
                 [limits]\n{limits}"
            ))
        };
        // Absent: the manifest's grants are the whole answer (the old path).
        assert_eq!(manifest("").expect("parses").allowlist, None);
        let guarded = manifest("allowlist = \"guarded.txt\"").expect("parses");
        assert_eq!(guarded.allowlist.as_deref(), Some("guarded.txt"));
        // A non-string, or a string naming no file, is refused rather than
        // read as absent (which would silently skip the host's policy).
        assert!(manifest("allowlist = 1").is_err());
        assert!(manifest("allowlist = \"\"").is_err());

        let toml =
            "[module]\nname = \"m\"\n\n[grants]\nkernel = [\"uk_version\", \"uk_alloc\"]\n\n\
                    [limits]\nallowlist = \"guarded.txt\"";
        let parsed = ModuleManifest::from_toml_str(toml).expect("manifest parses");
        let engine = || ManifestAuthEngine::from_toml_str(toml).expect("engine parses");

        // Comments and blank lines are allowed, and a granted symbol the file
        // does not name reads as a refusal naming that symbol (not a drop).
        std::fs::write(
            dir.join("guarded.txt"),
            "# host policy\n\nuk_version  # read\n",
        )
        .expect("write allowlist");
        let mut partial = engine();
        let reason = restrict_kernel_grants(&mut partial, &dir, parsed.allowlist.as_deref())
            .expect_err("uk_alloc is not listed");
        assert!(reason.contains("LFI-6002"), "got: {reason}");
        assert!(reason.contains("uk_alloc"), "got: {reason}");
        assert!(!reason.contains("uk_version"), "got: {reason}");

        // Listing both grants admits the module, and a name the manifest did
        // not grant is still not granted by the file.
        std::fs::write(
            dir.join("guarded.txt"),
            "uk_version\nuk_alloc # heap\nuk_extra\n",
        )
        .expect("write allowlist");
        let mut engine = engine();
        restrict_kernel_grants(&mut engine, &dir, parsed.allowlist.as_deref()).expect("admitted");
        assert!(engine.is_granted("m", "uk_version"));
        assert!(engine.is_granted("m", "uk_alloc"));
        assert!(!engine.is_granted("m", "uk_extra"), "the file cannot grant");

        // A file that cannot be read, or names nothing, is an error: reading a
        // typo as "no policy" would disable the host's allowlist silently.
        let missing = read_allowlist(&dir.join("missing.txt")).expect_err("missing file");
        assert!(missing.contains("LFI-6002"), "got: {missing}");
        std::fs::write(dir.join("empty.txt"), "# nothing\n\n").expect("write empty file");
        assert!(read_allowlist(&dir.join("empty.txt")).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hosted_module_without_fuel_gets_the_default_budget() {
        let m = ModuleManifest::from_toml_str("[module]\nname = \"m\"").expect("manifest parses");
        assert_eq!(super::fuel_budget_for(&m), crate::cps::DEFAULT_FUEL_BUDGET);
        let bounded =
            ModuleManifest::from_toml_str("[module]\nname = \"m\"\n\n[limits]\nfuel = 77")
                .expect("manifest parses");
        assert_eq!(super::fuel_budget_for(&bounded), 77);
    }

    /// L7/L2: the exec'd worker's entry refuses a zero or negative budget
    /// before it compiles. Zero is the compiler's "emit no metering" default,
    /// so accepting it here would let the worker run an unbounded module; the
    /// refusal comes first, which is why an empty CPS buffer is enough to
    /// exercise it.
    #[test]
    fn the_worker_refuses_an_unmetered_run() {
        for fuel in [0, -1, -10_000] {
            let reason = super::run_guest_in_arena(&[], "main", 0, &[], fuel)
                .expect_err("an unmetered run must be refused");
            assert!(reason.contains("LFI-7006"), "got: {reason}");
            assert!(
                reason.contains(&format!("got {fuel}")),
                "the refusal names the budget it saw: {reason}"
            );
        }
    }

    #[test]
    fn a_swap_may_narrow_but_not_widen_fs_grants_and_quota() {
        use super::fs_grants_do_not_escalate;
        use crate::capstd_mod::caps::FsRights;

        let manifest = |grants: &str, quota: &str| {
            ModuleManifest::from_toml_str(&format!(
                "[module]\nname = \"m\"\n\n[grants]\nfs = [{grants}]\n\n[limits]\n{quota}"
            ))
            .expect("manifest parses")
        };
        let broad = manifest(
            "{ root = \"data\", rights = \"read,write\" }",
            "max_write_bytes = 4096",
        );
        let narrow = manifest(
            "{ root = \"data\", rights = \"read\" }",
            "max_write_bytes = 1024",
        );
        assert!(fs_grants_do_not_escalate(&broad, &narrow).is_ok());
        assert!(fs_grants_do_not_escalate(&narrow, &broad).is_err());

        // A new right on an existing root is an escalation, and so is a new root.
        let extra_right = manifest(
            "{ root = \"data\", rights = \"read,list\" }",
            "max_write_bytes = 1024",
        );
        let error = fs_grants_do_not_escalate(&narrow, &extra_right).unwrap_err();
        assert!(error.contains("escalates fs rights"), "{error}");

        let extra_root = manifest(
            "{ root = \"data\", rights = \"read\" }, \
             { root = \"cache\", rights = \"read\" }",
            "max_write_bytes = 1024",
        );
        let error = fs_grants_do_not_escalate(&narrow, &extra_root).unwrap_err();
        assert!(error.contains("escalates fs grant 'cache'"), "{error}");

        // Dropping the quota makes the grant unlimited.
        let unlimited = manifest("{ root = \"data\", rights = \"read\" }", "");
        let error = fs_grants_do_not_escalate(&narrow, &unlimited).unwrap_err();
        assert!(error.contains("drops the 1024-byte write quota"), "{error}");
        assert_eq!(
            manifest("{ root = \"data\", rights = \"read\" }", "").fs_root_rights[0].1,
            FsRights::READ
        );

        // FS08: a live quota may be lowered or added (both narrower), never
        // raised or dropped (both wider).
        let live = |bytes: &str| {
            ModuleManifest::from_toml_str(&format!(
                "[module]\nname = \"m\"\n\n[grants]\nfs = [{{ root = \"data\", \
                 rights = \"read,write\", live_quota_bytes = {bytes} }}]"
            ))
            .expect("manifest parses")
        };
        assert!(fs_grants_do_not_escalate(&live("2048"), &live("1024")).is_ok());
        let error = fs_grants_do_not_escalate(&live("1024"), &live("2048")).unwrap_err();
        assert!(error.contains("widens the live quota on 'data'"), "{error}");
        let dropped = manifest("{ root = \"data\", rights = \"read,write\" }", "");
        let error = fs_grants_do_not_escalate(&live("1024"), &dropped).unwrap_err();
        assert!(error.contains("drops the 1024-byte live quota"), "{error}");
        // Adding a bound where the old grant had none is a narrowing.
        assert!(fs_grants_do_not_escalate(&dropped, &live("1024")).is_ok());
    }

    /// U20: the manifest carries the endpoint list, the address ranges, the
    /// trust anchor and the deadline, and a swap may narrow them but not widen
    /// any of them.
    #[test]
    fn a_swap_may_narrow_but_not_widen_network_grants() {
        use super::net_grants_do_not_escalate;

        let manifest = |net: &str, ips: &str, ca: &str, timeout: &str| {
            ModuleManifest::from_toml_str(&format!(
                "[module]\nname = \"m\"\n\n[grants]\nnet = {net}\nnet_ips = {ips}{ca}\n\n\
                 [limits]\n{timeout}"
            ))
            .expect("manifest parses")
        };
        let broad = manifest(
            "[\"api.example.com:443\", \"127.0.0.1:8787\"]",
            "[\"10.0.0.0/8\", \"127.0.0.0/8\"]",
            "\nnet_ca = \"ca.pem\"",
            "net_timeout_ms = 4000",
        );
        assert_eq!(broad.net_grants.len(), 2);
        assert_eq!(broad.net_ranges.len(), 2);
        assert_eq!(broad.net_ca.as_deref(), Some("ca.pem"));
        assert_eq!(broad.net_timeout_ms, Some(4000));

        let narrow = manifest(
            "[\"127.0.0.1:8787\"]",
            "[\"127.0.0.0/8\"]",
            "\nnet_ca = \"ca.pem\"",
            "net_timeout_ms = 1000",
        );
        assert!(net_grants_do_not_escalate(&broad, &narrow).is_ok());
        assert!(net_grants_do_not_escalate(&narrow, &broad).is_err());

        let extra_endpoint = manifest(
            "[\"127.0.0.1:8787\", \"other.example.com:443\"]",
            "[\"127.0.0.0/8\"]",
            "\nnet_ca = \"ca.pem\"",
            "net_timeout_ms = 1000",
        );
        let error = net_grants_do_not_escalate(&narrow, &extra_endpoint).unwrap_err();
        assert!(error.contains("escalates net grant"), "{error}");

        let extra_range = manifest(
            "[\"127.0.0.1:8787\"]",
            "[\"127.0.0.0/8\", \"10.0.0.0/8\"]",
            "\nnet_ca = \"ca.pem\"",
            "net_timeout_ms = 1000",
        );
        let error = net_grants_do_not_escalate(&narrow, &extra_range).unwrap_err();
        assert!(error.contains("escalates network range"), "{error}");

        let other_anchor = manifest(
            "[\"127.0.0.1:8787\"]",
            "[\"127.0.0.0/8\"]",
            "\nnet_ca = \"other.pem\"",
            "net_timeout_ms = 1000",
        );
        let error = net_grants_do_not_escalate(&narrow, &other_anchor).unwrap_err();
        assert!(
            error.contains("changes the network trust anchor"),
            "{error}"
        );

        let with_cert = ModuleManifest::from_toml_str(
            "[module]\nname = \"m\"\n\n[grants]\nnet = [\"127.0.0.1:8787\"]\n\
             net_ips = [\"127.0.0.0/8\"]\nnet_ca = \"ca.pem\"\n\
             net_cert = \"client.der\"\nnet_key = \"client.key\"\n\n\
             [limits]\nnet_timeout_ms = 1000",
        )
        .expect("manifest with client identity parses");
        assert_eq!(with_cert.net_cert.as_deref(), Some("client.der"));
        assert_eq!(with_cert.net_key.as_deref(), Some("client.key"));
        let error = net_grants_do_not_escalate(&narrow, &with_cert).unwrap_err();
        assert!(
            error.contains("changes the network client identity"),
            "{error}"
        );
        assert!(net_grants_do_not_escalate(&with_cert, &with_cert).is_ok());

        let longer = manifest(
            "[\"127.0.0.1:8787\"]",
            "[\"127.0.0.0/8\"]",
            "\nnet_ca = \"ca.pem\"",
            "net_timeout_ms = 9000",
        );
        let error = net_grants_do_not_escalate(&narrow, &longer).unwrap_err();
        assert!(error.contains("widens the network deadline"), "{error}");

        let unlimited = manifest(
            "[\"127.0.0.1:8787\"]",
            "[\"127.0.0.0/8\"]",
            "\nnet_ca = \"ca.pem\"",
            "",
        );
        let error = net_grants_do_not_escalate(&narrow, &unlimited).unwrap_err();
        assert!(
            error.contains("drops the 1000-ms network deadline"),
            "{error}"
        );
    }

    #[test]
    fn limits_default_absent() {
        let toml = r#"
[module]
name = "m"
[grants]
kernel = ["uk_audit"]
"#;
        let m = ModuleManifest::from_toml_str(toml).expect("parse");
        assert_eq!(m.max_ms, None);
        assert_eq!(m.memory_max_bytes, None);
    }

    // ── H8: archetype resolver (module harness registry) ────────────────

    #[test]
    fn resolve_archetype_per_scope() {
        let host = ModuleHost::new();
        let mut m = ModuleManifest::from_toml_str(
            r#"
[module]
name = "scoped"
archetypes = ["austral_cps", "ecmascript"]
archetype = "austral_cps"
"#,
        )
        .expect("parse");
        // The module request resolves to the approved archetype.
        assert_eq!(host.resolve_runtime_choice(&m).unwrap(), "austral_cps");
        // A scope override (per-scope selection) wins over the module request.
        m.archetype = "ecmascript".to_string();
        assert_eq!(host.resolve_runtime_choice(&m).unwrap(), "ecmascript");
    }

    #[test]
    fn unapproved_archetype_is_rejected() {
        let host = ModuleHost::new();
        let m = ModuleManifest::from_toml_str(
            r#"
[module]
name = "unapproved"
archetypes = ["austral_cps"]
archetype = "tidepool"
"#,
        )
        .expect("parse");
        let err = host.resolve_runtime_choice(&m).unwrap_err();
        assert!(
            err.contains("UK-4001"),
            "unapproved archetype must be rejected (UK-4001 family), got {err}"
        );
        assert!(
            err.contains("tidepool"),
            "rejection names the requested archetype"
        );
    }

    #[test]
    fn fallback_used_when_module_names_nothing() {
        let host = ModuleHost::new();
        let m = ModuleManifest::from_toml_str(
            r#"
[module]
name = "bare"
"#,
        )
        .expect("parse");
        // No `[module] archetype` → the default `austral_cps` fallback wins.
        assert_eq!(host.resolve_runtime_choice(&m).unwrap(), "austral_cps");
    }

    #[test]
    fn cold_restart_reuses_recorded_choice() {
        let host = ModuleHost::new();
        let toml = r#"
[module]
name = "restart"
archetypes = ["austral_cps", "ecmascript"]
archetype = "ecmascript"
"#;
        let m1 = ModuleManifest::from_toml_str(toml).expect("parse");
        let choice1 = host.resolve_runtime_choice(&m1).unwrap();
        // A cold restart re-parses the same manifest → the same resolved choice
        // (the resolver is pure/deterministic; the choice is recorded on the
        // handle via `load`).
        let m2 = ModuleManifest::from_toml_str(toml).expect("parse");
        let choice2 = host.resolve_runtime_choice(&m2).unwrap();
        assert_eq!(choice1, choice2);
        assert_eq!(choice1, "ecmascript");
    }
}
