//! PLAN_lfi.md L10: the retained-tree UI boundary, host side (stage A), and the
//! frame a module sends through the page it was handed (stage B).
//!
//! A module **describes** a subtree; the host mounts it. A description is
//! vocabulary, not code: an element kind from a closed set, plus *style tokens*
//! by name. The host resolves every token against its own policy after the
//! module's `set` rules, so the mount boundary is the last writer — a tree can
//! ask for `"fg"`, and cannot name a font, atlas, shader, pointer or fd.
//!
//! No renderer lives here. [`mount`] returns the flat, ordered list a backend
//! would consume ([`Mounted`]: id, kind, resolved style), and [`Mount::apply`]
//! returns the node a patch changed — which is what makes the boundary testable
//! without an engine, and is why the retained tree is entirely host-side.
//!
//! Stage B is the transport half: a module's description and patches are
//! [`describe_message`]/[`patch_message`] — one `ipc::Message` field, so the
//! same bytes travel in a ring slot ([`mount_from_ring`], [`patch_from_ring`])
//! and in a port inbox ([`mount_from_port`], [`patch_from_port`]), and both
//! land on [`Mount::from_message`]/[`Mount::apply_message`].
//!
//! Refusals, in the `LFI-71xx` IPC family:
//! - `LFI-7140` — a tree or patch names a style token this host does not
//!   resolve. An unknown token is refused, never treated as a default.
//! - `LFI-7141` — a patch names a node id this mount did not issue, so a module
//!   cannot address a node it does not own.
//!
//! The depth and node caps are [`crate::ipc::MAX_DEPTH`] and
//! [`crate::ipc::MAX_NODES`], the same ones a port message's trees are held to
//! (L9 gate 4), so a described UI cannot reach the host by being larger than
//! the transport.

use std::collections::BTreeMap;

use crate::ipc::{self, Message, PortHandle, PortTable, RingLayout, Wire, MAX_DEPTH, MAX_NODES};

/// A style token this host does not resolve. Refused, never defaulted.
pub const LFI_UI_TOKEN: &str = "LFI-7140";
/// A patch for a node id this mount did not issue.
pub const LFI_UI_NODE: &str = "LFI-7141";
/// A description naming an element kind the vocabulary does not hold. Closed at
/// decode, so no renderer ever sees a kind it has no arm for.
pub const LFI_UI_KIND: &str = "LFI-7142";
/// A message that is not the description or patch frame this host expects, or
/// one whose shape does not match the grammar below.
pub const LFI_UI_FRAME: &str = "LFI-7143";

/// The `Message` field tag carrying a description (stage B).
pub const UI_TAG_DESCRIBE: u16 = 0x7501;
/// The `Message` field tag carrying a patch (stage B).
pub const UI_TAG_PATCH: u16 = 0x7502;

/// A node id, issued by the host when it mounts a tree. Patches address these;
/// a module never chooses one.
pub type NodeId = u32;

/// The element kinds the vocabulary admits. Closed on purpose: a description
/// that names something else is refused at decode ([`Kind::from_name`] returns
/// `None`) rather than skipped, so a renderer only ever sees kinds it knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Panel,
    Label,
    Button,
    Math,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Panel, Kind::Label, Kind::Button, Kind::Math];

    /// The wire name of the kind. Descriptions name kinds, not closures: this
    /// is the whole of the vocabulary that crosses the boundary.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Panel => "panel",
            Kind::Label => "label",
            Kind::Button => "button",
            Kind::Math => "math",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// One described element: its kind, the style tokens *this* subtree sets, and
/// its children.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub kind: Kind,
    pub set: Vec<(String, u32)>,
    pub children: Vec<Element>,
}

