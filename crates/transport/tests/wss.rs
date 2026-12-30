//! FATE-67: the desktop client reaches a match over `wss://`, as a tester
//! off the host's network does through the playtest tunnel (ADR 0017). A
//! TLS front stands in for Caddy, with a dev CA the client is told to trust
//! through `SSL_CERT_FILE`; the client checks the certificate for real.
//!
//! Each case runs in a child process of this test binary, so the variable is
//! set at launch (the platform roots are read when the client connects).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fate_net::events::Event;
use fate_transport::native::{
    ClientOptions, NativeClient, PLAY_WS_PATH, Server, ServerEvent, ServerOptions, WT_TIMEOUT,
};
use fate_transport::{Incoming, Transport, TransportKind};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

const CASE: &str = "FATE_WSS_CASE";

/// What a child process checks.
#[derive(Clone, Copy, Debug)]
enum Case {
    /// The front's certificate chains to the trusted CA: the match connects.
    Trusted,
    /// `SSL_CERT_FILE` holds another CA: the handshake fails.
    UnknownCa,
    /// The certificate is for `localhost`, the URL names `127.0.0.1`.
    WrongName,
}

impl Case {
    fn parse(s: &str) -> Self {
        match s {
            "trusted" => Self::Trusted,
            "unknown-ca" => Self::UnknownCa,
            "wrong-name" => Self::WrongName,
            _ => panic!("unknown case {s:?}"),
        }
    }
}

fn ca(name: &str) -> CertifiedIssuer<'static, KeyPair> {
    let mut p = CertificateParams::new(Vec::<String>::new()).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.distinguished_name
        .push(rcgen::DnType::CommonName, format!("{name} dev CA"));
    CertifiedIssuer::self_signed(p, KeyPair::generate().unwrap()).unwrap()
}

/// A TLS front on 127.0.0.1 for `localhost`, signed by `issuer`, that
/// passes each connection on to `backend` (what Caddy does in ADR 0017).
fn tls_front(
    rt: &tokio::runtime::Runtime,
    issuer: &CertifiedIssuer<'static, KeyPair>,
    backend: SocketAddr,
) -> SocketAddr {
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .signed_by(&key, issuer)
        .unwrap();
    #[allow(deprecated)] // ring, as the client and wtransport use
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![
                CertificateDer::from(leaf.der().to_vec()),
                issuer.der().clone(),
            ],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let addr = listener.local_addr().unwrap();
    rt.spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return; // the client refused the certificate
                };
                let Ok(mut up) = tokio::net::TcpStream::connect(backend).await else {
                    return;
                };
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut up).await;
            });
        }
    });
    addr
}

fn join() -> Event {
    Event::Join {
        protocol_version: fate_net::PROTOCOL_VERSION,
        build_hash: 1,
        token: b"dev".to_vec(),
    }
}

fn run_case(case: Case, ca_file: PathBuf) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut server = Server::start(ServerOptions {
        wt_addr: "127.0.0.1:0".parse().unwrap(),
        ws_addr: Some("127.0.0.1:0".parse().unwrap()),
        identity: None,
    })
    .unwrap();
    let front_ca = ca("front");
    let front = tls_front(&rt, &front_ca, server.ws_addr().unwrap());
    let trusted = match case {
        Case::UnknownCa => ca("other").pem(),
        Case::Trusted | Case::WrongName => front_ca.pem(),
    };
    std::fs::write(&ca_file, trusted).unwrap();
    let host = match case {
        Case::WrongName => "127.0.0.1",
        Case::Trusted | Case::UnknownCa => "localhost",
    };
    let connected = NativeClient::connect(ClientOptions {
        wt_url: None,
        cert_hashes: Vec::new(),
        ws_url: Some(format!("wss://{host}:{}{PLAY_WS_PATH}", front.port())),
        wt_timeout: WT_TIMEOUT,
        join: join(),
    });
    let mut client = match (case, connected) {
        (Case::Trusted, Ok(c)) => c,
        (Case::Trusted, Err(e)) => panic!("a trusted front must connect: {e}"),
        (_, Ok(_)) => panic!("{case:?}: connected past a certificate it must refuse"),
        (_, Err(e)) => {
            let e = e.to_string();
            assert!(
                e.contains("certificate") || e.contains("Certificate"),
                "{case:?}: expected a certificate error, got {e}"
            );
            return;
        }
    };
    assert_eq!(client.kind(), TransportKind::WebSocket);
    // The Join reaches the server through the front, and a reply comes back.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut id = None;
    while id.is_none() && Instant::now() < deadline {
        for e in server.poll() {
            if let ServerEvent::Incoming(i, Incoming::Event(Event::Join { .. })) = e {
                id = Some(i);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let id = id.expect("the server saw the Join over wss");
    server.send_datagram(id, &[7; 16]);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no datagram back over wss");
        if client
            .poll()
            .iter()
            .any(|i| matches!(i, Incoming::Datagram(d) if d.as_slice() == [7; 16]))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The child half: does nothing unless the parent set the case.
#[test]
fn wss_case() {
    let Ok(case) = std::env::var(CASE) else {
        return;
    };
    let ca_file = std::env::var_os("SSL_CERT_FILE").expect("SSL_CERT_FILE");
    run_case(Case::parse(&case), PathBuf::from(ca_file));
}

#[test]
fn wss_checks_the_proxy_certificate() {
    let exe = std::env::current_exe().unwrap();
    for case in ["trusted", "unknown-ca", "wrong-name"] {
        let ca_file =
            std::env::temp_dir().join(format!("fate-wss-{}-{case}.pem", std::process::id()));
        let out = std::process::Command::new(&exe)
            .args(["--exact", "wss_case", "--nocapture", "--test-threads=1"])
            .env(CASE, case)
            .env("SSL_CERT_FILE", &ca_file)
            .env_remove("SSL_CERT_DIR")
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&ca_file);
        assert!(
            out.status.success(),
            "case {case} failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
