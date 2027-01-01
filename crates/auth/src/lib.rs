//! `fate-auth`: the dev identity provider (FATE-99, ADR 0016).
//!
//! A minimal OpenID Connect issuer for development and tests, so sign-in and
//! account linking run end to end with no third party. Production uses a
//! real provider. SpacetimeDB checks the tokens itself, and this crate never
//! sees a player's game account.
//!
//! - **Discovery and keys:** `/.well-known/openid-configuration` and
//!   `/jwks.json`. SpacetimeDB fetches them to check a token.
//! - **Sign-in:** `/authorize` shows a sign-in form, where any email will do,
//!   then redirects back with a code (the authorization code flow with PKCE
//!   S256, a top-level redirect). Like the owner's Auth0 tenant, only the
//!   passwordless email connection is on: a request without
//!   `connection=email` goes back with Auth0's error. `/token` exchanges the code for an
//!   id_token, with CORS so the game's page can call it.
//! - **Tokens** are ES256 JWTs. SpacetimeDB refuses EdDSA.
//!
//! [`DevIssuer::mint`] signs a token directly, for tests.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

/// The crate's package name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Internal crates this one depends on (docs/architecture/overview.md).
pub const INTERNAL_DEPS: &[&str] = &[];

/// The audience the game's tokens are for.
pub const AUDIENCE: &str = "fate";

/// The key id in the JWKS.
const KID: &str = "fate-dev-1";

/// URL-safe base64 with no padding (RFC 4648 §5), as JWTs use.
pub fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A dev issuer: its URL and its signing key.
pub struct DevIssuer {
    issuer: String,
    key: EcdsaKeyPair,
    rng: SystemRandom,
}

impl DevIssuer {
    /// An issuer at `issuer` (its public URL, no trailing slash) signing
    /// with the PKCS#8 key `pkcs8`.
    pub fn from_pkcs8(issuer: &str, pkcs8: &[u8]) -> Result<Self> {
        let rng = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, &rng)
            .map_err(|e| anyhow!("not a P-256 PKCS#8 key: {e}"))?;
        Ok(Self {
            issuer: issuer.trim_end_matches('/').into(),
            key,
            rng,
        })
    }

    /// A new P-256 key, as PKCS#8.
    pub fn generate_pkcs8() -> Result<Vec<u8>> {
        let doc =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|e| anyhow!("generating a key: {e}"))?;
        Ok(doc.as_ref().to_vec())
    }

    /// An issuer with a fresh key, for tests.
    pub fn ephemeral(issuer: &str) -> Result<Self> {
        Self::from_pkcs8(issuer, &Self::generate_pkcs8()?)
    }

    /// The issuer URL (`iss`).
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// The discovery document.
    pub fn discovery(&self) -> serde_json::Value {
        let i = &self.issuer;
        serde_json::json!({
            "issuer": i,
            "authorization_endpoint": format!("{i}/authorize"),
            "token_endpoint": format!("{i}/token"),
            "jwks_uri": format!("{i}/jwks.json"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["ES256"],
            "code_challenge_methods_supported": ["S256"],
            "scopes_supported": ["openid", "email"],
        })
    }

    /// The public key, as a JWKS.
    pub fn jwks(&self) -> serde_json::Value {
        // Uncompressed point: 0x04, then x and y.
        let p = self.key.public_key().as_ref();
        serde_json::json!({"keys": [{
            "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": KID,
            "x": b64url(&p[1..33]), "y": b64url(&p[33..65]),
        }]})
    }

    /// An id_token for `subject` (and `email`), good for `ttl_s`.
    pub fn mint(&self, subject: &str, email: Option<&str>, ttl_s: u64) -> Result<String> {
        self.mint_for(subject, AUDIENCE, email, ttl_s)
    }

    /// [`mint`](Self::mint) for another audience: a token some other
    /// application of the same provider would get, for tests.
    pub fn mint_for(
        &self,
        subject: &str,
        audience: &str,
        email: Option<&str>,
        ttl_s: u64,
    ) -> Result<String> {
        let now = now_s();
        let header = serde_json::json!({"alg": "ES256", "typ": "JWT", "kid": KID});
        let mut claims = serde_json::json!({
            "iss": self.issuer, "sub": subject, "aud": [audience],
            "iat": now, "exp": now + ttl_s,
        });
        if let Some(e) = email {
            claims["email"] = e.into();
        }
        let signing = format!(
            "{}.{}",
            b64url(header.to_string().as_bytes()),
            b64url(claims.to_string().as_bytes())
        );
        let sig = self
            .key
            .sign(&self.rng, signing.as_bytes())
            .map_err(|e| anyhow!("signing: {e}"))?;
        Ok(format!("{signing}.{}", b64url(sig.as_ref())))
    }

    fn random_code(&self) -> Result<String> {
        let mut b = [0u8; 24];
        self.rng.fill(&mut b).map_err(|e| anyhow!("rng: {e}"))?;
        Ok(b64url(&b))
    }
}

