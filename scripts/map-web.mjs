// Records the map screen (FATE-146) in the browser client.
//
//   node scripts/map-web.mjs <out-dir> [--url http://127.0.0.1:8080/]
//        [--backend webgpu|webgl2] [--chrome <path to chrome-headless-shell>]
//
// Serve the build first (scripts/web-build.sh --dev, then
// scripts/devserve.py). Needs `playwright-core` (npm i playwright-core) and
// a Chromium, by default Playwright's cached headless shell, and ffmpeg for
// the GIF.
//
// It plays `m2.running_water`, holds E to skip the intro, waits for the
// terrain chart, then records the HUD, M opening the map, the wheel zooming
// in, a mouse drag, zooming out and Esc closing it, as a player would. It
// writes `<out>/map-web.gif` (800 × 450, 10 fps) and `map-web.png`, and
// fails on any console error (but headless Chromium's pointer-lock refusal).

import { mkdirSync, readdirSync, existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import { homedir } from "node:os";
import { execFileSync } from "node:child_process";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
let pw;
try {
  pw = require("playwright-core");
} catch {
  pw = require(join(process.env.PLAYWRIGHT_DIR ?? "/tmp/webperf", "node_modules", "playwright-core"));
}

const args = process.argv.slice(2);
const out = args[0];
if (!out) {
  console.error("usage: node scripts/map-web.mjs <out-dir> [--url URL] [--backend webgpu|webgl2]");
  process.exit(2);
}
const opt = (k, d) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const url = opt("--url", "http://127.0.0.1:8080/");
const backend = opt("--backend", "webgpu");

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
const frames = join(out, "map-web-frames");
rmSync(frames, { recursive: true, force: true });
mkdirSync(frames, { recursive: true });
const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
const errors = [];
// Headless Chromium refuses pointer lock on the click that focuses the
// canvas; that is the harness, not the game.
const harness = /pointer lock/i;
page.on("console", (m) => {
  if (m.type() === "error" && !harness.test(m.text())) errors.push(m.text());
});
page.on("pageerror", (e) => errors.push(String(e)));
await page.goto(url + `?scene=m2.running_water&play=1${backend === "webgl2" ? "&backend=webgl2" : ""}`);
await page.waitForFunction(() => document.querySelector("canvas")?.hasAttribute("data-first-frame-ms"), null, { timeout: 180000 });
const canvas = page.locator("canvas");
await canvas.click({ position: { x: 800, y: 450 } });
// Skip the intro (hold E), then give the chart and the models time.
await page.keyboard.down("e");
await page.waitForTimeout(1500);
await page.keyboard.up("e");
await page.waitForTimeout(6000);

let n = 0;
const shot = async (count, still) => {
  for (let i = 0; i < count; i++) {
    const p = join(frames, `f${String(n++).padStart(4, "0")}.png`);
    await page.screenshot({ path: p });
    if (still && i === count - 1) await page.screenshot({ path: join(out, still) });
    await page.waitForTimeout(40);
  }
};
const tap = async (key) => {
  await page.keyboard.down(key);
  await page.waitForTimeout(60);
  await page.keyboard.up(key);
};
await shot(10);
await tap("m");
await shot(20, "map-web.png");
// Zoom in about the middle (the pickup), then drag the map.
await page.mouse.move(700, 470);
for (let i = 0; i < 4; i++) {
  await page.mouse.wheel(0, -120);
  await shot(3);
}
await page.mouse.down();
for (let i = 1; i <= 15; i++) {
  await page.mouse.move(700 - i * 14, 470 - i * 8);
  await shot(1);
}
await page.mouse.up();
await shot(8);
for (let i = 0; i < 6; i++) {
  await page.mouse.wheel(0, 120);
  await shot(2);
}
await shot(10);
await tap("Escape");
await shot(8);
await page.close();
await browser.close();

const gif = join(out, "map-web.gif");
execFileSync("ffmpeg", [
  "-y", "-loglevel", "error", "-framerate", "10", "-i", join(frames, "f%04d.png"),
  "-vf", "scale=800:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
  gif,
]);
rmSync(frames, { recursive: true, force: true });
console.log(`${backend}: ${n} frames, ${errors.length} console errors; wrote ${gif}`);
for (const e of errors) console.log(`  ${e.split("\n")[0]}`);
process.exit(errors.length ? 1 : 0);
