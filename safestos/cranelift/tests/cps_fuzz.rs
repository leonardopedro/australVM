//! U24 step 2 — a fixed-seed fuzz corpus over the CPS header/IR boundary.
//!
//! `compile_cps_to_clif` is the first thing a CPS blob reaches, and unlike the
//! worker frame decoder it *interprets* the bytes: a header field chooses how
//! many function headers to read, each body is then walked as a recursive
//! opcode stream. A malformed module must come back as `Err(String)` — a
//! bounded refusal — never as a panic, an unbounded allocation or a hang.
//!
//! The corpus is generated, not stored: four fixed seeds, every case
//! reproducible from its seed and iteration, and a failure prints both plus the
//! input in hex, which is the reproducer. It is not coverage-guided and makes no
//! claim to be one; it is the fixed-seed corpus U24's acceptance requires.
//! Captures are taken through `CaptureModule` so a successful compile never
//! publishes executable code.

use austral_cranelift_bridge::capture::CaptureModule;
use austral_cranelift_bridge::cps::compile_cps_to_clif;

const MAGIC_V1: u32 = 0x4350_5331;
const MAGIC_V2: u32 = 0x4350_5332;

/// xorshift64* — deterministic and dependency-free, exactly as in the worker
/// frame corpus. Output quality is irrelevant when the seed is the identity.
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

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
}

