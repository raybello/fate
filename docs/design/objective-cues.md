# Objective cues

The owner's Phase 2 playtest (FATE-158): *"When the player is supposed to
park somewhere there should be a visual hint on the floor at the location
where they should go. Like a pulsing circle around the area."*, *"When
asked to dig in Mission 2, there should be a clearly outlined path the user
should dig along"* and *"In general there should be more visual cues on
what the player should do."*

Objective cues answer that with one shared, data-driven system: the client
reads the objective in hand and shows where to go and what to do there, in
the world and on the HUD. The sim stays authoritative; the cues only read
it.

```mermaid
flowchart LR
  subgraph sim["fate-game (read only)"]
    M[MissionRun: objective in hand] --> T["objective_cues::targets"]
    S[Camp stations: workbench, garage pad] --> T
    A["Scrapyard Brawl: the hold zone"] -->|"brawl::cue_targets"| T
  end
  T --> V["Vec&lt;CueTarget&gt;: kind, place, radius, inside, label, path"]
  D[data/objective_cues.ron] --> C{cues per kind}
  V --> C
  C -->|Ring, Path| W["cue_view: emissive boxes on the terrain"]
  C -->|Marker, Arrow| H["HUD: marker with distance, edge arrow"]
  C -->|Hint| L["HUD hint line (when the objective has none)"]
```

## Cue kinds

| Cue | What the player sees | Drawn by |
| --- | --- | --- |
| `Ring` | A ring on the ground round a place, breathing in the objective colour with a thinner ring sweeping outwards from it. Inside it, the ring turns to the confirm colour and stops pulsing; when its objective completes on arrival it stays lit in the confirm colour for a moment. | `cue_view.rs` (world) |
| `Path` | A route's outline on the ground: two edge lines and dashes flowing from start to finish, a lit beacon where to start (the first stretch not done), and each stretch done (dug to depth) in the confirm colour at the trench floor. | `cue_view.rs` (world) |
| `Marker` | A diamond over the target with its name and distance, hidden when the player is close (the ring says enough). Targets that come in groups (`crowd` in the data: `Enemy`) fade with distance, and where their texts would overlap the nearest keeps its place, the next two stack above it and the rest show the diamond only. | `fate_ui::hud` |
| `Arrow` | While the target is off-screen, an arrow at the screen's edge pointing to it, with the distance. | `fate_ui::hud` |
| `Hint` | A HUD hint line for the kind, shown only when the objective has no hint of its own. | the cinema hint line |

Each target has a kind, and the data says which cues each kind shows:

--8<-- "reference/generated/objective-cues.md"

The ring and the path are thin emissive boxes laid segment by segment, each
end set on the ground under it by a ray down, so they follow slopes and the
dug ground; the ring re-samples the terrain once a second. They glow at
2.4 × the colour's linear value, so they read in daylight and, through the
bloom, at night. Their parameters:

--8<-- "reference/generated/objective-cues-look.md"

| Ring | Path |
| --- | --- |
| ![The loading bay's ring in Mission 1, confirming as the pickup parks](../assets/img/fate-158/m1-park.gif) | ![The channel's path in Mission 2, stretches turning as they are dug](../assets/img/fate-158/m2-dig-path.gif) |

| Marker and edge arrow |
| --- |
| ![The site marker, and the arrow at the edge while it is off-screen](../assets/img/fate-158/m1-site.gif) |

## Audit: every objective, its cue before and after

Every objective in Mission 1 (`data/missions/m1_first_host.ron`), Mission 2
(`data/missions/m2_running_water.ron`) and the camp (`test.camp`, after
Mission 1). Before this change every objective had the HUD objective line,
its hint, and (where a beat set one) the compass waypoint and radar blip;
those stay.