/// The stage B wire grammar, over the L9 TLV transport (`ipc::Message`), so a
/// Mode A module pushes it through its ring page and a Mode B module sends it
/// as a port message — the same bytes either way.
///
/// ```text
/// message   := describe | patch
/// describe  := field UI_TAG_DESCRIBE = element
/// patch     := field UI_TAG_PATCH    = [ Int(node_id), settings ]
/// element   := [ Text(kind), settings, [ element … ] ]
/// settings  := [ [ Text(token), Int(value) ] … ]
/// ```
///
/// Every value is owned data (`Wire::Text`/`Wire::Int`/`Wire::Node`), so the
/// grammar cannot carry a pointer, a closure or an id the module chose; the
/// element kinds are names from [`Kind`], and a name outside it is
/// [`LFI_UI_KIND`]. A frame that does not have this shape is [`LFI_UI_FRAME`].
impl Element {
    /// Encode this subtree as the `element` production above.
    pub fn to_wire(&self) -> Wire {
        Wire::Node(vec![
            Wire::Text(self.kind.name().to_string()),
            Wire::Node(
                self.set
                    .iter()
                    .map(|(token, value)| {
                        Wire::Node(vec![Wire::Text(token.clone()), Wire::Int(*value as i64)])
                    })
                    .collect(),
            ),
            Wire::Node(self.children.iter().map(Element::to_wire).collect()),
        ])
    }

    /// Decode the `element` production. `depth` is carried so a hostile frame
    /// is stopped at the transport's cap instead of recursing the decoder.
    pub fn from_wire(wire: &Wire, depth: usize) -> Result<Element, String> {
        if depth > MAX_DEPTH {
            return Err(format!(
                "{}: a described tree nests past the cap of {MAX_DEPTH}",
                crate::ipc::LFI_MESSAGE
            ));
        }
        let parts = match wire {
            Wire::Node(parts) if parts.len() == 3 => parts,
            _ => {
                return Err(format!(
                    "{LFI_UI_FRAME}: an element is [kind, settings, children], got {wire:?}"
                ))
            }
        };
        let name = match &parts[0] {
            Wire::Text(name) => name,
            other => {
                return Err(format!(
                    "{LFI_UI_FRAME}: an element's kind is text, got {other:?}"
                ))
            }
        };
        let kind = Kind::from_name(name).ok_or_else(|| {
            format!(
                "{LFI_UI_KIND}: a described tree names element kind '{name}', which this host \
                 does not know"
            )
        })?;
        let settings = match &parts[1] {
            Wire::Node(settings) => settings,
            other => {
                return Err(format!(
                    "{LFI_UI_FRAME}: an element's settings are a node, got {other:?}"
                ))
            }
        };
        let mut set = Vec::with_capacity(settings.len());
        for setting in settings {
            let pair = match setting {
                Wire::Node(pair) if pair.len() == 2 => pair,
                other => {
                    return Err(format!(
                        "{LFI_UI_FRAME}: a `set` rule is [token, value], got {other:?}"
                    ))
                }
            };
            let token = match &pair[0] {
                Wire::Text(token) => token.clone(),
                other => {
                    return Err(format!(
                        "{LFI_UI_FRAME}: a `set` token is text, got {other:?}"
                    ))
                }
            };
            let value = u32::try_from(match pair[1] {
                Wire::Int(value) => value,
                ref other => {
                    return Err(format!(
                        "{LFI_UI_FRAME}: a `set` value is an integer, got {other:?}"
                    ))
                }
            })
            .map_err(|_| format!("{LFI_UI_FRAME}: a `set` value outside the u32 range"))?;
            set.push((token, value));
        }
        let children = match &parts[2] {
            Wire::Node(children) => children,
            other => {
                return Err(format!(
                    "{LFI_UI_FRAME}: an element's children are a node, got {other:?}"
                ))
            }
        };
        let mut element = Element {
            kind,
            set,
            children: Vec::with_capacity(children.len()),
        };
        for child in children {
            element.children.push(Element::from_wire(child, depth + 1)?);
        }
        Ok(element)
    }

    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            set: Vec::new(),
            children: Vec::new(),
        }
    }

    /// A `set` rule: the token and the value the subtree asks for. Whether the
    /// value survives the mount is the host's decision — see [`TokenRule`].
    pub fn set(mut self, token: &str, value: u32) -> Self {
        self.set.push((token.to_string(), value));
        self
    }

    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }
}

/// What the host says about a token it knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenRule {
    /// The host pins this token: its value is the one that renders, and a
    /// module's `set` for it is shadowed (the mount boundary is the last
    /// writer). A theme colour or a font size belongs here.
    Host(u32),
    /// The host knows the token but lets the subtree choose: the module's value
    /// stands, and a node that set nothing inherits its scope's value.
    Themed,
}

