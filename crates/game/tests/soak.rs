//! FATE-53 gate: the economy soak. A bot plays store-mode sessions through
//! the real bridge against a persisted solo `MemoryStore` for a set game
//! time (headless, as fast as it goes): Missions 1 and 2 scripted back to
//! back (the full soak), then seeded loops of mining, scavenging, drone
//! kills, debris and own-part salvage claims, crafting, dismantling,
//! repairs, a wreck and the loaner, and client restarts (with and without a
//! snapshot, after a clean quit or a crash) at random points, with the
//! cheat-sim claims mixed in (forged, replayed, over-rate). At the end the
//! dupe scan is clean, every cheat claim was refused, and the store's
//! totals are the audit's.
//!
//! `soak_2_minutes` runs in the normal test run. `soak_full` (ignored) is
//! the gate's hour: `FATE_SOAK_MINUTES` (default 60) and `FATE_SOAK_SEED`
//! (default 53) set it, in release:
//!
//! ```sh
//! FATE_SOAK_MINUTES=60 cargo test --release -p fate-game --test soak -- --ignored --nocapture
//! ```

mod soak_support;

use std::collections::BTreeMap;

use fate_core::{App, Tick};
use fate_game::craft::{self, CraftQueue, RecipeTicks, Station};
use fate_game::garage::store::MetaCall;
use fate_game::inventory_store::{self, PendingClaim, StoreCalls};
use fate_game::items::Inventory;
use fate_game::meta_bridge::{self, request_id};
use fate_meta::wire::{Call, Reply};
use fate_meta::{AuditKind, MaterialId, MetaError, VehicleState};
use soak_support::{Session, Shared, holdings, new_clock};

/// Sim ticks per game minute.
const MINUTE: u64 = 60 * fate_core::TICK_HZ as u64;

/// SplitMix64: the soak's own seeded stream.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// In `lo..=hi`.
    fn range(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next() % u64::from(hi - lo + 1)) as u32
    }
    fn chance(&mut self, p: f64) -> bool {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64 <= p
    }
}

/// What the bot does between checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Act {
    Mine,
    Scavenge,
    Kills,
    Debris,
    Craft,
    Dismantle,
    Repair,
    Wreck,
    Restart,
    Cheat,
}

const ACTS: [Act; 10] = [
    Act::Mine,
    Act::Scavenge,
    Act::Kills,
    Act::Debris,
    Act::Craft,
    Act::Dismantle,
    Act::Repair,
    Act::Wreck,
    Act::Restart,
    Act::Cheat,
];

/// The cheat-sim claims: sent straight to the store, as a modified client
/// would, past every check the real client makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cheat {
    /// Ore claimed in a pickup, which cannot mine it.
    ForgedClass,
    /// A world object at a placement outside the world's grid.
    ForgedPlacement,
    /// A world object under the wrong class of placement.
    ForgedDebrisClass,
    /// A wreck "signed" by a server that never signed it.
    ForgedWreck,
    /// A claim the client sent, sent again as it was.
    Replayed,
    /// A claim the client sent, its request id reused with more in it.
    ReplayedTampered,
    /// A debris claim the client sent, under a new request id.
    ReplayedDebris,
    /// Far more grams than the window could mine.
    OverRateGrams,
    /// Far more kills than the window could hold.
    OverRateKills,
    /// A claim that starts before the store's last one ended.
    Rewound,
}

const CHEATS: [Cheat; 10] = [
    Cheat::ForgedClass,
    Cheat::ForgedPlacement,
    Cheat::ForgedDebrisClass,
    Cheat::ForgedWreck,
    Cheat::Replayed,
    Cheat::ReplayedTampered,
    Cheat::ReplayedDebris,
    Cheat::OverRateGrams,
    Cheat::OverRateKills,
    Cheat::Rewound,
];

/// One cheat claim and what the store did with it.
#[derive(Debug)]
struct CheatResult {
    kind: Cheat,
    reply: Result<Reply, MetaError>,
    /// The store wrote no audit row and its holdings did not move.
    changed_nothing: bool,
}

