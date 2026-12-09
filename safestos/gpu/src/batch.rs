//! L12 stage A: admitting a GPU batch from a sandboxed module, on the host,
//! with no device.
//!
//! A module never holds a queue, a texture, a buffer handle or a device. It
//! sends a **batch**: one `ipc::Message` field tagged [`GPU_TAG_BATCH`], whose
//! body this module decodes. The body names a kernel artifact by its canonical
//! IR digest, carries the input element words with explicit lengths, and states
//! a dispatch shape — the same three things a host-built run has, and nothing
//! else. There is no pointer, no handle and no `VkDevice` in the grammar.
//!
//! The digest is where the safety property lives. [`Artifacts::admit`] is the
//! only way into the table [`admit`] reads, and it refuses a bundle whose
//! `ir_sha256`/`wgsl_sha256` do not reproduce from the bundle's own bytes, or
//! whose shader does not pass [`crate::validate::validate_wgsl`] (Naga, then
//! `wrapper::audit`). So *a digest in the table is a digest the host has
//! validated*, and a batch naming anything else is refused
//! (`LFI_GPU_ARTIFACT`) — there is no path in this module by which unvalidated
//! shader bytes reach a driver.
//!
//! Nothing here submits. The returned [`AdmittedBatch`] is the *decision*, and
//! it is measured against a [`BatchBudget`]: the workgroups one dispatch may
//! ask for, the invocations (samples) it may run, and the bytes it may reserve.
//! All three are checked before submission because a mobile GPU that spends
//! seconds in one dispatch can reset the device or freeze the phone. A refusal
//! is `LFI-7154` here and `LIMIT_REFUSED` (-4) in the module-visible GPU
//! service convention ([`service_status`]), whichever cap was crossed.
//!
//! The tier itself is host-granted, not claimed: `[limits] gpu = "batch"` in
//! the module manifest is a *request*, and `ModuleHost::check_gpu_grant`
//! (`safestos/cranelift/src/module.rs`, `LFI-7155`) refuses it on a host that
//! did not grant it. Timing suppression and the replayer-process split are
//! specified in L12 stage C and are not built; the transport glue that reads
//! the field out of a ring slot or a port inbox and calls [`admit`] is the
//! bridge's, not this crate's.
//!
//! Refusals, in the `LFI-71xx` IPC family:
//! - `LFI-7150` — the bytes are not a batch: wrong version, a length past the
//!   remaining body, a buffer count or digest outside the grammar, trailing
//!   bytes, or a body larger than one message field.
//! - `LFI-7151` — the batch names a schema or a digest this host has not
//!   validated (or the schema disagrees with the artifact it names).
//! - `LFI-7152` — the buffers do not match the artifact: wrong count, unequal
//!   lengths, a length that is not whole 32-bit words, or an input set that
//!   fails the same preflight the host's own run uses ([`crate::run::preflight`]).
//! - `LFI-7153` — the dispatch shape disagrees with the artifact's element
//!   count (`ceil(n / 64)`), so a batch cannot ask for less work than the
//!   inputs need and be admitted silently.
//! - `LFI-7154` — the batch exceeds a per-batch budget: more workgroups than the
//!   dispatch budget, more invocations than the sample budget, or more bytes
//!   (inputs plus the output) than the byte budget.

use std::collections::HashMap;

use crate::run::{preflight, LimitsView};
use crate::schema::{sha256_hex, KernelBundle, MAX_ELEMENTS, SCHEMA, WORKGROUP_SIZE};

/// The bytes are not a batch body this grammar admits.
pub const LFI_GPU_FRAME: &str = "LFI-7150";
/// The batch names a schema or digest this host has not validated.
pub const LFI_GPU_ARTIFACT: &str = "LFI-7151";
/// The buffers do not match the artifact's input set.
pub const LFI_GPU_INPUTS: &str = "LFI-7152";
/// The dispatch shape disagrees with the artifact.
pub const LFI_GPU_DISPATCH: &str = "LFI-7153";
/// The batch exceeds a per-batch dispatch, sample or byte budget.
pub const LFI_GPU_BUDGET: &str = "LFI-7154";

/// The GPU service status a budget refusal reports
/// (`service::LIMIT_REFUSED`).
/// Declared here so admission is decidable without the `service` feature; the
/// `batch_status_codes_match_the_service` test holds the two equal when it is
/// on.
pub const LIMIT_REFUSED: i64 = -4;
/// The GPU service status for a batch naming an artifact this host has not
/// validated (`service::BUNDLE_REFUSED`).
pub const BUNDLE_REFUSED: i64 = -2;
/// The GPU service status for a batch outside the grammar or its artifact's
/// inputs (`service::INVALID_ARGUMENT`).
pub const INVALID_ARGUMENT: i64 = -1;

