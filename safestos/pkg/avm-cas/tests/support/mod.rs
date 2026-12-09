//! A tiny in-memory pack repository shared by the transport tests
//! (`pack_http.rs` and `pack_h3.rs`).
//!
//! `handle` is transport-free: it takes a method, path, headers and body and
//! returns a status, headers and body, so the HTTP/1.1 mock, the HTTP/2 mock
//! and the HTTP/3 mock serve exactly the same repository and a protocol
//! difference cannot hide behind a second implementation.
//!
//! `plan_answer` is the `POST /packs/plan` oracle, shared by
//! `pack_ranges.rs` (h2c) and `pack_h3.rs` so the two do not plan differently.

#![allow(dead_code)]

pub mod cover;

use std::collections::{BTreeSet, HashMap, HashSet};

use avm_cas::cover::Cover;
use avm_cas::engine::{hex, unhex, Digest};
use avm_cas::pack::Pack;
use avm_cas::ChunkSpan;

#[derive(Default)]
pub struct Mock {
    pub packs: HashMap<String, Vec<u8>>,
    /// `GAVMCV01` covers by id, served at `covers/<id>` and planned from.
    pub covers: HashMap<String, Vec<u8>>,
    pub manifests: HashMap<String, Vec<u8>>,
    pub derivations: HashMap<String, String>,
    /// Manifests published under each package name (`index/<name>/<hex>`).
    pub index: HashMap<String, BTreeSet<String>>,
    /// `Authorization` header value per request, in arrival order.
    pub auth: Vec<String>,
}

impl Mock {
    /// Every object by the uri the plan and the range fetch address it with.
    pub fn objects(&self) -> HashMap<String, Vec<u8>> {
        let mut objects = HashMap::new();
        for (id, bytes) in &self.packs {
            objects.insert(format!("packs/{id}"), bytes.clone());
        }
        for (id, bytes) in &self.covers {
            objects.insert(format!("covers/{id}"), bytes.clone());
        }
        objects
    }
}

