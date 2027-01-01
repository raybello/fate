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
| `oidc_issuer` | issuer, or issuer and audience joined by a newline | issuers the publisher allows (`allow_issuer`), and the audiences it allows for each |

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

## Email code only (Auth0)

Both clients ask the provider for one connection: `connection=email`, Auth0's passwordless email,
where the player types an email address and then the one-time code sent to it. The rest of the
request is the same for both: `response_type=code`, `scope=openid email`, PKCE S256 and a random
`state`. The web page comes back to its own address (`origin + pathname`), and the desktop to
`http://127.0.0.1:47120/callback`.

- **A refusal is shown, not lost.** When the provider sends `error=` instead of a code (for example
  `the connection is not enabled` while the email connection is off for the application), the
  desktop prints *the provider refused the sign-in: invalid_request: the connection is not
  enabled*. The page keeps playing on the device's own account and puts the same text in
  `fateAccount.state.linkError`.
- **The loopback waits for `/callback`.** Other requests on the port (a favicon, or a connection the
  browser opens ahead and sends nothing on) get a 404 or time out after 5 s, and the client keeps
  waiting for the redirect.
- **The dev provider behaves the same way.** `fate-auth --dev` only shows its form for
  `connection=email`, and refuses anything else with Auth0's error. So CI's web sign-in job and
  `signs_in_links_and_recovers_against_a_local_stack` fail if a client stops asking for the email
  connection.

### What the server checks

SpacetimeDB checks a token when the connection opens: its signature against the keys the issuer
publishes (`jwks_uri` in its discovery document), and its expiry. The module then takes a token as
a provider account only when **both** of these are in `oidc_issuer`:

- its issuer (`iss`), compared character for character (Auth0's ends with `/`);
- that issuer joined by a newline to one of its audiences (`aud`). An Auth0 id_token's audience is
  the application's client id.

A token from an allowed issuer for any other audience is refused outright: every call with it
returns `Unauthorized`. SpacetimeDB derives the identity from the issuer and subject alone, so a
token that another application in the same Auth0 tenant got for the same person has that person's
identity; treated as anonymous, it would still find their account. So it can't reach an account its
subject linked (`a_token_for_another_audience_does_not_reach_the_linked_account`).
Allow them with:

```sh
fate-tools admin allow-issuer --issuer https://fate-playtest.us.auth0.com/ \
  --audience 9fhUHCcEweW210WQpWNQ1Rf5Kwoy74sx --audience aguoCcwME5ST5NIBcuIRKBC1wR0Xww6w \
  --url <store URL> --db <database> --token $OWNER_TOKEN
```

`scripts/playtest-host.sh up` does the same from `FATE_OIDC_ISSUER`, `FATE_OIDC_WEB_CLIENT` and
`FATE_OIDC_DESKTOP_CLIENT`. `tools/dev/spacetime.sh allow-issuer <url>` allows the dev provider's
audience, `fate`.

### Checked against the owner's tenant (2027-01-01)

| Check | Before the owner's changes | After |
| --- | --- | --- |
| Discovery, `https://fate-playtest.us.auth0.com/.well-known/openid-configuration` | issuer `https://fate-playtest.us.auth0.com/`, RS256 keys at `/.well-known/jwks.json`, PKCE S256 | the same |
| Authorize, no `connection` | Auth0's default page: email and password, sign-up, **Continue with Google** (below) | refused: `no connections enabled for the client` |
| Authorize, `connection=email`, web and desktop clients | refused at the callback: `the connection is not enabled` | *Welcome*: one email field and **Continue** (below), for *Fate web* and *Fate Desktop*; after an email, *Verify Your Identity* asks for the code. No password field, no Google. *Sign up* also asks only for an email |
| Both callbacks, `https://raybello.github.io/fate/play/` and `http://127.0.0.1:47120/callback` | registered: Auth0 redirects to them | the same |
| The desktop's loopback on 47120, Auth0's real redirect | caught by `wait_for_callback`; the game reports *the provider refused the sign-in: invalid_request: the connection is not enabled* | not repeated: a code redirect needs a real inbox; the flow after the code is the one CI runs against the dev provider |

The owner's steps are in [Sign-in provider](../guides/sign-in-provider.md#2-passwordless-email).
`cargo test -p fate-client-native -- --ignored the_real_tenant` checks the tenant again. It follows
the authorize request with the desktop client, and passes once the page has an email field and no
password or Google. It passes since the owner chose *Identifier First*. The page still carries a
hidden password input (a decoy for password managers), so the test looks for a visible one.

The two screens a player sees, captured from the desktop client's authorize request. The code
screen was reached with `fate-docs@example.com`, a reserved address no mail reaches; Auth0 makes
the user only when a code is verified, so no account was created.

![Auth0's email screen for Fate Desktop: one email field and Continue](../assets/playtest/auth0-sign-in-email.png){ width="420" }
![Auth0's code screen: the email sent, and a field for the code](../assets/playtest/auth0-sign-in-code.png){ width="420" }

Before the owner's changes, Auth0's default page offered a password, sign-up and Google:

![Auth0's default login page for Fate Desktop, with password, sign-up and Google](../assets/playtest/auth0-sign-in-default.png){ width="300" }

## Still to come (FATE-99)

- **In-game buttons:** "Link email" and "Sign in on this device" in the
  menus. The page's `fateAccount` calls are ready for them.
