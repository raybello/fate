//! Quarry Rush (FATE-63, Plane spec 07b §10): mine ore out of a quarry pit
//! and deliver a quota of it to the refinery before the timer, while Hollow
//! waves come over the rim.
//!
//! The rules are `quarry:` in `data/activities/quarry_rush.ron`
//! ([`QuarryDef`]). This module has what the simulation does, the same in
//! the offline scene and on the activity server:
//!
//! - **the map** ([`QuarryLayout`], [`QuarrySource`]): a pit in a plateau
//!   from the run's seed, ore veins on its floor holding at least
//!   `vein_factor` times the largest quota, the refinery pad, the spawn rows
//!   and the Hollow nests on the rim. The terrain is built fresh from the
//!   seed every run and never saved, so no edit outlives the match;
//! - **mining** ([`quarry_mine`]): a pickup holding Interact while all but
//!   stopped digs with its mining tool; what it digs out counts as its
//!   digger metric (m³) and the ore goes into its bed ([`OreLoad`]);
//! - **hauling** ([`quarry_post`]): a full bed drops its ore as a pile
//!   ([`OrePile`]); a pickup that is not mining picks a pile up by stopping
//!   at it; ore in a bed inside the refinery's zone is delivered, and counts
//!   for the hauler that brought it;
//! - **guarding**: drone kills, and damage done to drones near another
//!   player;
//! - **waves** ([`quarry_waves`]): Hollow waves from the nests through the
//!   [`crate::waves::WaveSpawner`] hook, so the AI behind it can change
//!   (the swarm navmesh) without touching this.
//!
//! Scoring ([`contributions`]) and the outcome ([`Outcome`]) are pure
//! functions of the [`QuarryRun`] ledger, which the activity server's rules
//! read. Nothing here runs until the match does ([`crate::activity::MatchClock`]).

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use fate_core::rng::{self, Rng};
use fate_core::{CurrentInputs, Tick, Vec3, WorldOrigin};
use fate_sim::PhysicsWorld;
use fate_world::voxel::{Chunk, ChunkCoord};
use fate_world::world_data::ChunkSource;
use fate_world::{Edit, EditOp, Material};
use serde::Deserialize;

use crate::activity::MatchClock;
use crate::ai::{Drone, HollowBrain, HollowKilled};
use crate::physics::Physics;
use crate::scavenge::BUTTON_INTERACT;
use crate::terrain::{EditSource, Terrain};
use crate::vehicle::{DriverInput, Vehicles};
use crate::waves::{HollowSpawner, WaveHook, WaveRequest};

/// The vein materials: what counts as ore.
pub const ORES: [Material; 3] = [Material::OreIron, Material::OreCopper, Material::OreBauxite];

/// The button that works the mining tool (held).
pub const BUTTON_MINE: u32 = BUTTON_INTERACT;

/// How the match ends.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeDef {
    /// Share of the quota for the partial outcome.
    pub partial_at: f32,
    /// Drop count scale of the partial outcome.
    pub partial_drops: f32,
}

/// The Hollow waves.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuarryWaves {
    /// The first wave, s after the start.
    pub first_s: f32,
    /// Between waves, s.
    pub every_s: f32,
    /// Drones per wave: `base + per_player × players`, rounded down.
    pub base: f32,
    /// See `base`.
    pub per_player: f32,
    /// Share of a wave that is Wasps.
    pub wasp_share: f32,
    /// The ring around a nest the wave spawns on, m.
    pub spawn_radius_m: f32,
    /// The HUD warns of a wave this long before it, s (FATE-63).
    pub warn_s: f32,
}

/// The pickup's mining tool.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDef {
    /// The Remove sphere's radius, m.
    pub radius_m: f32,
    /// Ticks between digs.
    pub every_ticks: u32,
    /// Distance ahead of the frame, m.
    pub reach_m: f32,
    /// Sweep to each side, m.
    pub sweep_m: f32,
    /// Depth of the sphere's centre under the surface, m.
    pub depth_m: f32,
    /// Deepest centre under the frame, m.
    pub max_cut_m: f32,
    /// Fastest it digs at, m/s.
    pub max_speed_mps: f32,
}

/// Contribution scoring.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionDef {
    /// Points for matching the team mean in a role.
    pub per_role: f32,
    /// Most points a player earns.
    pub cap: f32,
    /// Guard metric per kill.
    pub guard_per_kill: f32,
    /// Guard metric per hit point done to a drone near an ally.
    pub guard_per_hp: f32,
    /// "Near an ally", m.
    pub guard_radius_m: f32,
}

/// The map.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuarryMapDef {
    /// Plateau height, m.
    pub rim_y: f32,
    /// Pit floor height, m.
    pub floor_y: f32,
    /// Flat floor radius, m.
    pub floor_r: f32,
    /// Where the slope meets the plateau, m from the centre.
    pub rim_r: f32,
    /// Dirt over the rock on the plateau, m.
    pub topsoil_m: f32,
    /// Vein radius range across the floor, m.
    pub vein_r: (f32, f32),
    /// Vein half-thickness, m.
    pub vein_h: f32,
    /// Vein centre under the floor, share of `vein_h`.
    pub vein_sink: f32,
    /// The refinery pad's centre (x, z), m.
    pub refinery: (f32, f32),
    /// The drop zone's radius, m.
    pub refinery_r: f32,
    /// The spawn rows' centre (x, z), m.
    pub spawn: (f32, f32),
    /// Hollow nests.
    pub nests: u32,
    /// Their distance from the centre, m.
    pub nest_r: f32,
    /// No nest within this angle of the refinery's direction, degrees.
    pub refinery_clear_deg: f32,
}

/// The loot the result rolls (FATE-61).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuarryLoot {
    /// The loot table's source id (`data/loot/*.ron`).
    pub table: String,
    /// The origin trait a win grants.
    pub origin: String,
}

