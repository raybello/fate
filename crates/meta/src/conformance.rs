//! The conformance suite every `MetaStore` adapter must pass (FATE-42).
//!
//! An adapter's test builds its store with [`catalog`] and [`FixtureRoller`]
//! and the repository's `data/` rules, wraps it in a [`Harness`], and calls
//! [`run`]. The suite signs in fresh accounts for every case, so it also
//! runs against a persistent backend that is not wiped between runs.
//!
//! The fixture catalog and loot sources are test content, not balance: the
//! suite derives every expected number from the [`MetaRules`] it is given.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, Waker};

use async_trait::async_trait;
use smallvec::smallvec;

use crate::rules::*;
use crate::*;

/// What the suite needs from an adapter's test.
#[async_trait]
pub trait Harness: Send + Sync {
    /// The store, built with [`catalog`], [`FixtureRoller`] and `rules()`.
    fn store(&self) -> Arc<dyn MetaStore>;
    /// The same store's admin tools (as the publisher on SpacetimeDB).
    fn admin(&self) -> Arc<dyn MetaAdmin>;
    /// The rules the store runs.
    fn rules(&self) -> &MetaRules;
    /// A registered server's signature over `msg`.
    fn sign(&self, role: ServerRole, msg: &[u8]) -> ServerAuth;
    /// Moves the store's clock forward (a test clock, or a dev-only offset).
    async fn advance_secs(&self, secs: u64);
    /// Waits until subscription deltas from calls already made have
    /// arrived (a no-op for a store that pushes them during the call).
    async fn settle(&self) {}
    /// Whether the backend accepts [`Credential::Sandbox`] (only the memory
    /// store does).
    fn supports_sandbox(&self) -> bool;
    /// A value unique to this run, so request ids and subjects never repeat
    /// across runs against a persistent backend.
    fn run_nonce(&self) -> u64;
    /// A running match of `players` on `server_id`, as FATE-60's claim and
    /// register leave it, without the queue (a dev-only fixture).
    async fn open_match(
        &self,
        match_id: u64,
        activity: ActivityId,
        server_id: u32,
        players: Vec<AccountId>,
    );
    /// An identity provider's credential for `subject` (FATE-99), or `None`
    /// if this harness has no provider to sign one.
    fn oidc(&self, _subject: &str) -> Option<Credential> {
        None
    }
}

/// Fixture content keys.
pub mod keys {
    /// The starter vehicle class (matches `data/meta.ron`).
    pub const PICKUP: &str = "vehicle.pickup_4x4_art";
    /// The excavator, for mining claims.
    pub const EXCAVATOR: &str = "vehicle.excavator";
    /// The pickup's frame.
    pub const PICKUP_FRAME: &str = "frame.pickup_art";
    /// The tyre the tests craft and fit (`data/meta.ron`'s starter
    /// pattern).
    pub const TIRE: &str = "tire.all_terrain";
    /// The starter kit's fitted tyre (`data/meta.ron`).
    pub const STREET_TIRE: &str = "tire.street";
    /// Four Common all-terrain tyres (the starter kit has no spares).
    pub const SRC_COMMON_TIRES: &str = "test.source.common_tires";
    /// A panel with no recipe but a material bill (FATE-136).
    pub const BILLED_PANEL: &str = "test.billed_panel";
    /// A panel with neither a recipe nor a bill.
    pub const UNBILLED_PANEL: &str = "test.unbilled_panel";
    /// One of each.
    pub const SRC_PANELS: &str = "test.source.panels";
    /// A prop chunk's debris (FATE-136).
    pub const DEBRIS_CHUNK: &str = "test.prop/chunk_0";
    /// A set piece: a vehicle part claimable once per world.
    pub const DEBRIS_SET_PIECE: &str = "test.locomotive.bogie";
    /// An armour panel with no starter pattern.
    pub const ARMOUR: &str = "test.armour";
    /// An Exotic armour panel.
    pub const EXOTIC_ARMOUR: &str = "test.exotic_armour";
    /// An Exotic machine gun.
    pub const EXOTIC_MG: &str = "test.exotic_mg";
    /// Uncommon-tier material.
    pub const MAT_UNCOMMON: &str = "mat.test_uncommon";
    /// Rare-tier material.
    pub const MAT_RARE: &str = "mat.test_rare";
    /// Legendary-tier material.
    pub const MAT_LEGENDARY: &str = "mat.test_legendary";
    /// The project that builds the smelter.
    pub const SMELTER_PROJECT: &str = "project.test_smelter";
    /// Source: materials for crafting.
    pub const SRC_MATERIALS: &str = "test.source.materials";
    /// Source: three Rare tyres with perks.
    pub const SRC_RARE_TIRES: &str = "test.source.rare_tires";
    /// Source: three Rare armour panels with perks.
    pub const SRC_RARE_ARMOUR: &str = "test.source.rare_armour";
    /// Source: two Exotic armour panels and an Exotic machine gun.
    pub const SRC_EXOTICS: &str = "test.source.exotics";
    /// Source: a Legendary with two options in column 0.
    pub const SRC_DOUBLE: &str = "test.source.double";
    /// Source: Legendary once the pity counter reaches 3, else Common.
    pub const SRC_PITY: &str = "test.source.pity";
    /// A refining recipe: 10 scrap steel to 3 uncommon-tier units, at the
    /// smelter.
    pub const REFINE: &str = "refine.test_ingot";
    /// Source: two Cortex chips and a Heart chip with fixed points.
    pub const SRC_CHIPS: &str = "test.source.chips";
    /// The Cortex chip archetype.
    pub const CHIP_CORTEX: &str = "chip.cortex";
    /// The Heart chip archetype.
    pub const CHIP_HEART: &str = "chip.heart";
    /// The selectable lineage.
    pub const CONDUIT: &str = "lineage.conduit";
    /// A lineage that cannot be chosen yet.
    pub const FORGE: &str = "lineage.forge";
    /// Source: a loose pickup frame.
    pub const SRC_FRAME: &str = "test.source.frame";
    /// Source: a solo enemy that (wrongly) rolls Rare; the store caps it.
    pub const SRC_SOLO_DRONE: &str = "test.source.solo_drone";
    /// The starter kit's gun (`data/meta.ron`).
    pub const STARTER_MG: &str = "weapon.mg_light_rapid";
    /// The fixture pickup's mounts: four wheels (the starter tyres from
    /// `data/meta.ron`), two armour mounts and three light weapon mounts,
    /// the last the starter gun's.
    pub const SLOTS: [&str; 9] = [
        "ANCHOR_wheel_fl",
        "ANCHOR_wheel_fr",
        "ANCHOR_wheel_rl",
        "ANCHOR_wheel_rr",
        "ANCHOR_armour_l",
        "ANCHOR_armour_r",
        "ANCHOR_mount_bed",
        "ANCHOR_mount_roof",
        "ANCHOR_mount_hood",
    ];
    /// Perks.
    pub const PERKS: [&str; 4] = ["perk.test.a", "perk.test.b", "perk.test.c", "perk.test.d"];
}

fn slot(i: usize) -> MountSlot {
    MountSlot::of(keys::SLOTS[i])
}

fn perk(i: usize) -> PerkId {
    PerkId::of(keys::PERKS[i])
}

fn mat(k: &str) -> MaterialId {
    MaterialId::of(k)
}

/// The fixture catalog the suite's stores are built with.
pub fn catalog() -> Catalog {
    let mut c = Catalog::default();
    for k in [
        "mat.scrap_steel",
        "mat.rubber",
        "mat.polymer",
        "mat.dirt",
        "mat.iron_ore",
        "mat.copper_ore",
    ] {
        c.add_material(k, Rarity::Common);
    }
    c.add_material(keys::MAT_UNCOMMON, Rarity::Uncommon);
    c.add_material(keys::MAT_RARE, Rarity::Rare);
    c.add_material(keys::MAT_LEGENDARY, Rarity::Legendary);
    let tiers: BTreeMap<Rarity, MaterialId> = [
        (Rarity::Uncommon, mat(keys::MAT_UNCOMMON)),
        (Rarity::Rare, mat(keys::MAT_RARE)),
        (Rarity::Legendary, mat(keys::MAT_LEGENDARY)),
        (Rarity::Exotic, mat(keys::MAT_LEGENDARY)),
    ]
    .into();
    // Mount kinds are part kinds, as data/garage.ron's `needs` names them.
    let tire = PartKindName::Tire.slot();
    let armour = PartKindName::Panel.slot();
    let weapon = PartKindName::WeaponMount.slot();
    let part = |key: &str, kind, slot: Option<SlotKind>| ArchetypeDef {
        key: key.into(),
        kind,
        slot,
        // 07a §4's example: Common all-terrain tyres cost 12 rubber, 4
        // scrap steel and 2 polymer.
        base_cost: vec![
            (mat("mat.rubber"), 12),
            (mat("mat.scrap_steel"), 4),
            (mat("mat.polymer"), 2),
        ],
        tier_material: tiers.clone(),
        tunable: vec![StatId(0), StatId(1)],
        craft_count: 1,
        common_needs_pattern: true,
        chip_slot: None,
        repair_bill: vec![],
    };
    for a in [
        part(keys::PICKUP_FRAME, ItemKind::Frame, None),
        part("frame.excavator", ItemKind::Frame, None),
        part(keys::TIRE, ItemKind::Part, Some(tire)),
        part(keys::STREET_TIRE, ItemKind::Part, Some(tire)),
        part(keys::ARMOUR, ItemKind::Part, Some(armour)),
        part(keys::EXOTIC_ARMOUR, ItemKind::Part, Some(armour)),
        part(keys::EXOTIC_MG, ItemKind::Weapon, Some(weapon)),
        part(keys::STARTER_MG, ItemKind::Weapon, Some(weapon)),
        // FATE-136: a part with no recipe but a material bill (an engine or a
        // body panel in the real data), and one with neither.
        ArchetypeDef {
            base_cost: vec![],
            repair_bill: vec![(mat("mat.scrap_steel"), 2_000), (mat("mat.rubber"), 200)],
            ..part(keys::BILLED_PANEL, ItemKind::Part, Some(armour))
        },
        ArchetypeDef {
            base_cost: vec![],
            ..part(keys::UNBILLED_PANEL, ItemKind::Part, Some(armour))
        },
    ] {
        c.add_archetype(a).expect("fixture ids are distinct");
    }
    c.add_vehicle(VehicleClassDef {
        key: keys::PICKUP.into(),
        frame: ArchetypeId::of(keys::PICKUP_FRAME),
        slots: keys::SLOTS
            .iter()
            .zip([
                tire, tire, tire, tire, armour, armour, weapon, weapon, weapon,
            ])
            .map(|(a, k)| (MountSlot::of(a), k))
            .collect(),
        stock: vec![],
    })
    .expect("distinct");
    c.add_vehicle(VehicleClassDef {
        key: keys::EXCAVATOR.into(),
        frame: ArchetypeId::of("frame.excavator"),
        slots: vec![],
        stock: vec![],
    })
    .expect("distinct");
    c.refining.insert(
        keys::REFINE.into(),
        crate::rules::RefineDef {
            station: Utility::Smelter,
            inputs: vec![(mat("mat.scrap_steel"), 10)],
            output: mat(keys::MAT_UNCOMMON),
            count: 3,
        },
    );
    for (k, s) in [
        (keys::CHIP_CORTEX, ChipSlot::Cortex),
        ("chip.sensor", ChipSlot::Sensor),
        ("chip.conduit", ChipSlot::Conduit),
        (keys::CHIP_HEART, ChipSlot::Heart),
    ] {
        c.add_archetype(ArchetypeDef {
            key: k.into(),
            kind: ItemKind::Chip,
            slot: None,
            base_cost: vec![],
            craft_count: 1,
            common_needs_pattern: true,
            tier_material: BTreeMap::new(),
            tunable: vec![],
            chip_slot: Some(s),
            repair_bill: vec![],
        })
        .expect("distinct");
    }
    // FATE-136: world objects' debris.
    for (key, class, bill, set_piece) in [
        (
            keys::DEBRIS_CHUNK,
            DebrisClass::Prop,
            vec![(mat("mat.scrap_steel"), 2_000), (mat("mat.polymer"), 100)],
            false,
        ),
        (
            keys::DEBRIS_SET_PIECE,
            DebrisClass::VehiclePart,
            vec![(mat("mat.scrap_steel"), 9_000)],
            true,
        ),
    ] {
        c.debris.insert(
            DebrisId::of(key),
            crate::rules::DebrisDef {
                key: key.into(),
                class,
                mass_kg: 0.0,
                bill,
                set_piece,
            },
        );
    }
    c.lineages.insert(LineageId::of(keys::CONDUIT), true);
    c.lineages.insert(LineageId::of(keys::FORGE), false);
    c.add_project(ProjectDef {
        key: keys::SMELTER_PROJECT.into(),
        settlement: "camp".into(),
        needs: vec![(mat("mat.scrap_steel"), 40)],
        unlocks: vec![Utility::Smelter],
    });
    c
}

/// Fixed drops for the fixture sources. It ignores `max_rarity` on purpose,
/// so the suite checks that the store enforces it.
pub struct FixtureRoller;