pub type Answer = (u16, Vec<(&'static str, String)>, Vec<u8>);

/// Answers `POST /packs/plan` the way the daemon does: covers deepest-first,
/// then an L0 pack only for the hashes no cover holds.
pub fn plan_answer(body: &[u8], objects: &HashMap<String, Vec<u8>>) -> Vec<u8> {
    let request: serde_json::Value = serde_json::from_slice(body).unwrap();
    let wanted: Vec<Digest> = request["hashes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|value| unhex(value.as_str().unwrap_or_default()).ok())
        .collect();
    let mut answered: HashSet<Digest> = HashSet::new();
    let mut planned = Vec::new();

    let mut covers: Vec<(u8, String)> = objects
        .iter()
        .filter(|(uri, _)| uri.starts_with("covers/"))
        .map(|(uri, bytes)| {
            let cover = Cover::open(bytes).unwrap();
            (cover.level(), uri.clone())
        })
        .collect();
    covers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (level, uri) in covers {
        let cover = Cover::open(&objects[&uri]).unwrap();
        let ranges = ranges_for(&wanted, &mut answered, |hash| cover.locate(hash));
        if !ranges.is_empty() {
            planned.push(object_json("cover", &uri, level, ranges));
        }
    }

    let mut packs: Vec<String> = objects
        .iter()
        .filter(|(uri, _)| uri.starts_with("packs/"))
        .map(|(uri, _)| uri.clone())
        .collect();
    packs.sort();
    for uri in packs {
        let pack = Pack::open(&objects[&uri]).unwrap();
        let ranges = ranges_for(&wanted, &mut answered, |hash| pack.locate(hash));
        if !ranges.is_empty() {
            planned.push(object_json("pack", &uri, 0, ranges));
        }
    }

    let missing: Vec<String> = wanted
        .iter()
        .filter(|hash| !answered.contains(*hash))
        .map(|hash| hex(hash))
        .collect();
    serde_json::to_vec(&serde_json::json!({ "objects": planned, "missing": missing })).unwrap()
}

fn ranges_for(
    wanted: &[Digest],
    answered: &mut HashSet<Digest>,
    locate: impl Fn(&Digest) -> Option<ChunkSpan>,
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for hash in wanted {
        if answered.contains(hash) {
            continue;
        }
        let Some(span) = locate(hash) else { continue };
        answered.insert(*hash);
        out.push(serde_json::json!({
            "hash": hex(hash),
            "offset": span.offset,
            "stored_len": span.stored_len,
            "raw_len": span.raw_len,
            "codec": span.codec,
        }));
    }
    out
}

fn object_json(
    kind: &str,
    uri: &str,
    level: u8,
    ranges: Vec<serde_json::Value>,
) -> serde_json::Value {
    let name = uri.rsplit('/').next().unwrap();
    let id = name.split('.').next().unwrap();
    serde_json::json!({ "kind": kind, "id": id, "level": level, "uri": uri, "ranges": ranges })
}

/// A whole object, or the byte range a `Range` header asked for.
fn ranged(object: &[u8], range: Option<&str>) -> Answer {
    let Some(range) = range else {
        return (
            200,
            vec![("accept-ranges", "bytes".to_string())],
            object.to_vec(),
        );
    };
    let spec = range.strip_prefix("bytes=").unwrap_or(range);
    let parsed = spec
        .split_once('-')
        .and_then(|(start, end)| Some((start.parse::<usize>().ok()?, end.parse::<usize>().ok()?)));
    let Some((start, end)) = parsed else {
        return (416, Vec::new(), b"bad range\n".to_vec());
    };
    if start > end || end >= object.len() {
        return (
            416,
            vec![("content-range", format!("bytes */{}", object.len()))],
            b"range not satisfiable\n".to_vec(),
        );
    }
    (
        206,
        vec![(
            "content-range",
            format!("bytes {start}-{end}/{}", object.len()),
        )],
        object[start..=end].to_vec(),
    )
}

pub fn handle(state: &mut Mock, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let (status, _, body) = handle_ranged(state, method, path, None, body);
    (status, body)
}

pub fn handle_ranged(
    state: &mut Mock,
    method: &str,
    path: &str,
    range: Option<&str>,
    body: &[u8],
) -> Answer {
    let path = path.trim_start_matches('/');
    let mut parts = path.split('/');
    let kind = parts.next().unwrap_or_default();
    let id = parts.next().unwrap_or_default();
    match (method, kind, id) {
        ("PUT", "packs", id) => match Pack::open(body) {
            // The name is the digest of the bytes, so an id already present is
            // a no-op (immutable) and a mismatch is refused.
            Ok(pack) if hex(&pack.id()) == id => {
                state.packs.insert(id.to_string(), body.to_vec());
                (201, Vec::new(), b"stored\n".to_vec())
            }
            _ => (409, Vec::new(), b"bad pack\n".to_vec()),
        },
        ("GET", "packs", id) if !id.is_empty() => match state.packs.get(id) {
            Some(bytes) => ranged(bytes, range),
            None => (404, Vec::new(), b"not found\n".to_vec()),
        },
        ("GET", "covers", id) if !id.is_empty() => match state.covers.get(id) {
            Some(bytes) => ranged(bytes, range),
            None => (404, Vec::new(), b"not found\n".to_vec()),
        },
        ("GET", "packs", "") => {
            let packs: Vec<serde_json::Value> = state
                .packs
                .iter()
                .filter_map(|(id, bytes)| {
                    let pack = Pack::open(bytes).ok()?;
                    Some(serde_json::json!({ "id": id, "chunks": pack.len() }))
                })
                .collect();
            (
                200,
                Vec::new(),
                serde_json::to_vec(&serde_json::json!({ "packs": packs })).unwrap(),
            )
        }
        ("POST", "packs", "plan") => (200, Vec::new(), plan_answer(body, &state.objects())),
        ("POST", "packs", "lookup") => {
            let value: serde_json::Value = serde_json::from_slice(body).unwrap();
            let wanted: Vec<String> = value["hashes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let mut covered = HashSet::new();
            let mut packs = BTreeSet::new();
            for (id, bytes) in &state.packs {
                let Ok(pack) = Pack::open(bytes) else { continue };
                for hash in pack.hashes() {
                    let hash = hex(&hash);
                    if wanted.contains(&hash) {
                        covered.insert(hash);
                        packs.insert(id.clone());
                    }
                }
            }
            let missing: Vec<&String> = wanted.iter().filter(|h| !covered.contains(*h)).collect();
            (
                200,
                Vec::new(),
                serde_json::to_vec(&serde_json::json!({ "missing": missing, "packs": packs }))
                    .unwrap(),
            )
        }
        ("PUT", "manifests", id) => {
            state.manifests.insert(id.to_string(), body.to_vec());
            (201, Vec::new(), b"stored\n".to_vec())
        }
        ("GET", "manifests", id) => match state.manifests.get(id) {
            Some(bytes) => (200, Vec::new(), bytes.clone()),
            None => (404, Vec::new(), b"not found\n".to_vec()),
        },
        ("PUT", "index", name) => {
            let hex = parts.next().unwrap_or_default().to_string();
            state.index.entry(name.to_string()).or_default().insert(hex);
            (201, Vec::new(), b"stored\n".to_vec())
        }
        ("GET", "index", name) => {
            let manifests: Vec<&String> = state
                .index
                .get(name)
                .map(|entries| entries.iter().collect())
                .unwrap_or_default();
            (
                200,
                Vec::new(),
                serde_json::to_vec(&serde_json::json!({ "manifests": manifests })).unwrap(),
            )
        }
        ("PUT", "derivations", id) => {
            state
                .derivations
                .insert(id.to_string(), String::from_utf8_lossy(body).to_string());
            (201, Vec::new(), b"stored\n".to_vec())
        }
        ("POST", "derivations", "lookup") => {
            let value: serde_json::Value = serde_json::from_slice(body).unwrap();
            let mut manifests = serde_json::Map::new();
            for drv in value["derivations"].as_array().unwrap() {
                let drv = drv.as_str().unwrap();
                let entry = state
                    .derivations
                    .get(drv)
                    .map_or(serde_json::Value::Null, |id| {
                        serde_json::Value::String(id.clone())
                    });
                manifests.insert(drv.to_string(), entry);
            }
            (
                200,
                Vec::new(),
                serde_json::to_vec(&serde_json::json!({ "manifests": manifests })).unwrap(),
            )
        }
        _ => (404, Vec::new(), b"not found\n".to_vec()),
    }
}
