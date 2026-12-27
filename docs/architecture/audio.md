# audio

!!! abstract "Status: FATE-39"
    `fate-audio` is a small mixer with every sound synthesised in code. The
    native client plays it through cpal on macOS and Windows; the web client
    plays it through Web Audio after the first user gesture. The UI half of
    the old page moved to [ui](ui.md) when FATE-38 filled in `fate-ui`.

**Role:** `fate-audio` is the sound engine (spec 06b §19). It depends only
on `core`. Game code never calls it: it writes `fate_core::audio::AudioEvent`s,
and the clients feed those and the vehicles' state to the mixer.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

??? warning "Differences from Plane (spec 06b §19 and FATE-39)"
    - **Every sound is synthesised; there are no audio files.** The engine
      loops, squeal, roll, impacts, part break, scavenge ratchet, pickup chime,
      possession whoosh, clicks, wind and stinger are oscillators and filtered
      noise in `crates/audio/src/synth.rs`, shaped by `data/audio.ron`. So
      there is nothing in `assets/audio/`, no CREDITS rows and nothing for
      credits-check to find. Tiny allowed synthesis in place of CC0 samples.
    - **The mixer is our own, not kira.** It has 32 voices with priority
      stealing, equal-power panning, distance attenuation and four buses.
      Synthesis needs per-sample control that a sample player does not give.
    - **Linux native builds are silent.** cpal needs the ALSA headers there,
      and the CI images do not have them. macOS and Windows play sound.
    - **The web uses a `ScriptProcessorNode`, not an `AudioWorklet`.** A
      worklet would need the mixer compiled into the worklet scope. The
      callback takes 0.85 ms per 1,024 frames with 32 busy voices (release,
      M1 Pro), so the main-thread node is enough for Phase 1.
    - **The UI bus follows the effects volume.** The settings menu has
      master, music and effects sliders, but no UI slider.
    - **Engine load is the throttle.** The drivetrain has no load figure of
      its own yet.
    - **Game audio is opt-in per scene** (`fate_game::sound::install`, which
      the clients call), so headless runs and golden replays are unchanged.

## Data flow

```mermaid
flowchart LR
  subgraph fixed["fixed step (fate-game)"]
    phys["Physics events<br/>contacts, broken joints"]
    scav["ScavengeEvents"]
    pos["PossessionEvents"]
    snd["sound::emit"]
    phys & scav & pos --> snd
  end
  snd -->|"Messages&lt;AudioEvent&gt;"| demo["Demo::feed_audio<br/>(each frame)"]
  veh["Vehicles<br/>rpm, throttle, tyre slip, surface, speed"] --> demo
  cam["camera"] -->|listener| demo
  demo -->|"Mixer::update + handle"| mixer["fate_audio::Mixer<br/>32 voices, 4 buses"]
  mixer -->|"Mixer::render"| cpal["cpal stream<br/>(macOS, Windows)"]
  mixer -->|"Mixer::render"| wa["Web Audio<br/>ScriptProcessorNode"]
  mixer -->|"--record"| rec["WAV + ffmpeg mp4"]
```

Events go to one-shot voices: impacts (tiered by impulse), part breaks,
pickups, the possession whoosh, UI clicks, stingers, and the scavenge loop
between its start and stop events. Continuous sounds are keyed voices
updated every frame: one engine, one squeal and one roll voice per vehicle,
plus the wind. A vehicle that leaves the scene loses its voices. The mission
worker plays cutscene stingers with `AudioEventKind::Stinger`.

## Engine

Four loops (idle, low, mid, high) are centred on rpm $c_1 < c_2 < c_3 < c_4$.
Between neighbouring centres the two loops crossfade with equal power, so
the sum of the squared gains stays at 1:

$$
t = \frac{\text{rpm} - c_i}{c_{i+1} - c_i}, \qquad
g_i = \cos\!\left(\tfrac{\pi}{2} t\right), \qquad
g_{i+1} = \sin\!\left(\tfrac{\pi}{2} t\right)
$$

Each loop stands for a recording made at its centre and played back at
$\text{rpm}/c_i$, so every loop sounds at the firing frequency
$f = \tfrac{\text{rpm}}{60} \cdot \tfrac{n_\text{cyl}}{2}$. Their timbres
differ: idle is mostly fundamental, high has more upper harmonics. Load $L$
lifts the gain and opens the low-pass:

$$
\text{gain} = g_0 + (g_1 - g_0) L, \qquad f_c = f_0 + (f_1 - f_0) L
$$

**Worked example.** At 3,000 rpm and full throttle, the engine sits between
the low (2,200) and mid (3,800) loops: $t = 800/1600 = 0.5$, so
$g_\text{low} = g_\text{mid} = \cos 45^\circ = 0.707$, and
$0.707^2 + 0.707^2 = 1$. The four-cylinder fires at
$3000/60 \times 2 = 100$ Hz. At $L = 1$ the gain factor is 1.0 and the
low-pass opens to 5,200 Hz; at idle load it would be 0.55 and 700 Hz.

--8<-- "reference/generated/audio-engine-chart.md"

## Tyres, roll and wind

Squeal fades in over the slip magnitude
$s = \sqrt{\kappa^2 + \tan^2\alpha}$ (the largest over the tyres in
contact), from 0.12 to 0.45 with a smoothstep. It is a vibrato tone plus
band-passed noise. Roll is low-passed noise whose gain follows speed (full
at 25 m/s). Its colour follows the surface under most tyres: asphalt hums,
dirt rumbles, gravel crunches, sand hisses. Wind is band-passed noise with
slow gusts, louder with the listener's vehicle speed.

## Mixing

Each voice has a bus (sfx, music or ui), a priority and an optional
position. The gain per buffer is

$$
g = g_\text{master}\, g_\text{bus}\, g_\text{voice} \cdot a(d), \qquad
a(d) = \begin{cases} 1 & d \le r \\ \dfrac{r}{r + k (d - r)} & r < d < d_\max \\ 0 & d \ge d_\max \end{cases}
$$

with $r = 4$ m, $k = 1$ and $d_\max = 120$ m. A sound 8 m away plays at
half volume. Equal-power panning splits it by the angle to the listener's
right: $(\cos\theta, \sin\theta)$ with $\theta = (p + 1)\pi/4$ for
$p \in [-1, 1]$. When all 32 voices are busy, a new sound steals the voice
with the lowest priority (the quietest among equals), unless every voice
outranks it, in which case it is dropped. A soft clip at the end keeps the
sum below full scale.

--8<-- "reference/generated/audio.md"

## Budgets

| Budget | Measured |
| --- | --- |
| ≤ 32 voices | 32 (`max_voices`), enforced by stealing |
| Callback ≤ 1 ms | 0.85 ms for 1,024 frames with 32 busy voices (release, M1 Pro; a release-build test asserts it) |
| Audio assets ≤ 15 MB | 0 MB: everything is synthesised |

## Captures

`fate-client-native --scene <id> --record <stem> --frames N` renders frames
at exactly 1/60 s and the audio offline in step, then muxes
`<stem>.mp4` with ffmpeg. These are from `test.possess` (engine, tyres,
wind, the possession whoosh) and `test.pickup.crash` (impacts and part
breaks):

<video controls width="100%" src="../../assets/video/fate-39-possess.mp4"></video>

<video controls width="100%" src="../../assets/video/fate-39-crash.mp4"></video>

On the web, the canvas carries `data-audio="waiting"` until the first key
or pointer press, then `running`.
