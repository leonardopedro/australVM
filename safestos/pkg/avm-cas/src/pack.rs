//! Immutable L0 pack files (PLAN_avm_pkg.md Sprint 7.2/7.3).
//!
//! The pack is the unit an `avm-pkg` sync moves through a Graft-backed
//! `UpdateRepo`: one file named `<blake3>.pack`, holding a sorted set of
//! chunks plus the index a client needs to fetch one chunk without reading
//! the whole file. A pack is never rewritten — compaction writes a new pack
//! (a new id) and retires the old file — so a cached pack URI stays valid
//! and a sync uploads only packs the peer lacks (no store copy, no second
//! chunking pass).
//!
//! ```text
//! "GAVMPK02"                      8 bytes
//! u32 chunk_count
//! records   chunk_count × (u32 stored_len, u8 codec, data)
//! index     chunk_count × (hash[32], u64 offset, u32 stored_len, u8 codec),
//!           sorted by hash, offset = byte offset of that record's data
//! trailer   (u64 index_offset, u32 index_len, coverage[32], sig[3309], sig_flag)
//! ```
//!
//! **Version 2 (2026-12-06)** replaces the 64-byte Ed25519 trailer with
//! ML-DSA-65 (FIPS 204): the magic moved from `GAVMPK01` to `GAVMPK02`, so a
//! v1 pack is refused as `BadMagic` instead of being misparsed at a different
//! trailer size. v1 packs must be rebuilt or re-signed; this reader does not
//! fall back to an elliptic-curve verifier. The old layout was shared
//! byte-for-byte with `graft-avm`; v2 is not, and that compatibility is the
//! price of the post-quantum signature.
//!
//! `coverage` is the BLAKE3 of the index's chunk hashes in index order: it
//! names *what* a pack contains, so a repository can decide a pack is useful
//! without reading it. `sig_flag` is 0 for an unsigned pack and 1 when
//! `sig[..]` is an ML-DSA-65 signature over every byte before the signature
//! field (coverage digest included) — a pack cannot be edited without
//! invalidating the signature, and its name is the digest of the edited
//! bytes.

use std::collections::HashMap;

use ml_dsa::{
    KeyInit, MlDsa65, Signature, SignatureEncoding, Signer, SigningKey, Verifier, VerifyingKey,
};

/// The pack signature seed type, exposed so `avm-cli` can build a pack signer
/// without naming the ML-DSA type itself.
pub fn signing_key(seed: &[u8; 32]) -> SigningKey<MlDsa65> {
    SigningKey::<MlDsa65>::new_from_slice(seed).expect("ML-DSA-65 seeds are 32 bytes")
}

use crate::cover::ChunkSpan;

/// A chunk's or a pack's BLAKE3 address.
pub type PackHash = [u8; 32];

/// The first eight bytes of every pack file (v2, ML-DSA-65 signatures).
pub const PACK_MAGIC: &[u8; 8] = b"GAVMPK02";

/// The extension a pack is stored under, after its hex id.
pub const PACK_EXTENSION: &str = "pack";

const HEADER_LEN: usize = PACK_MAGIC.len() + 4;
const RECORD_HEADER_LEN: usize = 4 + 1;
const INDEX_ENTRY_LEN: usize = 32 + 8 + 4 + 1;
const TRAILER_LEN: usize = 8 + 4 + 32 + SIG_LEN + 1;

/// Bytes in a pack trailer (`u64 index_offset, u32 index_len, coverage[32],
/// sig[3309], sig_flag`). A remote reader fetches exactly these last bytes to
/// locate the index (`avm-cas::pack_repo`'s `s3:` backend).
pub const PACK_TRAILER_LEN: usize = TRAILER_LEN;
/// Bytes per sorted-index entry (`hash[32], u64 offset, u32 stored_len,
/// u8 codec`), so a range reader can size the index region from `index_len`.
pub const PACK_INDEX_ENTRY_LEN: usize = INDEX_ENTRY_LEN;
/// ML-DSA-65 signature length (FIPS 204).
const SIG_LEN: usize = 3309;
/// Bytes covered by the signature: everything before `sig` and `sig_flag`.
const SIGNED_LEN_FROM_END: usize = SIG_LEN + 1;
const CODEC_RAW: u8 = 0;

