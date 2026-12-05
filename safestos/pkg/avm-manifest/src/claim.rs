//! The D24 claim envelope and its deployment gate.
//!
//! `umbrella --emit-bundle-manifest` writes the canonical *payload*: one
//! bundle's module, sources, CPS, provider identity, descriptors, features,
//! grants and the fields it could not measure. This module is the layer above
//! it — a signature over those exact bytes, and the checks a deployment must
//! pass before it trusts them.
//!
//! Three rules give the format its meaning:
//!
//! * **The payload is opaque.** Signing and verification take the payload
//!   bytes as given. Re-encoding them here would reintroduce exactly the
//!   ordering ambiguity the canonical emitter exists to remove, so this module
//!   never parses, reorders or normalizes a payload.
//! * **No elliptic curve.** The only algorithm this envelope names is
//!   ML-DSA-65 (FIPS 204, NIST security category 3, `ml_dsa::MlDsa65`). Any
//!   other algorithm id — including one that would name an Ed25519 signature —
//!   is refused with [`ClaimError::UnsupportedAlgorithm`], so an old
//!   elliptic-curve signature cannot be presented as a claim.
//! * **A signature is identity, not semantics.** Passing the gate says the
//!   payload was signed by a key the deployment trusts, and that the envelope
//!   is fresh and at the required policy epoch. It says nothing about whether
//!   the payload's claims are true; the caller's evidence-class and `unbound`
//!   checks are a separate gate.
//!
//! The envelope is a small binary frame rather than JSON for the same reason
//! the payload is canonical: a signed JSON envelope would make "which bytes
//! were signed" depend on a serializer. Its header (epoch, issue time, payload
//! length) is inside the signed message, so freshness cannot be edited after
//! signing.

use ml_dsa::{
    KeyExport, KeyInit, Keypair, MlDsa65, Signature, SignatureEncoding, Signer, SigningKey,
    Verifier, VerifyingKey,
};

/// Envelope version, distinct from the manifest's AVMM format versions.
pub const CLAIM_ENVELOPE_VERSION: u16 = 1;
/// The one algorithm this envelope accepts: ML-DSA-65 (FIPS 204).
pub const ALGORITHM_ML_DSA_65: u16 = 1;
/// Domain separation, inside the signed message but not in the frame.
pub const CLAIM_DOMAIN: &[u8] = b"avm-manifest/d24/claim/v1\0";

const MAGIC: [u8; 4] = *b"AVMC";
const HEADER_LEN: usize = 4 + 2 + 2 + 8 + 8 + 8;
const TRAILER_KEY_LEN: usize = 4;
const TRAILER_SIG_LEN: usize = 4;

/// A claim that a deployment must refuse, with the reason named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
    /// Structurally invalid bytes: bad magic, version, lengths or trailing data.
    Corrupt(String),
    /// An algorithm id this format does not accept (never a silent fallback).
    UnsupportedAlgorithm(u16),
    /// The signing key is not one the deployment trusts.
    UntrustedKey(String),
    /// The signature does not verify over the frame's own header and payload.
    Signature(String),
    /// The envelope is older than the profile allows.
    Stale {
        issued_unix: u64,
        now_unix: u64,
        max_age_secs: u64,
    },
    /// The envelope's policy epoch is older than the deployment requires.
    Epoch { required: u64, found: u64 },
    /// The issue time is in the future beyond the accepted skew.
    ClockSkew { issued_unix: u64, now_unix: u64 },
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClaimError::Corrupt(what) => write!(f, "corrupt claim envelope: {what}"),
            ClaimError::UnsupportedAlgorithm(id) => write!(
                f,
                "claim envelope names algorithm {id}, which this gate does not accept; \
                 only ML-DSA-65 (id {ALGORITHM_ML_DSA_65}) is admitted and elliptic-curve \
                 signatures are refused"
            ),
            ClaimError::UntrustedKey(what) => write!(f, "claim signature key is not trusted: {what}"),
            ClaimError::Signature(what) => write!(f, "claim signature check failed: {what}"),
            ClaimError::Stale {
                issued_unix,
                now_unix,
                max_age_secs,
            } => write!(
                f,
                "claim is stale: issued at {issued_unix}, now {now_unix}, \
                 the profile allows {max_age_secs}s"
            ),
            ClaimError::Epoch { required, found } => write!(
                f,
                "claim policy epoch {found} is older than the required {required}"
            ),
            ClaimError::ClockSkew {
                issued_unix,
                now_unix,
            } => write!(
                f,
                "claim is issued in the future: issued at {issued_unix}, now {now_unix}"
            ),
        }
    }
}

impl std::error::Error for ClaimError {}

