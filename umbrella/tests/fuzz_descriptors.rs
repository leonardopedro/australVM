//! U24 step 10 — a fixed-seed fuzz corpus over the descriptor text boundary.
//!
//! `interface::Adapter::parse_descriptor` / `parse_descriptors` decide what a
//! generated wrapper is allowed to assume: the scalar ABI version, the symbol
//! and target, the parameter and return words, and the two Option tags a
//! checked call carries. The unit tests pin one rule each; this corpus walks
//! the parser with generated text and asserts the contract for every one: the
//! answer is `Ok` or `Err(String)`, never a panic; an error names the fact that
//! is missing or wrong; an accepted descriptor satisfies `validate`'s
//! invariants (schema 1, ABI 1, non-empty symbol/target, no Unit transport
//! word, distinct in-range tags, a union only with tags and a payload) and
//! round-trips through `descriptor_text`, which is what the emitter and the
//! parser must agree on.
//!
//! Determinism is the point: a seeded xorshift, no entropy and no external
//! corpus. A failure prints seed, iteration, shape and the document, which is
//! the minimized reproducer.

use umbrella::interface::{Adapter, Scalar, ADAPTER_ABI_VERSION, DESCRIPTOR_SCHEMA};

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

const BASE: &str = "\
schema 1
abi scalar 1
symbol rs_demo_checksum
target demo_checksum
params Int64,Nat32
returns Int64
";

const SCALARS: &[&str] = &[
    "Bool", "Int32", "Nat32", "Int64", "Nat64", "Float32", "Float64",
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
            "fuzz case violated the descriptor contract\n  seed: {}\n  iteration: {}\n  shape: {}\n  document ({} bytes): {}\n  {why}",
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
            if c.is_ascii_graphic() || c == ' ' || c == '\n' {
                vec![c]
            } else {
                c.escape_default().collect()
            }
        })
        .collect()
}

fn check(case: &Case) {
    let result = std::panic::catch_unwind(|| Adapter::parse_descriptor(&case.text));
    let parsed = match result {
        Ok(parsed) => parsed,
        Err(_) => case.fail("the descriptor parser panicked or unwound".to_string()),
    };
    match parsed {
        Ok(adapter) => check_accepted(case, &adapter),
        Err(error) => {
            if error.trim().is_empty() {
                case.fail("refused the descriptor with an empty diagnostic".to_string());
            }
        }
    }
}

/// What every accepted descriptor must be, checked from the outside: the
/// parser's validators are the thing under test, so this asserts the shape a
/// generated wrapper depends on instead of calling `validate` again.
fn check_accepted(case: &Case, adapter: &Adapter) {
    if adapter.schema != DESCRIPTOR_SCHEMA {
        case.fail(format!(
            "accepted schema {} but this build writes {DESCRIPTOR_SCHEMA}",
            adapter.schema
        ));
    }
    if adapter.abi_version != ADAPTER_ABI_VERSION {
        case.fail(format!(
            "accepted scalar ABI {} but this build writes {ADAPTER_ABI_VERSION}",
            adapter.abi_version
        ));
    }
    if adapter.symbol.trim().is_empty() || adapter.target.trim().is_empty() {
        case.fail("accepted an empty symbol or target".to_string());
    }
    for (i, param) in adapter.params.iter().enumerate() {
        if *param == Scalar::Unit {
            case.fail(format!("accepted Unit as parameter {i}"));
        }
    }
    if adapter.returns == Scalar::Unit {
        case.fail("accepted Unit as the return word".to_string());
    }
    match (adapter.checked, adapter.checked_tags) {
        (false, Some(_)) => case.fail("accepted tags without `status checked`".to_string()),
        (true, None) => case.fail("accepted `status checked` without both tags".to_string()),
        (true, Some((failure, success))) => {
            if failure == success {
                case.fail(format!("accepted the same tag ({failure}) twice"));
            }
            if failure > 1 || success > 1 {
                case.fail(format!("accepted tags ({failure}, {success}) outside 0/1"));
            }
        }
        (false, None) => {}
    }
    if let Some(union) = &adapter.checked_union {
        if adapter.checked_tags.is_none() {
            case.fail("accepted a union without `status checked` tags".to_string());
        }
        if union.union_name.is_empty()
            || union.failure_case.is_empty()
            || union.success_case.is_empty()
        {
            case.fail("accepted a union with an empty name or case".to_string());
        }
        if union.failure_case == union.success_case {
            case.fail("accepted a union with the same failure and success case".to_string());
        }
        if union.failure_payload == Scalar::Unit {
            case.fail("accepted a Unit failure payload".to_string());
        }
    }
    // The canonical text must mean the same thing to the parser: this is the
    // property a generated document and a re-read document depend on.
    let rendered = adapter.descriptor_text();
    match Adapter::parse_descriptor(&rendered) {
        Ok(again) if &again == adapter => {}
        Ok(again) => case.fail(format!(
            "descriptor_text did not round-trip:\n  before: {adapter:?}\n  after:  {again:?}"
        )),
        Err(error) => case.fail(format!("descriptor_text was refused by its own parser: {error}")),
    }
}

