//! D24 item 2 — evidence classes and the unbound-field gate.
//!
//! The signed *payload* is `umbrella --emit-bundle-manifest`'s canonical
//! document. This module is the semantic gate over it: the signature in
//! [`crate::claim`] says who wrote the bytes, and this says what those bytes
//! are allowed to claim.
//!
//! Three rules give the gate its meaning:
//!
//! * **Every measured field has an evidence class.** One of the four D24
//!   classes — runtime-tested, finite-trace-certified, symbolic-invariant-
//!   proved or model-refinement-proved — names how strongly a field is known.
//!   A field with no entry is corrupt, not "implicitly runtime-tested".
//! * **Every measured field has the declared shape.** A field present with the
//!   wrong type or a malformed digest is corrupt, not evidence; a mutation of
//!   one field is refused by the shape gate before its class is trusted.
//! * **A digest is identity, not semantics.** The classes rank how a claim
//!   was established, not what it proves; `runtime-tested` still says only
//!   that a run measured these bytes.
//! * **Silence is not evidence.** A field the emitter could not measure must
//!   be named in `unbound`; the measured set and the unbound set together
//!   cover the D24 vocabulary exactly once, so no field can be both claimed
//!   and omitted, and no new field can appear without this gate being told.
//!
//! A model-refinement-proved claim additionally names its seams: the
//! substitution count for each `f = fImpl`, the empty-grep for
//! `implemented_by`/`@[extern]`/`native_decide`/`unsafe`, and the trusted
//! Rust-to-model mirror. Without those three a refinement claim is refused.

use serde_json::Value;
use std::fmt;

/// The payload format this gate reads.
pub const PAYLOAD_FORMAT: &str = "umbrella-bundle/2";

/// The payload a package *channel* signs: which packs and which versions a
/// mirror holds. It has no modules, profiles or evidence classes, so it is its
/// own format rather than a bundle manifest with empty fields — a class
/// describes how strongly a claim was established, and a directory listing has
/// nothing to establish beyond "the signer published these names".
pub const CHANNEL_PAYLOAD_FORMAT: &str = "suzuri-channel/1";

/// Fields the emitter measures and must classify.
pub const CLAIM_FIELDS: [&str; 10] = [
    "module", "profile", "schema", "sources", "features", "grants", "cps", "provider", "adapters",
    "exports",
];

/// D24 fields the current emitter does not measure. They are named in the
/// payload rather than omitted, and cannot also carry an evidence entry.
pub const UNBOUND_FIELDS: [&str; 5] = [
    "approved_statements",
    "object_capture_sha256",
    "policy_epoch",
    "proof_artifacts",
    "theory",
];

/// The four D24 evidence classes, ordered weakest to strongest. The order is
/// the comparison [`PayloadRequirements`] uses: a required class is a floor,
/// not an exact match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EvidenceClass {
    RuntimeTested,
    FiniteTraceCertified,
    SymbolicInvariantProved,
    ModelRefinementProved,
}

impl EvidenceClass {
    /// Parse the exact spelling the payload uses.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "runtime-tested" => Some(Self::RuntimeTested),
            "finite-trace-certified" => Some(Self::FiniteTraceCertified),
            "symbolic-invariant-proved" => Some(Self::SymbolicInvariantProved),
            "model-refinement-proved" => Some(Self::ModelRefinementProved),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeTested => "runtime-tested",
            Self::FiniteTraceCertified => "finite-trace-certified",
            Self::SymbolicInvariantProved => "symbolic-invariant-proved",
            Self::ModelRefinementProved => "model-refinement-proved",
        }
    }
}

impl fmt::Display for EvidenceClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a deployment requires of the payload besides a valid signature.
///
/// An empty requirement checks structure only. A named field requirement is a
/// class floor: a lower class, or a field the payload calls `unbound`, is a
/// refusal, never a downgrade.
#[derive(Debug, Clone, Default)]
pub struct PayloadRequirements<'a> {
    pub required: &'a [(&'a str, EvidenceClass)],
}

impl<'a> PayloadRequirements<'a> {
    /// Require `field` at least at `class`.
    pub fn at_least(required: &'a [(&'a str, EvidenceClass)]) -> Self {
        PayloadRequirements { required }
    }
}

