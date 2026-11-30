//! U24 step 10 — a fixed-seed fuzz corpus over the Cargo stream boundary.
//!
//! `cargo::select_shared_artifact` reads the JSON lines a `cargo build
//! --message-format=json` run prints and decides *which* shared library
//! umbrella may map. The unit tests pin one rule each; this corpus walks the
//! selector with generated streams and asserts the contract for every one:
//! the answer is `Ok(PathBuf)` or `Err(String)`, never a panic; an accepted
//! path is a shared-library filename from a `compiler-artifact` line whose
//! `package_id` and target name are exactly the wanted pair *and* whose target
//! kind declares `cdylib`; a stream that identifies zero or several artifacts,
//! or says the build failed, is refused. The selection is also deterministic:
//! the same stream answers the same on a second call.
//!
//! Determinism is the point: a seeded xorshift, no entropy and no external
//! corpus. A failure prints seed, iteration, shape and the stream, which is
//! the minimized reproducer.

use std::path::PathBuf;

use umbrella::cargo::{select_shared_artifact, Wanted};

/// xorshift64* — deterministic and dependency-free, as in the other corpora.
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

const PACKAGE_ID: &str = "path+file:///tmp/demo#0.1.0";
const PACKAGE: &str = "demo";
const TARGET: &str = "demo";

fn wanted() -> Wanted {
    Wanted {
        package_id: PACKAGE_ID.to_string(),
        package: PACKAGE.to_string(),
        target: TARGET.to_string(),
    }
}

fn artifact_line(package_id: &str, target: &str, kinds: &[&str], files: &[&str]) -> String {
    let kinds: Vec<String> = kinds.iter().map(|k| format!("\"{k}\"")).collect();
    let files: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
    format!(
        "{{\"reason\":\"compiler-artifact\",\"package_id\":\"{package_id}\",\
         \"target\":{{\"name\":\"{target}\",\"kind\":[{}]}},\"filenames\":[{}]}}",
        kinds.join(","),
        files.join(",")
    )
}

fn finished(success: bool) -> String {
    format!("{{\"reason\":\"build-finished\",\"success\":{success}}}")
}

fn base_stream() -> String {
    format!(
        "{}\n{}\n",
        artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &["/tmp/demo/libdemo.so"]),
        finished(true)
    )
}

struct Case {
    seed: u64,
    iteration: usize,
    shape: &'static str,
    text: String,
}