/// Quarry Rush's rules (`quarry:` in an activity file).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuarryDef {
    /// Ore units per player.
    pub quota_per_player: f32,
    /// Ore units per kg of ore.
    pub units_per_kg: f32,
    /// Veins hold this many times the largest quota.
    pub vein_factor: f32,
    /// Fewest veins.
    pub min_veins: usize,
    /// How the match ends.
    pub outcome: OutcomeDef,
    /// The waves.
    pub waves: QuarryWaves,
    /// The mining tool.
    pub tool: ToolDef,
    /// Ore a bed holds, units.
    pub bed_units: f32,
    /// Pile pick-up reach, m.
    pub load_m: f32,
    /// Pile pick-up speed limit, m/s.
    pub load_speed_mps: f32,
    /// Piles closer than this merge, m.
    pub pile_merge_m: f32,
    /// A digger tips its full bed this far to its right, clear of its cut, m.
    pub tip_m: f32,
    /// Terrain edits per tick across all players.
    pub edits_per_tick: u32,
    /// A wrecked player's next pickup comes this long after the wreck, s.
    pub respawn_s: f32,
    /// A respawn needs this much room round its spawn point, m: no vehicle
    /// and no husk nearer. Less than the spawn rows' spacing.
    pub respawn_clear_m: f32,
    /// A replaced wreck's husk is cleared this long after the wreck, s.
    pub wreck_clear_s: f32,
    /// Scoring.
    pub contribution: ContributionDef,
    /// The map.
    pub map: QuarryMapDef,
    /// Rewards.
    pub loot: QuarryLoot,
}

impl QuarryDef {
    /// Checks the numbers.
    pub fn check(&self) -> Result<(), String> {
        let positive = [
            self.quota_per_player,
            self.units_per_kg,
            self.vein_factor,
            self.waves.every_s,
            self.waves.spawn_radius_m,
            self.tool.radius_m,
            self.bed_units,
            self.load_m,
            self.contribution.per_role,
            self.contribution.cap,
            self.map.refinery_r,
            self.map.vein_h,
        ];
        if positive.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err("quarry: rates, sizes and the quota must be above 0".into());
        }
        let o = self.outcome;
        if !(0.0..=1.0).contains(&o.partial_at) || !(0.0..=1.0).contains(&o.partial_drops) {
            return Err("quarry: outcome shares must be in 0..=1".into());
        }
        if !(0.0..=1.0).contains(&self.waves.wasp_share) {
            return Err("quarry: wasp_share must be in 0..=1".into());
        }
        if !(0.0..=self.waves.every_s).contains(&self.waves.warn_s) {
            return Err("quarry: warn_s must be in 0..=every_s".into());
        }
        if self.tool.every_ticks == 0 || self.edits_per_tick == 0 {
            return Err("quarry: tool.every_ticks and edits_per_tick must be 1 or more".into());
        }
        // With more, a vehicle parked on the next spawn point blocks this one.
        if !(0.0..SPAWN_LANE_M).contains(&self.respawn_clear_m) {
            return Err(format!(
                "quarry: respawn_clear_m must be 0 or more and under the {SPAWN_LANE_M} m between spawn points"
            ));
        }
        let m = &self.map;
        if m.floor_y >= m.rim_y || m.floor_r >= m.rim_r || m.vein_r.0 > m.vein_r.1 {
            return Err("quarry: the pit must be below and inside the plateau".into());
        }
        if m.vein_r.1 * 2.0 > m.floor_r {
            return Err("quarry: a vein must fit on the floor".into());
        }
        Ok(())
    }

    /// The quota for `players`, ore units.
    pub fn quota(&self, players: usize) -> f32 {
        self.quota_per_player * players as f32
    }

    /// Drones in a wave for `players`.
    pub fn wave_size(&self, players: usize) -> u32 {
        libm::floorf(self.waves.base + self.waves.per_player * players as f32).max(0.0) as u32
    }

    /// The wave's (Skitters, Wasps).
    pub fn wave_mix(&self, players: usize) -> (u32, u32) {
        let n = self.wave_size(players);
        let wasps = libm::floorf(n as f32 * self.waves.wasp_share) as u32;
        (n - wasps, wasps)
    }
}

/// A player's role, inferred from what they did.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Voxels mined.
    Digger,
    /// Ore delivered.
    Hauler,
    /// Drones killed and damage kept off allies.
    Guard,
}

impl Role {
    /// Every role, in report order.
    pub const ALL: [Role; 3] = [Role::Digger, Role::Hauler, Role::Guard];

    /// Its id in reports.
    pub fn id(self) -> &'static str {
        match self {
            Role::Digger => "digger",
            Role::Hauler => "hauler",
            Role::Guard => "guard",
        }
    }
}

/// What one player did.
#[derive(Copy, Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct RoleMetrics {
    /// Terrain dug out, m³.
    pub dug_m3: f32,
    /// Ore mined, units.
    pub mined: f32,
    /// Ore delivered, units.
    pub delivered: f32,
    /// Drones killed.
    pub kills: u32,
    /// Damage done to drones near another player, hit points.
    pub guarded_hp: f32,
}

impl RoleMetrics {
    /// The metric for `role`.
    pub fn metric(&self, role: Role, c: &ContributionDef) -> f32 {
        match role {
            Role::Digger => self.dug_m3,
            Role::Hauler => self.delivered,
            Role::Guard => self.kills as f32 * c.guard_per_kill + self.guarded_hp * c.guard_per_hp,
        }
    }
}

/// Every player's contribution and role, in `metrics` order:
/// `Σ_role (metric / team mean) × per_role`, capped. A role nobody played
/// adds nothing; the role is the one with the largest share (ties go to the
/// first in [`Role::ALL`]), `None` for a player who did nothing.
pub fn contributions(c: &ContributionDef, metrics: &[RoleMetrics]) -> Vec<(f32, Option<Role>)> {
    let n = metrics.len().max(1) as f32;
    let means: Vec<f32> = Role::ALL
        .iter()
        .map(|r| metrics.iter().map(|m| m.metric(*r, c)).sum::<f32>() / n)
        .collect();
    metrics
        .iter()
        .map(|m| {
            let shares: Vec<f32> = Role::ALL
                .iter()
                .zip(&means)
                .map(|(r, mean)| {
                    if *mean > 0.0 {
                        m.metric(*r, c) / mean * c.per_role
                    } else {
                        0.0
                    }
                })
                .collect();
            let mut role = None;
            let mut best = 0.0;
            for (r, s) in Role::ALL.iter().zip(&shares) {
                if *s > best {
                    best = *s;
                    role = Some(*r);
                }
            }
            (shares.iter().sum::<f32>().min(c.cap), role)
        })
        .collect()
}

