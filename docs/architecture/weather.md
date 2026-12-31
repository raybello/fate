# Weather

FATE-160 gives the open world weather: dust storms over the rocky hills and mesas, light rain over the plains with wet roads and puddles, and clear spells between. The weather follows a schedule drawn from the world seed. It is the client's alone and only changes how the world looks. No sim system reads it, so no golden replay moves.

| | Clear | Weather |
| --- | --- | --- |
| Mesa road, day | ![Mesa road, clear day](../assets/img/fate-160/weather-mesa-clear-day.jpg) | ![Mesa road in a dust storm, day](../assets/img/fate-160/weather-mesa-dust-day.jpg) |
| Mesa road, night | ![Mesa road, clear night](../assets/img/fate-160/weather-mesa-clear-night.jpg) | ![Mesa road in a dust storm, night](../assets/img/fate-160/weather-mesa-dust-night.jpg) |
| Plains road, day | ![Plains road, clear day](../assets/img/fate-160/weather-plains-clear-day.jpg) | ![Plains road in rain, wet asphalt and puddles, day](../assets/img/fate-160/weather-plains-rain-day.jpg) |
| Plains road, night | ![Plains road, clear night](../assets/img/fate-160/weather-plains-clear-night.jpg) | ![Plains road in rain at night, the headlight on the wet road](../assets/img/fate-160/weather-plains-rain-night.jpg) |

*`fate-client-native --weather-capture docs/assets/img/fate-160` (`world.sandbox`, seed 1, Medium, 1280 × 720, 11:30 and 22:30).*

=== "Dust storm"

    ![Dust storm on the mesa road](../assets/img/fate-160/weather-dust.gif)

=== "Rain"

    ![Rain on the plains road](../assets/img/fate-160/weather-rain.gif)


## Where it lives

| Part | Where | What |
| --- | --- | --- |
| Data | `data/weather.ron` | the schedule, the storm and the rain (generated as code on wasm32, like `data/ambient.ron`) |
| Schedule | `fate_world::weather` | `sky_at(params, seed, t, biome)`: a pure function of the seed, the clock and the biome |
| Look | `fate_render::WeatherLook` | what the client hands the renderer each frame; `Lighting::weathered` folds it into the fog, sky, sun and grade |
| Shaders | `apply_weather` in `common.wgsl` | wet surfaces and puddles, called by `terrain.wgsl` and `lit.wgsl` |
| Client | `weather_view.rs` (`fate-client-web`, shared with native) | reads the schedule under the camera, eases towards it, sets the look, emits the particles |
| Capture | `fate-client-native --weather-capture <dir>` | the stills, GIFs and the cost table on this page |

