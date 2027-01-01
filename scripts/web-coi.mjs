// Cross-origin isolation test for the hosted web build (FATE-65): headless
// Chrome opens the pages from a host that sends no COOP/COEP headers, as
// GitHub Pages does, and checks that coi.js and coi-sw.js make them
// isolated, so SharedArrayBuffer (the threaded build, the network worker's
// rings) works:
//
//   play     /play/: crossOriginIsolated, SharedArrayBuffer, the client
//            draws its first frame and its models arrive from fate.pak;
//            reports the start-up phases and the bytes fetched.
//   threads  /threads/threads.html: the threaded spike (ADR 0003) starts
//            its wasm-bindgen-rayon pool and meshes on it.
//   quarry   /threaded/: the full threaded client renders Quarry Rush.
//
// Prints one JSON line per case and exits 1 if any fails.
//
//   node scripts/web-coi.mjs --root <dir>   # serve <dir> with no headers
//        [--url https://raybello.github.io/fate/]   # or test a live site
//        [--cases play,threads] [--mbps 50] [--encoding gzip|br|identity]
//        [--repeat] [--runs N] [--headers] [--software] [--chrome <path>]
//
// <dir> holds play/ (scripts/web-play-package.sh) and, for the threads
// case, threads/ (scripts/web-build-bench.sh mt-simd, or CI's
// fate-threads-spike artefact). With --root, --mbps throttles the local
// server to that link speed (20 ms per request) for the cold-load budget,
// and --encoding picks what it compresses with (gzip, as Pages does, by
// default). The local server answers range requests as Pages does, and with
// --headers ignores them as Cloudflare does, so both ways of reading fate.pak
// are tested. --repeat also times a second visit, with the browser cache and
// the worker warm; --runs repeats the play case in new profiles. Needs
// `playwright-core` (npm i playwright-core) and a Chromium: --chrome,
// $CHROME, or Playwright's cached headless shell.

import { createServer } from "node:http";
import { appendFileSync, existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { brotliCompressSync, constants as zc, gzipSync } from "node:zlib";
import { extname, join, normalize } from "node:path";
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
const root = opt("--root", null);
const cases = opt("--cases", "play,threads").split(",");
const mbps = Number(opt("--mbps", 0));
const repeat = args.includes("--repeat");
const runs = Number(opt("--runs", 1));

function defaultChrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const base = join(homedir(), process.platform === "darwin" ? "Library/Caches/ms-playwright" : ".cache/ms-playwright");
  const shells = existsSync(base) ? readdirSync(base).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  if (!shells.length) return existsSync("/usr/bin/google-chrome") ? "/usr/bin/google-chrome" : undefined;
  const dir = join(base, shells.at(-1));
  const sub = readdirSync(dir).find((d) => d.startsWith("chrome-headless-shell"));
  return join(dir, sub, "chrome-headless-shell");
}

