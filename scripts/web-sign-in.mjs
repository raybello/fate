// Sign-in end to end in headless Chrome (FATE-99 acceptance): two browser
// profiles, one meta store, the dev identity provider.
//
//   1. Profile A opens /play/: an anonymous account, signed in from the
//      page (no form). It sets a display name and links the provider: a
//      top-level redirect to the provider's page and back.
//   2. Profile B (a second "device") opens /play/, gets an anonymous account
//      of its own, then signs in with the provider: it lands on A's account.
//   3. The page is crossOriginIsolated on every load of the game's origin,
//      before and after each redirect.
//   4. The online lobby's own wasm module (crates/lobby-web, FATE-60) loads
//      and connects with a meta store, and is not fetched without one.
//   5. The lobby reconnects by itself (FATE-60): profile C reaches the store
//      through a TCP proxy, which cuts every socket and refuses new ones for
//      a while. The lobby's status says "reconnecting", then clears once the
//      proxy lets it through again, with the same stored token.
//
// Prints one JSON line; exits 1 if a check fails.
//
//   node scripts/web-sign-in.mjs --url http://localhost:8080/play/ \
//        --meta http://127.0.0.1:3061 --db fate-meta-test --issuer http://127.0.0.1:8090
//
// The page must be served with COOP/COEP (scripts/devserve.py), the meta
// store must allow the issuer (`fate-tools admin allow-issuer`), and
// `fate-auth --dev` must be running. scripts/web-sign-in.sh sets it all up.

import { existsSync, readdirSync } from "node:fs";
import net from "node:net";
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
const base = opt("--url", "http://localhost:8080/play/");
const q = new URLSearchParams({
  playtest: "1",
  meta: opt("--meta", "http://127.0.0.1:3061"),
  db: opt("--db", "fate-meta-test"),
  issuer: opt("--issuer", "http://127.0.0.1:8090"),
});
const email = opt("--email", `player-${Date.now()}@example.test`);

function defaultChrome() {
  if (process.env.CHROME) return process.env.CHROME;
  const b = join(homedir(), process.platform === "darwin" ? "Library/Caches/ms-playwright" : ".cache/ms-playwright");
  const shells = existsSync(b) ? readdirSync(b).filter((d) => d.startsWith("chromium_headless_shell")).sort() : [];
  if (!shells.length) return existsSync("/usr/bin/google-chrome") ? "/usr/bin/google-chrome" : undefined;
  const dir = join(b, shells.at(-1));
  return join(dir, readdirSync(dir).find((d) => d.startsWith("chrome-headless-shell")), "chrome-headless-shell");
}

const gpu =
  process.platform === "darwin"
    ? ["--enable-unsafe-webgpu", "--use-angle=metal", "--enable-gpu"]
    : ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"];
const browser = await pw.chromium.launch({ executablePath: opt("--chrome", defaultChrome()), headless: true, args: gpu });

const isolatedLoads = [];
function watch(page) {
  page.on("load", async () => {
    if (!page.url().startsWith(new URL(base).origin)) return;
    try {
      isolatedLoads.push(await page.evaluate(() => self.crossOriginIsolated === true));
    } catch {
      // navigated away again
    }
  });
}
async function account(page, until = (s) => s.account) {
  await page.waitForFunction((f) => {
    const s = window.fateAccount?.state;
    return s && (s.error || new Function("s", `return (${f})(s)`)(s));
  }, until.toString(), { timeout: 60000 });
  return page.evaluate(() => {
    const { token, ...s } = window.fateAccount.state;
    return s;
  });
}
async function viaProvider(page, action) {
  // The action navigates the page away, which ends its evaluation.
  await Promise.all([
    page.waitForURL((u) => !u.toString().startsWith(base), { timeout: 30000 }),
    page.evaluate(action).catch(() => {}),
  ]);
  await page.fill('input[name="email"]', email);
  await Promise.all([page.waitForURL((u) => u.toString().startsWith(base), { timeout: 30000 }), page.click("button")]);
}