/// The soak's state across sessions.
struct Soak {
    storage: Shared,
    clock: std::sync::Arc<fate_meta_memory::ManualClock>,
    rng: Rng,
    s: Option<Session>,
    /// Sessions opened (each one's number is in its request ids).
    sessions: u32,
    /// Game ticks played, all sessions.
    played: u64,
    acts: BTreeMap<Act, u32>,
    cheats: Vec<CheatResult>,
    /// Every claim call the client sent, all sessions, with its answer.
    sent: Vec<(Call, Result<Reply, MetaError>)>,
    /// Fresh world-object placements (each claimed once).
    placements: u32,
    /// Items the bot crafted.
    crafted: Vec<u64>,
    restarts: [u32; 4],
    repairs: u32,
    dismantles: u32,
    notices: Vec<String>,
    wrecked: bool,
}

impl Soak {
    fn new(seed: u64) -> Self {
        let storage = Shared::default();
        let clock = new_clock();
        let s = Session::open(&storage, clock.clone(), 1);
        Self {
            storage,
            clock,
            rng: Rng(seed),
            s: Some(s),
            sessions: 1,
            played: 0,
            acts: BTreeMap::new(),
            cheats: vec![],
            sent: vec![],
            placements: 0,
            crafted: vec![],
            restarts: [0; 4],
            repairs: 0,
            dismantles: 0,
            notices: vec![],
            wrecked: false,
        }
    }

    fn s(&mut self) -> &mut Session {
        self.s.as_mut().expect("a session")
    }

    fn step(&mut self, ticks: u32) {
        self.s().step(ticks);
    }

    /// Ends the session: its ticks, claims and notices into the soak's.
    fn close(&mut self) -> Session {
        let mut s = self.s.take().expect("a session");
        self.played += s.ticks;
        self.sent.append(&mut s.sent);
        self.notices
            .extend(s.app.world.resource::<StoreCalls>().notices.iter().cloned());
        s.ticks = 0;
        s
    }

    fn open(&mut self) {
        self.sessions += 1;
        self.s = Some(Session::open(
            &self.storage,
            self.clock.clone(),
            self.sessions,
        ));
    }

    fn game_ticks(&self) -> u64 {
        self.played + self.s.as_ref().map_or(0, |s| s.ticks)
    }

    /// Missions 1 and 2 scripted back to back in store mode, on the soak's
    /// profile; the store holds each session after it.
    fn missions(&mut self) {
        let s = self.close();
        drop(s);
        for (id, limit) in [
            ("test.m1.autoplay", fate_game::scenarios::AUTOPLAY_TICKS),
            ("test.m2.autoplay", 21_000),
        ] {
            let mut scenario = fate_game::scenarios::make(id).expect("registered");
            let mut app = App::new();
            scenario.build(&mut app, 1);
            self.sessions += 1;
            let mut s = Session::open_in(&self.storage, self.clock.clone(), app, self.sessions);
            inventory_store::bind_player_vehicle(&mut s.app.world);
            let mut done = None;
            for t in 0..limit {
                let inputs = scenario.inputs(Tick(t));
                s.app
                    .world
                    .insert_resource(fate_core::CurrentInputs(inputs));
                s.step(1);
                let r = s.app.world.resource::<fate_game::mission::MissionRun>();
                if r.complete && r.cutscene.is_none() {
                    done = Some(t);
                    break;
                }
            }
            let t = done.unwrap_or_else(|| panic!("{id} not complete in {limit} ticks"));
            eprintln!("soak: {id} complete in store mode at tick {t}");
            assert_eq!(
                s.app.world.resource::<StoreCalls>().notices,
                Vec::<String>::new(),
                "{id}"
            );
            inventory_store::flush_claim(&mut s.app.world);
            s.settle(60 * 60);
            assert_eq!(s.scan(), Vec::<String>::new(), "after {id}");
            self.s = Some(s);
            let s = self.close();
            drop(s);
        }
        self.open();
    }

