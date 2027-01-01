# 0016: Sign-in and account recovery

- **Status:** Accepted (provider chosen by the owner, 2026-12-31)
- **Date:** 2026-12-29
- **Deciders:** Tiny (lead); the provider account goes to the owner
- **Plane:** FATE-99; spec 07b §13

## Context

Matchmaking and join tokens need a signed-in account (FATE-60). Spec 07b §13:
- the first launch creates an anonymous SpacetimeDB identity and its token;
- the player then sets a display name, and can link an identity provider (OIDC, magic-link email) to recover the account on another device;
- there are no third-party iframes or popups, because the web page is cross-origin isolated (ADR 0014). OAuth is a top-level redirect that returns to the game's origin.

Plane assumed a Rust `fate-auth` service would verify the provider's
id_token and call a trusted reducer, because reducers can't make network
calls.

## What we found

SpacetimeDB verifies OIDC id_tokens itself. A connection or HTTP call that
presents an id_token from any issuer makes SpacetimeDB fetch
`<issuer>/.well-known/openid-configuration` and its JWKS, check the
signature and expiry, and derive the identity from (`iss`, `sub`). The
claims then reach the module through `sender_auth().jwt()` in a procedure's
transaction.

Checked on SpacetimeDB 2.19 with a local issuer: an ES256 token signed by
`openssl`, with discovery and JWKS served on `http://127.0.0.1:9098`. SpacetimeDB
fetched both and exchanged the token for one of its own, with `iss` and
`sub` intact. The same (`iss`, `sub`) always gets the same identity, on any
device.

So no service has to verify the provider's token. The module only has to
know which issuers it trusts, and which game account each identity belongs
to.

## Options for the provider

| Option | For | Against |
| --- | --- | --- |
| A. Self-hosted Keycloak | Free, no vendor, full OIDC (code flow and PKCE) | Another server to run. Magic-link email needs an SMTP sender, which is a third-party account in practice. |
| B. Ory (Kratos and Hydra) self-hosted, or Ory Network | Built for passwordless, and open source | Two services to run self-hosted, or a vendor account |
| C. Clerk | Hosted, email magic links built in, free tier | Vendor account. OIDC-provider mode is secondary to its own SDKs. |
| D. Auth0 | Hosted, standard OIDC with passwordless email, free tier | Vendor account. Its free tier's limits need checking at sign-up. |

Every option works with the design below, which needs only standard OIDC:
the authorization code flow with PKCE for a public client, a top-level
redirect, and CORS on the token endpoint.

## Decision

**The design is provider-agnostic. The provider is D, Auth0's free tier**,
chosen by the owner on 31 December 2026.

- **Provider: D (Auth0 passwordless email).** It delivers the email, which
  is the hard part of magic links. A, Keycloak, stays the fallback if we'd
  rather not depend on a vendor, and it needs an SMTP sender. The owner
  creates the tenant; the code reads it from the `FATE_OIDC_*` repository
  variables, so nothing else changes then
  ([Sign-in provider](../guides/sign-in-provider.md)).
- **Development uses our own dev provider** (`fate-auth --dev`, part 2):
  discovery, JWKS and a dev sign-in page on localhost, so the whole flow
  runs with no third party.
- **Anonymous play:** `POST /v1/identity` (or the SDK's first connection)
  gives an identity and token. The client keeps the token in IndexedDB on
  the web and in the OS keychain on desktop. `Credential::Token` signs in
  with it, and `set_display_name` sets the name.
- **Linking:**
  1. The client makes a 16-byte secret with the browser's or the OS's
     cryptographic RNG.
  2. It sends the secret with `begin_link` over the anonymous connection,
     and the module keeps it in a private table for `link_secret_s`.
  3. It redirects the top-level page to the provider, and gets the
     id_token back through the code flow.
  4. It connects with the id_token and calls `link(id_token, secret)`. The
     module takes (`iss`, `sub`) from the token SpacetimeDB checked, and
     records the link in `account_link`, unique on (`iss`, `sub`). It also
     records the new identity in `account_identity`.

  The secret is the proof that both connections are the same player. The
  module's RNG is seeded from the timestamp, so the module doesn't make it.
- **Recovery:** another device signs in with the provider. Its id_token gives
  the same identity, so `account_identity` finds the same account and
  inventory.
- **Trusted issuers:** only issuers the publisher allows (`allow_issuer`)
  can link or sign in as provider accounts, and only for the audiences it
  allows with them: the client ids of the game's own applications. SpacetimeDB's own anonymous
  tokens are never on the list.

```mermaid
sequenceDiagram
  participant C as Client (game origin)
  participant S as SpacetimeDB (meta)
  participant P as Identity provider
  C->>S: POST /v1/identity (first launch)
  S-->>C: anonymous identity + token (IndexedDB / keychain)
  C->>S: SignIn, set_display_name
  C->>S: begin_link(secret)   [secret from crypto RNG]
  C->>P: top-level redirect: authorize (code + PKCE)
  P-->>C: redirect back to the game origin with a code
  C->>P: token endpoint (CORS) → id_token
  C->>S: connect with the id_token, link(secret)
  Note over S: SpacetimeDB checked the id_token;<br/>account_link(iss, sub) + account_identity
  C->>S: (another device) connect with the id_token → same account
```

## Consequences

- **No `fate-auth` verifier.** `fate-auth` is only the dev provider, and
  production uses the chosen provider directly.
- **`Credential::Oidc { issuer, subject }`** is the memory store's
  stand-in for a checked id_token, used in tests and dev tools. On
  SpacetimeDB the id_token goes in `Credential::Token`.
- **The page stays isolated:** a redirect leaves the origin and comes back,
  so the page is never framed. The provider's pages need no COOP or COEP of
  their own.
- **To do:** the dev provider and a SpacetimeDB test of linking and recovery
  (part 2); the clients' storage, screens and Playwright test (part 3); the
  owner's provider account.
