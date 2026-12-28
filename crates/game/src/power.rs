//! The power cell in play (FATE-97, spec 07a §8): the rules from
//! `data/power.ron`, grid points that charge a vehicle standing at them,
//! the range estimate, and the charge each garage vehicle keeps. The drain
//! and limp mode run in the drivetrain ([`fate_sim::energy`]).

use std::collections::VecDeque;
use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, WorldOrigin, WorldPos};
use fate_sim::PhysicsWorld;
use fate_sim::energy::PowerRules;
use serde::Deserialize;

use crate::physics::Physics;
use crate::vehicle::Vehicles;

/// `data/power.ron`.
pub const POWER: (&str, &str) = ("data/power.ron", include_str!("../../../data/power.ron"));

/// Grid points.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridRules {
    /// Charging rate, kW.
    pub charge_kw: f32,
    /// The rate once the Power grid project is built, kW.
    pub upgraded_kw: f32,
    /// Charging range, m.
    pub radius_m: f32,
    /// Charging needs the vehicle slower than this, km/h.
    pub max_speed_kmh: f32,
}

/// `data/power.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerFile {
    /// Format version (1).
    pub version: u32,
    /// The cell: drain and limp mode.
    pub cell: PowerRules,
    /// Grid points.
    pub grid: GridRules,
    /// A derelict generator's one-time top-up, share of capacity.
    pub generator_topup: f32,
    /// The range estimate's averaging window, s.
    pub range_window_s: f32,
}

impl PowerFile {
    /// Parses and checks the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(text).map_err(|e| format!("{}: {e}", POWER.0))?;
        let c = &f.cell;
        let ok = f.version == 1
            && (0.0..1.0).contains(&c.limp_below)
            && c.empty_power_frac > 0.0
            && c.empty_power_frac <= c.limp_power_frac
            && c.limp_power_frac <= 1.0
            && c.idle_kw >= 0.0
            && f.grid.charge_kw > 0.0
            && f.grid.radius_m > 0.0
            && f.range_window_s > 0.0;
        if !ok {
            return Err(format!("{}: values out of range", POWER.0));
        }
        Ok(f)
    }

    /// The compiled-in rules.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<PowerFile> = OnceLock::new();
        R.get_or_init(|| Self::parse(POWER.1).expect("data/power.ron"))
    }
}

/// A grid point (FATE-97): a vehicle standing within `radius_m` and slower
/// than `max_speed_kmh` charges at `kw`. Absolute, so the floating origin
/// does not move it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GridPoint {
    /// Where it is.
    pub at: WorldPos,
    /// Its rate, kW.
    pub kw: f32,
}

/// On a derelict generator that has given its one top-up.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct GeneratorSpent;

/// The possessable id of a derelict generator.
pub const GENERATOR: &str = "possess.generator";

/// The grid points and each vehicle's readout. One resource read and
/// written only by the vehicle controls ([`tick`]): a system of its own
/// reordered the fixed step's other systems and moved a golden replay.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct PowerState {
    /// Grid points.
    pub grid: Vec<GridPoint>,
    /// Readouts by vehicle entity.
    pub readouts: std::collections::BTreeMap<Entity, PowerReadout>,
}

impl PowerState {
    /// Vehicle `e`'s readout.
    pub fn readout(&self, e: Entity) -> Option<&PowerReadout> {
        self.readouts.get(&e)
    }
}

/// What the HUD shows about a vehicle's cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerReadout {
    /// The cell's draw each tick over the window, kW (oldest first).
    pub draws: VecDeque<f32>,
    /// Its speed each tick over the window, m/s.
    pub speeds: VecDeque<f32>,
    /// Charging at a grid point now, kW (0 when not).
    pub charging_kw: f32,
}

impl PowerReadout {
    /// The average draw over the window, kW.
    pub fn avg_kw(&self) -> f32 {
        if self.draws.is_empty() {
            0.0
        } else {
            self.draws.iter().sum::<f32>() / self.draws.len() as f32
        }
    }

    /// The average speed over the window, m/s.
    pub fn avg_mps(&self) -> f32 {
        if self.speeds.is_empty() {
            0.0
        } else {
            self.speeds.iter().sum::<f32>() / self.speeds.len() as f32
        }
    }

    /// Range left at the window's average draw and speed, km: the charge
    /// left divided by the average draw gives the time; times the average
    /// speed, the distance. `None` while the draw is too small to tell.
    pub fn range_km(&self, charge_kwh: f32) -> Option<f32> {
        let kw = self.avg_kw();
        (kw > 0.5).then(|| charge_kwh / kw * self.avg_mps() * 3.6)
    }
}