/// A claim the gate cannot accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadError {
    /// Not a JSON object, or a field has the wrong shape.
    Corrupt(String),
    /// A payload written for another format.
    UnsupportedFormat(String),
    /// The payload claims a signature of its own; the envelope is the only
    /// signature a deployment may trust.
    SelfSigned(String),
    /// A measured field has no evidence entry, or an entry names an unknown
    /// field.
    MissingEvidence(String),
    /// The class spelling is not one of the four D24 classes.
    UnknownClass { field: String, class: String },
    /// A refinement claim does not name its seams.
    MissingSeams(String),
    /// The `unbound` list is absent, unsorted, duplicated, or names a field
    /// outside the D24 vocabulary.
    BadUnbound(String),
    /// A field is both claimed and unbound, or neither.
    Coverage(String),
    /// A deployment requirement is not met.
    Requirement {
        field: String,
        required: EvidenceClass,
        found: String,
    },
}

impl fmt::Display for PayloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PayloadError::Corrupt(what) => write!(f, "corrupt bundle payload: {what}"),
            PayloadError::UnsupportedFormat(what) => {
                write!(f, "unsupported bundle payload format: {what}")
            }
            PayloadError::SelfSigned(what) => write!(f, "bundle payload claims a signature: {what}"),
            PayloadError::MissingEvidence(what) => {
                write!(f, "bundle payload evidence is incomplete: {what}")
            }
            PayloadError::UnknownClass { field, class } => write!(
                f,
                "claim `{field}` names evidence class `{class}`, which is not one of the four \
                 D24 classes"
            ),
            PayloadError::MissingSeams(what) => {
                write!(f, "model-refinement claim does not name its seams: {what}")
            }
            PayloadError::BadUnbound(what) => write!(f, "bundle payload `unbound` is invalid: {what}"),
            PayloadError::Coverage(what) => {
                write!(f, "bundle payload field coverage is wrong: {what}")
            }
            PayloadError::Requirement {
                field,
                required,
                found,
            } => write!(
                f,
                "claim `{field}` requires evidence class `{required}`, but the payload has `{found}`"
            ),
        }
    }
}

impl std::error::Error for PayloadError {}

/// One parsed claim: the field, its class and the assumptions/gaps the emitter
/// named. `seams` is present only for a model-refinement claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimEvidence {
    pub field: String,
    pub class: EvidenceClass,
    pub assumptions: Vec<String>,
    pub gaps: Vec<String>,
    pub seams: Option<RefinementSeams>,
}

/// The three seams a model-refinement claim must name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefinementSeams {
    /// How many `f = fImpl` substitutions the refinement performed.
    pub substitutions: u64,
    /// The grep that found no `implemented_by`/`@[extern]`/`native_decide`/
    /// `unsafe`.
    pub empty_grep: Vec<String>,
    /// The trusted mirror from Rust to the model.
    pub mirror: String,
}

/// A payload that passed the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadSummary {
    pub format: String,
    pub claims: Vec<ClaimEvidence>,
    pub unbound: Vec<String>,
    /// The bundle's CPS digest (64 lowercase hex), present only for a bundle
    /// payload. A deployment compares it with the deployed `.avm` cell's
    /// derivation hash (D24 artifact binding).
    pub cps_sha256: Option<String>,
    /// Present only for a channel payload, which carries no evidence classes.
    pub channel: Option<ChannelSummary>,
}

/// One published package name and every manifest id under it, in the order the
/// payload listed them (sorted, as the gate requires).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPackage {
    pub name: String,
    pub manifests: Vec<String>,
}

/// What a channel snapshot asserts: its packs and its name index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSummary {
    pub channel: String,
    pub packs: Vec<String>,
    pub packages: Vec<ChannelPackage>,
}

const EMPTY_GREP_TOKENS: [&str; 4] = ["implemented_by", "@[extern]", "native_decide", "unsafe"];

fn object<'a>(
    value: &'a Value,
    what: &str,
) -> Result<&'a serde_json::Map<String, Value>, PayloadError> {
    value
        .as_object()
        .ok_or_else(|| PayloadError::Corrupt(format!("{what} is not an object")))
}

fn strings(value: &Value, what: &str) -> Result<Vec<String>, PayloadError> {
    let array = value
        .as_array()
        .ok_or_else(|| PayloadError::Corrupt(format!("{what} is not an array")))?;
    let mut out = Vec::with_capacity(array.len());
    for item in array {
        out.push(
            item.as_str()
                .ok_or_else(|| PayloadError::Corrupt(format!("{what} holds a non-string")))?
                .to_string(),
        );
    }
    Ok(out)
}

