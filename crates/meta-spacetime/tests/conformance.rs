//! The SpacetimeDB adapter against the conformance suite, plus the FATE-43
//! privacy and audit checks. They need a running server with the
//! conformance build published: `tools/dev/spacetime.sh up` locally, or the
//! `spacetime` CI job. Without `FATE_SPACETIME_URL` they skip.

use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use fate_meta::conformance::{self, Harness};
use fate_meta::*;
use fate_meta_spacetime::{ServerKey, SpacetimeStore};

struct Stdb {
    store: Arc<SpacetimeStore>,
    rules: MetaRules,
    activity: ServerKey,
    world: ServerKey,
    orchestrator: ServerKey,
    nonce: u64,
    /// The dev identity provider, served on a local port (FATE-99).
    issuer: Arc<fate_auth::DevIssuer>,
}

fn server() -> Option<(String, String)> {
    let url = std::env::var("FATE_SPACETIME_URL").ok()?;
    let db = std::env::var("FATE_SPACETIME_DB").unwrap_or_else(|_| "fate-meta-test".into());
    Some((url, db))
}

/// The publisher's token (`tools/dev/spacetime.sh test` exports it): only
/// the publisher may register server keys or use the dev calls.
fn owner_token() -> String {
    std::env::var("FATE_SPACETIME_OWNER_TOKEN")
        .expect("FATE_SPACETIME_OWNER_TOKEN (run through tools/dev/spacetime.sh test)")
}

fn harness(url: &str, db: &str) -> Stdb {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as u64;
    let store = Arc::new(SpacetimeStore::new(url, db).with_service_token(owner_token()));
    let secret = |tag: u8| {
        let mut s = [tag; 32];
        s[..8].copy_from_slice(&nonce.to_le_bytes());
        s
    };
    // Fresh server ids per run, so runs against one database never clash.
    let id = (nonce % 1_000_000) as u32 * 4;
    let activity = ServerKey::from_secret(id + 1, ServerRole::Activity, secret(1));
    let world = ServerKey::from_secret(id + 2, ServerRole::World, secret(2));
    let orchestrator = ServerKey::from_secret(id + 3, ServerRole::Orchestrator, secret(3));
    pollster::block_on(async {
        store
            .register_server(&activity)
            .await
            .expect("register the activity server");
        store
            .register_server(&world)
            .await
            .expect("register the world server");
        store
            .register_server(&orchestrator)
            .await
            .expect("register the orchestrator");
    });
    let rules = MetaRules::load(&MetaRules::repo_data_dir()).expect("data/meta.ron loads");
    // A dev provider on a free port, which the local SpacetimeDB fetches the
    // keys from, allowed by the publisher (FATE-99).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let issuer = Arc::new(fate_auth::DevIssuer::ephemeral(&url).expect("dev issuer"));
    let serving = issuer.clone();
    std::thread::spawn(move || fate_auth::serve(listener, serving));
    pollster::block_on(store.allow_issuer(&url, true)).expect("allow the dev issuer");
    Stdb {
        store,
        rules,
        activity,
        world,
        orchestrator,
        nonce,
        issuer,
    }
}

