//! Versioned project schema (PLAN_umbrella_production U02).
//!
//! The prototype used to take its grant file and module list as loose CLI
//! flags: nothing validated them before `cargo build` ran or a cdylib was
//! dlopen'd. This module is the strict, versioned description the plan asks
//! for: one document that names the deployment profile, the modules, the
//! build/load authorizations and the call grants — and refuses unknown
//! fields, an unsupported schema version or a malformed grant by name.
//!
//! Strictness is the point: an unknown field is not ignored, because a
//! misspelled `"build": {"allowedd": true}` would otherwise read as "not
//! authorized" and silently turn into a different deployment.

use std::path::{Path, PathBuf};

use austral_cranelift_bridge::capstd_mod::caps::{FsRights, RootGrant};
use austral_cranelift_bridge::netstd_mod::{ClientIdentity, Endpoint, IpNet, NetPolicy};
use serde::Deserialize;

use crate::frontend::Hardening;

/// The only schema version this build understands.
pub const SCHEMA_VERSION: u32 = 1;

/// Deployment profile. `untrusted-native` is a reserved name whose rules are
/// U26's work, so it is recognized here and refused by preflight rather than
/// accepted as if it were implemented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    Dev,
    TrustedNative,
    UntrustedNative,
}

impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Dev => "dev",
            Profile::TrustedNative => "trusted-native",
            Profile::UntrustedNative => "untrusted-native",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub name: String,
    pub sources: Vec<PathBuf>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildPermission {
    #[serde(default)]
    pub allowed: bool,
    /// Crate whose native source may be compiled. Required when `allowed`.
    /// `crate` is a Rust keyword, so the document field is renamed.
    #[serde(default, rename = "crate")]
    pub krate: Option<PathBuf>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadPermission {
    #[serde(default)]
    pub allowed: bool,
    /// cdylibs that may be mapped into the process.
    #[serde(default)]
    pub providers: Vec<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    /// One extern symbol the module may invoke (`rs_*`, `uk_*`, `uz_*`).
    pub symbol: String,
}

/// One typed module export the caller is willing to admit. The signature is the
/// CPS wire contract, so a name-only pin cannot accept a changed arity or type.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedSignature {
    pub name: String,
    #[serde(default)]
    pub params: Vec<String>,
    pub returns: String,
}

/// D09/U10: the artifact identity a build/load authorization is pinned to.
/// Building a crate runs its build scripts and mapping a cdylib runs its
/// initializer, so the document names the exact dependency graph, feature set,
/// library bytes and ABI exports that were approved — not merely "a crate" and
/// "a provider". U10 adds the compiler-emitted adapter contract and the module's
/// typed export signatures, both checked before the contract is used to build
/// native wrappers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedArtifact {
    /// SHA-256 (hex) of the crate's `Cargo.lock`, checked before `cargo build`.
    pub lock_sha256: String,
    /// The exact feature set to build with; an extra one is a different build.
    #[serde(default)]
    pub features: Vec<String>,
    /// SHA-256 (hex) of the cdylib, checked after the build and before `dlopen`.
    pub library_sha256: String,
    /// Extern symbols the library must define, checked before `dlopen`.
    #[serde(default)]
    pub exports: Vec<String>,
    /// Typed module exports, checked against the compile-only artifact before
    /// any adapter is built or the JIT is invoked. Empty means no signature pin.
    #[serde(default)]
    pub signatures: Vec<TrustedSignature>,
    /// SHA-256 (hex) of the compiler-emitted adapter document, checked before
    /// native wrappers are generated from it. Absent means no descriptor pin.
    #[serde(default)]
    pub descriptor_sha256: Option<String>,
}

/// U19: one approved subtree with the rights its handles carry. `path` is
/// relative to `capabilities.state_dir`, so a grant cannot name a root outside
/// the instance directory.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRoot {
    pub path: PathBuf,
    /// Comma-separated rights (`read`, `write`, `create`, `list`, `delete`,
    /// `rename`, or `all`). Required: a root without stated rights would be an
    /// implicit all-rights grant.
    pub rights: String,
    /// FS08: the live-usage bound for this root. Unlike `quota_bytes`, this is
    /// occupancy, not lifetime writes: replacing a file charges its growth and
    /// deleting one frees its bytes. Absent means no per-root live quota.
    #[serde(default)]
    pub live_quota_bytes: Option<u64>,
}

/// D09/U19: the capabilities the running instance gets. Stated in the document
/// so a run names its own state directory, roots, rights and peers explicitly
/// instead of inheriting an ambient root, and so a missing block means "no
/// capabilities" rather than "whatever the host can reach".
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    /// Directory the instance's directory capability is rooted at. A relative
    /// path is resolved against the project document, never against the
    /// developer's shell.
    pub state_dir: PathBuf,
    /// U19: rights for a handle on the state directory itself. Absent keeps the
    /// historical all-rights grant.
    #[serde(default)]
    pub rights: Option<String>,
    /// U19: additional approved roots, each opened only by index and carrying
    /// exactly its own rights.
    #[serde(default)]
    pub roots: Vec<CapabilityRoot>,
    /// U19: cumulative bytes the instance may write through its capabilities.
    /// Absent means no quota.
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    /// FS08: the live-usage bound for the state directory (root 0). Absent
    /// means no per-root live quota there.
    #[serde(default)]
    pub state_live_quota_bytes: Option<u64>,
    /// Exactly the peers the instance may address. Empty means none.
    #[serde(default)]
    pub peers: Vec<String>,
    /// U20: the network capability. Absent means no network authority at all;
    /// a `Net` handle is never issued.
    #[serde(default)]
    pub network: Option<NetworkCapability>,
}

/// U20: the endpoints, resolved-address ranges, trust anchor and deadline one
/// project instance may dial. The project document is host-authored, so this is
/// the same grant the manifest spells as `[grants] net`/`net_ips`/`net_ca`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkCapability {
    /// Approved `host:port` endpoints (a bare host means port 443).
    pub endpoints: Vec<String>,
    /// Address ranges every resolved address must fall inside (CIDR or a
    /// single address).
    pub allow_ips: Vec<String>,
    /// PEM or DER trust-anchor bundle, relative to the project document. Absent
    /// means TLS is refused rather than downgraded.
    #[serde(default)]
    pub ca: Option<PathBuf>,
    /// U23: PEM or DER client certificate chain (relative to the project
    /// document) presented when the TLS peer requests client authentication.
    /// Must be named together with `client_key` and requires `ca`.
    #[serde(default)]
    pub client_cert: Option<PathBuf>,
    /// U23: PEM or DER PKCS#8 private key for `client_cert`.
    #[serde(default)]
    pub client_key: Option<PathBuf>,
    /// Connect and per-IO deadline.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// U26: the compile posture a project requests. Absent from the document
