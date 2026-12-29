//! The browser transport (FATE-55, spec 07b §2): a module worker
//! (`web/net-worker.js`) owns the WebTransport session, or the WebSocket
//! fallback, and the game talks to it through two [`Ring`]s in
//! SharedArrayBuffers. One `poll` drains every datagram that arrived, with
//! no `postMessage` per datagram and no network work on the main thread.
//!
//! The worker uses the browser's WebTransport API directly, not web-sys's
//! bindings, which need `--cfg web_sys_unstable_apis` for the whole wasm
//! build. SharedArrayBuffer needs a cross-origin isolated page (COOP and
//! COEP, spec 07b §11).

use std::cell::{Cell, RefCell};

use fate_net::events::{Event, decode_event, encode_event};
use js_sys::{Array, Atomics, Int32Array, Object, Reflect, SharedArrayBuffer, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};

use crate::ring::{CAPACITY, HEADER_BYTES, RecordKind, Ring, Shared};
use crate::stats::{LinkStats, StatsTracker, TransportKind};
use crate::{Incoming, Transport};

/// Bytes of each ring's data area: about 200 full datagrams.
pub const RING_BYTES: u32 = 256 * 1024;

/// A ring's memory in a SharedArrayBuffer.
pub struct JsShared {
    ctrl: Int32Array,
    data: Uint8Array,
}

impl JsShared {
    /// A new ring's memory with `cap` data bytes.
    pub fn create(cap: u32) -> (SharedArrayBuffer, Self) {
        let sab = SharedArrayBuffer::new(HEADER_BYTES + cap);
        let s = Self::over(&sab);
        s.ctrl.set_index(CAPACITY, cap as i32);
        (sab, s)
    }

    /// Views over an existing ring's buffer.
    pub fn over(sab: &SharedArrayBuffer) -> Self {
        Self {
            ctrl: Int32Array::new_with_byte_offset_and_length(sab, 0, 4),
            data: Uint8Array::new_with_byte_offset(sab, HEADER_BYTES),
        }
    }
}

impl Shared for JsShared {
    fn load(&self, i: u32) -> u32 {
        Atomics::load(&self.ctrl, i).unwrap_or(0) as u32
    }
    fn store(&self, i: u32, v: u32) {
        let _ = Atomics::store(&self.ctrl, i, v as i32);
    }
    fn notify(&self, i: u32) {
        let _ = Atomics::notify(&self.ctrl, i);
    }
    fn read(&self, off: u32, out: &mut [u8]) {
        self.data.subarray(off, off + out.len() as u32).copy_to(out);
    }
    fn write(&self, off: u32, src: &[u8]) {
        self.data
            .subarray(off, off + src.len() as u32)
            .copy_from(src);
    }
}

/// How the browser connects.
#[derive(Clone, Debug)]
pub struct WebOptions {
    /// URL of `net-worker.js` (a module worker; `ring.js` beside it).
    pub worker_url: String,
    /// WebTransport URL, `https://host:port/play`.
    pub wt_url: Option<String>,
    /// Pinned certificate hashes (dev).
    pub cert_hashes: Vec<[u8; 32]>,
    /// WebSocket fallback URL.
    pub ws_url: Option<String>,
    /// How long WebTransport gets before the fallback, ms.
    pub wt_timeout_ms: u32,
    /// Hide WebTransport, to test the fallback.
    pub no_webtransport: bool,
    /// The first event on the control stream (`Join`).
    pub join: Event,
}

/// The game's end of the browser transport.
pub struct WorkerTransport {
    _worker: web_sys::Worker,
    inbound: Ring<JsShared>,
    outbound: Ring<JsShared>,
    stats: RefCell<StatsTracker>,
    buf: RefCell<Vec<u8>>,
    kind: Cell<Option<TransportKind>>,
    connect_ms: Cell<f64>,
    fallback: RefCell<Option<String>>,
}

fn set(o: &Object, k: &str, v: &JsValue) -> Result<(), JsValue> {
    Reflect::set(o, &JsValue::from_str(k), v).map(|_| ())
}

