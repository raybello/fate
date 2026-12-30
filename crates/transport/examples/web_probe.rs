//! The browser transport probe (FATE-55): joins a `fate-dev-server` through
//! the network worker, sends inputs at 60 Hz and a ping a second, decodes
//! the snapshots, and writes what it sees as data attributes on `<body>`
//! (`data-kind`, `data-connect-ms`, `data-joined`, `data-snapshots`,
//! `data-entities`, `data-ping-ms`, `data-rtt-ms`, `data-closed`) for
//! `scripts/transport-web.mjs`.
//!
//! Built for wasm32 only (`crate-type = cdylib`); empty elsewhere.

#[cfg(target_arch = "wasm32")]
mod probe {
    use std::cell::RefCell;
    use std::rc::Rc;

    use fate_core::InputFrame;
    use fate_net::events::{Event, build_hash};
    use fate_net::messages::{Input, Ping};
    use fate_net::session::{ClientConn, ClientIncoming};
    use fate_net::{NetConfig, PROTOCOL_VERSION};
    use fate_transport::cert::parse_hash;
    use fate_transport::web::{WebOptions, WorkerTransport};
    use fate_transport::{Incoming, Transport};
    use wasm_bindgen::prelude::*;

    struct State {
        link: WorkerTransport,
        conn: ClientConn,
        cfg: NetConfig,
        tick: u32,
        frames: Vec<InputFrame>,
        snapshots: u32,
        joined: bool,
        ping_ms: f64,
        closed: Option<String>,
        t0_ms: f64,
        body: web_sys::HtmlElement,
    }

    fn param(search: &str, key: &str) -> Option<String> {
        search.trim_start_matches('?').split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == key)
                .then(|| js_sys::decode_uri_component(v).ok().map(String::from))
                .flatten()
        })
    }

    fn step(s: &mut State) {
        // Milliseconds since start: fits the u32 µs clock of Ping for 71 min.
        let now_ms = js_sys::Date::now() - s.t0_ms;
        for i in s.link.poll() {
            match i {
                Incoming::Datagram(d) => match s.conn.receive(&d, &s.cfg) {
                    Ok(ClientIncoming::Snapshot { complete: true, .. }) => s.snapshots += 1,
                    Ok(ClientIncoming::TimeSync(t)) => {
                        let now_us = (now_ms * 1000.0) as u32;
                        s.ping_ms = f64::from(now_us.wrapping_sub(t.echo_client_time_us)) / 1000.0;
                        if s.link.kind() == Some(fate_transport::TransportKind::WebSocket)
                            || s.link.stats().rtt_ms == 0.0
                        {
                            s.link.set_rtt_ms(s.ping_ms as f32);
                        }
                    }
                    _ => {}
                },
                Incoming::Event(Event::JoinAccepted { .. }) => s.joined = true,
                Incoming::Event(_) => {}
                Incoming::Closed(why) => s.closed = Some(why),
            }
        }
        if s.link.kind().is_some() {
            s.frames.push(InputFrame {
                throttle: 100,
                ..Default::default()
            });
            if s.frames.len() > 8 {
                s.frames.remove(0);
            }
            let first_tick = s.tick + 1 - s.frames.len() as u32;
            let d = s.conn.write_input(
                &Input {
                    view_tick: None,
                    first_tick,
                    frames: s.frames.clone(),
                },
                &s.cfg,
            );
            s.link.send_datagram(&d);
            if s.tick.is_multiple_of(60) {
                let p = s.conn.write_ping(
                    &Ping {
                        client_time_us: (now_ms * 1000.0) as u32,
                    },
                    &s.cfg,
                );
                s.link.send_datagram(&p);
            }
            s.tick += 1;
        }
        let st = s.link.stats();
        let held = s.conn.latest().map_or(0, |(_, v)| v.len());
        let attrs = [
            (
                "data-kind",
                s.link
                    .kind()
                    .map_or("connecting".to_string(), |k| format!("{k:?}")),
            ),
            ("data-connect-ms", format!("{:.0}", s.link.connect_ms())),
            ("data-joined", s.joined.to_string()),
            ("data-snapshots", s.snapshots.to_string()),
            ("data-entities", held.to_string()),
            ("data-ping-ms", format!("{:.1}", s.ping_ms)),
            ("data-rtt-ms", format!("{:.2}", st.rtt_ms)),
            ("data-loss", format!("{:.3}", st.loss)),
            ("data-closed", s.closed.clone().unwrap_or_default()),
            (
                "data-fallback",
                s.link.fallback_reason().unwrap_or_default(),
            ),
        ];
        let mut text = String::new();
        for (k, v) in attrs {
            let _ = s.body.set_attribute(k, &v);
            text.push_str(&format!("{}: {v}\n", k.trim_start_matches("data-")));
        }
        if let Some(pre) = s.body.first_element_child() {
            pre.set_text_content(Some(&text));
        }
    }

    #[wasm_bindgen(start)]
    pub fn start() -> Result<(), JsValue> {
        let window = web_sys::window().ok_or("no window")?;
        let search = window.location().search()?;
        let body = window
            .document()
            .ok_or("no document")?
            .body()
            .ok_or("no body")?;
        let cfg = NetConfig::builtin();
        let opts = WebOptions {
            worker_url: "./net-worker.js".into(),
            wt_url: param(&search, "wt"),
            cert_hashes: param(&search, "hash")
                .and_then(|h| parse_hash(&h))
                .into_iter()
                .collect(),
            ws_url: param(&search, "ws"),
            wt_timeout_ms: 3000,
            no_webtransport: param(&search, "nowt").is_some(),
            join: Event::Join {
                protocol_version: PROTOCOL_VERSION,
                build_hash: build_hash(&cfg),
                token: param(&search, "token")
                    .unwrap_or_else(|| "probe".into())
                    .into_bytes(),
            },
        };
        let link = WorkerTransport::start(&opts)?;
        let state = Rc::new(RefCell::new(State {
            link,
            conn: ClientConn::new(&cfg),
            cfg,
            tick: 0,
            frames: Vec::new(),
            snapshots: 0,
            joined: false,
            ping_ms: 0.0,
            closed: None,
            t0_ms: js_sys::Date::now(),
            body,
        }));
        let cb = Closure::<dyn FnMut()>::new(move || step(&mut state.borrow_mut()));
        window.set_interval_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            16,
        )?;
        cb.forget();
        Ok(())
    }
}