| Mission | Objective | Before | After | Media |
| --- | --- | --- | --- | --- |
| 1 | Drive 50 m | line, hint, waypoint to the gas station | + marker on the gas station and edge arrow (`Waypoint`) | ![](../assets/img/fate-158/m1-drive.gif) |
| 1 | Scavenge 2 wrecks | line, hint, waypoint to the nearest useful wreck, "Drive N m closer" | + ring round the wreck at scavenge reach (inside = in range), marker, arrow, "Stop inside the ring and hold E" (`Collect`) | ![](../assets/img/fate-158/m1-scavenge.gif) |
| 1 | Craft all-terrain tyres | line, hint (hold E) | unchanged when the materials are there; short of them, the salvage ring as above | ![](../assets/img/fate-158/m1-craft.gif) |
| 1 | Fit the all-terrain tyres | line, hint (hold E) | unchanged: nothing to go to | — |
| 1 | Cross the river at the ford | line, waypoint | + ring round the ford (14 m), marker, arrow (`GoTo`) | ![](../assets/img/fate-158/m1-ford.gif) |
| 1 | Reach the settlement site | line, waypoint | + ring round the site (26 m), marker, arrow (`GoTo`) | ![](../assets/img/fate-158/m1-site.gif) |
| 1 | Park in the loading bay | line, hint "Stop beside the crane", waypoint | + pulsing ring on the bay (2 m) that flashes the confirm colour on arrival, marker, arrow (`Park`) | ![](../assets/img/fate-158/m1-park.gif) |
| 1 | Possess the crane | line, hint, waypoint to the bay | + marker on the crane, "Possess: Crane" (`Interact`) | ![](../assets/img/fate-158/m1-possess.gif) |
| 1 | Swing the crate into your bed | line, hint (crane keys) | + marker on the crate (`Interact`) | ![](../assets/img/fate-158/m1-load.gif) |
| 1 | Deliver the crate to the camp pad | line, hint, waypoint | + ring on the camp pad, confirm inside while the crate settles, marker, arrow, "Park inside the ring" when no hint (`Park`) | ![](../assets/img/fate-158/m1-deliver.gif) |
| Camp | (no objectives: free roam) | the prompt only once in reach | + rings round the workbench and the garage pad within 30 m, with markers (`Station`) | ![](../assets/img/fate-158/camp-stations.gif) |
| Match | Net duel (FATE-60): wreck the other vehicle | — | a marker over every other vehicle, an edge arrow while it is off-screen, and "Wreck the other vehicle before time runs out" (`Opponent`, `match_targets`) | the match in ![](../assets/net/match-loop.gif) |
| Match | Scrapyard Brawl online (FATE-62) | — | + a ring round the hold zone, confirm inside it, marker and arrow (`Defend`), and a marker with an edge arrow over every enemy vehicle that still runs, none over team mates (`Enemy`, `brawl::match_targets`) | ![](../assets/img/fate-62/brawl-markers.jpg) |
| 2 | Possess the old excavator | line, hint, waypoint | + marker on the excavator, "Possess: Excavator" (`Interact`) | ![](../assets/img/fate-158/m2-possess.gif) |
| 2 | Dig the channel towards the town | line with %, hint (excavator keys), waypoint to the next undug sample | + the channel's path outline from start to finish, a beacon where to dig next, dug stretches in the confirm colour, marker "Dig here", arrow (`Dig`) | ![](../assets/img/fate-158/m2-dig-path.gif) |
| 2 | Bring six pipe sections to the pump yard | line with counts, hint, waypoint (depot or yard) | + ring on the depot while the bed is empty (`GoTo`), then on the pump yard while carrying (`Park`), marker, arrow | ![](../assets/img/fate-158/m2-haul-depot.gif) ![](../assets/img/fate-158/m2-haul-yard.gif) |
| 2 | Switch both pumps on and hold them | line with time and drones, hint until both run | + ring round the hold area (`Defend`), and a marker on each station still off, "Switch on: Pump a" (`Interact`) | ![](../assets/img/fate-158/m2-hold.gif) |
| 2 | Give the salvage to the water works | line, hint | unchanged: the camp builds it, nothing to go to | — |

Before and after stills of each are in `docs/assets/img/fate-158/`
(`<name>-before.jpg`, `<name>-after.jpg`). Three of them:

| Objective | Before | After |
| --- | --- | --- |
| Park in the loading bay (on arrival) | ![](../assets/img/fate-158/m1-park-before.jpg) | ![](../assets/img/fate-158/m1-park-confirm.jpg) |
| Dig the channel (18 % dug) | ![](../assets/img/fate-158/m2-dig-path-before.jpg) | ![](../assets/img/fate-158/m2-dig-path-progress.jpg) |
| Hold the pumps | ![](../assets/img/fate-158/m2-hold-before.jpg) | ![](../assets/img/fate-158/m2-hold-after.jpg) |

## Extending it

A new activity adds cues without touching the core: it returns its own
`CueTarget`s (a kind, a place, a radius, whether the player is in it, a
label, and a route if it has one) and the client draws them with the same
data. Quarry Rush's haul-to zone is a `Park` ring; a Scrapyard Brawl arena
is a `Defend` ring; a race's checkpoints are a `Path`. A new kind is a new
`CueTargetKind` and a row in `data/objective_cues.ron`.

## Cost

The budget is 0.3 ms per frame on the web in Mission 2. The cues' work is
on the CPU (reading the targets, a ray down per ring segment once a
second, building up to about 200 box transforms) and one instanced draw
per material (at most ten).

| Where | Measured | Per frame |
| --- | --- | --- |
| **Web**, `test.m2.autoplay`, WebGPU (Chromium headless, Apple Metal), `perf` build, `scripts/perf-web.mjs --measures`: the `client objective_cues` span | 19,740 frames | **0.033 ms mean**, 2.49 ms on the single worst frame |
| Native, the dig (`--cue-capture`, `cue-cost.txt`): CPU in `CueView::draw` | 8,553 frames | 0.028 ms median, 0.035 ms p95, up to 201 instances |
| Native, one paused frame of the dig, drawn with and without the cues, 100 interleaved pairs (whole frame including the read-back) | 100 pairs | 0.40 ms median difference, p25 −0.25, p75 0.83: inside the noise of the headless read-back |

```mermaid
xychart-beta
    title "Objective cues per frame, Mission 2, ms (budget 0.3)"
    x-axis ["web mean", "native median", "native p95", "budget"]
    y-axis "ms" 0 --> 0.35
    bar [0.033, 0.028, 0.035, 0.3]
```

## Differences from Plane

!!! note "Differences from Plane"
    FATE-158 lists a world marker with distance and an edge arrow as cue
    kinds; both are drawn on the HUD (egui) rather than in the world, so
    they stay readable at any range. The confirm flash after a `ReachArea`
    is a client-side hold of the last ring (`confirm_hold_s`): those
    objectives complete the tick the player arrives.
