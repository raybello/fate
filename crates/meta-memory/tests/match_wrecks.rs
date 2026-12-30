//! FATE-61's wreck rule (FATE-62's `persist_wrecks`):
//! a wreck in an activity listed in `economy.ron`'s `matches.persist_wrecks`
//! wrecks the owned vehicle for good, with its part damage; anywhere else it
//! costs condition only. This test sets the flag on its own copy of the
//! rules.

use std::sync::Arc;

use fate_meta::conformance::{FixtureRoller, catalog, keys};
use fate_meta::*;
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};

const BRAWL: &str = "activity.brawl_persist";

fn store(persist: bool) -> (MemoryStore, Arc<TestVerifier>) {
    let mut rules = MetaRules::load(&MetaRules::repo_data_dir()).expect("rules");
    if persist {
        rules.economy.matches.persist_wrecks = vec![BRAWL.into()];
    }
    let mut v = TestVerifier::default();
    v.register(1, ServerRole::Activity, 0xa11);
    let v = Arc::new(v);
    let s = MemoryStore::new(MemoryConfig {
        rules: Arc::new(rules),
        catalog: Arc::new(catalog()),
        roller: Arc::new(FixtureRoller),
        verifier: v.clone(),
        clock: Arc::new(ManualClock::new(1_798_372_800_000)),
        seed: 61,
        allow_sandbox: false,
    });
    (s, v)
}

/// Reports `who`'s pickup wrecked with 400 damage on one tyre; returns the
/// vehicle afterwards and the tyre's condition before and after.
fn wreck(persist: bool) -> (VehicleView, u16, u16) {
    let (s, v) = store(persist);
    let me = pollster::block_on(s.sign_in(Credential::Dev {
        subject: "wrecked".into(),
        display_name: "Wrecked".into(),
    }))
    .expect("sign in");
    let car = pollster::block_on(s.garage(&me))
        .expect("garage")
        .into_iter()
        .find(|c| !c.loaner)
        .expect("pickup");
    let tyre = car.fitted[0].1;
    let cond = |s: &MemoryStore| {
        pollster::block_on(s.inventory(&me))
            .expect("inventory")
            .items
            .iter()
            .find(|i| i.id == tyre)
            .expect("tyre")
            .condition
    };
    let before = cond(&s);
    let report = MatchResultReport {
        match_id: 61,
        activity: ActivityId::of(BRAWL),
        source: LootSourceId::of(keys::SRC_MATERIALS),
        origin: None,
        duration_s: 300,
        players: vec![PlayerResult {
            vehicle: Some(car.id),
            wrecked: true,
            part_damage: vec![(tyre, 400)],
            ..PlayerResult::new(me.account, 100)
        }],
    };
    s.dev_open_match(61, report.activity, 1, vec![me.account]);
    let auth = v.sign(1, &signing::report_match_result(&report));
    pollster::block_on(s.report_match_result(&auth, report)).expect("report");
    let after = pollster::block_on(s.garage(&me))
        .expect("garage")
        .into_iter()
        .find(|c| c.id == car.id)
        .expect("the vehicle is still listed");
    (after, before, cond(&s))
}

#[test]
fn a_wreck_persists_only_where_the_activity_says() {
    let (car, before, after) = wreck(true);
    assert_eq!(car.state, VehicleState::Wrecked);
    assert!(
        car.wreck_damage.iter().any(|&(_, d)| d == 400),
        "{:?}",
        car.wreck_damage
    );
    // The damage goes on the wreck (break_down reads it), not on the part.
    assert_eq!(after, before);

    let (car, before, after) = wreck(false);
    assert_eq!(car.state, VehicleState::Ok);
    assert_eq!(after, before.saturating_sub(400));
}

/// A player can bring the loaner. It has nothing to lose, and it must not
/// void the report for everybody else.
#[test]
fn a_wrecked_loaner_costs_nothing() {
    let (s, v) = store(true);
    let me = pollster::block_on(s.sign_in(Credential::Dev {
        subject: "loaner".into(),
        display_name: "Loaner".into(),
    }))
    .expect("sign in");
    // Without a vehicle of their own that drives, the garage lends one.
    let car = pollster::block_on(s.garage(&me)).expect("garage").remove(0);
    let send = |match_id: u64, vehicle: VehicleId| {
        let report = MatchResultReport {
            match_id,
            activity: ActivityId::of(BRAWL),
            source: LootSourceId::of(keys::SRC_MATERIALS),
            origin: None,
            duration_s: 300,
            players: vec![PlayerResult {
                vehicle: Some(vehicle),
                wrecked: true,
                ..PlayerResult::new(me.account, 100)
            }],
        };
        s.dev_open_match(match_id, report.activity, 1, vec![me.account]);
        let auth = v.sign(1, &signing::report_match_result(&report));
        pollster::block_on(s.report_match_result(&auth, report)).expect("report");
    };
    send(1, car.id);
    let garage = pollster::block_on(s.garage(&me)).expect("garage");
    let loaner = garage.iter().find(|c| c.loaner).expect("a loaner").id;
    send(2, loaner);
    let garage = pollster::block_on(s.garage(&me)).expect("garage");
    let after = garage.iter().find(|c| c.id == loaner).expect("still there");
    assert_eq!(after.state, VehicleState::Ok);
}
