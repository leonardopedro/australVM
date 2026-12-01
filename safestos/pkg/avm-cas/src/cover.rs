//! Leveled pack covers — the read side of `GAVMCV01` (PLAN_avm_pkg.md
//! Sprint 8.3).
//!
//! A cover is what compaction produces from L0 packs: the same sorted chunk
//! index and content address, but every record is zstd-compressed and the
//! index is followed by a Bloom filter over the chunk hashes. The layout is
//! defined by `../graft/crates/graft-avm/src/cover.rs` and repeated here byte
//! for byte, because a cover the upload daemon writes is read by this crate.
//!
//! ```text
//! "GAVMCV01"                      8 bytes
//! u8 level (1..=3)
//! u32 chunk_count
//! records   chunk_count × (u32 stored_len, u32 raw_len, u8 codec, data)
//! index     chunk_count × (hash[32], u64 offset, u32 stored_len, u32 raw_len,
//!           u8 codec), sorted by hash, offset = offset of the record's data
//! filter    (u32 bit_len, u8 k, bit_len/8 bytes)
//! trailer   (u64 index_offset, u32 index_len, u64 filter_offset,
//!           u32 filter_len, coverage[32], sig[64], sig_flag)
//! ```
//!
//! `avm-cas` reads covers and never writes one — compaction belongs to the
//! daemon — so this module is a reader, a `locate`, and the record decoder
//! [`ChunkSpan::decode`] that the range fetch in [`crate::pack_repo`] uses on
//! the bytes a `Range` request returned.
//!
//! `locate` is the point of the whole file: the daemon's plan names a byte
//! range per chunk, and this reader says the same thing about a cover the
//! client already has, so a plan can be checked against the object instead of
//! trusted.

use std::borrow::Cow;

use crate::pack::PackHash;
use crate::CasError;

/// The first eight bytes of every cover file.
pub const COVER_MAGIC: &[u8; 8] = b"GAVMCV01";

/// The file extension a cover is stored under, after its hex id.
pub const COVER_EXTENSION: &str = "cover";

/// The deepest level compaction produces (`L1`..`L3`).
pub const MAX_LEVEL: u8 = 3;

/// Records stored verbatim (a cover whose chunks were not worth compressing).
pub const CODEC_RAW: u8 = 0;
/// Records stored as zstd frames.
pub const CODEC_ZSTD: u8 = 1;

const HEADER_LEN: usize = COVER_MAGIC.len() + 1 + 4;
const RECORD_HEADER_LEN: usize = 4 + 4 + 1;
const INDEX_ENTRY_LEN: usize = 32 + 8 + 4 + 4 + 1;
const TRAILER_LEN: usize = 8 + 4 + 8 + 4 + 32 + 64 + 1;
const FILTER_HEADER_LEN: usize = 4 + 1;

/// Where one chunk's bytes live inside a cover (or a pack, whose records are
/// raw and whose index carries the same fields).
///
/// A range fetch asks for exactly `stored_len` bytes at `offset` and decodes
/// them with `codec` into `raw_len` bytes. The object's own index is the
/// authority for all four numbers — a planner copies them from the index, and
/// a client checks the answer against the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkSpan {
    pub offset: u64,
    pub stored_len: u32,
    pub raw_len: u32,
    pub codec: u8,
}

impl ChunkSpan {
    /// The last byte of the range, inclusive: `bytes=<offset>-<end>`.
    pub fn end(&self) -> u64 {
        self.offset + u64::from(self.stored_len) - 1
    }

    /// The `Range` header value that asks for exactly this record.
    pub fn range_header(&self) -> String {
        format!("bytes={}-{}", self.offset, self.end())
    }

    /// Decodes the stored bytes of this record, checking that the result is
    /// `raw_len` bytes.
    ///
    /// The digest is *not* checked here: the caller knows the hash it asked
    /// for and is the only party that can compare it.
    pub fn decode(&self, stored: &[u8]) -> Result<Vec<u8>, CasError> {
        if stored.len() != self.stored_len as usize {
            return Err(CasError::Corrupt(format!(
                "chunk record is {} bytes, its index says {}",
                stored.len(),
                self.stored_len
            )));
        }
        decode_record(self.codec, stored, self.raw_len)
    }
}

