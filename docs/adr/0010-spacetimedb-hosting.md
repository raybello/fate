# 0010: SpacetimeDB licence and hosting

- **Status:** Accepted (2026-12-27)
- **Date:** 2026-12-27
- **Deciders:** Tiny (lead), 2026-12-27. The owner signs off if the cost passes $500 a month.
- **Plane:** FATE-41. It blocks FATE-43 and sets FATE-42's adapter priority.

## Context

Phase 2 puts accounts, items, perk rolls, materials and world edit logs in
SpacetimeDB (spec 07a §1, §2 and §7). Every game, tool and server call goes
through the `fate-meta` trait (FATE-42), so the backend can be swapped for
another one by changing one adapter crate. Before any persistence code depends on
SpacetimeDB, we need to decide how it is licensed and where it runs.

We would pin **SpacetimeDB v2.19.0** (released 2026-12-17, the newest
release when this ADR was written). Three things drive the choice:

- **Licence.** The self-hosted server is under the Business Source License 1.1,
  with an Additional Use Grant that limits production use.
- **Cost.** We need the cost at 1k, 10k and 100k monthly active users (MAU),
  using the 07a §2 size estimates of about 5 KB per account and 2 KB per item.
- **Memory and latency.** SpacetimeDB keeps tables in memory. Maincloud caps
  each database's resident memory, and runs in one region.

The databases we plan to have are **meta** (accounts and inventory, Phase 2),
**world edit logs** (FATE-47, Phase 2) and **matchmaking** (Phase 3).

## The licence, read

The Additional Use Grant for v2.19.0, quoted from `LICENSE.txt` at tag `v2.19.0`:

> You may make use of the Licensed Work provided your application or service
> uses the Licensed Work with no more than one SpacetimeDB instance in
> production and provided that you do not use the Licensed Work for a
> Database Service.
>
> A "Database Service" is a commercial offering that allows third parties
> (other than your employees and contractors) to access the functionality of
> the Licensed Work by creating tables whose schemas are controlled by such
> third parties.

The change date is **2031-12-11**. On that date v2.19.0 becomes AGPL v3.0 with
a linking exception.

| Question | Reading | Confidence |
| --- | --- | --- |
| Can we run it in development, CI and playtests? | Yes. The BSL allows any non-production use, so `spacetime start` in CI and on dev machines is fine. | High |
| Are we a "Database Service"? | No. Players never create tables or control schemas; only our modules define them. | High |
| Do the Rust module bindings and the client SDK carry the BSL? | No. `crates/bindings`, `crates/sats`, `crates/lib` and `sdks/rust` each have their own Apache 2.0 `LICENSE`, so our module and the `fate-meta-spacetime` adapter link only Apache code. Only the server (`crates/standalone`, `crates/core` and so on) is under the BSL. | High |
| Is one `spacetime start` host running several databases (meta, world logs, matchmaking) one "instance"? | Probably yes. "Instance" is not defined, but the natural reading is one running SpacetimeDB server, and one server hosts many databases. | Medium: **asked the vendor** |
| Do a hot standby or a read replica count as a second instance? | Unclear. | Low: **asked the vendor** |
| Do two hosts (for example one in the EU and one in the US) count as two instances? | Yes. That needs a commercial licence. | High |
| Does the BSL apply to Maincloud? | No. Maincloud is Clockwork Labs' own service, under its terms of service. The licence question only arises for self-hosting. | High |

The question to Clockwork Labs is drafted in
[0010 vendor question](0010-vendor-question.md).

!!! note "Vendor question: not sent"
    Not sent; we revisit it if we move to self-hosting. With Maincloud
    chosen, what counts as one instance only matters for the self-host
    fallback (option B). Until then we **assume** that one SpacetimeDB server
    process hosting several databases is one production instance, and that
    a standby needs a commercial licence. Development and CI run a local
    standalone server, which is non-production use and allowed by the BSL.

## Options