/// How a run ended.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The quota was met: full loot and the origin trait.
    Win,
    /// At least `partial_at` of it: the drop count scaled.
    Partial,
    /// Less: consolation materials only.
    Consolation,
}

impl Outcome {
    /// The outcome of delivering `delivered` against `quota`.
    pub fn of(o: &OutcomeDef, delivered: f32, quota: f32) -> Self {
        if quota <= 0.0 || delivered >= quota {
            Self::Win
        } else if delivered >= o.partial_at * quota {
            Self::Partial
        } else {
            Self::Consolation
        }
    }

    /// Scale on the loot table's drop count; consolation rolls none.
    pub fn drop_scale(self, o: &OutcomeDef) -> f32 {
        match self {
            Self::Win => 1.0,
            Self::Partial => o.partial_drops,
            Self::Consolation => 0.0,
        }
    }

    /// Its id in reports.
    pub fn id(self) -> &'static str {
        match self {
            Self::Win => "win",
            Self::Partial => "partial",
            Self::Consolation => "consolation",
        }
    }
}

/// One ore vein: a flat ellipsoid on the pit floor.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Vein {
    /// Centre, m.
    pub centre: Vec3,
    /// Horizontal radius, m.
    pub r: f32,
    /// Half-thickness, m.
    pub h: f32,
    /// Its ore.
    pub material: Material,
}

impl Vein {
    /// Whether `p` is inside.
    pub fn contains(&self, p: Vec3) -> bool {
        let d = p - self.centre;
        (d.x * d.x + d.z * d.z) / (self.r * self.r) + d.y * d.y / (self.h * self.h) < 1.0
    }

    /// Solid volume under the floor at `floor_y`, m³: the ellipsoid below a
    /// plane `t·h` above its centre is `π r² h (t + 2/3 − t³/3)`.
    pub fn volume_below(&self, floor_y: f32) -> f32 {
        let t = ((floor_y - self.centre.y) / self.h).clamp(-1.0, 1.0);
        std::f32::consts::PI * self.r * self.r * self.h * (t + 2.0 / 3.0 - t * t * t / 3.0)
    }

    /// Ore units it holds.
    pub fn units(&self, def: &QuarryDef) -> f32 {
        self.volume_below(def.map.floor_y) * ore_kg_per_m3(self.material) * def.units_per_kg
    }
}

/// Kg of ore per m³ of `m` (`data/materials.ron` density × its ore yields).
pub fn ore_kg_per_m3(m: Material) -> f32 {
    fate_world::materials::MaterialTable::builtin()
        .get(m)
        .map_or(0.0, |p| {
            p.yields
                .iter()
                .filter(|(y, _)| ORES.contains(y))
                .map(|(_, f)| p.density * f)
                .sum()
        })
}

/// Where everything is, from the run's seed.
#[derive(Clone, Debug, PartialEq)]
pub struct QuarryLayout {
    /// Ore veins.
    pub veins: Vec<Vein>,
    /// Hollow nests, on the plateau.
    pub nests: Vec<Vec3>,
    /// The refinery's drop zone centre, on the plateau.
    pub refinery: Vec3,
    /// Spawn points, one per slot, facing the pit (−Z from the spawn rows).
    pub spawns: Vec<Vec3>,
}

/// Spawn rows: this many abreast, this far apart, m.
const SPAWN_ABREAST: usize = 6;
const SPAWN_LANE_M: f32 = 7.0;
const SPAWN_ROW_M: f32 = 10.0;

impl QuarryLayout {
    /// The layout for `slots` players from `seed`: veins until they hold
    /// `vein_factor` × the quota of `slots` players.
    pub fn new(def: &QuarryDef, seed: u64, slots: usize) -> Self {
        let m = &def.map;
        let mut rng = rng::stream(seed ^ 0x9e37_79b9_7f4a_7c15, rng::WORLDGEN);
        fn u(rng: &mut impl Rng, lo: f32, hi: f32) -> f32 {
            crate::scenarios::uniform(rng.next_u64(), lo, hi)
        }
        let want = def.vein_factor * def.quota(slots);
        let mut veins: Vec<Vein> = Vec::new();
        let mut units = 0.0;
        let mut tries = 0;
        while (units < want || veins.len() < def.min_veins) && tries < 4000 {
            tries += 1;
            let r = u(&mut rng, m.vein_r.0, m.vein_r.1);
            let reach = m.floor_r - r - 1.0;
            let (x, z) = (u(&mut rng, -reach, reach), u(&mut rng, -reach, reach));
            if x * x + z * z > reach * reach {
                continue;
            }
            let apart = |v: &Vein| {
                let (dx, dz) = (v.centre.x - x, v.centre.z - z);
                let gap = v.r + r + 2.0;
                dx * dx + dz * dz >= gap * gap
            };
            if !veins.iter().all(apart) {
                // A crowded floor takes the next vein's radius down a little.
                continue;
            }
            let v = Vein {
                centre: Vec3::new(x, m.floor_y - m.vein_sink * m.vein_h, z),
                r,
                h: m.vein_h,
                material: ORES[veins.len() % ORES.len()],
            };
            units += v.units(def);
            veins.push(v);
        }
        let to_refinery = libm::atan2f(m.refinery.1, m.refinery.0);
        let clear = m.refinery_clear_deg.to_radians();
        let span = std::f32::consts::TAU - 2.0 * clear;
        let start = to_refinery + clear;
        let jitter = span / (m.nests.max(1) as f32) * 0.3;
        let nests = (0..m.nests)
            .map(|k| {
                let a =
                    start + span * (k as f32 + 0.5) / m.nests as f32 + u(&mut rng, -jitter, jitter);
                Vec3::new(libm::cosf(a) * m.nest_r, m.rim_y, libm::sinf(a) * m.nest_r)
            })
            .collect();
        Self {
            veins,
            nests,
            refinery: Vec3::new(m.refinery.0, m.rim_y, m.refinery.1),
            spawns: spawn_rows(m, slots),
        }
    }

