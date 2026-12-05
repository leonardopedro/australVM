//! L9: the two IPC modes a hosted module may speak.
//!
//! A module's manifest selects one (`[limits] ipc`, parsed by
//! [`crate::module::ModuleManifest`]), and the *host* decides whether that
//! request is granted ([`crate::module::ModuleHost::set_ring_allowed`]): a ring
//! request on a port-only host is refused at load with `LFI-7102` and the
//! module is not loaded at all. This file is the transport behind either
//! answer, and it is deliberately the only place messages are framed:
//!
//! * **Mode A, the ring** ([`RingLayout`], [`ring_init`], [`ring_push`],
//!   [`ring_pop`]). The ring is a reservation *inside* the module's sealed
//!   arena memfd (L7, [`crate::cps::arena_shared_fd`]): one control page of
//!   little-endian counters followed by fixed-size slots. The host never trusts
//!   the indices it reads; every one is bounds-checked against the layout it
//!   installed before it is used, and a control page that disagrees with that
//!   layout is a refusal, not a reinterpretation.
//! * **Mode B, the port** ([`PortTable`]). Copy-on-send and copy-on-receive
//!   with no shared mutable memory: the handle is an opaque `i64` slot in the
//!   host's table, and a slot belonging to another session (or to a session the
//!   host already retired) is refused with `LFI-7110`. A bounded queue per
//!   direction is what stops one guest from growing the host's memory; a full
//!   queue is back-pressure (`LFI-7111`), never an unbounded push.
//!
//! Both modes carry the same wire format ([`Message`]): a pointer-free TLV
//! payload with a length and a tag per field, integers little-endian, no
//! addresses. A declared length is checked against the remaining bytes before
//! any of it is read, and a tree is validated against [`MAX_DEPTH`] /
//! [`MAX_NODES`] before anything interprets it, so a refusal never depends on
//! data the sender controlled.
//!
//! The copy counter ([`copies`]) is what makes mode A's "copies nothing" a
//! measurement instead of a claim: a port message counts on send and again on
//! receive, a ring message counts on neither.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

/// Refusal codes this transport owns. `LFI-7102` (the tier decision) lives in
/// [`crate::module`], where the manifest is loaded.
pub const LFI_RING_INDEX: &str = "LFI-7101";
pub const LFI_RING_SLOT_LENGTH: &str = "LFI-7103";
pub const LFI_RING_CONTROL: &str = "LFI-7105";
pub const LFI_RING_GENERATION: &str = "LFI-7106";
pub const LFI_PORT_SLOT: &str = "LFI-7110";
pub const LFI_PORT_FULL: &str = "LFI-7111";
pub const LFI_MESSAGE: &str = "LFI-7130";

/// The largest message either mode will frame, control bytes included.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// The largest number of fields a message may carry.
pub const MAX_FIELDS: usize = 64;
/// The deepest a [`Wire::Node`] tree may nest before it is refused.
pub const MAX_DEPTH: usize = 32;
/// The most nodes a message's trees may hold in total.
pub const MAX_NODES: usize = 4096;

const MAGIC: [u8; 4] = *b"LFIM";
const VERSION: u8 = 1;

const KIND_INT: u8 = 1;
const KIND_BYTES: u8 = 2;
const KIND_TEXT: u8 = 3;
const KIND_NODE: u8 = 4;

/// A field body. Nothing here can name memory outside the payload: bytes and
/// text are owned copies, and a node is a list of values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wire {
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
    Node(Vec<Wire>),
}

/// One tagged field: the tag is the receiver's, the value is the sender's.
pub type Field = (u16, Wire);

/// A pointer-free TLV message (the wire format of both modes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub fields: Vec<Field>,
}

impl Message {
    pub fn new(fields: Vec<Field>) -> Self {
        Self { fields }
    }

