//! FATE-136: the solo store survives a restart. Changes are journalled as
//! they happen; reopening restores the snapshot and replays the journal to
//! the same rows, and compaction folds the journal into the snapshot
//! without changing anything.

use std::sync::{Arc, Mutex};

use fate_meta::conformance::{FixtureRoller, catalog, keys};

/// 2026-12-26 00:00 UTC.
const START_MS: u64 = 1_798_243_200_000;
use fate_meta::rules::MetaRules;
use fate_meta::wire::{Call, Reply};
use fate_meta::*;
use fate_meta_memory::persist::{COMPACT_EVERY, MemoryStorage, Saved, SoloStorage, SoloStore};
use fate_meta_memory::{ManualClock, MemoryConfig, TestVerifier};

/// Storage shared with the test, so it can reopen the same bytes.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<MemoryStorage>>);

impl SoloStorage for Shared {
    fn load(&mut self) -> Result<Saved, MetaError> {
        self.0.lock().unwrap().load()
    }
    fn append(&mut self, entry: &[u8]) -> Result<(), MetaError> {
        self.0.lock().unwrap().append(entry)
    }
    fn compact(&mut self, snapshot: &[u8]) -> Result<(), MetaError> {
        self.0.lock().unwrap().compact(snapshot)
    }
}

fn cfg(clock: Arc<ManualClock>) -> MemoryConfig {
    let rules =
        Arc::new(MetaRules::load(&MetaRules::repo_data_dir()).expect("data/meta.ron loads"));
    MemoryConfig {
        rules,
        catalog: Arc::new(catalog()),
        roller: Arc::new(FixtureRoller),
        verifier: Arc::new(TestVerifier::default()),
        clock,
        seed: 7,
        allow_sandbox: false,
    }
}

fn mat(key: &str) -> MaterialId {
    catalog()
        .materials
        .iter()
        .find(|(_, m)| m.key == key)
        .map(|(id, _)| *id)
        .expect(key)
}

fn claim(req: u128, start: u64) -> Call {
    Call::ClaimSoloRewards {
        claim: SoloRewardClaim {
            request_id: req,
            start_tick: start,
            end_tick: start + 60 * 60,
            vehicle_class: VehicleClass::of(keys::EXCAVATOR),
            materials: vec![(mat("mat.iron_ore"), 100)],
            items: vec![],
        },
    }
}

async fn inventory(s: &mut SoloStore) -> Inventory {
    match s.call(Call::Inventory).await.expect("inventory") {
        Reply::Inventory(i) => i,
        other => panic!("{other:?}"),
    }
}

#[test]
fn progress_survives_a_restart_and_compaction() {
    pollster::block_on(async {
        let storage = Shared::default();
        let clock = Arc::new(ManualClock::new(START_MS));
        let mut s = SoloStore::open(
            cfg(clock.clone()),
            Box::new(storage.clone()),
            "profile-0",
            "Ray",
        )
        .await
        .expect("open");
        // A new profile is saved at once.
        assert!(storage.0.lock().unwrap().snapshot.is_some());
        let before = inventory(&mut s).await;
        for k in 0..3u64 {
            clock.advance_ms(61_000);
            s.call(claim(1000 + k as u128, k * 3600))
                .await
                .expect("claim");
        }
        let after = inventory(&mut s).await;
        assert_ne!(before, after, "the claims added materials");
        assert_eq!(
            storage.0.lock().unwrap().journal.len(),
            3,
            "reads are not journalled"
        );
        let account = s.session().account;
        drop(s);

        // Restart: the snapshot plus the replayed journal.
        let mut s = SoloStore::open(
            cfg(clock.clone()),
            Box::new(storage.clone()),
            "profile-0",
            "Ray",
        )
        .await
        .expect("reopen");
        assert_eq!(s.session().account, account, "the same account");
        assert_eq!(inventory(&mut s).await, after);
        // A duplicate claim (same request id) is still refused or ignored:
        // the request table came back too.
        let dup = s.call(claim(1000, 0)).await;
        assert_eq!(inventory(&mut s).await, after, "{dup:?}");

        // Compaction changes nothing.
        s.compact().expect("compact");
        assert!(storage.0.lock().unwrap().journal.is_empty());
        drop(s);
        let mut s = SoloStore::open(
            cfg(clock.clone()),
            Box::new(storage.clone()),
            "profile-0",
            "Ray",
        )
        .await
        .expect("reopen after compaction");
        assert_eq!(inventory(&mut s).await, after);
        s.store()
            .check_invariants()
            .expect("dupe-scan invariants hold");
        const { assert!(COMPACT_EVERY > 3) };
    });
}

