//! World enemy area reference tables (FATE-128): the tiers, and each kind's
//! placement and behaviour, from `data/world_areas.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::world_areas::{AreaKind, AreasFile};
use fate_meta::Rarity;
use fate_meta::loot::{LootTableFile, RarityPick};

/// For the per-hour column: areas cleared in an hour of play (about ten
/// minutes each, with the drive between them). An illustration, not a rule.
const AREAS_PER_HOUR: f32 = 6.0;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// Every world area page.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let path = root.join("data/world_areas.ron");
    let text = std::fs::read_to_string(&path).map_err(|e| DocsGenError::Data {
        path: path.clone(),
        message: e.to_string(),
    })?;
    let f = AreasFile::parse(&text).map_err(|message| DocsGenError::Data { path, message })?;

    let mut tiers = String::from(BANNER);
    tiers.push_str("<!-- Source: data/world_areas.ron (tiers) -->\n\n");
    tiers.push_str("| Tier | Distance from the settlement | Drones per fill (nest / patrol / hot zone) | Wasps | Hit points |\n| --- | --- | --- | --- | --- |\n");
    let mut from = f.safe_radius_m;
    for (i, t) in f.tiers.iter().enumerate() {
        let to = t.to_m.min(f.max_radius_m);
        let c = |k| {
            let (lo, hi) = f.count(k, i);
            format!("{lo}–{hi}")
        };
        let _ = writeln!(
            tiers,
            "| {} | {from:.0}–{to:.0} m | {} / {} / {} | {:.0} % | ×{} |",
            t.name,
            c(AreaKind::Nest),
            c(AreaKind::Patrol),
            c(AreaKind::Hot),
            t.wasp_share * 100.0,
            t.hp_mult
        );
        from = to;
        if to >= f.max_radius_m {
            break;
        }
    }

    let mut kinds = String::from(BANNER);
    kinds.push_str("<!-- Source: data/world_areas.ron (grid_kinds, hot) -->\n\n");
    kinds.push_str("| Kind | Placed | Spacing | Aggro radius | Leash | Respawn | Count scale |\n| --- | --- | --- | --- | --- | --- | --- |\n");
    for k in &f.grid_kinds {
        let r = k.rules;
        let _ = writeln!(
            kinds,
            "| {} | {:.0} % of plains sites, {:.0} % of others; slope under {} | {} m | {} m | {} m | {} s | ×{} (at most {}) |",
            k.kind.name(),
            k.chance_plains * 100.0,
            k.chance_hills * 100.0,
            k.max_slope,
            k.spacing_m,
            r.aggro_m,
            r.leash_m,
            r.respawn_s,
            r.count_scale,
            r.max_count
        );
    }
    let r = f.hot.rules;
    let _ = writeln!(
        kinds,
        "| hot zone | {} m beside each point of interest {} m or more out | – | {} m | {} m | {} s | ×{} (at most {}) |",
        f.hot.offset_m,
        f.hot.min_from_settlement_m,
        r.aggro_m,
        r.leash_m,
        r.respawn_s,
        r.count_scale,
        r.max_count
    );
    let _ = writeln!(
        kinds,
        "\nSites: one per {} m cell, jittered up to {:.0} % of a cell, from {} m to {} m from the settlement; no two areas closer than {} m. A patrol walks {} points {} m around its site, {} s at each, at {} m/s.",
        f.grid_m,
        f.jitter * 100.0,
        f.safe_radius_m,
        f.max_radius_m,
        f.min_gap_m,
        f.patrol.points,
        f.patrol.radius_m,
        f.patrol.leg_s,
        f.patrol.speed_mps
    );

    let drops = drops_page(root, &f)?;
    let caches = caches_page(root, &f)?;
    let world_loot = world_loot_page(root, &f)?;

    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/world-areas-drops.md"),
            contents: drops,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/world-areas-caches.md"),
            contents: caches,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/world-loot.md"),
            contents: world_loot,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/world-areas-tiers.md"),
            contents: tiers,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/world-areas-kinds.md"),
            contents: kinds,
        },
    ])
}

