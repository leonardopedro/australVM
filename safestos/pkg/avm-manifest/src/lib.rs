//! `avm-manifest` — the shared avm-pkg manifest formats.
//!
//! A root manifest is the identity of one cell in the content-addressed
//! store. It is parsed here, once, so the store (`avm-cas`), the CLI and the
//! evaluator cannot disagree about what a manifest says or how it is signed.
//!
//! Four formats are read:
//!
//! * **v1** — the original manifest: name, version, totals, chunk list and
//!   an optional derivation hash.
//! * **v2** — adds the optional input-closure digest (PLAN_avm_pkg.md §4.2),
//!   which a warm evaluation uses to adopt a build under its name.
//! * **v3** — adds the chunker profile of the content-defined chunker that
//!   produced the chunk list. [`CHUNKER_PROFILE_FASTCDC_2020`] is
//!   `fastcdc-v2020-8-32-128`, the profile of
//!   `graft/crates/cdc-volume/src/chunker.rs`.
//! * **v4** — the current format: the same body as v3, but the signature is
//!   ML-DSA-65 (FIPS 204) over the identity digest rather than the retired
//!   Ed25519 one. Keys and signatures are length-framed because an ML-DSA-65
//!   verifying key is 1952 bytes and a signature 3309.
//!
//! A manifest remembers the format it was read as and re-encodes in that
//! same format, so its identity digest never changes just because a newer
//! reader opened it. Identity is the BLAKE3 of the *unsigned* encoding in
//! that format: signing never moves a cell's address.
//!
//! v1–v3 are legacy encodings: they still *parse* so an old store can be read,
//! but they carry Ed25519 signatures this build no longer has a verifier for,
//! so [`verify_manifest`] refuses them and names the migration. Re-signing one
//! is an explicit [`Manifest::migrate_to_current_format`], which does move the
//! identity because the format field is part of the unsigned encoding.

use std::fmt;

use ml_dsa::{
    KeyExport, KeyInit, Keypair, MlDsa65, Signature, SignatureEncoding, Signer, SigningKey,
    Verifier, VerifyingKey,
};

pub mod cell_builder;
pub mod claim;
pub mod evidence;
pub mod grants;

/// A 32-byte BLAKE3 digest.
pub type Digest = [u8; 32];

/// The chunker profile v3 records by default: `fastcdc-v2020-8-32-128`.
pub const CHUNKER_PROFILE_FASTCDC_2020: u32 = 2;

const MANIFEST_MAGIC: [u8; 4] = *b"AVMM";
const FORMAT_V1: u16 = 1;
const FORMAT_V2: u16 = 2;
const FORMAT_V3: u16 = 3;
const FORMAT_V4: u16 = 4;
/// Format 5 adds the prefix description (`prefix_profile`, `prefix_mode`) a
/// package needs to be projected into an isolated store (§11.3, §3.2 of
/// `../suzuri/PLAN_termux_avm_pkg.md`). It is an additive tail, so a v4
/// manifest still decodes and still verifies under its own format's rules.
const FORMAT_V5: u16 = 5;
/// The format new manifests are written as: ML-DSA-65 signatures plus the
/// prefix description.
const CURRENT_FORMAT: u16 = FORMAT_V5;
/// Encoded ML-DSA-65 verifying key and signature lengths (FIPS 204).
pub const ML_DSA_65_VERIFYING_KEY_LEN: usize = 1952;
pub const ML_DSA_65_SIGNATURE_LEN: usize = 3309;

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
    /// The target profile the package was built for (format 5), e.g.
    /// `android-aarch64`. It names a profile, never a path: the same package
    /// installed under two prefixes is the same identity.
    pub prefix_profile: Option<String>,
    /// `relocatable` or `pinned` (format 5). A pinned package's bytes name the
    /// store root they were built for, so projection refuses a different one.
    pub prefix_mode: Option<String>,
    /// ML-DSA-65 verifying key in v4; a legacy 32-byte Ed25519 key in v1–v3.
    pub pubkey: Option<Vec<u8>>,
    /// ML-DSA-65 signature in v4; a legacy 64-byte Ed25519 signature in v1–v3.
    pub signature: Option<Vec<u8>>,
    /// Encoding format this manifest was read as (or should be written as).
    format: u16,
}

