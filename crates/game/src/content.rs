//! Game content compiled into the binary, so the web client and the headless
//! runner see the same data without file access: every `data/parts/*.ron`,
//! `data/vehicles/*.ron` and the glb models they use. A test checks the lists
//! against the directories.

use std::collections::BTreeSet;

use fate_sim::vehicle::{MeshRef, PartLibrary, VehicleDef, VehicleError};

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
    "data/parts/crane_k51_boom.ron",
    "data/parts/crane_k51_frame.ron",
    "data/parts/crane_k51_hook.ron",
    "data/parts/crane_k51_turntable.ron",
    "data/parts/crane_k51_tyre_f.ron",
    "data/parts/crane_k51_tyre_r.ron",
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
    "data/parts/weapon_mg_light_balanced.ron",
    "data/parts/weapon_mg_light_heavy.ron",
    "data/parts/weapon_mg_light_rapid.ron",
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
    "data/vehicles/crane_k51.ron",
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
    "data/cargo/pipe_section.ron",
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

/// (repo path, geometry-only glb) per model. The web build carries the
/// paths only: its client fetches each copy when a scene needs it and hands
/// it over with [`provide_model`] before the scene is built (FATE-132, the
/// wasm diet). Native, the tests and the goldens embed the bytes.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! sim_models {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!(env!("OUT_DIR"), "/sim/", $path)))),*]
    };
}

#[cfg(target_arch = "wasm32")]
macro_rules! sim_models {
    ($($path:literal),* $(,)?) => {
        &[$(($path, &[])),*]
    };
}

/// Streamed sim models handed over by the web client, by repo path.
static STREAMED: std::sync::Mutex<std::collections::BTreeMap<&'static str, &'static [u8]>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Bumped by each [`provide_model`] that adds a model.
static STREAMED_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Every sim model path: vehicles, props and weapons.
pub fn model_paths() -> impl Iterator<Item = &'static str> {
    MODELS
        .iter()
        .chain(PROP_MODELS)
        .chain(WEAPON_MODELS)
        .map(|(p, _)| *p)
}

/// The geometry-only glb at `path`: embedded, or handed over by the web
/// client. `None` for an unknown path or a copy not streamed in yet.
pub fn model_bytes(path: &str) -> Option<&'static [u8]> {
    let (p, b) = MODELS
        .iter()
        .chain(PROP_MODELS)
        .chain(WEAPON_MODELS)
        .find(|(p, _)| *p == path)?;
    if !b.is_empty() {
        return Some(b);
    }
    let s = STREAMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    s.get(p).copied()
}

/// Hands over the geometry-only glb of a streamed sim model (web; the
/// packaging scripts copy them to `assets/sim/<path>`). Unknown paths and
/// models already present are ignored. Libraries built afterwards include
/// it ([`library`], [`crate::garage::library`]).
pub fn provide_model(path: &str, bytes: Vec<u8>) {
    let Some(p) = model_paths().find(|p| *p == path) else {
        return;
    };
    if model_bytes(p).is_some() {
        return;
    }
    let mut s = STREAMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    s.insert(p, Box::leak(bytes.into_boxed_slice()));
    STREAMED_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Changes whenever a streamed model arrives, so a cached library can tell
/// it is missing one.
pub fn models_generation() -> u64 {
    STREAMED_GEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// The sim models (repo paths) a vehicle definition uses: its own model and
/// the mesh of its frame and every mounted part.
pub fn vehicle_models(def: &VehicleDef, lib: &PartLibrary) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(m) = &def.model {
        out.insert(m.clone());
    }
    let mut part = |id: &str, suffix: &str| {
        if let Some(p) = lib.parts.get(id)
            && let MeshRef::Node { path, .. } = p.mesh_ref_for(suffix)
        {
            out.insert(path);
        }
    };
    part(&def.frame, "");
    for m in &def.mounts {
        part(&m.part, &m.suffix);
    }
    out
}

/// The sim models (repo paths) the player's garage can spawn: every owned
/// vehicle as fitted, weapons included (FATE-132: the web client fetches
/// them from the save before the scene uses them).
pub fn garage_models(garage: &crate::garage::Garage, lib: &PartLibrary) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for v in &garage.vehicles {
        if let Ok(base) = vehicle(&v.loadout.vehicle) {
            out.extend(vehicle_models(&v.loadout.def(&base), lib));
        }
    }
    out
}

