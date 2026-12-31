//! The aim ray, enemy nameplates and floating damage numbers (FATE-143).

use super::*;

/// Client-side aim ray, enemy lock/nameplate linger and world-anchored damage
/// number tracker (FATE-143). Never mutates simulation state.
#[derive(Default)]
pub(super) struct AimHudTracker {
    pub(super) aim_point: fate_core::Vec3,
    pub(super) aim_target: Option<fate_game::aim::AimTarget>,
    pub(super) last_cam: Option<Camera>,
    pub(super) last_aspect: f32,
    pub(super) time_s: f32,
    pub(super) tracked: std::collections::BTreeMap<Entity, TrackedEnemy>,
    pub(super) hits: Vec<FloatingHit>,
    pub(super) hit_seq: u32,
    pub(super) last_hit_tick: u32,
}

pub(super) struct TrackedEnemy {
    pub(super) name: String,
    pub(super) hp: f32,
    pub(super) max_hp: f32,
    pub(super) tier: u8,
    pub(super) elite: bool,
    pub(super) boss: bool,
    pub(super) pos: fate_core::Vec3,
    pub(super) top_y: f32,
    pub(super) linger_s: f32,
    pub(super) killed_age: Option<f32>,
}

pub(super) struct FloatingHit {
    pub(super) pos: fate_core::Vec3,
    pub(super) value: u32,
    pub(super) crit: bool,
    pub(super) age: f32,
    pub(super) drift_x: f32,
}

impl AimHudTracker {
    pub(super) fn project(cam: &Camera, aspect: f32, pos: fate_core::Vec3) -> Option<(f32, f32)> {
        let vp = cam.view_proj(aspect);
        let c = vp * pos.extend(1.0);
        if c.w <= 0.01 {
            return None;
        }
        let ndc = c.truncate() / c.w;
        if ndc.x < -1.15 || ndc.x > 1.15 || ndc.y < -1.15 || ndc.y > 1.15 {
            return None;
        }
        Some((0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y))
    }