/// A 64-character lowercase hex digest, the only spelling the emitter and
/// the gate share; uppercase or truncated digests are different bytes.
fn digest_text(value: &Value, what: &str) -> Result<(), PayloadError> {
    let Some(text) = value.as_str() else {
        return Err(PayloadError::Corrupt(format!("{what} is not a string")));
    };
    if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(PayloadError::Corrupt(format!(
            "`{what}` holds `{text}`, which is not a 64-character lowercase hex digest"
        )));
    }
    Ok(())
}

fn non_empty_string(value: &Value, what: &str) -> Result<(), PayloadError> {
    match value.as_str() {
        Some(s) if !s.is_empty() => Ok(()),
        Some(_) => Err(PayloadError::Corrupt(format!("`{what}` must not be empty"))),
        None => Err(PayloadError::Corrupt(format!("`{what}` must be a string"))),
    }
}

fn unsigned(value: &Value, what: &str) -> Result<(), PayloadError> {
    if value.as_u64().is_some() {
        Ok(())
    } else {
        Err(PayloadError::Corrupt(format!(
            "`{what}` must be an unsigned integer"
        )))
    }
}

fn sorted_unique_strings(value: &Value, what: &str) -> Result<(), PayloadError> {
    let list = strings(value, what)?;
    let mut sorted = list.clone();
    sorted.sort();
    sorted.dedup();
    if sorted != list {
        return Err(PayloadError::Corrupt(format!(
            "`{what}` must be sorted and free of duplicates"
        )));
    }
    Ok(())
}

fn exact_keys(
    value: &Value,
    what: &str,
    keys: &[&str],
) -> Result<serde_json::Map<String, Value>, PayloadError> {
    let map = object(value, what)?.clone();
    for key in map.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(PayloadError::Corrupt(format!(
                "{what} has unknown field `{key}`"
            )));
        }
    }
    for key in keys {
        if !map.contains_key(*key) {
            return Err(PayloadError::Corrupt(format!(
                "{what} has no `{key}` field"
            )));
        }
    }
    Ok(map)
}

