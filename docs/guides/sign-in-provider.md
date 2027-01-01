# Sign-in provider (Auth0)

The owner chose **Auth0's free tier** for the playtest's sign-in provider (FATE-99, 31 December 2026).
This page lists what the owner sets up once. After that, nothing in the code changes: the web page and
the desktop build read the provider from repository variables. How sign-in works is in
[Accounts and sign-in](../architecture/auth.md), and the options that were weighed are in
[ADR 0016](../adr/0016-sign-in.md).

Players still start anonymous. The provider is only for **linking** an account and **recovering** it
on another device, with a one-time code sent by email (passwordless).

```mermaid
flowchart LR
  o["owner: Auth0 tenant<br/>and two applications"] --> v["4 repository variables"]
  v --> d["docs workflow:<br/>web page names the provider"]
  v --> r["release and playtest workflows:<br/>desktop build has it baked in"]
  o --> s["meta store:<br/>allow_issuer"]
```

## 1. The tenant

1. Sign up at <https://auth0.com/signup> with the owner's account.
2. Create a tenant:
    - **Name:** `fate-playtest`, or any free name. The name becomes part of the issuer URL.
    - **Region:** **US**, near the owner and the hosted store. Pick EU instead if most testers are
      in Europe. The region can't be changed later.
    - **Environment tag:** Development. Free tier.

The issuer is then `https://<tenant>.<region>.auth0.com/` (for example
`https://fate-playtest.us.auth0.com/`). **Keep the slash at the end:** it is exactly the `iss` in
Auth0's id_tokens, and the meta store compares issuers character for character. Check it at
`https://<tenant>.<region>.auth0.com/.well-known/openid-configuration` (the `issuer` field).

## 2. Passwordless email

*Authentication → Passwordless → Email:* turn it on. Keep the one-time code (OTP), not the magic
link. Then *Authentication → Authentication Profile:* choose **Identifier First**. With *Identifier +
Password*, the login page keeps a password field even for the email connection. Under *Applications* in that panel, tick both applications from step 3 once they exist. The
free tier sends through Auth0's own email provider, which is enough for a playtest.

