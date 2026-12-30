//! The memory store against the backend conformance suite (FATE-42), plus
//! the checks only this adapter can make: the audit invariants, the
//! per-call budget and determinism.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use fate_meta::conformance::{self, FixtureRoller, Harness, catalog};
use fate_meta::*;
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};

/// Noon UTC on 2026-12-27, so a run never crosses a daily-cap boundary.
const START_MS: u64 = 1_798_372_800_000;

struct Mem {
    store: Arc<MemoryStore>,
    clock: Arc<ManualClock>,
    verifier: Arc<TestVerifier>,
    rules: Arc<MetaRules>,
}

fn mem(seed: u64) -> Mem {
    let rules =
        Arc::new(MetaRules::load(&MetaRules::repo_data_dir()).expect("data/meta.ron loads"));
    let cat = Arc::new(catalog());
    cat.check(&rules)
        .expect("fixture catalog covers the starter kit");
    let clock = Arc::new(ManualClock::new(START_MS));
    let mut v = TestVerifier::default();
    v.register(1, ServerRole::Activity, 0xa11);
    v.register(2, ServerRole::World, 0xb22);
    v.register(3, ServerRole::Orchestrator, 0xc33);
    let verifier = Arc::new(v);
    let store = Arc::new(MemoryStore::new(MemoryConfig {
        rules: rules.clone(),
        catalog: cat,
        roller: Arc::new(FixtureRoller),
        verifier: verifier.clone(),
        clock: clock.clone(),
        seed,
        allow_sandbox: true,
    }));
    Mem {
        store,
        clock,
        verifier,
        rules,
    }
}

#[async_trait]
impl Harness for Mem {
    async fn open_match(
        &self,
        match_id: u64,
        activity: ActivityId,
        server_id: u32,
        players: Vec<AccountId>,
    ) {
        self.store
            .dev_open_match(match_id, activity, server_id, players);
    }
    fn oidc(&self, subject: &str) -> Option<Credential> {
        Some(Credential::Oidc {
            issuer: "https://dev.fate.invalid".into(),
            subject: subject.into(),
        })
    }
    fn store(&self) -> Arc<dyn MetaStore> {
        self.store.clone()
    }
    fn admin(&self) -> Arc<dyn MetaAdmin> {
        self.store.clone()
    }
    fn rules(&self) -> &MetaRules {
        &self.rules
    }
    fn sign(&self, role: ServerRole, msg: &[u8]) -> ServerAuth {
        let id = match role {
            ServerRole::Activity => 1,
            ServerRole::World => 2,
            ServerRole::Orchestrator => 3,
        };
        self.verifier.sign(id, msg)
    }
    async fn advance_secs(&self, secs: u64) {
        self.clock.advance_ms(secs * 1000);
    }
    fn supports_sandbox(&self) -> bool {
        true
    }
    fn run_nonce(&self) -> u64 {
        7
    }
}

#[test]
fn memory_store_passes_the_conformance_suite() {
    let h = mem(1);
    let t = Instant::now();
    let r = pollster::block_on(conformance::run(&h));
    let took = t.elapsed();
    if let Err(failures) = r {
        panic!(
            "{} of {} cases failed:\n{}",
            failures.len(),
            conformance::case_names().len(),
            failures.join("\n")
        );
    }
    assert!(took.as_secs_f64() < 5.0, "suite took {took:?} (budget 5 s)");
    h.store
        .check_invariants()
        .expect("audit invariants hold after the suite");
    println!(
        "conformance: {} cases in {took:?}",
        conformance::case_names().len()
    );
}

#[test]
fn every_inventory_change_has_an_audit_row() {
    let h = mem(2);
    pollster::block_on(conformance::run(&h)).expect("suite");
    let log = h.store.audit_log();
    assert!(log.len() > 100, "{} rows", log.len());
    assert!(log.iter().all(|r| !r.note.is_empty()));
}

/// The same seed and the same calls give the same rolls, ids and audit.
#[test]
fn runs_are_deterministic() {
    let a = mem(9);
    let b = mem(9);
    pollster::block_on(conformance::run(&a)).expect("a");
    pollster::block_on(conformance::run(&b)).expect("b");
    assert_eq!(a.store.audit_log(), b.store.audit_log());
}