// A static server like GitHub Pages: correct MIME types, gzip for text and
// wasm, no COOP/COEP/CORP. With --mbps every response shares one link of
// that speed (plus 20 ms per request), so the service worker's fetches are
// throttled too (Chrome's network emulation misses them). --encoding br
// sends brotli instead, as a host that can precompress would.
const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".wasm": "application/wasm",
  ".json": "application/json",
  ".ron": "text/plain",
  ".png": "image/png",
  ".glb": "model/gltf-binary",
};
const COMPRESS = new Set([".html", ".js", ".mjs", ".wasm", ".json", ".ron"]);
const encoding = opt("--encoding", "gzip");
// --headers: the host sends COOP/COEP itself (a `_headers` file, Caddy), so
// the page is isolated on its first load and coi.js must do nothing.
const sendHeaders = args.includes("--headers");
const packed = new Map();
function body(file) {
  if (!packed.has(file)) {
    const raw = readFileSync(file);
    const z =
      !COMPRESS.has(extname(file)) || encoding === "identity"
        ? null
        : encoding === "br"
          ? brotliCompressSync(raw, { params: { [zc.BROTLI_PARAM_QUALITY]: 11 } })
          : gzipSync(raw, { level: 6 });
    packed.set(file, z ? { data: z, enc: encoding } : { data: raw, enc: null });
  }
  return packed.get(file);
}
let linkFree = 0;
const sent = { bytes: 0, requests: 0 };
async function send(res, data) {
  const chunk = 16384;
  for (let i = 0; i < data.length; i += chunk) {
    const part = data.subarray(i, i + chunk);
    if (mbps) {
      const now = performance.now();
      linkFree = Math.max(linkFree, now) + (part.length * 8) / (mbps * 1000);
      await new Promise((r) => setTimeout(r, Math.max(0, linkFree - now)));
    }
    if (!res.write(part)) await new Promise((r) => res.once("drain", r));
  }
  res.end();
}
let server;
let base = opt("--url", null);
if (root) {
  server = createServer(async (req, res) => {
    const path = normalize(decodeURIComponent(new URL(req.url, "http://x").pathname)).replace(/^(\.\.[/\\])+/, "");
    let file = join(root, path);
    if (existsSync(file) && statSync(file).isDirectory()) file = join(file, "index.html");
    if (mbps) await new Promise((r) => setTimeout(r, 20));
    if (!existsSync(file)) {
      res.writeHead(404).end("not found");
      return;
    }
    const b = body(file);
    const range = !sendHeaders && !b.enc && /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
    const size = b.data.length;
    const [from, to] = range ? [Number(range[1]), range[2] ? Math.min(Number(range[2]) + 1, size) : size] : [0, size];
    const data = b.data.subarray(from, to);
    sent.bytes += data.length;
    sent.requests += 1;
    res.writeHead(range ? 206 : 200, {
      "Content-Type": MIME[extname(file)] ?? "application/octet-stream",
      "Content-Length": data.length,
      // As each host sends it (tools/deploy/web/_headers for Cloudflare).
      "Cache-Control": !sendHeaders ? "max-age=600" : path.startsWith("/play/h/") ? "public, max-age=31536000, immutable" : "no-cache",
      ...(range ? { "Content-Range": `bytes ${from}-${to - 1}/${size}` } : {}),
      ...(b.enc ? { "Content-Encoding": b.enc } : {}),
      ...(sendHeaders
        ? {
            "Cross-Origin-Opener-Policy": "same-origin",
            "Cross-Origin-Embedder-Policy": "require-corp",
            "Cross-Origin-Resource-Policy": "same-origin",
          }
        : { "Accept-Ranges": "bytes" }),
    });
    await send(res, data);
  });
  // Compress everything up front, so the timings never include it.
  const walk = (d) => readdirSync(d, { withFileTypes: true }).forEach((e) => (e.isDirectory() ? walk(join(d, e.name)) : body(join(d, e.name))));
  walk(root);
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  // localhost is a secure context, so service workers register over http.
  base = `http://localhost:${server.address().port}/`;
}
if (!base) {
  console.error("usage: node scripts/web-coi.mjs --root <dir> | --url <site>");
  process.exit(2);
}
if (!base.endsWith("/")) base += "/";

// --software: SwiftShader, as on a CI runner without a GPU (the default off
// macOS).
const gpuArgs =
  process.platform === "darwin" && !args.includes("--software")
    ? ["--enable-unsafe-webgpu", "--use-angle=metal", "--enable-gpu", "--ignore-gpu-blocklist"]
    : ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"];
const browser = await pw.chromium.launch({ executablePath: opt("--chrome", defaultChrome()), headless: true, args: gpuArgs });

// What the page fetched: transfer bytes (compressed, as sent) and body bytes.
const fetched = (page) =>
  page.evaluate(() => {
    const all = [...performance.getEntriesByType("navigation"), ...performance.getEntriesByType("resource")];
    const sum = (k) => all.reduce((a, e) => a + (e[k] || 0), 0);
    const wasm = all.find((e) => e.name.endsWith(".wasm"));
    return {
      requests: all.length,
      transfer_bytes: sum("transferSize"),
      body_bytes: sum("decodedBodySize"),
      wasm_transfer_bytes: wasm?.transferSize ?? null,
      wasm_body_bytes: wasm?.decodedBodySize ?? null,
    };
  });