    /// Ore units in every vein.
    pub fn ore_units(&self, def: &QuarryDef) -> f32 {
        self.veins.iter().map(|v| v.units(def)).sum()
    }
}

/// Spawn points for `slots` players: rows of six behind the refinery, the
/// first row nearest the pit, every vehicle facing it (−Z).
pub fn spawn_rows(m: &QuarryMapDef, slots: usize) -> Vec<Vec3> {
    (0..slots)
        .map(|i| {
            let (row, lane) = (i / SPAWN_ABREAST, i % SPAWN_ABREAST);
            let x = (lane as f32 - (SPAWN_ABREAST as f32 - 1.0) * 0.5) * SPAWN_LANE_M;
            Vec3::new(m.spawn.0 + x, m.rim_y, m.spawn.1 + row as f32 * SPAWN_ROW_M)
        })
        .collect()
}

/// The quarry's terrain: a plateau with dirt over rock, a pit with a flat
/// rock floor and a straight slope up to the rim, ore veins in the floor and
/// a concrete pad at the refinery. Distances are heights (`y − ground`),
/// as in [`fate_world::source::LayeredFlatSource`].
#[derive(Clone, Debug)]
pub struct QuarrySource {
    /// The map.
    pub map: QuarryMapDef,
    /// The veins.
    pub veins: Vec<Vein>,
}

impl QuarrySource {
    /// Ground height at `(x, z)`, m.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let m = &self.map;
        let r = libm::sqrtf(x * x + z * z);
        if r <= m.floor_r {
            m.floor_y
        } else if r >= m.rim_r {
            m.rim_y
        } else {
            m.floor_y + (m.rim_y - m.floor_y) * (r - m.floor_r) / (m.rim_r - m.floor_r)
        }
    }

    fn material(&self, p: Vec3, ground: f32) -> Material {
        let m = &self.map;
        let (dx, dz) = (p.x - m.refinery.0, p.z - m.refinery.1);
        if ground >= m.rim_y && dx * dx + dz * dz <= (m.refinery_r + 2.0) * (m.refinery_r + 2.0) {
            return Material::Concrete;
        }
        if let Some(v) = self.veins.iter().find(|v| v.contains(p)) {
            return v.material;
        }
        if ground >= m.rim_y && ground - p.y < m.topsoil_m {
            Material::Dirt
        } else {
            Material::Rock
        }
    }
}

impl ChunkSource for QuarrySource {
    fn chunk(&self, c: ChunkCoord) -> Chunk {
        fate_world::source::fill(c, |p| {
            let g = self.height(p.x, p.z);
            (p.y - g, self.material(p, g))
        })
    }

    fn surface_layers(&self, _x: i64, _z: i64, lod: u8) -> (i64, i64) {
        let c = ChunkCoord::at_lod(0, 0, 0, lod);
        let band = 2.0 * c.voxel();
        (
            libm::floorf((self.map.floor_y - band) / c.size()) as i64,
            libm::floorf((self.map.rim_y + band) / c.size()) as i64,
        )
    }
}

/// Ore in a vehicle's bed, units.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq)]
pub struct OreLoad(pub f32);

/// A pile of ore on the ground.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OrePile {
    /// Where, m.
    pub pos: Vec3,
    /// Ore, units.
    pub units: f32,
}

/// The run: the rules, the map and the ledger the server's rules read.
#[derive(Resource, Clone, Debug)]
pub struct QuarryRun {
    /// The rules.
    pub def: QuarryDef,
    /// The map.
    pub layout: QuarryLayout,
    /// The run's seed (waves draw from it).
    pub seed: u64,
    /// The quota, set when the match starts (0 before).
    pub quota: f32,
    /// Players the quota and waves count, set when the match starts.
    pub players: usize,
    /// Ore delivered, units.
    pub delivered: f32,
    /// Each player's metrics, by slot.
    pub metrics: BTreeMap<usize, RoleMetrics>,
    /// Piles on the ground.
    pub piles: Vec<OrePile>,
    /// Waves spawned.
    pub waves: u32,
    /// Drones spawned in all.
    pub drones: u32,
    /// Digs that waited a tick for the edit budget.
    pub deferred_digs: u32,
    /// Players given a fresh vehicle after a wreck.
    pub respawns: u32,
    /// Each slot's next dig tick and stroke count.
    tools: BTreeMap<usize, (u32, u32)>,
}

impl QuarryRun {
    /// A run of `def` on `layout`.
    pub fn new(def: QuarryDef, layout: QuarryLayout, seed: u64) -> Self {
        Self {
            def,
            layout,
            seed,
            quota: 0.0,
            players: 0,
            delivered: 0.0,
            metrics: BTreeMap::new(),
            piles: Vec::new(),
            waves: 0,
            drones: 0,
            deferred_digs: 0,
            respawns: 0,
            tools: BTreeMap::new(),
        }
    }

    /// Whether the quota is met.
    pub fn quota_met(&self) -> bool {
        self.quota > 0.0 && self.delivered >= self.quota
    }

    /// The outcome now.
    pub fn outcome(&self) -> Outcome {
        Outcome::of(&self.def.outcome, self.delivered, self.quota)
    }

    /// Metrics for slots `0..slots`, a player who did nothing reading 0.
    pub fn slot_metrics(&self, slots: usize) -> Vec<RoleMetrics> {
        (0..slots)
            .map(|s| self.metrics.get(&s).copied().unwrap_or_default())
            .collect()
    }

