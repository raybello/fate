// Sign-in for the web client (FATE-99, ADR 0016, docs/architecture/auth.md).
//
// Online only when the page names a meta store: `?meta=<SpacetimeDB URL>&db=<database>`
// (or `data-meta-url` / `data-meta-db` on <html>), plus an identity provider for
// linking: `&issuer=<OIDC issuer>&client=<client id>` (or `data-oidc-issuer` /
// `data-oidc-client`). Without them the game plays on its solo store, as before.
//
// - First visit: SpacetimeDB makes an anonymous identity (POST /v1/identity);
//   its token is kept in IndexedDB (`fate-account`), and the account is made on
//   the first sign-in. The page asks for a display name once.
// - Link (`fateAccount.link()`): 16 random bytes go to `begin_link`, then the
//   whole page goes to the provider (a top-level redirect, never a popup or a
//   frame: the page is cross-origin isolated) and comes back with a code, which
//   becomes an id_token (PKCE); `FinishLink` with it links the provider account.
// - Another device (`fateAccount.recover()`): the same redirect; the id_token
//   signs in to the linked account, which then attaches a fresh anonymous
//   identity of this device's own, whose long-lived token is kept.
// - `fateAccount.signOut()` forgets the token.
//
// The wire format comes from the wasm (`account_*` in src/account.rs), so it
// stays `fate_meta::wire`'s. Every call is plain fetch with CORS.

import {
  account_call_sign_in,
  account_call_set_name,
  account_call_begin_link,
  account_call_finish_link,
  account_decode_reply,
} from "./fate_client_web.js";

const IDB = "fate-account";
const PENDING = "fate-account-pending";

function config() {
  const q = new URLSearchParams(location.search);
  const d = document.documentElement.dataset;
  const meta = q.get("meta") || d.metaUrl;
  if (!meta) {
    // Back from the provider at the bare redirect URI: the config went
    // with the pending sign-in.
    const p = JSON.parse(sessionStorage.getItem(PENDING) || "null");
    return (q.get("code") || q.get("error")) && p?.cfg ? p.cfg : null;
  }
  return {
    meta: meta.replace(/\/$/, ""),
    db: q.get("db") || d.metaDb || "fate-meta",
    issuer: (q.get("issuer") || d.oidcIssuer || "").replace(/\/$/, ""),
    client: q.get("client") || d.oidcClient || "fate-web",
  };
}

// ---- IndexedDB: one record, the device's token.
function idb() {
  return new Promise((resolve, reject) => {
    const r = indexedDB.open(IDB, 1);
    r.onupgradeneeded = () => r.result.createObjectStore("kv");
    r.onsuccess = () => resolve(r.result);
    r.onerror = () => reject(r.error);
  });
}
async function kv(mode, f) {
  const db = await idb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction("kv", mode);
    const r = f(tx.objectStore("kv"));
    tx.oncomplete = () => resolve(r?.result);
    tx.onerror = () => reject(tx.error);
  });
}
const getToken = () => kv("readonly", (s) => s.get("token"));
const putToken = (t) => kv("readwrite", (s) => s.put(t, "token"));
const dropToken = () => kv("readwrite", (s) => s.delete("token"));

// ---- SpacetimeDB over HTTP.
async function newIdentity(cfg) {
  const r = await fetch(`${cfg.meta}/v1/identity`, { method: "POST" });
  if (!r.ok) throw new Error(`identity: HTTP ${r.status}`);
  return (await r.json()).token;
}
async function call(cfg, token, bytes) {
  const r = await fetch(`${cfg.meta}/v1/database/${cfg.db}/call/meta_call`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
    body: JSON.stringify([Array.from(bytes)]),
  });
  if (!r.ok) throw new Error(`meta_call: HTTP ${r.status} ${await r.text()}`);
  const hex = await r.json();
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.substr(2 * i, 2), 16);
  const reply = JSON.parse(account_decode_reply(out));
  if (!reply.ok) throw new Error(reply.error);
  return reply;
}

const b64url = (bytes) =>
  btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const random = (n) => crypto.getRandomValues(new Uint8Array(n));
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const unhex = (s) => new Uint8Array(s.match(/../g).map((h) => parseInt(h, 16)));
let reqSeq = 0n;
const requestId = () => (BigInt(Date.now()) << 32n) | (BigInt(Math.floor(Math.random() * 2 ** 20)) << 8n) | reqSeq++;

// The page's own URL without the query: where the provider sends the code.
const here = () => location.origin + location.pathname;

async function provider(cfg) {
  if (!cfg.issuer) throw new Error("no identity provider (issuer=) configured");
  const r = await fetch(`${cfg.issuer}/.well-known/openid-configuration`);
  return r.json();
}

