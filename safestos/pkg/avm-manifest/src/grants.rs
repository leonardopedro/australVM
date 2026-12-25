//! EX7d: shared vocabulary for root-only transitive delegation chains and
//! explicit callback allowlists.
//!
//! `module.toml` carries these under `[grants]`:
//!
//! ```toml
//! [grants]
//! kernel = ["rs_cap_read"]
//! allow_callbacks = ["cb_progress"]
//!
//! [[grants.delegation]]
//! via = ["lib_a", "lib_b"]
//! caps = ["rs_cap_read"]
//! ```
//!
//! The host (`safestos/cranelift/src/auth.rs`) enforces them: only a root may
//! invoke a host `cap-std` verb directly, and a transitive dependency must be
//! the last hop of a chain a root declared and the root must hold the verb.
//! This module is the small, dependency-free shape the package/manifest
//! tooling validates before writing a manifest; the two validators agree on
//! the rule (non-empty `via`, non-empty `caps`, non-empty names).

use std::collections::BTreeSet;

/// One `[[grants.delegation]]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationChain {
    pub via: Vec<String>,
    pub caps: Vec<String>,
}

impl DelegationChain {
    /// Reject an empty chain or an empty capability list rather than treating
    /// it as "no restriction".
    pub fn validate(&self) -> Result<(), String> {
        if self.via.is_empty() || self.via.iter().any(|p| p.trim().is_empty()) {
            return Err("delegation `via` must be a non-empty principal chain".into());
        }
        if self.caps.is_empty() || self.caps.iter().any(|c| c.trim().is_empty()) {
            return Err("delegation `caps` must be a non-empty verb list".into());
        }
        Ok(())
    }

    /// Does this chain grant `principal` the host capability `verb`?
    pub fn grants(&self, principal: &str, verb: &str) -> bool {
        self.validate().is_ok()
            && self.via.last().map(String::as_str) == Some(principal)
            && self.caps.iter().any(|c| c == verb)
    }
}

/// `[grants] allow_callbacks`: an explicit allowlist of exported callback
/// symbols. Absent means none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallbackAllowlist {
    entries: BTreeSet<String>,
}

impl CallbackAllowlist {
    pub fn from_symbols<I, S>(symbols: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            entries: symbols.into_iter().map(Into::into).collect(),
        }
    }

    pub fn allows(&self, symbol: &str) -> bool {
        self.entries.contains(symbol)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// A callback-shaped symbol name (the same rule `auth::is_callback_symbol`
/// applies on the host side).
pub fn is_callback_symbol(name: &str) -> bool {
    name.starts_with("cb_") || name.starts_with("callback_") || name.ends_with("__callback")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(via: &[&str], caps: &[&str]) -> DelegationChain {
        DelegationChain {
            via: via.iter().map(|s| s.to_string()).collect(),
            caps: caps.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn an_empty_chain_or_empty_caps_is_refused() {
        assert!(chain(&[], &["rs_cap_read"]).validate().is_err());
        assert!(chain(&["a"], &[]).validate().is_err());
        assert!(chain(&[""], &["rs_cap_read"]).validate().is_err());
        assert!(chain(&["a"], &[""]).validate().is_err());
        assert!(chain(&["a"], &["rs_cap_read"]).validate().is_ok());
    }

    #[test]
    fn a_chain_grants_only_its_last_hop() {
        let d = chain(&["lib_a", "lib_b"], &["rs_cap_read"]);
        assert!(d.grants("lib_b", "rs_cap_read"));
        assert!(!d.grants("lib_a", "rs_cap_read"));
        assert!(!d.grants("other", "rs_cap_read"));
        assert!(!d.grants("lib_b", "rs_cap_write"));
    }

    #[test]
    fn a_callback_allowlist_allows_only_listed_symbols() {
        let allow = CallbackAllowlist::from_symbols(["cb_progress"]);
        assert!(allow.allows("cb_progress"));
        assert!(!allow.allows("cb_other"));
        assert!(allow.len() == 1);
        assert!(!CallbackAllowlist::default().allows("cb_progress"));
    }

    #[test]
    fn callback_symbol_shape() {
        assert!(is_callback_symbol("cb_done"));
        assert!(is_callback_symbol("callback_x"));
        assert!(is_callback_symbol("tick__callback"));
        assert!(!is_callback_symbol("run"));
        assert!(!is_callback_symbol("__sandbox_load"));
    }
}
