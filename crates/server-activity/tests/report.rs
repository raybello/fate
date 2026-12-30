//! FATE-61: a match report survives a meta store that is down, or that
//! takes the report and loses the reply, and is never applied twice.
//!
//! The store is the memory store. A sink in front of it fails on purpose:
//! before the store sees the call (the backend is down), or after the
//! store applied it (killed mid-report: the reply never came back).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fate_meta::conformance::{FixtureRoller, catalog, keys};
use fate_meta::*;
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};
use fate_server_activity::report::{Delivery, ReportSink, SignedReport, deliver};

const SERVER: u32 = 4;

/// How the next sends go wrong.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Fault {
    /// The store is not reached.
    Down,
    /// The store applies the report, then the reply is lost.
    LostReply,
}

struct Flaky {
    store: MemoryStore,
    faults: RefCell<Vec<Fault>>,
    sends: Cell<u32>,
}

impl ReportSink for Flaky {
    fn send(&self, s: &SignedReport) -> Result<Vec<GrantReceipt>, MetaError> {
        self.sends.set(self.sends.get() + 1);
        let fault = {
            let mut f = self.faults.borrow_mut();
            (!f.is_empty()).then(|| f.remove(0))
        };
        match fault {
            Some(Fault::Down) => Err(MetaError::Backend("connection refused".into())),
            Some(Fault::LostReply) => {
                let _ = self.store.send(s);
                Err(MetaError::Backend("connection reset".into()))
            }
            None => self.store.send(s),
        }
    }
}

struct Setup {
    sink: Flaky,
    me: Session,
    signed: SignedReport,
    spool: PathBuf,
}

fn setup(name: &str, faults: Vec<Fault>) -> Setup {
    let mut v = TestVerifier::default();
    v.register(SERVER, ServerRole::Activity, 0xa61);
    let v = Arc::new(v);
    let store = MemoryStore::new(MemoryConfig {
        rules: Arc::new(MetaRules::load(&MetaRules::repo_data_dir()).expect("rules")),
        catalog: Arc::new(catalog()),
        roller: Arc::new(FixtureRoller),
        verifier: v.clone(),
        clock: Arc::new(ManualClock::new(1_798_372_800_000)),
        seed: 61,
        allow_sandbox: false,
    });
    let me = pollster::block_on(store.sign_in(Credential::Dev {
        subject: name.into(),
        display_name: name.into(),
    }))
    .expect("sign in");
    let report = MatchResultReport {
        match_id: 6100,
        activity: ActivityId::of("activity.yard_skirmish"),
        source: LootSourceId::of(keys::SRC_COMMON_TIRES),
        origin: None,
        duration_s: 600,
        players: vec![PlayerResult::new(me.account, 100)],
    };
    store.dev_open_match(6100, report.activity, SERVER, vec![me.account]);
    let signed = SignedReport {
        auth: v.sign(SERVER, &signing::report_match_result(&report)),
        report,
    };
    let spool = std::env::temp_dir().join(format!("fate61-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&spool);
    Setup {
        sink: Flaky {
            store,
            faults: RefCell::new(faults),
            sends: Cell::new(0),
        },
        me,
        signed,
        spool,
    }
}

fn items(s: &Setup) -> usize {
    pollster::block_on(s.sink.store.inventory(&s.me))
        .expect("inventory")
        .items
        .len()
}

#[test]
fn a_store_that_comes_back_gets_the_report_once() {
    let s = setup(
        "comes-back",
        vec![Fault::Down, Fault::LostReply, Fault::Down],
    );
    let before = items(&s);
    let delivery = Delivery::load().expect("data/match_reports.ron");
    let mut waited = vec![];
    let got = deliver(&s.sink, &s.signed, Some(&s.spool), &delivery, &mut |w| {
        waited.push(w)
    })
    .expect("delivered on the fourth try");
    assert_eq!(s.sink.sends.get(), 4);
    assert_eq!(
        waited,
        [1.0, 2.0, 4.0].map(Duration::from_secs_f32),
        "doubling waits"
    );
    // The lost reply's grant is the one that counts: the retry got the same
    // receipts back, and nothing was granted twice.
    let granted = got[0].items.len();
    assert!(granted > 0);
    assert_eq!(items(&s), before + granted, "granted twice");
    assert!(
        !s.signed.path_in(&s.spool).exists(),
        "the spool still holds a delivered report"
    );
}

#[test]
fn a_store_that_stays_down_leaves_the_report_for_replay_report() {
    let s = setup("stays-down", vec![Fault::Down; 100]);
    let before = items(&s);
    let delivery = Delivery::load().expect("data/match_reports.ron");
    let mut waited = Duration::ZERO;
    let err = deliver(&s.sink, &s.signed, Some(&s.spool), &delivery, &mut |w| {
        waited += w
    })
    .expect_err("never delivered");
    assert!(matches!(err, MetaError::Backend(_)));
    assert!(
        waited <= Duration::from_secs(600) && waited > Duration::from_secs(540),
        "gave up after {waited:?}"
    );
    assert_eq!(items(&s), before);
    // What `fate-tools admin replay-report` does: read the spool and send.
    let file = s.signed.path_in(&s.spool);
    let back = SignedReport::from_bytes(&std::fs::read(&file).expect("spooled")).expect("reads");
    assert_eq!(back, s.signed);
    let got = s.sink.store.send(&back).expect("replayed");
    assert_eq!(items(&s), before + got[0].items.len());
    // And again, as an operator might: nothing more.
    assert_eq!(s.sink.store.send(&back).expect("again"), got);
    assert_eq!(items(&s), before + got[0].items.len());
    let _ = std::fs::remove_dir_all(&s.spool);
}

#[test]
fn a_refusal_is_not_retried() {
    let mut s = setup("refused", vec![]);
    s.signed.report.players[0].contribution = 99_999;
    let delivery = Delivery::load().expect("data/match_reports.ron");
    let err = deliver(&s.sink, &s.signed, None, &delivery, &mut |_| {
        panic!("waited after a refusal")
    })
    .expect_err("refused");
    // The signature no longer matches the changed report.
    assert_eq!(err, MetaError::Unauthorized);
    assert_eq!(s.sink.sends.get(), 1);
}
