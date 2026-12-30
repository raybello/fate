//! Scavenging, pickups and mining into the inventory (FATE-34, spec 06b §14).
//!
//! ```text
//! FixedUpdate, before PhysicsStep (scavenge_pre):
//!   bodies of collected pickups from last tick → removed
//! PhysicsStep, terrain_pre (mining: Remove edits record mined_yield)
//! FixedUpdate, after PhysicsStep (scavenge_post):
//!   mined materials → inventory
//!   Interact held near a salvage node for 2.5 s → loot roll → inventory
//!     (last charge: debris pickups thrown out around the node)
//!   pickups within 3 m of the player → inventory
//! ```
//!
//! Every gram goes through [`crate::items::credit`]: the per-minute
//! plausibility guard, then the 5 t cap. Events for the HUD (progress bar,
//! loot lines) collect in [`ScavengeEvents`].

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use bevy_ecs::system::SystemParam;
use fate_core::{
    App, CurrentInputs, FixedUpdate, PrevTransform, Quat, Tick, Transform, Vec3, WorldOrigin,
};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape,
    groups,
};
use fate_world::prefab::PrefabDef;

use crate::items::{
    Clamp, Inventory, ItemInstance, MaterialDefs, Rarity, ScavengeRules, YieldGuard, credit,
    item_flags,
};
use crate::loot::{self, Roll};
use crate::physics::{BodyShapes, Physics, SimBody};
use crate::terrain::Terrain;

/// `InputFrame::buttons` bit: Interact (hold to scavenge). E on keyboard,
/// X / Square on a pad (06b controls table).
pub const BUTTON_INTERACT: u32 = 1 << 5;

/// A salvage node: a wreck or ruin with a loot table and charges.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct SalvageNode {
    /// Loot table id (`data/loot/`).
    pub table: String,
    /// Times it can be scavenged.
    pub charges: u8,
    /// Times it has been.
    pub used: u8,
    /// Seed for its rolls (the placement's seed).
    pub seed: u64,
    /// Centre on the ground, local (floating-origin) coordinates.
    pub pos: Vec3,
    /// Horizontal radius of its footprint, m; the scavenge range is measured
    /// from this circle.
    pub reach: f32,
}

impl SalvageNode {
    /// Charges left.
    pub fn left(&self) -> u8 {
        self.charges.saturating_sub(self.used)
    }
}

/// What a pickup holds.
#[derive(Clone, Debug, PartialEq)]
pub enum PickupContents {
    /// A bundle of material: scavenged debris, or material the player drops.
    Material {
        /// Material id.
        id: String,
        /// Grams.
        grams: u32,
    },
    /// A cargo item that fell out of a vehicle (FATE-32). Collected, it
    /// becomes an inventory item whose archetype is the cargo id.
    Cargo {
        /// Cargo prefab id (`data/cargo`).
        item_id: String,
    },
    /// A part that broke off one of the player's garage vehicles, in store
    /// mode (FATE-136): collected, the store salvages its item and gives
    /// back its bill's share; `preview` is what that should be, for the HUD.
    Salvage {
        /// The part's store item id.
        item: u64,
        /// Material id and grams, the local estimate.
        preview: Vec<(String, u32)>,
    },
    /// A prop chunk or a part off a vehicle the player does not own, in
    /// store mode (FATE-136 part 2): collected, the store claims it once per
    /// placement and prices it from its catalog.
    Debris {
        /// The world or activity run ([`crate::debris::world_id`]).
        world: u64,
        /// Where the object was placed, and which piece.
        placement: fate_meta::Placement,
        /// Its catalog object.
        object: fate_meta::DebrisId,
        /// Material id and grams, what the store gives.
        preview: Vec<(String, u32)>,
    },
}

/// Something lying in the world that is collected by driving within
/// `pickup_radius_m` of it: the one pickup path for scavenged debris,
/// dropped material and cargo that fell out of a bed.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Pickup {
    /// What it holds.
    pub contents: PickupContents,
    /// Its body, carrying a sensor ball of the pickup radius: a fixed body
    /// for material, the item's own dynamic body for cargo.
    pub body: BodyHandle,
    /// Ticks since it appeared.
    pub age_ticks: u32,
    /// Ticks before it can be collected.
    pub delay_ticks: u32,
}

