# 0010 vendor question: one production instance

!!! warning "Draft, not sent"
    This is the draft of the question to Clockwork Labs for
    [ADR 0010](0010-spacetimedb-hosting.md). Only the lead sends it, through
    the owner's channel. **Status: not sent.** When the lead sends it, record
    the date here. If there is no reply 10 days after that, ADR 0010's stated
    assumption applies.

**To:** Clockwork Labs (licensing contact, from <https://spacetimedb.com>)

**Subject:** BSL Additional Use Grant: what counts as one production instance?

Hello,

We are building a multiplayer game in Rust and plan to use SpacetimeDB
v2.19.0 for player accounts, inventory and world edit logs. We expect to
start on Maincloud. Before we commit, we want to be sure we understand the
self-hosting terms in the Business Source License 1.1, in case we move later.

The Additional Use Grant allows production use with "no more than one
SpacetimeDB instance in production". Could you confirm how you read
"instance" in these cases?

1. **One server process, several databases.** A single `spacetime start`
   server on one machine hosts three databases for the same game: one for
   accounts and inventory, one for world edit logs and one for matchmaking.
   Is that one production instance?
2. **A standby.** The same server, plus a second machine that keeps a
   replica or hot standby for failover and serves no traffic while the
   primary is healthy. Is that still one instance?
3. **Two regions.** One server in the EU and one in the US, each with its own
   databases (players are assigned to one region). We assume that is two
   instances and needs a commercial licence. Is that right, and what would
   such a licence cost?
4. **Non-production.** We take it that local development, CI test servers
   and closed playtest servers are not production. Is that right?
5. **Maincloud region.** Which region does Maincloud run in today, and is
   there a timeline for EU hosting (issue #5204)?

Our game servers do not let players create tables or define schemas, so we
do not think we are a "Database Service" under the grant.

Thank you,
The Fate team
