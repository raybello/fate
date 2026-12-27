//! `--dent-capture <dir>` (FATE-31 follow-up): renders the panel dents
//! headless and writes the docs media:
//!
//! - `<dir>/dents.gif`: the parked art pickup (`smoke.pickup_art`) with the
//!   camera circling it; at 2 s, dents are set by hand on the hood, the
//!   driver's door and the left fender (FATE-31's `DentMap`, at its deepest
//!   0.08 m, on the panels' own surface points), and the panels sink in;
//!   640 × 360 at 12 fps, rendered at 1280 × 720 and halved;
//! - `<dir>/dents-off.png` and `<dir>/dents-on.png`: the same moment and
//!   angle, without and with the dent pass;
//! - `<dir>/dents.json`: the GPU cost of the dented frame against the same
//!   frame without dents.
//!
//! Every frame advances a fixed step, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{Image, RenderConfig, Renderer};

use crate::demo::Demo;

const W: u32 = 1280;
const H: u32 = 720;
const FPS: u32 = 12;
const SCENE: &str = "smoke.pickup_art";

/// Halves an RGBA image with a 2 × 2 box filter.
fn halve(img: &Image) -> Vec<u8> {
    let (w, h) = (img.width / 2, img.height / 2);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let at = |dx: u32, dy: u32| {
                    u32::from(img.rgba[(((y * 2 + dy) * img.width + x * 2 + dx) * 4 + c) as usize])
                };
                out[((y * w + x) * 4 + c) as usize] =
                    ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Median GPU-drained time of `reps` renders of the current frame, ms.
fn frame_ms(r: &mut Renderer, d: &mut Demo, reps: u32) -> f64 {
    let mut runs = Vec::new();
    for _ in 0..3 {
        r.wait_idle();
        let t0 = std::time::Instant::now();
        for _ in 0..reps {
            let f = d.frame(r, 0.0, "");
            r.render_offscreen(f);
        }
        r.wait_idle();
        runs.push(t0.elapsed().as_secs_f64() * 1e3 / f64::from(reps));
    }
    runs.sort_by(f64::total_cmp);
    runs[0]
}

/// The part entity drawn by glb node `node` on the first vehicle, its
/// part-local render-shape vertices, and the render shapes.
#[allow(clippy::type_complexity)]
fn panel(
    d: &Demo,
    node: &str,
) -> Option<(
    bevy_ecs::entity::Entity,
    Vec<fate_core::Vec3>,
    Vec<(fate_sim::Shape, fate_sim::Isometry)>,
)> {
    let vs = d.app.world.get_resource::<fate_game::vehicle::Vehicles>()?;
    let v = vs.0.first()?;
    let i = v
        .assembly
        .parts
        .iter()
        .position(|p| p.visual.as_ref().is_some_and(|(_, n)| n == node))?;
    let mut verts = Vec::new();
    for (shape, iso) in &v.assembly.parts[i].render_shapes {
        if let fate_sim::Shape::TriMesh { verts: vs, .. } | fate_sim::Shape::ConvexHull(vs) = shape
        {
            verts.extend(vs.iter().map(|p| iso.rot * *p + iso.pos));
        }
    }
    Some((v.parts[i], verts, v.assembly.parts[i].render_shapes.clone()))
}

/// Dents on `node`: each at the panel's centre shifted by its offset,
/// moved out along the axis `out` to the face of the panel's bounds, then
/// onto the panel's skin as the damage code records them (FATE-122).
fn dent_panel(d: &mut Demo, node: &str, out: fate_core::Vec3, at: &[(fate_core::Vec3, f32)]) {
    let Some((e, verts, shapes)) = panel(d, node) else {
        return;
    };
    if verts.is_empty() {
        return;
    }
    let (lo, hi) = verts.iter().fold(
        (
            fate_core::Vec3::splat(f32::MAX),
            fate_core::Vec3::splat(f32::MIN),
        ),
        |(lo, hi), v| (lo.min(*v), hi.max(*v)),
    );
    let centre = (lo + hi) * 0.5;
    let mut map = fate_game::damage::DentMap::default();
    for (offset, depth) in at {
        let face = if out.max_element() > 0.0 { hi } else { lo };
        let along = out.abs();
        let p = (centre + *offset) * (fate_core::Vec3::ONE - along) + face * along;
        map.push(fate_game::damage::Dent {
            pos: fate_game::damage::project_to_surface(&shapes, p),
            depth: *depth,
        });
    }
    d.app.world.entity_mut(e).insert(map);
}

/// The turntable yaw that looks at the vehicle's front.
fn front_yaw(d: &mut Demo) -> f32 {
    let root = d
        .app
        .world
        .get_resource::<fate_game::vehicle::Vehicles>()
        .and_then(|v| v.0.first().map(|e| e.parts[0]));
    root.and_then(|e| d.app.world.get::<fate_core::Transform>(e))
        .map_or(0.0, |t| {
            let fwd = t.rot * fate_core::Vec3::NEG_Z;
            fwd.x.atan2(fwd.z)
        })
}

/// `--crash-capture <dir>` (FATE-122): runs `test.pickup.crash` to its end
/// at a fixed step, then writes `<dir>/crash-front.png` (the dented front
/// from the front left) and `<dir>/crash-debris.png` (wider, with the panels
/// that broke off), and prints each dent's distance from its panel's skin.
pub fn crash(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.pickup.crash", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    for _ in 0..1200 {
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        r.render_offscreen(f);
    }
    // Where the dents are, against the panels' skin.
    {
        let mut q = d
            .app
            .world
            .query::<(&fate_game::damage::DentMap, &fate_game::vehicle::PartSlot)>();
        let vs = d.app.world.resource::<fate_game::vehicle::Vehicles>();
        let v = &vs.0[0];
        for (m, slot) in q.iter(&d.app.world) {
            let part = &v.assembly.parts[slot.index];
            for dent in m.dents.iter().filter(|x| x.depth > 0.0) {
                let on = fate_game::damage::project_to_surface(&part.render_shapes, dent.pos);
                println!(
                    "{} dent {:.3} m deep, {:.3} m off the skin{}",
                    part.part_id,
                    dent.depth,
                    dent.pos.distance(on),
                    if part.attached { "" } else { " (debris)" }
                );
            }
        }
    }
    d.set_turntable(true);
    let front = front_yaw(&mut d);
    for (name, yaw, pitch, distance) in [
        // The front is against the wall: look at it from the sides, above.
        ("crash-front.png", front - 1.9, 0.55, 5.0),
        ("crash-debris.png", front + 1.9, 0.75, 8.0),
    ] {
        if let Some(t) = d.turntable.as_mut() {
            t.yaw = yaw;
            t.pitch = pitch;
            t.distance = distance;
            t.idle_s = 0.0;
        }
        let f = d.frame(&mut r, 0.0, "");
        crate::save_png(&out.join(name), &r.capture(f))?;
        println!("wrote {}", out.join(name).display());
    }
    Ok(())
}