/// means the unhardened posture the driver has always used; present, it is
/// passed to the front-end as explicit flags and environment, and it is part
/// of the front-end cache key (`umbrella.frontend-cache/2`), so a hardened
/// artifact can never be answered by an unhardened entry.
///
/// The two switches are the ones that shape the artifact: checked memory
/// (`--lfi-sandbox`) and the package totality pass (`--pkg-totality=true`),
/// whose iteration discipline is the structural fold. The audit policy is
/// carried as data for the same reason: `AVM_LFI_ALLOW`/`DENY` can only
/// tighten admission, so a project naming them is stating a stricter build,
/// and the driver must not lose that by inheriting a different environment.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compile {
    /// `--lfi-sandbox`: emit checked memory (`__sandbox_load`/`__sandbox_store`).
    #[serde(default)]
    pub sandbox: bool,
    /// `--pkg-totality=true`: run the package totality pass.
    #[serde(default)]
    pub totality: bool,
    /// `AVM_LFI_ALLOW`: the allowed call names. An empty list admits nothing
    /// and is not the same as omitting the field, which inherits the
    /// deployment's ambient policy.
    #[serde(default)]
    pub lfi_allow: Option<Vec<String>>,
    /// `AVM_LFI_DENY`: extra forbidden names, on top of the built-in table.
    #[serde(default)]
    pub lfi_deny: Option<Vec<String>>,
}

impl Compile {
    /// The front-end posture this block requests, with any field it does not
    /// name taken from `ambient` (the deployment's policy and no switch).
    pub fn hardening(&self, ambient: Hardening) -> Hardening {
        Hardening {
            sandbox: self.sandbox,
            totality: self.totality,
            allow: match &self.lfi_allow {
                Some(names) => Some(names.join(":")),
                None => ambient.allow,
            },
            deny: match &self.lfi_deny {
                Some(names) => Some(names.join(":")),
                None => ambient.deny,
            },
        }
    }
}

/// The provider ABI a document declares: its `rs_*` grants that are not
/// generated `<target>__adapter` wrappers, kept only when the library actually
/// defines them. `trusted.exports` is an artifact-identity pin, not a call ABI,
/// so it is deliberately not a source here: a trusted list may pin a symbol the
/// module never calls, and a grant may name a bridge symbol (`rs_cap_*`) that no
/// provider defines.
pub fn declared_provider_abi(doc: &Project, available: &[String]) -> Vec<String> {
    let mut declared = Vec::new();
    for grant in &doc.grants {
        if !grant.symbol.starts_with("rs_") || grant.symbol.ends_with("__adapter") {
            continue;
        }
        if available.iter().any(|s| s == &grant.symbol) && !declared.contains(&grant.symbol) {
            declared.push(grant.symbol.clone());
        }
    }
    declared
}

/// The call authority a document states, as a per-instance engine: `grants` is
/// the same list `provider_exports` reads and `preflight` reports, so the engine
/// and those checks cannot describe different sets.
pub fn auth_engine(
    doc: &Project,
) -> Result<austral_cranelift_bridge::auth::ManifestAuthEngine, String> {
    // Built from the validated grant list rather than by rendering a TOML
    // manifest and parsing it back. The round trip checked nothing the document
    // had not already been through (`validate` owns the prefix and whitespace
    // rules), and `toml`'s hash-seeded tables made the instrumented coverage of
    // an accepted document vary between processes (`fuzz/README.md`).
    Ok(
        austral_cranelift_bridge::auth::ManifestAuthEngine::from_grants(
            doc.module.name.clone(),
            doc.grants.iter().map(|grant| grant.symbol.clone()),
        ),
    )
}

/// Bind the document's instance and enter its caller scope. The scope attributes
/// every gated call to this instance, so the caller must keep it alive for as
/// long as compiled code can call. Returns the context too, because capabilities
/// are installed against its instance id.
pub fn bind_instance(
    doc: &Project,
    policy: austral_cranelift_bridge::auth::ManifestAuthEngine,
) -> (
    austral_cranelift_bridge::auth::InstanceContext,
    austral_cranelift_bridge::auth::CallerScope,
) {
    let user = doc.identity.as_ref().map(|identity| identity.user.clone());
    let node = doc
        .capabilities
        .as_ref()
        .and_then(|caps| caps.peers.first().cloned());
    let context = austral_cranelift_bridge::auth::bind_instance_with_identity(
        doc.module.name.clone(),
        false,
        user,
        node,
        policy,
    );
    let scope = austral_cranelift_bridge::auth::enter_caller(&context);
    (context, scope)
}

/// Resolve and install `caps` for `instance`, returning the one-line report a
/// run prints. Every value is validated before anything is installed, and a
/// relative `state_dir` resolves against the document's own directory. Shared by
/// the in-process run and the supervised worker, so both install the same set.
pub fn install_capabilities(
    module: &str,
    caps: &Capabilities,
    project_dir: &Path,
    instance: u64,
) -> Result<String, String> {
    let state_dir = if caps.state_dir.is_absolute() {
        caps.state_dir.clone()
    } else {
        project_dir.join(&caps.state_dir)
    };
    let state_rights = caps
        .state_rights()
        .map_err(|e| format!("cannot construct capabilities: {e}"))?;
    let roots = caps
        .root_grants()
        .map_err(|e| format!("cannot construct capabilities: {e}"))?;
    // U20: the document's network block becomes the dial policy. It is attached
    // before installation, so the instance never exists for a moment with no
    // policy and therefore no network authority.
    let net_policy = caps
        .net_policy(project_dir)
        .map_err(|e| format!("cannot construct capabilities: {e}"))?;
    let set = austral_cranelift_bridge::capstd_mod::caps::InstanceCaps::new_with_live_quotas(
        module.to_string(),
        &state_dir,
        caps.peers.clone(),
        state_rights,
        caps.state_live_quota_bytes,
        roots,
        caps.quota_bytes,
    )
    .map_err(|e| format!("cannot construct capabilities: {e}"))?;
    let set = match net_policy {
        Some(policy) => set.with_net_policy(policy),
        None => set,
    };
    austral_cranelift_bridge::capstd_mod::caps::install(instance, set);
    let network = caps
        .network
        .as_ref()
        .map(|net| {
            format!(
                "{} endpoint(s) over {}, {}",
                net.endpoints.len(),
                net.allow_ips.join(","),
                if net.ca.is_some() {
                    if net.client_cert.is_some() && net.client_key.is_some() {
                        "TLS anchor and client identity granted"
                    } else {
                        "TLS anchor granted"
                    }
                } else {
                    "no TLS anchor"
                }
            )
        })
        .unwrap_or_else(|| "none".to_string());
    Ok(format!(
        "umbrella: instance {module} at {} with state rights [{}], {} root(s), \
         quota {:?}, peers {:?} and network {network}",
        state_dir.display(),
        state_rights,
        caps.roots.len(),
        caps.quota_bytes,
        caps.peers
    ))
}

