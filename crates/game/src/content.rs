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
pub static PARTS: &[(&str, &str)] = files![
    "data/parts/ambulance_arm_f.ron",
    "data/parts/ambulance_arm_r.ron",
    "data/parts/ambulance_battery.ron",
    "data/parts/ambulance_body.ron",
    "data/parts/ambulance_engine.ron",
    "data/parts/ambulance_frame.ron",
    "data/parts/ambulance_gearbox.ron",
    "data/parts/ambulance_hub.ron",
    "data/parts/ambulance_panel_door_back.ron",
    "data/parts/ambulance_panel_door_l.ron",
    "data/parts/ambulance_panel_door_r.ron",
    "data/parts/ambulance_panel_door_side.ron",
    "data/parts/ambulance_panel_hood.ron",
    "data/parts/ambulance_tyre_f.ron",
    "data/parts/ambulance_tyre_r.ron",
    "data/parts/arm_trailing_front.ron",
    "data/parts/arm_trailing_rear.ron",
    "data/parts/armoured_car_arm_f.ron",
    "data/parts/armoured_car_arm_r.ron",
    "data/parts/armoured_car_armour_glacis.ron",
    "data/parts/armoured_car_armour_side_l.ron",
    "data/parts/armoured_car_armour_side_r.ron",
    "data/parts/armoured_car_armour_skirt_l.ron",
    "data/parts/armoured_car_armour_skirt_r.ron",
    "data/parts/armoured_car_battery.ron",
    "data/parts/armoured_car_engine.ron",
    "data/parts/armoured_car_frame.ron",
    "data/parts/armoured_car_gearbox.ron",
    "data/parts/armoured_car_hub.ron",
    "data/parts/armoured_car_panel_hatch.ron",
    "data/parts/armoured_car_turret.ron",
    "data/parts/armoured_car_tyre_f.ron",
    "data/parts/armoured_car_tyre_r.ron",
    "data/parts/armoured_van_arm_f.ron",
    "data/parts/armoured_van_arm_r.ron",
    "data/parts/armoured_van_armour_front.ron",
    "data/parts/armoured_van_battery.ron",
    "data/parts/armoured_van_body.ron",
    "data/parts/armoured_van_engine.ron",
    "data/parts/armoured_van_frame.ron",
    "data/parts/armoured_van_gearbox.ron",
    "data/parts/armoured_van_hub.ron",
    "data/parts/armoured_van_panel_door_l.ron",
    "data/parts/armoured_van_panel_door_r.ron",
    "data/parts/armoured_van_panel_hatch.ron",
    "data/parts/armoured_van_panel_hood.ron",
    "data/parts/armoured_van_tyre_f.ron",
    "data/parts/armoured_van_tyre_r.ron",
    "data/parts/battery_lead_acid.ron",
    "data/parts/bed_pickup_std.ron",
    "data/parts/bed_pickup_utility.ron",
    "data/parts/box_body_frame.ron",
    "data/parts/box_truck_arm_f.ron",
    "data/parts/box_truck_arm_r.ron",
    "data/parts/box_truck_battery.ron",
    "data/parts/box_truck_body.ron",
    "data/parts/box_truck_engine.ron",
    "data/parts/box_truck_frame.ron",
    "data/parts/box_truck_gearbox.ron",
    "data/parts/box_truck_hub.ron",
    "data/parts/box_truck_panel_door_l.ron",
    "data/parts/box_truck_panel_door_r.ron",
    "data/parts/box_truck_panel_roof.ron",
    "data/parts/box_truck_tyre_f.ron",
    "data/parts/box_truck_tyre_r.ron",
    "data/parts/bus_chassis_frame.ron",
    "data/parts/cab_truck_arm_f.ron",
    "data/parts/cab_truck_arm_r.ron",
    "data/parts/cab_truck_battery.ron",
    "data/parts/cab_truck_engine.ron",
    "data/parts/cab_truck_frame.ron",
    "data/parts/cab_truck_gearbox.ron",
    "data/parts/cab_truck_hub.ron",
    "data/parts/cab_truck_panel_door_l.ron",
    "data/parts/cab_truck_panel_door_r.ron",
    "data/parts/cab_truck_panel_hood.ron",
    "data/parts/cab_truck_tyre_f.ron",
    "data/parts/cab_truck_tyre_r.ron",
    "data/parts/chip_core.ron",
    "data/parts/city_bus_arm_f.ron",
    "data/parts/city_bus_arm_r.ron",
    "data/parts/city_bus_battery.ron",
    "data/parts/city_bus_engine.ron",
    "data/parts/city_bus_frame.ron",
    "data/parts/city_bus_gearbox.ron",
    "data/parts/city_bus_hub.ron",
    "data/parts/city_bus_tyre_f.ron",
    "data/parts/city_bus_tyre_r.ron",
    "data/parts/diff_locking.ron",
    "data/parts/diff_lsd.ron",
    "data/parts/diff_open.ron",
    "data/parts/engine_inline4_rusted.ron",
    "data/parts/frame_ladder_pickup.ron",
    "data/parts/frame_pickup_art.ron",
    "data/parts/hub_knuckle.ron",
    "data/parts/locomotive_bogie_f.ron",
    "data/parts/locomotive_bogie_r.ron",
    "data/parts/locomotive_frame.ron",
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
    "data/parts/panel_van_arm_f.ron",
    "data/parts/panel_van_arm_r.ron",
    "data/parts/panel_van_battery.ron",
    "data/parts/panel_van_engine.ron",
    "data/parts/panel_van_frame.ron",
    "data/parts/panel_van_gearbox.ron",
    "data/parts/panel_van_hub.ron",
    "data/parts/panel_van_panel_door_l.ron",
    "data/parts/panel_van_panel_door_r.ron",
    "data/parts/panel_van_panel_door_rear.ron",
    "data/parts/panel_van_panel_fender_fl.ron",
    "data/parts/panel_van_panel_fender_fr.ron",
    "data/parts/panel_van_panel_hood.ron",
    "data/parts/panel_van_panel_roof.ron",
    "data/parts/panel_van_tyre_f.ron",
    "data/parts/panel_van_tyre_r.ron",
    "data/parts/police_sedan_arm_f.ron",
    "data/parts/police_sedan_arm_r.ron",
    "data/parts/police_sedan_battery.ron",
    "data/parts/police_sedan_engine.ron",
    "data/parts/police_sedan_frame.ron",
    "data/parts/police_sedan_gearbox.ron",
    "data/parts/police_sedan_hub.ron",
    "data/parts/police_sedan_panel_door_fl.ron",
    "data/parts/police_sedan_panel_door_fr.ron",
    "data/parts/police_sedan_panel_door_rl.ron",
    "data/parts/police_sedan_panel_door_rr.ron",
    "data/parts/police_sedan_panel_fender_fl.ron",
    "data/parts/police_sedan_panel_fender_fr.ron",
    "data/parts/police_sedan_panel_hood.ron",
    "data/parts/police_sedan_panel_roof.ron",
    "data/parts/police_sedan_panel_trunk.ron",
    "data/parts/police_sedan_tyre_f.ron",
    "data/parts/police_sedan_tyre_r.ron",
    "data/parts/sedan_arm_f.ron",
    "data/parts/sedan_arm_r.ron",
    "data/parts/sedan_battery.ron",
    "data/parts/sedan_engine.ron",
    "data/parts/sedan_frame.ron",
    "data/parts/sedan_gearbox.ron",
    "data/parts/sedan_hub.ron",
    "data/parts/sedan_panel_door_fl.ron",
    "data/parts/sedan_panel_door_fr.ron",
    "data/parts/sedan_panel_door_rl.ron",
    "data/parts/sedan_panel_door_rr.ron",
    "data/parts/sedan_panel_fender_fl.ron",
    "data/parts/sedan_panel_fender_fr.ron",
    "data/parts/sedan_panel_hood.ron",
    "data/parts/sedan_panel_roof.ron",
    "data/parts/sedan_panel_trunk.ron",
    "data/parts/sedan_tyre_f.ron",
    "data/parts/sedan_tyre_r.ron",
    "data/parts/semi_tractor_arm_f.ron",
    "data/parts/semi_tractor_arm_m.ron",
    "data/parts/semi_tractor_arm_r.ron",
    "data/parts/semi_tractor_battery.ron",
    "data/parts/semi_tractor_body_sleeper.ron",
    "data/parts/semi_tractor_engine.ron",
    "data/parts/semi_tractor_fifth_wheel.ron",
    "data/parts/semi_tractor_frame.ron",
    "data/parts/semi_tractor_gearbox.ron",
    "data/parts/semi_tractor_hub.ron",
    "data/parts/semi_tractor_panel_door_l.ron",
    "data/parts/semi_tractor_panel_door_r.ron",
    "data/parts/semi_tractor_panel_hood.ron",
    "data/parts/semi_tractor_tyre_f.ron",
    "data/parts/semi_tractor_tyre_m.ron",
    "data/parts/semi_tractor_tyre_r.ron",
    "data/parts/tire_all_terrain.ron",
    "data/parts/tire_mud.ron",
    "data/parts/tire_sand_paddle.ron",
    "data/parts/tire_solid_industrial.ron",
    "data/parts/tire_street.ron",
    "data/parts/trailer_arm_f.ron",
    "data/parts/trailer_arm_r.ron",
    "data/parts/trailer_frame.ron",
    "data/parts/trailer_hub.ron",
    "data/parts/trailer_panel_door_rear.ron",
    "data/parts/trailer_tyre_f.ron",
    "data/parts/trailer_tyre_r.ron",
    "data/parts/trans_manual5.ron",
];