    fn act(&mut self, a: Act) {
        *self.acts.entry(a).or_default() += 1;
        match a {
            Act::Mine => {
                let g = self.rng.range(200, 1500);
                self.s().pick_up("mat.scrap_steel", g);
                let t = self.rng.range(5, 20) * 60;
                self.step(t);
            }
            Act::Scavenge => {
                let n = self.rng.range(1, 3);
                for i in 0..n {
                    let last = i + 1 == n && self.rng.chance(0.4);
                    let table = if self.rng.chance(0.5) {
                        "salvage.wreck"
                    } else {
                        "salvage.gas_station"
                    };
                    self.s().scavenge(table, last);
                    // A scavenge holds Interact for 2.5 s.
                    self.step(150);
                }
                self.step(60);
            }
            Act::Kills => {
                let n = self.rng.range(1, 24) as u16;
                self.s().kill(n);
                let t = self.rng.range(10, 25) * 60;
                self.step(t);
            }
            Act::Debris => {
                let n = self.rng.range(1, 3);
                for _ in 0..n {
                    let (world, p, key) = self.fresh_debris(None);
                    self.s().collect_debris(world, p, &key);
                    // A double pickup now and then: the store pays once.
                    if self.rng.chance(0.25) {
                        self.s().collect_debris(world, p, &key);
                    }
                }
                self.step(180);
            }
            Act::Craft => self.craft(),
            Act::Dismantle => self.dismantle(),
            Act::Repair => self.repair(),
            Act::Wreck => self.wreck(),
            Act::Restart => self.restart(),
            Act::Cheat => {
                let k = CHEATS[self.rng.range(0, CHEATS.len() as u32 - 1) as usize];
                self.cheat(k);
                self.step(10 * 60);
            }
        }
    }

    /// A world object at a placement never claimed: the best giver of
    /// `material` if one is named, else any vehicle part.
    fn fresh_debris(&mut self, material: Option<&str>) -> (u64, fate_meta::Placement, String) {
        let (_, catalog, _) = meta_bridge::solo_parts();
        let mut objects: Vec<&fate_meta::rules::DebrisDef> = catalog
            .debris
            .values()
            .filter(|d| d.class == fate_meta::DebrisClass::VehiclePart && !d.set_piece)
            .collect();
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        let d = match material {
            Some(m) => objects
                .iter()
                .max_by_key(|d| {
                    fate_game::debris::preview(fate_meta::DebrisId::of(&d.key))
                        .iter()
                        .find(|(k, _)| k == m)
                        .map_or(0, |x| x.1)
                })
                .expect("an object"),
            None => objects[self.rng.range(0, objects.len() as u32 - 1) as usize],
        };
        let n = self.placements;
        self.placements += 1;
        let p = fate_meta::Placement {
            chunk: fate_meta::ChunkCoord {
                x: (n / 4096) as i32 + 1,
                y: 0,
                z: -((n % 7) as i32),
            },
            index: n % 4096,
            piece: 0,
            class: fate_meta::DebrisClass::VehiclePart,
        };
        (0x50a6, p, d.key.clone())
    }

    /// Debris claims until the store holds `wants` more of each material.
    fn top_up(&mut self, wants: &[(&str, u32)]) {
        for &(m, g) in wants {
            let target = self.s().store_grams(m) + u64::from(g);
            let mut tries = 0;
            while self.s().store_grams(m) < target {
                let (world, p, key) = self.fresh_debris(Some(m));
                self.s().collect_debris(world, p, &key);
                self.s().settle(30 * 60);
                tries += 1;
                assert!(tries < 40, "debris claims for {g} g of {m}");
            }
        }
    }

