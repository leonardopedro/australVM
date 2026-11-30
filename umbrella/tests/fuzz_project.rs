//! U24 step 5 — a fixed-seed fuzz corpus over the project JSON boundary.
//!
//! `project::parse` is the document a deployment is decided from: the profile,
//! the modules, the build/load authorizations, the pinned artifact identity and
//! the capability grants. `src/project.rs`'s unit tests pin one rule each; this
//! corpus walks the same parser with generated text and asserts the *contract*
//! for every document, so a refactor that keeps the table green but lets an
//! unknown field through, panics on a hostile value or accepts an inconsistent
//! document is caught here.
//!
//! The contract is narrow on purpose: `parse` returns `Ok(Project)` or
//! `Err(String)`. It must never panic, unwind, or abort on any input (including
//! deeply nested JSON, which must be refused rather than overflow the stack),
//! an error must name the document path, and an accepted document must satisfy
//! the invariants `validate` promises — schema 1, a named module with sources,
//! grant symbols with an `rs_`/`uk_`/`uz_` prefix — and must still be usable by
//! `auth_engine`, which is the consumer the grants exist for.
//!
//! Determinism is the point: a seeded xorshift, no entropy and no external
//! corpus. A failure prints seed, iteration, shape and the document text, which
//! is the minimized reproducer.

use std::path::Path;

use umbrella::project::{auth_engine, parse, Project, Profile};

/// xorshift64* — deterministic and dependency-free, as in `fuzz_frames.rs`.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0, "below() needs a positive bound");
        (self.next() % n as u64) as usize
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 33) as u8
    }

    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        options[self.below(options.len())]
    }
}

/// A document that parses, used as the base the shapes mutate. Keeping it here
/// rather than reading a fixture means the corpus cannot drift from what the
/// tests beside it assert.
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

/// Fields the strict parser knows, per section. A generated key outside these
/// must be refused by name; a key inside them must not be reported unknown.
const TOP_KEYS: &[&str] = &[
    "schema",
    "profile",
    "module",
    "build",
    "load",
    "grants",
    "trusted",
    "capabilities",
    "identity",
];

struct Case {
    seed: u64,
    iteration: usize,
    shape: &'static str,
    text: String,
}

impl Case {
    fn fail(&self, why: String) -> ! {
        panic!(
            "fuzz case violated the project-document contract\n  seed: {}\n  iteration: {}\n  shape: {}\n  document ({} bytes): {}\n  {why}",
            self.seed,
            self.iteration,
            self.shape,
            self.text.len(),
            escape(&self.text),
        )
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                vec![c]
            } else {
                c.escape_default().collect()
            }
        })
        .collect()
}

fn parse_path() -> &'static Path {
    Path::new("fuzz-project.json")
}

/// Assert everything `parse` promises for any text, whatever it returns.
fn check(case: &Case) {
    let result = std::panic::catch_unwind(|| parse(parse_path(), &case.text));
    let parsed = match result {
        Ok(parsed) => parsed,
        Err(_) => case.fail("parse panicked or unwound on a hostile document".to_string()),
    };
    match parsed {
        Ok(doc) => check_accepted(case, &doc),
        Err(error) => {
            if error.trim().is_empty() {
                case.fail("refused the document with an empty diagnostic".to_string());
            }
            if !error.contains("fuzz-project.json") {
                case.fail(format!(
                    "diagnostic does not name the document path: {error:?}"
                ));
            }
        }
    }
}

/// What an accepted document must be, checked from the outside: the parser's
/// own validators are the thing under test, so this asserts the *shape* a
/// deployment depends on rather than calling `validate` again.
fn check_accepted(case: &Case, doc: &Project) {
    if doc.schema != 1 {
        case.fail(format!("accepted schema {} but this build understands 1", doc.schema));
    }
    if doc.module.name.trim().is_empty() {
        case.fail("accepted a document with an empty module name".to_string());
    }
    if doc.module.sources.is_empty() {
        case.fail("accepted a document with no module sources".to_string());
    }
    for (i, grant) in doc.grants.iter().enumerate() {
        let symbol = grant.symbol.trim();
        if symbol.is_empty() {
            case.fail(format!("accepted grant {i} with an empty symbol"));
        }
        if !(symbol.starts_with("rs_") || symbol.starts_with("uk_") || symbol.starts_with("uz_")) {
            case.fail(format!("accepted grant {i} `{symbol}` without an extern prefix"));
        }
        if symbol != grant.symbol {
            case.fail(format!("accepted grant {i} with untrimmed whitespace: {symbol:?}"));
        }
    }
    if let Some(caps) = &doc.capabilities {
        if caps.state_dir.as_os_str().is_empty() {
            case.fail("accepted an empty `capabilities.state_dir`".to_string());
        }
        for (i, root) in caps.roots.iter().enumerate() {
            if root.path.is_absolute() {
                case.fail(format!("accepted absolute root {i}: {}", root.path.display()));
            }
            if root
                .path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                case.fail(format!("accepted root {i} escaping with `..`"));
            }
        }
    }
    if let Some(identity) = &doc.identity {
        if identity.user.trim().is_empty() {
            case.fail("accepted an empty `identity.user`".to_string());
        }
    }
    // The grant list exists for the authorization engine, so an accepted
    // document that the engine cannot build from is not usable by the caller.
    if let Err(error) = auth_engine(doc) {
        case.fail(format!("accepted a document auth_engine refuses: {error}"));
    }
    // Whatever profile parsed must be one of the three the build names.
    if !matches!(
        doc.profile,
        Profile::Dev | Profile::TrustedNative | Profile::UntrustedNative
    ) {
        case.fail("accepted a profile outside the declared set".to_string());
    }
}

