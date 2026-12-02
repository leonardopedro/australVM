//! Coverage-guided fuzzing of the artifact-identity boundary (U10/D09).
//!
//! `trust_record` is what a verified artifact implies: the pins a project
//! document carries so that a later run can prove it is running the same bytes.
//! The contract is that the record describes exactly the artifact that ran —
//! one signature per export, sorted by name, each with its parameters and
//! return type, and the sha256 of the descriptor document that was admitted —
//! and that it is stable for the same artifact. A crash is a finding and
//! libFuzzer writes the input under `fuzz/corpus/trust_record/`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use umbrella::frontend::Export;
use umbrella::trust;

/// Split the input into an export specification and the descriptor document:
/// the first byte is the number of fields that follow, the fields are
/// NUL-separated (`name`, `params`…, `returns`), and the rest is the
/// descriptor the artifact emitted.
fn split(data: &[u8]) -> (Vec<Export>, &[u8]) {
    let fields = data.first().map(|n| *n as usize).unwrap_or(0);
    let mut rest = data.get(1..).unwrap_or_default();
    let mut spec = Vec::new();
    for _ in 0..fields {
        match rest.iter().position(|b| *b == 0) {
            Some(end) => {
                spec.push(String::from_utf8_lossy(&rest[..end]).into_owned());
                rest = &rest[end + 1..];
            }
            None => {
                spec.push(String::from_utf8_lossy(rest).into_owned());
                rest = &[];
                break;
            }
        }
    }
    let mut spec = spec.into_iter();
    let mut exports = Vec::new();
    if let Some(name) = spec.next() {
        if let Some(returns) = spec.next() {
            exports.push(Export {
                name,
                params: spec.collect(),
                returns,
            });
        }
    }
    (exports, rest)
}

fn check(data: &[u8]) {
    let (exports, document) = split(data);
    let record = trust::trust_record(&exports, document);
    let again = trust::trust_record(&exports, document);
    assert_eq!(
        record.to_string(),
        again.to_string(),
        "the same artifact produced a different record"
    );
    assert!(record.is_object(), "a record must be a JSON object");

    // The descriptor pin is the digest of the document that was admitted.
    assert_eq!(
        record["descriptor_sha256"].as_str(),
        Some(trust::sha256_bytes(document).as_str()),
        "the descriptor pin is not the admitted document's digest"
    );

    // One signature per export, sorted by name, with the export's own typed
    // contract: a name-only pin would accept a changed arity or type.
    let signatures = record["signatures"]
        .as_array()
        .expect("a record carries a signature list");
    assert_eq!(
        signatures.len(),
        exports.len(),
        "one signature per export"
    );
    let mut expected: Vec<&Export> = exports.iter().collect();
    expected.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<&str> = signatures
        .iter()
        .map(|s| s["name"].as_str().unwrap_or_default())
        .collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "the signatures are not sorted by name");
    for (signature, export) in signatures.iter().zip(expected) {
        assert_eq!(signature["name"].as_str(), Some(export.name.as_str()));
        assert_eq!(signature["returns"].as_str(), Some(export.returns.as_str()));
        let params: Vec<&str> = signature["params"]
            .as_array()
            .expect("params is a list")
            .iter()
            .map(|p| p.as_str().unwrap_or_default())
            .collect();
        let want: Vec<&str> = export.params.iter().map(String::as_str).collect();
        assert_eq!(params, want, "the signature lost the export's parameters");
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
});
