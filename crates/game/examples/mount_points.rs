//! Where weapon mounts can sit on each vehicle (FATE-109): the top of the
//! hood and of the roof, in vehicle space, from the vehicle model's meshes.
//!
//! ```text
//! cargo run --release -p fate-game --example mount_points -- sedan city_bus ...
//! ```
//!
//! Prints `<id> <node> top (x, y, z) z-range (front, back)` for each roof or
//! hood node found: x and z are the centre of the top 5 cm of the mesh.

use fate_game::content;
use fate_sim::vehicle::iso_mul;

fn main() {
    let lib = content::library().expect("parts");
    for id in std::env::args().skip(1) {
        let def = content::vehicle(&format!("vehicle.{id}")).expect("vehicle");
        let Some(model) = def.model.as_ref().and_then(|p| lib.models.get(p)) else {
            println!("{id}: no model");
            continue;
        };
        for name in ["panel_hood", "panel_roof", "frame", "body", "body_sleeper"] {
            let Some(n) = model.node(name) else { continue };
            let pts: Vec<_> = n
                .points
                .iter()
                .map(|p| iso_mul(&n.world, &fate_sim::Isometry::from_pos(*p)).pos)
                .collect();
            let Some(top) = pts.iter().map(|p| p.y).reduce(f32::max) else {
                continue;
            };
            let band: Vec<_> = pts.iter().filter(|p| p.y >= top - 0.05).collect();
            let k = band.len() as f32;
            let x = band.iter().map(|p| p.x).sum::<f32>() / k;
            let z = band.iter().map(|p| p.z).sum::<f32>() / k;
            let z0 = band.iter().map(|p| p.z).reduce(f32::min).unwrap_or(z);
            let z1 = band.iter().map(|p| p.z).reduce(f32::max).unwrap_or(z);
            println!("{id} {name} top ({x:.3}, {top:.3}, {z:.3}) z-range ({z0:.2}, {z1:.2})");
        }
    }
}
