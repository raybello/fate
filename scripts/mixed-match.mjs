// The Phase 3 gate's mixed match (FATE-67, row 1): one activity server with
// --listen, desktop players (fate-dev-client, native WebTransport) and
// browser players (the transport probe in headless Chrome, some with
// WebTransport hidden so they join over the WebSocket fallback) in one
// match at the same time. Every player must decode snapshots at about 30 Hz
// and the server must keep its 60 Hz tick while they play. The server's bytes
// out per player, times 30, must stay within 07b's 1.2 MB/s an instance.
//
//   scripts/transport-web-build.sh                       # the probe page
//   cargo build --release -p fate-server-activity -p fate-transport --bin fate-dev-client
//   node scripts/mixed-match.mjs [--native 6] [--web 6] [--wss 2] [--seconds 60]
//
// FATE_GATE_FULL=1 runs the gate's size: 15 desktop and 15 browser players,
// 3 of them over WSS. Prints one JSON line per player and a summary line;
// exits 1 if anything fails. Needs playwright-core and a Chromium, as
// scripts/transport-web.mjs does.

import { spawn } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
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
const full = process.env.FATE_GATE_FULL === "1";
const NATIVE = Number(opt("--native", full ? 15 : 6));
const WEB = Number(opt("--web", full ? 15 : 6));
const WSS = Number(opt("--wss", full ? 3 : 2));
const SECONDS = Number(opt("--seconds", 60));
const dist = opt("--dist", "dist/transport-probe");
const serverBin = opt("--server", "target/release/fate-server-activity");
const clientBin = opt("--client", "target/release/fate-dev-client");
const activity = opt("--activity", "activity.yard_skirmish");
// Pass marks: a snapshot every 2 ticks is 30 Hz; the tick is 60 Hz.
const MIN_SNAPSHOT_HZ = Number(opt("--min-snapshot-hz", 27));
const MIN_TICK_HZ = Number(opt("--min-tick-hz", 57));
// 07b §12: an instance of 30 players sends 1.2 MB/s or less. The bytes per
// player, times 30, must stay under it.
const MAX_OUT_MB_S_AT_30 = Number(opt("--max-out-mb-s", 1.2));

// The most the joins may take before the measured window starts.
const JOIN_SECONDS = 20;

const WT_PORT = 25433;
const WS_PORT = WT_PORT + 1;
const HTTP_PORT = 25480;
const METRICS_PORT = 25490;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function defaultChrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const base = join(homedir(), process.platform === "darwin" ? "Library/Caches/ms-playwright" : ".cache/ms-playwright");
  const shells = existsSync(base) ? readdirSync(base).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  if (!shells.length) return undefined;
  const dir = join(base, shells.at(-1));
  const sub = readdirSync(dir).find((d) => d.startsWith("chrome-headless-shell"));
  return join(dir, sub, "chrome-headless-shell");
}

function startServer() {
  return new Promise((resolve, reject) => {
    const p = spawn(
      serverBin,
      ["--activity", activity, "--listen", `127.0.0.1:${WT_PORT}`, "--metrics", `127.0.0.1:${METRICS_PORT}`],
      { stdio: ["ignore", "ignore", "pipe"], env: { ...process.env, RUST_LOG: "warn" } },
    );
    let err = "";
    p.stderr.on("data", (d) => {
      err += d;
      const m = err.match(/SHA-256 ([0-9a-f:]{95})/);
      if (m) resolve({ proc: p, hash: m[1], log: () => err });
    });
    p.on("exit", (c) => reject(new Error(`server exited ${c}: ${err}`)));
    setTimeout(() => reject(new Error(`server did not start: ${err}`)), 20000);
  });
}

async function ticks() {
  try {
    const text = await (await fetch(`http://127.0.0.1:${METRICS_PORT}/metrics`)).text();
    const m = text.match(/^fate_tick_seconds_count (\d+)/m);
    const players = text.match(/^fate_players (\d+)/m);
    const out = text.match(/^fate_bytes_out_total (\d+)/m);
    return { at: Date.now(), count: m ? Number(m[1]) : NaN, players: players ? Number(players[1]) : NaN, out: out ? Number(out[1]) : NaN };
  } catch {
    return { at: Date.now(), count: NaN, players: NaN, out: NaN };
  }
}

const server = await startServer();
const http = spawn("python3", ["scripts/devserve.py", "--dir", dist, "--port", String(HTTP_PORT)], { stdio: "ignore" });
await sleep(800);

