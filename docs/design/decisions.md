# Decision log

!!! info "Source"
    Carried over from Plane page "03 · Decision log" as of 2026-12-26. The text is unchanged; only heading levels differ. Plane stays the system of record for decisions, and engineering decisions also get an [ADR](../adr/index.md).

Newest decisions are added at the top of each section. Each has a matching `type:decision` item where one exists, and engineering decisions also get an ADR in the MkDocs site.

## Settled: approved by the owner on 2026-12-27 (core mechanics)
- **The loaner comes after the spark** (FATE-46): when your vehicle is wrecked the alien escapes as a spark for up to 15 s. The scrap loaner comes only once the spark ends (it times out, you give up, or a possession it started ends), at the last checkpoint or the camp. This replaces the fixed 5 s in the 2026-12-26 wreck decision below. See [Wrecks](wrecks.md).

## Settled: approved by the owner on 2026-12-26 (core mechanics)
- **Wrecks during group activities** (FATE-100): if your own vehicle is wrecked in an activity, you respawn in a loaner scrap vehicle after 5 s. At match end your own vehicle is wrecked for good and comes back as breakdown parts. `persist_wrecks` defaults to true. Applies to FATE-62, 63 and 46.
- **Fuel or charge** (FATE-88): vehicles run on power-cell charge that refills at grid points. Running dry slows you down but never strands you.
- **Garage and vehicle swapping** (FATE-89): the garage is at the settlement. You take one vehicle per activity, chosen before you join.
- **Activity map terrain edits** (FATE-90): activity maps reset their terrain edits after each run. Only player worlds and settlements keep edits.
- **Supplied vehicle pack**: the Sketchfab "Source Engine Vehicles" pack by Leafia dev, CC-BY-4.0, is committed to the public repo with credit in `assets/CREDITS.md`.

## Settled: from the design plan
- **Stylized art.** Less art and smaller downloads; the renderer stays simple.
- **At most 30 players per physics server.** Group activities run 10 to 30 players, bigger races run as heats, and hosting is sized per 30-player instance.
- **A destroyed vehicle is wrecked for good.** The alien escapes as a spark, and the wreck can only be broken down into parts.
- **What a breakdown returns.** Parts come back damaged but keep their perk rolls, and are repaired with materials. The frame is scrapped for steel.
- **No trading at launch.** Items stay with whoever earned them. Trading may come later, once economy checks are proven.

## Lead decisions made 2026-12-26
- **Phase definitions.** The plan's phase diagram did not come through, so the lead defined the phases from the text: Phase 0 foundations and physics benchmark, Phase 1 single-player vertical slice, Phase 2 persistence, loot and crafting, and Phase 3 multiplayer MVP (go/no-go). Phases 4 to 6 (scale, content, alpha) are listed for visibility.
- **Technical conventions** (page 05): Y-up SI units, a 60 Hz fixed step with 4 substeps, RON data files, the replay format, and branch and PR naming.
- **Shared world size** (FATE-91): up to 8 players in a friend's world (provisional default).
- **Cutscenes** (FATE-92): in-engine, driven by a camera and timeline file. Voice acting comes later.
- **Touch and mobile** (FATE-93): keyboard, mouse and gamepad only at first.
- **Cosmetic store payments** (FATE-94): planned for the alpha (Phase 6).

## Pending
- **Physics engine** (FATE-15): Rapier or Jolt, decided by the Phase 0 benchmark. Rapier is the default unless Jolt wins clearly.
- **Large-world precision** (FATE-19): floating origin or f64 physics, decided in Phase 0.
- **SpacetimeDB licence and hosting** (FATE-41): decided at the start of Phase 2.

## Open decisions needing the owner
None right now. Any future change to a core mechanic goes here with the `needs-owner` label until the owner approves it.

