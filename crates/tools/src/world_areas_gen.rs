//! World enemy area reference tables (FATE-128): the tiers, and each kind's
//! placement and behaviour, from `data/world_areas.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::world_areas::{AreaKind, AreasFile};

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

    Ok(vec![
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
