//! `--world-capture <dir>` (FATE-128): the open world's roadside props and
//! ambient life, headless in `world.sandbox`. Writes into `<dir>`:
//!
//! - `alive-<view>-day.png` and `alive-<view>-night.png` (1280 × 720) for an
//!   outpost, a power line, guard rails on a bend and a roadside wreck;
//! - `alive-drive.gif`: the pickup driving the road beside the longest power
//!   line, chase camera, 480 × 270 at 15 fps;
//! - `ambient-<id>.gif` (480 × 270, 15 fps) and `ambient-<id>.png` for each
//!   ambient effect, the catalogue's captures (`docs/assets/vfx/`).
//!
//! `--landmark-capture <dir>` writes `landmark-<id>-day.png`,
//! `landmark-<id>-night.png` (1280 × 720) and `landmark-<id>.gif` (an orbit
//! at dusk, 480 × 270) for the first site of each landmark kind.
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

pub(crate) const GIF_W: u32 = 480;
pub(crate) const GIF_H: u32 = 270;

/// A view: where the pickup waits (on the road, facing `heading`), the point
/// the camera orbits, from which flat direction and how far and high.
#[derive(Clone)]
pub(crate) struct View {
    pub(crate) name: String,
    pub(crate) car: Vec3,
    pub(crate) heading: Vec2,
    pub(crate) target: Vec3,
    pub(crate) from: Vec2,
    pub(crate) distance: f32,
    pub(crate) pitch: f32,
}

pub(crate) fn world(v: Vec3) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, v)
}

