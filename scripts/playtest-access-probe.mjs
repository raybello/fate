// Checks the playtest's public front from the real web page (FATE-67,
// ADR 0018): opens the page in a fresh Chrome profile and, from it, fetches
// the store's ping and opens a match's WebSocket. Prints one JSON line per
// check; exits 1 if any fails.
//
//   node scripts/playtest-access-probe.mjs --store https://fate-store.DOMAIN \
//        --ws wss://fate-play.DOMAIN/m/<port>/play-ws
//        [--page https://fate.raymondbello11.workers.dev/play/]
//        [--spki <base64,...>]     trust only these keys (Caddy's dev CA, for --public localhost)
//        [--local-network]         allow Chrome's local network access (LAN and *.localhost)
//
// Needs `playwright-core` (npm i playwright-core) and a Chromium: $CHROME, or
// Playwright's cached headless shell.

import { existsSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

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
const page = opt("--page", "https://fate.raymondbello11.workers.dev/play/");
const store = opt("--store");
const ws = opt("--ws");
if (!store || !ws) {
  console.error("usage: --store https://… --ws wss://…/play-ws");
  process.exit(2);
}

function chrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const base = join(homedir(), process.platform === "darwin" ? "Library/Caches/ms-playwright" : ".cache/ms-playwright");
  const shells = existsSync(base) ? readdirSync(base).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  for (const s of shells.reverse()) {
    for (const sub of ["chrome-headless-shell-mac-arm64", "chrome-headless-shell-mac-x64", "chrome-headless-shell-linux64"]) {
      const exe = join(base, s, sub, "chrome-headless-shell");
      if (existsSync(exe)) return exe;
    }
  }
  throw new Error("no Chromium: set CHROME");
}

const profile = mkdtempSync(join(tmpdir(), "fate-probe-"));
const spki = opt("--spki");
const ctx = await pw.chromium.launchPersistentContext(profile, {
  executablePath: chrome(),
  headless: true,
  args: spki ? [`--ignore-certificate-errors-spki-list=${spki}`] : [],
});
if (args.includes("--local-network")) {
  await ctx.grantPermissions(["local-network-access"], { origin: new URL(page).origin });
}
const tab = await ctx.newPage();
await tab.goto(page, { waitUntil: "domcontentloaded" });
const results = await tab.evaluate(
  async ([store, ws]) => {
    const out = [{ check: "page", ok: self.crossOriginIsolated, origin: location.origin, isolated: self.crossOriginIsolated }];
    try {
      const r = await fetch(`${store}/v1/ping`, { mode: "cors" });
      out.push({ check: "store", ok: r.ok, status: r.status });
    } catch (e) {
      out.push({ check: "store", ok: false, error: String(e) });
    }
    const t = performance.now();
    out.push(
      await new Promise((res) => {
        const s = new WebSocket(ws);
        s.onopen = () => {
          s.close();
          res({ check: "match", ok: true, open_ms: Math.round(performance.now() - t) });
        };
        s.onerror = () => res({ check: "match", ok: false, error: "no connection" });
        setTimeout(() => res({ check: "match", ok: false, error: "timeout" }), 5000);
      }),
    );
    return out;
  },
  [store, ws],
);
await ctx.close();
rmSync(profile, { recursive: true, force: true });
for (const r of results) console.log(JSON.stringify(r));
process.exit(results.every((r) => r.ok) ? 0 : 1);
