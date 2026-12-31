//! A match of bots on the activity server, recorded and checked end to end
//! with `fate-tools replay verify` (FATE-64). The scene's rules run on the
//! server's match clock, so a replay without it plays another match: the
//! waves come on other ticks.

use fate_game::activity::{self, ActivityDef, BotInputs};
use fate_replay::Replay;
use fate_server_activity::ActivityServer;
use fate_server_activity::loopback::BotLink;
use fate_server_activity::rules::rules_for;
use fate_tools::replay_check::{Verdict, verify};

/// Plays `def` with bots in every slot until the server closes, through the
/// file format, as a server writes it and a tool reads it.
fn play(def: &ActivityDef, seed: u64) -> Replay {
    let mut server = ActivityServer::with_rules(def, rules_for(def), seed).expect("activity");
    server.record_match(7, &def.id, 0);
    let live = server.host().app.world.get_resource::<BotInputs>().cloned();
    let bots = server.players();
    let mut link = match live {
        Some(live) => BotLink::live(&def.scenario, live, bots, 0.0, seed),
        None => BotLink::new(&def.scenario, bots, 0.0, seed),
    }
    .expect("bots");
    while !server.closed() {
        server.poll_tick(&mut link);
    }
    let bytes = server.finish().0.to_bytes().expect("encode");
    Replay::from_bytes(&bytes).expect("decode")
}

fn assert_verifies(replay: Replay) {
    let (ticks, checkpoints) = (
        replay.ticks(),
        replay.match_log.as_ref().map_or(0, |l| l.checkpoints.len()),
    );
    assert!(checkpoints > 0);
    assert_eq!(
        verify(replay, &mut |_, _| {}).expect("runs"),
        Verdict::Clean { checkpoints, ticks }
    );
}

/// Quarry Rush, cut short after its first wave: the first tick on which a
/// replay with the scene's own clock went wrong. About 5,800 ticks twice, so
/// CI runs it in release (the golden job).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_quarry_rush_bot_match_verifies_past_its_first_wave() {
    let mut def = activity::find("activity.quarry_rush").expect("quarry rush");
    let first = def.quarry.as_ref().expect("rules").waves.first_s;
    def.countdown_s = 1.0;
    def.duration_s = Some(first + 4.0);
    def.results_s = 1.0;
    let replay = play(&def, 1);
    let log = replay.clock.clone();
    assert!(log.last().is_some_and(|(_, c)| c.over && c.players == 12));
    assert_verifies(replay);
}

/// Scrapyard Brawl, 40 s of it: twelve bots fight, and the replay plays the
/// same fight. CI runs it in release (the golden job).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_scrapyard_brawl_bot_match_verifies() {
    let mut def = activity::find("activity.scrapyard_brawl").expect("scrapyard brawl");
    def.countdown_s = 1.0;
    def.duration_s = Some(40.0);
    def.results_s = 1.0;
    let replay = play(&def, 1);
    assert_eq!(replay.header.player_count, 12);
    assert_verifies(replay);
}

/// The whole 12 minutes, as `fate-server-activity --activity
/// activity.quarry_rush --record` plays them. Nightly (soak.yml).
#[test]
#[ignore = "slow: a whole match twice; run with --release -- --ignored"]
fn a_whole_quarry_rush_bot_match_verifies() {
    assert_verifies(play(
        &activity::find("activity.quarry_rush").expect("quarry rush"),
        1,
    ));
}
