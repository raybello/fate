//! Activity definitions (`data/activities/*.ron`, FATE-56): which scene a
//! match plays in, how long each phase lasts and what scores.

use std::sync::OnceLock;

use bevy_ecs::prelude::{Entity, World};
use serde::Deserialize;

use crate::vehicle::DriverInput;

/// Every activity file, compiled in: (path, text).
pub const ACTIVITIES: &[(&str, &str)] = &[
    (
        "data/activities/net_duel.ron",
        include_str!("../../../data/activities/net_duel.ron"),
    ),
    (
        "data/activities/net_open.ron",
        include_str!("../../../data/activities/net_open.ron"),
    ),
    (
        "data/activities/net_trio.ron",
        include_str!("../../../data/activities/net_trio.ron"),
    ),
    (
        "data/activities/quarry_rush.ron",
        include_str!("../../../data/activities/quarry_rush.ron"),
    ),
    (
        "data/activities/scrapyard_brawl.ron",
        include_str!("../../../data/activities/scrapyard_brawl.ron"),
    ),
    (
        "data/activities/yard_skirmish.ron",
        include_str!("../../../data/activities/yard_skirmish.ron"),
    ),
];

/// What scores.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoreDef {
    /// Points for wrecking an enemy vehicle.
    pub wreck: f32,
    /// A team wins at this many points; `None` plays to time.
    pub to_win: Option<f32>,
}

/// What a finished match reports to the meta store (FATE-61): its loot
/// table and how a player's score becomes their contribution. FATE-62 and
/// FATE-63 give the MVP activities their full contribution formulas.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultsDef {
    /// The loot table (`data/loot/*.ron`'s `source`).
    pub loot: String,
    /// The Origin trait its drops carry, if any.
    pub origin: Option<String>,
    /// Contribution per point of score, before the store's cap.
    pub contribution_per_point: f32,
}

/// When an aim is logged as too fast to be a hand.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AimSnapDef {
    /// Turn rate held over the whole window, °/s.
    pub deg_per_s: f32,
    /// The window, ticks.
    pub window_ticks: u32,
}

/// One activity.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityDef {
    /// Format version (1).
    pub version: u32,
    /// Stable id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The scenario it plays in.
    pub scenario: String,
    /// Players needed to start once the join wait is over. Matchmaking
    /// starts a server as soon as this many are queued.
    pub min_players: usize,
    /// Teams the players are drafted into; 0 for none.
    pub teams: u8,
    /// Longest wait for players to join, s.
    pub join_wait_s: f32,
    /// Countdown before vehicles may move, s.
    pub countdown_s: f32,
    /// Match length, s; `None` has no time limit.
    pub duration_s: Option<f32>,
    /// How long the server stays up after the end, s.
    pub results_s: f32,
    /// How long a disconnected player's slot is kept, s.
    pub reconnect_s: f32,
    /// What scores.
    pub score: ScoreDef,
    /// Aim-snap logging.
    pub aim_snap: AimSnapDef,
    /// What the match reports when it ends; `None` reports nothing.
    #[serde(default)]
    pub results: Option<ResultsDef>,
    /// Quarry Rush's rules (FATE-63), for an activity that plays them.
    #[serde(default)]
    pub quarry: Option<crate::quarry::QuarryDef>,
    /// New players may join after the match has started (FATE-57): they get
    /// the world as it is and play from there. Off, only reconnects come in
    /// once it runs.
    #[serde(default)]
    pub late_join: bool,
    /// Scrapyard Brawl's rules (FATE-62), for an activity that plays them.
    #[serde(default)]
    pub brawl: Option<crate::brawl::BrawlDef>,
}

