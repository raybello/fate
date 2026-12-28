//! `test.weapons.mg` (FATE-49, spec 07a §10): a pickup with a Heavy light
//! machine gun on its hood mount fires at a pickup parked broadside 25 m
//! ahead until it is wrecked. The near door (sheet steel) shields the frame
//! behind it: the door takes the hits until it breaks off, then the frame.
//!
//! | Tick | Step |
//! | --- | --- |
//! | 0–59 | both settle on flat asphalt |
//! | 60– | the shooter holds fire, aiming at the target's near door |
//!
//! [`MgProbe`] records every hit on the target by part kind, the first tick
//! each kind took damage, the wreck, and the rounds fired.

use std::collections::BTreeMap;

use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::Isometry;
use fate_sim::vehicle::{MountDef, PartKind, Surface};

use super::pickup_tests::fixed_box;
use super::{PICKUP, Scenario};
use crate::content;
use crate::damage::{self, VehicleWrecked};
use crate::garage;
use crate::physics::{self, PhysicsStep};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::weapons::{self, Armaments, BUTTON_FIRE, HitEvent, Team, WeaponControl};

/// The weapon on the shooter's hood mount.
pub const MG_PART: &str = "weapon.mg_light_heavy";
/// The target's distance ahead of the shooter, m.
pub const TARGET_AT: f32 = 25.0;
/// The tick the shooter opens fire.
pub const FIRE_FROM: u32 = 60;

/// What the run measured.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct MgProbe {
    /// Hits on the target in order: (tick, part index, part kind, part id,
    /// damage).
    pub hits: Vec<(u32, usize, PartKind, String, f32)>,
    /// The first tick each part kind was hit.
    pub first_hit: BTreeMap<String, u32>,
    /// Damage dealt by kind.
    pub damage_by_kind: BTreeMap<String, f32>,
    /// The tick the target was wrecked.
    pub wrecked_tick: Option<u32>,
    /// Rounds the shooter fired.
    pub rounds_fired: u32,
    /// Hits on anything but the target (should stay empty).
    pub stray_hits: u32,
}

/// A pickup with `MG_PART` on its hood mount.
pub fn armed_pickup() -> fate_sim::vehicle::VehicleDef {
    let mut def = content::vehicle(PICKUP).expect("embedded vehicle");
    def.mounts.push(MountDef {
        anchor: "ANCHOR_mount_hood".into(),
        part: MG_PART.into(),
        suffix: String::new(),
        mirror: false,
        node: None,
    });
    def
}

fn probe(
    vehicles: Res<Vehicles>,
    armaments: Res<Armaments>,
    mut hits: MessageReader<HitEvent>,
    mut wrecks: MessageReader<VehicleWrecked>,
    mut out: ResMut<MgProbe>,
) {
    let (Some(shooter), Some(target)) = (vehicles.0.first(), vehicles.0.get(1)) else {
        return;
    };
    for h in hits.read() {
        if h.target_vehicle != target.entity {
            out.stray_hits += 1;
            continue;
        }
        let part = &target.assembly.parts[h.part];
        let kind = format!("{:?}", part.kind);
        out.first_hit.entry(kind.clone()).or_insert(h.tick);
        *out.damage_by_kind.entry(kind).or_default() += h.damage;
        out.hits
            .push((h.tick, h.part, part.kind, part.part_id.clone(), h.damage));
    }
    for w in wrecks.read() {
        if w.vehicle == target.entity && out.wrecked_tick.is_none() {
            out.wrecked_tick = Some(w.tick);
        }
    }
    out.rounds_fired = armaments
        .0
        .get(&shooter.entity)
        .map_or(0, |a| a.mounts.iter().map(|m| m.fired).sum());
}

/// See the module docs.
#[derive(Default)]
pub struct TestWeaponsMg;

impl TestWeaponsMg {
    /// The aim: from the muzzle (about 1.74 m up and 2.4 m ahead of the
    /// shooter's origin, from the Heavy MG's anchors on the hood mount) to
    /// the middle of the target's near door (1.03 m up, 24.0 m ahead). A
    /// fixed angle, so no libm call in the script.
    fn aim() -> (i16, i16) {
        // atan2(1.03 − 1.74, 24.0 − 2.4) ≈ −1.88° → −343 of 65536.
        (0, -343)
    }
}

impl Scenario for TestWeaponsMg {
    fn id(&self) -> &'static str {
        "test.weapons.mg"
    }
    fn description(&self) -> &'static str {
        "a Heavy light MG on a pickup's hood fires at a parked pickup until it is wrecked (FATE-49)"
    }
    fn default_ticks(&self) -> u32 {
        2400
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        damage::install(app);
        weapons::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(30.0, 0.5, 40.0),
            Vec3::new(0.0, -0.5, -12.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = garage::library();
        let shooter = vehicle::spawn_vehicle(
            app,
            &armed_pickup(),
            lib,
            Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
        )
        .expect("assemble the armed pickup");
        app.world
            .entity_mut(shooter)
            .insert((DriverInput(0), WeaponControl::default(), Team(0)));
        // Parked broadside, its right side to the shooter: a quarter turn
        // about Y (exact quaternion constants, no libm).
        let target = vehicle::spawn_vehicle(
            app,
            &content::vehicle(PICKUP).expect("embedded vehicle"),
            lib,
            Isometry {
                pos: Vec3::new(0.0, 0.02, -TARGET_AT),
                rot: Quat::from_xyzw(
                    0.0,
                    std::f32::consts::FRAC_1_SQRT_2,
                    0.0,
                    std::f32::consts::FRAC_1_SQRT_2,
                ),
            },
        )
        .expect("assemble the target");
        app.world.entity_mut(target).insert(Team(1));
        app.world.init_resource::<MgProbe>();
        app.world.init_resource::<CurrentInputs>();
        app.fixed.add_systems(
            probe
                .after(PhysicsStep)
                .after(weapons::WeaponsStep)
                .in_set(FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let (aim_yaw, aim_pitch) = Self::aim();
        let fire = if tick.0 >= FIRE_FROM { BUTTON_FIRE } else { 0 };
        vec![InputFrame {
            brake: 255,
            buttons: vehicle::BUTTON_HANDBRAKE | fire,
            aim_yaw,
            aim_pitch,
            ..Default::default()
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(TestWeaponsMg),
    ]
}
