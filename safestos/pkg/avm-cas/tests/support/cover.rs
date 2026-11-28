//! Builds unsigned `GAVMCV01` covers for the range tests.
//!
//! `avm-cas` reads covers and never writes one, so a test that needs cover
//! bytes has to produce them. This is the writer's layout
//! (`../graft/crates/graft-avm/src/cover.rs`) reduced to what a fixture needs:
//! zstd records, a sorted index, the Bloom filter the reader checks, and an
//! unsigned trailer. Nothing here is library code — the reader has to parse
//! what the daemon writes, and the only thing this file can prove is that the
//! reader parses a cover built to the specification.

use std::collections::BTreeMap;

const MAGIC: &[u8; 8] = b"GAVMCV01";
const HEADER_LEN: usize = 13;
const RECORD_HEADER_LEN: usize = 9;
const INDEX_ENTRY_LEN: usize = 49;
const CODEC_ZSTD: u8 = 1;
const BITS_PER_HASH: u32 = 10;
const FILTER_K: u8 = 3;

/// Builds one cover at `level` holding `chunks`.
pub fn build(level: u8, chunks: &[&[u8]]) -> Vec<u8> {
    let mut entries: BTreeMap<[u8; 32], Vec<u8>> = BTreeMap::new();
    for chunk in chunks {
        entries.insert(*blake3::hash(chunk).as_bytes(), chunk.to_vec());
    }

    let mut records = Vec::new();
    let mut index = Vec::new();
    for (hash, data) in &entries {
        let stored = zstd::bulk::compress(data, 3).unwrap();
        let offset = (HEADER_LEN + records.len() + RECORD_HEADER_LEN) as u64;
        records.extend_from_slice(&(stored.len() as u32).to_le_bytes());
        records.extend_from_slice(&(data.len() as u32).to_le_bytes());
        records.push(CODEC_ZSTD);
        records.extend_from_slice(&stored);
        index.push((*hash, offset, stored.len() as u32, data.len() as u32));
    }

    let index_offset = (HEADER_LEN + records.len()) as u64;
    let index_len = (index.len() * INDEX_ENTRY_LEN) as u32;
    let filter = filter(entries.keys().copied().collect());
    let filter_offset = index_offset + u64::from(index_len);
    let filter_len = filter.len() as u32;

    let mut hasher = blake3::Hasher::new();
    for (hash, ..) in &index {
        hasher.update(hash);
    }
    let coverage = *hasher.finalize().as_bytes();

    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.push(level);
    out.extend_from_slice(&(index.len() as u32).to_le_bytes());
    out.extend_from_slice(&records);
    for (hash, offset, stored_len, raw_len) in &index {
        out.extend_from_slice(hash);
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&stored_len.to_le_bytes());
        out.extend_from_slice(&raw_len.to_le_bytes());
        out.push(CODEC_ZSTD);
    }
    out.extend_from_slice(&filter);
    out.extend_from_slice(&index_offset.to_le_bytes());
    out.extend_from_slice(&index_len.to_le_bytes());
    out.extend_from_slice(&filter_offset.to_le_bytes());
    out.extend_from_slice(&filter_len.to_le_bytes());
    out.extend_from_slice(&coverage);
    out.extend_from_slice(&[0u8; 64]);
    out.push(0);
    out
}

/// The writer's filter: `k` probes at `blake3(hash || probe) % bit_len`.
fn filter(hashes: Vec<[u8; 32]>) -> Vec<u8> {
    let bit_len = ((hashes.len() as u32) * BITS_PER_HASH)
        .max(64)
        .next_multiple_of(8);
    let mut bits = vec![0u8; bit_len as usize / 8];
    for hash in hashes {
        for probe in 0..FILTER_K {
            let mut hasher = blake3::Hasher::new();
            hasher.update(&hash);
            hasher.update(&[probe]);
            let digest = hasher.finalize();
            let at = u64::from_le_bytes(digest.as_bytes()[..8].try_into().unwrap())
                % u64::from(bit_len);
            bits[(at / 8) as usize] |= 1 << (at % 8);
        }
    }
    let mut out = bit_len.to_le_bytes().to_vec();
    out.push(FILTER_K);
    out.extend_from_slice(&bits);
    out
}
