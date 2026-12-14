//! The pack repository a sync talks to (PLAN_avm_pkg.md Sprint 7.3).
//!
//! One repository layout serves every locator — a directory (`fs:`), an
//! HTTP/2/3 endpoint, or an S3 bucket (`s3:`):
//!
//! ```text
//! packs/<pack-id>.pack        immutable L0 pack (see `pack.rs`)
//! manifests/<manifest-id>     canonical manifest bytes
//! derivations/<drv-id>        hex manifest id, the L3 index entry
//! index/<name>/<manifest-id>  empty object: a package name's published
//!                             manifests, so a dependency can be resolved by
//!                             the slot name a package's `dep_dirs` names
//! ```
//!
//! A push builds one pack from the chunks the repository does not already
//! cover, uploads only that pack, then the manifest and its derivation
//! entry. A pull asks which packs cover the chunk set it needs and downloads
//! only those. Neither direction copies the local store: packs are
//! content-addressed, so an existing pack is reused rather than re-uploaded.
//!
//! Wire protocol (HTTP; `--ca-file` pins a private CA):
//!
//! ```text
//! HEAD   /packs/<64-hex>                 -> 200 present | 404 absent
//! PUT    /packs/<64-hex>  <pack bytes>   -> 201 stored | 409 id mismatch
//! GET    /packs/<64-hex>                 -> 200 <pack bytes> | 404
//! GET    /packs/<64-hex>  Range: bytes=… -> 206 + Content-Range | 416
//! GET    /packs                          -> 200 {"packs":[{"id":hex,"chunks":N}]}
//! POST   /packs/lookup {"hashes":[]}     -> 200 {"missing":[],"packs":[]}
//! POST   /packs/plan   {"hashes":[]}     -> 200 {"objects":[{kind,id,level,uri,
//!                                              ranges:[{hash,offset,stored_len,
//!                                              raw_len,codec}]}],"missing":[]}
//! HEAD/PUT/GET  /manifests/<64-hex>
//! HEAD/PUT/GET  /derivations/<64-hex>
//! POST   /derivations/lookup {"derivations":[]}
//!                                        -> 200 {"manifests": {hex: id|null}}
//! PUT    /index/<name>/<64-hex>          -> 201 recorded
//! GET    /index/<name>                   -> 200 {"manifests":[hex]}
//! ```
//!
//! `POST /packs/lookup` is answered by the repository, not guessed by the
//! client: only a repository that has read its own packs can say which ones
//! cover a chunk set, and the answer is what keeps a pull from downloading
//! packs it cannot use.
//!
//! `POST /packs/plan` answers the same question with byte ranges (Sprint
//! 8.3): each wanted chunk is attributed to one object — a compacted cover in
//! preference to an L0 pack — and to the offset and length its index records.
//! The client then reads exactly those bytes with `Range` requests, one per
//! chunk, and verifies each against its digest; [`crate::cover`] reads the
//! covers those plans point into. Those requests are bounded-concurrency and
//! multiplexed over the one HTTP/2 connection the plan opened
//! ([`PackRepo::fetch_plan_with`]), so a plan costs one round trip's latency
//! rather than one per chunk.
//!
//! `s3://<bucket>/<prefix>` is the same layout as objects (`packs/<id>.pack`,
//! `manifests/<id>`, `derivations/<id>`), every request signed with SigV4
//! (see [`crate::sigv4`]). A lookup there reads a pack's sorted index with two
//! range requests — the trailer, then the index it names — so deciding what to
//! fetch never downloads pack bodies.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cover::{ChunkSpan, Cover, COVER_EXTENSION};
use crate::engine::{hex, unhex, Digest, Manifest};
use crate::pack::{pack_file_name, Pack, PackHash, PACK_INDEX_ENTRY_LEN, PACK_TRAILER_LEN};
use crate::sigv4::{self, EMPTY_SHA256};
use crate::CasError;
use futures::stream::{self, StreamExt};

/// Which packs a repository would need to serve a chunk set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lookup {
    /// Chunks no stored pack covers.
    pub missing: Vec<Digest>,
    /// Packs covering at least one wanted chunk, sorted by id.
    pub packs: Vec<PackHash>,
}

/// One stored pack, as a repository lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackInfo {
    pub id: PackHash,
    pub chunks: usize,
}

/// One chunk in a fetch plan: the digest asked for, and the byte range the
/// object's own index says holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedRange {
    pub hash: Digest,
    pub span: ChunkSpan,
}

/// Which kind of object a plan points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// An immutable L0 pack (`packs/<hex>.pack`).
    Pack,
    /// A compacted cover (`covers/<hex>.cover`).
    Cover,
}

impl ObjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ObjectKind::Pack => "pack",
            ObjectKind::Cover => "cover",
        }
    }
}

/// One object a fetch plan needs, with the ranges wanted from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedObject {
    pub kind: ObjectKind,
    pub id: PackHash,
    /// The compaction level that made this the choice: 0 for an L0 pack.
    pub level: u8,
    /// The repository-relative path the ranges are read from.
    pub uri: String,
    pub ranges: Vec<PlannedRange>,
}

/// How many planned ranges [`PackRepo::fetch_plan`] keeps in flight at once by
/// default. A plan is range-addressable, so the ranges do not have to be read
/// one after another — and over HTTP/2 or HTTP/3 they are multiplexed as
/// concurrent streams on the one connection the client already opened.
pub const RANGE_CONCURRENCY: usize = 8;

/// A level-aware fetch plan: the fewest objects that cover the wanted
/// hashes, deepest level first, and the hashes nothing holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchPlan {
    pub objects: Vec<PlannedObject>,
    pub missing: Vec<Digest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HttpProtocol {
    /// HTTP/1.1 or negotiated HTTP/2 over TLS; cleartext upgrades when offered.
    Auto,
    /// Cleartext HTTP/2 prior knowledge (`http2:`/`h2c:`).
    H2c,
    /// HTTP/3 over QUIC (`quic:`/`h3:`).
    H3,
}

/// A pack repository reached through one locator scheme.
pub struct PackRepo {
    backend: Backend,
    label: String,
}

impl std::fmt::Debug for PackRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackRepo")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

enum Backend {
    Fs(FsStore),
    Http(HttpStore),
    S3(S3Store),
}