impl Pickup {
    /// Turns cargo that fell out of a bed into a pickup: adds the sensor
    /// ball to its body and returns the component for its entity. It waits
    /// `cargo_pickup_delay_s`, so the vehicle that lost it can drive off
    /// first.
    pub fn cargo(world: &mut dyn PhysicsWorld, item_id: &str, body: BodyHandle) -> Self {
        let rules = ScavengeRules::builtin();
        let mut sensor = ColliderDesc::new(Shape::Ball(rules.pickup_radius_m));
        sensor.sensor = true;
        sensor.groups = CollisionGroups::new(groups::SENSOR, 0);
        world.add_collider(body, &sensor);
        Self {
            contents: PickupContents::Cargo {
                item_id: item_id.to_string(),
            },
            body,
            age_ticks: 0,
            delay_ticks: (rules.cargo_pickup_delay_s * fate_core::TICK_HZ as f32) as u32,
        }
    }
}

/// The body whose position scavenges and collects: the first player's
/// vehicle. Others are in [`MoreScavengers`].
#[derive(Resource, Copy, Clone, Debug, PartialEq, Eq)]
pub struct Player {
    /// The chassis body.
    pub body: BodyHandle,
}

/// The scavenge in progress.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct ScavengeState {
    /// The node being scavenged.
    pub target: Option<Entity>,
    /// Ticks Interact has been held on it.
    pub held_ticks: u32,
    /// Interact must be released before the next scavenge starts.
    pub needs_release: bool,
}

/// Something the HUD shows.
#[derive(Clone, Debug, PartialEq)]
pub enum ScavengeEvent {
    /// Hold progress on a node, 0 to 1, every tick while held.
    Progress {
        /// The node.
        node: Entity,
        /// Fraction done.
        fraction: f32,
    },
    /// Interact released or the player moved away before the end.
    Cancelled {
        /// The node.
        node: Entity,
    },
    /// A scavenge finished: what went into the inventory.
    Looted {
        /// The node.
        node: Entity,
        /// Material id and grams added.
        rolls: Vec<Roll>,
    },
    /// A material pickup was collected.
    Collected {
        /// Material id.
        material: String,
        /// Grams added.
        grams: u32,
    },
    /// A cargo pickup was collected into the inventory as an item.
    CollectedItem {
        /// Cargo prefab id, the item's archetype.
        item_id: String,
        /// The new item's instance id.
        instance_id: u64,
    },
    /// Mining added material.
    Mined {
        /// Material id.
        material: String,
        /// Grams added.
        grams: u32,
    },
    /// Material refused by the guard or the cap.
    Refused {
        /// Material id.
        material: String,
        /// Grams not added.
        grams: u32,
        /// Which limit.
        why: Clamp,
    },
}

/// HUD events. Cleared at the start of every tick unless `keep` is set, in
/// which case the client drains them.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct ScavengeEvents {
    /// Events, oldest first.
    pub events: Vec<ScavengeEvent>,
    /// Keep events across ticks (a client sets this and drains them).
    pub keep: bool,
}

/// Counters for tests and reports.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq)]
pub struct ScavengeStats {
    /// Scavenges finished.
    pub scavenged: u32,
    /// Pickups spawned.
    pub pickups_spawned: u32,
    /// Pickups collected.
    pub pickups_collected: u32,
    /// Grams added by mining.
    pub mined_g: u64,
    /// Grams refused by the guard or the cap.
    pub refused_g: u64,
    /// Inventory changes (saves compare it).
    pub generation: u64,
}

/// The scavenge system after the physics step; probes run `.after` it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScavengePost;

/// The scavenge system before the physics step (`PreStep::World`, first).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScavengePre;

/// Bodies of collected pickups, removed at the start of the next tick.
#[derive(Resource, Default)]
struct DeadPickups(Vec<BodyHandle>);

/// Schedules scavenging around the physics step and inserts the inventory.
/// Call after [`crate::physics::install`] (and [`crate::terrain::install`]
/// if the scene mines).
pub fn install(app: &mut App, inventory: Inventory) {
    app.world.insert_resource(inventory);
    app.world.init_resource::<YieldGuard>();
    app.world.init_resource::<ScavengeState>();
    app.world.init_resource::<ScavengeEvents>();
    app.world.init_resource::<ScavengeStats>();
    app.world.init_resource::<MoreScavengers>();
    app.world.init_resource::<DeadPickups>();
    app.world.init_resource::<WorldOrigin>();
    app.fixed.add_systems(
        (
            scavenge_pre
                .in_set(ScavengePre)
                .in_set(crate::physics::PreStep::World),
            scavenge_post
                .in_set(ScavengePost)
                .in_set(crate::physics::PostStep::Scavenge),
        )
            .in_set(FixedUpdate),
    );
}

