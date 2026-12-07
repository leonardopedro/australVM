//! ML-DSA-65 manifest signatures (Sprint 1, Task 1.3; moved to `avm-manifest`
//! in Sprint 7 so the CLI and the store share one verification).
//!
//! Every root manifest carries the builder's ML-DSA-65 (FIPS 204,
//! post-quantum) signature over its canonical *unsigned* encoding (and names
//! the verifying key), so a poisoned remote cache cannot forge a cell.
//! Verification is public; forgery needs the builder's seed.
//!
//! Keys are raw 32-byte seeds (`SigningKey::new_from_slice`); tests derive
//! them from fixed bytes so no RNG dependency exists anywhere in the store.
//! The retired Ed25519 encodings (manifest formats 1–3) still parse but are
//! refused by [`verify_manifest`]; re-signing one is an explicit
//! `Manifest::migrate_to_current_format`.
//!
//! The primitives and their fail-closed rules live in [`avm_manifest`]; this
//! module keeps the store's public API and maps failures onto [`CasError`].

use crate::engine::Manifest;
use crate::CasError;
use ml_dsa::MlDsa65;

pub use avm_manifest::{signing_key_from_seed, verifying_key_bytes};

/// Sign `manifest` in place: records the verifying key and an ML-DSA-65
/// signature over the canonical unsigned encoding (the manifest's identity
/// digest). A legacy-format manifest is refused; migrate it first.
pub fn sign_manifest(
    manifest: &mut Manifest,
    key: &ml_dsa::SigningKey<MlDsa65>,
) -> Result<(), CasError> {
    avm_manifest::sign_manifest(manifest, key).map_err(CasError::from)
}

/// Verify a manifest's embedded signature. Unsigned manifests, manifests
/// whose key field is missing, mismatched signatures and legacy Ed25519
/// encodings all fail with a `Signature` error — fail-closed, no "unsigned is
/// fine" path and no elliptic-curve fallback.
pub fn verify_manifest(manifest: &Manifest) -> Result<(), CasError> {
    avm_manifest::verify_manifest(manifest).map_err(CasError::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Manifest;

    fn seed(n: u8) -> [u8; 32] {
        let mut s = [0u8; 32];
        s[0] = n;
        s[31] = 0xA5;
        s
    }

    #[test]
    fn sign_verify_roundtrip() {
        let key = signing_key_from_seed(&seed(1));
        let mut m = Manifest::new("demo", "0.1.0");
        m.total_size = 1234;
        sign_manifest(&mut m, &key).expect("a current-format manifest signs");
        verify_manifest(&m).expect("fresh signature must verify");
        // Identity is signature-independent: signing does not move the hash.
        let before = Manifest::new("demo", "0.1.0");
        let mut signed = before.clone();
        sign_manifest(&mut signed, &key).expect("a current-format manifest signs");
        assert_eq!(signed.identity_digest(), before.identity_digest());
    }

    #[test]
    fn tampered_manifest_fails() {
        let key = signing_key_from_seed(&seed(2));
        let mut m = Manifest::new("demo", "0.1.0");
        sign_manifest(&mut m, &key).expect("signs");
        m.total_size += 1; // tamper after signing
        assert!(matches!(verify_manifest(&m), Err(CasError::Signature(_))));
    }

    #[test]
    fn unsigned_manifest_fails_closed() {
        let m = Manifest::new("demo", "0.1.0");
        assert!(matches!(verify_manifest(&m), Err(CasError::Signature(_))));
    }

    #[test]
    fn wrong_key_fails() {
        let mut m = Manifest::new("demo", "0.1.0");
        sign_manifest(&mut m, &signing_key_from_seed(&seed(3))).expect("signs");
        // Rewrite the claimed key with a different one.
        m.pubkey = Some(verifying_key_bytes(&signing_key_from_seed(&seed(4))));
        assert!(matches!(verify_manifest(&m), Err(CasError::Signature(_))));
    }

    #[test]
    fn a_legacy_format_is_refused_rather_than_verified() {
        let legacy = Manifest::new_v3("demo", "0.1.0", 2);
        let err = verify_manifest(&legacy).expect_err("legacy Ed25519 is not verified");
        assert!(format!("{err}").contains("legacy Ed25519"), "{err}");
    }
}
