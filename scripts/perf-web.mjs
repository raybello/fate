// The frame profiler for the web build (FATE-131): plays the reference
// scenes in headless Chromium and writes each frame's interval and
// main-thread cost, in the same JSON as `fate-client-native --perf-capture`,
// for `scripts/perf-report.py`.
//
//   node scripts/perf-web.mjs <out-dir> [--url http://127.0.0.1:8080/]
//        [--scenes m1,camp] [--seconds N] [--backend webgpu|webgl2]
//        [--query lods=off] [--chrome <path to chrome-headless-shell>]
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

// (name, scene, seconds): the mission autoplays run about as long as they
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
];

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
const index = [];
const activeScenes = joinAddr
  ? [["net30", "server.yard30", fixedSeconds ? Number(fixedSeconds) : 15]]
  : SCENES;
for (const [name, scene, sceneSeconds] of activeScenes) {
  const seconds = fixedSeconds ? Number(fixedSeconds) : sceneSeconds;
  if (!joinAddr && pick && !pick.includes(name)) continue;
  const page = await browser.newPage({ viewport: { width: 1920, height: 1080 } });
  const logs = [];
  page.on("console", (m) => logs.push(m.text()));
  let q = `?scene=${scene}&play=0&saves=off${backend === "webgl2" ? "&backend=webgl2" : ""}${query ? `&${query}` : ""}`;
  if (joinAddr) {
    q += `&join=${joinAddr}`;
    if (joinHash) q += `&join_hash=${joinHash}`;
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
await browser.close();