/// The host's style policy: the **closed** set of tokens a tree may name, and
/// what the host decides for each. A token absent from this map is refused.
#[derive(Clone, Debug, Default)]
pub struct Policy {
    tokens: BTreeMap<String, TokenRule>,
}

impl Policy {
    pub fn new() -> Self {
        Self::default()
    }

    /// A token the host pins to `value`.
    pub fn pinned(mut self, token: &str, value: u32) -> Self {
        self.tokens
            .insert(token.to_string(), TokenRule::Host(value));
        self
    }

    /// A token the subtree may set for itself.
    pub fn themed(mut self, token: &str) -> Self {
        self.tokens.insert(token.to_string(), TokenRule::Themed);
        self
    }

    pub fn rule(&self, token: &str) -> Option<TokenRule> {
        self.tokens.get(token).copied()
    }

    pub fn tokens(&self) -> impl Iterator<Item = (&str, TokenRule)> {
        self.tokens
            .iter()
            .map(|(name, rule)| (name.as_str(), *rule))
    }
}

/// A mounted node: the id the host issued, its kind and the style that resolves
/// for it. This is the whole of what a backend sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mounted {
    pub id: NodeId,
    pub kind: Kind,
    pub style: BTreeMap<String, u32>,
}

/// A whole mounted tree, in mount order (parents before children).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    nodes: Vec<Mounted>,
}

impl Mount {
    /// Decode and mount one description frame (the stage B sink both modes
    /// share), so a ring message and a port message take exactly this path.
    pub fn from_message(message: &Message, policy: &Policy) -> Result<Mount, String> {
        let wire = one_field(message, UI_TAG_DESCRIBE)?;
        let tree = Element::from_wire(wire, 1)?;
        mount(&tree, policy)
    }

    /// Decode and apply one patch frame against this mount.
    pub fn apply_message(&self, policy: &Policy, message: &Message) -> Result<Mounted, String> {
        let wire = one_field(message, UI_TAG_PATCH)?;
        let patch = Patch::from_wire(wire)?;
        self.apply(policy, &patch)
    }

    pub fn nodes(&self) -> &[Mounted] {
        &self.nodes
    }

    pub fn get(&self, id: NodeId) -> Option<&Mounted> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// Apply a patch, returning the node as it now reads. The patch can only
    /// change tokens the host left [`TokenRule::Themed`]: a pinned token keeps
    /// the host's value, so a module cannot restyle its way out of the theme.
    pub fn apply(&self, policy: &Policy, patch: &Patch) -> Result<Mounted, String> {
        let mut node = self.get(patch.id).cloned().ok_or_else(|| {
            format!(
                "{LFI_UI_NODE}: patch names node {} but this mount issued {} node(s)",
                patch.id,
                self.nodes.len()
            )
        })?;
        for (token, value) in &patch.set {
            match policy.rule(token) {
                None => {
                    return Err(format!(
                        "{LFI_UI_TOKEN}: patch names style token '{token}', which this host \
                         does not resolve"
                    ))
                }
                Some(TokenRule::Host(_)) => {}
                Some(TokenRule::Themed) => {
                    node.style.insert(token.clone(), *value);
                }
            }
        }
        Ok(node)
    }
}

/// A patch: the node it changes and the tokens it asks for. It carries values,
/// never pointers, and every id in it was issued by the mount it is applied to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub id: NodeId,
    pub set: Vec<(String, u32)>,
}

impl Patch {
    /// Encode this patch as the `patch` production above.
    pub fn to_wire(&self) -> Wire {
        Wire::Node(vec![
            Wire::Int(self.id as i64),
            Wire::Node(
                self.set
                    .iter()
                    .map(|(token, value)| {
                        Wire::Node(vec![Wire::Text(token.clone()), Wire::Int(*value as i64)])
                    })
                    .collect(),
            ),
        ])
    }

