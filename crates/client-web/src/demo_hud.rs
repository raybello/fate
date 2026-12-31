//! The HUD's state, read from the scene: weapons, map, activity, mission and
//! cue overlays.

use super::*;

/// A HUD weapon slot from a fitted weapon's live state (FATE-49).
pub(super) fn weapon_slot(
    label: &str,
    w: &fate_game::weapons::Mount,
    s: &fate_game::weapons::SharedStats,
    rarity: String,
) -> fate_ui::hud::WeaponSlot {
    let name = match w.profile.archetype.as_str() {
        "mg.rapid" => "Rapid MG",
        "mg.balanced" => "Balanced MG",
        "mg.heavy" => "Heavy MG",
        other => other,
    };
    fate_ui::hud::WeaponSlot {
        label: label.to_string(),
        icon: "weapon.mg_light".into(),
        name: name.to_string(),
        mag: w.rounds,
        reserve: 0,
        rarity,
        capacity: w.profile.magazine,
        heat: (w.heat / s.heat_capacity.max(1e-3)).clamp(0.0, 1.0),
        cool_wait: if s.cool_delay_s > 0.0 {
            (1.0 - w.idle_s / s.cool_delay_s).clamp(0.0, 1.0)
        } else {
            0.0
        },
        lock: if s.overheat_lock_s > 0.0 {
            (w.lock_left / s.overheat_lock_s).clamp(0.0, 1.0)
        } else {
            0.0
        },
        reload: (w.reload_left > 0.0 && w.profile.reload_s > 0.0)
            .then(|| (1.0 - w.reload_left / w.profile.reload_s).clamp(0.0, 1.0)),
    }
}

impl Demo {
    /// The seed of this scene's generated world, for the map's terrain
    /// chart (FATE-146): scenes on the solo map (with a camp site) only.
    pub fn map_seed(&self) -> Option<u64> {
        let w = &self.app.world;
        w.get_resource::<fate_game::settlement::CampSite>()?;
        w.get_resource::<fate_game::terrain::Terrain>()
            .map(|t| t.world.seed)
    }

    /// What the map screen shows (FATE-146), in absolute metres: the
    /// objective, the sites, and the player's vehicle with its heading.
    /// Read only. No terrain: the client charts it ([`map_view::Chart`]).
    pub fn map_view(&self) -> fate_ui::map::MapView {
        use fate_ui::map::{MapView, Marker, MarkerKind};
        let origin = self
            .app
            .world
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let to_abs = |v: fate_core::Vec3| v + origin.0.as_vec3() * fate_core::CHUNK_SIZE;
        let mut markers = Vec::new();
        let mut objective = None;
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        if let Some(m) = mission::hud(&self.app.world, alpha) {
            objective = m.objective.clone().map(|o| (m.name.clone(), o));
            if let Some(at) = m.waypoint {
                let p = to_abs(at);
                markers.push(Marker {
                    kind: MarkerKind::Objective,
                    x: p.x,
                    z: p.z,
                });
            }
        }
        markers.extend(map_view::sites(&self.app.world));
        let player = self
            .focus
            .and_then(|e| self.app.world.get::<Transform>(e))
            .map(|t| {
                let f = t.rot * fate_core::Vec3::NEG_Z;
                let p = to_abs(t.pos);
                (p.x, p.z, f.x.atan2(-f.z))
            });
        MapView {
            markers,
            player,
            objective,
            ..Default::default()
        }
    }

    /// The activity HUD for this frame (FATE-62, FATE-63), in a networked
    /// match once the server has sent its activity record.
    pub fn activity_hud(
        &self,
        time: f32,
        board_open: bool,
    ) -> Option<fate_ui::activity::ActivityHud> {
        let net = self.net.as_ref()?;
        let state = net.play.activity().state()?;
        Some(activity_view::activity_hud(
            state,
            net.play.overlay().slot,
            net.play.overlay().server_tick,
            time,
            board_open,
        ))
    }

