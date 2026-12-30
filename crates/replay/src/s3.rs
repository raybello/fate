//! Match replays in object storage (FATE-64, spec 07b §9), behind the `s3`
//! feature: at the end of a match the activity server PUTs its replay to
//! `replays/{activity}/{yyyy-mm-dd}/{match_id}.fatereplay.zst` through the S3
//! API. SeaweedFS runs in the dev stack (`docker-compose.dev.yml`), and any S3
//! endpoint works in production. A bucket lifecycle rule deletes replays
//! after 14 days. The dev stack's `s3-init` sets it.
//!
//! Requests are signed with AWS Signature Version 4 (HMAC-SHA256 through
//! `ring`) and sent with `ureq`, path-style (`{endpoint}/{bucket}/{key}`), so
//! the store needs no DNS tricks. The `.fatereplay` file is already one zstd
//! frame, so the `.zst` name is what it is, not a second compression.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ring::{digest, hmac};

/// `s3://bucket/key` as (bucket, key).
pub fn parse_url(url: &str) -> Option<(String, String)> {
    let (bucket, key) = url.strip_prefix("s3://")?.split_once('/')?;
    (!bucket.is_empty() && !key.is_empty()).then(|| (bucket.to_string(), key.to_string()))
}

/// Where replays go: an S3 endpoint, a bucket and its keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectStore {
    /// `http://s3:9000` or `https://s3.eu-west-1.amazonaws.com`, with no
    /// trailing slash.
    pub endpoint: String,
    /// The bucket.
    pub bucket: String,
    /// The signing region (the dev store takes any; `us-east-1` by default).
    pub region: String,
    /// Access key id.
    pub access_key: String,
    /// Secret key.
    pub secret_key: String,
}

impl ObjectStore {
    /// From `FATE_S3_ENDPOINT`, `FATE_S3_BUCKET`, `FATE_S3_ACCESS_KEY`,
    /// `FATE_S3_SECRET_KEY` and `FATE_S3_REGION` (optional), or `None` when
    /// the endpoint is not set.
    pub fn from_env() -> Option<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Some(Self {
            endpoint: var("FATE_S3_ENDPOINT")?.trim_end_matches('/').to_string(),
            bucket: var("FATE_S3_BUCKET").unwrap_or_else(|| "fate-replays".into()),
            region: var("FATE_S3_REGION").unwrap_or_else(|| "us-east-1".into()),
            access_key: var("FATE_S3_ACCESS_KEY")?,
            secret_key: var("FATE_S3_SECRET_KEY")?,
        })
    }

    /// Downloads `key` (the replay viewer opening a reported match).
    pub fn get(&self, key: &str) -> Result<Vec<u8>, String> {
        install_tls();
        let path = format!("/{}/{}", self.bucket, uri_encode(key, false));
        let host = self
            .endpoint
            .split_once("://")
            .map_or(self.endpoint.as_str(), |(_, h)| h)
            .to_string();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let hash = hex(digest::digest(&digest::SHA256, b"").as_ref());
        let amz_date = amz_date(now);
        let headers = [
            ("host", host),
            ("x-amz-content-sha256", hash.clone()),
            ("x-amz-date", amz_date.clone()),
        ];
        let auth = sign(
            "GET",
            &path,
            "",
            &headers,
            &hash,
            &amz_date,
            &self.region,
            &self.access_key,
            &self.secret_key,
        );
        let mut r = ureq::get(&format!("{}{path}", self.endpoint))
            .header("x-amz-content-sha256", &hash)
            .header("x-amz-date", &amz_date)
            .header("Authorization", &auth)
            .call()
            .map_err(|e| e.to_string())?;
        r.body_mut()
            .with_config()
            .limit(256 << 20)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }

    /// Uploads `body` to `key`, trying up to 3 times a second apart.
    pub fn put(&self, key: &str, body: &[u8], content_type: &str) -> Result<(), String> {
        install_tls();
        let path = format!("/{}/{}", self.bucket, uri_encode(key, false));
        let host = self
            .endpoint
            .split_once("://")
            .map_or(self.endpoint.as_str(), |(_, h)| h)
            .to_string();
        let mut last = String::new();
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(1));
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let hash = hex(digest::digest(&digest::SHA256, body).as_ref());
            let amz_date = amz_date(now);
            let headers = [
                ("content-type", content_type.to_string()),
                ("host", host.clone()),
                ("x-amz-content-sha256", hash.clone()),
                ("x-amz-date", amz_date.clone()),
            ];
            let auth = sign(
                "PUT",
                &path,
                "",
                &headers,
                &hash,
                &amz_date,
                &self.region,
                &self.access_key,
                &self.secret_key,
            );
            let r = ureq::put(&format!("{}{path}", self.endpoint))
                .header("Content-Type", content_type)
                .header("x-amz-content-sha256", &hash)
                .header("x-amz-date", &amz_date)
                .header("Authorization", &auth)
                .send(body);
            match r {
                Ok(_) => return Ok(()),
                Err(e) => last = e.to_string(),
            }
        }
        Err(last)
    }
}