    /// Frame the message. Every cap is enforced here as well as on decode, so a
    /// sender inside this process cannot build something the host would refuse
    /// (and cannot make the encoder recurse without a bound).
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.fields.len() > MAX_FIELDS {
            return Err(format!(
                "{LFI_MESSAGE}: {}-field message exceeds the cap of {MAX_FIELDS}",
                self.fields.len()
            ));
        }
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&(self.fields.len() as u16).to_le_bytes());
        let mut nodes = 0usize;
        for (tag, wire) in &self.fields {
            out.extend_from_slice(&tag.to_le_bytes());
            encode_wire(wire, 0, &mut nodes, &mut out)?;
        }
        if out.len() > MAX_MESSAGE_BYTES {
            return Err(format!(
                "{LFI_MESSAGE}: {}-byte message exceeds the cap of {MAX_MESSAGE_BYTES}",
                out.len()
            ));
        }
        Ok(out)
    }

    /// Parse a framed message. The header is read first, then each field's
    /// declared length is checked against what remains *before* the body is
    /// touched, so a truncated or hostile payload is refused without reading
    /// past it.
    pub fn decode(bytes: &[u8]) -> Result<Message, String> {
        let mut reader = Reader { bytes, pos: 0 };
        if reader.take(4)? != MAGIC {
            return Err(format!("{LFI_MESSAGE}: not an L9 message"));
        }
        let version = reader.take(1)?[0];
        if version != VERSION {
            return Err(format!(
                "{LFI_MESSAGE}: wire version {version} is not {VERSION}"
            ));
        }
        let count = u16::from_le_bytes(reader.take(2)?.try_into().unwrap()) as usize;
        if count > MAX_FIELDS {
            return Err(format!(
                "{LFI_MESSAGE}: {count}-field message exceeds the cap of {MAX_FIELDS}"
            ));
        }
        let mut nodes = 0usize;
        let mut fields = Vec::with_capacity(count);
        for _ in 0..count {
            let tag = u16::from_le_bytes(reader.take(2)?.try_into().unwrap());
            fields.push((tag, decode_wire(&mut reader, 0, &mut nodes)?));
        }
        if reader.pos != bytes.len() {
            return Err(format!(
                "{LFI_MESSAGE}: {} trailing byte(s) after the last field",
                bytes.len() - reader.pos
            ));
        }
        Ok(Message { fields })
    }
}

fn encode_wire(
    wire: &Wire,
    depth: usize,
    nodes: &mut usize,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "{LFI_MESSAGE}: message tree depth {depth} exceeds the cap of {MAX_DEPTH}"
        ));
    }
    match wire {
        Wire::Int(value) => {
            out.push(KIND_INT);
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        Wire::Bytes(bytes) => {
            let len = u32::try_from(bytes.len())
                .map_err(|_| format!("{LFI_MESSAGE}: field is longer than u32"))?;
            out.push(KIND_BYTES);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(bytes);
        }
        Wire::Text(text) => {
            let len = u32::try_from(text.len())
                .map_err(|_| format!("{LFI_MESSAGE}: field is longer than u32"))?;
            out.push(KIND_TEXT);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        Wire::Node(children) => {
            *nodes += 1;
            if *nodes > MAX_NODES {
                return Err(format!(
                    "{LFI_MESSAGE}: message holds more than {MAX_NODES} tree nodes"
                ));
            }
            let mut body = Vec::new();
            let count = u32::try_from(children.len())
                .map_err(|_| format!("{LFI_MESSAGE}: node holds more than u32 children"))?;
            body.extend_from_slice(&count.to_le_bytes());
            for child in children {
                encode_wire(child, depth + 1, nodes, &mut body)?;
            }
            let len = u32::try_from(body.len())
                .map_err(|_| format!("{LFI_MESSAGE}: node is longer than u32"))?;
            out.push(KIND_NODE);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&body);
        }
    }
    Ok(())
}