// Starts a top-level redirect to the provider; `mode` is "link" or "recover".
async function redirect(cfg, mode, secret) {
  const disc = await provider(cfg);
  const verifier = b64url(random(32));
  const challenge = b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))));
  const state = b64url(random(16));
  sessionStorage.setItem(
    PENDING,
    JSON.stringify({ mode, state, verifier, secret: secret ? hex(secret) : null, back: location.search, cfg }),
  );
  const u = new URL(disc.authorization_endpoint);
  u.search = new URLSearchParams({
    response_type: "code",
    client_id: cfg.client,
    redirect_uri: here(),
    scope: "openid email",
    // Only the passwordless email connection: the provider sends a one-time
    // code, with no password or social sign-in on its page (FATE-99).
    connection: "email",
    state,
    code_challenge: challenge,
    code_challenge_method: "S256",
  });
  location.assign(u.toString());
  await new Promise(() => {});
}

// Back from the provider with ?code&state: finish what `redirect` started.
async function returning(cfg, state) {
  const q = new URLSearchParams(location.search);
  const pending = JSON.parse(sessionStorage.getItem(PENDING) || "null");
  if (!pending || q.get("state") !== pending.state) return false;
  if (q.get("error")) {
    // The provider refused, e.g. a connection not on for this application:
    // say why, and carry on with the device's own account.
    sessionStorage.removeItem(PENDING);
    history.replaceState(null, "", here() + (pending.back || ""));
    state.linkError = `${q.get("error")}: ${q.get("error_description") || ""}`;
    console.warn("the provider refused the sign-in:", state.linkError);
    return false;
  }
  if (!q.get("code")) return false;
  sessionStorage.removeItem(PENDING);
  history.replaceState(null, "", here() + (pending.back || ""));
  const disc = await provider(cfg);
  const r = await fetch(disc.token_endpoint, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      grant_type: "authorization_code",
      code: q.get("code"),
      redirect_uri: here(),
      client_id: cfg.client,
      code_verifier: pending.verifier,
    }),
  });
  if (!r.ok) throw new Error(`token endpoint: HTTP ${r.status}`);
  const idToken = (await r.json()).id_token;
  if (pending.mode === "link") {
    const done = await call(cfg, idToken, account_call_finish_link(unhex(pending.secret)));
    state.account = done.account;
    state.linked = true;
  } else {
    // Recovery: the provider account's game account, then this device's own
    // long-lived identity attached to it.
    const acc = await call(cfg, idToken, account_call_sign_in("Player"));
    const secret = random(16);
    await call(cfg, idToken, account_call_begin_link(secret));
    const fresh = await newIdentity(cfg);
    const done = await call(cfg, fresh, account_call_finish_link(secret));
    await putToken(fresh);
    state.token = fresh;
    state.account = done.account ?? acc.account;
    state.linked = true;
  }
  return true;
}

function namePrompt(state) {
  if (state.account?.name !== "Player" || sessionStorage.getItem("fate-name-later")) return;
  const box = document.createElement("form");
  box.id = "fate-name";
  box.style.cssText =
    "position:fixed;top:1rem;left:50%;transform:translateX(-50%);z-index:10;padding:.75rem 1rem;" +
    "font:14px system-ui,sans-serif;color:#fff;background:#1d2330e6;border-radius:8px;display:flex;gap:.5rem;align-items:center";
  box.innerHTML =
    '<label>Your name <input name="n" minlength="3" maxlength="20" required style="font:inherit"></label>' +
    '<button style="font:inherit">Save</button><button type="button" style="font:inherit">Later</button>' +
    '<span class="err" style="color:#fca5a5"></span>';
  box.querySelector('button[type="button"]').onclick = () => {
    sessionStorage.setItem("fate-name-later", "1");
    box.remove();
  };
  box.onsubmit = async (e) => {
    e.preventDefault();
    try {
      await window.fateAccount.setName(box.n.value.trim());
      box.remove();
    } catch (err) {
      box.querySelector(".err").textContent = err.message === "Implausible" ? "Pick another name" : err.message;
    }
  };
  document.body.appendChild(box);
}

// Signs in (or stays solo); never blocks the game's start.
export async function boot() {
  const cfg = config();
  const state = { mode: cfg ? "online" : "solo", account: null, linked: false, started: performance.now() };
  window.fateAccount = {
    state,
    setName: async (name) => {
      await call(cfg, state.token, account_call_set_name(requestId().toString(), name));
      state.account = { ...state.account, name };
    },
    link: async () => {
      const secret = random(16);
      await call(cfg, state.token, account_call_begin_link(secret));
      await redirect(cfg, "link", secret);
    },
    recover: () => redirect(cfg, "recover", null),
    signOut: async () => {
      await dropToken();
      location.reload();
    },
  };
  if (!cfg) return state;
  try {
    state.token = (await getToken()) || null;
    if (!state.token) {
      state.token = await newIdentity(cfg);
      await putToken(state.token);
    }
    if (!(await returning(cfg, state))) {
      state.account = (await call(cfg, state.token, account_call_sign_in("Player"))).account;
    }
    state.signedInMs = performance.now() - state.started;
    document.documentElement.dataset.account = String(state.account.id);
    namePrompt(state);
  } catch (e) {
    state.error = String(e.message || e);
    console.warn("sign-in failed; playing solo:", e);
  }
  return state;
}
