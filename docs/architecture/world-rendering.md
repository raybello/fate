# World rendering

## Day and night

The world sandbox starts a local lighting clock. Missions keep their authored
lighting in solo play unless a capture or play session opts into the cycle.
Use `--time cycle` on desktop or `?time=cycle` on web. A decimal hour such
as `--time 4.5` or `?time=4.5` freezes the cycle for a capture. Desktop
`--time-speed` can also accelerate a recording. In local play, pause to
scrub the hour or change the playback rate. Zero speed holds the current hour.

Online, the activity server's existing time-sync message supplies the tick.
A late joiner samples the same timeline as other clients using its estimated
server tick. Launch options and the local controls have no effect in a match.
The clock starts at the same epoch for each activity.

```mermaid
flowchart LR
    Solo["Local hour and playback speed"] --> Sample["Sample the lighting cycle"]
    Online["Activity server tick · time sync"] --> Sample
    Sample --> Scene["Sun and moon · sky and fog · night headlight"]
    Sample --> Post["Exposure and colour grade · ACES"]
```

The clock advances by $24 s \Delta t / D$ hours, where $s$ is the
playback multiplier, $D$ is the real-time length of a full day, and
$\Delta t$ is elapsed seconds. For example, 60 seconds at 5× advances a
1,200-second day by six hours. The hour wraps at midnight. Keyframe values
blend with smoothstep, including the segment across midnight. The sun rises in
the east and follows a tilted path through the southern sky. The moon is half
a day out of phase. Only the sun casts cascaded shadows.

| Local hour | Sky and fog key | Colour grade (linear RGB) |
| --- | --- | --- |
| 00:00 | Midnight | 0.90, 0.97, 1.08 |
| 06:30 | Dawn | 1.04, 1.00, 0.95 |
| 12:00 | Noon | 1.00, 1.00, 1.00 |
| 17:30 | Dusk | 1.06, 0.99, 0.94 |

[Cycle parameters](https://github.com/raybello/fate/blob/main/data/day_night.ron)
control the clock, keyframe hours, grades, orbits and headlight beam.
[Lighting presets](render.md#sky-and-fog) supply radiance, gradient, fog and
exposure. The forward lighting pass projects a single unshadowed beam from the
focused vehicle. Tunnel portal sodium lamps ramp from 0.20× daytime emission to 2.30× at
night. Existing emissive materials and [objective cues](../design/objective-cues.md) continue to emit into the HDR scene.

!!! note "Differences from Plane"
    The online clock reuses the existing time-sync tick as its authoritative
    input. The activity protocol carries no separate lighting field.