/// Every vehicle file: (repo path, text).
pub static VEHICLES: &[(&str, &str)] = files![
    "data/vehicles/ambulance.ron",
    "data/vehicles/armoured_car.ron",
    "data/vehicles/armoured_van.ron",
    "data/vehicles/box_body.ron",
    "data/vehicles/box_truck.ron",
    "data/vehicles/bus_chassis.ron",
    "data/vehicles/cab_truck.ron",
    "data/vehicles/city_bus.ron",
    "data/vehicles/locomotive.ron",
    "data/vehicles/panel_van.ron",
    "data/vehicles/pickup_4x4.ron",
    "data/vehicles/pickup_4x4_art.ron",
    "data/vehicles/police_sedan.ron",
    "data/vehicles/sedan.ron",
    "data/vehicles/semi_tractor.ron",
    "data/vehicles/trailer.ron",
];

/// Every loose prop file (FATE-109): `data/props/*.ron`.
pub static PROPS: &[(&str, &str)] =
    files!["data/props/loco_bogies.ron", "data/props/wreck_shell.ron",];

/// Every cargo file (FATE-32): the prefabs and `rules.ron`.
pub static CARGO: &[(&str, &str)] = files![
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

/// A loose prop by id, for example `prop.wreck_shell` (FATE-109).
pub fn prop(id: &str) -> Result<crate::props::PropDef, String> {
    for (path, text) in PROPS {
        let p = crate::props::PropDef::parse(text, path)?;
        if p.id == id {
            return Ok(p);
        }
    }
    Err(format!("no prop {id}"))
}

/// The cargo tuning.
pub fn cargo_rules() -> Result<fate_sim::cargo::CargoRules, VehicleError> {
    let (path, text) = CARGO
        .iter()
        .find(|(p, _)| p.ends_with("rules.ron"))
        .expect("rules.ron is embedded");
    fate_sim::cargo::CargoRules::parse(text, path)
}

/// The props' models (FATE-109): class `Prop` vehicles and `data/props`. Not
/// in the web build until FATE-119 streams vehicle art (the wasm budget is
/// 20 MB gzip), so props cannot spawn on the web yet.
#[cfg(not(target_arch = "wasm32"))]
pub static PROP_MODELS: &[(&str, &[u8])] = &[
    (
        "assets/vehicles/box_body/box_body.glb",
        include_bytes!("../../../assets/vehicles/box_body/box_body.glb"),
    ),
    (
        "assets/vehicles/bus_chassis/bus_chassis.glb",
        include_bytes!("../../../assets/vehicles/bus_chassis/bus_chassis.glb"),
    ),
    (
        "assets/vehicles/loco_bogies/loco_bogies.glb",
        include_bytes!("../../../assets/vehicles/loco_bogies/loco_bogies.glb"),
    ),
    (
        "assets/vehicles/locomotive/locomotive.glb",
        include_bytes!("../../../assets/vehicles/locomotive/locomotive.glb"),
    ),
    (
        "assets/vehicles/wreck_shell/wreck_shell.glb",
        include_bytes!("../../../assets/vehicles/wreck_shell/wreck_shell.glb"),
    ),
];
/// No prop models in the web build (see the native list).
#[cfg(target_arch = "wasm32")]
pub static PROP_MODELS: &[(&str, &[u8])] = &[];

/// Every glb a drivable vehicle or part references: (repo path, bytes).
pub static MODELS: &[(&str, &[u8])] = &[
    (
        "assets/vehicles/ambulance/ambulance.glb",
        include_bytes!("../../../assets/vehicles/ambulance/ambulance.glb"),
    ),
    (
        "assets/vehicles/armoured_car/armoured_car.glb",
        include_bytes!("../../../assets/vehicles/armoured_car/armoured_car.glb"),
    ),
    (
        "assets/vehicles/armoured_van/armoured_van.glb",
        include_bytes!("../../../assets/vehicles/armoured_van/armoured_van.glb"),
    ),
    (
        "assets/vehicles/box_truck/box_truck.glb",
        include_bytes!("../../../assets/vehicles/box_truck/box_truck.glb"),
    ),
    (
        "assets/vehicles/cab_truck/cab_truck.glb",
        include_bytes!("../../../assets/vehicles/cab_truck/cab_truck.glb"),
    ),
    (
        "assets/vehicles/city_bus/city_bus.glb",
        include_bytes!("../../../assets/vehicles/city_bus/city_bus.glb"),
    ),
    (
        "assets/vehicles/panel_van/panel_van.glb",
        include_bytes!("../../../assets/vehicles/panel_van/panel_van.glb"),
    ),
    (
        "assets/vehicles/pickup/pickup.glb",
        include_bytes!("../../../assets/vehicles/pickup/pickup.glb"),
    ),
    (
        "assets/vehicles/police_sedan/police_sedan.glb",
        include_bytes!("../../../assets/vehicles/police_sedan/police_sedan.glb"),
    ),
    (
        "assets/vehicles/sedan/sedan.glb",
        include_bytes!("../../../assets/vehicles/sedan/sedan.glb"),
    ),
    (
        "assets/vehicles/semi_tractor/semi_tractor.glb",
        include_bytes!("../../../assets/vehicles/semi_tractor/semi_tractor.glb"),
    ),
    (
        "assets/vehicles/trailer/trailer.glb",
        include_bytes!("../../../assets/vehicles/trailer/trailer.glb"),
    ),
];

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
    for (path, bytes) in MODELS.iter().chain(PROP_MODELS) {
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