/// D24 item 3: one field at a time must carry the declared shape. The
/// signature says who signed the bytes; this says the bytes are the kind of
/// claim each field's evidence class is allowed to describe.
fn validate_fields(root: &serde_json::Map<String, Value>) -> Result<(), PayloadError> {
    let known = [
        "format",
        "schema",
        "profile",
        "module",
        "sources",
        "features",
        "grants",
        "cps",
        "provider",
        "adapters",
        "exports",
        "evidence",
        "signing",
        "unbound",
    ];
    for key in root.keys() {
        if !known.contains(&key.as_str()) {
            return Err(PayloadError::Corrupt(format!(
                "payload has unknown field `{key}`"
            )));
        }
    }
    non_empty_string(
        root.get("module")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `module`".into()))?,
        "module",
    )?;
    non_empty_string(
        root.get("profile")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `profile`".into()))?,
        "profile",
    )?;
    unsigned(
        root.get("schema")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `schema`".into()))?,
        "schema",
    )?;

    let sources = root
        .get("sources")
        .ok_or_else(|| PayloadError::Corrupt("payload has no `sources`".into()))?
        .as_array()
        .ok_or_else(|| PayloadError::Corrupt("sources is not an array".into()))?;
    let mut paths: Vec<String> = Vec::with_capacity(sources.len());
    for (index, source) in sources.iter().enumerate() {
        let what = format!("sources[{index}]");
        let source = exact_keys(source, &what, &["path", "sha256"])?;
        non_empty_string(&source["path"], &format!("{what}.path"))?;
        digest_text(&source["sha256"], &format!("{what}.sha256"))?;
        paths.push(source["path"].as_str().expect("checked string").to_string());
    }
    let mut sorted_paths = paths.clone();
    sorted_paths.sort();
    sorted_paths.dedup();
    if sorted_paths != paths {
        return Err(PayloadError::Corrupt(
            "sources must be sorted by path and free of duplicates".into(),
        ));
    }

    sorted_unique_strings(
        root.get("features")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `features`".into()))?,
        "features",
    )?;
    sorted_unique_strings(
        root.get("grants")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `grants`".into()))?,
        "grants",
    )?;

    let cps = exact_keys(
        root.get("cps")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `cps`".into()))?,
        "cps",
        &["sha256", "bytes"],
    )?;
    digest_text(&cps["sha256"], "cps.sha256")?;
    unsigned(&cps["bytes"], "cps.bytes")?;

    let provider = exact_keys(
        root.get("provider")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `provider`".into()))?,
        "provider",
        &["sha256", "needed", "scalar_abi"],
    )?;
    digest_text(&provider["sha256"], "provider.sha256")?;
    sorted_unique_strings(&provider["needed"], "provider.needed")?;
    unsigned(&provider["scalar_abi"], "provider.scalar_abi")?;

    let adapters = exact_keys(
        root.get("adapters")
            .ok_or_else(|| PayloadError::Corrupt("payload has no `adapters`".into()))?,
        "adapters",
        &["descriptor_sha256"],
    )?;
    digest_text(&adapters["descriptor_sha256"], "adapters.descriptor_sha256")?;

    let exports = root
        .get("exports")
        .ok_or_else(|| PayloadError::Corrupt("payload has no `exports`".into()))?
        .as_array()
        .ok_or_else(|| PayloadError::Corrupt("exports is not an array".into()))?;
    let mut names: Vec<String> = Vec::with_capacity(exports.len());
    for (index, export) in exports.iter().enumerate() {
        let what = format!("exports[{index}]");
        let export = exact_keys(export, &what, &["name", "params", "returns"])?;
        non_empty_string(&export["name"], &format!("{what}.name"))?;
        strings(&export["params"], &format!("{what}.params"))?;
        non_empty_string(&export["returns"], &format!("{what}.returns"))?;
        names.push(export["name"].as_str().expect("checked string").to_string());
    }
    let mut sorted_names = names.clone();
    sorted_names.sort();
    sorted_names.dedup();
    if sorted_names != names {
        return Err(PayloadError::Corrupt(
            "exports must be sorted by name and free of duplicates".into(),
        ));
    }
    Ok(())
}

