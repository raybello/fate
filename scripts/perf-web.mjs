// The frame profiler for the web build (FATE-131): plays the reference
// scenes in headless Chromium and writes each frame's interval and
// main-thread cost, in the same JSON as `fate-client-native --perf-capture`,
// for `scripts/perf-report.py`.
//
//   node scripts/perf-web.mjs <out-dir> [--url http://127.0.0.1:8080/]
//        [--scenes m1,camp] [--seconds N] [--backend webgpu|webgl2]
//        [--query lods=off] [--chrome <path to chrome-headless-shell>]
//        [--join <host:port> --join-hash <SHA-256>]
//   node scripts/perf-web.mjs <out-dir> --startup [--runs 3] [--seconds 12]
//        [--press-ms 1000] [--scenes title,quarry]
//
// `--startup` (FATE-65) measures the start instead: the title menu, the scene
// loading behind it, Enter pressed `--press-ms` after the scene is in (0: as
// soon as the menu shows), and play for `--seconds`. It writes every frame's
// interval and cost, and lists the frames over 16.7 ms; with `--measures`,
// also what ran in each.
//
// Serve the build first (scripts/web-build.sh, then scripts/devserve.py).
// Needs `playwright-core` (npm i playwright-core, no browser download) and a
// Chromium: by default Playwright's cached headless shell. Nothing opens on
// screen.
//
// The page logs the last 3,600 frames on the canvas (`data-frame-log`:
// `interval/cpu/triangles`, ms and both passes). A frame's cost here is its main-thread time;
// the interval shows what the browser actually achieved (vsync-paced, so
// 16.7 ms when on time). The GPU time is not split out on the web.

import { mkdirSync, writeFileSync, readdirSync, existsSync } from "node:fs";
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

// (name, scene, seconds[, query]): the mission autoplays run about as long as they
// take at 60 fps; the rest 30 s, or --seconds.
const SCENES = [
  ["m1", "test.m1.autoplay", 200],
  ["m2", "test.m2.autoplay", 330],
  ["camp", "test.camp", 30],
  ["fleet", "bench.fleet30", 30],
  ["drones", "test.hollow.gunfight", 30],
  ["dig", "test.dig.drive", 30],
  // Conduit's Storm host fight, 10 s like the native 600 frames (FATE-53).
  ["storm", "test.abilities.storm_host", 10],
  // The river and its ford, water across much of the view (FATE-137).
  ["ford", "world.ford", 30],
  // The open world: shaped hills, valleys and mesas (FATE-128).
  ["sandbox", "world.sandbox", 30],
  // Fast drive across the open world at noon: streaming/meshing/upload spike hunt.
  ["fast_drive", "world.fast_drive", 30, "time=12"],
  // The same at midnight, its clock stopped (FATE-127's LOD timings).
  ["night", "world.sandbox", 30, "time=0"],
  // Scrapyard Brawl, 12 bots in the yard (FATE-62).
  ["brawl", "test.brawl.bots12", 30],
  // Scrapyard Brawl activity scene, 12 vehicles (web CPU budget).
  ["scrapyard_brawl", "activity.scrapyard_brawl", 30],
];

// The starts `--startup` measures: the playtest build's title menu over
// (name, scene); no scene is the one data/playtest.ron starts.
const STARTS = [
  ["title", null],
  ["quarry", "activity.quarry_rush"],
];
// A 60 Hz frame, ms, with the rounding of the browser's clock.
const FRAME_MS = 16.75;

const args = process.argv.slice(2);
const out = args[0];
const opt = (k, d) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const url = opt("--url", "http://127.0.0.1:8080/");
const fixedSeconds = opt("--seconds", null);
// Extra URL parameters, such as `lods=off` (FATE-127).
const query = opt("--query", "");
const backend = opt("--backend", "webgpu");
const joinAddr = opt("--join", null);
const joinHash = opt("--join-hash", null);
const pick = opt("--scenes", null)?.split(",");
// Write `{ "<name>_cpu_p95_ms": ... }` JSON for `fate-tools budget-check`.
const summaryPath = opt("--summary", null);
// With a `--features perf` build: aggregate the page's performance.measure
// entries (the profiling spans) per name, and write them to <scene>.spans.json.
const measures = args.includes("--measures");