/// Explicit S3 configuration. The `s3://bucket/prefix` locator derives this
/// from the environment; naming it directly lets a test (or a caller with its
/// own credential source) build the same backend without touching process
/// environment variables.
#[derive(Clone)]
pub struct S3Config {
    pub bucket: String,
    /// Key prefix, without leading or trailing `/`; empty for the bucket root.
    pub prefix: String,
    pub region: String,
    /// Overrides the default `https://s3.<region>.amazonaws.com` endpoint
    /// (`AWS_ENDPOINT_URL`/`AWS_ENDPOINT_URL_S3`), for a regional or
    /// S3-compatible server.
    pub endpoint: Option<String>,
    /// Address objects as `/<bucket>/<key>` (MinIO, Ceph, a mock) instead of
    /// `<bucket>.<host>/<key>`. Forced on when `endpoint` is set.
    pub path_style: bool,
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("region", &self.region)
            .field("endpoint", &self.endpoint)
            .field("path_style", &self.path_style)
            .field("access_key", &self.access_key)
            .field("secret_key", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl S3Config {
    /// The configuration `s3://<bucket>/<prefix>` takes from the environment.
    ///
    /// Missing credentials are a named refusal, not a silent anonymous
    /// request: S3 answers an unsigned or half-signed request with 403 at
    /// every object, which would surface far from its cause.
    pub fn from_env(bucket: &str, prefix: &str) -> Result<S3Config, CasError> {
        s3_config_from_env(bucket, prefix, |name| std::env::var(name).ok())
    }
}

fn s3_config_from_env(
    bucket: &str,
    prefix: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Result<S3Config, CasError> {
    if bucket.is_empty() {
        return Err(CasError::Remote(
            "s3: needs a bucket (`s3://<bucket>/<prefix>`)".into(),
        ));
    }
    let access_key = env("AWS_ACCESS_KEY_ID").ok_or_else(|| {
        CasError::Remote(
            "s3: no credentials: set AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY \
             (AWS_SESSION_TOKEN for a temporary credential)"
                .into(),
        )
    })?;
    let secret_key = env("AWS_SECRET_ACCESS_KEY").ok_or_else(|| {
        CasError::Remote("s3: AWS_ACCESS_KEY_ID is set but AWS_SECRET_ACCESS_KEY is not".into())
    })?;
    let region = env("AWS_REGION")
        .or_else(|| env("AWS_DEFAULT_REGION"))
        .unwrap_or_else(|| "us-east-1".to_string());
    let endpoint = env("AWS_ENDPOINT_URL_S3").or_else(|| env("AWS_ENDPOINT_URL"));
    let path_style = endpoint.is_some()
        || matches!(
            env("AWS_S3_FORCE_PATH_STYLE").as_deref(),
            Some("1" | "true" | "TRUE" | "yes")
        );
    Ok(S3Config {
        bucket: bucket.to_string(),
        prefix: prefix.trim_matches('/').to_string(),
        region,
        endpoint,
        path_style,
        access_key,
        secret_key,
        session_token: env("AWS_SESSION_TOKEN").or_else(|| env("AWS_SECURITY_TOKEN")),
    })
}

struct S3Store {
    client: reqwest::Client,
    /// `scheme://host[:port]`, no path.
    endpoint: url::Url,
    config: S3Config,
}

struct FsStore {
    root: PathBuf,
}

struct HttpStore {
    base: url::Url,
    protocol: HttpProtocol,
    client: Option<reqwest::Client>,
    roots: Option<Arc<rustls::RootCertStore>>,
    /// `https-static:` — a public bucket served by object storage, with no
    /// cache daemon behind it (§3.4). Every read is a plain unauthenticated
    /// `GET` (with `Range`), the pack list is the published
    /// `packs/index.json`, and anything that would need a daemon to answer
    /// (`/packs/plan`, a write) is refused by name instead of guessed at.
    static_read: bool,
    token: Option<String>,
    /// The open HTTP/3 session, if one has been established. A QUIC handshake
    /// is far more expensive than an h2 connection setup, so it is done once
    /// and every request afterwards opens a stream on it.
    h3: futures::lock::Mutex<Option<Arc<H3Session>>>,
}

/// One multiplexed HTTP/3 session: the QUIC endpoint, its connection, and the
/// handle that opens request streams on it.
///
/// The client used to build an endpoint, handshake and driver task per
/// *request*, so a plan's ranges paid one QUIC handshake each and the
/// transport could not multiplex at all. A session is established once; each
/// request clones the `SendRequest`, and h3 opens one bidirectional stream
/// per clone on the same connection.
struct H3Session {
    /// Owns the UDP socket: the connection is only usable while it lives.
    _endpoint: h3_quinn::quinn::Endpoint,
    /// Kept so a session that has died is noticed before a request is sent
    /// into it rather than after it fails.
    connection: h3_quinn::quinn::Connection,
    send: h3::client::SendRequest<h3_quinn::OpenStreams, bytes::Bytes>,
    driver: tokio::task::JoinHandle<()>,
}

impl Drop for H3Session {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

impl PackRepo {
    /// Open `fs:<dir>`, `http://`, `https://`, `https-static://`,
    /// `http2://`, `h2c://`, `quic://`, `h3://`, `https+quic://` or
    /// `s3://<bucket>/<prefix>`.
    ///
    /// `https-static:` is a read-only public bucket (§3.4): plain `GET`s with
    /// `Range`, the pack list from `packs/index.json`, no daemon to ask for a
    /// plan and no way to write.
    ///
    /// `s3:` takes its region and credentials from the environment (see
    /// [`S3Config::from_env`]); a missing credential is refused by name.
    pub fn open(spec: &str) -> Result<PackRepo, CasError> {
        Self::open_with_ca(spec, None)
    }

    /// An S3 repository from explicit configuration rather than the
    /// environment (`s3:` locators and tests both end up here).
    pub fn s3(config: S3Config, ca_file: Option<&Path>) -> Result<PackRepo, CasError> {
        let store = S3Store::new(config, ca_file)?;
        let label = store.label();
        Ok(PackRepo {
            backend: Backend::S3(store),
            label,
        })
    }

    /// Open a repository, adding a PEM certificate authority for HTTPS or
    /// QUIC (a private CA or a test certificate).
    pub fn open_with_ca(spec: &str, ca_file: Option<&Path>) -> Result<PackRepo, CasError> {
        if let Some(root) = spec.strip_prefix("fs:") {
            if root.is_empty() {
                return Err(CasError::Remote("fs: needs a directory".into()));
            }
            return Ok(PackRepo {
                backend: Backend::Fs(FsStore {
                    root: PathBuf::from(root),
                }),
                label: format!("fs:{root}"),
            });
        }
        if let Some(rest) = spec.strip_prefix("s3://") {
            let (bucket, prefix) = match rest.split_once('/') {
                Some((bucket, prefix)) => (bucket, prefix),
                None => (rest, ""),
            };
            let config = S3Config::from_env(bucket, prefix)?;
            return Self::s3(config, ca_file);
        }
        let Some(store) = HttpStore::parse(spec, ca_file)? else {
            return Err(CasError::Remote(format!(
                "unsupported pack repository `{spec}` (want fs:, http://, https://, \
                 https-static://, http2:, quic: or h3:)"
            )));
        };
        let label = store.label();
        Ok(PackRepo {
            backend: Backend::Http(store),
            label,
        })
    }

    /// Authenticate every request with `Authorization: Bearer <token>`.
    /// An S3 backend is unaffected: its credential *is* the SigV4 signature.
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        if let Backend::Http(store) = &mut self.backend {
            store.token = Some(token.into());
        }
        self
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn is_fs(&self) -> bool {
        matches!(self.backend, Backend::Fs(_))
    }

    pub fn is_s3(&self) -> bool {
        matches!(self.backend, Backend::S3(_))
    }

    /// Which packs cover `hashes`, and which chunks none does.
    pub async fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.lookup(hashes),
            Backend::Http(store) => store.lookup(hashes).await,
            Backend::S3(store) => store.lookup(hashes).await,
        }
    }

    /// A fetch plan: for each wanted chunk, the object that holds it and the
    /// exact byte range of that chunk (`PLAN_avm_pkg.md` Sprint 8.3).
    ///
    /// `http:`/`https:`/`http2:`/`h3:` ask the repository (`POST
    /// /packs/plan`), which is the only party that has read its own covers;
    /// `fs:` computes the same plan locally over its `covers/` and `packs/`
    /// directories. `s3:` has no plan endpoint and refuses by name rather
    /// than guessing — its ranges can still be read by [`Self::fetch_plan`]
    /// once a plan exists.
    pub async fn plan_fetch(&self, hashes: &[Digest]) -> Result<FetchPlan, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.plan_fetch(hashes),
            Backend::Http(store) => store.plan_fetch(hashes).await,
            Backend::S3(_) => Err(CasError::Remote(
                "s3: has no /packs/plan; ask the repository's HTTP endpoint for a plan".into(),
            )),
        }
    }

    /// Fetches the ranges a plan names — one `Range` request per range — and
    /// returns the chunks by digest.
    ///
    /// The ranges are read [`RANGE_CONCURRENCY`] at a time (see
    /// [`Self::fetch_plan_with`]).
    ///
    /// Every chunk is checked against the hash it was planned for: a range
    /// that decodes to the wrong bytes, or to the wrong length, is a corrupt
    /// answer rather than a silent substitution. That check is what makes the
    /// plan advisory: the object's bytes are the authority.
    pub async fn fetch_plan(&self, plan: &FetchPlan) -> Result<HashMap<Digest, Vec<u8>>, CasError> {
        self.fetch_plan_with(plan, RANGE_CONCURRENCY).await
    }

    /// Fetches a plan's ranges with at most `concurrency` of them in flight.
    ///
    /// Over `http2:`/`h2c:` this is what makes the plan pay off: `reqwest`
    /// pools one HTTP/2 connection per origin, so concurrent `Range` requests
    /// become concurrent *streams* rather than concurrent connections, and
    /// the whole plan costs one round trip's latency instead of one per
    /// chunk. `https://` gets HTTP/2 when its ALPN negotiation yields it.
    /// `h3:` does the same thing one layer down: a single QUIC session is
    /// kept in the store and every range opens its own stream on it, so a
    /// plan does not pay a handshake per chunk. The `fs:` store reads on the
    /// calling thread and `s3:` is one signed request per range (left
    /// sequential here, unmeasured), so for both `concurrency` is a ceiling
    /// that is not raised — it is a ceiling, not a promise.
    ///
    /// The first failure aborts the fetch: the ranges still in flight are
    /// dropped (cancelling their streams), because a chunk that cannot be
    /// read with its digest intact must not be stored as if it had been.
    pub async fn fetch_plan_with(
        &self,
        plan: &FetchPlan,
        concurrency: usize,
    ) -> Result<HashMap<Digest, Vec<u8>>, CasError> {
        let wanted = plan.objects.iter().map(|object| object.ranges.len()).sum();
        let mut out = HashMap::with_capacity(wanted);
        let mut planned: Vec<(&PlannedObject, &PlannedRange)> = Vec::with_capacity(wanted);
        for object in &plan.objects {
            for range in &object.ranges {
                planned.push((object, range));
            }
        }
        let lanes = self.range_lanes(concurrency);
        let mut reads = stream::iter(planned)
            .map(|(object, range)| async move {
                let stored = self.get_range(&object.uri, &range.span).await?;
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
                Ok((range.hash, bytes))
            })
            .buffer_unordered(lanes);
        while let Some(result) = reads.next().await {
            let (hash, bytes) = result?;
            out.insert(hash, bytes);
        }
        Ok(out)
    }

    /// How many ranges may be in flight at once.
    ///
    /// Both HTTP endpoints multiplex them as streams on one connection —
    /// `reqwest`'s pooled HTTP/2 connection, or the cached HTTP/3 session — so
    /// more than one is a real saving. The `fs:` store reads inline on the
    /// calling thread and `s3:` was not measured, so those stay at one lane.
    fn range_lanes(&self, concurrency: usize) -> usize {
        match &self.backend {
            Backend::Http(_) => concurrency.max(1),
            _ => 1,
        }
    }

    /// Plan and fetch in one call: the chunks the repository can supply, and
    /// the hashes it cannot.
    pub async fn fetch_planned(
        &self,
        hashes: &[Digest],
    ) -> Result<(HashMap<Digest, Vec<u8>>, Vec<Digest>), CasError> {
        let plan = self.plan_fetch(hashes).await?;
        let chunks = self.fetch_plan(&plan).await?;
        Ok((chunks, plan.missing))
    }

