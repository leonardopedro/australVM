//! The pack repository a sync talks to (PLAN_avm_pkg.md Sprint 7.3).
//!
//! One repository layout serves every locator — a directory (`fs:`), an
//! HTTP/2/3 endpoint, or (as a reported gap for now) S3:
//!
//! ```text
//! packs/<pack-id>.pack        immutable L0 pack (see `pack.rs`)
//! manifests/<manifest-id>     canonical manifest bytes
//! derivations/<drv-id>        hex manifest id, the L3 index entry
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
//! GET    /packs                          -> 200 {"packs":[{"id":hex,"chunks":N}]}
//! POST   /packs/lookup {"hashes":[]}     -> 200 {"missing":[],"packs":[]}
//! HEAD/PUT/GET  /manifests/<64-hex>
//! HEAD/PUT/GET  /derivations/<64-hex>
//! POST   /derivations/lookup {"derivations":[]}
//!                                        -> 200 {"manifests": {hex: id|null}}
//! ```
//!
//! `POST /packs/lookup` is answered by the repository, not guessed by the
//! client: only a repository that has read its own packs can say which ones
//! cover a chunk set, and the answer is what keeps a pull from downloading
//! packs it cannot use.

use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::engine::{hex, unhex, Digest, Manifest};
use crate::pack::{pack_file_name, Pack, PackHash};
use crate::CasError;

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
        f.debug_struct("PackRepo").field("label", &self.label).finish_non_exhaustive()
    }
}

enum Backend {
    Fs(FsStore),
    Http(HttpStore),
}

struct FsStore {
    root: PathBuf,
}

struct HttpStore {
    base: url::Url,
    protocol: HttpProtocol,
    client: Option<reqwest::Client>,
    roots: Option<Arc<rustls::RootCertStore>>,
    token: Option<String>,
}

impl PackRepo {
    /// Open `fs:<dir>`, `http://`, `https://`, `http2://`, `h2c://`,
    /// `quic://`, `h3://` or `https+quic://`. `s3:` is recognised but
    /// reported as a gap: SigV4 object writes are not compiled into this
    /// workspace.
    pub fn open(spec: &str) -> Result<PackRepo, CasError> {
        Self::open_with_ca(spec, None)
    }

    /// Open a repository, adding a PEM certificate authority for HTTPS or
    /// QUIC (a private CA or a test certificate).
    pub fn open_with_ca(spec: &str, ca_file: Option<&Path>) -> Result<PackRepo, CasError> {
        if let Some(root) = spec.strip_prefix("fs:") {
            if root.is_empty() {
                return Err(CasError::Remote("fs: needs a directory".into()));
            }
            return Ok(PackRepo {
                backend: Backend::Fs(FsStore { root: PathBuf::from(root) }),
                label: format!("fs:{root}"),
            });
        }
        if spec.starts_with("s3:") {
            return Err(CasError::Remote(format!(
                "s3: locator `{spec}` is a gap: SigV4 object writes are not compiled in; \
                 use an fs: or http2:/https: pack repository"
            )));
        }
        let Some(store) = HttpStore::parse(spec, ca_file)? else {
            return Err(CasError::Remote(format!(
                "unsupported pack repository `{spec}` (want fs:, http://, https://, http2:, quic: or h3:)"
            )));
        };
        let label = store.base.as_str().trim_end_matches('/').to_string();
        Ok(PackRepo { backend: Backend::Http(store), label })
    }

    /// Authenticate every request with `Authorization: Bearer <token>`.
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

