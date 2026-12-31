# Releases

One page per desktop release, `v<version>.md`, written before the tag is
pushed. **Release** (`.github/workflows/release.yml`) puts the page at the
top of the GitHub release's notes, above the list of merged pull requests.
[Releasing](../guides/release.md) has the steps.

| Release | What | Tagged |
| --- | --- | --- |
| [0.1.0](v0.1.0.md) | The multiplayer MVP, at the Phase 3 gate | not yet: after the gate's runs on final `main` |

Playtest builds are pre-releases on the
[releases page](https://github.com/raybello/fate/releases), named
`playtest-YYYYMMDD-<sha>` ([Playtest](../guides/playtest.md)).

A page has:

- **Highlights:** what a player notices, in a few bullets.
- **Downloads:** the three files, with what each needs (copy the table in
  [Releasing](../guides/release.md#the-packages)).
- **Known issues.**
- **Saves:** whether saves from the last release still load.