#[derive(Debug, PartialEq, Eq)]
pub enum PackError {
    BadMagic,
    Truncated(usize),
    BadTrailer { offset: u64, len: u32, file_len: usize },
    UnsortedIndex(usize),
    BadEntry { i: usize, offset: u64, len: u32 },
    RecordMismatch { i: usize },
    BadCoverage { found: PackHash, expected: PackHash },
    UnsupportedCodec(u8),
    Unsigned,
    BadSignature,
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackError::BadMagic => write!(f, "not a pack file: bad magic"),
            PackError::Truncated(n) => write!(
                f,
                "truncated pack: {n} bytes is shorter than a pack header and trailer"
            ),
            PackError::BadTrailer { offset, len, file_len } => write!(
                f,
                "pack trailer disagrees with its length (index_offset={offset}, index_len={len}, file_len={file_len})"
            ),
            PackError::UnsortedIndex(i) => {
                write!(f, "chunk index is not sorted by hash at entry {i}")
            }
            PackError::BadEntry { i, offset, len } => write!(
                f,
                "chunk index entry {i} points outside the record region (offset={offset}, len={len})"
            ),
            PackError::RecordMismatch { i } => {
                write!(f, "chunk index entry {i} disagrees with the record it points at")
            }
            PackError::BadCoverage { found, expected } => write!(
                f,
                "pack coverage disagrees with the hashes its index lists (found {}, expected {})",
                super::engine::hex(found),
                super::engine::hex(expected)
            ),
            PackError::UnsupportedCodec(c) => write!(f, "pack uses unsupported codec {c}"),
            PackError::Unsigned => write!(f, "pack carries no signature"),
            PackError::BadSignature => {
                write!(f, "pack signature does not verify against the given key")
            }
        }
    }
}

impl std::error::Error for PackError {}

struct IndexEntry {
    hash: PackHash,
    offset: u64,
    len: u32,
    codec: u8,
}

impl IndexEntry {
    fn write_into(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.hash);
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.len.to_le_bytes());
        out.push(self.codec);
    }
}

struct Entry {
    hash: PackHash,
    data: Vec<u8>,
}

/// Builds one immutable pack. A chunk added twice is stored once, and the
/// records are laid out in hash order, so the bytes depend only on the chunk
/// *set* (and the signer) — not on insertion order — which is what makes the
/// pack's name a stable content address.
#[derive(Default)]
pub struct PackWriter {
    seen: HashMap<PackHash, ()>,
    entries: Vec<Entry>,
}

impl PackWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a chunk, returning its hash and whether it was new to this pack.
    pub fn add(&mut self, chunk: &[u8]) -> (PackHash, bool) {
        let hash = *blake3::hash(chunk).as_bytes();
        if self.seen.insert(hash, ()).is_some() {
            return (hash, false);
        }
        self.entries.push(Entry { hash, data: chunk.to_vec() });
        (hash, true)
    }

    pub fn contains(&self, hash: &PackHash) -> bool {
        self.seen.contains_key(hash)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The digest of the chunk-hash set, in index order.
    pub fn coverage(&self) -> PackHash {
        let mut sorted: Vec<&Entry> = self.entries.iter().collect();
        sorted.sort_unstable_by_key(|e| e.hash);
        let mut h = blake3::Hasher::new();
        for e in sorted {
            h.update(&e.hash);
        }
        *h.finalize().as_bytes()
    }

    /// Serializes the pack. With a signer, the result is signed over every
    /// byte before the signature field (coverage digest included).
    pub fn finish(mut self, signer: Option<&SigningKey<MlDsa65>>) -> Vec<u8> {
        self.entries.sort_unstable_by_key(|e| e.hash);
        let coverage = self.coverage();
        let mut records = Vec::new();
        let mut index = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            let offset = (HEADER_LEN + records.len() + RECORD_HEADER_LEN) as u64;
            let len = u32::try_from(entry.data.len()).expect("a chunk fits in u32");
            records.extend_from_slice(&len.to_le_bytes());
            records.push(CODEC_RAW);
            records.extend_from_slice(&entry.data);
            index.push(IndexEntry { hash: entry.hash, offset, len, codec: CODEC_RAW });
        }
        let index_offset = (HEADER_LEN + records.len()) as u64;
        let index_len = (index.len() * INDEX_ENTRY_LEN) as u32;

        let mut out =
            Vec::with_capacity(HEADER_LEN + records.len() + index_len as usize + TRAILER_LEN);
        out.extend_from_slice(PACK_MAGIC);
        out.extend_from_slice(&(index.len() as u32).to_le_bytes());
        out.extend_from_slice(&records);
        for entry in &index {
            entry.write_into(&mut out);
        }
        out.extend_from_slice(&index_offset.to_le_bytes());
        out.extend_from_slice(&index_len.to_le_bytes());
        out.extend_from_slice(&coverage);
        match signer {
            Some(key) => {
                let signature = key.sign(&out);
                out.extend_from_slice(signature.to_bytes().as_slice());
                out.push(1);
            }
            None => {
                out.extend_from_slice(&[0u8; SIG_LEN]);
                out.push(0);
            }
        }
        out
    }
}