// Browser players: one page each in one headless Chrome.
const browser = await pw.chromium.launch({
  executablePath: opt("--chrome", defaultChrome()),
  headless: true,
  args: ["--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows"],
});
const wt = `https://127.0.0.1:${WT_PORT}/play`;
const ws = `ws://127.0.0.1:${WS_PORT}/play-ws`;
const pages = [];
for (let i = 0; i < WEB; i++) {
  const forced = i < WSS;
  const page = await browser.newPage();
  const logs = [];
  page.on("pageerror", (e) => logs.push(String(e)));
  const q = `wt=${encodeURIComponent(wt)}&hash=${server.hash}&ws=${encodeURIComponent(ws)}&token=browser-${i}${forced ? "&nowt=1" : ""}`;
  await page.goto(`http://127.0.0.1:${HTTP_PORT}/probe.html?${q}`);
  pages.push({ i, page, forced, logs });
}
// Desktop players: one process each. They leave by their own clock, so they
// start once the pages are open (Chrome takes from 2 to 15 s on a CI runner)
// and stay for the joins, the measured window and some seconds more.
const natives = [];
for (let i = 0; i < NATIVE; i++) {
  const p = spawn(
    clientBin,
    ["--port", String(WT_PORT), "--ws-port", String(WS_PORT), "--hash", server.hash, "--seconds", String(JOIN_SECONDS + SECONDS + 10), "--token", `desktop-${i}`, "--summary"],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  const n = { i, out: "", exit: null };
  p.stdout.on("data", (d) => (n.out += d));
  p.stderr.on("data", (d) => (n.out += d));
  n.done = new Promise((r) => p.on("exit", (c) => r((n.exit = c))));
  natives.push(n);
}

const attrs = (p) => p.page.evaluate(() => Object.fromEntries([...document.body.attributes].map((a) => [a.name, a.value])));

// Everyone joins, then the measured window.
const joinBy = Date.now() + JOIN_SECONDS * 1000;
while (Date.now() < joinBy) {
  const all = await Promise.all(pages.map(attrs));
  const joined = all.every((a) => a["data-joined"] === "true" && Number(a["data-snapshots"]) > 0);
  if (joined && (await ticks()).players === NATIVE + WEB) break;
  await sleep(250);
}
await sleep(2000);
const t0 = await ticks();
const w0 = await Promise.all(pages.map(async (p) => ({ at: Date.now(), a: await attrs(p) })));
await sleep(SECONDS * 1000);
const t1 = await ticks();
const w1 = await Promise.all(pages.map(async (p) => ({ at: Date.now(), a: await attrs(p) })));
const tickHz = (t1.count - t0.count) / ((t1.at - t0.at) / 1000);
const outBps = (t1.out - t0.out) / ((t1.at - t0.at) / 1000);
const outPerPlayer = outBps / (NATIVE + WEB);

let failed = false;
const rows = [];
for (const p of pages) {
  const a0 = w0[p.i].a;
  const a1 = w1[p.i].a;
  const hz = (Number(a1["data-snapshots"]) - Number(a0["data-snapshots"])) / ((w1[p.i].at - w0[p.i].at) / 1000);
  const want = p.forced ? "WebSocket" : "WebTransport";
  const ok = a1["data-joined"] === "true" && a1["data-kind"] === want && hz >= MIN_SNAPSHOT_HZ && !a1["data-closed"];
  failed ||= !ok;
  const r = { player: `browser-${p.i}`, ok, kind: a1["data-kind"], snapshot_hz: Number(hz.toFixed(2)), ping_ms: Number(a1["data-ping-ms"]), closed: a1["data-closed"] || null };
  rows.push(r);
  console.log(JSON.stringify(r));
  if (!ok && p.logs.length) console.log(`  page: ${p.logs.slice(0, 3).join(" | ")}`);
}
await browser.close();
await Promise.all(natives.map((n) => n.done));
for (const n of natives) {
  const line = n.out.split("\n").find((l) => l.startsWith("summary "));
  let s = null;
  try {
    s = line && JSON.parse(line.slice("summary ".length));
  } catch {}
  const ok = n.exit === 0 && !!s && s.kind === "WebTransport" && s.snapshot_hz >= MIN_SNAPSHOT_HZ && s.closed === null;
  failed ||= !ok;
  const r = { player: `desktop-${n.i}`, ok, kind: s?.kind ?? null, snapshot_hz: s?.snapshot_hz ?? 0, rtt_ms: s?.rtt_ms ?? null, closed: s?.closed ?? null };
  rows.push(r);
  console.log(JSON.stringify(r));
  if (!ok) console.log(`  out: ${n.out.split("\n").slice(-4).join(" | ")}`);
}
const outAt30 = (outPerPlayer * 30) / 1e6;
const tickOk = tickHz >= MIN_TICK_HZ && t1.players === NATIVE + WEB && outAt30 <= MAX_OUT_MB_S_AT_30;
failed ||= !tickOk;
const hzs = rows.map((r) => r.snapshot_hz);
const summary = {
  summary: true,
  ok: !failed,
  activity,
  desktop: NATIVE,
  browser: WEB,
  browser_wss: Math.min(WSS, WEB),
  seconds: SECONDS,
  server_tick_hz: Number(tickHz.toFixed(2)),
  players_connected: t1.players,
  snapshot_hz_min: Math.min(...hzs),
  snapshot_hz_mean: Number((hzs.reduce((a, b) => a + b, 0) / hzs.length).toFixed(2)),
  server_out_kb_s: Number((outBps / 1000).toFixed(1)),
  out_kb_s_per_player: Number((outPerPlayer / 1000).toFixed(2)),
  out_mb_s_at_30_players: Number(outAt30.toFixed(3)),
};
console.log(JSON.stringify(summary));
if (!tickOk) console.log(`  server: ${server.log().split("\n").slice(-6).join(" | ")}`);
http.kill();
server.proc.kill();
process.exit(failed ? 1 : 0);