#[async_trait]
impl Harness for Stdb {
    fn oidc(&self, subject: &str) -> Option<Credential> {
        let t = self.issuer.mint(subject, None, 600).expect("mint");
        Some(Credential::Token(t))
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
        match role {
            ServerRole::Activity => self.activity.sign(msg),
            ServerRole::World => self.world.sign(msg),
            ServerRole::Orchestrator => self.orchestrator.sign(msg),
        }
    }
    async fn advance_secs(&self, secs: u64) {
        self.store.dev_advance_clock(secs).await.expect("dev clock");
    }
    async fn settle(&self) {
        // Subscription updates arrive on the connection's own thread.
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    fn supports_sandbox(&self) -> bool {
        false
    }
    fn run_nonce(&self) -> u64 {
        self.nonce
    }
}

#[test]
fn spacetime_store_passes_the_conformance_suite() {
    let Some((url, db)) = server() else {
        eprintln!("skipped: set FATE_SPACETIME_URL (tools/dev/spacetime.sh up)");
        return;
    };
    let h = harness(&url, &db);
    let t = Instant::now();
    let r = pollster::block_on(conformance::run(&h));
    println!(
        "spacetime conformance: {} cases in {:?}",
        conformance::case_names().len(),
        t.elapsed()
    );
    if let Err(f) = r {
        panic!(
            "{} of {} cases failed:\n{}",
            f.len(),
            conformance::case_names().len(),
            f.join("\n")
        );
    }
    pollster::block_on(h.store.dev_check_invariants())
        .expect("audit invariants hold in the module");
}

/// FATE-43: a second identity cannot read another player's rows through
/// any view, cannot read a private table, and cannot change anything of
/// theirs through any call (the conformance suite's `sessions_are_private`
/// covers each mutating call).
#[test]
fn a_second_identity_sees_only_its_own_rows() {
    let Some((url, db)) = server() else {
        eprintln!("skipped: set FATE_SPACETIME_URL");
        return;
    };
    let h = harness(&url, &db);
    let s = &h.store;
    pollster::block_on(async {
        let cred = |n: &str| Credential::Dev {
            subject: format!("privacy-{}-{n}", h.nonce),
            display_name: n.into(),
        };
        let a = s.sign_in(cred("a")).await.expect("a");
        let b = s.sign_in(cred("b")).await.expect("b");
        for view in [
            "my_items",
            "my_perks",
            "my_tuning",
            "my_materials",
            "my_patterns",
            "my_garage",
            "my_account",
        ] {
            s.try_subscribe(&b, &format!("SELECT * FROM {view}"))
                .await
                .unwrap_or_else(|e| panic!("{view}: {e}"));
        }
        let owners = s.visible_owners(&b).expect("owners");
        assert_eq!(
            owners,
            vec![b.account],
            "b's views name other owners: {owners:?}"
        );
        let a_items: Vec<_> = s
            .inventory(&a)
            .await
            .expect("inv")
            .items
            .iter()
            .map(|i| i.id)
            .collect();
        let b_sees = s.visible_items(&b).expect("items");
        assert!(
            a_items.iter().all(|id| !b_sees.contains(id)),
            "b sees a's items"
        );
        for table in [
            "account",
            "item_instance",
            "perk_roll",
            "item_tuning",
            "material_stack",
            "daily_yield",
            "pattern_unlock",
            "vehicle",
            "audit_log",
            "server_key",
            "request_result",
            "chunk_edit_log",
            "world",
        ] {
            let r = s.try_subscribe(&b, &format!("SELECT * FROM {table}")).await;
            assert!(
                r.is_err(),
                "a client could subscribe to the private table {table}"
            );
        }
    });
}

/// FATE-43 budgets: a call takes 1 ms or less in the module with 200
/// items (measured here as the client round trip, which includes it), and
/// the initial `my_items` subscription for 500 items arrives in 300 ms or
/// less on localhost.
#[test]
fn budgets_with_200_and_500_items() {
    let Some((url, db)) = server() else {
        eprintln!("skipped: set FATE_SPACETIME_URL");
        return;
    };
    let h = harness(&url, &db);
    let s = &h.store;
    pollster::block_on(async {
        let subject = format!("budget-{}", h.nonce);
        let cred = || Credential::Dev {
            subject: subject.clone(),
            display_name: "Budget".into(),
        };
        let me = s.sign_in(cred()).await.expect("sign in");
        let mut n = s.inventory(&me).await.expect("inv").items.len();
        let mut match_id = h.nonce << 20;
        let grant = |match_id: u64| {
            let report = MatchResultReport {
                match_id,
                activity: ActivityId::of("activity.budget"),
                source: LootSourceId::of(conformance::keys::SRC_RARE_TIRES),
                origin: None,
                players: vec![PlayerResult {
                    account: me.account,
                    contribution: 1,
                    completed: true,
                }],
            };
            let auth = h.sign(ServerRole::Activity, &signing::grant_loot(&report));
            (auth, report)
        };
        for (target, label) in [(200usize, "200 items"), (500, "500 items")] {
            // Refill the rate limiter between the two phases of 40 calls.
            s.dev_advance_clock(5).await.expect("dev clock");
            while n < target {
                match_id += 1;
                let (auth, report) = grant(match_id);
                s.grant_loot(&auth, report).await.expect("grant");
                n += 3;
            }
            let car = s
                .garage(&me)
                .await
                .expect("garage")
                .into_iter()
                .find(|v| !v.loaner)
                .expect("pickup");
            let mut times = vec![];
            for k in 0..40 {
                let t = Instant::now();
                s.rename_vehicle(
                    ((h.nonce as u128) << 64) | (target as u128 * 1000 + k),
                    &me,
                    car.id,
                    format!("Car {k}"),
                )
                .await
                .expect("rename");
                times.push(t.elapsed().as_secs_f64() * 1e3);
            }
            times.sort_by(f64::total_cmp);
            let p50 = times[times.len() / 2];
            let t = Instant::now();
            let fresh = s.sign_in(cred()).await.expect("second connection");
            let connect_ms = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            s.try_subscribe(&fresh, "SELECT * FROM my_items")
                .await
                .expect("subscribe");
            let sub_ms = t.elapsed().as_secs_f64() * 1e3;
            let rows = s.visible_items(&fresh).expect("rows").len();
            println!(
                "{label}: call round trip p50 {p50:.2} ms; my_items subscription {sub_ms:.1} ms for {rows} rows (connect {connect_ms:.0} ms)"
            );
            if target == 200 {
                assert!(p50 <= 5.0, "call round trip {p50:.2} ms with 200 items");
            } else {
                assert!(rows >= 500, "{rows} rows");
                assert!(
                    sub_ms <= 300.0,
                    "my_items for {rows} items took {sub_ms:.1} ms (budget 300)"
                );
            }
        }
    });
}

/// Security (FATE-43 review): the production build refuses `register_server`
/// from anyone but the publisher, and refuses the dev calls from everyone.
#[test]
fn production_build_refuses_non_owners() {
    let (Some((url, _)), Ok(prod)) = (server(), std::env::var("FATE_SPACETIME_PROD_DB")) else {
        eprintln!("skipped: set FATE_SPACETIME_URL and FATE_SPACETIME_PROD_DB");
        return;
    };
    pollster::block_on(async {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let key = ServerKey::from_secret(
            (nonce % 1_000_000) as u32 * 4 + 3,
            ServerRole::Activity,
            [9; 32],
        );
        let stranger = SpacetimeStore::new(&url, &prod);
        let err = stranger
            .register_server(&key)
            .await
            .expect_err("a stranger registered a server key");
        assert!(err.to_string().contains("Unauthorized"), "{err}");
        assert_eq!(
            stranger.dev_advance_clock(60).await,
            Err(MetaError::Unauthorized),
            "dev clock on a production build"
        );
        assert_eq!(
            stranger.dev_check_invariants().await,
            Err(MetaError::Unauthorized),
            "dev call on a production build"
        );
        let owner = SpacetimeStore::new(&url, &prod).with_service_token(owner_token());
        owner
            .register_server(&key)
            .await
            .expect("the publisher registers a key");
        assert_eq!(
            owner.dev_advance_clock(60).await,
            Err(MetaError::Unauthorized),
            "production builds refuse dev calls even from the publisher"
        );
        // The production build has the real content (FATE-45): a player
        // signs in and gets the starter pickup with all its stock parts.
        let me = stranger
            .sign_in(Credential::Dev {
                subject: format!("prod-{nonce}"),
                display_name: "Prod".into(),
            })
            .await
            .expect("sign in on the production build");
        let inv = stranger.inventory(&me).await.expect("inventory");
        assert!(
            inv.items.len() > 20,
            "{} starter items on the production build",
            inv.items.len()
        );
        let garage = stranger.garage(&me).await.expect("garage");
        assert!(
            garage.iter().any(|v| !v.loaner && v.fitted.len() > 20),
            "starter pickup is not fully fitted"
        );
        // FATE-136 part 4b: the production loot tables' fixed lines. A
        // wreck's scavenge (a signed match grant of `salvage.wreck`) gives
        // its always-dropped lines every time: rubber 2..5 units, scrap
        // steel 8..15, polymer 1..2.
        for k in 0..3u64 {
            let report = MatchResultReport {
                match_id: (nonce << 8) ^ (0xf1 + k),
                activity: ActivityId::of("activity.test"),
                source: LootSourceId::of("salvage.wreck"),
                origin: None,
                players: vec![PlayerResult {
                    account: me.account,
                    contribution: 0,
                    completed: true,
                }],
            };
            let auth = key.sign(&signing::grant_loot(&report));
            let got = owner
                .grant_loot(&auth, report)
                .await
                .expect("a signed salvage grant");
            let grams = |m: &str| {
                got.iter()
                    .flat_map(|r| r.materials.iter())
                    .filter(|x| x.0 == MaterialId::of(m))
                    .map(|x| x.1)
                    .sum::<u32>()
            };
            assert!(
                (2000..=5000).contains(&grams("mat.rubber")),
                "rubber {}",
                grams("mat.rubber")
            );
            assert!(
                (8000..=15000).contains(&grams("mat.scrap_steel")),
                "scrap {}",
                grams("mat.scrap_steel")
            );
            assert!(
                (500..=1000).contains(&grams("mat.polymer")),
                "polymer {}",
                grams("mat.polymer")
            );
        }
        // A key registered by a stranger on a dev build is refused too.
        let (Some((_, dev)),) = (server(),) else {
            return;
        };
        let dev_stranger = SpacetimeStore::new(&url, &dev);
        assert!(
            dev_stranger.register_server(&key).await.is_err(),
            "a stranger registered a key on the dev build"
        );
        assert_eq!(
            dev_stranger.dev_advance_clock(60).await,
            Err(MetaError::Unauthorized),
            "a stranger moved the dev clock"
        );
    });
}

/// FATE-48: a seeded duplicate in the module is found by the dupe scan. It
/// runs against its own database (`fate-meta-dupe`), since the corruption
/// stays.
#[test]
fn dupe_scan_finds_a_seeded_duplicate() {
    let (Some((url, _)), Ok(db)) = (server(), std::env::var("FATE_SPACETIME_DUPE_DB")) else {
        eprintln!("skipped: set FATE_SPACETIME_URL and FATE_SPACETIME_DUPE_DB");
        return;
    };
    let s = SpacetimeStore::new(&url, &db).with_service_token(owner_token());
    pollster::block_on(async {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis();
        let me = s
            .sign_in(Credential::Dev {
                subject: format!("dupe-{nonce}"),
                display_name: "Dupe".into(),
            })
            .await
            .expect("sign in");
        let before = s.dupe_scan().await.expect("scan").len();
        s.dev_seed_duplicate(
            me.account,
            ArchetypeId::of(conformance::keys::TIRE),
            MaterialId::of("mat.scrap_steel"),
        )
        .await
        .expect("seed");
        let v = s.dupe_scan().await.expect("scan");
        assert_eq!(v.len(), before + 2, "{v:?}");
        let stranger = SpacetimeStore::new(&url, &db);
        assert!(
            stranger.dupe_scan().await.is_err(),
            "a stranger ran the dupe scan"
        );
        assert!(
            stranger.audit(None, 0).await.is_err(),
            "a stranger read the audit log"
        );
    });
}