/// What a deployment requires of an envelope besides its signature.
#[derive(Debug, Clone)]
pub struct ClaimRequirements<'a> {
    /// Verifying keys the deployment trusts, as encoded ML-DSA-65 keys. An
    /// empty set trusts nothing: an embedded key never vouches for itself.
    pub trusted_keys: &'a [Vec<u8>],
    /// Refuse an envelope whose signed policy epoch is older than this.
    pub required_epoch: Option<u64>,
    /// Refuse an envelope older than this many seconds (`now - issued`).
    pub max_age_secs: Option<u64>,
    /// The deployment's clock.
    pub now_unix: u64,
    /// Accepted future skew for the signed issue time.
    pub clock_skew_secs: u64,
}

impl<'a> ClaimRequirements<'a> {
    /// Trust `trusted_keys` at `now_unix`, with no epoch or age bound.
    pub fn at(trusted_keys: &'a [Vec<u8>], now_unix: u64) -> Self {
        ClaimRequirements {
            trusted_keys,
            required_epoch: None,
            max_age_secs: None,
            now_unix,
            clock_skew_secs: 0,
        }
    }
}

/// A parsed envelope borrowing the bytes it was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimEnvelope<'a> {
    pub version: u16,
    pub algorithm: u16,
    pub epoch: u64,
    pub issued_unix: u64,
    pub payload: &'a [u8],
    pub verifying_key: &'a [u8],
    pub signature: &'a [u8],
}

impl<'a> ClaimEnvelope<'a> {
    /// Parse and structurally validate a frame. No cryptography here: parsing
    /// is strict (exact lengths, no trailing bytes) so a verifier never has to
    /// guess which bytes were signed.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ClaimError> {
        if bytes.len() < HEADER_LEN + TRAILER_KEY_LEN + TRAILER_SIG_LEN {
            return Err(ClaimError::Corrupt(format!(
                "{} bytes is shorter than the smallest frame",
                bytes.len()
            )));
        }
        if bytes[..4] != MAGIC {
            return Err(ClaimError::Corrupt("wrong magic".to_string()));
        }
        let version = u16::from_be_bytes([bytes[4], bytes[5]]);
        if version != CLAIM_ENVELOPE_VERSION {
            return Err(ClaimError::Corrupt(format!(
                "envelope version {version} is not {CLAIM_ENVELOPE_VERSION}"
            )));
        }
        let algorithm = u16::from_be_bytes([bytes[6], bytes[7]]);
        let epoch = be_u64(&bytes[8..16]);
        let issued_unix = be_u64(&bytes[16..24]);
        let payload_len = be_u64(&bytes[24..32]);
        let payload_len = usize::try_from(payload_len)
            .map_err(|_| ClaimError::Corrupt("payload length does not fit this host".into()))?;

        let payload_end = HEADER_LEN
            .checked_add(payload_len)
            .ok_or_else(|| ClaimError::Corrupt("payload length overflows".to_string()))?;
        let key_len_end = payload_end + TRAILER_KEY_LEN;
        if key_len_end > bytes.len() {
            return Err(ClaimError::Corrupt("payload runs past the frame".to_string()));
        }
        let key_len = u32::from_be_bytes(
            bytes[payload_end..key_len_end]
                .try_into()
                .expect("four bytes"),
        ) as usize;
        let key_end = key_len_end + key_len;
        if key_end + TRAILER_SIG_LEN > bytes.len() {
            return Err(ClaimError::Corrupt(
                "verifying key runs past the frame".to_string(),
            ));
        }
        let sig_len = u32::from_be_bytes(
            bytes[key_end..key_end + TRAILER_SIG_LEN]
                .try_into()
                .expect("four bytes"),
        ) as usize;
        let sig_start = key_end + TRAILER_SIG_LEN;
        let sig_end = sig_start + sig_len;
        if sig_end != bytes.len() {
            return Err(ClaimError::Corrupt(format!(
                "frame has {} trailing byte(s) after the signature",
                bytes.len() as i64 - sig_end as i64
            )));
        }
        Ok(ClaimEnvelope {
            version,
            algorithm,
            epoch,
            issued_unix,
            payload: &bytes[HEADER_LEN..payload_end],
            verifying_key: &bytes[key_len_end..key_end],
            signature: &bytes[sig_start..sig_end],
        })
    }

    /// The exact message the signature covers: the domain separator, the
    /// header fields this frame parsed, and the payload bytes verbatim.
    pub fn signed_message(&self) -> Vec<u8> {
        let mut message = Vec::with_capacity(CLAIM_DOMAIN.len() + 8 + 8 + 8 + self.payload.len());
        message.extend_from_slice(CLAIM_DOMAIN);
        message.extend_from_slice(&self.epoch.to_be_bytes());
        message.extend_from_slice(&self.issued_unix.to_be_bytes());
        message.extend_from_slice(&(self.payload.len() as u64).to_be_bytes());
        message.extend_from_slice(self.payload);
        message
    }
}