impl LootRoller for FixtureRoller {
    fn roll(&self, req: &RollRequest) -> Vec<Drop> {
        let item = |key: &str, rarity, perks: Vec<PerkSlotRoll>| Drop::Item {
            archetype: ArchetypeId::of(key),
            rarity,
            perks,
            origin: req.origin,
            chip_stats: vec![],
        };
        let col = |c: u8, p: usize| PerkSlotRoll {
            column: c,
            options: smallvec![perk(p)],
            selected: 0,
        };
        let src = req.source;
        if src == LootSourceId::of(keys::SRC_MATERIALS) {
            vec![
                Drop::Material {
                    id: mat("mat.rubber"),
                    amount: 200,
                },
                Drop::Material {
                    id: mat("mat.polymer"),
                    amount: 100,
                },
                Drop::Material {
                    id: mat("mat.scrap_steel"),
                    amount: 200,
                },
                Drop::Material {
                    id: mat(keys::MAT_UNCOMMON),
                    amount: 100,
                },
                Drop::Material {
                    id: mat(keys::MAT_RARE),
                    amount: 100,
                },
            ]
        } else if src == LootSourceId::of(keys::SRC_PANELS) {
            vec![
                item(keys::BILLED_PANEL, Rarity::Common, vec![]),
                item(keys::UNBILLED_PANEL, Rarity::Common, vec![]),
            ]
        } else if src == LootSourceId::of(keys::SRC_COMMON_TIRES) {
            (0..4)
                .map(|_| item(keys::TIRE, Rarity::Common, vec![]))
                .collect()
        } else if src == LootSourceId::of(keys::SRC_RARE_TIRES) {
            (0..3)
                .map(|i| item(keys::TIRE, Rarity::Rare, vec![col(0, i % 2), col(1, 2)]))
                .collect()
        } else if src == LootSourceId::of(keys::SRC_RARE_ARMOUR) {
            (0..3)
                .map(|i| item(keys::ARMOUR, Rarity::Rare, vec![col(0, i), col(1, 3)]))
                .collect()
        } else if src == LootSourceId::of(keys::SRC_EXOTICS) {
            vec![
                item(
                    keys::EXOTIC_ARMOUR,
                    Rarity::Exotic,
                    vec![col(0, 0), col(1, 1)],
                ),
                item(
                    keys::EXOTIC_ARMOUR,
                    Rarity::Exotic,
                    vec![col(0, 2), col(1, 3)],
                ),
                item(keys::EXOTIC_MG, Rarity::Exotic, vec![col(0, 0), col(1, 1)]),
            ]
        } else if src == LootSourceId::of(keys::SRC_DOUBLE) {
            let double = PerkSlotRoll {
                column: 0,
                options: smallvec![perk(0), perk(1)],
                selected: 0,
            };
            vec![item(
                keys::TIRE,
                Rarity::Legendary,
                vec![double, col(1, 2), col(2, 3), col(3, 0)],
            )]
        } else if src == LootSourceId::of(keys::SRC_PITY) {
            let r = if req.pity_runs >= 3 {
                Rarity::Legendary
            } else {
                Rarity::Common
            };
            vec![item(keys::TIRE, r, vec![])]
        } else if src == LootSourceId::of(keys::SRC_CHIPS) {
            let chip = |key: &str, stats: Vec<(ChipStat, u8)>| Drop::Item {
                archetype: ArchetypeId::of(key),
                rarity: Rarity::Rare,
                perks: vec![],
                origin: None,
                chip_stats: stats,
            };
            vec![
                chip(
                    keys::CHIP_CORTEX,
                    vec![(ChipStat::Pulse, 30), (ChipStat::Integrity, 22)],
                ),
                chip(keys::CHIP_CORTEX, vec![(ChipStat::Resonance, 50)]),
                chip(
                    keys::CHIP_HEART,
                    vec![(ChipStat::Pulse, 40), (ChipStat::Sync, 12)],
                ),
            ]
        } else if src == LootSourceId::of(keys::SRC_FRAME) {
            vec![item(keys::PICKUP_FRAME, Rarity::Common, vec![])]
        } else if src == LootSourceId::of(keys::SRC_SOLO_DRONE) {
            vec![
                item(keys::TIRE, Rarity::Rare, vec![col(0, 0), col(1, 1)]),
                Drop::Material {
                    id: mat("mat.scrap_steel"),
                    amount: 2,
                },
            ]
        } else {
            vec![]
        }
    }
}

/// Request ids and subjects for one run.
struct Ctx<'a> {
    h: &'a dyn Harness,
    s: Arc<dyn MetaStore>,
    n: AtomicU64,
}

impl Ctx<'_> {
    /// The harness's activity server (its registered key id).
    fn activity_server(&self) -> u32 {
        self.h.sign(ServerRole::Activity, &[]).server_id
    }
    /// Opens `report`'s match, running on the activity server with the
    /// report's players, so the report can be sent.
    async fn open(&self, report: &MatchResultReport) {
        self.h
            .open_match(
                report.match_id,
                report.activity,
                self.activity_server(),
                report.players.iter().map(|p| p.account).collect(),
            )
            .await;
    }
    fn next(&self) -> u64 {
        self.n.fetch_add(1, Ordering::Relaxed)
    }
    fn req(&self) -> RequestId {
        ((self.h.run_nonce() as u128) << 64) | self.next() as u128
    }
    async fn player(&self, name: &str) -> Result<Session, String> {
        let subject = format!("conformance-{}-{}-{name}", self.h.run_nonce(), self.next());
        self.s
            .sign_in(Credential::Dev {
                subject,
                display_name: name.into(),
            })
            .await
            .map_err(|e| format!("sign_in {name}: {e}"))
    }
    async fn grant(&self, account: AccountId, source: &str) -> Result<GrantReceipt, String> {
        let report = MatchResultReport {
            match_id: self.req() as u64 ^ (self.h.run_nonce() << 32),
            activity: ActivityId::of("activity.test"),
            source: LootSourceId::of(source),
            origin: None,
            duration_s: 60,
            players: vec![PlayerResult::new(account, 100)],
        };
        self.open(&report).await;
        let auth = self
            .h
            .sign(ServerRole::Activity, &signing::report_match_result(&report));
        let mut r = self
            .s
            .report_match_result(&auth, report)
            .await
            .map_err(|e| format!("grant_loot {source}: {e}"))?;
        r.pop()
            .ok_or_else(|| "grant_loot returned no receipt".into())
    }
    async fn inv(&self, s: &Session) -> Result<Inventory, String> {
        self.s
            .inventory(s)
            .await
            .map_err(|e| format!("inventory: {e}"))
    }
    async fn amount(&self, s: &Session, m: &str) -> Result<u64, String> {
        Ok(self
            .inv(s)
            .await?
            .materials
            .iter()
            .find(|x| x.material == mat(m))
            .map_or(0, |x| x.amount))
    }
    async fn pickup(&self, s: &Session) -> Result<VehicleView, String> {
        self.s
            .garage(s)
            .await
            .map_err(|e| format!("garage: {e}"))?
            .into_iter()
            .find(|v| !v.loaner && v.state == VehicleState::Ok)
            .ok_or_else(|| "no starter pickup in the garage".into())
    }
}

macro_rules! ensure {
    ($cond:expr, $($fmt:tt)+) => {
        if !$cond {
            return Err(format!($($fmt)+));
        }
    };
}

fn expect_err<T: std::fmt::Debug>(
    r: Result<T, MetaError>,
    want: &[MetaError],
    what: &str,
) -> Result<(), String> {
    match r {
        Err(e) if want.contains(&e) => Ok(()),
        other => Err(format!("{what}: expected one of {want:?}, got {other:?}")),
    }
}

/// One named case.
type Case = for<'a> fn(
    &'a Ctx<'a>,
) -> std::pin::Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        &[$((stringify!($name), |c| Box::pin($name(c)))),*]
    };
}

const CASES: &[(&str, Case)] = cases![
    starter_kit_once,
    sessions_are_private,
    idempotent_repeats,
    craft_needs_materials_pattern_and_tier,
    craft_one_option_per_column,
    third_dismantle_unlocks_pattern,
    exotic_equip_limit,
    select_perk_on_double_column,
    tuning_stops_at_cap,
    wreck_then_breakdown_keeps_perks,
    daily_caps_clamp,
    implausible_claims_rejected,
    solo_drops_capped,
    trusted_calls_need_a_signature,
    sandbox_refused,
    world_edit_logs,
    world_chunks_listed,
    inventory_subscription,
    display_names_and_account_links,
    matchmaking_queue,
    matchmaking_matches,
    match_reports_follow_the_match,
    a_match_through_the_queue,
    replays_do_nothing_new,
    pity_counts_dry_runs_per_activity,
    refine_needs_the_station,
    chips_and_lineage_follow_the_account,
    rate_limited_per_account,
    revert_restores_balances,
    dupe_double_spends_refused,
    dupe_concurrent_repeats_apply_once,
    repair_prices_from_the_material_bill,
    salvage_destroys_the_part_once,
    debris_claims_once_per_placement,
    // Last: the whole store passes the dupe scan after everything above.
    dupe_scan_is_clean,
    assemble_select_release,
];

/// The case names, in order.
pub fn case_names() -> Vec<&'static str> {
    CASES.iter().map(|(n, _)| *n).collect()
}