To keep testers to email codes, turn off *Username-Password-Authentication* and every social
connection for the two applications (each application's *Connections* tab).

Both clients ask for `connection=email`. Until the email connection is ticked for an application,
Auth0 refuses that application's sign-in with `the connection is not enabled`, and the game says so.
Without the *Connections* change, a sign-in that leaves out `connection=email` still gets
Auth0's default page, with a password and Google.

## 3. Two applications

Both are **public clients with PKCE**: neither has a client secret, so no secret goes anywhere.

### Fate web: Single Page Application

*Applications → Create Application → Single Page Web Applications*, named `Fate web`. Then under
*Settings*:

| Field | Value |
| --- | --- |
| Allowed Callback URLs | `https://fate.raymondbello11.workers.dev/play/`, `https://raybello.github.io/fate/play/` |
| Allowed Logout URLs | `https://fate.raymondbello11.workers.dev/play/`, `https://raybello.github.io/fate/play/` |
| Allowed Web Origins | `https://fate.raymondbello11.workers.dev`, `https://raybello.github.io` |
| Allowed Origins (CORS) | `https://fate.raymondbello11.workers.dev`, `https://raybello.github.io` |
| *Advanced → OAuth →* JSON Web Token Signature Algorithm | `RS256` (the default; SpacetimeDB refuses EdDSA) |
| *Advanced → OAuth →* OIDC Conformant | on (the default) |
| *Advanced → Grant Types* | Authorization Code only |

The page sends players back to its own address without the query (`origin + pathname`). So the
callback has to match **with the trailing slash**, and a page opened as `/play/index.html` would not
match. Add `http://127.0.0.1:8085/play/` and `http://127.0.0.1:8085` to the lists as well, to try the
tenant with `scripts/web-sign-in.sh`'s local server.

Copy the **Client ID**: it is `FATE_OIDC_WEB_CLIENT`.

### Fate desktop: Native

*Applications → Create Application → Native*, named `Fate desktop`. Then under *Settings*:

| Field | Value |
| --- | --- |
| Allowed Callback URLs | `http://127.0.0.1:47120/callback` |
| Allowed Logout URLs | `http://127.0.0.1:47120/` |
| *Credentials →* Authentication Method | None (the default for Native) |
| *Advanced → OAuth →* JSON Web Token Signature Algorithm | `RS256` |
| *Advanced → Grant Types* | Authorization Code only |

The desktop client opens the system browser and waits for the code on the loopback address
(RFC 8252). Auth0 wants the exact callback URL, port included, so the build uses one fixed port:
`47120`. If another program holds it, sign-in says so; the player closes that program and tries
again, or passes `--redirect-port`, which then has to be registered here too.

Copy the **Client ID**: it is `FATE_OIDC_DESKTOP_CLIENT`.

## 4. Repository variables

*GitHub → raybello/fate → Settings → Secrets and variables → Actions → **Variables*** (variables, not
secrets: none of these is secret):

| Variable | Value | Read by |
| --- | --- | --- |
| `FATE_OIDC_ISSUER` | `https://<tenant>.<region>.auth0.com/` | `docs.yml` (the web page), `release.yml` and `playtest.yml` (the desktop build) |
| `FATE_OIDC_WEB_CLIENT` | the `Fate web` client id | `docs.yml` |
| `FATE_OIDC_DESKTOP_CLIENT` | the `Fate desktop` client id | `release.yml`, `playtest.yml` |
| `FATE_OIDC_LOOPBACK_PORT` | `47120` | `release.yml`, `playtest.yml` |

Or from a shell:

```sh
gh variable set FATE_OIDC_ISSUER -R raybello/fate --body 'https://fate-playtest.us.auth0.com/'
gh variable set FATE_OIDC_WEB_CLIENT -R raybello/fate --body '<web client id>'
gh variable set FATE_OIDC_DESKTOP_CLIENT -R raybello/fate --body '<desktop client id>'
gh variable set FATE_OIDC_LOOPBACK_PORT -R raybello/fate --body 47120
```

What reads them:

| Where | How |
| --- | --- |
| Web page | `scripts/web-play-package.sh` writes `data-oidc-issuer` and `data-oidc-client` on `<html>` when both are set. A link's `issuer=` and `client=` still win |
| Desktop | `fate-client-native` takes `FATE_OIDC_ISSUER`, `FATE_OIDC_DESKTOP_CLIENT` and `FATE_OIDC_LOOPBACK_PORT` at build time (`option_env!`). `--issuer`, `--client-id` and `--redirect-port` still win. A build without them needs `--issuer` to link |
| Playtest host | `scripts/playtest-host.sh up` allows the issuer on its store when `FATE_OIDC_ISSUER` is set in the host's shell |

Unset, everything behaves as before: no provider on the page, and the desktop needs `--issuer`.

## 5. The meta store allows the issuer

A store only accepts issuers its publisher has allowed. For the playtest host:

```sh
export FATE_OIDC_ISSUER=https://fate-playtest.us.auth0.com/
export FATE_OIDC_WEB_CLIENT=<web client id> FATE_OIDC_DESKTOP_CLIENT=<desktop client id>
scripts/playtest-host.sh up ...
```

For any other store, the issuer and both client ids. A token counts only with its issuer and its
audience allowed, and an Auth0 id_token's audience is the application's client id:

```sh
fate-tools admin allow-issuer --issuer https://fate-playtest.us.auth0.com/ \
  --audience <web client id> --audience <desktop client id> \
  --url <store URL> --db <database> --token $OWNER_TOKEN
```

`scripts/playtest-host.sh up` needs `FATE_OIDC_WEB_CLIENT` and `FATE_OIDC_DESKTOP_CLIENT` set
beside `FATE_OIDC_ISSUER` for the same reason.

## 6. Try it

1. Rerun the docs workflow on `main` (`gh workflow run docs.yml -R raybello/fate`), or wait for the
   next merge. The page then names the provider.
2. Open a playtest link from `scripts/playtest-host.sh status` in a browser. In the console, run
   `fateAccount.link()`. Auth0's page asks for an email, sends a code, and returns to the game with
   the account linked (`fateAccount.state.linked`).
3. In a second browser profile, open the same link and run `fateAccount.recover()`: it lands on the
   same account.
4. Desktop: a playtest package built after step 4, then
   `--meta <store> --meta-db <db> --link-account`, and `--recover-account` on another machine.

## Free tier limits

The free tier covers far more monthly active users than a 12-person playtest needs. It sends a
limited number of emails a day through Auth0's own provider; for a public launch, set up a custom email
provider under *Branding → Email Provider*.
