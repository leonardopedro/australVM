//! PLAN_lfi.md L10 stage A: the retained-tree UI boundary, measured.
//!
//! What these tests hold, in the plan's words: a module **describes**, the host
//! **mounts**, and the mount boundary is the last writer. Each test names the
//! refusal or the property it is evidence for; nothing here draws, and no test
//! needs a renderer — `ui::mount` returns the flat list a backend would consume.

use austral_cranelift_bridge::ipc::{self, Message, PortTable, RingLayout, Wire};
use austral_cranelift_bridge::ui::{
    self, Element, Kind, Patch, Policy, TokenRule, LFI_UI_FRAME, LFI_UI_KIND, LFI_UI_NODE,
    LFI_UI_TOKEN,
};

fn policy() -> Policy {
    Policy::new()
        .pinned("fg", 0x11)
        .pinned("font-size", 14)
        .themed("accent")
}

/// Gate 1 of L10 stage A: a described tree mounts flat and in order, parents
/// before children, with the ids the host issued (not ones the module chose).
#[test]
fn a_described_tree_mounts_flat_and_in_order() {
    let tree = Element::new(Kind::Panel)
        .child(Element::new(Kind::Label))
        .child(Element::new(Kind::Button).child(Element::new(Kind::Math)));
    let mounted = ui::mount(&tree, &policy()).expect("the host mounts it");

    let kinds: Vec<(u32, Kind)> = mounted
        .nodes()
        .iter()
        .map(|node| (node.id, node.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (0, Kind::Panel),
            (1, Kind::Label),
            (2, Kind::Button),
            (3, Kind::Math)
        ]
    );
    // The vocabulary is closed at decode, not at draw: a description naming a
    // kind no backend has is refused before it is mounted.
    assert_eq!(Kind::from_name("panel"), Some(Kind::Panel));
    assert_eq!(Kind::from_name("shader"), None);
}

/// Gate 2 of L10 stage A: the host's pinned token shadows the module's `set`,
/// on the node that set it and on everything under it. This is the rule that
/// keeps an untrusted tree from restyling its way out of the theme.
#[test]
fn a_host_rule_shadows_the_modules_set() {
    let tree = Element::new(Kind::Panel)
        .set("fg", 0x22)
        .child(Element::new(Kind::Label).set("fg", 0x33));
    let mounted = ui::mount(&tree, &policy()).expect("the host mounts it");

    for node in mounted.nodes() {
        assert_eq!(
            node.style.get("fg"),
            Some(&0x11),
            "node {} must carry the host's fg, not the module's",
            node.id
        );
    }
}

/// Gate 3 of L10 stage A: a token the host leaves `Themed` takes the module's
/// value, and a child that set nothing inherits its scope's.
#[test]
fn a_themed_token_the_module_sets_survives_into_its_subtree() {
    let tree = Element::new(Kind::Panel)
        .set("accent", 0x44)
        .child(Element::new(Kind::Label));
    let mounted = ui::mount(&tree, &policy()).expect("the host mounts it");

    assert_eq!(mounted.nodes()[0].style.get("accent"), Some(&0x44));
    assert_eq!(
        mounted.nodes()[1].style.get("accent"),
        Some(&0x44),
        "a child that set nothing inherits its scope"
    );
    assert_eq!(
        mounted.nodes()[1].style.get("font-size"),
        Some(&14),
        "a host-pinned token reaches the whole subtree"
    );
}

/// Gate 4 of L10 stage A: a token this host does not resolve refuses the whole
/// mount — not one node with a default, and not the rest of the tree.
#[test]
fn an_unknown_style_token_refuses_the_whole_mount() {
    let tree = Element::new(Kind::Panel).child(Element::new(Kind::Label).set("font-face", 7));
    let error = ui::mount(&tree, &policy()).expect_err("the host refuses an unknown token");
    assert!(error.starts_with(LFI_UI_TOKEN), "{error}");
    assert!(error.contains("font-face"), "{error}");
    assert!(
        error.contains("label"),
        "the refusal names the kind: {error}"
    );
}

/// Gate 5 of L10 stage A: a patch may only address a node id the mount issued,
/// and it can only move tokens the host left `Themed`.
#[test]
fn a_patch_may_only_address_a_node_the_mount_issued_and_a_themed_token() {
    let tree = Element::new(Kind::Panel).child(Element::new(Kind::Label));
    let mounted = ui::mount(&tree, &policy()).expect("the host mounts it");

    let applied = mounted
        .apply(&policy(), &Patch::new(1).set("accent", 0x55))
        .expect("a patch on an issued node");
    assert_eq!(applied.style.get("accent"), Some(&0x55));

    let unissued = mounted
        .apply(&policy(), &Patch::new(9))
        .expect_err("a patch on an unissued node is refused");
    assert!(unissued.starts_with(LFI_UI_NODE), "{unissued}");

    // A pinned token is the host's even through a patch: the module asks and
    // does not get it, so the theme cannot be overridden after the mount.
    let shadowed = mounted
        .apply(&policy(), &Patch::new(1).set("fg", 0x66))
        .expect("asking for a pinned token is not an error");
    assert_eq!(shadowed.style.get("fg"), Some(&0x11));

    let unknown = mounted
        .apply(&policy(), &Patch::new(1).set("font-face", 1))
        .expect_err("a patch naming an unknown token is refused");
    assert!(unknown.starts_with(LFI_UI_TOKEN), "{unknown}");
}

