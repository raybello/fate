# Accounts and sign-in

How a player gets an account and keeps it across devices (FATE-99, spec 07b
§13). [ADR 0016](../adr/0016-sign-in.md) has the decision and the provider
options.

## In short

- **Anonymous first.** The first launch gets a SpacetimeDB identity and
  token, with no form to fill in. The token is the account.
- **A display name** comes next (`set_display_name`). It follows `data/meta.ron`'s
  `accounts` rules and need not be unique.
- **Link to recover.** Linking an identity provider (magic-link email) lets
  the same account sign in on any device.

## The calls

| `MetaStore` | Who | What |
| --- | --- | --- |
| `sign_in(Credential::Token(t))` | client | `t` is the anonymous token, or a provider's id_token. Either signs in to the account it belongs to, and a first sign-in creates one |
| `set_display_name(req, s, name)` | player | 3 to 20 characters: letters, digits, and single spaces, `-`, `_` or `.` between them. No blocked word. Else `Implausible` |
| `begin_link(s, secret)` | player | Keeps the client's 16-byte random `secret` for `link_secret_s` (600 s). Returns when it expires |
| `link(Credential::Token(id_token), secret)` | client | Joins the provider's (`iss`, `sub`) to `secret`'s account and returns a session for it |

Refusals:
- `link` with an unknown or expired secret, or a used one: `NotFound`;
- a provider account already linked to another game account, or one with a game account of its own: `Conflict`;
- an issuer the publisher hasn't allowed: `Unauthorized`.

The memory store takes `Credential::Oidc { issuer, subject }` in place of an
id_token, for tests and tools.

## Tables (SpacetimeDB)

| Table | Key | Holds |
| --- | --- | --- |
| `account` | id; `identity` unique | the first identity, from the anonymous token |
| `account_identity` | identity | further identities: a linked provider's |
| `account_link` | `issuer` and `subject` joined, unique | which game account a provider account is |
| `link_secret` | the secret (hex) | pending links: account and expiry. Private |
| `oidc_issuer` | issuer | issuers the publisher allows (`allow_issuer`) |

The `my_*` views find the caller's account through `account` or
`account_identity`, so a linked device sees the same items.

## Display names

```text
fold:  case → lower; 0→o, 1/!→i, 3→e, 4/@→a, 5/$→s, 7→t; drop everything else
check: 3 ≤ length ≤ 20, allowed characters, no edge or double spaces,
       no blocked word inside the folded name
```

For example, `Sh1tlord` folds to `shitlord` and is refused, while `Peacock`
and `Grapevine` are allowed. Short words that sit inside innocent names are
left off the list and handled by reports.

## The dev provider (`fate-auth --dev`)

A minimal OIDC issuer for development and tests (`crates/auth`), so the
whole flow runs with no third party. It signs ES256 id_tokens; SpacetimeDB
refuses EdDSA ("InvalidAlgorithm", checked on 2.19).

```sh
fate-auth --dev --listen 127.0.0.1:8090        # makes dev-oidc.pk8 on first start
fate-tools admin allow-issuer --issuer http://127.0.0.1:8090 --url http://127.0.0.1:3010 --db fate-meta --token $OWNER
```

| Endpoint | What |
| --- | --- |
| `GET /.well-known/openid-configuration`, `GET /jwks.json` | Discovery and the public key. SpacetimeDB fetches them to check a token |
| `GET /authorize` | The authorization code flow with PKCE S256. It shows a form where any email signs in, then redirects back with a code. Only `localhost` and `127.0.0.1` redirect URIs are accepted |
| `POST /token` | Exchanges the code and its verifier for an id_token (`sub` = `dev:<email>`, `aud` = `fate`). Sends CORS headers, so the game's page can call it |

The SpacetimeDB conformance harness runs one on a free port, allows its
issuer, and mints tokens with `DevIssuer::mint`. So
`display_names_and_account_links` links and recovers accounts against the
real module in CI's `spacetime` job.

## The web client (`web/account.js`)