/// FATE-136: signing in (which the journal replay does for every entry)
/// does not move the ids new rows get, so a replay after a restart gives
/// every row the id it had.
#[test]
fn a_replay_gives_rows_the_ids_they_had() {
    use fate_meta::wire::{Call, Reply};
    use fate_meta_memory::persist::{MemoryStorage, SoloStorage, SoloStore};
    #[derive(Clone, Default)]
    struct Shared(std::rc::Rc<std::cell::RefCell<MemoryStorage>>);
    impl SoloStorage for Shared {
        fn load(&mut self) -> Result<fate_meta_memory::persist::Saved, fate_meta::MetaError> {
            self.0.borrow_mut().load()
        }
        fn append(&mut self, e: &[u8]) -> Result<(), fate_meta::MetaError> {
            self.0.borrow_mut().append(e)
        }
        fn compact(&mut self, s: &[u8]) -> Result<(), fate_meta::MetaError> {
            self.0.borrow_mut().compact(s)
        }
    }
    let storage = Shared::default();
    let clock = Arc::new(ManualClock::new(1_798_416_000_000));
    let garage = |s: &mut SoloStore| match pollster::block_on(s.call(Call::Garage)).unwrap() {
        Reply::Garage(g) => g,
        _ => panic!(),
    };
    let mut a = pollster::block_on(SoloStore::open(
        cfg(clock.clone()),
        Box::new(storage.clone()),
        "p",
        "p",
    ))
    .unwrap();
    let car = garage(&mut a).into_iter().find(|v| !v.loaner).unwrap();
    // Journalled calls: renames (they sign in again on replay).
    for k in 0..5u128 {
        pollster::block_on(a.call(Call::RenameVehicle {
            req: 100 + k,
            vehicle: car.id,
            name: format!("Car {k}"),
        }))
        .unwrap();
    }
    let before = a.store().snapshot();
    drop(a);
    for _ in 0..3 {
        let b = pollster::block_on(SoloStore::open(
            cfg(clock.clone()),
            Box::new(storage.clone()),
            "p",
            "p",
        ))
        .unwrap();
        assert_eq!(
            b.store().snapshot(),
            before,
            "a reopened store is the same store"
        );
    }
}

