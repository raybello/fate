//! Game content compiled into the binary, so the web client and the headless
//! runner see the same data without file access: every `data/parts/*.ron`,
//! `data/vehicles/*.ron` and the glb models they use. A test checks the lists
//! against the directories.

use fate_sim::vehicle::{PartLibrary, VehicleDef, VehicleError};

macro_rules! files {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../../", $path)))),*]
    };
}

/// Every part file: (repo path, text).
pub const PARTS: &[(&str, &str)] = files![
    "data/parts/arm_trailing_front.ron",
    "data/parts/arm_trailing_rear.ron",
    "data/parts/battery_lead_acid.ron",
    "data/parts/bed_pickup_std.ron",
    "data/parts/bed_pickup_utility.ron",
    "data/parts/chip_core.ron",
    "data/parts/diff_locking.ron",
    "data/parts/diff_lsd.ron",
    "data/parts/diff_open.ron",
    "data/parts/engine_inline4_rusted.ron",
    "data/parts/frame_ladder_pickup.ron",
    "data/parts/frame_pickup_art.ron",
    "data/parts/hub_knuckle.ron",
    "data/parts/mount_heavy_bed.ron",
    "data/parts/panel_armour_sheet.ron",
    "data/parts/panel_door.ron",
    "data/parts/panel_fender.ron",
    "data/parts/panel_hood.ron",
    "data/parts/panel_pickup_door.ron",
    "data/parts/panel_pickup_fender.ron",
    "data/parts/panel_pickup_hood.ron",
    "data/parts/panel_pickup_roof.ron",
    "data/parts/panel_roof.ron",
    "data/parts/tire_all_terrain.ron",
    "data/parts/tire_mud.ron",
    "data/parts/tire_sand_paddle.ron",
    "data/parts/tire_solid_industrial.ron",
    "data/parts/tire_street.ron",
    "data/parts/trans_manual5.ron",
];

/// Every vehicle file: (repo path, text).
pub const VEHICLES: &[(&str, &str)] = files![
    "data/vehicles/pickup_4x4.ron",
    "data/vehicles/pickup_4x4_art.ron",
];

/// Every cargo file (FATE-32): the prefabs and `rules.ron`.
pub const CARGO: &[(&str, &str)] = files![
    "data/cargo/barrel.ron",
    "data/cargo/crate_large.ron",
    "data/cargo/crate_small.ron",
    "data/cargo/pipe.ron",
    "data/cargo/rules.ron",
];

/// The cargo prefabs.
pub fn cargo_library() -> Result<fate_sim::cargo::CargoLibrary, VehicleError> {
    let mut lib = fate_sim::cargo::CargoLibrary::default();
    lib.add(
        CARGO
            .iter()
            .copied()
            .filter(|(p, _)| !p.ends_with("rules.ron")),
    )?;
    Ok(lib)
}

/// The cargo tuning.
pub fn cargo_rules() -> Result<fate_sim::cargo::CargoRules, VehicleError> {
    let (path, text) = CARGO
        .iter()
        .find(|(p, _)| p.ends_with("rules.ron"))
        .expect("rules.ron is embedded");
    fate_sim::cargo::CargoRules::parse(text, path)
}

/// Every glb a part or vehicle references: (repo path, bytes).
pub const MODELS: &[(&str, &[u8])] = &[(
    "assets/vehicles/pickup/pickup.glb",
    include_bytes!("../../../assets/vehicles/pickup/pickup.glb"),
)];

/// `data/tire_model.ron`: the tyre-model constants (FATE-25).
pub const TIRE_MODEL: (&str, &str) = (
    "data/tire_model.ron",
    include_str!("../../../data/tire_model.ron"),
);

/// The parsed tyre-model constants.
pub fn tire_model() -> Result<fate_sim::tire::TireModelDef, VehicleError> {
    fate_sim::tire::TireModelDef::parse(TIRE_MODEL.1, TIRE_MODEL.0)
}

/// The part library with every part and model.
pub fn library() -> Result<PartLibrary, VehicleError> {
    let mut lib = PartLibrary::new();
    lib.add_parts(PARTS.iter().copied())?;
    for (path, bytes) in MODELS {
        lib.add_model(path, bytes)?;
    }
    Ok(lib)
}

/// A vehicle definition by id, for example `vehicle.pickup_4x4`.
pub fn vehicle(id: &str) -> Result<VehicleDef, VehicleError> {
    for (path, text) in VEHICLES {
        let v = VehicleDef::parse(text, path)?;
        if v.id == id {
            return Ok(v);
        }
    }
    Err(VehicleError::Invalid {
        path: "data/vehicles".into(),
        message: format!("no vehicle {id}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn listed(dir: &str) -> Vec<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut v: Vec<String> = std::fs::read_dir(root.join(dir))
            .expect("dir")
            .filter_map(Result::ok)
            .map(|e| format!("{dir}/{}", e.file_name().to_string_lossy()))
            .filter(|n| n.ends_with(".ron"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn every_data_file_is_embedded() {
        let parts: Vec<String> = PARTS.iter().map(|(p, _)| (*p).to_owned()).collect();
        assert_eq!(
            parts,
            listed("data/parts"),
            "add new part files to content::PARTS"
        );
        let vehicles: Vec<String> = VEHICLES.iter().map(|(p, _)| (*p).to_owned()).collect();
        assert_eq!(
            vehicles,
            listed("data/vehicles"),
            "add new vehicle files to content::VEHICLES"
        );
        let cargo: Vec<String> = CARGO.iter().map(|(p, _)| (*p).to_owned()).collect();
        assert_eq!(
            cargo,
            listed("data/cargo"),
            "add new cargo files to content::CARGO"
        );
        assert_eq!(cargo_library().expect("cargo").items.len(), 4);
        assert!(cargo_rules().is_ok());
    }

    #[test]
    fn every_model_is_embedded() {
        let lib = library().expect("library");
        let extra: Vec<String> = VEHICLES
            .iter()
            .filter_map(|(p, t)| VehicleDef::parse(t, p).ok()?.model)
            .collect();
        assert!(
            lib.missing_models(extra.iter().map(String::as_str))
                .is_empty()
        );
        assert!(vehicle("vehicle.pickup_4x4").is_ok());
        assert!(vehicle("vehicle.nope").is_err());
    }
}
