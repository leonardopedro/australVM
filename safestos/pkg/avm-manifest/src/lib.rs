//! `avm-manifest` — the shared avm-pkg manifest formats.
//!
//! A root manifest is the identity of one cell in the content-addressed
//! store. It is parsed here, once, so the store (`avm-cas`), the CLI and the
//! evaluator cannot disagree about what a manifest says or how it is signed.
//!
//! Three formats are read:
//!
//! * **v1** — the original manifest: name, version, totals, chunk list and
//!   an optional derivation hash.
//! * **v2** — adds the optional input-closure digest (PLAN_avm_pkg.md §4.2),
//!   which a warm evaluation uses to adopt a build under its name.
//! * **v3** — adds the chunker profile of the content-defined chunker that
//!   produced the chunk list. [`CHUNKER_PROFILE_FASTCDC_2020`] is
//!   `fastcdc-v2020-8-32-128`, the profile of
//!   `graft/crates/cdc-volume/src/chunker.rs`.
//!
//! A manifest remembers the format it was read as and re-encodes in that
//! same format, so its identity digest never changes just because a newer
//! reader opened it. Identity is the BLAKE3 of the *unsigned* encoding in
//! that format: signing never moves a cell's address.

use std::fmt;

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

pub mod claim;

/// A 32-byte BLAKE3 digest.
pub type Digest = [u8; 32];

/// The chunker profile v3 records by default: `fastcdc-v2020-8-32-128`.
pub const CHUNKER_PROFILE_FASTCDC_2020: u32 = 2;

const MANIFEST_MAGIC: [u8; 4] = *b"AVMM";
const FORMAT_V1: u16 = 1;
const FORMAT_V2: u16 = 2;
const FORMAT_V3: u16 = 3;
/// The format new manifests are written as.
const CURRENT_FORMAT: u16 = FORMAT_V2;

/// A manifest that cannot be parsed, or a signature that does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// Structurally invalid or unsupported manifest bytes.
    Corrupt(String),
    /// A signature is missing or does not verify.
    Signature(String),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::Corrupt(what) => write!(f, "corrupt manifest: {what}"),
            ManifestError::Signature(what) => write!(f, "signature check failed: {what}"),
        }
    }
}

impl std::error::Error for ManifestError {}

type Result<T> = std::result::Result<T, ManifestError>;

/// A root manifest: the identity of one cell in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub total_size: u64,
    /// Reassembly order.
    pub chunks: Vec<Digest>,
    /// Derivation input hash, when the cell came from `avm-eval`.
    pub drv_hash: Option<Digest>,
    /// Input-closure digest of the derivation subtree that produced this
    /// cell (format 2+). Together with `drv_hash` this lets a warm evaluation
    /// adopt this build under its name without recomputing the subtree's id
    /// chain — the name-keyed lookup is guarded by an exact closure match.
    /// Format-1 manifests have no such record and therefore never serve as
    /// L0 hits.
    pub closure: Option<Digest>,
    /// Chunker profile that produced `chunks` (format 3 only). `Some` in a
    /// v3 manifest; always `None` in v1/v2.
    pub chunker_profile: Option<u32>,
    pub pubkey: Option<[u8; 32]>,
    pub signature: Option<[u8; 64]>,
    /// Encoding format this manifest was read as (or should be written as).
    format: u16,
}

impl Manifest {
    /// A format-2 manifest (the current default).
    pub fn new(name: &str, version: &str) -> Self {
        Manifest {
            name: name.to_string(),
            version: version.to_string(),
            total_size: 0,
            chunks: Vec::new(),
            drv_hash: None,
            closure: None,
            chunker_profile: None,
            pubkey: None,
            signature: None,
            format: CURRENT_FORMAT,
        }
    }

    /// A format-3 manifest that names the chunker profile it was built with.
    pub fn new_v3(name: &str, version: &str, chunker_profile: u32) -> Self {
        let mut m = Manifest::new(name, version);
        m.format = FORMAT_V3;
        m.chunker_profile = Some(chunker_profile);
        m
    }

