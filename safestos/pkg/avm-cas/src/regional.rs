//! Consistent-hashing regional pack caches — the "Express" fetch front
//! (`PLAN_avm_pkg.md` Sprint 8.3).
//!
//! Packs and covers are immutable and content-addressed, so a regional cache
//! is just a pack repository that already holds some objects. What a fleet
//! needs above that is a *stable* choice of which region answers for a given
//! object: under a consistent hash, adding or losing a region only reassigns
//! the objects that region owned, so every other region's cache stays warm.
//! That is the property [`Ring`] is tested for, and it is why the ring is
//! built from `blake3(node#replica)` points rather than `hash % n`.
//!
//! ```text
//!                     owner = ring(packs/<id>.pack)
//!   get_object(uri) ─────────────▶ region A        hit  → return
//!                                     │ miss
//!                                     ▼
//!                                  origin ──put_object──▶ region A   (fill)
//! ```
//!
//! A region that *fails* (a transport error, not a miss) is skipped in ring
//! order, so one bad node costs a retry rather than an outage; a region that
//! answers "absent" sends the fetch to the origin instead of a neighbouring
//! region, because a cold owner should be filled rather than shadowed.
//!
//! Fills are best-effort: the origin's bytes are returned whether or not the
//! owning region accepted them, and a refused fill is counted in
//! [`ProxyStats::fill_failures`] rather than raised — a cache that cannot be
//! warmed is a performance problem, not a failed fetch. Everything read
//! through here is still verified: `get_pack` checks the pack parses and names
//! its digest, and the ranged path checks each chunk against the hash it was
//! planned for.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::cover::ChunkSpan;
use crate::engine::{hex, Digest};
use crate::pack::{pack_file_name, Pack, PackHash};
use crate::pack_repo::{FetchPlan, Lookup, PackInfo, PackRepo, PlannedObject};
use crate::CasError;

/// Virtual nodes per region. More points make the distribution tighter and
/// the reassignment on a membership change smaller; 256 keeps the worst node
/// within a few percent of an equal share for realistic fleet sizes.
const VNODES: u32 = 256;

/// The consistent hash ring: one point per virtual node, sorted.
#[derive(Debug, Clone)]
pub struct Ring {
    names: Vec<String>,
    points: Vec<(u64, usize)>,
}

impl Ring {
    /// Builds a ring over `names`. Duplicates are one region, not two.
    pub fn new(names: impl IntoIterator<Item = String>) -> Result<Ring, CasError> {
        let mut seen = HashSet::new();
        let names: Vec<String> = names
            .into_iter()
            .filter(|name| seen.insert(name.clone()))
            .collect();
        if names.is_empty() {
            return Err(CasError::Remote(
                "a regional ring needs at least one region".into(),
            ));
        }
        let mut points = Vec::with_capacity(names.len() * VNODES as usize);
        for (index, name) in names.iter().enumerate() {
            for replica in 0..VNODES {
                points.push((point(&format!("{name}#{replica}")), index));
            }
        }
        points.sort_unstable();
        Ok(Ring { names, points })
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The region owning `key`.
    pub fn owner(&self, key: &str) -> &str {
        &self.names[self.owner_index(key)]
    }

    /// The owning region's index: the first ring point clockwise from the
    /// key's own point.
    pub fn owner_index(&self, key: &str) -> usize {
        let at = self.points.partition_point(|(p, _)| *p < point(key));
        self.points[at % self.points.len()].1
    }

    /// Every region in failover order: the owner first, then clockwise.
    ///
    /// The order is what makes a dead node a retry rather than an outage; it
    /// is not a second choice for a miss, which is why the proxy only walks it
    /// on errors.
    pub fn order(&self, key: &str) -> Vec<usize> {
        let start = {
            let at = self.points.partition_point(|(p, _)| *p < point(key));
            at % self.points.len()
        };
        let mut order = Vec::with_capacity(self.names.len());
        let mut seen = HashSet::new();
        for step in 0..self.points.len() {
            let index = self.points[(start + step) % self.points.len()].1;
            if seen.insert(index) {
                order.push(index);
                if order.len() == self.names.len() {
                    break;
                }
            }
        }
        order
    }

    /// How many distinct regions own at least one of `keys` (a distribution
    /// check, and the reason [`VNODES`] exists).
    pub fn shares(&self, keys: impl IntoIterator<Item = String>) -> Vec<usize> {
        let mut counts = vec![0usize; self.names.len()];
        for key in keys {
            counts[self.owner_index(&key)] += 1;
        }
        counts
    }
}

/// The ring's 64-bit coordinate for a string (`blake3`, first 8 bytes LE).
fn point(text: &str) -> u64 {
    let digest = blake3::hash(text.as_bytes());
    u64::from_le_bytes(digest.as_bytes()[..8].try_into().unwrap())
}

/// What the proxy has answered since it was built.
///
/// `hit_rate` is the fraction answered by a region *without* the origin, so a
/// filled miss counts in the denominator of the pull that caused it and in the
/// numerator of every later pull — which is the number the acceptance
/// criterion ("≥ 99 % byte hit rate across repeated pulls") talks about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProxyStats {
    /// Answered by the owning region.
    pub hits: u64,
    /// Answered by a non-owning region after the owner failed.
    pub fallbacks: u64,
    /// No region had it; the origin answered.
    pub misses: u64,
    /// Origin answers written into the owning region.
    pub fills: u64,
    /// Fills the owning region refused (the fetch still succeeded).
    pub fill_failures: u64,
}

