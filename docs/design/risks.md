# Open questions and risks

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01b · Architecture and design plan (part 2: backend, loot, story)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

Five decisions are settled: stylized art, at most 30 players per physics server, permanent wrecks that break down into parts, what those parts come back as, and no trading at launch. The questions after them are still open, each with a recommended answer. *(Update 2026-12-26: all open questions are now settled; see page "03 · Decision log".)*

## Decisions made

| Decision | What it means for the plan |
| --- | --- |
| Stylized art | Less art to make and smaller downloads; the renderer stays simple, with clean shapes and light texturing |
| At most 30 players per physics server | Group activities run 10 to 30 players; bigger races run as heats; hosting is sized per 30-player instance |
| A destroyed vehicle is wrecked for good | The alien escapes as a spark; the wreck can only be broken down into its parts, which keep their perk rolls and go onto other vehicles |
| What a breakdown returns | Parts come back damaged but keep their perk rolls, and are repaired with materials; the frame is scrapped for steel, so losing a vehicle still costs something |
| No trading at launch | Items stay with whoever earned them; trading can be added later, once the economy checks are proven |

## Design decisions still open (as written in the plan)

| Question | Why it matters | Recommendation |
| --- | --- | --- |
| Fuel or charge | Adds logistics gameplay but can feel like a chore | Use power-cell charge that refills at grid points; running dry slows you, never strands you |
| Garage size and swapping | Players will own many vehicles | Garage at the settlement; one vehicle per activity, chosen before you join |
| Do activity maps keep terrain edits? | Persistent edits make shared maps messy | Activity maps reset each run; only player worlds and settlements keep edits |
| Shared world size | Sets world server cost | Up to 8 players in a friend's world |
| Cutscenes | Five cinematic scenes take animation tools and time | In-engine cutscenes driven by a simple camera and timeline file; voice acting later |
| Touch and mobile | Doubles the input and performance work | Keyboard, mouse and gamepad only at first |
| Cosmetic store payments | Browser payments need a processor, refunds and tax handling | Plan it for the alpha phase; don't build a store before there is a game |

## Technical risks

| Risk | Effect | How to reduce it |
| --- | --- | --- |
| Jointed vehicles explode or jitter at speed | The core promise feels broken | Phase 0 benchmark; substeps, mass-ratio rules, multibody suspension, joint break limits as a safety valve |
| Prediction for a many-body vehicle | Rubber-banding in multiplayer | Predict and rewind only your own vehicle; keep the remote view interpolated |
| Collider rebuilds after digging | Frame spikes | Rebuild on workers, budget rebuilds per frame, colliders only near vehicles |
| WebAssembly 4 GB memory limit and download size | Crashes on big worlds, slow first load | Stream chunks and assets, cap resident chunks, compress assets, show the menu before the full download |
| No WebGPU in Linux browsers | Weaker visuals there | WebGL2 fallback, plus a native Linux build |
| SpacetimeDB licence or limits | Hosting plans could change | Confirm licence terms early; keep the meta-game behind a small interface so Postgres can replace it |
| Cheating in local PVE | Fake loot floods the economy | Server-only rolls for anything valuable, daily caps, plausibility checks |
| Hosting costs per player | Many physics servers cost money while revenue is cosmetic only | Measure CPU per instance in Phase 4; pack many instances per machine; free players use solo modes most |
| Scope for one developer | The project stalls before it is fun | Ship the vertical slice first; cut every feature that the slice doesn't need |

## Sources
Pages read on December 26, 2026. Stat numbers, perk names, durations and performance targets in this plan are proposals, not measurements.

- [Announcing Box3D](https://box2d.org/posts/2026/06/announcing-box3d/) and the [Box3D repository](https://github.com/erincatto/box3d)
- [Jolt Physics README](https://cdn.jsdelivr.net/gh/jrouwe/joltphysics@master/README.md) and [JoltPhysics.js README](https://unpkg.com/jolt-physics@1.1.0/README.md)
- [Rapier determinism guide](https://rapier.rs/docs/user_guides/javascript/determinism)
- [SpacetimeDB documentation index](https://spacetimedb.com/llms.txt), [limits](https://spacetimedb.com/docs/resources/limits) and [performance practices](https://spacetimedb.com/docs/tables/performance)
- [SpacetimeDB and BitCraft](https://bitcraftonline.com/news/spacetimedb-and-bitcraft)
- [WebTransport is now Baseline](https://webrtc.ventures/2026/04/webtransport-is-now-baseline-what-it-means-for-real-time-media/)
- [WebGPU is now supported in major browsers](https://web.dev/blog/webgpu-supported-major-browsers)
- [LiveKit README](https://raw.githubusercontent.com/livekit/livekit/master/README.md)
- [Destructible voxel planets using surface nets](https://jorisar.github.io/portfolio/posts/voxelplanets)