/// The module-visible status for a refused batch. A transport reports what
/// [`admit`] and [`GpuBatch::decode`] refused as this, so a module learns the
/// class of refusal without the host's message text: budgets are
/// `LIMIT_REFUSED`, an artifact the host has not validated is `BUNDLE_REFUSED`,
/// and everything else is `INVALID_ARGUMENT`.
pub fn service_status(error: &str) -> i64 {
    if error.starts_with(LFI_GPU_BUDGET) {
        LIMIT_REFUSED
    } else if error.starts_with(LFI_GPU_ARTIFACT) {
        BUNDLE_REFUSED
    } else {
        INVALID_ARGUMENT
    }
}

/// The per-batch budgets a deployment grants. A batch is measured against all
/// three before it is admitted; the refusal names the cap it crossed while the
/// module sees the same `LIMIT_REFUSED` status whichever one it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchBudget {
    /// Workgroups in one dispatch.
    pub max_workgroups: u32,
    /// Invocations in one dispatch. One sample is one workgroup lane, so a
    /// dispatch of `g` workgroups runs `g * WORKGROUP_SIZE` samples.
    pub max_samples: u64,
    /// Inputs plus output: the bytes a submission reserves.
    pub max_bytes: u64,
}

impl Default for BatchBudget {
    /// A frame-scale batch for a mobile device: 64 workgroups (4,096 samples)
    /// inside 256 KiB of storage. A deployment that knows its adapter can raise
    /// any of the three; the release caps still bound a batch (an input is at
    /// most [`MAX_ELEMENTS`] elements and its body at most [`MAX_BATCH_BYTES`]).
    fn default() -> Self {
        Self {
            max_workgroups: 64,
            max_samples: 4_096,
            max_bytes: 256 * 1024,
        }
    }
}

impl BatchBudget {
    /// The largest batch one L9 message field can carry: 256 workgroups
    /// (16,384 samples) inside 256 KiB. A raised budget cannot admit a batch
    /// the frame grammar could not deliver, so this is the ceiling a measurement
    /// at a raised cap can name.
    pub const FRAME: BatchBudget = BatchBudget {
        max_workgroups: 256,
        max_samples: 16_384,
        max_bytes: 256 * 1024,
    };

    /// The budget a [`crate::batch::admit`] caller names: `default` or `frame`.
    pub fn named(name: &str) -> Option<BatchBudget> {
        match name {
            "default" => Some(BatchBudget::default()),
            "frame" => Some(BatchBudget::FRAME),
            _ => None,
        }
    }
}

/// The `ipc::Message` field tag carrying a GPU batch (L12 stage A). The outer
/// framing is L9's (`safestos/cranelift/src/ipc.rs`); this tag and the body
/// below are this section's.
pub const GPU_TAG_BATCH: u16 = 0x7601;

/// The batch body's version. A body of any other version is not reinterpreted.
pub const BATCH_VERSION: u8 = 1;

/// The largest batch body this grammar admits. A batch is the body of one L9
/// message field, and an L9 message is capped at 64 KiB
/// (`ipc::MAX_MESSAGE_BYTES` in the bridge), so a batch can never be larger
/// than the message that carries it.
pub const MAX_BATCH_BYTES: usize = 64 * 1024;

/// The most buffers one batch may name. An artifact's arity is far below this;
/// the cap exists so a body cannot spend the message's bytes on a count.
pub const MAX_BATCH_BUFFERS: usize = 16;

/// One digest, canonically. The grammar accepts exactly the form
/// [`crate::schema::sha256_hex`] writes: 64 lowercase hex characters.
fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A GPU batch as a module sends it: an artifact digest, input element words and
/// a dispatch shape. Every field is data; none of them names host memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuBatch {
    /// The artifact schema the module believes it is naming.
    pub schema: String,
    /// The artifact's canonical IR digest ([`KernelBundle::ir_sha256`]).
    pub ir_sha256: String,
    /// One entry per input binding, each a multiple of four bytes (little-endian
    /// 32-bit element words).
    pub inputs: Vec<Vec<u8>>,
    /// The requested dispatch, in workgroups of
    /// [`crate::schema::WORKGROUP_SIZE`] invocations.
    pub workgroups: u32,
}