impl ProxyStats {
    pub fn lookups(&self) -> u64 {
        self.hits + self.fallbacks + self.misses
    }

    /// Region-answered lookups over all lookups; `None` before the first one.
    pub fn hit_rate(&self) -> Option<f64> {
        match self.lookups() {
            0 => None,
            total => Some((self.hits + self.fallbacks) as f64 / total as f64),
        }
    }
}

/// A fetch front over regional pack repositories, with `origin` behind them.
pub struct RegionalProxy {
    ring: Ring,
    /// One repository per ring name, in the ring's order.
    regions: Vec<PackRepo>,
    origin: PackRepo,
    stats: Mutex<ProxyStats>,
}

impl RegionalProxy {
    /// `regions` are `(name, repository)` pairs; the names are what the ring
    /// hashes, so they should be stable identifiers (a host or region label),
    /// not indices.
    pub fn new(regions: Vec<(String, PackRepo)>, origin: PackRepo) -> Result<Self, CasError> {
        let ring = Ring::new(regions.iter().map(|(name, _)| name.clone()))?;
        if regions.len() != ring.len() {
            return Err(CasError::Remote(
                "a regional proxy was given two regions with the same name".into(),
            ));
        }
        Ok(RegionalProxy {
            ring,
            regions: regions.into_iter().map(|(_, repo)| repo).collect(),
            origin,
            stats: Mutex::new(ProxyStats::default()),
        })
    }

    pub fn ring(&self) -> &Ring {
        &self.ring
    }

    /// The repository behind the regions: the only party that holds every
    /// object, and the sink a write-through front publishes to.
    pub fn origin(&self) -> &PackRepo {
        &self.origin
    }

    /// The region that answers for `uri`.
    pub fn region_for(&self, uri: &str) -> &str {
        self.ring.owner(uri)
    }

    pub fn stats(&self) -> ProxyStats {
        *self.stats.lock().unwrap()
    }

    /// The plan the origin would answer, with no bytes read: only the origin
    /// knows every object, so the ring cannot plan.
    pub async fn plan_fetch(&self, hashes: &[Digest]) -> Result<FetchPlan, CasError> {
        self.origin.plan_fetch(hashes).await
    }

