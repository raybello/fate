//! A match from lobby to close, with players joining, dropping and coming
//! back (FATE-56).

use std::sync::Arc;

use bevy_ecs::prelude::World;
use fate_core::{InputFrame, WorldOrigin};
use fate_game::activity::ActivityDef;
use fate_game::lag_comp::LagHistory;
use fate_game::vehicle::Vehicles;
use fate_server_activity::lifecycle::{EndReason, Phase};
use fate_server_activity::link::{ConnId, Reply};
use fate_server_activity::rules::{ActivityEvent, ActivityRules, WreckRules};
use fate_server_activity::server::HOLD;
use fate_server_activity::session::{Pass, Refusal};
use fate_server_activity::{ActivityServer, InputPacket, Link, LinkEvent, Snapshot};

/// A link the test plays by hand.
#[derive(Default)]
struct Script {
    next: Vec<LinkEvent>,
    replies: Vec<(ConnId, Reply)>,
}

impl Link for Script {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        out.append(&mut self.next);
    }
    fn reply(&mut self, conn: ConnId, reply: Reply) {
        self.replies.push((conn, reply));
    }
    fn send(&mut self, _: &Arc<Snapshot>) {}
}

struct Match {
    server: ActivityServer,
    link: Script,
}

impl Match {
    fn new(def: &ActivityDef) -> Self {
        Self::under(def, Box::new(WreckRules::new(def.score)))
    }

    fn under(def: &ActivityDef, rules: Box<dyn ActivityRules>) -> Self {
        Self {
            server: ActivityServer::with_rules(def, rules, 7).expect("activity"),
            link: Script::default(),
        }
    }

    fn join(&mut self, conn: u64, token: u64) {
        self.link.next.push(LinkEvent::Join {
            conn: ConnId(conn),
            pass: Pass::local(token),
        });
    }

    /// Runs until tick `end` with `input` from `conn` on every tick.
    fn drive(&mut self, conn: u64, end: u32, input: impl Fn(u32) -> InputFrame) {
        while self.server.next_tick() < end && !self.server.closed() {
            let t = self.server.next_tick();
            self.link.next.push(LinkEvent::Input(
                ConnId(conn),
                InputPacket {
                    first_tick: t,
                    frames: vec![input(t)],
                    view_tick: None,
                    rtt_ms: None,
                },
            ));
            self.server.tick(&mut self.link);
        }
    }

    /// Runs until tick `end` with nothing arriving.
    fn idle(&mut self, end: u32) {
        while self.server.next_tick() < end && !self.server.closed() {
            self.server.tick(&mut self.link);
        }
    }
}

const GO: InputFrame = InputFrame {
    throttle: 100,
    brake: 0,
    steer: 0,
    buttons: 0,
    aim_yaw: 0,
    aim_pitch: 0,
    aim_range: 0,
};

/// One player; half a second of countdown, two of match, half of results.
fn short() -> ActivityDef {
    ActivityDef {
        min_players: 1,
        join_wait_s: 5.0,
        countdown_s: 0.5,
        duration_s: Some(2.0),
        results_s: 0.5,
        reconnect_s: 0.5,
        ..ActivityDef::free_run("smoke.pickup1")
    }
}

#[test]
fn players_control_their_vehicles_only_while_the_match_runs() {
    let mut m = Match::new(&short());
    m.idle(10);
    assert_eq!(m.server.phase(), Phase::Lobby { until: 300 });
    m.join(1, 11);
    m.drive(1, 40, |_| GO);
    assert_eq!(m.server.phase(), Phase::Countdown { until: 40 });
    m.drive(1, 160, |_| GO);
    assert_eq!(m.server.phase(), Phase::Running { until: Some(160) });
    m.drive(1, 190, |_| GO);
    let reason = EndReason::Time;
    assert_eq!(m.server.phase(), Phase::Ended { reason, until: 190 });
    m.drive(1, 999, |_| GO);
    assert_eq!(m.server.phase(), Phase::Closed { reason });
    assert_eq!(m.server.next_tick(), 190, "a closed match does not tick");
    let (replay, _) = m.server.finish();
    for t in 0..190 {
        let want = if (40..160).contains(&t) { GO } else { HOLD };
        assert_eq!(replay.inputs_at(t), [want], "tick {t}");
    }
}

#[test]
fn a_player_who_comes_back_in_time_drives_on() {
    let mut m = Match::new(&short());
    m.join(1, 11);
    m.drive(1, 50, |_| GO);
    m.link.next.push(LinkEvent::Lost(ConnId(1)));
    m.idle(70);
    assert!(m.server.phase().playing(), "the match waits for them");
    m.join(2, 11);
    m.drive(2, 80, |_| GO);
    let Some((ConnId(2), Reply::Accepted(j))) = m.link.replies.last() else {
        panic!("{:?}", m.link.replies);
    };
    assert_eq!((j.slot, j.tick, j.rejoined), (0, 70, true));
    let (replay, _) = m.server.finish();
    for t in 30..80 {
        let want = if (50..70).contains(&t) { HOLD } else { GO };
        assert_eq!(replay.inputs_at(t), [want], "tick {t}");
    }
}

