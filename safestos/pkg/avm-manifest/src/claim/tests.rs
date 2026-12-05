//! Negative controls for the D24 envelope: every one of these must refuse.
//!
//! The positive cases are deliberately few (a signed claim verifies and
//! returns its payload, and signing is deterministic); the value of this layer
//! is what it *rejects*, so each rejection is its own case with the expected
//! variant named.

use super::*;

const PAYLOAD: &[u8] = br#"{"schema":1,"profile":"dev","module":"Demo"}"#;

fn key(seed: u8) -> SigningKey<MlDsa65> {
    signing_key_from_seed(&[seed; 32]).expect("seed")
}

fn trusted(key: &SigningKey<MlDsa65>) -> Vec<u8> {
    verifying_key_bytes(key)
}

fn requirements<'a>(trusted_keys: &'a [Vec<u8>], now: u64) -> ClaimRequirements<'a> {
    ClaimRequirements {
        trusted_keys,
        required_epoch: Some(7),
        max_age_secs: Some(60),
        now_unix: now,
        clock_skew_secs: 5,
    }
}

fn frame(epoch: u64, issued: u64) -> Vec<u8> {
    sign_claim(PAYLOAD, epoch, issued, &key(1))
}

#[test]
fn a_signed_claim_verifies_and_returns_the_exact_payload() {
    let k = key(1);
    let keys = vec![trusted(&k)];
    let bytes = sign_claim(PAYLOAD, 7, 1_000, &k);
    let envelope = verify_claim(&bytes, &requirements(&keys, 1_010)).expect("verifies");
    assert_eq!(envelope.payload, PAYLOAD);
    assert_eq!(envelope.epoch, 7);
    assert_eq!(envelope.issued_unix, 1_000);
    assert_eq!(envelope.algorithm, ALGORITHM_ML_DSA_65);
    assert_eq!(envelope.verifying_key, keys[0].as_slice());
}

#[test]
fn signing_is_deterministic_so_the_envelope_bytes_are_stable() {
    // ML-DSA's signing here is the deterministic variant, and the header is
    // fixed by the arguments: the same claim must produce the same bytes, or a
    // deployment could not diff two envelopes for the same payload.
    assert_eq!(frame(7, 1_000), frame(7, 1_000));
    assert_ne!(frame(7, 1_000), frame(8, 1_000));
}

#[test]
fn a_tampered_payload_is_refused() {
    let k = key(1);
    let keys = vec![trusted(&k)];
    let mut bytes = frame(7, 1_000);
    let at = HEADER_LEN + 3;
    bytes[at] ^= 0x01;
    assert!(matches!(
        verify_claim(&bytes, &requirements(&keys, 1_010)),
        Err(ClaimError::Signature(_))
    ));
}

#[test]
fn a_tampered_header_is_refused() {
    // Freshness lives inside the signed message, so moving the issue time back
    // to defeat an age bound breaks the signature instead.
    let k = key(1);
    let keys = vec![trusted(&k)];
    let mut bytes = frame(7, 1_000);
    let issued = 16..24;
    bytes[issued.clone()].copy_from_slice(&500u64.to_be_bytes());
    assert!(matches!(
        verify_claim(&bytes, &requirements(&keys, 1_010)),
        Err(ClaimError::Signature(_))
    ));
}

#[test]
fn an_elliptic_curve_algorithm_id_is_refused() {
    // Id 2 is not assigned; this is the shape a legacy Ed25519 claim would
    // present. The gate refuses it before any key or signature work, so a
    // curved signature cannot be read as a claim even if it were valid.
    let k = key(1);
    let keys = vec![trusted(&k)];
    let mut bytes = frame(7, 1_000);
    bytes[6..8].copy_from_slice(&2u16.to_be_bytes());
    assert!(matches!(
        verify_claim(&bytes, &requirements(&keys, 1_010)),
        Err(ClaimError::UnsupportedAlgorithm(2))
    ));
}

