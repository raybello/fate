//! FATE-128: `data/foliage.ron`, `data/worldgen.ron`, `data/roadside.ron`, `data/landmarks.ron`,
//! `data/ambient.ron`, `data/weather.ron` (FATE-160) and `data/ground_decals.ron`
//! (FATE-161) as Rust
//! constructors for wasm32, so the browser build carries no RON
//! deserializer for them (their visitors were about 15 KB of gzip). Native
//! builds parse the files at run time, and tests check the two agree, so
//! the data files stay the one source.

use std::fmt::Write;

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    cell_m: f32,
    forest_scale_m: f32,
    forest_from: f32,
    forest_full: f32,
    route_clear_m: f32,
    root_m: f32,
    #[serde(default = "gs")]
    group_scale_m: f32,
    #[serde(default = "ge")]
    group_edge: f32,
    grass: Grass,
    species: Vec<Species>,
}

fn gs() -> f32 {
    1600.0
}

fn ge() -> f32 {
    0.08
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grass {
    cell_m: f32,
    spacing_m: f32,
    height_m: (f32, f32),
    road_clear_m: f32,
    max_slope: f32,
    sway_m: f32,
    plains: (f32, f32, f32),
    hills: (f32, f32, f32),
    mesa: (f32, f32, f32),
}

#[derive(Deserialize, Debug)]
enum Kind {
    Tree,
    Rock,
    Bush,
    Prop,
    Litter,
}

#[derive(Deserialize, Debug)]
enum Biome {
    Plains,
    RockyHills,
    Mesa,
}

#[derive(Deserialize)]
enum Collider {
    Trunk {
        radius_m: f32,
        height_m: f32,
    },
    Box {
        half_m: (f32, f32, f32),
        centre_m: f32,
    },
    Ball {
        radius_m: f32,
        centre_m: f32,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Species {
    id: String,
    model: (String, String),
    kind: Kind,
    biomes: Vec<Biome>,
    per_ha: f32,
    forest: f32,
    scale: (f32, f32),
    max_slope: f32,
    road_clear_m: f32,
    collider: Option<Collider>,
    sway_m: f32,
    #[serde(default)]
    group: Option<(String, u8, u8)>,
    #[serde(default)]
    min_slope: f32,
    #[serde(default)]
    face_downhill: bool,
    #[serde(default)]
    sink_m: f32,
    #[serde(default)]
    satellites: Option<Satellites>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Satellites {
    species: String,
    count_min: u8,
    count_max: u8,
    radius_m: f32,
    downhill_m: f32,
}

/// The struct type at each path of `data/worldgen.ron`.
fn worldgen_type(path: &str) -> &'static str {
    match path {
        "" => "WorldgenParams",
        "continent" => "ContinentParams",
        "mountains" | "detail" => "NoiseLayer",
        "biomes" => "BiomeParams",
        "rivers" => "RiverParams",
        "surface" => "SurfaceParams",
        "ores" => "OreParams",
        "ores.kinds" => "OreKind",
        "town" => "TownParams",
        "settlement" => "SettlementParams",
        "caves" => "CaveParams",
        "open_world" => "OpenWorldParams",
        "open_world.uplands" => "UplandParams",
        "open_world.valleys" => "ValleyParams",
        "open_world.mesas" => "MesaParams",
        "open_world.roads" => "crate::roads::RoadParams",
        other => panic!("data/worldgen.ron: no type for `{other}`"),
    }
}

/// The struct type at each path of `data/roadside.ron`.
fn roadside_type(path: &str) -> &'static str {
    match path {
        "" => "RoadsideParams",
        "power" => "PowerParams",
        "rails" => "RailParams",
        "signs" => "SignParams",
        "wrecks" => "WreckParams",
        "fences" => "FenceParams",
        "outposts" => "OutpostParams",
        "strays" => "StrayParams",
        "strays.items" => "StrayItem",
        "strays.camps" => "CampParams",
        other => panic!("data/roadside.ron: no type for `{other}`"),
    }
}

/// The struct type at each path of `data/world_look.ron`.
fn look_type(path: &str) -> &'static str {
    match path {
        "" => "LookParams",
        "times" => "TimeLooks",
        "times.dawn" | "times.noon" | "times.dusk" | "times.night" => "TimeLook",
        "biomes" => "BiomeLooks",
        "biomes.plains" | "biomes.hills" | "biomes.mesa" => "BiomeLook",
        other => panic!("data/world_look.ron: no type for `{other}`"),
    }
}

/// The struct type at each path of `data/landmarks.ron`.
fn landmarks_type(path: &str) -> &'static str {
    match path {
        "" => "LandmarkParams",
        "kinds" => "LandmarkKind",
        "kinds.parts" => "LandmarkPart",
        "kinds.scatter" => "LandmarkScatter",
        "kinds.loot" => "LandmarkLoot",
        "kinds.moments" => "LandmarkMoment",
        other => panic!("data/landmarks.ron: no type for `{other}`"),
    }
}

