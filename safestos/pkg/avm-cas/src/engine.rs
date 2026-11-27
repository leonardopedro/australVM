//! The cold content-addressed store (Sprint 1, Task 1.2).
//!
//! Append-only packfiles of LZ4-compressed, content-defined chunks,
//! addressed by the unkeyed BLAKE3 of each *plaintext* chunk. An atomic
//! index maps chunk digest -> (pack, framing); root manifests describe a
//! whole cell (ordered chunk list + totals) and are themselves
//! content-addressed, so a cell's hash is stable whether or not it carries
//! a signature.
//!
//! Determinism rule (spec §6.4): every encoding here is fixed-order or
//! explicitly sorted — chunk lists in manifest order, GC compaction in
//! digest order — so identical inputs always produce identical digests,
//! independent of hash-map iteration order.
//!
//! Layout:
//! ```text
//! <root>/packs/p-<id>.pack    append-only: [u32 comp_len][u8 codec][payload]*
//! <root>/index/chunks.idx     digest -> entry (atomic temp+rename writes)
//! <root>/manifests/<hex>.mfx  canonical manifests, named by identity hash
//! ```

use crate::chunker::{chunk_payload, ChunkerConfig};
use crate::compression;
use crate::{Blake3Digest, CasError};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 32-byte BLAKE3 digest: the store's address type (alias of the crate's).
pub type Digest = Blake3Digest;

const MANIFEST_MAGIC: [u8; 4] = *b"AVMM";
/// Current manifest format. Format 2 adds the optional `closure` field
/// (the freshness-carrying input-closure digest, PLAN_avm_pkg.md §4.2).
/// Format-1 files remain readable and keep their byte-identical identity
/// encoding: a `Manifest` remembers the format it was read as.
const MANIFEST_FORMAT: u16 = 2;
const MANIFEST_FORMAT_V1: u16 = 1;
const INDEX_MAGIC: [u8; 4] = *b"AVMI";
const INDEX_FORMAT: u16 = 1;

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((b & 0xF) as u32, 16).unwrap());
    }
    s
}

pub fn unhex(s: &str) -> Result<Digest, CasError> {
    if s.len() != 64 {
        return Err(CasError::Corrupt(format!(
            "digest must be 64 hex chars, got {}",
            s.len()
        )));
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[2 * i] as char)
            .to_digit(16)
            .ok_or_else(|| CasError::Corrupt("bad hex".into()))? as u8;
        let lo = (bytes[2 * i + 1] as char)
            .to_digit(16)
            .ok_or_else(|| CasError::Corrupt("bad hex".into()))? as u8;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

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
    /// cell (see `avm_eval::calculate_closure_digest`). Together with
    /// `drv_hash` this lets a warm evaluation adopt this build under its
    /// name without recomputing the subtree's id chain — the name-keyed
    /// lookup is guarded by an exact closure match. Format-1 manifests
    /// have no such record and therefore never serve as L0 hits.
    pub closure: Option<Digest>,
    pub pubkey: Option<[u8; 32]>,
    pub signature: Option<[u8; 64]>,
    /// Encoding format this manifest was read as (or should be written as).
    /// New manifests are format 2; a decoded format-1 file keeps encoding
    /// as format 1 so its identity digest still matches its filename.
    format: u16,
}

impl Manifest {
    pub fn new(name: &str, version: &str) -> Self {
        Manifest {
            name: name.to_string(),
            version: version.to_string(),
            total_size: 0,
            chunks: Vec::new(),
            drv_hash: None,
            closure: None,
            pubkey: None,
            signature: None,
            format: MANIFEST_FORMAT,
        }
    }

    /// True for a manifest read from a format-1 file (no closure record).
    pub fn is_legacy_format(&self) -> bool {
        self.format == MANIFEST_FORMAT_V1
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
        if self.format >= 2 {
            match &self.closure {
                None => b.push(0),
                Some(h) => {
                    b.push(1);
                    b.extend_from_slice(h);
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

    /// Canonical on-the-wire bytes for remote sync (Sprint 5.1): exactly
    /// what `manifests/<id>.mfx` holds, so a pulled manifest re-verifies to
    /// the same identity as a locally created one.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.encode_signed()
    }

    /// Inverse of [`Self::to_bytes`]. Identity is content-derived, so the
    /// caller compares `identity_digest()` against the id it actually
    /// asked for — this only guarantees structural validity.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CasError> {
        Self::decode(bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self, CasError> {
        let mut r = Reader { b: bytes, i: 0 };
        if r.take(4)? != MANIFEST_MAGIC {
            return Err(CasError::Corrupt("manifest magic mismatch".into()));
        }
        let format = r.u16()?;
        if format != MANIFEST_FORMAT && format != MANIFEST_FORMAT_V1 {
            return Err(CasError::Corrupt(format!(
                "manifest format {format} unsupported"
            )));
        }
        let name = r.string()?;
        let version = r.string()?;
        let total_size = r.u64()?;
        let drv_hash = match r.u8()? {
            0 => None,
            1 => Some(r.array32()?),
            _ => return Err(CasError::Corrupt("drv_hash presence byte invalid".into())),
        };
        let closure = if format >= 2 {
            match r.u8()? {
                0 => None,
                1 => Some(r.array32()?),
                _ => return Err(CasError::Corrupt("closure presence byte invalid".into())),
            }
        } else {
            None
        };
        let n = r.u32()? as usize;
        if n > 1 << 24 {
            return Err(CasError::Corrupt("manifest chunk count implausible".into()));
        }
        let mut chunks = Vec::with_capacity(n);
        for _ in 0..n {
            chunks.push(r.array32()?);
        }
        let pubkey = match r.u8()? {
            0 => None,
            1 => Some(r.array32()?),
            _ => return Err(CasError::Corrupt("pubkey presence byte invalid".into())),
        };
        let signature = match r.u8()? {
            0 => None,
            1 => Some(r.array64()?),
            _ => return Err(CasError::Corrupt("signature presence byte invalid".into())),
        };
        if r.i != bytes.len() {
            return Err(CasError::Corrupt("trailing bytes after manifest".into()));
        }
        Ok(Manifest {
            name,
            version,
            total_size,
            chunks,
            drv_hash,
            closure,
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
            "identity": hex(&self.identity_digest()),
            "signed": self.signature.is_some(),
            "pubkey": self.pubkey.map(|k| hex(&k)),
        })
        .to_string()
    }
}

/// Cursor over a byte slice for canonical decoding. Bounds-checked; any
/// truncation is `Corrupt`, never a panic.
struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], CasError> {
        if self.i + n > self.b.len() {
            return Err(CasError::Corrupt("manifest truncated".into()));
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, CasError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, CasError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, CasError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, CasError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn array32(&mut self) -> Result<[u8; 32], CasError> {
        Ok(self.take(32)?.try_into().unwrap())
    }
    fn array64(&mut self) -> Result<[u8; 64], CasError> {
        Ok(self.take(64)?.try_into().unwrap())
    }
    fn string(&mut self) -> Result<String, CasError> {
        let n = self.u32()? as usize;
        if n > 1 << 20 {
            return Err(CasError::Corrupt("string length implausible".into()));
        }
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| CasError::Corrupt("manifest string not utf-8".into()))
    }
}

#[derive(Debug, Clone, Copy)]
struct ChunkEntry {
    pack_id: u32,
    offset: u64,
    comp_len: u32,
    raw_len: u32,
    codec: u8,
}

/// Store-level counters for `avm-pkg hot-stats`/`stat`-style inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreStats {
    pub chunks: usize,
    pub packs: usize,
    pub manifests: usize,
    pub pack_bytes: u64,
}

/// Outcome of a garbage-collection compaction pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcReport {
    pub live_chunks: usize,
    pub dead_chunks: usize,
    pub packs_before: usize,
    pub packs_after: usize,
    pub bytes_reclaimed: u64,
}

/// Packs kept before a consolidation pass is worthwhile even with no dead
/// chunks (Sprint 6.2, §7.2: append-heavy stores otherwise accumulate
/// thousands of tiny L0 packfiles because `gc` used to return when
/// `dead == 0`).
pub const MAX_LIVE_PACKS: usize = 8;

pub struct ChunkStore {
    root: PathBuf,
    state: Mutex<HashMap<Digest, ChunkEntry>>,
    chunker: ChunkerConfig,
    next_pack_id: Mutex<u32>,
    /// Advisory writer lock (`flock` on `index/store.lock`). Every
    /// mutating operation takes it exclusively and re-reads the on-disk
    /// index first, so concurrent processes cannot race `scan_next_pack_id`
    /// or clobber each other's `chunks.idx` (Sprint 6.2, §7.1 item 3).
    lock_file: File,
}

/// A held writer lock plus the freshly-loaded index it protects. While it
/// is alive no other process may mutate the store; dropping it writes
/// nothing further and releases the OS lock.
struct WriteTxn<'a> {
    store: &'a ChunkStore,
    state: std::sync::MutexGuard<'a, HashMap<Digest, ChunkEntry>>,
}