/// rustls on `ring`, once per process. rustls deprecates its ring provider
/// for lacking post-quantum key exchange; its alternative, aws-lc-rs, needs a
/// C toolchain on every platform we build, and a replay upload carries no
/// long-lived secret.
#[allow(deprecated)]
fn install_tls() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// The key of a match's replay (07b §9).
pub fn replay_key(activity: &str, unix_s: u64, match_id: u64) -> String {
    let (y, m, d) = civil(unix_s / 86_400);
    format!("replays/{activity}/{y:04}-{m:02}-{d:02}/{match_id}.fatereplay.zst")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The date of day `days` since 1970-01-01 (Howard Hinnant's algorithm).
fn civil(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `YYYYMMDDTHHMMSSZ`.
fn amz_date(unix_s: u64) -> String {
    let (y, m, d) = civil(unix_s / 86_400);
    let s = unix_s % 86_400;
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// SigV4's URI encoding: everything but `A-Za-z0-9-_.~` (and `/` in paths).
fn uri_encode(s: &str, encode_slash: bool) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (c as char).to_string()
            }
            b'/' if !encode_slash => "/".into(),
            _ => format!("%{c:02X}"),
        })
        .collect()
}

/// The `Authorization` header for a request (AWS Signature Version 4).
/// `headers` are (lower-case name, value), sorted by name, and all of them
/// are signed.
#[allow(clippy::too_many_arguments)]
fn sign(
    method: &str,
    path: &str,
    query: &str,
    headers: &[(&str, String)],
    payload_hash: &str,
    amz_date: &str,
    region: &str,
    access_key: &str,
    secret_key: &str,
) -> String {
    let canonical_headers: String = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect();
    let signed: Vec<&str> = headers.iter().map(|(k, _)| *k).collect();
    let signed = signed.join(";");
    let canonical =
        format!("{method}\n{path}\n{query}\n{canonical_headers}\n{signed}\n{payload_hash}");
    let date = &amz_date[..8];
    let scope = format!("{date}/{region}/s3/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(digest::digest(&digest::SHA256, canonical.as_bytes()).as_ref())
    );
    let mac = |key: &[u8], msg: &str| {
        hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), msg.as_bytes())
            .as_ref()
            .to_vec()
    };
    let k = mac(format!("AWS4{secret_key}").as_bytes(), date);
    let k = mac(&k, region);
    let k = mac(&k, "s3");
    let k = mac(&k, "aws4_request");
    let signature = hex(&mac(&k, &to_sign));
    format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed}, Signature={signature}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AWS's own example ("GET Object", the SigV4 for S3 documentation).
    #[test]
    fn signs_the_aws_documentation_example() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let auth = sign(
            "GET",
            "/test.txt",
            "",
            &[
                ("host", "examplebucket.s3.amazonaws.com".into()),
                ("range", "bytes=0-9".into()),
                ("x-amz-content-sha256", empty.into()),
                ("x-amz-date", "20130524T000000Z".into()),
            ],
            empty,
            "20130524T000000Z",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        assert!(
            auth.ends_with(
                "Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
            ),
            "{auth}"
        );
    }

    #[test]
    fn s3_urls_parse() {
        assert_eq!(
            parse_url("s3://fate-replays/replays/a/2026-12-30/0.fatereplay.zst"),
            Some((
                "fate-replays".into(),
                "replays/a/2026-12-30/0.fatereplay.zst".into()
            ))
        );
        assert_eq!(parse_url("s3://bucket"), None);
        assert_eq!(parse_url("/tmp/x.fatereplay"), None);
    }

    #[test]
    fn replay_keys_follow_the_spec() {
        // 2026-12-29 23:59:59 UTC.
        assert_eq!(
            replay_key("activity.yard_skirmish", 1_798_588_799, 42),
            "replays/activity.yard_skirmish/2026-12-29/42.fatereplay.zst"
        );
        assert_eq!(amz_date(1_798_588_799), "20261229T235959Z");
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }
}