impl ActivityDef {
    /// Parses and validates a file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let d: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if d.version != 1 {
            return Err(format!("unsupported version {}", d.version));
        }
        let times = [d.join_wait_s, d.countdown_s, d.results_s, d.reconnect_s];
        if times.iter().any(|t| !t.is_finite() || *t < 0.0) {
            return Err("times must be 0 or more".into());
        }
        if d.duration_s.is_some_and(|t| !t.is_finite() || t <= 0.0) {
            return Err("duration_s must be above 0".into());
        }
        if d.score.to_win.is_some_and(|s| s <= 0.0) {
            return Err("score.to_win must be above 0".into());
        }
        if d.min_players == 0 {
            return Err("min_players must be 1 or more".into());
        }
        if d.aim_snap.deg_per_s <= 0.0 || d.aim_snap.window_ticks == 0 {
            return Err("aim_snap needs a rate and a window".into());
        }
        if d.results.as_ref().is_some_and(|r| {
            r.loot.is_empty()
                || !r.contribution_per_point.is_finite()
                || r.contribution_per_point < 0.0
        }) {
            return Err("results needs a loot table and a contribution of 0 or more".into());
        }
        if let Some(q) = &d.quarry {
            q.check()?;
        }
        if let Some(b) = &d.brawl {
            b.check()?;
            if d.quarry.is_some() {
                return Err("an activity plays one set of rules".into());
            }
        }
        Ok(d)
    }

    /// `scenario` with no match around it: it runs from the first tick,
    /// with any number of players, and never ends by itself.
    pub fn free_run(scenario: &str) -> Self {
        Self {
            version: 1,
            id: scenario.into(),
            name: scenario.into(),
            scenario: scenario.into(),
            min_players: 0,
            teams: 0,
            join_wait_s: 0.0,
            countdown_s: 0.0,
            duration_s: None,
            results_s: 0.0,
            reconnect_s: 30.0,
            score: ScoreDef {
                wreck: 1.0,
                to_win: None,
            },
            aim_snap: AimSnapDef {
                deg_per_s: 720.0,
                window_ticks: 12,
            },
            results: None,
            quarry: None,
            late_join: false,
            brawl: None,
        }
    }
}

/// Where the match is, for the simulation's activity systems: the activity
/// server sets it as the match moves through its phases, and an offline
/// scene sets it itself. Nothing in it is hashed.
#[derive(bevy_ecs::prelude::Resource, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchClock {
    /// The first tick of play, once the match runs.
    pub running_from: Option<u32>,
    /// Players in the match when it started.
    pub players: usize,
    /// The match is over: activity systems stop.
    pub over: bool,
    /// The activity server drives the clock; an offline scene leaves it.
    pub server: bool,
}

impl MatchClock {
    /// Whether the match is being played at `tick`.
    pub fn live(&self, tick: u32) -> bool {
        self.running_from.is_some_and(|f| tick >= f) && !self.over
    }
}

/// In a networked client's world, the slot the server has just respawned,
/// and where ([`follow_respawn`]).
#[derive(bevy_ecs::prelude::Resource)]
struct ServerRespawn(usize, fate_sim::Isometry);

/// True in a networked client's world: respawns and clearing husks are the
/// server's to decide.
fn server_decides(world: &World) -> bool {
    world
        .get_resource::<crate::damage::ServerAuthority>()
        .is_some()
}

/// Wrecked vehicles whose player is due a fresh one: wrecked at least
/// `after` ticks ago and not yet replaced, by slot. A networked client has
/// none but the one the server names ([`follow_respawn`]).
pub fn respawn_due(world: &mut World, after: u32) -> Vec<(Entity, DriverInput)> {
    if server_decides(world) {
        let Some(slot) = world.get_resource::<ServerRespawn>().map(|r| r.0) else {
            return Vec::new();
        };
        return driven_by(world, slot).into_iter().collect();
    }
    let now = world.resource::<fate_core::Tick>().0;
    let mut due: Vec<(Entity, DriverInput)> = world
        .query::<(Entity, &crate::damage::Wrecked, &DriverInput)>()
        .iter(world)
        .filter(|(_, w, _)| !w.respawned && now >= w.tick + after)
        .map(|(e, _, d)| (e, *d))
        .collect();
    due.sort_by_key(|d| d.1.0);
    due
}

/// The vehicle `slot` drives.
fn driven_by(world: &mut World, slot: usize) -> Option<(Entity, DriverInput)> {
    world
        .query::<(Entity, &DriverInput)>()
        .iter(world)
        .find(|(_, d)| d.0 == slot)
        .map(|(e, d)| (e, *d))
}

/// A networked client: the server gave the player in `slot` a fresh vehicle,
/// so this world does too, by the scene's own rules, at `at`. Returns the
/// vehicle they had and the fresh one.
pub fn follow_respawn(
    world: &mut World,
    slot: usize,
    at: fate_sim::Isometry,
) -> Option<(Entity, Entity)> {
    let (old, _) = driven_by(world, slot)?;
    world.insert_resource(ServerRespawn(slot, at));
    if world.get_resource::<crate::brawl::BrawlRespawn>().is_some() {
        crate::brawl::brawl_respawn(world);
    } else if world
        .get_resource::<crate::quarry::QuarryRespawn>()
        .is_some()
    {
        crate::quarry::quarry_respawn(world);
    }
    world.remove_resource::<ServerRespawn>();
    let (fresh, _) = driven_by(world, slot)?;
    (fresh != old).then_some((old, fresh))
}