    /// Every pack the repository holds.
    pub async fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.pack_ids(),
            Backend::Http(store) => store.pack_ids().await,
            Backend::S3(store) => store.pack_ids().await,
        }
    }

    /// Store an immutable pack. Returns its id. Storing an existing id is a
    /// no-op (the bytes are the id, so there is nothing to replace).
    pub async fn put_pack(&self, bytes: &[u8]) -> Result<PackHash, CasError> {
        let id = *blake3::hash(bytes).as_bytes();
        let pack = Pack::open(bytes).map_err(|e| CasError::Corrupt(format!("not a pack: {e}")))?;
        if pack.id() != id {
            return Err(CasError::Corrupt("pack id is not its digest".into()));
        }
        match &self.backend {
            Backend::Fs(store) => store.put("packs", &pack_file_name(&id), bytes)?,
            Backend::Http(store) => {
                store
                    .request(reqwest::Method::PUT, &store.pack_key(&id), bytes)
                    .await?;
            }
            Backend::S3(store) => store.put("packs", &pack_file_name(&id), bytes).await?,
        }
        Ok(id)
    }

    /// Read one pack's bytes.
    pub async fn get_pack(&self, id: &PackHash) -> Result<Vec<u8>, CasError> {
        let body = match &self.backend {
            Backend::Fs(store) => store.get("packs", &pack_file_name(id))?,
            Backend::Http(store) => store
                .request(reqwest::Method::GET, &store.pack_key(id), &[])
                .await?
                .ok_or_else(|| CasError::NotFound(format!("pack {}", hex(id))))?,
            Backend::S3(store) => store
                .get("packs", &pack_file_name(id))
                .await?
                .ok_or_else(|| CasError::NotFound(format!("pack {}", hex(id))))?,
        };
        if *blake3::hash(&body).as_bytes() != *id {
            return Err(CasError::Corrupt(format!(
                "remote pack {} does not hash to its name",
                hex(id)
            )));
        }
        Ok(body)
    }

    /// Read an object at a repository-relative `uri` (`packs/<hex>.pack` or
    /// `covers/<hex>.cover`), or `None` when the repository does not hold it.
    ///
    /// This is the object-level call the regional proxy routes: it names the
    /// object the plan named, not a kind and a digest.
    pub async fn get_object(&self, uri: &str) -> Result<Option<Vec<u8>>, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.get_uri(uri),
            Backend::Http(store) => store.request(reqwest::Method::GET, uri, &[]).await,
            Backend::S3(store) => {
                let (status, body, _) = store.request(reqwest::Method::GET, uri, &[], &[]).await?;
                match status {
                    200..=299 => Ok(Some(body)),
                    404 => Ok(None),
                    _ => Err(CasError::Remote(format!(
                        "s3: GET {uri}: HTTP {status}{}",
                        error_body(&body)
                    ))),
                }
            }
        }
    }

    /// Store an object at a repository-relative `uri`, after checking it
    /// against its own format and name.
    ///
    /// Only the immutable pack and cover forms are accepted, and the bytes
    /// must hash to the id in `uri`: this is what a cache fill calls, and a
    /// filled object becomes another client's hit, so the verification cannot
    /// be the caller's goodwill.
    pub async fn put_object(&self, uri: &str, bytes: &[u8]) -> Result<(), CasError> {
        let (kind, name) = uri
            .split_once('/')
            .filter(|(_, name)| !name.is_empty() && !name.contains('/'))
            .ok_or_else(|| CasError::Remote(format!("{uri}: not a repository path")))?;
        let stem = match kind {
            "packs" => name
                .strip_suffix(".pack")
                .ok_or_else(|| CasError::Remote(format!("{uri}: a pack is `<hex>.pack`")))?,
            "covers" => name
                .strip_suffix(".cover")
                .ok_or_else(|| CasError::Remote(format!("{uri}: a cover is `<hex>.cover`")))?,
            other => {
                return Err(CasError::Remote(format!(
                    "{uri}: only packs and covers can be stored by uri, not {other}"
                )))
            }
        };
        let id = unhex(stem)?;
        if *blake3::hash(bytes).as_bytes() != id {
            return Err(CasError::Corrupt(format!(
                "{uri}: bytes do not hash to the id they are stored under"
            )));
        }
        match kind {
            "packs" => {
                Pack::open(bytes)
                    .map_err(|e| CasError::Corrupt(format!("{uri}: not a pack: {e}")))?;
            }
            _ => {
                Cover::open(bytes)
                    .map_err(|e| CasError::Corrupt(format!("{uri}: not a cover: {e}")))?;
            }
        }
        match &self.backend {
            Backend::Fs(store) => store.put(kind, name, bytes),
            Backend::Http(store) => {
                store.request(reqwest::Method::PUT, uri, bytes).await?;
                Ok(())
            }
            Backend::S3(store) => store.put(kind, name, bytes).await,
        }
    }

    /// Read one object's byte range, over `Range` on HTTP and S3 and from the
    /// file on disk.
    pub async fn get_range(&self, uri: &str, span: &ChunkSpan) -> Result<Vec<u8>, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.read_range(uri, span),
            Backend::Http(store) => store.read_range(uri, span).await,
            Backend::S3(store) => store.read_range(uri, span).await,
        }
    }

    /// Store a manifest's canonical bytes under its identity digest.
    pub async fn put_manifest(&self, id: &Digest, bytes: &[u8]) -> Result<(), CasError> {
        // A manifest is addressed by its *identity* digest (the unsigned
        // encoding), not by the digest of its stored bytes: the signature
        // field is not part of the identity.
        let parsed = Manifest::from_bytes(bytes)
            .map_err(|e| CasError::Corrupt(format!("manifest undecodable: {e}")))?;
        if parsed.identity_digest() != *id {
            return Err(CasError::Corrupt(
                "manifest bytes do not hash to their identity digest".into(),
            ));
        }
        match &self.backend {
            Backend::Fs(store) => store.put("manifests", &hex(id), bytes),
            Backend::Http(store) => {
                store
                    .request(
                        reqwest::Method::PUT,
                        &format!("manifests/{}", hex(id)),
                        bytes,
                    )
                    .await?;
                Ok(())
            }
            Backend::S3(store) => store.put("manifests", &hex(id), bytes).await,
        }
    }

    /// Read a manifest's canonical bytes.
    pub async fn get_manifest(&self, id: &Digest) -> Result<Vec<u8>, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.get("manifests", &hex(id)),
            Backend::Http(store) => store
                .request(reqwest::Method::GET, &format!("manifests/{}", hex(id)), &[])
                .await?
                .ok_or_else(|| CasError::NotFound(hex(id))),
            Backend::S3(store) => store
                .get("manifests", &hex(id))
                .await?
                .ok_or_else(|| CasError::NotFound(hex(id))),
        }
    }

    /// Record `drv -> manifest` (written after the manifest lands, so a
    /// half-finished push never advertises a missing manifest).
    pub async fn put_derivation(&self, drv: &Digest, manifest: &Digest) -> Result<(), CasError> {
        match &self.backend {
            Backend::Fs(store) => store.put("derivations", &hex(drv), hex(manifest).as_bytes()),
            Backend::Http(store) => {
                store
                    .request(
                        reqwest::Method::PUT,
                        &format!("derivations/{}", hex(drv)),
                        hex(manifest).as_bytes(),
                    )
                    .await?;
                Ok(())
            }
            Backend::S3(store) => {
                store
                    .put("derivations", &hex(drv), hex(manifest).as_bytes())
                    .await
            }
        }
    }

    /// Publish `manifest` under `name` in the repository's name index.
    ///
    /// The entry is its own empty object (`index/<name>/<hex>`), so publishing
    /// is idempotent and needs no read-modify-write: two pushes of the same
    /// name cannot lose each other's entry, and a name with two versions is a
    /// list the resolver can disambiguate by the slot each archive names.
    pub async fn put_name_index(&self, name: &str, manifest: &Digest) -> Result<(), CasError> {
        let kind = name_index_kind(name)?;
        match &self.backend {
            Backend::Fs(store) => store.put(&kind, &hex(manifest), b""),
            Backend::Http(store) => {
                store
                    .request(
                        reqwest::Method::PUT,
                        &format!("{kind}/{}", hex(manifest)),
                        b"",
                    )
                    .await?;
                Ok(())
            }
            Backend::S3(store) => store.put(&kind, &hex(manifest), b"").await,
        }
    }

    /// Every manifest id published under `name`.
    ///
    /// An empty list is "this repository has no such name", which is what a
    /// dependency resolver reports; a repository that cannot answer at all is
    /// an error, never an empty list (that would read as "no such package").
    pub async fn lookup_name(&self, name: &str) -> Result<Vec<Digest>, CasError> {
        let kind = name_index_kind(name)?;
        let entries: Vec<String> = match &self.backend {
            Backend::Fs(store) => {
                let mut out = Vec::new();
                match std::fs::read_dir(store.root.join(&kind)) {
                    Ok(entries) => {
                        for entry in entries {
                            out.push(entry?.file_name().to_string_lossy().into_owned());
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(CasError::Io(e)),
                }
                out
            }
            Backend::Http(store) => store.lookup_name(&kind).await?,
            Backend::S3(store) => store
                .list_keys(&kind)
                .await?
                .into_iter()
                .map(|(name, _)| name)
                .collect(),
        };
        let mut out = entries
            .iter()
            .map(|entry| unhex(entry.trim()))
            .collect::<Result<Vec<_>, _>>()?;
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// Which manifest, if any, was built for each derivation — one batched
    /// round-trip for a whole plan on HTTP.
    pub async fn lookup_derivations(
        &self,
        drvs: &[Digest],
    ) -> Result<HashMap<Digest, Option<Digest>>, CasError> {
        match &self.backend {
            Backend::Fs(store) => {
                let mut out = HashMap::with_capacity(drvs.len());
                for drv in drvs {
                    let found = match store.get("derivations", &hex(drv)) {
                        Ok(bytes) => Some(unhex(String::from_utf8_lossy(&bytes).trim())?),
                        Err(CasError::NotFound(_)) => None,
                        Err(e) => return Err(e),
                    };
                    out.insert(*drv, found);
                }
                Ok(out)
            }
            Backend::Http(store) => store.lookup_derivations(drvs).await,
            Backend::S3(store) => {
                // No batched object GET: one signed request per derivation.
                let mut out = HashMap::with_capacity(drvs.len());
                for drv in drvs {
                    let found = match store.get("derivations", &hex(drv)).await? {
                        Some(bytes) => Some(unhex(String::from_utf8_lossy(&bytes).trim())?),
                        None => None,
                    };
                    out.insert(*drv, found);
                }
                Ok(out)
            }
        }
    }
}

impl FsStore {
    fn path(&self, kind: &str, name: &str) -> PathBuf {
        self.root.join(kind).join(name)
    }

    fn put(&self, kind: &str, name: &str, bytes: &[u8]) -> Result<(), CasError> {
        let dir = self.root.join(kind);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(name);
        if kind == "packs" && path.exists() {
            return Ok(());
        }
        let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;
        if let Ok(dir) = std::fs::File::open(&dir) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    fn get(&self, kind: &str, name: &str) -> Result<Vec<u8>, CasError> {
        let path = self.path(kind, name);
        std::fs::read(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                CasError::NotFound(path.display().to_string())
            } else {
                CasError::Io(e)
            }
        })
    }

    fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        let dir = self.root.join("packs");
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(CasError::Io(e)),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".pack") else {
                continue;
            };
            let Ok(id) = unhex(stem) else { continue };
            if let Ok(bytes) = std::fs::read(entry.path()) {
                if let Ok(pack) = Pack::open(&bytes) {
                    out.push(PackInfo {
                        id,
                        chunks: pack.len(),
                    });
                }
            }
        }
        out.sort_by_key(|info| info.id);
        Ok(out)
    }

    fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        let wanted: std::collections::HashSet<Digest> = hashes.iter().copied().collect();
        let mut covered: std::collections::HashSet<Digest> = std::collections::HashSet::new();
        let mut packs: BTreeMap<PackHash, ()> = BTreeMap::new();
        for info in self.pack_ids()? {
            let bytes = self.get("packs", &pack_file_name(&info.id))?;
            let pack = Pack::open(&bytes)
                .map_err(|e| CasError::Corrupt(format!("pack {}: {e}", hex(&info.id))))?;
            let mut useful = false;
            for hash in pack.hashes() {
                if wanted.contains(&hash) {
                    covered.insert(hash);
                    useful = true;
                }
            }
            if useful {
                packs.insert(info.id, ());
            }
        }
        let missing = hashes
            .iter()
            .copied()
            .filter(|h| !covered.contains(h))
            .collect();
        Ok(Lookup {
            missing,
            packs: packs.into_keys().collect(),
        })
    }

    /// The same plan the daemon computes, over the local `covers/` and
    /// `packs/` directories: deepest cover first, then an L0 pack only for
    /// hashes no cover answers.
    fn plan_fetch(&self, hashes: &[Digest]) -> Result<FetchPlan, CasError> {
        let mut answered: HashSet<Digest> = HashSet::new();
        let mut objects = Vec::new();

        let mut covers: Vec<(u8, PackHash, String, Vec<u8>)> = Vec::new();
        match std::fs::read_dir(self.root.join("covers")) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let Some(stem) = name.strip_suffix(&format!(".{COVER_EXTENSION}")) else {
                        continue;
                    };
                    let Ok(id) = unhex(stem) else { continue };
                    let bytes = std::fs::read(entry.path())?;
                    let cover = Cover::open(&bytes)
                        .map_err(|e| CasError::Corrupt(format!("cover {name}: {e}")))?;
                    covers.push((cover.level(), id, name, bytes));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(CasError::Io(e)),
        }
        covers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (level, id, name, bytes) in &covers {
            let cover =
                Cover::open(bytes).map_err(|e| CasError::Corrupt(format!("cover {name}: {e}")))?;
            let ranges = take_ranges(hashes, &mut answered, |hash| cover.locate(hash));
            if !ranges.is_empty() {
                objects.push(PlannedObject {
                    kind: ObjectKind::Cover,
                    id: *id,
                    level: *level,
                    uri: format!("covers/{name}"),
                    ranges,
                });
            }
        }

        for info in self.pack_ids()? {
            let name = pack_file_name(&info.id);
            let bytes = self.get("packs", &name)?;
            let pack = Pack::open(&bytes)
                .map_err(|e| CasError::Corrupt(format!("pack {}: {e}", hex(&info.id))))?;
            let ranges = take_ranges(hashes, &mut answered, |hash| pack.locate(hash));
            if !ranges.is_empty() {
                objects.push(PlannedObject {
                    kind: ObjectKind::Pack,
                    id: info.id,
                    level: 0,
                    uri: format!("packs/{name}"),
                    ranges,
                });
            }
        }

        let mut missing = Vec::new();
        for hash in hashes {
            if !answered.contains(hash) && !missing.contains(hash) {
                missing.push(*hash);
            }
        }
        Ok(FetchPlan { objects, missing })
    }

    /// The path of a repository-relative `uri`. The `uri` comes from a plan or
    /// a proxy, so it may be remote input: only plain relative components are
    /// joined.
    fn object_path(&self, uri: &str) -> Result<PathBuf, CasError> {
        use std::path::Component;
        let relative = Path::new(uri);
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(CasError::Corrupt(format!("{uri} is not a repository path")));
        }
        Ok(self.root.join(relative))
    }

    /// Reads an object at `uri`, or `None` when it is absent.
    fn get_uri(&self, uri: &str) -> Result<Option<Vec<u8>>, CasError> {
        let path = self.object_path(uri)?;
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(CasError::Io(e)),
        }
    }

    /// Reads one object's byte range from disk.
    fn read_range(&self, uri: &str, span: &ChunkSpan) -> Result<Vec<u8>, CasError> {
        let path = self.object_path(uri)?;
        let bytes = std::fs::read(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                CasError::NotFound(path.display().to_string())
            } else {
                CasError::Io(e)
            }
        })?;
        let start = usize::try_from(span.offset)
            .map_err(|_| CasError::Corrupt(format!("{uri}: range offset is not addressable")))?;
        let end = start + span.stored_len as usize;
        if end > bytes.len() {
            return Err(CasError::Corrupt(format!(
                "{uri}: range {} is outside the {}-byte object",
                span.range_header(),
                bytes.len()
            )));
        }
        Ok(bytes[start..end].to_vec())
    }
}

