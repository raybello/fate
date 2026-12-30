//! Scrapyard Brawl's rules table (FATE-62), from
//! `data/activities/scrapyard_brawl.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::activity::ActivityDef;
use fate_game::brawl::{BrawlDef, BrawlMetrics, contribution};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// The activity file.
const FILE: &str = "data/activities/scrapyard_brawl.ron";

fn render(a: &ActivityDef, b: &BrawlDef) -> GeneratedFile {
    let mut t = String::from(BANNER);
    let _ = writeln!(t, "<!-- Source: {FILE} -->\n");
    let c = b.contribution;
    let m = &b.map;
    let rows: Vec<(&str, String)> = vec![
        ("Teams", format!("{} a side; a match starts at {} players", b.team_size, a.min_players)),
        (
            "Length",
            format!(
                "{} min, or the first team to {}",
                a.duration_s.unwrap_or(0.0) / 60.0,
                a.score.to_win.map_or("no limit".into(), |w| format!("{w} points"))
            ),
        ),
        ("Wreck kill", format!("{} point", a.score.wreck)),
        ("Vital-part assist", format!("{} points, within {} s of the wreck", b.assist, b.assist_s)),
        ("Respawn", format!("{} s, at the team's spawn", b.respawn_s)),
        ("Vehicles", if b.armed_only { "armed only".into() } else { "any".into() }),
        (
            "Wrecks persist",
            if b.persist_wrecks {
                "yes: a player's own vehicle wrecked in the match is wrecked for good".into()
            } else {
                "no: activity wrecks only cost condition".into()
            },
        ),
        (
            "Contribution",
            format!(
                "{} × kills + {} × assists + damage / {} + {} × holds",
                c.per_kill, c.per_assist, c.damage_per_point, c.per_hold
            ),
        ),
        (
            "Yard",
            format!(
                "{0} × {0} m of voxel terrain, each half the other turned half a turn; {1} pieces of cover and {2} loose wrecks a half; a pad {3} m high in the middle; spawns at ±{4} m",
                m.size_m,
                m.pieces.iter().filter(|p| p.at != (0.0, 0.0)).count(),
                m.wrecks.len(),
                m.pad.height_m,
                m.spawn_z
            ),
        ),
        (
            "Objective",
            b.hold.map_or("none".into(), |h| {
                format!(
                    "a zone {} m across at ({}, {}); a team alone in it for {} s earns each player inside a hold",
                    2.0 * h.radius_m, h.x, h.z, h.hold_s
                )
            }),
        ),
        (
            "Wrecks and pickups",
            format!("cleared away after {} s and {} s", b.wreck_life_s, b.pickup_life_s),
        ),
        (
            "Bots",
            {
                let team: Vec<&str> = b.bots.team.iter().map(|r| r.name()).collect();
                format!(
                    "a team plays {}, starting at a player the seed picks; they fire inside {} m",
                    team.join(", "),
                    b.bots.fire_m
                )
            },
        ),
        (
            "Loot",
            a.results.as_ref().map_or("none".into(), |r| {
                format!("`{}`, origin `{}`", r.loot, r.origin.as_deref().unwrap_or("none"))
            }),
        ),
    ];
    t.push_str("| Rule | Value |\n| --- | --- |\n");
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    t.push_str("\n**Footprints of the yard's pieces**\n\n| Piece | Length, m | Depth, m | Height, m | In the yard |\n| --- | --- | --- | --- | --- |\n");
    let placed = m.placed();
    for (id, (l, d, h)) in fate_game::yard_props::FOOTPRINTS {
        let n = placed.iter().filter(|p| p.prop == *id).count();
        if n > 0 {
            let _ = writeln!(t, "| `{id}` | {l} | {d} | {h} | {n} |");
        }
    }
    t.push_str("\n**Contribution examples**\n\n| Kills | Assists | Damage | Holds | Contribution |\n| --- | --- | --- | --- | --- |\n");
    for (k, a, d, h) in [(0, 0, 25_000.0, 0), (10, 0, 57_000.0, 0), (7, 0, 46_000.0, 2), (6, 0, 42_000.0, 2), (3, 2, 12_000.0, 1)] {
        let m = BrawlMetrics {
            kills: k,
            assists: a,
            damage: d,
            holds: h,
            deaths: 0,
        };
        let _ = writeln!(t, "| {k} | {a} | {d} | {h} | {:.0} |", contribution(&c, &m));
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/scrapyard-brawl.md"),
        contents: t,
    }
}

/// The Scrapyard Brawl reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let path = root.join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io {
        path: path.clone(),
        source,
    })?;
    let a = ActivityDef::parse(&text).map_err(|message| DocsGenError::Data {
        path: path.clone(),
        message,
    })?;
    let b = a.brawl.clone().ok_or_else(|| DocsGenError::Data {
        path,
        message: "no brawl rules".into(),
    })?;
    Ok(vec![render(&a, &b)])
}