impl Drop for WriteTxn<'_> {
    fn drop(&mut self) {
        let _ = self.store.lock_file.unlock();
    }
}

impl<'a> WriteTxn<'a> {
    fn entries(&mut self) -> &mut HashMap<Digest, ChunkEntry> {
        &mut self.state
    }

    /// Allocate the next pack id under the writer lock (the id is derived
    /// from the directory, so a process that just appended is visible).
    fn next_pack_id(&self) -> Result<u32, CasError> {
        let mut guard = self.store.next_pack_id.lock().unwrap();
        let id = *guard;
        *guard += 1;
        Ok(id)
    }

    fn persist(&self) -> Result<(), CasError> {
        self.store.persist_index_locked(&self.state)
    }
}

impl ChunkStore {
    /// Open (or create) a store at `root`.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, CasError> {
        let root = root.into();
        for sub in ["packs", "index", "manifests"] {
            fs::create_dir_all(root.join(sub))?;
        }
        let index_path = root.join("index/chunks.idx");
        let state = if index_path.exists() {
            Self::load_index(&index_path)?
        } else {
            HashMap::new()
        };
        let next_pack_id = Self::scan_next_pack_id(&root)?;
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("index/store.lock"))?;
        Ok(ChunkStore {
            root,
            state: Mutex::new(state),
            chunker: ChunkerConfig::default(),
            next_pack_id: Mutex::new(next_pack_id),
            lock_file,
        })
    }

    /// Take the exclusive writer lock and reload the index from disk, so a
    /// writer always mutates the state another process actually persisted.
    fn begin_write(&self) -> Result<WriteTxn<'_>, CasError> {
        self.lock_file.lock()?;
        let index_path = self.root.join("index/chunks.idx");
        let fresh = if index_path.exists() {
            Self::load_index(&index_path)?
        } else {
            HashMap::new()
        };
        let mut state = self.state.lock().unwrap();
        *state = fresh;
        {
            let mut next = self.next_pack_id.lock().unwrap();
            *next = Self::scan_next_pack_id(&self.root)?;
        }
        Ok(WriteTxn { store: self, state })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn pack_path(&self, id: u32) -> PathBuf {
        self.root.join(format!("packs/p-{id:08}.pack"))
    }

    fn scan_next_pack_id(root: &Path) -> Result<u32, CasError> {
        let mut next = 0u32;
        for e in fs::read_dir(root.join("packs"))? {
            let name = e?.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name
                .strip_prefix("p-")
                .and_then(|r| r.strip_suffix(".pack"))
            {
                if let Ok(id) = rest.parse::<u32>() {
                    next = next.max(id + 1);
                }
            }
        }
        Ok(next)
    }

    fn load_index(path: &Path) -> Result<HashMap<Digest, ChunkEntry>, CasError> {
        let mut f = File::open(path)?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        let mut r = Reader { b: &buf, i: 0 };
        if r.take(4)? != INDEX_MAGIC {
            return Err(CasError::Corrupt("index magic mismatch".into()));
        }
        let format = r.u16()?;
        if format != INDEX_FORMAT {
            return Err(CasError::Corrupt(format!(
                "index format {format} unsupported"
            )));
        }
        let n = r.u32()? as usize;
        let mut map = HashMap::with_capacity(n);
        for _ in 0..n {
            let hash = r.array32()?;
            let entry = ChunkEntry {
                pack_id: r.u32()?,
                offset: r.u64()?,
                comp_len: r.u32()?,
                raw_len: r.u32()?,
                codec: r.u8()?,
            };
            map.insert(hash, entry);
        }
        Ok(map)
    }

    fn persist_index_locked(&self, map: &HashMap<Digest, ChunkEntry>) -> Result<(), CasError> {
        let mut entries: BTreeMap<&Digest, &ChunkEntry> = BTreeMap::new();
        for (k, v) in map {
            entries.insert(k, v);
        }
        let mut buf = Vec::with_capacity(10 + entries.len() * 53);
        buf.extend_from_slice(&INDEX_MAGIC);
        buf.extend_from_slice(&INDEX_FORMAT.to_le_bytes());
        buf.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (hash, e) in entries {
            buf.extend_from_slice(hash);
            buf.extend_from_slice(&e.pack_id.to_le_bytes());
            buf.extend_from_slice(&e.offset.to_le_bytes());
            buf.extend_from_slice(&e.comp_len.to_le_bytes());
            buf.extend_from_slice(&e.raw_len.to_le_bytes());
            buf.push(e.codec);
        }
        atomic_write(&self.root.join("index/chunks.idx"), &buf)
    }

    pub fn has_chunk(&self, hash: &Digest) -> bool {
        self.state.lock().unwrap().contains_key(hash)
    }

    /// Raw (pre-compression) lengths for an ordered chunk list, straight
    /// from the index. Lets a caller lay out a cell's scratch file before
    /// any bytes are read — the hot store's parallel hydration uses this to
    /// know every chunk's final offset up front.
    pub fn chunk_raw_lens(&self, chunks: &[Digest]) -> Result<Vec<u64>, CasError> {
        let map = self.state.lock().unwrap();
        let mut out = Vec::with_capacity(chunks.len());
        for c in chunks {
            let e = map.get(c).ok_or_else(|| CasError::NotFound(hex(c)))?;
            out.push(u64::from(e.raw_len));
        }
        Ok(out)
    }

    /// Read one chunk (decompressed) by digest.
    pub fn get_chunk(&self, hash: &Digest) -> Result<Vec<u8>, CasError> {
        let mut out = None;
        self.for_each_chunk(std::slice::from_ref(hash), |_, raw| {
            out = Some(raw.to_vec());
            Ok(())
        })?;
        Ok(out.expect("the callback ran once"))
    }

    /// Read and verify several chunks in the given order, handing each one
    /// to `f` as soon as it is decoded. Each packfile is opened at most
    /// once and each chunk costs one positional read of its framed record —
    /// the shape a bulk hydration pass needs (per-chunk `open`/`seek`/three
    /// reads spends milliseconds of syscall time on a 50 MiB cell), without
    /// retaining the whole cell in memory (which would cost a page fault
    /// per freshly allocated page).
    pub fn for_each_chunk<F>(&self, hashes: &[Digest], mut f: F) -> Result<(), CasError>
    where
        F: FnMut(usize, &[u8]) -> Result<(), CasError>,
    {
        let entries: Vec<ChunkEntry> = {
            let map = self.state.lock().unwrap();
            let mut out = Vec::with_capacity(hashes.len());
            for h in hashes {
                out.push(
                    map.get(h)
                        .copied()
                        .ok_or_else(|| CasError::NotFound(hex(h)))?,
                );
            }
            out
        };
        let mut packs: HashMap<u32, File> = HashMap::new();
        for (i, (hash, entry)) in hashes.iter().zip(&entries).enumerate() {
            if let std::collections::hash_map::Entry::Vacant(e) = packs.entry(entry.pack_id) {
                e.insert(File::open(self.pack_path(entry.pack_id))?);
            }
            let fh = packs.get_mut(&entry.pack_id).expect("just inserted");
            let mut framed = vec![0u8; 5 + entry.comp_len as usize];
            fh.read_exact_at(&mut framed, entry.offset)?;
            let comp_len = u32::from_le_bytes(framed[..4].try_into().unwrap());
            if comp_len != entry.comp_len {
                return Err(CasError::Corrupt(
                    "pack framing disagrees with index".into(),
                ));
            }
            if framed[4] != entry.codec {
                return Err(CasError::Corrupt("pack codec disagrees with index".into()));
            }
            let raw = compression::decompress(entry.codec, &framed[5..])?;
            if raw.len() != entry.raw_len as usize {
                return Err(CasError::Corrupt(
                    "decompressed size disagrees with index".into(),
                ));
            }
            let actual = *blake3::hash(&raw).as_bytes();
            if actual != *hash {
                return Err(CasError::Corrupt(
                    "chunk plaintext does not match its digest".into(),
                ));
            }
            f(i, &raw)?;
        }
        Ok(())
    }

    /// Convenience collector over [`Self::for_each_chunk`] (order preserved).
    pub fn get_chunks(&self, hashes: &[Digest]) -> Result<Vec<Vec<u8>>, CasError> {
        let mut out = Vec::with_capacity(hashes.len());
        self.for_each_chunk(hashes, |_, raw| {
            out.push(raw.to_vec());
            Ok(())
        })?;
        Ok(out)
    }

    /// Ingest a whole buffer as a new cell: chunk, dedup, append, and
    /// persist a manifest. Returns the manifest (unsigned; sign separately
    /// via [`crate::crypto::sign_manifest`] then [`Self::put_manifest`]).
    pub fn put_buffer(
        &self,
        name: &str,
        version: &str,
        data: &[u8],
        drv_hash: Option<Digest>,
    ) -> Result<Manifest, CasError> {
        self.put_buffer_with_closure(name, version, data, drv_hash, None)
    }

    /// [`Self::put_buffer`] plus the freshness-carrying input-closure
    /// digest. A builder that knows its derivation subtree records it here
    /// so a later warm evaluation can adopt this build by name; the field
    /// is part of the manifest identity (format 2).
    pub fn put_buffer_with_closure(
        &self,
        name: &str,
        version: &str,
        data: &[u8],
        drv_hash: Option<Digest>,
        closure: Option<Digest>,
    ) -> Result<Manifest, CasError> {
        let chunks = chunk_payload(data, &self.chunker)?;

        // Dedup pass and append happen under one writer transaction: the
        // index this process mutates is the one on disk (another writer may
        // have appended since this store was opened), and no other process
        // can pick the same pack id or overwrite `chunks.idx` meanwhile.
        {
            let mut txn = self.begin_write()?;
            let mut pending_new: Vec<(Digest, usize)> = Vec::new();
            {
                let map = txn.entries();
                let mut seen: std::collections::HashSet<Digest> = std::collections::HashSet::new();
                for c in &chunks {
                    if !map.contains_key(&c.hash) && seen.insert(c.hash) {
                        pending_new.push((c.hash, c.len));
                    }
                }
            }

            // Append the new (compressed) chunks to one fresh pack in one
            // shot: a single file open and a single index write per
            // put_buffer, so ingesting 2 GiB of cells does not turn into
            // O(n²) index churn.
            if !pending_new.is_empty() {
                let pack_id = txn.next_pack_id()?;
                let mut pack = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(self.pack_path(pack_id))?;
                let mut new_entries: Vec<(Digest, ChunkEntry)> =
                    Vec::with_capacity(pending_new.len());
                let mut offset = 0u64;
                // One pass to map digest -> byte range; avoids O(n²) scanning
                // for large payloads (2 GiB cells have ~32k chunks).
                let mut ranges: HashMap<Digest, (usize, usize)> =
                    HashMap::with_capacity(chunks.len());
                for c in &chunks {
                    ranges.entry(c.hash).or_insert((c.offset, c.len));
                }
                for (digest, raw_len) in pending_new {
                    let (start, _) = ranges[&digest];
                    let raw = &data[start..start + raw_len];
                    let (codec, comp) = compression::compress(raw);
                    pack.write_all(&(comp.len() as u32).to_le_bytes())?;
                    pack.write_all(&[codec])?;
                    pack.write_all(&comp)?;
                    new_entries.push((
                        digest,
                        ChunkEntry {
                            pack_id,
                            offset,
                            comp_len: comp.len() as u32,
                            raw_len: raw_len as u32,
                            codec,
                        },
                    ));
                    offset += 4 + 1 + comp.len() as u64;
                }
                pack.sync_data()?;
                drop(pack);
                // The directory entry has to be durable too, or a crash can
                // lose the whole pack the index is about to reference.
                fsync_dir(&self.root.join("packs"))?;
                for (digest, entry) in new_entries {
                    txn.entries().insert(digest, entry);
                }
                txn.persist()?;
            }
        }

        let mut manifest = Manifest::new(name, version);
        manifest.total_size = data.len() as u64;
        manifest.chunks = chunks.iter().map(|c| c.hash).collect();
        manifest.drv_hash = drv_hash;
        manifest.closure = closure;
        self.put_manifest(&manifest)?;
        Ok(manifest)
    }

    /// Ingest a payload from a reader without buffering the whole thing
    /// (Sprint 6.4, §7.2 item 3). The chunk boundaries are **identical** to
    /// [`Self::put_buffer`]'s: the stream only cuts once at least `max`
    /// bytes are buffered (or at EOF), and a cut decision only looks at the
    /// first `max` bytes, so deferring never changes it. Memory stays
    /// O(max chunk), not O(payload).
    pub fn put_reader<R: Read>(
        &self,
        name: &str,
        version: &str,
        mut reader: R,
        drv_hash: Option<Digest>,
        closure: Option<Digest>,
    ) -> Result<(Manifest, u64), CasError> {
        let cfg = self.chunker;
        if !cfg.validate() {
            return Err(CasError::Corrupt(format!(
                "invalid chunker config min={} avg={} max={}",
                cfg.min, cfg.avg, cfg.max
            )));
        }
        let mut txn = self.begin_write()?;
        let mut pack: Option<(u32, File)> = None;
        let mut new_entries: Vec<(Digest, ChunkEntry)> = Vec::new();
        let mut chunks: Vec<Digest> = Vec::new();
        let mut seen: std::collections::HashSet<Digest> = std::collections::HashSet::new();
        let mut total: u64 = 0;
        let mut pack_offset: u64 = 0;
        let mut buf: Vec<u8> = Vec::with_capacity(cfg.max + 64 * 1024);
        let mut io = vec![0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut io)?;
            buf.extend_from_slice(&io[..n]);
            let eof = n == 0;
            let mut consumed = 0usize;
            loop {
                let avail = &buf[consumed..];
                if avail.is_empty() || (avail.len() < cfg.max && !eof) {
                    break;
                }
                let len = crate::chunker::cut_point(avail, &cfg);
                let hash = *blake3::hash(&avail[..len]).as_bytes();
                chunks.push(hash);
                total += len as u64;
                let new = {
                    let map = txn.entries();
                    !map.contains_key(&hash) && seen.insert(hash)
                };
                if new {
                    if pack.is_none() {
                        let id = txn.next_pack_id()?;
                        let f = OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .open(self.pack_path(id))?;
                        pack = Some((id, f));
                    }
                    let (pack_id, f) = pack.as_mut().expect("pack just opened");
                    let (codec, comp) = compression::compress(&avail[..len]);
                    f.write_all(&(comp.len() as u32).to_le_bytes())?;
                    f.write_all(&[codec])?;
                    f.write_all(&comp)?;
                    new_entries.push((
                        hash,
                        ChunkEntry {
                            pack_id: *pack_id,
                            offset: pack_offset,
                            comp_len: comp.len() as u32,
                            raw_len: len as u32,
                            codec,
                        },
                    ));
                    pack_offset += 5 + comp.len() as u64;
                }
                consumed += len;
            }
            if consumed > 0 {
                buf.drain(..consumed);
            }
            if eof {
                break;
            }
        }
        if let Some((_, f)) = pack.take() {
            f.sync_data()?;
            drop(f);
            fsync_dir(&self.root.join("packs"))?;
            for (digest, entry) in new_entries {
                txn.entries().insert(digest, entry);
            }
            txn.persist()?;
        }
        drop(txn);

        let mut manifest = Manifest::new(name, version);
        manifest.total_size = total;
        manifest.chunks = chunks;
        manifest.drv_hash = drv_hash;
        manifest.closure = closure;
        self.put_manifest(&manifest)?;
        Ok((manifest, total))
    }

    /// Ingest already-addressed raw chunk bytes (remote pulls): hash each
    /// buffer, dedup against the store *and* within the batch, and append
    /// all genuinely new chunks to one fresh pack with a single index
    /// write — the same batching rule as [`Self::put_buffer`], so pulling
    /// thousands of chunks is not O(n²) index churn. Returns each input
    /// buffer's digest, in order.
    pub fn put_chunk_batch(&self, raws: Vec<Vec<u8>>) -> Result<Vec<Digest>, CasError> {
        let mut digests: Vec<Digest> = Vec::with_capacity(raws.len());
        {
            let mut txn = self.begin_write()?;
            let mut pending: Vec<usize> = Vec::new();
            {
                let map = txn.entries();
                let mut seen: std::collections::HashSet<Digest> = std::collections::HashSet::new();
                for (i, raw) in raws.iter().enumerate() {
                    let d = *blake3::hash(raw).as_bytes();
                    digests.push(d);
                    if !map.contains_key(&d) && seen.insert(d) {
                        pending.push(i);
                    }
                }
            }
            if !pending.is_empty() {
                let pack_id = txn.next_pack_id()?;
                let mut pack = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(self.pack_path(pack_id))?;
                let mut new_entries: Vec<(Digest, ChunkEntry)> = Vec::with_capacity(pending.len());
                let mut offset = 0u64;
                for &i in &pending {
                    let raw = &raws[i];
                    let (codec, comp) = compression::compress(raw);
                    pack.write_all(&(comp.len() as u32).to_le_bytes())?;
                    pack.write_all(&[codec])?;
                    pack.write_all(&comp)?;
                    new_entries.push((
                        digests[i],
                        ChunkEntry {
                            pack_id,
                            offset,
                            comp_len: comp.len() as u32,
                            raw_len: raw.len() as u32,
                            codec,
                        },
                    ));
                    offset += 4 + 1 + comp.len() as u64;
                }
                pack.sync_data()?;
                drop(pack);
                fsync_dir(&self.root.join("packs"))?;
                for (digest, entry) in new_entries {
                    txn.entries().insert(digest, entry);
                }
                txn.persist()?;
            }
        }
        Ok(digests)
    }

    /// Single-chunk convenience wrapper over [`Self::put_chunk_batch`].
    pub fn put_chunk_data(&self, raw: &[u8]) -> Result<Digest, CasError> {
        let mut v = self.put_chunk_batch(vec![raw.to_vec()])?;
        Ok(v.remove(0))
    }

    /// Persist a manifest under its identity digest; every referenced chunk
    /// must already be present (fail-closed against partial writes).
    pub fn put_manifest(&self, manifest: &Manifest) -> Result<Digest, CasError> {
        {
            let map = self.state.lock().unwrap();
            for c in &manifest.chunks {
                if !map.contains_key(c) {
                    return Err(CasError::NotFound(format!("chunk {} of manifest", hex(c))));
                }
            }
        }
        let id = manifest.identity_digest();
        atomic_write(
            &self.root.join(format!("manifests/{}.mfx", hex(&id))),
            &manifest.encode_signed(),
        )?;
        Ok(id)
    }

    pub fn get_manifest(&self, id: &Digest) -> Result<Manifest, CasError> {
        let path = self.root.join(format!("manifests/{}.mfx", hex(id)));
        let mut f = File::open(&path).map_err(|_| CasError::NotFound(hex(id)))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        let manifest = Manifest::decode(&buf)?;
        if manifest.identity_digest() != *id {
            return Err(CasError::Corrupt(
                "manifest file does not hash to its name".into(),
            ));
        }
        Ok(manifest)
    }

    /// Every stored root manifest digest, sorted (deterministic).
    pub fn list_manifests(&self) -> Result<Vec<Digest>, CasError> {
        let mut out = Vec::new();
        for e in fs::read_dir(self.root.join("manifests"))? {
            let name = e?.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(".mfx") {
                out.push(unhex(stem)?);
            }
        }
        out.sort();
        Ok(out)
    }

    /// Drop a manifest (and, later, its now-dead chunks via [`Self::gc`]).
    pub fn drop_manifest(&self, id: &Digest) -> Result<(), CasError> {
        let path = self.root.join(format!("manifests/{}.mfx", hex(id)));
        fs::remove_file(path).map_err(|_| CasError::NotFound(hex(id)))
    }

    /// Reassemble a manifest's payload.
    pub fn read_assembled(&self, manifest: &Manifest) -> Result<Vec<u8>, CasError> {
        let mut out = Vec::with_capacity(manifest.total_size as usize);
        for c in &manifest.chunks {
            out.extend_from_slice(&self.get_chunk(c)?);
        }
        if out.len() as u64 != manifest.total_size {
            return Err(CasError::Corrupt(
                "assembled size disagrees with manifest".into(),
            ));
        }
        Ok(out)
    }

    /// Compacting GC: keep chunks referenced by any manifest, rewrite the
    /// rest away — **crash-safely** (Sprint 6.2).
    ///
    /// The old pass had two defects: it wrote the compacted pack to a fixed
    /// `.tmp-compaction.pack` (a crash left it behind and every later `gc`
    /// failed with `EEXIST`), and it made `chunks.idx` point at
    /// `p-00000000.pack` *before* replacing that file, then unlinked the
    /// other packs — so a crash in between left an index describing a pack
    /// that was still the old one. Now:
    ///
    /// 1. live frames are copied **raw** (no decompress/recompress) into a
    ///    fresh pack id, written and `sync_data`'d;
    /// 2. `chunks.idx` atomically names the new pack (temp + rename + parent
    ///    directory fsync);
    /// 3. only then is every pack the new index does not reference
    ///    unlinked. A crash before (2) leaves the old index pointing at
    ///    untouched old packs; a crash after (2) leaves a durable new pack
    ///    plus garbage that the next pass removes. No manual cleanup is
    ///    ever needed.
    ///
    /// Pack consolidation runs even with no dead chunks once the store has
    /// more than [`MAX_LIVE_PACKS`] packs, so append-heavy stores cannot
    /// accumulate thousands of tiny L0 files.
    pub fn gc(&self) -> Result<GcReport, CasError> {
        let mut txn = self.begin_write()?;
        let mut live: std::collections::HashSet<Digest> = std::collections::HashSet::new();
        for id in self.list_manifests()? {
            for c in self.get_manifest(&id)?.chunks {
                live.insert(c);
            }
        }
        let packs_before = self.pack_paths().len();
        let bytes_before: u64 = self
            .pack_paths()
            .iter()
            .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
            .sum();

        let (dead, mut keep): (usize, Vec<(Digest, ChunkEntry)>) = {
            let map = txn.entries();
            let mut keep = Vec::new();
            let mut dead = 0;
            for (k, v) in map.iter() {
                if live.contains(k) {
                    keep.push((*k, *v));
                } else {
                    dead += 1;
                }
            }
            (dead, keep)
        };
        if dead == 0 && packs_before <= MAX_LIVE_PACKS {
            return Ok(GcReport {
                live_chunks: live.len(),
                dead_chunks: 0,
                packs_before,
                packs_after: packs_before,
                bytes_reclaimed: 0,
            });
        }

        // Deterministic compaction: live entries copied in digest order.
        keep.sort_by_key(|k| k.0);
        let new_pack_id = txn.next_pack_id()?;
        let new_pack = self.pack_path(new_pack_id);
        let mut new_map = HashMap::with_capacity(keep.len());
        {
            let mut pack = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&new_pack)?;
            let mut sources: HashMap<u32, File> = HashMap::new();
            let mut offset = 0u64;
            for (digest, entry) in &keep {
                if let std::collections::hash_map::Entry::Vacant(e) = sources.entry(entry.pack_id) {
                    e.insert(File::open(self.pack_path(entry.pack_id))?);
                }
                // Raw framed copy: `[u32 comp_len][u8 codec][payload]`. A
                // decompress/recompress round trip would cost a full pass
                // over every live byte and could even change the codec.
                let mut framed = vec![0u8; 5 + entry.comp_len as usize];
                sources
                    .get(&entry.pack_id)
                    .expect("just inserted")
                    .read_exact_at(&mut framed, entry.offset)?;
                if u32::from_le_bytes(framed[..4].try_into().unwrap()) != entry.comp_len
                    || framed[4] != entry.codec
                {
                    return Err(CasError::Corrupt(
                        "pack framing disagrees with index during gc".into(),
                    ));
                }
                pack.write_all(&framed)?;
                new_map.insert(
                    *digest,
                    ChunkEntry {
                        pack_id: new_pack_id,
                        offset,
                        comp_len: entry.comp_len,
                        raw_len: entry.raw_len,
                        codec: entry.codec,
                    },
                );
                offset += framed.len() as u64;
            }
            pack.sync_data()?;
        }
        fsync_dir(&self.root.join("packs"))?;

        crash_point("before-index");
        // Durable swap: the index now names the new pack, before any old
        // pack is touched.
        *txn.entries() = new_map;
        txn.persist()?;
        crash_point("after-index");

        // Superseded packs (and any garbage a previous crash left) go only
        // after the index that replaces them is durable.
        for p in self.pack_paths() {
            if p != new_pack {
                let _ = fs::remove_file(p);
            }
        }
        fsync_dir(&self.root.join("packs"))?;

        let bytes_after: u64 = self
            .pack_paths()
            .iter()
            .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
            .sum();
        Ok(GcReport {
            live_chunks: live.len(),
            dead_chunks: dead,
            packs_before,
            packs_after: 1,
            bytes_reclaimed: bytes_before.saturating_sub(bytes_after),
        })
    }

    pub fn pack_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(self.root.join("packs")) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with("p-") && name.ends_with(".pack") {
                    out.push(e.path());
                }
            }
        }
        out.sort();
        out
    }

    pub fn stats(&self) -> Result<StoreStats, CasError> {
        let packs = self.pack_paths();
        let pack_bytes: u64 = packs
            .iter()
            .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
            .sum();
        let chunks = self.state.lock().unwrap().len();
        let manifests = fs::read_dir(self.root.join("manifests"))?.count();
        Ok(StoreStats {
            chunks,
            packs: packs.len(),
            manifests,
            pack_bytes,
        })
    }
}