    pub(super) fn update(
        &mut self,
        world: &World,
        cam: &Camera,
        aspect: f32,
        dt: f32,
        player_vehicle: Option<Entity>,
    ) {
        let cfg = fate_game::aim::AimConfig::builtin();
        self.time_s += dt;
        self.last_cam = Some(*cam);
        self.last_aspect = aspect;

        let dir = (cam.target - cam.eye).normalize_or_zero();
        let mut excluded = Vec::new();
        if let Some(ve) = player_vehicle {
            excluded.push(ve);
        }
        let mut hit = fate_game::aim::cast_aim_ray(world, cam.eye, dir, cfg.aim_max_m, &excluded);

        // Client-side Sync aim-assist preview so lock/reticle follows the
        // deterministic sim snap when the alien has Sync chips.
        if !matches!(hit.target, fate_game::aim::AimTarget::Enemy(_))
            && let (Some(p), Some(aliens)) = (
                world.get_resource::<fate_game::physics::Physics>(),
                world.get_resource::<fate_game::ability_systems::Aliens>(),
            )
            && let Some(alien) = aliens.0.get(&0)
        {
            let cone = fate_game::ability_systems::sync_aim_cone_rad(&alien.totals);
            if cone > 0.0 {
                let mut living = Vec::new();
                for arch in world.archetypes().iter() {
                    for ae in arch.entities() {
                        let e = ae.id();
                        if let Some(hb) = world.get::<fate_game::weapons::Hitbox>(e)
                            && world
                                .get::<fate_game::ai::Drone>(e)
                                .is_none_or(|d| d.hp > 0.0)
                        {
                            living.push((e, hb));
                        }
                    }
                }
                if let Some((snapped, e)) = fate_game::aim::apply_sync_aim_assist(
                    p,
                    cam.eye,
                    dir,
                    cfg.aim_max_m,
                    cone,
                    living.into_iter(),
                ) {
                    hit.point = snapped;
                    hit.distance = snapped.distance(cam.eye);
                    hit.target = fate_game::aim::AimTarget::Enemy(e);
                }
            }
        }
        self.aim_point = hit.point;
        self.aim_target = Some(hit.target);

        for h in &mut self.hits {
            h.age += dt;
        }
        self.hits.retain(|h| h.age < cfg.hit_fade_s);

        let mut max_tick = self.last_hit_tick;
        let mut damaged_enemies: Vec<Entity> = Vec::new();
        if let Some(msgs) =
            world.get_resource::<bevy_ecs::message::Messages<fate_game::weapons::TargetHit>>()
        {
            for ev in msgs.iter_current_update_messages() {
                if ev.tick <= self.last_hit_tick {
                    continue;
                }
                max_tick = max_tick.max(ev.tick);
                damaged_enemies.push(ev.target);
                self.push_hit(ev.pos, ev.damage, false);
            }
        }
        if let Some(msgs) =
            world.get_resource::<bevy_ecs::message::Messages<fate_game::weapons::HitEvent>>()
        {
            for ev in msgs.iter_current_update_messages() {
                if ev.tick <= self.last_hit_tick {
                    continue;
                }
                max_tick = max_tick.max(ev.tick);
                self.push_hit(ev.pos, ev.damage, ev.damage >= 35.0);
            }
        }
        self.last_hit_tick = max_tick;

        let views = fate_game::aim::enemy_views(world);
        let locked_enemy = match hit.target {
            fate_game::aim::AimTarget::Enemy(e) => Some(e),
            _ => None,
        };
        let mut alive_set = std::collections::HashSet::new();
        for v in views {
            if v.hp > 0.0 {
                alive_set.insert(v.entity);
            }
            let is_locked = locked_enemy == Some(v.entity);
            let was_hit = damaged_enemies.contains(&v.entity);
            if is_locked || was_hit || self.tracked.contains_key(&v.entity) {
                let entry = self.tracked.entry(v.entity).or_insert(TrackedEnemy {
                    name: v.name.clone(),
                    hp: v.hp,
                    max_hp: v.max_hp,
                    tier: v.tier,
                    elite: v.elite,
                    boss: v.boss,
                    pos: v.pos,
                    top_y: v.top_y,
                    linger_s: cfg.lock_linger_s,
                    killed_age: None,
                });
                entry.hp = v.hp;
                entry.max_hp = v.max_hp;
                entry.pos = v.pos;
                entry.top_y = v.top_y;
                if is_locked || was_hit {
                    entry.linger_s = cfg.lock_linger_s;
                }
                if v.hp <= 0.0 && entry.killed_age.is_none() {
                    entry.killed_age = Some(0.0);
                }
            }
        }
        self.tracked.retain(|e, tr| {
            if !alive_set.contains(e) && tr.killed_age.is_none() {
                tr.hp = 0.0;
                tr.killed_age = Some(0.0);
            }
            if let Some(ka) = tr.killed_age.as_mut() {
                *ka += dt;
                *ka < cfg.kill_fade_s
            } else {
                if locked_enemy != Some(*e) {
                    tr.linger_s -= dt;
                }
                tr.linger_s > 0.0
            }
        });
    }

    pub(super) fn push_hit(&mut self, pos: fate_core::Vec3, damage: f32, crit: bool) {
        let value = damage.round().max(1.0) as u32;
        const OFFSETS: [f32; 6] = [-0.022, 0.022, -0.012, 0.012, -0.032, 0.032];
        let drift_x = OFFSETS[(self.hit_seq as usize) % OFFSETS.len()];
        self.hit_seq = self.hit_seq.wrapping_add(1);
        self.hits.push(FloatingHit {
            pos,
            value,
            crit,
            age: 0.0,
            drift_x,
        });
        if self.hits.len() > 32 {
            self.hits.remove(0);
        }
    }
}

impl Demo {
    /// Whether the aim ray rests on an enemy (the reticle's lock).
    pub fn aim_locked(&self) -> bool {
        matches!(
            self.aim_hud.aim_target,
            Some(fate_game::aim::AimTarget::Enemy(_))
        )
    }
}
