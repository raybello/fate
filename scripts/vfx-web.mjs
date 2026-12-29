// Records one VFX effect in the browser client on both web backends
// (FATE-130 follow-up), and fails if the page reports a shader error.
//
//   node scripts/vfx-web.mjs <out-dir> [--id crimson-slash-hit]
//        [--url http://127.0.0.1:8080/] [--seconds 6]
//        [--chrome <path to chrome-headless-shell>]
//
// Serve the build first (scripts/web-build.sh --dev, then
// scripts/devserve.py). Needs `playwright-core` (npm i playwright-core) and
// a Chromium, by default Playwright's cached headless shell, and ffmpeg for
// the GIFs.
//
// For each backend (WebGPU, then WebGL2 with `backend=webgl2`) it opens
// `?scene=vfx.<id>` (with the HUD), records the effect's cycle as `<out>/<id>-<backend>.gif`
// (800 × 450, 10 fps), and lists the console's shader errors (invalid
// shader modules, pipelines or WGSL/GLSL compile errors). It exits 1 when
// either backend reports one.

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
  console.error("usage: node scripts/vfx-web.mjs <out-dir> [--id ID] [--url URL] [--seconds N]");
  process.exit(2);
}
const opt = (k, d) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const url = opt("--url", "http://127.0.0.1:8080/");
const id = opt("--id", "crimson-slash-hit");
const seconds = Number(opt("--seconds", "6"));

function defaultChrome() {
  const base = join(homedir(), "Library/Caches/ms-playwright");
  const shells = existsSync(base) ? readdirSync(base).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  if (!shells.length) return undefined;
  const dir = join(base, shells.at(-1));
  const sub = readdirSync(dir).find((d) => d.startsWith("chrome-headless-shell"));
  return join(dir, sub, "chrome-headless-shell");
}

const shaderError = /invalid shader|ShaderModule|CreateRenderPipeline|non-uniform|compile|GL_INVALID|WGSL|GLSL/i;
const browser = await pw.chromium.launch({
  executablePath: opt("--chrome", defaultChrome()),
  headless: true,
  args: ["--enable-unsafe-webgpu", "--enable-features=WebGPU,Vulkan", "--use-angle=metal", "--enable-gpu", "--disable-software-rasterizer", "--ignore-gpu-blocklist", "--disable-background-timer-throttling", "--disable-renderer-backgrounding"],
});
mkdirSync(out, { recursive: true });
let failed = false;
for (const backend of ["webgpu", "webgl2"]) {
  const frames = join(out, `${id}-${backend}-frames`);
  rmSync(frames, { recursive: true, force: true });
  mkdirSync(frames, { recursive: true });
  const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
  const errors = [];
  page.on("console", (m) => {
    if ((m.type() === "error" || m.type() === "warning") && shaderError.test(m.text())) errors.push(m.text());
  });
  const q = `?scene=vfx.${id}${backend === "webgl2" ? "&backend=webgl2" : ""}`;
  await page.goto(url + q);
  await page.waitForFunction(() => document.querySelector("canvas")?.hasAttribute("data-first-frame-ms"), null, { timeout: 180000 });
  const used = await page.evaluate(() => document.querySelector("canvas").getAttribute("data-backend") ?? "");
  // Give the streamed geometry a moment, then record the cycle.
  await page.waitForTimeout(1500);
  const n = Math.round(seconds * 10);
  for (let i = 0; i < n; i++) {
    await page.waitForTimeout(100);
    await page.screenshot({ path: join(frames, `f${String(i).padStart(4, "0")}.png`) });
  }
  await page.close();
  const gif = join(out, `${id}-${backend}.gif`);
  execFileSync("ffmpeg", [
    "-y", "-loglevel", "error", "-framerate", "10", "-i", join(frames, "f%04d.png"),
    "-vf", "scale=800:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
    gif,
  ]);
  rmSync(frames, { recursive: true, force: true });
  console.log(`${backend}${used ? ` (${used})` : ""}: ${errors.length} shader errors; wrote ${gif}`);
  for (const e of errors) console.log(`  ${e.split("\n")[0]}`);
  if (errors.length) failed = true;
}
await browser.close();
process.exit(failed ? 1 : 0);
