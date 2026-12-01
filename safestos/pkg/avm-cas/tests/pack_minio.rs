//! The `s3:` pack repository against a real MinIO server.
//!
//! `tests/pack_s3.rs` holds the wire contract to a mock that answers exactly
//! what the code expects; this file removes the mock. MinIO validates the SigV4
//! signature, the payload hash and the range request itself, so a passing run
//! here means the backend is interoperable rather than self-consistent.
//!
//! The server is started from a `minio` binary on `PATH` (or `MINIO_BIN`). When
//! neither is found the test prints that it was skipped and returns: a machine
//! without MinIO must not fail the suite. `AVM_REQUIRE_MINIO=1` turns that skip
//! into a failure, which is what CI uses so a silently missing binary cannot
//! hide the gap.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use avm_cas::engine::{Digest, Manifest};
use avm_cas::pack::PackWriter;
use avm_cas::pack_repo::{PackRepo, S3Config};
use avm_cas::remote::block_on;
use avm_cas::sigv4::{self, Credentials, EMPTY_SHA256};

const BUCKET: &str = "avm-minio-test";
const ACCESS_KEY: &str = "minioadmin";
const SECRET_KEY: &str = "minioadmin";
const REGION: &str = "us-east-1";

struct Minio {
    child: Child,
    endpoint: String,
    _data: tempfile::TempDir,
}

impl Drop for Minio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn minio_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MINIO_BIN") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join("minio"))
        .find(|candidate| candidate.is_file())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("a loopback port")
        .local_addr()
        .unwrap()
        .port()
}

fn get(addr: &str, path: &str) -> Option<String> {
    let mut stream = TcpStream::connect(addr).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    Some(response)
}

fn wait_until_live(addr: &str, child: &mut Child) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("minio exited early with {status}"));
        }
        if let Some(response) = get(addr, "/minio/health/live") {
            if response.starts_with("HTTP/1.1 200") {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("minio did not answer /minio/health/live within 30 s".into())
}

/// Creates the bucket with a signed `PUT /<bucket>`, the same SigV4 path the
/// backend uses, so the test needs no `mc` client.
fn create_bucket(addr: &str) -> Result<(), String> {
    let amz_date = sigv4::amz_date_now();
    let headers = vec![
        ("host".to_string(), addr.to_string()),
        ("x-amz-content-sha256".to_string(), EMPTY_SHA256.to_string()),
        ("x-amz-date".to_string(), amz_date.clone()),
    ];
    let credentials = Credentials {
        access_key: ACCESS_KEY.into(),
        secret_key: SECRET_KEY.into(),
        token: None,
    };
    let authorization = sigv4::authorization(
        sigv4::SigningRequest {
            method: "PUT",
            path: &format!("/{BUCKET}"),
            query: "",
            headers: &headers,
            payload_hash: EMPTY_SHA256,
            region: REGION,
            amz_date: &amz_date,
        },
        &credentials,
    );
    let mut stream = TcpStream::connect(addr).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    write!(
        stream,
        "PUT /{BUCKET} HTTP/1.1\r\nHost: {addr}\r\n\
         x-amz-content-sha256: {EMPTY_SHA256}\r\nx-amz-date: {amz_date}\r\n\
         Authorization: {authorization}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|e| e.to_string())?;
    // 200/201 create; 409 is "already owned" from a retried start.
    if response.starts_with("HTTP/1.1 200")
        || response.starts_with("HTTP/1.1 201")
        || response.starts_with("HTTP/1.1 409")
    {
        Ok(())
    } else {
        Err(format!("bucket create failed: {response:.200}"))
    }
}

fn start_minio() -> Option<Minio> {
    let binary = match minio_binary() {
        Some(binary) => binary,
        None => {
            let message = "skipped: no `minio` on PATH and MINIO_BIN is unset";
            if std::env::var_os("AVM_REQUIRE_MINIO").is_some() {
                panic!("{message} (AVM_REQUIRE_MINIO is set)");
            }
            eprintln!("{message}");
            return None;
        }
    };
    let data = tempfile::tempdir().expect("a MinIO data directory");
    let port = free_port();
    let mut child = Command::new(&binary)
        .arg("server")
        .arg("--address")
        .arg(format!("127.0.0.1:{port}"))
        .arg(data.path())
        .env("MINIO_ROOT_USER", ACCESS_KEY)
        .env("MINIO_ROOT_PASSWORD", SECRET_KEY)
        .env("MINIO_BROWSER", "off")
        .env("MINIO_UPDATE", "off")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("start {}: {e}", binary.display()));

    let endpoint = format!("127.0.0.1:{port}");
    if let Err(message) = wait_until_live(&endpoint, &mut child) {
        let _ = child.kill();
        panic!("{message}");
    }
    create_bucket(&endpoint).unwrap_or_else(|e| panic!("{e}"));
    Some(Minio {
        child,
        endpoint: format!("http://{endpoint}"),
        _data: data,
    })
}

fn s3_repo(endpoint: &str, secret: &str) -> PackRepo {
    PackRepo::s3(
        S3Config {
            bucket: BUCKET.into(),
            prefix: "avm".into(),
            region: REGION.into(),
            endpoint: Some(endpoint.into()),
            path_style: true,
            access_key: ACCESS_KEY.into(),
            secret_key: secret.into(),
            session_token: None,
        },
        None,
    )
    .unwrap()
}

#[test]
fn the_s3_backend_round_trips_against_minio() {
    let Some(minio) = start_minio() else { return };
    let repo = s3_repo(&minio.endpoint, SECRET_KEY);
    assert!(repo.is_s3(), "the locator routed to the S3 backend");

    // Pack upload/download, listing, and a lookup that reads the trailer and
    // index over range requests rather than downloading the pack.
    let mut writer = PackWriter::new();
    let present = writer.add(b"minio payload").0;
    let absent: Digest = [0x5a; 32];
    let bytes = writer.finish(None);
    let pack_id = block_on(repo.put_pack(&bytes)).expect("PUT pack");
    assert_eq!(block_on(repo.get_pack(&pack_id)).expect("GET pack"), bytes);
    assert_eq!(
        block_on(repo.pack_ids()).expect("LIST packs"),
        [avm_cas::pack_repo::PackInfo { id: pack_id, chunks: 1 }]
    );
    let lookup = block_on(repo.lookup(&[present, absent])).expect("lookup");
    assert_eq!(lookup.missing, vec![absent]);
    assert_eq!(lookup.packs, vec![pack_id]);

    // Manifests and the derivation index, including the `not found` answer.
    let manifest = Manifest::new("minio-demo", "1.0");
    let manifest_bytes = manifest.to_bytes();
    let manifest_id = manifest.identity_digest();
    block_on(repo.put_manifest(&manifest_id, &manifest_bytes)).expect("PUT manifest");
    assert_eq!(
        block_on(repo.get_manifest(&manifest_id)).expect("GET manifest"),
        manifest_bytes
    );
    let drv: Digest = [0x33; 32];
    block_on(repo.put_derivation(&drv, &manifest_id)).expect("PUT derivation");
    let found = block_on(repo.lookup_derivations(&[drv, absent])).expect("lookup derivations");
    assert_eq!(found[&drv], Some(manifest_id));
    assert_eq!(found[&absent], None);

    // MinIO verifies the signature: a wrong secret is a 403, not a silent
    // anonymous read of whatever is public.
    let forged = s3_repo(&minio.endpoint, "not-the-secret");
    let err = block_on(forged.get_manifest(&manifest_id)).unwrap_err();
    assert!(
        err.to_string().contains("403"),
        "expected MinIO to refuse the signature, got {err}"
    );
}