/// FATE-136: an own-part salvage claims once, and its rate classes hold,
/// across a compaction and a restart. Claim once rests on the item being
/// destroyed and the request table (never pruned); the rates on the last
/// minute's audit rows (never pruned), both in the snapshot.
#[test]
fn salvage_claims_once_and_its_rates_hold_across_restarts() {
    let clock = Arc::new(ManualClock::new(1_798_416_000_000));
    let mut v = TestVerifier::default();
    v.register(1, ServerRole::Activity, 0xa11);
    let v = Arc::new(v);
    let cfg = || MemoryConfig {
        verifier: v.clone(),
        ..cfg(clock.clone())
    };
    let storage = Shared::default();
    let open = || {
        pollster::block_on(SoloStore::open(cfg(), Box::new(storage.clone()), "p", "p"))
            .expect("open")
    };
    let call = |s: &mut SoloStore, c: Call| {
        clock.advance_ms(100);
        pollster::block_on(s.call(c))
    };
    let mut s = open();
    let me = s.session();
    // Spare tyres from a signed grant, and the pickup they go on.
    for k in 0..10u64 {
        let report = MatchResultReport {
            match_id: 900 + k,
            activity: ActivityId::of("activity.test"),
            source: LootSourceId::of(keys::SRC_COMMON_TIRES),
            origin: None,
            duration_s: 60,
            players: vec![PlayerResult::new(me.account, 100)],
        };
        let auth = v.sign(1, &fate_meta::signing::report_match_result(&report));
        s.store()
            .dev_open_match(900 + k, report.activity, 1, vec![me.account]);
        pollster::block_on(s.store().report_match_result(&auth, report)).expect("tyres");
    }
    let Reply::Garage(g) = call(&mut s, Call::Garage).unwrap() else {
        panic!()
    };
    let car = g.into_iter().find(|v| !v.loaner).expect("pickup");
    let slot = car.fitted[0].0;
    let tyres: Vec<ItemId> = pollster::block_on(s.store().inventory(&me))
        .unwrap()
        .items
        .iter()
        .filter(|i| i.archetype == ArchetypeId::of(keys::TIRE) && i.equipped_on.is_none())
        .map(|i| i.id)
        .collect();
    let rules = cfg().rules;
    let limit = (rules.economy.debris_claims_per_min * rules.economy.plausibility_margin) as usize;
    assert!(tyres.len() > limit, "{} tyres", tyres.len());
    // Fit and salvage up to the claims a minute.
    let mut salvaged = vec![];
    for (k, t) in tyres.iter().enumerate().take(limit) {
        call(
            &mut s,
            Call::Equip {
                req: 10_000 + k as u128,
                vehicle: car.id,
                slot,
                item: *t,
            },
        )
        .expect("equip");
        let got = call(
            &mut s,
            Call::SalvageItem {
                req: 20_000 + k as u128,
                item: *t,
            },
        )
        .expect("salvage");
        assert!(
            matches!(got, Reply::Materials(ref m) if !m.is_empty()),
            "{got:?}"
        );
        salvaged.push(*t);
    }
    // One more is past the rate.
    let next = tyres[limit];
    call(
        &mut s,
        Call::Equip {
            req: 30_000,
            vehicle: car.id,
            slot,
            item: next,
        },
    )
    .expect("equip");
    assert_eq!(
        call(
            &mut s,
            Call::SalvageItem {
                req: 30_001,
                item: next
            }
        ),
        Err(MetaError::Implausible)
    );
    // The first one again, under a new request: gone.
    assert_eq!(
        call(
            &mut s,
            Call::SalvageItem {
                req: 30_002,
                item: salvaged[0]
            }
        ),
        Err(MetaError::NotFound)
    );
    // Compact and restart.
    s.compact().expect("compact");
    drop(s);
    let mut s = open();
    assert_eq!(
        call(
            &mut s,
            Call::SalvageItem {
                req: 30_003,
                item: salvaged[0]
            }
        ),
        Err(MetaError::NotFound),
        "claimed again after a restart"
    );
    assert_eq!(
        call(
            &mut s,
            Call::SalvageItem {
                req: 30_004,
                item: next
            }
        ),
        Err(MetaError::Implausible),
        "the minute's rate held across the restart"
    );
    // The first request again replays its answer, granting nothing new.
    let before = pollster::block_on(s.store().inventory(&s.session()))
        .unwrap()
        .materials;
    assert!(
        call(
            &mut s,
            Call::SalvageItem {
                req: 20_000,
                item: salvaged[0]
            }
        )
        .is_ok()
    );
    assert_eq!(
        pollster::block_on(s.store().inventory(&s.session()))
            .unwrap()
            .materials,
        before
    );
    // A minute later the rate allows it.
    clock.advance_ms(61_000);
    assert!(
        call(
            &mut s,
            Call::SalvageItem {
                req: 30_005,
                item: next
            }
        )
        .is_ok()
    );
    assert!(
        pollster::block_on(s.store().dupe_scan())
            .unwrap()
            .is_empty()
    );
}

