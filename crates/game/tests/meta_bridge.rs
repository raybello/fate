//! FATE-136: the request bridge. A system pushes a call, the drain runs it
//! against a store between ticks, and the reply arrives at the start of the
//! next tick, before `FixedUpdate`: a drop appears only after the store's
//! answer.

use std::sync::Arc;

use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use fate_core::{App, Tick};
use fate_game::meta_bridge::{self, MetaReply, MetaRequests};
use fate_meta::wire::{Call, Reply};
use fate_meta::*;
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};

fn store_with(clock: Arc<ManualClock>) -> MemoryStore {
    let (rules, catalog, roller) = meta_bridge::solo_parts();
    MemoryStore::new(MemoryConfig {
        rules,
        catalog,
        roller,
        verifier: Arc::new(TestVerifier::default()),
        clock,
        seed: 1,
        allow_sandbox: false,
    })
}

fn store() -> MemoryStore {
    store_with(Arc::new(ManualClock::new(1_798_243_200_000)))
}

/// What the test system saw: (tick, reply).
#[derive(Resource, Default)]
struct Seen(Vec<(u32, MetaReply)>);

fn ask_on_tick_3(tick: Res<Tick>, mut reqs: ResMut<MetaRequests>) {
    if tick.0 == 3 {
        reqs.push(tick.0, 0, |_| Call::Inventory);
    }
}

fn watch(tick: Res<Tick>, mut replies: MessageReader<MetaReply>, mut seen: ResMut<Seen>) {
    for r in replies.read() {
        seen.0.push((tick.0, r.clone()));
    }
}

#[test]
fn a_reply_arrives_at_the_start_of_the_next_tick() {
    let mut app = App::new();
    meta_bridge::install(&mut app);
    app.world.init_resource::<Seen>();
    app.fixed.add_systems(
        (ask_on_tick_3, watch)
            .chain()
            .in_set(fate_core::FixedUpdate),
    );
    let st = store();
    let s = pollster::block_on(st.sign_in(Credential::Dev {
        subject: "test".into(),
        display_name: "Test".into(),
    }))
    .unwrap();
    let mut drained = 0;
    for _ in 0..6 {
        app.step_ticks(1);
        drained += meta_bridge::drain_blocking(&mut app.world, &st, &s);
    }
    assert_eq!(drained, 1);
    let seen = &app.world.resource::<Seen>().0;
    assert_eq!(seen.len(), 1, "{seen:?}");
    let (tick, reply) = &seen[0];
    assert_eq!(reply.sent_tick, 3);
    assert_eq!(*tick, 4, "the reply is read on the next tick");
    assert!(matches!(reply.result, Ok(Reply::Inventory(_))), "{reply:?}");
}

#[test]
fn a_solo_claim_is_rolled_by_the_store_through_the_bridge() {
    let mut app = App::new();
    meta_bridge::install(&mut app);
    app.world.insert_resource(MetaRequests::new(42));
    let clock = Arc::new(ManualClock::new(1_798_243_200_000));
    let st = store_with(clock.clone());
    let s = pollster::block_on(st.sign_in(Credential::Dev {
        subject: "p".into(),
        display_name: "P".into(),
    }))
    .unwrap();
    let (_, catalog, _) = meta_bridge::solo_parts();
    let scrap = catalog
        .materials
        .iter()
        .find(|(_, m)| m.key == "mat.scrap_steel")
        .map(|(id, _)| *id)
        .expect("scrap steel");
    let before = pollster::block_on(st.inventory(&s)).unwrap();
    app.world
        .resource_mut::<MetaRequests>()
        .push(1, 0, |id| Call::ClaimSoloRewards {
            claim: SoloRewardClaim {
                request_id: id,
                start_tick: 0,
                end_tick: 60 * 60,
                vehicle_class: VehicleClass::of("vehicle.pickup_4x4_art"),
                // Within the pickup's 120 a minute (data/economy.ron).
                materials: vec![(scrap, 100)],
                items: vec![],
            },
        });
    // The claim covers a minute of play: a minute and more of wall clock
    // has passed (the plausibility check).
    clock.advance_ms(120_000);
    meta_bridge::drain_blocking(&mut app.world, &st, &s);
    app.step_ticks(1);
    let replies: Vec<MetaReply> = app
        .world
        .resource_mut::<bevy_ecs::message::Messages<MetaReply>>()
        .drain()
        .collect();
    assert_eq!(replies.len(), 1);
    assert!(
        matches!(replies[0].result, Ok(Reply::Grant(_))),
        "{:?}",
        replies[0]
    );
    let after = pollster::block_on(st.inventory(&s)).unwrap();
    assert_ne!(before, after, "the store granted the claim");
}
