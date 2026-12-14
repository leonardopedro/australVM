//! PLAN_lfi.md L9: the two IPC modes and the pointer-free wire format.
//!
//! One process, one serial lock: the copy counter and the arena registry are
//! process-global, so a test that measured "no copies" while another enqueued a
//! port message would measure the other test.
//!
//! Each test names the acceptance gate it holds (the plan's L9 list); the tier
//! gate itself is
//! `tests/module_tests.rs::the_ring_tier_is_granted_by_the_host_not_claimed_by_the_manifest`,
//! because it needs a manifest load.

use austral_cranelift_bridge::{cps, ipc};

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A module-shaped arena, viewed as the host sees it: the ring lives inside the
/// module's own sealed region, so the tests use the mapping rather than a
/// `Vec<u8>` that would only model it.
fn arena() -> (u64, usize) {
    let base = cps::install_arena(64 * 1024).expect("install a module arena");
    let (base, len, _) = cps::arena_state(base).expect("installed");
    (base, len)
}

fn arena_bytes(base: u64, len: usize) -> &'static mut [u8] {
    // SAFETY: the arena is a live `PROT_READ|PROT_WRITE` mapping of `len` bytes
    // and the test holds the serial lock for as long as it uses the slice.
    unsafe { std::slice::from_raw_parts_mut(base as *mut u8, len) }
}

fn int(value: i64) -> ipc::Wire {
    ipc::Wire::Int(value)
}

fn message(fields: &[(u16, ipc::Wire)]) -> ipc::Message {
    ipc::Message::new(fields.to_vec())
}

/// L9's host half of the `attachRing` ABI: the host allocates the page inside
/// the module's own arena, installs the layout and the run's generation, and
/// hands back the address the module's `attachRing` wraps as a linear `Ring`.
/// Both directions of the tier decision are refusals: a port-only host will not
/// hand a page to a manifest that asked for one, and a ring host will not hand
/// one to a manifest that did not ask.
#[test]
fn the_host_hands_a_granted_module_its_ring_page() {
    use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest};

    let _serial = serial();
    let (base, len) = arena();
    let layout = ipc::RingLayout::new(4, 128);
    let ring = ModuleManifest::from_toml_str(
        "[module]\nname = \"ring_mod\"\nversion = \"0.1.0\"\n\n[limits]\nipc = \"ring\"\n",
    )
    .expect("a ring manifest");
    let port = ModuleManifest::from_toml_str(
        "[module]\nname = \"port_mod\"\nversion = \"0.1.0\"\n\n[limits]\nipc = \"port\"\n",
    )
    .expect("a port manifest");

    let mut host = ModuleHost::new();
    let refused = host
        .hand_ring_page(&ring, layout, 1)
        .expect_err("a port-only host cannot hand out a ring page");
    assert!(refused.starts_with("LFI-7102"), "{refused}");
    assert!(refused.contains("port-only"), "{refused}");

    host.set_ring_allowed(true);
    let unasked = host
        .hand_ring_page(&port, layout, 1)
        .expect_err("a manifest that did not ask for the tier gets no page");
    assert!(unasked.starts_with("LFI-7102"), "{unasked}");
    assert!(unasked.contains("does not ask"), "{unasked}");

    let page = host
        .hand_ring_page(&ring, layout, 7)
        .expect("a granted module gets a page");
    assert_eq!(page.layout, layout);
    assert_eq!(page.generation, 7);
    assert!(
        cps::arena_contains(base, page.base),
        "the page {} must sit inside the module's arena at {base}",
        page.base
    );
    assert!(page.base >= base && (page.base as usize) < base as usize + len);

    // L10: the handed page is recorded against the arena it lives in, so a
    // module written in the source language can name it (`au_ring_page`)
    // without an entry argument it cannot declare. The record is looked up by
    // arena rather than by "the last page handed", so two hosted modules cannot
    // answer each other's `au_ring_page`.
    let arena_base = cps::arena_base_containing(page.base)
        .expect("the handed page sits inside an installed arena");
    assert_eq!(
        cps::ring_page_for(arena_base),
        Some((page.base, layout.span())),
        "hand_ring_page must record the page it hands"
    );

    // The page the host built is the page the module gets: a message pushed on
    // it comes back unchanged, with the generation the host stamped. A host that
    // returned an address without initialising the page would fail at the first
    // push (no control page to read).
    let bytes = unsafe { std::slice::from_raw_parts_mut(page.base as *mut u8, page.layout.span()) };
    let payload = message(&[(1, int(41)), (2, ipc::Wire::Text("page".into()))]);
    ipc::ring_push(bytes, layout, &payload).expect("push on the handed page");
    let popped = ipc::ring_pop(bytes, layout, page.generation)
        .expect("pop")
        .expect("the message the host's page carried");
    assert_eq!(popped, payload);
    // The generation is the host's, not zero: a page stamped for another run is
    // refused by `ring_pop` (`LFI-7106`), which is what makes it a page of this
    // run rather than whatever bytes were in the arena.
    let stale = ipc::ring_pop(bytes, layout, 6).expect_err("a stale generation is refused");
    assert!(stale.contains("LFI-7106"), "{stale}");
    assert!(stale.contains("run 7"), "{stale}");
}