    /// The format this manifest was read as (or will be written as).
    pub fn format(&self) -> u16 {
        self.format
    }

    /// True for a manifest read from a format-1 file (no closure record).
    pub fn is_legacy_format(&self) -> bool {
        self.format == FORMAT_V1
    }

    /// Canonical *unsigned* encoding — the signed and hashed message.
    fn encode_unsigned(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&MANIFEST_MAGIC);
        b.extend_from_slice(&self.format.to_le_bytes());
        for s in [&self.name, &self.version] {
            b.extend_from_slice(&(s.len() as u32).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        }
        b.extend_from_slice(&self.total_size.to_le_bytes());
        match &self.drv_hash {
            None => b.push(0),
            Some(h) => {
                b.push(1);
                b.extend_from_slice(h);
            }
        }
        if self.format >= FORMAT_V2 {
            match &self.closure {
                None => b.push(0),
                Some(h) => {
                    b.push(1);
                    b.extend_from_slice(h);
                }
            }
        }
        if self.format >= FORMAT_V3 {
            match self.chunker_profile {
                None => b.push(0),
                Some(profile) => {
                    b.push(1);
                    b.extend_from_slice(&profile.to_le_bytes());
                }
            }
        }
        b.extend_from_slice(&(self.chunks.len() as u32).to_le_bytes());
        for c in &self.chunks {
            b.extend_from_slice(c);
        }
        b
    }

    /// On-disk encoding: unsigned body plus key + signature (if any).
    fn encode_signed(&self) -> Vec<u8> {
        let mut b = self.encode_unsigned();
        match &self.pubkey {
            None => b.push(0),
            Some(k) => {
                b.push(1);
                b.extend_from_slice(k);
            }
        }
        match &self.signature {
            None => b.push(0),
            Some(s) => {
                b.push(1);
                b.extend_from_slice(s);
            }
        }
        b
    }

    /// Content address of the manifest: BLAKE3 of the unsigned encoding,
    /// so signing never changes a cell's identity.
    pub fn identity_digest(&self) -> Digest {
        *blake3::hash(&self.encode_unsigned()).as_bytes()
    }