/// Runs every case. Returns the failures as `name: reason`.
pub async fn run(h: &dyn Harness) -> Result<(), Vec<String>> {
    let ctx = Ctx {
        h,
        s: h.store(),
        n: AtomicU64::new(1),
    };
    let mut failures = vec![];
    for (name, case) in CASES {
        if let Err(e) = case(&ctx).await {
            failures.push(format!("{name}: {e}"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

async fn starter_kit_once(c: &Ctx<'_>) -> Result<(), String> {
    let subject = format!("conformance-{}-{}-starter", c.h.run_nonce(), c.next());
    let cred = Credential::Dev {
        subject,
        display_name: "Starter".into(),
    };
    let a = c.s.sign_in(cred.clone()).await.map_err(|e| e.to_string())?;
    let kit = &c.h.rules().file.starter;
    let inv = c.inv(&a).await?;
    let fitted = kit.fitted.len() + kit.weapons.len();
    let want_items = kit.items.len() + fitted + 1; // + the frame
    ensure!(
        inv.items.len() == want_items,
        "starter items: {} != {want_items}",
        inv.items.len()
    );
    ensure!(
        inv.items
            .iter()
            .all(|i| i.source == ItemSource::Starter && !i.sandbox),
        "starter flags"
    );
    for (m, n) in &kit.materials {
        ensure!(c.amount(&a, m).await? == *n as u64, "starter {m}");
    }
    let garage = c.s.garage(&a).await.map_err(|e| e.to_string())?;
    ensure!(
        garage.len() == 1 && garage[0].fitted.len() == fitted,
        "starter garage {garage:?}"
    );
    let b = c.s.sign_in(cred).await.map_err(|e| e.to_string())?;
    ensure!(a.account == b.account, "second sign-in made a new account");
    ensure!(
        c.inv(&b).await?.items.len() == want_items,
        "second sign-in granted the kit again"
    );
    let acc = c.s.account(&b).await.map_err(|e| e.to_string())?;
    for u in &kit.utilities {
        ensure!(acc.utilities & u.bit() != 0, "starter utility {u:?}");
    }
    Ok(())
}

async fn sessions_are_private(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("alice").await?;
    let b = c.player("bob").await?;
    c.grant(a.account, keys::SRC_COMMON_TIRES).await?;
    c.grant(b.account, keys::SRC_COMMON_TIRES).await?;
    let forged = Session {
        account: a.account,
        token: b.token ^ 0x5a5a,
    };
    expect_err(
        c.s.inventory(&forged).await,
        &[MetaError::Unauthorized],
        "forged session",
    )?;
    let a_car = c.pickup(&a).await?;
    let a_item = c
        .inv(&a)
        .await?
        .items
        .iter()
        .find(|i| i.equipped_on.is_none() && i.id != a_car.frame_item)
        .map(|i| i.id)
        .ok_or("no loose item")?;
    let b_car = c.pickup(&b).await?;
    let deny = [MetaError::Unauthorized, MetaError::NotFound];
    expect_err(
        c.s.dismantle(c.req(), &b, a_item).await,
        &deny,
        "dismantle another's item",
    )?;
    expect_err(
        c.s.equip(c.req(), &b, b_car.id, slot(0), a_item).await,
        &deny,
        "equip another's item",
    )?;
    expect_err(
        c.s.rename_vehicle(c.req(), &b, a_car.id, "mine".into())
            .await,
        &deny,
        "rename another's vehicle",
    )?;
    expect_err(
        c.s.break_down(c.req(), &b, a_car.id).await,
        &deny,
        "break down another's vehicle",
    )?;
    expect_err(
        c.s.record_wreck(c.req(), &WreckAuthority::Solo(b), a_car.id, vec![])
            .await,
        &deny,
        "wreck another's vehicle",
    )?;
    ensure!(
        !c.inv(&b).await?.items.iter().any(|i| i.id == a_item),
        "bob sees alice's item"
    );
    Ok(())
}

async fn idempotent_repeats(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("repeat").await?;
    c.grant(a.account, keys::SRC_RARE_TIRES).await?;
    let car = c.pickup(&a).await?;
    let r = c.req();
    c.s.rename_vehicle(r, &a, car.id, "Rusty".into())
        .await
        .map_err(|e| e.to_string())?;
    c.s.rename_vehicle(r, &a, car.id, "Rusty".into())
        .await
        .map_err(|e| format!("repeat rename: {e}"))?;
    let rare = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.rarity == Rarity::Rare)
        .ok_or("no rare")?;
    let before = c.amount(&a, "mat.rubber").await?;
    let r = c.req();
    let first =
        c.s.dismantle(r, &a, rare.id)
            .await
            .map_err(|e| e.to_string())?;
    let again =
        c.s.dismantle(r, &a, rare.id)
            .await
            .map_err(|e| format!("repeat dismantle: {e}"))?;
    ensure!(first == again, "repeat returned a different receipt");
    let gained = c.amount(&a, "mat.rubber").await? - before;
    let want = first
        .materials
        .iter()
        .find(|(m, _)| *m == mat("mat.rubber"))
        .map_or(0, |x| x.1 as u64);
    ensure!(
        gained == want,
        "repeat applied twice: gained {gained}, receipt {want}"
    );
    ensure!(
        first.pattern.dismantle_count == 1,
        "count {}",
        first.pattern.dismantle_count
    );
    expect_err(
        c.s.rename_vehicle(r, &a, car.id, "x".into()).await,
        &[MetaError::Conflict],
        "request id reused for another call",
    )?;
    // Crafting carries its id in the request.
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    let req = CraftRequest {
        request_id: c.req(),
        archetype: ArchetypeId::of(keys::TIRE),
        rarity: Rarity::Common,
        perk_choices: vec![],
    };
    let one =
        c.s.craft(&a, req.clone())
            .await
            .map_err(|e| e.to_string())?;
    let two = c.s.craft(&a, req).await.map_err(|e| e.to_string())?;
    ensure!(one == two, "repeat craft made a second item");
    Ok(())
}

async fn craft_needs_materials_pattern_and_tier(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("crafter").await?;
    let before = c.inv(&a).await?;
    let tire = ArchetypeId::of(keys::TIRE);
    let craft = |rarity, archetype, choices| CraftRequest {
        request_id: c.req(),
        archetype,
        rarity,
        perk_choices: choices,
    };
    expect_err(
        c.s.craft(&a, craft(Rarity::Common, tire, vec![])).await,
        &[MetaError::InsufficientMaterials],
        "craft with 50 scrap only",
    )?;
    ensure!(
        c.inv(&a).await? == before,
        "failed craft changed the inventory"
    );
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    expect_err(
        c.s.craft(
            &a,
            craft(Rarity::Common, ArchetypeId::of(keys::ARMOUR), vec![]),
        )
        .await,
        &[MetaError::Locked],
        "craft without the pattern",
    )?;
    expect_err(
        c.s.craft(&a, craft(Rarity::Uncommon, tire, vec![(0, perk(0))]))
            .await,
        &[MetaError::Locked],
        "Uncommon without a smelter",
    )?;
    expect_err(
        c.s.craft(&a, craft(Rarity::Exotic, tire, vec![])).await,
        &[MetaError::Locked],
        "craft an Exotic",
    )?;
    let rubber = c.amount(&a, "mat.rubber").await?;
    let ids =
        c.s.craft(&a, craft(Rarity::Common, tire, vec![]))
            .await
            .map_err(|e| e.to_string())?;
    ensure!(ids.len() == 1, "a fixture craft made {} items", ids.len());
    let id = ids[0];
    let item = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.id == id)
        .ok_or("crafted item missing")?;
    ensure!(
        item.source == ItemSource::Craft && item.rarity == Rarity::Common && item.condition == 1000,
        "crafted {item:?}"
    );
    ensure!(
        rubber - c.amount(&a, "mat.rubber").await? == 12,
        "Common tyre should cost 12 rubber"
    );
    Ok(())
}

async fn craft_one_option_per_column(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("perks").await?;
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    let p =
        c.s.contribute(
            c.req(),
            &a,
            ProjectId::of(keys::SMELTER_PROJECT),
            vec![(mat("mat.scrap_steel"), 40)],
        )
        .await
        .map_err(|e| e.to_string())?;
    ensure!(p.done, "smelter project not done: {p:?}");
    let acc = c.s.account(&a).await.map_err(|e| e.to_string())?;
    ensure!(
        acc.utilities & Utility::Smelter.bit() != 0,
        "smelter not unlocked"
    );
    let tire = ArchetypeId::of(keys::TIRE);
    let cols = c.h.rules().perk_columns[&Rarity::Uncommon];
    let choices: Vec<_> = (0..cols).map(|col| (col, perk(0))).collect();
    let craft = |choices: Vec<(u8, PerkId)>| CraftRequest {
        request_id: c.req(),
        archetype: tire,
        rarity: Rarity::Uncommon,
        perk_choices: choices,
    };
    expect_err(
        c.s.craft(&a, craft(choices.clone())).await,
        &[MetaError::Locked],
        "perk not yet unlocked",
    )?;
    c.grant(a.account, keys::SRC_RARE_TIRES).await?;
    let rare = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.rarity == Rarity::Rare)
        .ok_or("no rare")?;
    c.s.dismantle(c.req(), &a, rare.id)
        .await
        .map_err(|e| e.to_string())?;
    let choices: Vec<_> = (0..cols)
        .map(|col| (col, rare.perks[col as usize].options[0]))
        .collect();
    let mut dup = choices.clone();
    dup.push((0, perk(2)));
    expect_err(
        c.s.craft(&a, craft(dup)).await,
        &[MetaError::NotFound, MetaError::Conflict],
        "two choices in one column",
    )?;
    let ids =
        c.s.craft(&a, craft(choices))
            .await
            .map_err(|e| e.to_string())?;
    ensure!(ids.len() == 1, "a fixture craft made {} items", ids.len());
    let id = ids[0];
    let item = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.id == id)
        .ok_or("missing")?;
    ensure!(
        item.perks.len() == cols as usize,
        "columns {}",
        item.perks.len()
    );
    ensure!(
        item.perks.iter().all(|p| p.options.len() == 1),
        "a crafted item has two options in a column"
    );
    Ok(())
}

async fn third_dismantle_unlocks_pattern(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("dismantler").await?;
    c.grant(a.account, keys::SRC_RARE_ARMOUR).await?;
    let armour = ArchetypeId::of(keys::ARMOUR);
    let copies: Vec<_> = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .filter(|i| i.archetype == armour)
        .collect();
    ensure!(copies.len() == 3, "{} armour copies", copies.len());
    let need = c.h.rules().file.pattern_dismantles as usize;
    for (n, item) in copies.iter().enumerate() {
        let r =
            c.s.dismantle(c.req(), &a, item.id)
                .await
                .map_err(|e| e.to_string())?;
        ensure!(
            r.pattern.dismantle_count as usize == n + 1,
            "count after {}",
            n + 1
        );
        ensure!(
            r.pattern.unlocked == (n + 1 >= need),
            "unlocked after {} dismantles: {}",
            n + 1,
            r.pattern.unlocked
        );
        for p in &item.perks {
            ensure!(
                r.pattern.unlocked_perks.contains(&p.options[0]),
                "perk not merged"
            );
        }
    }
    ensure!(
        !c.inv(&a).await?.items.iter().any(|i| i.archetype == armour),
        "dismantled items remain"
    );
    Ok(())
}

async fn exotic_equip_limit(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("exotic").await?;
    c.grant(a.account, keys::SRC_EXOTICS).await?;
    let car = c.pickup(&a).await?;
    let inv = c.inv(&a).await?;
    let ex: Vec<_> = inv
        .items
        .iter()
        .filter(|i| i.archetype == ArchetypeId::of(keys::EXOTIC_ARMOUR))
        .map(|i| i.id)
        .collect();
    let mg = inv
        .items
        .iter()
        .find(|i| i.archetype == ArchetypeId::of(keys::EXOTIC_MG))
        .ok_or("no mg")?
        .id;
    c.s.equip(c.req(), &a, car.id, slot(4), ex[0])
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.equip(c.req(), &a, car.id, slot(5), ex[1]).await,
        &[MetaError::CapExceeded],
        "second Exotic part",
    )?;
    c.s.equip(c.req(), &a, car.id, slot(6), mg)
        .await
        .map_err(|e| format!("Exotic weapon beside an Exotic part: {e}"))?;
    // Swapping the Exotic in its own slot is fine.
    c.s.equip(c.req(), &a, car.id, slot(4), ex[1])
        .await
        .map_err(|e| format!("swap Exotic in place: {e}"))?;
    expect_err(
        c.s.equip(c.req(), &a, car.id, slot(0), mg).await,
        &[MetaError::Conflict, MetaError::NotFound],
        "weapon in a tyre slot",
    )?;
    expect_err(
        c.s.dismantle(c.req(), &a, ex[1]).await,
        &[MetaError::Locked],
        "dismantle an equipped item",
    )?;
    expect_err(
        c.s.unequip(c.req(), &a, car.id, slot(0)).await,
        &[MetaError::Locked],
        "take off a needed tyre (data/garage.ron)",
    )?;
    let off =
        c.s.unequip(c.req(), &a, car.id, slot(4))
            .await
            .map_err(|e| e.to_string())?;
    ensure!(off == Some(ex[1]), "unequip returned {off:?}");
    Ok(())
}

async fn select_perk_on_double_column(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("double").await?;
    c.grant(a.account, keys::SRC_DOUBLE).await?;
    let item = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.rarity == Rarity::Legendary)
        .ok_or("no legendary")?;
    c.s.select_perk(c.req(), &a, item.id, 0, 1)
        .await
        .map_err(|e| e.to_string())?;
    let now = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.id == item.id)
        .ok_or("gone")?;
    ensure!(now.perks[0].selected == 1, "selection not stored");
    expect_err(
        c.s.select_perk(c.req(), &a, item.id, 0, 2).await,
        &[MetaError::NotFound],
        "option out of range",
    )?;
    expect_err(
        c.s.select_perk(c.req(), &a, item.id, 9, 0).await,
        &[MetaError::NotFound],
        "no such column",
    )?;
    Ok(())
}

async fn tuning_stops_at_cap(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("tuner").await?;
    c.grant(a.account, keys::SRC_COMMON_TIRES).await?;
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    c.grant(a.account, keys::SRC_RARE_TIRES).await?;
    let inv = c.inv(&a).await?;
    let common = inv
        .items
        .iter()
        .find(|i| i.rarity == Rarity::Common && i.archetype == ArchetypeId::of(keys::TIRE))
        .ok_or("no common tyre")?;
    expect_err(
        c.s.tune(c.req(), &a, common.id, StatId(0)).await,
        &[MetaError::CapExceeded],
        "tune a Common",
    )?;
    let rare = inv
        .items
        .iter()
        .find(|i| i.rarity == Rarity::Rare)
        .ok_or("no rare")?;
    let cap = c.h.rules().tuning_cap[&Rarity::Rare];
    let per = c.h.rules().tune_cost[&Rarity::Rare] as u64;
    let before = c.amount(&a, keys::MAT_RARE).await?;
    for k in 1..=cap {
        let lvl =
            c.s.tune(c.req(), &a, rare.id, StatId(0))
                .await
                .map_err(|e| format!("level {k}: {e}"))?;
        ensure!(lvl == k, "level {lvl} != {k}");
    }
    expect_err(
        c.s.tune(c.req(), &a, rare.id, StatId(0)).await,
        &[MetaError::CapExceeded],
        "tune past the cap",
    )?;
    expect_err(
        c.s.tune(c.req(), &a, rare.id, StatId(9)).await,
        &[MetaError::NotFound],
        "tune a stat it lacks",
    )?;
    let spent = before - c.amount(&a, keys::MAT_RARE).await?;
    let want: u64 = (1..=cap as u64).map(|k| k * per).sum();
    ensure!(spent == want, "tuning cost {spent}, want {want}");
    Ok(())
}

async fn wreck_then_breakdown_keeps_perks(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("wrecker").await?;
    c.grant(a.account, keys::SRC_RARE_TIRES).await?;
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    let rules = c.h.rules();
    let car = c.pickup(&a).await?;
    let rare = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.rarity == Rarity::Rare)
        .ok_or("no rare")?;
    c.s.equip(c.req(), &a, car.id, slot(0), rare.id)
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.break_down(c.req(), &a, car.id).await,
        &[MetaError::Conflict],
        "break down a drivable vehicle",
    )?;
    let forged = ServerAuth {
        server_id: 0xdead,
        signature: vec![0; 64],
    };
    expect_err(
        c.s.record_wreck(c.req(), &WreckAuthority::Server(forged), car.id, vec![])
            .await,
        &[MetaError::Unauthorized],
        "forged wreck",
    )?;
    // Solo: 100 damage on the tyre; a heal (negative is impossible, so an
    // item that is not fitted) is ignored.
    let loose = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.equipped_on.is_none() && i.id != car.frame_item)
        .ok_or("no loose")?;
    c.s.record_wreck(
        c.req(),
        &WreckAuthority::Solo(a),
        car.id,
        vec![(rare.id, 100), (loose.id, 900)],
    )
    .await
    .map_err(|e| e.to_string())?;
    expect_err(
        c.s.record_wreck(c.req(), &WreckAuthority::Solo(a), car.id, vec![])
            .await,
        &[MetaError::Conflict],
        "wreck twice",
    )?;
    expect_err(
        c.s.equip(c.req(), &a, car.id, slot(1), loose.id).await,
        &[MetaError::Conflict],
        "equip onto a wreck",
    )?;
    let scrap_before = c.amount(&a, &rules.file.scrap_material).await?;
    let r =
        c.s.break_down(c.req(), &a, car.id)
            .await
            .map_err(|e| e.to_string())?;
    let back = r
        .items
        .iter()
        .find(|i| i.id == rare.id)
        .ok_or("rare tyre not returned")?;
    ensure!(
        back.perks == rare.perks && back.rarity == Rarity::Rare,
        "perks or rarity lost"
    );
    let dmg = 100.max(rules.file.min_wreck_damage);
    ensure!(
        back.condition == 1000 - dmg,
        "condition {} != {}",
        back.condition,
        1000 - dmg
    );
    ensure!(back.equipped_on.is_none(), "returned part still fitted");
    ensure!(
        r.items.len() == car.fitted.len(),
        "returned {} of {} parts",
        r.items.len(),
        car.fitted.len()
    );
    let loose_now = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.id == loose.id)
        .ok_or("loose gone")?;
    ensure!(
        loose_now.condition == loose.condition,
        "solo wreck damaged an unfitted item"
    );
    let frame = c
        .inv(&a)
        .await?
        .items
        .iter()
        .any(|i| i.id == car.frame_item);
    ensure!(!frame, "frame item survived the breakdown");
    let scrap = c.amount(&a, &rules.file.scrap_material).await? - scrap_before;
    ensure!(scrap > 0, "no frame scrap");
    // FATE-46: the frame comes back in the scrap material as
    // frame_scrap_fraction of its whole craft cost (every material's grams),
    // rounded down. Real frames cost only scrap steel (their damage.ron
    // bill); this fixture's frame has a tyre-like cost.
    let cat = catalog();
    let frame_def = cat
        .archetypes
        .get(&ArchetypeId::of(keys::PICKUP_FRAME))
        .ok_or("no frame archetype")?;
    let cost: u32 = rules
        .craft_cost(&cat, frame_def, Rarity::Common)
        .iter()
        .map(|(_, g)| *g)
        .sum();
    let want = (f64::from(cost) * f64::from(rules.file.frame_scrap_fraction)).floor() as u64;
    ensure!(
        scrap == want,
        "frame scrap {scrap} != {want} (half of {cost})"
    );
    let garage = c.s.garage(&a).await.map_err(|e| e.to_string())?;
    ensure!(
        garage
            .iter()
            .any(|v| v.id == car.id && v.state == VehicleState::BrokenDown),
        "vehicle not broken down"
    );
    let loaner = garage
        .iter()
        .find(|v| v.loaner)
        .ok_or("no loaner when the garage has nothing drivable")?;
    ensure!(loaner.state == VehicleState::Ok, "loaner not drivable");
    expect_err(
        c.s.break_down(c.req(), &a, loaner.id).await,
        &[MetaError::Locked, MetaError::Conflict],
        "break down the loaner",
    )?;
    // Repair restores condition at ceil((1000 - c) / 1000 x fraction x cost).
    let cost = rules.craft_cost(
        &catalog(),
        &catalog().archetypes[&back.archetype],
        Rarity::Rare,
    );
    let rubber = cost
        .iter()
        .find(|(m, _)| *m == mat("mat.rubber"))
        .ok_or("no rubber cost")?
        .1;
    let want =
        ((1000 - back.condition) as f64 / 1000.0 * rules.repair_fraction as f64 * rubber as f64)
            .ceil() as u64;
    let before = c.amount(&a, "mat.rubber").await?;
    let cond =
        c.s.repair(c.req(), &a, back.id)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(cond == 1000, "repaired to {cond}");
    ensure!(
        before - c.amount(&a, "mat.rubber").await? == want,
        "repair cost rubber"
    );
    Ok(())
}