/// L10 stage B through the host's own page: the tree a module pushed into the
/// page `hand_ring_page` installed is the tree `mount_ui` mounts, and a patch on
/// that page moves only the node and token the boundary allows. This is the
/// round trip the plan called "the deployment's job" — before it, the ring page
/// was only exercised by pushing bytes into a `Vec`, and `mount_ui`/`patch_ui`
/// by nothing at all, so the host half of the UI boundary was tested against a
/// buffer rather than against the page it hands out.
#[test]
fn the_host_mounts_the_tree_a_module_pushed_into_its_page() {
    use austral_cranelift_bridge::module::{ModuleHost, ModuleManifest, RingPage};
    use austral_cranelift_bridge::ui::{self, Element, Kind, Patch, Policy};

    let _serial = serial();
    let (base, _len) = arena();
    let layout = ipc::RingLayout::new(4, 512);
    let manifest = ModuleManifest::from_toml_str(
        "[module]\nname = \"ui_mod\"\nversion = \"0.1.0\"\n\n[limits]\nipc = \"ring\"\n",
    )
    .expect("a ring manifest");
    let mut host = ModuleHost::new();
    host.set_ring_allowed(true);
    let page = host
        .hand_ring_page(&manifest, layout, 5)
        .expect("a granted module gets a page");
    assert!(
        cps::arena_contains(base, page.base),
        "the page {:#x} must sit in the module's arena at {base:#x}",
        page.base
    );

    // The page as the module writes it. Each use takes a fresh slice because the
    // module and the host are the same process here; the page itself is the one
    // `hand_ring_page` allocated and returned only as this `RingPage`.
    let page_bytes = |page: &RingPage, layout: ipc::RingLayout| -> &'static mut [u8] {
        // SAFETY: `hand_ring_page` handed out exactly `layout.span()` bytes at
        // `page.base` inside the installed arena, and the test holds the serial
        // lock for as long as it reads or writes them.
        unsafe { std::slice::from_raw_parts_mut(page.base as *mut u8, layout.span()) }
    };

    let policy = Policy::new().pinned("fg", 0x11).themed("accent");
    let tree = Element::new(Kind::Panel)
        .set("accent", 0x21)
        .child(Element::new(Kind::Label).set("fg", 0x99));

    // What the module's `pushDescribe` writes: the same frame, into the page the
    // host just installed at its generation.
    ipc::ring_push(
        page_bytes(&page, layout),
        layout,
        &ui::describe_message(&tree),
    )
    .expect("a description fits the slot");

    let mounted = host
        .mount_ui(&page, &policy)
        .expect("the host mounts what the module pushed");
    assert_eq!(
        mounted,
        ui::mount(&tree, &policy).expect("the same tree mounts directly"),
        "a ring mount through the host page must equal a direct mount"
    );
    assert_eq!(mounted.nodes().len(), 2);
    // The frame is consumed, so a second mount has nothing to read and says so
    // rather than mounting an empty tree.
    let again = host
        .mount_ui(&page, &policy)
        .expect_err("an empty ring is not an empty mount");
    assert!(again.starts_with(ui::LFI_UI_FRAME), "{again}");

    // A patch travels the same page, addresses the id the mount issued, and
    // moves only the token the host left themed.
    ipc::ring_push(
        page_bytes(&page, layout),
        layout,
        &ui::patch_message(&Patch::new(1).set("accent", 0x31).set("fg", 0x99)),
    )
    .expect("a patch fits the slot");
    let patched = host
        .patch_ui(&page, &mounted, &policy)
        .expect("the host applies what the module pushed");
    assert_eq!(patched.style.get("accent"), Some(&0x31));
    assert_eq!(
        patched.style.get("fg"),
        Some(&0x11),
        "a pinned token stays the host's through the host's own page"
    );
}