impl Case {
    fn fail(&self, why: String) -> ! {
        panic!(
            "fuzz case violated the cargo-stream contract\n  seed: {}\n  iteration: {}\n  shape: {}\n  stream ({} bytes): {}\n  {why}",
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

fn is_shared(path: &str) -> bool {
    path.ends_with(".so") || path.ends_with(".dylib") || path.ends_with(".dll")
}

/// The contract every generated stream must satisfy, whatever it answers.
fn check(case: &Case) {
    let result = std::panic::catch_unwind(|| select_shared_artifact(&case.text, &wanted()));
    let selected = match result {
        Ok(selected) => selected,
        Err(_) => case.fail("selector panicked or unwound on a hostile stream".to_string()),
    };
    // Determinism: the same bytes must answer the same way.
    let again = select_shared_artifact(&case.text, &wanted());
    if format!("{selected:?}") != format!("{again:?}") {
        case.fail("two calls on the same stream disagreed".to_string());
    }
    match selected {
        Ok(path) => check_selected(case, &path),
        Err(error) => {
            if error.trim().is_empty() {
                case.fail("refused the stream with an empty diagnostic".to_string());
            }
        }
    }
}

fn check_selected(case: &Case, path: &PathBuf) {
    let text = path
        .to_str()
        .unwrap_or_else(|| case.fail(format!("selected a non-UTF-8 path: {path:?}")));
    if !is_shared(text) {
        case.fail(format!("selected a path that is not a shared library: {text}"));
    }
    // The path must come from a line that names the wanted package/target and
    // declares a cdylib target kind: the filename alone is never evidence.
    let evidence = case.text.lines().any(|line| {
        line.contains(text)
            && line.contains(PACKAGE_ID)
            && line.contains(&format!("\"name\":\"{TARGET}\""))
            && line.contains("\"cdylib\"")
    });
    if !evidence {
        case.fail(format!(
            "selected {text}, which no matching cdylib artifact line offers"
        ));
    }
    if case.text.contains("\"build-finished\",\"success\":false") {
        case.fail("selected an artifact from a stream that says the build failed".to_string());
    }
}

fn shared_name(rng: &mut Rng) -> String {
    format!(
        "/tmp/{}/lib{}-{}.{}",
        rng.pick(&["demo", "target", "a b"]),
        rng.pick(&["demo", "other"]),
        rng.next() % 10,
        rng.pick(&["so", "dylib", "dll"])
    )
}

fn gen_stream(rng: &mut Rng, shape: usize) -> String {
    match shape {
        // Noise: non-JSON lines, empty included.
        0 => {
            let len = rng.below(200);
            (0..len)
                .map(|_| {
                    if rng.below(4) == 0 {
                        '\n'
                    } else {
                        (b' ' + rng.byte() % (b'~' - b' ' + 1)) as char
                    }
                })
                .collect()
        }
        // A valid stream truncated at a random byte.
        1 => {
            let base = base_stream();
            base[..rng.below(base.len() + 1)].to_string()
        }
        // One valid JSON line with a random subset of the known fields.
        2 => {
            let mut line = String::from("{\"reason\":");
            line.push_str(rng.pick(&[
                "\"compiler-artifact\"",
                "\"build-finished\"",
                "\"build-script-executed\"",
                "\"other\"",
            ]));
            if rng.below(2) == 0 {
                line.push_str(&format!(",\"package_id\":\"{PACKAGE_ID}\""));
            }
            if rng.below(2) == 0 {
                line.push_str(&format!(",\"target\":{{\"name\":\"{TARGET}\"}}"));
            }
            if rng.below(2) == 0 {
                line.push_str(&format!(",\"filenames\":[\"{}\"]", shared_name(rng)));
            }
            line.push('}');
            line
        }
        // One matching artifact: the accepting path.
        3 => format!(
            "{}\n{}\n",
            artifact_line(
                PACKAGE_ID,
                TARGET,
                &["cdylib"],
                &[&shared_name(rng), "/tmp/demo/libdemo.rlib"]
            ),
            finished(true)
        ),
        // Two distinct artifacts for the same package and target: ambiguous.
        4 => format!(
            "{}\n{}\n",
            artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &[&shared_name(rng)]),
            artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &[&shared_name(rng)])
        ),
        // The matching target, but not a loadable cdylib.
        5 => {
            let kinds: &[&str] = if rng.below(2) == 0 { &["lib"] } else { &["cdylib"] };
            let name = shared_name(rng);
            let files: &[&str] = if rng.below(2) == 0 {
                &["/tmp/demo/libdemo.rlib"]
            } else {
                &[name.as_str()]
            };
            format!(
                "{}\n{}\n",
                artifact_line(PACKAGE_ID, TARGET, kinds, files),
                finished(true)
            )
        }
        // A matching artifact, then a failed build: the artifact is not evidence.
        6 => format!(
            "{}\n{}\n",
            artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &[&shared_name(rng)]),
            finished(false)
        ),
        // Only another package or another target is offered.
        7 => format!(
            "{}\n{}\n{}\n",
            artifact_line(
                rng.pick(&["path+file:///tmp/other#0.1.0", PACKAGE_ID]),
                rng.pick(&["proc_macro", "other", TARGET]),
                &[if rng.below(2) == 0 { "cdylib" } else { "proc-macro" }],
                &[&shared_name(rng)]
            ),
            artifact_line("path+file:///tmp/other#0.1.0", "other", &["cdylib"], &[&shared_name(rng)]),
            finished(true)
        ),
        // The matching line, but with a shape the selector must not trust.
        8 => {
            let variant = rng.below(4);
            let line = match variant {
                0 => format!(
                    "{{\"reason\":\"compiler-artifact\",\"package_id\":\"{PACKAGE_ID}\",\
                     \"target\":{{\"name\":\"{TARGET}\",\"kind\":\"cdylib\"}},\
                     \"filenames\":[\"{}\"]}}",
                    shared_name(rng)
                ),
                1 => format!(
                    "{{\"reason\":\"compiler-artifact\",\"package_id\":\"{PACKAGE_ID}\",\
                     \"target\":{{\"name\":\"{TARGET}\"}},\"filenames\":[\"{}\"]}}",
                    shared_name(rng)
                ),
                2 => format!(
                    "{{\"reason\":\"compiler-artifact\",\"package_id\":\"{PACKAGE_ID}\",\
                     \"target\":{{\"name\":\"{TARGET}\",\"kind\":[\"cdylib\"]}},\
                     \"filenames\":\"{}\"}}",
                    shared_name(rng)
                ),
                _ => format!(
                    "{{\"reason\":\"compiler-artifact\",\"package_id\":\"{PACKAGE_ID}\",\
                     \"target\":{{\"name\":\"{TARGET}\",\"kind\":[\"cdylib\"]}}}}"
                ),
            };
            format!("{line}\n{}\n", finished(true))
        }
        // The same artifact repeated: one path, still unambiguous.
        _ => {
            let name = shared_name(rng);
            format!(
                "{}\n{}\n{}\n",
                artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &[&name]),
                artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &[&name]),
                finished(true)
            )
        }
    }
}