/// The sim model (repo path) of part `id`'s mesh, if it has one.
pub fn part_model(id: &str, lib: &PartLibrary) -> Option<String> {
    match lib.parts.get(id)?.mesh_ref() {
        MeshRef::Node { path, .. } => Some(path),
        _ => None,
    }
}

/// The weapons' models (FATE-49), geometry only like [`MODELS`].
pub static WEAPON_MODELS: &[(&str, &[u8])] = sim_models![
    "assets/weapons/mg_balanced/mg_balanced.glb",
    "assets/weapons/mg_heavy/mg_heavy.glb",
    "assets/weapons/mg_rapid/mg_rapid.glb",
];

/// The props' models (FATE-109): class `Prop` vehicles, `data/props` and
/// `data/structures` (FATE-98),
/// geometry only like [`MODELS`] (FATE-119), in every build including the
/// web, where the full glbs stream in for drawing.
pub static PROP_MODELS: &[(&str, &[u8])] = sim_models![
    "assets/props/garage_bay/garage_bay.glb",
    "assets/props/parts_shelf/parts_shelf.glb",
    "assets/vehicles/box_body/box_body.glb",
    "assets/vehicles/bus_chassis/bus_chassis.glb",
    "assets/vehicles/loco_bogies/loco_bogies.glb",
    "assets/vehicles/locomotive/locomotive.glb",
    "assets/vehicles/wreck_shell/wreck_shell.glb",
];

/// Every glb a part or vehicle references, as the sim reads it: (repo
/// path, geometry-only glb bytes). `build.rs` strips the textures, normals
/// and UVs (FATE-119); the node tree, positions and triangles are the
/// source's, so the sim loads the same `Model`. Clients load the full glb
/// for drawing from `assets/` (native) or over fetch (web).
pub static MODELS: &[(&str, &[u8])] = sim_models![
    "assets/vehicles/ambulance/ambulance.glb",
    "assets/vehicles/armoured_car/armoured_car.glb",
    "assets/vehicles/armoured_van/armoured_van.glb",
    "assets/vehicles/box_truck/box_truck.glb",
    "assets/vehicles/cab_truck/cab_truck.glb",
    "assets/vehicles/city_bus/city_bus.glb",
    "assets/vehicles/crane_k51/crane_k51.glb",
    "assets/vehicles/panel_van/panel_van.glb",
    "assets/vehicles/pickup/pickup.glb",
    "assets/vehicles/police_sedan/police_sedan.glb",
    "assets/vehicles/sedan/sedan.glb",
    "assets/vehicles/semi_tractor/semi_tractor.glb",
    "assets/vehicles/trailer/trailer.glb",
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
    let mut b = LibraryBuild::default();
    while !b.step()? {}
    Ok(b.lib)
}

/// [`library`] a file at a time (FATE-65).
#[derive(Default)]
pub struct LibraryBuild {
    /// The library so far.
    pub lib: PartLibrary,
    next: usize,
}

impl LibraryBuild {
    /// Adds the next part or model; true once there are no more.
    pub fn step(&mut self) -> Result<bool, VehicleError> {
        let i = self.next;
        self.next += 1;
        if let Some(part) = PARTS.get(i) {
            self.lib.add_parts([*part])?;
            return Ok(false);
        }
        let Some(path) = model_paths().nth(i - PARTS.len()) else {
            return Ok(true);
        };
        // On the web, only the models streamed in so far (FATE-132).
        if let Some(bytes) = model_bytes(path) {
            self.lib.add_model(path, bytes)?;
        }
        Ok(false)
    }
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
        assert_eq!(cargo_library().expect("cargo").items.len(), 5);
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

    /// The weapons' embedded glbs keep only their hull meshes (FATE-49): the
    /// node tree, the transforms and the hulls match the full files.
    #[test]
    fn stripped_weapon_models_keep_tree_and_hulls() {
        use fate_sim::vehicle::Model;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (path, stripped) in WEAPON_MODELS {
            let full = std::fs::read(root.join(path)).expect("source glb");
            assert!(stripped.len() * 10 < full.len(), "{path}: not stripped");
            let s = Model::from_glb(stripped, path).expect("stripped");
            let f = Model::from_glb(&full, path).expect("full");
            assert_eq!(
                s.nodes.keys().collect::<Vec<_>>(),
                f.nodes.keys().collect::<Vec<_>>(),
                "{path}"
            );
            for (name, n) in &f.nodes {
                let m = &s.nodes[name];
                assert_eq!((m.world, &m.parent), (n.world, &n.parent), "{path}#{name}");
                if name.starts_with("COL_") {
                    assert_eq!(m.points, n.points, "{path}#{name}");
                } else {
                    assert!(m.points.is_empty(), "{path}#{name} kept its mesh");
                }
            }
        }
    }