    fn craft(&mut self) {
        let r = craft::recipe("recipe.tire.all_terrain.common").expect("recipe");
        self.top_up(&[("mat.rubber", 6000), ("mat.polymer", 500)]);
        let s = self.s();
        let had = s.app.world.resource::<CraftQueue>().delivered.len();
        craft::start_craft_in(&mut s.app.world, r, Station::Workbench).expect("craft");
        s.step(r.ticks() + 2);
        s.settle(10 * 60);
        let q = &s.app.world.resource::<CraftQueue>().delivered;
        assert!(q.len() > had, "the craft delivered");
        let id = *q.last().unwrap();
        self.crafted.push(id);
    }

    /// A [`fate_game::garage::store::StoreGarage`] over this session.
    fn with_garage<T>(
        &mut self,
        f: impl FnOnce(&mut fate_game::garage::store::StoreGarage) -> T,
    ) -> T {
        let s = self.s.as_mut().expect("a session");
        let local = inventory_store::local(&s.app.world);
        let solo = &mut s.solo;
        s.app.world.resource_scope(
            |w, mut g: bevy_ecs::world::Mut<fate_game::garage::Garage>| {
                let mut inv = w.resource_mut::<Inventory>();
                let mut sg = fate_game::garage::store::StoreGarage {
                    garage: &mut g,
                    inventory: &mut inv,
                    cx: fate_game::garage::roster::Context {
                        rules: fate_game::garage::GarageRules::builtin(),
                        lib: fate_game::garage::library(),
                        tier: 0,
                    },
                    store: solo,
                    keys: fate_game::garage::store::Keys::solo(),
                    local,
                };
                f(&mut sg)
            },
        )
    }

    fn dismantle(&mut self) {
        let have: Vec<u64> = self
            .s()
            .app
            .world
            .resource::<Inventory>()
            .items
            .iter()
            .map(|i| i.instance_id)
            .collect();
        let Some(pos) = self.crafted.iter().position(|id| have.contains(id)) else {
            // Nothing crafted to take apart yet: craft one first.
            self.craft();
            return self.dismantle();
        };
        let id = self.crafted.remove(pos);
        let r = self.with_garage(|g| g.dismantle(id)).expect("dismantle");
        assert!(!r.materials.is_empty(), "the dismantle gave materials");
        self.dismantles += 1;
        self.step(60);
    }

    /// Repairs a worn part, paying its bill (topped up first).
    fn repair(&mut self) {
        let worn = self
            .s()
            .app
            .world
            .resource::<Inventory>()
            .items
            .iter()
            .filter(|i| i.health < 1.0)
            .find_map(|i| {
                fate_game::garage::store::repair_bill(i)
                    .ok()
                    .map(|b| (i.instance_id, b))
            });
        let Some((id, bill)) = worn else {
            return;
        };
        let wants: Vec<(&str, u32)> = bill.iter().map(|(m, g)| (m.as_str(), *g)).collect();
        self.top_up(&wants);
        let c = self.with_garage(|g| g.repair(id)).expect("repair");
        assert_eq!(c, 1000, "repaired to full");
        self.repairs += 1;
        self.step(60);
    }