/// Verify the payload's evidence and `unbound` structure, and any required
/// class floors. Call this only on bytes the signature gate already accepted:
/// the two checks answer different questions.
pub fn verify_payload(
    payload: &[u8],
    requirements: &PayloadRequirements<'_>,
) -> Result<PayloadSummary, PayloadError> {
    let value: Value = serde_json::from_slice(payload)
        .map_err(|e| PayloadError::Corrupt(format!("not JSON: {e}")))?;
    let root = object(&value, "payload")?;

    let format = root
        .get("format")
        .and_then(Value::as_str)
        .ok_or_else(|| PayloadError::Corrupt("payload has no `format`".into()))?;
    if format == CHANNEL_PAYLOAD_FORMAT {
        // A channel snapshot has no evidence vocabulary, so a required class
        // cannot be met by one; saying so beats reporting the field absent.
        if let Some((field, required)) = requirements.required.first() {
            return Err(PayloadError::Requirement {
                field: field.to_string(),
                required: *required,
                found: "a channel payload carries no evidence classes".into(),
            });
        }
        return Ok(PayloadSummary {
            format: format.to_string(),
            claims: Vec::new(),
            unbound: Vec::new(),
            cps_sha256: None,
            channel: Some(parse_channel(root)?),
        });
    }
    if format != PAYLOAD_FORMAT {
        return Err(PayloadError::UnsupportedFormat(format.to_string()));
    }

    // The payload must not claim a signature. The envelope is the signature;
    // a `signed: true` payload would be asserting a second, unchecked one.
    let signing = root
        .get("signing")
        .ok_or_else(|| PayloadError::Corrupt("payload has no `signing` object".into()))?;
    let signing = object(signing, "signing")?;
    match signing.get("signed").and_then(Value::as_bool) {
        Some(false) => {}
        Some(true) => {
            return Err(PayloadError::SelfSigned(
                "`signing.signed` is true in the payload; only the envelope signature counts"
                    .into(),
            ))
        }
        None => {
            return Err(PayloadError::Corrupt(
                "`signing.signed` is missing or not a boolean".into(),
            ))
        }
    }

    // `unbound`: exactly the D24 fields this payload does not measure, sorted
    // and unique. An unknown name is a typo or a field the gate has not been
    // told about; either way it cannot be silently ignored.
    let unbound_raw = root
        .get("unbound")
        .ok_or_else(|| PayloadError::BadUnbound("no `unbound` array".into()))?;
    let unbound = strings(unbound_raw, "unbound")?;
    for name in &unbound {
        if !UNBOUND_FIELDS.contains(&name.as_str()) {
            return Err(PayloadError::BadUnbound(format!(
                "`{name}` is not a D24 unbound field (known: {})",
                UNBOUND_FIELDS.join(", ")
            )));
        }
    }
    let sorted = {
        let mut copy = unbound.clone();
        copy.sort();
        copy.dedup();
        copy
    };
    if sorted.len() != unbound.len() || sorted != unbound {
        return Err(PayloadError::BadUnbound(
            "the list must be sorted and free of duplicates".into(),
        ));
    }
    if unbound.len() != UNBOUND_FIELDS.len() {
        return Err(PayloadError::BadUnbound(format!(
            "the payload lists {} unbound field(s), this format has {}",
            unbound.len(),
            UNBOUND_FIELDS.len()
        )));
    }

    let evidence = root
        .get("evidence")
        .ok_or_else(|| PayloadError::MissingEvidence("payload has no `evidence` object".into()))?;
    let evidence = object(evidence, "evidence")?;
    for name in evidence.keys() {
        if UNBOUND_FIELDS.contains(&name.as_str()) {
            return Err(PayloadError::Coverage(format!(
                "`{name}` is both unbound and carries evidence"
            )));
        }
    }
    let mut claims = Vec::with_capacity(CLAIM_FIELDS.len());
    for field in CLAIM_FIELDS {
        // A class describes a claim the payload actually makes; evidence for
        // an absent field is a claim about nothing.
        if !root.contains_key(field) {
            return Err(PayloadError::MissingEvidence(format!(
                "payload has no `{field}` field to carry evidence for"
            )));
        }
        let entry = evidence
            .get(field)
            .ok_or_else(|| PayloadError::MissingEvidence(format!("no evidence for `{field}`")))?;
        let entry = object(entry, field)?;
        let class_name = entry
            .get("class")
            .and_then(Value::as_str)
            .ok_or_else(|| PayloadError::Corrupt(format!("`{field}` has no class")))?;
        let class = EvidenceClass::parse(class_name).ok_or_else(|| PayloadError::UnknownClass {
            field: field.to_string(),
            class: class_name.to_string(),
        })?;
        let assumptions = strings(
            entry
                .get("assumptions")
                .ok_or_else(|| PayloadError::Corrupt(format!("`{field}` has no assumptions")))?,
            &format!("{field}.assumptions"),
        )?;
        if assumptions.is_empty() {
            return Err(PayloadError::MissingEvidence(format!(
                "`{field}` names no assumption; every class is conditional on something"
            )));
        }
        let gaps = strings(
            entry
                .get("gaps")
                .ok_or_else(|| PayloadError::Corrupt(format!("`{field}` has no gaps")))?,
            &format!("{field}.gaps"),
        )?;
        let seams = if class == EvidenceClass::ModelRefinementProved {
            Some(parse_seams(field, entry)?)
        } else {
            None
        };
        claims.push(ClaimEvidence {
            field: field.to_string(),
            class,
            assumptions,
            gaps,
            seams,
        });
    }
    if evidence.len() != CLAIM_FIELDS.len() {
        let extra: Vec<&str> = evidence
            .keys()
            .map(String::as_str)
            .filter(|k| !CLAIM_FIELDS.contains(k))
            .collect();
        return Err(PayloadError::MissingEvidence(format!(
            "evidence names unknown field(s): {extra:?}"
        )));
    }

    // D24 item 3: each measured field carries the declared shape, and no
    // unknown root field can appear without the gate being told.
    validate_fields(root)?;

    for (field, required) in requirements.required {
        if unbound.contains(&field.to_string()) {
            return Err(PayloadError::Requirement {
                field: field.to_string(),
                required: *required,
                found: "unbound".into(),
            });
        }
        let claim = claims
            .iter()
            .find(|c| c.field == *field)
            .ok_or_else(|| PayloadError::Corrupt(format!("required field `{field}` is absent")))?;
        if claim.class < *required {
            return Err(PayloadError::Requirement {
                field: field.to_string(),
                required: *required,
                found: claim.class.to_string(),
            });
        }
    }

    let cps_sha256 = root
        .get("cps")
        .and_then(|cps| cps.get("sha256"))
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(PayloadSummary {
        format: format.to_string(),
        claims,
        unbound,
        cps_sha256,
        channel: None,
    })
}