    /// Contributions and roles for slots `0..slots`.
    pub fn contributions(&self, slots: usize) -> Vec<(f32, Option<Role>)> {
        contributions(&self.def.contribution, &self.slot_metrics(slots))
    }
}

/// The player vehicles: (slot, entity, frame body).
fn players(
    world_vehicles: &Vehicles,
    q: &Query<&DriverInput>,
) -> Vec<(usize, Entity, fate_sim::BodyHandle)> {
    world_vehicles
        .0
        .iter()
        .filter_map(|e| {
            q.get(e.entity)
                .ok()
                .map(|d| (d.0, e.entity, e.assembly.root))
        })
        .collect()
}

/// Starts the run when the match does: the quota and the wave count follow
/// the players in it.
pub fn quarry_start(clock: Res<MatchClock>, mut run: ResMut<QuarryRun>) {
    if clock.running_from.is_some() && run.players == 0 {
        run.players = clock.players.max(1);
        run.quota = run.def.quota(run.players);
    }
}

fn running(clock: &MatchClock, tick: u32) -> Option<u32> {
    clock
        .running_from
        .filter(|from| tick >= *from && !clock.over)
        .map(|from| tick - from)
}

/// Digs for every pickup holding [`BUTTON_MINE`] (see the module docs).
#[allow(clippy::too_many_arguments)]
pub fn quarry_mine(
    tick: Res<Tick>,
    clock: Res<MatchClock>,
    inputs: Res<CurrentInputs>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    origin: Res<WorldOrigin>,
    drivers: Query<&DriverInput>,
    mut loads: Query<&mut OreLoad>,
    mut terrain: ResMut<Terrain>,
    mut run: ResMut<QuarryRun>,
) {
    if running(&clock, tick.0).is_none() {
        return;
    }
    let now = tick.0;
    let tool = run.def.tool;
    let floor_limit = run.def.map.floor_y - 2.0 * run.def.map.vein_h;
    let mut budget = run.def.edits_per_tick;
    for (slot, entity, frame) in players(&v, &drivers) {
        let held = inputs
            .0
            .get(slot)
            .is_some_and(|f| f.buttons & BUTTON_MINE != 0);
        if !held || !p.world.body_exists(frame) {
            continue;
        }
        let s = p.world.body_state(frame);
        if s.lin_vel.length() > tool.max_speed_mps {
            continue;
        }
        let (next, strokes) = run.tools.get(&slot).copied().unwrap_or((0, 0));
        if now < next {
            continue;
        }
        if budget == 0 {
            run.deferred_digs += 1;
            continue;
        }
        let units_in = loads.get(entity).map_or(0.0, |l| l.0);
        if units_in >= run.def.bed_units {
            continue;
        }
        // Sweep across in five steps.
        let side = (strokes % 5) as f32 / 2.0 - 1.0;
        let fwd = s.rot * Vec3::NEG_Z;
        let right = s.rot * Vec3::X;
        let flat = |d: Vec3| Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
        let at = s.pos + flat(fwd) * tool.reach_m + flat(right) * side * tool.sweep_m;
        let (d, _) = terrain.world.sample_exact(origin.to_world(at));
        if !d.is_finite() || d.abs() > 6.0 {
            run.tools
                .insert(slot, (now + tool.every_ticks, strokes + 1));
            continue;
        }
        let ground = at.y - d;
        let lowest = floor_limit.max(s.pos.y - tool.max_cut_m);
        let centre = Vec3::new(at.x, (ground - tool.depth_m).max(lowest), at.z);
        let edit = Edit::sphere(
            origin.to_world(centre),
            tool.radius_m,
            EditOp::Remove,
            Material::Air,
        );
        let dug: f32 = terrain.world.removed_volumes(&edit).values().sum();
        let ore_kg: f32 = terrain
            .world
            .mined_yield(&edit)
            .iter()
            .filter(|(m, _)| ORES.contains(m))
            .map(|(_, kg)| kg)
            .sum();
        budget -= 1;
        // A replay feeds the recorded edit itself; the credit is the same
        // either way, measured before the tick's edits apply.
        if terrain.source == EditSource::Live {
            terrain.pending.push(edit);
        }
        let units = ore_kg * run.def.units_per_kg;
        let m = run.metrics.entry(slot).or_default();
        m.dug_m3 += dug;
        m.mined += units;
        if let Ok(mut l) = loads.get_mut(entity) {
            l.0 += units;
        }
        run.tools
            .insert(slot, (now + tool.every_ticks, strokes + 1));
    }
}