impl WorkerTransport {
    /// Starts the worker and queues `Join`. Fails without
    /// SharedArrayBuffer (a page that is not cross-origin isolated).
    pub fn start(opts: &WebOptions) -> Result<Self, JsValue> {
        if js_sys::global().dyn_ref::<web_sys::Window>().is_some()
            && !Reflect::get(&js_sys::global(), &"crossOriginIsolated".into())?.is_truthy()
        {
            return Err("the network worker needs a cross-origin isolated page".into());
        }
        let (in_sab, in_mem) = JsShared::create(RING_BYTES);
        let (out_sab, out_mem) = JsShared::create(RING_BYTES);
        let wo = web_sys::WorkerOptions::new();
        wo.set_type(web_sys::WorkerType::Module);
        let worker = web_sys::Worker::new_with_options(&opts.worker_url, &wo)?;
        let msg = Object::new();
        set(&msg, "inbound", &in_sab)?;
        set(&msg, "outbound", &out_sab)?;
        if let Some(u) = &opts.wt_url {
            set(&msg, "wtUrl", &JsValue::from_str(u))?;
        }
        if let Some(u) = &opts.ws_url {
            set(&msg, "wsUrl", &JsValue::from_str(u))?;
        }
        let hashes = Array::new();
        for h in &opts.cert_hashes {
            hashes.push(&Uint8Array::from(&h[..]));
        }
        set(&msg, "hashes", &hashes)?;
        set(&msg, "wtTimeoutMs", &JsValue::from(opts.wt_timeout_ms))?;
        set(&msg, "noWebTransport", &JsValue::from(opts.no_webtransport))?;
        worker.post_message(&msg)?;
        let t = Self {
            _worker: worker,
            inbound: Ring::new(in_mem),
            outbound: Ring::new(out_mem),
            stats: RefCell::new(StatsTracker::new(TransportKind::WebTransport)),
            buf: RefCell::new(Vec::new()),
            kind: Cell::new(None),
            connect_ms: Cell::new(0.0),
            fallback: RefCell::new(None),
        };
        t.send_reliable(&opts.join);
        Ok(t)
    }

    /// Which transport connected, once one has.
    pub fn kind(&self) -> Option<TransportKind> {
        self.kind.get()
    }

    /// From start to connected, ms, fallback included.
    pub fn connect_ms(&self) -> f64 {
        self.connect_ms.get()
    }

    /// Why WebTransport was not used, if the worker fell back.
    pub fn fallback_reason(&self) -> Option<String> {
        self.fallback.borrow().clone()
    }

    /// Sets the RTT from the game's own pings (the WebSocket has no
    /// transport RTT in the browser).
    pub fn set_rtt_ms(&self, rtt: f32) {
        self.stats.borrow_mut().set_rtt_ms(rtt);
    }

    fn status(&self, json: &str, out: &mut Vec<Incoming>) {
        let Ok(v) = js_sys::JSON::parse(json) else {
            return;
        };
        let get = |k: &str| {
            Reflect::get(&v, &JsValue::from_str(k))
                .ok()
                .filter(|x| !x.is_undefined())
        };
        if let Some(k) = get("connected").and_then(|k| k.as_string()) {
            let kind = if k == "WebSocket" {
                TransportKind::WebSocket
            } else {
                TransportKind::WebTransport
            };
            self.kind.set(Some(kind));
            self.stats.borrow_mut().stats.kind = kind;
            self.connect_ms
                .set(get("ms").and_then(|m| m.as_f64()).unwrap_or(0.0));
        }
        if let Some(why) = get("fallback").and_then(|w| w.as_string()) {
            *self.fallback.borrow_mut() = Some(why);
        }
        if let Some(r) = get("rtt_ms").and_then(|r| r.as_f64()) {
            self.set_rtt_ms(r as f32);
        }
        if let Some(why) = get("closed") {
            out.push(Incoming::Closed(why.as_string().unwrap_or_default()));
        }
    }
}

impl Transport for WorkerTransport {
    fn send_datagram(&self, bytes: &[u8]) {
        let mut s = self.stats.borrow_mut();
        if self.outbound.push(RecordKind::Datagram, bytes) {
            s.on_send(bytes.len());
        } else {
            s.stats.datagrams_dropped += 1;
        }
    }

    fn send_reliable(&self, e: &Event) {
        let b = encode_event(e);
        if self.outbound.push(RecordKind::Event, &b) {
            let mut s = self.stats.borrow_mut();
            s.stats.events_out += 1;
            s.stats.bytes_out += b.len() as u64;
        }
    }

    fn poll(&mut self) -> Vec<Incoming> {
        let mut out = Vec::new();
        let now_us = (js_sys::Date::now() * 1000.0) as u64;
        let mut buf = self.buf.borrow_mut();
        while let Some(kind) = self.inbound.pop(&mut buf) {
            match kind {
                RecordKind::Datagram => {
                    self.stats.borrow_mut().on_datagram(&buf, now_us);
                    out.push(Incoming::Datagram(buf.clone()));
                }
                RecordKind::Event => {
                    if let Ok(e) = decode_event(&buf) {
                        self.stats.borrow_mut().stats.events_in += 1;
                        out.push(Incoming::Event(e));
                    }
                }
                RecordKind::Status => {
                    if let Ok(s) = std::str::from_utf8(&buf) {
                        self.status(s, &mut out);
                    }
                }
            }
        }
        out
    }

    fn stats(&self) -> LinkStats {
        self.stats.borrow().stats
    }
}