fn decode_wire(reader: &mut Reader<'_>, depth: usize, nodes: &mut usize) -> Result<Wire, String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "{LFI_MESSAGE}: message tree depth {depth} exceeds the cap of {MAX_DEPTH}"
        ));
    }
    let kind = reader.take(1)?[0];
    let declared = u32::from_le_bytes(reader.take(4)?.try_into().unwrap()) as usize;
    let body = reader.take(declared)?;
    match kind {
        KIND_INT => {
            if body.len() != 8 {
                return Err(format!(
                    "{LFI_MESSAGE}: integer field declares {} byte(s), not 8",
                    body.len()
                ));
            }
            Ok(Wire::Int(i64::from_le_bytes(body.try_into().unwrap())))
        }
        KIND_BYTES => Ok(Wire::Bytes(body.to_vec())),
        KIND_TEXT => String::from_utf8(body.to_vec())
            .map(Wire::Text)
            .map_err(|_| format!("{LFI_MESSAGE}: text field is not UTF-8")),
        KIND_NODE => {
            *nodes += 1;
            if *nodes > MAX_NODES {
                return Err(format!(
                    "{LFI_MESSAGE}: message holds more than {MAX_NODES} tree nodes"
                ));
            }
            let mut inner = Reader {
                bytes: body,
                pos: 0,
            };
            let count = u32::from_le_bytes(inner.take(4)?.try_into().unwrap()) as usize;
            let mut children = Vec::with_capacity(count.min(MAX_NODES));
            for _ in 0..count {
                children.push(decode_wire(&mut inner, depth + 1, nodes)?);
            }
            if inner.pos != body.len() {
                return Err(format!(
                    "{LFI_MESSAGE}: {} trailing byte(s) after the last child",
                    body.len() - inner.pos
                ));
            }
            Ok(Wire::Node(children))
        }
        other => Err(format!("{LFI_MESSAGE}: unknown field kind {other}")),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    /// `len` bytes, refused before they are read when the payload does not hold
    /// that many. Every decode goes through here; there is no unchecked read.
    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let remaining = self.bytes.len().saturating_sub(self.pos);
        if len > remaining {
            return Err(format!(
                "{LFI_MESSAGE}: field declares {len} byte(s) but {remaining} remain"
            ));
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.bytes[start..start + len])
    }
}

// ---------------------------------------------------------------------------
// Mode A: the ring
// ---------------------------------------------------------------------------

/// The host's descriptor of a ring: how many slots and how large each one is.
///
/// The host installs this and re-checks it against the control page on every
/// read, so a module that rewrites the page's own `slots`/`slot_bytes` fields
/// cannot make the host walk outside the reservation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingLayout {
    pub slots: u32,
    pub slot_bytes: u32,
}

impl RingLayout {
    pub fn new(slots: u32, slot_bytes: u32) -> Self {
        Self { slots, slot_bytes }
    }

    /// Bytes the ring needs: the control page plus every slot.
    pub fn span(&self) -> usize {
        RING_CONTROL_BYTES + self.slots as usize * self.slot_bytes as usize
    }

    fn validate(&self) -> Result<(), String> {
        if self.slots == 0 {
            return Err(format!(
                "{LFI_RING_CONTROL}: a ring needs at least one slot"
            ));
        }
        if self.slot_bytes <= RING_SLOT_HEADER_BYTES as u32 {
            return Err(format!(
                "{LFI_RING_CONTROL}: a {}-byte slot cannot hold its own length",
                self.slot_bytes
            ));
        }
        if self.slot_bytes as usize > MAX_MESSAGE_BYTES {
            return Err(format!(
                "{LFI_RING_CONTROL}: a {}-byte slot exceeds the message cap of {MAX_MESSAGE_BYTES}",
                self.slot_bytes
            ));
        }
        Ok(())
    }
}