/// The struct type at each path of `data/ambient.ron`.
fn ambient_type(path: &str) -> &'static str {
    match path {
        "" => "AmbientParams",
        "dust" => "DustParams",
        "leaves" => "LeafParams",
        "birds" => "BirdParams",
        "glow" => "GlowParams",
        "moments" => "MomentParams",
        other => panic!("data/ambient.ron: no type for `{other}`"),
    }
}

/// The struct type at each path of `data/weather.ron`.
fn weather_type(path: &str) -> &'static str {
    match path {
        "" => "WeatherParams",
        "dust" => "DustStormParams",
        "rain" => "RainParams",
        other => panic!("data/weather.ron: no type for `{other}`"),
    }
}

/// The struct type at each path of `data/ground_decals.ron`.
fn ground_decals_type(path: &str) -> &'static str {
    match path {
        "" => "GroundDecalParams",
        "paint" => "PaintParams",
        "cracks" | "potholes" | "oil" => "ScatterParams",
        "skids" => "SkidParams",
        "scorch" => "ScorchParams",
        other => panic!("data/ground_decals.ron: no type for `{other}`"),
    }
}

/// `v` at `path` of a data file as a Rust expression, with `ty` naming the
/// struct at each path.
fn emit(v: &ron::Value, path: &str, field: &str, o: &mut String, ty: fn(&str) -> &'static str) {
    match v {
        ron::Value::Map(m) => {
            let _ = write!(o, "{} {{ ", ty(path));
            for (k, val) in m.iter() {
                let ron::Value::String(k) = k else {
                    panic!("data/worldgen.ron: a key at `{path}` is not a name")
                };
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                let _ = write!(o, "{k}: ");
                emit(val, &child, k, o, ty);
                o.push_str(", ");
            }
            o.push('}');
        }
        ron::Value::Seq(items) => {
            o.push_str("vec![");
            for it in items {
                emit(it, path, field, o, ty);
                o.push_str(", ");
            }
            o.push(']');
        }
        ron::Value::String(s) if field == "material" => {
            let _ = write!(o, "Material::{s}");
        }
        ron::Value::String(s) => {
            let _ = write!(o, "{s:?}.to_string()");
        }
        ron::Value::Number(n) => {
            let f = n.into_f64();
            if f.fract() == 0.0 && !format!("{n:?}").contains('F') {
                let _ = write!(o, "{}", f as i64);
            } else {
                // The f32 the native parse gets, printed so it reads back
                // exactly.
                let _ = write!(o, "{:?}_f32", f as f32);
            }
        }
        ron::Value::Bool(b) => {
            let _ = write!(o, "{b}");
        }
        other => panic!("data/worldgen.ron: `{path}` holds {other:?}"),
    }
}

