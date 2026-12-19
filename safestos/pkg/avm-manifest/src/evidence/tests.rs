use super::*;
use serde_json::json;

fn payload() -> serde_json::Value {
    let mut evidence = serde_json::Map::new();
    for field in CLAIM_FIELDS {
        evidence.insert(
            field.to_string(),
            json!({
                "class": "runtime-tested",
                "assumptions": ["the values are measured from the bytes this run read"],
                "gaps": [],
            }),
        );
    }
    json!({
        "format": PAYLOAD_FORMAT,
        "schema": 1,
        "profile": "trusted-native",
        "module": "evidence-fixture",
        "sources": [{
            "path": "EvidenceFixture.aum",
            "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
        }],
        "features": [],
        "grants": ["rs_demo"],
        "cps": {
            "sha256": "2222222222222222222222222222222222222222222222222222222222222222",
            "bytes": 128,
        },
        "provider": {
            "sha256": "3333333333333333333333333333333333333333333333333333333333333333",
            "needed": ["libc.so.6"],
            "scalar_abi": 1,
        },
        "adapters": {
            "descriptor_sha256": "4444444444444444444444444444444444444444444444444444444444444444",
        },
        "exports": [{"name": "demo", "params": [], "returns": "Int64"}],
        "signing": {"format": "avm-manifest", "signed": false},
        "evidence": evidence,
        "unbound": UNBOUND_FIELDS,
    })
}

fn bytes(value: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("serializable")
}

fn check(value: &serde_json::Value) -> Result<PayloadSummary, PayloadError> {
    verify_payload(&bytes(value), &PayloadRequirements::default())
}

#[test]
fn a_well_formed_payload_names_all_ten_claims_and_five_gaps() {
    let summary = check(&payload()).expect("the canonical shape passes");
    assert_eq!(summary.format, PAYLOAD_FORMAT);
    assert_eq!(summary.claims.len(), CLAIM_FIELDS.len());
    assert_eq!(summary.unbound, UNBOUND_FIELDS.to_vec());
    assert!(summary
        .claims
        .iter()
        .all(|c| c.class == EvidenceClass::RuntimeTested));
    assert!(summary.claims.iter().all(|c| c.seams.is_none()));
}

#[test]
fn a_malformed_measured_field_is_refused_before_its_class_is_trusted() {
    let cases: Vec<(&str, Box<dyn Fn(&mut serde_json::Value)>, &str)> = vec![
        (
            "module",
            Box::new(|value| value["module"] = json!("")),
            "`module` must not be empty",
        ),
        (
            "profile",
            Box::new(|value| value["profile"] = json!(7)),
            "`profile` must be a string",
        ),
        (
            "schema",
            Box::new(|value| value["schema"] = json!("1")),
            "`schema` must be an unsigned integer",
        ),
        (
            "sources",
            Box::new(|value| {
                value["sources"][0]["sha256"] = json!("ABCD")
            }),
            "sources[0].sha256",
        ),
        (
            "features",
            Box::new(|value| value["features"] = json!(["b", "a"])),
            "`features` must be sorted",
        ),
        (
            "grants",
            Box::new(|value| value["grants"] = json!([1])),
            "grants holds a non-string",
        ),
        (
            "cps",
            Box::new(|value| value["cps"]["bytes"] = json!(-1)),
            "`cps.bytes` must be an unsigned integer",
        ),
        (
            "provider",
            Box::new(|value| value["provider"]["needed"] = json!(["z.so", "a.so"])),
            "`provider.needed` must be sorted",
        ),
        (
            "adapters",
            Box::new(|value| value["adapters"]["descriptor_sha256"] = json!("D")),
            "adapters.descriptor_sha256",
        ),
        (
            "exports",
            Box::new(|value| value["exports"][0]["name"] = json!("")),
            "`exports[0].name` must not be empty",
        ),
        (
            "unknown-field",
            Box::new(|value| value["runtime_version"] = json!("1")),
            "unknown field `runtime_version`",
        ),
    ];
    for (field, mutate, needle) in cases {
        let mut value = payload();
        mutate(&mut value);
        let err = check(&value).expect_err("a malformed field must be refused");
        assert!(
            matches!(err, PayloadError::Corrupt(_)),
            "{field}: expected Corrupt, got {err}"
        );
        assert!(err.to_string().contains(needle), "{field}: {err}");
    }
}