/// One roll of a table: picks, the chance a pick is a part, the chance it
/// is an Uncommon part (solo claims cap anything higher at Uncommon), and
/// the expected material units (fixed lines plus picks).
fn stats(table: &LootTableFile) -> (f32, f32, f32, f32) {
    let picks = table.drops.base.min(table.drops.max) as f32;
    let w: f32 = table.entries.iter().map(|e| e.weight as f32).sum();
    let mut p_part = 0.0;
    let mut p_unc = 0.0;
    let mut units: f32 = table
        .fixed
        .iter()
        .map(|l| 0.5 * (l.amount.0 + l.amount.1) as f32)
        .sum();
    for e in &table.entries {
        let share = e.weight as f32 / w;
        if let Some((lo, hi)) = e.amount {
        units += picks * share * 0.5 * (lo + hi) as f32;
        } else {
        p_part += share;
        // Solo claims are capped at Uncommon: anything above it
        // counts as Uncommon here.
        p_unc += share
            * match &e.rarity {
            Some(RarityPick::Weights(m)) => {
                let tot: u32 = m.values().sum();
                let up: u32 = m
                .iter()
                .filter(|(r, _)| **r != Rarity::Common)
                .map(|(_, v)| *v)
                .sum();
                up as f32 / tot.max(1) as f32
            }
            Some(RarityPick::Fixed(r)) => (*r != Rarity::Common) as u8 as f32,
            // data/rarity.ron's generic weights: Common 60 of 100.
            _ => 0.4,
            };
        }
    }
    (picks, p_part, p_unc, units)
}

/// `data/rarity.ron`'s generic drop weights, by tier.
fn generic_weights(root: &Path) -> Result<Vec<(Rarity, u32)>, DocsGenError> {
    #[derive(serde::Deserialize)]
    struct Tier {
        tier: Rarity,
        generic_drop_weight: u32,
    }
    #[derive(serde::Deserialize)]
    struct File {
        tiers: Vec<Tier>,
    }
    let path = root.join("data/rarity.ron");
    let text = std::fs::read_to_string(&path).map_err(|e| DocsGenError::Data {
        path: path.clone(),
        message: e.to_string(),
    })?;
    let f: File = ron::from_str(&text).map_err(|e| DocsGenError::Data {
            path,
            message: e.to_string(),
        })?;
    Ok(f.tiers
        .into_iter()
        .map(|t| (t.tier, t.generic_drop_weight))
        .collect())
}

/// One roll of `table` by rarity: rolls, expected Common and Uncommon parts
/// (a solo claim lowers anything above Uncommon to Uncommon, 07a §6), and
/// expected material units.
fn rarity_stats(table: &LootTableFile, generic: &[(Rarity, u32)]) -> (f32, f32, f32, f32) {
    let picks = table.drops.base.min(table.drops.max) as f32;
    let w: f32 = table.entries.iter().map(|e| e.weight as f32).sum();
    let common_share = |weights: &mut dyn Iterator<Item = (Rarity, u32)>| {
        let (mut c, mut all) = (0u32, 0u32);
        for (r, v) in weights {
            all += v;
            if r == Rarity::Common {
                c += v;
            }
        }
        c as f32 / all.max(1) as f32
    };
    let (mut common, mut uncommon) = (0.0, 0.0);
    let mut units: f32 = table
        .fixed
        .iter()
        .map(|l| 0.5 * (l.amount.0 + l.amount.1) as f32)
        .sum();
    for e in &table.entries {
        let share = e.weight as f32 / w.max(1.0);
        if let Some((lo, hi)) = e.amount {
            units += picks * share * 0.5 * (lo + hi) as f32;
            continue;
        }
        let c = match &e.rarity {
            Some(RarityPick::Weights(m)) => common_share(&mut m.iter().map(|(r, v)| (*r, *v))),
            Some(RarityPick::Fixed(r)) => f32::from(u8::from(*r == Rarity::Common)),
            _ => common_share(&mut generic.iter().copied()),
        };
        common += picks * share * c;
        uncommon += picks * share * (1.0 - c);
    }
    (picks, common, uncommon, units)
}