async function playVisit(page) {
  const logs = [];
  // The client's log is console.log at every level: a streamed file that did
  // not load is a WARN naming it. Also fail on any Rust panic message.
  const missing = [];
  page.on("console", (m) => {
    const text = m.text();
    if (m.type() === "error" || /panicked at/.test(text)) logs.push(text);
    if (/WARN[^]*assets\//.test(text)) missing.push(text);
  });
  const pak = { whole: 0, ranges: 0 };
  // Files whose cache header is wrong for the name: hashed ones (/play/h/)
  // are immutable, the rest revalidate.
  const cache_wrong = [];
  page.on("response", (r) => {
    const { pathname } = new URL(r.url());
    const immutable = (r.headers()["cache-control"] ?? "").includes("immutable");
    if (sendHeaders && r.url().startsWith(base) && immutable !== pathname.includes("/play/h/")) cache_wrong.push(pathname);
    if (r.url().includes("/fate-vol.")) pak[r.status() === 206 ? "ranges" : "whole"]++;
  });
  page.on("pageerror", (e) => logs.push(String(e)));
  // Chrome's console line for a failed load has no URL; name the page's own
  // (the browser's favicon probe is not a page request).
  page.on("response", (r) => r.status() >= 400 && logs.push(`${r.status()} ${r.url()}`));
  // Document loads (the first, plus coi.js's reload); history.replaceState
  // is not one.
  let navigations = 0;
  page.on("request", (q) => q.isNavigationRequest() && q.frame() === page.mainFrame() && navigations++);
  const before = { ...sent };
  const t0 = Date.now();
  await page.goto(base + "play/?playtest=1");
  await page.waitForFunction(
    () => document.querySelector("canvas")?.hasAttribute("data-first-frame-ms") || document.getElementById("error")?.textContent,
    null,
    { timeout: 180000 },
  );
  const wall = Date.now() - t0;
  const s = await page.evaluate(() => {
    const c = document.querySelector("canvas");
    return {
      isolated: self.crossOriginIsolated === true,
      sab: typeof SharedArrayBuffer === "function",
      controlled: !!navigator.serviceWorker?.controller,
      first_frame_ms: Number(c.getAttribute("data-first-frame-ms") ?? NaN),
      backend: c.getAttribute("data-backend"),
      error: document.getElementById("error")?.textContent || null,
    };
  });
  // By the first frame, then until the scene's models and solo save/meta
  // attach and the title menu keeps rendering without freezing.
  const served = root ? { served_bytes: sent.bytes - before.bytes, served_requests: sent.requests - before.requests } : {};
  const early = await fetched(page);
  const models = s.error ? null : await page.waitForSelector("canvas[data-models-ms]", { state: "attached", timeout: 180000 });
  const models_ms = models && Number(await models.getAttribute("data-models-ms"));
  let save_ms = NaN;
  let alive_after_save = false;
  if (!s.error && logs.length === 0) {
    await page.waitForFunction(
      () => document.querySelector("canvas")?.hasAttribute("data-save-ms") || document.getElementById("error")?.textContent,
      null,
      { timeout: 60000 },
    );
    const afterSave = await page.evaluate(() => ({
      save_ms: Number(document.querySelector("canvas")?.getAttribute("data-save-ms") ?? NaN),
      frames: window.__fateFrameMs?.length ?? 0,
      error: document.getElementById("error")?.textContent || null,
    }));
    save_ms = afterSave.save_ms;
    if (afterSave.error) s.error = afterSave.error;
    if (!s.error && Number.isFinite(save_ms)) {
      // Confirm the rAF loop keeps ticking after save + solo meta attach.
      await page.waitForFunction(
        (n) => (window.__fateFrameMs?.length ?? 0) >= n + 5 || document.getElementById("error")?.textContent,
        afterSave.frames,
        { timeout: 30000 },
      );
      alive_after_save = await page.evaluate(
        (n) => (window.__fateFrameMs?.length ?? 0) >= n + 5 && !document.getElementById("error")?.textContent,
        afterSave.frames,
      );
    }
  }
  // The title menu may be up before the scene: these come with it.
  s.startup = await page.evaluate(() => document.querySelector("canvas").getAttribute("data-startup-ms"));
  s.scene_ms = Number(await page.evaluate(() => document.querySelector("canvas").getAttribute("data-scene-ms") ?? NaN));
  s.menu = await page.evaluate(() => document.querySelector("canvas").getAttribute("data-menu"));
  s.save = await page.evaluate(() => document.querySelector("canvas").getAttribute("data-save"));
  s.error = s.error || (await page.evaluate(() => document.getElementById("error")?.textContent || null));
  return { ...s, reloads: Math.max(0, navigations - 1), wall_ms: wall, ...served, ...early, models_ms, save_ms, alive_after_save, pak, missing, cache_wrong, errors: logs.slice(0, 5) };
}

async function play() {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 720 } });
  const page = await ctx.newPage();
  const cold = await playVisit(page);
  await page.close();
  const r = {
    case: "play",
    ok:
      cold.isolated &&
      cold.sab &&
      !cold.error &&
      cold.errors.length === 0 &&
      cold.menu === "title" &&
      Number.isFinite(cold.first_frame_ms) &&
      Number.isFinite(cold.save_ms) &&
      cold.alive_after_save,
    mbps: mbps || null,
    encoding: root ? encoding : null,
    cold,
  };
  // Every file came, and by range exactly when the host answers ranges.
  r.ok &&= cold.missing.length === 0 && cold.pak.whole + cold.pak.ranges > 0;
  if (root) r.ok &&= (sendHeaders ? cold.pak.ranges : cold.pak.whole) === 0;
  // With the host's headers the first load is isolated: no reload.
  if (sendHeaders) r.ok &&= cold.reloads === 0 && cold.cache_wrong.length === 0;
  if (repeat) {
    const warm = await ctx.newPage();
    r.warm = await playVisit(warm);
    r.ok &&= r.warm.isolated && r.warm.reloads === 0 && r.warm.errors.length === 0 && r.warm.menu === "title" && r.warm.alive_after_save;
  }
  await ctx.close();
  return r;
}