/// FATE-136: a part with no recipe is repaired from its material bill
/// (FATE-31's, for its kind and mass); a part with neither stays Locked.
async fn repair_prices_from_the_material_bill(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("mender").await?;
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    c.grant(a.account, keys::SRC_PANELS).await?;
    let car = c.pickup(&a).await?;
    let inv = c.inv(&a).await?;
    let id = |key: &str| {
        inv.items
            .iter()
            .find(|i| i.archetype == ArchetypeId::of(key))
            .map(|i| i.id)
            .ok_or(format!("no {key}"))
    };
    let (billed, unbilled) = (id(keys::BILLED_PANEL)?, id(keys::UNBILLED_PANEL)?);
    for (k, item) in [(4, billed), (5, unbilled)] {
        c.s.equip(c.req(), &a, car.id, slot(k), item)
            .await
            .map_err(|e| e.to_string())?;
    }
    c.s.record_wreck(
        c.req(),
        &WreckAuthority::Solo(a),
        car.id,
        vec![(billed, 300), (unbilled, 300)],
    )
    .await
    .map_err(|e| e.to_string())?;
    let back =
        c.s.break_down(c.req(), &a, car.id)
            .await
            .map_err(|e| e.to_string())?;
    let worn = |id: ItemId| {
        back.items
            .iter()
            .find(|i| i.id == id)
            .ok_or(format!("item {id} did not come back"))
    };
    let b = worn(billed)?;
    ensure!(b.condition < 1000, "the billed panel is not worn");
    // The bill: 30 % of the material bill, times the missing condition,
    // rounded up per material.
    let cat = catalog();
    let want = crate::craft::repair_bill(
        &cat,
        c.h.rules(),
        &cat.archetypes[&ArchetypeId::of(keys::BILLED_PANEL)],
        Rarity::Common,
        b.condition,
    )
    .map_err(|e| e.to_string())?;
    let missing = f64::from(1000 - b.condition) / 1000.0;
    let fraction = f64::from(c.h.rules().repair_fraction);
    let steel = want
        .iter()
        .find(|(m, _)| *m == mat("mat.scrap_steel"))
        .map_or(0, |x| x.1);
    let expect = 2_000.0 * fraction * missing;
    ensure!(
        steel.abs_diff(expect.round() as u32) <= 1,
        "steel bill {steel}, about {expect:.0} expected"
    );
    let before = c.amount(&a, "mat.scrap_steel").await?;
    let cond =
        c.s.repair(c.req(), &a, billed)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(cond == 1000, "repaired to {cond}");
    ensure!(
        before - c.amount(&a, "mat.scrap_steel").await? == u64::from(steel),
        "the store charged another bill"
    );
    expect_err(
        c.s.repair(c.req(), &a, unbilled).await,
        &[MetaError::Locked],
        "repair a part with no recipe and no bill",
    )?;
    Ok(())
}

/// FATE-136: salvaging a part that broke off the account's vehicle
/// destroys the item and gives `salvage_fraction` of one item's craft cost
/// back, once; a part not fitted to a vehicle cannot be salvaged.
async fn salvage_destroys_the_part_once(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("salvager").await?;
    c.grant(a.account, keys::SRC_COMMON_TIRES).await?;
    let car = c.pickup(&a).await?;
    let fitted = car.fitted[0].1;
    let rules = c.h.rules();
    let cat = catalog();
    let def = &cat.archetypes[&ArchetypeId::of(keys::TIRE)];
    let rubber_cost = rules
        .craft_cost(&cat, def, Rarity::Common)
        .iter()
        .find(|(m, _)| *m == mat("mat.rubber"))
        .map_or(0, |x| x.1);
    let want = (f64::from(rubber_cost) / f64::from(def.craft_count.max(1))
        * f64::from(rules.economy.salvage_fraction))
    .floor() as u64;
    let before = c.amount(&a, "mat.rubber").await?;
    let r = c.req();
    let got =
        c.s.salvage_item(r, &a, fitted)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(!got.is_empty(), "nothing salvaged");
    ensure!(
        c.amount(&a, "mat.rubber").await? - before == want,
        "salvaged rubber, {want} expected"
    );
    ensure!(
        !c.inv(&a).await?.items.iter().any(|i| i.id == fitted),
        "the item survived its salvage"
    );
    // The same request replays; another one finds nothing.
    let again =
        c.s.salvage_item(r, &a, fitted)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(again == got, "the replay differs");
    expect_err(
        c.s.salvage_item(c.req(), &a, fitted).await,
        &[MetaError::NotFound],
        "salvage a part twice",
    )?;
    let loose = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.equipped_on.is_none() && i.archetype == ArchetypeId::of(keys::TIRE))
        .ok_or("no loose tyre")?;
    expect_err(
        c.s.salvage_item(c.req(), &a, loose.id).await,
        &[MetaError::Locked],
        "salvage a part that is not fitted",
    )?;
    Ok(())
}

/// FATE-136: a world object's debris is claimed once per placement and
/// world (a set piece once per world, whatever its placement), and priced
/// by the catalog; a forged placement (outside the chunk grid, the wrong
/// class) or an unknown object is implausible.
async fn debris_claims_once_per_placement(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("debris").await?;
    let rules = c.h.rules();
    let cat = catalog();
    let world = c.h.run_nonce() ^ 0xdeb_0000;
    let chunk = DebrisId::of(keys::DEBRIS_CHUNK);
    let set_piece = DebrisId::of(keys::DEBRIS_SET_PIECE);
    let at = |x: i32, index: u32, piece: u16, class: DebrisClass| Placement {
        chunk: ChunkCoord { x, y: 0, z: -3 },
        index,
        piece,
        class,
    };
    let here = at(2, 0, 0, DebrisClass::Prop);
    let want: Vec<(MaterialId, u32)> = cat.debris[&chunk]
        .bill
        .iter()
        .map(|&(m, g)| {
            (
                m,
                crate::craft::salvage_grams(f64::from(g), rules.economy.salvage_fraction),
            )
        })
        .collect();
    let before = c.amount(&a, "mat.scrap_steel").await?;
    let r = c.req();
    let got =
        c.s.claim_debris(r, &a, world, here, chunk)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(got == want, "claimed {got:?}, the catalog gives {want:?}");
    ensure!(
        c.amount(&a, "mat.scrap_steel").await? - before == u64::from(want[0].1),
        "the steel did not arrive"
    );
    // The same request replays; a new one for the same piece is refused.
    let again =
        c.s.claim_debris(r, &a, world, here, chunk)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(again == got, "the replay differs");
    expect_err(
        c.s.claim_debris(c.req(), &a, world, here, chunk).await,
        &[MetaError::Conflict],
        "claim a placement twice",
    )?;
    // Another piece, another placement or another world is its own claim.
    for (w, p) in [
        (world, at(2, 0, 1, DebrisClass::Prop)),
        (world, at(2, 1, 0, DebrisClass::Prop)),
        (world + 1, here),
    ] {
        c.s.claim_debris(c.req(), &a, w, p, chunk)
            .await
            .map_err(|e| format!("{p:?} in {w}: {e}"))?;
    }
    // Forged: outside the grid, the wrong class, an unknown object.
    let edge = rules.economy.debris_grid_half_chunks;
    for (p, o, what) in [
        (at(edge, 0, 0, DebrisClass::Prop), chunk, "outside the grid"),
        (
            at(-edge, 0, 0, DebrisClass::Prop),
            chunk,
            "outside the grid",
        ),
        (
            at(3, 0, 0, DebrisClass::VehiclePart),
            chunk,
            "the wrong class",
        ),
        (
            at(3, 0, 0, DebrisClass::Prop),
            DebrisId::of("made.up"),
            "unknown",
        ),
    ] {
        expect_err(
            c.s.claim_debris(c.req(), &a, world, p, o).await,
            &[MetaError::Implausible],
            what,
        )?;
    }
    // A set piece: once per world, under any placement.
    let bogie = at(5, 0, 0, DebrisClass::VehiclePart);
    c.s.claim_debris(c.req(), &a, world, bogie, set_piece)
        .await
        .map_err(|e| format!("set piece: {e}"))?;
    expect_err(
        c.s.claim_debris(
            c.req(),
            &a,
            world,
            at(6, 4, 2, DebrisClass::VehiclePart),
            set_piece,
        )
        .await,
        &[MetaError::Conflict],
        "a set piece under a second placement",
    )?;
    c.s.claim_debris(c.req(), &a, world + 1, bogie, set_piece)
        .await
        .map_err(|e| format!("set piece in another world: {e}"))?;
    Ok(())
}

async fn claim(
    c: &Ctx<'_>,
    s: &Session,
    ticks: (u64, u64),
    class: &str,
    mats: Vec<(&str, u32)>,
    items: Vec<ItemClaim>,
) -> Result<GrantReceipt, MetaError> {
    c.s.claim_solo_rewards(
        s,
        SoloRewardClaim {
            request_id: c.req(),
            start_tick: ticks.0,
            end_tick: ticks.1,
            vehicle_class: VehicleClass::of(class),
            materials: mats.into_iter().map(|(m, n)| (mat(m), n)).collect(),
            items,
        },
    )
    .await
}

async fn daily_caps_clamp(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("miner").await?;
    let cap = c.h.rules().daily_caps[&Rarity::Common];
    let t = 2400; // 40 minutes: 180/min x 40 x 1.25 = 9,000 ore is plausible
    c.h.advance_secs(t).await;
    let over = cap as u32 + 1000;
    let r = claim(
        c,
        &a,
        (0, t * TICK_HZ),
        keys::EXCAVATOR,
        vec![("mat.iron_ore", over)],
        vec![],
    )
    .await
    .map_err(|e| e.to_string())?;
    ensure!(
        r.materials == vec![(mat("mat.iron_ore"), cap as u32)],
        "granted {:?}",
        r.materials
    );
    ensure!(
        r.refused == vec![(mat("mat.iron_ore"), 1000)],
        "refused {:?}",
        r.refused
    );
    ensure!(c.amount(&a, "mat.iron_ore").await? == cap, "stack");
    c.h.advance_secs(60).await;
    let r = claim(
        c,
        &a,
        (t * TICK_HZ, (t + 60) * TICK_HZ),
        keys::EXCAVATOR,
        vec![("mat.dirt", 10)],
        vec![],
    )
    .await
    .map_err(|e| e.to_string())?;
    ensure!(
        r.materials.is_empty() && r.refused == vec![(mat("mat.dirt"), 10)],
        "cap shared across the tier: {r:?}"
    );
    Ok(())
}

async fn implausible_claims_rejected(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("cheat").await?;
    c.h.advance_secs(180).await;
    // 50 t of copper ore in 3 minutes.
    expect_err(
        claim(
            c,
            &a,
            (0, 180 * TICK_HZ),
            keys::EXCAVATOR,
            vec![("mat.copper_ore", 50_000)],
            vec![],
        )
        .await,
        &[MetaError::Implausible],
        "50 t in 3 min",
    )?;
    expect_err(
        claim(
            c,
            &a,
            (0, 180 * TICK_HZ),
            keys::PICKUP,
            vec![("mat.copper_ore", 1)],
            vec![],
        )
        .await,
        &[MetaError::Implausible],
        "a material the class cannot mine",
    )?;
    expect_err(
        claim(c, &a, (100, 100), keys::EXCAVATOR, vec![], vec![]).await,
        &[MetaError::Implausible],
        "empty interval",
    )?;
    claim(
        c,
        &a,
        (0, 60 * TICK_HZ),
        keys::EXCAVATOR,
        vec![("mat.copper_ore", 100)],
        vec![],
    )
    .await
    .map_err(|e| format!("honest claim: {e}"))?;
    c.h.advance_secs(120).await;
    expect_err(
        claim(
            c,
            &a,
            (30 * TICK_HZ, 120 * TICK_HZ),
            keys::EXCAVATOR,
            vec![("mat.copper_ore", 10)],
            vec![],
        )
        .await,
        &[MetaError::Implausible],
        "overlapping ticks",
    )?;
    // 10 minutes of ticks after 2 minutes of wall-clock time.
    expect_err(
        claim(
            c,
            &a,
            (60 * TICK_HZ, 660 * TICK_HZ),
            keys::EXCAVATOR,
            vec![("mat.copper_ore", 10)],
            vec![],
        )
        .await,
        &[MetaError::Implausible],
        "faster than the wall clock",
    )?;
    c.h.advance_secs(60).await;
    let drone = ItemClaim {
        source: LootSourceId::of(keys::SRC_SOLO_DRONE),
        count: 1000,
    };
    expect_err(
        claim(
            c,
            &a,
            (60 * TICK_HZ, 180 * TICK_HZ),
            keys::EXCAVATOR,
            vec![],
            vec![drone],
        )
        .await,
        &[MetaError::Implausible],
        "1,000 kills in 2 minutes",
    )?;
    Ok(())
}

