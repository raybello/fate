//! Reference tables for the settlement camp (FATE-52): its slots and what
//! each utility unlocks, from `data/settlements/camp.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::settlement::{SettlementDef, Unlock};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn render(d: &SettlementDef) -> Vec<GeneratedFile> {
    let mut slots = String::from(BANNER);
    slots.push_str("<!-- Source: data/settlements/camp.ron -->\n\n");
    slots.push_str("| Slot | Holds | Offset from the settlement anchor (east, along the road) | Needs |\n| --- | --- | --- | --- |\n");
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
        let _ = writeln!(
            slots,
            "| `{}` | {:?} | ({} m, {} m) | {} |",
            s.id, s.kind, s.offset.0, s.offset.1, needs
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
    ]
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
