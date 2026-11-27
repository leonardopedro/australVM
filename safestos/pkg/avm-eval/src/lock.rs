//! `plan.lock` — pinned derivation identities (Sprint 6.5, §7.2 item 2).
//!
//! The closure-guarded memo tier (L0) can adopt a stored build by name, but
//! it has to *walk the subtree* to compute the plan-side closure, so a warm
//! evaluation still does one hash per node. A lock file moves that work out
//! of the hot path: it records, per name, the derivation id, the manifest
//! the build lives in, and the closure it was computed from. With a lock an
//! evaluation adopts the id in O(1) and never descends.
//!
//! Semantics — the same contract every lock file has (`Cargo.lock`,
//! `package-lock.json`): the lock **is** the assertion about inputs. If a
//! source or dependency changes, the lock is stale and must be regenerated
//! (`avm-pkg lock`); evaluating with a stale lock resolves the pinned ids,
//! not the changed plan's. That is why `eval` reports `lock_hits`
//! separately: a caller can always tell which nodes came from the pin
//! rather than from hashing.
//!
//! The file itself is plain JSON with hex digests, so a human can review a
//! lock diff:

use crate::hash::DerivationId;
use crate::memo::PinnedIndex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const LOCK_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockEntry {
    /// Derivation id the lock pins.
    pub drv_hash: String,
    /// Manifest identity that holds the built cell for it.
    pub manifest_id: String,
    /// Input-closure digest it was pinned from (`None` for a v1 record
    /// written before closures were available).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanLock {
    pub version: u32,
    /// Sorted by name (a `BTreeMap`), so a lock file diff is minimal.
    pub entries: BTreeMap<String, LockEntry>,
}

impl Default for PlanLock {
    fn default() -> Self {
        Self::new()
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((b & 0xF) as u32, 16).unwrap());
    }
    s
}

pub fn from_hex(s: &str) -> Result<[u8; 32], String> {
    if s.len() != 64 {
        return Err(format!("digest must be 64 hex chars, got {}", s.len()));
    }
    let b = s.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (b[2 * i] as char)
            .to_digit(16)
            .ok_or_else(|| "bad hex".to_string())? as u8;
        let lo = (b[2 * i + 1] as char)
            .to_digit(16)
            .ok_or_else(|| "bad hex".to_string())? as u8;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

impl PlanLock {
    pub fn new() -> Self {
        PlanLock {
            version: LOCK_VERSION,
            entries: BTreeMap::new(),
        }
    }

    pub fn insert(
        &mut self,
        name: &str,
        drv_hash: &DerivationId,
        manifest_id: &DerivationId,
        closure: Option<&DerivationId>,
    ) {
        self.entries.insert(
            name.to_string(),
            LockEntry {
                drv_hash: to_hex(drv_hash),
                manifest_id: to_hex(manifest_id),
                closure: closure.map(|c| to_hex(c)),
            },
        );
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(|k| k.as_str()).collect()
    }

    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("plan.lock: {e}"))
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let lock: PlanLock =
            serde_json::from_str(text).map_err(|e| format!("plan.lock undecodable: {e}"))?;
        if lock.version != LOCK_VERSION {
            return Err(format!(
                "plan.lock version {} unsupported (this build writes {LOCK_VERSION})",
                lock.version
            ));
        }
        // Validate every digest now, not at the first lookup: a malformed
        // lock must fail before it can resolve anything.
        for (name, e) in &lock.entries {
            from_hex(&e.drv_hash)
                .map_err(|err| format!("plan.lock `{name}` drv_hash: {err}"))?;
            from_hex(&e.manifest_id)
                .map_err(|err| format!("plan.lock `{name}` manifest_id: {err}"))?;
            if let Some(c) = &e.closure {
                from_hex(c).map_err(|err| format!("plan.lock `{name}` closure: {err}"))?;
            }
        }
        Ok(lock)
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        let text = self.to_json()?;
        std::fs::write(path, text).map_err(|e| format!("write {}: {e}", path.display()))
    }
}

/// The memo tier consults the lock through this trait, so `avm-eval` needs
/// no knowledge of the file format and tests can supply a literal map.
impl PinnedIndex for PlanLock {
    fn pinned(&self, name: &str) -> Option<DerivationId> {
        self.entries
            .get(name)
            .and_then(|e| from_hex(&e.drv_hash).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_round_trips_and_validates_digests() {
        let mut lock = PlanLock::new();
        let drv = [1u8; 32];
        let man = [2u8; 32];
        let closure = [3u8; 32];
        lock.insert("app", &drv, &man, Some(&closure));
        let text = lock.to_json().unwrap();
        assert!(text.contains(&to_hex(&drv)), "{text}");
        let back = PlanLock::from_json(&text).unwrap();
        assert_eq!(back, lock);
        assert_eq!(back.pinned("app"), Some(drv));
        assert_eq!(back.pinned("absent"), None);

        // A short digest is refused at decode time, naming the entry.
        let broken = text.replace(&to_hex(&man), "abc");
        let err = PlanLock::from_json(&broken).unwrap_err();
        assert!(err.contains("app") && err.contains("manifest_id"), "{err}");

        // An unknown version fails loudly instead of being guessed.
        let newer = text.replace("\"version\": 1", "\"version\": 9");
        let err = PlanLock::from_json(&newer).unwrap_err();
        assert!(err.contains("version 9 unsupported"), "{err}");
    }
}
