//! Quarry Rush on the activity server (FATE-63): the server drives the
//! scene's match clock, plays the activity's rules from its file, and
//! reports the results when the match ends.

use std::sync::Arc;

use fate_core::InputFrame;
use fate_game::activity::{self, MatchClock};
use fate_game::quarry::QuarryRun;
use fate_server_activity::lifecycle::{EndReason, Phase};
use fate_server_activity::link::{ConnId, Reply};
use fate_server_activity::rules::rules_for;
use fate_server_activity::session::Pass;
use fate_server_activity::{ActivityServer, InputPacket, Link, LinkEvent, Snapshot};

#[derive(Default)]
struct Script {
    next: Vec<LinkEvent>,
}

impl Link for Script {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        out.append(&mut self.next);
    }
    fn reply(&mut self, _: ConnId, _: Reply) {}
    fn send(&mut self, _: &Arc<Snapshot>) {}
}

#[test]
fn the_server_starts_the_quarry_clock_and_reports_the_outcome() {
    let mut def = activity::find("activity.quarry_rush").expect("quarry rush");
    // One player, half a second of countdown, one second of play.
    def.min_players = 1;
    def.join_wait_s = 0.0;
    def.countdown_s = 0.5;
    def.duration_s = Some(1.0);
    def.results_s = 0.0;
    if let Some(q) = def.quarry.as_mut() {
        q.quota_per_player = 10.0;
    }
    let mut server = ActivityServer::with_rules(&def, rules_for(&def), 3).expect("activity");
    let world = &server.host().app.world;
    assert!(
        world.resource::<MatchClock>().server,
        "the scene leaves the clock to the server"
    );
    assert_eq!(
        world.resource::<QuarryRun>().def.quota_per_player,
        10.0,
        "the server's rules"
    );
    let mut link = Script::default();
    link.next.push(LinkEvent::Join {
        conn: ConnId(1),
        pass: Pass::local(1),
    });
    while !server.closed() && server.next_tick() < 400 {
        let t = server.next_tick();
        link.next.push(LinkEvent::Input(
            ConnId(1),
            InputPacket {
                first_tick: t,
                frames: vec![InputFrame::default()],
                view_tick: None,
                rtt_ms: None,
            },
        ));
        assert!(server.results().is_none() || !server.phase().playing());
        server.tick(&mut link);
    }
    assert_eq!(
        server.phase(),
        Phase::Closed {
            reason: EndReason::Time
        }
    );
    let world = &server.host().app.world;
    let clock = *world.resource::<MatchClock>();
    assert_eq!(
        (clock.running_from, clock.players, clock.over),
        (Some(30), 1, true)
    );
    assert_eq!(world.resource::<QuarryRun>().quota, 10.0);
    let r = server.results().expect("the match ended");
    assert_eq!(r.activity, "activity.quarry_rush");
    assert_eq!(r.reason, EndReason::Time);
    assert_eq!(r.played_s, 1.0);
    // Nothing delivered: consolation, no drops.
    assert_eq!((r.outcome, r.drop_scale), (Some("consolation"), 0.0));
    assert_eq!(r.players.len(), 1);
    assert_eq!(
        (r.players[0].slot, r.players[0].role, r.players[0].completed),
        (0, None, true)
    );
}