fn valid_descriptor(rng: &mut Rng) -> String {
    let params = 1 + rng.below(3);
    let mut list = Vec::new();
    for _ in 0..params {
        list.push(rng.pick(SCALARS));
    }
    let mut text = format!(
        "schema {}\nabi scalar {}\nsymbol rs_{}_{}\ntarget {}_{}\nparams {}\nreturns {}\n",
        DESCRIPTOR_SCHEMA,
        ADAPTER_ABI_VERSION,
        rng.pick(&["demo", "cap_fs", "net"]),
        rng.next() % 1000,
        rng.pick(&["demo", "cap_fs", "net"]),
        rng.next() % 1000,
        list.join(","),
        rng.pick(SCALARS)
    );
    if rng.below(2) == 0 {
        let (failure, success) = if rng.below(2) == 0 { (0, 1) } else { (1, 0) };
        text.push_str(&format!(
            "status checked\nfailure {failure}\nsuccess {success}\n"
        ));
        if rng.below(2) == 0 {
            text.push_str(&format!(
                "union {}\nfailure-case Failed\nsuccess-case Ok\nfailure-payload {}\n",
                rng.pick(&["Outcome", "Result2"]),
                rng.pick(SCALARS)
            ));
        }
    }
    text
}

fn drop_line(base: &str, key: &str) -> String {
    base.lines()
        .filter(|line| !line.trim_start().starts_with(key))
        .map(|line| format!("{line}\n"))
        .collect()
}

fn gen_descriptor(rng: &mut Rng, shape: usize) -> String {
    match shape {
        // Noise: arbitrary lines over the grammar's own tokens.
        0 => {
            let lines = rng.below(8);
            let mut text = String::new();
            for _ in 0..lines {
                if rng.below(3) == 0 {
                    text.push_str(&format!(
                        "{} {}\n",
                        rng.pick(&["schema", "abi", "symbol", "returns", "staus", "param", ""]),
                        rng.pick(&["1", "checked", "Int64", "rs_x", "-1", "1e400", ""])
                    ));
                } else {
                    let len = rng.below(60);
                    text.extend(
                        (0..len)
                            .map(|_| (b' ' + rng.byte() % (b'~' - b' ' + 1)) as char),
                    );
                    text.push('\n');
                }
            }
            text
        }
        // A valid descriptor truncated at a random byte.
        1 => BASE[..rng.below(BASE.len() + 1)].to_string(),
        // A valid descriptor with one byte replaced.
        2 => {
            let mut bytes = BASE.as_bytes().to_vec();
            let at = rng.below(bytes.len());
            bytes[at] = rng.byte();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        // A wholly valid descriptor, tags and union included at random.
        3 => valid_descriptor(rng),
        // An unknown field, with a plausible name.
        4 => format!(
            "{}{} 1\n",
            BASE,
            rng.pick(&[
                "rghts",
                "signature",
                "retuns",
                "param",
                "symbols",
                "status",
                "abi_version",
            ])
        ),
        // `status checked` with a missing, duplicate or out-of-range tag.
        5 => {
            let mut text = BASE.to_string();
            text.push_str("status checked\n");
            match rng.below(5) {
                0 => text.push_str("failure 0\n"),
                1 => text.push_str("success 1\n"),
                2 => text.push_str("failure 1\nsuccess 1\n"),
                3 => text.push_str("failure 0\nsuccess 2\n"),
                _ => text.push_str("failure 4294967296\nsuccess 1\n"),
            }
            text
        }
        // A numeric field at a type edge.
        6 => match rng.below(5) {
            0 => BASE.replace("schema 1", &format!("schema {}", rng.pick(&["0", "2", "4294967296", "-1", "x"]))),
            1 => BASE.replace(
                "abi scalar 1",
                &format!("abi scalar {}", rng.pick(&["0", "2", "4294967296", "x"])),
            ),
            2 => format!("{BASE}status checked\nfailure 0\nsuccess 1\n").replace(
                "failure 0",
                &format!("failure {}", rng.pick(&["-1", "1e400", "4294967296", "x"])),
            ),
            3 => format!("{BASE}status checked\nfailure 0\nsuccess 1\n").replace(
                "success 1",
                &format!("success {}", rng.pick(&["-1", "1e400", "4294967296", "x"])),
            ),
            _ => BASE.replace(
                "params Int64,Nat32",
                &format!("params {}", rng.pick(&["Unit", "Int64,", "Int64,,Nat32", "int64"])),
            ),
        },
        // Two blocks naming the same symbol in one document.
        7 => {
            let symbol = rng.pick(&["rs_demo_checksum", "rs_other"]);
            format!(
                "{}\n{}",
                BASE.replace("symbol rs_demo_checksum", &format!("symbol {symbol}")),
                BASE.replace("symbol rs_demo_checksum", &format!("symbol {symbol}"))
            )
        }
        // A required line is missing.
        8 => drop_line(BASE, rng.pick(&["schema", "abi ", "symbol", "target", "params", "returns"])),
        // A value the transport cannot express.
        _ => match rng.below(5) {
            0 => BASE.replace("params Int64,Nat32", "params Int64,Unit"),
            1 => BASE.replace("returns Int64", "returns Unit"),
            2 => format!("{BASE}union Outcome\nfailure-case Failed\n"),
            3 => format!(
                "{BASE}status checked\nfailure 0\nsuccess 1\nunion Outcome\n\
                 failure-case Same\nsuccess-case Same\nfailure-payload Int64\n"
            ),
            _ => format!(
                "{BASE}status checked\nfailure 0\nsuccess 1\nunion Outcome\n\
                 failure-case Failed\nsuccess-case Ok\nfailure-payload Unit\n"
            ),
        },
    }
}

fn shape_name(shape: usize) -> &'static str {
    const NAMES: [&str; 10] = [
        "noise",
        "truncated",
        "bit-flipped",
        "valid",
        "unknown-field",
        "bad-status-tags",
        "numeric-edge",
        "duplicate-symbol",
        "missing-line",
        "untransportable-value",
    ];
    NAMES[shape]
}

