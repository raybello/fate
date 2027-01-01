//! Desktop sign-in (FATE-99, ADR 0016, docs/architecture/auth.md).
//!
//! Online only with `--meta <SpacetimeDB URL>` (and `--meta-db`); the game
//! otherwise plays on its solo store as before.
//!
//! - **The token** is kept in the OS keychain through the `keyring` crate:
//!   the macOS Keychain, Windows Credential Manager, or the Secret Service on
//!   Linux. It is the account's anonymous SpacetimeDB token, made on first
//!   sign-in (`POST /v1/identity`). `--sign-out` deletes it.
//! - **Calls** go over HTTP to `/v1/database/<db>/call/meta_call` with
//!   `ureq`, encoded with `fate_meta::wire`, as the web client's do.
//! - **Linking and recovery** open the system browser at the identity
//!   provider (OAuth for native apps, RFC 8252: a loopback redirect to
//!   `http://127.0.0.1:<port>/callback` and PKCE). The game waits for the code
//!   on that port, exchanges it for an id_token, then links (`FinishLink`
//!   with the id_token) or recovers (the provider's account attaches a fresh
//!   anonymous identity of this machine's own, whose token goes in the
//!   keychain).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use fate_meta::wire::{Call, Reply, decode, encode};
use fate_meta::{AccountView, MetaError};
use ring::rand::{SecureRandom, SystemRandom};

/// The keychain entry's service and user names.
const SERVICE: &str = "io.github.raybello.fate";
const USER: &str = "spacetimedb-token";

/// Where the token lives: the OS keychain, or memory in tests.
pub trait TokenStore {
    /// The token, if one is kept.
    fn get(&self) -> Result<Option<String>>;
    /// Keeps `token`.
    fn set(&self, token: &str) -> Result<()>;
    /// Forgets it.
    fn clear(&self) -> Result<()>;
}

/// The OS keychain, under a service name.
pub struct Keychain(pub &'static str);

impl Keychain {
    /// The game's own entry.
    pub const APP: Keychain = Keychain(SERVICE);

    fn entry(&self) -> Result<keyring::Entry> {
        keyring::Entry::new(self.0, USER).map_err(|e| anyhow!("keychain: {e}"))
    }
}

impl TokenStore for Keychain {
    fn get(&self) -> Result<Option<String>> {
        match self.entry()?.get_password() {
            Ok(t) => Ok(Some(t)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow!("keychain: {e}")),
        }
    }
    fn set(&self, token: &str) -> Result<()> {
        self.entry()?
            .set_password(token)
            .map_err(|e| anyhow!("keychain: {e}"))
    }
    fn clear(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(anyhow!("keychain: {e}")),
        }
    }
}

/// A meta store over HTTP.
#[derive(Clone, Debug)]
pub struct Meta {
    /// SpacetimeDB's URL, no trailing slash.
    pub url: String,
    /// The database.
    pub db: String,
}

/// rustls on `ring`, once (see `fate_server_activity::upload`).
#[allow(deprecated)]
fn install_tls() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn agent() -> ureq::Agent {
    install_tls();
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .new_agent()
}

impl Meta {
    /// A new anonymous identity's token.
    pub fn new_identity(&self) -> Result<String> {
        let body: serde_json::Value = agent()
            .post(&format!("{}/v1/identity", self.url))
            .send_empty()?
            .body_mut()
            .read_json()?;
        body["token"]
            .as_str()
            .map(str::to_string)
            .context("no token in /v1/identity's reply")
    }

