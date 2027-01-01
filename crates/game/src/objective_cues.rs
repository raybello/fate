//! Objective cues (FATE-158): where the player should go and what to do
//! there, for the client to show in the world and on the HUD.
//!
//! [`mission_targets`] reads the running mission (and the camp's stations)
//! and returns [`CueTarget`]s: a place, how big it is, whether the player
//! is in it, and for a route the stretches done. It never writes the
//! world: the sim stays authoritative and the client only draws.
//! `data/objective_cues.ron` ([`CueConfig`]) says which cues each kind of
//! target shows ([`CueKind`]) and how they look. A new activity (Phase 3's
//! Quarry Rush and Scrapyard Brawl) adds cues by returning its own
//! [`CueTarget`]s; nothing here changes.

use bevy_ecs::prelude::*;
use fate_core::{Vec3, WorldOrigin};
use serde::Deserialize;

use crate::mission::{self, MissionRun, ObjectiveKind};

/// `data/objective_cues.ron`, embedded.
pub const CUES_FILE: (&str, &str) = (
    "data/objective_cues.ron",
    include_str!("../../../data/objective_cues.ron"),
);

/// What a target is, which picks its cues.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub enum CueTargetKind {
    /// A spot to park in.
    Park,
    /// An area to reach.
    GoTo,
    /// A direction to head in (no place to stop).
    Waypoint,
    /// A route to dig along.
    Dig,
    /// Something to use: a machine to possess, a crate to load, a switch.
    Interact,
    /// A place to gather from (a salvage node in reach).
    Collect,
    /// An area to hold.
    Defend,
    /// A camp station (the workbench, the garage pad).
    Station,
    /// Another player's vehicle in a match (FATE-60): someone to wreck.
    Opponent,
    /// A vehicle of the other team in a team match (FATE-62).
    Enemy,
    /// A world cache with something left in it (a crate, a car trunk, a
    /// locker, luggage): somewhere to stop and loot.
    Loot,
}

/// One way of showing a target.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
pub enum CueKind {
    /// A pulsing ring on the ground round it.
    Ring,
    /// The route's outline on the ground ([`CueTarget::path`]).
    Path,
    /// A marker over it with its name and distance.
    Marker,
    /// An arrow at the screen's edge while it is off-screen.
    Arrow,
    /// The kind's HUD hint line, when the objective has none.
    Hint,
}

/// The ground ring's look.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RingStyle {
    /// Segments round the circle.
    pub segments: u32,
    /// Band width, m.
    pub width_m: f32,
    /// Height above the ground, m.
    pub lift_m: f32,
    /// Height of the low wall standing on the ring, m.
    pub wall_m: f32,
    /// The wall's glow, share of the full glow.
    pub wall_glow: f32,
    /// Least drawn radius, m.
    pub min_radius_m: f32,
    /// One breath, s.
    pub pulse_s: f32,
    /// The glow at the bottom of a breath, share of the full glow.
    pub pulse_low: f32,
    /// How far out the sweeping ring travels, share of the radius.
    pub sweep_grow: f32,
    /// The sweeping ring's width, m.
    pub sweep_width_m: f32,
    /// The confirm state's glow, share of the full glow.
    pub confirm_glow: f32,
    /// Terrain re-sample period, s.
    pub resample_s: f32,
    /// How long a ring the player reached stays lit in the confirm colour
    /// after its objective completes, s.
    pub confirm_hold_s: f32,
}

/// The path outline's look.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathStyle {
    /// Dash length, m.
    pub dash_m: f32,
    /// Gap between dashes, m.
    pub gap_m: f32,
    /// Dash width, m.
    pub width_m: f32,
    /// Distance of the two edge lines from the centre line, m.
    pub edge_m: f32,
    /// Height above the ground, m.
    pub lift_m: f32,
    /// How fast the dashes flow towards the finish, m/s.
    pub flow_mps: f32,
    /// A dug stretch's glow, share of the full glow.
    pub dug_glow: f32,
    /// The start beacon's height, m.
    pub beacon_height_m: f32,
    /// The start beacon's width, m.
    pub beacon_width_m: f32,
}

/// The world marker's look.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkerStyle {
    /// Glyph size, px at 1080p.
    pub size_px: f32,
    /// Height above the target, m.
    pub lift_m: f32,
    /// Hidden when the player is closer than this, m (the ring says enough).
    pub hide_within_m: f32,
}