async fn solo_drops_capped(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("solo").await?;
    c.h.advance_secs(60).await;
    let drone = ItemClaim {
        source: LootSourceId::of(keys::SRC_SOLO_DRONE),
        count: 2,
    };
    let r = claim(c, &a, (0, 60 * TICK_HZ), keys::PICKUP, vec![], vec![drone])
        .await
        .map_err(|e| e.to_string())?;
    let max = c.h.rules().economy.solo_max_rarity;
    ensure!(r.items.len() == 2, "{} items", r.items.len());
    ensure!(
        r.items
            .iter()
            .all(|i| i.rarity <= max && i.source == ItemSource::Drop),
        "solo drop above {max:?}: {:?}",
        r.items
    );
    ensure!(
        r.items
            .iter()
            .all(|i| i.perks.len() <= c.h.rules().perk_columns[&max] as usize),
        "perk columns above the cap tier"
    );
    Ok(())
}

async fn trusted_calls_need_a_signature(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("trusted").await?;
    let report = MatchResultReport {
        match_id: c.req() as u64 ^ (c.h.run_nonce() << 32),
        activity: ActivityId::of("activity.test"),
        source: LootSourceId::of(keys::SRC_RARE_TIRES),
        origin: Some(OriginId::of("origin.test")),
        duration_s: 60,
        players: vec![PlayerResult::new(a.account, 10)],
    };
    c.open(&report).await;
    let forged = ServerAuth {
        server_id: 1,
        signature: vec![7; 64],
    };
    expect_err(
        c.s.report_match_result(&forged, report.clone()).await,
        &[MetaError::Unauthorized],
        "forged signature",
    )?;
    let wrong_role =
        c.h.sign(ServerRole::World, &signing::report_match_result(&report));
    expect_err(
        c.s.report_match_result(&wrong_role, report.clone()).await,
        &[MetaError::Unauthorized],
        "world server granting loot",
    )?;
    let mut tampered = report.clone();
    let auth =
        c.h.sign(ServerRole::Activity, &signing::report_match_result(&report));
    tampered.players[0].contribution = 99_999;
    expect_err(
        c.s.report_match_result(&auth, tampered).await,
        &[MetaError::Unauthorized],
        "tampered report",
    )?;
    let first =
        c.s.report_match_result(&auth, report.clone())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        first[0].items.iter().all(|i| i.origin == report.origin),
        "origin not applied"
    );
    let again =
        c.s.report_match_result(&auth, report)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(first == again, "replayed match granted twice");
    let n = c
        .inv(&a)
        .await?
        .items
        .iter()
        .filter(|i| i.rarity == Rarity::Rare)
        .count();
    ensure!(n == 3, "{n} rare items after a replay");
    Ok(())
}

async fn sandbox_refused(c: &Ctx<'_>) -> Result<(), String> {
    let r =
        c.s.sign_in(Credential::Sandbox {
            display_name: "Sandy".into(),
        })
        .await;
    if !c.h.supports_sandbox() {
        return expect_err(
            r,
            &[MetaError::Unauthorized],
            "sandbox sign-in on a real backend",
        );
    }
    let s = r.map_err(|e| e.to_string())?;
    let acc = c.s.account(&s).await.map_err(|e| e.to_string())?;
    ensure!(acc.sandbox, "sandbox account not flagged");
    ensure!(
        c.inv(&s).await?.items.iter().all(|i| i.sandbox),
        "sandbox item not flagged"
    );
    let report = MatchResultReport {
        match_id: c.req() as u64,
        activity: ActivityId::of("activity.test"),
        source: LootSourceId::of(keys::SRC_RARE_TIRES),
        origin: None,
        duration_s: 60,
        players: vec![PlayerResult::new(s.account, 1)],
    };
    c.open(&report).await;
    let auth =
        c.h.sign(ServerRole::Activity, &signing::report_match_result(&report));
    expect_err(
        c.s.report_match_result(&auth, report).await,
        &[MetaError::Unauthorized],
        "server grant to a sandbox account",
    )?;
    Ok(())
}

async fn world_edit_logs(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("builder").await?;
    let b = c.player("stranger").await?;
    let settings = |kind| WorldSettings {
        kind,
        settings_ron: "()".into(),
        gen_version: 1,
    };
    let w =
        c.s.create_world(c.req(), &a, 42, settings(WorldKind::PlayerWorld))
            .await
            .map_err(|e| e.to_string())?;
    let me = WorldAuth::Member(a);
    let view = c.s.world(&me, w).await.map_err(|e| e.to_string())?;
    ensure!(
        view.seed == 42 && view.owner == a.account && view.members == vec![a.account],
        "world {view:?}"
    );
    ensure!(
        c.s.chunks(&me, w)
            .await
            .map_err(|e| e.to_string())?
            .is_empty(),
        "a new world has chunks"
    );
    let chunk = ChunkCoord { x: 1, y: 0, z: -2 };
    let other = ChunkCoord { x: -3, y: 1, z: 0 };
    let op = |i: u8| EditRecord([i; 16]);
    let r = c.req();
    let next =
        c.s.append_edits(r, &me, w, chunk, 0, vec![op(1), op(2), op(3)])
            .await
            .map_err(|e| e.to_string())?;
    ensure!(next == 3, "next seq {next}");
    let again =
        c.s.append_edits(r, &me, w, chunk, 0, vec![op(1), op(2), op(3)])
            .await
            .map_err(|e| e.to_string())?;
    ensure!(again == 3, "repeat append moved the log to {again}");
    expect_err(
        c.s.append_edits(c.req(), &me, w, chunk, 0, vec![op(4)])
            .await,
        &[MetaError::Conflict],
        "stale from_seq",
    )?;
    // The world server signs over its own request id.
    let r2 = c.req();
    let auth = WorldAuth::Server(c.h.sign(
        ServerRole::World,
        &signing::append_edits(r2, w, chunk, 3, &[op(4)]),
    ));
    ensure!(
        c.s.append_edits(r2, &auth, w, chunk, 3, vec![op(4)])
            .await
            .map_err(|e| e.to_string())?
            == 4,
        "server append"
    );
    let got =
        c.s.edits_since(&me, w, chunk, 1)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        got.edits.iter().map(|e| e.0).collect::<Vec<_>>() == vec![1, 2, 3] && got.next_seq == 4,
        "edits_since {got:?}"
    );
    ensure!(got.edits[0].1 == op(2), "edit order");
    let deny = [MetaError::Unauthorized, MetaError::NotFound];
    let them = WorldAuth::Member(b);
    expect_err(c.s.world(&them, w).await, &deny, "stranger reads the world")?;
    expect_err(
        c.s.chunks(&them, w).await,
        &deny,
        "stranger lists the chunks",
    )?;
    expect_err(
        c.s.edits_since(&them, w, chunk, 0).await,
        &deny,
        "stranger reads the log",
    )?;
    expect_err(
        c.s.append_edits(c.req(), &them, w, chunk, 4, vec![op(5)])
            .await,
        &deny,
        "stranger edits",
    )?;
    c.s.put_snapshot(
        c.req(),
        &me,
        w,
        chunk,
        2,
        "worlds/x/chunks/1_0_-2/2.zst".into(),
    )
    .await
    .map_err(|e| e.to_string())?;
    expect_err(
        c.s.put_snapshot(c.req(), &me, w, chunk, 9, "k".into())
            .await,
        &[MetaError::Conflict],
        "snapshot past the log",
    )?;
    let got =
        c.s.edits_since(&me, w, chunk, 0)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        got.snapshot.as_ref().map(|s| s.upto_seq) == Some(2),
        "snapshot {:?}",
        got.snapshot
    );
    ensure!(
        got.edits.iter().map(|e| e.0).collect::<Vec<_>>() == vec![3],
        "edits after the snapshot {:?}",
        got.edits
    );
    c.s.append_edits(c.req(), &me, w, other, 0, vec![op(9)])
        .await
        .map_err(|e| e.to_string())?;
    let chunks = c.s.chunks(&me, w).await.map_err(|e| e.to_string())?;
    ensure!(chunks == vec![other, chunk], "chunks {chunks:?}");
    let act =
        c.s.create_world(c.req(), &a, 7, settings(WorldKind::Activity))
            .await
            .map_err(|e| e.to_string())?;
    expect_err(
        c.s.append_edits(c.req(), &me, act, chunk, 0, vec![op(1)])
            .await,
        &[MetaError::Locked],
        "edit an activity map",
    )?;
    Ok(())
}

async fn world_chunks_listed(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("loader").await?;
    let b = c.player("outsider").await?;
    let settings = WorldSettings {
        kind: WorldKind::Settlement,
        settings_ron: "()".into(),
        gen_version: 1,
    };
    let w =
        c.s.create_world(c.req(), &a, 9, settings)
            .await
            .map_err(|e| e.to_string())?;
    let me = WorldAuth::Member(a);
    ensure!(
        c.s.chunks(&me, w)
            .await
            .map_err(|e| e.to_string())?
            .is_empty(),
        "a new world has chunks"
    );
    let at = |x, y, z| ChunkCoord { x, y, z };
    for ch in [at(2, 0, 0), at(-1, 5, 3), at(2, 0, 0)] {
        let next =
            c.s.edits_since(&me, w, ch, 0)
                .await
                .map_err(|e| e.to_string())?
                .next_seq;
        c.s.append_edits(c.req(), &me, w, ch, next, vec![EditRecord([7; 16])])
            .await
            .map_err(|e| e.to_string())?;
    }
    c.s.put_snapshot(c.req(), &me, w, at(2, 0, 0), 1, "k".into())
        .await
        .map_err(|e| e.to_string())?;
    let got = c.s.chunks(&me, w).await.map_err(|e| e.to_string())?;
    ensure!(got == vec![at(-1, 5, 3), at(2, 0, 0)], "chunks {got:?}");
    let srv = WorldAuth::Server(c.h.sign(ServerRole::World, &signing::chunks(w)));
    ensure!(
        c.s.chunks(&srv, w).await.map_err(|e| e.to_string())? == got,
        "world server sees other chunks"
    );
    expect_err(
        c.s.chunks(&WorldAuth::Member(b), w).await,
        &[MetaError::Unauthorized, MetaError::NotFound],
        "a non-member lists chunks",
    )?;
    Ok(())
}

/// Polls a stream without a runtime: deltas a store pushes during a call
/// must be ready when the call returns.
fn ready<T>(s: &mut BoxStream<'static, T>) -> Vec<T> {
    let mut cx = Context::from_waker(Waker::noop());
    let mut out = vec![];
    while let Poll::Ready(Some(x)) = s.as_mut().poll_next(&mut cx) {
        out.push(x);
    }
    out
}

async fn inventory_subscription(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("watcher").await?;
    let mut sub = c.s.subscribe_inventory(&a).map_err(|e| e.to_string())?;
    let forged = Session {
        account: a.account,
        token: !a.token,
    };
    ensure!(
        c.s.subscribe_inventory(&forged).is_err(),
        "forged subscription accepted"
    );
    c.h.settle().await;
    ready(&mut sub); // the initial rows, on a store that sends them
    c.grant(a.account, keys::SRC_MATERIALS).await?;
    c.h.settle().await;
    let deltas = ready(&mut sub);
    ensure!(deltas.iter().any(|d| matches!(d, InventoryDelta::Material(m) if m.material == mat("mat.rubber") && m.amount == 200)), "no rubber delta in {deltas:?}");
    let b = c.player("other").await?;
    c.grant(b.account, keys::SRC_MATERIALS).await?;
    c.h.settle().await;
    ensure!(ready(&mut sub).is_empty(), "saw another account's change");
    Ok(())
}

/// FATE-61: a match report needs a running match on the reporting server,
/// for the match's activity and players, within `economy.ron`'s limits.
/// Then it rolls loot, moves mmr, damages parts and stores each player's
/// result, once.
async fn match_reports_follow_the_match(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("winner").await?;
    let b = c.player("runner_up").await?;
    let outsider = c.player("outsider").await?;
    let (car_a, car_b) = (c.pickup(&a).await?, c.pickup(&b).await?);
    let tyre = car_a.fitted[0].1;
    let condition = |inv: &Inventory| inv.items.iter().find(|i| i.id == tyre).map(|i| i.condition);
    let worn = condition(&c.inv(&a).await?).ok_or("no tyre")?;
    let act = ActivityId::of(&format!("activity.report_{}", c.h.run_nonce()));
    let line = |s: &Session, car: &VehicleView, placement: u16| PlayerResult {
        vehicle: Some(car.id),
        role: "driver".into(),
        team: placement as u8 - 1,
        placement,
        ..PlayerResult::new(s.account, 200)
    };
    let mut first = line(&a, &car_a, 1);
    first.part_damage = vec![(tyre, 150)];
    let mut second = line(&b, &car_b, 2);
    second.wrecked = true;
    let report = MatchResultReport {
        match_id: c.req() as u64 ^ (c.h.run_nonce() << 32),
        activity: act,
        source: LootSourceId::of(keys::SRC_MATERIALS),
        origin: None,
        duration_s: 600,
        players: vec![first, second],
    };
    let sign = |r: &MatchResultReport| {
        c.h.sign(ServerRole::Activity, &signing::report_match_result(r))
    };
    expect_err(
        c.s.report_match_result(&sign(&report), report.clone())
            .await,
        &[MetaError::NotFound],
        "a report for a match nobody opened",
    )?;
    let unknown = ServerAuth {
        server_id: c.activity_server() + 1000,
        signature: sign(&report).signature,
    };
    expect_err(
        c.s.report_match_result(&unknown, report.clone()).await,
        &[MetaError::Unauthorized],
        "a report from an unknown server",
    )?;
    let ids = vec![a.account, b.account];
    c.h.open_match(
        report.match_id,
        act,
        c.activity_server() + 1000,
        ids.clone(),
    )
    .await;
    expect_err(
        c.s.report_match_result(&sign(&report), report.clone())
            .await,
        &[MetaError::Unauthorized],
        "a report from a server the match is not on",
    )?;
    c.open(&report).await;
    // Signed, and still refused: what a compromised or buggy server claims.
    let rules = &c.h.rules().economy.matches;
    let mut cheats = vec![];
    let mut r = report.clone();
    r.activity = ActivityId::of("activity.other");
    cheats.push(("another activity", r));
    let mut r = report.clone();
    r.players[1].account = outsider.account;
    r.players[1].vehicle = None;
    cheats.push(("a player not in the match", r));
    let mut r = report.clone();
    r.players[0].contribution = rules.max_contribution + 1;
    cheats.push(("a contribution over the cap", r));
    let mut r = report.clone();
    r.players[1] = r.players[0].clone();
    cheats.push(("a player twice", r));
    let mut r = report.clone();
    r.duration_s = rules.max_duration_s + 1;
    cheats.push(("a match longer than allowed", r));
    let mut r = report.clone();
    r.players[0].vehicle = Some(car_b.id);
    cheats.push(("another player's vehicle", r));
    for (what, bad) in cheats {
        expect_err(
            c.s.report_match_result(&sign(&bad), bad).await,
            &[MetaError::Implausible],
            what,
        )?;
    }
    let got =
        c.s.report_match_result(&sign(&report), report.clone())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(got.len() == 2, "{} receipts", got.len());
    let mine =
        c.s.match_result(&a, report.match_id)
            .await
            .map_err(|e| e.to_string())?;
    let theirs =
        c.s.match_result(&b, report.match_id)
            .await
            .map_err(|e| e.to_string())?;
    let start = c.h.rules().file.mmr_start;
    ensure!(
        (
            mine.mmr_before,
            mine.mmr_after,
            theirs.mmr_before,
            theirs.mmr_after
        ) == (start, start + 12, start, start - 12),
        "mmr {} -> {}, {} -> {}",
        mine.mmr_before,
        mine.mmr_after,
        theirs.mmr_before,
        theirs.mmr_after
    );
    ensure!(
        mine.line == report.players[0] && mine.receipt == got[0],
        "the stored result is not the report's"
    );
    ensure!(
        condition(&c.inv(&a).await?) == Some(worn.saturating_sub(150)),
        "the tyre's condition did not drop by its damage"
    );
    // economy.ron lists no activity whose wrecks persist, so a wreck costs
    // condition only (FATE-62's flag waits for the owner).
    let car = c.pickup(&b).await?;
    ensure!(
        car.id == car_b.id,
        "a wreck outside persist_wrecks was permanent"
    );
    expect_err(
        c.s.match_result(&outsider, report.match_id).await,
        &[MetaError::NotFound],
        "someone else's result",
    )?;
    let again =
        c.s.report_match_result(&sign(&report), report.clone())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(again == got, "a repeated report changed its receipts");
    ensure!(
        condition(&c.inv(&a).await?) == Some(worn.saturating_sub(150)),
        "a repeated report damaged the tyre again"
    );
    let mut other = report.clone();
    other.players[0].contribution = 300;
    expect_err(
        c.s.report_match_result(&sign(&other), other).await,
        &[MetaError::Conflict],
        "another report for a reported match",
    )?;
    Ok(())
}