Weather runs in scenes with an open world (`world.sandbox`, `test.roads.drive` and the other scenes that build the world's foliage). Brawl, Quarry Rush and the missions have no weather, so their look is unchanged.

## The schedule

Time is cut into slots of `slot_s` = 150 s. For slot $k$ the schedule hashes the world seed and $k$ to three numbers in $[0, 1)$: the draw $u$, the strength and the wind direction. The biome under the camera turns $u$ into a kind through its weights $[w_\text{clear}, w_\text{dust}, w_\text{rain}]$:

$$
\text{kind} = \begin{cases} \text{clear} & u\,W < w_\text{clear} \\ \text{dust} & u\,W < w_\text{clear} + w_\text{dust} \\ \text{rain} & \text{otherwise} \end{cases}, \qquad W = w_\text{clear} + w_\text{dust} + w_\text{rain}
$$

Because every biome reads the same $u$, one slot can be a dust storm over the mesas and rain over the plains. Crossing the border then turns one into the other. The strength is $s_\text{min} + (1 - s_\text{min})\,h$ with $s_\text{min}$ = `min_strength` = 0.6, and it ramps in and out with a smoothstep over `ramp_s` = 25 s at each end of the slot, so the slots are separated by a short clear spell. The client eases towards the scheduled state with a time constant of `follow_s` = 5 s.

| Biome | Clear | Dust | Rain |
| --- | --- | --- | --- |
| Plains | 0.6 | 0 | 0.4 |
| Rocky hills | 0.5 | 0.32 | 0.18 |
| Mesa | 0.42 | 0.5 | 0.08 |

**Worked example.** On the mesas, a slot whose draw is $u = 0.7$ gives $uW = 0.7$. This is past $w_\text{clear} = 0.42$ but under $0.42 + 0.5 = 0.92$, so it is a dust storm. The same slot over the plains is past $0.6$, so it rains there. Over the rocky hills, $0.7 < 0.82$ makes it a dust storm too.

**Online**, the schedule runs on the server's clock (the match tick times 1/60 s), so every player in a match sees the same weather. **Offline**, it runs on the scene's own clock from 0.

The `weather` option holds one kind at full strength: `--weather dust|rain|clear|off` on the native client, `?weather=` on the web. `off` turns the weather off.

## Dust storms

The storm takes over the sky and thickens the fog. With storm strength $d$:

- distance fog per metre: $\sigma = \sigma_\text{hour} + 0.028\,d$. At noon, full strength takes $\sigma$ from 0.0011 to 0.0291, so visibility (where 95 % of the light is lost, $3/\sigma$) drops from about 2.7 km to about 100 m;
- the horizon and fog colour move to the storm colour (0.58, 0.42, 0.26), scaled to the horizon's brightness at that hour, so a night storm stays dark. The zenith moves 85 % of the way;
- the sun dims by $0.72\,d$, and the height fog thins by $d$ (the storm fills the air instead);
- the grade takes the tint (1.05, 0.97, 0.84), raised to the storm's strength by a lerp. This is the tint handed to the colour-grade presets: `Lighting::grade` is multiplied by `WeatherLook::grade`.

Particles, scaled by the preset's `ambient_density`:

| Particle | Rate at full strength | Size | Life | Motion |
| --- | --- | --- | --- | --- |
| Puffs (soft, alpha) | 70 per s | 1.2 to 3.2 m | 1.6 to 2.6 s | 13 m/s with the wind, from upwind of the camera |
| Grit (streak, alpha) | 260 per s | 0.03 to 0.06 m wide | 0.6 to 1.0 s | 18 m/s, falling slightly |

## Rain and wet roads

Light rain greys the sky towards the cloud colour by 55 % at full strength, dims the sun by 55 %, adds 0.0035 per metre of fog, and tints the grade slightly cold (0.95, 0.98, 1.03). Drops are streaks 0.02 to 0.03 m wide falling at 9.5 m/s within 16 m of the camera, 900 per second at full strength.

**Wetness** $w$ rises while it rains with strength $r$, by $r\,\Delta t / 45$ s and never above $r$. It falls by $\Delta t / 120$ s once the rain stops. The shader then works on every surface that faces the sky:

$$
c' = c\,(1 - k_\text{soak}\,w_\text{up}), \qquad \rho' = \operatorname{mix}(\rho,\ 0.35\,\rho,\ w_\text{up}), \qquad w_\text{up} = w \cdot \operatorname{smoothstep}(-0.2, 0.6, n_y)
$$

where $c$ is the albedo, $\rho$ the roughness, and $k_\text{soak}$ the material's darkening (asphalt 0.45, dirt 0.4, rock 0.3, grass 0.25; lit meshes 0.25).

**Puddles** form once the wetness passes `puddle_from` = 0.45. Their share of flat ground ($n_y > 0.93$) grows by a smoothstep to `puddles` = 0.55 at full wetness, times the material's pooling (asphalt and concrete 1, mud 0.8, dirt 0.5, rock 0.35, sand 0.05, grass 0 (it drains); meshes 0, so no puddles on roofs). A puddle is where a slow noise field (period about 4.5 m) passes $0.76 - 0.5\,\text{share}$. There the albedo drops to 45 % and the roughness to 0.05, so the puddle mirrors the sky through the ambient reflection. While it rains, drops flick 3 % of small (7 cm) cells of the puddle slightly rough, re-drawn ten times a second.

## Budget

The weather never holds more than `max_pool_share` = 30 % of a particle pool. Live particles are about rate × mean life: at full strength 70 × 2.1 + 260 × 0.8 = 355 for a storm, 900 for rain. Both are then scaled by `ambient_density`. Medium's alpha pool holds 4,096, so the cap is 1,229, and full rain at Medium's density 0.7 (630 live) stays under it. Low's pool holds 1,024, so the cap is 307, and Low's rain (900 × 0.35 = 315) is held just under it. The rest of the pool stays free for the game's own effects (sparks, smoke, wheel dust).

The shaders return early when the ground is dry (`g.weather.x` is uniform), and the noise for the puddles runs only on flat ground while wetness is above `puddle_from`.

## Cost

Frame times on an Apple M1 Pro (Medium, 1280 × 720) with other workers building on the same Mac, so read the differences, not the absolute numbers.

**Desktop (Metal)**: `fate-client-native --weather-capture <dir> --frames 60`. It holds each view's weather at full strength and turns it off and on every other frame on one build, so drift and load fall on both alike. Medians of 60 frames each way ([`weather-cost.json`](../assets/img/fate-160/weather-cost.json)). The CPU column includes reading the frame back for the capture.

| View | Weather | Hour | GPU off | GPU on | CPU off | CPU on |
| --- | --- | --- | --- | --- | --- | --- |
| Mesa road | dust storm | 11:30 | 5.54 ms | 5.43 ms | 12.36 ms | 12.47 ms |
| Mesa road | dust storm | 22:30 | 5.49 ms | 4.95 ms | 11.64 ms | 11.30 ms |
| Plains road | rain, soaked | 11:30 | 5.95 ms | 5.98 ms | 13.11 ms | 13.40 ms |
| Plains road | rain, soaked | 22:30 | 5.34 ms | 5.00 ms | 11.52 ms | 11.52 ms |

The differences are within the run's noise. The storm's fog fills more of the view than the clear sky's, and the particles stay within the 30 % pool share.

**Web (WebGPU, headless Chromium)**: `scripts/perf-web.mjs --scenes sandbox --seconds 20 --query "weather=<w>&time=<h>"`, three rounds of off, dust and rain interleaved, the median of the rounds. Frame cost is main-thread time; *missed* counts frames whose interval passed 17.5 ms (of about 1,080 each).

| Scene | Hour | Weather | Median cost | p99 cost | p99 interval | Missed |
| --- | --- | --- | --- | --- | --- | --- |
| `world.sandbox` | 11:30 | off | 10.9 ms | 14.3 ms | 16.7 ms | 0 |
| `world.sandbox` | 11:30 | dust | 11.0 ms | 15.2 ms | 16.7 ms | 0 |
| `world.sandbox` | 11:30 | rain | 10.9 ms | 15.1 ms | 16.7 ms | 0 |
| `world.sandbox` | 22:30 | off | 9.7 ms | 15.0 ms | 16.7 ms | 1 |
| `world.sandbox` | 22:30 | dust | 9.7 ms | 14.2 ms | 16.7 ms | 0 |
| `world.sandbox` | 22:30 | rain | 9.6 ms | 14.5 ms | 16.7 ms | 0 |
| `activity.scrapyard_brawl` | — | (none) | 4.7 ms | 6.4 ms | 16.7 ms | 0 |

Brawl has no weather. Its only change is the shaders' early return when the ground is dry. On desktop (`--perf-capture` on `activity.scrapyard_brawl`, 1,800 frames) it runs at a median of 4.2 ms CPU and 4.0 ms GPU, with no frame over 16.7 ms.

| WebGPU, dust | WebGL2, rain |
| --- | --- |
| ![Dust storm on WebGPU](../assets/img/fate-160/weather-web-dust.jpg) | ![Rain on WebGL2](../assets/img/fate-160/weather-web-rain-webgl2.jpg) |

*`?scene=world.sandbox&time=11.5&weather=dust`, and `&weather=rain&backend=webgl2`, taken in the first seconds after load (the overlay's frame rate is still the loading one).*


## Tuning

Every number on this page is in `data/weather.ron`. After editing it, run `cargo test -p fate-world weather`: the test checks that the generated wasm32 copy matches the file.
