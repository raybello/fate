//! `--orbit-pitch-capture <dir>` (FATE-158 orbit pitch): the orbit aim rig's
//! evidence, headless with the full HUD:
//!
//! - `native-orbit-sweep-<vehicle>.gif`: the look pitch swept from straight
//!   down (the rig's lowest) to 90° up and back, behind each of the pickup,
//!   the semi with its trailer, the city bus and the excavator;
//! - `native-orbit-close-lock.gif`: locking and firing at a Hollow drone
//!   held 3 m in front of the pickup's bumper at ground level;
//! - `native-orbit-<look>.png`: the pickup at look pitches −60°, 0° and 60°;
//! - `native-orbit-fade-<vehicle>-{before,after}.png`: looking back low over
//!   the vehicle, its first frame (opaque) and once the see-through fade
//!   round the reticle has eased in.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::{CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::weapons::BUTTON_FIRE;
use fate_render::{RenderConfig, Renderer};
use fate_sim::{BodyState, PhysicsWorld};

use crate::demo::Demo;
use crate::demo::game_ui::GameUi;

const W: u32 = 1280;
const H: u32 = 720;

/// (scene, file tag) per swept vehicle.
const SWEEPS: [(&str, &str); 4] = [
    ("test.hollow.gunfight", "pickup"),
    ("test.rig.brake", "semi-trailer"),
    ("fleet.city_bus", "city-bus"),
    ("test.excavator", "excavator"),
];

fn render(r: &mut Renderer, ui: &mut GameUi, d: &mut Demo, dt: f64) -> fate_render::Image {
    let _ = ui.begin(dt as f32, d.forward_speed());
    let mut f = d.frame(r, dt, "");
    let _ = ui.end(r, &mut f, d);
    r.capture(f)
}

struct Gif(gif::Encoder<std::io::BufWriter<std::fs::File>>);

impl Gif {
    fn new(path: &Path) -> Result<Self> {
        let file =
            std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
        let mut enc = gif::Encoder::new(
            std::io::BufWriter::new(file),
            (W / 2) as u16,
            (H / 2) as u16,
            &[],
        )?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self(enc))
    }

    fn push(&mut self, img: &fate_render::Image) -> Result<()> {
        let mut px = crate::camp_capture::halve(img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 8;
        self.0.write_frame(&frame)?;
        Ok(())
    }
}

/// The followed vehicle's root pose.
fn root(d: &Demo) -> Option<(Vec3, Quat)> {
    let e = d.focus?;
    let t = d.app.world.get::<fate_core::Transform>(e)?;
    Some((t.pos, t.rot))
}

/// Looks along the followed vehicle's heading.
fn face_heading(d: &mut Demo) {
    if let Some((_, rot)) = root(d) {
        let f = rot * Vec3::NEG_Z;
        d.orbit.yaw = (-f.x).atan2(-f.z);
    }
}