/// The control page's size. One page is the natural unit and keeps the slots on
/// a page boundary, so a slot's address does not share a cache line with the
/// counters.
pub const RING_CONTROL_BYTES: usize = 4096;
const RING_MAGIC: [u8; 4] = *b"LFIR";
const RING_VERSION: u8 = 1;
const RING_SLOT_HEADER_BYTES: usize = 4;

const RING_HEAD: usize = 8;
const RING_TAIL: usize = 16;
const RING_SLOTS: usize = 24;
const RING_SLOT_BYTES: usize = 32;
const RING_GENERATION: usize = 40;

fn control_u64(arena: &[u8], at: usize) -> Option<u64> {
    arena
        .get(at..at + 8)
        .map(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()))
}

fn set_control_u64(arena: &mut [u8], at: usize, value: u64) {
    arena[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// Install a ring in the first `layout.span()` bytes of `arena` (the module's
/// sealed arena memfd, or any byte slice the host owns).
///
/// `generation` is the host's run counter: the ring records it, and
/// [`ring_pop`] refuses a page whose counter is not the one the host expects,
/// which is how a slot left over from an earlier run of the same module is kept
/// from being read as a message of the current one.
pub fn ring_init(arena: &mut [u8], layout: RingLayout, generation: u64) -> Result<(), String> {
    layout.validate()?;
    let span = layout.span();
    if arena.len() < span {
        return Err(format!(
            "{LFI_RING_CONTROL}: a {}x{} ring needs {span} byte(s), the region has {}",
            layout.slots,
            layout.slot_bytes,
            arena.len()
        ));
    }
    arena[..span].fill(0);
    arena[..4].copy_from_slice(&RING_MAGIC);
    arena[4] = RING_VERSION;
    set_control_u64(arena, RING_SLOTS, layout.slots as u64);
    set_control_u64(arena, RING_SLOT_BYTES, layout.slot_bytes as u64);
    set_control_u64(arena, RING_GENERATION, generation);
    Ok(())
}

/// Re-check the control page against the layout the host installed. Returns
/// `(head, tail)` only when the page agrees; a page that disagrees is a
/// refusal (`LFI-7105`), never a best-effort read.
fn ring_control(arena: &[u8], layout: RingLayout) -> Result<(u64, u64), String> {
    layout.validate()?;
    if arena.len() < layout.span() {
        return Err(format!(
            "{LFI_RING_CONTROL}: the ring region is {} byte(s), the layout needs {}",
            arena.len(),
            layout.span()
        ));
    }
    if arena[..4] != RING_MAGIC || arena[4] != RING_VERSION {
        return Err(format!(
            "{LFI_RING_CONTROL}: the control page is not an L9 ring"
        ));
    }
    let slots = control_u64(arena, RING_SLOTS).unwrap_or(0);
    let slot_bytes = control_u64(arena, RING_SLOT_BYTES).unwrap_or(0);
    if slots != layout.slots as u64 || slot_bytes != layout.slot_bytes as u64 {
        return Err(format!(
            "{LFI_RING_CONTROL}: the control page says {slots}x{slot_bytes}, the host installed \
             {}x{}",
            layout.slots, layout.slot_bytes
        ));
    }
    Ok((
        control_u64(arena, RING_HEAD).unwrap_or(0),
        control_u64(arena, RING_TAIL).unwrap_or(0),
    ))
}

/// Offset of slot `index`'s first byte. The caller has already checked
/// `index < layout.slots`; this recomputes the same bound and refuses otherwise,
/// so no path reaches an offset the layout did not account for.
fn slot_offset(layout: RingLayout, index: u64) -> Result<usize, String> {
    if index >= layout.slots as u64 {
        return Err(format!(
            "{LFI_RING_INDEX}: ring index {index} is outside the {} slot(s) the host installed",
            layout.slots
        ));
    }
    Ok(RING_CONTROL_BYTES + index as usize * layout.slot_bytes as usize)
}

/// Append `message` to the ring as the producer. Returns the slot index used.
///
/// A full ring is back-pressure (`LFI-7111`), and a message that does not fit a
/// slot is refused (`LFI-7103`) rather than truncated into one.
pub fn ring_push(arena: &mut [u8], layout: RingLayout, message: &Message) -> Result<u64, String> {
    let (head, tail) = ring_control(arena, layout)?;
    if tail > head {
        return Err(format!(
            "{LFI_RING_INDEX}: ring tail {tail} is past its head {head}"
        ));
    }
    if head - tail >= layout.slots as u64 {
        return Err(format!(
            "{LFI_PORT_FULL}: the ring's {} slot(s) are all full",
            layout.slots
        ));
    }
    let payload = message.encode()?;
    let room = layout.slot_bytes as usize - RING_SLOT_HEADER_BYTES;
    if payload.len() > room {
        return Err(format!(
            "{LFI_RING_SLOT_LENGTH}: a {}-byte message does not fit a {room}-byte slot",
            payload.len()
        ));
    }
    let offset = slot_offset(layout, head % layout.slots as u64)?;
    let slot = &mut arena[offset..offset + layout.slot_bytes as usize];
    slot[..RING_SLOT_HEADER_BYTES].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    slot[RING_SLOT_HEADER_BYTES..RING_SLOT_HEADER_BYTES + payload.len()].copy_from_slice(&payload);
    set_control_u64(arena, RING_HEAD, head + 1);
    Ok(head % layout.slots as u64)
}

/// Take the oldest message from the ring as the consumer.
///
/// Every index is checked before it is used: a tail past the head or past the
/// slot count is `LFI-7101` and nothing is written, a slot whose declared
/// length exceeds the slot is `LFI-7103`, and a generation mismatch is
/// `LFI-7106`. An empty ring is `Ok(None)`, which is the only "no message"
/// answer — a broken one is always an error.
pub fn ring_pop(
    arena: &mut [u8],
    layout: RingLayout,
    generation: u64,
) -> Result<Option<Message>, String> {
    let (head, tail) = ring_control(arena, layout)?;
    let installed = control_u64(arena, RING_GENERATION).unwrap_or(0);
    if installed != generation {
        return Err(format!(
            "{LFI_RING_GENERATION}: the ring belongs to run {installed}, this run is {generation}"
        ));
    }
    if tail > head {
        return Err(format!(
            "{LFI_RING_INDEX}: ring tail {tail} is past its head {head}"
        ));
    }
    if tail >= layout.slots as u64 {
        return Err(format!(
            "{LFI_RING_INDEX}: ring tail {tail} is outside the {} slot(s) the host installed",
            layout.slots
        ));
    }
    if head == tail {
        return Ok(None);
    }
    let offset = slot_offset(layout, tail)?;
    let slot = &arena[offset..offset + layout.slot_bytes as usize];
    let declared = u32::from_le_bytes(
        slot[..RING_SLOT_HEADER_BYTES]
            .try_into()
            .expect("four bytes"),
    ) as usize;
    let room = layout.slot_bytes as usize - RING_SLOT_HEADER_BYTES;
    if declared > room {
        return Err(format!(
            "{LFI_RING_SLOT_LENGTH}: slot {tail} declares {declared} byte(s), the slot holds {room}"
        ));
    }
    let message =
        Message::decode(&slot[RING_SLOT_HEADER_BYTES..RING_SLOT_HEADER_BYTES + declared])?;
    set_control_u64(arena, RING_TAIL, tail + 1);
    Ok(Some(message))
}

// ---------------------------------------------------------------------------
// Mode B: the port
// ---------------------------------------------------------------------------

/// An opaque port slot. The module sees only this integer; the table, the
/// session it belongs to and the queue behind it stay in the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortHandle(pub i64);

struct PortSlot {
    session: u64,
    inbox: VecDeque<Vec<u8>>,
    capacity: usize,
}

/// The host's port table: one bounded queue per open slot, and a session check
/// on every operation.
#[derive(Default)]
pub struct PortTable {
    next: i64,
    slots: HashMap<i64, PortSlot>,
}

impl PortTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Open a queue for `session` with at most `capacity` unread messages.
    pub fn open(&mut self, session: u64, capacity: usize) -> Result<PortHandle, String> {
        if capacity == 0 {
            return Err(format!(
                "{LFI_PORT_FULL}: a port queue of zero is not a queue"
            ));
        }
        let handle = PortHandle(self.next);
        self.next += 1;
        self.slots.insert(
            handle.0,
            PortSlot {
                session,
                inbox: VecDeque::with_capacity(capacity.min(64)),
                capacity,
            },
        );
        Ok(handle)
    }

    fn slot(&self, handle: PortHandle, session: u64) -> Result<&PortSlot, String> {
        let slot = self.slots.get(&handle.0).ok_or_else(|| {
            format!(
                "{LFI_PORT_SLOT}: port slot {} is not open (foreign or retired)",
                handle.0
            )
        })?;
        if slot.session != session {
            return Err(format!(
                "{LFI_PORT_SLOT}: port slot {} belongs to another session",
                handle.0
            ));
        }
        Ok(slot)
    }

    /// Copy a message into the host's queue for `handle`. The copy is counted;
    /// a full queue is back-pressure, and the message is *not* enqueued.
    pub fn send(
        &mut self,
        handle: PortHandle,
        session: u64,
        message: &Message,
    ) -> Result<(), String> {
        self.slot(handle, session)?;
        let framed = message.encode()?;
        let slot = self.slots.get_mut(&handle.0).expect("checked above");
        if slot.inbox.len() >= slot.capacity {
            return Err(format!(
                "{LFI_PORT_FULL}: port slot {} holds {} unread message(s), its queue is full",
                handle.0, slot.capacity
            ));
        }
        slot.inbox.push_back(framed);
        note_copy();
        Ok(())
    }

    /// Take the oldest message from `handle`'s queue, or `Ok(None)` when the
    /// queue is empty. An empty queue is the host loop's "nothing to do"; a
    /// foreign or retired handle is still `LFI-7110`, never an empty queue.
    pub fn try_recv(
        &mut self,
        handle: PortHandle,
        session: u64,
    ) -> Result<Option<Message>, String> {
        self.slot(handle, session)?;
        let slot = self.slots.get_mut(&handle.0).expect("checked above");
        let Some(framed) = slot.inbox.pop_front() else {
            return Ok(None);
        };
        note_copy();
        Message::decode(&framed).map(Some)
    }

    /// Take the oldest message from `handle`'s queue. Decoding is the second
    /// copy of a port message, which is what makes a ring's zero copies
    /// measurable rather than asserted.
    pub fn recv(&mut self, handle: PortHandle, session: u64) -> Result<Message, String> {
        self.try_recv(handle, session)?.ok_or_else(|| {
            format!(
                "{LFI_PORT_FULL}: port slot {} has no unread message",
                handle.0
            )
        })
    }

    /// Retire a slot. A later send or receive on it is `LFI-7110`, and so is any
    /// use of the same integer by another session.
    pub fn close(&mut self, handle: PortHandle) -> bool {
        self.slots.remove(&handle.0).is_some()
    }

    pub fn pending(&self, handle: PortHandle) -> Option<usize> {
        self.slots.get(&handle.0).map(|slot| slot.inbox.len())
    }

    pub fn open_slots(&self) -> usize {
        self.slots.len()
    }
}

// ---------------------------------------------------------------------------
// The copy counter
// ---------------------------------------------------------------------------

static COPIES: AtomicU64 = AtomicU64::new(0);

fn note_copy() {
    COPIES.fetch_add(1, Ordering::Relaxed);
}

/// How many message copies this process has made through the port path since
/// it started. Ring traffic does not move this counter.
pub fn copies() -> u64 {
    COPIES.load(Ordering::Relaxed)
}