#[test]
fn the_four_classes_parse_and_rank_weakest_to_strongest() {
    let names = [
        (EvidenceClass::RuntimeTested, "runtime-tested"),
        (
            EvidenceClass::FiniteTraceCertified,
            "finite-trace-certified",
        ),
        (
            EvidenceClass::SymbolicInvariantProved,
            "symbolic-invariant-proved",
        ),
        (
            EvidenceClass::ModelRefinementProved,
            "model-refinement-proved",
        ),
    ];
    for (class, name) in names {
        assert_eq!(EvidenceClass::parse(name), Some(class));
        assert_eq!(class.as_str(), name);
    }
    assert!(EvidenceClass::RuntimeTested < EvidenceClass::FiniteTraceCertified);
    assert!(EvidenceClass::FiniteTraceCertified < EvidenceClass::SymbolicInvariantProved);
    assert!(EvidenceClass::SymbolicInvariantProved < EvidenceClass::ModelRefinementProved);
}

#[test]
fn an_unknown_class_is_refused_rather_than_rounded() {
    let mut value = payload();
    value["evidence"]["cps"]["class"] = json!("probably-fine");
    let err = check(&value).expect_err("unknown class must be refused");
    assert!(matches!(err, PayloadError::UnknownClass { .. }), "{err}");
    assert!(err.to_string().contains("probably-fine"), "{err}");
}

#[test]
fn a_missing_evidence_entry_is_refused() {
    let mut value = payload();
    value["evidence"]
        .as_object_mut()
        .unwrap()
        .remove("provider");
    let err = check(&value).expect_err("silence must not pass as evidence");
    assert!(matches!(err, PayloadError::MissingEvidence(_)), "{err}");
    assert!(err.to_string().contains("provider"), "{err}");
}

#[test]
fn an_extra_evidence_field_is_refused() {
    let mut value = payload();
    value["evidence"]["theory"] = json!({
        "class": "runtime-tested",
        "assumptions": [],
        "gaps": [],
    });
    let err = check(&value).expect_err("an unbound field may not also be claimed");
    assert!(matches!(err, PayloadError::Coverage(_)), "{err}");
}

#[test]
fn a_self_signed_payload_is_refused() {
    let mut value = payload();
    value["signing"]["signed"] = json!(true);
    let err = check(&value).expect_err("the envelope is the only signature");
    assert!(matches!(err, PayloadError::SelfSigned(_)), "{err}");
}

#[test]
fn another_payload_format_is_refused() {
    let mut value = payload();
    value["format"] = json!("umbrella-bundle/1");
    let err = check(&value).expect_err("a v1 payload has no evidence field");
    assert!(matches!(err, PayloadError::UnsupportedFormat(_)), "{err}");
}

#[test]
fn an_unsorted_or_incomplete_unbound_list_is_refused() {
    let mut value = payload();
    value["unbound"] = json!(["theory", "policy_epoch"]);
    let err = check(&value).expect_err("a partial unbound list hides a field");
    assert!(matches!(err, PayloadError::BadUnbound(_)), "{err}");

    let mut value = payload();
    value["unbound"] = json!([
        "theory",
        "approved_statements",
        "object_capture_sha256",
        "policy_epoch",
        "proof_artifacts"
    ]);
    let err = check(&value).expect_err("an unsorted list is not canonical");
    assert!(matches!(err, PayloadError::BadUnbound(_)), "{err}");
}

#[test]
fn an_unbound_name_outside_the_d24_vocabulary_is_refused() {
    let mut value = payload();
    value["unbound"] = json!([
        "approved_statements",
        "object_capture_sha256",
        "policy_epoch",
        "proof_artifacts",
        "theroy"
    ]);
    let err = check(&value).expect_err("a typo cannot be treated as a measured gap");
    assert!(matches!(err, PayloadError::BadUnbound(_)), "{err}");
    assert!(err.to_string().contains("theroy"), "{err}");
}

#[test]
fn a_required_class_floor_is_enforced_and_can_be_met() {
    let symbolic = [("cps", EvidenceClass::SymbolicInvariantProved)];
    let value = payload();
    let err = verify_payload(&bytes(&value), &PayloadRequirements::at_least(&symbolic))
        .expect_err("runtime-tested is not a symbolic proof");
    assert!(
        matches!(err, PayloadError::Requirement { ref field, .. } if field == "cps"),
        "{err}"
    );

    let mut value = payload();
    value["evidence"]["cps"]["class"] = json!("symbolic-invariant-proved");
    let summary = verify_payload(&bytes(&value), &PayloadRequirements::at_least(&symbolic))
        .expect("a stronger class satisfies the floor");
    assert_eq!(summary.claims.len(), CLAIM_FIELDS.len());
}

#[test]
fn a_requirement_on_an_unbound_field_is_refused() {
    let theory = [("theory", EvidenceClass::SymbolicInvariantProved)];
    let value = payload();
    let err = verify_payload(&bytes(&value), &PayloadRequirements::at_least(&theory))
        .expect_err("a required field the run did not measure cannot pass");
    assert!(matches!(err, PayloadError::Requirement { .. }), "{err}");
    assert!(err.to_string().contains("unbound"), "{err}");
}