    /// The HUD for this frame (FATE-38): vehicle readouts and part health
    /// from the game; Phase 2 systems (weapons, abilities, enemies) show
    /// empty slots until they exist.
    pub fn hud(&self) -> fate_ui::hud::HudState {
        use fate_ui::hud::{AbilitySlot, HudState, PartBar, WeaponSlot};
        let mut h = HudState {
            radar_range: 120.0,
            integrity: 1.0,
            shield: 0.0,
            abilities: [
                AbilitySlot {
                    icon: "ability.pulse".into(),
                    name: "Pulse".into(),
                    charge: 0.0,
                },
                AbilitySlot {
                    icon: "ability.surge".into(),
                    name: "Surge".into(),
                    charge: 0.0,
                },
                AbilitySlot {
                    icon: "ability.possession".into(),
                    name: "Possession".into(),
                    charge: 1.0,
                },
            ],
            // The current vehicle's weapon mounts (FATE-109), filled in below.
            weapons: Vec::new(),
            // Only a mission has an objective (set below); test scenes show
            // none (QA finding, FATE-53).
            objective: None,
            ..Default::default()
        };
        if let Some(e) = self.focus
            && let Some(t) = self.app.world.get::<Transform>(e)
        {
            let f = t.rot * fate_core::Vec3::NEG_Z;
            h.heading = f.x.atan2(-f.z);
        }
        h.speed_kmh = self.forward_speed() * 3.6;
        // The alien's ability bar (FATE-51): cooldowns, dash charges and the
        // Super meter, from the player's alien and the vehicle's cell.
        if let Some(alien) = self
            .app
            .world
            .get_resource::<fate_game::ability_systems::Aliens>()
            .and_then(|a| a.0.get(&0))
        {
            let cell = self.vehicle().and_then(fate_game::ability_systems::cell_of);
            let tick = self.app.world.resource::<fate_core::Tick>().0 as u64;
            let (pulse, surge, meter) = fate_game::ability_systems::hud_charges(alien, cell, tick);
            h.abilities[0].charge = pulse;
            h.abilities[1].charge = surge;
            h.super_charge = meter;
        }
        // Only the mounts this vehicle has, labelled as in its file, each
        // with its weapon's live state (FATE-49) when one is fitted.
        let v = self.vehicle_index();
        let entity = self.vehicle().map(|e| e.entity);
        let arm = entity.and_then(|e| {
            self.app
                .world
                .get_resource::<fate_game::weapons::Armaments>()
                .and_then(|a| a.0.get(&e).cloned())
        });
        let shared = fate_game::weapons::WeaponsConfig::builtin().weapons.shared;
        let fitted_items = entity
            .and_then(|e| self.app.world.get::<fate_game::garage::Fitted>(e))
            .map(|f| f.0.clone())
            .unwrap_or_default();
        h.weapons = fate_game::garage::weapon_mounts(&self.app.world, v)
            .into_iter()
            .map(|m| {
                let live = arm
                    .as_ref()
                    .and_then(|a| a.mounts.iter().find(|x| x.anchor == m.anchor));
                let rarity = fitted_items
                    .get(&m.anchor)
                    .map_or("Common".to_string(), |i| format!("{:?}", i.rarity));
                match (live, &m.fitted) {
                    (Some(w), _) => weapon_slot(&m.label, w, &shared, rarity),
                    (None, Some(f)) => WeaponSlot {
                        label: m.label,
                        icon: "part.weapon_mount".into(),
                        name: fate_ui::garage::part_name(&f.part_id),
                        rarity,
                        ..Default::default()
                    },
                    (None, None) => WeaponSlot {
                        label: m.label,
                        name: "Empty".into(),
                        rarity: "Common".into(),
                        ..Default::default()
                    },
                }
            })
            .collect();
        h.active_weapon = arm.as_ref().map_or(0, |a| {
            // The HUD lists every mount; the armament only the fitted ones.
            a.mounts.get(a.active).map_or(0, |w| {
                h.weapons
                    .iter()
                    .position(|s| s.label == w.label)
                    .unwrap_or(0)
            })
        });
        // In a machine (the excavator, a pump, the crane's yard machines) the
        // weapon block is the machine's: none, so it hides (FATE-53 QA,
        // finding 7). The home vehicle's mounts come back on the jump home.
        if self.in_machine() {
            h.weapons.clear();
            h.active_weapon = 0;
        }
        if let Some(v) = self.vehicle() {
            let tel = &v.drive_telemetry;
            h.rpm = tel.rpm;
            h.gear = tel.gear;
            h.limp = tel.limp;
            // Full at the heat sustained rated power settles at (finding 10).
            h.heat = tel.heat_frac;
            h.cell_empty = tel.empty;
            if let Some((def, _)) = &v.drivetrain {
                h.rpm_max = def.engine.redline_rpm;
                h.charge = tel.charge_frac;
                h.charge_kwh = tel.charge_kwh;
            }
            // The range estimate and charging (FATE-97).
            if let Some(r) = self
                .app
                .world
                .get_resource::<fate_game::power::PowerState>()
                .and_then(|rs| rs.readout(v.entity))
            {
                h.range_km = r.range_km(tel.charge_kwh);
                h.charging = r.charging_kw > 0.0;
            }
            // The vehicle's model: its frame's glb (the HUD draws its
            // silhouette).
            let model = v
                .assembly
                .parts
                .first()
                .and_then(|p| p.visual.as_ref())
                .map(|(path, _)| path.clone());
            h.silhouette_model.clone_from(&model);
            let mut parts = Vec::new();
            let (mut sum, mut max) = (0.0, 0.0);
            for e in &v.parts {
                let (Some(hp), Some(slot)) = (
                    self.app.world.get::<fate_game::vehicle::PartHealth>(*e),
                    self.app.world.get::<fate_game::vehicle::PartSlot>(*e),
                ) else {
                    continue;
                };
                sum += hp.current.max(0.0);
                max += hp.max;
                let frac = (hp.current / hp.max.max(1.0)).clamp(0.0, 1.0);
                // The silhouette paints parts by their model node, from the
                // current vehicle's own mask (`tools/blender/topdown_all.sh`),
                // so only nodes of its model count.
                if let Some((path, node)) = v
                    .assembly
                    .parts
                    .get(slot.index)
                    .and_then(|p| p.visual.as_ref())
                    && Some(path) == model.as_ref()
                {
                    h.part_nodes.push((node.clone(), frac));
                }
                // One segment per visible part: skip the hidden internals.
                let kind = slot.part_id.split('.').next().unwrap_or("");
                if matches!(kind, "frame" | "panel" | "tire" | "bed" | "engine") {
                    let name = slot
                        .part_id
                        .rsplit('.')
                        .next()
                        .unwrap_or(&slot.part_id)
                        .replace('_', " ");
                    parts.push(PartBar {
                        name,
                        frac: (hp.current / hp.max.max(1.0)).clamp(0.0, 1.0),
                    });
                }
            }
            h.parts = parts;
            h.integrity = if max > 0.0 { sum / max } else { 1.0 };
        }
        self.site_blips(&mut h);
        self.mission_hud(&mut h);
        self.cue_hud(&mut h);
        self.crane_hud(&mut h);
        // Active weapon reticle, enemy lock/nameplates and floating damage
        // numbers (FATE-143).
        let aim_cfg = fate_game::aim::AimConfig::builtin();
        let locked = matches!(
            self.aim_hud.aim_target,
            Some(fate_game::aim::AimTarget::Enemy(_))
        );
        let flying_spark = self
            .app
            .world
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
            .is_some();
        let active_mount = arm.as_ref().and_then(|a| a.mounts.get(a.active));
        let barrel_at = active_mount.and_then(|m| {
            let cam = self.aim_hud.last_cam.as_ref()?;
            let dist = self
                .aim_hud
                .aim_point
                .distance(m.muzzle_world)
                .clamp(5.0, aim_cfg.aim_max_m);
            AimHudTracker::project(
                cam,
                self.aim_hud.last_aspect,
                m.muzzle_world + m.barrel_dir * dist,
            )
        });
        h.reticle = if flying_spark {
            fate_ui::reticle::ReticleState {
                id: "possess".into(),
                locked,
                time_s: self.aim_hud.time_s,
                ..Default::default()
            }
        } else if let Some(m) = active_mount {
            let reload = (m.reload_left > 0.0 && m.profile.reload_s > 0.0)
                .then(|| (1.0 - m.reload_left / m.profile.reload_s).clamp(0.0, 1.0));
            let shortfall_frac =
                (m.shortfall_m > 0.0).then(|| (m.shortfall_m / aim_cfg.aim_max_m).clamp(0.0, 1.0));
            fate_ui::reticle::ReticleState {
                id: m.profile.reticle.clone(),
                spread_rad: m.profile.spread_rad(&shared),
                heat: (m.heat / shared.heat_capacity.max(1.0)).clamp(0.0, 1.0),
                reload,
                overheat_lock: m.lock_left > 0.0,
                locked,
                aligned: m.aligned,
                blocked: m.blocked,
                barrel_at,
                shortfall_frac,
                time_s: self.aim_hud.time_s,
            }
        } else {
            fate_ui::reticle::ReticleState {
                id: "mg_balanced".into(),
                locked,
                time_s: self.aim_hud.time_s,
                ..Default::default()
            }
        };
        if let Some(cam) = self.aim_hud.last_cam.as_ref() {
            let aspect = self.aim_hud.last_aspect;
            for tr in self.aim_hud.tracked.values() {
                // Bosses stay on the top-centre boss bar instead.
                if tr.boss {
                    continue;
                }
                let anchor = tr.pos + fate_core::Vec3::Y * tr.top_y;
                if let Some(at) = AimHudTracker::project(cam, aspect, anchor) {
                    let (alpha, killed) = match tr.killed_age {
                        Some(ka) => ((1.0 - ka / aim_cfg.kill_fade_s).clamp(0.0, 1.0), true),
                        None => (
                            (tr.linger_s / (aim_cfg.lock_linger_s * 0.4).max(0.2)).clamp(0.0, 1.0),
                            false,
                        ),
                    };
                    h.nameplates.push(fate_ui::hud::EnemyNameplate {
                        at,
                        name: tr.name.clone(),
                        frac: (tr.hp / tr.max_hp.max(1.0)).clamp(0.0, 1.0),
                        tier: tr.tier,
                        elite: tr.elite,
                        alpha,
                        killed,
                    });
                }
            }
            for fh in &self.aim_hud.hits {
                if let Some(at) = AimHudTracker::project(cam, aspect, fh.pos) {
                    h.hits.push(fate_ui::hud::HitNumber {
                        at,
                        value: fh.value,
                        crit: fh.crit,
                        age: fh.age,
                        drift_x: fh.drift_x,
                    });
                }
            }
        }
        h
    }