/// Gate 1: "a ring message copies nothing" — the host's copy counter is the
/// evidence. A port send is one copy and its receive is a second, so the same
/// payload costs two on the mediated path and zero on the ring.
#[test]
fn a_ring_message_copies_nothing_and_a_port_message_copies_twice() {
    let _serial = serial();
    let layout = ipc::RingLayout::new(8, 256);
    let (base, len) = arena();
    let bytes = arena_bytes(base, len);
    ipc::ring_init(bytes, layout, 1).expect("install the ring");

    let payload = message(&[(1, int(7)), (2, ipc::Wire::Text("tick".into()))]);

    let before = ipc::copies();
    ipc::ring_push(bytes, layout, &payload).expect("push");
    let popped = ipc::ring_pop(bytes, layout, 1)
        .expect("pop")
        .expect("a message");
    assert_eq!(popped, payload);
    assert_eq!(
        ipc::copies(),
        before,
        "a ring message must not copy; the counter moved"
    );

    let mut ports = ipc::PortTable::new();
    let handle = ports.open(11, 4).expect("open a port");
    ports.send(handle, 11, &payload).expect("send");
    assert_eq!(
        ipc::copies(),
        before + 1,
        "a port send copies once (into the host's queue)"
    );
    assert_eq!(ports.recv(handle, 11).expect("receive"), payload);
    assert_eq!(
        ipc::copies(),
        before + 2,
        "a port receive copies once more; the mediated path is two copies"
    );
}

/// Gate 2: "a corrupt index is refused, not followed." A tail past the slot
/// count is `LFI-7101`, and nothing in the arena changes — a host that wrote the
/// index back or drained the slot would be following it.
#[test]
fn a_corrupt_ring_index_is_refused_and_leaves_the_arena_unchanged() {
    let _serial = serial();
    let layout = ipc::RingLayout::new(8, 256);
    let (base, len) = arena();
    let bytes = arena_bytes(base, len);
    ipc::ring_init(bytes, layout, 3).expect("install the ring");
    ipc::ring_push(bytes, layout, &message(&[(1, int(1))])).expect("push");
    ipc::ring_pop(bytes, layout, 3)
        .expect("pop")
        .expect("a message");

    // tail = 64, well past the eight slots, while head stays at 1.
    let tail_at = 16; // RING_TAIL in the control page
    bytes[tail_at..tail_at + 8].copy_from_slice(&64u64.to_le_bytes());
    let before = bytes[..layout.span()].to_vec();

    let refusal = ipc::ring_pop(bytes, layout, 3).expect_err("a corrupt tail must be refused");
    assert!(
        refusal.starts_with(ipc::LFI_RING_INDEX),
        "expected {} , got {refusal}",
        ipc::LFI_RING_INDEX
    );
    assert!(
        refusal.contains("64"),
        "the refusal names the index: {refusal}"
    );
    assert_eq!(
        &bytes[..layout.span()],
        &before[..],
        "the arena must be unchanged by a refused pop"
    );
}

