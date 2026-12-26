# Physics and vehicles

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01a · Architecture and design plan (part 1: tech)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

Start with [Rapier](https://rapier.rs/docs/user_guides/javascript/determinism) and keep [Jolt](https://cdn.jsdelivr.net/gh/jrouwe/joltphysics@master/README.md) ready as the fallback. A small physics wrapper in the sim crate hides the engine, and a Phase 0 benchmark of full jointed vehicles decides which one ships.

## Engine comparison

| Engine | Licence | Joints and vehicles | Determinism | Browser | Maturity |
| --- | --- | --- | --- | --- | --- |
| Rapier | Apache 2.0 | Impulse joints plus reduced-coordinate multibody joints (good for suspension chains); no built-in vehicle beyond a raycast controller | Cross-platform, including across browsers, with the same version and setup order | Native Rust to WebAssembly, no bindings | Mature, actively developed |
| Jolt | MIT | Hinge, slider, cone, 6DOF, gear, rack and pinion, pulley, motors; wheeled, tracked and motorcycle vehicles; soft bodies | Deterministic; optional cross-platform mode | [JoltPhysics.js](https://unpkg.com/jolt-physics@1.1.0/README.md) has multithreaded and SIMD builds; Rust needs C bindings | Shipped in Horizon Forbidden West and Death Stranding 2 |
| [Box3D](https://box2d.org/posts/2026/06/announcing-box3d/) | MIT | Revolute, prismatic, distance, motor, weld, wheel | Cross-platform listed as a feature | Builds with Emscripten ([repo](https://github.com/erincatto/box3d)) | Alpha (v0.1), announced June 2026; joint solver still being improved |
| PhysX | BSD-3 | Very complete, vehicle SDK | Limited | Community WebAssembly ports only | Mature but heavy for the web |
| Bullet (ammo.js) | zlib | Complete | Weak across platforms | Old asm.js-era ports | Little active development |

Box3D is worth watching but too young to bet a multi-year game on. PhysX and Bullet lose on browser support.

## How a vehicle is built
A vehicle is an assembly of parts, each its own rigid body, joined at named anchor points. A 4x4 pickup comes to roughly 25 bodies:

| Part | Bodies | Joint to the frame |
| --- | --- | --- |
| Frame (chassis) | 1 | Root body |
| Body panels and armour | 4 to 8 | Fixed joints that break above an impulse limit |
| Engine, transmission, battery, core chip | 4 | Fixed mounts that can break; they set mass and centre of gravity |
| Control arms or axles | 4 | Revolute joints with limits |
| Wheel hubs (knuckles) | 4 | Revolute (steering) on the front |
| Wheels with tires | 4 | Revolute (spin), driven by motor torque |
| Springs and dampers | 4 | Spring joints between arm and frame |
| Truck bed and weapon mount | 1 or 2 | Fixed joints |

Two things stay outside the rigid-body solver, because simulating them as bodies is slower and less realistic:

- Drivetrain: engine torque curve, clutch, gearbox and differentials run as a one-dimensional model each step, and the result is applied as motor torque on each wheel joint. Gears are not meshed bodies.
- Tire grip: a rigid cylinder rolling on a mesh gives poor, jittery grip. Each wheel computes grip forces from a tire model (slip angle and slip ratio, brush or simplified Pacejka curves) at its contact patch, then applies them to the wheel body.

Stability rules for jointed vehicles: run four or more substeps per 60 Hz step, keep mass ratios between joined bodies modest (raise the inertia of light parts such as hubs), and use multibody joints for the suspension chain where the engine supports them.

## Damage and part loss
Each part has health. Impacts and weapon hits reduce it, and a part at zero either stops working (an engine loses power) or breaks its joint and falls off as debris. Debris lives for a short time, then turns into a pickup of salvage. This makes the part system visible in play: you see the bumper you just lost.

When the frame or too many vital parts are destroyed, the whole vehicle is wrecked for good. The alien escapes as a spark and possesses a nearby machine. The wreck can never be driven again; at the garage it can only be broken down. Its parts come back damaged but keep their perk rolls, you repair them with materials, and they can go onto any other vehicle. The frame is scrapped for steel, so losing a vehicle still costs something.

## Cargo in the bed or trunk
- Cargo items are real rigid bodies while you are near them, held by optional straps (rope or distance joints to tie-down points).
- Settling: a resting crate in a moving bed never sleeps, which wastes CPU. When an item stops moving relative to the bed for about half a second, weld it to the bed with a temporary fixed joint. Release it when an impact passes a threshold or the bed tilts past the item's friction angle.
- Manifest: every vehicle also keeps a list of what it carries. Far away, cargo exists only as that list plus positions relative to the bed.
- Authority: the server decides when cargo falls out, so nobody can fake a full load.

## Simulation level of detail

| Tier | Who | Model | Where it runs |
| --- | --- | --- | --- |
| 0 | Your own vehicle | Every part body, full tire and drivetrain model | Client (predicted) and server |
| 1 | Vehicles within about 150 m | Every part body | Server; clients show interpolated snapshots with local part wobble |
| 2 | 150 m to 600 m | Chassis plus raycast wheels | Server |
| 3 | Farther away | No physics, interpolated positions only | Client display only |

Phase 0 target, to be measured: an activity server steps 30 full vehicles, 300 cargo items and terrain colliders at 60 Hz with 4 substeps in under 8 ms on one CPU core.