/// Spawns the waves that are due from the nests, and sends every wave
/// drone at the quarry (see the module docs).
pub fn quarry_waves(world: &mut World) {
    let now = world.resource::<Tick>().0;
    let Some(t) = running(world.resource::<MatchClock>(), now) else {
        return;
    };
    let (due, def, nests, players, seed, wave, floor) = {
        let run = world.resource::<QuarryRun>();
        let w = run.def.waves;
        let first = crate::ai::ticks(w.first_s);
        let every = crate::ai::ticks(w.every_s).max(1);
        let due = t >= first && (t - first).is_multiple_of(every);
        (
            due,
            run.def.clone(),
            run.layout.nests.clone(),
            run.players,
            run.seed,
            run.waves,
            Vec3::new(0.0, run.def.map.floor_y, 0.0),
        )
    };
    if !due || nests.is_empty() {
        return;
    }
    if !world.contains_resource::<WaveHook>() {
        world.insert_resource(WaveHook(Box::new(HollowSpawner::default())));
    }
    // The wave, split between the nests in turn.
    let (skitters, wasps) = def.wave_mix(players);
    let n = nests.len() as u32;
    let mut spawned = Vec::new();
    for (k, nest) in nests.iter().enumerate() {
        let share = |total: u32| total / n + u32::from((k as u32) < total % n);
        let enemies: Vec<(String, u32)> = [
            ("hollow.skitter", share(skitters)),
            ("hollow.wasp", share(wasps)),
        ]
        .into_iter()
        .filter(|(_, c)| *c > 0)
        .map(|(id, c)| (id.to_string(), c))
        .collect();
        if enemies.is_empty() {
            continue;
        }
        let req = WaveRequest {
            hold: format!("quarry.nest{k}"),
            wave,
            enemies,
            centre: *nest,
            radius_m: def.waves.spawn_radius_m,
            tick: u64::from(now),
            seed: crate::waves::wave_seed(seed, "quarry", wave * 16 + k as u32),
        };
        let got = world.resource_scope(|world, mut hook: Mut<WaveHook>| hook.0.spawn(world, &req));
        spawned.extend(got);
    }
    // Every wave drone heads for the pit (its home), after the nearest
    // player vehicle.
    let targets: Vec<(Entity, Vec3)> = {
        let p = world.resource::<Physics>();
        let v = world.resource::<Vehicles>();
        v.0.iter()
            .filter(|e| {
                world.get::<DriverInput>(e.entity).is_some() && p.world.body_exists(e.assembly.root)
            })
            .map(|e| (e.entity, p.world.body_state(e.assembly.root).pos))
            .collect()
    };
    for e in &spawned {
        if let Some(mut d) = world.get_mut::<Drone>(*e) {
            d.home = floor;
            let pos = d.pos;
            if let Some((t, _)) = targets.iter().min_by(|a, b| {
                (a.1 - pos)
                    .length_squared()
                    .total_cmp(&(b.1 - pos).length_squared())
            }) {
                d.target = Some(*t);
                d.brain = HollowBrain::Chase;
                d.since = now;
                d.seen = now;
            }
        }
    }
    let mut run = world.resource_mut::<QuarryRun>();
    run.waves += 1;
    run.drones += spawned.len() as u32;
}

/// Hauling, deliveries, piles, kills and guarding (see the module docs).
#[allow(clippy::too_many_arguments)]
pub fn quarry_post(
    tick: Res<Tick>,
    clock: Res<MatchClock>,
    inputs: Res<CurrentInputs>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    drivers: Query<&DriverInput>,
    mut loads: Query<&mut OreLoad>,
    mut kills: MessageReader<HollowKilled>,
    mut hits: MessageReader<crate::weapons::TargetHit>,
    drones: Query<(), With<Drone>>,
    mut run: ResMut<QuarryRun>,
) {
    if running(&clock, tick.0).is_none() {
        kills.clear();
        hits.clear();
        return;
    }
    let def = run.def.clone();
    let me = players(&v, &drivers);
    let poses: Vec<(usize, Entity, Vec3, f32, Vec3)> = me
        .iter()
        .filter(|(_, _, f)| p.world.body_exists(*f))
        .map(|(s, e, f)| {
            let st = p.world.body_state(*f);
            let r = st.rot * Vec3::X;
            (
                *s,
                *e,
                st.pos,
                st.lin_vel.length(),
                Vec3::new(r.x, 0.0, r.z).normalize_or_zero(),
            )
        })
        .collect();
    let slot_of = |e: Entity| poses.iter().find(|x| x.1 == e).map(|x| x.0);
    let mut killed = Vec::new();
    for k in kills.read() {
        killed.push(k.drone);
        if let Some(s) = k.by.and_then(slot_of) {
            run.metrics.entry(s).or_default().kills += 1;
        }
    }
    let r2 = def.contribution.guard_radius_m * def.contribution.guard_radius_m;
    for h in hits.read() {
        // Rounds on drones only (the one a round killed is already gone).
        if drones.get(h.target).is_err() && !killed.contains(&h.target) {
            continue;
        }
        let Some(s) = slot_of(h.shooter) else {
            continue;
        };
        let near_ally = poses
            .iter()
            .any(|(o, _, pos, _, _)| *o != s && (*pos - h.pos).length_squared() <= r2);
        if near_ally {
            run.metrics.entry(s).or_default().guarded_hp += h.damage;
        }
    }
    let refinery = run.layout.refinery;
    let rr = def.map.refinery_r;
    for (slot, entity, pos, speed, right) in &poses {
        let Ok(mut load) = loads.get_mut(*entity) else {
            continue;
        };
        let flat = Vec3::new(pos.x - refinery.x, 0.0, pos.z - refinery.z);
        if load.0 > 0.0 && flat.length_squared() <= rr * rr {
            let units = load.0;
            load.0 = 0.0;
            run.delivered += units;
            run.metrics.entry(*slot).or_default().delivered += units;
            continue;
        }
        let mining = inputs
            .0
            .get(*slot)
            .is_some_and(|f| f.buttons & BUTTON_MINE != 0);
        if load.0 >= def.bed_units && mining {
            // Full: the load goes on the ground where the digger stands.
            let units = load.0;
            load.0 = 0.0;
            drop_pile(
                &mut run.piles,
                *pos + *right * def.tip_m,
                units,
                def.pile_merge_m,
            );
            continue;
        }
        if !mining && *speed < def.load_speed_mps && load.0 < def.bed_units {
            let room = def.bed_units - load.0;
            let lr2 = def.load_m * def.load_m;
            if let Some(pile) = run
                .piles
                .iter_mut()
                .find(|pl| (pl.pos - *pos).length_squared() <= lr2)
            {
                let take = room.min(pile.units);
                pile.units -= take;
                load.0 += take;
            }
            run.piles.retain(|pl| pl.units > 0.0);
        }
    }
}

/// What a wrecked player gets next: the scene's vehicle (`None`: nothing).
#[derive(Resource, Clone, Debug)]
pub struct QuarryRespawn(pub Option<fate_sim::vehicle::VehicleDef>);

/// The spawn points for a respawn of the player in `slot`: their own first,
/// then the others by distance from it, then by number.
pub fn respawn_spots(layout: &QuarryLayout, slot: usize) -> Vec<fate_sim::Isometry> {
    let own = *layout.spawns.get(slot).unwrap_or(&layout.refinery);
    let mut spots: Vec<fate_sim::Isometry> = layout
        .spawns
        .iter()
        .map(|s| fate_sim::Isometry::from_pos(*s + Vec3::new(0.0, 0.05, 0.0)))
        .collect();
    crate::activity::nearest_first(own, &mut spots);
    spots
}

