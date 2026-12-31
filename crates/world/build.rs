//! FATE-128: `data/foliage.ron` as a Rust constructor for wasm32, so the
//! browser build carries no RON deserializer for it (about 30 KB gzip).
//! Native builds parse the file at run time, and a test checks the two
//! agree, so the data file stays the one source.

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
}

fn main() {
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
        let _ = write!(
            o,
            "FoliageSpecies {{ id: {:?}.to_string(), model: ({:?}.to_string(), {:?}.to_string()), kind: FoliageKind::{:?}, biomes: vec![{}], per_ha: {:?}, forest: {:?}, scale: {:?}, max_slope: {:?}, road_clear_m: {:?}, collider: {}, sway_m: {:?}, group: {} }},",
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
            group
        );
    }
    o.push_str("] }");
    let out =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("foliage_data.rs");
    std::fs::write(out, o).expect("write foliage_data.rs");
}