    /// Canonical on-the-wire bytes for remote sync: exactly what
    /// `manifests/<id>.mfx` holds, so a pulled manifest re-verifies to the
    /// same identity as a locally created one.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.encode_signed()
    }

    /// Inverse of [`Self::to_bytes`]. Identity is content-derived, so the
    /// caller compares `identity_digest()` against the id it actually asked
    /// for — this only guarantees structural validity.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::decode(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader { b: bytes, i: 0 };
        if r.take(4)? != MANIFEST_MAGIC {
            return Err(ManifestError::Corrupt("manifest magic mismatch".into()));
        }
        let format = r.u16()?;
        if !(FORMAT_V1..=FORMAT_V3).contains(&format) {
            return Err(ManifestError::Corrupt(format!(
                "manifest format {format} unsupported"
            )));
        }
        let name = r.string()?;
        let version = r.string()?;
        let total_size = r.u64()?;
        let drv_hash = match r.u8()? {
            0 => None,
            1 => Some(r.array32()?),
            _ => {
                return Err(ManifestError::Corrupt(
                    "drv_hash presence byte invalid".into(),
                ))
            }
        };
        let closure = if format >= FORMAT_V2 {
            match r.u8()? {
                0 => None,
                1 => Some(r.array32()?),
                _ => {
                    return Err(ManifestError::Corrupt(
                        "closure presence byte invalid".into(),
                    ))
                }
            }
        } else {
            None
        };
        let chunker_profile = if format >= FORMAT_V3 {
            match r.u8()? {
                0 => {
                    return Err(ManifestError::Corrupt(
                        "format-3 manifest carries no chunker profile".into(),
                    ))
                }
                1 => {
                    let profile = r.u32()?;
                    if profile == 0 {
                        return Err(ManifestError::Corrupt("chunker profile 0".into()));
                    }
                    Some(profile)
                }
                _ => {
                    return Err(ManifestError::Corrupt(
                        "chunker profile presence byte invalid".into(),
                    ))
                }
            }
        } else {
            None
        };
        let n = r.u32()? as usize;
        if n > 1 << 24 {
            return Err(ManifestError::Corrupt(
                "manifest chunk count implausible".into(),
            ));
        }
        let mut chunks = Vec::with_capacity(n);
        for _ in 0..n {
            chunks.push(r.array32()?);
        }
        let pubkey = match r.u8()? {
            0 => None,
            1 => Some(r.array32()?),
            _ => {
                return Err(ManifestError::Corrupt(
                    "pubkey presence byte invalid".into(),
                ))
            }
        };
        let signature = match r.u8()? {
            0 => None,
            1 => Some(r.array64()?),
            _ => {
                return Err(ManifestError::Corrupt(
                    "signature presence byte invalid".into(),
                ))
            }
        };
        if r.i != bytes.len() {
            return Err(ManifestError::Corrupt(
                "trailing bytes after manifest".into(),
            ));
        }
        Ok(Manifest {
            name,
            version,
            total_size,
            chunks,
            drv_hash,
            closure,
            chunker_profile,
            pubkey,
            signature,
            format,
        })
    }

    /// JSON view for the CLI (`stat`). Hex-encoded digests.
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "name": self.name,
            "version": self.version,
            "total_size": self.total_size,
            "chunks": self.chunks.len(),
            "drv_hash": self.drv_hash.map(|h| hex(&h)),
            "closure": self.closure.map(|h| hex(&h)),
            "format": self.format,
            "chunker_profile": self.chunker_profile,
            "identity": hex(&self.identity_digest()),
            "signed": self.signature.is_some(),
            "pubkey": self.pubkey.map(|k| hex(&k)),
        })
        .to_string()
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((b & 0xF) as u32, 16).unwrap());
    }
    s
}

/// Cursor over a byte slice for canonical decoding. Bounds-checked; any
/// truncation is `Corrupt`, never a panic.
struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.i + n > self.b.len() {
            return Err(ManifestError::Corrupt("manifest truncated".into()));
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn array32(&mut self) -> Result<[u8; 32]> {
        Ok(self.take(32)?.try_into().unwrap())
    }
    fn array64(&mut self) -> Result<[u8; 64]> {
        Ok(self.take(64)?.try_into().unwrap())
    }
    fn string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        if n > 1 << 20 {
            return Err(ManifestError::Corrupt("string length implausible".into()));
        }
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| ManifestError::Corrupt("manifest string not utf-8".into()))
    }
}

/// Build a signing key from a raw 32-byte seed.
pub fn signing_key_from_seed(seed: &[u8; 32]) -> SigningKey {
    SigningKey::from_bytes(seed)
}

/// The public key a builder publishes for `--key` / `--allow-signer`.
pub fn verifying_key_bytes(key: &SigningKey) -> [u8; 32] {
    key.verifying_key().to_bytes()
}

/// Sign `manifest` in place: records the verifying key and signature over
/// the canonical unsigned encoding (the manifest's identity digest).
pub fn sign_manifest(manifest: &mut Manifest, key: &SigningKey) {
    let digest = manifest.identity_digest();
    let sig: Signature = key.sign(&digest);
    manifest.pubkey = Some(key.verifying_key().to_bytes());
    manifest.signature = Some(sig.to_bytes());
}