/// Whether respawns happen now: while the match plays, and whenever the
/// server says so.
pub fn respawns_run(world: &World, playing: bool) -> bool {
    playing || world.get_resource::<ServerRespawn>().is_some()
}

/// Where the server put the vehicle it has just respawned, in a networked
/// client's world.
fn server_spot(world: &World) -> Option<fate_sim::Isometry> {
    world.get_resource::<ServerRespawn>().map(|r| r.1)
}

/// What a wrecked player gets in this scene, if it respawns anyone.
pub fn respawn_vehicle(world: &World) -> Option<fate_sim::vehicle::VehicleDef> {
    if let Some(r) = world.get_resource::<crate::brawl::BrawlRespawn>() {
        return Some(r.0.clone());
    }
    world
        .get_resource::<crate::quarry::QuarryRespawn>()?
        .0
        .clone()
}

/// Makes `slot` the driver of vehicle `e`, or nobody, and gives it `team`,
/// as a respawn does.
pub fn seat(world: &mut World, e: Entity, slot: Option<usize>, team: Option<crate::weapons::Team>) {
    let quarry = world.contains_resource::<crate::quarry::QuarryRun>();
    let mut v = world.entity_mut(e);
    if let Some(t) = team {
        v.insert(t);
    }
    let Some(slot) = slot else {
        v.remove::<DriverInput>();
        return;
    };
    v.insert(DriverInput(slot));
    if !v.contains::<crate::weapons::WeaponControl>() {
        v.insert(crate::weapons::WeaponControl::default());
    }
    if quarry && !v.contains::<crate::quarry::OreLoad>() {
        v.insert(crate::quarry::OreLoad::default());
    }
}

/// Orders spawn points for a respawn: by distance from the player's `own`,
/// which comes first, and as given (by number) where that is equal.
pub fn nearest_first(own: fate_core::Vec3, spots: &mut [fate_sim::Isometry]) {
    let far = |s: &fate_sim::Isometry| libm::hypotf(s.pos.x - own.x, s.pos.z - own.z);
    spots.sort_by(|a, b| far(a).total_cmp(&far(b)));
}

/// Where the player of `wreck` respawns: where the server put them, or else
/// the first of `spots` ([`nearest_first`]) with no vehicle or husk within
/// `clear_m`. `None` while none is clear, and they wait: a husk on the spot
/// would wreck them again. Their own husk stops counting `husk_life` ticks
/// after the wreck, so the scene must run [`clear_wrecks`] with that time
/// after its respawns, on the same tick.
pub fn respawn_spot(
    world: &World,
    wreck: Entity,
    spots: impl IntoIterator<Item = fate_sim::Isometry>,
    clear_m: f32,
    husk_life: u32,
) -> Option<fate_sim::Isometry> {
    let now = world.resource::<fate_core::Tick>().0;
    let leaving = world
        .get::<crate::damage::Wrecked>(wreck)
        .filter(|w| now >= w.tick + husk_life)
        .map(|_| wreck);
    server_spot(world).or_else(|| clear_spot(world, spots, clear_m, leaving))
}

/// The first of `spots` with no vehicle or husk within `clear_m` of it.
/// `leaving` does not count: a husk that goes as soon as it is replaced.
fn clear_spot(
    world: &World,
    spots: impl IntoIterator<Item = fate_sim::Isometry>,
    clear_m: f32,
    leaving: Option<Entity>,
) -> Option<fate_sim::Isometry> {
    use fate_sim::PhysicsWorld as _;
    let p = world.get_resource::<crate::physics::Physics>()?;
    let taken: Vec<fate_core::Vec3> = world
        .get_resource::<crate::vehicle::Vehicles>()?
        .0
        .iter()
        .filter(|v| Some(v.entity) != leaving && p.world.body_exists(v.assembly.root))
        .map(|v| p.world.body_state(v.assembly.root).pos)
        .collect();
    spots.into_iter().find(|s| {
        let near = |t: &fate_core::Vec3| libm::hypotf(t.x - s.pos.x, t.z - s.pos.z) < clear_m;
        !taken.iter().any(near)
    })
}

