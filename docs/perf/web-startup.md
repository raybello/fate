# Start-up on the web

FATE-65: the goal is no frame over 16.7 ms from the title menu into play, on the shipping single-thread WebGPU
build. How the start is cut up is in
[Clients](../architecture/clients.md#no-long-frame-from-the-menu-into-play).

Each start opens the title menu, lets the scene load behind it, presses Enter 1 s after the scene is
in, skips the intro and drives, for about 16 s. Headless Chrome on the Apple M1 Mac mini, saves on, a
`FEATURES=perf` build, the two builds alternating. "Before" is the menu-first build without this
change. Medians of six starts:

| | Title, before | Title, after | Quarry Rush, before | Quarry Rush, after |
| --- | --- | --- | --- | --- |
| **Longest frame** | 300.0 ms | **16.7 ms** | 741.7 ms | **16.7 ms** |
| Frames that came late | 8.5 | **0** | 6.5 | **0** |
| Highest main-thread cost | 67.2 ms | 11.6 ms | 57.7 ms | 21.9 ms |
| Title menu shows | 0.25 s | 0.35 s | 0.19 s | 0.19 s |
| Scene in | 0.58 s | 1.03 s | 1.00 s | 1.55 s |

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "title": "Longest frame of each start (ms, log scale; dashed: 16.7 ms)", "data": {"values": [{"scene": "Title, then Mission 1", "build": "Before", "start": 1, "ms": 283.3}, {"scene": "Title, then Mission 1", "build": "Before", "start": 2, "ms": 300}, {"scene": "Title, then Mission 1", "build": "Before", "start": 3, "ms": 300}, {"scene": "Title, then Mission 1", "build": "Before", "start": 4, "ms": 283.3}, {"scene": "Title, then Mission 1", "build": "Before", "start": 5, "ms": 300}, {"scene": "Title, then Mission 1", "build": "Before", "start": 6, "ms": 300}, {"scene": "Title, then Mission 1", "build": "After", "start": 1, "ms": 16.7}, {"scene": "Title, then Mission 1", "build": "After", "start": 2, "ms": 50}, {"scene": "Title, then Mission 1", "build": "After", "start": 3, "ms": 50}, {"scene": "Title, then Mission 1", "build": "After", "start": 4, "ms": 16.7}, {"scene": "Title, then Mission 1", "build": "After", "start": 5, "ms": 16.7}, {"scene": "Title, then Mission 1", "build": "After", "start": 6, "ms": 16.7}, {"scene": "Quarry Rush", "build": "Before", "start": 1, "ms": 716.6}, {"scene": "Quarry Rush", "build": "Before", "start": 2, "ms": 783.3}, {"scene": "Quarry Rush", "build": "Before", "start": 3, "ms": 800}, {"scene": "Quarry Rush", "build": "Before", "start": 4, "ms": 733.3}, {"scene": "Quarry Rush", "build": "Before", "start": 5, "ms": 733.3}, {"scene": "Quarry Rush", "build": "Before", "start": 6, "ms": 750}, {"scene": "Quarry Rush", "build": "After", "start": 1, "ms": 16.7}, {"scene": "Quarry Rush", "build": "After", "start": 2, "ms": 16.7}, {"scene": "Quarry Rush", "build": "After", "start": 3, "ms": 16.7}, {"scene": "Quarry Rush", "build": "After", "start": 4, "ms": 16.7}, {"scene": "Quarry Rush", "build": "After", "start": 5, "ms": 16.7}, {"scene": "Quarry Rush", "build": "After", "start": 6, "ms": 16.7}]}, "facet": {"row": {"field": "scene", "type": "nominal", "title": null}}, "spec": {"width": 560, "height": 70, "layer": [{"mark": {"type": "point", "filled": true, "size": 90, "opacity": 0.7, "tooltip": true}, "encoding": {"x": {"field": "ms", "type": "quantitative", "scale": {"type": "log", "domain": [10, 1000]}, "title": "ms"}, "y": {"field": "build", "type": "nominal", "sort": ["Before", "After"], "title": null}, "color": {"field": "build", "type": "nominal", "legend": null, "scale": {"domain": ["Before", "After"], "range": ["#a6bddb", "#2ca02c"]}}}}, {"mark": {"type": "rule", "strokeDash": [4, 3], "color": "#d62728"}, "encoding": {"x": {"datum": 16.7}}}]}}
```

- **The scene comes about 0.5 s later.** Work that fits in frames leaves part of each one unused. The
  menu is up and answers meanwhile.
- **Two of the twelve starts after the change had late frames,** four in all, the longest 50 ms.
  Both were title starts in the first three rounds, when the machine was busy (load about 20, file
  indexing). The page used at most 8.6 ms of each. The three rounds on a quieter machine (load about
  6) had none in either scene.
- **One Quarry Rush tick is over budget by itself.** About 2 s into play a tick costs 21 to 27 ms,
  15 to 19 ms of it the physics step. It costs as much before this change, is part of the
  simulation and not of the loading, and made no frame late.
- **Three more frames cost over 16.7 ms,** all in the busy rounds: a menu frame (18.9 ms) and the first
  tick (22.7 ms) of Quarry Rush, on time all the same, and the frame after a late one in Mission 1
  (19.1 ms).
- **Offline.** The networked client is not on this branch, so Quarry Rush ran against its bots in
  the page.

## Running it

```sh
FEATURES=perf scripts/web-build.sh
python3 scripts/devserve.py --port 8093 &
node scripts/perf-web.mjs /tmp/perf-start --startup --runs 3 --measures --url http://127.0.0.1:8093/
```
