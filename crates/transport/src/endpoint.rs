//! Where a client connects for a match (FATE-67, ADR 0018).
//!
//! The store hands a client its match as `host:port` (`MatchTicket::Ready`).
//! WebTransport is at `https://host:port/play`; the WebSocket fallback is a
//! plain `ws://host:ws_port/play-ws` on the server, with `ws_port` the next
//! port up unless the join flow names another.
//!
//! A browser on the public `https://` page reaches nothing on a private
//! address unless the tester allows Chrome's local network access, and
//! never reaches a plain `http://` or `ws://` host otherwise. Testers outside
//! the host's network cannot reach its UDP ports at all. So a hosted
//! playtest puts the store and each match's fallback behind public TLS
//! names: a Cloudflare Tunnel and a local Caddy route
//! `wss://fate-play.DOMAIN/m/<ws_port>/play-ws` to the server's listener
//! (ADR 0018). The join flow carries that address as a template, and says
//! whether to try WebTransport first; no host is written in the code:
//!
//! | Placeholder | Replaced with |
//! | --- | --- |
//! | `{host}` | the match's host, as the store gave it |
//! | `{port}` | its WebTransport (UDP) port |
//! | `{ws_port}` | its WebSocket (TCP) port |
//!
//! | Join flow | Web page | Desktop |
//! | --- | --- | --- |
//! | [`Route::ws_template`] | `ws_url=` | `--join-ws-url` |
//! | [`Route::ws_port`] | `join_ws=` | `--join-ws` |
//! | [`Route::webtransport`] off | `wt=0` | `--join-wt off` |

/// How the join flow says to reach a match. The default is the LAN path:
/// WebTransport, then `ws://` on the next port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// The fallback's address, with the placeholders above; `None` for
    /// `ws://host:ws_port/play-ws`.
    pub ws_template: Option<String>,
    /// The server's WebSocket port; `None` for the WebTransport port + 1.
    pub ws_port: Option<u16>,
    /// Try WebTransport first. Off behind a tunnel, which carries no UDP: it
    /// would only cost the 3 s timeout before the fallback.
    pub webtransport: bool,
}

impl Default for Route {
    fn default() -> Self {
        Self {
            ws_template: None,
            ws_port: None,
            webtransport: true,
        }
    }
}

/// The URLs of one match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchUrls {
    /// `https://host:port/play`, unless the route turns WebTransport off.
    pub wt: Option<String>,
    /// `ws://host:ws_port/play-ws`, or the template's address.
    pub ws: String,
}

/// The URLs of the match at `addr` (`host:port`, or `[v6]:port`) by
/// `route`. A template must start with `ws://` or `wss://`.
pub fn match_urls(addr: &str, route: &Route) -> Result<MatchUrls, String> {
    let (host, port) = addr
        .rsplit_once(':')
        .filter(|(h, _)| !h.is_empty())
        .ok_or_else(|| format!("a match address is host:port, not {addr:?}"))?;
    let port: u16 = port
        .parse()
        .map_err(|_| format!("bad port in match address {addr:?}"))?;
    let ws_port = match route.ws_port {
        Some(p) => p,
        None => port
            .checked_add(1)
            .ok_or_else(|| format!("no WebSocket port after {port}"))?,
    };
    let ws = match &route.ws_template {
        None => format!("ws://{host}:{ws_port}{PLAY_WS}"),
        Some(t) => {
            if !(t.starts_with("ws://") || t.starts_with("wss://")) {
                return Err(format!(
                    "a WebSocket address starts ws:// or wss://, not {t:?}"
                ));
            }
            t.replace("{host}", host)
                .replace("{ws_port}", &ws_port.to_string())
                .replace("{port}", &port.to_string())
        }
    };
    Ok(MatchUrls {
        wt: route
            .webtransport
            .then(|| format!("https://{host}:{port}{PLAY_WT}")),
        ws,
    })
}

// The paths `native::Server` serves; repeated here because `native` is not
// built for wasm.
const PLAY_WT: &str = "/play";
const PLAY_WS: &str = "/play-ws";

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel(t: &str) -> Route {
        Route {
            ws_template: Some(t.into()),
            ws_port: None,
            webtransport: false,
        }
    }

    #[test]
    fn by_default_the_fallback_is_the_next_port() {
        let u = match_urls("10.0.0.5:51000", &Route::default()).unwrap();
        assert_eq!(u.wt.as_deref(), Some("https://10.0.0.5:51000/play"));
        assert_eq!(u.ws, "ws://10.0.0.5:51001/play-ws");
        let r = Route {
            ws_port: Some(4434),
            ..Route::default()
        };
        assert_eq!(
            match_urls("10.0.0.5:51000", &r).unwrap().ws,
            "ws://10.0.0.5:4434/play-ws"
        );
    }

    #[test]
    fn a_template_puts_the_fallback_behind_the_tunnel() {
        let r = tunnel("wss://fate-play.example.com/m/{ws_port}/play-ws");
        let u = match_urls("10.0.0.5:51000", &r).unwrap();
        assert_eq!(u.wt, None, "no UDP through the tunnel");
        assert_eq!(u.ws, "wss://fate-play.example.com/m/51001/play-ws");
        let r = Route {
            ws_port: Some(9),
            webtransport: true,
            ..tunnel("wss://{host}:{port}/x/{ws_port}")
        };
        let u = match_urls("h:7", &r).unwrap();
        assert_eq!(
            (u.wt.as_deref(), u.ws.as_str()),
            (Some("https://h:7/play"), "wss://h:7/x/9")
        );
    }

    #[test]
    fn v6_hosts_keep_their_brackets() {
        let u = match_urls("[::1]:4433", &Route::default()).unwrap();
        assert_eq!(u.wt.as_deref(), Some("https://[::1]:4433/play"));
        assert_eq!(u.ws, "ws://[::1]:4434/play-ws");
    }

    #[test]
    fn bad_addresses_and_templates_are_refused() {
        let d = Route::default();
        for addr in ["nohost", ":4433", "h:99999", "h:65535"] {
            assert!(match_urls(addr, &d).is_err(), "{addr}");
        }
        assert!(match_urls("h:1", &tunnel("https://x/{ws_port}")).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_paths_match_the_server() {
        assert_eq!(PLAY_WT, crate::native::PLAY_PATH);
        assert_eq!(PLAY_WS, crate::native::PLAY_WS_PATH);
    }
}