/// Gives the player of `wreck` a fresh `def` at `at`: their spark ends, their input slot,
/// team and weapon controls move over, the wreck is marked replaced, and the
/// terrain's colliders follow the new bodies. `None` if it cannot be built.
pub fn respawn_at(
    world: &mut World,
    wreck: Entity,
    driver: DriverInput,
    def: &fate_sim::vehicle::VehicleDef,
    at: fate_sim::Isometry,
) -> Option<Entity> {
    let fresh = crate::vehicle::spawn_vehicle_in(world, def, crate::garage::library(), at).ok()?;
    crate::spark::end(world, driver.0, crate::spark::SparkEnd::Replaced);
    let team = world.get::<crate::weapons::Team>(wreck).copied();
    let mut w = world.entity_mut(wreck);
    w.remove::<DriverInput>();
    if let Some(mut wr) = w.get_mut::<crate::damage::Wrecked>() {
        wr.respawned = true;
    }
    let mut f = world.entity_mut(fresh);
    f.insert((driver, crate::weapons::WeaponControl::default()));
    if let Some(t) = team {
        f.insert(t);
    }
    let bodies: Vec<(fate_sim::BodyHandle, bool)> = {
        let v = world.resource::<crate::vehicle::Vehicles>();
        let a = &v.0.last().expect("spawned").assembly;
        std::iter::once((a.root, false))
            .chain(a.wheels.iter().map(|w| (w.body, true)))
            .collect()
    };
    if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
        t.focus.extend(bodies);
    }
    Some(fresh)
}

/// Removes the husks of replaced wrecks older than `after` ticks, so a long
/// match does not pile up bodies (the 12-bot Brawl ran 112 respawns in 10
/// minutes). Parts that broke off stay as debris. A networked client waits
/// for the server's `Despawn`.
pub fn clear_wrecks(world: &mut World, after: u32) {
    if server_decides(world) {
        return;
    }
    let now = world.resource::<fate_core::Tick>().0;
    let old: Vec<Entity> = world
        .query::<(Entity, &crate::damage::Wrecked)>()
        .iter(world)
        .filter(|(_, w)| w.respawned && now >= w.tick + after)
        .map(|(e, _)| e)
        .collect();
    for e in old {
        crate::vehicle::despawn_vehicle(world, e);
    }
}

/// What a scene's own bots chose to do next, by slot: the activity server's
/// in-process bots send these, so bots that read the world (Quarry Rush's)
/// play on the server as they do offline.
#[derive(bevy_ecs::prelude::Resource, Clone)]
pub struct BotInputs(pub std::sync::Arc<dyn Fn() -> Vec<fate_core::InputFrame> + Send + Sync>);

/// The player slot this client plays (0 offline and in a single-player
/// scene; a networked client sets the slot the server gave it).
#[derive(bevy_ecs::prelude::Resource, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalSlot(pub usize);

/// Every compiled-in activity.
pub fn library() -> &'static [ActivityDef] {
    static L: OnceLock<Vec<ActivityDef>> = OnceLock::new();
    L.get_or_init(|| {
        ACTIVITIES
            .iter()
            .map(|(path, text)| ActivityDef::parse(text).unwrap_or_else(|e| panic!("{path}: {e}")))
            .collect()
    })
}

/// The activity `id`, or scenario `id` as a [`ActivityDef::free_run`].
pub fn find(id: &str) -> Option<ActivityDef> {
    library()
        .iter()
        .find(|d| d.id == id)
        .cloned()
        .or_else(|| crate::scenarios::make(id).map(|_| ActivityDef::free_run(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_compiled_in_and_names_a_scene() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/activities");
        let files = std::fs::read_dir(dir).expect("data/activities").count();
        assert_eq!(files, ACTIVITIES.len());
        for d in library() {
            let scene = crate::scenarios::make(&d.scenario).expect("its scene");
            assert!(d.min_players <= usize::from(scene.players()), "{}", d.id);
        }
    }

    #[test]
    fn a_scenario_id_is_a_free_run() {
        let d = find("smoke.pickup1").expect("scenario");
        assert_eq!((d.min_players, d.duration_s), (0, None));
        assert!(find("no.such.activity").is_none());
    }

    #[test]
    fn bad_numbers_are_refused() {
        let (_, good) = ACTIVITIES
            .iter()
            .find(|(p, _)| p.ends_with("yard_skirmish.ron"))
            .expect("the yard");
        assert!(ActivityDef::parse(good).is_ok());
        for (from, to) in [
            ("min_players: 2", "min_players: 0"),
            ("reconnect_s: 30.0", "reconnect_s: -1.0"),
            ("duration_s: Some(600.0)", "duration_s: Some(0.0)"),
            ("window_ticks: 12", "window_ticks: 0"),
        ] {
            assert!(good.contains(from), "{from}");
            assert!(ActivityDef::parse(&good.replace(from, to)).is_err(), "{to}");
        }
    }
}