impl Capabilities {
    /// The rights a handle on the state directory carries.
    pub fn state_rights(&self) -> Result<FsRights, String> {
        match &self.rights {
            None => Ok(FsRights::ALL),
            Some(text) => FsRights::parse(text),
        }
    }

    /// U20: build the network policy the instance dials under. `base` is the
    /// project document's directory, which a relative `ca` resolves against. A
    /// document with no `network` block grants nothing and yields no policy.
    pub fn net_policy(&self, base: &Path) -> Result<Option<NetPolicy>, String> {
        let Some(net) = &self.network else {
            return Ok(None);
        };
        let anchors = match &net.ca {
            Some(path) => {
                let path = if path.is_absolute() {
                    path.clone()
                } else {
                    base.join(path)
                };
                let bytes = std::fs::read(&path).map_err(|e| {
                    format!("capabilities.network.ca {}: {e}", path.display())
                })?;
                austral_cranelift_bridge::netstd_mod::certs_from_pem(&bytes)
                    .map_err(|e| format!("capabilities.network.ca: {e}"))?
            }
            None => Vec::new(),
        };
        let client = match (&net.client_cert, &net.client_key) {
            (Some(cert_path), Some(key_path)) => {
                let cert_path = if cert_path.is_absolute() {
                    cert_path.clone()
                } else {
                    base.join(cert_path)
                };
                let cert_bytes = std::fs::read(&cert_path).map_err(|e| {
                    format!(
                        "capabilities.network.client_cert {}: {e}",
                        cert_path.display()
                    )
                })?;
                let key_path = if key_path.is_absolute() {
                    key_path.clone()
                } else {
                    base.join(key_path)
                };
                let key_bytes = std::fs::read(&key_path).map_err(|e| {
                    format!("capabilities.network.client_key {}: {e}", key_path.display())
                })?;
                Some(
                    ClientIdentity::from_bytes(&cert_bytes, &key_bytes).map_err(|e| {
                        format!("capabilities.network client identity: {e}")
                    })?,
                )
            }
            (None, None) => None,
            _ => {
                return Err(
                    "capabilities.network.client_cert and client_key must be named together"
                        .to_string(),
                )
            }
        };
        NetPolicy::with_client_identity(
            &net.endpoints,
            &net.allow_ips,
            anchors,
            std::time::Duration::from_millis(net.timeout_ms.unwrap_or(5000)),
            client,
        )
        .map(Some)
        .map_err(|e| format!("capabilities.network: {e}"))
    }

    /// The extra roots, parsed into the form the capability set opens.
    pub fn root_grants(&self) -> Result<Vec<RootGrant>, String> {
        let mut grants = Vec::new();
        for (index, root) in self.roots.iter().enumerate() {
            let path = root.path.to_str().ok_or_else(|| {
                format!("capabilities.roots[{index}].path is not valid UTF-8")
            })?;
            let rights = FsRights::parse(&root.rights)
                .map_err(|e| format!("capabilities.roots[{index}].rights: {e}"))?;
            grants.push(RootGrant {
                root: path.to_string(),
                rights,
                live_quota: root.live_quota_bytes,
            });
        }
        Ok(grants)
    }
}

/// U09: the user on whose behalf the instance acts. The module stays the grant
/// principal (`[module] name`); this names the delegator in the instance
/// identity and its diagnostics. Absent means no user was supplied.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub user: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub schema: u32,
    pub profile: Profile,
    pub module: Module,
    /// U09: the delegating user, when the host has one.
    #[serde(default)]
    pub identity: Option<Identity>,
    #[serde(default)]
    pub build: BuildPermission,
    #[serde(default)]
    pub load: LoadPermission,
    #[serde(default)]
    pub grants: Vec<Grant>,
    /// D09: required whenever the project authorizes a build or a load.
    #[serde(default)]
    pub trusted: Option<TrustedArtifact>,
    /// D09: the instance's capabilities. Absent means the run has none, and every
    /// `rs_cap_*` verb refuses.
    #[serde(default)]
    pub capabilities: Option<Capabilities>,
    /// U26: the compile posture. Absent means the unhardened defaults.
    #[serde(default)]
    pub compile: Option<Compile>,
    /// The features the caller asked cargo for. Not a document field: the
    /// command line supplies it, and the trust gate compares it with the pin.
    #[serde(skip)]
    pub requested_features: Vec<String>,
}

impl Project {
    /// U26: the compile posture this document requests, with any policy field
    /// it does not name taken from the deployment's environment. A document
    /// with no `compile` block gets exactly the unhardened posture the driver
    /// used before the block existed.
    pub fn hardening(&self) -> Hardening {
        match &self.compile {
            Some(compile) => compile.hardening(Hardening::none()),
            None => Hardening::none(),
        }
    }
}

/// Parse and validate a project document. Errors are diagnostics, not a
/// single opaque message: every problem is prefixed with the document path
/// and the field it belongs to.
pub fn load(path: &Path) -> Result<Project, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("project {}: {e}", path.display()))?;
    parse(path, &text)
}