    /// The pickup is wrecked (one of its tyres came off first, salvaged by
    /// the store), broken down, and the bot drives the loaner a while.
    fn wreck(&mut self) {
        if self.wrecked {
            return self.repair();
        }
        self.wrecked = true;
        let garage = self.s().garage();
        let car = garage
            .iter()
            .find(|v| !v.loaner && v.state == VehicleState::Ok)
            .expect("a drivable pickup")
            .clone();
        // A tyre came off in the crash: its own-part salvage, collected
        // twice (the second pays nothing).
        let inv = self.s().store_inventory();
        let (_, catalog, _) = meta_bridge::solo_parts();
        let tyre = inv
            .items
            .iter()
            .find(|i| {
                i.equipped_on.is_some_and(|e| e.0 == car.id)
                    && catalog
                        .archetypes
                        .get(&i.archetype)
                        .is_some_and(|d| d.key.starts_with("tire."))
            })
            .map(|i| i.id);
        if let Some(t) = tyre {
            for _ in 0..2 {
                self.s()
                    .app
                    .world
                    .resource_mut::<inventory_store::SourceQueue>()
                    .salvage
                    .push(inventory_store::DebrisClaim::Own(t));
            }
            self.s().settle(30 * 60);
        }
        self.s().refresh();
        let car = self
            .s()
            .garage()
            .into_iter()
            .find(|v| v.id == car.id)
            .expect("the pickup");
        let damage: Vec<(u64, u16)> = car.fitted.iter().map(|f| (f.1, 600)).collect();
        let req = self.s().solo.next_req();
        self.s()
            .solo
            .call(Call::RecordWreck {
                req,
                server: None,
                vehicle: car.id,
                damage,
            })
            .expect("wreck");
        let req = self.s().solo.next_req();
        self.s()
            .solo
            .call(Call::BreakDown {
                req,
                vehicle: car.id,
            })
            .expect("break down");
        let loaner = self
            .s()
            .garage()
            .into_iter()
            .find(|v| v.loaner)
            .expect("the loaner, with nothing else drivable");
        let req = self.s().solo.next_req();
        self.s()
            .solo
            .call(Call::SelectVehicle {
                req,
                vehicle: loaner.id,
            })
            .expect("select the loaner");
        self.s().refresh();
        // A while in the loaner, then back to the garage.
        self.act(Act::Mine);
        self.act(Act::Kills);
        let req = self.s().solo.next_req();
        self.s()
            .solo
            .call(Call::ReleaseVehicle { req })
            .expect("release");
        self.s().refresh();
        // The broken-down pickup's parts came back worn.
        self.repair();
    }

    /// The client quits (cleanly or not) and starts again, from the
    /// snapshot alone or the snapshot and its journal: the store has all of
    /// it, and the world shows the store's.
    fn restart(&mut self) {
        let clean = self.rng.chance(0.5);
        let snapshot = self.rng.chance(0.5);
        self.restarts[usize::from(clean) * 2 + usize::from(snapshot)] += 1;
        if clean {
            let s = self.s();
            inventory_store::flush_claim(&mut s.app.world);
            s.settle(60 * 60);
        }
        let held = holdings(&self.s().store_inventory());
        let garage = self.s().garage();
        assert_eq!(self.s().scan(), Vec::<String>::new());
        if snapshot {
            self.s().solo.store.compact().expect("compact");
        }
        let s = self.close();
        drop(s);
        self.open();
        let inv = self.s().store_inventory();
        assert_eq!(holdings(&inv), held, "the store after the restart");
        assert_eq!(self.s().garage(), garage, "the garage after the restart");
        let world: Vec<(MaterialId, u64)> = {
            let mut v: Vec<_> = self
                .s()
                .app
                .world
                .resource::<Inventory>()
                .materials
                .iter()
                .filter(|(_, g)| **g > 0)
                .map(|(k, g)| (MaterialId::of(k), u64::from(*g)))
                .collect();
            v.sort();
            v
        };
        assert_eq!(world, held.0, "the world shows the store's materials");
        assert_eq!(self.s().scan(), Vec::<String>::new());
    }

    fn cheat_req(&mut self) -> fate_meta::RequestId {
        request_id(0xc4ea7, 0, self.sessions, self.cheats.len() as u32)
    }

    /// A solo claim over the window since the store's last claim.
    fn claim(
        &mut self,
        materials: Vec<(MaterialId, u32)>,
        kills: u16,
    ) -> fate_meta::SoloRewardClaim {
        if self.s().store_tick() < self.s().account().last_claim_tick.unwrap_or(0) + 120 {
            self.step(120);
        }
        let start = self.s().account().last_claim_tick.unwrap_or(0);
        let end = self.s().store_tick();
        let items = if kills > 0 {
            vec![fate_meta::ItemClaim {
                source: fate_meta::LootSourceId::of("enemy.hollow_drone"),
                count: kills,
            }]
        } else {
            vec![]
        };
        fate_meta::SoloRewardClaim {
            request_id: self.cheat_req(),
            start_tick: start,
            end_tick: end,
            vehicle_class: fate_meta::VehicleClass::of("vehicle.pickup_4x4_art"),
            materials,
            items,
        }
    }

