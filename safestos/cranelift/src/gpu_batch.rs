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
//! The module's half is [`au_gpu_submit`]: the JIT runtime symbol a module
//! calls with the bytes it holds (an [L12 stage B](../../plan_lfi.md) sender,
//! registered only under `gpu-batch`). It frames those bytes as the one
//! [`GPU_TAG_BATCH`] field and leaves the message in the host's **inbox** —
//! the ring page or port queue the host installed — so admission reads the
//! same two sinks a message from anywhere else would. [`drain_inbox`] is the
//! host's loop: it pops every pending message and admits each one until the
//! sink is empty, which is what makes `admit_from_ring`/`admit_from_port`
//! reachable from a running host instead of only from a test.
//!
//! This module is behind the `gpu-batch` feature: the GPU crate's default
//! build carries Naga for shader validation, which the JIT does not otherwise
//! need.

use std::sync::Mutex;

use avm_gpu::batch::{
    admit, AdmittedBatch, Artifacts, BatchBudget, GpuBatch, GPU_TAG_BATCH, LFI_GPU_FRAME,
    MAX_BATCH_BYTES,
};
use avm_gpu::run::LimitsView;

use crate::cps;
use crate::ipc::{self, Message, PortHandle, PortTable, RingLayout, Wire};

/// Frame a batch as the one-field message a module sends. This is the sender
/// half: the bytes are the same whether the sink is a ring slot (Mode A) or a
/// port inbox (Mode B).
pub fn batch_message(batch: &GpuBatch) -> Result<Message, String> {
    Ok(Message::new(vec![(
        GPU_TAG_BATCH,
        Wire::Bytes(batch.encode()?),
    )]))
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

/// Mode A, one message: pop a batch from the ring page the host installed and
/// admit it. `Ok(None)` is an empty ring — not an empty batch — which the
/// host loop treats as "nothing to do" and [`admit_from_ring`] treats as a
/// module that asked to submit and sent nothing.
pub fn try_admit_from_ring(
    arena: &mut [u8],
    layout: RingLayout,
    generation: u64,
    artifacts: &Artifacts,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<Option<AdmittedBatch>, String> {
    match ipc::ring_pop(arena, layout, generation)? {
        None => Ok(None),
        Some(message) => admit_message(&message, artifacts, limits, budget).map(Some),
    }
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
    try_admit_from_ring(arena, layout, generation, artifacts, limits, budget)?
        .ok_or_else(|| format!("{LFI_GPU_FRAME}: the ring holds no GPU batch to admit"))
}

/// Mode B, one message. `Ok(None)` is an empty queue; a foreign or retired
/// handle is still `LFI-7110`, never an empty queue.
pub fn try_admit_from_port(
    table: &mut PortTable,
    handle: PortHandle,
    session: u64,
    artifacts: &Artifacts,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<Option<AdmittedBatch>, String> {
    match table.try_recv(handle, session)? {
        None => Ok(None),
        Some(message) => admit_message(&message, artifacts, limits, budget).map(Some),
    }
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
    try_admit_from_port(table, handle, session, artifacts, limits, budget)?
        .ok_or_else(|| format!("{LFI_GPU_FRAME}: the port inbox holds no GPU batch to admit"))
}

// ---------------------------------------------------------------------------
// The host's inbox: the sink `au_gpu_submit` writes and `drain_inbox` reads
// ---------------------------------------------------------------------------

/// Where the module's submissions land. One host process installs one sink;
/// a second install is refused rather than silently redirecting a live module.
enum Inbox {
    Ring {
        base: u64,
        len: usize,
        layout: RingLayout,
        generation: u64,
    },
    Port {
        table: PortTable,
        handle: PortHandle,
        session: u64,
    },
}

static INBOX: Mutex<Option<Inbox>> = Mutex::new(None);

fn inbox_lock() -> Result<std::sync::MutexGuard<'static, Option<Inbox>>, String> {
    INBOX
        .lock()
        .map_err(|_| format!("{LFI_GPU_FRAME}: the batch inbox lock is poisoned"))
}

/// Install the ring page the host handed the module as the submission sink.
/// `base`/`len` are the page's own bounds, so `au_gpu_submit` refuses a
/// pointer outside them before it frames anything.
pub fn install_ring_inbox(
    base: u64,
    len: usize,
    layout: RingLayout,
    generation: u64,
) -> Result<(), String> {
    let mut slot = inbox_lock()?;
    if slot.is_some() {
        return Err(format!(
            "{LFI_GPU_FRAME}: this host already has a batch inbox installed"
        ));
    }
    *slot = Some(Inbox::Ring {
        base,
        len,
        layout,
        generation,
    });
    Ok(())
}

/// Install a port queue as the submission sink. The host keeps the handle;
/// `au_gpu_submit` sends on the same session and `drain_inbox` receives.
pub fn install_port_inbox(session: u64, capacity: usize) -> Result<(), String> {
    let mut slot = inbox_lock()?;
    if slot.is_some() {
        return Err(format!(
            "{LFI_GPU_FRAME}: this host already has a batch inbox installed"
        ));
    }
    let mut table = PortTable::new();
    let handle = table.open(session, capacity)?;
    *slot = Some(Inbox::Port {
        table,
        handle,
        session,
    });
    Ok(())
}

/// Remove the installed sink, if any. Returns whether one was installed.
pub fn remove_inbox() -> bool {
    match INBOX.lock() {
        Ok(mut slot) => slot.take().is_some(),
        Err(poisoned) => poisoned.into_inner().take().is_some(),
    }
}

/// `au_gpu_submit`'s answers. The module sees one integer; zero is "framed and
/// left in the host's inbox", and every failure is distinguishable without a
/// second call. A refusal here is about the *transport*, never admission: the
/// batch is admitted (and its budget applied) by the host's drain.
pub const SUBMIT_ACCEPTED: i64 = 0;
pub const SUBMIT_NO_INBOX: i64 = -1;
pub const SUBMIT_BAD_BUFFER: i64 = -2;
pub const SUBMIT_TRANSPORT_REFUSED: i64 = -3;

/// The JIT runtime symbol a module calls to submit a batch: `ptr`/`len` name
/// bytes the module holds inside **its own arena**. The bytes are copied out
/// before framing, so a module that keeps writing after the call cannot
/// change what the host admits. The declared batch cap is checked here as
/// well, so an oversized body is refused before it allocates a frame.
#[no_mangle]
pub extern "C" fn au_gpu_submit(ptr: i64, len: i64) -> i64 {
    if len < 0 || len as usize > MAX_BATCH_BYTES {
        return SUBMIT_BAD_BUFFER;
    }
    // L2: the call step was paid at the call site, but copying the body out of
    // the module's arena is host work proportional to its length, so the bytes
    // are charged before the copy (`MAX_BATCH_BYTES` bounds it, but a budget
    // smaller than that must still refuse an oversized body).
    cps::global_fuel_charge(len / cps::HOST_BYTES_PER_STEP);
    let start = ptr as u64;
    let len = len as usize;
    if len > 0 {
        let end = match start.checked_add(len as u64 - 1) {
            Some(end) => end,
            None => return SUBMIT_BAD_BUFFER,
        };
        if !cps::arena_owns(start) || !cps::arena_owns(end) {
            return SUBMIT_BAD_BUFFER;
        }
    }
    // SAFETY: both ends of the range sit inside an installed arena, which is a
    // live mapping, and the copy happens immediately, so the slice is only
    // read while the bytes are still mapped.
    let body = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
    let message = Message::new(vec![(GPU_TAG_BATCH, Wire::Bytes(body.to_vec()))]);

    let mut slot = match inbox_lock() {
        Ok(slot) => slot,
        Err(_) => return SUBMIT_TRANSPORT_REFUSED,
    };
    let Some(inbox) = slot.as_mut() else {
        return SUBMIT_NO_INBOX;
    };
    let pushed = match inbox {
        Inbox::Ring {
            base,
            len,
            layout,
            generation: _,
        } => {
            // SAFETY: `install_ring_inbox` was given the page the host itself
            // allocated inside the module's arena and no other reference to
            // that range exists while the host owns the sink.
            let arena = unsafe { std::slice::from_raw_parts_mut(*base as *mut u8, *len) };
            ipc::ring_push(arena, *layout, &message).map(|_| ())
        }
        Inbox::Port {
            table,
            handle,
            session,
        } => table.send(*handle, *session, &message),
    };
    match pushed {
        Ok(()) => SUBMIT_ACCEPTED,
        Err(_) => SUBMIT_TRANSPORT_REFUSED,
    }
}

/// The host's loop: admit every message pending in the installed inbox.
///
/// The admitted batches are returned in send order; an empty inbox is an empty
/// vector, not an error. A refusal (a message that is not a batch, an
/// unvalidated artifact, a broken ring index, a budget) stops the drain and is
/// returned, so the caller cannot report a partially admitted batch as whole.
pub fn drain_inbox(
    artifacts: &Artifacts,
    limits: &LimitsView,
    budget: &BatchBudget,
) -> Result<Vec<AdmittedBatch>, String> {
    let mut slot = inbox_lock()?;
    let Some(inbox) = slot.as_mut() else {
        return Ok(Vec::new());
    };
    let mut admitted = Vec::new();
    match inbox {
        Inbox::Ring {
            base,
            len,
            layout,
            generation,
        } => {
            // SAFETY: as in `au_gpu_submit` — the range is the host's own page.
            let arena = unsafe { std::slice::from_raw_parts_mut(*base as *mut u8, *len) };
            while let Some(batch) =
                try_admit_from_ring(arena, *layout, *generation, artifacts, limits, budget)?
            {
                admitted.push(batch);
            }
        }
        Inbox::Port {
            table,
            handle,
            session,
        } => {
            while let Some(batch) =
                try_admit_from_port(table, *handle, *session, artifacts, limits, budget)?
            {
                admitted.push(batch);
            }
        }
    }
    Ok(admitted)
}