/// The repository path of a package name's index (`index/<name>`), or a
/// refusal: the name is remote input and must stay one path component.
fn name_index_kind(name: &str) -> Result<String, CasError> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(CasError::Remote(format!("`{name}` is not a package name")));
    }
    Ok(format!("index/{name}"))
}

/// Takes the ranges for the hashes nothing has answered yet, in request
/// order, marking each as answered.
fn take_ranges(
    hashes: &[Digest],
    answered: &mut HashSet<Digest>,
    locate: impl Fn(&Digest) -> Option<ChunkSpan>,
) -> Vec<PlannedRange> {
    let mut ranges = Vec::new();
    for hash in hashes {
        if answered.contains(hash) {
            continue;
        }
        if let Some(span) = locate(hash) {
            answered.insert(*hash);
            ranges.push(PlannedRange { hash: *hash, span });
        }
    }
    ranges
}

impl HttpStore {
    fn parse(spec: &str, ca_file: Option<&Path>) -> Result<Option<HttpStore>, CasError> {
        let (scheme, protocol, rest) = if let Some(rest) = spec.strip_prefix("https+quic://") {
            ("https", HttpProtocol::H3, rest)
        } else if let Some(rest) = spec.strip_prefix("quic://") {
            ("https", HttpProtocol::H3, rest)
        } else if let Some(rest) = spec.strip_prefix("h3://") {
            ("https", HttpProtocol::H3, rest)
        } else if let Some(rest) = spec.strip_prefix("h2c://") {
            ("http", HttpProtocol::H2c, rest)
        } else if let Some(rest) = spec.strip_prefix("http2://") {
            ("http", HttpProtocol::H2c, rest)
        } else if let Some(rest) = spec.strip_prefix("http://") {
            ("http", HttpProtocol::Auto, rest)
        } else if let Some(rest) = spec.strip_prefix("https-static://") {
            ("https", HttpProtocol::Auto, rest)
        } else if let Some(rest) = spec.strip_prefix("https://") {
            ("https", HttpProtocol::Auto, rest)
        } else {
            return Ok(None);
        };
        let static_read = spec.starts_with("https-static://");
        if rest.is_empty() {
            return Err(CasError::Remote(format!("{scheme}: needs a host")));
        }
        let base = url::Url::parse(&format!("{scheme}://{}/", rest.trim_end_matches('/')))
            .map_err(|e| CasError::Remote(format!("invalid repository URL: {e}")))?;
        if base.query().is_some() || base.fragment().is_some() {
            return Err(CasError::Remote(
                "repository URLs cannot have a query or fragment".into(),
            ));
        }

        let client = match protocol {
            HttpProtocol::Auto | HttpProtocol::H2c => {
                let mut builder = reqwest::Client::builder()
                    .user_agent("avm-pkg-pack/1")
                    .timeout(std::time::Duration::from_secs(120));
                if protocol == HttpProtocol::H2c {
                    builder = builder.http2_prior_knowledge();
                }
                if let Some(path) = ca_file {
                    let pem = std::fs::read(path)?;
                    builder = builder.add_root_certificate(
                        reqwest::Certificate::from_pem(&pem)
                            .map_err(|e| CasError::Remote(format!("{}: {e}", path.display())))?,
                    );
                }
                Some(
                    builder
                        .build()
                        .map_err(|e| CasError::Remote(format!("HTTP client: {e}")))?,
                )
            }
            HttpProtocol::H3 => None,
        };
        let roots = if protocol == HttpProtocol::H3 {
            Some(Arc::new(load_roots(ca_file)?))
        } else {
            None
        };
        Ok(Some(HttpStore {
            base,
            protocol,
            client,
            roots,
            static_read,
            token: None,
            h3: futures::lock::Mutex::new(None),
        }))
    }