/// Verify a manifest's embedded signature. Unsigned manifests, manifests
/// whose key field is missing, and mismatched signatures all fail with a
/// `Signature` error — fail-closed, no "unsigned is fine" path.
pub fn verify_manifest(manifest: &Manifest) -> Result<()> {
    let Some(pk_bytes) = manifest.pubkey else {
        return Err(ManifestError::Signature(
            "manifest carries no public key".into(),
        ));
    };
    let Some(sig_bytes) = manifest.signature else {
        return Err(ManifestError::Signature("manifest is unsigned".into()));
    };
    let vk = VerifyingKey::from_bytes(&pk_bytes)
        .map_err(|e| ManifestError::Signature(format!("invalid public key: {e}")))?;
    let sig = Signature::from_bytes(&sig_bytes);
    let digest = manifest.identity_digest();
    vk.verify(&digest, &sig)
        .map_err(|e| ManifestError::Signature(format!("signature mismatch: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(n: u8) -> [u8; 32] {
        let mut s = [0u8; 32];
        s[0] = n;
        s[31] = 0xA5;
        s
    }

    #[test]
    fn v2_round_trips_and_identity_is_signature_independent() {
        let mut m = Manifest::new("demo", "0.1.0");
        m.total_size = 1234;
        m.chunks = vec![[1u8; 32], [2u8; 32]];
        m.drv_hash = Some([3u8; 32]);
        m.closure = Some([4u8; 32]);
        let before = m.identity_digest();
        sign_manifest(&mut m, &signing_key_from_seed(&seed(1)));
        assert_eq!(m.identity_digest(), before);

        let back = Manifest::from_bytes(&m.to_bytes()).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.format(), 2);
        assert_eq!(back.chunker_profile, None);
        verify_manifest(&back).unwrap();
    }

    #[test]
    fn v3_records_the_chunker_profile() {
        let mut m = Manifest::new_v3("demo", "0.1.0", CHUNKER_PROFILE_FASTCDC_2020);
        m.chunks = vec![[9u8; 32]];
        let bytes = m.to_bytes();
        let back = Manifest::from_bytes(&bytes).unwrap();
        assert_eq!(back.format(), 3);
        assert_eq!(back.chunker_profile, Some(2));
        assert_eq!(back.identity_digest(), m.identity_digest());

        // v2 says the same thing without the profile, and is a different
        // address: the profile is part of what v3 commits to.
        let mut v2 = Manifest::new("demo", "0.1.0");
        v2.chunks = vec![[9u8; 32]];
        assert_ne!(m.identity_digest(), v2.identity_digest());
        assert_eq!(&bytes[4..6], &[3, 0], "format field is little-endian 3");
    }

    #[test]
    fn v3_without_a_profile_is_refused_on_read() {
        let mut m = Manifest::new_v3("demo", "0.1.0", 2);
        m.chunker_profile = None;
        assert!(matches!(
            Manifest::from_bytes(&m.to_bytes()),
            Err(ManifestError::Corrupt(_))
        ));
    }

    #[test]
    fn an_unsupported_format_is_refused() {
        let mut bytes = Manifest::new("demo", "1").to_bytes();
        bytes[4..6].copy_from_slice(&9u16.to_le_bytes());
        assert!(matches!(
            Manifest::from_bytes(&bytes),
            Err(ManifestError::Corrupt(_))
        ));
    }

    #[test]
    fn truncated_and_trailing_bytes_are_refused() {
        let bytes = Manifest::new("demo", "1").to_bytes();
        assert!(Manifest::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        let mut long = bytes;
        long.push(0);
        assert!(matches!(
            Manifest::from_bytes(&long),
            Err(ManifestError::Corrupt(_))
        ));
    }

    #[test]
    fn tampering_and_wrong_keys_fail_closed() {
        let key = signing_key_from_seed(&seed(2));
        let mut m = Manifest::new("demo", "0.1.0");
        sign_manifest(&mut m, &key);
        verify_manifest(&m).unwrap();

        let mut tampered = m.clone();
        tampered.total_size += 1;
        assert!(matches!(
            verify_manifest(&tampered),
            Err(ManifestError::Signature(_))
        ));

        let mut unsigned = Manifest::new("demo", "0.1.0");
        assert!(matches!(
            verify_manifest(&unsigned),
            Err(ManifestError::Signature(_))
        ));

        unsigned.pubkey = Some(key.verifying_key().to_bytes());
        unsigned.signature = Some([0u8; 64]);
        assert!(matches!(
            verify_manifest(&unsigned),
            Err(ManifestError::Signature(_))
        ));
    }
}