/// Runs the captures into `out`.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let dt = fate_core::DT_F64;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    r.lighting = fate_render::Lighting::preset("noon").unwrap_or_default();
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = true;
    let rig = crate::demo::orbit_rig();
    let (lo, hi) = (rig.min_pitch_deg, rig.max_pitch_deg);

    for (scene, tag) in SWEEPS {
        let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        // The alien possesses the excavator from tick 30; let the spark
        // land first.
        let lead = if scene == "test.excavator" { 360 } else { 30 };
        for _ in 0..lead {
            let _ = render(&mut r, &mut ui, &mut d, dt);
        }
        d.toggle_camera();
        let path = out.join(format!("native-orbit-sweep-{tag}.gif"));
        let mut gif = Gif::new(&path)?;
        // Down to the lowest, up to 90° and back down to the start.
        let n = 120;
        for k in 0..=n {
            let s = k as f32 / n as f32;
            let tri = if s < 0.5 { s * 2.0 } else { 2.0 - s * 2.0 };
            let look = lo + (hi - lo) * tri;
            face_heading(&mut d);
            d.orbit.pitch = -look.to_radians();
            let img = render(&mut r, &mut ui, &mut d, dt);
            if tag == "pickup" {
                for still in [-60.0f32, 0.0, 60.0] {
                    if (look - still).abs() < (hi - lo) / n as f32 && k < n / 2 {
                        let p = out.join(format!("native-orbit-{still:.0}.png"));
                        crate::save_png(&p, &img)?;
                        println!("wrote {}", p.display());
                    }
                }
            }
            if k % 3 == 0 {
                gif.push(&img)?;
            }
        }
        drop(gif);
        println!("wrote {}", path.display());
    }

    // The see-through fade: looking back and down over the vehicle, where
    // its rear sits under the reticle's circle.
    for (scene, tag, look) in [
        ("test.hollow.gunfight", "pickup", -30.0f32),
        ("test.rig.brake", "semi-trailer", -15.0),
    ] {
        let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        for _ in 0..30 {
            let _ = render(&mut r, &mut ui, &mut d, dt);
        }
        d.toggle_camera();
        for k in 0..25 {
            face_heading(&mut d);
            d.orbit.yaw += std::f32::consts::PI;
            d.orbit.pitch = -look.to_radians();
            let img = render(&mut r, &mut ui, &mut d, dt);
            let name = match k {
                0 => "before",
                24 => "after",
                _ => continue,
            };
            let p = out.join(format!("native-orbit-fade-{tag}-{name}.png"));
            crate::save_png(&p, &img)?;
            println!("wrote {}", p.display());
        }
    }

    // A drone held 3 m in front of the pickup's bumper at ground level:
    // pitch down onto it, lock and fire.
    let mut d = Demo::new(&mut r, "test.hollow.gunfight", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.set_chase_focus();
    for _ in 0..30 {
        let _ = render(&mut r, &mut ui, &mut d, dt);
    }
    d.toggle_camera();
    let path = out.join("native-orbit-close-lock.gif");
    let mut gif = Gif::new(&path)?;
    let (mut locked, mut frames) = (0, 0);
    for k in 0..150 {
        let Some((pos, rot)) = root(&d) else { break };
        let (body, _) = d.own_body(pos, 1.0);
        let fwd = {
            let f = rot * Vec3::NEG_Z;
            Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::NEG_Z)
        };
        let at = pos + fwd * (body.reach(fwd) + 3.0);
        let at = Vec3::new(at.x, body.floor() + 0.45, at.z);
        // Hold a live drone there (its body follows `Drone::pos`).
        let drone = {
            let mut q = d.app.world.query::<&mut fate_game::ai::Drone>();
            q.iter_mut(&mut d.app.world)
                .find(|dr| dr.hp > 0.0)
                .map(|mut dr| {
                    dr.pos = at;
                    dr.vel = Vec3::ZERO;
                    dr.body
                })
        };
        if let Some(b) = drone
            && let Some(mut p) = d
                .app
                .world
                .get_resource_mut::<fate_game::physics::Physics>()
        {
            p.world.set_body_state(
                b,
                &BodyState {
                    pos: at,
                    rot: Quat::IDENTITY,
                    lin_vel: Vec3::ZERO,
                    ang_vel: Vec3::ZERO,
                    sleeping: false,
                },
            );
        }
        // The player's drag: the heading, then pitch down from level
        // until the reticle sits on the drone.
        face_heading(&mut d);
        let target_pitch = (0..=160)
            .map(|i| -(i as f32) * 0.5)
            .min_by(|a, b| {
                let miss = |deg: f32| {
                    let o = fate_render::OrbitCamera {
                        pitch: -deg.to_radians(),
                        ..d.orbit
                    };
                    let c = crate::demo::play_camera(
                        crate::demo::CameraMode::Orbit,
                        &mut d.chase.clone(),
                        &o,
                        &body,
                        rot,
                        0.0,
                    );
                    let dir = (c.target - c.eye).normalize_or_zero();
                    let v = at - c.eye;
                    (v - dir * v.dot(dir)).length()
                };
                miss(*a).total_cmp(&miss(*b))
            })
            .unwrap_or(0.0);
        // Ease there over the first second, as a hand would.
        let now = -d.orbit.pitch.to_degrees();
        let look = now + (target_pitch - now) * 0.12;
        d.orbit.pitch = -look.to_radians();
        let firing = k > 60;
        if firing {
            let cfg = fate_game::aim::AimConfig::builtin();
            let (yaw, pitch, range) = cfg.encode_aim_input(pos, rot, at);
            d.app.world.insert_resource(CurrentInputs(vec![InputFrame {
                brake: 255,
                buttons: BUTTON_FIRE,
                aim_yaw: yaw,
                aim_pitch: pitch,
                aim_range: range,
                ..Default::default()
            }]));
        }
        let img = render(&mut r, &mut ui, &mut d, dt);
        if d.aim_locked() {
            locked += 1;
        }
        frames += 1;
        if k % 2 == 0 {
            gif.push(&img)?;
        }
    }
    drop(gif);
    println!(
        "wrote {} (locked {locked} of {frames} frames)",
        path.display()
    );
    Ok(())
}
