//! `--aim-capture <dir>` (FATE-143): renders the aiming stills and GIFs
//! headless with the full HUD, writing:
//!
//! - `native-before-framing.png` and `native-after-framing.png` (1280 × 720):
//!   driving-height before/after stills showing the reticle over the pickup's
//!   body previously vs clear above the roofline now;
//! - `native-aim-past-vehicle.gif`: aiming past the player's own vehicle;
//! - `native-weapon-swap.gif`: swapping weapon reticles (`mg_rapid`,
//!   `mg_balanced`, `mg_heavy`, `rocket`, `cannon`, `exotic_resonance_lance`);
//! - `native-enemy-lock.gif`: Hollow drone lock turning danger red with
//!   world-space nameplate and staggered damage numbers;
//! - `native-turret-slew.gif`: sudden reticle swing showing the turret slewing
//!   with the secondary cyan diamond barrel marker;
//! - `native-convergence.gif`: converged tracers hitting the reticle point at
//!   short and long range;
//! - `native-ballistic-arc.gif`: visible ballistic cannon/rocket arc converging
//!   on a distant target.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::{CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::weapons::{Armaments, BUTTON_FIRE, ProjectileModel, aim_angles};
use fate_render::{RenderConfig, Renderer};
use fate_sim::PhysicsWorld;

use crate::demo::Demo;
use crate::demo::game_ui::GameUi;

const W: u32 = 1280;
const H: u32 = 720;

fn new_renderer_sized(w: u32, h: u32) -> Result<Renderer> {
    let mut cfg = RenderConfig::new(w, h);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    r.lighting = fate_render::Lighting::preset("noon").unwrap_or_default();
    Ok(r)
}

fn new_renderer() -> Result<Renderer> {
    new_renderer_sized(W, H)
}

/// Exact 1:1 pixel crop with zero downscaling.
fn crop_1to1(img: &fate_render::Image, x: u32, y: u32, w: u32, h: u32) -> fate_render::Image {
    let x0 = x.min(img.width.saturating_sub(1));
    let y0 = y.min(img.height.saturating_sub(1));
    let cw = w.min(img.width - x0);
    let ch = h.min(img.height - y0);
    let mut rgba = vec![0u8; (cw * ch * 4) as usize];
    for row in 0..ch {
        let src = (((y0 + row) * img.width + x0) * 4) as usize;
        let dst = (row * cw * 4) as usize;
        rgba[dst..dst + (cw * 4) as usize].copy_from_slice(&img.rgba[src..src + (cw * 4) as usize]);
    }
    fate_render::Image {
        width: cw,
        height: ch,
        rgba,
    }
}

fn new_ui(r: &mut Renderer) -> GameUi {
    let mut ui = GameUi::new(r, None, Box::new(|_| {}), false);
    ui.show_hud = true;
    ui
}

fn render_with_hud(r: &mut Renderer, ui: &mut GameUi, d: &mut Demo, dt: f64) -> fate_render::Image {
    let _ = ui.begin(dt as f32, d.forward_speed());
    let mut f = d.frame(r, dt, "");
    let _ = ui.end(r, &mut f, d);
    r.capture(f)
}

struct GifOut {
    enc: gif::Encoder<std::io::BufWriter<std::fs::File>>,
    delay: u16,
}

impl GifOut {
    fn new(path: &Path, delay_cs: u16) -> Result<Self> {
        let file =
            std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
        let mut enc = gif::Encoder::new(
            std::io::BufWriter::new(file),
            (W / 2) as u16,
            (H / 2) as u16,
            &[],
        )?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self {
            enc,
            delay: delay_cs,
        })
    }

    fn push(&mut self, img: &fate_render::Image) -> Result<()> {
        let mut px = crate::camp_capture::halve(img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = self.delay;
        self.enc.write_frame(&frame)?;
        Ok(())
    }
}