pub fn parse(path: &Path, text: &str) -> Result<Project, String> {
    // serde's `deny_unknown_fields` names the field but not the section it
    // was found in; walk the document first so the diagnostic reads
    // `build.allowedd`, not just `allowedd`.
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("project {}: {e}", path.display()))?;
    let mut unknown = Vec::new();
    reject_unknown(
        &value,
        "",
        &[
            "schema",
            "profile",
            "module",
            "build",
            "load",
            "grants",
            "trusted",
            "capabilities",
            "identity",
            "compile",
        ],
        &mut unknown,
    );
    reject_unknown_in(&value, "module", &["name", "sources"], &mut unknown);
    reject_unknown_in(&value, "identity", &["user"], &mut unknown);
    reject_unknown_in(&value, "build", &["allowed", "crate"], &mut unknown);
    reject_unknown_in(&value, "load", &["allowed", "providers"], &mut unknown);
    reject_unknown_in(
        &value,
        "compile",
        &["sandbox", "totality", "lfi_allow", "lfi_deny"],
        &mut unknown,
    );
    reject_unknown_in(
        &value,
        "capabilities",
        &[
            "state_dir",
            "rights",
            "roots",
            "quota_bytes",
            "state_live_quota_bytes",
            "peers",
            "network",
        ],
        &mut unknown,
    );
    if let Some(network) = value.get("capabilities").and_then(|c| c.get("network")) {
        reject_unknown(
            network,
            "capabilities.network.",
            &[
                "endpoints",
                "allow_ips",
                "ca",
                "client_cert",
                "client_key",
                "timeout_ms",
            ],
            &mut unknown,
        );
    }
    if let Some(roots) = value
        .get("capabilities")
        .and_then(|c| c.get("roots"))
        .and_then(|r| r.as_array())
    {
        for (i, root) in roots.iter().enumerate() {
            reject_unknown(
                root,
                &format!("capabilities.roots[{i}]."),
                &["path", "rights", "live_quota_bytes"],
                &mut unknown,
            );
        }
    }
    reject_unknown_in(
        &value,
        "trusted",
        &[
            "lock_sha256",
            "features",
            "library_sha256",
            "exports",
            "signatures",
            "descriptor_sha256",
        ],
        &mut unknown,
    );
    if let Some(signatures) = value
        .get("trusted")
        .and_then(|t| t.get("signatures"))
        .and_then(|s| s.as_array())
    {
        for (i, signature) in signatures.iter().enumerate() {
            reject_unknown(
                signature,
                &format!("trusted.signatures[{i}]."),
                &["name", "params", "returns"],
                &mut unknown,
            );
        }
    }
    if let Some(grants) = value.get("grants").and_then(|g| g.as_array()) {
        for (i, g) in grants.iter().enumerate() {
            reject_unknown(g, &format!("grants[{i}]."), &["symbol"], &mut unknown);
        }
    }
    if !unknown.is_empty() {
        return Err(unknown
            .into_iter()
            .map(|m| format!("project {}: {m}", path.display()))
            .collect::<Vec<_>>()
            .join("; "));
    }

    let project: Project =
        serde_json::from_str(text).map_err(|e| format!("project {}: {e}", path.display()))?;
    validate(path, &project)?;
    Ok(project)
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn reject_unknown(
    value: &serde_json::Value,
    prefix: &str,
    allowed: &[&str],
    problems: &mut Vec<String>,
) {
    let Some(obj) = value.as_object() else { return };
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            problems.push(format!("unknown field `{prefix}{key}`"));
        }
    }
}

fn reject_unknown_in(
    value: &serde_json::Value,
    section: &str,
    allowed: &[&str],
    problems: &mut Vec<String>,
) {
    if let Some(inner) = value.get(section) {
        reject_unknown(inner, &format!("{section}."), allowed, problems);
    }
}