/// A parsed pack, borrowing the file's bytes.
pub struct Pack<'a> {
    bytes: &'a [u8],
    index: Vec<IndexEntry>,
    coverage: PackHash,
    signed: bool,
    sig: [u8; SIG_LEN],
}

impl<'a> Pack<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, PackError> {
        if bytes.len() < HEADER_LEN + TRAILER_LEN {
            return Err(PackError::Truncated(bytes.len()));
        }
        if &bytes[..PACK_MAGIC.len()] != PACK_MAGIC {
            return Err(PackError::BadMagic);
        }
        let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let trailer = bytes.len() - TRAILER_LEN;
        let index_offset = u64::from_le_bytes(bytes[trailer..trailer + 8].try_into().unwrap());
        let index_len = u32::from_le_bytes(bytes[trailer + 8..trailer + 12].try_into().unwrap());
        let want_len = usize::try_from(index_len).unwrap_or(usize::MAX);
        if index_offset > trailer as u64
            || want_len != count * INDEX_ENTRY_LEN
            || index_offset as usize + want_len != trailer
        {
            return Err(PackError::BadTrailer {
                offset: index_offset,
                len: index_len,
                file_len: bytes.len(),
            });
        }
        let coverage: PackHash = bytes[trailer + 12..trailer + 44].try_into().unwrap();
        let sig_start = trailer + 44;
        let sig: [u8; SIG_LEN] = bytes[sig_start..sig_start + SIG_LEN].try_into().unwrap();
        let signed = match bytes[sig_start + SIG_LEN] {
            0 => false,
            1 => true,
            other => return Err(PackError::UnsupportedCodec(other)),
        };

        let mut index: Vec<IndexEntry> = Vec::with_capacity(count);
        for i in 0..count {
            let at = index_offset as usize + i * INDEX_ENTRY_LEN;
            let hash: PackHash = bytes[at..at + 32].try_into().unwrap();
            let offset = u64::from_le_bytes(bytes[at + 32..at + 40].try_into().unwrap());
            let len = u32::from_le_bytes(bytes[at + 40..at + 44].try_into().unwrap());
            let codec = bytes[at + 44];
            if i > 0 && hash <= index[i - 1].hash {
                return Err(PackError::UnsortedIndex(i));
            }
            if codec != CODEC_RAW {
                return Err(PackError::UnsupportedCodec(codec));
            }
            let start =
                usize::try_from(offset).map_err(|_| PackError::BadEntry { i, offset, len })?;
            if start < HEADER_LEN + RECORD_HEADER_LEN
                || start + len as usize > index_offset as usize
            {
                return Err(PackError::BadEntry { i, offset, len });
            }
            let record = start - RECORD_HEADER_LEN;
            let record_len = u32::from_le_bytes(bytes[record..record + 4].try_into().unwrap());
            if record_len != len || bytes[record + 4] != codec {
                return Err(PackError::RecordMismatch { i });
            }
            index.push(IndexEntry { hash, offset, len, codec });
        }

        let mut h = blake3::Hasher::new();
        for entry in &index {
            h.update(&entry.hash);
        }
        let expected = *h.finalize().as_bytes();
        if expected != coverage {
            return Err(PackError::BadCoverage { found: coverage, expected });
        }

        Ok(Self { bytes, index, coverage, signed, sig })
    }

    /// The pack's own content address: the BLAKE3 of the whole file, which
    /// is also its file name (`<hex>.pack`).
    pub fn id(&self) -> PackHash {
        *blake3::hash(self.bytes).as_bytes()
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn coverage(&self) -> PackHash {
        self.coverage
    }

    pub fn is_signed(&self) -> bool {
        self.signed
    }

    /// Every chunk hash in the pack, in index (sorted) order.
    pub fn hashes(&self) -> impl Iterator<Item = PackHash> + '_ {
        self.index.iter().map(|e| e.hash)
    }

    pub fn chunk(&self, hash: &PackHash) -> Option<&'a [u8]> {
        let i = self.index.binary_search_by_key(hash, |e| e.hash).ok()?;
        let entry = &self.index[i];
        let start = entry.offset as usize;
        Some(&self.bytes[start..start + entry.len as usize])
    }

    /// Where `hash`'s bytes live in the file, if this pack holds it. Packs
    /// store records raw, so `stored_len == raw_len`.
    pub fn locate(&self, hash: &PackHash) -> Option<ChunkSpan> {
        let entry = &self.index[self.index.binary_search_by_key(hash, |e| e.hash).ok()?];
        Some(ChunkSpan {
            offset: entry.offset,
            stored_len: entry.len,
            raw_len: entry.len,
            codec: CODEC_RAW,
        })
    }

    /// Checks the pack's signature against `key`. An unsigned pack is an
    /// error, not a pass: the caller asked for authenticity and this pack
    /// has none.
    pub fn verify_signature(&self, key: &VerifyingKey<MlDsa65>) -> Result<(), PackError> {
        if !self.signed {
            return Err(PackError::Unsigned);
        }
        let msg = &self.bytes[..self.bytes.len() - SIGNED_LEN_FROM_END];
        let signature = Signature::<MlDsa65>::try_from(self.sig.as_slice())
            .map_err(|_| PackError::BadSignature)?;
        key.verify(msg, &signature)
            .map_err(|_| PackError::BadSignature)
    }

    /// The bytes the signature covers, for a caller that verifies elsewhere.
    pub fn signed_bytes(&self) -> &'a [u8] {
        let end = if self.signed {
            self.bytes.len() - SIGNED_LEN_FROM_END
        } else {
            self.bytes.len()
        };
        &self.bytes[..end]
    }
}