    /// The weapon glbs (FATE-49) follow the moving-assets rule and the
    /// weapon budget: `base`, `yoke` and `gun` nodes in that chain, a hull of
    /// at most 64 points on each, the four anchors, 3–8k triangles and at
    /// most 1 MB; and each weapon part's pivot and muzzle match its anchors.
    #[test]
    fn weapon_models_have_their_moving_parts() {
        use fate_sim::vehicle::Model;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lib = library().expect("library");
        for (path, _) in WEAPON_MODELS {
            let full = std::fs::read(root.join(path)).expect("glb");
            assert!(full.len() <= 1 << 20, "{path}: {} bytes", full.len());
            let m = Model::from_glb(&full, path).expect("parse");
            let parent = |n: &str| m.node(n).and_then(|x| x.parent.clone());
            assert_eq!(parent("yoke").as_deref(), Some("base"), "{path}");
            assert_eq!(parent("gun").as_deref(), Some("yoke"), "{path}");
            for (hull, part) in [
                ("COL_base", "base"),
                ("COL_yoke", "yoke"),
                ("COL_gun", "gun"),
            ] {
                let n = m.node(hull).unwrap_or_else(|| panic!("{path}: no {hull}"));
                assert_eq!(n.parent.as_deref(), Some(part), "{path}: {hull}");
                assert!((4..=64).contains(&n.points.len()), "{path}: {hull}");
            }
            for a in [
                "ANCHOR_mount",
                "ANCHOR_yaw",
                "ANCHOR_pitch",
                "ANCHOR_muzzle",
            ] {
                assert!(m.node(a).is_some(), "{path}: no {a}");
            }
            let tris: usize = ["base", "yoke", "gun"]
                .iter()
                .map(|n| m.node(n).map_or(0, |x| x.triangles.1.len()))
                .sum();
            assert!((3000..=8000).contains(&tris), "{path}: {tris} triangles");
            // The part that draws it: its pivot and muzzle are the anchors'.
            let part = lib
                .parts
                .values()
                .find(|p| p.mesh.starts_with(path))
                .unwrap_or_else(|| panic!("no part uses {path}"));
            let w = part.weapon().expect("weapon stats");
            let at = |n: &str| m.node(n).expect("anchor").world.pos;
            let pivot = at("ANCHOR_pitch") - at("ANCHOR_mount");
            let muzzle = at("ANCHOR_muzzle") - at("ANCHOR_pitch");
            assert!(
                pivot.distance(w.pitch_pivot_m.into()) < 1e-3,
                "{path}: pivot {pivot}"
            );
            assert!(
                muzzle.distance(w.muzzle_m.into()) < 1e-3,
                "{path}: muzzle {muzzle}"
            );
        }
    }

    /// Construction machines (data/garage.ron) have no weapon mounts
    /// (spec 07a §10).
    #[test]
    fn construction_machines_have_no_weapon_mounts() {
        let rules = crate::garage::GarageRules::builtin();
        for id in &rules.construction {
            let v = vehicle(id).expect("construction vehicle");
            assert!(v.weapon_mounts.is_empty(), "{id} has weapon mounts");
        }
    }

    /// The embedded geometry-only glbs load the same sim `Model` as the
    /// full files in `assets/`, so hulls, anchors and goldens are unchanged.
    #[test]
    fn stripped_models_match_the_sources() {
        use fate_sim::vehicle::Model;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (path, stripped) in MODELS.iter().chain(PROP_MODELS) {
            let full = std::fs::read(root.join(path)).expect("source glb");
            assert!(stripped.len() * 2 < full.len(), "{path}: not stripped");
            assert_eq!(
                Model::from_glb(stripped, path).expect("stripped"),
                Model::from_glb(&full, path).expect("full"),
                "{path}"
            );
        }
    }
}