/// Gate 3: "a foreign port slot is refused." The integer is opaque, so the only
/// thing standing between session B's slot and session A's queue is the host's
/// session check — and a retired slot is refused the same way.
#[test]
fn a_foreign_port_slot_is_refused() {
    let _serial = serial();
    let mut ports = ipc::PortTable::new();
    let a = ports.open(1, 4).expect("session A's port");
    let b = ports.open(2, 4).expect("session B's port");

    let refusal = ports
        .send(b, 1, &message(&[(1, int(9))]))
        .expect_err("session A may not send on session B's slot");
    assert!(
        refusal.starts_with(ipc::LFI_PORT_SLOT),
        "expected {} , got {refusal}",
        ipc::LFI_PORT_SLOT
    );
    assert_eq!(ports.pending(b), Some(0), "nothing was enqueued");

    ports
        .send(a, 1, &message(&[(1, int(9))]))
        .expect("own send");
    assert_eq!(ports.recv(a, 1).expect("own receive").fields.len(), 1);

    assert!(ports.close(a), "retire session A's slot");
    let refused = ports
        .recv(a, 1)
        .expect_err("a retired slot must be refused");
    assert!(
        refused.starts_with(ipc::LFI_PORT_SLOT),
        "expected {} , got {refused}",
        ipc::LFI_PORT_SLOT
    );
}

/// Gate 4: "a tree past the caps is refused, with the depth named." The depth
/// is checked while decoding a payload the sender built, so the refusal cannot
/// be avoided by skipping the encoder.
#[test]
fn a_tree_past_the_caps_is_refused_naming_its_depth() {
    let _serial = serial();

    // A node chain built by hand: 40 levels, each a node with one child, ending
    // in an integer. This is what a hostile sender would put on the wire, so it
    // does not go through `Message::encode` (which refuses it earlier).
    fn int_field() -> Vec<u8> {
        let mut out = vec![1u8]; // KIND_INT
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&5i64.to_le_bytes());
        out
    }
    let mut child = int_field();
    for _ in 0..40 {
        let mut wrapped = vec![4u8]; // KIND_NODE
        let mut node_body = Vec::new();
        node_body.extend_from_slice(&1u32.to_le_bytes());
        node_body.extend_from_slice(&child);
        wrapped.extend_from_slice(&(node_body.len() as u32).to_le_bytes());
        wrapped.extend_from_slice(&node_body);
        child = wrapped;
    }
    let mut framed = Vec::new();
    framed.extend_from_slice(b"LFIM");
    framed.push(1);
    framed.extend_from_slice(&1u16.to_le_bytes());
    framed.extend_from_slice(&7u16.to_le_bytes());
    framed.extend_from_slice(&child);

    let refusal = ipc::Message::decode(&framed).expect_err("a 40-deep tree must be refused");
    assert!(
        refusal.starts_with(ipc::LFI_MESSAGE),
        "expected {} , got {refusal}",
        ipc::LFI_MESSAGE
    );
    assert!(
        refusal.contains("depth 33 exceeds the cap of 32"),
        "the refusal names the depth: {refusal}"
    );

    // The encoder refuses the same tree, so a sender inside this process cannot
    // build one the host would have to refuse.
    let deep = (0..40).fold(int(0), |child, _| ipc::Wire::Node(vec![child]));
    let encoded = message(&[(1, deep)])
        .encode()
        .expect_err("the encoder must refuse a 40-deep tree");
    assert!(
        encoded.contains("depth 33"),
        "the encoder names the depth: {encoded}"
    );
}

