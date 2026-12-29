//! Leaving effects, sounds and audio cues out does not change the simulation
//! (FATE-157).

use bevy_ecs::message::Messages;
use fate_core::audio::AudioEvent;
use fate_core::vfx::VfxEvent;
use fate_game::mission::AudioCue;
use fate_game::sim_host::SimHost;

/// Scenes that between them write every kind, and how long to run each.
const SCENES: [(&str, u32); 5] = [
    ("test.weapons.mg", 300),
    ("test.wreck.wall", 300),
    ("test.possess", 120),
    ("test.abilities.storm_host", 300),
    ("m1.first_host", 120),
];

fn count<M: bevy_ecs::message::Message>(h: &SimHost) -> Option<usize> {
    h.app.world.get_resource::<Messages<M>>().map(Messages::len)
}

#[test]
fn the_hashes_are_the_same_with_and_without_presentation() {
    let (mut vfx, mut audio, mut cues) = (0, 0, 0);
    for (id, ticks) in SCENES {
        let mut client = SimHost::new(id, 1).expect(id);
        let mut server = SimHost::headless(id, 1).expect(id);
        for t in 1..=ticks {
            let inputs = client.scripted_inputs();
            client.step(inputs.clone());
            server.step(inputs);
            assert_eq!(client.hash(), server.hash(), "{id}, tick {t}");
        }
        vfx += count::<VfxEvent>(&client).unwrap_or(0);
        audio += count::<AudioEvent>(&client).unwrap_or(0);
        cues += count::<AudioCue>(&client).unwrap_or(0);
        assert_eq!(count::<VfxEvent>(&server), None, "{id}");
        assert_eq!(count::<AudioEvent>(&server), None, "{id}");
        assert_eq!(count::<AudioCue>(&server), None, "{id}");
    }
    assert!(
        vfx > 0 && audio > 0 && cues > 0,
        "the scenes say nothing: {vfx} effects, {audio} sounds, {cues} cues"
    );
}
