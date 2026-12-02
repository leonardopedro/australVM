//! Coverage-guided fuzzing of the project JSON boundary.
//!
//! The fixed-seed corpus in `umbrella/tests/fuzz_project.rs` is the
//! deterministic evidence; this target lets libFuzzer's coverage feedback reach
//! document shapes the generator does not name. `parse` must never panic, a
//! refusal must name the document path, and an accepted document must satisfy
//! the invariants `validate` promises and be usable by `auth_engine`. A crash is
//! a finding and libFuzzer writes the input under `fuzz/corpus/project_json/`.
#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use umbrella::project::{auth_engine, parse, Project, Profile, SCHEMA_VERSION};

const DOCUMENT: &str = "fuzz-project.json";

fn path() -> &'static Path {
    Path::new(DOCUMENT)
}

/// What an accepted document must be, checked from the outside: the parser's
/// validators are the thing under test, so this asserts the shape a deployment
/// depends on rather than calling `validate` again.
fn check_accepted(doc: &Project) {
    assert_eq!(
        doc.schema, SCHEMA_VERSION,
        "accepted schema {} but this build understands {SCHEMA_VERSION}",
        doc.schema
    );
    assert!(
        !doc.module.name.trim().is_empty(),
        "accepted a document with an empty module name"
    );
    assert!(
        !doc.module.sources.is_empty(),
        "accepted a document with no module sources"
    );
    for (i, grant) in doc.grants.iter().enumerate() {
        let symbol = grant.symbol.trim();
        assert!(!symbol.is_empty(), "accepted grant {i} with an empty symbol");
        assert!(
            symbol.starts_with("rs_") || symbol.starts_with("uk_") || symbol.starts_with("uz_"),
            "accepted grant {i} `{symbol}` without an extern prefix"
        );
        assert_eq!(
            symbol, grant.symbol,
            "accepted grant {i} with untrimmed whitespace"
        );
    }
    if let Some(caps) = &doc.capabilities {
        assert!(
            !caps.state_dir.as_os_str().is_empty(),
            "accepted an empty `capabilities.state_dir`"
        );
        for (i, root) in caps.roots.iter().enumerate() {
            assert!(
                !root.path.is_absolute(),
                "accepted absolute root {i}: {}",
                root.path.display()
            );
            assert!(
                !root
                    .path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
                "accepted root {i} escaping with `..`"
            );
        }
    }
    if let Some(identity) = &doc.identity {
        assert!(
            !identity.user.trim().is_empty(),
            "accepted an empty `identity.user`"
        );
    }
    // The grant list exists for the authorization engine, so a document the
    // engine cannot build from is not usable by the caller.
    auth_engine(doc).unwrap_or_else(|error| {
        panic!("accepted a document auth_engine refuses: {error}")
    });
    // The profile is a closed set; keep the assertion so a new variant cannot
    // arrive here without this target saying so.
    assert!(
        matches!(
            doc.profile,
            Profile::Dev | Profile::TrustedNative | Profile::UntrustedNative
        ),
        "accepted a profile outside the declared set"
    );
}

fn check(data: &[u8]) {
    // The parser takes `&str`; invalid UTF-8 is the descriptor target's
    // boundary, not this one, so replace it rather than skip exploration.
    let text = String::from_utf8_lossy(data);
    let first = parse(path(), &text);
    match &first {
        Ok(doc) => check_accepted(doc),
        Err(error) => {
            assert!(!error.trim().is_empty(), "refused with an empty diagnostic");
            assert!(
                error.contains(DOCUMENT),
                "diagnostic does not name the document path: {error:?}"
            );
        }
    }
    // The same bytes must always produce the same answer.
    let again = parse(path(), &text);
    match (&first, &again) {
        (Ok(a), Ok(b)) => assert_eq!(
            format!("{a:?}"),
            format!("{b:?}"),
            "the same document parsed to different projects"
        ),
        (Err(a), Err(b)) => assert_eq!(a, b, "the same document produced a different diagnostic"),
        _ => panic!("the same document was accepted once and refused once"),
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
});