/// FATE-136: a world object's debris stays claimed, and a set piece stays
/// claimed under any placement, across a compaction and a restart, and the
/// debris claims a minute count own-part salvage and world objects
/// together. Claim once rests on the placement's mark in the request table
/// (never pruned), the rates on the last minute's audit rows (never
/// pruned), both in the snapshot.
#[test]
fn debris_claims_once_across_restarts() {
    let clock = Arc::new(ManualClock::new(1_798_416_000_000));
    let storage = Shared::default();
    let open = || {
        pollster::block_on(SoloStore::open(
            cfg(clock.clone()),
            Box::new(storage.clone()),
            "p",
            "p",
        ))
        .expect("open")
    };
    let call = |s: &mut SoloStore, c: Call| {
        clock.advance_ms(100);
        pollster::block_on(s.call(c))
    };
    let world = 0x5eed_u64;
    let chunk = DebrisId::of(keys::DEBRIS_CHUNK);
    let bogie = DebrisId::of(keys::DEBRIS_SET_PIECE);
    let at = |index: u32, class: DebrisClass| Placement {
        chunk: ChunkCoord { x: 4, y: 0, z: -1 },
        index,
        piece: 0,
        class,
    };
    let claim = |req: u128, index: u32, object: DebrisId, class| Call::ClaimDebris {
        req,
        world,
        placement: at(index, class),
        object,
    };
    let mut s = open();
    // Break a prop chunk and claim it; claim it again.
    assert!(matches!(
        call(&mut s, claim(1, 0, chunk, DebrisClass::Prop)),
        Ok(Reply::Materials(ref m)) if !m.is_empty()
    ));
    assert_eq!(
        call(&mut s, claim(2, 0, chunk, DebrisClass::Prop)),
        Err(MetaError::Conflict)
    );
    // The set piece, then the set piece under another placement.
    assert!(call(&mut s, claim(3, 0, bogie, DebrisClass::VehiclePart)).is_ok());
    assert_eq!(
        call(&mut s, claim(4, 9, bogie, DebrisClass::VehiclePart)),
        Err(MetaError::Conflict)
    );
    // A forged placement: outside the world's grid.
    let edge = cfg(clock.clone()).rules.economy.debris_grid_half_chunks;
    assert_eq!(
        call(
            &mut s,
            Call::ClaimDebris {
                req: 5,
                world,
                placement: Placement {
                    chunk: ChunkCoord {
                        x: edge,
                        y: 0,
                        z: 0
                    },
                    ..at(0, DebrisClass::Prop)
                },
                object: chunk,
            }
        ),
        Err(MetaError::Implausible)
    );
    // Fill the minute's debris claims (two are in), then one more is past it.
    let rules = cfg(clock.clone()).rules;
    let limit = (rules.economy.debris_claims_per_min * rules.economy.plausibility_margin) as u32;
    for k in 2..limit {
        assert!(
            call(
                &mut s,
                claim(100 + u128::from(k), k, chunk, DebrisClass::Prop)
            )
            .is_ok(),
            "claim {k}"
        );
    }
    let over = claim(500, limit, chunk, DebrisClass::Prop);
    assert_eq!(call(&mut s, over.clone()), Err(MetaError::Implausible));
    // Compact, restart: every refusal holds.
    s.compact().expect("compact");
    drop(s);
    let mut s = open();
    assert_eq!(
        call(&mut s, claim(6, 0, chunk, DebrisClass::Prop)),
        Err(MetaError::Conflict),
        "a placement claimed again after a restart"
    );
    assert_eq!(
        call(&mut s, claim(7, 3, bogie, DebrisClass::VehiclePart)),
        Err(MetaError::Conflict),
        "a set piece claimed again after a restart"
    );
    assert_eq!(
        call(&mut s, claim(8, limit, chunk, DebrisClass::Prop)),
        Err(MetaError::Implausible),
        "the minute's rate held across the restart"
    );
    // The first request replays its answer, granting nothing new.
    let before = pollster::block_on(s.store().inventory(&s.session()))
        .unwrap()
        .materials;
    assert!(call(&mut s, claim(1, 0, chunk, DebrisClass::Prop)).is_ok());
    assert_eq!(
        pollster::block_on(s.store().inventory(&s.session()))
            .unwrap()
            .materials,
        before
    );
    // And without a compaction: reopen from the journal alone.
    drop(s);
    let mut s = open();
    assert_eq!(
        call(&mut s, claim(9, 0, chunk, DebrisClass::Prop)),
        Err(MetaError::Conflict)
    );
    // A minute later the rate allows the next placement.
    clock.advance_ms(61_000);
    assert!(call(&mut s, claim(10, limit, chunk, DebrisClass::Prop)).is_ok());
    assert!(
        pollster::block_on(s.store().dupe_scan())
            .unwrap()
            .is_empty()
    );
}
