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

/// A player whose own vehicle is a wreck drives the loaner. In every activity
/// a report that names it is accepted: everybody is credited, and the loaner
/// loses nothing, whether or not the activity's wrecks persist.
#[test]
fn a_loaner_costs_nothing_and_everybody_is_credited() {
    let (s, v) = store(true);
    let sign_in = |name: &str| {
        pollster::block_on(s.sign_in(Credential::Dev {
            subject: name.into(),
            display_name: name.into(),
        }))
        .expect("sign in")
    };
    let (me, other) = (sign_in("loaner"), sign_in("other"));
    let garage = |who: &Session| pollster::block_on(s.garage(who)).expect("garage");
    let items = |who: &Session| {
        pollster::block_on(s.inventory(who))
            .expect("inventory")
            .items
    };
    let report = |match_id: u64, activity: &str, players: Vec<PlayerResult>| {
        let report = MatchResultReport {
            match_id,
            activity: ActivityId::of(activity),
            source: LootSourceId::of(keys::SRC_MATERIALS),
            origin: None,
            duration_s: 300,
            players,
        };
        let who = report.players.iter().map(|p| p.account).collect();
        s.dev_open_match(match_id, report.activity, 1, who);
        let auth = v.sign(1, &signing::report_match_result(&report));
        pollster::block_on(s.report_match_result(&auth, report))
    };

    // Their own pickup is wrecked for good, so the garage lends one.
    let own = garage(&me).into_iter().find(|c| !c.loaner).expect("pickup");
    let line = PlayerResult {
        vehicle: Some(own.id),
        wrecked: true,
        ..PlayerResult::new(me.account, 100)
    };
    report(1, BRAWL, vec![line]).expect("the pickup's wreck");
    let loaner = garage(&me).into_iter().find(|c| c.loaner).expect("loaner");
    let theirs = garage(&other).into_iter().find(|c| !c.loaner);
    let theirs = theirs.expect("the other player's pickup");
    let tyre = theirs.fitted[0].1;

    for (match_id, activity) in [(2, BRAWL), (3, "activity.wrecks_do_not_persist")] {
        let (garage_before, items_before) = (garage(&me), items(&me));
        let tyre_at = || {
            items(&other)
                .iter()
                .find(|i| i.id == tyre)
                .map(|i| i.condition)
        };
        let tyre_before = tyre_at().expect("tyre");
        let receipts = report(
            match_id,
            activity,
            vec![
                PlayerResult {
                    vehicle: Some(loaner.id),
                    wrecked: true,
                    // The wrecked pickup's parts, which the loaner does not have.
                    part_damage: own.fitted.iter().map(|&(_, i)| (i, 1000)).collect(),
                    placement: 2,
                    ..PlayerResult::new(me.account, 100)
                },
                PlayerResult {
                    vehicle: Some(theirs.id),
                    part_damage: vec![(tyre, 50)],
                    placement: 1,
                    ..PlayerResult::new(other.account, 100)
                },
            ],
        )
        .unwrap_or_else(|e| panic!("{activity}: {e}"));

        // Both are credited: loot, the result and the mmr.
        assert_eq!(receipts.len(), 2, "{activity}");
        for (r, who) in receipts.iter().zip([&me, &other]) {
            assert_eq!(r.account, who.account);
            assert!(!r.materials.is_empty(), "{activity}: {r:?}");
            let row = pollster::block_on(s.match_result(who, match_id)).expect("a result");
            assert_eq!(row.receipt, *r);
            assert_ne!(row.mmr_after, row.mmr_before, "{activity}");
        }
        assert_eq!(tyre_at(), Some(tyre_before - 50), "{activity}");
        // The loaner is as it was, and no part was damaged or handed back.
        assert_eq!(garage(&me), garage_before, "{activity}");
        assert_eq!(items(&me), items_before, "{activity}");
    }

    // Somebody else's loaner is still a cheat.
    let line = PlayerResult {
        vehicle: Some(loaner.id),
        ..PlayerResult::new(other.account, 100)
    };
    assert_eq!(report(4, BRAWL, vec![line]), Err(MetaError::Implausible));
}