    /// The map's sites on the radar (FATE-146): the same markers, drawn
    /// small, for those within its range. Before the objective, so it
    /// draws on top.
    pub(super) fn site_blips(&self, h: &mut fate_ui::hud::HudState) {
        let w = &self.app.world;
        let Some(t) = self.focus.and_then(|e| w.get::<Transform>(e)) else {
            return;
        };
        let origin = w
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let me = t.pos + origin.0.as_vec3() * fate_core::CHUNK_SIZE;
        for m in map_view::sites(w) {
            let (dx, dz) = (m.x - me.x, m.z - me.z);
            if dx * dx + dz * dz <= h.radar_range * h.radar_range {
                h.blips.push(fate_ui::hud::Blip {
                    dx,
                    dz,
                    kind: fate_ui::hud::BlipKind::Site(m.kind),
                });
            }
        }
    }

    /// The crane's magnet prompt (FATE-125) while the player drives one:
    /// press E over a target to pick it up, hold E to drop what it holds.
    pub(super) fn crane_hud(&self, h: &mut fate_ui::hud::HudState) {
        let w = &self.app.world;
        let vi = self.vehicle_index();
        let Some(rig) = fate_game::crane::rigs(w)
            .into_iter()
            .find(|r| r.vehicle == vi)
        else {
            return;
        };
        let Some(o) = fate_game::crane::overlays(w)
            .into_iter()
            .find(|o| o.crane == rig.entity)
        else {
            return;
        };
        let rules = fate_game::crane::CraneRules::builtin();
        let (verb, target, progress, press) = if o.holding {
            let ticks = w
                .get_resource::<fate_game::crane::Magnets>()
                .and_then(|m| m.interact_ticks.get(&rig.entity).copied())
                .unwrap_or(0);
            let need = (rules.drop_hold_s * fate_core::TICK_HZ as f32).max(1.0);
            (
                "Drop",
                "The load on the magnet",
                (ticks as f32 / need).min(1.0),
                false,
            )
        } else if o.target.is_some() {
            ("Magnet", "The item under the magnet", 0.0, true)
        } else {
            return;
        };
        h.prompt = Some(fate_ui::hud::Prompt {
            verb: verb.into(),
            target: target.into(),
            button: "E".into(),
            progress,
            cooldown: 0.0,
            cooldown_frac: 0.0,
            press,
        });
    }