/// A code waiting for `/token`.
struct Pending {
    subject: String,
    redirect_uri: String,
    challenge: String,
    expires_s: u64,
}

/// The HTTP side: serves the issuer on `listener` until the process ends,
/// one thread per connection. Only redirect URIs on `localhost` or
/// `127.0.0.1` are accepted: it is a dev provider.
pub fn serve(listener: TcpListener, issuer: Arc<DevIssuer>) {
    let codes: Arc<Mutex<BTreeMap<String, Pending>>> = Arc::default();
    for stream in listener.incoming().flatten() {
        let (issuer, codes) = (issuer.clone(), codes.clone());
        std::thread::spawn(move || {
            if let Err(e) = handle(stream, &issuer, &codes) {
                eprintln!("fate-auth: {e:#}");
            }
        });
    }
}

struct Request {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    form: BTreeMap<String, String>,
}

fn read_request(stream: &TcpStream) -> Result<Request> {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().context("empty request")?.to_string();
    let target = parts.next().context("no path")?.to_string();
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        r.read_line(&mut h)?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().context("content-length")?;
        }
    }
    if length > 64 * 1024 {
        bail!("request body too large");
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body)?;
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    Ok(Request {
        method,
        path: path.into(),
        query: parse_form(q),
        form: parse_form(&String::from_utf8_lossy(&body)),
    })
}

/// `application/x-www-form-urlencoded`.
pub fn parse_form(s: &str) -> BTreeMap<String, String> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Some((decode(k)?, decode(v)?))
        })
        .collect()
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (c as char).to_string()
            }
            _ => format!("%{c:02X}"),
        })
        .collect()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn local_redirect(uri: &str) -> bool {
    [
        "http://localhost",
        "http://127.0.0.1",
        "https://localhost",
        "https://127.0.0.1",
    ]
    .iter()
    .any(|p| {
        uri.strip_prefix(p)
            .is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))
    })
}

fn respond(mut s: &TcpStream, status: &str, kind: &str, extra: &str, body: &str) -> Result<()> {
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\nCache-Control: no-store\r\n\
         Connection: close\r\n{extra}\r\n{body}",
        body.len()
    )?;
    Ok(())
}

fn json(s: &TcpStream, status: &str, v: &serde_json::Value) -> Result<()> {
    respond(s, status, "application/json", "", &v.to_string())
}

/// The one connection the dev provider has: the passwordless email code
/// (Auth0's `connection=email`).
pub const CONNECTION: &str = "email";

/// Where a refused authorize request goes: back to the client with Auth0's
/// error for a connection that is not on.
fn refusal(uri: &str, state: Option<&str>) -> String {
    let sep = if uri.contains('?') { '&' } else { '?' };
    let state = state.map_or(String::new(), |st| format!("&state={}", encode(st)));
    format!(
        "{uri}{sep}error=invalid_request&error_description={}{state}",
        encode("the connection is not enabled")
    )
}

