//! Coverage-guided fuzzing of the Cargo stream boundary.
//!
//! The fixed-seed corpus in `umbrella/tests/fuzz_cargo.rs` is the deterministic
//! evidence; this target asks libFuzzer's coverage feedback to reach streams
//! the generator does not think of. The assertions are the selector's contract:
//! no panic, the same bytes answer the same way, and an accepted path is a
//! shared-library filename that appears in the input. A crash is a finding and
//! libFuzzer writes the input under `fuzz/corpus/cargo_stream/`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use umbrella::cargo::{select_shared_artifact, Wanted};

fn wanted() -> Wanted {
    Wanted {
        package_id: "path+file:///tmp/demo#0.1.0".to_string(),
        package: "demo".to_string(),
        target: "demo".to_string(),
    }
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
        assert!(
            text.contains(path),
            "selected {path:?}, which the stream never offered"
        );
    }
});