/// Gives every wrecked player a fresh vehicle at the first of their
/// [`respawn_spots`] that is clear ([`crate::activity::respawn_spot`]),
/// `respawn_s` after the wreck, then clears the old husks; the ore in the wreck's bed is left as a pile
/// where it stood.
pub fn quarry_respawn(world: &mut World) {
    let now = world.resource::<Tick>().0;
    let playing = running(world.resource::<MatchClock>(), now).is_some();
    if !crate::activity::respawns_run(world, playing) {
        return;
    }
    let Some(def) = world
        .get_resource::<QuarryRespawn>()
        .and_then(|r| r.0.clone())
    else {
        return;
    };
    let (after, clear_m, husk_life, merge) = {
        let d = &world.resource::<QuarryRun>().def;
        (
            crate::ai::ticks(d.respawn_s),
            d.respawn_clear_m,
            crate::ai::ticks(d.wreck_clear_s),
            d.pile_merge_m,
        )
    };
    for (wreck, driver) in crate::activity::respawn_due(world, after) {
        let spots = respawn_spots(&world.resource::<QuarryRun>().layout, driver.0);
        let at = crate::activity::respawn_spot(world, wreck, spots, clear_m, husk_life);
        let Some(at) = at else { continue };
        let load = world.get::<OreLoad>(wreck).map_or(0.0, |l| l.0);
        let wreck_pos = {
            let p = world.resource::<Physics>();
            world
                .resource::<Vehicles>()
                .0
                .iter()
                .find(|e| e.entity == wreck)
                .filter(|e| p.world.body_exists(e.assembly.root))
                .map(|e| p.world.body_state(e.assembly.root).pos)
        };
        let Some(fresh) = crate::activity::respawn_at(world, wreck, driver, &def, at) else {
            continue;
        };
        world.entity_mut(wreck).remove::<OreLoad>();
        world.entity_mut(fresh).insert(OreLoad::default());
        let mut run = world.resource_mut::<QuarryRun>();
        run.respawns += 1;
        if let Some(pos) = wreck_pos
            && load > 0.0
        {
            drop_pile(&mut run.piles, pos, load, merge);
        }
    }
    crate::activity::clear_wrecks(world, husk_life);
}

/// The objective cues for the local player ([`crate::activity::LocalSlot`])
/// in a Quarry Rush scene, `None` outside one: the refinery while their bed
/// holds ore and is full or no pile is waiting, else the nearest pile while
/// their bed has room, and the nearest vein while it is not full. Read-only,
/// like every cue.
pub fn cue_targets(world: &World) -> Option<Vec<crate::objective_cues::CueTarget>> {
    use crate::objective_cues::{CueTarget, CueTargetKind};
    let run = world.get_resource::<QuarryRun>()?;
    let slot = world
        .get_resource::<crate::activity::LocalSlot>()
        .map_or(0, |s| s.0);
    let clock = world.get_resource::<MatchClock>()?;
    if clock.running_from.is_none() || clock.over {
        return Some(Vec::new());
    }
    let p = world.get_resource::<Physics>()?;
    let v = world.get_resource::<Vehicles>()?;
    let me = v.0.iter().find(|e| {
        world
            .get::<DriverInput>(e.entity)
            .is_some_and(|d| d.0 == slot)
            && p.world.body_exists(e.assembly.root)
    })?;
    let pos = p.world.body_state(me.assembly.root).pos;
    let load = world.get::<OreLoad>(me.entity).map_or(0.0, |l| l.0);
    let def = &run.def;
    let flat = |a: Vec3, b: Vec3| Vec3::new(a.x - b.x, 0.0, a.z - b.z).length();
    let target = |kind, at: Vec3, radius: f32, label: String| CueTarget {
        kind,
        pos: at,
        radius,
        inside: flat(at, pos) <= radius,
        label,
        path: None,
    };
    let pile = run
        .piles
        .iter()
        .min_by(|a, b| flat(a.pos, pos).total_cmp(&flat(b.pos, pos)));
    let mut out = Vec::new();
    if load > 0.0 && (load >= def.bed_units * 0.95 || pile.is_none()) {
        out.push(target(
            CueTargetKind::Park,
            run.layout.refinery,
            def.map.refinery_r,
            format!("Refinery: deliver {load:.0} ore"),
        ));
        return Some(out);
    }
    if let Some(pl) = pile {
        out.push(target(
            CueTargetKind::Park,
            pl.pos,
            def.load_m,
            format!("Ore pile ({:.0})", pl.units),
        ));
    }
    if let Some(vein) = run
        .layout
        .veins
        .iter()
        .min_by(|a, b| flat(a.centre, pos).total_cmp(&flat(b.centre, pos)))
    {
        let at = Vec3::new(vein.centre.x, def.map.floor_y, vein.centre.z);
        out.push(target(
            CueTargetKind::Collect,
            at,
            vein.r,
            "Ore vein".into(),
        ));
    }
    Some(out)
}

/// Adds `units` to the pile within `merge_m` of `pos`, or a new pile.
fn drop_pile(piles: &mut Vec<OrePile>, pos: Vec3, units: f32, merge_m: f32) {
    let m2 = merge_m * merge_m;
    match piles
        .iter_mut()
        .find(|p| (p.pos - pos).length_squared() <= m2)
    {
        Some(p) => p.units += units,
        None => piles.push(OrePile { pos, units }),
    }
}

