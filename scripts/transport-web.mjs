// Browser transport test (FATE-55 acceptance): headless Chrome joins a
// fate-dev-server through the network worker, over WebTransport with the
// dev certificate's hash, then again with WebTransport hidden, and again
// with nothing answering QUIC, which must both fall back to the WebSocket
// (07b §2: within 3.5 s). Prints one JSON line per case; exits 1 if any fails.
//
//   scripts/transport-web-build.sh
//   node scripts/transport-web.mjs [--dist dist/transport-probe]
//        [--server target/release/fate-dev-server] [--chrome <path>]
//
// Needs `playwright-core` (npm i playwright-core) and a Chromium: --chrome,
// $CHROME, or Playwright's cached headless shell.

import { spawn } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { createSocket } from "node:dgram";
import { join } from "node:path";
import { homedir } from "node:os";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
let pw;
try {
  pw = require("playwright-core");
} catch {
  pw = require(join(process.env.PLAYWRIGHT_DIR ?? "/tmp/webperf", "node_modules", "playwright-core"));
}

const args = process.argv.slice(2);
const opt = (k, d) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const dist = opt("--dist", "dist/transport-probe");
const serverBin = opt("--server", "target/release/fate-dev-server");

function defaultChrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const base = join(homedir(), process.platform === "darwin" ? "Library/Caches/ms-playwright" : ".cache/ms-playwright");
  const shells = existsSync(base) ? readdirSync(base).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  if (!shells.length) return undefined;
  const dir = join(base, shells.at(-1));
  const sub = readdirSync(dir).find((d) => d.startsWith("chrome-headless-shell"));
  return join(dir, sub, "chrome-headless-shell");
}

const WT_PORT = 24433;
const WS_PORT = 24434;
const HTTP_PORT = 24480;

function startServer() {
  return new Promise((resolve, reject) => {
    const p = spawn(serverBin, ["--port", String(WT_PORT), "--ws-port", String(WS_PORT), "--seconds", "120"], { stdio: ["ignore", "pipe", "inherit"] });
    let out = "";
    p.stdout.on("data", (d) => {
      out += d;
      const m = out.match(/SHA-256 ([0-9a-f:]{95})/);
      if (m) resolve({ proc: p, hash: m[1] });
    });
    p.on("exit", (c) => reject(new Error(`dev server exited ${c}: ${out}`)));
    setTimeout(() => reject(new Error("dev server did not start")), 15000);
  });
}

const server = await startServer();
const http = spawn("python3", ["scripts/devserve.py", "--dir", dist, "--port", String(HTTP_PORT)], { stdio: "ignore" });
await new Promise((r) => setTimeout(r, 800));
// A UDP port that never answers, for the "WebTransport times out" case.
const dead = createSocket("udp4");
await new Promise((r) => dead.bind(0, "127.0.0.1", r));
const deadPort = dead.address().port;

const browser = await pw.chromium.launch({ executablePath: opt("--chrome", defaultChrome()), headless: true });
const wt = `https://127.0.0.1:${WT_PORT}/play`;
const ws = `ws://127.0.0.1:${WS_PORT}/play-ws`;
const cases = [
  { name: "webtransport", query: `wt=${encodeURIComponent(wt)}&hash=${server.hash}&ws=${encodeURIComponent(ws)}`, want: "WebTransport", maxConnectMs: 1000 },
  { name: "no-webtransport", query: `wt=${encodeURIComponent(wt)}&hash=${server.hash}&ws=${encodeURIComponent(ws)}&nowt=1`, want: "WebSocket", maxConnectMs: 3500 },
  { name: "webtransport-timeout", query: `wt=${encodeURIComponent(`https://127.0.0.1:${deadPort}/play`)}&hash=${server.hash}&ws=${encodeURIComponent(ws)}`, want: "WebSocket", maxConnectMs: 3500 },
];
let failed = false;
for (const c of cases) {
  const page = await browser.newPage();
  const logs = [];
  page.on("console", (m) => logs.push(m.text()));
  page.on("pageerror", (e) => logs.push(String(e)));
  await page.goto(`http://127.0.0.1:${HTTP_PORT}/probe.html?${c.query}`);
  let attrs = {};
  const t0 = Date.now();
  while (Date.now() - t0 < 20000) {
    attrs = await page.evaluate(() => Object.fromEntries([...document.body.attributes].map((a) => [a.name, a.value])));
    if (Number(attrs["data-snapshots"]) >= 60 || attrs["data-closed"]) break;
    await new Promise((r) => setTimeout(r, 200));
  }
  const ok =
    attrs["data-kind"] === c.want &&
    attrs["data-joined"] === "true" &&
    Number(attrs["data-snapshots"]) >= 60 &&
    Number(attrs["data-entities"]) === 30 &&
    Number(attrs["data-connect-ms"]) <= c.maxConnectMs &&
    !attrs["data-closed"];
  failed ||= !ok;
  const r = {
    case: c.name,
    ok,
    kind: attrs["data-kind"],
    connect_ms: Number(attrs["data-connect-ms"]),
    snapshots: Number(attrs["data-snapshots"]),
    entities: Number(attrs["data-entities"]),
    ping_ms: Number(attrs["data-ping-ms"]),
    transport_rtt_ms: Number(attrs["data-rtt-ms"]),
    closed: attrs["data-closed"] || null,
  };
  console.log(JSON.stringify(r));
  if (!ok && logs.length) console.log(`  console: ${logs.slice(0, 5).join(" | ")}`);
  await page.close();
}
await browser.close();
dead.close();
http.kill();
server.proc.kill();
process.exit(failed ? 1 : 0);