/// Every world loot source (each cache and container kind, and a Hollow
/// kill) by tier: what one open gives, by rarity, with a chart.
fn world_loot_page(root: &Path, f: &AreasFile) -> Result<String, DocsGenError> {
    let generic = generic_weights(root)?;
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: data/world_areas.ron, data/caches/*.ron, data/loot/cache_*.ron, data/loot/hollow_drone_t*.ron, data/rarity.ron -->\n\n");
    out.push_str("| Source | Tier | Table | Opens | Rolls an open | Materials an open (units) | Common parts an open | Uncommon parts an open | Parts in all |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    let mut pts = Vec::new();
    let mut row = |out: &mut String,
                   name: &str,
                   tier: &str,
                   table: &str,
                   opens: f32,
                   t: &LootTableFile| {
        let (picks, c, u, units) = rarity_stats(t, &generic);
        let _ = writeln!(
            out,
            "| {name} | {tier} | `{table}` | {opens:.0} | {picks:.0} | {units:.1} | {c:.2} | {u:.2} | {:.2} |",
            opens * (c + u)
        );
        for (r, v) in [("Common", c), ("Uncommon", u)] {
            pts.push(format!(
                "{{\"source\": \"{name}\", \"tier\": \"{tier}\", \"rarity\": \"{r}\", \"parts\": {v:.4}}}"
            ));
        }
    };
    for k in &f.caches.kinds {
        let opens = fate_game::world_caches::prefab(&k.prefab)
            .and_then(|p| p.salvage.as_ref())
            .map_or(1, |s| s.charges) as f32;
        for (i, t) in f.tiers.iter().enumerate().skip(k.min_tier) {
            let table = read_table(root, &format!("{}_t{}", k.prefab, i + 1))?;
            let name = k.kind.label();
            row(
                &mut out,
                name,
                &t.name,
                &format!("{}{}", k.table, t.loot_suffix),
                opens,
                &table,
            );
        }
    }
    let base = fate_game::ai::hollow()
        .kinds
        .first()
        .map_or("enemy.hollow_drone".to_string(), |k| k.loot.clone());
    for t in &f.tiers {
        let source = format!("{base}{}", t.loot_suffix);
        let file = source
            .strip_prefix("enemy.")
            .unwrap_or(&source)
            .replace('.', "_");
        let table = read_table(root, &file)?;
        row(&mut out, "Hollow kill", &t.name, &source, 1.0, &table);
    }
    let generic_line: Vec<String> = generic
        .iter()
        .map(|(r, w)| format!("{r:?} {w}"))
        .collect();
    let _ = writeln!(
        out,
        "\nAn open is one charge scavenged (a kill, for the Hollow). Expected values: 0.30 parts an open is a part in about one open of three. A Generic-rarity part takes `data/rarity.ron`'s weights ({}); a solo claim lowers anything above Uncommon to Uncommon, so the world's loot is Common or Uncommon.",
        generic_line.join(", ")
    );
    out.push_str("\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    out.push_str("  \"description\": \"Expected parts an open by rarity, for every world loot source and tier\",\n");
    out.push_str("  \"width\": \"container\",\n  \"height\": 280,\n");
    let _ = writeln!(out, "  \"data\": {{\"values\": [{}]}},", pts.join(", "));
    out.push_str("  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n");
    out.push_str("  \"encoding\": {\"x\": {\"field\": \"tier\", \"type\": \"nominal\", \"title\": \"tier\"},\n");
    out.push_str("    \"xOffset\": {\"field\": \"source\"},\n");
    out.push_str("    \"y\": {\"field\": \"parts\", \"type\": \"quantitative\", \"stack\": \"zero\", \"title\": \"parts an open\"},\n");
    out.push_str("    \"color\": {\"field\": \"rarity\", \"type\": \"nominal\", \"title\": null, \"scale\": {\"domain\": [\"Common\", \"Uncommon\"]}},\n");
    out.push_str("    \"tooltip\": [{\"field\": \"source\"}, {\"field\": \"tier\"}, {\"field\": \"rarity\"}, {\"field\": \"parts\", \"format\": \".2f\"}]}\n}\n```\n");
    Ok(out)
}

/// Reads one loot table file.
fn read_table(root: &Path, file: &str) -> Result<LootTableFile, DocsGenError> {
    let path = root.join(format!("data/loot/{file}.ron"));
    let text = std::fs::read_to_string(&path).map_err(|e| DocsGenError::Data {
        path: path.clone(),
        message: e.to_string(),
    })?;
    ron::from_str(&text).map_err(|e| DocsGenError::Data {
        path,
        message: e.to_string(),
    })
}

/// What each cache gives, by kind and tier: charges, part chance and
/// materials per charge and per cache.
fn caches_page(root: &Path, f: &AreasFile) -> Result<String, DocsGenError> {
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: data/world_areas.ron (caches), data/caches/*.ron, data/loot/cache_*.ron -->\n\n");
    out.push_str("| Cache | Tier | Table | Charges | Part a charge | Uncommon part a charge | Materials a charge | Parts a cache | Materials a cache |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for k in &f.caches.kinds {
        let charges = fate_game::world_caches::prefab(&k.prefab)
            .and_then(|p| p.salvage.as_ref())
            .map_or(1, |s| s.charges) as f32;
        for (i, t) in f.tiers.iter().enumerate().skip(k.min_tier) {
            let file = format!("{}_t{}", k.prefab, i + 1);
            let table = read_table(root, &file)?;
            let (picks, p_part, p_unc, units) = stats(&table);
            let _ = writeln!(
                out,
                "| {} | {} | `{}{}` | {charges:.0} | {:.1} % | {:.1} % | {units:.1} | {:.2} | {:.0} |",
                k.kind.name(),
                t.name,
                k.table,
                t.loot_suffix,
                (1.0 - (1.0 - p_part).powf(picks)) * 100.0,
                (1.0 - (1.0 - p_unc).powf(picks)) * 100.0,
                charges * picks * p_part,
                charges * units,
            );
        }
    }
    let per = |k: &fate_game::world_caches::CacheKindDef| {
        format!(
            "{}: {:.0} % of nests, {:.0} % of patrols, {:.0} % of hot zones, {} beside each point of interest{}",
            k.kind.name(),
            k.per_area.0 * 100.0,
            k.per_area.1 * 100.0,
            k.per_area.2 * 100.0,
            k.per_poi,
            if k.min_tier > 0 {
                format!(", from {} out", f.tiers[k.min_tier].name)
            } else {
                String::new()
            }
        )
    };
    let lines: Vec<String> = f
        .caches
        .kinds
        .iter()
        .filter(|k| k.per_poi > 0 || k.per_area != (0.0, 0.0, 0.0))
        .map(per)
        .collect();
    let _ = writeln!(
        out,
        "\nPlacement, {} to {} m from the area or point, at least {} m apart: {}.\n\nRefill: an activity map starts full every run and never refills; a player world refills an emptied cache {:.0} hours after it was emptied, by the server's or the world store's clock.",
        f.caches.ring_m.0,
        f.caches.ring_m.1,
        f.caches.min_gap_m,
        lines.join("; "),
        f.caches.refill_s / 3600.0
    );
    if !f.caches.props.is_empty() {
        out.push_str("\nContainers on the world's props (`caches.props`): each prop of the species, between the settlement's safe ring and the farthest area, gets its containers by its chance, with its distance's tier.\n\n| Prop | Container | Chance a prop | Containers | From |\n| --- | --- | --- | --- | --- |\n");
        for d in &f.caches.props {
            let min_tier = f
                .caches
                .kinds
                .iter()
                .find(|k| k.kind == d.kind)
                .map_or(0, |k| k.min_tier);
            let _ = writeln!(
                out,
                "| `{}` | {} | {:.0} % | {} | {} |",
                d.species,
                d.kind.name(),
                d.chance * 100.0,
                d.spots.len(),
                f.tiers[min_tier].name
            );
        }
    }
    Ok(out)
}

/// What one kill in each tier gives, from `data/loot/hollow_drone_t*.ron`:
/// the chance of a part, of an Uncommon part, and the expected material
/// units, per kill and per hour; with a chart.
fn drops_page(root: &Path, f: &AreasFile) -> Result<String, DocsGenError> {
    let base = fate_game::ai::hollow()
        .kinds
        .first()
        .map_or("enemy.hollow_drone".to_string(), |k| k.loot.clone());
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: data/world_areas.ron (tiers), data/loot/hollow_drone_t*.ron -->\n\n");
    out.push_str("| Tier | Table | Picks a kill | Part a kill | Uncommon part a kill | Materials a kill (units) | Kills an hour | Materials an hour | Parts an hour |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    let mut pts = Vec::new();
    for (i, t) in f.tiers.iter().enumerate() {
        let source = format!("{base}{}", t.loot_suffix);
        let file = source
            .strip_prefix("enemy.")
            .unwrap_or(&source)
            .replace('.', "_");
        let table = read_table(root, &file)?;
        let (picks, p_part, p_unc, units) = stats(&table);
        let part_kill = 1.0 - (1.0 - p_part).powf(picks);
        let unc_kill = 1.0 - (1.0 - p_unc).powf(picks);
        let (lo, hi) = f.count(AreaKind::Nest, i);
        let kills = AREAS_PER_HOUR * 0.5 * (lo + hi) as f32;
        let _ = writeln!(
            out,
            "| {} | `{source}` | {picks:.0} | {:.1} % | {:.1} % | {units:.1} | {kills:.0} | {:.0} | {:.1} |",
            t.name,
            part_kill * 100.0,
            unc_kill * 100.0,
            units * kills,
            picks * p_part * kills,
        );
        pts.push(format!(
            "{{\"tier\": \"{}\", \"what\": \"part\", \"p\": {:.4}}}, {{\"tier\": \"{}\", \"what\": \"Uncommon part\", \"p\": {:.4}}}",
            t.name, part_kill, t.name, unc_kill
        ));
    }
    let _ = writeln!(
        out,
        "\nKills an hour assumes {AREAS_PER_HOUR} nests cleared an hour at the tier's mean fill; Wasps and Skitters share a table. Generic-rarity parts count as Uncommon 40 % of the time (Common is 60 of 100 in `data/rarity.ron`; solo claims cap anything higher at Uncommon)."
    );
    out.push_str("\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    out.push_str("  \"description\": \"Chance a kill drops a part, and an Uncommon part, by area tier\",\n");
    out.push_str("  \"width\": \"container\",\n  \"height\": 240,\n");
    let _ = writeln!(out, "  \"data\": {{\"values\": [{}]}},", pts.join(", "));
    out.push_str("  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n");
    out.push_str("  \"encoding\": {\"x\": {\"field\": \"tier\", \"type\": \"nominal\", \"title\": \"area tier\"},\n");
    out.push_str("    \"xOffset\": {\"field\": \"what\"},\n");
    out.push_str("    \"y\": {\"field\": \"p\", \"type\": \"quantitative\", \"title\": \"chance per kill\", \"axis\": {\"format\": \".0%\"}},\n");
    out.push_str("    \"color\": {\"field\": \"what\", \"type\": \"nominal\", \"title\": null}}\n}\n```\n");
    Ok(out)
}