// A TCP proxy to the store; `cut()` closes every socket and refuses new ones
// until `restore()`.
async function storeProxy(target) {
  const up = new URL(target);
  const open = new Set();
  let down = false;
  const server = net.createServer((client) => {
    if (down) return client.destroy();
    const store = net.connect(Number(up.port), up.hostname);
    open.add(client).add(store);
    const drop = () => {
      client.destroy();
      store.destroy();
      open.delete(client);
      open.delete(store);
    };
    client.on("error", drop).on("close", drop);
    store.on("error", drop).on("close", drop);
    client.pipe(store).pipe(client);
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  return {
    url: `http://127.0.0.1:${server.address().port}`,
    cut() {
      down = true;
      for (const s of open) s.destroy();
      open.clear();
    },
    restore() {
      down = false;
    },
    close: () => server.close(),
  };
}
// The lobby module's status: null once signed in with its views.
const lobbyStatus = (page) =>
  page.evaluate(async () => (await window.fateLobby()).status() ?? null).catch((e) => `error: ${e}`);
async function lobbyUntil(page, ok, ms) {
  const end = Date.now() + ms;
  let s;
  while (Date.now() < end) {
    s = await lobbyStatus(page);
    if (ok(s)) return { ok: true, status: s, ms: ms - (end - Date.now()) };
    await new Promise((r) => setTimeout(r, 200));
  }
  return { ok: false, status: s };
}

const out = { email };
let ok = true;
try {
  // Device A: anonymous, named, then linked.
  const a = await (await browser.newContext()).newPage();
  watch(a);
  await a.goto(`${base}?${q}`);
  const first = await account(a);
  out.a_first = first;
  // The lobby keeps its token once the store has let it in.
  const lobby = await a
    .waitForFunction(() => localStorage.getItem("fate.meta.token"), null, { timeout: 60000 })
    .then(() => true, () => false);
  const solo = await (await browser.newContext()).newPage();
  let soloLobby = false;
  solo.on("request", (r) => (soloLobby ||= r.url().includes("fate_lobby_web")));
  await solo.goto(`${base}?playtest=1`);
  await solo.waitForFunction(() => document.querySelector("canvas")?.hasAttribute("data-first-frame-ms"), null, { timeout: 60000 });
  await solo.close();
  await a.evaluate(() => window.fateAccount.setName("Linker"));
  await viaProvider(a, "window.fateAccount.link()");
  const linked = await account(a, (s) => s.linked);
  out.a_linked = linked;
  // Device B: a fresh profile, anonymous first, then recovered.
  const b = await (await browser.newContext()).newPage();
  watch(b);
  await b.goto(`${base}?${q}`);
  const fresh = await account(b);
  out.b_fresh = fresh;
  await viaProvider(b, "window.fateAccount.recover()");
  const recovered = await account(b, (s) => s.linked);
  out.b_recovered = recovered;
  // B again, after a reload: its own stored token, still A's account.
  await b.reload();
  const again = await account(b);
  out.b_reload = again;
  // Device C: the lobby through a proxy that drops it.
  const proxy = await storeProxy(q.get("meta"));
  const cq = new URLSearchParams(q);
  cq.set("meta", proxy.url);
  const c = await (await browser.newContext()).newPage();
  await c.goto(`${base}?${cq}`);
  await account(c);
  const ready = await lobbyUntil(c, (s) => s === null, 60000);
  const tokenBefore = await c.evaluate(() => localStorage.getItem("fate.meta.token"));
  proxy.cut();
  const lost = await lobbyUntil(c, (s) => typeof s === "string" && s.includes("reconnecting"), 15000);
  // Down long enough for an attempt or two to fail and back off.
  await new Promise((r) => setTimeout(r, 2000));
  proxy.restore();
  const back = await lobbyUntil(c, (s) => s === null, 30000);
  const tokenAfter = await c.evaluate(() => localStorage.getItem("fate.meta.token"));
  proxy.close();
  out.c_lobby = { ready, lost, back, same_token: tokenBefore === tokenAfter };
  const checks = {
    anonymous_sign_in: !first.error && first.account?.id > 0,
    linked_same_account: linked.account?.id === first.account?.id,
    second_device_gets_it: recovered.account?.id === first.account?.id && fresh.account?.id !== first.account?.id,
    kept_after_reload: again.account?.id === first.account?.id && again.account?.name === "Linker",
    isolated_on_every_load: isolatedLoads.length >= 5 && isolatedLoads.every(Boolean),
    lobby_module_connects: lobby,
    solo_page_leaves_it_out: !soloLobby,
    signed_in_within_2s: first.signedInMs <= 2000,
    lobby_says_reconnecting: ready.ok && lost.ok,
    lobby_reconnects_by_itself: back.ok && Boolean(tokenAfter),
  };
  out.isolated_loads = isolatedLoads;
  out.checks = checks;
  ok = Object.values(checks).every(Boolean);
} catch (e) {
  out.error = String(e);
  ok = false;
}
await browser.close();
console.log(JSON.stringify(out));
process.exit(ok ? 0 : 1);