fn scavenge_pre(
    mut dead: ResMut<DeadPickups>,
    mut physics: ResMut<Physics>,
    mut events: ResMut<ScavengeEvents>,
    mut more: ResMut<MoreScavengers>,
) {
    for b in std::mem::take(&mut dead.0) {
        physics.world.remove_body(b);
    }
    if !events.keep {
        events.events.clear();
    }
    for p in more.0.values_mut() {
        p.events.clear();
    }
}

/// The scavenging of a player beyond the first (co-op, activities). The
/// first player's is in the resources [`Player`], [`ScavengeState`],
/// [`Inventory`], [`YieldGuard`] and [`ScavengeEvents`], which the save, the
/// workbench, the garage and the client also use.
#[derive(Clone, Debug, PartialEq)]
pub struct Scavenger {
    /// The chassis body.
    pub body: BodyHandle,
    /// What this player has collected.
    pub inventory: Inventory,
    /// This player's yield guard.
    pub guard: YieldGuard,
    /// The scavenge in progress.
    pub state: ScavengeState,
    /// This tick's events.
    pub events: Vec<ScavengeEvent>,
    /// This player's counters.
    pub stats: ScavengeStats,
}

impl Scavenger {
    /// A player in the vehicle with chassis `body`, with nothing yet.
    pub fn new(body: BodyHandle) -> Self {
        Self {
            body,
            inventory: Inventory::default(),
            guard: YieldGuard::default(),
            state: ScavengeState::default(),
            events: Vec::new(),
            stats: ScavengeStats::default(),
        }
    }
}

/// Every player beyond the first, by slot.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct MoreScavengers(pub BTreeMap<usize, Scavenger>);

/// Player `slot` changed vehicle: its scavenging follows chassis `body`.
pub fn follow(world: &mut World, slot: usize, body: BodyHandle) {
    if slot == crate::possess::first_slot(world) {
        if let Some(mut p) = world.get_resource_mut::<Player>() {
            p.body = body;
        }
    } else if let Some(mut m) = world.get_resource_mut::<MoreScavengers>()
        && let Some(p) = m.0.get_mut(&slot)
    {
        p.body = body;
    }
}

/// A vehicle was rebuilt with a new chassis: whoever scavenged from `old`
/// does so from `new`.
pub fn rebuilt(world: &mut World, old: BodyHandle, new: BodyHandle) {
    if let Some(mut p) = world.get_resource_mut::<Player>()
        && p.body == old
    {
        p.body = new;
    }
    if let Some(mut m) = world.get_resource_mut::<MoreScavengers>() {
        for p in m.0.values_mut().filter(|p| p.body == old) {
            p.body = new;
        }
    }
}

/// The first player's scavenging.
#[derive(SystemParam)]
struct First<'w> {
    player: Option<Res<'w, Player>>,
    possession: Option<Res<'w, crate::possess::Possession>>,
    inv: ResMut<'w, Inventory>,
    guard: ResMut<'w, YieldGuard>,
    state: ResMut<'w, ScavengeState>,
    events: ResMut<'w, ScavengeEvents>,
    stats: ResMut<'w, ScavengeStats>,
    claim: crate::inventory_store::ClaimNote<'w>,
}

/// Where one player's yields go.
struct Purse<'a, 'w> {
    tick: u32,
    rules: &'static ScavengeRules,
    inv: &'a mut Inventory,
    guard: &'a mut YieldGuard,
    events: &'a mut Vec<ScavengeEvent>,
    stats: &'a mut ScavengeStats,
    /// The store's claims, which belong to the first player.
    claim: Option<&'a mut crate::inventory_store::ClaimNote<'w>>,
}

impl Purse<'_, '_> {
    /// Credits `grams` of `id`, recording the event and any refusal.
    fn give(&mut self, id: &str, grams: u32) -> u32 {
        let (added, why) = credit(self.inv, self.guard, id, grams, self.tick, self.rules);
        if added > 0 {
            self.stats.generation += 1;
        }
        if why != Clamp::None {
            self.stats.refused_g += u64::from(grams - added);
            self.events.push(ScavengeEvent::Refused {
                material: id.to_string(),
                grams: grams - added,
                why,
            });
        }
        if let Some(c) = &mut self.claim {
            c.note(id, added, self.tick);
        }
        added
    }