    /// Mission 1 on the HUD (FATE-37): the objective line, the waypoint,
    /// the craft and fit prompts, scavenge progress and the Possession
    /// slot until it is learned. Scenes without a mission keep the demo
    /// line.
    pub(super) fn mission_hud(&self, h: &mut fate_ui::hud::HudState) {
        let w = &self.app.world;
        if let Some(st) = w.get_resource::<fate_game::scavenge::ScavengeState>()
            && st.target.is_some()
            && st.held_ticks > 0
        {
            let need = fate_game::items::ScavengeRules::builtin()
                .hold_ticks()
                .max(1);
            h.scavenge = Some((st.held_ticks as f32 / need as f32).min(1.0));
        }
        let alpha = w.resource::<FrameTime>().alpha;
        let Some(m) = mission::hud(w, alpha) else {
            return;
        };
        h.objective = m.objective.clone().map(|o| (m.name.clone(), o));
        if let (Some(at), Some(e)) = (m.waypoint, self.focus)
            && let Some(t) = w.get::<Transform>(e)
        {
            let d = at - t.pos;
            h.waypoint = Some((d.x.atan2(-d.z), (d.x * d.x + d.z * d.z).sqrt()));
            h.blips.push(fate_ui::hud::Blip {
                dx: d.x,
                dz: d.z,
                kind: fate_ui::hud::BlipKind::Objective,
            });
        }
        if let Some((verb, progress)) = &m.action {
            h.prompt = Some(fate_ui::hud::Prompt {
                verb: match verb.as_str() {
                    "craft" => "Craft".into(),
                    "fit" => "Fit".into(),
                    v => v.to_string(),
                },
                target: match verb.as_str() {
                    "craft" => "All-terrain tyres (field toolkit)".into(),
                    _ => "All-terrain tyres".into(),
                },
                button: "E".into(),
                progress: *progress,
                cooldown: 0.0,
                cooldown_frac: 0.0,
                press: false,
            });
        }
        let learned = w
            .get_resource::<mission::MissionRun>()
            .is_some_and(|r| r.possession_allowed());
        h.abilities[2].charge = if learned { 1.0 } else { 0.0 };
    }