    /// Which packs cover `hashes`, and which chunks none does.
    pub async fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.lookup(hashes),
            Backend::Http(store) => store.lookup(hashes).await,
        }
    }

    /// Every pack the repository holds.
    pub async fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.pack_ids(),
            Backend::Http(store) => store.pack_ids().await,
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
                    .request(reqwest::Method::PUT, &format!("packs/{}", hex(&id)), bytes)
                    .await?;
            }
        }
        Ok(id)
    }

    /// Read one pack's bytes.
    pub async fn get_pack(&self, id: &PackHash) -> Result<Vec<u8>, CasError> {
        match &self.backend {
            Backend::Fs(store) => store.get("packs", &pack_file_name(id)),
            Backend::Http(store) => {
                let body = store
                    .request(reqwest::Method::GET, &format!("packs/{}", hex(id)), &[])
                    .await?
                    .ok_or_else(|| CasError::NotFound(format!("pack {}", hex(id))))?;
                if *blake3::hash(&body).as_bytes() != *id {
                    return Err(CasError::Corrupt(format!(
                        "remote pack {} does not hash to its name",
                        hex(id)
                    )));
                }
                Ok(body)
            }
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
                    .request(reqwest::Method::PUT, &format!("manifests/{}", hex(id)), bytes)
                    .await?;
                Ok(())
            }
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
        }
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
            let Some(stem) = name.strip_suffix(".pack") else { continue };
            let Ok(id) = unhex(stem) else { continue };
            if let Ok(bytes) = std::fs::read(entry.path()) {
                if let Ok(pack) = Pack::open(&bytes) {
                    out.push(PackInfo { id, chunks: pack.len() });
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
        let missing = hashes.iter().copied().filter(|h| !covered.contains(h)).collect();
        Ok(Lookup { missing, packs: packs.into_keys().collect() })
    }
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
        } else if let Some(rest) = spec.strip_prefix("https://") {
            ("https", HttpProtocol::Auto, rest)
        } else {
            return Ok(None);
        };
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
        Ok(Some(HttpStore { base, protocol, client, roots, token: None }))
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
        if self.protocol == HttpProtocol::H3 {
            return self.h3_request(method, key, body).await;
        }
        let url = self.url_for(key)?;
        let client = self.client.as_ref().expect("HTTP client");
        let mut request = client.request(method, url.clone());
        if let Some(token) = &self.token {
            request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if !body.is_empty() {
            request = request.body(body.to_vec());
        }
        let response = request
            .send()
            .await
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(CasError::Remote(format!("{url}: HTTP {}", response.status())));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        Ok(Some(bytes.to_vec()))
    }

    async fn lookup(&self, hashes: &[Digest]) -> Result<Lookup, CasError> {
        let body =
            serde_json::json!({ "hashes": hashes.iter().map(|h| hex(h)).collect::<Vec<_>>() });
        let Some(reply) = self
            .request(reqwest::Method::POST, "packs/lookup", body.to_string().as_bytes())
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
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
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

    async fn pack_ids(&self) -> Result<Vec<PackInfo>, CasError> {
        let Some(body) = self.request(reqwest::Method::GET, "packs", &[]).await? else {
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
            let id = unhex(entry.get("id").and_then(|v| v.as_str()).unwrap_or_default())?;
            let chunks = entry.get("chunks").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            out.push(PackInfo { id, chunks });
        }
        out.sort_by_key(|info| info.id);
        Ok(out)
    }

    async fn lookup_derivations(
        &self,
        drvs: &[Digest],
    ) -> Result<HashMap<Digest, Option<Digest>>, CasError> {
        let body = serde_json::json!({ "derivations": drvs.iter().map(|d| hex(d)).collect::<Vec<_>>() });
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

    async fn h3_request(
        &self,
        method: reqwest::Method,
        key: &str,
        body: &[u8],
    ) -> Result<Option<Vec<u8>>, CasError> {
        use bytes::Buf;
        use futures::future::poll_fn;

        let url = self.url_for(key)?;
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
        let close = connection.clone();
        let (mut driver, mut send_request) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .map_err(|e| CasError::Remote(format!("HTTP/3: {e}")))?;
        let driver_task = tokio::spawn(async move {
            let _ = poll_fn(|cx| driver.poll_close(cx)).await;
        });

        let uri: http::Uri = url
            .as_str()
            .parse()
            .map_err(|e| CasError::Remote(format!("{url}: {e}")))?;
        let mut builder = http::Request::builder().method(method).uri(uri);
        if let Some(token) = &self.token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        let request = builder
            .body(())
            .map_err(|e| CasError::Remote(format!("HTTP/3 request: {e}")))?;

        let result = async {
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
            if status == 404 {
                return Ok::<Option<Vec<u8>>, CasError>(None);
            }
            if !(200..300).contains(&status) {
                return Err(CasError::Remote(format!("{url}: HTTP {status}")));
            }
            let mut out = Vec::new();
            while let Some(mut chunk) = stream
                .recv_data()
                .await
                .map_err(|e| CasError::Remote(format!("HTTP/3 body: {e}")))?
            {
                let bytes = chunk.copy_to_bytes(chunk.remaining());
                out.extend_from_slice(&bytes);
            }
            Ok(Some(out))
        }
        .await;

        close.close(0u32.into(), b"done");
        driver_task.abort();
        result
    }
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
        assert_eq!(
            PackRepo::open("s3://bucket/avm").unwrap_err().to_string(),
            "remote cache error: s3: locator `s3://bucket/avm` is a gap: SigV4 object writes are \
             not compiled in; use an fs: or http2:/https: pack repository"
        );
        assert!(PackRepo::open("ftp://x/y").is_err());
    }
}
