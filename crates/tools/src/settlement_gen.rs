//! Reference tables for the settlement camp (FATE-52): its slots and what
//! each utility unlocks, from `data/settlements/camp.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::settlement::{Build, SettlementDef, Unlock};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn render(d: &SettlementDef) -> Vec<GeneratedFile> {
    let mut slots = String::from(BANNER);
    slots.push_str("<!-- Source: data/settlements/camp.ron -->\n\n");
    slots.push_str("| Slot | Holds | Offset from the settlement anchor (right of the road, along it) | Needs | Builds (offset from the slot, turn) |\n| --- | --- | --- | --- | --- |\n");
    for s in &d.slots {
        let needs = if s.needs.is_empty() {
            "—".to_string()
        } else {
            s.needs
                .iter()
                .map(|u| format!("{u:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let builds = if s.builds.is_empty() {
            "placed by Mission 1".to_string()
        } else {
            s.builds
                .iter()
                .map(|b| {
                    let what = match &b.build {
                        Build::Prefab(id) => format!("prefab `{id}`"),
                        Build::Structure(id) => format!("`{id}`"),
                    };
                    format!(
                        "{what} ({} m, {} m, {}°)",
                        b.offset.0, b.offset.1, b.yaw_deg
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        };
        let _ = writeln!(
            slots,
            "| `{}` | {:?} | ({} m, {} m) | {} | {} |",
            s.id, s.kind, s.offset.0, s.offset.1, needs, builds
        );
    }
    let mut util = String::from(BANNER);
    util.push_str("<!-- Source: data/settlements/camp.ron -->\n\n");
    util.push_str("| Utility | Unlocks |\n| --- | --- |\n");
    for u in &d.utilities {
        let unlocks = if u.unlocks.is_empty() {
            "nothing yet".to_string()
        } else {
            u.unlocks
                .iter()
                .map(|x| match x {
                    Unlock::Station(s) => format!("the {s:?} station"),
                    Unlock::Rarity(r) => format!("{r:?} crafting"),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(util, "| {:?} | {unlocks} |", u.utility);
    }
    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/settlement-camp-slots.md"),
            contents: slots,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/settlement-camp-utilities.md"),
            contents: util,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/settlement-camp-plan.md"),
            contents: plan(d),
        },
    ]
}

/// The camp seen from above, as an inline SVG: each slot (blue, solid; or
/// orange, dashed, when it needs a utility) and each build (a grey square
/// at its offset from the slot), off the settlement anchor. The road runs
/// up the page, away from the town.
fn plan(d: &SettlementDef) -> String {
    const PX: f32 = 12.0;
    const W: f32 = 560.0;
    const H: f32 = 440.0;
    const OX: f32 = 280.0;
    const OY: f32 = 400.0;
    let at = |right: f32, along: f32| (OX + right * PX, OY - along * PX);
    let mut svg = String::from(BANNER);
    svg.push_str("<!-- Source: data/settlements/camp.ron -->\n\n");
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {W} {H}\" width=\"{W}\" role=\"img\" \
         aria-label=\"The camp from above: its slots and builds off the settlement anchor\" \
         font-family=\"sans-serif\" font-size=\"12\">\n\
         <rect width=\"{W}\" height=\"{H}\" fill=\"#fcfcfb\"/>\n"
    );
    // A 5 m grid, recessive.
    for k in -4..=4 {
        let (x, _) = at(k as f32 * 5.0, 0.0);
        let _ = writeln!(
            svg,
            "<line x1=\"{x}\" y1=\"20\" x2=\"{x}\" y2=\"{OY}\" stroke=\"#e6e5e1\"/>"
        );
    }
    for k in 0..=6 {
        let (_, y) = at(0.0, k as f32 * 5.0);
        let _ = writeln!(
            svg,
            "<line x1=\"20\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\" stroke=\"#e6e5e1\"/>",
            W - 20.0
        );
    }
    // The road through the anchor.
    let _ = writeln!(
        svg,
        "<line x1=\"{OX}\" y1=\"{}\" x2=\"{OX}\" y2=\"20\" stroke=\"#c9b79c\" stroke-width=\"10\" opacity=\"0.6\"/>\n\
         <text x=\"{}\" y=\"{}\" fill=\"#52514e\" text-anchor=\"end\">settlement anchor; the town is 1.2 km down</text>",
        OY + 30.0,
        OX - 10.0,
        OY + 16.0
    );
    for s in &d.slots {
        let (x, y) = at(s.offset.0, s.offset.1);
        for b in &s.builds {
            let (bx, by) = at(s.offset.0 + b.offset.0, s.offset.1 + b.offset.1);
            let _ = writeln!(
                svg,
                "<rect x=\"{}\" y=\"{}\" width=\"10\" height=\"10\" rx=\"2\" fill=\"#8c8b86\"/>",
                bx - 5.0,
                by - 5.0
            );
            // Builds away from their slot get their own label.
            if b.offset != (0.0, 0.0) {
                let name = match &b.build {
                    Build::Prefab(id) | Build::Structure(id) => {
                        id.trim_start_matches("structure.").replace('_', " ")
                    }
                };
                let _ = writeln!(
                    svg,
                    "<text x=\"{}\" y=\"{}\" fill=\"#52514e\" text-anchor=\"middle\">{name}</text>",
                    bx,
                    by - 9.0
                );
            }
        }
        let (fill, dash) = if s.needs.is_empty() {
            ("#2a78d6", "")
        } else {
            ("#eb6834", " stroke-dasharray=\"3 2\"")
        };
        let _ = writeln!(
            svg,
            "<circle cx=\"{x}\" cy=\"{y}\" r=\"8\" fill=\"{fill}\" fill-opacity=\"0.85\" stroke=\"#fcfcfb\" stroke-width=\"2\"{dash}/>\n\
             <text x=\"{}\" y=\"{}\" fill=\"#0b0b0b\">{}</text>",
            x + 12.0,
            y + 4.0,
            s.id
        );
    }
    // Legend.
    let _ = writeln!(
        svg,
        "<circle cx=\"30\" cy=\"30\" r=\"6\" fill=\"#2a78d6\"/><text x=\"42\" y=\"34\" fill=\"#52514e\">slot</text>\n\
         <circle cx=\"30\" cy=\"50\" r=\"6\" fill=\"#eb6834\" stroke=\"#fcfcfb\" stroke-dasharray=\"3 2\"/>\
         <text x=\"42\" y=\"54\" fill=\"#52514e\">slot that needs a utility</text>\n\
         <rect x=\"25\" y=\"65\" width=\"10\" height=\"10\" rx=\"2\" fill=\"#8c8b86\"/>\
         <text x=\"42\" y=\"74\" fill=\"#52514e\">build (prefab or structure)</text>\n\
         <text x=\"{}\" y=\"34\" fill=\"#52514e\" text-anchor=\"end\">grid 5 m; up the page is along the road</text>\n</svg>",
        W - 24.0
    );
    svg
}

/// The settlement reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/settlements/camp.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let def = SettlementDef::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(render(&def))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_marks_every_slot() {
        let files = render(SettlementDef::camp());
        for s in &SettlementDef::camp().slots {
            assert!(
                files[2].contents.contains(&format!(">{}</text>", s.id)),
                "{}",
                s.id
            );
        }
    }

    #[test]
    fn water_lists_the_smelter_and_uncommon_crafting() {
        let files = render(SettlementDef::camp());
        assert!(
            files[1]
                .contents
                .contains("| Water | the Smelter station, Uncommon crafting |"),
            "{}",
            files[1].contents
        );
    }
}