    /// The wire path of one pack. The cache daemon addresses a pack by its
    /// digest (`packs/<hex>`, appending the extension itself), while an object
    /// store holds the file a publish step wrote (`packs/<hex>.pack`, the same
    /// name the `fs:` and `s3:` backends use). A static bucket is asked for the
    /// file it actually has.
    fn pack_key(&self, id: &PackHash) -> String {
        if self.static_read {
            format!("packs/{}", pack_file_name(id))
        } else {
            format!("packs/{}", hex(id))
        }
    }

    fn label(&self) -> String {
        if self.static_read {
            format!("https-static:{}", self.base.as_str().trim_end_matches('/'))
        } else {
            self.base.as_str().trim_end_matches('/').to_string()
        }
    }

    fn url_for(&self, key: &str) -> Result<url::Url, CasError> {
        self.base
            .join(key)
            .map_err(|e| CasError::Remote(format!("invalid repository URL: {e}")))
    }

    async fn request(
        &self,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
    ) -> Result<Option<Vec<u8>>, CasError> {
        self.request_with(method, key, body, &[]).await
    }

    /// Sends one request with extra headers (a `Range`), mapping 404 to
    /// `None` and every other non-2xx status to an error.
    async fn request_with(
        &self,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<Option<Vec<u8>>, CasError> {
        let (status, bytes) = self.send(method, key, body, headers).await?;
        if status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            return Err(CasError::Remote(format!(
                "{}: HTTP {status}",
                self.url_for(key)?
            )));
        }
        Ok(Some(bytes))
    }

    /// The transport itself: reqwest for HTTP/1.1 and HTTP/2, `h3` over QUIC
    /// for the H3 locators. Status and body only — the callers decide what a
    /// status means.
    async fn send(
        &self,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), CasError> {
        // A static bucket has no server to accept a write: saying so here is
        // what keeps every `put_*` from becoming a confusing 405 from the
        // object store, ten steps away from the caller that asked.
        if self.static_read && method != reqwest::Method::GET {
            return Err(CasError::Remote(format!(
                "{}: a static HTTPS repository is read-only ({method} refused)",
                self.label()
            )));
        }
        if self.protocol == HttpProtocol::H3 {
            return self.h3_send(method, key, body, headers).await;
        }
        let url = self.url_for(key)?;
        let client = self.client.as_ref().expect("HTTP client");
        let mut request = client.request(method, url.clone());
        if let Some(token) = &self.token {
            request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if !body.is_empty() {
            request = request.body(body.to_vec());
        }
        let response = request
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        let status = response.status().as_u16();
        let bytes = response
            .bytes()
            .await
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        Ok((status, bytes.to_vec()))
    }

    /// `POST /packs/plan`: the repository's level-aware fetch plan.
    async fn plan_fetch(&self, hashes: &[Digest]) -> Result<FetchPlan, CasError> {
        if self.static_read {
            return Err(CasError::Remote(format!(
                "{}: a static HTTPS repository has no /packs/plan; read ranges from a plan \
                 computed elsewhere, or use the pack list",
                self.label()
            )));
        }
        let body =
            serde_json::json!({ "hashes": hashes.iter().map(|h| hex(h)).collect::<Vec<_>>() });
        let Some(reply) = self
            .request(
                reqwest::Method::POST,
                "packs/plan",
                body.to_string().as_bytes(),
            )
            .await?
        else {
            return Err(CasError::Remote(
                "the repository has no /packs/plan (a pre-8.3 cache): fetch through an \
                 `fs:` repository or upgrade the cache"
                    .into(),
            ));
        };
        parse_plan(&reply)
    }

    /// One planned byte range, read with a `Range` request.
    async fn read_range(&self, uri: &str, span: &ChunkSpan) -> Result<Vec<u8>, CasError> {
        let range = span.range_header();
        let (status, bytes) = self
            .send(reqwest::Method::GET, uri, &[], &[("range", range.as_str())])
            .await?;
        if status != 206 {
            return Err(CasError::Remote(format!(
                "{uri}: range {range}: HTTP {status} (want 206; the repository must honour Range)"
            )));
        }
        if bytes.len() != span.stored_len as usize {
            return Err(CasError::Remote(format!(
                "{uri}: range {range}: answered {} bytes, want {}",
                bytes.len(),
                span.stored_len
            )));
        }
        Ok(bytes)
    }

    async fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        if self.static_read {
            return self.static_lookup(hashes).await;
        }
        let body =
            serde_json::json!({ "hashes": hashes.iter().map(|h| hex(h)).collect::<Vec<_>>() });
        let Some(reply) = self
            .request(
                reqwest::Method::POST,
                "packs/lookup",
                body.to_string().as_bytes(),
            )
            .await?
        else {
            return Err(CasError::Remote(
                "the repository has no /packs/lookup (a pre-pack cache): run the push \
                 with `--remote fs:…` or upgrade the cache"
                    .into(),
            ));
        };
        let value: serde_json::Value = serde_json::from_slice(&reply)
            .map_err(|e| CasError::Remote(format!("pack lookup: {e}")))?;
        let arr = |name: &str| -> Result<Vec<String>, CasError> {
            value
                .get(name)
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or_else(|| CasError::Remote(format!("pack lookup: no `{name}` array")))
        };
        let missing = arr("missing")?
            .iter()
            .map(|h| unhex(h))
            .collect::<Result<Vec<_>, _>>()?;
        let packs = arr("packs")?
            .iter()
            .map(|h| unhex(h))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Lookup { missing, packs })
    }

    /// `GET /index/<name>`: the manifests published under one name. A static
    /// bucket publishes the same JSON as a file.
    async fn lookup_name(&self, kind: &str) -> Result<Vec<String>, CasError> {
        let Some(body) = self.request(reqwest::Method::GET, kind, &[]).await? else {
            return Ok(Vec::new());
        };
        let value: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| CasError::Remote(format!("{kind}: {e}")))?;
        let entries = value
            .get("manifests")
            .and_then(|v| v.as_array())
            .ok_or_else(|| CasError::Remote(format!("{kind}: no `manifests` array")))?;
        Ok(entries
            .iter()
            .filter_map(|entry| entry.as_str().map(str::to_string))
            .collect())
    }

    async fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        // A static bucket publishes the same list as a file, because object
        // storage will not synthesise one. Its absence is a named refusal: an
        // empty list would read as "this repository holds nothing" and send a
        // caller looking for the wrong bug.
        let key = if self.static_read {
            "packs/index.json"
        } else {
            "packs"
        };
        let Some(body) = self.request(reqwest::Method::GET, key, &[]).await? else {
            if self.static_read {
                return Err(CasError::Remote(format!(
                    "{}: no packs/index.json — a static repository must publish its pack list",
                    self.label()
                )));
            }
            return Ok(Vec::new());
        };
        let value: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| CasError::Remote(format!("pack list: {e}")))?;
        let mut out = Vec::new();
        for entry in value
            .get("packs")
            .and_then(|v| v.as_array())
            .ok_or_else(|| CasError::Remote("pack list: no `packs` array".into()))?
        {
            // A published list may name the object (`<hex>.pack`) or just the
            // id; both are the same pack, so both are accepted.
            let raw = entry
                .get("id")
                .or_else(|| entry.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let id = unhex(raw.strip_suffix(".pack").unwrap_or(raw))?;
            let chunks = entry.get("chunks").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            out.push(PackInfo { id, chunks });
        }
        out.sort_by_key(|info| info.id);
        Ok(out)
    }

    /// A lookup with no daemon to ask: the published pack list plus each
    /// pack's sorted index read by two `Range` requests (the trailer, then the
    /// index it points at), which is the same walk the `s3:` backend makes.
    /// Pack bodies are never downloaded, which is the whole point on a phone.
    async fn static_lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        use std::collections::HashSet;

        let wanted: HashSet<Digest> = hashes.iter().copied().collect();
        let mut covered: HashSet<Digest> = HashSet::new();
        let mut packs = Vec::new();
        for info in self.pack_ids().await? {
            let Ok(index) = self.static_pack_hashes(&info.id).await else {
                // A pack whose index cannot be read is skipped: a false
                // "missing" costs a re-fetch, a false "present" fails one.
                continue;
            };
            let mut useful = false;
            for hash in index {
                if wanted.contains(&hash) {
                    covered.insert(hash);
                    useful = true;
                }
            }
            if useful {
                packs.push(info.id);
            }
        }
        let missing = hashes
            .iter()
            .copied()
            .filter(|hash| !covered.contains(hash))
            .collect();
        Ok(Lookup { missing, packs })
    }

    /// One pack's chunk hashes, from the sorted index at the end of it.
    async fn static_pack_hashes(&self, id: &PackHash) -> Result<Vec<PackHash>, CasError> {
        let key = format!("packs/{}", pack_file_name(id));
        let trailer_range = format!("bytes=-{PACK_TRAILER_LEN}");
        let (status, body) = self
            .send(
                reqwest::Method::GET,
                &key,
                &[],
                &[("range", trailer_range.as_str())],
            )
            .await?;
        if status == 200 {
            let pack = Pack::open(&body)
                .map_err(|e| CasError::Remote(format!("https-static: pack {}: {e}", hex(id))))?;
            return Ok(pack.hashes().collect());
        }
        if status != 206 {
            return Err(CasError::Remote(format!(
                "https-static: GET {key}: HTTP {status}"
            )));
        }
        if body.len() != PACK_TRAILER_LEN {
            return Err(CasError::Remote(format!(
                "https-static: pack {}: trailer range returned {} bytes, want {PACK_TRAILER_LEN}",
                hex(id),
                body.len()
            )));
        }
        // The trailer names the index, so the total size is not needed to
        // fetch it; the range is checked by its own length below, which is the
        // claim that matters (a short answer would be a truncated index).
        let index_offset = u64::from_le_bytes(body[0..8].try_into().unwrap());
        let index_len = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
        if index_len == 0 {
            return Ok(Vec::new());
        }
        if !index_len.is_multiple_of(PACK_INDEX_ENTRY_LEN) {
            return Err(CasError::Remote(format!(
                "https-static: pack {}: index length {index_len} is not a whole number of entries",
                hex(id)
            )));
        }
        let index_range = format!(
            "bytes={index_offset}-{}",
            index_offset + index_len as u64 - 1
        );
        let (status, index) = self
            .send(
                reqwest::Method::GET,
                &key,
                &[],
                &[("range", index_range.as_str())],
            )
            .await?;
        if status != 206 || index.len() != index_len {
            return Err(CasError::Remote(format!(
                "https-static: pack {}: index range answered HTTP {status} with {} bytes",
                hex(id),
                index.len()
            )));
        }
        Ok(index
            .as_chunks::<PACK_INDEX_ENTRY_LEN>()
            .0
            .iter()
            .map(|entry| {
                let mut hash = [0u8; 32];
                hash.copy_from_slice(&entry[..32]);
                hash
            })
            .collect())
    }

    async fn lookup_derivations(
        &self,
        drvs: &[Digest],
    ) -> Result<HashMap<Digest, Option<Digest>>, CasError> {
        let body =
            serde_json::json!({ "derivations": drvs.iter().map(|d| hex(d)).collect::<Vec<_>>() });
        let Some(reply) = self
            .request(
                reqwest::Method::POST,
                "derivations/lookup",
                body.to_string().as_bytes(),
            )
            .await?
        else {
            return Err(CasError::Remote(
                "the repository has no /derivations/lookup".into(),
            ));
        };
        let value: serde_json::Value = serde_json::from_slice(&reply)
            .map_err(|e| CasError::Remote(format!("derivation lookup: {e}")))?;
        let map = value
            .get("manifests")
            .and_then(|v| v.as_object())
            .ok_or_else(|| CasError::Remote("derivation lookup: no `manifests` object".into()))?;
        let mut out = HashMap::with_capacity(drvs.len());
        for drv in drvs {
            let entry = map.get(&hex(drv));
            let id = match entry {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(s)) => Some(unhex(s)?),
                Some(_) => {
                    return Err(CasError::Remote(
                        "derivation lookup: entry must be a manifest hex or null".into(),
                    ))
                }
            };
            out.insert(*drv, id);
        }
        Ok(out)
    }

    /// One request over the cached HTTP/3 session, which is established on
    /// first use and reused afterwards.
    ///
    /// A session found closed is replaced before the request is sent, and a
    /// request that fails drops the session so the next call handshakes
    /// again — a plan that walks away from a dead connection must not poison
    /// the repository for the rest of the process.
    async fn h3_send(
        &self,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), CasError> {
        let mut session = self.h3_session().await?;
        if session.connection.close_reason().is_some() {
            self.forget_h3_session().await;
            session = self.h3_session().await?;
        }
        match self.h3_request(&session, method, key, body, headers).await {
            Ok(answer) => Ok(answer),
            Err(error) => {
                self.forget_h3_session().await;
                Err(error)
            }
        }
    }

    /// The open session, establishing one — DNS, TLS, QUIC handshake, driver
    /// task — if there is none yet.
    async fn h3_session(&self) -> Result<Arc<H3Session>, CasError> {
        let mut slot = self.h3.lock().await;
        if let Some(session) = slot.as_ref() {
            return Ok(session.clone());
        }
        let session = Arc::new(self.connect_h3().await?);
        *slot = Some(session.clone());
        Ok(session)
    }

    async fn forget_h3_session(&self) {
        *self.h3.lock().await = None;
    }

    async fn connect_h3(&self) -> Result<H3Session, CasError> {
        use futures::future::poll_fn;

        let url = self.url_for("")?;
        let roots = self.roots.as_ref().expect("QUIC roots").clone();
        let host = url
            .host_str()
            .ok_or_else(|| CasError::Remote("URL has no host".into()))?
            .to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let addr = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| CasError::Remote(format!("resolve {host}: {e}")))?
            .next()
            .ok_or_else(|| CasError::Remote(format!("resolve {host}: no addresses")))?;

        let mut tls = rustls::ClientConfig::builder()
            .with_root_certificates((*roots).clone())
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h3".to_vec()];
        let quic = h3_quinn::quinn::crypto::rustls::QuicClientConfig::try_from(tls)
            .map_err(|e| CasError::Remote(format!("QUIC TLS: {e}")))?;
        let bind = if addr.is_ipv4() {
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
        } else {
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
        };
        let mut endpoint = h3_quinn::quinn::Endpoint::client(bind)
            .map_err(|e| CasError::Remote(format!("QUIC endpoint: {e}")))?;
        endpoint.set_default_client_config(h3_quinn::quinn::ClientConfig::new(Arc::new(quic)));
        let connection = endpoint
            .connect(addr, &host)
            .map_err(|e| CasError::Remote(format!("QUIC connect: {e}")))?
            .await
            .map_err(|e| CasError::Remote(format!("QUIC handshake: {e}")))?;
        let (mut driver, send_request) =
            h3::client::new(h3_quinn::Connection::new(connection.clone()))
                .await
                .map_err(|e| CasError::Remote(format!("HTTP/3: {e}")))?;
        let driver = tokio::spawn(async move {
            let _ = poll_fn(|cx| driver.poll_close(cx)).await;
        });
        Ok(H3Session {
            _endpoint: endpoint,
            connection,
            send: send_request,
            driver,
        })
    }

    async fn h3_request(
        &self,
        session: &H3Session,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>), CasError> {
        use bytes::Buf;

        let url = self.url_for(key)?;
        let uri: http::Uri = url
            .as_str()
            .parse()
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        let mut builder = http::Request::builder().method(method).uri(uri);
        if let Some(token) = &self.token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let request = builder
            .body(())
            .map_err(|e| CasError::Remote(format!("HTTP/3 request: {e}")))?;

        {
            let mut send_request = session.send.clone();
            let mut stream = send_request
                .send_request(request)
                .await
                .map_err(|e| CasError::Remote(format!("HTTP/3 send: {e}")))?;
            if !body.is_empty() {
                stream
                    .send_data(bytes::Bytes::copy_from_slice(body))
                    .await
                    .map_err(|e| CasError::Remote(format!("HTTP/3 send: {e}")))?;
            }
            stream
                .finish()
                .await
                .map_err(|e| CasError::Remote(format!("HTTP/3 send: {e}")))?;
            let response = stream
                .recv_response()
                .await
                .map_err(|e| CasError::Remote(format!("HTTP/3 response: {e}")))?;
            let status = response.status().as_u16();
            let mut out = Vec::new();
            while let Some(mut chunk) = stream
                .recv_data()
                .await
                .map_err(|e| CasError::Remote(format!("HTTP/3 body: {e}")))?
            {
                let bytes = chunk.copy_to_bytes(chunk.remaining());
                out.extend_from_slice(&bytes);
            }
            Ok((status, out))
        }
    }
}