The page signs in beside the game's start, and never in front of it. It
does so only when it names a meta store: `?meta=<SpacetimeDB URL>&db=<database>`,
or `data-meta-url` and `data-meta-db` on `<html>`. Linking also needs
`issuer=` and `client=` (or `data-oidc-issuer` and `data-oidc-client`, which
the deployed page gets from the `FATE_OIDC_*` repository variables:
[Sign-in provider](../guides/sign-in-provider.md)).
Without them the game plays on its solo store as before.

- **First visit:** `POST /v1/identity` makes the identity. Its token goes in
  IndexedDB (`fate-account`), and `SignIn` makes the account. The page asks
  for a display name once.
- **Every call is plain `fetch` with CORS** to
  `/v1/database/<db>/call/meta_call`. The wasm encodes and decodes the
  calls (`account_*` in `src/account.rs`), so the format is
  `fate_meta::wire`'s.
- **`fateAccount.link()`** sends 16 random bytes to `begin_link`, then
  redirects the whole page to the provider (code flow with PKCE). Back on
  the game's origin it exchanges the code for an id_token and calls
  `FinishLink` with it.
- **`fateAccount.recover()`**, on another device, does the same redirect.
  The id_token signs in to the linked account. That account then makes a
  secret, and a fresh anonymous identity of this device's own redeems it
  (`FinishLink` from an identity with no account attaches the device). The
  device keeps that identity's long-lived token, because an id_token lasts
  an hour.
- **`fateAccount.signOut()`** forgets the token.

`scripts/web-sign-in.sh` runs it all in headless Chrome: a local
SpacetimeDB, `fate-auth --dev`, and two browser profiles. CI runs it as the
optional `web isolation and sign-in (headless Chrome)` job. Measured locally:

| Check | Result |
| --- | --- |
| Anonymous sign-in, profile A, after the wasm loads | 630 ms (budget 2 s) |
| A links the provider (redirect and back) | same account, linked |
| Profile B: anonymous first, then recovers | B's own account 9 → A's account 1 |
| B after a reload, with its own stored token | account 1, name `Linker` |
| `crossOriginIsolated` on each load of the game's origin | 5 of 5 |
| Profile C's lobby, its store cut for 2 s by a proxy (FATE-60) | "reconnecting", then back by itself; checked in CI's run, not yet measured locally |

## The desktop client (`crates/client-native/src/account.rs`)

Online with `--meta <SpacetimeDB URL>` (and `--meta-db`). Without it the game
plays solo as before.

| Flag | What |
| --- | --- |
| `--meta URL` | Signs in beside the start, with the token from the OS keychain, or a new anonymous identity whose token is then kept |
| `--link-account [--issuer URL]` | Links this machine's account to the provider in the system browser, then exits |
| `--recover-account [--issuer URL]` | Signs in to the provider's account on this machine (from another device), then exits |
| `--sign-out` | Deletes the kept token |

- **The keychain** goes through the `keyring` crate (MIT OR Apache-2.0):
  the macOS Keychain, Windows Credential Manager, or the Linux Secret
  Service through zbus with rust crypto, so no C library is needed. The
  entry is `io.github.raybello.fate` / `spacetimedb-token`.
- **The browser flow** is OAuth for native apps (RFC 8252): the system
  browser opens the provider's authorize page, which redirects to
  `http://127.0.0.1:<port>/callback`, with PKCE: any free port, or the one
  registered with the provider (`--redirect-port`, or the build's
  `FATE_OIDC_LOOPBACK_PORT`). The game waits on that port,
  exchanges the code for an id_token, then links or recovers as the web
  client does.
- **HTTP** is `ureq` (MIT OR Apache-2.0) over rustls on `ring`, native
  only. The calls are encoded with `fate_meta::wire`.

The tests in `account.rs`:
- `the_keychain_keeps_and_forgets_a_token` (`FATE_TEST_KEYCHAIN=1`) runs on the real keychain, under an entry of its own. It passed on macOS.
- `signs_in_links_and_recovers_against_a_local_stack` (`FATE_SPACETIME_URL`, `FATE_AUTH_URL`) signs in anonymously, links through the loopback flow, and recovers on a second "machine". It passed against a local SpacetimeDB and `fate-auth --dev`.

## Still to come (FATE-99)

- **In-game buttons:** "Link email" and "Sign in on this device" in the
  menus. The page's `fateAccount` calls are ready for them.