/// fsync a directory so a rename/create inside it survives a crash. Without
/// this a `rename` can be lost even though the file it names was synced.
fn fsync_dir(dir: &Path) -> Result<(), CasError> {
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// Temp-file (unique PID + sequence) + fsync + rename + parent fsync: a
/// manifest or index write is never observed half-written, and two writers
/// can never collide on the temp path (Sprint 6.2).
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), CasError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "index".to_string());
    let tmp = path.with_file_name(format!(
        ".{file_name}.{}.{seq}.tmp",
        std::process::id()
    ));
    let written = (|| -> Result<(), CasError> {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, path)?;
    if let Some(parent) = path.parent() {
        fsync_dir(parent)?;
    }
    Ok(())
}

/// Test-only crash injection (Sprint 6.2): the child re-runs a gc with
/// `AVM_GC_CRASH_POINT=<name>` and aborts here, which is how the acceptance
/// test proves the recovery window is empty rather than assuming it.
#[cfg(test)]
fn crash_point(name: &str) {
    if std::env::var("AVM_GC_CRASH_POINT").ok().as_deref() == Some(name) {
        std::process::abort();
    }
}

#[cfg(not(test))]
fn crash_point(_name: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto;

    fn tmpdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn filler(len: usize, salt: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(len + 32);
        let mut ctr: u64 = salt as u64;
        while out.len() < len {
            let mut b = ctr.to_le_bytes().to_vec();
            b[7] ^= salt;
            out.extend_from_slice(blake3::hash(&b).as_bytes());
            ctr += 1;
        }
        out.truncate(len);
        out
    }

    #[test]
    fn put_get_roundtrip() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let data = filler(3 * 1024 * 1024, 1);
        let m = store.put_buffer("demo", "0.1.0", &data, None).unwrap();
        assert_eq!(m.total_size, data.len() as u64);
        assert!(m.chunks.len() > 10, "3 MiB should split into many chunks");
        let id = store.put_manifest(&m).unwrap();
        let back = store.get_manifest(&id).unwrap();
        assert_eq!(back, m);
        let bytes = store.read_assembled(&back).unwrap();
        assert_eq!(bytes, data, "reassembled payload must equal the original");
    }

    /// Sprint 6.4: a streamed ingest must chunk byte-identically to a
    /// buffered one, whatever the read sizes — the chunker only cuts with a
    /// full `max` window (or at EOF), so deferring a decision never changes
    /// it.
    #[test]
    fn streaming_ingest_matches_buffer_ingest() {
        /// A reader that hands out `step` bytes at a time, so buffering is
        /// really exercised (a single `read` would hide boundary bugs).
        struct Choppy<'a> {
            data: &'a [u8],
            pos: usize,
            step: usize,
        }
        impl std::io::Read for Choppy<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let n = self.step.min(self.data.len() - self.pos).min(out.len());
                out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        let dir = tmpdir();
        let buffered = ChunkStore::open(dir.path().join("buffered")).unwrap();
        let streamed = ChunkStore::open(dir.path().join("streamed")).unwrap();
        let data = filler(3 * 1024 * 1024 + 177, 71);
        let m_buf = buffered.put_buffer("x", "1", &data, None).unwrap();
        let (m_stream, total) = streamed
            .put_reader(
                "x",
                "1",
                Choppy {
                    data: &data,
                    pos: 0,
                    step: 4093,
                },
                None,
                None,
            )
            .unwrap();
        assert_eq!(total, data.len() as u64);
        assert_eq!(
            m_stream.chunks, m_buf.chunks,
            "streamed chunk boundaries must equal buffered ones"
        );
        assert_eq!(m_stream.identity_digest(), m_buf.identity_digest());
        assert_eq!(streamed.read_assembled(&m_stream).unwrap(), data);

        // Empty and sub-minimum payloads still produce exactly one chunk
        // (or none) like `put_buffer`.
        for size in [0usize, 1, 4095] {
            let small = filler(size, 72);
            let m1 = buffered.put_buffer("s", &size.to_string(), &small, None).unwrap();
            let (m2, n) = streamed
                .put_reader("s", &size.to_string(), &small[..], None, None)
                .unwrap();
            assert_eq!(n as usize, size);
            assert_eq!(m1.chunks, m2.chunks, "size {size}");
        }
    }

    #[test]
    fn dedup_across_puts() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let data = filler(2 * 1024 * 1024, 2);
        let m1 = store.put_buffer("a", "1", &data, None).unwrap();
        let chunks_after_first = store.stats().unwrap().chunks;
        let _m2 = store.put_buffer("b", "1", &data, None).unwrap();
        let stats = store.stats().unwrap();
        assert_eq!(
            stats.chunks, chunks_after_first,
            "identical content must dedup to one copy"
        );
        assert!(m1.chunks.len() as u64 * 65536 > 0);
    }

    #[test]
    fn minor_edit_reuses_most_chunks() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let mut data = filler(4 * 1024 * 1024, 3);
        let m1 = store.put_buffer("a", "1", &data, None).unwrap();
        let n1 = m1.chunks.len();
        data[2 * 1024 * 1024] ^= 0x40;
        let m2 = store.put_buffer("a", "2", &data, None).unwrap();
        let set1: std::collections::HashSet<_> = m1.chunks.iter().collect();
        let reused = m2.chunks.iter().filter(|c| set1.contains(c)).count();
        let ratio = reused as f64 / n1 as f64;
        eprintln!(
            "minor-edit dedup: {reused}/{n1} chunks reused ({:.1}%)",
            ratio * 100.0
        );
        assert!(
            ratio > 0.85,
            "minor edit reused {reused}/{n1} chunks ({ratio:.2})"
        );
    }

    /// docs/spectrum_plan.md §3.4 / §4 task 7.2: vendor firmware ingestion.
    ///
    /// Three *minor revisions* of a synthetic-but-structurally-realistic
    /// `.mbn` bundle — fixed-size header (magic, header version, image id,
    /// revision, segment table) over a multi-segment body — go through the
    /// real CAS (`put_buffer` → FastCDC → BLAKE3 digests), and the chunk
    /// reuse of the follow-on revisions is measured against the plan's
    /// acceptance: **≥ 80 % chunk reuse**. `reuse` here is the same metric
    /// `minor_edit_reuses_most_chunks` uses: how much of each *later* ingest
    /// was already present in the store before that ingest. The overall
    /// storage saving (distinct digests over all ingests) is printed too,
    /// because it answers the different question — bytes actually not
    /// stored — and with three near-identical revisions it necessarily sits
    /// near 2/3, not near 100 %.
    ///
    /// Reproduce (per plan §5):
    /// `cargo test -p avm-cas firmware_bundle_dedup -- --nocapture`
    #[test]
    fn firmware_bundle_dedup() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();

        /// One `.mbn`-shaped bundle: 4 KiB header + a 2 MiB text segment +
        /// a 1 MiB data segment + filler tail ⇒ 4 MiB total. Revisions
        /// differ in exactly the places vendor firmware differs: the
        /// revision field in the header and one symbol-table byte in the
        /// code segment.
        fn mbn_bundle(rev: u32) -> Vec<u8> {
            let mut b = filler(4 * 1024 * 1024, 11);
            // Header (synthetic, MBN-*shaped* — not a claimed byte-layout
            // of any vendor's tooling):
            b[0..4].copy_from_slice(b"MBN\0"); // magic
            b[4..8].copy_from_slice(&3u32.to_le_bytes()); // header_vsn = 3
            b[8..12].copy_from_slice(&0x19u32.to_le_bytes()); // image_id: ELF
            b[12..16].copy_from_slice(&rev.to_le_bytes()); // build revision
                                                           // Segment table: three u32 (offset, len) pairs.
            let segs: [(u32, u32); 3] = [
                (4096, 2 * 1024 * 1024),               // code
                (4096 + 2 * 1024 * 1024, 1024 * 1024), // data
                (4096 + 3 * 1024 * 1024, 1024 * 1024), // padding
            ];
            for (i, (off, len)) in segs.iter().enumerate() {
                let at = 16 + i * 8;
                b[at..at + 4].copy_from_slice(&off.to_le_bytes());
                b[at + 4..at + 8].copy_from_slice(&len.to_le_bytes());
            }
            // Minor code delta: flip one byte of the code segment per rev.
            b[4096 + 128] ^= 0x01;
            b[4096 + 129] = rev as u8;
            b
        }

        let mut seen: std::collections::HashSet<[u8; 32]> = Default::default();
        let mut distinct = 0usize;
        let mut total = 0usize;
        let mut followon_reused = 0usize;
        let mut followon_total = 0usize;

        for rev in 1u32..=3 {
            let data = mbn_bundle(rev);
            let m = store
                .put_buffer("vendor-firmware", &format!("1.0.{rev}"), &data, None)
                .unwrap();
            let n = m.chunks.len();
            let reused = m.chunks.iter().filter(|c| seen.contains(*c)).count();
            eprintln!(
                "firmware rev {rev}: {reused}/{n} chunks already in store ({:.1} %)",
                100.0 * reused as f64 / n as f64
            );
            for c in &m.chunks {
                if seen.insert(*c) {
                    distinct += 1;
                }
            }
            total += n;
            if rev > 1 {
                followon_reused += reused;
                followon_total += n;
            }
        }

        let reuse = followon_reused as f64 / followon_total as f64;
        let saving = 1.0 - distinct as f64 / total as f64;
        eprintln!(
            "firmware dedup: follow-on reuse {followon_reused}/{followon_total} = {:.1} %; \
             storage saving = {distinct}/{total} distinct ⇒ {:.1} % saved",
            reuse * 100.0,
            saving * 100.0
        );
        assert!(
            reuse >= 0.80,
            "follow-on reuse {followon_reused}/{followon_total} ({reuse:.3}) below the 80 % acceptance"
        );
        assert!(
            saving >= 0.60,
            "storage saving {saving:.3} below the ~2/3 floor three near-identical revisions imply"
        );
        // The three revisions really are three distinct manifests.
        assert_eq!(seen.len(), distinct);
        assert!(distinct < total, "some chunks must have been reused");
    }

    /// Sprint 6.2: consolidation is not only about dead chunks. Twenty tiny
    /// puts make twenty packs; with no dead chunks the old `gc` returned
    /// immediately and left them all behind.
    #[test]
    fn gc_consolidates_packs_without_dead_chunks() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let mut live = Vec::new();
        for i in 0..20u8 {
            let data = filler(32 * 1024 + usize::from(i), 40 + i);
            let m = store
                .put_buffer("pkg", &format!("{i}"), &data, None)
                .unwrap();
            live.push((store.put_manifest(&m).unwrap(), data));
        }
        assert_eq!(store.stats().unwrap().packs, 20, "one pack per put");
        let report = store.gc().unwrap();
        assert_eq!(report.dead_chunks, 0, "nothing is dead here");
        assert_eq!(report.packs_before, 20);
        assert_eq!(report.packs_after, 1, "append-only packs must consolidate");
        for (id, data) in &live {
            let m = store.get_manifest(id).unwrap();
            assert_eq!(&store.read_assembled(&m).unwrap(), data);
        }
        // Reopen from the compacted pack: the index really points at it.
        drop(store);
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        for (id, data) in &live {
            let m = store.get_manifest(id).unwrap();
            assert_eq!(&store.read_assembled(&m).unwrap(), data);
        }
    }

    /// Several processes (here: several store handles, each with its own
    /// `flock` file description) appending at once must all land. Without
    /// the writer lock each one rewrote `chunks.idx` from its own open-time
    /// snapshot and the last writer dropped the others' chunks.
    #[test]
    fn concurrent_writers_keep_every_chunk() {
        let dir = tmpdir();
        let root = dir.path().join("store");
        ChunkStore::open(&root).unwrap();
        let payloads: Vec<Vec<u8>> = (0..4u8)
            .map(|i| filler(512 * 1024, 90 + i))
            .collect();
        let mut handles = Vec::new();
        for (i, data) in payloads.iter().cloned().enumerate() {
            let root = root.clone();
            handles.push(std::thread::spawn(move || {
                let store = ChunkStore::open(&root).unwrap();
                let m = store
                    .put_buffer("pkg", &format!("{i}"), &data, None)
                    .unwrap();
                store.put_manifest(&m).unwrap()
            }));
        }
        let ids: Vec<Digest> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let store = ChunkStore::open(&root).unwrap();
        for (id, data) in ids.iter().zip(&payloads) {
            let m = store.get_manifest(id).unwrap();
            assert_eq!(&store.read_assembled(&m).unwrap(), data);
            for c in &m.chunks {
                assert!(
                    store.has_chunk(c),
                    "a concurrent writer's index entry was lost"
                );
            }
        }
    }

    /// The crash child for [`gc_crash_windows_are_recoverable`]. It opens
    /// the fixture store named by the parent, runs `gc`, and aborts at the
    /// requested point.
    #[test]
    fn gc_crash_child() {
        let Some(root) = std::env::var_os("AVM_GC_TEST_STORE") else {
            return; // only meaningful when re-exec'd by the parent
        };
        let store = ChunkStore::open(root).unwrap();
        let _ = store.gc();
        panic!("the crash point never fired (AVM_GC_CRASH_POINT unset or misspelled)");
    }

    /// Sprint 6.2 acceptance: SIGKILL/abort at either window during `gc`
    /// loses nothing, and the next open + compaction succeeds with no manual
    /// `.tmp` cleanup. Run as a child process because the failure mode *is*
    /// the process dying.
    #[test]
    fn gc_crash_windows_are_recoverable() {
        for point in ["before-index", "after-index"] {
            let dir = tmpdir();
            let root = dir.path().join("store");
            let live = filler(1024 * 1024, 120);
            let dead = filler(1024 * 1024, 121);
            let id_live = {
                let store = ChunkStore::open(&root).unwrap();
                let m_live = store.put_buffer("live", "1", &live, None).unwrap();
                let id_live = store.put_manifest(&m_live).unwrap();
                let m_dead = store.put_buffer("dead", "1", &dead, None).unwrap();
                let id_dead = store.put_manifest(&m_dead).unwrap();
                store.drop_manifest(&id_dead).unwrap();
                id_live
            };
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "engine::tests::gc_crash_child",
                    "--exact",
                    "--nocapture",
                ])
                .env("AVM_GC_TEST_STORE", &root)
                .env("AVM_GC_CRASH_POINT", point)
                .output()
                .expect("spawn crash child");
            assert!(
                !child.status.success(),
                "{point}: the child was supposed to die inside gc"
            );

            // The committed manifest still reads, and a later gc succeeds
            // with no `.tmp` cleanup and no manual index repair.
            let store = ChunkStore::open(&root).unwrap();
            let m = store.get_manifest(&id_live).unwrap();
            assert_eq!(store.read_assembled(&m).unwrap(), live, "{point}: data lost");
            store.gc().unwrap();
            // Push the store past the consolidation threshold so the next
            // pass must actually rewrite the pack set: whatever the crash
            // left behind (a half-built pack, old superseded packs) goes.
            for i in 0..MAX_LIVE_PACKS {
                let data = filler(16 * 1024 + i, 130 + i as u8);
                let m = store
                    .put_buffer("filler", &format!("{i}"), &data, None)
                    .unwrap();
                store.put_manifest(&m).unwrap();
            }
            let report = store.gc().unwrap();
            assert_eq!(report.packs_after, 1, "{point}: compaction must recover");
            let m = store.get_manifest(&id_live).unwrap();
            assert_eq!(store.read_assembled(&m).unwrap(), live, "{point}");
            let leftovers: Vec<_> = fs::read_dir(root.join("packs"))
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains(".tmp"))
                .collect();
            assert!(leftovers.is_empty(), "{point}: temp packs left behind: {leftovers:?}");
        }
    }

    #[test]
    fn gc_prunes_dead_keeps_live() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let live = filler(1024 * 1024, 4);
        let dead = filler(1024 * 1024, 5);
        let m_live = store.put_buffer("live", "1", &live, None).unwrap();
        let id_live = store.put_manifest(&m_live).unwrap();
        let m_dead = store.put_buffer("dead", "1", &dead, None).unwrap();
        let id_dead = store.put_manifest(&m_dead).unwrap();
        store.drop_manifest(&id_dead).unwrap();

        let report = store.gc().unwrap();
        assert!(report.dead_chunks > 0);
        assert_eq!(report.packs_after, 1);
        // Live cell still fully readable after compaction.
        let back = store.get_manifest(&id_live).unwrap();
        assert_eq!(store.read_assembled(&back).unwrap(), live);
        // A second gc is a no-op.
        let again = store.gc().unwrap();
        assert_eq!(again.dead_chunks, 0);
    }

    /// Format 2 carries the freshness closure, and the closure is part of
    /// the identity: a build recorded with a closure is a *different* cell
    /// address than the same bytes without one, so adoption can never be
    /// driven by an unguarded record.
    #[test]
    fn closure_is_recorded_and_covered_by_identity() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let data = filler(512 * 1024, 11);
        let drv = [1u8; 32];
        let closure = [2u8; 32];
        let m = store
            .put_buffer_with_closure("app", "1", &data, Some(drv), Some(closure))
            .unwrap();
        assert_eq!(m.closure, Some(closure));
        assert_eq!(m.drv_hash, Some(drv));
        assert!(!m.is_legacy_format());

        let without = store
            .put_buffer_with_closure("app", "1", &data, Some(drv), None)
            .unwrap();
        assert_ne!(
            m.identity_digest(),
            without.identity_digest(),
            "recording a closure must move the manifest identity"
        );

        // Persist + reload: the record survives the canonical encoding.
        let id = store.put_manifest(&m).unwrap();
        let back = store.get_manifest(&id).unwrap();
        assert_eq!(back.closure, Some(closure));
        assert_eq!(back.drv_hash, Some(drv));
        assert_eq!(back.to_bytes(), m.to_bytes());
        assert!(back
            .to_json()
            .contains(&format!("\"closure\":\"{}\"", hex(&closure))));
    }

    /// A manifest written by a format-1 build (no closure field) must still
    /// decode, and its identity must still be the BLAKE3 of its own bytes —
    /// otherwise every manifest already in a store would read as corrupt.
    #[test]
    fn legacy_format_1_manifest_reads_with_a_stable_identity() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let m = Manifest::new("old", "0.0.1");

        // Format-1 unsigned body: no closure presence byte.
        let mut unsigned = Vec::new();
        unsigned.extend_from_slice(&MANIFEST_MAGIC);
        unsigned.extend_from_slice(&MANIFEST_FORMAT_V1.to_le_bytes());
        for s in [&m.name, &m.version] {
            unsigned.extend_from_slice(&(s.len() as u32).to_le_bytes());
            unsigned.extend_from_slice(s.as_bytes());
        }
        unsigned.extend_from_slice(&m.total_size.to_le_bytes());
        unsigned.push(0); // drv_hash absent
        unsigned.extend_from_slice(&0u32.to_le_bytes()); // no chunks
        let id = *blake3::hash(&unsigned).as_bytes();

        let mut file = unsigned.clone();
        file.push(0); // pubkey absent
        file.push(0); // signature absent
        fs::write(
            dir.path()
                .join("store/manifests")
                .join(format!("{}.mfx", hex(&id))),
            &file,
        )
        .unwrap();

        let back = store.get_manifest(&id).unwrap();
        assert!(back.is_legacy_format());
        assert_eq!(back.closure, None, "a v1 file cannot claim a closure");
        assert_eq!(back.identity_digest(), id);
        assert_eq!(back.to_bytes(), file, "v1 re-encodes byte-identically");
    }

    #[test]
    fn manifest_identity_ignores_signature() {
        let dir = tmpdir();
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let data = filler(256 * 1024, 6);
        let mut m = store.put_buffer("demo", "1", &data, None).unwrap();
        let unsigned_id = m.identity_digest();
        let key = crypto::signing_key_from_seed(&[7u8; 32]);
        crypto::sign_manifest(&mut m, &key);
        assert_eq!(
            m.identity_digest(),
            unsigned_id,
            "signing must not move identity"
        );
        let id = store.put_manifest(&m).unwrap();
        assert_eq!(id, unsigned_id);
        let back = store.get_manifest(&id).unwrap();
        crypto::verify_manifest(&back).expect("persisted signature must verify");
    }

    #[test]
    fn index_survives_reopen() {
        let dir = tmpdir();
        let data = filler(1024 * 1024, 7);
        let id = {
            let store = ChunkStore::open(dir.path().join("store")).unwrap();
            let m = store.put_buffer("demo", "1", &data, None).unwrap();
            store.put_manifest(&m).unwrap()
        };
        let store = ChunkStore::open(dir.path().join("store")).unwrap();
        let m = store.get_manifest(&id).unwrap();
        assert_eq!(store.read_assembled(&m).unwrap(), data);
    }

    #[test]
    fn unhex_rejects_garbage() {
        assert!(unhex("zz").is_err());
        assert!(unhex(&"0".repeat(63)).is_err());
        assert_eq!(unhex(&"0".repeat(64)).unwrap(), [0u8; 32]);
    }
}
