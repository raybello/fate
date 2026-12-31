//! `--world-capture <dir>` (FATE-128): the open world's roadside props and
//! ambient life, headless in `world.sandbox`. Writes into `<dir>`:
//!
//! - `alive-<view>-day.png` and `alive-<view>-night.png` (1280 × 720) for an
//!   outpost, a power line, guard rails on a bend and a roadside wreck;
//! - `alive-drive.gif`: the pickup driving the mission road beside the power
//!   line, chase camera, 480 × 270 at 15 fps;
//! - `ambient-<id>.gif` (480 × 270, 15 fps) and `ambient-<id>.png` for each
//!   ambient effect, the catalogue's captures (`docs/assets/vfx/`).
//!
//! The pickup is moved to each view (`self_right::place`) and held there
//! while the ground and colliders around it load, then the camera orbits a
//! fixed point. Frames advance by exactly 1/60 s and the ambient draws come
//! from a counter, so the captures are the same every run.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::{InputFrame, Quat, Vec2, Vec3, WorldOrigin, WorldPos};
use fate_game::foliage::Foliage;
use fate_game::physics::Physics;
use fate_game::vehicle::Vehicles;
use fate_render::day_night::TimeOption;
use fate_render::{RenderConfig, Renderer};
use fate_sim::{Isometry, PhysicsWorld};
use fate_world::foliage::FoliageParams;
use fate_world::roadside::{RoadsideParams, layout};
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::{Biome, Generator};

use crate::demo::{CameraMode, Demo, LiveInput};

const GIF_W: u32 = 480;
const GIF_H: u32 = 270;

/// A view: where the pickup waits (on the road, facing `heading`), the point
/// the camera orbits, from which flat direction and how far and high.
struct View {
    name: String,
    car: Vec3,
    heading: Vec2,
    target: Vec3,
    from: Vec2,
    distance: f32,
    pitch: f32,
}

fn world(v: Vec3) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, v)
}

/// Moves the player's pickup to `at` facing `heading` (flat), at rest.
fn place_car(d: &mut Demo, at: Vec3, heading: Vec2) -> Result<()> {
    let origin = *d.app.world.resource::<WorldOrigin>();
    let pos = origin.to_local(world(at + Vec3::Y * 1.2));
    // The pickup looks along −Z: a turn of h about +Y takes it to (−sin h, −cos h).
    let rot = Quat::from_rotation_y((-heading.x).atan2(-heading.y));
    let w = &mut d.app.world;
    w.resource_scope(|w, mut p: bevy_ecs::world::Mut<Physics>| -> Result<()> {
        let mut vs = w.resource_mut::<Vehicles>();
        let e = vs.0.first_mut().context("no vehicle")?;
        fate_game::self_right::place(&mut p, e, &Isometry { pos, rot });
        Ok(())
    })
}

/// Holds the pickup at `at` for `frames` frames while the ground loads.
fn settle(r: &mut Renderer, d: &mut Demo, at: Vec3, heading: Vec2, frames: u32) -> Result<()> {
    for k in 0..frames {
        if k < frames / 2 {
            place_car(d, at, heading)?;
        }
        d.app.world.insert_resource(LiveInput(InputFrame::default()));
        let _ = d.frame(r, fate_core::DT_F64, "");
    }
    Ok(())
}

fn aim(d: &mut Demo, v: &View) {
    let origin = *d.app.world.resource::<WorldOrigin>();
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = origin.to_local(world(v.target));
    d.orbit.yaw = v.from.x.atan2(v.from.y);
    d.orbit.pitch = v.pitch;
    d.orbit.distance = v.distance;
}

fn gif_encoder(path: &Path) -> Result<gif::Encoder<std::fs::File>> {
    let file = std::fs::File::create(path)?;
    let mut enc = gif::Encoder::new(file, GIF_W as u16, GIF_H as u16, &[])?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    Ok(enc)
}

/// Halves a 960 × 540 RGBA image to 480 × 270.
fn half(img: &fate_render::Image) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut out = vec![0u8; (w / 2) * (h / 2) * 4];
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            for c in 0..4 {
                let s: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .iter()
                    .map(|(dx, dy)| u32::from(img.rgba[((y * 2 + dy) * w + x * 2 + dx) * 4 + c]))
                    .sum();
                out[(y * (w / 2) + x) * 4 + c] = (s / 4) as u8;
            }
        }
    }
    out
}