/// The caps are the transport's (`ipc::MAX_DEPTH`/`MAX_NODES`), so a described
/// tree cannot grow past the message a Mode B module could have sent.
#[test]
fn a_tree_past_the_depth_cap_is_refused() {
    let mut tree = Element::new(Kind::Panel);
    for _ in 0..ipc_depth() {
        tree = Element::new(Kind::Panel).child(tree);
    }
    let error = ui::mount(&tree, &policy()).expect_err("deeper than the cap is refused");
    assert!(error.contains("past the cap"), "{error}");
}

/// One past the cap the transport names, so the test fails if the cap grows
/// silently.
fn ipc_depth() -> usize {
    austral_cranelift_bridge::ipc::MAX_DEPTH
}

/// Stage B, Mode A: the module pushes one description frame into the page the
/// host handed it, and the host mounts exactly the tree a direct `mount` would.
/// The bytes are the transport's (`ipc::ring_push`), not a second format.
#[test]
fn a_ring_module_mounts_by_pushing_one_description_frame() {
    let tree = Element::new(Kind::Panel)
        .set("accent", 0x21)
        .child(Element::new(Kind::Label).set("fg", 0x99));
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &ui::describe_message(&tree))
        .expect("a description fits the slot");

    let through_ring = ui::mount_from_ring(&mut arena, layout, generation, &policy())
        .expect("the host mounts what the module pushed");
    let direct = ui::mount(&tree, &policy()).expect("the same tree mounts directly");
    assert_eq!(through_ring, direct);
    assert_eq!(through_ring.nodes().len(), 2);
    // The frame is consumed, so a second pop has nothing to mount and says so
    // instead of mounting an empty tree.
    let again = ui::mount_from_ring(&mut arena, layout, generation, &policy())
        .expect_err("an empty ring is not an empty mount");
    assert!(again.starts_with(LFI_UI_FRAME), "{again}");
}

/// Stage B, Mode A: a patch travels the same page, and it can only move a node
/// id the mount issued and a token the host left themed.
#[test]
fn a_ring_module_patches_a_node_it_owns_through_the_same_page() {
    let tree = Element::new(Kind::Panel).child(Element::new(Kind::Label));
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &ui::describe_message(&tree)).unwrap();
    let mounted = ui::mount_from_ring(&mut arena, layout, generation, &policy()).unwrap();

    ipc::ring_push(
        &mut arena,
        layout,
        &ui::patch_message(&Patch::new(1).set("accent", 0x31).set("fg", 0x99)),
    )
    .expect("a patch fits the slot");
    let patched = ui::patch_from_ring(&mut arena, layout, generation, &mounted, &policy())
        .expect("the host applies what the module pushed");
    assert_eq!(patched.style.get("accent"), Some(&0x31));
    assert_eq!(
        patched.style.get("fg"),
        Some(&0x11),
        "a pinned token stays the host's through a ring patch"
    );

    ipc::ring_push(&mut arena, layout, &ui::patch_message(&Patch::new(7))).unwrap();
    let unissued = ui::patch_from_ring(&mut arena, layout, generation, &mounted, &policy())
        .expect_err("a node id the mount did not issue is refused");
    assert!(unissued.starts_with(LFI_UI_NODE), "{unissued}");
}

/// Stage B: the sink has a *pump*, not only two functions. Everything a module
/// left in the page is applied in send order, the mount survives between
/// calls, and an empty page is no work rather than a refusal — which is what
/// lets a host loop call this after every call.
#[test]
fn a_ring_drain_applies_every_frame_in_send_order() {
    let tree = Element::new(Kind::Panel).child(Element::new(Kind::Label));
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &ui::describe_message(&tree)).unwrap();
    ipc::ring_push(
        &mut arena,
        layout,
        &ui::patch_message(&Patch::new(1).set("accent", 0x31)),
    )
    .unwrap();

    let mut mount = None;
    let applied = ui::drain_from_ring(&mut arena, layout, generation, &mut mount, &policy())
        .expect("the host applies both frames");
    assert_eq!(applied.len(), 2);
    match &applied[0] {
        ui::Applied::Describe(mounted) => assert_eq!(mounted.nodes().len(), 2),
        other => panic!("the first frame is a description, got {other:?}"),
    }
    match &applied[1] {
        ui::Applied::Patch(node) => {
            assert_eq!(node.id, 1);
            assert_eq!(node.style.get("accent"), Some(&0x31));
        }
        other => panic!("the second frame is a patch, got {other:?}"),
    }

    let again = ui::drain_from_ring(&mut arena, layout, generation, &mut mount, &policy())
        .expect("an empty ring is no work, not a refusal");
    assert!(again.is_empty());
}