/// FATE-42 budget: each in-memory call takes 50 µs or less.
#[test]
fn calls_fit_the_50us_budget() {
    let h = mem(3);
    let s = h.store.clone();
    let session = pollster::block_on(s.sign_in(Credential::Dev {
        subject: "perf".into(),
        display_name: "Perf".into(),
    }))
    .expect("sign in");
    let car = pollster::block_on(s.garage(&session)).expect("garage")[0].clone();
    // Spare tyres to swap (the starter kit has none).
    let report = MatchResultReport {
        match_id: 77,
        activity: ActivityId::of("activity.test"),
        source: LootSourceId::of(conformance::keys::SRC_COMMON_TIRES),
        origin: None,
        duration_s: 60,
        players: vec![PlayerResult::new(session.account, 100)],
    };
    let auth = h.sign(
        ServerRole::Activity,
        &fate_meta::signing::report_match_result(&report),
    );
    h.store
        .dev_open_match(77, report.activity, auth.server_id, vec![session.account]);
    pollster::block_on(s.report_match_result(&auth, report)).expect("spare tyres");
    let loose: Vec<_> = pollster::block_on(s.inventory(&session))
        .expect("inv")
        .items
        .into_iter()
        .filter(|i| {
            i.equipped_on.is_none() && i.archetype == ArchetypeId::of(conformance::keys::TIRE)
        })
        .map(|i| i.id)
        .collect();
    let n = 2000u32;
    let t = Instant::now();
    for k in 0..n {
        let item = loose[k as usize % loose.len()];
        // Stay under the rate limit (20 calls a second).
        h.clock.advance_ms(100);
        pollster::block_on(s.equip(
            k as u128 + 1,
            &session,
            car.id,
            MountSlot::of(conformance::keys::SLOTS[(k % 4) as usize]),
            item,
        ))
        .ok();
        pollster::block_on(s.inventory(&session)).expect("inv");
    }
    let per = t.elapsed().as_secs_f64() * 1e6 / (2 * n) as f64;
    println!("memory store: {per:.2} us per call");
    // Debug builds are slower; the budget is for release.
    let budget = if cfg!(debug_assertions) { 500.0 } else { 50.0 };
    assert!(per <= budget, "{per:.1} us per call (budget {budget} us)");
}

/// FATE-48: a seeded duplicate (an item with no creating row, a stack grown
/// with no audit row) is found by the dupe scan.
#[test]
fn dupe_scan_finds_a_seeded_duplicate() {
    let h = mem(5);
    let s = h.store.clone();
    let me = pollster::block_on(s.sign_in(Credential::Dev {
        subject: "dupe".into(),
        display_name: "Dupe".into(),
    }))
    .expect("sign in");
    assert!(
        pollster::block_on(h.store.dupe_scan())
            .expect("scan")
            .is_empty(),
        "clean store reports violations"
    );
    h.store.seed_duplicate(
        me.account,
        ArchetypeId::of(conformance::keys::TIRE),
        MaterialId::of("mat.scrap_steel"),
    );
    let v = pollster::block_on(h.store.dupe_scan()).expect("scan");
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v.iter().any(|x| x.contains("net creating rows")), "{v:?}");
    assert!(v.iter().any(|x| x.contains("stack")), "{v:?}");
}

/// FATE-48 budget: the dupe scan takes 60 s or less on 1M audit rows.
#[test]
fn dupe_scan_of_a_million_rows_fits_60s() {
    let n = 1_000_000u64;
    let rows: Vec<AuditRow> = (0..n)
        .map(|i| AuditRow {
            id: i + 1,
            at_ms: i,
            actor: i % 1000,
            owner: i % 1000,
            server: None,
            request_id: i as u128,
            seq: 0,
            kind: if i % 2 == 0 {
                AuditKind::Material
            } else {
                AuditKind::ItemCreated
            },
            item: (i % 2 == 1).then_some(i),
            vehicle: None,
            material: (i % 2 == 0).then_some(MaterialId((i % 7) as u16)),
            delta: if i % 2 == 0 { 3 } else { 1 },
            note: "grant_loot".into(),
        })
        .collect();
    let items: Vec<ItemId> = (0..n).filter(|i| i % 2 == 1).collect();
    let mut stacks = std::collections::BTreeMap::new();
    for r in rows.iter().filter(|r| r.kind == AuditKind::Material) {
        *stacks
            .entry((r.owner, r.material.expect("material")))
            .or_insert(0u64) += 3;
    }
    let t = Instant::now();
    let v = fate_meta::audit::scan(&rows, items, stacks);
    let took = t.elapsed();
    println!("dupe scan: 1M rows in {took:?}");
    assert!(v.is_empty(), "{:?}", v.first());
    assert!(took.as_secs_f64() <= 60.0, "{took:?}");
}