    /// The objective cues' markers and edge arrows (FATE-158), projected
    /// with the last drawn camera.
    pub(super) fn cue_hud(&self, h: &mut fate_ui::hud::HudState) {
        use fate_game::objective_cues::{CueConfig, CueKind};
        let (Some(cam), Some(player)) = (
            self.aim_hud.last_cam,
            self.focus
                .and_then(|e| self.app.world.get::<Transform>(e))
                .map(|t| t.pos),
        ) else {
            return;
        };
        let cfg = CueConfig::builtin();
        let aspect = self.aim_hud.last_aspect.max(0.1);
        let vp = cam.view_proj(aspect);
        let my = cfg.arrow.margin_px / 1080.0;
        let mx = my / aspect;
        for t in &self.cues.targets {
            let (marker, arrow) = (
                cfg.shows(t.kind, CueKind::Marker),
                cfg.shows(t.kind, CueKind::Arrow),
            );
            let dist = fate_core::Vec3::new(t.pos.x - player.x, 0.0, t.pos.z - player.z).length();
            if !(marker || arrow) {
                continue;
            }
            let crowd = cfg.crowd.kinds.contains(&t.kind);
            let alpha = if crowd { cfg.crowd.alpha(dist) } else { 1.0 };
            let stack_rows = crowd.then_some(cfg.crowd.stack_rows);
            let at = t.pos + fate_core::Vec3::Y * cfg.marker.lift_m;
            let c = vp * at.extend(1.0);
            let ndc = if c.w.abs() > 1e-4 {
                (c.x / c.w, c.y / c.w)
            } else {
                (0.0, 0.0)
            };
            let on = c.w > 0.0 && ndc.0.abs() <= 1.0 && ndc.1.abs() <= 1.0;
            if on {
                if !marker || dist < cfg.marker.hide_within_m {
                    continue;
                }
                h.cue_markers.push(fate_ui::hud::CueMarker {
                    at: (0.5 + 0.5 * ndc.0, 0.5 - 0.5 * ndc.1),
                    off_screen: None,
                    label: t.label.clone(),
                    dist_m: dist,
                    confirm: t.inside,
                    size_px: cfg.marker.size_px,
                    alpha,
                    stack_rows,
                });
            } else if arrow {
                // Towards the target on screen (flipped when it is behind).
                let s = if c.w > 0.0 { 1.0 } else { -1.0 };
                let (dx, dy) = (ndc.0 * s, -ndc.1 * s);
                let len = (dx * dx + dy * dy).sqrt().max(1e-4);
                let (dx, dy) = (dx / len, dy / len);
                let k = ((0.5 - mx) / dx.abs().max(1e-4)).min((0.5 - my) / dy.abs().max(1e-4));
                h.cue_markers.push(fate_ui::hud::CueMarker {
                    at: (0.5 + dx * k, 0.5 + dy * k),
                    off_screen: Some(dy.atan2(dx)),
                    label: t.label.clone(),
                    dist_m: dist,
                    confirm: t.inside,
                    size_px: cfg.arrow.size_px,
                    alpha,
                    stack_rows,
                });
            }
        }
    }
}

