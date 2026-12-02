//! Coverage-guided fuzzing of the Cargo stream boundary.
//!
//! The fixed-seed corpus in `umbrella/tests/fuzz_cargo.rs` is the deterministic
//! evidence; this target asks libFuzzer's coverage feedback to reach streams
//! the generator does not think of. The assertions are the selector's contract:
//! no panic, the same bytes answer the same way, and an accepted path is a
//! shared-library filename the matching artifact line actually offered. A crash
//! is a finding and libFuzzer writes the input under `fuzz/corpus/cargo_stream/`.
#![no_main]

use std::path::Path;

use libfuzzer_sys::fuzz_target;
use serde_json::Value;
use umbrella::cargo::{select_shared_artifact, Wanted};

fn wanted() -> Wanted {
    Wanted {
        package_id: "path+file:///tmp/demo#0.1.0".to_string(),
        package: "demo".to_string(),
        target: "demo".to_string(),
    }
}

/// The filenames the stream's artifact lines offered. The selector answers a
/// path from this set, so the target checks against the decoded JSON rather
/// than a substring of the raw text: a path with an escaped character is
/// offered by a line that does not spell it literally.
fn offered(stream: &str, wanted: &Wanted) -> Vec<String> {
    stream
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter(|v| v["reason"] == "compiler-artifact")
        .filter(|v| {
            v["package_id"].as_str() == Some(wanted.package_id.as_str())
                && v["target"]["name"].as_str() == Some(wanted.target.as_str())
                && v["target"]["kind"]
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|k| k == "cdylib"))
        })
        .flat_map(|v| {
            v["filenames"]
                .as_array()
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|name| name.as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .collect()
}

fuzz_target!(|data: &[u8]| {
    // The selector takes text; a non-UTF-8 stream is out of its domain (the
    // caller reads cargo's stdout, which is UTF-8 by construction).
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let first = select_shared_artifact(text, &wanted());
    let again = select_shared_artifact(text, &wanted());
    assert_eq!(
        first, again,
        "select_shared_artifact answered differently on the same stream"
    );

    if let Ok(path) = first {
        let path = path
            .to_str()
            .expect("selected a non-UTF-8 shared-library path");
        assert!(
            path.ends_with(".so") || path.ends_with(".dylib") || path.ends_with(".dll"),
            "selected {path:?}, which is not a shared library"
        );
        let offered = offered(text, &wanted());
        assert!(
            offered.iter().any(|name| Path::new(name) == Path::new(path)),
            "selected {path:?}, which no matching artifact line offered (offered: {offered:?})"
        );
    }
});