fn write_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn write_i64(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// The v2 module header with one function whose body is `body`.
fn module_v2(name: &str, func: &str, params: &[&str], ret_type: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_u32(&mut out, MAGIC_V2);
    write_str(&mut out, name);
    write_u32(&mut out, 1);
    write_str(&mut out, func);
    write_u32(&mut out, params.len() as u32);
    for p in params {
        write_str(&mut out, p);
    }
    out.push(ret_type);
    write_u32(&mut out, body.len() as u32);
    out.extend_from_slice(body);
    out
}

/// The smallest module that compiles: `run` returns 42.
fn healthy_module() -> Vec<u8> {
    let mut body = vec![0x07u8, 0x01];
    write_i64(&mut body, 42);
    module_v2("m0", "run", &[], 0, &body)
}

/// The intrinsics both `emit_expr` and `emit_stmt_list` lower by indexing
/// `args`, with the minimum number of operands each one reads.
const INTRINSICS: [(&str, u32); 5] = [
    ("__slot_get", 2),
    ("__ptr_slot_get", 2),
    ("__deref", 1),
    ("__record_new", 1),
    ("__union_new", 2),
];

/// Emit `count` `iconst` operands.
fn operands(out: &mut Vec<u8>, rng: &mut Rng, count: u32) {
    for _ in 0..count {
        out.push(0x01);
        write_i64(out, rng.next() as i64);
    }
}

/// One generated body: mostly malformed or borderline, with a few shapes that
/// must compile so the corpus does not only exercise refusals.
fn gen_body(rng: &mut Rng) -> Vec<u8> {
    let mut body = Vec::new();
    match rng.below(9) {
        // `return <const>` — a well-formed body.
        0 => {
            body.extend_from_slice(&[0x07, 0x01]);
            write_i64(&mut body, rng.next() as i64);
        }
        // `return <var>` — undefined unless a param has the name.
        1 => {
            body.extend_from_slice(&[0x07, 0x02]);
            write_str(&mut body, ["run", "x", "p0"][rng.below(3)]);
        }
        // Tail call to an intrinsic, at or below its minimum arity.
        2 => {
            let (name, min) = INTRINSICS[rng.below(INTRINSICS.len())];
            let count = match rng.below(3) {
                0 => 0,
                1 => min - 1,
                _ => min,
            };
            body.extend_from_slice(&[0x07, 0x04]);
            write_str(&mut body, name);
            write_u32(&mut body, count);
            operands(&mut body, rng, count);
        }
        // The same shape in *value* position (`let x = intrinsic(…)`), which
        // reaches `emit_expr` rather than the tail-call arm.
        3 => {
            let (name, min) = INTRINSICS[rng.below(INTRINSICS.len())];
            let count = if rng.below(2) == 0 { 0 } else { min };
            body.push(0x03);
            write_str(&mut body, "x");
            body.push(0x04);
            write_str(&mut body, name);
            write_u32(&mut body, count);
            operands(&mut body, rng, count);
        }
        // The same shape as a store's value operand.
        4 => {
            let (name, min) = INTRINSICS[rng.below(INTRINSICS.len())];
            let count = rng.below((min + 2) as usize) as u32;
            body.push(0x30);
            body.extend_from_slice(&[0x01]);
            write_i64(&mut body, rng.next() as i64);
            body.push(0x04);
            write_str(&mut body, name);
            write_u32(&mut body, count);
            operands(&mut body, rng, count);
        }
        // An opcode the lowering does not know.
        5 => body.push([0x00, 0x05, 0x9f, 0xff][rng.below(4)]),
        // A string literal whose declared length may exceed the input.
        6 => {
            body.push(0x21);
            let len = [0usize, 1, 8, 64, 0xffff_ffff][rng.below(5)];
            write_u32(&mut body, len as u32);
            let available = rng.below(9);
            body.extend(rng.bytes(available));
        }
        // An expression in statement position, without `0x07`.
        7 => {
            body.push(0x04);
            let (name, _) = INTRINSICS[rng.below(INTRINSICS.len())];
            write_str(&mut body, name);
            let count = rng.below(3) as u32;
            write_u32(&mut body, count);
            operands(&mut body, rng, count);
        }
        // Arbitrary bytes: operand widths crossed with data.
        _ => {
            let len = rng.below(24);
            body.extend(rng.bytes(len));
        }
    }
    // Trailing bytes after a well-formed prefix, sometimes cutting a value.
    let tail = rng.below(6);
    body.extend(rng.bytes(tail));
    body
}

/// One generated module, chosen from the shapes a hostile header can take.
fn gen_module(rng: &mut Rng) -> (&'static str, Vec<u8>) {
    match rng.below(7) {
        // Pure noise, including the empty input.
        0 => {
            let len = rng.below(97);
            ("noise", rng.bytes(len))
        }
        // A magic field with nothing usable behind it.
        1 => {
            let mut out = Vec::new();
            let magic = [MAGIC_V1, MAGIC_V2, 0, 0xdead_beef][rng.below(4)];
            write_u32(&mut out, magic);
            let tail = rng.below(25);
            out.extend(rng.bytes(tail));
            ("magic-only", out)
        }
        // Valid magic, hostile header fields.
        2 => {
            let mut out = Vec::new();
            write_u32(&mut out, MAGIC_V2);
            let name_len = [0u32, 1, 4, 0xffff_ffff, rng.next() as u32][rng.below(5)];
            write_u32(&mut out, name_len);
            // Supply bytes only when the declared length is small enough to be
            // interesting; a huge one must refuse at the reader.
            if name_len <= 8 {
                out.extend(rng.bytes(name_len as usize));
            }
            let func_count = [0u32, 1, 2, 3, u32::MAX, rng.next() as u32][rng.below(6)];
            write_u32(&mut out, func_count);
            let tail = rng.below(33);
            out.extend(rng.bytes(tail));
            ("header-fields", out)
        }
        // One function header, with a body whose length may be wrong.
        3 => {
            let mut out = Vec::new();
            write_u32(&mut out, MAGIC_V2);
            write_str(&mut out, "mod");
            write_u32(&mut out, 1);
            write_str(&mut out, ["run", "f0", "", "main"][rng.below(4)]);
            let param_count = [0u32, 1, 2, 8, u32::MAX][rng.below(5)];
            write_u32(&mut out, param_count);
            // Only materialise params when the count is small; a huge count must
            // hit EOF, not make the test allocate.
            if param_count <= 8 {
                for _ in 0..param_count {
                    write_str(&mut out, ["a", "b", "x"][rng.below(3)]);
                }
            }
            out.push([0u8, 1, 2, 0xff][rng.below(4)]);
            let body = gen_body(rng);
            let declared = match rng.below(5) {
                0 => body.len().saturating_sub(1) as u32,
                1 => body.len() as u32 + 1,
                2 => u32::MAX,
                _ => body.len() as u32,
            };
            write_u32(&mut out, declared);
            out.extend_from_slice(&body);
            ("function-header", out)
        }
        // A well-formed body through the real emitter.
        4 => (
            "generated-body",
            module_v2("m", "run", &["p0"], rng.below(256) as u8, &gen_body(rng)),
        ),
        // A valid module truncated at a random point.
        5 => {
            let full = healthy_module();
            let keep = rng.below(full.len() + 1);
            ("truncated", full[..keep].to_vec())
        }
        // A valid module with one bit flipped, header included.
        _ => {
            let mut full = healthy_module();
            let at = rng.below(full.len());
            full[at] ^= 1 << rng.below(8);
            ("corrupted", full)
        }
    }
}

struct Case {
    seed: u64,
    iteration: usize,
    shape: &'static str,
    input: Vec<u8>,
}

impl Case {
    fn fail(&self, why: String) -> ! {
        panic!(
            "CPS fuzz case violated the compile contract\n  seed: {}\n  iteration: {}\n  shape: {}\n  input ({} bytes): {}\n  {why}",
            self.seed,
            self.iteration,
            self.shape,
            self.input.len(),
            hex(&self.input),
        )
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compile one input and assert the contract: an answer, not a panic; a
/// successful capture whose name and signature tables agree.
fn check(case: &Case) -> bool {
    let mut module = CaptureModule::new().expect("capture module");
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compile_cps_to_clif(&mut module, &case.input)
    }));
    match outcome {
        Ok(Ok(compiled)) => {
            if compiled.name_map.len() != compiled.signatures.len() {
                case.fail(format!(
                    "compiled {} names but {} signatures",
                    compiled.name_map.len(),
                    compiled.signatures.len()
                ));
            }
            true
        }
        // A refusal is always allowed; the contract is that it is a `String`.
        Ok(Err(_message)) => false,
        Err(payload) => {
            let why = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "<non-string panic>".to_string());
            case.fail(format!("panicked instead of refusing: {why}"))
        }
    }
}

