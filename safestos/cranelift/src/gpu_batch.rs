//! L12 stage B: the transport glue between the L9 message path and GPU batch
//! admission.
//!
//! A module sends one L9 message whose single field is tagged
//! [`GPU_TAG_BATCH`] and whose `Wire::Bytes` body is a `GpuBatch`. The host
//! pops that message from the ring page it handed the module (Mode A) or from
//! the port inbox (Mode B) — the same two sinks `crate::ui` reads — extracts
//! the one field, decodes the body, and calls `batch::admit`.
//!
//! The bytes this glue sees are the message layer's **copy**: a port message
//! is copied on send and again on receive, and a ring slot is popped into an
//! owned field by `ipc::ring_pop` before the body is decoded. A module cannot
//! rewrite the batch between admission and submission, because by then the
//! bytes are host memory and the module has no reference to them.
//!
//! Exactly one field is accepted. An extra field would be a channel this
//! grammar does not define, so it is refused rather than ignored. The tier was
//! decided at load (`LFI-7155` in `ModuleHost`), and the budgets are the
//! host's `BatchBudget`, never the message's.
//!
//! This module is behind the `gpu-batch` feature: the GPU crate's default
//! build carries Naga for shader validation, which the JIT does not otherwise
//! need.

use avm_gpu::batch::{
    admit, AdmittedBatch, Artifacts, BatchBudget, GpuBatch, GPU_TAG_BATCH, LFI_GPU_FRAME,
};
use avm_gpu::run::LimitsView;

use crate::ipc::{self, Message, PortHandle, PortTable, RingLayout, Wire};

/// Frame a batch as the one-field message a module sends. This is the sender
/// half: the bytes are the same whether the sink is a ring slot (Mode A) or a
/// port inbox (Mode B).
pub fn batch_message(batch: &GpuBatch) -> Result<Message, String> {
    Ok(Message::new(vec![(GPU_TAG_BATCH, Wire::Bytes(batch.encode()?))]))
}

/// The body of the one field that carries a batch, and nothing else. The
/// refusal is `LFI-7150`: a message that is not this frame is not a batch.
fn batch_field(message: &Message) -> Result<&[u8], String> {
    match message.fields.as_slice() {
        [(GPU_TAG_BATCH, Wire::Bytes(body))] => Ok(body),
        [(field_tag, wire)] if *field_tag == GPU_TAG_BATCH => Err(format!(
            "{LFI_GPU_FRAME}: the batch field must hold bytes, got {}",
            wire_name(wire)
        )),
        fields => Err(format!(
            "{LFI_GPU_FRAME}: expected one field tagged {GPU_TAG_BATCH:#06x}, got {} field(s)",
            fields.len()
        )),
    }
}

fn wire_name(wire: &Wire) -> &'static str {
    match wire {
        Wire::Int(_) => "an integer",
        Wire::Bytes(_) => "bytes",
        Wire::Text(_) => "text",
        Wire::Node(_) => "a node",
    }
}

/// Admit the batch a decoded message carries. The message is host memory by
/// the time this runs, and the digest must be one `Artifacts::admit` validated.
pub fn admit_message(
    message: &Message,
    artifacts: &Artifacts,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<AdmittedBatch, String> {
    let batch = GpuBatch::decode(batch_field(message)?)?;
    admit(artifacts, &batch, limits, budget)
}

/// Mode A: pop one batch from the ring page the host installed and admit it.
/// An empty ring is a refusal rather than an empty batch: the module asked to
/// submit and did not send one.
pub fn admit_from_ring(
    arena: &mut [u8],
    layout: RingLayout,
    generation: u64,
    artifacts: &Artifacts,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<AdmittedBatch, String> {
    let message = ipc::ring_pop(arena, layout, generation)?
        .ok_or_else(|| format!("{LFI_GPU_FRAME}: the ring holds no GPU batch to admit"))?;
    admit_message(&message, artifacts, limits, budget)
}

/// Mode B: the same batch arriving as a port message.
pub fn admit_from_port(
    table: &mut PortTable,
    handle: PortHandle,
    session: u64,
    artifacts: &Artifacts,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<AdmittedBatch, String> {
    let message = table.recv(handle, session)?;
    admit_message(&message, artifacts, limits, budget)
}