    /// Whether this player can collect `c`. Salvage and debris are priced by
    /// the store, so only the first player can.
    fn takes(&self, c: &PickupContents) -> bool {
        self.claim.is_some()
            || matches!(
                c,
                PickupContents::Material { .. } | PickupContents::Cargo { .. }
            )
    }

    fn collect(&mut self, contents: PickupContents) {
        match contents {
            PickupContents::Material { id, grams } => {
                let added = self.give(&id, grams);
                self.events.push(ScavengeEvent::Collected {
                    material: id,
                    grams: added,
                });
            }
            PickupContents::Salvage { item, .. } => {
                // The store salvages it; the materials show with its answer.
                if let Some(c) = &mut self.claim {
                    c.queue_salvage_item(item);
                }
            }
            PickupContents::Debris {
                world,
                placement,
                object,
                ..
            } => {
                if let Some(c) = &mut self.claim {
                    c.queue_debris(world, placement, object);
                }
            }
            PickupContents::Cargo { item_id } => {
                let instance_id = self.inv.add_item(ItemInstance {
                    instance_id: 0,
                    archetype: item_id.clone(),
                    rarity: Rarity::Common,
                    perks: Vec::new(),
                    health: 1.0,
                    flags: item_flags::CARGO,
                });
                self.stats.generation += 1;
                self.events.push(ScavengeEvent::CollectedItem {
                    item_id,
                    instance_id,
                });
            }
        }
        self.stats.pickups_collected += 1;
    }
}

/// One player this tick.
struct Turn<'a, 'w> {
    at: Vec3,
    /// Interact is held.
    held: bool,
    state: &'a mut ScavengeState,
    purse: Purse<'a, 'w>,
}