function defaultChrome() {
  const base = join(homedir(), "Library/Caches/ms-playwright");
  const shells = existsSync(base) ? readdirSync(base).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  if (!shells.length) return undefined;
  const dir = join(base, shells.at(-1));
  const sub = readdirSync(dir).find((d) => d.startsWith("chrome-headless-shell"));
  return join(dir, sub, "chrome-headless-shell");
}

const browser = await pw.chromium.launch({
  executablePath: opt("--chrome", defaultChrome()),
  headless: true,
  args: ["--enable-unsafe-webgpu", "--enable-features=WebGPU,Vulkan", "--use-angle=metal", "--enable-gpu", "--disable-software-rasterizer", "--ignore-gpu-blocklist", "--disable-background-timer-throttling", "--disable-renderer-backgrounding"],
});
mkdirSync(out, { recursive: true });
if (args.includes("--startup")) {
  await startup();
  await browser.close();
  process.exit(0);
}
const index = [];
const activeScenes = joinAddr
  ? [["net30", "server.yard30", fixedSeconds ? Number(fixedSeconds) : 15]]
  : SCENES;
for (const [name, scene, sceneSeconds, sceneQuery] of activeScenes) {
  const seconds = fixedSeconds ? Number(fixedSeconds) : sceneSeconds;
  if (!joinAddr && pick && !pick.includes(name)) continue;
  const page = await browser.newPage({ viewport: { width: 1920, height: 1080 } });
  const logs = [];
  page.on("console", (m) => logs.push(m.text()));
  let q = `?scene=${scene}&play=0&saves=off${backend === "webgl2" ? "&backend=webgl2" : ""}${query ? `&${query}` : ""}${sceneQuery ? `&${sceneQuery}` : ""}`;
  if (joinAddr) {
    q += `&join=${joinAddr}`;
    if (joinHash) q += `&hash=${joinHash}`;
  }
  const t0 = Date.now();
  await page.goto(url + q);
  await page.waitForFunction(() => document.querySelector("canvas")?.hasAttribute("data-first-frame-ms"), null, { timeout: 120000 });
  const load = await page.evaluate(() => Number(document.querySelector("canvas").getAttribute("data-first-frame-ms")));
  const info = await page.evaluate(async () => {
    const a = navigator.gpu ? await navigator.gpu.requestAdapter() : null;
    return {
      gpu: !!a,
      adapter: a?.info ? `${a.info.vendor} ${a.info.architecture} ${a.info.description}`.trim() : "",
      threads: navigator.hardwareConcurrency,
      isolated: self.crossOriginIsolated,
    };
  });
  // The log holds the last 3,600 frames; poll it every 15 s and keep the
  // frames new since the last poll (`data-frames` counts them).
  const pairs = [];
  let seen = 0;
  const spans = {};
  const takeMeasures = async () => {
    if (!measures) return;
    const got = await page.evaluate(() => {
      const out = {};
      for (const e of performance.getEntriesByType("measure")) {
        const m = e.name.match(/phase=([^\s]+(?: [^\s=]+)*)|name=([^\s]+)/);
        const key = m ? (m[1] ?? m[2]) : e.name.slice(0, 60);
        const o = (out[key] ??= { n: 0, total: 0, max: 0 });
        o.n += 1;
        o.total += e.duration;
        o.max = Math.max(o.max, e.duration);
      }
      performance.clearMeasures();
      performance.clearMarks();
      return out;
    });
    for (const [k, v] of Object.entries(got)) {
      const o = (spans[k] ??= { n: 0, total: 0, max: 0 });
      o.n += v.n;
      o.total += v.total;
      o.max = Math.max(o.max, v.max);
    }
  };
  const poll = async () => {
    const [log, n] = await page.evaluate(() => {
      const c = document.querySelector("canvas");
      return [c.getAttribute("data-frame-log") ?? "", Number(c.getAttribute("data-frames") ?? 0)];
    });
    const all = log.split(",").filter(Boolean).map((p) => p.split("/").map(Number));
    const fresh = Math.min(all.length, n - seen);
    pairs.push(...all.slice(all.length - fresh));
    seen = n;
    await takeMeasures();
  };
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    await page.waitForTimeout(Math.min(15000, end - Date.now()));
    await poll();
  }
  const rows = pairs.map(([interval, cpu, triangles = 0], frame) => JSON.stringify({ frame, tick: 0, cpu_ms: cpu, demo_ms: cpu, gpu_wait_ms: 0, gpu_ms: 0, interval_ms: interval, draws: 0, triangles, spans: {} }));
  writeFileSync(join(out, `${name}.json`), rows.join("\n") + "\n");
  if (measures) {
    const top = Object.entries(spans).sort((a, b) => b[1].max - a[1].max).slice(0, 40);
    writeFileSync(join(out, `${name}.spans.json`), JSON.stringify(Object.fromEntries(top), null, 1));
  }
  index.push({ name, scene, frames: rows.length, load_ms: load, wall_s: (Date.now() - t0) / 1000, preset: "medium", backend: info.gpu && backend === "webgpu" ? "WebGPU" : "WebGL2", adapter: info.adapter || "headless Chromium", threads: info.threads, isolated: info.isolated });
  console.log(JSON.stringify(index.at(-1)));
  const errs = logs.filter((l) => /error|panic/i.test(l));
  if (errs.length) console.log(`  console: ${errs.slice(0, 3).join(" | ")}`);
  await page.close();
}
writeFileSync(join(out, "index.json"), JSON.stringify(index, null, 1));
if (summaryPath) {
  const pct = (arr, q) => {
    if (!arr.length) return 0;
    const s = [...arr].sort((a, b) => a - b);
    const k = (s.length - 1) * (q / 100);
    const lo = Math.floor(k), hi = Math.ceil(k);
    return s[lo] + (s[hi] - s[lo]) * (k - lo);
  };
  const summary = {};
  for (const item of index) {
    const raw = readdirSync(out).includes(`${item.name}.json`)
      ? (await import("node:fs")).readFileSync(join(out, `${item.name}.json`), "utf8")
      : "";
    const rows = raw.split("\n").filter(Boolean).map((l) => JSON.parse(l));
    // Skip first 30 frames (load / shader warm-up) matching scripts/perf-report.py.
    const steady = rows.length > 30 ? rows.slice(30) : rows;
    const cpus = steady.map((r) => r.cpu_ms);
    summary[`${item.name}_cpu_p50_ms`] = +pct(cpus, 50).toFixed(2);
    summary[`${item.name}_cpu_p95_ms`] = +pct(cpus, 95).toFixed(2);
    summary[`${item.name}_cpu_p99_ms`] = +pct(cpus, 99).toFixed(2);
  }
  writeFileSync(summaryPath, JSON.stringify(summary, null, 2) + "\n");
}
await browser.close();