/// Rules that a syntactically valid document can still break.
fn validate(path: &Path, p: &Project) -> Result<(), String> {
    let at = |msg: String| format!("project {}: {msg}", path.display());
    let mut problems = Vec::new();

    if p.schema != SCHEMA_VERSION {
        problems.push(format!(
            "unsupported `schema`: {} (this umbrella understands {})",
            p.schema, SCHEMA_VERSION
        ));
    }
    if p.module.name.trim().is_empty() {
        problems.push("`module.name` is empty".to_string());
    }
    if p.identity
        .as_ref()
        .is_some_and(|identity| identity.user.trim().is_empty())
    {
        problems.push("`identity.user` is empty".to_string());
    }
    if p.module.sources.is_empty() {
        problems.push("`module.sources` is empty".to_string());
    }
    // U26: the audit policy is handed to the compiler as one colon-separated
    // variable, so a list entry that is empty or already contains a separator
    // would silently change which names are in force.
    if let Some(compile) = &p.compile {
        for (field, names) in [
            ("compile.lfi_allow", &compile.lfi_allow),
            ("compile.lfi_deny", &compile.lfi_deny),
        ] {
            if let Some(names) = names {
                for (i, name) in names.iter().enumerate() {
                    if name.trim().is_empty() {
                        problems.push(format!("`{field}[{i}]` is empty"));
                    } else if name.contains(':') || name.chars().any(char::is_whitespace) {
                        problems.push(format!(
                            "`{field}[{i}]` ({name:?}) must be one call name: the compiler \
                             joins the list with `:` and splits on whitespace"
                        ));
                    }
                }
            }
        }
    }
    if p.build.allowed && p.build.krate.is_none() {
        problems.push("`build.allowed` is true but `build.crate` is absent".to_string());
    }
    if p.load.allowed && p.load.providers.is_empty() {
        problems.push("`load.allowed` is true but `load.providers` is empty".to_string());
    }
    // D09: an authorization to build or load without a pinned artifact identity
    // would be an authorization to run whatever the tree happens to contain.
    if (p.build.allowed || p.load.allowed) && p.trusted.is_none() {
        problems.push(
            "`build`/`load` is authorized but `trusted` is absent: the artifact identity \
             (lock_sha256, library_sha256) must be pinned before it can run"
                .to_string(),
        );
    }
    if let Some(caps) = &p.capabilities {
        if caps.state_dir.as_os_str().is_empty() {
            problems.push("`capabilities.state_dir` is empty".to_string());
        }
        if let Err(e) = caps.state_rights() {
            problems.push(format!("`capabilities.rights`: {e}"));
        }
        for (i, root) in caps.roots.iter().enumerate() {
            if root.path.as_os_str().is_empty() {
                problems.push(format!("`capabilities.roots[{i}].path` is empty"));
            } else if root.path.is_absolute() {
                problems.push(format!(
                    "`capabilities.roots[{i}].path` is absolute; it must be relative to \
                     `capabilities.state_dir`"
                ));
            } else if root
                .path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                problems.push(format!(
                    "`capabilities.roots[{i}].path` contains `..`; it must stay inside \
                     `capabilities.state_dir`"
                ));
            }
            match FsRights::parse(&root.rights) {
                Err(e) => problems.push(format!("`capabilities.roots[{i}].rights`: {e}")),
                Ok(FsRights::NONE) => problems.push(format!(
                    "`capabilities.roots[{i}].rights` names no right; a root without a \
                     right is not a capability"
                )),
                Ok(_) => {}
            }
        }
        for (i, peer) in caps.peers.iter().enumerate() {
            if peer.trim().is_empty() {
                problems.push(format!("`capabilities.peers[{i}]` is empty"));
            }
        }
        // U20: a network block is a grant, so it must name something to reach
        // and an address range to reach it through. A half-written block is
        // refused by field rather than silently becoming an empty policy.
        if let Some(net) = &caps.network {
            if net.endpoints.is_empty() {
                problems.push(
                    "`capabilities.network.endpoints` is empty; omit `network` instead of \
                     granting nothing"
                        .to_string(),
                );
            }
            for (i, endpoint) in net.endpoints.iter().enumerate() {
                if let Err(e) = Endpoint::parse(endpoint) {
                    problems.push(format!("`capabilities.network.endpoints[{i}]`: {e}"));
                }
            }
            if net.allow_ips.is_empty() {
                problems.push(
                    "`capabilities.network.allow_ips` is empty; every dial would be refused"
                        .to_string(),
                );
            }
            for (i, range) in net.allow_ips.iter().enumerate() {
                if let Err(e) = IpNet::parse(range) {
                    problems.push(format!("`capabilities.network.allow_ips[{i}]`: {e}"));
                }
            }
            if net.timeout_ms == Some(0) {
                problems.push(
                    "`capabilities.network.timeout_ms` is 0; every dial would time out"
                        .to_string(),
                );
            }
            if net
                .ca
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                problems.push("`capabilities.network.ca` is empty".to_string());
            }
            if net.client_cert.is_some() != net.client_key.is_some() {
                problems.push(
                    "`capabilities.network.client_cert` and `client_key` must be named together"
                        .to_string(),
                );
            }
            if net.client_cert.is_some() && net.ca.is_none() {
                problems.push(
                    "`capabilities.network.client_cert` needs a `ca` trust anchor".to_string(),
                );
            }
            if net
                .client_cert
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                problems.push("`capabilities.network.client_cert` is empty".to_string());
            }
            if net
                .client_key
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                problems.push("`capabilities.network.client_key` is empty".to_string());
            }
        }
    }
    if let Some(t) = &p.trusted {
        for (field, value) in [
            ("trusted.lock_sha256", &t.lock_sha256),
            ("trusted.library_sha256", &t.library_sha256),
        ] {
            if !is_sha256_hex(value) {
                problems.push(format!("`{field}` must be 64 hex digits, got {value:?}"));
            }
        }
        if t.exports.is_empty() {
            problems.push("`trusted.exports` is empty: pin the ABI the loader expects".to_string());
        }
        for (i, name) in t.exports.iter().enumerate() {
            if name.trim().is_empty() {
                problems.push(format!("`trusted.exports[{i}]` is empty"));
            }
        }
        if let Some(digest) = &t.descriptor_sha256 {
            if !is_sha256_hex(digest) {
                problems.push(format!(
                    "`trusted.descriptor_sha256` must be 64 hex digits, got {digest:?}"
                ));
            }
        }
        // Sorted, not hashed: this set is tiny and a hashed one made the
        // fuzz signal depend on a per-process hash seed (`fuzz/README.md`).
        let mut names = std::collections::BTreeSet::new();
        for (i, signature) in t.signatures.iter().enumerate() {
            if signature.name.trim().is_empty() {
                problems.push(format!("`trusted.signatures[{i}].name` is empty"));
            } else if !names.insert(signature.name.as_str()) {
                problems.push(format!(
                    "`trusted.signatures[{i}].name` repeats `{}`; one exact signature per export",
                    signature.name
                ));
            }
            if signature.returns.trim().is_empty() {
                problems.push(format!("`trusted.signatures[{i}].returns` is empty"));
            }
            for (j, param) in signature.params.iter().enumerate() {
                if param.trim().is_empty() {
                    problems.push(format!("`trusted.signatures[{i}].params[{j}]` is empty"));
                }
            }
        }
    }
    for (i, g) in p.grants.iter().enumerate() {
        let sym = g.symbol.trim();
        if sym.is_empty() {
            problems.push(format!("grant {i}: `symbol` is empty"));
        } else if sym != g.symbol {
            // The grant is matched against the symbol the call names and against
            // the provider's exports, both exactly: a stored leading or trailing
            // space would make the document grant a symbol that never matches,
            // which reads as a grant and behaves as none.
            problems.push(format!(
                "grant {i}: `{}` has surrounding whitespace; write `{sym}`",
                g.symbol
            ));
        } else if !(sym.starts_with("rs_") || sym.starts_with("uk_") || sym.starts_with("uz_")) {
            problems.push(format!(
                "grant {i}: `{}` is not an extern symbol (expected an rs_/uk_/uz_ prefix)",
                sym
            ));
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.into_iter().map(at).collect::<Vec<_>>().join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"{
        "schema": 1,
        "profile": "trusted-native",
        "module": {"name": "demo", "sources": ["Demo.aum"]},
        "identity": {"user": "did:unfer:alice"},
        "build": {"allowed": true, "crate": "modules/rscrate"},
        "load": {"allowed": true, "providers": ["libdemo.so"]},
        "grants": [{"symbol": "rs_demo_checksum"}],
        "trusted": {
            "lock_sha256": "0000000000000000000000000000000000000000000000000000000000000001",
            "features": [],
            "library_sha256": "0000000000000000000000000000000000000000000000000000000000000002",
            "exports": ["rs_demo_checksum"]
        }
    }"#;

    fn p() -> &'static Path {
        Path::new("example.json")
    }

    #[test]
    fn a_complete_project_parses() {
        let doc = parse(p(), BASE).expect("valid project");
        assert_eq!(doc.schema, 1);
        assert_eq!(doc.profile, Profile::TrustedNative);
        assert!(doc.build.allowed);
        assert_eq!(doc.grants.len(), 1);
        assert_eq!(
            doc.identity.as_ref().map(|i| i.user.as_str()),
            Some("did:unfer:alice")
        );
    }

    #[test]
    fn an_empty_user_identity_is_named() {
        let err = parse(p(), &BASE.replace("did:unfer:alice", "   "))
            .expect_err("an empty delegator is not an identity");
        assert!(err.contains("`identity.user` is empty"), "{err}");
    }

    #[test]
    fn an_unknown_field_is_refused_by_name() {
        let err = parse(
            p(),
            &BASE.replace("\"allowed\": true", "\"allowedd\": true"),
        )
        .expect_err("unknown field must fail");
        assert!(err.contains("build.allowedd"), "{err}");
    }

    #[test]
    fn an_unsupported_schema_version_is_named() {
        let err = parse(p(), &BASE.replace("\"schema\": 1", "\"schema\": 2"))
            .expect_err("schema 2 must fail");
        assert!(err.contains("unsupported `schema`: 2"), "{err}");
    }

    #[test]
    fn a_malformed_grant_is_named() {
        let err = parse(
            p(),
            &BASE.replace("\"rs_demo_checksum\"", "\"cargo_build\""),
        )
        .expect_err("non-extern grant must fail");
        assert!(err.contains("grant 0"), "{err}");
        assert!(err.contains("cargo_build"), "{err}");
    }

    /// U24 (fuzz finding): `validate` accepts a control character in a name
    /// because the schema does not forbid one, so the engine must render it as
    /// TOML escaping rather than Rust's `{:?}` (`\u{7f}`), which TOML refuses.
    /// A document that parses but cannot build its engine is not usable.
    #[test]
    fn a_control_character_in_a_name_still_builds_the_engine() {
        use austral_cranelift_bridge::auth::{AuthorizationEngine, Decision};
        let text = r#"{"schema":1,"profile":"dev",
            "module":{"name":"de\u007fmo","sources":["D.aum"]},
            "grants":[{"symbol":"uk_ver\u007fsion"}]}"#;
        let doc = parse(p(), text).expect("a control character is still a string");
        // The engine is built from the parsed list, not from a rendered TOML
        // document, so the exact bytes of the name and symbol are the keys.
        let engine = auth_engine(&doc).expect("an accepted document must build its engine");
        assert_eq!(
            engine.authorize("de\u{7f}mo", "Call", "uk_ver\u{7f}sion"),
            Ok(Decision::Allow)
        );
        assert_eq!(
            engine.authorize("de\u{7f}mo", "Call", "uk_version"),
            Ok(Decision::Deny)
        );
    }

    /// U24 (fuzz finding): a grant symbol with surrounding whitespace passed
    /// `validate` because only the trimmed form was prefix-checked, and was
    /// then stored untrimmed: the authorization engine and the provider-ABI
    /// pin compare the raw string, so the document granted nothing while
    /// reading as a grant. Refusing the whitespace keeps the two views equal.
    #[test]
    fn a_grant_symbol_with_surrounding_whitespace_is_refused() {
        let text = r#"{"schema":1,"profile":"dev",
            "module":{"name":"d","sources":["D.aum"]},
            "grants":[{"symbol":" uz_verify"}]}"#;
        let err = parse(p(), text).expect_err("an untrimmed grant is not a grant");
        assert!(
            err.contains("grant 0: ` uz_verify` has surrounding whitespace; write `uz_verify`"),
            "{err}"
        );
    }

    #[test]
    fn build_without_a_crate_is_refused() {
        let err = parse(
            p(),
            r#"{"schema":1,"profile":"trusted-native",
                "module":{"name":"d","sources":["D.aum"]},
                "build":{"allowed":true},"load":{"allowed":false}}"#,
        )
        .expect_err("build needs a crate");
        assert!(err.contains("`build.crate` is absent"), "{err}");
    }

    /// D09: the pin is what a build authorization is *for*, so it is not optional
    /// and it is not free-form: a wrong-length digest or an empty export list is
    /// a document error, not a weaker trust decision.
    #[test]
    fn a_build_without_a_pinned_artifact_is_refused() {
        let no_pin = r#"{"schema":1,"profile":"trusted-native",
            "module":{"name":"d","sources":["D.aum"]},
            "build":{"allowed":true,"crate":"modules/rscrate"},
            "load":{"allowed":false}}"#;
        let err = parse(p(), no_pin).expect_err("no pin must be refused");
        assert!(err.contains("`trusted` is absent"), "{err}");

        let short_digest = BASE.replace(
            "0000000000000000000000000000000000000000000000000000000000000001",
            "abc123",
        );
        let err = parse(p(), &short_digest).expect_err("a short digest must be refused");
        assert!(err.contains("trusted.lock_sha256"), "{err}");

        let no_exports = BASE.replace("\"exports\": [\"rs_demo_checksum\"]", "\"exports\": []");
        let err = parse(p(), &no_exports).expect_err("an empty export list must be refused");
        assert!(err.contains("`trusted.exports` is empty"), "{err}");
    }

    #[test]
    fn an_unknown_trusted_field_is_named() {
        let err = parse(p(), &BASE.replace("\"features\": []", "\"feature\": []"))
            .expect_err("unknown trusted field must be refused");
        assert!(err.contains("trusted.feature"), "{err}");
    }

    #[test]
    fn typed_signatures_and_a_descriptor_digest_parse() {
        let doc = BASE.replace(
            "\"exports\": [\"rs_demo_checksum\"]",
            "\"exports\": [\"rs_demo_checksum\"],\n             \"signatures\": [{\"name\": \"main\", \"params\": [], \"returns\": \"Int64\"}],\n             \"descriptor_sha256\": \"0000000000000000000000000000000000000000000000000000000000000003\"",
        );
        let parsed = parse(p(), &doc).expect("valid typed trust record");
        let trusted = parsed.trusted.expect("trusted block");
        assert_eq!(trusted.signatures.len(), 1);
        assert_eq!(trusted.signatures[0].name, "main");
        assert_eq!(trusted.signatures[0].returns, "Int64");
        assert_eq!(
            trusted.descriptor_sha256.as_deref(),
            Some("0000000000000000000000000000000000000000000000000000000000000003")
        );
    }

    #[test]
    fn a_malformed_descriptor_digest_or_repeated_signature_is_named() {
        let short = BASE.replace(
            "\"exports\": [\"rs_demo_checksum\"]",
            "\"exports\": [\"rs_demo_checksum\"], \"descriptor_sha256\": \"abc\"",
        );
        let err = parse(p(), &short).expect_err("short digest");
        assert!(err.contains("trusted.descriptor_sha256"), "{err}");

        let repeated = BASE.replace(
            "\"exports\": [\"rs_demo_checksum\"]",
            "\"exports\": [\"rs_demo_checksum\"], \"signatures\": [\n             {\"name\": \"main\", \"params\": [], \"returns\": \"Int64\"},\n             {\"name\": \"main\", \"params\": [], \"returns\": \"Int32\"}]"
        );
        let err = parse(p(), &repeated).expect_err("repeated signature");
        assert!(err.contains("repeats `main`"), "{err}");
    }

    const WITH_CAPS: &str = r#"{
        "schema": 1,
        "profile": "trusted-native",
        "module": {"name": "demo", "sources": ["Demo.aum"]},
        "capabilities": {
            "state_dir": ".state",
            "rights": "read,list",
            "roots": [
                {"path": "data", "rights": "read"},
                {"path": "cache", "rights": "read,write,create", "live_quota_bytes": 1024}
            ],
            "quota_bytes": 4096,
            "state_live_quota_bytes": 2048
        }
    }"#;

    /// U19: the document names each root's rights and the write quota, and the
    /// parsed values are exactly what the host opens handles with.
    /// The provider binding is the *call* ABI: granted `rs_*` symbols the
    /// library defines. A trusted pin the document does not grant is identity
    /// metadata, a bridge verb names no provider export, and a generated
    /// wrapper is the adapter crate's, not the provider's.
    #[test]
    fn the_declared_provider_abi_is_the_granted_rs_set_the_library_defines() {
        let document = BASE.replace(
            "\"grants\": [{\"symbol\": \"rs_demo_checksum\"}]",
            "\"grants\": [\n             {\"symbol\": \"rs_demo_checksum\"},\n             {\"symbol\": \"rs_demo_extra\"},\n             {\"symbol\": \"rs_cap_dir_open\"},\n             {\"symbol\": \"rs_demo_checksum__adapter\"}]"
        );
        let doc = parse(p(), &document).expect("document with four grants");
        let available: Vec<String> = [
            "rs_demo_checksum",
            "rs_demo_extra",
            "rs_demo_pinned_only",
            "rs_demo_checksum__adapter",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            declared_provider_abi(&doc, &available),
            vec!["rs_demo_checksum".to_string(), "rs_demo_extra".to_string()],
            "only granted, provider-defined, non-wrapper symbols are the ABI"
        );
        assert!(
            !declared_provider_abi(&doc, &available).contains(&"rs_demo_pinned_only".to_string())
        );
    }

    #[test]
    fn capability_rights_roots_and_quota_parse() {
        let doc = parse(p(), WITH_CAPS).expect("right-scoped capabilities");
        let caps = doc.capabilities.expect("capabilities block");
        assert_eq!(
            caps.state_rights().unwrap(),
            FsRights::READ.union(FsRights::LIST)
        );
        assert_eq!(caps.quota_bytes, Some(4096));
        assert_eq!(caps.state_live_quota_bytes, Some(2048));
        let roots = caps.root_grants().unwrap();
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[1].root, "cache");
        assert_eq!(
            roots[1].rights,
            FsRights::READ
                .union(FsRights::WRITE)
                .union(FsRights::CREATE)
        );
        // FS08: each root carries its own live bound; one that names none has
        // no per-root quota.
        assert_eq!(roots[0].live_quota, None);
        assert_eq!(roots[1].live_quota, Some(1024));
    }

    /// FS08: the document's live quotas are not only parsed — they reach the
    /// installed set, on the state root and on each declared root.
    #[test]
    fn the_documents_live_quotas_reach_the_installed_capability_set() {
        let doc = parse(p(), WITH_CAPS).expect("right-scoped capabilities");
        let caps = doc.capabilities.expect("capabilities block");
        let dir = std::env::temp_dir().join(format!(
            "umbrella_live_quota_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let instance = 0xffff_0000_0000_0000u64
            | (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos() as u64
                & 0x0000_ffff_ffff_ffff);
        install_capabilities("demo", &caps, &dir, instance).expect("install capabilities");
        let set = austral_cranelift_bridge::capstd_mod::caps::caps_for(instance)
            .expect("the set is installed");
        // Index 0 is the state directory; the document's `data` root becomes
        // index 1 (no live bound) and `cache` index 2 (1024 bytes).
        assert_eq!(set.root_live_usage(0), Some((0, Some(2048))));
        assert_eq!(set.root_live_usage(1), Some((0, None)));
        assert_eq!(set.root_live_usage(2), Some((0, Some(1024))));
        austral_cranelift_bridge::capstd_mod::caps::uninstall(instance);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_malformed_capability_is_named() {
        for (document, needle) in [
            (
                WITH_CAPS.replace("\"rights\": \"read\"", "\"rghts\": \"read\""),
                "capabilities.roots[0].rghts",
            ),
            (
                WITH_CAPS.replace("\"path\": \"data\"", "\"path\": \"/data\""),
                "is absolute",
            ),
            (
                WITH_CAPS.replace("\"path\": \"data\"", "\"path\": \"../data\""),
                "contains `..`",
            ),
            (
                WITH_CAPS.replace(
                    "\"rights\": \"read,write,create\"",
                    "\"rights\": \"reed\"",
                ),
                "unknown filesystem right",
            ),
            (
                WITH_CAPS.replace(
                    "\"rights\": \"read,write,create\"",
                    "\"rights\": \"\"",
                ),
                "names no right",
            ),
            (
                WITH_CAPS.replace("\"rights\": \"read,list\"", "\"rights\": \"reed\""),
                "`capabilities.rights`",
            ),
        ] {
            let error = parse(p(), &document).expect_err("malformed capability must be refused");
            assert!(error.contains(needle), "{error}");
        }
    }

    #[test]
    fn an_unknown_signature_field_is_named_in_place() {
        let doc = BASE.replace(
            "\"exports\": [\"rs_demo_checksum\"]",
            "\"exports\": [\"rs_demo_checksum\"], \"signatures\": [\n             {\"name\": \"main\", \"params\": [], \"ret\": \"Int64\"}]"
        );
        let err = parse(p(), &doc).expect_err("unknown signature field");
        assert!(err.contains("trusted.signatures[0].ret"), "{err}");
    }

    const WITH_NET: &str = r#"{
        "schema": 1,
        "profile": "trusted-native",
        "module": {"name": "netdemo", "sources": ["Net.aum"]},
        "capabilities": {
            "state_dir": ".state",
            "network": {
                "endpoints": ["127.0.0.1:8787", "*.example.com:443"],
                "allow_ips": ["127.0.0.0/8", "10.0.0.0/8"],
                "ca": "ca.pem",
                "timeout_ms": 1500
            }
        }
    }"#;

    /// U20: the project document names the endpoints, ranges, anchor and
    /// deadline, and the parsed values become the instance's dial policy.
    #[test]
    fn a_network_capability_parses_and_builds_a_policy() {
        let doc = parse(p(), WITH_NET).expect("network capability");
        let caps = doc.capabilities.expect("capabilities block");
        let net = caps.network.as_ref().expect("network block");
        assert_eq!(net.endpoints.len(), 2);
        assert_eq!(net.allow_ips.len(), 2);
        assert_eq!(net.ca.as_deref(), Some(std::path::Path::new("ca.pem")));
        assert_eq!(net.timeout_ms, Some(1500));

        // The anchor is a file, so this document-level test drops it; a policy
        // with endpoints and ranges still constructs (TLS is then refused).
        let no_anchor = WITH_NET.replace(",\n                \"ca\": \"ca.pem\"", "");
        let doc = parse(p(), &no_anchor).expect("network capability without anchor");
        let caps = doc.capabilities.expect("capabilities block");
        let policy = caps
            .net_policy(std::path::Path::new("/nonexistent"))
            .expect("policy constructs")
            .expect("network block grants a policy");
        assert_eq!(policy.endpoints().len(), 2);
        assert!(policy.approves_endpoint("127.0.0.1", 8787));
        assert!(policy.approves_endpoint("api.example.com", 443));
        assert!(!policy.approves_endpoint("example.com", 443));
        assert!(policy.approves_address("10.1.2.3".parse().unwrap()));
        assert!(!policy.approves_address("192.0.2.1".parse().unwrap()));
    }

    #[test]
    fn a_malformed_network_capability_is_named_by_field() {
        for (document, needle) in [
            (
                WITH_NET.replace("\"endpoints\"", "\"endpoint\""),
                "capabilities.network.endpoint",
            ),
            (
                WITH_NET.replace("\"127.0.0.1:8787\"", "\"127.0.0.1:notaport\""),
                "capabilities.network.endpoints[0]",
            ),
            (
                WITH_NET.replace("\"10.0.0.0/8\"", "\"10.0.0.0/33\""),
                "capabilities.network.allow_ips[1]",
            ),
            (
                WITH_NET.replace(
                    "\"endpoints\": [\"127.0.0.1:8787\", \"*.example.com:443\"]",
                    "\"endpoints\": []",
                ),
                "`capabilities.network.endpoints` is empty",
            ),
            (
                WITH_NET.replace(
                    "\"allow_ips\": [\"127.0.0.0/8\", \"10.0.0.0/8\"]",
                    "\"allow_ips\": []",
                ),
                "`capabilities.network.allow_ips` is empty",
            ),
            (
                WITH_NET.replace("\"timeout_ms\": 1500", "\"timeout_ms\": 0"),
                "`capabilities.network.timeout_ms` is 0",
            ),
            (
                WITH_NET.replace("\"ca\": \"ca.pem\"", "\"ca\": \"\""),
                "`capabilities.network.ca` is empty",
            ),
        ] {
            let error = parse(p(), &document).expect_err("malformed network capability");
            assert!(error.contains(needle), "{error}");
        }
    }

    /// U23: mTLS client identity fields are strict and paired: one without the
    /// other, an empty path, or a client identity without a trust anchor all
    /// fail by field, never by silently dropping the identity.
    #[test]
    fn a_network_client_identity_is_paired_and_needs_an_anchor() {
        let both = WITH_NET.replace(
            "\"ca\": \"ca.pem\"",
            "\"ca\": \"ca.pem\", \"client_cert\": \"client.der\", \"client_key\": \"client.key\"",
        );
        let doc = parse(p(), &both).expect("paired client identity parses");
        let net = doc
            .capabilities
            .as_ref()
            .and_then(|caps| caps.network.as_ref())
            .expect("network block");
        assert_eq!(net.client_cert.as_deref(), Some(std::path::Path::new("client.der")));
        assert_eq!(net.client_key.as_deref(), Some(std::path::Path::new("client.key")));
        assert!(parse(p(), WITH_NET).expect("plain network block").capabilities.is_some());

        let lone_cert = WITH_NET.replace(
            "\"ca\": \"ca.pem\"",
            "\"ca\": \"ca.pem\", \"client_cert\": \"client.der\"",
        );
        let error = parse(p(), &lone_cert).expect_err("lone client cert");
        assert!(
            error.contains("`capabilities.network.client_cert` and `client_key` must be named together"),
            "{error}"
        );
        let no_anchor = WITH_NET
            .replace("\"ca\": \"ca.pem\",", "")
            .replace(
                "\"allow_ips\": [\"127.0.0.0/8\", \"10.0.0.0/8\"],",
                "\"allow_ips\": [\"127.0.0.0/8\", \"10.0.0.0/8\"], \"client_cert\": \"client.der\", \"client_key\": \"client.key\",",
            );
        let error = parse(p(), &no_anchor).expect_err("client identity without anchor");
        assert!(
            error.contains("`capabilities.network.client_cert` needs a `ca` trust anchor"),
            "{error}"
        );
        let empty_cert = WITH_NET.replace(
            "\"ca\": \"ca.pem\"",
            "\"ca\": \"ca.pem\", \"client_cert\": \"\", \"client_key\": \"client.key\"",
        );
        let error = parse(p(), &empty_cert).expect_err("empty client cert path");
        assert!(error.contains("`capabilities.network.client_cert` is empty"), "{error}");
    }

    /// U26: a `compile` block is the hardened profile's request. It is part of
    /// the strict schema (unknown fields named by section) and it converts to
    /// the single posture the front-end and its cache key take.
    #[test]
    fn a_compile_block_requests_the_hardening_posture() {
        let text = BASE.replace(
            "\"grants\"",
            "\"compile\": {\"sandbox\": true, \"totality\": true, \
             \"lfi_allow\": [\"uk_version\", \"uz_verify\"], \"lfi_deny\": [\"au_abort\"]},\n        \"grants\"",
        );
        let doc = parse(p(), &text).expect("a compile block is part of the schema");
        let hardening = doc.hardening();
        assert!(hardening.sandbox);
        assert!(hardening.totality);
        // The compiler reads one colon-separated variable, so the list is
        // joined exactly once, here.
        assert_eq!(hardening.allow.as_deref(), Some("uk_version:uz_verify"));
        assert_eq!(hardening.deny.as_deref(), Some("au_abort"));
    }

    #[test]
    fn a_document_without_a_compile_block_is_unhardened() {
        let doc = parse(p(), BASE).expect("valid");
        let hardening = doc.hardening();
        assert!(!hardening.sandbox, "a missing block must not request checked memory");
        assert!(!hardening.totality, "a missing block must not request the totality pass");
    }

    #[test]
    fn an_empty_or_separator_bearing_policy_name_is_refused() {
        for (literal, needle) in [
            ("\"\"", "`compile.lfi_allow[0]` is empty"),
            ("\"uk_a:uk_b\"", "must be one call name"),
        ] {
            let text = BASE.replace(
                "\"grants\"",
                &format!("\"compile\": {{\"lfi_allow\": [{literal}]}},\n        \"grants\""),
            );
            let error = parse(p(), &text).expect_err("a malformed policy name must fail");
            assert!(error.contains(needle), "{error}");
        }
    }

    #[test]
    fn an_unknown_compile_field_is_refused_by_section() {
        let text = BASE.replace(
            "\"grants\"",
            "\"compile\": {\"sandboxx\": true},\n        \"grants\"",
        );
        let error = parse(p(), &text).expect_err("unknown field must fail");
        assert!(error.contains("compile.sandboxx"), "{error}");
    }
}
