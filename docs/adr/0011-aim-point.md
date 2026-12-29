# ADR 0011: Aim point encoding in `InputFrame`

- **Status:** Accepted (FATE-143)
- **Date:** 2026-12-28

## Context

Previously `InputFrame` carried only `(aim_yaw, aim_pitch)` (each `i16` in units of $2\pi/65536$ rad)
from the camera's forward vector. Because every weapon mount is offset from the chase camera,
turrets aimed *parallel* to the camera ray and rounds never converged on what the screen-centre
reticle covered.

The simulation must remain strictly deterministic and must never read the camera. Existing
`.fateinputs.ron` (v1), `.fatereplay` (v1/v2), and golden replays must continue to replay
byte-identically.

## Decision

Extend `InputFrame` with one quantised range field:

```rust
#[serde(default)]
pub aim_range: u16, // units of 0.05 m (AIM_RANGE_STEP_M)
```

1. **Vehicle-relative reference eye.** Both the client and the sim compute a fixed vehicle-local
   reference eye from `data/aim.ron` (`reference_eye_local: (0.0, 2.5, 0.0)`):
   $$\mathbf{e}_{\text{ref}} = \mathbf{p}_{\text{veh}} + \mathbf{q}_{\text{veh}} \cdot \mathbf{e}_{\text{local}}$$
2. **Client encoding.** The client casts its self-excluding aim ray from the chase camera to find
   the world aim point $\mathbf{a}$, then encodes $\Delta = \mathbf{a} - \mathbf{e}_{\text{ref}}$ as
   `(aim_yaw, aim_pitch, encode_aim_range(|\Delta|))` (max range $65535 \times 0.05 = 3{,}276.75\text{ m}$,
   precision $\pm 2.5\text{ cm}$).
3. **Sim decoding.** When `aim_range > 0`, the sim reconstructs
   $\mathbf{a}_{\text{sim}} = \mathbf{e}_{\text{ref}} + \hat{\mathbf{d}}(\text{yaw}, \text{pitch}) \cdot (0.05 \cdot \text{aim\_range})$
   and solves each mount's converged firing solution (`Hitscan`, `Ray`, or `Ballistic`) from that
   mount's own muzzle to $\mathbf{a}_{\text{sim}}$.
4. **Sync aim-assist cone.** When the alien's `ChipTotals` give a non-zero Sync cone
   (`ability_systems::sync_aim_cone_rad`, $0.02^\circ$ per Sync point), the sim deterministically
   snaps $\mathbf{a}_{\text{sim}}$ to the nearest point on a visible enemy hitbox within that cone.
   With zero Sync chips the cone is $0^\circ$ and nothing changes.
5. **Backward compatibility.** `aim_range == 0` means **direction-only** (exact legacy behaviour).
   `InputLog` bumps to version 2 while accepting versions 1 and 2 (`#[serde(default)]`).
   `.fatereplay` bumps to version 3 when any frame carries `aim_range != 0`, while decoding v1/v2
   files via `InputFrameV1` (`aim_range: 0`) and keeping v1/v2 output byte-identical when
   `aim_range == 0`.
6. **Phase 3 server authority.** In Phase 3 multiplayer, the client sends only `InputFrame`
   `(aim_yaw, aim_pitch, aim_range)` — never a projectile direction or muzzle pose. The server
   re-derives the aim point, applies the authoritative Sync cone from the alien's chips, slews each
   turret at its mount turn speed, and spawns rounds strictly along the barrel's actual direction.

## Consequences

- `InputFrame` grows by 2 bytes on v3 replays/network packets (no world `Vec3` needed).
- Replays are decoupled from chase-camera smoothing, occlusion pulls, or aspect ratio.
- All existing replays and golden hashes remain byte-identical.