    /// One `meta_call` as `token`.
    pub fn call(&self, token: &str, call: &Call) -> Result<Reply> {
        let args = serde_json::json!([encode(call)]);
        let hex: String = agent()
            .post(&format!(
                "{}/v1/database/{}/call/meta_call",
                self.url, self.db
            ))
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .send(args.to_string())?
            .body_mut()
            .read_json()?;
        let bytes = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16))
            .collect::<Result<Vec<u8>, _>>()?;
        decode::<Result<Reply, MetaError>>(&bytes)
            .map_err(|e| anyhow!("meta_call reply: {e}"))?
            .map_err(|e| anyhow!("meta store: {e}"))
    }

    fn account(&self, token: &str, call: &Call) -> Result<AccountView> {
        match self.call(token, call)? {
            Reply::Account(a) => Ok(a),
            other => bail!("unexpected reply {other:?}"),
        }
    }

    /// Signs in with the kept token, or a new identity whose token is then
    /// kept.
    pub fn sign_in(&self, store: &dyn TokenStore) -> Result<AccountView> {
        let token = match store.get()? {
            Some(t) => t,
            None => {
                let t = self.new_identity()?;
                store.set(&t)?;
                t
            }
        };
        self.account(
            &token,
            &Call::SignIn {
                display_name: "Player".into(),
            },
        )
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| anyhow!("no system randomness"))?;
    Ok(b)
}

fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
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

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

/// A query value as text: `%XX` escapes and `+` for a space.
fn percent_decode(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                {
                    Some(x) => {
                        out.push(x);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Which of the provider's connections the sign-in asks for: its
/// passwordless email, where a one-time code is sent by email (Auth0's
/// `connection=email`, docs/guides/sign-in-provider.md). The dev provider
/// ignores it.
pub const CONNECTION: &str = "email";

/// Percent-encodes a query value (RFC 3986 unreserved characters kept).
fn enc(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (c as char).to_string()
            }
            _ => format!("%{c:02X}"),
        })
        .collect()
}

/// The authorization request: the code flow with PKCE S256, for the
/// passwordless email connection only.
fn authorize_url(
    authorize: &str,
    client: &str,
    redirect: &str,
    state: &str,
    challenge: &str,
) -> String {
    format!(
        "{authorize}?response_type=code&client_id={}&redirect_uri={}&scope=openid%20email&connection={CONNECTION}&state={}&code_challenge={}&code_challenge_method=S256",
        enc(client),
        enc(redirect),
        enc(state),
        enc(challenge),
    )
}

/// The provider's reply on the redirect: its code, if it is for this
/// sign-in (`state`) and not an error such as a connection the tenant has
/// not enabled for this application.
fn callback_code(query: &str, state: &str) -> Result<String> {
    if query_value(query, "state").as_deref() != Some(state) {
        bail!("the provider's reply is not for this sign-in");
    }
    if let Some(e) = query_value(query, "error") {
        let why = query_value(query, "error_description").unwrap_or_default();
        bail!("the provider refused the sign-in: {e}: {why}");
    }
    query_value(query, "code").context("no code in the provider's reply")
}

/// Waits on the loopback listener for the browser to come back to
/// `/callback`, answers it with a page, and returns the query. Other
/// requests (a favicon, a stray probe) get a 404 and are skipped.
fn wait_for_callback(listener: &TcpListener) -> Result<String> {
    loop {
        let (mut stream, _) = listener.accept()?;
        // A browser may open a connection ahead and send nothing on it.
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut line = String::new();
        if BufReader::new(&stream).read_line(&mut line).is_err() {
            continue;
        }
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != "/callback" {
            let _ = write!(
                stream,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            continue;
        }
        let page = if query_value(query, "error").is_some() {
            "<!doctype html><meta charset=utf-8><title>Fate</title><p>Sign-in did not finish. Return to Fate to see why."
        } else {
            "<!doctype html><meta charset=utf-8><title>Fate</title><p>Signed in. You can close this tab and return to Fate."
        };
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        )?;
        return Ok(query.to_string());
    }
}

/// An identity provider: the OIDC issuer and this client's id.
#[derive(Clone, Debug)]
pub struct Provider {
    /// The issuer URL.
    pub issuer: String,
    /// The OAuth client id.
    pub client: String,
    /// The loopback port the provider redirects to: 0 for any free one (the
    /// dev provider takes any), or the one registered with a provider that
    /// wants the exact callback URL (Auth0, docs/guides/sign-in-provider.md).
    pub port: u16,
}