    /// Which of `hashes` no pack covers, answered by the origin (a region is
    /// a subset of it, so a regional answer could only claim more missing).
    pub async fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        self.origin.lookup(hashes).await
    }

    /// Every pack the origin holds; the regions are a cache of a subset.
    pub async fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        self.origin.pack_ids().await
    }

    /// Reads an object (`packs/<hex>.pack` or `covers/<hex>.cover`) through
    /// the regions, filling the owner from the origin on a miss.
    pub async fn get_object(&self, uri: &str) -> Result<Vec<u8>, CasError> {
        for (rank, index) in self.ring.order(uri).into_iter().enumerate() {
            match self.regions[index].get_object(uri).await {
                Ok(Some(bytes)) => {
                    self.note(rank);
                    return Ok(bytes);
                }
                // A miss is not a reason to ask another region: the owner is
                // the one that should be warm.
                Ok(None) => break,
                // A failure is: the object is still worth asking the next
                // region for before paying the origin.
                Err(_) => continue,
            }
        }
        self.fill(uri).await
    }

    /// Reads one pack, verifying that it parses and names its own digest —
    /// a region cannot answer for a pack with different bytes.
    pub async fn get_pack(&self, id: &PackHash) -> Result<Vec<u8>, CasError> {
        let bytes = self.get_object(&format!("packs/{}", pack_file_name(id))).await?;
        let pack = Pack::open(&bytes)
            .map_err(|e| CasError::Corrupt(format!("pack {}: {e}", hex(id))))?;
        if pack.id() != *id {
            return Err(CasError::Corrupt(format!(
                "pack {}: bytes do not hash to their name",
                hex(id)
            )));
        }
        Ok(bytes)
    }

    /// Plans against the origin — the only party that knows every object — and
    /// fetches the named ranges through the regions.
    ///
    /// A range is read from the owning region inside the object it was planned
    /// in; on a miss the whole object is filled from the origin and the range
    /// is sliced from those verified bytes, so the *next* fetch of anything in
    /// that object is a region hit. Each chunk is checked against the hash it
    /// was planned for, which is also what makes a fill from a region other
    /// than the origin's view safe: a pack's id is the digest of its bytes.
    pub async fn fetch_planned(
        &self,
        hashes: &[Digest],
    ) -> Result<(HashMap<Digest, Vec<u8>>, Vec<Digest>), CasError> {
        let plan = self.origin.plan_fetch(hashes).await?;
        let wanted = plan.objects.iter().map(|object| object.ranges.len()).sum();
        let mut chunks = HashMap::with_capacity(wanted);
        for object in &plan.objects {
            for range in &object.ranges {
                let stored = self.read_span(object, &range.span).await?;
                let bytes = range.span.decode(&stored)?;
                let found = *blake3::hash(&bytes).as_bytes();
                if found != range.hash {
                    return Err(CasError::Corrupt(format!(
                        "{}: range {} hashes to {}, the plan wanted {}",
                        object.uri,
                        range.span.range_header(),
                        hex(&found),
                        hex(&range.hash)
                    )));
                }
                chunks.insert(range.hash, bytes);
            }
        }
        Ok((chunks, plan.missing))
    }

    async fn read_span(
        &self,
        object: &PlannedObject,
        span: &ChunkSpan,
    ) -> Result<Vec<u8>, CasError> {
        for (rank, index) in self.ring.order(&object.uri).into_iter().enumerate() {
            match self.regions[index].get_range(&object.uri, span).await {
                Ok(bytes) => {
                    self.note(rank);
                    return Ok(bytes);
                }
                Err(CasError::NotFound(_)) => break,
                Err(_) => continue,
            }
        }
        let bytes = self.fill(&object.uri).await?;
        let start = usize::try_from(span.offset)
            .map_err(|_| CasError::Corrupt(format!("{}: offset is not addressable", object.uri)))?;
        let end = start + span.stored_len as usize;
        if end > bytes.len() {
            return Err(CasError::Corrupt(format!(
                "{}: range {} is outside the {}-byte object",
                object.uri,
                span.range_header(),
                bytes.len()
            )));
        }
        Ok(bytes[start..end].to_vec())
    }

    /// Reads `uri` from the origin and writes it into the owning region.
    ///
    /// The fill is best-effort by design: the bytes are returned either way,
    /// and a refused fill is counted, because a cold cache must not turn into
    /// a failed fetch — but it must not disappear from the numbers either.
    async fn fill(&self, uri: &str) -> Result<Vec<u8>, CasError> {
        let bytes = self.origin.get_object(uri).await?.ok_or_else(|| {
            CasError::NotFound(format!("{uri}: in no region and not in the origin"))
        })?;
        self.with_stats(|stats| stats.misses += 1);
        let owner = self.ring.owner_index(uri);
        match self.regions[owner].put_object(uri, &bytes).await {
            Ok(()) => self.with_stats(|stats| stats.fills += 1),
            Err(_) => self.with_stats(|stats| stats.fill_failures += 1),
        }
        Ok(bytes)
    }

    fn note(&self, rank: usize) {
        self.with_stats(|stats| {
            if rank == 0 {
                stats.hits += 1;
            } else {
                stats.fallbacks += 1;
            }
        });
    }

    fn with_stats(&self, update: impl FnOnce(&mut ProxyStats)) {
        update(&mut self.stats.lock().unwrap());
    }
}