/// Decodes one stored record, whatever carried it.
pub fn decode_record(codec: u8, stored: &[u8], raw_len: u32) -> Result<Vec<u8>, CasError> {
    match codec {
        CODEC_RAW => {
            if stored.len() != raw_len as usize {
                return Err(CasError::Corrupt(format!(
                    "raw record is {} bytes, its index says {raw_len}",
                    stored.len()
                )));
            }
            Ok(stored.to_vec())
        }
        CODEC_ZSTD => {
            let raw = zstd::bulk::decompress(stored, raw_len as usize)
                .map_err(|e| CasError::Corrupt(format!("cover record is not valid zstd: {e}")))?;
            if raw.len() != raw_len as usize {
                return Err(CasError::Corrupt(format!(
                    "cover record decodes to {} bytes, its index says {raw_len}",
                    raw.len()
                )));
            }
            Ok(raw)
        }
        other => Err(CasError::Corrupt(format!(
            "cover uses unsupported record codec {other}"
        ))),
    }
}

struct CoverEntry {
    hash: PackHash,
    span: ChunkSpan,
}

/// A parsed cover, borrowing the file's bytes.
pub struct Cover<'a> {
    bytes: &'a [u8],
    index: Vec<CoverEntry>,
    level: u8,
    coverage: PackHash,
}

impl<'a> Cover<'a> {
    /// Parses a cover, checking every invariant its writer guarantees: the
    /// trailer describes the file exactly, the index is sorted and points at
    /// records that agree with it, the Bloom filter admits every hash in the
    /// index, and `coverage` is the digest of the index's hashes.
    pub fn open(bytes: &'a [u8]) -> Result<Cover<'a>, CasError> {
        if bytes.len() < HEADER_LEN + TRAILER_LEN {
            return Err(CasError::Corrupt(format!(
                "cover is {} bytes, shorter than a header and trailer",
                bytes.len()
            )));
        }
        if &bytes[..COVER_MAGIC.len()] != COVER_MAGIC {
            return Err(CasError::Corrupt("not a cover file: bad magic".into()));
        }
        let level = bytes[COVER_MAGIC.len()];
        if level == 0 || level > MAX_LEVEL {
            return Err(CasError::Corrupt(format!(
                "cover level {level} is not between 1 and {MAX_LEVEL}"
            )));
        }
        let count = u32::from_le_bytes(bytes[9..13].try_into().unwrap()) as usize;
        let trailer = bytes.len() - TRAILER_LEN;
        let index_offset = u64::from_le_bytes(bytes[trailer..trailer + 8].try_into().unwrap());
        let index_len = u32::from_le_bytes(bytes[trailer + 8..trailer + 12].try_into().unwrap());
        let filter_offset =
            u64::from_le_bytes(bytes[trailer + 12..trailer + 20].try_into().unwrap());
        let filter_len = u32::from_le_bytes(bytes[trailer + 20..trailer + 24].try_into().unwrap());
        let coverage: PackHash = bytes[trailer + 24..trailer + 56].try_into().unwrap();

        let want_index = count * INDEX_ENTRY_LEN;
        let trailer_end = index_offset
            .checked_add(u64::from(index_len))
            .and_then(|end| end.checked_add(u64::from(filter_len)));
        let shaped = index_offset >= HEADER_LEN as u64
            && usize::try_from(index_len).ok() == Some(want_index)
            && trailer_end == Some(trailer as u64)
            && filter_offset == index_offset + u64::from(index_len);
        if !shaped {
            return Err(CasError::Corrupt(format!(
                "cover trailer disagrees with its length (index={index_offset}+{index_len}, \
                 filter={filter_offset}+{filter_len}, file_len={})",
                bytes.len()
            )));
        }

        let filter = CoverFilter::decode(&bytes[filter_offset as usize..trailer])?;

        let mut index: Vec<CoverEntry> = Vec::with_capacity(count);
        for i in 0..count {
            let at = index_offset as usize + i * INDEX_ENTRY_LEN;
            let hash: PackHash = bytes[at..at + 32].try_into().unwrap();
            let offset = u64::from_le_bytes(bytes[at + 32..at + 40].try_into().unwrap());
            let stored_len = u32::from_le_bytes(bytes[at + 40..at + 44].try_into().unwrap());
            let raw_len = u32::from_le_bytes(bytes[at + 44..at + 48].try_into().unwrap());
            let codec = bytes[at + 48];
            if i > 0 && hash <= index[i - 1].hash {
                return Err(CasError::Corrupt(format!(
                    "cover chunk index is not sorted by hash at entry {i}"
                )));
            }
            if codec != CODEC_RAW && codec != CODEC_ZSTD {
                return Err(CasError::Corrupt(format!(
                    "cover uses unsupported record codec {codec}"
                )));
            }
            let start = usize::try_from(offset).map_err(|_| {
                CasError::Corrupt(format!(
                    "cover index entry {i} points outside the file (offset={offset})"
                ))
            })?;
            let records_end = index_offset as usize;
            if start < HEADER_LEN + RECORD_HEADER_LEN
                || start
                    .checked_add(stored_len as usize)
                    .is_none_or(|end| end > records_end)
            {
                return Err(CasError::Corrupt(format!(
                    "cover index entry {i} points outside the record region \
                     (offset={offset}, len={stored_len})"
                )));
            }
            let record = start - RECORD_HEADER_LEN;
            let record_stored =
                u32::from_le_bytes(bytes[record..record + 4].try_into().unwrap());
            let record_raw =
                u32::from_le_bytes(bytes[record + 4..record + 8].try_into().unwrap());
            if record_stored != stored_len || record_raw != raw_len || bytes[record + 8] != codec {
                return Err(CasError::Corrupt(format!(
                    "cover index entry {i} disagrees with the record it points at"
                )));
            }
            if !filter.contains(&hash) {
                return Err(CasError::Corrupt(format!(
                    "cover filter rejects hash {hash:02x?} that its index holds"
                )));
            }
            index.push(CoverEntry { hash, span: ChunkSpan { offset, stored_len, raw_len, codec } });
        }

        let mut hasher = blake3::Hasher::new();
        for entry in &index {
            hasher.update(&entry.hash);
        }
        let expected = *hasher.finalize().as_bytes();
        if expected != coverage {
            return Err(CasError::Corrupt(
                "cover coverage disagrees with the hashes its index lists".into(),
            ));
        }

        Ok(Cover { bytes, index, level, coverage })
    }

    /// The cover's own content address: the BLAKE3 of the whole file, which is
    /// also its file name (`<hex>.cover`).
    pub fn id(&self) -> PackHash {
        *blake3::hash(self.bytes).as_bytes()
    }

    /// The compaction level, `L1`..`L3` as a number.
    pub fn level(&self) -> u8 {
        self.level
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// The digest of the cover's chunk-hash set, in index order.
    pub fn coverage(&self) -> PackHash {
        self.coverage
    }

    /// Every chunk hash, in index (sorted) order.
    pub fn hashes(&self) -> impl Iterator<Item = PackHash> + '_ {
        self.index.iter().map(|entry| entry.hash)
    }

    /// Where `hash`'s bytes live in the file, if this cover holds it.
    pub fn locate(&self, hash: &PackHash) -> Option<ChunkSpan> {
        let at = self.index.binary_search_by_key(hash, |entry| entry.hash).ok()?;
        Some(self.index[at].span)
    }

    /// The bytes stored for `hash`, decompressed. `Cow::Borrowed` when the
    /// record is stored raw.
    pub fn chunk(&self, hash: &PackHash) -> Result<Option<Cow<'a, [u8]>>, CasError> {
        let Some(span) = self.locate(hash) else {
            return Ok(None);
        };
        let start = span.offset as usize;
        let stored = &self.bytes[start..start + span.stored_len as usize];
        if span.codec == CODEC_RAW {
            return Ok(Some(Cow::Borrowed(stored)));
        }
        Ok(Some(Cow::Owned(span.decode(stored)?)))
    }