/// A patch the host never mounted a tree for is refused, so the drain cannot
/// be used to address ids from an earlier run of the same module.
#[test]
fn a_drain_refuses_a_patch_before_any_description() {
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(&mut arena, layout, &ui::patch_message(&Patch::new(0))).unwrap();
    let mut mount = None;
    let refused = ui::drain_from_ring(&mut arena, layout, generation, &mut mount, &policy())
        .expect_err("a patch with no mount behind it is refused");
    assert!(refused.starts_with(LFI_UI_FRAME), "{refused}");
    assert!(refused.contains("before any description"), "{refused}");
}

/// The pump reads the tag, so a frame that is neither a description nor a patch
/// is refused by name instead of being skipped.
#[test]
fn a_drain_refuses_a_tag_it_does_not_know() {
    let (mut arena, layout, generation) = ring();
    ipc::ring_push(
        &mut arena,
        layout,
        &Message::new(vec![(0x7fff, Wire::Int(1))]),
    )
    .unwrap();
    let mut mount = None;
    let refused = ui::drain_from_ring(&mut arena, layout, generation, &mut mount, &policy())
        .expect_err("an unknown UI tag is refused");
    assert!(refused.starts_with(LFI_UI_FRAME), "{refused}");
    assert!(refused.contains("0x7fff"), "{refused}");
}

/// Stage B, Mode B: the same frames as port messages land on the same host
/// functions, so a module's transport choice does not change what the boundary
/// accepts.
#[test]
fn a_port_message_mounts_and_patches_the_same_tree() {
    let tree = Element::new(Kind::Button).child(Element::new(Kind::Math));
    let mut ports = PortTable::new();
    let handle = ports.open(9, 2).expect("a port for the session");
    ports
        .send(handle, 9, &ui::describe_message(&tree))
        .expect("the description is queued");
    let mounted = ui::mount_from_port(&mut ports, handle, 9, &policy())
        .expect("the host mounts the port message");
    assert_eq!(mounted, ui::mount(&tree, &policy()).unwrap());

    ports
        .send(
            handle,
            9,
            &ui::patch_message(&Patch::new(1).set("accent", 0x41)),
        )
        .expect("the patch is queued");
    let patched = ui::patch_from_port(&mut ports, handle, 9, &mounted, &policy())
        .expect("the host applies the port patch");
    assert_eq!(patched.style.get("accent"), Some(&0x41));
}

/// A frame the grammar does not describe is refused by code, and an element
/// kind outside the closed vocabulary is `LFI-7142` — never a node the renderer
/// would have to skip.
#[test]
fn a_frame_outside_the_grammar_or_the_kind_vocabulary_is_refused() {
    let malformed = Message::new(vec![(ui::UI_TAG_DESCRIBE, Wire::Int(0))]);
    let decoded = ui::Mount::from_message(&malformed, &policy())
        .expect_err("a description that is not a tree is refused");
    assert!(decoded.starts_with(LFI_UI_FRAME), "{decoded}");

    // An unknown kind keeps its own code so a log distinguishes "this host does
    // not know `shader`" from "this frame is malformed".
    let shaped = Message::new(vec![(
        ui::UI_TAG_DESCRIBE,
        Wire::Node(vec![
            Wire::Text("shader".to_string()),
            Wire::Node(Vec::new()),
            Wire::Node(Vec::new()),
        ]),
    )]);
    let refused =
        ui::Mount::from_message(&shaped, &policy()).expect_err("an unknown kind is refused");
    assert!(refused.starts_with(LFI_UI_KIND), "{refused}");
    assert!(refused.contains("shader"), "{refused}");

    // A frame carrying a second field is not the one-field description: an
    // extra field cannot ride along with a tree.
    let mut extra = ui::describe_message(&Element::new(Kind::Panel));
    extra.fields.push((ui::UI_TAG_PATCH, Wire::Int(1)));
    let two = ui::Mount::from_message(&extra, &policy()).expect_err("a two-field frame is refused");
    assert!(two.starts_with(LFI_UI_FRAME), "{two}");
}

/// A page the host installs, sized for the fixture's messages.
fn ring() -> (Vec<u8>, RingLayout, u64) {
    let layout = RingLayout::new(4, 512);
    let mut arena = vec![0u8; layout.span()];
    ipc::ring_init(&mut arena, layout, 3).expect("the host installs the ring");
    (arena, layout, 3)
}

/// The policy is the vocabulary: the host names what it will style, and a token
/// outside it has no rule at all (which is what the refusal reads).
#[test]
fn the_policy_is_the_closed_vocabulary() {
    let policy = policy();
    assert_eq!(policy.rule("fg"), Some(TokenRule::Host(0x11)));
    assert_eq!(policy.rule("accent"), Some(TokenRule::Themed));
    assert_eq!(policy.rule("font-face"), None);
}