fn shape_name(shape: usize) -> &'static str {
    const NAMES: [&str; 10] = [
        "noise",
        "truncated",
        "random-line",
        "one-matching-artifact",
        "two-matching-artifacts",
        "not-a-cdylib",
        "failed-build",
        "other-package-or-target",
        "malformed-artifact-line",
        "repeated-artifact",
    ];
    NAMES[shape]
}

#[test]
fn the_cargo_stream_boundary_holds_its_contract() {
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for seed in [0xca12_0001u64, 0xca12_0002, 0xca12_0003, 0xca12_0004] {
        let mut rng = Rng(seed);
        for iteration in 0..300 {
            let shape = rng.below(10);
            let text = gen_stream(&mut rng, shape);
            let case = Case {
                seed,
                iteration,
                shape: shape_name(shape),
                text,
            };
            check(&case);
            match select_shared_artifact(&case.text, &wanted()) {
                Ok(_) => accepted += 1,
                Err(_) => refused += 1,
            }
        }
    }
    assert!(
        accepted >= 20,
        "only {accepted} of 1200 generated streams selected an artifact"
    );
    assert!(
        refused >= 500,
        "only {refused} of 1200 generated streams were refused"
    );
}

/// The rules the unit tests state, restated over hand-built streams: nothing
/// else in the stream may stand in for a matching cdylib artifact.
#[test]
fn a_stream_that_does_not_identify_exactly_one_cdylib_is_refused() {
    let empty = select_shared_artifact("", &wanted()).expect_err("an empty stream must refuse");
    assert!(empty.contains("reported no artifact"), "{empty}");

    let foreign = format!(
        "{}\n{}\n",
        artifact_line(
            "path+file:///tmp/other#0.1.0",
            "proc_macro",
            &["proc-macro"],
            &["/tmp/other/libproc_macro-0.so"]
        ),
        finished(true)
    );
    let error = select_shared_artifact(&foreign, &wanted())
        .expect_err("a dependency's proc-macro is not the requested artifact");
    assert!(error.contains("reported no artifact"), "{error}");

    let no_kind = format!(
        "{}\n{}\n",
        artifact_line(PACKAGE_ID, TARGET, &["lib"], &["/tmp/demo/libdemo.so"]),
        finished(true)
    );
    let error = select_shared_artifact(&no_kind, &wanted())
        .expect_err("a filename is not a cdylib declaration");
    assert!(error.contains("`cdylib` target kind"), "{error}");

    let ambiguous = format!(
        "{}\n{}\n",
        artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &["/tmp/demo/libdemo.so"]),
        artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &["/tmp/demo/libdemo2.so"])
    );
    let error = select_shared_artifact(&ambiguous, &wanted())
        .expect_err("two artifacts are not one identity");
    assert!(error.contains("reported 2 shared libraries"), "{error}");

    let failed = format!(
        "{}\n{}\n",
        artifact_line(PACKAGE_ID, TARGET, &["cdylib"], &["/tmp/demo/libdemo.so"]),
        finished(false)
    );
    let error = select_shared_artifact(&failed, &wanted())
        .expect_err("a failed build cannot be evidence of an artifact");
    assert!(error.contains("did not finish successfully"), "{error}");
}