/// How the markers of targets that come in groups thin out.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrowdStyle {
    /// The kinds that come in groups.
    pub kinds: Vec<CueTargetKind>,
    /// Full strength up to this distance, m.
    pub near_m: f32,
    /// Faded to `far_alpha` from this distance, m.
    pub far_m: f32,
    /// Opacity at `far_m` and beyond, 0 to 1.
    pub far_alpha: f32,
    /// Lines of text that may stack above the nearest marker's.
    pub stack_rows: u8,
}

impl CrowdStyle {
    /// The opacity of a target `dist` metres away.
    pub fn alpha(&self, dist: f32) -> f32 {
        let k = ((dist - self.near_m) / (self.far_m - self.near_m)).clamp(0.0, 1.0);
        1.0 + (self.far_alpha - 1.0) * k
    }
}

/// The edge arrow's look.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArrowStyle {
    /// Arrow size, px at 1080p.
    pub size_px: f32,
    /// Distance from the screen's edge, px at 1080p.
    pub margin_px: f32,
}

/// Which cues a kind of target shows.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindCues {
    /// The kind.
    pub kind: CueTargetKind,
    /// Its cues.
    pub cues: Vec<CueKind>,
    /// The hint line ([`CueKind::Hint`]).
    pub hint: Option<String>,
}

/// `data/objective_cues.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CueConfig {
    /// Format version (1).
    pub version: u32,
    /// `data/ui_theme.ron` key of the objective colour.
    pub objective_color: String,
    /// `data/ui_theme.ron` key of the confirm colour.
    pub confirm_color: String,
    /// Emission over the colour's linear value at full glow.
    pub glow: f32,
    /// The ground ring.
    pub ring: RingStyle,
    /// The path outline.
    pub path: PathStyle,
    /// The world marker.
    pub marker: MarkerStyle,
    /// The markers of targets that come in groups.
    pub crowd: CrowdStyle,
    /// The edge arrow.
    pub arrow: ArrowStyle,
    /// Largest radius that is a parking spot, m.
    pub park_max_radius_m: f32,
    /// Distance at which the camp's stations show, m.
    pub station_range_m: f32,
    /// Distance at which the nearest world cache not yet emptied shows, m.
    pub loot_range_m: f32,
    /// Cues by kind of target.
    pub kinds: Vec<KindCues>,
}

impl CueConfig {
    /// Parses `data/objective_cues.ron`.
    pub fn parse(src: &str) -> Result<Self, String> {
        let c: Self = ron::from_str(src).map_err(|e| format!("{}: {e}", CUES_FILE.0))?;
        if c.version != 1 {
            return Err(format!(
                "{}: unsupported version {}",
                CUES_FILE.0, c.version
            ));
        }
        if c.ring.segments < 8 || c.ring.pulse_s <= 0.0 || c.path.dash_m <= 0.0 {
            return Err(format!("{}: ring or path out of range", CUES_FILE.0));
        }
        if c.crowd.far_m <= c.crowd.near_m || !(0.0..=1.0).contains(&c.crowd.far_alpha) {
            return Err(format!("{}: crowd out of range", CUES_FILE.0));
        }
        Ok(c)
    }

    /// The embedded config.
    pub fn builtin() -> &'static Self {
        static C: std::sync::OnceLock<CueConfig> = std::sync::OnceLock::new();
        C.get_or_init(|| Self::parse(CUES_FILE.1).expect("embedded data/objective_cues.ron"))
    }

    /// The cues of `kind` (none when the data leaves it out).
    pub fn cues(&self, kind: CueTargetKind) -> &[CueKind] {
        self.kinds
            .iter()
            .find(|k| k.kind == kind)
            .map_or(&[], |k| &k.cues)
    }

    /// Whether `kind` shows `cue`.
    pub fn shows(&self, kind: CueTargetKind, cue: CueKind) -> bool {
        self.cues(kind).contains(&cue)
    }

    /// The hint line of `kind`, when it shows one.
    pub fn hint(&self, kind: CueTargetKind) -> Option<&str> {
        self.kinds
            .iter()
            .find(|k| k.kind == kind && k.cues.contains(&CueKind::Hint))
            .and_then(|k| k.hint.as_deref())
    }
}

/// A route on the ground, in order from start to finish.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CuePath {
    /// Points on the untouched ground, local.
    pub points: Vec<Vec3>,
    /// Whether the ground at each point is done (dug to depth).
    pub done: Vec<bool>,
    /// How far below the ground a done point's floor is, m.
    pub depth_m: f32,
}

impl CuePath {
    /// The first point not done, if any: where to start or carry on.
    pub fn next(&self) -> Option<usize> {
        self.done.iter().position(|d| !d)
    }
}

