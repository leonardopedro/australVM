//! A tiny in-memory pack repository shared by the transport tests
//! (`pack_http.rs` and `pack_h3.rs`).
//!
//! `handle` is transport-free: it takes a method, path and body and returns a
//! status and body, so the HTTP/1.1 mock and the HTTP/3 mock serve exactly the
//! same repository and a protocol difference cannot hide behind a second
//! implementation.

#![allow(dead_code)]

pub mod cover;

use std::collections::{BTreeSet, HashMap, HashSet};

use avm_cas::engine::hex;
use avm_cas::pack::Pack;

#[derive(Default)]
pub struct Mock {
    pub packs: HashMap<String, Vec<u8>>,
    pub manifests: HashMap<String, Vec<u8>>,
    pub derivations: HashMap<String, String>,
    /// `Authorization` header value per request, in arrival order.
    pub auth: Vec<String>,
}

pub fn handle(state: &mut Mock, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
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
                (201, b"stored\n".to_vec())
            }
            _ => (409, b"bad pack\n".to_vec()),
        },
        ("GET", "packs", id) if !id.is_empty() => match state.packs.get(id) {
            Some(bytes) => (200, bytes.clone()),
            None => (404, b"not found\n".to_vec()),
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
                serde_json::to_vec(&serde_json::json!({ "packs": packs })).unwrap(),
            )
        }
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
                serde_json::to_vec(&serde_json::json!({ "missing": missing, "packs": packs }))
                    .unwrap(),
            )
        }
        ("PUT", "manifests", id) => {
            state.manifests.insert(id.to_string(), body.to_vec());
            (201, b"stored\n".to_vec())
        }
        ("GET", "manifests", id) => match state.manifests.get(id) {
            Some(bytes) => (200, bytes.clone()),
            None => (404, b"not found\n".to_vec()),
        },
        ("PUT", "derivations", id) => {
            state
                .derivations
                .insert(id.to_string(), String::from_utf8_lossy(body).to_string());
            (201, b"stored\n".to_vec())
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
                serde_json::to_vec(&serde_json::json!({ "manifests": manifests })).unwrap(),
            )
        }
        _ => (404, b"not found\n".to_vec()),
    }
}