impl Manifest {
    /// A current-format (v4, ML-DSA-65) manifest.
    pub fn new(name: &str, version: &str) -> Self {
        Manifest {
            name: name.to_string(),
            version: version.to_string(),
            total_size: 0,
            chunks: Vec::new(),
            drv_hash: None,
            closure: None,
            chunker_profile: None,
            prefix_profile: None,
            prefix_mode: None,
            pubkey: None,
            signature: None,
            format: CURRENT_FORMAT,
        }
    }

    /// Name the target profile and prefix mode (format 5 and later). Both are
    /// descriptive: they are part of the signed bytes, so changing either is a
    /// new identity, but neither carries a path.
    pub fn with_prefix(mut self, profile: &str, mode: &str) -> Self {
        if self.format >= FORMAT_V5 {
            self.prefix_profile = Some(profile.to_string());
            self.prefix_mode = Some(mode.to_string());
        }
        self
    }

    /// A legacy format-3 manifest (Ed25519-era encoding) that names the
    /// chunker profile it was built with. Kept so the legacy encoding stays
    /// readable and testable; new manifests use [`Self::new`] (v4).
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

    /// True for an encoding that predates ML-DSA-65 signatures. Such a
    /// manifest can be read and migrated, but not verified.
    pub fn is_legacy_signing(&self) -> bool {
        self.format < FORMAT_V4
    }