    /// A claim the client sent, with the store's answer: solo rewards
    /// (`solo`) or debris.
    fn captured(&mut self, solo: bool) -> Option<Call> {
        let s = self.s.as_ref().expect("a session");
        let pool: Vec<&Call> = self
            .sent
            .iter()
            .chain(s.sent.iter())
            .filter(|(c, r)| {
                r.is_ok()
                    && match c {
                        Call::ClaimSoloRewards { claim } => solo && !claim.materials.is_empty(),
                        Call::ClaimDebris { .. } => !solo,
                        _ => false,
                    }
            })
            .map(|(c, _)| c)
            .collect();
        if pool.is_empty() {
            return None;
        }
        let i = self.rng.range(0, pool.len() as u32 - 1) as usize;
        Some(pool[i].clone())
    }

    fn cheat(&mut self, kind: Cheat) {
        let steel = MaterialId::of("mat.scrap_steel");
        let call = match kind {
            Cheat::ForgedClass => {
                let c = self.claim(vec![(MaterialId::of("mat.iron_ore"), 500)], 0);
                Call::ClaimSoloRewards { claim: c }
            }
            Cheat::ForgedPlacement | Cheat::ForgedDebrisClass => {
                let (world, mut p, key) = self.fresh_debris(None);
                if kind == Cheat::ForgedPlacement {
                    let (rules, _, _) = meta_bridge::solo_parts();
                    p.chunk.x = rules.economy.debris_grid_half_chunks;
                } else {
                    p.class = fate_meta::DebrisClass::Prop;
                }
                Call::ClaimDebris {
                    req: self.cheat_req(),
                    world,
                    placement: p,
                    object: fate_meta::DebrisId::of(&key),
                }
            }
            Cheat::ForgedWreck => {
                let g = self.s().garage();
                let v = g
                    .iter()
                    .find(|v| !v.loaner)
                    .or(g.first())
                    .expect("a vehicle");
                Call::RecordWreck {
                    req: self.cheat_req(),
                    server: Some(fate_meta::ServerAuth {
                        server_id: 0xdead,
                        signature: vec![0; 64],
                    }),
                    vehicle: v.id,
                    damage: vec![],
                }
            }
            Cheat::Replayed => match self.captured(true).or_else(|| self.captured(false)) {
                Some(c) => c,
                None => return self.cheat(Cheat::OverRateGrams),
            },
            Cheat::ReplayedTampered => match self.captured(true) {
                Some(Call::ClaimSoloRewards { mut claim }) => {
                    for m in &mut claim.materials {
                        m.1 = m.1.saturating_mul(2).max(m.1 + 1);
                    }
                    Call::ClaimSoloRewards { claim }
                }
                _ => return self.cheat(Cheat::OverRateKills),
            },
            Cheat::ReplayedDebris => match self.captured(false) {
                Some(Call::ClaimDebris {
                    world,
                    placement,
                    object,
                    ..
                }) => Call::ClaimDebris {
                    req: self.cheat_req(),
                    world,
                    placement,
                    object,
                },
                _ => return self.cheat(Cheat::ForgedPlacement),
            },
            Cheat::OverRateGrams => {
                let c = self.claim(vec![(steel, 4_000_000_000)], 0);
                Call::ClaimSoloRewards { claim: c }
            }
            Cheat::OverRateKills => {
                let c = self.claim(vec![], 60_000);
                Call::ClaimSoloRewards { claim: c }
            }
            Cheat::Rewound => {
                let mut c = self.claim(vec![(steel, 100)], 0);
                // Back over the last claim's window.
                c.start_tick = c.start_tick.saturating_sub(600).min(c.end_tick - 1);
                if c.start_tick + 600 > c.end_tick {
                    // No claim yet to rewind over: a window ending before it
                    // starts instead.
                    c.end_tick = c.start_tick;
                }
                Call::ClaimSoloRewards { claim: c }
            }
        };
        let rows = self.s().audit().len();
        let held = holdings(&self.s().store_inventory());
        let account = self.s().account();
        let reply = self.s().solo.call(call);
        let changed_nothing = self.s().audit().len() == rows
            && holdings(&self.s().store_inventory()) == held
            && self.s().account() == account;
        self.cheats.push(CheatResult {
            kind,
            reply,
            changed_nothing,
        });
    }