    /// The whole file, for a caller that verifies or stores it.
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
}

/// The cover's Bloom filter, parsed only far enough to check it is
/// well-formed and to reject a cover whose filter disowns its own index.
///
/// It is never the authority for a lookup: `locate` searches the index.
struct CoverFilter {
    nbits: u32,
    k: u8,
    bits: Vec<u8>,
}

impl CoverFilter {
    fn decode(bytes: &[u8]) -> Result<CoverFilter, CasError> {
        let bad = || CasError::Corrupt("cover filter is malformed".into());
        if bytes.len() < FILTER_HEADER_LEN {
            return Err(bad());
        }
        let nbits = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let k = bytes[4];
        if k == 0 || nbits < 8 || nbits % 8 != 0 {
            return Err(bad());
        }
        if FILTER_HEADER_LEN + nbits as usize / 8 != bytes.len() {
            return Err(bad());
        }
        Ok(CoverFilter { nbits, k, bits: bytes[FILTER_HEADER_LEN..].to_vec() })
    }

    /// The same probe the writer uses: `k` positions from
    /// `blake3(hash || probe_index)` reduced modulo the bit count.
    fn contains(&self, hash: &PackHash) -> bool {
        (0..self.k).all(|i| {
            let mut hasher = blake3::Hasher::new();
            hasher.update(hash);
            hasher.update(&[i]);
            let digest = hasher.finalize();
            let at = u64::from_le_bytes(digest.as_bytes()[..8].try_into().unwrap())
                % u64::from(self.nbits);
            let byte = (at / 8) as usize;
            self.bits[byte] & (1 << (at % 8)) != 0
        })
    }
}