    /// Re-encode a legacy manifest as the current format so it can be signed
    /// with ML-DSA-65. The old signature cannot carry over, so it is cleared;
    /// the identity digest changes because the format field is part of the
    /// unsigned encoding. Callers must persist the migrated bytes.
    pub fn migrate_to_current_format(self) -> Self {
        Manifest {
            format: CURRENT_FORMAT,
            pubkey: None,
            signature: None,
            ..self
        }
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
        if self.format >= FORMAT_V5 {
            for field in [&self.prefix_profile, &self.prefix_mode] {
                match field {
                    None => b.push(0),
                    Some(text) => {
                        b.push(1);
                        b.extend_from_slice(&(text.len() as u32).to_le_bytes());
                        b.extend_from_slice(text.as_bytes());
                    }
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
        self.encode_keyed(&mut b, &self.pubkey);
        self.encode_keyed(&mut b, &self.signature);
        b
    }

    /// Frame one optional key/signature. v4 length-frames it (ML-DSA-65 values
    /// are thousands of bytes); legacy formats keep their fixed 32/64-byte
    /// width so old bytes still decode.
    fn encode_keyed(&self, b: &mut Vec<u8>, value: &Option<Vec<u8>>) {
        match value {
            None => b.push(0),
            Some(v) => {
                b.push(1);
                if self.format >= FORMAT_V4 {
                    b.extend_from_slice(&(v.len() as u32).to_le_bytes());
                }
                b.extend_from_slice(v);
            }
        }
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
        if !(FORMAT_V1..=FORMAT_V5).contains(&format) {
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
                // v3 was defined as "the format that records a profile", so a
                // missing one is corrupt there. v4 keeps the optional field
                // (the profile is recorded when the chunker has one).
                0 if format == FORMAT_V3 => {
                    return Err(ManifestError::Corrupt(
                        "format-3 manifest carries no chunker profile".into(),
                    ))
                }
                0 => None,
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
        let (prefix_profile, prefix_mode) = if format >= FORMAT_V5 {
            (r.optional_string()?, r.optional_string()?)
        } else {
            (None, None)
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
            1 => Some(if format >= FORMAT_V4 {
                r.sized(ML_DSA_65_VERIFYING_KEY_LEN, "verifying key")?
            } else {
                r.array32()?.to_vec()
            }),
            _ => {
                return Err(ManifestError::Corrupt(
                    "pubkey presence byte invalid".into(),
                ))
            }
        };
        let signature = match r.u8()? {
            0 => None,
            1 => Some(if format >= FORMAT_V4 {
                r.sized(ML_DSA_65_SIGNATURE_LEN, "signature")?
            } else {
                r.array64()?.to_vec()
            }),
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
            prefix_profile,
            prefix_mode,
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
            "prefix_profile": self.prefix_profile,
            "prefix_mode": self.prefix_mode,
            "identity": hex(&self.identity_digest()),
            "signed": self.signature.is_some(),
            "pubkey": self.pubkey.as_ref().map(|k| hex(k)),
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
    /// A length-framed value that must be exactly `expected_len` bytes: a
    /// v4 key or signature of any other width is corrupt, not merely long.
    fn sized(&mut self, expected_len: usize, what: &str) -> Result<Vec<u8>> {
        let len = self.u32()? as usize;
        if len != expected_len {
            return Err(ManifestError::Corrupt(format!(
                "{what} is {len} bytes, an ML-DSA-65 {what} is {expected_len}"
            )));
        }
        Ok(self.take(len)?.to_vec())
    }
    /// A presence byte and, when set, a length-framed UTF-8 string.
    fn optional_string(&mut self) -> Result<Option<String>> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.string()?)),
            _ => Err(ManifestError::Corrupt(
                "optional string presence byte invalid".into(),
            )),
        }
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

/// Build an ML-DSA-65 signing key from its raw 32-byte FIPS 204 seed. The
/// seed's width is checked by the type, so this cannot fail on a valid caller.
pub fn signing_key_from_seed(seed: &[u8; 32]) -> SigningKey<MlDsa65> {
    SigningKey::<MlDsa65>::new_from_slice(seed).expect("ML-DSA-65 seeds are 32 bytes")
}

/// The encoded verifying key a builder publishes for `--key` /
/// `--allow-signer` (1952 bytes).
pub fn verifying_key_bytes(key: &SigningKey<MlDsa65>) -> Vec<u8> {
    key.verifying_key().to_bytes().as_slice().to_vec()
}

/// Sign arbitrary `message` bytes with an ML-DSA-65 key from its raw 32-byte
/// seed and return the 3309-byte signature. The raw primitive behind artifact
/// formats that carry an ML-DSA-65 trailer (`.avm` cells) rather than the
/// framed claim envelope.
pub fn sign_raw_ml_dsa65(seed: &[u8; 32], message: &[u8]) -> Vec<u8> {
    let key = signing_key_from_seed(seed);
    key.sign(message).to_bytes().as_slice().to_vec()
}

/// Verify a raw ML-DSA-65 signature over `message` against an encoded
/// verifying key. Fail-closed: a wrong length or a bad signature is an error.
pub fn verify_raw_ml_dsa65(
    verifying_key: &[u8],
    message: &[u8],
    signature: &[u8],
) -> std::result::Result<(), ManifestError> {
    let vk = VerifyingKey::<MlDsa65>::new_from_slice(verifying_key)
        .map_err(|e| ManifestError::Signature(format!("invalid public key: {e}")))?;
    let sig = Signature::<MlDsa65>::try_from(signature)
        .map_err(|e| ManifestError::Signature(format!("invalid signature encoding: {e}")))?;
    vk.verify(message, &sig)
        .map_err(|e| ManifestError::Signature(format!("signature mismatch: {e}")))
}

/// Sign `manifest` in place: records the verifying key and an ML-DSA-65
/// signature over the canonical unsigned encoding (the manifest's identity
/// digest). A legacy format is refused rather than silently emitted with a
/// new address; migrate it first with [`Manifest::migrate_to_current_format`].
pub fn sign_manifest(manifest: &mut Manifest, key: &SigningKey<MlDsa65>) -> Result<()> {
    if manifest.format < FORMAT_V4 {
        return Err(ManifestError::Signature(format!(
            "manifest format {} predates ML-DSA-65 signatures; migrate it to format {FORMAT_V4} \
             explicitly (the identity moves with the format field)",
            manifest.format
        )));
    }
    let digest = manifest.identity_digest();
    let signature = key.sign(&digest);
    manifest.pubkey = Some(verifying_key_bytes(key));
    manifest.signature = Some(signature.to_bytes().as_slice().to_vec());
    Ok(())
}

/// Verify a manifest's embedded signature. Unsigned manifests, manifests
/// whose key field is missing, mismatched signatures and every legacy
/// encoding fail with a `Signature` error — fail-closed, no "unsigned is
/// fine" path and no Ed25519 fallback.
pub fn verify_manifest(manifest: &Manifest) -> Result<()> {
    if manifest.format < FORMAT_V4 {
        return Err(ManifestError::Signature(format!(
            "manifest format {} carries a legacy Ed25519 signature; this build verifies ML-DSA-65 \
             only, so migrate the cell to format {FORMAT_V4}",
            manifest.format
        )));
    }
    let Some(pk_bytes) = manifest.pubkey.as_deref() else {
        return Err(ManifestError::Signature(
            "manifest carries no public key".into(),
        ));
    };
    let Some(sig_bytes) = manifest.signature.as_deref() else {
        return Err(ManifestError::Signature("manifest is unsigned".into()));
    };
    let vk = VerifyingKey::<MlDsa65>::new_from_slice(pk_bytes)
        .map_err(|e| ManifestError::Signature(format!("invalid public key: {e}")))?;
    let sig = Signature::<MlDsa65>::try_from(sig_bytes)
        .map_err(|e| ManifestError::Signature(format!("invalid signature encoding: {e}")))?;
    vk.verify(&manifest.identity_digest(), &sig)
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
    fn a_raw_ml_dsa65_signature_verifies_and_a_changed_message_fails() {
        let seed_bytes = seed(9);
        let message = b"AVMC\x03\x00payload bytes";
        let signature = sign_raw_ml_dsa65(&seed_bytes, message);
        let key = verifying_key_bytes(&signing_key_from_seed(&seed_bytes));
        assert_eq!(signature.len(), ML_DSA_65_SIGNATURE_LEN);
        verify_raw_ml_dsa65(&key, message, &signature).unwrap();
        assert!(verify_raw_ml_dsa65(&key, b"AVMC\x03\x00other bytes", &signature).is_err());
        let other = verifying_key_bytes(&signing_key_from_seed(&seed(10)));
        assert!(verify_raw_ml_dsa65(&other, message, &signature).is_err());
    }

    #[test]
    fn the_current_format_round_trips_and_identity_is_signature_independent() {
        let mut m = Manifest::new("demo", "0.1.0");
        m.total_size = 1234;
        m.chunks = vec![[1u8; 32], [2u8; 32]];
        m.drv_hash = Some([3u8; 32]);
        m.closure = Some([4u8; 32]);
        let before = m.identity_digest();
        sign_manifest(&mut m, &signing_key_from_seed(&seed(1))).unwrap();
        assert_eq!(m.identity_digest(), before);
        assert_eq!(m.format(), CURRENT_FORMAT);
        assert_eq!(
            m.pubkey.as_ref().unwrap().len(),
            ML_DSA_65_VERIFYING_KEY_LEN
        );
        assert_eq!(m.signature.as_ref().unwrap().len(), ML_DSA_65_SIGNATURE_LEN);

        let back = Manifest::from_bytes(&m.to_bytes()).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.format(), CURRENT_FORMAT);
        assert_eq!(back.chunker_profile, None);
        verify_manifest(&back).unwrap();
    }

    #[test]
    fn format_5_carries_the_prefix_description_and_keeps_it_signed() {
        let mut m = Manifest::new("git", "2.47.1").with_prefix("android-aarch64", "relocatable");
        m.chunks = vec![[7u8; 32]];
        assert_eq!(m.format(), FORMAT_V5);
        assert_eq!(m.prefix_profile.as_deref(), Some("android-aarch64"));
        assert_eq!(m.prefix_mode.as_deref(), Some("relocatable"));
        sign_manifest(&mut m, &signing_key_from_seed(&seed(2))).unwrap();

        let back = Manifest::from_bytes(&m.to_bytes()).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.prefix_profile.as_deref(), Some("android-aarch64"));
        verify_manifest(&back).unwrap();

        // The prefix description is part of the signed bytes, so relabelling
        // a package is a new identity rather than an edited label.
        let mut repinned = back.clone();
        repinned.prefix_mode = Some("pinned".to_string());
        assert_ne!(repinned.identity_digest(), back.identity_digest());
        assert!(verify_manifest(&repinned).is_err());
    }

    #[test]
    fn a_format_4_manifest_still_decodes_and_verifies() {
        // A v4 body is the v5 body without the prefix tail; the writer must
        // keep producing it when the manifest says so, or every artifact
        // built before format 5 becomes unreadable.
        let mut v4 = Manifest::new("demo", "0.1.0");
        v4.format = FORMAT_V4;
        v4.chunks = vec![[5u8; 32]];
        v4.prefix_profile = None;
        v4.prefix_mode = None;
        sign_manifest(&mut v4, &signing_key_from_seed(&seed(3))).unwrap();
        let bytes = v4.to_bytes();
        assert_eq!(&bytes[4..6], &[4, 0], "format field is little-endian 4");
        let back = Manifest::from_bytes(&bytes).unwrap();
        assert_eq!(back.format(), FORMAT_V4);
        assert_eq!(back.prefix_profile, None);
        verify_manifest(&back).unwrap();

        // The same body under v5 is a different address and may carry the
        // fields v4 cannot express.
        let v5 = back
            .clone()
            .migrate_to_current_format()
            .with_prefix("posix-generic", "relocatable");
        assert_eq!(v5.format(), FORMAT_V5);
        assert_ne!(v5.identity_digest(), back.identity_digest());
    }

    #[test]
    fn a_legacy_v3_manifest_round_trips_but_refuses_verification() {
        let mut m = Manifest::new_v3("demo", "0.1.0", CHUNKER_PROFILE_FASTCDC_2020);
        m.chunks = vec![[9u8; 32]];
        let bytes = m.to_bytes();
        let back = Manifest::from_bytes(&bytes).unwrap();
        assert_eq!(back.format(), 3);
        assert_eq!(back.chunker_profile, Some(2));
        assert_eq!(back.identity_digest(), m.identity_digest());
        assert!(back.is_legacy_signing());

        // v4 says the same body under the current signature format, and is a
        // different address: the format is part of what the cell commits to.
        let mut v4 = Manifest::new("demo", "0.1.0");
        v4.chunks = vec![[9u8; 32]];
        v4.chunker_profile = Some(CHUNKER_PROFILE_FASTCDC_2020);
        assert_ne!(m.identity_digest(), v4.identity_digest());
        assert_eq!(&bytes[4..6], &[3, 0], "format field is little-endian 3");
    }

    #[test]
    fn signing_a_legacy_manifest_is_refused_and_migration_names_the_move() {
        let mut m = Manifest::new_v3("demo", "0.1.0", 2);
        let before = m.identity_digest();
        let err = sign_manifest(&mut m, &signing_key_from_seed(&seed(5)))
            .expect_err("a legacy format must not be silently re-signed");
        assert!(format!("{err}").contains("migrate"), "{err}");
        assert_eq!(
            m.identity_digest(),
            before,
            "a refused sign changes nothing"
        );

        let mut migrated = m.migrate_to_current_format();
        assert_eq!(migrated.format(), CURRENT_FORMAT);
        sign_manifest(&mut migrated, &signing_key_from_seed(&seed(5))).unwrap();
        verify_manifest(&migrated).unwrap();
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
        sign_manifest(&mut m, &key).unwrap();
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

        unsigned.pubkey = Some(verifying_key_bytes(&key));
        unsigned.signature = Some(vec![0u8; ML_DSA_65_SIGNATURE_LEN]);
        assert!(matches!(
            verify_manifest(&unsigned),
            Err(ManifestError::Signature(_))
        ));
    }

    #[test]
    fn a_v4_key_or_signature_of_the_wrong_width_is_corrupt() {
        let mut m = Manifest::new("demo", "0.1.0");
        let key = signing_key_from_seed(&seed(3));
        sign_manifest(&mut m, &key).unwrap();
        let mut bytes = m.to_bytes();
        // The signature's length field sits immediately before its bytes; flip
        // it to one byte shorter, which must be refused at parse, not at
        // verification.
        let sig_len_at = bytes.len() - ML_DSA_65_SIGNATURE_LEN - 4;
        bytes[sig_len_at..sig_len_at + 4]
            .copy_from_slice(&((ML_DSA_65_SIGNATURE_LEN - 1) as u32).to_le_bytes());
        assert!(matches!(
            Manifest::from_bytes(&bytes),
            Err(ManifestError::Corrupt(_))
        ));
    }
}