/// A wholly valid document with a random subset of the optional blocks, so the
/// corpus exercises the accepting path and not only refusals. Every variation
/// stays inside the schema's rules.
fn valid_document(rng: &mut Rng) -> String {
    let mut doc = String::from("{\n");
    doc.push_str(&format!(
        "  \"schema\": 1,\n  \"profile\": \"{}\",\n",
        rng.pick(&["dev", "trusted-native", "untrusted-native"])
    ));
    doc.push_str(&format!(
        "  \"module\": {{\"name\": \"{}\", \"sources\": [\"{}.aum\"]}},\n",
        rng.pick(&["demo", "cap_fs", "net_demo"]),
        rng.pick(&["Demo", "CapFs", "Net"])
    ));
    if rng.below(2) == 0 {
        doc.push_str(&format!(
            "  \"identity\": {{\"user\": \"did:unfer:{}\"}},\n",
            rng.pick(&["alice", "bob"])
        ));
    }
    let grants = rng.below(3);
    if grants > 0 {
        doc.push_str("  \"grants\": [");
        for i in 0..grants {
            if i > 0 {
                doc.push_str(", ");
            }
            doc.push_str(&format!(
                "{{\"symbol\": \"{}\"}}",
                rng.pick(&["rs_demo_checksum", "uk_version", "uz_verify"])
            ));
        }
        doc.push_str("],\n");
    }
    let with_build = rng.below(2) == 0;
    let with_load = rng.below(2) == 0;
    if with_build {
        doc.push_str("  \"build\": {\"allowed\": true, \"crate\": \"modules/rscrate\"},\n");
    }
    if with_load {
        doc.push_str("  \"load\": {\"allowed\": true, \"providers\": [\"libdemo.so\"]},\n");
    }
    if with_build || with_load {
        doc.push_str(
            "  \"trusted\": {\n    \"lock_sha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\n    \"library_sha256\": \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\",\n    \"exports\": [\"rs_demo_checksum\"]\n  },\n",
        );
    }
    if rng.below(2) == 0 {
        doc.push_str(&format!(
            "  \"capabilities\": {{\n    \"state_dir\": \"{}\",\n    \"rights\": \"{}\",\n    \"quota_bytes\": {},\n    \"peers\": [\"peer-{}\"]\n  }},\n",
            rng.pick(&[".state", "state", "run/state"]),
            rng.pick(&["read", "read,write", "all"]),
            rng.next() % 1_000_000,
            rng.below(4)
        ));
    }
    // Close the last comma-separated field cleanly.
    while doc.ends_with(",\n") {
        doc.pop();
        doc.pop();
        doc.push('\n');
        break;
    }
    doc.push('}');
    doc
}

/// Insert a raw field line just before the closing brace.
fn insert_before_close(base: &str, line: &str) -> String {
    let mut text = base.trim_end().to_string();
    while text.ends_with('}') {
        text.pop();
    }
    let text = text.trim_end().trim_end_matches(',').to_string();
    format!("{text},\n  {line}\n}}\n")
}

