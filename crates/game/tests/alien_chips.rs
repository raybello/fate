//! FATE-53 gate row 7 (spec 07a §12): the account's lineage and slotted
//! core chips reach the alien in play. A store account with a lineage of its
//! own and two chips starts a scene in store mode, and the sim's alien has
//! that lineage and the chips' summed stats, through ticks and refreshes.

use std::sync::Arc;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::ability_systems::Aliens;
use fate_game::garage::store::{MetaCall, StoreMode};
use fate_game::meta_bridge::{self, request_id};
use fate_game::{abilities, inventory_store, scenarios};
use fate_meta::chips::ChipTotals;
use fate_meta::wire::{Call, Reply};
use fate_meta::{
    ActivityId, ArchetypeId, ChipSlot, ChipStat, ItemView, LineageId, LootSourceId,
    MatchResultReport, MetaError, MetaStore, PlayerResult, RequestId, ServerRole, signing,
};
use fate_meta_memory::persist::{MemoryStorage, SoloStore};
use fate_meta_memory::{ManualClock, MemoryConfig, TestVerifier};

const SERVER: u32 = 7;
const KEY: u64 = 0x5eed;

struct Solo {
    store: SoloStore,
    seq: u32,
}

impl MetaCall for Solo {
    fn next_req(&mut self) -> RequestId {
        self.seq += 1;
        request_id(9, usize::MAX, 0, self.seq)
    }
    fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        pollster::block_on(self.store.call(call))
    }
}

/// A solo store whose catalog lets Forge be chosen (Phase 2 data allows only
/// Conduit), so the test can tell a loaded lineage from the default.
fn open() -> (Solo, TestVerifier) {
    let (rules, catalog, roller) = meta_bridge::solo_parts();
    let mut catalog = (*catalog).clone();
    catalog
        .lineages
        .insert(LineageId::of("lineage.forge"), true);
    let mut verifier = TestVerifier::default();
    verifier.register(SERVER, ServerRole::Activity, KEY);
    // The test's activity server signs with the same key.
    let mut signer = TestVerifier::default();
    signer.register(SERVER, ServerRole::Activity, KEY);
    let cfg = MemoryConfig {
        rules,
        catalog: Arc::new(catalog),
        roller,
        verifier: Arc::new(verifier),
        clock: Arc::new(ManualClock::new(1_798_416_000_000)),
        seed: 3,
        allow_sandbox: false,
    };
    let store = pollster::block_on(SoloStore::open(
        cfg,
        Box::new(MemoryStorage::default()),
        "profile-0",
        "profile-0",
    ))
    .expect("open");
    (Solo { store, seq: 0 }, signer)
}

fn slot_of(i: &ItemView) -> Option<ChipSlot> {
    [
        ("chip.cortex", ChipSlot::Cortex),
        ("chip.sensor", ChipSlot::Sensor),
        ("chip.conduit", ChipSlot::Conduit),
        ("chip.heart", ChipSlot::Heart),
    ]
    .into_iter()
    .find(|(k, _)| i.archetype == ArchetypeId::of(k))
    .map(|(_, s)| s)
}

/// Chooses Forge and slots two chips of different slots, from the generic
/// chip table. Returns the two chips' stats.
fn forge_with_two_chips(solo: &mut Solo, signer: &TestVerifier) -> Vec<Vec<(ChipStat, u8)>> {
    let Reply::Account(a) = solo.call(Call::Account).unwrap() else {
        panic!("account")
    };
    let req = solo.next_req();
    solo.call(Call::SelectLineage {
        req,
        lineage: LineageId::of("lineage.forge"),
    })
    .expect("select Forge");
    let mut chips: Vec<(ChipSlot, ItemView)> = Vec::new();
    for n in 0..40u64 {
        if chips.len() == 2 {
            break;
        }
        let report = MatchResultReport {
            match_id: 1_000 + n,
            activity: ActivityId::of("activity.test"),
            source: LootSourceId::of("generic.chips"),
            origin: None,
            duration_s: 60,
            players: vec![PlayerResult::new(a.id, 100)],
        };
        let auth = signer.sign(SERVER, &signing::report_match_result(&report));
        solo.store
            .store()
            .dev_open_match(1_000 + n, report.activity, SERVER, vec![a.id]);
        // A trusted call, as an activity server makes it: the solo store's
        // client path refuses it.
        let g = pollster::block_on(solo.store.store().report_match_result(&auth, report))
            .expect("grant");
        for i in g.into_iter().flat_map(|r| r.items) {
            if let Some(s) = slot_of(&i)
                && chips.len() < 2
                && chips.iter().all(|(t, _)| *t != s)
            {
                chips.push((s, i));
            }
        }
    }
    assert_eq!(chips.len(), 2, "two chips of different slots");
    for (slot, item) in &chips {
        let req = solo.next_req();
        solo.call(Call::EquipChip {
            req,
            slot: *slot,
            item: item.id,
        })
        .expect("equip chip");
    }
    chips.into_iter().map(|(_, i)| i.chip_stats).collect()
}

#[test]
fn the_accounts_lineage_and_chips_reach_the_alien_in_play() {
    let (mut solo, signer) = open();
    let stats = forge_with_two_chips(&mut solo, &signer);
    let want: ChipTotals = abilities::chips().sum(stats.iter().map(Vec::as_slice));
    assert!(want.0.iter().any(|&p| p > 0), "the chips have points");

    // The scene starts in store mode, as the clients attach it.
    let mut s = scenarios::make("test.abilities.dash").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    meta_bridge::install(&mut app);
    inventory_store::install(&mut app);
    app.world.insert_resource(StoreMode(true));
    inventory_store::refresh_world(&mut app.world, &mut solo).expect("refresh");

    let check = |app: &App, when: &str| {
        let a = &app.world.resource::<Aliens>().0[&0];
        assert_eq!(a.lineage, "lineage.forge", "{when}");
        assert_eq!(a.totals, want, "{when}");
    };
    check(&app, "at attach");
    // The ability systems keep it, tick after tick.
    for t in 0..30 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    check(&app, "after 30 ticks");
    // A store refresh (the garage's, say) sets it again without a reset.
    inventory_store::refresh_world(&mut app.world, &mut solo).expect("refresh");
    check(&app, "after a refresh");
}

#[test]
fn a_new_account_plays_conduit_with_no_chips() {
    let (mut solo, _) = open();
    let mut app = App::new();
    inventory_store::refresh_world(&mut app.world, &mut solo).expect("refresh");
    let a = &app.world.resource::<Aliens>().0[&0];
    assert_eq!(a.lineage, "lineage.conduit");
    assert_eq!(a.totals, ChipTotals::default());
}