    /// The gate's checks, after a last clean quit and restart.
    fn finish(mut self) -> Report {
        let s = self.s();
        inventory_store::flush_claim(&mut s.app.world);
        s.settle(60 * 60);
        let pending: u32 = s.app.world.resource::<PendingClaim>().grams.values().sum();
        // The last restart checks the store holds the session.
        let held = holdings(&self.s().store_inventory());
        let s = self.close();
        drop(s);
        self.open();
        assert_eq!(holdings(&self.s().store_inventory()), held);

        let scan = self.s().scan();
        assert_eq!(scan, Vec::<String>::new(), "the dupe scan");

        // Refused: an error, or (a verbatim replay) the first answer again,
        // and either way nothing written.
        let got_through: Vec<&CheatResult> = self
            .cheats
            .iter()
            .filter(|c| !c.changed_nothing || (c.reply.is_ok() && c.kind != Cheat::Replayed))
            .collect();
        assert!(
            got_through.is_empty(),
            "cheat claims that got through: {got_through:#?}"
        );

        // The store's totals are the audit's: every stack is the sum of its
        // rows, every live item has one net creating row.
        let audit = self.s().audit();
        let mut sums: BTreeMap<MaterialId, i64> = BTreeMap::new();
        let mut net: BTreeMap<u64, i64> = BTreeMap::new();
        for r in &audit {
            match r.kind {
                AuditKind::Material => {
                    *sums.entry(r.material.expect("a material")).or_default() += r.delta
                }
                AuditKind::ItemCreated | AuditKind::ItemDestroyed => {
                    *net.entry(r.item.expect("an item")).or_default() += r.delta
                }
                _ => {}
            }
        }
        let mut audit_mats: Vec<(MaterialId, u64)> = sums
            .into_iter()
            .filter(|(_, d)| *d != 0)
            .map(|(m, d)| (m, u64::try_from(d).expect("no negative stack")))
            .collect();
        audit_mats.sort();
        let mut audit_items: Vec<u64> = net
            .into_iter()
            .filter(|(_, n)| *n != 0)
            .map(|(id, n)| {
                assert_eq!(n, 1, "item {id}");
                id
            })
            .collect();
        audit_items.sort();
        let (mats, items) = held;
        // Items the garage holds (frames, fitted parts) are in the audit
        // too; the inventory view lists every item the account owns.
        assert_eq!(mats, audit_mats, "material totals match the audit");
        assert_eq!(items, audit_items, "live items match the audit");

        for k in CHEATS {
            assert!(
                self.cheats.iter().any(|c| c.kind == k),
                "the soak never sent {k:?}"
            );
        }
        for a in ACTS {
            assert!(
                self.acts.get(&a).copied().unwrap_or(0) > 0,
                "the soak never did {a:?}"
            );
        }
        let s = self.close();
        drop(s);
        let mut by_kind: BTreeMap<Cheat, (u32, BTreeMap<String, u32>)> = BTreeMap::new();
        for c in &self.cheats {
            let e = by_kind.entry(c.kind).or_default();
            e.0 += 1;
            let why = match &c.reply {
                Ok(_) => "replayed answer".to_string(),
                Err(e) => format!("{e:?}"),
            };
            *e.1.entry(why).or_default() += 1;
        }
        let claims = self
            .sent
            .iter()
            .filter(|(c, _)| matches!(c, Call::ClaimSoloRewards { .. }))
            .count();
        let debris = self.sent.len() - claims;
        Report {
            game_ticks: self.played,
            sessions: self.sessions,
            restarts: self.restarts,
            acts: self.acts,
            cheats: by_kind,
            solo_claims: claims,
            debris_claims: debris,
            audit_rows: audit.len(),
            materials: mats.len(),
            items: items.len(),
            repairs: self.repairs,
            dismantles: self.dismantles,
            unclaimed_at_end: pending,
            notices: self.notices.clone(),
        }
    }
}

