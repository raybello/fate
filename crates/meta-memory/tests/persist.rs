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