impl Turn<'_, '_> {
    /// Scavenging: the nearest node with charges left, in range.
    fn scavenge(&mut self, nodes: &mut Query<(Entity, &mut SalvageNode)>) {
        let (at, held) = (self.at, self.held);
        let (state, purse) = (&mut *self.state, &mut self.purse);
        let reach = purse.rules.scavenge_range_m;
        let target = nodes
            .iter()
            .filter(|(_, n)| n.left() > 0)
            .map(|(e, n)| {
                let d = Vec3::new(at.x - n.pos.x, 0.0, at.z - n.pos.z).length() - n.reach;
                (e, d)
            })
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(e, _)| e);
        if !held {
            state.needs_release = false;
        }
        if !held || state.needs_release || target != state.target {
            if let Some(prev) = state.target
                && state.held_ticks > 0
            {
                purse.events.push(ScavengeEvent::Cancelled { node: prev });
            }
            state.held_ticks = 0;
            state.target = if held && !state.needs_release {
                target
            } else {
                None
            };
        }
        let Some(node_e) = state.target else { return };
        state.held_ticks += 1;
        let need = purse.rules.hold_ticks();
        purse.events.push(ScavengeEvent::Progress {
            node: node_e,
            fraction: (state.held_ticks as f32 / need as f32).min(1.0),
        });
        if state.held_ticks < need {
            return;
        }
        let Ok((_, mut node)) = nodes.get_mut(node_e) else {
            return;
        };
        if node.left() == 0 {
            return;
        }
        let last = node.left() == 1;
        if let Some(claim) = purse.claim.as_mut().filter(|c| c.store_rolls()) {
            // In store mode the store rolls the loot (FATE-136 part 4b): the
            // scavenge is queued for a claim, and its loot (and on the last
            // charge, its debris, as material) shows when the store answers.
            claim.queue_salvage(node_e, &node.table, last);
        } else {
            // No store: the store's table, rolled here with the node's seed
            // (the last charge's roll carries its debris, as material).
            let mut got = Vec::new();
            for (id, grams) in loot::roll(&node.table, node.seed, node.used, last) {
                let added = purse.give(&id, grams);
                if added > 0 {
                    got.push((id, added));
                }
            }
            purse.events.push(ScavengeEvent::Looted {
                node: node_e,
                rolls: got,
            });
        }
        node.used += 1;
        purse.stats.scavenged += 1;
        state.held_ticks = 0;
        state.target = None;
        state.needs_release = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn scavenge_post(
    tick: Res<Tick>,
    inputs: Option<Res<CurrentInputs>>,
    terrain: Option<ResMut<Terrain>>,
    physics: ResMut<Physics>,
    mut first: First,
    mut more: ResMut<MoreScavengers>,
    mut dead: ResMut<DeadPickups>,
    mut nodes: Query<(Entity, &mut SalvageNode)>,
    mut pickups: Query<(Entity, &mut Pickup)>,
    mut commands: Commands,
) {
    let rules = ScavengeRules::builtin();
    let defs = MaterialDefs::builtin();
    let first_slot = first.possession.as_ref().map_or(0, |p| p.slot);
    let mut purse = Purse {
        tick: tick.0,
        rules,
        inv: &mut first.inv,
        guard: &mut first.guard,
        events: &mut first.events.events,
        stats: &mut first.stats,
        claim: Some(&mut first.claim),
    };

    // Mining: what this tick's Remove edits dug out. The terrain does not
    // say who dug, so it is the first player's.
    if let Some(mut terrain) = terrain {
        for (voxel, kg) in std::mem::take(&mut terrain.mined) {
            let Some(def) = defs.for_voxel(voxel) else {
                continue;
            };
            let grams = (f64::from(kg) * 1000.0).floor().min(f64::from(u32::MAX)) as u32;
            let added = purse.give(&def.id, grams);
            if added > 0 {
                purse.stats.mined_g += u64::from(added);
                purse.events.push(ScavengeEvent::Mined {
                    material: def.id.clone(),
                    grams: added,
                });
            }
        }
    }

    let held = |slot: usize| {
        inputs
            .as_ref()
            .is_some_and(|i| i.slot(slot).buttons & BUTTON_INTERACT != 0)
    };
    let at = |b: BodyHandle| {
        physics
            .world
            .body_exists(b)
            .then(|| physics.world.body_state(b).pos)
    };
    let mut turns = Vec::new();
    if let Some(at) = first.player.as_ref().and_then(|p| at(p.body)) {
        turns.push(Turn {
            at,
            held: held(first_slot),
            state: &mut first.state,
            purse,
        });
    }
    for (&slot, s) in &mut more.0 {
        let Some(at) = at(s.body) else { continue };
        turns.push(Turn {
            at,
            held: held(slot),
            state: &mut s.state,
            purse: Purse {
                tick: tick.0,
                rules,
                inv: &mut s.inventory,
                guard: &mut s.guard,
                events: &mut s.events,
                stats: &mut s.stats,
                claim: None,
            },
        });
    }
    if turns.is_empty() {
        return;
    }
    for t in &mut turns {
        t.scavenge(&mut nodes);
    }

    // Pickups in reach go to the nearest player who can take them.
    let r2 = rules.pickup_radius_m * rules.pickup_radius_m;
    let mut ready: Vec<(Entity, usize, PickupContents, BodyHandle)> = Vec::new();
    for (e, mut p) in &mut pickups {
        p.age_ticks += 1;
        if p.age_ticks < p.delay_ticks {
            continue;
        }
        let Some(pos) = at(p.body) else { continue };
        let nearest = turns
            .iter()
            .enumerate()
            .filter(|(_, t)| t.purse.takes(&p.contents))
            .map(|(i, t)| (i, (pos - t.at).length_squared()))
            .filter(|(_, d2)| *d2 <= r2)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((who, _)) = nearest {
            ready.push((e, who, p.contents.clone(), p.body));
        }
    }
    ready.sort_by_key(|r| r.0);
    for (e, who, contents, body) in ready {
        turns[who].purse.collect(contents);
        commands.entity(e).despawn();
        dead.0.push(body);
    }
}

/// Half-size of a pickup's visible box, m.
const PICKUP_HALF: f32 = 0.25;

pub(crate) fn spawn_pickup_at(
    world: &mut dyn PhysicsWorld,
    commands: &mut Commands,
    material: &str,
    grams: u32,
    pos: Vec3,
    rules: &ScavengeRules,
) -> Entity {
    spawn_contents_at(
        world,
        commands,
        PickupContents::Material {
            id: material.to_string(),
            grams,
        },
        pos,
        rules,
    )
}

/// A pickup of `contents` at `pos`.
pub(crate) fn spawn_contents_at(
    world: &mut dyn PhysicsWorld,
    commands: &mut Commands,
    contents: PickupContents,
    pos: Vec3,
    rules: &ScavengeRules,
) -> Entity {
    let body = world.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos,
        ..Default::default()
    });
    let mut sensor = ColliderDesc::new(Shape::Ball(rules.pickup_radius_m));
    sensor.sensor = true;
    sensor.groups = CollisionGroups::new(groups::SENSOR, 0);
    world.add_collider(body, &sensor);
    let tr = Transform {
        pos,
        rot: Quat::IDENTITY,
    };
    commands
        .spawn((
            Pickup {
                contents,
                body,
                age_ticks: 0,
                delay_ticks: (rules.pickup_delay_s * fate_core::TICK_HZ as f32) as u32,
            },
            SimBody(body),
            BodyShapes {
                shapes: vec![(Shape::Cuboid(Vec3::splat(PICKUP_HALF)), Isometry::IDENTITY)],
                kind: BodyKind::Fixed,
            },
            tr,
            PrevTransform(tr),
        ))
        .id()
}