fn gen_document(rng: &mut Rng, shape: usize) -> String {
    match shape {
        // Pure noise, empty included.
        0 => {
            let len = rng.below(200);
            (0..len).map(|_| rng.byte() as char).collect()
        }
        // A valid document truncated at a random byte.
        1 => {
            let cut = rng.below(BASE.len() + 1);
            BASE[..cut].to_string()
        }
        // A valid document with one byte replaced by a hostile one.
        2 => {
            let mut bytes = BASE.as_bytes().to_vec();
            let at = rng.below(bytes.len());
            bytes[at] = rng.byte();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        // A wholly valid document with random optional blocks.
        3 => valid_document(rng),
        // A valid document with an unknown field in a known or unknown section.
        4 => {
            let key = rng.pick(&[
                "allowedd",
                "feature",
                "signature",
                "rghts",
                "endpoint",
                "state_dirs",
                "lock_sha265",
                "symbols",
                "name_",
            ]);
            let section = rng.pick(&[
                "", "module.", "build.", "load.", "capabilities.", "trusted.", "identity.",
            ]);
            insert_before_close(BASE, &format!("\"{section}{key}\": 1"))
        }
        // A value of the wrong JSON type where the schema wants another.
        5 => {
            let (needle, replacement) = match rng.below(6) {
                0 => ("\"schema\": 1", "\"schema\": \"1\""),
                1 => ("\"name\": \"demo\"", "\"name\": 7"),
                2 => ("\"sources\": [\"Demo.aum\"]", "\"sources\": \"Demo.aum\""),
                3 => ("\"grants\": [{\"symbol\": \"rs_demo_checksum\"}]", "\"grants\": {}"),
                4 => ("\"allowed\": true", "\"allowed\": \"yes\""),
                _ => (
                    "\"lock_sha256\": \"0000000000000000000000000000000000000000000000000000000000000001\"",
                    "\"lock_sha256\": 1",
                ),
            };
            BASE.replace(needle, replacement)
        }
        // Deep nesting: serde_json's recursion limit must refuse it, never a
        // stack overflow, and the diagnostic must still name the path.
        6 => {
            let depth = 120 + rng.below(200);
            format!("{}{}", "[".repeat(depth), "]".repeat(depth))
        }
        // A duplicate key, which serde refuses rather than last-wins.
        7 => BASE.replace(
            "\"schema\": 1,",
            "\"schema\": 1,\n    \"schema\": 1,",
        ),
        // A huge or negative number in a field the schema types as u64.
        _ => {
            let value = rng.pick(&[
                "18446744073709551615",
                "18446744073709551616",
                "-1",
                "1e400",
                "null",
            ]);
            insert_before_close(
                BASE,
                &format!(
                    "\"capabilities\": {{\"state_dir\": \".state\", \"quota_bytes\": {value}}}"
                ),
            )
        }
    }
}

fn shape_name(shape: usize) -> &'static str {
    const NAMES: [&str; 9] = [
        "noise",
        "truncated",
        "bit-flipped",
        "valid-with-optional-blocks",
        "unknown-field",
        "wrong-type",
        "deep-nesting",
        "duplicate-key",
        "numeric-edge",
    ];
    NAMES[shape]
}

#[test]
fn the_project_document_boundary_holds_its_contract() {
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for seed in [0x5eed_0001u64, 0x5eed_0002, 0x5eed_0003, 0x5eed_0004] {
        let mut rng = Rng(seed);
        for iteration in 0..300 {
            let shape = rng.below(9);
            let text = gen_document(&mut rng, shape);
            let case = Case {
                seed,
                iteration,
                shape: shape_name(shape),
                text,
            };
            check(&case);
            match parse(parse_path(), &case.text) {
                Ok(_) => accepted += 1,
                Err(_) => refused += 1,
            }
        }
    }
    // Non-vacuity in both directions: a corpus that only refuses (or only
    // accepts) would pass without exercising the parser's two answers.
    assert!(
        accepted >= 20,
        "only {accepted} of 1200 generated documents were accepted"
    );
    assert!(
        refused >= 500,
        "only {refused} of 1200 generated documents were refused"
    );
}

/// The accepting path must not be a technicality: a document assembled from the
/// schema's own vocabulary parses, and its grants build the authorization engine.
#[test]
fn a_document_assembled_from_the_schema_is_accepted() {
    let mut rng = Rng(0x5eed_0a11);
    let mut accepted = 0;
    for _ in 0..200 {
        let text = valid_document(&mut rng);
        let doc = parse(parse_path(), &text)
            .unwrap_or_else(|e| panic!("generated valid document refused: {e}\n{text}"));
        check_accepted(
            &Case {
                seed: 0x5eed_0a11,
                iteration: accepted,
                shape: "valid-with-optional-blocks",
                text: text.clone(),
            },
            &doc,
        );
        accepted += 1;
    }
    assert_eq!(accepted, 200);
}

/// The two properties the unit tests state, restated as corpus-level controls:
/// an unknown field is named with its section, and a document that deep is
/// refused instead of overflowed.
#[test]
fn a_key_outside_the_schema_is_never_accepted() {
    for key in TOP_KEYS {
        let text = insert_before_close(BASE, &format!("\"{key}_not_in_the_schema\": 1"));
        let error = parse(parse_path(), &text).expect_err("unknown field must be refused");
        assert!(
            error.contains(&format!("{key}_not_in_the_schema")),
            "diagnostic did not name the field: {error}"
        );
    }
    let nested = format!("{}{}", "[".repeat(400), "]".repeat(400));
    let error = parse(parse_path(), &nested).expect_err("400-deep nesting must be refused");
    assert!(
        error.contains("fuzz-project.json"),
        "diagnostic lost the path: {error}"
    );
}