#[test]
fn a_key_the_deployment_does_not_trust_is_refused() {
    let signer = key(1);
    let other = key(2);
    let keys = vec![trusted(&other)];
    let bytes = sign_claim(PAYLOAD, 7, 1_000, &signer);
    assert!(matches!(
        verify_claim(&bytes, &requirements(&keys, 1_010)),
        Err(ClaimError::UntrustedKey(_))
    ));
    // An embedded key never vouches for itself: the same envelope with an
    // empty trusted set is still refused.
    let none: Vec<Vec<u8>> = Vec::new();
    assert!(matches!(
        verify_claim(&bytes, &requirements(&none, 1_010)),
        Err(ClaimError::UntrustedKey(_))
    ));
}

#[test]
fn a_frame_with_a_bad_magic_or_version_is_refused() {
    let bytes = frame(7, 1_000);
    let mut wrong_magic = bytes.clone();
    wrong_magic[0] = b'X';
    assert!(matches!(
        ClaimEnvelope::parse(&wrong_magic),
        Err(ClaimError::Corrupt(_))
    ));
    let mut wrong_version = bytes;
    wrong_version[4..6].copy_from_slice(&2u16.to_be_bytes());
    assert!(matches!(
        ClaimEnvelope::parse(&wrong_version),
        Err(ClaimError::Corrupt(_))
    ));
}

#[test]
fn truncation_and_trailing_bytes_are_refused() {
    let bytes = frame(7, 1_000);
    let cut = bytes.len() - 1;
    assert!(matches!(
        ClaimEnvelope::parse(&bytes[..cut]),
        Err(ClaimError::Corrupt(_))
    ));
    let mut longer = bytes.clone();
    longer.push(0);
    let err = ClaimEnvelope::parse(&longer).expect_err("trailing byte");
    assert!(matches!(err, ClaimError::Corrupt(_)));
    assert!(err.to_string().contains("trailing"));
    assert!(matches!(
        ClaimEnvelope::parse(&bytes[..8]),
        Err(ClaimError::Corrupt(_))
    ));
}

#[test]
fn an_impossible_payload_length_is_refused() {
    let mut bytes = frame(7, 1_000);
    bytes[24..32].copy_from_slice(&u64::MAX.to_be_bytes());
    assert!(matches!(
        ClaimEnvelope::parse(&bytes),
        Err(ClaimError::Corrupt(_))
    ));
}

#[test]
fn a_corrupt_signature_is_refused() {
    let k = key(1);
    let keys = vec![trusted(&k)];
    let mut bytes = frame(7, 1_000);
    let last = bytes.len() - 1;
    bytes[last] ^= 0x80;
    // ML-DSA signatures end in hint bytes, so a flip there can fail decoding
    // (`Corrupt`) rather than verification (`Signature`). Both are refusals;
    // anything else — in particular an `Ok` — is the bug this guards.
    match verify_claim(&bytes, &requirements(&keys, 1_010)) {
        Err(ClaimError::Signature(_)) | Err(ClaimError::Corrupt(_)) => {}
        other => panic!("a corrupt signature must be refused, got {other:?}"),
    }
}

#[test]
fn a_stale_envelope_is_refused() {
    let k = key(1);
    let keys = vec![trusted(&k)];
    let bytes = frame(7, 1_000);
    // Exactly at the bound is still fresh; one second past it is not.
    assert!(verify_claim(&bytes, &requirements(&keys, 1_060)).is_ok());
    assert!(matches!(
        verify_claim(&bytes, &requirements(&keys, 1_061)),
        Err(ClaimError::Stale { .. })
    ));
}

#[test]
fn an_older_policy_epoch_is_refused() {
    // The signed epoch must be at least the deployment's; a rollback to a
    // weaker grant set is refused even with a valid signature.
    let k = key(1);
    let keys = vec![trusted(&k)];
    let bytes = frame(7, 1_000);
    let mut required = requirements(&keys, 1_010);
    required.required_epoch = Some(8);
    assert!(matches!(
        verify_claim(&bytes, &required),
        Err(ClaimError::Epoch {
            required: 8,
            found: 7
        })
    ));
}

#[test]
fn an_envelope_issued_in_the_future_is_refused() {
    let k = key(1);
    let keys = vec![trusted(&k)];
    let bytes = frame(7, 1_000);
    // Skew 5 accepts exactly +5 and refuses +6.
    assert!(verify_claim(&bytes, &requirements(&keys, 995)).is_ok());
    assert!(matches!(
        verify_claim(&bytes, &requirements(&keys, 994)),
        Err(ClaimError::ClockSkew { .. })
    ));
}