/// A published digest list: exactly 64 lowercase hex characters each, sorted
/// and free of duplicates, so two publishers cannot describe one snapshot two
/// ways and the bytes stay comparable as text.
fn digest_strings(value: &Value, what: &str) -> Result<Vec<String>, PayloadError> {
    let list = strings(value, what)?;
    for digest in &list {
        if digest.len() != 64 || !digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(PayloadError::Corrupt(format!(
                "{what} holds `{digest}`, which is not a 64-character lowercase hex digest"
            )));
        }
    }
    let mut sorted = list.clone();
    sorted.sort();
    sorted.dedup();
    if sorted != list {
        return Err(PayloadError::Corrupt(format!(
            "{what} must be sorted and free of duplicates"
        )));
    }
    Ok(list)
}

/// The channel payload's own gate: a name, its packs, and a name index, each
/// strict about order so the signed bytes mean one thing.
fn parse_channel(root: &serde_json::Map<String, Value>) -> Result<ChannelSummary, PayloadError> {
    let channel = root
        .get("channel")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty() && !name.contains('/'))
        .ok_or_else(|| {
            PayloadError::Corrupt("channel payload has no single-component `channel` name".into())
        })?;
    let packs = digest_strings(
        root.get("packs")
            .ok_or_else(|| PayloadError::Corrupt("channel payload has no `packs` array".into()))?,
        "packs",
    )?;
    let entries = root
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| PayloadError::Corrupt("channel payload has no `packages` array".into()))?;
    let mut packages = Vec::with_capacity(entries.len());
    for entry in entries {
        let entry = object(entry, "packages entry")?;
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| {
                !name.is_empty() && *name != "." && *name != ".." && !name.contains('/')
            })
            .ok_or_else(|| {
                PayloadError::Corrupt("packages entry has no single-component `name`".into())
            })?;
        let manifests = digest_strings(
            entry.get("manifests").ok_or_else(|| {
                PayloadError::Corrupt(format!("package `{name}` has no `manifests` array"))
            })?,
            &format!("package `{name}` manifests"),
        )?;
        if manifests.is_empty() {
            return Err(PayloadError::Corrupt(format!(
                "package `{name}` lists no manifest"
            )));
        }
        packages.push(ChannelPackage {
            name: name.to_string(),
            manifests,
        });
    }
    let mut names = packages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    if names.len() != packages.len() || packages.windows(2).any(|pair| pair[0].name > pair[1].name) {
        return Err(PayloadError::Corrupt(
            "`packages` must name each package once, in name order".into(),
        ));
    }
    Ok(ChannelSummary {
        channel: channel.to_string(),
        packs,
        packages,
    })
}

fn parse_seams(
    field: &str,
    entry: &serde_json::Map<String, Value>,
) -> Result<RefinementSeams, PayloadError> {
    let seams = entry
        .get("seams")
        .ok_or_else(|| PayloadError::MissingSeams(format!("`{field}` has no `seams` object")))?;
    let seams = object(seams, &format!("{field}.seams"))?;
    let substitutions = seams
        .get("substitutions")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            PayloadError::MissingSeams(format!("`{field}` must name a non-zero substitution count"))
        })?;
    let empty_grep = strings(
        seams
            .get("empty_grep")
            .ok_or_else(|| PayloadError::MissingSeams(format!("`{field}` has no empty_grep")))?,
        &format!("{field}.seams.empty_grep"),
    )?;
    for token in EMPTY_GREP_TOKENS {
        if !empty_grep.iter().any(|t| t == token) {
            return Err(PayloadError::MissingSeams(format!(
                "`{field}` empty_grep does not cover `{token}`"
            )));
        }
    }
    let mirror = seams
        .get("mirror")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            PayloadError::MissingSeams(format!("`{field}` must name the trusted mirror"))
        })?;
    Ok(RefinementSeams {
        substitutions,
        empty_grep,
        mirror: mirror.to_string(),
    })
}

#[cfg(test)]
mod tests;