| Option | For | Against |
| --- | --- | --- |
| **A. Maincloud (Pro plan)** | No ops work. The BSL does not apply. About $25 to $36 a month up to 10k MAU. Several databases at no extra charge. | One region (US East). 24 GiB of resident memory per database. Vendor lock-in for hosting. Player data in the US needs a data processing agreement for EU players (GDPR). |
| B. Self-host one instance with several databases | Cheaper at scale. We choose the region (an EU host). No per-database memory cap; we are limited only by the machine. | We run backups, upgrades and monitoring. No standby until the vendor answers. Still one region only. One machine has to hold every database in memory. |
| C. Postgres behind `fate-meta` now | No licence question. Mature tooling and replicas in many regions. | We write a server for the reducers and subscriptions ourselves, which is the work SpacetimeDB saves us. It delays FATE-43 to FATE-48. |

## Costs

### Maincloud prices

These are from the [pricing page](https://spacetimedb.com/pricing), version
v2.19, read on 2026-12-27. Energy is billed in TeV, and
paid plans charge 2,592 TeV per dollar after their monthly credit. The unit
prices below come from dividing each plan's credit by what the page says it
covers.

| Resource | Pro allowance per 100,000 TeV | Unit price |
| --- | --- | --- |
| Table storage | 38.6 GB-month | $1.00 per GB-month |
| Egress | 500 GB | $0.077 per GB |
| Reducer calls | 120 M | $0.32 per million |
| Bytes written | 1 TB | $0.039 per GB |
| Bytes scanned | 5 TB | $0.0077 per GB |
| CPU | 200 T instructions | $0.19 per T |

| Plan | Price | Credit included | Resident memory per database |
| --- | --- | --- | --- |
| Free | $0 | 2,500 TeV (about $0.96) | 1 GiB, 5 databases per project |
| **Pro** | $25 a month | 100,000 TeV (about $38.58) | 24 GiB, unlimited databases |
| Team | $250 a month | 250,000 TeV (about $96.45) | 24 GiB, unlimited databases |

### Model

Each MAU's usage per month is:

$$
\text{usage} = S \cdot p_s + E \cdot p_e + C \cdot p_c + W \cdot p_w + R \cdot p_r + I \cdot p_i
$$

The bill is $25 plus whatever usage exceeds the plan's credit:

$$
\text{bill} = 25 + \max(0,\ N \cdot \text{usage}_{1k} - 38.58)
$$

The inputs per 1k MAU are below. The registered accounts are three times the MAU,
because lapsed players keep their data.

| Input | Assumption | Per 1k MAU |
| --- | --- | --- |
| Active accounts | 5 KB + 200 items × 2 KB (07a §2, and FATE-43's typical inventory) | 0.405 GB |
| Lapsed accounts (2k) | 5 KB + 20 items × 2 KB | 0.090 GB |
| Audit log, kept hot for 30 days | 1,000 rows per MAU per month × 200 B; older rows archived to object storage | 0.200 GB |
| **Meta database, S** | | **0.695 GB** |
| **World edit logs, S** | 1.2 MB per active world: 200 touched chunks × about 128 edits × 48 B. Compaction (07a §7) caps a chunk at 256 edits, and idle worlds compact fully into snapshots in object storage. | **1.2 GB** |
| Reducer calls, C | Edit batches every 10 s while editing, plus about 500 meta calls | 2 M |
| Egress, E | 30 sign-ins × the initial `my_items` subscription, plus deltas and edits | 20 GB |
| Writes W, scans R, CPU I | | 2 GB, 50 GB, 2 T |

**Worked example at 10k MAU.** The usage per 1k MAU is
$1.89 + 1.56 + 0.64 + 0.08 + 0.39 + 0.39 \approx \$4.94$ (the parts are rounded). At $N = 10$ that is
$\$49.4$. The bill is $25 + (49.4 - 38.58) = \$35.8$ a month.

| MAU | Usage | **Maincloud Pro bill** | Per 1k MAU | Meta memory | World-log memory |
| --- | --- | --- | --- | --- | --- |
| 1k | $4.9 | **$25 a month** | $25.0 | 0.6 GiB | 1.1 GiB |
| 10k | $49.4 | **$36 a month** | $3.58 | 6.5 GiB | 11.2 GiB |
| 100k | $494 | **$481 a month** | $4.81 | 64.7 GiB (needs at least 3 shards) | 112 GiB (needs at least 5 shards) |

The marginal cost is about **$4.94 per 1k MAU per month**, of which storage is
$1.89. The bill reaches **$500 a month at about 104k MAU**. The Team plan
never beats Pro, because its extra credit costs more than the credit is worth.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Maincloud Pro monthly bill against MAU, with the $500 owner sign-off line",
  "width": "container",
  "height": 220,
  "layer": [
    {
      "data": {"values": [
        {"mau_k": 1, "usd": 25}, {"mau_k": 5, "usd": 25}, {"mau_k": 7.8, "usd": 25},
        {"mau_k": 10, "usd": 35.8}, {"mau_k": 25, "usd": 110.0}, {"mau_k": 50, "usd": 233.5},
        {"mau_k": 75, "usd": 357.0}, {"mau_k": 100, "usd": 480.5}, {"mau_k": 125, "usd": 604.0}
      ]},
      "mark": {"type": "line", "point": true, "tooltip": true},
      "encoding": {
        "x": {"field": "mau_k", "type": "quantitative", "title": "MAU (thousands)"},
        "y": {"field": "usd", "type": "quantitative", "title": "USD per month"}
      }
    },
    {
      "data": {"values": [{"usd": 500}]},
      "mark": {"type": "rule", "strokeDash": [6, 4], "color": "#c62828"},
      "encoding": {"y": {"field": "usd", "type": "quantitative"}}
    }
  ]
}
```

!!! note "Sensitivity"
    The 2 KB-per-item figure from 07a is generous. An `item_instance` row
    with its `perk_roll` and `item_tuning` rows is closer to 250 B. At 250 B
    the bill is $25, $25 and $358 a month, and meta at 100k MAU is 25.6 GiB.
    FATE-43 measures the real row sizes and updates this table. The world-log
    figure depends on FATE-47's compaction policy far more than on the item size.

### Self-hosting (option B)

One machine has to hold every database in memory, because the licence allows
one instance. Under the conservative model, that means about 1.7 GiB at 1k MAU,
18 GiB at 10k and 177 GiB at 100k, plus headroom. Hetzner's published prices
for a 64–128 GB dedicated server varied between about €124 and €452 a month
after its June 2026 price change, and the sources disagree, so recheck them at
order time. Add about $10 a month for backup object storage, and the ops time
for upgrades, backups and on-call. Self-hosting only becomes cheaper than
Maincloud at around 30k to 100k MAU. By then the machine needs 256 GB or more of
RAM, and we would still have no standby.

## Latency

Maincloud runs in **one region, US East (Virginia)**. A multi-region request,
[SpacetimeDB#5204](https://github.com/clockworklabs/SpacetimeDB/issues/5204)
(`spacetime publish --region eu-west-1`), has been open since 2026-06-03. The
vendor's pages name no region, so the Virginia location comes from a
third-party developer report; we confirm it with the vendor in the same email.

For round trips, we use Microsoft's published Azure inter-region latency (P50
over the 30 days to 2026-07-30), with Azure regions standing in for nearby
cities. These are data-centre-to-data-centre figures; a player adds their last
mile on top.

| From | To US East (Maincloud) | To Germany (EU self-host) |
| --- | --- | --- |
| US East | 8 ms (East US 2) | 94 ms |
| US Central | 28 ms | 108 ms (West Europe) |
| US West | 71 ms | 143 ms (West Europe) |
| UK | 78 ms | 11 ms (West Europe to UK South) |
| Netherlands | 83 ms | 11 ms |
| Ireland | 71 ms | 17 ms (West Europe to North Europe) |
| Germany | 94 ms | 0 to 11 ms |

None of this is on the gameplay path. Physics and combat run on the game
servers (07b), which are placed near players. The meta store sees inventory
calls, solo claims and edit batches every 10 s. At about 80–95 ms, an EU
player's equip or craft confirms in under 0.1 s, well inside a UI round trip.
Phase 3 world and activity servers in the EU call the meta store at match end
and for edit batches, never per tick.

## Decision

**A. Maincloud Pro**, for Phase 2, Phase 3 and early launch. It has three
databases (meta, world edit logs, matchmaking), with `fate-meta` as the only
way in.

- CI and development run a local `spacetime start` (non-production, which the
  BSL allows), pinned to v2.19.0.
- **The owner signs off before the bill passes $500 a month.** At the current
  estimate that happens at about 100k MAU. The lead reviews this ADR when the
  bill passes $300 a month or the meta database passes 16 GiB.
- **Sharding is planned for, not built.** There is no trading, so no
  transaction spans two accounts. The meta store can shard by `AccountId` and
  the world logs by `WorldId` once a database nears its 24 GiB cap. FATE-42's
  trait keeps every call scoped to one account or one world, so this stays
  possible.
- **Self-hosting (B) stays the fallback for cost**, once the vendor confirms
  what counts as one instance (the question is sent only then). **Postgres (C) is the fallback for the
  vendor**, if Maincloud's terms or pricing change badly.

## Open items

| Item | Owner | When | Notes |
| --- | --- | --- | --- |
| **Maincloud account and billing** | The owner | When we deploy for Phase 3 | No account exists, and nobody signs up or pays before then. Expected cost at launch: the Pro plan at **$25 a month** up to about 8k MAU, and about **$36 a month at 10k MAU**. |
| **EU latency** | The lead | When Phase 3 measures real players | Maincloud is US East only, at about 71–94 ms from the EU. Revisit if the Phase 3 meta-call p95 for EU players goes over 250 ms, if EU players are a majority, or if Maincloud ships an EU region (#5204). |
| **Data processing agreement** for EU player data | The lead, with the owner | Before a public launch | GDPR, since the data is held in the US. |
| **Vendor question** | The lead | Only if we move to self-hosting | Draft in [0010 vendor question](0010-vendor-question.md). |

## Exit path to Postgres

1. **The interface is already in place.** FATE-42's `MetaStore` trait and its
   conformance suite define the behaviour. A `fate-meta-postgres` adapter has
   to pass the same suite.
2. **The schema maps one to one.** Each 07a §2 table becomes a Postgres table
   with the same keys. `Identity` becomes an auth subject column, and the
   `audit_log` `request_id` stays unique, which carries idempotency over.
3. **Reducers become transactions.** A small Rust service (`server-meta`)
   runs each reducer as a `SERIALIZABLE` transaction. The pure rules
   (`fate_game::loot`, crafting costs and the economy checks) are shared
   crates, so they move without changes.
4. **Subscriptions become notifications.** `subscribe_inventory` becomes
   `LISTEN/NOTIFY` on per-account channels, behind the same `BoxStream`.
5. **Migrating the data.** Freeze writes, export each table with
   `spacetime sql` (or a full client subscription) to bincode, then load it
   with `COPY`. The dupe-scan invariants (07a §6) must hold on both sides
   before we switch over.
6. **Cost.** About two to three weeks of work, mostly the service in step 3.
   World edit-log snapshots already live in S3-compatible object storage
   (07a §7) and do not move.

## Consequences

- FATE-43 targets Maincloud, but is developed and tested only against a
  local SpacetimeDB standalone server (on dev machines, and in CI if it
  fits); there is no cloud use until Phase 3. It passes the FATE-42
  conformance suite.
- FATE-42 keeps every method scoped to one account or one world, takes
  `request_id` on every mutation, and has no cross-account transactions.
- FATE-47 needs an idle-world full compaction, so that world-log memory scales
  with active worlds and not with all worlds.
- FATE-48's dupe-scan reads the audit archive in object storage as well as
  the 30 hot days.
- We need a data processing agreement with Clockwork Labs for EU player data
  before a public launch. The lead raises this with the owner.

## Evidence

- `LICENSE.txt` at `v2.19.0` in `clockworklabs/SpacetimeDB`, plus the
  Apache 2.0 `LICENSE` files in `crates/bindings`, `crates/sats`,
  `crates/lib` and `sdks/rust`.
- [Maincloud pricing](https://spacetimedb.com/pricing) and the
  [Maincloud deploy guide](https://spacetimedb.com/docs/how-to/deploy/maincloud).
  The guide says: "Maincloud limits the resident memory of each database to
  1 GiB on the Free tier and 24 GiB on paid plans".
- [Azure network round-trip latency statistics](https://learn.microsoft.com/en-us/azure/networking/azure-network-latency)
  (P50, the 30 days to 2026-07-30).
- [SpacetimeDB#5204](https://github.com/clockworklabs/SpacetimeDB/issues/5204),
  the multi-region request.