/// Something the player should go to or work on.
#[derive(Clone, Debug, PartialEq)]
pub struct CueTarget {
    /// What it is.
    pub kind: CueTargetKind,
    /// Its centre on the ground, local.
    pub pos: Vec3,
    /// Its radius on the ground, m (0 for a point).
    pub radius: f32,
    /// The player is in it (the confirm state).
    pub inside: bool,
    /// Its name on the marker.
    pub label: String,
    /// A route, for [`CueTargetKind::Dig`].
    pub path: Option<CuePath>,
}

/// "loading_bay" → "Loading bay".
fn label_of(id: &str) -> String {
    let s = id.replace('_', " ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn flat_dist(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// The position of a tagged or possessable thing: its body's, else its
/// transform's.
fn entity_pos(world: &World, e: Entity) -> Option<Vec3> {
    if let Some(p) = world.get::<crate::possess::Possessable>(e)
        && let Some(ph) = world.get_resource::<crate::physics::Physics>()
    {
        use fate_sim::PhysicsWorld as _;
        if ph.world.body_exists(p.body) {
            return Some(ph.world.body_state(p.body).pos);
        }
    }
    if let Some(vs) = world.get_resource::<crate::vehicle::Vehicles>()
        && let Some(v) = vs.0.iter().find(|v| v.entity == e)
        && let Some(ph) = world.get_resource::<crate::physics::Physics>()
    {
        use fate_sim::PhysicsWorld as _;
        if ph.world.body_exists(v.assembly.root) {
            return Some(ph.world.body_state(v.assembly.root).pos);
        }
    }
    world.get::<fate_core::Transform>(e).map(|t| t.pos)
}

/// The player's vehicle position, local, if there is one.
pub fn player_pos(world: &World) -> Option<Vec3> {
    mission::player_frame(world).map(|s| s.pos)
}

/// What to show the player: their activity's objectives while a match has
/// them, otherwise [`mission_targets`].
pub fn targets(world: &World) -> Vec<CueTarget> {
    if world.contains_resource::<crate::brawl::BrawlRun>() {
        let slot = world.get_resource::<crate::activity::LocalSlot>();
        let slot = slot.map_or_else(|| crate::possess::first_slot(world), |s| s.0);
        return crate::brawl::cue_targets(world, slot);
    }
    mission_targets(world)
}

/// The targets of the objective in hand, or of the camp's stations when
/// none is: empty during a cutscene, before a beat starts and without a
/// player vehicle. In an activity scene, the activity's targets.
pub fn mission_targets(world: &World) -> Vec<CueTarget> {
    // An activity's own targets (FATE-63's Quarry Rush).
    if let Some(t) = crate::quarry::cue_targets(world) {
        return t;
    }
    let cfg = CueConfig::builtin();
    let Some(player) = mission::player_frame(world).map(|s| s.pos) else {
        return Vec::new();
    };
    let origin = world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();
    let run = world.get_resource::<MissionRun>();
    let objective = run.and_then(|r| {
        (r.cutscene.is_none() && r.beat_started && !r.complete)
            .then(|| r.objective_def())
            .flatten()
    });
    let (Some(run), Some(o)) = (run, objective) else {
        if run.is_some_and(|r| r.cutscene.is_some()) {
            return Vec::new();
        }
        let mut out = station_targets(world, cfg, player);
        out.extend(loot_target(world, cfg, player));
        return out;
    };
    let area = |id: &str, kind: Option<CueTargetKind>| -> Option<CueTarget> {
        let a = run.areas.get(id)?;
        let pos = a.local(&origin);
        let kind = kind.unwrap_or(if a.radius <= cfg.park_max_radius_m {
            CueTargetKind::Park
        } else {
            CueTargetKind::GoTo
        });
        Some(CueTarget {
            kind,
            pos,
            radius: a.radius,
            inside: a.contains(&origin, player, run.def.rules.area_height_m),
            label: label_of(id),
            path: None,
        })
    };
    let collect = |world: &World| -> Option<CueTarget> {
        let wanted = mission::wanted_materials(world, run);
        let n = mission::useful_node(world, player, &wanted)?;
        let range = crate::items::ScavengeRules::builtin().scavenge_range_m;
        let radius = n.reach + range;
        Some(CueTarget {
            kind: CueTargetKind::Collect,
            pos: n.pos,
            radius,
            inside: flat_dist(player, n.pos) <= radius,
            label: "Salvage".into(),
            path: None,
        })
    };
    let mut out = Vec::new();
    match &o.kind {
        ObjectiveKind::ReachArea(a) => out.extend(area(a, None)),
        ObjectiveKind::Deliver(_, a) => out.extend(area(a, Some(CueTargetKind::Park))),
        ObjectiveKind::Haul(item, _, to, depot) => {
            let carried = mission::mission_vehicle_count(world, item);
            out.extend(if carried > 0 {
                area(to, Some(CueTargetKind::Park))
            } else {
                area(depot, Some(CueTargetKind::GoTo))
            });
        }
        ObjectiveKind::DriveDistance(_) => {
            out.extend(
                run.waypoint
                    .as_deref()
                    .and_then(|w| area(w, Some(CueTargetKind::Waypoint))),
            );
        }
        ObjectiveKind::Scavenge(_) => out.extend(collect(world)),
        ObjectiveKind::Craft(r) => {
            // Short of materials: back to the salvage.
            if let (Some(r), Some(inv)) = (
                crate::craft::recipe(r),
                world.get_resource::<crate::items::Inventory>(),
            ) && !crate::craft::missing(inv, &r.inputs).is_empty()
            {
                out.extend(collect(world));
            }
        }
        ObjectiveKind::Possess(id) => {
            let thing = run
                .tags
                .get(id.trim_start_matches("possess."))
                .map(|t| t.entity)
                .or_else(|| {
                    world.iter_entities().find_map(|e| {
                        e.get::<crate::possess::Possessable>()
                            .filter(|p| &p.def == id)
                            .map(|_| e.id())
                    })
                });
            let host = world
                .get_resource::<crate::possess::Possession>()
                .map(|p| p.host);
            if let Some(e) = thing.filter(|e| Some(*e) != host)
                && let Some(pos) = entity_pos(world, e)
            {
                out.push(CueTarget {
                    kind: CueTargetKind::Interact,
                    pos,
                    radius: 0.0,
                    inside: false,
                    label: format!("Possess: {}", label_of(id.trim_start_matches("possess."))),
                    path: None,
                });
            }
        }
        ObjectiveKind::Load(tag) => {
            if let Some(t) = run.tags.get(tag).filter(|t| !t.loaded)
                && let Some(pos) = entity_pos(world, t.entity)
            {
                out.push(CueTarget {
                    kind: CueTargetKind::Interact,
                    pos,
                    radius: 0.0,
                    inside: false,
                    label: label_of(tag),
                    path: None,
                });
            }
        }
        ObjectiveKind::DigChannel(id) => {
            if let (Some(c), Some(t)) = (
                run.channels.get(id),
                world.get_resource::<crate::terrain::Terrain>(),
            ) {
                let points: Vec<Vec3> = c.samples.iter().map(|s| origin.to_local(*s)).collect();
                let done: Vec<bool> = (0..points.len()).map(|i| c.dug(&t.world, i)).collect();
                let path = CuePath {
                    points,
                    done,
                    depth_m: c.depth_m,
                };
                let at = path
                    .next()
                    .or(path.points.len().checked_sub(1))
                    .map(|i| path.points[i]);
                if let Some(pos) = at {
                    out.push(CueTarget {
                        kind: CueTargetKind::Dig,
                        pos,
                        radius: 0.0,
                        inside: false,
                        label: "Dig here".into(),
                        path: Some(path),
                    });
                }
            }
        }
        ObjectiveKind::Hold(id) => {
            if let Some(def) = run.def.holds.iter().find(|h| &h.id == id) {
                out.extend(area(&def.area, Some(CueTargetKind::Defend)));
                // Each station still off: where to switch it on.
                for tag in &def.needs_on {
                    if let Some(t) = run.tags.get(tag)
                        && !crate::pump::is_on(world, t.entity)
                        && let Some(pos) = entity_pos(world, t.entity)
                    {
                        out.push(CueTarget {
                            kind: CueTargetKind::Interact,
                            pos,
                            radius: 0.0,
                            inside: false,
                            label: format!("Switch on: {}", label_of(tag)),
                            path: None,
                        });
                    }
                }
            }
        }
        ObjectiveKind::EquipPart(..) | ObjectiveKind::Contribute(..) => {}
    }
    out
}

/// The camp's stations near the player: the workbench and the garage pad,
/// each ringed where the player stops to use it.
fn station_targets(world: &World, cfg: &CueConfig, player: Vec3) -> Vec<CueTarget> {
    let mut out = Vec::new();
    let bench_r = crate::craft::CraftRules::builtin().workbench_radius_m;
    for w in world
        .iter_entities()
        .filter_map(|e| e.get::<crate::garage::Workbench>())
    {
        out.push(CueTarget {
            kind: CueTargetKind::Station,
            pos: w.pos,
            radius: bench_r,
            inside: flat_dist(player, w.pos) <= bench_r,
            label: "Workbench".into(),
            path: None,
        });
    }
    for (pos, reach) in crate::structure::garage_pads(world) {
        out.push(CueTarget {
            kind: CueTargetKind::Station,
            pos,
            radius: reach,
            inside: flat_dist(player, pos) <= reach,
            label: "Garage".into(),
            path: None,
        });
    }
    out.retain(|t| flat_dist(player, t.pos) <= cfg.station_range_m);
    out
}

/// The nearest world cache ([`crate::world_caches::Cache`]) with charges
/// left within [`CueConfig::loot_range_m`], ringed where the player stops to
/// scavenge it and named by its kind.
fn loot_target(world: &World, cfg: &CueConfig, player: Vec3) -> Option<CueTarget> {
    let range = crate::items::ScavengeRules::builtin().scavenge_range_m;
    let mut best: Option<(f32, CueTarget)> = None;
    for e in world.iter_entities() {
        let (Some(c), Some(n)) = (
            e.get::<crate::world_caches::Cache>(),
            e.get::<crate::scavenge::SalvageNode>(),
        ) else {
            continue;
        };
        let d = flat_dist(player, n.pos);
        if n.left() == 0 || d > cfg.loot_range_m || best.as_ref().is_some_and(|(b, _)| d >= *b) {
            continue;
        }
        let radius = n.reach + range;
        let label = crate::world_caches::kind_def(c.kind)
            .map_or("Cache", |k| k.kind.label())
            .to_string();
        best = Some((
            d,
            CueTarget {
                kind: CueTargetKind::Loot,
                pos: n.pos,
                radius,
                inside: d <= radius,
                label,
                path: None,
            },
        ));
    }
    best.map(|(_, t)| t)
}

/// The targets of a match (FATE-60): every vehicle but `own`, the player's.
/// `inside` is never set: an opponent has no ring to stand in.
pub fn match_targets(world: &World, own: Entity) -> Vec<CueTarget> {
    vehicle_targets(world, CueTargetKind::Opponent, "Opponent", |e| e != own)
}

/// A target over every vehicle `pick` takes.
pub(crate) fn vehicle_targets(
    world: &World,
    kind: CueTargetKind,
    label: &str,
    pick: impl Fn(Entity) -> bool,
) -> Vec<CueTarget> {
    let Some(vs) = world.get_resource::<crate::vehicle::Vehicles>() else {
        return Vec::new();
    };
    vs.0.iter()
        .filter(|v| pick(v.entity))
        .filter_map(|v| {
            Some(CueTarget {
                kind,
                pos: entity_pos(world, v.entity)?,
                radius: 0.0,
                inside: false,
                label: label.into(),
                path: None,
            })
        })
        .collect()
}

/// The HUD hint line the cues add when the objective has none of its own:
/// the first target's kind's hint, if it shows one.
pub fn hint_line(targets: &[CueTarget]) -> Option<&'static str> {
    let cfg = CueConfig::builtin();
    targets.iter().find_map(|t| cfg.hint(t.kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crowd_fades_with_distance() {
        let c = &CueConfig::builtin().crowd;
        assert_eq!(c.alpha(0.0), 1.0);
        assert_eq!(c.alpha(c.near_m), 1.0);
        assert!((c.alpha(c.far_m * 2.0) - c.far_alpha).abs() < 1e-6);
        assert!(c.alpha(60.0) > c.alpha(90.0));
    }

    #[test]
    fn the_data_parses_and_every_kind_has_cues() {
        let c = CueConfig::builtin();
        for k in [
            CueTargetKind::Park,
            CueTargetKind::GoTo,
            CueTargetKind::Waypoint,
            CueTargetKind::Dig,
            CueTargetKind::Interact,
            CueTargetKind::Collect,
            CueTargetKind::Defend,
            CueTargetKind::Station,
            CueTargetKind::Opponent,
            CueTargetKind::Enemy,
            CueTargetKind::Loot,
        ] {
            assert!(!c.cues(k).is_empty(), "{k:?}");
        }
        assert!(c.shows(CueTargetKind::Park, CueKind::Ring));
        assert!(c.shows(CueTargetKind::Dig, CueKind::Path));
        assert_eq!(c.hint(CueTargetKind::Park), Some("Park inside the ring"));
        assert_eq!(c.hint(CueTargetKind::GoTo), None);
    }

    #[test]
    fn labels_read_as_words() {
        assert_eq!(label_of("loading_bay"), "Loading bay");
        assert_eq!(label_of(""), "");
    }

    #[test]
    fn a_path_starts_at_its_first_stretch_not_done() {
        let p = CuePath {
            points: vec![Vec3::ZERO; 4],
            done: vec![true, true, false, true],
            depth_m: 1.0,
        };
        assert_eq!(p.next(), Some(2));
    }
}