    pub fn from_wire(wire: &Wire) -> Result<Patch, String> {
        let parts = match wire {
            Wire::Node(parts) if parts.len() == 2 => parts,
            _ => {
                return Err(format!(
                    "{LFI_UI_FRAME}: a patch is [node_id, settings], got {wire:?}"
                ))
            }
        };
        let id = u32::try_from(match parts[0] {
            Wire::Int(id) => id,
            ref other => {
                return Err(format!(
                    "{LFI_UI_FRAME}: a patch's node id is an integer, got {other:?}"
                ))
            }
        })
        .map_err(|_| format!("{LFI_UI_FRAME}: a patch's node id is outside the u32 range"))?;
        let settings = match &parts[1] {
            Wire::Node(settings) => settings,
            other => {
                return Err(format!(
                    "{LFI_UI_FRAME}: a patch's settings are a node, got {other:?}"
                ))
            }
        };
        let mut set = Vec::with_capacity(settings.len());
        for setting in settings {
            let pair = match setting {
                Wire::Node(pair) if pair.len() == 2 => pair,
                other => {
                    return Err(format!(
                        "{LFI_UI_FRAME}: a patch rule is [token, value], got {other:?}"
                    ))
                }
            };
            let token = match &pair[0] {
                Wire::Text(token) => token.clone(),
                other => {
                    return Err(format!(
                        "{LFI_UI_FRAME}: a patch token is text, got {other:?}"
                    ))
                }
            };
            let value = u32::try_from(match pair[1] {
                Wire::Int(value) => value,
                ref other => {
                    return Err(format!(
                        "{LFI_UI_FRAME}: a patch value is an integer, got {other:?}"
                    ))
                }
            })
            .map_err(|_| format!("{LFI_UI_FRAME}: a patch value outside the u32 range"))?;
            set.push((token, value));
        }
        Ok(Patch { id, set })
    }

    pub fn new(id: NodeId) -> Self {
        Self {
            id,
            set: Vec::new(),
        }
    }

    pub fn set(mut self, token: &str, value: u32) -> Self {
        self.set.push((token.to_string(), value));
        self
    }
}

/// Frame a description as the one-field message a module sends. This is the
/// sender half of stage B: the bytes are the same whether the sink is a ring
/// slot (Mode A) or a port inbox (Mode B).
pub fn describe_message(tree: &Element) -> Message {
    Message::new(vec![(UI_TAG_DESCRIBE, tree.to_wire())])
}

/// Frame a patch as the one-field message a module sends.
pub fn patch_message(patch: &Patch) -> Message {
    Message::new(vec![(UI_TAG_PATCH, patch.to_wire())])
}

/// The field a message of tag `tag` must hold, and nothing else: a description
/// or patch frame is exactly one field, so an extra field cannot ride along.
fn one_field(message: &Message, tag: u16) -> Result<&Wire, String> {
    match message.fields.as_slice() {
        [(field_tag, wire)] if *field_tag == tag => Ok(wire),
        fields => Err(format!(
            "{LFI_UI_FRAME}: expected one field tagged {tag:#06x}, got {} field(s)",
            fields.len()
        )),
    }
}

/// Pop one description from the ring page the host handed the module, and mount
/// it. An empty ring is a refusal rather than an empty mount: the module asked
/// for a mount and did not send one.
pub fn mount_from_ring(
    arena: &mut [u8],
    layout: RingLayout,
    generation: u64,
    policy: &Policy,
) -> Result<Mount, String> {
    let message = ipc::ring_pop(arena, layout, generation)?
        .ok_or_else(|| format!("{LFI_UI_FRAME}: the ring holds no description to mount"))?;
    Mount::from_message(&message, policy)
}

/// Pop one patch from the ring page and apply it to `mount`.
pub fn patch_from_ring(
    arena: &mut [u8],
    layout: RingLayout,
    generation: u64,
    mount: &Mount,
    policy: &Policy,
) -> Result<Mounted, String> {
    let message = ipc::ring_pop(arena, layout, generation)?
        .ok_or_else(|| format!("{LFI_UI_FRAME}: the ring holds no patch to apply"))?;
    mount.apply_message(policy, &message)
}

/// Mode B: the same description arriving as a port message.
pub fn mount_from_port(
    table: &mut PortTable,
    handle: PortHandle,
    session: u64,
    policy: &Policy,
) -> Result<Mount, String> {
    let message = table.recv(handle, session)?;
    Mount::from_message(&message, policy)
}

/// Mode B: the same patch arriving as a port message.
pub fn patch_from_port(
    table: &mut PortTable,
    handle: PortHandle,
    session: u64,
    mount: &Mount,
    policy: &Policy,
) -> Result<Mounted, String> {
    let message = table.recv(handle, session)?;
    mount.apply_message(policy, &message)
}