/// One vehicle's tick, after its drivetrain step (called by the vehicle
/// controls): charges it at a grid point it stands at and updates its
/// readout. `pos` and `speed` are its frame's, local and m/s.
pub fn tick(
    st: &mut PowerState,
    entry: &mut crate::vehicle::VehicleEntry,
    pos: fate_core::Vec3,
    speed: f32,
    origin: WorldOrigin,
    dt: f32,
) {
    let rules = PowerFile::builtin();
    let window = (rules.range_window_s / dt).round().max(1.0) as usize;
    let Some((def, state)) = entry.drivetrain.as_mut() else {
        return;
    };
    let cap = def.battery.capacity_kwh;
    let kw = if speed * 3.6 < rules.grid.max_speed_kmh && cap > 0.0 {
        st.grid
            .iter()
            .filter(|g| origin.to_local(g.at).distance(pos) <= rules.grid.radius_m)
            .map(|g| g.kw)
            .fold(0.0, f32::max)
    } else {
        0.0
    };
    if kw > 0.0 {
        state.charge_kwh = (state.charge_kwh + kw * dt / 3600.0).min(cap);
    }
    let drain = state.telemetry(def).drain_kw;
    let r = st.readouts.entry(entry.entity).or_default();
    r.draws.push_back(drain);
    r.speeds.push_back(speed);
    while r.draws.len() > window {
        r.draws.pop_front();
    }
    while r.speeds.len() > window {
        r.speeds.pop_front();
    }
    r.charging_kw = kw;
}

/// Tops up the cell of vehicle `v` by `share` of its capacity.
pub fn top_up(world: &mut World, v: Entity, share: f32) {
    let Some(mut vs) = world.get_resource_mut::<Vehicles>() else {
        return;
    };
    if let Some((def, st)) =
        vs.0.iter_mut()
            .find(|e| e.entity == v)
            .and_then(|e| e.drivetrain.as_mut())
    {
        let cap = def.battery.capacity_kwh;
        st.charge_kwh = (st.charge_kwh + share * cap).min(cap);
    }
}

/// Adds a grid point at absolute `at` at the base rate (the camp's grid
/// slot binds here; the Power grid project raises it to `upgraded_kw`).
pub fn spawn_grid_point(world: &mut World, at: WorldPos) {
    world.init_resource::<PowerState>();
    world.resource_mut::<PowerState>().grid.push(GridPoint {
        at,
        kw: PowerFile::builtin().grid.charge_kw,
    });
}

/// Spawns a derelict generator at local `pos`: a fixed box the player can
/// possess once for a top-up.
pub fn spawn_generator(app: &mut App, pos: fate_core::Vec3) -> Entity {
    use fate_sim::{BodyDesc, BodyKind, ColliderDesc, Isometry, Shape};
    let half = fate_core::Vec3::new(0.7, 0.6, 0.5);
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: pos + fate_core::Vec3::new(0.0, half.y, 0.0),
            ..Default::default()
        });
        p.world
            .add_collider(b, &ColliderDesc::new(Shape::Cuboid(half)));
        b
    };
    let e = crate::physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
    );
    app.world.entity_mut(e).insert(crate::possess::Possessable {
        def: GENERATOR.into(),
        body,
        radius: 1.0,
    });
    e
}

/// The alien just possessed `target` (possession calls this): a derelict
/// generator's first possession tops up the home vehicle's cell by
/// `generator_topup` (FATE-97).
pub fn on_possessed(world: &mut World, target: Entity, home: Entity) {
    let is_gen = world
        .get::<crate::possess::Possessable>(target)
        .is_some_and(|p| p.def == GENERATOR);
    if !is_gen || world.get::<GeneratorSpent>(target).is_some() {
        return;
    }
    world.entity_mut(target).insert(GeneratorSpent);
    top_up(world, home, PowerFile::builtin().generator_topup);
}

/// Adds the [`PowerState`]. Charging and the readouts run inside the
/// vehicle controls. Call before [`crate::vehicle::install`] adds them.
pub fn install(app: &mut App) {
    app.world.init_resource::<PowerState>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_parse_with_the_spec_values() {
        let f = PowerFile::builtin();
        assert_eq!(f.cell, PowerRules::default());
        assert_eq!(f.grid.charge_kw, 50.0);
        assert_eq!(f.grid.upgraded_kw, 150.0);
        assert_eq!(f.generator_topup, 0.25);
    }

    #[test]
    fn range_is_charge_over_draw_times_speed() {
        let r = PowerReadout {
            draws: VecDeque::from([20.0, 30.0]),
            speeds: VecDeque::from([20.0, 20.0]),
            charging_kw: 0.0,
        };
        // 10 kWh at 25 kW is 0.4 h; at 72 km/h that is 28.8 km.
        assert!((r.range_km(10.0).unwrap() - 28.8).abs() < 1e-3);
    }
}
