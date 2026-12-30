//! `fate-auth --dev`: the dev identity provider (FATE-99, ADR 0016).
//!
//! ```text
//! fate-auth --dev [--listen 127.0.0.1:8090] [--issuer http://127.0.0.1:8090] [--key dev-oidc.pk8]
//! ```
//!
//! The key is made on first start. Allow the issuer on the meta store once:
//! `fate-tools admin allow-issuer --issuer http://127.0.0.1:8090 ...`.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use fate_auth::{DevIssuer, serve};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut dev, mut listen, mut issuer, mut key) =
        (false, "127.0.0.1:8090".to_string(), None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dev" => dev = true,
            "--listen" => listen = args.next().context("--listen needs an address")?,
            "--issuer" => issuer = Some(args.next().context("--issuer needs a URL")?),
            "--key" => key = Some(PathBuf::from(args.next().context("--key needs a file")?)),
            "--version" => {
                println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other => bail!(
                "unknown argument {other}\nusage: fate-auth --dev [--listen ADDR] [--issuer URL] [--key FILE]"
            ),
        }
    }
    if !dev {
        bail!(
            "fate-auth is only the dev provider: pass --dev (production uses a real provider, ADR 0016)"
        );
    }
    let key = key.unwrap_or_else(|| PathBuf::from("dev-oidc.pk8"));
    let pkcs8 = match std::fs::read(&key) {
        Ok(b) => b,
        Err(_) => {
            let b = DevIssuer::generate_pkcs8()?;
            std::fs::write(&key, &b).with_context(|| format!("writing {}", key.display()))?;
            eprintln!("fate-auth: made a new key in {}", key.display());
            b
        }
    };
    let issuer = issuer.unwrap_or_else(|| format!("http://{listen}"));
    let i = Arc::new(DevIssuer::from_pkcs8(&issuer, &pkcs8)?);
    let listener = TcpListener::bind(&listen).with_context(|| format!("listening on {listen}"))?;
    eprintln!("fate-auth: dev provider {issuer} on {listen}");
    serve(listener, i);
    Ok(())
}