/// The road's point nearest `p` and the road's direction there.
fn on_road(g: &Generator, p: Vec2) -> Option<(Vec3, Vec2)> {
    let net = g.roads()?;
    let mut best: Option<(f32, Vec3, Vec2)> = None;
    for road in &net.roads {
        for w in road.points.windows(2) {
            let d = (w[0].pos - p).length();
            if best.is_none_or(|b| d < b.0) && !w[0].tunnel {
                let dir = (w[1].pos - w[0].pos).normalize_or(Vec2::X);
                best = Some((d, Vec3::new(w[0].pos.x, w[0].h, w[0].pos.y), dir));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// The capture's views, found in the world's roadside layout.
fn views(g: &Generator) -> Result<Vec<View>> {
    let net = g.roads().context("an open world")?;
    let fp = FoliageParams::builtin();
    let rp = RoadsideParams::builtin();
    let l = layout(g);
    let props = |id: &str| -> Vec<Vec3> {
        l.cells
            .values()
            .flatten()
            .filter(|f| fp.species[f.species as usize].id == id)
            .map(|f| f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local)
            .collect()
    };
    let flat = |v: Vec3| Vec2::new(v.x, v.z);
    let mut out = Vec::new();
    // An outpost: its shack, seen from along the road.
    if let Some(shack) = props(&rp.outposts.shack).first() {
        let (car, dir) = on_road(g, flat(*shack)).context("a road")?;
        out.push(View {
            name: "outpost".into(),
            car: car - Vec3::new(dir.x, 0.0, dir.y) * 18.0,
            heading: dir,
            target: *shack + Vec3::Y * 3.0,
            from: (-dir + Vec2::new(-dir.y, dir.x) * 0.6).normalize(),
            distance: 34.0,
            pitch: 0.22,
        });
    }
    // The power line: the trunk's third span, from the road.
    if let Some(line) = l.lines.first()
        && line.pylons.len() > 4
    {
        let (a, b) = (line.pylons[2], line.pylons[3]);
        let mid = (a + b) * 0.5;
        let (car, dir) = on_road(g, flat(mid)).context("a road")?;
        let out_dir = (flat(car) - flat(mid)).normalize_or(Vec2::Y);
        out.push(View {
            name: "power".into(),
            car,
            heading: dir,
            target: mid + Vec3::Y * 9.0,
            from: (out_dir + dir * 0.9).normalize(),
            distance: 62.0,
            pitch: 0.12,
        });
    }
    // Guard rails on a bend: the middle of the longest run near one.
    let rails = props(&rp.rails.rail);
    if let Some(r) = rails.get(rails.len() / 3) {
        let (car, dir) = on_road(g, flat(*r)).context("a road")?;
        let side = (flat(*r) - flat(car)).normalize_or(Vec2::X);
        out.push(View {
            name: "rails".into(),
            car: car - Vec3::new(dir.x, 0.0, dir.y) * 10.0,
            heading: dir,
            target: *r + Vec3::Y * 1.0,
            from: (-side + -dir * 0.8).normalize(),
            distance: 22.0,
            pitch: 0.3,
        });
    }
    // A roadside wreck.
    if let Some(w) = props(&rp.wrecks.wreck).first() {
        let (car, dir) = on_road(g, flat(*w)).context("a road")?;
        let side = (flat(*w) - flat(car)).normalize_or(Vec2::X);
        out.push(View {
            name: "wreck".into(),
            car: car + Vec3::new(dir.x, 0.0, dir.y) * 8.0,
            heading: dir,
            target: *w + Vec3::Y * 0.8,
            from: (-side + dir * 0.5).normalize(),
            distance: 14.0,
            pitch: 0.25,
        });
    }
    // Ambient: a plains roadside, a rocky or mesa one, and high ground.
    let mut plains = None;
    let mut rocky = None;
    'find: for road in &net.roads {
        for p in road.points.iter().step_by(6) {
            if p.tunnel {
                continue;
            }
            let b = g.column(p.pos.x, p.pos.y).biome;
            if b == Biome::Plains && plains.is_none() {
                plains = Some(p.pos);
            }
            if b != Biome::Plains && rocky.is_none() {
                rocky = Some(p.pos);
            }
            if plains.is_some() && rocky.is_some() {
                break 'find;
            }
        }
    }
    for (name, at, pitch, dist, up) in [
        ("ambient-plains", plains, 0.08, 9.0, 1.4),
        ("ambient-rocky", rocky, 0.08, 9.0, 1.4),
    ] {
        if let Some(p) = at {
            let (car, dir) = on_road(g, p).context("a road")?;
            out.push(View {
                name: name.into(),
                car,
                heading: dir,
                target: car + Vec3::new(dir.x, 0.0, dir.y) * 10.0 + Vec3::Y * up,
                from: -dir,
                distance: dist,
                pitch,
            });
        }
    }
    let start = flat(out.first().map_or(Vec3::ZERO, |v| v.car));
    if let Some((hill, h)) = fate_world::ambient::high_ground(g, start, 900.0, 20.0, 1).first() {
        if let Some((car, dir)) = on_road(g, *hill) {
            let to = (*hill - flat(car)).normalize_or(Vec2::X);
            out.push(View {
                name: "ambient-birds".into(),
                car,
                heading: dir,
                target: Vec3::new(hill.x, *h + 26.0, hill.y),
                from: -to,
                distance: ((*hill - flat(car)).length() * 0.8).clamp(40.0, 160.0),
                pitch: -0.05,
            });
        }
    }
    Ok(out)
}

/// Renders `n` frames into a GIF at 15 fps (every 4th frame).
fn record(r: &mut Renderer, d: &mut Demo, path: &Path, n: u32, mut each: impl FnMut(&mut Demo, u32)) -> Result<()> {
    let mut enc = gif_encoder(path)?;
    for k in 0..n {
        each(d, k);
        let f = d.frame(r, fate_core::DT_F64, "");
        if k % 4 == 0 {
            let img = r.capture(f);
            let mut px = half(&img);
            let mut frame = gif::Frame::from_rgba_speed(GIF_W as u16, GIF_H as u16, &mut px, 10);
            frame.delay = 7;
            enc.write_frame(&frame)?;
        }
    }
    println!("wrote {}", path.display());
    Ok(())
}

/// Captures every view by day and by night, the drive and the ambient GIFs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::with_mode(&mut r, "world.sandbox", 1, true).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    for _ in 0..60 {
        d.app.world.insert_resource(LiveInput(InputFrame::default()));
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let g = d.app.world.resource::<Foliage>().generator.clone();
    let vs = views(&g)?;
    for v in &vs {
        let ambient = v.name.starts_with("ambient");
        for (when, hour) in [("day", "11.5"), ("night", "22.5")] {
            if ambient && v.name == "ambient-birds" && when == "night" {
                continue;
            }
            d.set_time(TimeOption::parse(hour));
            settle(&mut r, &mut d, v.car, v.heading, 90)?;
            aim(&mut d, v);
            // Let shadows, meshes and particles settle on the new view.
            for _ in 0..150 {
                let _ = d.frame(&mut r, fate_core::DT_F64, "");
            }
            if ambient {
                // The catalogue's GIF and still: dust and leaves by day, the
                // glow by night.
                let id = match (v.name.as_str(), when) {
                    ("ambient-plains", "day") => "ambient-leaves",
                    ("ambient-plains", "night") => "ambient-fireflies",
                    ("ambient-rocky", "day") => "ambient-dust",
                    ("ambient-rocky", "night") => "ambient-spores",
                    _ => "ambient-birds",
                };
                record(&mut r, &mut d, &out.join(format!("{id}.gif")), 180, |_, _| {})?;
                let f = d.frame(&mut r, fate_core::DT_F64, "");
                let img = r.capture(f);
                crate::save_png(&out.join(format!("{id}.png")), &img)?;
                continue;
            }
            let f = d.frame(&mut r, fate_core::DT_F64, "");
            let img = r.capture(f);
            let path = out.join(format!("alive-{}-{when}.png", v.name));
            crate::save_png(&path, &img)?;
            println!("wrote {}", path.display());
        }
    }
    // The drive: the mission road beside the power line, late afternoon.
    let settle_at = g.settlement();
    let to = Vec2::new(settle_at.local.x, settle_at.local.z);
    let dir = to.normalize_or(Vec2::X);
    let start = dir * (g.params().town.radius_m + 60.0);
    let h = g.column(start.x, start.y).height;
    d.set_time(TimeOption::parse("16.5"));
    settle(&mut r, &mut d, Vec3::new(start.x, h, start.y), dir, 90)?;
    d.mode = CameraMode::Chase;
    d.focus = d.app.world.resource::<Vehicles>().0.first().map(|v| v.entity);
    let root = d.app.world.resource::<Vehicles>().0[0].assembly.root;
    record(&mut r, &mut d, &out.join("alive-drive.gif"), 480, |d, _| {
        // Keep to the straight road: steer onto the line from the town to
        // the settlement, a little ahead.
        let origin = *d.app.world.resource::<WorldOrigin>();
        let s = d.app.world.resource::<Physics>().world.body_state(root);
        let p = origin.to_world(s.pos);
        let p = Vec2::new(
            p.chunk.x as f32 * fate_core::CHUNK_SIZE + p.local.x,
            p.chunk.z as f32 * fate_core::CHUNK_SIZE + p.local.z,
        );
        let ahead = dir * (p.dot(dir) + 18.0);
        let want = (ahead - p).normalize_or(dir);
        let fwd = s.rot * Vec3::NEG_Z;
        let fwd = Vec2::new(fwd.x, fwd.z).normalize_or(dir);
        let err = fwd.x * want.y - fwd.y * want.x;
        d.app.world.insert_resource(LiveInput(InputFrame {
            throttle: InputFrame::axis(0.55),
            steer: InputFrame::axis((err * 2.5).clamp(-1.0, 1.0)),
            ..Default::default()
        }));
    })?;
    Ok(())
}
