//! AWS Signature Version 4, for the `s3:` pack repository
//! (PLAN_avm_pkg.md Sprint 8.1).
//!
//! Only the S3 header-based signing an object PUT/GET/HEAD needs: no query
//! string signing, no chunked uploads, no STS. The caller assembles the
//! headers it wants covered (`host`, `x-amz-content-sha256`, `x-amz-date`,
//! optionally `x-amz-security-token` and `range`) and gets back the
//! `Authorization` value.
//!
//! [`authorization`] is a pure function taking the timestamp explicitly, which
//! is what lets the test suite pin it against the worked example in AWS's
//! "Signature Version 4 signing process" documentation — the alternative,
//! comparing against our own output, would only prove the code is unchanged.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// The SHA-256 of the empty string: the payload hash of a GET/HEAD, and the
/// value S3 expects in `x-amz-content-sha256` for a bodyless request.
pub const EMPTY_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The signing algorithm name that prefixes every S3 `Authorization` header.
pub const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// A long-lived or session credential.
#[derive(Clone)]
pub struct Credentials {
    pub access_key: String,
    pub secret_key: String,
    /// An STS session token, sent (and signed) as `x-amz-security-token`.
    pub token: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the secret; a debug log is not a place for it.
        f.debug_struct("Credentials")
            .field("access_key", &self.access_key)
            .field("secret_key", &"<redacted>")
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::engine::hex(Sha256::digest(bytes).as_slice())
}

fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// Percent-encode one query component the way SigV4 requires (`!*'()` are the
/// only unreserved characters beyond alphanumerics and `-_.~` that AWS leaves
/// alone).
pub fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The canonical query string: parameters sorted by encoded name, then by
/// encoded value, each `name=value`.
pub fn canonical_query(params: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(name, value)| (encode(name), encode(value)))
        .collect();
    encoded.sort();
    encoded
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Cryptographic derivation of the signing key:
/// `HMAC(HMAC(HMAC(HMAC("AWS4" + secret, date), region), service), "aws4_request")`.
pub fn signing_key(secret: &str, datestamp: &str, region: &str, service: &str) -> [u8; 32] {
    let k_date = hmac(format!("AWS4{secret}").as_bytes(), datestamp.as_bytes());
    let k_region = hmac(&k_date, region.as_bytes());
    let k_service = hmac(&k_region, service.as_bytes());
    hmac(&k_service, b"aws4_request")
}

/// One request to sign.
///
/// `headers` must contain `host`, `x-amz-content-sha256` and `x-amz-date` (and
/// any other header the caller wants covered); names are matched
/// case-insensitively and signed lowercased. `amz_date` is
/// `YYYYMMDDTHHMMSSZ`; `path` is the already-encoded path and `query` the
/// output of [`canonical_query`].
pub struct SigningRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub headers: &'a [(String, String)],
    pub payload_hash: &'a str,
    pub region: &'a str,
    pub amz_date: &'a str,
}

/// The `Authorization` header for one request.
pub fn authorization(request: SigningRequest<'_>, credentials: &Credentials) -> String {
    let SigningRequest {
        method,
        path: canonical_uri,
        query: canonical_query,
        headers,
        payload_hash,
        region,
        amz_date,
    } = request;
    let datestamp = &amz_date[..8];
    let scope = format!("{datestamp}/{region}/s3/aws4_request");

    let mut signed: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    signed.sort_by(|a, b| a.0.cmp(&b.0));

    let canonical_headers: String = signed
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = signed
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let string_to_sign = format!(
        "{ALGORITHM}\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let key = signing_key(&credentials.secret_key, datestamp, region, "s3");
    let signature = crate::engine::hex(hmac(&key, string_to_sign.as_bytes()).as_slice());

    format!(
        "{ALGORITHM} Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key
    )
}

/// The current UTC time in SigV4's `YYYYMMDDTHHMMSSZ` form.
pub fn amz_date_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    amz_date(secs)
}

/// `YYYYMMDDTHHMMSSZ` for a Unix timestamp (UTC).
pub fn amz_date(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `civil_from_days`). No `chrono` dependency for one timestamp format.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_credentials() -> Credentials {
        Credentials {
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            token: None,
        }
    }

    /// AWS's worked "GET Object" example (Signature Version 4 signing process,
    /// "Example: GET Object"). Everything here is from the document: the
    /// request, the date, the credentials and the resulting signature.
    #[test]
    fn the_published_get_object_vector_signs_identically() {
        let headers = vec![
            ("host".to_string(), "examplebucket.s3.amazonaws.com".to_string()),
            ("range".to_string(), "bytes=0-9".to_string()),
            ("x-amz-content-sha256".to_string(), EMPTY_SHA256.to_string()),
            ("x-amz-date".to_string(), "20130524T000000Z".to_string()),
        ];
        let authorization = authorization(
            SigningRequest {
                method: "GET",
                path: "/test.txt",
                query: "",
                headers: &headers,
                payload_hash: EMPTY_SHA256,
                region: "us-east-1",
                amz_date: "20130524T000000Z",
            },
            &example_credentials(),
        );
        assert_eq!(
            authorization,
            "AWS4-HMAC-SHA256 \
             Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn a_session_token_is_signed_and_changes_the_signature() {
        let headers = vec![
            ("host".to_string(), "bucket.s3.example".to_string()),
            ("x-amz-content-sha256".to_string(), EMPTY_SHA256.to_string()),
            ("x-amz-date".to_string(), "20130524T000000Z".to_string()),
        ];
        let plain = authorization(
            SigningRequest {
                method: "GET",
                path: "/key",
                query: "",
                headers: &headers,
                payload_hash: EMPTY_SHA256,
                region: "us-east-1",
                amz_date: "20130524T000000Z",
            },
            &example_credentials(),
        );
        let mut with_token = headers;
        with_token.push(("x-amz-security-token".to_string(), "token".to_string()));
        let mut credentials = example_credentials();
        credentials.token = Some("token".into());
        let signed = authorization(
            SigningRequest {
                method: "GET",
                path: "/key",
                query: "",
                headers: &with_token,
                payload_hash: EMPTY_SHA256,
                region: "us-east-1",
                amz_date: "20130524T000000Z",
            },
            &credentials,
        );
        assert!(
            signed.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token"),
            "{signed}"
        );
        assert_ne!(plain, signed);
    }

    #[test]
    fn a_debug_rendering_does_not_leak_the_secret() {
        let rendered = format!("{:?}", example_credentials());
        assert!(rendered.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!rendered.contains("wJalrXUtnFEMI"));
    }

    #[test]
    fn query_parameters_are_sorted_and_encoded() {
        assert_eq!(
            canonical_query(&[("prefix", "packs/ a"), ("list-type", "2")]),
            "list-type=2&prefix=packs%2F%20a"
        );
    }

    #[test]
    fn timestamps_are_utc_and_padded() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_369_353_600), "20130524T000000Z");
        // 2024-02-29T23:59:59Z — a leap day, to catch an off-by-one in the
        // civil-date conversion.
        assert_eq!(amz_date(1_709_251_199), "20240229T235959Z");
        assert_eq!(amz_date_now().len(), 16);
        assert!(amz_date_now().ends_with('Z'));
    }
}