/// The wire format's own invariant, which gate 2 and gate 4 both rest on: a
/// declared length is checked before the bytes are read, and a message that
/// declares more than it carries is refused rather than short-read.
#[test]
fn a_declared_length_past_the_payload_is_refused_before_it_is_read() {
    let _serial = serial();
    let mut framed = Vec::new();
    framed.extend_from_slice(b"LFIM");
    framed.push(1);
    framed.extend_from_slice(&1u16.to_le_bytes());
    framed.extend_from_slice(&3u16.to_le_bytes());
    framed.push(2u8); // KIND_BYTES
    framed.extend_from_slice(&1024u32.to_le_bytes()); // claims 1 KiB
    framed.extend_from_slice(b"only a few bytes");

    let refusal = ipc::Message::decode(&framed).expect_err("a short field must be refused");
    assert!(
        refusal.contains("declares 1024 byte(s)"),
        "the refusal names the declared length: {refusal}"
    );
}

/// A ring page that no longer matches the layout the host installed is a
/// refusal (`LFI-7105`), not a reinterpretation: the module controls the page.
#[test]
fn a_ring_page_that_disagrees_with_the_host_layout_is_refused() {
    let _serial = serial();
    let layout = ipc::RingLayout::new(8, 256);
    let (base, len) = arena();
    let bytes = arena_bytes(base, len);
    ipc::ring_init(bytes, layout, 1).expect("install the ring");

    // The page says 4096 slots; the host installed 8.
    bytes[24..32].copy_from_slice(&4096u64.to_le_bytes());
    let refusal = ipc::ring_pop(bytes, layout, 1).expect_err("the page must match the layout");
    assert!(
        refusal.starts_with(ipc::LFI_RING_CONTROL),
        "expected {} , got {refusal}",
        ipc::LFI_RING_CONTROL
    );
    assert!(
        refusal.contains("4096x256"),
        "the refusal quotes the page: {refusal}"
    );
}

/// A ring left over from an earlier run of the same module is refused
/// (`LFI-7106`) rather than read as this run's first message.
#[test]
fn a_slot_from_an_earlier_run_is_refused() {
    let _serial = serial();
    let layout = ipc::RingLayout::new(8, 256);
    let (base, len) = arena();
    let bytes = arena_bytes(base, len);
    ipc::ring_init(bytes, layout, 7).expect("install run 7's ring");
    ipc::ring_push(bytes, layout, &message(&[(1, int(1))])).expect("push");

    let refusal = ipc::ring_pop(bytes, layout, 8).expect_err("run 8 must not read run 7's slot");
    assert!(
        refusal.starts_with(ipc::LFI_RING_GENERATION),
        "expected {} , got {refusal}",
        ipc::LFI_RING_GENERATION
    );
}

/// Bounded queues are back-pressure: a full queue refuses (`LFI-7111`) and does
/// not grow, so one guest cannot make the host allocate without bound.
#[test]
fn a_full_port_queue_applies_back_pressure() {
    let _serial = serial();
    let mut ports = ipc::PortTable::new();
    let handle = ports.open(5, 2).expect("open a two-message queue");
    let payload = message(&[(1, int(1))]);
    ports.send(handle, 5, &payload).expect("first");
    ports.send(handle, 5, &payload).expect("second");
    let refusal = ports
        .send(handle, 5, &payload)
        .expect_err("a full queue must refuse");
    assert!(
        refusal.starts_with(ipc::LFI_PORT_FULL),
        "expected {} , got {refusal}",
        ipc::LFI_PORT_FULL
    );
    assert_eq!(ports.pending(handle), Some(2), "the queue did not grow");
}

/// The round trip both modes depend on: every value kind survives encode and
/// decode unchanged.
#[test]
fn every_wire_kind_round_trips() {
    let _serial = serial();
    let payload = message(&[
        (1, int(i64::MIN)),
        (2, ipc::Wire::Bytes(vec![0, 1, 255])),
        (3, ipc::Wire::Text("hello · world".into())),
        (
            4,
            ipc::Wire::Node(vec![
                int(1),
                ipc::Wire::Node(vec![ipc::Wire::Text("leaf".into())]),
            ]),
        ),
    ]);
    let framed = payload.encode().expect("encode");
    assert_eq!(ipc::Message::decode(&framed).expect("decode"), payload);
}
