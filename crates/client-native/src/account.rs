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
        (k == key).then(|| {
            v.replace("%2F", "/")
                .replace("%3A", ":")
                .replace("%3D", "=")
        })
    })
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
        let enc = |s: &str| -> String {
            s.bytes()
                .map(|c| match c {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (c as char).to_string()
                    }
                    _ => format!("%{c:02X}"),
                })
                .collect()
        };
        let url = format!(
            "{authorize}?response_type=code&client_id={}&redirect_uri={}&scope=openid%20email&state={state}&code_challenge={challenge}&code_challenge_method=S256",
            enc(&self.client),
            enc(&redirect)
        );
        open(&url)?;
        // The browser comes back to the loopback port with the code.
        let (mut stream, _) = listener.accept()?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let query = target.split_once('?').map_or("", |(_, q)| q);
        let page = "<!doctype html><meta charset=utf-8><title>Fate</title><p>Signed in. You can close this tab and return to Fate.";
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        )?;
        if query_value(query, "state").as_deref() != Some(state.as_str()) {
            bail!("the provider's reply is not for this sign-in");
        }
        let code = query_value(query, "code").context("no code in the provider's reply")?;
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