impl GpuBatch {
    /// The input words, little-endian, from the bytes the module sent. A length
    /// that is not whole 32-bit words is refused here, so an executor that reads
    /// this cannot be handed a half word.
    pub fn words(&self) -> Result<Vec<Vec<u32>>, String> {
        let mut words = Vec::with_capacity(self.inputs.len());
        for (index, input) in self.inputs.iter().enumerate() {
            if input.len() % 4 != 0 {
                return Err(format!(
                    "{LFI_GPU_INPUTS}: input {index} is {} byte(s), not whole 32-bit words",
                    input.len()
                ));
            }
            let (whole, _) = input.as_chunks::<4>();
            words.push(
                whole
                    .iter()
                    .map(|word| u32::from_le_bytes(*word))
                    .collect::<Vec<u32>>(),
            );
        }
        Ok(words)
    }

    /// Frame the body. Every cap is enforced here as well as on decode, so the
    /// host cannot build a batch its own [`GpuBatch::decode`] would refuse.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if !is_digest(&self.ir_sha256) {
            return Err(format!(
                "{LFI_GPU_FRAME}: {:?} is not a 64-character lowercase hex digest",
                self.ir_sha256
            ));
        }
        if self.inputs.len() > MAX_BATCH_BUFFERS {
            return Err(format!(
                "{LFI_GPU_FRAME}: {} buffer(s) exceed the cap of {MAX_BATCH_BUFFERS}",
                self.inputs.len()
            ));
        }
        let mut out = Vec::new();
        out.push(BATCH_VERSION);
        push_text(&mut out, &self.schema)?;
        push_text(&mut out, &self.ir_sha256)?;
        out.extend_from_slice(&(self.inputs.len() as u32).to_le_bytes());
        for input in &self.inputs {
            let len = u32::try_from(input.len())
                .map_err(|_| format!("{LFI_GPU_FRAME}: a buffer is longer than u32"))?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(input);
        }
        out.extend_from_slice(&self.workgroups.to_le_bytes());
        if out.len() > MAX_BATCH_BYTES {
            return Err(format!(
                "{LFI_GPU_FRAME}: {}-byte body exceeds the cap of {MAX_BATCH_BYTES}",
                out.len()
            ));
        }
        Ok(out)
    }

    /// Parse a body. The size cap is checked before a byte is read, and each
    /// declared length is checked against what remains before the body it
    /// describes is touched, so a truncated or hostile body is refused without
    /// reading past it.
    pub fn decode(body: &[u8]) -> Result<GpuBatch, String> {
        if body.len() > MAX_BATCH_BYTES {
            return Err(format!(
                "{LFI_GPU_FRAME}: {}-byte body exceeds the cap of {MAX_BATCH_BYTES}",
                body.len()
            ));
        }
        let mut reader = Reader { body, pos: 0 };
        let version = reader.u8()?;
        if version != BATCH_VERSION {
            return Err(format!(
                "{LFI_GPU_FRAME}: batch version {version} is not {BATCH_VERSION}"
            ));
        }
        let schema = reader.text()?;
        let ir_sha256 = reader.text()?;
        if !is_digest(&ir_sha256) {
            return Err(format!(
                "{LFI_GPU_FRAME}: the artifact digest is not 64 lowercase hex characters"
            ));
        }
        let count = reader.u32()? as usize;
        if count > MAX_BATCH_BUFFERS {
            return Err(format!(
                "{LFI_GPU_FRAME}: a {count}-buffer batch exceeds the cap of \
                 {MAX_BATCH_BUFFERS}"
            ));
        }
        let mut inputs = Vec::with_capacity(count);
        for _ in 0..count {
            let len = reader.u32()? as usize;
            if len > MAX_ELEMENTS as usize * 4 {
                return Err(format!(
                    "{LFI_GPU_FRAME}: a {len}-byte buffer exceeds the release limit of \
                     {MAX_ELEMENTS} elements"
                ));
            }
            inputs.push(reader.take(len)?.to_vec());
        }
        let workgroups = reader.u32()?;
        if reader.pos != body.len() {
            return Err(format!(
                "{LFI_GPU_FRAME}: {} trailing byte(s) after the dispatch shape",
                body.len() - reader.pos
            ));
        }
        Ok(GpuBatch {
            schema,
            ir_sha256,
            inputs,
            workgroups,
        })
    }
}