/// Moves the player's pickup to `at` facing `heading` (flat), at rest.
pub(crate) fn place_car(d: &mut Demo, at: Vec3, heading: Vec2) -> Result<()> {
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
pub(crate) fn settle(
    r: &mut Renderer,
    d: &mut Demo,
    at: Vec3,
    heading: Vec2,
    frames: u32,
) -> Result<()> {
    for k in 0..frames {
        if k < frames / 2 {
            place_car(d, at, heading)?;
        }
        d.app
            .world
            .insert_resource(LiveInput(InputFrame::default()));
        let _ = d.frame(r, fate_core::DT_F64, "");
    }
    Ok(())
}

pub(crate) fn aim(d: &mut Demo, v: &View) {
    let origin = *d.app.world.resource::<WorldOrigin>();
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = origin.to_local(world(v.target));
    d.orbit.yaw = v.from.x.atan2(v.from.y);
    d.orbit.pitch = v.pitch;
    d.orbit.distance = v.distance;
}

pub(crate) fn gif_encoder(path: &Path) -> Result<gif::Encoder<std::fs::File>> {
    let file = std::fs::File::create(path)?;
    let mut enc = gif::Encoder::new(file, GIF_W as u16, GIF_H as u16, &[])?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    Ok(enc)
}

/// Shrinks an RGBA image to [`GIF_W`] × [`GIF_H`], averaging each output
/// pixel's source box.
pub(crate) fn shrink(img: &fate_render::Image) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    let (ow, oh) = (GIF_W as usize, GIF_H as usize);
    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..oh {
        let (y0, y1) = (y * h / oh, ((y + 1) * h / oh).max(y * h / oh + 1));
        for x in 0..ow {
            let (x0, x1) = (x * w / ow, ((x + 1) * w / ow).max(x * w / ow + 1));
            let mut acc = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    for (c, a) in acc.iter_mut().enumerate() {
                        *a += u32::from(img.rgba[(sy * w + sx) * 4 + c]);
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            for (c, a) in acc.iter().enumerate() {
                out[(y * ow + x) * 4 + c] = (a / n) as u8;
            }
        }
    }
    out
}

/// The road's point nearest `p` and the road's direction there.
pub(crate) fn on_road(g: &Generator, p: Vec2) -> Option<(Vec3, Vec2)> {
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
    // The power line: the middle span of the longest, from the road.
    if let Some(line) = l.lines.iter().max_by_key(|l| l.pylons.len())
        && line.pylons.len() > 3
    {
        let k = line.pylons.len() / 2;
        let (a, b) = (line.pylons[k - 1], line.pylons[k]);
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
    if let Some((hill, h)) = fate_world::ambient::high_ground(g, start, 900.0, 20.0, 1).first()
        && let Some((car, dir)) = on_road(g, *hill)
    {
        let to = (*hill - flat(car)).normalize_or(Vec2::X);
        out.push(View {
            name: "ambient-birds".into(),
            car,
            heading: dir,
            target: Vec3::new(hill.x, *h + 26.0, hill.y),
            from: -to,
            distance: 38.0,
            pitch: -0.35,
        });
    }
    Ok(out)
}

/// Renders `n` frames into a GIF at 15 fps (every 4th frame).
pub(crate) fn record(
    r: &mut Renderer,
    d: &mut Demo,
    path: &Path,
    n: u32,
    mut each: impl FnMut(&mut Demo, u32),
) -> Result<()> {
    let mut enc = gif_encoder(path)?;
    for k in 0..n {
        each(d, k);
        let f = d.frame(r, fate_core::DT_F64, "");
        if k % 4 == 0 {
            let img = r.capture(f);
            let mut px = shrink(&img);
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
    // The chase camera's target (the pickup's root part), for the drive.
    let chase = d.focus;
    for _ in 0..60 {
        d.app
            .world
            .insert_resource(LiveInput(InputFrame::default()));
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
            d.set_time(TimeOption::parse(hour).context("an hour")?);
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
                record(
                    &mut r,
                    &mut d,
                    &out.join(format!("{id}.gif")),
                    180,
                    |_, _| {},
                )?;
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
    // The drive: along the road beside the longest power line, late
    // afternoon, from a little before its first pylon.
    let net = g.roads().context("roads")?;
    let l = layout(&g);
    let first = l
        .lines
        .iter()
        .max_by_key(|l| l.pylons.len())
        .and_then(|l| l.pylons.first().copied())
        .context("a power line")?;
    let (ri, start) = net
        .roads
        .iter()
        .enumerate()
        .flat_map(|(ri, road)| road.points.iter().enumerate().map(move |(k, p)| (ri, k, p)))
        .min_by(|a, b| {
            let d =
                |p: &fate_world::roads::RoadPoint| (p.pos - Vec2::new(first.x, first.z)).length();
            d(a.2).total_cmp(&d(b.2))
        })
        .map(|(ri, k, _)| (ri, k))
        .context("a road")?;
    let pts: Vec<Vec2> = net.roads[ri].points.iter().map(|p| p.pos).collect();
    // Drive the way that has more road ahead.
    let pts: Vec<Vec2> = if start > pts.len() / 2 {
        pts.into_iter().rev().collect()
    } else {
        pts
    };
    let k0 = pts
        .iter()
        .enumerate()
        .min_by(|a, b| {
            (*a.1 - Vec2::new(first.x, first.z))
                .length()
                .total_cmp(&(*b.1 - Vec2::new(first.x, first.z)).length())
        })
        .map_or(0, |(k, _)| k.saturating_sub(4));
    let (p0, p1) = (pts[k0], pts[(k0 + 1).min(pts.len() - 1)]);
    let h = g.column(p0.x, p0.y).height;
    d.set_time(TimeOption::parse("16.5").context("an hour")?);
    settle(
        &mut r,
        &mut d,
        Vec3::new(p0.x, h, p0.y),
        (p1 - p0).normalize_or(Vec2::X),
        90,
    )?;
    d.mode = CameraMode::Chase;
    d.focus = chase;
    let root = d.app.world.resource::<Vehicles>().0[0].assembly.root;
    let mut near = k0;
    record(&mut r, &mut d, &out.join("alive-drive.gif"), 480, |d, _| {
        // Pure pursuit: steer at the road point 18 m ahead of the nearest.
        let origin = *d.app.world.resource::<WorldOrigin>();
        let s = d.app.world.resource::<Physics>().world.body_state(root);
        let p = origin.to_world(s.pos);
        let p = Vec2::new(
            p.chunk.x as f32 * fate_core::CHUNK_SIZE + p.local.x,
            p.chunk.z as f32 * fate_core::CHUNK_SIZE + p.local.z,
        );
        while near + 1 < pts.len() && (pts[near + 1] - p).length() < (pts[near] - p).length() {
            near += 1;
        }
        let ahead = pts[(near + 2).min(pts.len() - 1)];
        let fwd = s.rot * Vec3::NEG_Z;
        let fwd = Vec2::new(fwd.x, fwd.z).normalize_or(Vec2::X);
        let want = (ahead - p).normalize_or(fwd);
        // The turn from heading to the wanted direction; steering right is
        // positive, which turns the heading the negative way about +Y.
        let err = fwd.x * want.y - fwd.y * want.x;
        d.app.world.insert_resource(LiveInput(InputFrame {
            throttle: InputFrame::axis(0.75),
            steer: InputFrame::axis((err * 3.0).clamp(-1.0, 1.0)),
            ..Default::default()
        }));
    })?;
    Ok(())
}

/// Captures the first site of each landmark kind (FATE-128): a still by day
/// and by night, and an orbit at dusk (smoke and the flickering lights).
pub fn run_landmarks(out: &Path) -> Result<()> {
    use fate_world::landmarks::LandmarkParams;
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::with_mode(&mut r, "world.sandbox", 1, true).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // Clear skies so every landmark is seen the same way: the seeded
    // weather schedule (FATE-160) can put a view inside a dust storm.
    d.weather.set_option("clear");
    for _ in 0..60 {
        d.app
            .world
            .insert_resource(LiveInput(InputFrame::default()));
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let g = d.app.world.resource::<Foliage>().generator.clone();
    let l = layout(&g);
    let lp = LandmarkParams::builtin();
    let mut perf = Vec::new();
    for (ki, k) in lp.kinds.iter().enumerate() {
        let Some(site) = l.landmarks.iter().find(|s| s.kind == ki) else {
            continue;
        };
        // The pickup parked just outside the disc; the camera orbits the
        // centre from the other side, high enough to see the layout.
        let side = site.to_world(&[0.0, k.radius_m + 6.0]);
        let car = Vec3::new(side.x, g.column(side.x, side.y).height, side.y);
        let heading = (site.centre - side).normalize_or(Vec2::X);
        let ground = g.column(site.centre.x, site.centre.y).height;
        let v = View {
            name: k.id.clone(),
            car,
            heading,
            target: Vec3::new(site.centre.x, ground + 3.0, site.centre.y),
            // A road-side landmark faces its road: film it from there.
            from: if k.near_road_m > 0.0 {
                heading
            } else {
                -heading
            },
            distance: k.radius_m * 2.1,
            pitch: 0.38,
        };
        for (when, hour) in [("day", "11.5"), ("night", "22.5"), ("dusk", "19.6")] {
            d.set_time(TimeOption::parse(hour).context("an hour")?);
            settle(&mut r, &mut d, v.car, v.heading, 90)?;
            aim(&mut d, &v);
            for _ in 0..180 {
                let _ = d.frame(&mut r, fate_core::DT_F64, "");
            }
            if when == "day" {
                // Frame cost at the view: CPU (simulation, view, encode and
                // submit) and GPU (timestamps, drained alone), 300 frames.
                let (mut cpu, mut gpu) = (Vec::new(), Vec::new());
                let (mut draws, mut tris) = (0, 0);
                for _ in 0..300 {
                    let t0 = std::time::Instant::now();
                    let f = d.frame(&mut r, fate_core::DT_F64, "");
                    r.render_offscreen(f);
                    cpu.push(t0.elapsed().as_secs_f64() * 1e3);
                    r.wait_idle();
                    let st = r.stats();
                    gpu.push(f64::from(st.gpu_total_ms().unwrap_or(0.0)));
                    (draws, tris) = (st.draw_calls, st.triangles);
                }
                let pct = |v: &mut Vec<f64>, q: f64| {
                    v.sort_by(f64::total_cmp);
                    v[((v.len() - 1) as f64 * q) as usize]
                };
                let line = format!(
                    "{}: cpu p50 {:.2} ms p99 {:.2} ms, gpu p50 {:.2} ms p99 {:.2} ms, {draws} draws, {tris} triangles",
                    k.id,
                    pct(&mut cpu, 0.5),
                    pct(&mut cpu, 0.99),
                    pct(&mut gpu, 0.5),
                    pct(&mut gpu, 0.99)
                );
                println!("PERF {line}");
                perf.push(line);
            }
            if when == "dusk" {
                let yaw0 = d.orbit.yaw;
                record(
                    &mut r,
                    &mut d,
                    &out.join(format!("landmark-{}.gif", k.id)),
                    360,
                    |d, i| d.orbit.yaw = yaw0 + i as f32 / 360.0 * core::f32::consts::FRAC_PI_2,
                )?;
                continue;
            }
            let f = d.frame(&mut r, fate_core::DT_F64, "");
            let img = r.capture(f);
            let path = out.join(format!("landmark-{}-{when}.png", k.id));
            crate::save_png(&path, &img)?;
            println!("wrote {}", path.display());
        }
    }
    std::fs::write(out.join("landmarks-perf.txt"), perf.join("\n") + "\n")?;
    Ok(())
}
