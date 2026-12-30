//! FATE-64: a match replay checks itself. `replay verify` passes a clean
//! recording, and catches a deliberately injected divergence at the first
//! checkpoint after it, naming the vehicle.
//!
//! The recording is made here the way the activity server makes it: the
//! scenario's script through a `SimHost`, net ids handed out every
//! `SNAPSHOT_EVERY` ticks, and a checkpoint every 60.

use fate_game::physics::Physics;
use fate_game::replicate::{NetIds, SNAPSHOT_EVERY, replica_hashes};
use fate_game::sim_host::SimHost;
use fate_game::vehicle::{DriverInput, Vehicles};
use fate_sim::PhysicsWorld as _;
use fate_tools::replay::{Checkpoint, Header, Recorder, Replay};
use fate_tools::replay_check::{Verdict, verify};

const SCENE: &str = "server.yard30";
const TICKS: u32 = 240;

fn record() -> Replay {
    let mut host = SimHost::new(SCENE, 64).expect("scenario");
    let mut rec = Recorder::new(Header {
        build_hash: [0; 20],
        seed: 64,
        scenario: SCENE.into(),
        tick_rate: 60,
        start_tick: 0,
        player_count: host.players(),
    });
    rec.start_match(64, "activity.yard_skirmish", 1);
    for t in 0..TICKS {
        let inputs = host.scripted_inputs();
        rec.record(t, &inputs);
        host.step(inputs);
        let done = t + 1;
        if done.is_multiple_of(SNAPSHOT_EVERY) {
            NetIds::update(&mut host.app.world);
        }
        if done.is_multiple_of(60) {
            rec.record_checkpoint(Checkpoint {
                tick: done,
                hash: host.hash(),
                objects: replica_hashes(&host.app.world),
            });
        }
    }
    let r = rec.finish();
    // Through the file format, as a server writes it and a tool reads it.
    Replay::from_bytes(&r.to_bytes().expect("encode")).expect("decode")
}

/// Pushes the vehicle in `slot` up by 0.5 m/s.
fn nudge(host: &mut SimHost, slot: usize) {
    let world = &mut host.app.world;
    let body = world
        .resource::<Vehicles>()
        .0
        .iter()
        .find(|v| {
            world
                .get::<DriverInput>(v.entity)
                .is_some_and(|d| d.0 == slot)
        })
        .map(|v| v.assembly.root)
        .expect("a vehicle in the slot");
    let mut physics = world.resource_mut::<Physics>();
    let mut s = physics.world.body_state(body);
    s.lin_vel.y += 0.5;
    physics.world.set_body_state(body, &s);
}

#[test]
fn a_clean_match_replay_verifies_and_an_injected_divergence_is_caught() {
    let replay = record();
    let log = replay.match_log.as_ref().expect("a match log");
    assert_eq!(log.checkpoints.len(), 4);
    assert!(
        log.checkpoints.iter().all(|c| !c.objects.is_empty()),
        "checkpoints hold the objects' hashes"
    );

    assert_eq!(
        verify(replay.clone(), &mut |_, _| {}).expect("verify"),
        Verdict::Clean {
            checkpoints: 4,
            ticks: TICKS
        }
    );

    // Injected after tick 130: the checkpoint at 180 is the first to see it.
    let verdict = verify(replay, &mut |done, host| {
        if done == 130 {
            nudge(host, 3);
        }
    })
    .expect("verify");
    let Verdict::Diverged { tick, objects, .. } = verdict else {
        panic!("the divergence was not caught: {verdict:?}");
    };
    assert_eq!(tick, 180);
    assert!(
        objects
            .first()
            .is_some_and(|o| o.what.ends_with("(slot 3)")),
        "the first object named is not the nudged vehicle: {objects:?}"
    );
}