/// The file name a pack with this id is stored under.
pub fn pack_file_name(id: &PackHash) -> String {
    let mut s = String::with_capacity(64 + 1 + PACK_EXTENSION.len());
    for byte in id {
        s.push_str(&format!("{byte:02x}"));
    }
    s.push('.');
    s.push_str(PACK_EXTENSION);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> SigningKey<MlDsa65> {
        SigningKey::<MlDsa65>::new_from_slice(&[seed; 32]).expect("32-byte seed")
    }

    fn verifying(seed: u8) -> VerifyingKey<MlDsa65> {
        use ml_dsa::Keypair;
        key(seed).verifying_key()
    }

    fn example_pack() -> PackWriter {
        let mut w = PackWriter::new();
        w.add(b"tcc-0.9.27");
        w.add(b"musl-1.2.5");
        w.add(b"busybox-1.36.1");
        w
    }

    #[test]
    fn round_trips_every_chunk() {
        let bytes = example_pack().finish(None);
        let pack = Pack::open(&bytes).expect("valid pack");
        assert_eq!(pack.len(), 3);
        for chunk in [b"tcc-0.9.27".as_slice(), b"musl-1.2.5", b"busybox-1.36.1"] {
            let hash = *blake3::hash(chunk).as_bytes();
            assert_eq!(pack.chunk(&hash), Some(chunk));
        }
        assert!(!pack.is_signed());
    }

    #[test]
    fn duplicate_chunks_are_stored_once() {
        let mut w = PackWriter::new();
        let (hash, fresh) = w.add(b"same");
        assert!(fresh);
        let (again, fresh) = w.add(b"same");
        assert_eq!(again, hash);
        assert!(!fresh);
        assert_eq!(w.len(), 1);
        assert!(w.contains(&hash));
    }

    #[test]
    fn pack_bytes_do_not_depend_on_insertion_order() {
        let mut a = PackWriter::new();
        a.add(b"one");
        a.add(b"two");
        let mut b = PackWriter::new();
        b.add(b"two");
        b.add(b"one");
        assert_eq!(a.finish(None), b.finish(None));
    }

    #[test]
    fn coverage_names_the_chunk_set() {
        let bytes = example_pack().finish(None);
        let pack = Pack::open(&bytes).unwrap();
        let mut h = blake3::Hasher::new();
        let mut hashes: Vec<PackHash> = pack.hashes().collect();
        hashes.sort_unstable();
        for hash in &hashes {
            h.update(hash);
        }
        assert_eq!(pack.coverage(), *h.finalize().as_bytes());
        assert_eq!(example_pack().coverage(), pack.coverage());
    }

    #[test]
    fn a_truncated_pack_is_refused() {
        let bytes = example_pack().finish(None);
        assert!(matches!(
            Pack::open(&bytes[..bytes.len() - 1]),
            Err(PackError::BadTrailer { .. })
        ));
        assert!(matches!(
            Pack::open(&bytes[..HEADER_LEN]),
            Err(PackError::Truncated(_))
        ));
    }

    #[test]
    fn an_edited_index_is_refused() {
        let bytes = example_pack().finish(None);
        let trailer = bytes.len() - TRAILER_LEN;
        let index_offset =
            u64::from_le_bytes(bytes[trailer..trailer + 8].try_into().unwrap()) as usize;
        let mut edited = bytes;
        edited[index_offset] ^= 0xff;
        let err = match Pack::open(&edited) {
            Ok(_) => panic!("an edited index was accepted"),
            Err(err) => err,
        };
        assert!(
            matches!(err, PackError::UnsortedIndex(_) | PackError::BadCoverage { .. }),
            "unexpected {err:?}"
        );
    }

    #[test]
    fn an_edited_chunk_changes_the_pack_id() {
        let bytes = example_pack().finish(None);
        let id = Pack::open(&bytes).unwrap().id();
        let mut edited = bytes;
        edited[HEADER_LEN + RECORD_HEADER_LEN] ^= 0xff;
        assert_ne!(Pack::open(&edited).unwrap().id(), id);
    }

    #[test]
    fn signature_round_trip_and_wrong_key() {
        let signer = key(7);
        let bytes = example_pack().finish(Some(&signer));
        let pack = Pack::open(&bytes).unwrap();
        assert!(pack.is_signed());
        pack.verify_signature(&verifying(7)).unwrap();
        assert_eq!(
            pack.verify_signature(&verifying(8)),
            Err(PackError::BadSignature)
        );
        let mut edited = bytes.clone();
        let trailer = edited.len() - TRAILER_LEN;
        edited[trailer + 44] ^= 0xff;
        let edited = Pack::open(&edited).unwrap();
        assert_eq!(
            edited.verify_signature(&verifying(7)),
            Err(PackError::BadSignature)
        );
    }

    #[test]
    fn an_unsigned_pack_never_passes_a_signature_check() {
        let bytes = example_pack().finish(None);
        assert_eq!(
            Pack::open(&bytes).unwrap().verify_signature(&verifying(1)),
            Err(PackError::Unsigned)
        );
    }

    #[test]
    fn file_name_is_the_hex_id() {
        let bytes = example_pack().finish(None);
        let pack = Pack::open(&bytes).unwrap();
        let name = pack_file_name(&pack.id());
        assert!(name.ends_with(".pack"));
        assert_eq!(name.len(), 64 + 5);
        let hex = &name[..64];
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn unsigned_pack_bytes_are_pinned_for_graft_avm_interop() {
        // The same three-chunk unsigned pack is pinned in graft-avm's pack
        // suite (../graft/crates/graft-avm/src/pack.rs). Both sides compute
        // the same id only while the GAVMPK02 layout stays byte-identical.
        let bytes = example_pack().finish(None);
        let id = Pack::open(&bytes).unwrap().id();
        let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "84679c8bce691e1d2771a9de430bfc524b1dcdd851d4596996c69496be326a69");
    }

    #[test]
    fn arbitrary_bytes_are_never_a_pack() {
        let bytes: Vec<u8> = (0..512u32).map(|i| (i * 37 % 251) as u8).collect();
        assert!(Pack::open(&bytes).is_err());
    }
}