#[test]
fn evidence_for_an_absent_field_or_without_assumptions_is_refused() {
    let mut value = payload();
    value.as_object_mut().unwrap().remove("cps");
    let err = check(&value).expect_err("evidence for a missing field is a claim about nothing");
    assert!(matches!(err, PayloadError::MissingEvidence(_)), "{err}");
    assert!(err.to_string().contains("cps"), "{err}");

    let mut value = payload();
    value["evidence"]["cps"]["assumptions"] = json!([]);
    let err = check(&value).expect_err("a class with no assumption is unconditional");
    assert!(matches!(err, PayloadError::MissingEvidence(_)), "{err}");
    assert!(err.to_string().contains("no assumption"), "{err}");
}

#[test]
fn a_refinement_claim_must_name_its_three_seams() {
    let mut value = payload();
    value["evidence"]["cps"]["class"] = json!("model-refinement-proved");
    let err = check(&value).expect_err("no seams means no refinement claim");
    assert!(matches!(err, PayloadError::MissingSeams(_)), "{err}");

    value["evidence"]["cps"]["seams"] = json!({
        "substitutions": 2,
        "empty_grep": EMPTY_GREP_TOKENS,
        "mirror": "docs/distributed/CLAIMS.md §mirror",
    });
    let summary = check(&value).expect("a fully named refinement claim passes");
    let claim = summary
        .claims
        .iter()
        .find(|c| c.field == "cps")
        .expect("cps claim");
    let seams = claim.seams.as_ref().expect("seams retained");
    assert_eq!(seams.substitutions, 2);
    assert_eq!(seams.empty_grep.len(), EMPTY_GREP_TOKENS.len());
}

#[test]
fn a_refinement_claim_with_an_incomplete_empty_grep_is_refused() {
    let mut value = payload();
    value["evidence"]["cps"]["class"] = json!("model-refinement-proved");
    value["evidence"]["cps"]["seams"] = json!({
        "substitutions": 1,
        "empty_grep": ["implemented_by", "unsafe"],
        "mirror": "trusted",
    });
    let err = check(&value).expect_err("the empty-grep must cover all four tokens");
    assert!(matches!(err, PayloadError::MissingSeams(_)), "{err}");
    assert!(err.to_string().contains("does not cover"), "{err}");
}

fn channel_payload() -> serde_json::Value {
    json!({
        "format": CHANNEL_PAYLOAD_FORMAT,
        "channel": "stable",
        "packs": [
            "1111111111111111111111111111111111111111111111111111111111111111",
            "2222222222222222222222222222222222222222222222222222222222222222",
        ],
        "packages": [
            {
                "name": "foot",
                "manifests": [
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                ],
            },
            {
                "name": "git",
                "manifests": [
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                ],
            },
        ],
    })
}

#[test]
fn a_channel_payload_passes_with_its_own_summary_and_no_claims() {
    let summary = check(&channel_payload()).expect("a strict channel snapshot passes");
    assert_eq!(summary.format, CHANNEL_PAYLOAD_FORMAT);
    assert!(summary.claims.is_empty());
    assert!(summary.unbound.is_empty());
    let channel = summary.channel.expect("channel summary");
    assert_eq!(channel.channel, "stable");
    assert_eq!(channel.packs.len(), 2);
    assert_eq!(channel.packages.len(), 2);
    assert_eq!(channel.packages[0].name, "foot");
}

#[test]
fn a_channel_payload_that_is_unsorted_or_lists_a_short_digest_is_refused() {
    let mut unsorted = channel_payload();
    unsorted["packs"] = json!([
        "2222222222222222222222222222222222222222222222222222222222222222",
        "1111111111111111111111111111111111111111111111111111111111111111",
    ]);
    let err = check(&unsorted).expect_err("a pack list must be sorted");
    assert!(err.to_string().contains("sorted"), "{err}");

    let mut short = channel_payload();
    short["packages"][0]["manifests"] = json!(["abcd"]);
    let err = check(&short).expect_err("a digest is 64 hex characters");
    assert!(err.to_string().contains("64-character"), "{err}");

    let mut nameless = channel_payload();
    nameless["packages"][0]["name"] = json!("foot/bin");
    let err = check(&nameless).expect_err("a package name is one path component");
    assert!(err.to_string().contains("single-component"), "{err}");
}

#[test]
fn a_channel_payload_cannot_meet_an_evidence_requirement() {
    let required = [("cps", EvidenceClass::SymbolicInvariantProved)];
    let err = verify_payload(
        &bytes(&channel_payload()),
        &PayloadRequirements::at_least(&required),
    )
    .expect_err("a channel snapshot has no evidence classes");
    assert!(matches!(err, PayloadError::Requirement { .. }), "{err}");
    assert!(err.to_string().contains("no evidence classes"), "{err}");
}