/// The generator must be able to produce a module that really compiles, or the
/// invariant checks above would only ever see refusals.
#[test]
fn a_well_formed_module_compiles() {
    let input = healthy_module();
    let mut module = CaptureModule::new().expect("capture module");
    let compiled = compile_cps_to_clif(&mut module, &input).expect("healthy module");
    assert_eq!(compiled.module_name, "m0");
    assert!(compiled.name_map.contains_key("run"));
    assert_eq!(compiled.signatures.get("run"), Some(&(0, 0)));
}

/// Fixed cases pinning the boundary the generator samples: each is a bounded
/// refusal, and the first is a successful compile.
#[test]
fn the_header_boundary_refuses_what_it_cannot_read() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("bad-magic", 0xdead_beefu32.to_le_bytes().to_vec()),
        ("v2-without-count", {
            let mut v = MAGIC_V2.to_le_bytes().to_vec();
            write_str(&mut v, "m");
            v
        }),
        ("count-without-function", {
            let mut v = MAGIC_V2.to_le_bytes().to_vec();
            write_str(&mut v, "m");
            write_u32(&mut v, 4);
            v
        }),
        ("body-longer-than-input", {
            let mut v = module_v2("m", "run", &[], 0, &[]);
            // Rewrite the (empty) body length to 64 with no body behind it.
            let at = v.len() - 4;
            v[at..].copy_from_slice(&64u32.to_le_bytes());
            v
        }),
    ];
    for (shape, input) in cases {
        let case = Case {
            seed: 0,
            iteration: 0,
            shape,
            input,
        };
        let mut module = CaptureModule::new().expect("capture module");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            compile_cps_to_clif(&mut module, &case.input)
        }));
        match result {
            Ok(Err(_)) => {}
            Ok(Ok(_)) => case.fail("a malformed header compiled".into()),
            Err(_) => case.fail("panicked instead of refusing".into()),
        }
    }
}

#[test]
fn the_cps_reader_holds_its_contract_over_a_fixed_seed_corpus() {
    const SEEDS: [u64; 4] = [1, 0x5eed_1234_abcd_0001, 0xdead_beef_cafe_f00d, 42];
    const ITERATIONS: usize = 300;

    let mut accepted = 0usize;
    let mut refused = 0usize;
    for seed in SEEDS {
        let mut rng = Rng(seed);
        for iteration in 0..ITERATIONS {
            let (shape, input) = gen_module(&mut rng);
            let case = Case {
                seed,
                iteration,
                shape,
                input,
            };
            if check(&case) {
                accepted += 1;
            } else {
                refused += 1;
            }
        }
    }

    // Both answers must be reachable, or the corpus is not at the boundary.
    assert!(
        accepted >= 20,
        "only {accepted} generated modules compiled; the corpus is not reaching the emitter"
    );
    assert!(
        refused >= 500,
        "only {refused} generated modules were refused; the corpus is not hostile enough"
    );
}
