//! Scrapyard Brawl on the activity server (FATE-62): twelve players drafted
//! by rating play a match over the loopback link, and its report goes
//! through the meta store.

mod common;

use std::sync::Arc;

use fate_game::activity::{self, ActivityDef};
use fate_game::brawl::BrawlRun;
use fate_meta::content::Content;
use fate_meta::*;
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};
use fate_server_activity::lifecycle::EndReason;
use fate_server_activity::link::{ConnId, Reply};
use fate_server_activity::loopback::BotLink;
use fate_server_activity::rules::rules_for;
use fate_server_activity::session::{Pass, Token};
use fate_server_activity::{ActivityServer, Link, LinkEvent, Snapshot, report};
use pollster::block_on;

const SERVER: u32 = 4;
const PLAYERS: usize = 12;
/// This player leaves in the middle of the match, for good.
const QUITS: usize = 5;

/// The bots' link, on which one of them leaves.
struct Quitter {
    bots: BotLink,
    tick: u32,
    at: u32,
}

impl Link for Quitter {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        self.bots.receive(out);
        let gone = ConnId(QUITS as u64);
        if self.tick >= self.at {
            out.retain(|e| !matches!(e, LinkEvent::Input(c, _) if *c == gone));
        }
        if self.tick == self.at {
            out.push(LinkEvent::Lost(gone));
        }
        self.tick += 1;
    }
    fn reply(&mut self, conn: ConnId, reply: Reply) {
        self.bots.reply(conn, reply);
    }
    fn send(&mut self, snapshot: &Arc<Snapshot>) {
        self.bots.send(snapshot);
    }
}

fn brawl() -> ActivityDef {
    activity::find("activity.scrapyard_brawl").expect("the activity")
}