/// FATE-60 into FATE-61: queue, claim, register on an activity server,
/// report, close. The report frees nobody's queue by itself; closing does,
/// and a reported match cannot go back to the queue.
async fn a_match_through_the_queue(c: &Ctx<'_>) -> Result<(), String> {
    let e = |e: MetaError| e.to_string();
    let act = ActivityId::of(&format!("activity.queue_report_{}", c.h.run_nonce()));
    let orch = |msg: Vec<u8>| c.h.sign(ServerRole::Orchestrator, &msg);
    let mut players = vec![];
    for name in ["q1", "q2"] {
        let s = c.player(name).await?;
        let car = c.pickup(&s).await?.id;
        c.s.enqueue(c.req(), &s, act, car).await.map_err(e)?;
        players.push((s, car));
    }
    let req = c.req();
    let m =
        c.s.claim_match(req, &orch(signing::claim_match(req, act, 2, 2)), act, 2, 2)
            .await
            .map_err(e)?;
    let id = m.match_id;
    let line = |(s, car): &(Session, VehicleId), placement| PlayerResult {
        vehicle: Some(*car),
        placement,
        ..PlayerResult::new(s.account, 100)
    };
    let report = MatchResultReport {
        match_id: id,
        activity: act,
        source: LootSourceId::of(keys::SRC_MATERIALS),
        origin: None,
        duration_s: 300,
        players: vec![line(&players[0], 1), line(&players[1], 2)],
    };
    let auth =
        c.h.sign(ServerRole::Activity, &signing::report_match_result(&report));
    expect_err(
        c.s.report_match_result(&auth, report.clone()).await,
        &[MetaError::Unauthorized],
        "a report before any server registered",
    )?;
    let server = c.activity_server();
    let addr = "127.0.0.1:7100".to_string();
    let tokens: Vec<_> = m.players.iter().map(|p| (p.account, vec![1])).collect();
    c.s.register_instance(
        &orch(signing::register_instance(id, server, &addr, &tokens)),
        id,
        server,
        addr,
        tokens,
    )
    .await
    .map_err(e)?;
    c.s.report_match_result(&auth, report).await.map_err(e)?;
    let (first, car) = &players[0];
    ensure!(
        matches!(c.s.ticket(first).await.map_err(e)?, TicketStatus::Ready { match_id, .. } if match_id == id),
        "a reported match no longer shows as ready"
    );
    expect_err(
        c.s.close_match(&orch(signing::close_match(id, true)), id, true)
            .await,
        &[MetaError::Conflict],
        "requeue the players of a reported match",
    )?;
    c.s.close_match(&orch(signing::close_match(id, false)), id, false)
        .await
        .map_err(e)?;
    ensure!(
        c.s.ticket(first).await.map_err(e)? == TicketStatus::None,
        "still seated after the close"
    );
    c.s.enqueue(c.req(), first, act, *car).await.map_err(e)?;
    c.s.dequeue(c.req(), first).await.map_err(e)?;
    Ok(())
}

/// FATE-99: display names follow `meta.ron`'s rules, and a link joins an
/// identity provider's account to ours, so its credential signs in to the
/// same account anywhere (recovery on a second device).
async fn display_names_and_account_links(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("namer").await?;
    for bad in [
        "ab",
        "a name far too long to fit",
        " spaced",
        "two  spaces",
        "bad*char",
    ] {
        expect_err(
            c.s.set_display_name(c.req(), &a, bad.into()).await,
            &[MetaError::Implausible],
            &format!("display name {bad:?}"),
        )?;
    }
    c.s.set_display_name(c.req(), &a, "Road Warden".into())
        .await
        .map_err(|e| e.to_string())?;
    let view = c.s.account(&a).await.map_err(|e| e.to_string())?;
    ensure!(view.display_name == "Road Warden", "name not set: {view:?}");

    let n = c.h.run_nonce();
    let Some(cred) = c.h.oidc(&format!("linker-{n}")) else {
        return Ok(());
    };
    let secret = |k: u8| {
        let mut s = (u128::from(n) << 8 | u128::from(k)).to_le_bytes();
        s[15] = 0xf9;
        s
    };
    expect_err(
        c.s.link(cred.clone(), secret(1)).await,
        &[MetaError::NotFound],
        "a link with a secret nobody began",
    )?;
    c.s.begin_link(&a, secret(1))
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.begin_link(&a, [0; 16]).await,
        &[MetaError::Implausible],
        "an all-zero secret",
    )?;
    let linked =
        c.s.link(cred.clone(), secret(1))
            .await
            .map_err(|e| e.to_string())?;
    ensure!(linked.account == a.account, "linked to another account");
    expect_err(
        c.s.link(cred.clone(), secret(1)).await,
        &[MetaError::NotFound],
        "a secret used twice",
    )?;
    // A second device: the provider's credential alone finds the account.
    let again = c.s.sign_in(cred).await.map_err(|e| e.to_string())?;
    ensure!(
        again.account == a.account,
        "the provider's sign-in made a new account"
    );
    let inv = c.inv(&again).await?;
    ensure!(
        inv.items.len() == c.inv(&a).await?.items.len(),
        "the second device sees another inventory"
    );
    // A provider account with its own game account cannot be moved.
    let other = c.h.oidc(&format!("owner-{n}")).ok_or("no provider")?;
    c.s.sign_in(other.clone())
        .await
        .map_err(|e| e.to_string())?;
    let b = c.player("second").await?;
    c.s.begin_link(&b, secret(2))
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.link(other, secret(2)).await,
        &[MetaError::Conflict],
        "linking a provider account that has its own game account",
    )?;
    Ok(())
}

async fn matchmaking_queue(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("queuer").await?;
    let car = c.pickup(&a).await?;
    let act = ActivityId::of("activity.test");
    let t =
        c.s.enqueue(c.req(), &a, act, car.id)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(t.vehicle == car.id && t.activity == act, "ticket {t:?}");
    expect_err(
        c.s.enqueue(c.req(), &a, act, car.id).await,
        &[MetaError::Conflict],
        "queue twice",
    )?;
    c.s.dequeue(c.req(), &a).await.map_err(|e| e.to_string())?;
    expect_err(
        c.s.dequeue(c.req(), &a).await,
        &[MetaError::NotFound],
        "dequeue when not queued",
    )?;
    Ok(())
}

/// Queue, claim, ready, close: the orchestrator's calls (FATE-60).
async fn matchmaking_matches(c: &Ctx<'_>) -> Result<(), String> {
    let e = |e: MetaError| e.to_string();
    // An activity of this run's own, since a persistent backend keeps the
    // queue of earlier ones.
    let act = ActivityId::of(&format!("activity.match_{}", c.h.run_nonce()));
    let orch = |msg: Vec<u8>| c.h.sign(ServerRole::Orchestrator, &msg);
    let mut players = vec![];
    for name in ["m1", "m2", "m3"] {
        let s = c.player(name).await?;
        let car = c.pickup(&s).await?.id;
        c.s.enqueue(c.req(), &s, act, car).await.map_err(e)?;
        players.push((s, car));
        c.h.advance_secs(10).await;
    }
    let depths =
        c.s.queue_depths(&orch(signing::queue_depths()))
            .await
            .map_err(e)?;
    let d = depths
        .iter()
        .find(|d| d.activity == act)
        .ok_or("no depth")?;
    ensure!(d.waiting == 3 && d.oldest_ms >= 30_000, "depth {d:?}");
    let forged = c.h.sign(ServerRole::Activity, &signing::queue_depths());
    expect_err(
        c.s.queue_depths(&forged).await,
        &[MetaError::Unauthorized],
        "an activity server reads the queue",
    )?;

    // The two who waited longest, one per team.
    let req = c.req();
    let auth = orch(signing::claim_match(req, act, 2, 2));
    let m = c.s.claim_match(req, &auth, act, 2, 2).await.map_err(e)?;
    let got: Vec<_> = m.players.iter().map(|p| (p.account, p.team)).collect();
    ensure!(
        got == [(players[0].0.account, 0), (players[1].0.account, 1)],
        "claimed {got:?}"
    );
    // The claim carries each vehicle as its owner sees it, with every
    // fitted item.
    for (p, (s, car)) in m.players.iter().zip(&players) {
        let b = p.brought.as_ref().ok_or("no vehicle in the claim")?;
        let garage = c.s.garage(s).await.map_err(e)?;
        ensure!(
            garage.iter().any(|v| v.id == *car && *v == b.vehicle),
            "another vehicle than {car}: {:?}",
            b.vehicle
        );
        let mut items: Vec<_> = b.items.iter().map(|i| i.id).collect();
        let mut fitted: Vec<_> = b.vehicle.fitted.iter().map(|f| f.1).collect();
        items.sort_unstable();
        fitted.sort_unstable();
        ensure!(
            !items.is_empty() && items == fitted,
            "items {items:?}, fitted {fitted:?}"
        );
    }
    let again = c.s.claim_match(req, &auth, act, 2, 2).await.map_err(e)?;
    ensure!(again == m, "a repeated claim made another match");
    let (first, car) = &players[0];
    let id = m.match_id;
    ensure!(
        c.s.ticket(first).await.map_err(e)? == TicketStatus::Starting { match_id: id },
        "not starting"
    );
    expect_err(
        c.s.enqueue(c.req(), first, act, *car).await,
        &[MetaError::Conflict],
        "queue during a match",
    )?;
    expect_err(
        c.s.release_vehicle(c.req(), first).await,
        &[MetaError::Conflict],
        "release the vehicle during a match",
    )?;

    // The server never came up: back to the front of the queue.
    let auth = orch(signing::close_match(id, true));
    c.s.close_match(&auth, id, true).await.map_err(e)?;
    let TicketStatus::Queued { waited_ms, .. } = c.s.ticket(first).await.map_err(e)? else {
        return Err("not back in the queue".into());
    };
    ensure!(
        waited_ms >= 30_000,
        "the wait started again: {waited_ms} ms"
    );

    let first_id = id;

    // Everyone this time, and the server comes up.
    let req = c.req();
    let auth = orch(signing::claim_match(req, act, 30, 0));
    let m = c.s.claim_match(req, &auth, act, 30, 0).await.map_err(e)?;
    let id = m.match_id;
    ensure!(
        m.players.len() == 3 && m.players[0].account == first.account,
        "claimed {m:?}"
    );
    let addr = "127.0.0.1:7000".to_string();
    let tokens: Vec<_> = m
        .players
        .iter()
        .map(|p| (p.account, vec![p.team, 7]))
        .collect();
    let short = tokens[1..].to_vec();
    let server = c.activity_server();
    let auth = orch(signing::register_instance(id, server, &addr, &short));
    expect_err(
        c.s.register_instance(&auth, id, server, addr.clone(), short)
            .await,
        &[MetaError::Conflict],
        "a player without a token",
    )?;
    let auth = orch(signing::register_instance(id, server, &addr, &tokens));
    for _ in 0..2 {
        c.s.register_instance(&auth, id, server, addr.clone(), tokens.clone())
            .await
            .map_err(e)?;
    }
    let ready = TicketStatus::Ready {
        match_id: id,
        addr,
        token: vec![0, 7],
    };
    ensure!(c.s.ticket(first).await.map_err(e)? == ready, "not ready");
    let auth = orch(signing::close_match(id, true));
    expect_err(
        c.s.close_match(&auth, id, true).await,
        &[MetaError::Conflict],
        "requeue a running match",
    )?;

    let auth = orch(signing::open_matches());
    let open = c.s.open_matches(&auth).await.map_err(e)?;
    ensure!(
        open.contains(&(id, MatchState::Running)) && open.iter().all(|o| o.0 != first_id),
        "open matches {open:?}"
    );

    // Over: the vehicle is free, and the player can queue again.
    let auth = orch(signing::close_match(id, false));
    for _ in 0..2 {
        c.s.close_match(&auth, id, false).await.map_err(e)?;
    }
    ensure!(
        c.s.ticket(first).await.map_err(e)? == TicketStatus::None,
        "still in the match"
    );
    c.s.enqueue(c.req(), first, act, *car).await.map_err(e)?;
    c.s.dequeue(c.req(), first).await.map_err(e)?;
    let req = c.req();
    let auth = orch(signing::claim_match(req, act, 30, 0));
    expect_err(
        c.s.claim_match(req, &auth, act, 30, 0).await,
        &[MetaError::NotFound],
        "claim an empty queue",
    )?;
    Ok(())
}