#[test]
fn a_match_everyone_left_closes_after_the_grace() {
    let mut m = Match::new(&short());
    m.join(1, 11);
    m.drive(1, 50, |_| GO);
    m.link.next.push(LinkEvent::Lost(ConnId(1)));
    m.idle(999);
    let reason = EndReason::Abandoned;
    assert_eq!(m.server.phase(), Phase::Closed { reason });
    assert_eq!(m.server.next_tick(), 80, "30 ticks of grace");
}

#[test]
fn a_stranger_cannot_join_once_it_runs_and_a_second_login_takes_over() {
    let mut m = Match::new(&ActivityDef::free_run("server.yard30"));
    m.join(1, 11);
    m.idle(2);
    m.join(2, 22);
    m.join(3, 11);
    m.idle(3);
    let refused = |c, why| (ConnId(c), Reply::Refused(why));
    assert!(m.link.replies.contains(&refused(2, Refusal::Started)));
    assert!(m.link.replies.contains(&refused(1, Refusal::Replaced)));
    assert_eq!(m.server.sessions().slot_of(ConnId(3)), Some(0));
    assert_eq!(m.server.sessions().connected(), 1);
}

/// Decided after 20 ticks of play.
struct Twenty(u32);

impl ActivityRules for Twenty {
    fn on_event(&mut self, _: &ActivityEvent) {}
    fn on_tick(&mut self, _: u32, _: &World) {
        self.0 += 1;
    }
    fn score(&self, _: usize) -> f32 {
        self.0 as f32
    }
    fn is_over(&self) -> bool {
        self.0 >= 20
    }
}

#[test]
fn the_rules_end_the_match() {
    let mut m = Match::under(&short(), Box::new(Twenty(0)));
    m.join(1, 11);
    m.drive(1, 51, |_| GO);
    let reason = EndReason::Score;
    assert_eq!(m.server.phase(), Phase::Ended { reason, until: 80 });
    assert_eq!(m.server.scores(), [20.0], "nothing scores after the end");
}

#[test]
fn a_spinning_aim_is_counted_and_nothing_else() {
    let mut m = Match::new(&short());
    m.join(1, 11);
    // 20° a tick: 1,200°/s.
    let spin = |t: u32| InputFrame {
        aim_yaw: (t * 3641) as i16,
        ..GO
    };
    m.drive(1, 100, spin);
    assert_eq!(m.server.aim_snaps(), 1);
    let (replay, _) = m.server.finish();
    assert_eq!(
        replay.inputs_at(90),
        [spin(90)],
        "the input is used as sent"
    );
}

#[test]
fn the_history_holds_where_near_vehicles_were() {
    let mut m = Match::new(&ActivityDef::free_run("server.yard30"));
    m.join(1, 11);
    m.drive(1, 90, |_| GO);
    let world = &m.server.host().app.world;
    let origin = world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();
    let h = world.resource::<LagHistory>();
    let (now, then) = (h.at(90).expect("now"), h.at(0).expect("oldest"));
    assert_eq!((now.tick, then.tick), (90, 78));
    let vehicles = &world.resource::<Vehicles>().0;
    let kept: Vec<_> = now.vehicles().collect();
    let near: Vec<_> = vehicles.iter().filter(|v| v.full_sim()).collect();
    assert_eq!(kept.len(), near.len());
    assert!(kept.len() < vehicles.len(), "far vehicles are left out");
    let me = vehicles[0].entity;
    let z = |f: &fate_game::lag_comp::HistoryFrame| f.part(me, 0, origin).expect("root").pos.z;
    assert!(z(now) < z(then) - 0.1, "{} then {}", z(then), z(now));
}

#[test]
fn empty_lobby_counts_down_without_stepping_the_yard() {
    let mut m = Match::new(&short());
    for _ in 0..300 {
        m.server.poll_tick(&mut m.link);
    }
    assert_eq!(m.server.next_tick(), 0);
    assert_eq!(m.server.times.count(), 300);
    assert_eq!(m.server.phase(), Phase::Lobby { until: 0 });
    m.server.poll_tick(&mut m.link);
    assert!(m.server.closed());

    let mut m = Match::new(&short());
    m.server.poll_tick(&mut m.link);
    m.join(1, 11);
    m.server.poll_tick(&mut m.link);
    assert_eq!(m.server.next_tick(), 1);
    assert_eq!(m.server.phase(), Phase::Countdown { until: 30 });
}
