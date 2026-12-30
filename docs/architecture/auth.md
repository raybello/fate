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

## Still to come (FATE-99)

- **Part 2:** the dev provider (`fate-auth --dev`), and a SpacetimeDB test of
  linking and recovery against it.
- **Part 3:** the clients. The web keeps its token in IndexedDB, desktop in
  the OS keychain (the `keyring` crate), and sign-out clears both. Then the
  name prompt, the link button, and a Playwright test that the page stays
  `crossOriginIsolated` through the redirect.