/// Adds Quarry Rush's systems. Call after the terrain, the vehicles, the
/// weapons and the Hollow are installed, with a [`QuarryRun`] and a
/// [`MatchClock`] in the world.
pub fn install(app: &mut fate_core::App) {
    use fate_core::FixedUpdate;
    app.world.init_resource::<MatchClock>();
    app.fixed.add_systems(
        (
            // After the cargo pick-up, which shares the world with the wave
            // spawner: an order, so every platform runs them alike (FATE-140).
            (quarry_start, quarry_waves)
                .chain()
                .in_set(crate::physics::PreStep::World)
                .after(crate::cargo::load_cargo),
            quarry_mine
                .in_set(crate::physics::PreStep::Terrain)
                .before(crate::terrain::TerrainPre),
            (quarry_post, quarry_respawn)
                .chain()
                .in_set(crate::physics::PostStep::Mission),
        )
            .in_set(FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> QuarryDef {
        crate::activity::find("activity.quarry_rush")
            .and_then(|d| d.quarry)
            .expect("quarry rules")
    }

    #[test]
    fn the_quota_and_waves_follow_the_players() {
        let d = def();
        assert_eq!(d.quota(6), 5400.0);
        assert_eq!(d.wave_size(4), 4);
        assert_eq!(d.wave_size(12), 8);
        assert_eq!(d.wave_mix(12), (6, 2));
    }

    #[test]
    fn the_outcome_follows_the_share_of_the_quota() {
        let o = def().outcome;
        assert_eq!(Outcome::of(&o, 1000.0, 1000.0), Outcome::Win);
        assert_eq!(Outcome::of(&o, 600.0, 1000.0), Outcome::Partial);
        assert_eq!(Outcome::of(&o, 599.0, 1000.0), Outcome::Consolation);
        assert_eq!(Outcome::Partial.drop_scale(&o), 0.5);
    }

    /// Spec 07b §10: every role can earn the same. Six players, two to a
    /// role, each playing theirs perfectly (the same best rate as the other
    /// player in it) land within ±15% of each other; here exactly level.
    #[test]
    fn specialists_in_every_role_earn_the_same() {
        let d = def();
        let c = d.contribution;
        let digger = RoleMetrics {
            dug_m3: 410.0,
            ..Default::default()
        };
        let hauler = RoleMetrics {
            delivered: 2700.0,
            ..Default::default()
        };
        let guard = RoleMetrics {
            kills: 22,
            guarded_hp: 3100.0,
            ..Default::default()
        };
        let team = [digger, digger, hauler, hauler, guard, guard];
        let got = contributions(&c, &team);
        let scores: Vec<f32> = got.iter().map(|x| x.0).collect();
        let mean = scores.iter().sum::<f32>() / scores.len() as f32;
        for (s, (_, role)) in scores.iter().zip(&got) {
            assert!((s - mean).abs() <= 0.15 * mean, "{scores:?}");
            assert!(role.is_some());
        }
        assert_eq!(got[0].1, Some(Role::Digger));
        assert_eq!(got[2].1, Some(Role::Hauler));
        assert_eq!(got[4].1, Some(Role::Guard));
        // Three roles at the team mean each: 3 × 300 = 900, under the cap.
        assert!((mean - 900.0).abs() < 1.0);
        // A player who did nothing earns nothing and has no role.
        let mut idle = team.to_vec();
        idle.push(RoleMetrics::default());
        assert_eq!(contributions(&c, &idle)[6], (0.0, None));
        // One player doing everything hits the cap.
        let all = RoleMetrics {
            dug_m3: 1.0,
            delivered: 1.0,
            kills: 1,
            ..Default::default()
        };
        assert_eq!(
            contributions(&c, &[all, RoleMetrics::default()])[0].0,
            c.cap
        );
    }

    #[test]
    fn the_veins_hold_twice_the_largest_quota() {
        let d = def();
        for seed in [1, 2, 3, 99, 12345] {
            let l = QuarryLayout::new(&d, seed, 12);
            assert!(
                l.ore_units(&d) >= d.vein_factor * d.quota(12),
                "seed {seed}"
            );
            for v in &l.veins {
                let r = libm::sqrtf(v.centre.x * v.centre.x + v.centre.z * v.centre.z);
                assert!(r + v.r <= d.map.floor_r, "a vein off the floor");
            }
            assert_eq!(l.nests.len(), d.map.nests as usize);
            assert_eq!(l.spawns.len(), 12);
        }
        assert_ne!(QuarryLayout::new(&d, 1, 12), QuarryLayout::new(&d, 2, 12));
        assert_eq!(QuarryLayout::new(&d, 7, 12), QuarryLayout::new(&d, 7, 12));
    }

    /// The analytic vein volume matches the voxels the source makes.
    #[test]
    fn the_source_holds_the_ore_the_layout_counts() {
        let d = def();
        let l = QuarryLayout::new(&d, 5, 12);
        let src = QuarrySource {
            map: d.map,
            veins: l.veins.clone(),
        };
        let v = l.veins[0];
        // Count 0.25 m cells inside the vein and under the floor.
        let step = 0.25;
        let mut n = 0u32;
        let mut x = v.centre.x - v.r;
        while x < v.centre.x + v.r {
            let mut z = v.centre.z - v.r;
            while z < v.centre.z + v.r {
                let mut y = v.centre.y - v.h;
                while y < v.centre.y + v.h {
                    let p = Vec3::new(x + step / 2.0, y + step / 2.0, z + step / 2.0);
                    let g = src.height(p.x, p.z);
                    if p.y < g && src.material(p, g) == v.material {
                        n += 1;
                    }
                    y += step;
                }
                z += step;
            }
            x += step;
        }
        let counted = n as f32 * step * step * step;
        let analytic = v.volume_below(d.map.floor_y);
        assert!(
            (counted - analytic).abs() < 0.03 * analytic,
            "{counted} vs {analytic}"
        );
    }

    #[test]
    fn piles_merge_nearby() {
        let mut piles = Vec::new();
        drop_pile(&mut piles, Vec3::ZERO, 100.0, 6.0);
        drop_pile(&mut piles, Vec3::new(3.0, 0.0, 0.0), 50.0, 6.0);
        drop_pile(&mut piles, Vec3::new(30.0, 0.0, 0.0), 10.0, 6.0);
        assert_eq!(piles.len(), 2);
        assert_eq!(piles[0].units, 150.0);
    }
}