async function threads() {
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  const logs = [];
  page.on("pageerror", (e) => logs.push(String(e)));
  await page.goto(base + "threads/threads.html");
  await page.waitForFunction(() => window.fateBench?.done, null, { timeout: 300000 });
  const b = await page.evaluate(() => window.fateBench);
  const mt = b.results.find((x) => x.variant === "mt-simd");
  const r = {
    case: "threads",
    ok: b.isolated === true && !!mt?.ok && mt.info.threads >= 2 && !!mt.pool,
    isolated: b.isolated,
    hardware_concurrency: b.hardwareConcurrency,
    pool_threads: mt?.info?.threads ?? null,
    mesh_1_thread_ms: mt?.single?.median_ms ?? null,
    mesh_pool_ms: mt?.pool?.median_ms ?? null,
    speedup: mt?.pool ? +(mt.single.median_ms / mt.pool.median_ms).toFixed(2) : null,
    error: mt?.ok ? null : (mt?.error ?? "mt-simd did not run"),
    errors: logs.slice(0, 5),
  };
  await ctx.close();
  return r;
}

async function quarry() {
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => {
    if (message.type() === "error" && /Atomics\.wait/.test(message.text())) errors.push(message.text());
  });
  let failure = null;
  try {
    const query = new URLSearchParams({ scene: "activity.quarry_rush", saves: "off", preset: "low" });
    if (process.platform !== "darwin" || args.includes("--software")) query.set("backend", "webgl2");
    await page.goto(base + "threaded/?" + query);
    await page.waitForFunction(
      () => Number(document.querySelector("canvas")?.dataset.frames) >= 120 || document.getElementById("error")?.textContent,
      null,
      { timeout: 120000 },
    );
  } catch (error) {
    failure = String(error);
  }
  const state = await page.evaluate(() => {
    const canvas = document.querySelector("canvas");
    return {
      isolated: self.crossOriginIsolated,
      pool_threads: Number(canvas?.dataset.rayonThreads ?? 0),
      frames: Number(canvas?.dataset.frames ?? 0),
      error: document.getElementById("error")?.textContent || null,
    };
  });
  await page.close();
  return {
    case: "quarry",
    ...state,
    errors,
    failure,
    ok: state.isolated && state.pool_threads >= 1 && state.frames >= 120 && !state.error && !failure && !errors.length,
  };
}

let failed = false;
for (const c of cases.flatMap((c) => Array(c === "play" ? runs : 1).fill(c))) {
  const run = { play, threads, quarry }[c];
  const r = run ? await run() : { case: c, ok: false, error: "unknown case" };
  failed ||= !r.ok;
  console.log(JSON.stringify(r));
  if (process.env.GITHUB_STEP_SUMMARY) {
    const v = r.cold ?? r;
    const what =
      r.case === "play"
        ? `isolated ${v.isolated}, SharedArrayBuffer ${v.sab}, reloads ${v.reloads}, first frame ${v.first_frame_ms} ms (${v.backend ?? "no backend"})`
        : `isolated ${r.isolated}, pool ${r.pool_threads} threads${r.case === "quarry" ? `, ${r.frames} frames` : `, meshing ${r.speedup}× faster`}`;
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `- ${r.ok ? "✅" : "❌"} ${r.case}${sendHeaders ? " (host headers)" : " (no headers)"}: ${what}\n`);
  }
}
await browser.close();
server?.close();
process.exit(failed ? 1 : 0);
