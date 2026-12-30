# Admin tools

FATE-48. `fate-tools admin` reads the audit log, reverts a request and runs
the dupe scan on a SpacetimeDB database. Only the database's publisher can
do this: the module refuses any other identity. There is no Maincloud
database yet (ADR 0010), so for now the target is the local server.

```sh
# The local server (tools/dev/spacetime.sh up) and its publisher token:
export FATE_SPACETIME_OWNER_TOKEN=$(sed -n 's/^spacetimedb_token = "\(.*\)"$/\1/p' "${TMPDIR:-/tmp}/fate-spacetime/cli.toml")
URL=http://127.0.0.1:3010 DB=fate-meta-test

fate-tools admin audit --url $URL --db $DB --account 7 --since 1798387200000
fate-tools admin revert --url $URL --db $DB --request-id 0x8000000000000004000000000000002a
fate-tools admin dupe-scan --url $URL --db $DB
```

| Command | Does | Exit |
| --- | --- | --- |
| `audit --account N [--since MS]` | prints the account's audit rows (all accounts without `--account`) from a time, oldest first | 0 |
| `revert --request-id R` | writes compensating rows for request R and prints them; a second revert changes nothing | 0, or 2 with `conflict` if R destroyed an item or its materials are spent |
| `dupe-scan` | checks the three invariants over the whole database | 0 when clean, **1** with one `violation:` line each, for the nightly job |
| `register-server --server-id N --role R --key FILE` | registers the public half of a server's key (role `activity`, `world` or `orchestrator`); see [Matchmaking](../architecture/matchmaking.md#running-one) | 0 |

`--token` overrides `FATE_SPACETIME_OWNER_TOKEN`.

## Request ids

- A **client request id** is the `u128` the client sent.
- A **match grant** is `fate_meta::engine::internal_req(4, match_id)`.
- A **sign-in starter kit** is `internal_req(1, account)`.

The `req` column of `audit` shows each row's id. A revert is itself audited:
its rows have the note `revert`.

## The nightly dupe scan

Run `fate-tools admin dupe-scan` against each production database once a
night. A non-zero exit is the alert. Each violation names the item or
`(account, material)` stack, and `audit --account` shows its history.