impl S3Store {
    fn new(config: S3Config, ca_file: Option<&Path>) -> Result<S3Store, CasError> {
        if config.bucket.is_empty() {
            return Err(CasError::Remote("s3: needs a bucket".into()));
        }
        let endpoint = match &config.endpoint {
            Some(spec) => url::Url::parse(spec)
                .map_err(|e| CasError::Remote(format!("s3: endpoint `{spec}`: {e}")))?,
            None => url::Url::parse(&format!("https://s3.{}.amazonaws.com", config.region))
                .expect("a region forms a valid URL"),
        };
        if endpoint.host_str().is_none() {
            return Err(CasError::Remote("s3: endpoint has no host".into()));
        }
        let mut builder = reqwest::Client::builder()
            .user_agent("avm-pkg-pack/1")
            .timeout(std::time::Duration::from_secs(120));
        if let Some(path) = ca_file {
            let pem = std::fs::read(path)?;
            builder = builder.add_root_certificate(
                reqwest::Certificate::from_pem(&pem)
                    .map_err(|e| CasError::Remote(format!("{}: {e}", path.display())))?,
            );
        }
        let client = builder
            .build()
            .map_err(|e| CasError::Remote(format!("S3 client: {e}")))?;
        Ok(S3Store {
            client,
            endpoint,
            config,
        })
    }

    fn label(&self) -> String {
        if self.config.prefix.is_empty() {
            format!("s3://{}", self.config.bucket)
        } else {
            format!("s3://{}/{}", self.config.bucket, self.config.prefix)
        }
    }

    fn key(&self, kind: &str, name: &str) -> String {
        if self.config.prefix.is_empty() {
            format!("{kind}/{name}")
        } else {
            format!("{}/{kind}/{name}", self.config.prefix)
        }
    }

    fn credentials(&self) -> sigv4::Credentials {
        sigv4::Credentials {
            access_key: self.config.access_key.clone(),
            secret_key: self.config.secret_key.clone(),
            token: self.config.session_token.clone(),
        }
    }

    /// The bucket URL, path-style (`/bucket`) or virtual-hosted
    /// (`https://bucket.s3.<region>.amazonaws.com/`).
    fn base_url(&self) -> Result<url::Url, CasError> {
        let mut url = self.endpoint.clone();
        if self.config.path_style {
            url.path_segments_mut()
                .map_err(|_| CasError::Remote("s3: endpoint cannot be a base URL".into()))?
                .clear()
                .push(&self.config.bucket);
        } else {
            let host = url
                .host_str()
                .ok_or_else(|| CasError::Remote("s3: endpoint has no host".into()))?
                .to_string();
            url.set_host(Some(&format!("{}.{host}", self.config.bucket)))
                .map_err(|e| CasError::Remote(format!("s3: endpoint host: {e}")))?;
            url.set_path("/");
        }
        Ok(url)
    }