fn push_text(out: &mut Vec<u8>, text: &str) -> Result<(), String> {
    let len = u32::try_from(text.len())
        .map_err(|_| format!("{LFI_GPU_FRAME}: a text field is longer than u32"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

struct Reader<'a> {
    body: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| format!("{LFI_GPU_FRAME}: a declared length overflows the body"))?;
        if end > self.body.len() {
            return Err(format!(
                "{LFI_GPU_FRAME}: a declared length of {n} byte(s) runs past the remaining {}",
                self.body.len() - self.pos
            ));
        }
        let slice = &self.body[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn text(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| format!("{LFI_GPU_FRAME}: a text field is not UTF-8"))
    }
}

/// The artifacts this host has validated, keyed by canonical IR digest. There is
/// no other constructor and no setter: [`Artifacts::admit`] validates before it
/// inserts, which is what makes "a digest in this table is a validated digest"
/// true by construction rather than by convention.
#[derive(Default)]
pub struct Artifacts {
    by_digest: HashMap<String, ValidatedArtifact>,
}

struct ValidatedArtifact {
    bundle: KernelBundle,
    wgsl_sha256: String,
}

impl Artifacts {
    pub fn new() -> Self {
        Self::default()
    }

    /// Validate a bundle and its shader, then remember it. The digests must
    /// reproduce from the bundle's own bytes — a stale `ir_sha256` would
    /// otherwise let a module address bytes the host never checked — and the
    /// shader must pass Naga and the wrapper audit.
    pub fn admit(&mut self, bundle: KernelBundle, wgsl: &str) -> Result<String, String> {
        if bundle.schema != SCHEMA {
            return Err(format!(
                "bundle schema is {:?}, expected {SCHEMA:?}",
                bundle.schema
            ));
        }
        let canonical = bundle.kernel_ir.canonical_bytes()?;
        let ir_sha256 = sha256_hex(&canonical);
        if bundle.ir_sha256 != ir_sha256 {
            return Err(format!(
                "bundle says ir_sha256={}, its canonical IR hashes to {ir_sha256}",
                bundle.ir_sha256
            ));
        }
        let wgsl_sha256 = sha256_hex(wgsl.as_bytes());
        if bundle.wgsl_sha256 != wgsl_sha256 {
            return Err(format!(
                "bundle says wgsl_sha256={}, the shader hashes to {wgsl_sha256}",
                bundle.wgsl_sha256
            ));
        }
        crate::validate::validate_wgsl(wgsl, &bundle)
            .map_err(|e| format!("shader did not validate: {e}"))?;
        self.by_digest.insert(
            ir_sha256.clone(),
            ValidatedArtifact {
                bundle,
                wgsl_sha256,
            },
        );
        Ok(ir_sha256)
    }

    pub fn len(&self) -> usize {
        self.by_digest.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_digest.is_empty()
    }

    /// The validated bundle behind a digest. The table holds only bundles whose
    /// digests reproduced from their own bytes and whose shader passed
    /// [`crate::validate::validate_wgsl`], so a lookup here is an executor's
    /// proof that the IR it is about to run was checked by this host.
    pub fn bundle(&self, ir_sha256: &str) -> Option<&KernelBundle> {
        self.by_digest
            .get(ir_sha256)
            .map(|artifact| &artifact.bundle)
    }
}

/// What the host admits for one batch: the words to stage, the dispatch the
/// artifact's shape implies, and the digests that decision rests on. It carries
/// no device handle, because stage A never opens one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedBatch {
    pub ir_sha256: String,
    pub wgsl_sha256: String,
    pub n: usize,
    pub groups: u32,
    /// Inputs plus output, the bytes a submission would reserve.
    pub bytes: u64,
    pub inputs: Vec<Vec<u32>>,
}

impl AdmittedBatch {
    /// The admitted decision as the wire body an executor receives. The frame
    /// carries the words the host decided on and the dispatch it accepted, not
    /// the module's original body, so a worker cannot be handed a batch the host
    /// did not admit.
    pub fn wire_batch(&self) -> Result<GpuBatch, String> {
        let inputs = self
            .inputs
            .iter()
            .map(|words| words.iter().flat_map(|word| word.to_le_bytes()).collect())
            .collect();
        let batch = GpuBatch {
            schema: SCHEMA.to_string(),
            ir_sha256: self.ir_sha256.clone(),
            inputs,
            workgroups: self.groups,
        };
        batch.encode()?;
        Ok(batch)
    }
}