/// Runs all FATE-143 native captures into `out`.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let dt = fate_core::DT_F64;
    let mut r = new_renderer()?;
    let mut ui = new_ui(&mut r);

    // 1. Driving-height before & after stills on test.hollow.gunfight (chase
    // camera from behind the pickup looking toward the horizon & drones).
    {
        let mut d = Demo::new(&mut r, "test.hollow.gunfight", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        for _ in 0..30 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        // After (new aim framing from data/aim.ron: reticle clear above roof).
        let after_img = render_with_hud(&mut r, &mut ui, &mut d, dt);
        crate::save_png(&out.join("native-after-framing.png"), &after_img)?;
        println!("wrote {}", out.join("native-after-framing.png").display());

        // Before (legacy chase framing: distance 9.0, height 3.5, look_up 0.8,
        // look_ahead 0.0 -> reticle lands squarely on the pickup's cab).
        d.chase.distance = 9.0;
        d.chase.height = 3.5;
        d.chase.side = 0.0;
        d.chase.look_up = 0.8;
        d.chase.look_ahead = 0.0;
        for _ in 0..90 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        let before_img = render_with_hud(&mut r, &mut ui, &mut d, dt);
        crate::save_png(&out.join("native-before-framing.png"), &before_img)?;
        println!("wrote {}", out.join("native-before-framing.png").display());
    }

    // 2. Aiming past the own vehicle + weapon swap + turret slew + convergence + arc.
    {
        let mut d = Demo::new(&mut r, "test.weapons.mg", 7).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        for _ in 0..30 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        // Aim past the vehicle smoothly across the target ahead.
        let mut g_past = GifOut::new(&out.join("native-aim-past-vehicle.gif"), 6)?;
        for k in 0..48 {
            let phase = (k as f32 / 48.0) * std::f32::consts::TAU;
            d.chase.side = 0.6 + 1.1 * phase.sin();
            d.chase.look_up = 2.25 + 0.35 * phase.cos();
            let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
            if k % 2 == 0 {
                g_past.push(&img)?;
            }
        }
        drop(g_past);
        println!(
            "wrote {}",
            out.join("native-aim-past-vehicle.gif").display()
        );

        // Weapon reticle swap: cycle through all weapon reticle archetypes.
        let reticles = [
            "mg_rapid",
            "mg_balanced",
            "mg_heavy",
            "automatic",
            "lmg",
            "rocket",
            "cannon",
            "exotic_resonance_lance",
        ];
        d.chase.side = 0.6;
        d.chase.look_up = 2.25;
        let mut g_swap = GifOut::new(&out.join("native-weapon-swap.gif"), 12)?;
        for ret_id in reticles {
            if let Some(mut arms) = d.app.world.get_resource_mut::<Armaments>() {
                for arm in arms.0.values_mut() {
                    if let Some(m) = arm.mounts.first_mut() {
                        m.profile.reticle = ret_id.to_string();
                    }
                }
            }
            for _ in 0..6 {
                let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
                g_swap.push(&img)?;
            }
        }
        drop(g_swap);
        println!("wrote {}", out.join("native-weapon-swap.gif").display());

        // Turret slew with secondary cyan diamond barrel marker.
        if let Some(mut arms) = d.app.world.get_resource_mut::<Armaments>() {
            for arm in arms.0.values_mut() {
                if let Some(m) = arm.mounts.first_mut() {
                    m.profile.reticle = "mg_heavy".to_string();
                }
            }
        }
        let mut g_slew = GifOut::new(&out.join("native-turret-slew.gif"), 5)?;
        for k in 0..60 {
            let yaw_deg = if k < 30 { 35.0f32 } else { -35.0f32 };
            let dir = Quat::from_rotation_y(-yaw_deg.to_radians()) * Vec3::NEG_Z;
            let (yaw, pitch) = aim_angles(dir);
            let f = InputFrame {
                brake: 255,
                buttons: BUTTON_FIRE,
                aim_yaw: yaw,
                aim_pitch: pitch,
                aim_range: InputFrame::encode_aim_range(80.0),
                ..Default::default()
            };
            d.app.world.insert_resource(CurrentInputs(vec![f]));
            let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
            if k % 2 == 0 {
                g_slew.push(&img)?;
            }
        }
        drop(g_slew);
        println!("wrote {}", out.join("native-turret-slew.gif").display());

        // Converged tracers at short (30 m) and long (150 m) range.
        let mut g_conv = GifOut::new(&out.join("native-convergence.gif"), 5)?;
        for k in 0..60 {
            let range_m = if k < 30 { 30.0 } else { 150.0 };
            let (yaw, pitch) = aim_angles(Vec3::NEG_Z);
            let f = InputFrame {
                brake: 255,
                buttons: BUTTON_FIRE,
                aim_yaw: yaw,
                aim_pitch: pitch,
                aim_range: InputFrame::encode_aim_range(range_m),
                ..Default::default()
            };
            d.app.world.insert_resource(CurrentInputs(vec![f]));
            let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
            if k % 2 == 0 {
                g_conv.push(&img)?;
            }
        }
        drop(g_conv);
        println!("wrote {}", out.join("native-convergence.gif").display());

        // Ballistic cannon/rocket test arc converging on a 120 m target.
        if let Some(mut arms) = d.app.world.get_resource_mut::<Armaments>() {
            for arm in arms.0.values_mut() {
                if let Some(m) = arm.mounts.first_mut() {
                    m.profile.reticle = "rocket".to_string();
                    m.profile.projectile = ProjectileModel::Ballistic {
                        speed: 55.0,
                        gravity_scale: 1.0,
                        drag: 0.0,
                        thrust: 20.0,
                        burn_s: 1.2,
                    };
                }
            }
        }
        if let Some(mut wcfg) = d
            .app
            .world
            .get_resource_mut::<fate_game::weapons::WeaponsConfig>()
        {
            wcfg.weapons.shared.tracer_every = 1;
        }
        let mut g_arc = GifOut::new(&out.join("native-ballistic-arc.gif"), 5)?;
        for k in 0..64 {
            let (yaw, pitch) = aim_angles(Vec3::new(0.0, 0.02, -1.0).normalize());
            let f = InputFrame {
                brake: 255,
                buttons: if k % 6 == 0 { BUTTON_FIRE } else { 0 },
                aim_yaw: yaw,
                aim_pitch: pitch,
                aim_range: InputFrame::encode_aim_range(120.0),
                ..Default::default()
            };
            d.app.world.insert_resource(CurrentInputs(vec![f]));
            let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
            if k % 2 == 0 {
                g_arc.push(&img)?;
            }
        }
        drop(g_arc);
        println!("wrote {}", out.join("native-ballistic-arc.gif").display());
    }

    // 3. Hollow drone lock: red reticle, world-space nameplate, damage numbers.
    {
        let mut d = Demo::new(&mut r, "test.hollow.gunfight", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        // Advance until drones are well in front of the pickup.
        for _ in 0..120 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        let mut g_lock = GifOut::new(&out.join("native-enemy-lock.gif"), 5)?;
        for k in 0..90 {
            // Point the chase camera's reticle directly onto the nearest living
            // Hollow drone so the client aim ray locks onto it (red reticle +
            // world-space nameplate) and gunfire pops staggered damage numbers.
            let target_pos = {
                let views = fate_game::aim::enemy_views(&d.app.world);
                views
                    .into_iter()
                    .filter(|v| v.hp > 0.0)
                    .min_by(|a, b| a.pos.length_squared().total_cmp(&b.pos.length_squared()))
                    .map(|v| v.pos)
            };
            if let Some(tp) = target_pos
                && let Some(p) = d.app.world.get_resource::<fate_game::physics::Physics>()
                && let Some(vs) = d.app.world.get_resource::<fate_game::vehicle::Vehicles>()
                && let Some(v) = vs.0.first()
                && p.world.body_exists(v.assembly.root)
            {
                let st = p.world.body_state(v.assembly.root);
                let mut fwd = st.rot * Vec3::NEG_Z;
                fwd.y = 0.0;
                let fwd = fwd.try_normalize().unwrap_or(Vec3::NEG_Z);
                let right = fwd.cross(Vec3::Y);
                let rel = tp - st.pos;
                let ahead = rel.dot(fwd).max(4.0);
                d.chase.look_ahead = ahead;
                d.chase.side = rel.dot(right).clamp(-4.0, 4.0);
                d.chase.look_up = (rel.y + 0.5).clamp(0.4, 4.0);

                let cfg = fate_game::aim::AimConfig::builtin();
                let (yaw, pitch, range) = cfg.encode_aim_input(st.pos, st.rot, tp + Vec3::Y * 0.5);
                let f = InputFrame {
                    brake: 255,
                    buttons: BUTTON_FIRE,
                    aim_yaw: yaw,
                    aim_pitch: pitch,
                    aim_range: range,
                    ..Default::default()
                };
                d.app.world.insert_resource(CurrentInputs(vec![f]));
            }
            let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
            if k % 2 == 0 {
                g_lock.push(&img)?;
            }
        }
        drop(g_lock);
        println!("wrote {}", out.join("native-enemy-lock.gif").display());
    }

    // 4. Exact 1:1 crops at 1920 x 1080 (no downscaling) of every reticle state
    // and of the nameplate + damage numbers, over both sky and ground.
    {
        let mut r1080 = new_renderer_sized(1920, 1080)?;
        let mut ui1080 = new_ui(&mut r1080);
        let mut d = Demo::new(&mut r1080, "test.hollow.gunfight", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        for _ in 0..10 {
            let _ = render_with_hud(&mut r1080, &mut ui1080, &mut d, dt);
        }
        let states = ["idle", "lock", "reload", "overheat", "oor", "nameplate"];
        for (bg, look_up, look_ahead) in [("sky", 8.0f32, 14.0f32), ("ground", 0.0f32, 12.0f32)] {
            d.chase.look_up = look_up;
            d.chase.look_ahead = look_ahead;
            for _ in 0..45 {
                let _ = render_with_hud(&mut r1080, &mut ui1080, &mut d, dt);
            }
            for st in states {
                ui1080.reticle_preview = Some(format!("reticle_{st}_{bg}"));
                let img = render_with_hud(&mut r1080, &mut ui1080, &mut d, dt);
                let (cw, ch) = if st == "nameplate" {
                    (320, 220)
                } else {
                    (200, 200)
                };
                let cx = (1920 - cw) / 2;
                let cy = if st == "nameplate" {
                    1080 / 2 - 130
                } else {
                    (1080 - ch) / 2
                };
                let crop = crop_1to1(&img, cx, cy, cw, ch);
                let path = out.join(format!("native-crop-{st}-{bg}.png"));
                crate::save_png(&path, &crop)?;
                println!("wrote {}", path.display());
            }
        }
        ui1080.reticle_preview = None;
    }

    Ok(())
}

/// The nearest living Hollow drone to the player's vehicle, and the
/// vehicle's pose.
fn nearest_drone(d: &Demo) -> Option<(Vec3, Vec3, Quat)> {
    let p = d.app.world.get_resource::<fate_game::physics::Physics>()?;
    let v = d
        .app
        .world
        .get_resource::<fate_game::vehicle::Vehicles>()?
        .0
        .first()?;
    if !p.world.body_exists(v.assembly.root) {
        return None;
    }
    let st = p.world.body_state(v.assembly.root);
    let tp = fate_game::aim::enemy_views(&d.app.world)
        .into_iter()
        .filter(|e| e.hp > 0.0)
        .min_by(|a, b| {
            a.pos
                .distance_squared(st.pos)
                .total_cmp(&b.pos.distance_squared(st.pos))
        })?
        .pos;
    Some((tp, st.pos, st.rot))
}

/// `--camera-aim-capture <dir>` (FATE-158): for every camera mode the
/// camera key cycles through, a driving-height still before and after the
/// mode's aim framing (`native-<mode>-before.png`, `-after.png`) and a GIF
/// of the mode locking onto a Hollow drone and firing
/// (`native-<mode>-lock.gif`). The chase view's framing is unchanged since
/// FATE-143, so its before and after are the same frame.
pub fn run_modes(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let dt = fate_core::DT_F64;
    let mut r = new_renderer()?;
    let mut ui = new_ui(&mut r);
    for mode in crate::demo::CameraMode::ALL {
        let name = format!("{mode:?}").to_lowercase();
        let mut d = Demo::new(&mut r, "test.hollow.gunfight", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        for _ in 0..30 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        if mode == crate::demo::CameraMode::Orbit {
            // Before: the orbit view as it was, looking at the vehicle.
            d.toggle_camera();
            d.orbit_framed = false;
            for _ in 0..30 {
                let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
            }
        }
        let before = render_with_hud(&mut r, &mut ui, &mut d, dt);
        d.orbit_framed = d.mode == crate::demo::CameraMode::Orbit;
        for _ in 0..30 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        let after = render_with_hud(&mut r, &mut ui, &mut d, dt);
        for (tag, img) in [("before", &before), ("after", &after)] {
            let path = out.join(format!("native-{name}-{tag}.png"));
            crate::save_png(&path, img)?;
            println!("wrote {}", path.display());
        }
        // Let the drones come in front, then aim at the nearest one the way
        // the player would in this view and fire.
        for _ in 0..90 {
            let _ = render_with_hud(&mut r, &mut ui, &mut d, dt);
        }
        let mut gif = GifOut::new(&out.join(format!("native-{name}-lock.gif")), 5)?;
        let mut locked = 0;
        for k in 0..120 {
            if let Some((tp, pos, rot)) = nearest_drone(&d) {
                let rel = tp - pos;
                match mode {
                    crate::demo::CameraMode::Chase => {
                        // Steering the reticle as FATE-143's capture does.
                        let fwd = Vec3::new((rot * Vec3::NEG_Z).x, 0.0, (rot * Vec3::NEG_Z).z)
                            .try_normalize()
                            .unwrap_or(Vec3::NEG_Z);
                        let right = fwd.cross(Vec3::Y);
                        d.chase.look_ahead = rel.dot(fwd).max(4.0);
                        d.chase.side = rel.dot(right).clamp(-4.0, 4.0);
                        d.chase.look_up = (rel.y + 0.5).clamp(0.4, 4.0);
                    }
                    crate::demo::CameraMode::Orbit => {
                        // Turn the orbit towards the drone and pick the pitch
                        // that puts the reticle on it (the player's drag).
                        d.orbit.yaw = (-rel.x).atan2(-rel.z);
                        let (lo, hi) = crate::demo::orbit_rig().orbit_pitch_range();
                        let (body, _) = d.own_body(pos, 1.0);
                        let miss = |pitch: f32| {
                            let mut chase = d.chase;
                            let orbit = fate_render::OrbitCamera { pitch, ..d.orbit };
                            let c =
                                crate::demo::play_camera(mode, &mut chase, &orbit, &body, rot, 0.0);
                            let dir = (c.target - c.eye).normalize_or_zero();
                            let v = tp - c.eye;
                            (v - dir * v.dot(dir)).length()
                        };
                        d.orbit.pitch = (0..=120)
                            .map(|i| lo + (hi - lo) * i as f32 / 120.0)
                            .min_by(|a, b| miss(*a).total_cmp(&miss(*b)))
                            .unwrap_or(d.orbit.pitch);
                    }
                }
                let cfg = fate_game::aim::AimConfig::builtin();
                let (yaw, pitch, range) = cfg.encode_aim_input(pos, rot, tp + Vec3::Y * 0.5);
                let f = InputFrame {
                    brake: 255,
                    buttons: BUTTON_FIRE,
                    aim_yaw: yaw,
                    aim_pitch: pitch,
                    aim_range: range,
                    ..Default::default()
                };
                d.app.world.insert_resource(CurrentInputs(vec![f]));
            }
            let img = render_with_hud(&mut r, &mut ui, &mut d, dt);
            if d.aim_locked() {
                locked += 1;
            }
            if k % 2 == 0 {
                gif.push(&img)?;
            }
        }
        drop(gif);
        println!(
            "wrote {} (locked {locked} of 120 frames)",
            out.join(format!("native-{name}-lock.gif")).display()
        );
    }
    Ok(())
}