/// A value baked in at build time (`FATE_OIDC_*`, set by the release
/// workflow from repository variables); an empty one counts as unset.
fn built(value: Option<&'static str>) -> Option<&'static str> {
    value.filter(|v| !v.trim().is_empty())
}

impl Provider {
    /// The provider this build was made for: the flags, else the
    /// `FATE_OIDC_ISSUER`, `FATE_OIDC_DESKTOP_CLIENT` and
    /// `FATE_OIDC_LOOPBACK_PORT` the build was made with, else the dev
    /// provider's client id and any port. `None` without an issuer.
    pub fn configured(
        issuer: Option<&str>,
        client: Option<&str>,
        port: Option<u16>,
    ) -> Result<Option<Self>> {
        let Some(issuer) = issuer.or(built(option_env!("FATE_OIDC_ISSUER"))) else {
            return Ok(None);
        };
        let port = match (port, built(option_env!("FATE_OIDC_LOOPBACK_PORT"))) {
            (Some(p), _) => p,
            (None, Some(p)) => p
                .trim()
                .parse()
                .with_context(|| format!("FATE_OIDC_LOOPBACK_PORT {p:?} is not a port"))?,
            (None, None) => 0,
        };
        Ok(Some(Self {
            issuer: issuer.to_string(),
            client: client
                .or(built(option_env!("FATE_OIDC_DESKTOP_CLIENT")))
                .unwrap_or("fate-desktop")
                .to_string(),
            port,
        }))
    }

    /// Signs in with the provider in the system browser and returns its
    /// id_token: the code flow with PKCE and a loopback redirect.
    /// `open` opens a URL (the browser; tests drive it themselves).
    pub fn id_token(&self, open: &dyn Fn(&str) -> Result<()>) -> Result<String> {
        let a = agent();
        let disc: serde_json::Value = a
            .get(&format!(
                "{}/.well-known/openid-configuration",
                self.issuer.trim_end_matches('/')
            ))
            .call()?
            .body_mut()
            .read_json()?;
        let field = |k: &str| {
            disc[k]
                .as_str()
                .map(str::to_string)
                .with_context(|| format!("no {k} in the provider's discovery"))
        };
        let (authorize, token_url) = (field("authorization_endpoint")?, field("token_endpoint")?);
        let listener = TcpListener::bind(("127.0.0.1", self.port)).with_context(|| {
            format!(
                "the sign-in's loopback port 127.0.0.1:{} is taken: close what uses it and try again",
                self.port
            )
        })?;
        let redirect = format!(
            "http://127.0.0.1:{}/callback",
            listener.local_addr()?.port()
        );
        let verifier = b64url(&random::<32>()?);
        let challenge =
            b64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
        let state = b64url(&random::<16>()?);
        let url = authorize_url(&authorize, &self.client, &redirect, &state, &challenge);
        open(&url)?;
        // The browser comes back to the loopback port with the code.
        let query = wait_for_callback(&listener)?;
        let code = callback_code(&query, &state)?;
        let body: serde_json::Value = a
            .post(&token_url)
            .send_form([
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("client_id", self.client.as_str()),
                ("code_verifier", verifier.as_str()),
            ])?
            .body_mut()
            .read_json()?;
        body["id_token"]
            .as_str()
            .map(str::to_string)
            .context("no id_token from the provider")
    }
}

impl Meta {
    /// Links this machine's account to the provider (FATE-99 `link`).
    pub fn link(&self, store: &dyn TokenStore, id_token: &str) -> Result<AccountView> {
        let token = store
            .get()?
            .context("not signed in: start with --meta first")?;
        let secret = random::<16>()?;
        self.call(&token, &Call::BeginLink { secret })?;
        self.account(id_token, &Call::FinishLink { secret })
    }

    /// Recovers the provider's account on this machine: a fresh identity of
    /// its own is attached to it, and its token replaces the kept one.
    pub fn recover(&self, store: &dyn TokenStore, id_token: &str) -> Result<AccountView> {
        self.account(
            id_token,
            &Call::SignIn {
                display_name: "Player".into(),
            },
        )?;
        let secret = random::<16>()?;
        self.call(id_token, &Call::BeginLink { secret })?;
        let fresh = self.new_identity()?;
        let acc = self.account(&fresh, &Call::FinishLink { secret })?;
        store.set(&fresh)?;
        Ok(acc)
    }
}

/// Opens `url` in the system browser.
pub fn open_browser(url: &str) -> Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url).spawn().context("opening the browser")?;
    eprintln!("fate: sign in in your browser: {url}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_flags_choose_the_provider_over_the_build() {
        let p = Provider::configured(
            Some("https://fate.us.auth0.com/"),
            Some("abc123"),
            Some(47120),
        )
        .unwrap()
        .expect("an issuer");
        assert_eq!(p.issuer, "https://fate.us.auth0.com/");
        assert_eq!(p.client, "abc123");
        assert_eq!(p.port, 47120);
        assert_eq!(built(Some("  ")), None);
        assert_eq!(built(Some("x")), Some("x"));
    }

    /// A token store in memory.
    #[derive(Default)]
    pub struct Memory(pub RefCell<Option<String>>);

    impl TokenStore for Memory {
        fn get(&self) -> Result<Option<String>> {
            Ok(self.0.borrow().clone())
        }
        fn set(&self, t: &str) -> Result<()> {
            *self.0.borrow_mut() = Some(t.into());
            Ok(())
        }
        fn clear(&self) -> Result<()> {
            *self.0.borrow_mut() = None;
            Ok(())
        }
    }

    /// The real keychain, under a test entry of its own, when
    /// FATE_TEST_KEYCHAIN is set (it may prompt on some desktops).
    #[test]
    fn the_keychain_keeps_and_forgets_a_token() {
        if std::env::var("FATE_TEST_KEYCHAIN").is_err() {
            eprintln!("skipped: set FATE_TEST_KEYCHAIN");
            return;
        }
        let k = Keychain("io.github.raybello.fate.test");
        k.clear().unwrap();
        assert_eq!(k.get().unwrap(), None);
        k.set("token-123").unwrap();
        assert_eq!(k.get().unwrap().as_deref(), Some("token-123"));
        k.clear().unwrap();
        assert_eq!(k.get().unwrap(), None);
    }

    #[test]
    fn query_values_and_base64url() {
        assert_eq!(
            query_value("code=a%2Fb&state=xy", "code").as_deref(),
            Some("a/b")
        );
        assert_eq!(
            query_value("code=a&state=xy", "state").as_deref(),
            Some("xy")
        );
        assert_eq!(b64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn the_authorize_request_asks_for_the_email_code_only() {
        let url = authorize_url(
            "https://fate-playtest.us.auth0.com/authorize",
            "aguoCcwME5ST5NIBcuIRKBC1wR0Xww6w",
            "http://127.0.0.1:47120/callback",
            "st",
            "ch",
        );
        let (base, q) = url.split_once('?').unwrap();
        assert_eq!(base, "https://fate-playtest.us.auth0.com/authorize");
        for (k, v) in [
            ("response_type", "code"),
            ("client_id", "aguoCcwME5ST5NIBcuIRKBC1wR0Xww6w"),
            ("redirect_uri", "http://127.0.0.1:47120/callback"),
            ("scope", "openid email"),
            ("connection", "email"),
            ("state", "st"),
            ("code_challenge", "ch"),
            ("code_challenge_method", "S256"),
        ] {
            assert_eq!(query_value(q, k).as_deref(), Some(v), "{k}");
        }
    }

    #[test]
    fn the_reply_gives_the_code_or_says_why_not() {
        assert_eq!(callback_code("code=abc&state=s1", "s1").unwrap(), "abc");
        let e = callback_code("code=abc&state=other", "s1").unwrap_err();
        assert!(e.to_string().contains("not for this sign-in"), "{e}");
        // What Auth0 sends while the email connection is off for the app.
        let q = "error=invalid_request&error_description=the%20connection%20is%20not%20enabled&state=s1&iss=https%3A%2F%2Ffate-playtest.us.auth0.com%2F";
        let e = callback_code(q, "s1").unwrap_err().to_string();
        assert_eq!(
            e,
            "the provider refused the sign-in: invalid_request: the connection is not enabled"
        );
        assert_eq!(percent_decode("a+b%2Fc%zz%4"), "a b/c%zz%4");
    }

    #[test]
    fn the_loopback_catches_the_redirect() {
        use std::io::Read;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            let get = |target: &str| {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
                let mut reply = String::new();
                s.read_to_string(&mut reply).unwrap();
                reply
            };
            // A connection that says nothing, a favicon, then the redirect.
            let idle = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            let favicon = get("/favicon.ico");
            let back = get("/callback?code=c0de&state=s1");
            drop(idle);
            (favicon, back)
        });
        let query = wait_for_callback(&listener).unwrap();
        assert_eq!(callback_code(&query, "s1").unwrap(), "c0de");
        let (favicon, back) = browser.join().unwrap();
        assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
        assert!(back.contains("Signed in."), "{back}");
    }

    /// The owner's Auth0 tenant (FATE-99), by hand: `cargo test -p
    /// fate-client-native -- --ignored the_real_tenant`. Checks its
    /// discovery, and that the authorize request for the desktop client
    /// reaches the email-code page, with no password or Google on it.
    #[test]
    #[ignore = "needs the network and the owner's tenant"]
    fn the_real_tenant_offers_only_the_email_code() {
        let issuer = std::env::var("FATE_OIDC_ISSUER")
            .unwrap_or_else(|_| "https://fate-playtest.us.auth0.com/".into());
        let client = std::env::var("FATE_OIDC_DESKTOP_CLIENT")
            .unwrap_or_else(|_| "aguoCcwME5ST5NIBcuIRKBC1wR0Xww6w".into());
        let a = agent();
        let disc: serde_json::Value = a
            .get(&format!(
                "{}/.well-known/openid-configuration",
                issuer.trim_end_matches('/')
            ))
            .call()
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
        assert_eq!(disc["issuer"], issuer.as_str());
        let methods = disc["code_challenge_methods_supported"].to_string();
        assert!(methods.contains("S256"), "{methods}");
        let url = authorize_url(
            disc["authorization_endpoint"].as_str().unwrap(),
            &client,
            "http://127.0.0.1:47120/callback",
            "s1",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        );
        // Follow Auth0's redirects by hand with its cookies. One that comes
        // back to the callback goes to the game's own loopback listener,
        // which catches it: there Auth0 has refused (the connection is not
        // on for the application).
        let listener = TcpListener::bind(("127.0.0.1", 47120)).expect("port 47120");
        let caught = std::thread::spawn(move || wait_for_callback(&listener));
        let mut cookies: Vec<String> = vec![];
        let mut at = url;
        let mut page = None;
        for _ in 0..10 {
            let mut req = a
                .get(&at)
                .config()
                .max_redirects(0)
                .http_status_as_error(false)
                .build();
            if !cookies.is_empty() {
                req = req.header("Cookie", cookies.join("; "));
            }
            let mut r = req.call().unwrap();
            for c in r.headers().get_all("set-cookie") {
                let c = c.to_str().unwrap_or("");
                let pair = c.split(';').next().unwrap_or("").to_string();
                let name = pair.split('=').next().unwrap_or("").to_string();
                cookies.retain(|k| !k.starts_with(&format!("{name}=")));
                cookies.push(pair);
            }
            if !r.status().is_redirection() {
                assert!(r.status().is_success(), "{at}: {}", r.status());
                page = Some(r.body_mut().read_to_string().unwrap());
                break;
            }
            let to = r
                .headers()
                .get("location")
                .and_then(|l| l.to_str().ok())
                .unwrap_or("")
                .to_string();
            if to.starts_with("http://127.0.0.1:47120/") {
                let _ = a.get(&to).call();
                let query = caught.join().unwrap().expect("the loopback caught it");
                panic!("{}", callback_code(&query, "s1").unwrap_err());
            }
            at = if to.starts_with('/') {
                format!("{}{to}", issuer.trim_end_matches('/'))
            } else {
                to
            };
        }
        let page = page.expect("a page within 10 redirects");
        let lower = page.to_lowercase();
        assert!(lower.contains("email"), "no email field");
        assert!(!lower.contains("google-oauth2"), "the page offers Google");
        // Auth0 keeps a hidden password input on the identifier page as a
        // password-manager decoy; only a visible one means a password prompt.
        let visible_password = lower
            .split("<input")
            .skip(1)
            .map(|i| &i[..i.find('>').unwrap_or(i.len())])
            .any(|i| i.contains("type=\"password\"") && !i.contains("hidden"));
        assert!(!visible_password, "the page asks for a password");
    }

    /// End to end against a local SpacetimeDB and the dev provider, when
    /// FATE_SPACETIME_URL and FATE_AUTH_URL are set (scripts/desktop-sign-in.sh).
    #[test]
    fn signs_in_links_and_recovers_against_a_local_stack() {
        let (Ok(url), Ok(issuer)) = (
            std::env::var("FATE_SPACETIME_URL"),
            std::env::var("FATE_AUTH_URL"),
        ) else {
            eprintln!("skipped: set FATE_SPACETIME_URL and FATE_AUTH_URL");
            return;
        };
        let meta = Meta {
            url,
            db: std::env::var("FATE_SPACETIME_DB").unwrap_or_else(|_| "fate-meta-test".into()),
        };
        let provider = Provider {
            issuer,
            client: "fate-desktop".into(),
            port: 0,
        };
        let email = format!("desk-{}@example.test", std::process::id());
        // A browser stand-in: follows the authorize URL, submits the dev form.
        let browser = |url: &str| -> Result<()> {
            let url = url.to_string();
            let email = email.clone();
            std::thread::spawn(move || {
                let a = agent();
                // The page first, as a browser loads it: the dev provider
                // refuses a request without connection=email, as Auth0 does.
                let page = a
                    .get(&url)
                    .config()
                    .max_redirects(0)
                    .build()
                    .call()
                    .expect("the authorize page")
                    .body_mut()
                    .read_to_string()
                    .unwrap_or_default();
                assert!(page.contains("name=email"), "no sign-in form: {page}");
                let (base, q) = url.split_once('?').unwrap();
                let get = |k: &str| query_value(q, k).unwrap_or_default();
                let origin = base.trim_end_matches("/authorize").to_string();
                let _ = a
                    .post(&format!("{origin}/authorize"))
                    .config()
                    .max_redirects(1)
                    .build()
                    .send_form([
                        ("redirect_uri", get("redirect_uri").as_str()),
                        ("state", get("state").as_str()),
                        ("code_challenge", get("code_challenge").as_str()),
                        ("client_id", get("client_id").as_str()),
                        ("email", email.as_str()),
                    ]);
            });
            Ok(())
        };
        let first = Memory::default();
        let a = meta.sign_in(&first).expect("anonymous sign-in");
        assert!(first.get().unwrap().is_some(), "the token is kept");
        let t = provider.id_token(&browser).expect("id_token");
        let linked = meta.link(&first, &t).expect("link");
        assert_eq!(linked.id, a.id);
        // A second machine: its own anonymous account, then recovery.
        let second = Memory::default();
        let b = meta.sign_in(&second).expect("second machine");
        assert_ne!(b.id, a.id);
        let t = provider.id_token(&browser).expect("id_token again");
        let got = meta.recover(&second, &t).expect("recover");
        assert_eq!(got.id, a.id);
        assert_eq!(
            meta.sign_in(&second).expect("again").id,
            a.id,
            "the kept token is the account's now"
        );
    }
}