#[test]
fn twelve_bots_play_a_match_and_the_store_takes_the_report() {
    let mut v = TestVerifier::default();
    v.register(SERVER, ServerRole::Activity, 0xa62);
    let v = Arc::new(v);
    // The real content and loot tables, so the drops are the yard's own.
    let rules = MetaRules::load(&MetaRules::repo_data_dir()).expect("rules");
    let content = Content::load(&MetaRules::repo_data_dir(), &rules).expect("content");
    let table = content
        .loot
        .table("activity.scrapyard_brawl")
        .expect("the brawl's loot table");
    let drops = table.file.drops.clone();
    let store = MemoryStore::new(MemoryConfig {
        rules: Arc::new(rules),
        catalog: Arc::new(content.catalog),
        roller: Arc::new(content.loot),
        verifier: v.clone(),
        clock: Arc::new(ManualClock::new(1_798_372_800_000)),
        seed: 62,
        allow_sandbox: false,
    });
    let players: Vec<(Session, VehicleId)> = (0..PLAYERS)
        .map(|n| {
            let s = block_on(store.sign_in(Credential::Dev {
                subject: format!("p{n}"),
                display_name: format!("P{n}"),
            }))
            .expect("sign in");
            let car = block_on(store.garage(&s)).expect("garage").remove(0);
            assert!(!car.loaner);
            (s, car.id)
        })
        .collect();
    let ratings: Vec<i32> = (0..PLAYERS as i32).map(|n| 1000 + 10 * n).collect();
    let teams = snake_draft(&ratings, 2);
    let passes = players
        .iter()
        .zip(&teams)
        .map(|((s, car), team)| Pass {
            vehicle: Some(*car),
            // Each brings its pickup with a heavier gun than the starter's.
            brought: Some(Arc::new(common::garage_vehicle(
                *car,
                "vehicle.pickup_4x4_art",
                &[(common::HOOD, "weapon.mg_light_heavy")],
            ))),
            team: Some(*team),
            ..Pass::local(s.account)
        })
        .collect();

    // The real rules, in a match of 75 s.
    let mut def = brawl();
    def.countdown_s = 1.0;
    def.duration_s = Some(75.0);
    def.results_s = 0.5;
    def.reconnect_s = 2.0;
    let mut server = ActivityServer::with_rules(&def, rules_for(&def), 1).expect("activity");
    let bots = BotLink::new(&def.scenario, PLAYERS, 0.02, 1).expect("scene");
    let mut link = Quitter {
        bots: bots.with_passes(passes),
        tick: 0,
        at: 60 * 60,
    };
    while !server.closed() {
        assert!(server.next_tick() < 90 * 60, "the match ends");
        server.tick(&mut link);
    }

    let results = server.results().expect("the match ended");
    assert_eq!(results.reason, EndReason::Time);
    let run = server.host().app.world.resource::<BrawlRun>();
    let kills: u32 = run.metrics.values().map(|m| m.kills).sum();
    assert!(kills > 0, "somebody was wrecked: {:?}", run.metrics);
    let standings = server.standings();
    assert_eq!(standings.len(), PLAYERS, "leaving keeps nobody off it");
    for s in &standings {
        let n = players
            .iter()
            .position(|(p, _)| Token(p.account) == s.token)
            .expect("a player");
        assert_eq!(s.team, Some(teams[n]), "everyone plays in their team");
        assert_eq!(s.connected, n != QUITS);
        assert_eq!(s.wrecked, run.own_wrecked.contains(&s.slot));
    }

    // At this rate, nobody passes the store's cap on damage alone in a full
    // match.
    let brawl = def.brawl.as_ref().expect("brawl rules");
    let full = activity::find("activity.scrapyard_brawl")
        .and_then(|d| d.duration_s)
        .expect("a length");
    for m in run.metrics.values() {
        let points = m.damage / brawl.contribution.damage_per_point;
        assert!(points * full / (server.played_s() as f32) < 1000.0, "{m:?}");
    }

    let sent = report::build(62, &def, server.played_s(), &standings).expect("a report");
    let winner = run.leader();
    for (line, s) in sent.players.iter().zip(&standings) {
        let place = if winner.is_none() || s.team == winner {
            1
        } else {
            2
        };
        assert_eq!(line.placement, place, "by team points");
        let earned = run.contribution(s.slot).round() as u32;
        assert_eq!(
            line.contribution,
            earned.min(1000),
            "at most what the store takes"
        );
    }
    store.dev_open_match(
        62,
        sent.activity,
        SERVER,
        players.iter().map(|(s, _)| s.account).collect(),
    );
    let auth = v.sign(SERVER, &signing::report_match_result(&sent));
    let receipts = block_on(store.report_match_result(&auth, sent.clone())).expect("taken");
    assert_eq!(receipts.len(), PLAYERS);

    // Everybody gets the yard's drops: one, and one more for each per_drop
    // of contribution, at most max. The parts are Scrap-Born; a material
    // drawn twice comes as one line.
    let scrap_born = Some(OriginId::of("origin.scrap_born"));
    for r in &receipts {
        let line = sent
            .players
            .iter()
            .find(|p| p.account == r.account)
            .expect("a line");
        let n = drops.count(line.contribution) as usize;
        let got = r.items.len() + r.materials.len();
        assert!((1..=n).contains(&got), "{n} drops: {r:?}");
        if r.materials.is_empty() {
            assert_eq!(r.items.len(), n, "{r:?}");
        }
        for item in &r.items {
            assert_eq!(item.origin, scrap_born, "{item:?}");
        }
    }

    // Whoever's own vehicle was wrecked finds it wrecked in their garage.
    let mut lost = 0;
    for (s, car) in &players {
        let line = sent
            .players
            .iter()
            .find(|p| p.account == s.account)
            .expect("a line");
        let garage = block_on(store.garage(s)).expect("garage");
        let state = garage.iter().find(|c| c.id == *car).expect("theirs").state;
        assert_eq!(state == VehicleState::Wrecked, line.wrecked);
        lost += usize::from(line.wrecked);
    }
    assert!(lost > 0);
}

/// The activity's flag and the store's list say the same.
#[test]
fn the_store_persists_the_wrecks_of_the_activities_that_say_so() {
    let rules = MetaRules::load(&MetaRules::repo_data_dir()).expect("rules");
    let mut says: Vec<&str> = activity::library()
        .iter()
        .filter(|d| d.brawl.as_ref().is_some_and(|b| b.persist_wrecks))
        .map(|d| d.id.as_str())
        .collect();
    says.sort_unstable();
    let mut listed = rules.economy.matches.persist_wrecks.clone();
    listed.sort_unstable();
    assert_eq!(listed, says);
}
