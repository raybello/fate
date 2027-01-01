//! The starter pickup comes with a basic gun (owner-approved 2026-12-31):
//! `data/meta.ron`'s `starter.weapons`. A new account's pickup is armed when
//! it is made. An account made before that, still on its unarmed starter,
//! gets the gun on its next sign-in, and only once.

use std::sync::Arc;

use fate_meta::conformance::{FixtureRoller, catalog, keys};
use fate_meta::*;
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};

/// The rules, with the starter kit as it was before it came armed, or as
/// the data has it now.
fn cfg(armed: bool) -> MemoryConfig {
    let mut rules = MetaRules::load(&MetaRules::repo_data_dir()).expect("rules");
    assert!(
        !rules.file.starter.weapons.is_empty(),
        "data/meta.ron arms the starter"
    );
    if !armed {
        rules.file.starter.weapons.clear();
    }
    MemoryConfig {
        rules: Arc::new(rules),
        catalog: Arc::new(catalog()),
        roller: Arc::new(FixtureRoller),
        verifier: Arc::new(TestVerifier::default()),
        clock: Arc::new(ManualClock::new(1_798_372_800_000)),
        seed: 62,
        allow_sandbox: false,
    }
}

fn sign_in(s: &MemoryStore) -> Session {
    pollster::block_on(s.sign_in(Credential::Dev {
        subject: "starter".into(),
        display_name: "Starter".into(),
    }))
    .expect("sign in")
}

/// The archetypes fitted to the account's own pickup.
fn fitted(s: &MemoryStore, me: &Session) -> Vec<ArchetypeId> {
    let car = pollster::block_on(s.garage(me))
        .expect("garage")
        .into_iter()
        .find(|c| !c.loaner)
        .expect("the starter pickup");
    let inv = pollster::block_on(s.inventory(me)).expect("inventory");
    car.fitted
        .iter()
        .map(|(_, id)| {
            inv.items
                .iter()
                .find(|i| i.id == *id)
                .expect("item")
                .archetype
        })
        .collect()
}

fn guns(s: &MemoryStore, me: &Session) -> usize {
    let mg = ArchetypeId::of(keys::STARTER_MG);
    fitted(s, me).iter().filter(|a| **a == mg).count()
}

#[test]
fn a_new_account_starts_armed() {
    let s = MemoryStore::new(cfg(true));
    let me = sign_in(&s);
    assert_eq!(guns(&s, &me), 1);
    // A second sign-in fits no second gun.
    let me = sign_in(&s);
    assert_eq!(guns(&s, &me), 1);
}

#[test]
fn an_older_unarmed_starter_gets_the_gun_once() {
    let old = MemoryStore::new(cfg(false));
    let me = sign_in(&old);
    assert_eq!(guns(&old, &me), 0, "made before the starter came armed");
    let saved = old.snapshot();

    // The same account, signing in once the data arms the starter.
    let s = MemoryStore::restore(cfg(true), &saved).expect("restore");
    let me = sign_in(&s);
    assert_eq!(guns(&s, &me), 1, "armed on its next sign-in");
    let inv = pollster::block_on(s.inventory(&me)).expect("inventory");
    let gun = inv
        .items
        .iter()
        .find(|i| i.archetype == ArchetypeId::of(keys::STARTER_MG))
        .expect("the gun");
    assert_eq!(gun.source, ItemSource::Starter);
    assert_eq!(gun.condition, 1000, "a new gun, not worn like the tyres");
    let items = inv.items.len();
    let me = sign_in(&s);
    assert_eq!(guns(&s, &me), 1, "once");
    let inv = pollster::block_on(s.inventory(&me)).expect("inventory");
    assert_eq!(inv.items.len(), items);
}