// One start: the page's own frame times, from the menu's first frame until
// `seconds` after Enter.
async function startOnce(scene, seconds, pressMs) {
  const page = await browser.newPage({ viewport: { width: 1920, height: 1080 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => /panicked|\berror\b/i.test(m.text()) && errors.push(m.text()));
  await page.addInitScript(() => {
    performance.setResourceTimingBufferSize(5000);
    const at = (window.__raf = []);
    const tick = (t) => {
      at.push(t);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.goto(`${url}?playtest=1${scene ? `&scene=${scene}` : ""}${backend === "webgl2" ? "&backend=webgl2" : ""}${query ? `&${query}` : ""}`);
  const attr = (k) => page.waitForFunction((k) => document.querySelector("canvas")?.getAttribute(k), k, { timeout: 120000 }).then((h) => h.jsonValue()).then(Number);
  const menu = await attr("data-first-frame-ms");
  if (pressMs > 0) {
    await attr("data-scene-ms");
    await page.waitForTimeout(pressMs);
  }
  const pressed = await page.evaluate(() => performance.now());
  // Held over a few frames: a tap between two frames is not seen.
  await page.keyboard.press("Enter", { delay: 100 });
  const sceneMs = await attr("data-scene-ms");
  // Drive off, as a player does: new ground loads and meshes on the way.
  await page.waitForTimeout(1000);
  await page.keyboard.down("e"); // skips the intro
  await page.waitForTimeout(1500);
  await page.keyboard.up("e");
  await page.keyboard.down("w");
  await page.waitForTimeout(seconds * 1000);
  await page.keyboard.up("w");
  const got = await page.evaluate(() => ({
    raf: window.__raf,
    cost: window.__fateFrameMs ?? [],
    startup: document.querySelector("canvas").getAttribute("data-startup-ms"),
    detail: Number(document.querySelector("canvas").getAttribute("data-terrain-detail-ms")),
    warm: Number(document.querySelector("canvas").getAttribute("data-vfx-warm-ms")),
    rehearsed: Number(document.querySelector("canvas").getAttribute("data-rehearsed-ms")),
    spans: performance.getEntriesByType("measure").map((e) => [e.name, e.startTime, e.duration]),
  }));
  await page.close();
  // A frame is the time from one animation frame to the next; what ran in it
  // is the frame callback and any task between the two.
  const frames = [];
  for (let i = 1; i < got.raf.length; i++) {
    const [from, to] = [got.raf[i - 1], got.raf[i]];
    if (from < menu) continue;
    const cost = got.cost.find(([end, ms]) => end - ms >= from - 1 && end - ms < to - 1)?.[1] ?? 0;
    frames.push({ at: from, interval_ms: to - from, cpu_ms: cost });
  }
  // With spans, whether the simulation ran after Enter: a start that stayed
  // in the menu proves nothing.
  const ran = got.spans.filter(([n, at]) => at > pressed && n.includes("client sim")).length;
  const ticked = got.spans.filter(([n, at]) => at > pressed && n.includes("FixedMain")).length;
  if (measures && !ticked) errors.push(`the game never started (${ran} frames after Enter)`);
  const slow = frames
    .filter((f) => f.interval_ms > FRAME_MS || f.cpu_ms > FRAME_MS)
    .map((f) => {
      const spans = {};
      for (const [n, at, ms] of got.spans) {
        if (at < f.at || at >= f.at + f.interval_ms || ms < 0.3) continue;
        const key = n.match(/(?:phase|name) = "([^"]+)"/)?.[1] ?? n.slice(0, 60);
        spans[key] = Math.round(((spans[key] ?? 0) + ms) * 10) / 10;
      }
      return { ...f, spans };
    });
  return { menu, scene: sceneMs, pressed, detail: got.detail, warm: got.warm, rehearsed: got.rehearsed, startup: got.startup, frames, slow, errors };
}

async function startup() {
  const runs = Number(opt("--runs", "3"));
  const seconds = Number(fixedSeconds ?? 12);
  const pressMs = Number(opt("--press-ms", "1000"));
  const max = (l, k) => l.reduce((m, f) => Math.max(m, f[k]), 0);
  for (const [name, scene] of STARTS) {
    if (pick && !pick.includes(name)) continue;
    for (let run = 1; run <= runs; run++) {
      const r = await startOnce(scene, seconds, pressMs);
      writeFileSync(join(out, `start-${name}-${run}.json`), JSON.stringify(r));
      console.log(
        `${name} ${run}: menu ${r.menu} ms, scene ${r.scene}, Enter ${r.pressed.toFixed(0)}, terrain detail ${r.detail}, effects ${r.warm}, rehearsed ${r.rehearsed}; ` +
          `${r.frames.length} frames, ${r.slow.length} over 16.7 ms, longest ${max(r.frames, "interval_ms").toFixed(1)} ms, highest cost ${max(r.frames, "cpu_ms").toFixed(1)} ms`,
      );
      for (const f of r.slow) {
        const top = Object.entries(f.spans).sort((a, b) => b[1] - a[1]).slice(0, 6);
        console.log(`  ${f.at.toFixed(0)} ms: ${f.interval_ms.toFixed(1)} ms, cost ${f.cpu_ms.toFixed(1)}  ${top.map(([k, v]) => `${k} ${v}`).join(", ")}`);
      }
      if (r.errors.length) console.log(`  console: ${r.errors.slice(0, 3).join(" | ")}`);
    }
  }
}