#[cfg(test)]
mod weapon_hud_tests {
    use super::*;
    use fate_game::weapons::{self, Mount, WeaponsConfig};

    fn mount() -> Mount {
        let cfg = WeaponsConfig::builtin();
        let profile = weapons::resolve(cfg, "mg.heavy", &[]).expect("profile");
        Mount {
            anchor: "ANCHOR_mount_hood".into(),
            label: "HOOD L".into(),
            size: fate_sim::vehicle::MountSize::Light,
            part: 0,
            rounds: 84,
            profile,
            yaw: 0.0,
            pitch: 0.0,
            pivot: fate_core::Vec3::ZERO,
            muzzle: fate_core::Vec3::ZERO,
            reload_left: 0.0,
            heat: 50.0,
            lock_left: 0.0,
            cooldown: 0.0,
            fired: 36,
            idle_s: 0.0,
            aligned: true,
            blocked: false,
            shortfall_m: 0.0,
            barrel_dir: fate_core::Vec3::NEG_Z,
            muzzle_world: fate_core::Vec3::ZERO,
        }
    }

    #[test]
    fn the_hud_slot_shows_rounds_heat_the_cooling_delay_the_lock_and_reload() {
        let s = WeaponsConfig::builtin().weapons.shared;
        let mut m = mount();
        let w = weapon_slot("HOOD L", &m, &s, "Rare".into());
        assert_eq!((w.mag, w.capacity), (84, m.profile.magazine));
        assert!((w.heat - 50.0 / s.heat_capacity).abs() < 1e-6);
        assert_eq!(w.cool_wait, 1.0, "just fired: the whole delay to wait");
        assert_eq!(w.name, "Heavy MG");
        assert!(w.reload.is_none() && w.lock == 0.0);
        // Half the delay waited, then cooling.
        m.idle_s = s.cool_delay_s * 0.5;
        assert!((weapon_slot("", &m, &s, String::new()).cool_wait - 0.5).abs() < 1e-5);
        m.idle_s = s.cool_delay_s * 2.0;
        assert_eq!(weapon_slot("", &m, &s, String::new()).cool_wait, 0.0);
        // Overheated: the lock drains from 1.
        m.lock_left = s.overheat_lock_s * 0.25;
        assert!((weapon_slot("", &m, &s, String::new()).lock - 0.25).abs() < 1e-5);
        // Reloading: progress from 0.
        m.lock_left = 0.0;
        m.reload_left = m.profile.reload_s * 0.75;
        let r = weapon_slot("", &m, &s, String::new())
            .reload
            .expect("reloading");
        assert!((r - 0.25).abs() < 1e-5);
    }

    #[test]
    fn a_turret_yaws_the_yoke_and_pitches_the_gun_about_their_pivots() {
        let pivot = fate_core::Vec3::new(0.0, 0.25, 0.0);
        let base = Turret {
            part: Entity::PLACEHOLDER,
            gun: false,
            frame_inv: Mat4::IDENTITY,
            node: Mat4::IDENTITY,
            pivot,
        };
        // Yaw a quarter turn right: the barrel's -Z turns to +X... as
        // fate_game::weapons turns its muzzle (Quat::from_rotation_y(-yaw)).
        let yoke = base.pose(std::f32::consts::FRAC_PI_2, 0.3);
        let fwd = yoke.transform_vector3(fate_core::Vec3::NEG_Z);
        let sim =
            fate_core::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2) * fate_core::Vec3::NEG_Z;
        assert!((fwd - sim).length() < 1e-5, "{fwd:?} vs {sim:?}");
        // The yoke ignores pitch; the gun pitches up about its hinge, which
        // stays put.
        let gun = Turret { gun: true, ..base };
        let g = gun.pose(0.0, 0.5);
        let up = g.transform_vector3(fate_core::Vec3::NEG_Z);
        assert!(up.y > 0.4, "{up:?}");
        assert!((g.transform_point3(pivot) - pivot).length() < 1e-5);
        assert!((yoke.transform_vector3(fate_core::Vec3::Y) - fate_core::Vec3::Y).length() < 1e-5);
    }
}