/// Decide one batch against the validated artifacts, the adapter facts the
/// host's own preflight uses, and the per-batch budgets.
pub fn admit(
    artifacts: &Artifacts,
    batch: &GpuBatch,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<AdmittedBatch, String> {
    let artifact = artifacts.by_digest.get(&batch.ir_sha256).ok_or_else(|| {
        format!(
            "{LFI_GPU_ARTIFACT}: the batch names artifact {}, which this host has not validated",
            batch.ir_sha256
        )
    })?;
    if batch.schema != artifact.bundle.schema {
        return Err(format!(
            "{LFI_GPU_ARTIFACT}: the batch names schema {:?}, artifact {} is {:?}",
            batch.schema, batch.ir_sha256, artifact.bundle.schema
        ));
    }
    let arity = artifact.bundle.input_arity as usize;
    if batch.inputs.len() != arity {
        return Err(format!(
            "{LFI_GPU_INPUTS}: artifact {} takes {arity} input(s), the batch carries {}",
            batch.ir_sha256,
            batch.inputs.len()
        ));
    }
    let words = batch.words()?;
    let flight = preflight(&artifact.bundle, &words, limits)
        .map_err(|e| format!("{LFI_GPU_INPUTS}: {e}"))?;
    if batch.workgroups != flight.groups {
        return Err(format!(
            "{LFI_GPU_DISPATCH}: the batch asks for {} workgroup(s), artifact {} implies \
             {} for N = {}",
            batch.workgroups, batch.ir_sha256, flight.groups, flight.n
        ));
    }
    if batch.workgroups > budget.max_workgroups {
        return Err(format!(
            "{LFI_GPU_BUDGET}: the batch asks for {} workgroup(s), the dispatch budget is {}",
            batch.workgroups, budget.max_workgroups
        ));
    }
    let samples = flight.groups as u64 * WORKGROUP_SIZE as u64;
    if samples > budget.max_samples {
        return Err(format!(
            "{LFI_GPU_BUDGET}: the batch runs {samples} sample(s), the sample budget is {}",
            budget.max_samples
        ));
    }
    let bytes = flight
        .bytes
        .checked_mul(arity as u64 + 1)
        .ok_or_else(|| format!("{LFI_GPU_BUDGET}: the batch's size overflows"))?;
    if bytes > budget.max_bytes {
        return Err(format!(
            "{LFI_GPU_BUDGET}: the batch reserves {bytes} byte(s), the ceiling is {}",
            budget.max_bytes
        ));
    }
    Ok(AdmittedBatch {
        ir_sha256: batch.ir_sha256.clone(),
        wgsl_sha256: artifact.wgsl_sha256.clone(),
        n: flight.n,
        groups: flight.groups,
        bytes,
        inputs: words,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_round_trips_its_fields() {
        let batch = GpuBatch {
            schema: SCHEMA.to_string(),
            ir_sha256: "a".repeat(64),
            inputs: vec![vec![0, 0, 0, 0], vec![1, 0, 0, 0]],
            workgroups: 1,
        };
        let body = batch.encode().unwrap();
        assert_eq!(GpuBatch::decode(&body).unwrap(), batch);
    }

    #[test]
    fn a_body_with_a_trailing_byte_or_another_version_is_refused() {
        let digest = "b".repeat(64);
        let batch = GpuBatch {
            schema: SCHEMA.to_string(),
            ir_sha256: digest,
            inputs: Vec::new(),
            workgroups: 0,
        };
        let mut body = batch.encode().unwrap();
        body.push(0);
        let error = GpuBatch::decode(&body).unwrap_err();
        assert!(error.starts_with(LFI_GPU_FRAME), "{error}");
        assert!(error.contains("trailing"), "{error}");

        let mut body = batch.encode().unwrap();
        body[0] = BATCH_VERSION + 1;
        let error = GpuBatch::decode(&body).unwrap_err();
        assert!(error.contains("version"), "{error}");
    }

    #[cfg(feature = "service")]
    #[test]
    fn batch_status_codes_match_the_service() {
        assert_eq!(LIMIT_REFUSED, crate::service::LIMIT_REFUSED);
        assert_eq!(BUNDLE_REFUSED, crate::service::BUNDLE_REFUSED);
        assert_eq!(INVALID_ARGUMENT, crate::service::INVALID_ARGUMENT);
    }

    #[test]
    fn a_digest_that_is_not_lowercase_hex_is_refused_at_both_ends() {
        let batch = GpuBatch {
            schema: SCHEMA.to_string(),
            ir_sha256: "A".repeat(64),
            inputs: Vec::new(),
            workgroups: 0,
        };
        assert!(batch.encode().is_err());
    }
}