/// One frame a ring drain applied, in the order it was applied. This is what a
/// host loop reports after a call; it holds no pointer and no page, so a
/// backend consumes it without ever naming the module's arena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// A description was mounted; `mount` is the tree a later patch names.
    Describe(Mount),
    /// A patch was applied to the current mount.
    Patch(Mounted),
}

/// Pop and apply every description and patch the module left in its ring page,
/// in send order, until the ring is empty. `mount` is the host's current tree:
/// a description replaces it, and a patch must name a node id that tree issued
/// — so a module cannot patch a tree it has not mounted in this run, and a
/// patch that arrives before any description is a refusal, not a no-op.
///
/// An empty ring is `Ok(vec![])`: "the module sent nothing" and "the module
/// sent something the host refused" stay different answers.
pub fn drain_from_ring(
    arena: &mut [u8],
    layout: RingLayout,
    generation: u64,
    mount: &mut Option<Mount>,
    policy: &Policy,
) -> Result<Vec<Applied>, String> {
    let mut applied = Vec::new();
    while let Some(message) = ipc::ring_pop(arena, layout, generation)? {
        let tag = match message.fields.as_slice() {
            [(tag, _)] => *tag,
            fields => {
                return Err(format!(
                    "{LFI_UI_FRAME}: expected one field per frame, got {} field(s)",
                    fields.len()
                ))
            }
        };
        match tag {
            UI_TAG_DESCRIBE => {
                let mounted = Mount::from_message(&message, policy)?;
                *mount = Some(mounted.clone());
                applied.push(Applied::Describe(mounted));
            }
            UI_TAG_PATCH => {
                let current = mount.as_ref().ok_or_else(|| {
                    format!("{LFI_UI_FRAME}: a patch arrived before any description was mounted")
                })?;
                applied.push(Applied::Patch(current.apply_message(policy, &message)?));
            }
            other => {
                return Err(format!(
                    "{LFI_UI_FRAME}: a UI frame tag of {other:#06x} is neither a description nor a patch"
                ))
            }
        }
    }
    Ok(applied)
}

/// Mount a described tree: validate the caps, resolve the tokens (the module's
/// `set` rules first, then the host's pinned ones), and issue ids in mount
/// order.
pub fn mount(tree: &Element, policy: &Policy) -> Result<Mount, String> {
    let mut nodes = Vec::new();
    walk(tree, policy, &BTreeMap::new(), 1, &mut nodes)?;
    Ok(Mount { nodes })
}

fn walk(
    element: &Element,
    policy: &Policy,
    inherited: &BTreeMap<String, u32>,
    depth: usize,
    out: &mut Vec<Mounted>,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "{}: a described tree nests {depth} deep, past the cap of {MAX_DEPTH}",
            crate::ipc::LFI_MESSAGE
        ));
    }
    if out.len() >= MAX_NODES {
        return Err(format!(
            "{}: a described tree holds more than {MAX_NODES} node(s)",
            crate::ipc::LFI_MESSAGE
        ));
    }

    let mut style = inherited.clone();
    for (token, value) in &element.set {
        match policy.rule(token) {
            None => {
                return Err(format!(
                    "{LFI_UI_TOKEN}: a {} names style token '{token}', which this host does \
                     not resolve",
                    element.kind.name()
                ))
            }
            Some(TokenRule::Themed) => {
                style.insert(token.clone(), *value);
            }
            // The host's value is applied below, after the subtree's, so this
            // `set` is shadowed rather than refused: a module may ask for a
            // pinned token and simply not get it.
            Some(TokenRule::Host(_)) => {}
        }
    }
    // The mount boundary is the last writer: every token the host pins takes
    // its value on every mounted node, whatever the subtree asked for.
    for (token, rule) in policy.tokens() {
        if let TokenRule::Host(value) = rule {
            style.insert(token.to_string(), value);
        }
    }

    let id = out.len() as NodeId;
    out.push(Mounted {
        id,
        kind: element.kind,
        style: style.clone(),
    });
    for child in &element.children {
        walk(child, policy, &style, depth + 1, out)?;
    }
    Ok(())
}