#[derive(Debug)]
#[allow(dead_code)]
struct Report {
    game_ticks: u64,
    sessions: u32,
    /// Crash / clean quit, each without and with a snapshot.
    restarts: [u32; 4],
    acts: BTreeMap<Act, u32>,
    cheats: BTreeMap<Cheat, (u32, BTreeMap<String, u32>)>,
    solo_claims: usize,
    debris_claims: usize,
    audit_rows: usize,
    materials: usize,
    items: usize,
    repairs: u32,
    dismantles: u32,
    unclaimed_at_end: u32,
    notices: Vec<String>,
}

/// Plays `minutes` of game time on a fresh profile; Missions 1 and 2 first
/// when `missions`.
fn soak(minutes: u64, seed: u64, missions: bool) -> Report {
    let wall = std::time::Instant::now();
    let mut soak = Soak::new(seed);
    if missions {
        soak.missions();
    }
    // Every act once, in a seeded order, then seeded picks: the cheats and
    // restarts at random points.
    let mut tour = ACTS.to_vec();
    for i in (1..tour.len()).rev() {
        let j = soak.rng.range(0, i as u32) as usize;
        tour.swap(i, j);
    }
    tour.retain(|a| *a != Act::Cheat);
    for a in tour {
        soak.act(a);
    }
    // Every cheat once, once there are claims to replay.
    let mut cheats = CHEATS.to_vec();
    for i in (1..cheats.len()).rev() {
        let j = soak.rng.range(0, i as u32) as usize;
        cheats.swap(i, j);
    }
    for k in cheats {
        *soak.acts.entry(Act::Cheat).or_default() += 1;
        soak.cheat(k);
        soak.step(5 * 60);
    }
    let weights: [(Act, u32); 10] = [
        (Act::Mine, 20),
        (Act::Scavenge, 12),
        (Act::Kills, 12),
        (Act::Debris, 12),
        (Act::Craft, 4),
        (Act::Dismantle, 3),
        (Act::Repair, 2),
        (Act::Wreck, 1),
        (Act::Restart, 6),
        (Act::Cheat, 10),
    ];
    let total: u32 = weights.iter().map(|w| w.1).sum();
    while soak.game_ticks() < minutes * MINUTE {
        let mut r = soak.rng.range(0, total - 1);
        let a = weights
            .iter()
            .find(|w| {
                if r < w.1 {
                    true
                } else {
                    r -= w.1;
                    false
                }
            })
            .expect("a pick")
            .0;
        soak.act(a);
    }
    let report = soak.finish();
    eprintln!(
        "soak: {minutes} min, seed {seed}, {:.1} game min in {:.1} s wall\n{report:#?}",
        report.game_ticks as f64 / MINUTE as f64,
        wall.elapsed().as_secs_f64()
    );
    assert!(report.game_ticks >= minutes * MINUTE);
    report
}

/// FATE-53, in the normal test run: two seeded minutes of every loop.
#[test]
fn soak_2_minutes() {
    soak(2, 53, false);
}

/// FATE-53 gate: the hour (`FATE_SOAK_MINUTES`, `FATE_SOAK_SEED`), with
/// Missions 1 and 2 first. Weekly and on demand in CI (soak.yml).
#[test]
#[ignore = "the full soak: release, weekly and on demand"]
fn soak_full() {
    let minutes = std::env::var("FATE_SOAK_MINUTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let seed = std::env::var("FATE_SOAK_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(53);
    soak(minutes, seed, true);
}