/// A captured call replayed later changes nothing; the same request id (or
/// match id) with different contents is refused, even when validly signed.
async fn replays_do_nothing_new(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("replayer").await?;
    let count = |inv: &Inventory| inv.items.len();
    // A signed match report, replayed.
    let report = MatchResultReport {
        match_id: c.req() as u64 ^ (c.h.run_nonce() << 32),
        activity: ActivityId::of("activity.test"),
        source: LootSourceId::of(keys::SRC_RARE_TIRES),
        origin: None,
        duration_s: 60,
        players: vec![PlayerResult::new(a.account, 10)],
    };
    c.open(&report).await;
    let auth =
        c.h.sign(ServerRole::Activity, &signing::report_match_result(&report));
    let first =
        c.s.report_match_result(&auth, report.clone())
            .await
            .map_err(|e| e.to_string())?;
    let after = count(&c.inv(&a).await?);
    c.h.advance_secs(3600).await;
    let again =
        c.s.report_match_result(&auth, report.clone())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        again == first && count(&c.inv(&a).await?) == after,
        "a replayed report granted again"
    );
    let mut bigger = report.clone();
    bigger.players[0].contribution = 5000;
    let auth2 =
        c.h.sign(ServerRole::Activity, &signing::report_match_result(&bigger));
    expect_err(
        c.s.report_match_result(&auth2, bigger).await,
        &[MetaError::Conflict],
        "a signed report reusing a match id",
    )?;
    ensure!(
        count(&c.inv(&a).await?) == after,
        "a reused match id granted items"
    );
    // A signed wreck, replayed and then reused with other damage.
    let car = c.pickup(&a).await?;
    let tyre = car.fitted[0].1;
    // The starter tyres start worn (data/meta.ron `fitted_condition`).
    let was = c
        .inv(&a)
        .await?
        .items
        .iter()
        .find(|i| i.id == tyre)
        .map_or(1000, |i| i.condition);
    let r = c.req();
    let dmg = vec![(tyre, 100u16)];
    let wauth = WreckAuthority::Server(c.h.sign(
        ServerRole::Activity,
        &signing::record_wreck(r, car.id, &dmg),
    ));
    c.s.record_wreck(r, &wauth, car.id, dmg.clone())
        .await
        .map_err(|e| e.to_string())?;
    c.s.record_wreck(r, &wauth, car.id, dmg)
        .await
        .map_err(|e| format!("replayed wreck: {e}"))?;
    let worse = vec![(tyre, 1000u16)];
    let wauth2 = WreckAuthority::Server(c.h.sign(
        ServerRole::Activity,
        &signing::record_wreck(r, car.id, &worse),
    ));
    expect_err(
        c.s.record_wreck(r, &wauth2, car.id, worse).await,
        &[MetaError::Conflict],
        "a signed wreck reusing a request id",
    )?;
    let back =
        c.s.break_down(c.req(), &a, car.id)
            .await
            .map_err(|e| e.to_string())?;
    let t = back
        .items
        .iter()
        .find(|i| i.id == tyre)
        .ok_or("tyre missing")?;
    ensure!(
        t.condition == was.saturating_sub(100u16.max(c.h.rules().file.min_wreck_damage)),
        "the reused wreck changed the damage: {}",
        t.condition
    );
    // Signed world edits, replayed and reused with other edits.
    let w =
        c.s.create_world(
            c.req(),
            &a,
            1,
            WorldSettings {
                kind: WorldKind::PlayerWorld,
                settings_ron: "()".into(),
                gen_version: 1,
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let ch = ChunkCoord { x: 0, y: 0, z: 0 };
    let r = c.req();
    let ops = vec![EditRecord([1; 16])];
    let srv =
        WorldAuth::Server(c.h.sign(ServerRole::World, &signing::append_edits(r, w, ch, 0, &ops)));
    ensure!(
        c.s.append_edits(r, &srv, w, ch, 0, ops.clone())
            .await
            .map_err(|e| e.to_string())?
            == 1,
        "append"
    );
    ensure!(
        c.s.append_edits(r, &srv, w, ch, 0, ops)
            .await
            .map_err(|e| e.to_string())?
            == 1,
        "replayed append moved the log"
    );
    let other = vec![EditRecord([2; 16])];
    let srv2 = WorldAuth::Server(c.h.sign(
        ServerRole::World,
        &signing::append_edits(r, w, ch, 0, &other),
    ));
    expect_err(
        c.s.append_edits(r, &srv2, w, ch, 0, other).await,
        &[MetaError::Conflict],
        "signed edits reusing a request id",
    )?;
    let log =
        c.s.edits_since(&WorldAuth::Member(a), w, ch, 0)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        log.edits == vec![(0, EditRecord([1; 16]))],
        "log {:?}",
        log.edits
    );
    // A player call reusing its id with other arguments.
    let g2 = c.s.garage(&a).await.map_err(|e| e.to_string())?;
    let any = g2.iter().find(|v| !v.loaner).ok_or("no vehicle")?.id;
    let r = c.req();
    c.s.rename_vehicle(r, &a, any, "One".into())
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.rename_vehicle(r, &a, any, "Two".into()).await,
        &[MetaError::Conflict],
        "a request id reused with another name",
    )?;
    Ok(())
}

async fn assemble_select_release(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("assembler").await?;
    c.grant(a.account, keys::SRC_COMMON_TIRES).await?;
    c.grant(a.account, keys::SRC_FRAME).await?;
    let inv = c.inv(&a).await?;
    let first = c.pickup(&a).await?;
    let frame = inv
        .items
        .iter()
        .find(|i| i.archetype == ArchetypeId::of(keys::PICKUP_FRAME) && i.id != first.frame_item)
        .ok_or("no loose frame")?
        .id;
    let t: Vec<_> = inv
        .items
        .iter()
        .filter(|i| i.archetype == ArchetypeId::of(keys::TIRE) && i.equipped_on.is_none())
        .map(|i| i.id)
        .collect();
    ensure!(t.len() >= 4, "{} loose tyres", t.len());
    let wheels = |ids: &[ItemId]| -> Vec<(MountSlot, ItemId)> {
        ids.iter()
            .enumerate()
            .map(|(k, id)| (slot(k), *id))
            .collect()
    };
    let deny = [MetaError::Conflict];
    expect_err(
        c.s.assemble(c.req(), &a, frame, vec![(slot(4), t[0])], "X".into())
            .await,
        &deny,
        "a tyre on an armour mount",
    )?;
    expect_err(
        c.s.assemble(
            c.req(),
            &a,
            frame,
            vec![(slot(0), t[0]), (slot(0), t[1])],
            "X".into(),
        )
        .await,
        &deny,
        "two parts on one mount",
    )?;
    expect_err(
        c.s.assemble(
            c.req(),
            &a,
            frame,
            vec![(slot(0), first.fitted[0].1)],
            "X".into(),
        )
        .await,
        &deny,
        "a part fitted elsewhere",
    )?;
    expect_err(
        c.s.assemble(c.req(), &a, first.frame_item, wheels(&t[..4]), "X".into())
            .await,
        &deny,
        "a frame already in use",
    )?;
    expect_err(
        c.s.assemble(c.req(), &a, frame, wheels(&t[..2]), "X".into())
            .await,
        &deny,
        "two needed tyre mounts left empty",
    )?;
    let r = c.req();
    let v =
        c.s.assemble(r, &a, frame, wheels(&t[..4]), "Second".into())
            .await
            .map_err(|e| e.to_string())?;
    let again =
        c.s.assemble(r, &a, frame, wheels(&t[..4]), "Second".into())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(again == v, "repeat assemble made another vehicle");
    expect_err(
        c.s.assemble(r, &a, frame, wheels(&t[..4]), "Other".into())
            .await,
        &deny,
        "assemble reusing its id with another name",
    )?;
    let garage = c.s.garage(&a).await.map_err(|e| e.to_string())?;
    let built = garage
        .iter()
        .find(|g| g.id == v)
        .ok_or("new vehicle missing")?;
    ensure!(
        built.frame_item == frame && built.fitted.len() == 4,
        "built {built:?}"
    );
    ensure!(
        garage.iter().filter(|g| !g.loaner).count() == 2,
        "garage {garage:?}"
    );
    c.grant(a.account, keys::SRC_RARE_TIRES).await?;
    let spare = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.rarity == Rarity::Rare)
        .ok_or("no spare")?
        .id;
    c.s.select_vehicle(c.req(), &a, v)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        c.s.account(&a).await.map_err(|e| e.to_string())?.selected == Some(v),
        "selection not stored"
    );
    expect_err(
        c.s.equip(c.req(), &a, v, slot(0), spare).await,
        &[MetaError::Locked],
        "refit a vehicle locked for a run",
    )?;
    expect_err(
        c.s.select_vehicle(c.req(), &a, first.id).await,
        &deny,
        "a second run lock",
    )?;
    expect_err(
        c.s.enqueue(c.req(), &a, ActivityId::of("activity.test"), first.id)
            .await,
        &deny,
        "queue with another vehicle while locked",
    )?;
    c.s.release_vehicle(c.req(), &a)
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.release_vehicle(c.req(), &a).await,
        &[MetaError::NotFound],
        "release twice",
    )?;
    c.s.equip(c.req(), &a, v, slot(0), spare)
        .await
        .map_err(|e| format!("refit after release: {e}"))?;
    let tk =
        c.s.enqueue(c.req(), &a, ActivityId::of("activity.test"), first.id)
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        c.s.account(&a).await.map_err(|e| e.to_string())?.selected == Some(tk.vehicle),
        "queueing did not take the run lock"
    );
    c.s.dequeue(c.req(), &a).await.map_err(|e| e.to_string())?;
    ensure!(
        c.s.account(&a)
            .await
            .map_err(|e| e.to_string())?
            .selected
            .is_none(),
        "dequeue kept the run lock"
    );
    Ok(())
}

/// The store keeps the pity counter per account and activity: dry runs
/// count up, a Legendary resets it, and another activity has its own.
async fn pity_counts_dry_runs_per_activity(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("unlucky").await?;
    let run = |activity: &'static str| {
        let report = MatchResultReport {
            match_id: c.req() as u64 ^ (c.h.run_nonce() << 32),
            activity: ActivityId::of(activity),
            source: LootSourceId::of(keys::SRC_PITY),
            origin: None,
            duration_s: 60,
            players: vec![PlayerResult::new(a.account, 1)],
        };
        let auth =
            c.h.sign(ServerRole::Activity, &signing::report_match_result(&report));
        async move {
            c.open(&report).await;
            let r =
                c.s.report_match_result(&auth, report)
                    .await
                    .map_err(|e| e.to_string())?;
            Ok::<Rarity, String>(r[0].items.first().ok_or("no drop")?.rarity)
        }
    };
    let mut got = vec![];
    for _ in 0..5 {
        got.push(run("activity.pity_a").await?);
    }
    use Rarity::{Common as C, Legendary as L};
    ensure!(got == vec![C, C, C, L, C], "pity sequence {got:?}");
    ensure!(
        run("activity.pity_b").await? == C,
        "pity leaked across activities"
    );
    Ok(())
}

async fn refine_needs_the_station(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("refiner").await?;
    let recipe = || keys::REFINE.to_string();
    expect_err(
        c.s.refine(c.req(), &a, recipe()).await,
        &[MetaError::Locked],
        "refine without a smelter",
    )?;
    expect_err(
        c.s.refine(c.req(), &a, "refine.nothing".into()).await,
        &[MetaError::NotFound],
        "an unknown recipe",
    )?;
    c.s.contribute(
        c.req(),
        &a,
        ProjectId::of(keys::SMELTER_PROJECT),
        vec![(mat("mat.scrap_steel"), 40)],
    )
    .await
    .map_err(|e| e.to_string())?;
    let p =
        c.s.project_progress(&a, ProjectId::of(keys::SMELTER_PROJECT))
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        p.done && p.materials_in == vec![(mat("mat.scrap_steel"), 40)],
        "project_progress {p:?}"
    );
    expect_err(
        c.s.project_progress(&a, ProjectId::of("project.none"))
            .await,
        &[MetaError::NotFound],
        "an unknown project",
    )?;
    let scrap = c.amount(&a, "mat.scrap_steel").await?;
    ensure!(scrap == 10, "scrap after the project: {scrap}");
    let r = c.req();
    let got =
        c.s.refine(r, &a, recipe())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(got == vec![(mat(keys::MAT_UNCOMMON), 3)], "refined {got:?}");
    let again =
        c.s.refine(r, &a, recipe())
            .await
            .map_err(|e| e.to_string())?;
    ensure!(
        again == got && c.amount(&a, keys::MAT_UNCOMMON).await? == 3,
        "a repeat refined twice"
    );
    expect_err(
        c.s.refine(c.req(), &a, recipe()).await,
        &[MetaError::InsufficientMaterials],
        "refine with no scrap left",
    )?;
    ensure!(
        c.amount(&a, "mat.scrap_steel").await? == 0,
        "scrap not spent"
    );
    Ok(())
}