    fn object_url(&self, key: &str) -> Result<url::Url, CasError> {
        let mut url = self.base_url()?;
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| CasError::Remote("s3: endpoint cannot be a base URL".into()))?;
            for part in key.split('/') {
                segments.push(part);
            }
        }
        Ok(url)
    }

    /// The `host` header as reqwest will send it (with the port when it is not
    /// the scheme's default): the signature covers exactly that string.
    fn host_header(url: &url::Url) -> String {
        let host = url.host_str().unwrap_or_default();
        match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        }
    }

    /// Sign and send one request, returning `(status, body, content-range)`.
    ///
    /// Every object operation is a single signed request: `x-amz-content-sha256`
    /// is the body digest, `x-amz-date` the current UTC time, and any extra
    /// header (`range`) is signed as well so it cannot be altered in transit.
    async fn send(
        &self,
        method: reqwest::Method,
        url: url::Url,
        body: &[u8],
        extra: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>, Option<String>), CasError> {
        let payload_hash = if body.is_empty() {
            EMPTY_SHA256.to_string()
        } else {
            sigv4::sha256_hex(body)
        };
        let amz_date = sigv4::amz_date_now();
        let mut headers = vec![
            ("host".to_string(), Self::host_header(&url)),
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), amz_date.clone()),
        ];
        if let Some(token) = &self.config.session_token {
            headers.push(("x-amz-security-token".to_string(), token.clone()));
        }
        headers.extend(extra.iter().map(|(n, v)| (n.to_string(), v.to_string())));

        let authorization = sigv4::authorization(
            sigv4::SigningRequest {
                method: method.as_str(),
                path: url.path(),
                query: url.query().unwrap_or_default(),
                headers: &headers,
                payload_hash: &payload_hash,
                region: &self.config.region,
                amz_date: &amz_date,
            },
            &self.credentials(),
        );

        let mut request = self
            .client
            .request(method, url.clone())
            .header("x-amz-content-sha256", &payload_hash)
            .header("x-amz-date", &amz_date)
            .header(reqwest::header::AUTHORIZATION, authorization);
        if let Some(token) = &self.config.session_token {
            request = request.header("x-amz-security-token", token);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        if !body.is_empty() {
            request = request.body(body.to_vec());
        }

        let response = request
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        let status = response.status().as_u16();
        let content_range = response
            .headers()
            .get("content-range")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let bytes = response
            .bytes()
            .await
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        Ok((status, bytes.to_vec(), content_range))
    }

    async fn request(
        &self,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
        extra: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>, Option<String>), CasError> {
        let url = self.object_url(key)?;
        self.send(method, url, body, extra).await
    }

    async fn put(&self, kind: &str, name: &str, body: &[u8]) -> Result<(), CasError> {
        let key = self.key(kind, name);
        let (status, response, _) = self.request(reqwest::Method::PUT, &key, body, &[]).await?;
        if (200..300).contains(&status) {
            return Ok(());
        }
        Err(CasError::Remote(format!(
            "s3: PUT {key}: HTTP {status}{}",
            error_body(&response)
        )))
    }

    async fn get(&self, kind: &str, name: &str) -> Result<Option<Vec<u8>>, CasError> {
        let key = self.key(kind, name);
        let (status, body, _) = self.request(reqwest::Method::GET, &key, &[], &[]).await?;
        match status {
            200..=299 => Ok(Some(body)),
            404 => Ok(None),
            // 403 is *not* treated as absent: a policy or credential problem
            // must not read as "the object is not there", or a push would
            // re-upload forever.
            _ => Err(CasError::Remote(format!(
                "s3: GET {key}: HTTP {status}{}",
                error_body(&body)
            ))),
        }
    }

    /// One planned byte range, read with a signed `Range` GET.
    async fn read_range(&self, uri: &str, span: &ChunkSpan) -> Result<Vec<u8>, CasError> {
        let range = span.range_header();
        let (status, body, _) = self
            .request(reqwest::Method::GET, uri, &[], &[("range", range.as_str())])
            .await?;
        if status != 206 {
            return Err(CasError::Remote(format!(
                "s3: {uri}: range {range}: HTTP {status} (want 206; the bucket must honour Range)"
            )));
        }
        if body.len() != span.stored_len as usize {
            return Err(CasError::Remote(format!(
                "s3: {uri}: range {range}: answered {} bytes, want {}",
                body.len(),
                span.stored_len
            )));
        }
        Ok(body)
    }

    /// Object names under `<prefix><kind>/`, as `(name, key)`.
    async fn list_keys(&self, kind: &str) -> Result<Vec<(String, String)>, CasError> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        let prefix = self.key(kind, "");
        loop {
            // `canonical_query` sorts, so the string set on the URL is also
            // the string SigV4 signs — there is no second ordering to get
            // wrong.
            let canonical = match &token {
                Some(token) => sigv4::canonical_query(&[
                    ("continuation-token", token.as_str()),
                    ("list-type", "2"),
                    ("prefix", prefix.as_str()),
                ]),
                None => sigv4::canonical_query(&[("list-type", "2"), ("prefix", prefix.as_str())]),
            };
            let mut url = self.base_url()?;
            url.set_query(Some(&canonical));
            let (status, body, _) = self.send(reqwest::Method::GET, url, &[], &[]).await?;
            if status != 200 {
                return Err(CasError::Remote(format!(
                    "s3: list {prefix}: HTTP {status}{}",
                    error_body(&body)
                )));
            }
            let text = String::from_utf8_lossy(&body);
            for key in xml_values(&text, "Key") {
                let Some(rest) = key.strip_prefix(&prefix) else {
                    continue;
                };
                out.push((rest.to_string(), key));
            }
            if xml_values(&text, "IsTruncated").first().map(String::as_str) != Some("true") {
                break;
            }
            token = xml_values(&text, "NextContinuationToken")
                .into_iter()
                .next();
            if token.is_none() {
                break;
            }
        }
        Ok(out)
    }

    async fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        let mut out = Vec::new();
        for (name, key) in self.list_keys("packs").await? {
            let Some(stem) = name.strip_suffix(".pack") else {
                continue;
            };
            let Ok(id) = unhex(stem) else { continue };
            // The chunk count is the u32 at offset 8; a 4-byte range read is
            // cheaper than fetching a pack just to count it.
            let (status, body, _) = self
                .request(reqwest::Method::GET, &key, &[], &[("range", "bytes=8-11")])
                .await?;
            let header = match status {
                206 => body,
                200 => body.get(8..12).map(<[u8]>::to_vec).unwrap_or_default(),
                _ => Vec::new(),
            };
            let chunks = if header.len() == 4 {
                u32::from_le_bytes(header[..4].try_into().unwrap()) as usize
            } else {
                0
            };
            out.push(PackInfo { id, chunks });
        }
        out.sort_by_key(|info| info.id);
        Ok(out)
    }

    /// Which recorded packs cover `hashes`.
    ///
    /// A pack's sorted index is read with two range requests (the trailer, then
    /// the index it points at), so a lookup does not download pack bodies. A
    /// pack whose index cannot be read is skipped rather than guessed at: the
    /// answer is a fetch plan, and a false "missing" only costs a re-upload,
    /// while a false "present" would cost a failed fetch.
    async fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        use std::collections::{BTreeMap, HashSet};

        let wanted: HashSet<Digest> = hashes.iter().copied().collect();
        let mut covered: HashSet<Digest> = HashSet::new();
        let mut packs: BTreeMap<PackHash, ()> = BTreeMap::new();
        for (name, _) in self.list_keys("packs").await? {
            let Some(stem) = name.strip_suffix(".pack") else {
                continue;
            };
            let Ok(id) = unhex(stem) else { continue };
            let Ok(index) = self.pack_hashes(&id).await else {
                continue;
            };
            let mut useful = false;
            for hash in index {
                if wanted.contains(&hash) {
                    covered.insert(hash);
                    useful = true;
                }
            }
            if useful {
                packs.insert(id, ());
            }
        }
        let missing = hashes
            .iter()
            .copied()
            .filter(|hash| !covered.contains(hash))
            .collect();
        Ok(Lookup {
            missing,
            packs: packs.into_keys().collect(),
        })
    }

    /// A pack's chunk hashes, read from its sorted index by range.
    async fn pack_hashes(&self, id: &PackHash) -> Result<Vec<PackHash>, CasError> {
        let key = self.key("packs", &pack_file_name(id));
        let trailer_range = format!("bytes=-{PACK_TRAILER_LEN}");
        let (status, body, content_range) = self
            .request(
                reqwest::Method::GET,
                &key,
                &[],
                &[("range", &trailer_range)],
            )
            .await?;
        // A server that ignores `Range` answers 200 with the whole object;
        // that is still an answer, just a larger one.
        if status == 200 {
            let pack = Pack::open(&body)
                .map_err(|e| CasError::Remote(format!("s3: pack {}: {e}", hex(id))))?;
            return Ok(pack.hashes().collect());
        }
        if status != 206 {
            return Err(CasError::Remote(format!("s3: GET {key}: HTTP {status}")));
        }
        if body.len() != PACK_TRAILER_LEN {
            return Err(CasError::Remote(format!(
                "s3: pack {}: trailer range returned {} bytes, want {PACK_TRAILER_LEN}",
                hex(id),
                body.len()
            )));
        }
        let total = content_range
            .as_deref()
            .and_then(content_range_total)
            .ok_or_else(|| CasError::Remote(format!("s3: pack {}: no total size", hex(id))))?;
        let index_offset = u64::from_le_bytes(body[0..8].try_into().unwrap());
        let index_len = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
        if index_offset + index_len as u64 + PACK_TRAILER_LEN as u64 != total {
            return Err(CasError::Remote(format!(
                "s3: pack {}: index does not precede the trailer",
                hex(id)
            )));
        }
        if index_len == 0 {
            return Ok(Vec::new());
        }
        if !index_len.is_multiple_of(PACK_INDEX_ENTRY_LEN) {
            return Err(CasError::Remote(format!(
                "s3: pack {}: index length {index_len} is not a whole number of entries",
                hex(id)
            )));
        }
        let index_range = format!(
            "bytes={index_offset}-{}",
            index_offset + index_len as u64 - 1
        );
        let (status, index, _) = self
            .request(reqwest::Method::GET, &key, &[], &[("range", &index_range)])
            .await?;
        if status != 206 || index.len() != index_len {
            return Err(CasError::Remote(format!(
                "s3: pack {}: index range answered HTTP {status} with {} bytes",
                hex(id),
                index.len()
            )));
        }
        Ok(index
            .as_chunks::<PACK_INDEX_ENTRY_LEN>()
            .0
            .iter()
            .map(|entry| {
                let mut hash = [0u8; 32];
                hash.copy_from_slice(&entry[..32]);
                hash
            })
            .collect())
    }
}

