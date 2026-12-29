// The browser's network worker (FATE-55, spec 07b §2). It owns the
// WebTransport session, or the WebSocket fallback, off the main thread:
// datagrams and control-stream events go into the inbound ring, and the
// game's outbound ring is drained into the link. Status goes in as JSON.
//
// Started by `fate_transport::web::WorkerTransport::start` with
// `{ inbound, outbound, wtUrl, hashes, wsUrl, wtTimeoutMs, noWebTransport }`.

import { Ring, DATAGRAM, EVENT, STATUS, HEAD, TAIL } from "./ring.js";

let inbound;
let outbound;
const enc = new TextEncoder();

function status(o) {
  inbound.push(STATUS, enc.encode(JSON.stringify(o)));
}

function timeout(p, ms, what) {
  let t;
  const timer = new Promise((_, reject) => {
    t = setTimeout(() => reject(new Error(`${what}: no answer in ${ms} ms`)), ms);
  });
  return Promise.race([p, timer]).finally(() => clearTimeout(t));
}

async function openWebTransport(o) {
  const opts = {};
  if (o.hashes && o.hashes.length) {
    opts.serverCertificateHashes = o.hashes.map((h) => ({ algorithm: "sha-256", value: new Uint8Array(h) }));
  }
  const wt = new WebTransport(o.wtUrl, opts);
  try {
    await timeout(wt.ready, o.wtTimeoutMs, "WebTransport");
  } catch (e) {
    try {
      wt.close();
    } catch {}
    throw e;
  }
  try {
    return await setUp(wt);
  } catch (e) {
    try {
      wt.close();
    } catch {}
    throw e;
  }
}

async function setUp(wt) {
  // The control stream: Join goes first, from the outbound ring.
  const bidi = await wt.createBidirectionalStream();
  const control = bidi.writable.getWriter();
  // The current spec makes datagram writers with createWritable() (Safari
  // 26 has only that); older Chrome has only `writable`.
  const dgw = typeof wt.datagrams.createWritable === "function" ? wt.datagrams.createWritable() : wt.datagrams.writable;
  const datagrams = dgw.getWriter();
  (async () => {
    const r = wt.datagrams.readable.getReader();
    for (;;) {
      const { value, done } = await r.read();
      if (done) break;
      inbound.push(DATAGRAM, value);
    }
  })().catch(() => {});
  (async () => {
    const r = bidi.readable.getReader();
    let buf = new Uint8Array(0);
    for (;;) {
      const { value, done } = await r.read();
      if (done) break;
      const joined = new Uint8Array(buf.length + value.length);
      joined.set(buf);
      joined.set(value, buf.length);
      buf = joined;
      while (buf.length >= 2) {
        const n = buf[0] | (buf[1] << 8);
        if (buf.length < 2 + n) break;
        inbound.push(EVENT, buf.slice(2, 2 + n));
        buf = buf.slice(2 + n);
      }
    }
  })().catch(() => {});
  wt.closed.then(
    () => status({ closed: "closed" }),
    (e) => status({ closed: String(e) }),
  );
  setInterval(async () => {
    try {
      const s = await wt.getStats();
      if (s && typeof s.smoothedRtt === "number") status({ rtt_ms: s.smoothedRtt });
    } catch {}
  }, 250);
  return {
    kind: "WebTransport",
    sendDatagram(b) {
      datagrams.write(b).catch(() => {});
    },
    sendEvent(b) {
      const f = new Uint8Array(2 + b.length);
      f[0] = b.length & 255;
      f[1] = b.length >>> 8;
      f.set(b, 2);
      control.write(f).catch(() => {});
    },
  };
}

function openWebSocket(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    ws.binaryType = "arraybuffer";
    let open = false;
    const frame = (channel, b) => {
      const f = new Uint8Array(1 + b.length);
      f[0] = channel;
      f.set(b, 1);
      ws.send(f);
    };
    ws.onopen = () => {
      open = true;
      resolve({
        kind: "WebSocket",
        sendDatagram: (b) => frame(0, b),
        sendEvent: (b) => frame(1, b),
      });
    };
    ws.onmessage = (m) => {
      const a = new Uint8Array(m.data);
      if (a[0] === 0) inbound.push(DATAGRAM, a.subarray(1));
      else if (a[0] === 1) inbound.push(EVENT, a.subarray(1));
    };
    ws.onclose = (e) => {
      if (open) status({ closed: `WebSocket closed (${e.code})` });
      else reject(new Error("WebSocket closed before opening"));
    };
    ws.onerror = () => {
      if (!open) reject(new Error("WebSocket failed"));
    };
  });
}

async function pumpOut(link) {
  for (;;) {
    let rec;
    while ((rec = outbound.pop()) !== null) {
      if (rec.kind === DATAGRAM) link.sendDatagram(rec.bytes);
      else if (rec.kind === EVENT) link.sendEvent(rec.bytes);
    }
    const head = Atomics.load(outbound.ctrl, HEAD);
    if (Atomics.load(outbound.ctrl, TAIL) !== head) continue;
    if (Atomics.waitAsync) await Atomics.waitAsync(outbound.ctrl, HEAD, head, 100).value;
    else await new Promise((r) => setTimeout(r, 1));
  }
}

async function start(o) {
  inbound = new Ring(o.inbound);
  outbound = new Ring(o.outbound);
  const t0 = performance.now();
  let link = null;
  const haveWt = typeof WebTransport !== "undefined" && !o.noWebTransport;
  if (o.wtUrl && haveWt) {
    try {
      link = await openWebTransport(o);
    } catch (e) {
      status({ fallback: String(e) });
    }
  } else if (o.wtUrl) {
    status({ fallback: "WebTransport is not available" });
  }
  if (!link && o.wsUrl) {
    link = await timeout(openWebSocket(o.wsUrl), 3000, "WebSocket");
  }
  status({ connected: link.kind, ms: performance.now() - t0 });
  await pumpOut(link);
}

self.onmessage = (e) => {
  start(e.data).catch((err) => {
    if (inbound) status({ closed: String(err) });
  });
};
