//! The activity server with bots over the in-process link (FATE-56).

use std::collections::BTreeSet;

use fate_game::replicate::Detail;
use fate_game::sim_host::SimHost;
use fate_replay::HashLine;
use fate_server_activity::ActivityServer;
use fate_server_activity::loopback::BotLink;

const YARD: &str = "server.yard30";

fn serve(id: &str, loss: f32, ticks: u32) -> (ActivityServer, BotLink) {
    let mut server = ActivityServer::new(id, 7).expect("activity");
    let mut link = BotLink::new(id, server.players(), loss, 7).expect("activity");
    for _ in 0..ticks {
        server.tick(&mut link);
    }
    (server, link)
}

#[test]
fn a_clean_link_runs_the_match_the_players_meant() {
    let (server, _) = serve("smoke.pickup1", 0.0, 180);
    let mut direct = SimHost::new("smoke.pickup1", 7).expect("scenario");
    for _ in 0..180 {
        let inputs = direct.scripted_inputs();
        direct.step(inputs);
    }
    assert_eq!(server.host().hash(), direct.hash());
}

#[test]
fn the_input_log_of_a_lossy_match_replays_to_the_same_hashes() {
    // Losing six packets in ten makes the server repeat inputs.
    let (server, link) = serve("smoke.pickup1", 0.6, 300);
    assert!(link.lost > 0);
    assert!(server.input_stats()[0].repeated > 0);
    let (replay, hashes) = server.finish();
    assert_eq!(hashes.len(), 5);
    let mut again = SimHost::new(&replay.header.scenario, replay.header.seed).expect("scenario");
    let mut seen = Vec::new();
    for t in 0..300 {
        again.step(replay.inputs_at(t));
        if (t + 1) % 60 == 0 {
            seen.push(HashLine {
                tick: t + 1,
                hash: again.hash(),
            });
        }
    }
    assert_eq!(seen, hashes);
}

#[test]
fn thirty_players_share_a_match_across_the_lod_tiers() {
    // Long enough to pass the LOD dwell (60 ticks) and pick up speed.
    let (server, link) = serve(YARD, 0.05, 120);
    assert_eq!(server.players(), 30);
    assert_eq!(link.snapshots, 60, "30 Hz");
    let snapshot = link.last.expect("a snapshot");
    let mut drivers = BTreeSet::new();
    let mut tiers = BTreeSet::new();
    for r in &snapshot.replicas {
        let Detail::Vehicle(v) = &r.detail else {
            continue;
        };
        tiers.insert(v.lod_tier);
        if let Some(d) = v.driver {
            assert_eq!(v.lod_tier, 0, "player {d}'s own vehicle");
            assert!(r.motion.lin_vel.z < -1.0, "player {d} is not driving");
            drivers.insert(d);
        }
    }
    assert_eq!(drivers.len(), 30);
    assert_eq!(tiers, BTreeSet::from([0, 1, 2, 3]));
}

#[test]
fn live_bots_send_what_the_scene_chose() {
    use std::sync::{Arc, Mutex};

    use fate_core::InputFrame;
    use fate_game::activity::BotInputs;

    let chosen = Arc::new(Mutex::new(vec![InputFrame::default()]));
    let source = chosen.clone();
    let live = BotInputs(Arc::new(move || source.lock().expect("chosen").clone()));
    let mut server = ActivityServer::new("smoke.pickup1", 7).expect("activity");
    let mut link = BotLink::live("smoke.pickup1", live, 1, 0.0, 7).expect("activity");
    let go = InputFrame {
        throttle: 90,
        ..InputFrame::default()
    };
    for t in 0..20 {
        if t == 10 {
            *chosen.lock().expect("chosen") = vec![go];
        }
        server.tick(&mut link);
    }
    // Each tick's frame is what the scene had chosen when the link first
    // sent that tick, LEAD ticks ahead.
    assert_eq!(link.intended(5), Some(&[InputFrame::default()][..]));
    assert_eq!(link.intended(10 + 3), Some(&[go][..]));
}