fn handle(
    stream: TcpStream,
    issuer: &DevIssuer,
    codes: &Mutex<BTreeMap<String, Pending>>,
) -> Result<()> {
    let req = read_request(&stream)?;
    let s = &stream;
    match (req.method.as_str(), req.path.as_str()) {
        ("OPTIONS", _) => respond(s, "204 No Content", "text/plain", "", ""),
        ("GET", "/.well-known/openid-configuration") => json(s, "200 OK", &issuer.discovery()),
        ("GET", "/jwks.json") => json(s, "200 OK", &issuer.jwks()),
        ("GET", "/authorize") => {
            let q = &req.query;
            let uri = q.get("redirect_uri").map_or("", String::as_str);
            if !local_redirect(uri)
                || q.get("code_challenge_method").map(String::as_str) != Some("S256")
            {
                return respond(
                    s,
                    "400 Bad Request",
                    "text/plain",
                    "",
                    "dev provider: a localhost redirect_uri and PKCE S256 are required",
                );
            }
            // Like the owner's Auth0 tenant (FATE-99): only the passwordless
            // email connection is on, and asking for any other (or none) is
            // refused back at the redirect URI, as Auth0 does.
            if q.get("connection").map(String::as_str) != Some(CONNECTION) {
                let to = refusal(uri, q.get("state").map(String::as_str));
                return respond(
                    s,
                    "302 Found",
                    "text/plain",
                    &format!("Location: {to}\r\n"),
                    "",
                );
            }
            let hidden: String = ["redirect_uri", "state", "code_challenge", "client_id"]
                .iter()
                .map(|k| {
                    format!(
                        "<input type=hidden name={k} value=\"{}\">",
                        escape_html(q.get(*k).map_or("", String::as_str))
                    )
                })
                .collect();
            let page = format!(
                "<!doctype html><meta charset=utf-8><title>Fate dev sign-in</title>\
                 <h1>Fate dev sign-in</h1><p>Development only: any email signs in, with no password.</p>\
                 <form method=post action=/authorize>{hidden}<label>Email <input name=email type=email required autofocus></label> \
                 <button>Sign in</button></form>"
            );
            respond(s, "200 OK", "text/html; charset=utf-8", "", &page)
        }
        ("POST", "/authorize") => {
            let f = &req.form;
            let uri = f.get("redirect_uri").cloned().unwrap_or_default();
            let email = f
                .get("email")
                .map(|e| e.trim().to_lowercase())
                .unwrap_or_default();
            if !local_redirect(&uri) || email.is_empty() {
                return respond(s, "400 Bad Request", "text/plain", "", "bad sign-in");
            }
            let code = issuer.random_code()?;
            codes.lock().expect("lock").insert(
                code.clone(),
                Pending {
                    subject: format!("dev:{email}"),
                    redirect_uri: uri.clone(),
                    challenge: f.get("code_challenge").cloned().unwrap_or_default(),
                    expires_s: now_s() + 120,
                },
            );
            let sep = if uri.contains('?') { '&' } else { '?' };
            let state = f
                .get("state")
                .map_or(String::new(), |st| format!("&state={}", encode(st)));
            let to = format!("{uri}{sep}code={}{state}", encode(&code));
            respond(
                s,
                "302 Found",
                "text/plain",
                &format!("Location: {to}\r\n"),
                "",
            )
        }
        ("POST", "/token") => {
            let f = &req.form;
            let Some(p) = f
                .get("code")
                .and_then(|c| codes.lock().expect("lock").remove(c))
            else {
                return json(
                    s,
                    "400 Bad Request",
                    &serde_json::json!({"error": "invalid_grant"}),
                );
            };
            let verifier = f.get("code_verifier").map_or("", String::as_str);
            let challenge =
                b64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
            if p.expires_s < now_s()
                || f.get("redirect_uri") != Some(&p.redirect_uri)
                || challenge != p.challenge
            {
                return json(
                    s,
                    "400 Bad Request",
                    &serde_json::json!({"error": "invalid_grant"}),
                );
            }
            let email = p.subject.strip_prefix("dev:");
            let id_token = issuer.mint(&p.subject, email, 3600)?;
            json(
                s,
                "200 OK",
                &serde_json::json!({"id_token": id_token, "token_type": "Bearer", "expires_in": 3600}),
            )
        }
        _ => respond(s, "404 Not Found", "text/plain", "", "not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_rfc_4648() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"foob"), "Zm9vYg");
        assert_eq!(b64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn a_minted_token_verifies_with_the_published_key() {
        let i = DevIssuer::ephemeral("http://127.0.0.1:1").unwrap();
        let t = i.mint("dev:a@b.c", Some("a@b.c"), 60).unwrap();
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let p = i.key.public_key().as_ref();
        let key =
            ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, p);
        let sig = decode_b64url(parts[2]);
        key.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .expect("signature");
        assert_eq!(i.jwks()["keys"][0]["crv"], "P-256");
    }

    fn decode_b64url(s: &str) -> Vec<u8> {
        let val = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            _ => 63,
        };
        let mut out = vec![];
        for ch in s.as_bytes().chunks(4) {
            let n = ch
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, c)| n | u32::from(val(*c)) << (18 - 6 * i));
            for i in 0..ch.len() - 1 {
                out.push((n >> (16 - 8 * i)) as u8);
            }
        }
        out
    }

    #[test]
    fn another_connection_is_refused_as_auth0_does() {
        assert_eq!(
            refusal("http://127.0.0.1:47120/callback", Some("s 1")),
            "http://127.0.0.1:47120/callback?error=invalid_request&error_description=the%20connection%20is%20not%20enabled&state=s%201"
        );
        assert_eq!(
            refusal("http://localhost:8085/play/?x=1", None),
            "http://localhost:8085/play/?x=1&error=invalid_request&error_description=the%20connection%20is%20not%20enabled"
        );
    }

    #[test]
    fn only_local_redirects() {
        assert!(local_redirect("http://localhost:8080/play/"));
        assert!(local_redirect("http://127.0.0.1/cb"));
        assert!(!local_redirect("http://localhost.evil.example/"));
        assert!(!local_redirect("https://example.com/"));
        assert_eq!(parse_form("a=1+2&b=%2Fx")["a"], "1 2");
    }
}