/// A short, lossy rendering of an S3 XML error body, for an error message.
fn error_body(body: &[u8]) -> String {
    if body.is_empty() {
        return String::new();
    }
    let text = String::from_utf8_lossy(body);
    let code = xml_values(&text, "Code").into_iter().next();
    let message = xml_values(&text, "Message").into_iter().next();
    match (code, message) {
        (Some(code), Some(message)) => format!(": {code}: {message}"),
        (Some(code), None) => format!(": {code}"),
        _ => format!(": {}", text.chars().take(200).collect::<String>()),
    }
}

/// Every `<tag>value</tag>` in a (small, S3-shaped) XML document.
fn xml_values(document: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = document;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else { break };
        out.push(xml_unescape(&after[..end]));
        rest = &after[end + close.len()..];
    }
    out
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// The object's total size from a `Content-Range: bytes <start>-<end>/<total>`.
fn content_range_total(header: &str) -> Option<u64> {
    header.rsplit('/').next()?.trim().parse().ok()
}

/// Parses the answer to `POST /packs/plan`.
fn parse_plan(body: &[u8]) -> Result<FetchPlan, CasError> {
    fn bad(what: &str) -> CasError {
        CasError::Remote(format!("pack plan: {what}"))
    }
    fn number(value: &serde_json::Value, name: &str) -> Result<u64, CasError> {
        value
            .get(name)
            .and_then(|v| v.as_u64())
            .ok_or_else(|| CasError::Remote(format!("pack plan: range has no `{name}`")))
    }

    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| CasError::Remote(format!("pack plan: {e}")))?;
    let objects = value
        .get("objects")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("no `objects` array"))?;
    let mut planned = Vec::with_capacity(objects.len());
    for object in objects {
        let kind = match object.get("kind").and_then(|v| v.as_str()) {
            Some("pack") => ObjectKind::Pack,
            Some("cover") => ObjectKind::Cover,
            other => return Err(bad(&format!("unknown object kind {other:?}"))),
        };
        let id = unhex(
            object
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default(),
        )?;
        let level = object.get("level").and_then(|v| v.as_u64()).unwrap_or(0);
        let level = u8::try_from(level).map_err(|_| bad("`level` is not a byte"))?;
        let uri = object
            .get("uri")
            .and_then(|v| v.as_str())
            .ok_or_else(|| bad("an object has no `uri`"))?
            .to_string();
        let ranges = object
            .get("ranges")
            .and_then(|v| v.as_array())
            .ok_or_else(|| bad("an object has no `ranges` array"))?;
        let mut spans = Vec::with_capacity(ranges.len());
        for range in ranges {
            let hash = unhex(
                range
                    .get("hash")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default(),
            )?;
            let stored_len = u32::try_from(number(range, "stored_len")?)
                .map_err(|_| bad("`stored_len` does not fit 32 bits"))?;
            if stored_len == 0 {
                return Err(bad("a range names a zero-length record"));
            }
            let span = ChunkSpan {
                offset: number(range, "offset")?,
                stored_len,
                raw_len: u32::try_from(number(range, "raw_len")?)
                    .map_err(|_| bad("`raw_len` does not fit 32 bits"))?,
                codec: u8::try_from(number(range, "codec")?)
                    .map_err(|_| bad("`codec` is not a byte"))?,
            };
            spans.push(PlannedRange { hash, span });
        }
        planned.push(PlannedObject {
            kind,
            id,
            level,
            uri,
            ranges: spans,
        });
    }
    let missing = value
        .get("missing")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad("no `missing` array"))?
        .iter()
        .map(|hash| unhex(hash.as_str().unwrap_or_default()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(FetchPlan {
        objects: planned,
        missing,
    })
}

fn load_roots(ca_file: Option<&Path>) -> Result<rustls::RootCertStore, CasError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let Some(path) = ca_file else {
        return Ok(roots);
    };
    let pem = std::fs::read(path)?;
    let mut reader = std::io::BufReader::new(std::io::Cursor::new(pem));
    let mut added = 0usize;
    for cert in rustls_pemfile::certs(&mut reader) {
        let cert = cert.map_err(|e| CasError::Remote(format!("{}: {e}", path.display())))?;
        roots
            .add(cert)
            .map_err(|e| CasError::Remote(format!("{}: {e}", path.display())))?;
        added += 1;
    }
    if added == 0 {
        return Err(CasError::Remote(format!(
            "{}: no PEM certificates found",
            path.display()
        )));
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::PackWriter;
    use crate::remote::block_on;

    fn pack_of(chunks: &[&[u8]]) -> Vec<u8> {
        let mut writer = PackWriter::new();
        for chunk in chunks {
            writer.add(chunk);
        }
        writer.finish(None)
    }

    #[test]
    fn an_fs_repository_round_trips_packs_manifests_and_derivations() {
        let dir = tempfile::tempdir().unwrap();
        let spec = format!("fs:{}", dir.path().display());
        let repo = PackRepo::open(&spec).unwrap();
        assert!(repo.is_fs());

        let bytes = pack_of(&[b"alpha".as_slice(), b"beta".as_slice()]);
        let id = block_on(repo.put_pack(&bytes)).unwrap();
        assert_eq!(id, *blake3::hash(&bytes).as_bytes());
        assert_eq!(block_on(repo.get_pack(&id)).unwrap(), bytes);

        let alpha = *blake3::hash(b"alpha".as_slice()).as_bytes();
        let gamma = *blake3::hash(b"gamma".as_slice()).as_bytes();
        let lookup = block_on(repo.lookup(&[alpha, gamma])).unwrap();
        assert_eq!(lookup.missing, vec![gamma]);
        assert_eq!(lookup.packs, vec![id]);

        let manifest = Manifest::new("demo", "1.0");
        let manifest_bytes = manifest.to_bytes();
        let manifest_id = manifest.identity_digest();
        block_on(repo.put_manifest(&manifest_id, &manifest_bytes)).unwrap();
        assert_eq!(
            block_on(repo.get_manifest(&manifest_id)).unwrap(),
            manifest_bytes
        );

        let drv = *blake3::hash(b"drv".as_slice()).as_bytes();
        block_on(repo.put_derivation(&drv, &manifest_id)).unwrap();
        let found = block_on(repo.lookup_derivations(&[drv, gamma])).unwrap();
        assert_eq!(found[&drv], Some(manifest_id));
        assert_eq!(found[&gamma], None);
    }

    #[test]
    fn packs_are_immutable_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let repo = PackRepo::open(&format!("fs:{}", dir.path().display())).unwrap();
        let first = pack_of(&[b"one".as_slice()]);
        let id = block_on(repo.put_pack(&first)).unwrap();
        // A second pack with the same chunks is the same id and the same
        // bytes; nothing is rewritten.
        let second = pack_of(&[b"one".as_slice()]);
        block_on(repo.put_pack(&second)).unwrap();
        let path = dir.path().join("packs").join(pack_file_name(&id));
        assert_eq!(std::fs::read(path).unwrap(), first);
    }

    #[test]
    fn locators_are_routed_and_unknown_ones_are_refused() {
        assert!(PackRepo::open(&format!("fs:{}", std::env::temp_dir().display())).is_ok());
        assert!(PackRepo::open("http2://cache.example/avm").is_ok());
        assert!(PackRepo::open("quic://cache.example/avm").is_ok());
        assert!(PackRepo::open("h3://cache.example/avm").is_ok());
        assert!(PackRepo::open("ftp://x/y").is_err());
    }

    #[test]
    fn an_s3_locator_names_the_missing_credential() {
        // No AWS variables in the test environment; the refusal has to say
        // which one to set rather than pretending an anonymous request works.
        let config = s3_config_from_env("bucket", "avm", |_| None).unwrap_err();
        assert!(
            config.to_string().contains("AWS_ACCESS_KEY_ID"),
            "unexpected {config}"
        );
        let config = s3_config_from_env("bucket", "/avm/packs/", |name| match name {
            "AWS_ACCESS_KEY_ID" => Some("AK".into()),
            "AWS_SECRET_ACCESS_KEY" => Some("SK".into()),
            "AWS_ENDPOINT_URL" => Some("http://127.0.0.1:9000".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(config.prefix, "avm/packs");
        assert_eq!(config.region, "us-east-1");
        assert!(config.path_style, "a custom endpoint implies path style");
    }
}