fn be_u64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(bytes.try_into().expect("eight bytes"))
}

/// The encoded verifying key of a signing key, in the form
/// [`ClaimRequirements::trusted_keys`] holds.
pub fn verifying_key_bytes(signing: &SigningKey<MlDsa65>) -> Vec<u8> {
    signing.verifying_key().to_bytes().as_slice().to_vec()
}

/// Build a signing key from its 32-byte FIPS 204 seed. Deterministic, so a
/// test (or a deployment that stores its seed) reproduces the same key.
pub fn signing_key_from_seed(seed: &[u8]) -> Result<SigningKey<MlDsa65>, ClaimError> {
    SigningKey::<MlDsa65>::new_from_slice(seed)
        .map_err(|e| ClaimError::Corrupt(format!("signing seed: {e}")))
}

/// Sign `payload` into an envelope frame. `epoch` and `issued_unix` are inside
/// the signed message, so a verifier's freshness decision is the signer's.
pub fn sign_claim(
    payload: &[u8],
    epoch: u64,
    issued_unix: u64,
    signing: &SigningKey<MlDsa65>,
) -> Vec<u8> {
    let signing_frame = ClaimEnvelope {
        version: CLAIM_ENVELOPE_VERSION,
        algorithm: ALGORITHM_ML_DSA_65,
        epoch,
        issued_unix,
        payload,
        verifying_key: &[],
        signature: &[],
    };
    let signature = signing.sign(&signing_frame.signed_message());
    let verifying_key = verifying_key_bytes(signing);

    let mut frame = Vec::with_capacity(
        HEADER_LEN + payload.len() + TRAILER_KEY_LEN + verifying_key.len() + TRAILER_SIG_LEN
            + signature.to_bytes().as_slice().len(),
    );
    frame.extend_from_slice(&MAGIC);
    frame.extend_from_slice(&CLAIM_ENVELOPE_VERSION.to_be_bytes());
    frame.extend_from_slice(&ALGORITHM_ML_DSA_65.to_be_bytes());
    frame.extend_from_slice(&epoch.to_be_bytes());
    frame.extend_from_slice(&issued_unix.to_be_bytes());
    frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    frame.extend_from_slice(payload);
    frame.extend_from_slice(&(verifying_key.len() as u32).to_be_bytes());
    frame.extend_from_slice(&verifying_key);
    let signature = signature.to_bytes();
    frame.extend_from_slice(&(signature.as_slice().len() as u32).to_be_bytes());
    frame.extend_from_slice(signature.as_slice());
    frame
}

/// Verify an envelope and return its payload.
///
/// Order is deliberate: the algorithm is refused before any parsing of a key
/// or signature is attempted, the key must be in `requirements.trusted_keys`
/// before its signature is computed over, and freshness is read only from the
/// message the signature already covered.
pub fn verify_claim<'a>(
    bytes: &'a [u8],
    requirements: &ClaimRequirements<'_>,
) -> Result<ClaimEnvelope<'a>, ClaimError> {
    let envelope = ClaimEnvelope::parse(bytes)?;
    if envelope.algorithm != ALGORITHM_ML_DSA_65 {
        return Err(ClaimError::UnsupportedAlgorithm(envelope.algorithm));
    }
    if !requirements
        .trusted_keys
        .iter()
        .any(|key| key.as_slice() == envelope.verifying_key)
    {
        return Err(ClaimError::UntrustedKey(format!(
            "{} byte key is not one of the {} trusted key(s)",
            envelope.verifying_key.len(),
            requirements.trusted_keys.len()
        )));
    }
    let verifying_key = VerifyingKey::<MlDsa65>::new_from_slice(envelope.verifying_key)
        .map_err(|e| ClaimError::Corrupt(format!("verifying key: {e}")))?;
    let signature = Signature::<MlDsa65>::try_from(envelope.signature)
        .map_err(|e| ClaimError::Corrupt(format!("signature encoding: {e}")))?;
    verifying_key
        .verify(&envelope.signed_message(), &signature)
        .map_err(|e| ClaimError::Signature(e.to_string()))?;

    if let Some(required) = requirements.required_epoch {
        if envelope.epoch < required {
            return Err(ClaimError::Epoch {
                required,
                found: envelope.epoch,
            });
        }
    }
    if envelope.issued_unix > requirements.now_unix.saturating_add(requirements.clock_skew_secs) {
        return Err(ClaimError::ClockSkew {
            issued_unix: envelope.issued_unix,
            now_unix: requirements.now_unix,
        });
    }
    if let Some(max_age_secs) = requirements.max_age_secs {
        let age = requirements.now_unix.saturating_sub(envelope.issued_unix);
        if age > max_age_secs {
            return Err(ClaimError::Stale {
                issued_unix: envelope.issued_unix,
                now_unix: requirements.now_unix,
                max_age_secs,
            });
        }
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests;