fn worldgen() {
    let path = "../../data/worldgen.ron";
    println!("cargo:rerun-if-changed={path}");
    let src = std::fs::read_to_string(path).expect("data/worldgen.ron");
    // Bare enum names (the ores' materials) become strings, which a
    // `ron::Value` can hold.
    let src: String = src
        .lines()
        .map(|l| match l.find("material: ") {
            Some(i) => {
                let (a, b) = l.split_at(i + "material: ".len());
                let end = b.find([',', ')']).unwrap_or(b.len());
                format!("{a}\"{}\"{}", &b[..end], &b[end..])
            }
            None => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let v: ron::Value = ron::from_str(&src).expect("data/worldgen.ron is valid");
    let mut o = String::new();
    emit(&v, "", "", &mut o, worldgen_type);
    let out =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("worldgen_data.rs");
    std::fs::write(out, o).expect("write worldgen_data.rs");
}

/// A data file (FATE-128: `roadside`, `ambient`) as code, in
/// `OUT_DIR/<name>_data.rs`.
fn generic(name: &str, ty: fn(&str) -> &'static str) {
    let path = format!("../../data/{name}.ron");
    println!("cargo:rerun-if-changed={path}");
    let src = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("data/{name}.ron"));
    let v: ron::Value =
        ron::from_str(&src).unwrap_or_else(|e| panic!("data/{name}.ron is valid: {e}"));
    let mut o = String::new();
    emit(&v, "", "", &mut o, ty);
    let out = std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR"))
        .join(format!("{name}_data.rs"));
    std::fs::write(out, o).unwrap_or_else(|_| panic!("write {name}_data.rs"));
}

fn main() {
    worldgen();
    generic("roadside", roadside_type);
    generic("ambient", ambient_type);
    generic("weather", weather_type);
    generic("ground_decals", ground_decals_type);
    generic("world_look", look_type);
    generic("landmarks", landmarks_type);
    let path = "../../data/foliage.ron";
    println!("cargo:rerun-if-changed={path}");
    let src = std::fs::read_to_string(path).expect("data/foliage.ron");
    let f: File = ron::from_str(&src).expect("data/foliage.ron is valid");
    let g = &f.grass;
    let mut o = String::new();
    let _ = write!(
        o,
        "FoliageParams {{ version: {}, cell_m: {:?}, forest_scale_m: {:?}, forest_from: {:?}, forest_full: {:?}, route_clear_m: {:?}, root_m: {:?}, group_scale_m: {:?}, group_edge: {:?}, grass: GrassParams {{ cell_m: {:?}, spacing_m: {:?}, height_m: {:?}, road_clear_m: {:?}, max_slope: {:?}, sway_m: {:?}, plains: {:?}, hills: {:?}, mesa: {:?} }}, species: vec![",
        f.version,
        f.cell_m,
        f.forest_scale_m,
        f.forest_from,
        f.forest_full,
        f.route_clear_m,
        f.root_m,
        f.group_scale_m,
        f.group_edge,
        g.cell_m,
        g.spacing_m,
        g.height_m,
        g.road_clear_m,
        g.max_slope,
        g.sway_m,
        g.plains,
        g.hills,
        g.mesa
    );
    for s in &f.species {
        let collider = match &s.collider {
            None => "None".to_string(),
            Some(Collider::Trunk { radius_m, height_m }) => {
                format!(
                    "Some(FoliageCollider::Trunk {{ radius_m: {radius_m:?}, height_m: {height_m:?} }})"
                )
            }
            Some(Collider::Box { half_m, centre_m }) => {
                format!(
                    "Some(FoliageCollider::Box {{ half_m: {half_m:?}, centre_m: {centre_m:?} }})"
                )
            }
            Some(Collider::Ball { radius_m, centre_m }) => {
                format!(
                    "Some(FoliageCollider::Ball {{ radius_m: {radius_m:?}, centre_m: {centre_m:?} }})"
                )
            }
        };
        let biomes: Vec<String> = s.biomes.iter().map(|b| format!("Biome::{b:?}")).collect();
        let group = match &s.group {
            None => "None".to_string(),
            Some((n, b, c)) => format!("Some(({n:?}.to_string(), {b}, {c}))"),
        };
        let satellites = match &s.satellites {
            None => "None".to_string(),
            Some(t) => format!(
                "Some(Satellites {{ species: {:?}.to_string(), count_min: {}, count_max: {}, radius_m: {:?}, downhill_m: {:?} }})",
                t.species, t.count_min, t.count_max, t.radius_m, t.downhill_m
            ),
        };
        let _ = write!(
            o,
            "FoliageSpecies {{ id: {:?}.to_string(), model: ({:?}.to_string(), {:?}.to_string()), kind: FoliageKind::{:?}, biomes: vec![{}], per_ha: {:?}, forest: {:?}, scale: {:?}, max_slope: {:?}, road_clear_m: {:?}, collider: {}, sway_m: {:?}, group: {}, min_slope: {:?}, face_downhill: {}, sink_m: {:?}, satellites: {} }},",
            s.id,
            s.model.0,
            s.model.1,
            s.kind,
            biomes.join(", "),
            s.per_ha,
            s.forest,
            s.scale,
            s.max_slope,
            s.road_clear_m,
            collider,
            s.sway_m,
            group,
            s.min_slope,
            s.face_downhill,
            s.sink_m,
            satellites
        );
    }
    o.push_str("] }");
    let out =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("foliage_data.rs");
    std::fs::write(out, o).expect("write foliage_data.rs");
}