/// Captures the dents into `out`.
pub fn run(out: &Path) -> Result<()> {
    use fate_core::Vec3;
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, SCENE, 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // Let the pickup settle on its springs.
    for _ in 0..90 {
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        r.render_offscreen(f);
    }
    d.set_turntable(true);
    let front = front_yaw(&mut d);
    if let Some(t) = d.turntable.as_mut() {
        t.yaw = front - 0.9;
        t.pitch = 0.4;
        t.distance = 4.8;
        t.idle_s = 0.0;
    }
    let dent = |d: &mut Demo| {
        // Vehicle space: +Y up, −Z forward, −X left. Full-depth dents
        // (FATE-31's deepest, 0.08 m) on the hood, the passenger door and
        // the right fender, the side the camera sees.
        let m = 0.08;
        dent_panel(
            d,
            "panel_hood",
            Vec3::Y,
            &[
                (Vec3::new(0.25, 0.0, 0.1), m),
                (Vec3::new(-0.35, 0.0, -0.25), m * 0.7),
            ],
        );
        dent_panel(
            d,
            "panel_door_r",
            Vec3::X,
            &[
                (Vec3::new(0.0, 0.05, 0.15), m),
                (Vec3::new(0.0, -0.2, -0.3), m * 0.6),
            ],
        );
        dent_panel(
            d,
            "panel_fender_fr",
            Vec3::X,
            &[(Vec3::new(0.0, 0.0, 0.0), m * 0.8)],
        );
    };

    let file = std::fs::File::create(out.join("dents.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    // 6 s at 12 fps, the camera circling; the dents arrive at 2 s.
    let dt = 1.0 / f64::from(FPS);
    for k in 0..FPS * 6 {
        if k == FPS * 2 {
            dent(&mut d);
        }
        d.turn(0.3 * dt as f32, 0.0);
        let f = d.frame(&mut r, dt, "");
        let img = r.capture(f);
        let mut px = halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = (100 / FPS) as u16;
        enc.write_frame(&frame)?;
    }
    drop(enc);

    // Three-quarter front left, without and with the dent pass.
    if let Some(t) = d.turntable.as_mut() {
        t.yaw = front - 0.75;
        t.pitch = 0.4;
        t.distance = 4.6;
        t.idle_s = 0.0;
    }
    d.dents = false;
    let f = d.frame(&mut r, 0.0, "");
    crate::save_png(&out.join("dents-off.png"), &r.capture(f))?;
    let off_ms = frame_ms(&mut r, &mut d, 40);
    d.dents = true;
    let f = d.frame(&mut r, 0.0, "");
    crate::save_png(&out.join("dents-on.png"), &r.capture(f))?;
    let on_ms = frame_ms(&mut r, &mut d, 40);
    let json = format!(
        "{{\n  \"scene\": \"{SCENE}\",\n  \"size\": [{W}, {H}],\n  \"dented_parts\": 3,\n  \"frame_ms_without\": {off_ms:.3},\n  \"frame_ms_with\": {on_ms:.3},\n  \"cost_ms\": {:.3}\n}}\n",
        on_ms - off_ms
    );
    std::fs::write(out.join("dents.json"), &json)?;
    print!("{json}");
    println!("wrote {}", out.join("dents.gif").display());
    Ok(())
}

/// `--camera-capture <dir>` (playtest finding 12): Mission 1's pickup
/// moved to the nearest spot and heading where the chase camera's boom runs
/// into the town (a building or the gas station's canopy). Writes `<dir>/camera-off.png`
/// (no collision: the view from inside the wall) and `<dir>/camera-on.png`
/// (the boom pulled in), at the same moment after two seconds of following.
pub fn camera(out: &Path) -> Result<()> {
    use fate_core::{Quat, Vec3};
    use fate_sim::PhysicsWorld as _;
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    // Play mode with no input, so the pickup stays where it is put.
    let mut d = Demo::with_mode(&mut r, "m1.first_host", 1, true).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // No intro cutscene: the chase camera follows from the start.
    let no_cutscene = |d: &mut Demo| {
        if let Some(mut run) = d
            .app
            .world
            .get_resource_mut::<fate_game::mission::MissionRun>()
        {
            run.cutscene = None;
        }
    };
    for _ in 0..30 {
        no_cutscene(&mut d);
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        r.render_offscreen(f);
    }
    let (root, bodies) = {
        let v = &d.app.world.resource::<fate_game::vehicle::Vehicles>().0[0];
        (
            v.assembly.root,
            v.assembly.parts.iter().map(|p| p.body).collect::<Vec<_>>(),
        )
    };
    let filter = fate_sim::QueryFilter {
        groups: fate_sim::CollisionGroups::new(fate_sim::groups::ALL, fate_sim::groups::TERRAIN),
        exclude_body: Some(root),
        exclude_sensors: true,
        exclude_fixed: false,
    };
    // A spot and heading near the start where the chase camera's boom
    // (9 m back, 3 m right, 3.5 m up) runs into the town: the first of a
    // spiral of samples whose boom is blocked before 60 % of its length.
    let (start, target, turn, blocked) = {
        let p = &d.app.world.resource::<fate_game::physics::Physics>().world;
        let start = p.body_state(root);
        let ground = |x: f32, z: f32| {
            p.raycast(
                Vec3::new(x, start.pos.y + 30.0, z),
                Vec3::NEG_Y,
                80.0,
                filter,
            )
            .map(|h| h.point.y)
        };
        let lift = start.pos.y - ground(start.pos.x, start.pos.z).unwrap_or(start.pos.y);
        // A turn of θ about +Y takes −Z to (−sin θ, 0, −cos θ).
        let heading = |f: Vec3| (-f.x).atan2(-f.z);
        let h0 = heading(start.rot * Vec3::NEG_Z);
        let mut found = None;
        'search: for ring in 0..40 {
            let rad = ring as f32 * 1.5;
            let n = (ring * 8).max(1);
            for k in 0..n {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                let (x, z) = (start.pos.x + rad * a.sin(), start.pos.z + rad * a.cos());
                let Some(g) = ground(x, z) else { continue };
                let pos = Vec3::new(x, g + lift, z);
                // The pickup itself must fit: nothing within 3 m around.
                let clear = (0..8).all(|q| {
                    let b = q as f32 / 8.0 * std::f32::consts::TAU;
                    p.raycast(
                        pos + Vec3::Y * 0.6,
                        Vec3::new(b.sin(), 0.0, b.cos()),
                        3.0,
                        filter,
                    )
                    .is_none()
                });
                if !clear {
                    continue;
                }
                for hk in 0..16 {
                    let h = hk as f32 / 16.0 * std::f32::consts::TAU;
                    let fwd = Vec3::new(-h.sin(), 0.0, -h.cos());
                    let right = fwd.cross(Vec3::Y);
                    let eye = pos - fwd * 9.0 + right * 3.0 + Vec3::Y * 3.5;
                    let from = pos + Vec3::Y * 0.8;
                    let boom = eye - from;
                    if let Some(hit) = p.shape_cast(
                        &fate_sim::Shape::Ball(0.3),
                        from,
                        Quat::IDENTITY,
                        boom.normalize(),
                        boom.length(),
                        filter,
                    ) && hit.toi < boom.length() * 0.6
                    {
                        found = Some((pos, Quat::from_rotation_y(h - h0), hit.toi));
                        break 'search;
                    }
                }
            }
        }
        let (pos, turn, toi) = found.context("no spot where the boom is blocked")?;
        (start, pos, turn, toi)
    };
    {
        let p = &mut d
            .app
            .world
            .resource_mut::<fate_game::physics::Physics>()
            .world;
        for b in bodies {
            if !p.body_exists(b) {
                continue;
            }
            let mut s = p.body_state(b);
            s.pos = target + turn * (s.pos - start.pos);
            s.rot = turn * s.rot;
            s.lin_vel = Vec3::ZERO;
            s.ang_vel = Vec3::ZERO;
            p.set_body_state(b, &s);
        }
    }
    println!(
        "pickup moved to ({:.1}, {:.1}); its boom is blocked {:.1} m out",
        target.x, target.z, blocked
    );
    // Two seconds of following without collision, then the same moment
    // with it (the pull-in is immediate, so no step is needed).
    d.chase_collision = false;
    for _ in 0..120 {
        no_cutscene(&mut d);
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        r.render_offscreen(f);
    }
    for (name, on) in [("camera-off.png", false), ("camera-on.png", true)] {
        d.chase_collision = on;
        let f = d.frame(&mut r, 0.0, "");
        crate::save_png(&out.join(name), &r.capture(f))?;
        println!("wrote {}", out.join(name).display());
    }
    Ok(())
}

/// `--frame-capture <dir>` (FATE-37 VFX prewarm): Mission 1 headless for
/// 3,000 frames at a fixed 1/60 s, writing `<dir>/frames.json` with each
/// frame's main-thread time in `Demo::frame` (the scene step and queueing
/// the frame, where effects are built), so the first use of an effect shows
/// as a spike or does not.
pub fn frames(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "m1.first_host", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let mut ms = Vec::with_capacity(3000);
    for _ in 0..3000 {
        // Only the main-thread work is timed (the scene step and queueing
        // the frame, where effects are built); the GPU then drains untimed,
        // so a busy queue does not show up as a stall.
        let t0 = std::time::Instant::now();
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        r.render_offscreen(f);
        r.wait_idle();
    }
    let max = ms.iter().copied().fold(0.0, f64::max);
    let at = ms.iter().position(|v| *v == max).unwrap_or(0);
    let body: Vec<String> = ms.iter().map(|v| format!("{v:.3}")).collect();
    std::fs::write(
        out.join("frames.json"),
        format!(
            "{{\"scene\":\"m1.first_host\",\"frame_ms\":[{}]}}\n",
            body.join(",")
        ),
    )?;
    println!(
        "max {max:.1} ms at frame {at}; wrote {}",
        out.join("frames.json").display()
    );
    Ok(())
}
