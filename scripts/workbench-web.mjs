// The workbench capture on the web (FATE-136): a full craft in the browser
// client, as `fate-client-native --workbench-capture` records it natively.
//
//   node scripts/workbench-web.mjs <out-dir> [--url http://127.0.0.1:8080/]
//        [--chrome <path to chrome-headless-shell>]
//
// Serve the build first (scripts/web-build.sh --dev, then
// scripts/devserve.py). Needs `playwright-core` (npm i playwright-core) and
// a Chromium, by default Playwright's cached headless shell, and ffmpeg for
// the GIF.
//
// The page opens `test.craft.fit` with `account=workbench`: the scripted
// account (three Uncommon armour sheets dismantled into a pattern, the
// Water Works contributed for the Smelter, materials) in a store in memory,
// and the workbench screen open. The script picks the Uncommon armour
// sheet's pattern offer, changes its perk, crafts and confirms, waits for
// the item, and writes `<out>/workbench-web.gif` (800 × 450, 8 fps) and
// stills `web-offer.png`, `web-confirm.png` and `web-made.png`.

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
  console.error("usage: node scripts/workbench-web.mjs <out-dir> [--url URL] [--chrome PATH]");
  process.exit(2);
}
const opt = (k, d) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const url = opt("--url", "http://127.0.0.1:8080/");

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
const frames = join(out, "web-frames");
rmSync(frames, { recursive: true, force: true });
mkdirSync(frames, { recursive: true });
const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
page.on("console", (m) => {
  if (m.type() === "error" || m.type() === "warning") console.log(`page: ${m.text()}`);
});
await page.goto(url + "?scene=test.craft.fit&account=workbench&menu=workbench");
await page.waitForFunction(() => document.querySelector("canvas")?.hasAttribute("data-first-frame-ms"), null, { timeout: 180000 });
// The row of the Uncommon armour sheet offer, as the page reports it.
await page.waitForFunction(() => document.querySelector("canvas")?.hasAttribute("data-workbench-offer"), null, { timeout: 60000 });
const row = await page.evaluate(() => Number(document.querySelector("canvas").getAttribute("data-workbench-offer")));
await page.locator("canvas").focus();

let n = 0;
const shot = async (still) => {
  const p = join(frames, `f${String(n++).padStart(4, "0")}.png`);
  await page.screenshot({ path: p });
  if (still) await page.screenshot({ path: join(out, still) });
};
// One frame at 8 fps of the GIF per 125 ms of the page.
const hold = async (k, still) => {
  for (let i = 0; i < k; i++) {
    await page.waitForTimeout(125);
    await shot(i === k - 1 ? still : undefined);
  }
};
const press = async (key) => {
  await page.keyboard.down(key);
  await page.waitForTimeout(60);
  await page.keyboard.up(key);
};

await hold(12);
for (let i = 0; i < row; i++) {
  await press("ArrowDown");
  await hold(2);
}
await hold(6);
await press("ArrowRight");
await hold(8, "web-offer.png");
await press("Enter");
await hold(10, "web-confirm.png");
await press("Enter");
// The craft takes 8 s.
await hold(76);
await hold(12, "web-made.png");
await browser.close();

execFileSync("ffmpeg", [
  "-y", "-loglevel", "error", "-framerate", "8", "-i", join(frames, "f%04d.png"),
  "-vf", "scale=800:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
  join(out, "workbench-web.gif"),
]);
rmSync(frames, { recursive: true, force: true });
console.log(`wrote ${join(out, "workbench-web.gif")}`);