async fn rate_limited_per_account(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("spammer").await?;
    let car = c.pickup(&a).await?;
    let burst = c.h.rules().economy.rate_limit_burst;
    let mut ok = 0u32;
    let mut limited = false;
    for k in 0..burst + 10 {
        match c
            .s
            .rename_vehicle(c.req(), &a, car.id, format!("Spam {k}"))
            .await
        {
            Ok(()) => ok += 1,
            Err(MetaError::CapExceeded) => {
                limited = true;
                break;
            }
            Err(e) => return Err(format!("rename {k}: {e}")),
        }
    }
    ensure!(limited, "{ok} calls in a burst and no rate limit");
    ensure!(
        ok >= burst && ok <= burst + 5,
        "{ok} calls before the limit (burst {burst})"
    );
    let other = c.player("bystander").await?;
    let car2 = c.pickup(&other).await?;
    c.s.rename_vehicle(c.req(), &other, car2.id, "Fine".into())
        .await
        .map_err(|e| format!("the limit leaked to another account: {e}"))?;
    c.h.advance_secs(3).await;
    c.s.rename_vehicle(c.req(), &a, car.id, "Later".into())
        .await
        .map_err(|e| format!("after the bucket refilled: {e}"))?;
    Ok(())
}

async fn revert_restores_balances(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("reverted").await?;
    c.grant(a.account, keys::SRC_COMMON_TIRES).await?;
    let admin = c.h.admin();
    let before = c.inv(&a).await?;
    let report = MatchResultReport {
        match_id: c.req() as u64 ^ (c.h.run_nonce() << 32),
        activity: ActivityId::of("activity.test"),
        source: LootSourceId::of(keys::SRC_MATERIALS),
        origin: None,
        duration_s: 60,
        players: vec![PlayerResult::new(a.account, 1)],
    };
    c.open(&report).await;
    let auth =
        c.h.sign(ServerRole::Activity, &signing::report_match_result(&report));
    c.s.report_match_result(&auth, report.clone())
        .await
        .map_err(|e| e.to_string())?;
    let report2 = MatchResultReport {
        // Its own id: `match_id ^ 1` could be an earlier grant's.
        match_id: c.req() as u64 ^ (c.h.run_nonce() << 32),
        source: LootSourceId::of(keys::SRC_RARE_TIRES),
        ..report.clone()
    };
    c.open(&report2).await;
    let auth2 = c.h.sign(
        ServerRole::Activity,
        &signing::report_match_result(&report2),
    );
    c.s.report_match_result(&auth2, report2.clone())
        .await
        .map_err(|e| e.to_string())?;
    let rows = admin
        .revert(engine::internal_req(4, report.match_id))
        .await
        .map_err(|e| format!("revert materials: {e}"))?;
    ensure!(!rows.is_empty(), "revert wrote no rows");
    admin
        .revert(engine::internal_req(4, report2.match_id))
        .await
        .map_err(|e| format!("revert items: {e}"))?;
    let after = c.inv(&a).await?;
    ensure!(
        after.materials == before.materials,
        "materials after revert {:?} != {:?}",
        after.materials,
        before.materials
    );
    ensure!(
        after.items.len() == before.items.len(),
        "items after revert: {} != {}",
        after.items.len(),
        before.items.len()
    );
    let again = admin
        .revert(engine::internal_req(4, report.match_id))
        .await
        .map_err(|e| e.to_string())?;
    ensure!(again == rows, "a repeated revert wrote again");
    ensure!(
        c.inv(&a).await?.materials == before.materials,
        "a repeated revert changed balances"
    );
    expect_err(
        admin.revert(engine::internal_req(4, 0xdead_beef)).await,
        &[MetaError::NotFound],
        "revert of an unknown request",
    )?;
    // A dismantle destroyed an item, which a revert cannot bring back.
    let car = c.pickup(&a).await?;
    let loose = c
        .inv(&a)
        .await?
        .items
        .into_iter()
        .find(|i| i.equipped_on.is_none() && i.id != car.frame_item)
        .ok_or("no loose")?;
    let r = c.req();
    c.s.dismantle(r, &a, loose.id)
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        admin.revert(r).await,
        &[MetaError::Conflict],
        "revert of a dismantle",
    )?;
    let audit = admin
        .audit(Some(a.account), 0)
        .await
        .map_err(|e| e.to_string())?;
    ensure!(
        audit.iter().any(|r| r.note == "revert"),
        "the audit has no revert rows"
    );
    ensure!(
        audit.iter().all(|r| r.owner == a.account),
        "audit for one account returned another's rows"
    );
    Ok(())
}

async fn dupe_double_spends_refused(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("doubler").await?;
    c.grant(a.account, keys::SRC_COMMON_TIRES).await?;
    c.grant(a.account, keys::SRC_RARE_TIRES).await?;
    c.grant(a.account, keys::SRC_FRAME).await?;
    let car = c.pickup(&a).await?;
    let inv = c.inv(&a).await?;
    let rare: Vec<_> = inv
        .items
        .iter()
        .filter(|i| i.rarity == Rarity::Rare)
        .map(|i| i.id)
        .collect();
    // The same item dismantled twice under two request ids.
    let first =
        c.s.dismantle(c.req(), &a, rare[0])
            .await
            .map_err(|e| e.to_string())?;
    expect_err(
        c.s.dismantle(c.req(), &a, rare[0]).await,
        &[MetaError::NotFound],
        "dismantle an item twice",
    )?;
    ensure!(
        first.pattern.dismantle_count == 1,
        "count {}",
        first.pattern.dismantle_count
    );
    // The same item fitted to two vehicles.
    let frame = inv
        .items
        .iter()
        .find(|i| i.archetype == ArchetypeId::of(keys::PICKUP_FRAME) && i.id != car.frame_item)
        .ok_or("no frame")?
        .id;
    let loose: Vec<_> = inv
        .items
        .iter()
        .filter(|i| {
            i.archetype == ArchetypeId::of(keys::TIRE)
                && i.equipped_on.is_none()
                && i.rarity == Rarity::Common
        })
        .map(|i| i.id)
        .collect();
    let wheels: Vec<_> = loose
        .iter()
        .take(4)
        .enumerate()
        .map(|(k, id)| (slot(k), *id))
        .collect();
    let second =
        c.s.assemble(c.req(), &a, frame, wheels, "Two".into())
            .await
            .map_err(|e| e.to_string())?;
    let fitted_on_first = car.fitted[0].1;
    expect_err(
        c.s.equip(c.req(), &a, second, slot(0), fitted_on_first)
            .await,
        &[MetaError::Conflict],
        "fit one tyre to two vehicles",
    )?;
    expect_err(
        c.s.equip(c.req(), &a, second, slot(1), rare[1])
            .await
            .and(c.s.equip(c.req(), &a, car.id, slot(1), rare[1]).await),
        &[MetaError::Conflict],
        "fit a rare tyre to both vehicles",
    )?;
    // A wreck broken down twice.
    c.s.record_wreck(c.req(), &WreckAuthority::Solo(a), second, vec![])
        .await
        .map_err(|e| e.to_string())?;
    c.s.break_down(c.req(), &a, second)
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.break_down(c.req(), &a, second).await,
        &[MetaError::Conflict],
        "break a wreck down twice",
    )?;
    // A solo claim resent under a new id with the same ticks.
    c.h.advance_secs(120).await;
    let claim = |req| SoloRewardClaim {
        request_id: req,
        start_tick: 0,
        end_tick: 60 * TICK_HZ,
        vehicle_class: VehicleClass::of(keys::EXCAVATOR),
        materials: vec![(mat("mat.iron_ore"), 100)],
        items: vec![],
    };
    c.s.claim_solo_rewards(&a, claim(c.req()))
        .await
        .map_err(|e| e.to_string())?;
    expect_err(
        c.s.claim_solo_rewards(&a, claim(c.req())).await,
        &[MetaError::Implausible],
        "the same ticks claimed twice",
    )?;
    ensure!(
        c.amount(&a, "mat.iron_ore").await? == 100,
        "ore claimed twice"
    );
    Ok(())
}

/// Polls two futures to completion together, on any executor.
async fn join2<A: Future, B: Future>(a: A, b: B) -> (A::Output, B::Output) {
    let mut a = Box::pin(a);
    let mut b = Box::pin(b);
    let (mut ra, mut rb) = (None, None);
    std::future::poll_fn(|cx| {
        if ra.is_none()
            && let Poll::Ready(x) = a.as_mut().poll(cx)
        {
            ra = Some(x);
        }
        if rb.is_none()
            && let Poll::Ready(x) = b.as_mut().poll(cx)
        {
            rb = Some(x);
        }
        if ra.is_some() && rb.is_some() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    (ra.expect("ready"), rb.expect("ready"))
}

async fn dupe_concurrent_repeats_apply_once(c: &Ctx<'_>) -> Result<(), String> {
    // Two sessions of one account (two connections on SpacetimeDB) send the
    // same request at once.
    let subject = format!("conformance-{}-{}-twin", c.h.run_nonce(), c.next());
    let cred = Credential::Dev {
        subject,
        display_name: "Twin".into(),
    };
    let s1 = c.s.sign_in(cred.clone()).await.map_err(|e| e.to_string())?;
    let s2 = c.s.sign_in(cred).await.map_err(|e| e.to_string())?;
    ensure!(s1.account == s2.account, "two sessions, two accounts");
    c.grant(s1.account, keys::SRC_MATERIALS).await?;
    let before = c.amount(&s1, "mat.rubber").await?;
    let req = CraftRequest {
        request_id: c.req(),
        archetype: ArchetypeId::of(keys::TIRE),
        rarity: Rarity::Common,
        perk_choices: vec![],
    };
    let (x, y) = join2(c.s.craft(&s1, req.clone()), c.s.craft(&s2, req)).await;
    let (x, y) = (x.map_err(|e| e.to_string())?, y.map_err(|e| e.to_string())?);
    ensure!(x == y, "the two sessions got different items: {x:?} {y:?}");
    let spent = before - c.amount(&s1, "mat.rubber").await?;
    ensure!(
        spent == 12,
        "the craft was paid {} times",
        spent as f64 / 12.0
    );
    let r = c.req();
    let car = c.pickup(&s1).await?;
    let (p, q) = join2(
        c.s.rename_vehicle(r, &s1, car.id, "Same".into()),
        c.s.rename_vehicle(r, &s2, car.id, "Same".into()),
    )
    .await;
    ensure!(p.is_ok() && q.is_ok(), "concurrent repeats: {p:?} {q:?}");
    Ok(())
}

async fn dupe_scan_is_clean(c: &Ctx<'_>) -> Result<(), String> {
    let v = c.h.admin().dupe_scan().await.map_err(|e| e.to_string())?;
    ensure!(
        v.is_empty(),
        "dupe scan after the suite: {} violations, first {:?}",
        v.len(),
        v.first()
    );
    Ok(())
}

async fn chips_and_lineage_follow_the_account(c: &Ctx<'_>) -> Result<(), String> {
    let a = c.player("alien").await?;
    let r = c.grant(a.account, keys::SRC_CHIPS).await?;
    ensure!(
        r.items.iter().all(|i| !i.chip_stats.is_empty()),
        "chip points not kept: {:?}",
        r.items
    );
    let cortex: Vec<_> = r
        .items
        .iter()
        .filter(|i| i.archetype == ArchetypeId::of(keys::CHIP_CORTEX))
        .map(|i| i.id)
        .collect();
    let heart = r
        .items
        .iter()
        .find(|i| i.archetype == ArchetypeId::of(keys::CHIP_HEART))
        .ok_or("no heart")?
        .id;
    expect_err(
        c.s.equip_chip(c.req(), &a, ChipSlot::Heart, cortex[0])
            .await,
        &[MetaError::Conflict],
        "a Cortex chip in the Heart slot",
    )?;
    let car = c.pickup(&a).await?;
    expect_err(
        c.s.equip(c.req(), &a, car.id, slot(4), cortex[0]).await,
        &[MetaError::Conflict, MetaError::NotFound],
        "a chip on a vehicle mount",
    )?;
    ensure!(
        c.s.equip_chip(c.req(), &a, ChipSlot::Cortex, cortex[0])
            .await
            .map_err(|e| e.to_string())?
            .is_none(),
        "an empty slot returned a chip"
    );
    c.s.equip_chip(c.req(), &a, ChipSlot::Heart, heart)
        .await
        .map_err(|e| e.to_string())?;
    let swapped =
        c.s.equip_chip(c.req(), &a, ChipSlot::Cortex, cortex[1])
            .await
            .map_err(|e| e.to_string())?;
    ensure!(swapped == Some(cortex[0]), "swap returned {swapped:?}");
    let acc = c.s.account(&a).await.map_err(|e| e.to_string())?;
    ensure!(
        acc.chips == vec![(ChipSlot::Cortex, cortex[1]), (ChipSlot::Heart, heart)],
        "chips {:?}",
        acc.chips
    );
    expect_err(
        c.s.dismantle(c.req(), &a, heart).await,
        &[MetaError::Locked],
        "dismantle a slotted chip",
    )?;
    ensure!(
        c.s.unequip_chip(c.req(), &a, ChipSlot::Heart)
            .await
            .map_err(|e| e.to_string())?
            == Some(heart),
        "unequip_chip"
    );
    // The lineage: chosen once, from the selectable ones.
    expect_err(
        c.s.select_lineage(c.req(), &a, LineageId::of("lineage.none"))
            .await,
        &[MetaError::NotFound],
        "an unknown lineage",
    )?;
    expect_err(
        c.s.select_lineage(c.req(), &a, LineageId::of(keys::FORGE))
            .await,
        &[MetaError::Locked],
        "a Phase 5 lineage",
    )?;
    let r = c.req();
    c.s.select_lineage(r, &a, LineageId::of(keys::CONDUIT))
        .await
        .map_err(|e| e.to_string())?;
    c.s.select_lineage(r, &a, LineageId::of(keys::CONDUIT))
        .await
        .map_err(|e| format!("repeat: {e}"))?;
    ensure!(
        c.s.account(&a).await.map_err(|e| e.to_string())?.lineage
            == Some(LineageId::of(keys::CONDUIT)),
        "lineage not stored"
    );
    // Chips and lineage stay with the account when it changes vehicle.
    c.grant(a.account, keys::SRC_FRAME).await?;
    let acc2 = c.s.account(&a).await.map_err(|e| e.to_string())?;
    ensure!(
        acc2.chips == vec![(ChipSlot::Cortex, cortex[1])],
        "chips moved: {:?}",
        acc2.chips
    );
    Ok(())
}