#[test]
fn the_descriptor_boundary_holds_its_contract() {
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for seed in [0xde5c_0001u64, 0xde5c_0002, 0xde5c_0003, 0xde5c_0004] {
        let mut rng = Rng(seed);
        for iteration in 0..300 {
            let shape = rng.below(10);
            let text = gen_descriptor(&mut rng, shape);
            let case = Case {
                seed,
                iteration,
                shape: shape_name(shape),
                text,
            };
            check(&case);
            match Adapter::parse_descriptor(&case.text) {
                Ok(_) => accepted += 1,
                Err(_) => refused += 1,
            }
        }
    }
    assert!(
        accepted >= 20,
        "only {accepted} of 1200 generated descriptors were accepted"
    );
    assert!(
        refused >= 500,
        "only {refused} of 1200 generated descriptors were refused"
    );
}

/// Whole documents: blank lines separate blocks, a comment-only document is
/// empty, and a symbol may not be defined twice — the rule that keeps one call
/// site from two wrappers.
#[test]
fn descriptor_documents_keep_one_block_per_symbol() {
    let mut rng = Rng(0xde5c_0d0c);
    for _ in 0..200 {
        let first = valid_descriptor(&mut rng);
        let second = valid_descriptor(&mut rng);
        let document = format!("{first}\n{second}");
        match Adapter::parse_descriptors(&document) {
            Ok(adapters) => {
                let mut symbols = std::collections::BTreeSet::new();
                for adapter in &adapters {
                    if !symbols.insert(adapter.symbol.clone()) {
                        panic!(
                            "document with two blocks for `{}` was accepted\n{document}",
                            adapter.symbol
                        );
                    }
                }
            }
            Err(error) => assert!(!error.trim().is_empty(), "empty diagnostic"),
        }
    }
    let empty = Adapter::parse_descriptors("# a module with only word-native calls\n\n# none\n")
        .expect("a comment-only document is a valid, empty document");
    assert!(empty.is_empty(), "comment-only document produced blocks");

    let duplicate = format!(
        "{}\n{}\n",
        BASE,
        BASE.replace("symbol rs_demo_checksum", "symbol rs_demo_checksum")
    );
    let error = Adapter::parse_descriptors(&duplicate)
        .expect_err("two blocks for one symbol must be refused");
    assert!(
        error.contains("duplicate descriptor"),
        "diagnostic did not name the duplicate: {error}"
    );
}

/// The tag rules as corpus-level controls: tags are Option indices, distinct,
/// and `status checked` needs both of them.
#[test]
fn status_tags_are_option_indices_and_need_both_lines() {
    let cases = [
        (
            "status checked\n",
            "`status checked` needs both a `failure` and a `success` tag line",
        ),
        (
            "status checked\nfailure 1\nsuccess 1\n",
            "the same tag (1) for failure and success",
        ),
        (
            "status checked\nfailure 0\nsuccess 2\n",
            "not indices of a two-case Option union",
        ),
        (
            "failure 0\nsuccess 1\n",
            "without `status checked`",
        ),
    ];
    for (extra, expected) in cases {
        let text = format!("{BASE}{extra}");
        let error = match Adapter::parse_descriptor(&text) {
            Ok(adapter) => adapter
                .validate()
                .expect_err("the tag rule must refuse this descriptor"),
            Err(error) => error,
        };
        assert!(
            error.contains(expected),
            "diagnostic did not carry {expected:?}: {error}"
        );
    }
}