/// Drops `grams` of `material` as a pickup at `pos` (local coordinates):
/// debris, or an item the player throws out.
pub fn drop_pickup(app: &mut App, material: &str, grams: u32, pos: Vec3) -> Entity {
    let rules = ScavengeRules::builtin();
    app.world
        .resource_scope(|world, mut physics: Mut<Physics>| {
            let mut queue = bevy_ecs::world::CommandQueue::default();
            let mut commands = Commands::new(&mut queue, world);
            let e = spawn_pickup_at(
                &mut physics.world,
                &mut commands,
                material,
                grams,
                pos,
                rules,
            );
            queue.apply(world);
            e
        })
}

/// Spawns a prefab (`data/prefabs/`) as one fixed body made of its boxes,
/// at `pos` (local, on the ground) turned by `rot` about +Y. A prefab with a
/// loot table gets a [`SalvageNode`] whose rolls use `seed`. Breaking pieces
/// off comes with the damage work.
pub fn spawn_prefab(app: &mut App, def: &PrefabDef, pos: Vec3, rot: Quat, seed: u64) -> Entity {
    spawn_prefab_in(&mut app.world, def, pos, rot, seed)
}

/// [`spawn_prefab`] on a bare world (exclusive systems: mission spawns).
pub fn spawn_prefab_in(
    world: &mut World,
    def: &PrefabDef,
    pos: Vec3,
    rot: Quat,
    seed: u64,
) -> Entity {
    let shapes: Vec<(Shape, Isometry)> = def
        .pieces
        .iter()
        .map(|p| {
            (
                Shape::Cuboid(p.half),
                Isometry {
                    pos: p.offset,
                    rot: Quat::IDENTITY,
                },
            )
        })
        .collect();
    let reach = def
        .pieces
        .iter()
        .map(|p| {
            Vec3::new(
                p.offset.x.abs() + p.half.x,
                0.0,
                p.offset.z.abs() + p.half.z,
            )
            .length()
        })
        .fold(0.0f32, f32::max);
    let body = {
        let mut physics = world.resource_mut::<Physics>();
        let body = physics.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos,
            rot,
            ..Default::default()
        });
        for (shape, iso) in &shapes {
            let mut c = ColliderDesc::new(shape.clone());
            c.offset = iso.pos;
            c.friction = 0.8;
            physics.world.add_collider(body, &c);
        }
        body
    };
    let e = crate::physics::track_in(world, body, BodyKind::Fixed, shapes);
    let tint = def
        .pieces
        .iter()
        .map(|p| [p.colour.0, p.colour.1, p.colour.2])
        .collect();
    world.entity_mut(e).insert(crate::physics::Tint(tint));
    // Its model, drawn as a structure's is (FATE-52: the camp's props).
    if let Some((model, node)) = &def.model {
        world
            .entity_mut(e)
            .insert(crate::structure::StructureModel {
                model: model.clone(),
                node: node.clone(),
                local: Isometry::IDENTITY,
            });
    }
    if let Some(s) = &def.salvage {
        world.entity_mut(e).insert(SalvageNode {
            table: s.table.clone(),
            charges: s.charges,
            used: 0,
            seed,
            pos,
            reach,
        });
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wreck_reaches_about_2_m() {
        let def = fate_world::prefab::get("wreck.car").expect("wreck");
        let mut app = App::new();
        crate::physics::install(&mut app);
        install(&mut app, Inventory::default());
        let e = spawn_prefab(&mut app, def, Vec3::ZERO, Quat::IDENTITY, 7);
        let n = app.world.get::<SalvageNode>(e).expect("node");
        assert_eq!((n.table.as_str(), n.charges), ("salvage.wreck", 1));
        assert!((2.0..2.6).contains(&n.reach), "{}", n.reach);
    }
}
