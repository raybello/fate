//! Solves where each vehicle's frame centre of mass must sit (FATE-109) so the
//! whole vehicle's centre of mass is on the centreline, at a target height
//! above the ground and with a target share of its weight on the front axle.
//! The other parts count at their body origins.
//!
//! ```text
//! cargo run --release -p fate-game --example frame_com -- sedan:0.55:0.60 ...
//! ```
//!
//! Prints `<id> <x> <y> <z>` (vehicle space, m) and the static rollover
//! threshold `T / 2h` for the result.

use fate_core::App;
use fate_game::{content, physics, vehicle};
use fate_sim::Isometry;

fn main() {
    for arg in std::env::args().skip(1) {
        let mut it = arg.split(':');
        let (Some(id), Some(h), Some(front)) = (it.next(), it.next(), it.next()) else {
            panic!("expected id:height:front_share, got {arg}");
        };
        let (h, front): (f32, f32) = (h.parse().expect("height"), front.parse().expect("share"));
        let mut app = App::new();
        physics::install(&mut app);
        vehicle::install(&mut app);
        let lib = content::library().expect("parts");
        let def = content::vehicle(&format!("vehicle.{id}")).expect("vehicle");
        vehicle::spawn_vehicle(&mut app, &def, &lib, Isometry::IDENTITY).expect("assemble");
        let v = app.world.resource::<vehicle::Vehicles>();
        let a = &v.0[0].assembly;
        let ground = a
            .wheels
            .iter()
            .map(|w| a.parts[w.part].pose_vs.pos.y - w.radius)
            .fold(f32::MAX, f32::min);
        let axle_z = |axle: char| {
            let z: Vec<f32> = a
                .wheels
                .iter()
                .filter(|w| w.axle == axle)
                .map(|w| a.parts[w.part].pose_vs.pos.z)
                .collect();
            z.iter().sum::<f32>() / z.len().max(1) as f32
        };
        let zf = axle_z('f');
        let rear: Vec<f32> = a
            .wheels
            .iter()
            .filter(|w| w.axle != 'f')
            .map(|w| a.parts[w.part].pose_vs.pos.z)
            .collect();
        let zr = rear.iter().sum::<f32>() / rear.len().max(1) as f32;
        let target_z = zf + (1.0 - front) * (zr - zf);
        let total: f32 = a.parts.iter().map(|p| p.mass).sum();
        let frame = &a.parts[0];
        let (mut sx, mut sy, mut sz) = (0.0_f32, 0.0_f32, 0.0_f32);
        for p in &a.parts[1..] {
            sx += p.mass * p.pose_vs.pos.x;
            sy += p.mass * p.pose_vs.pos.y;
            sz += p.mass * p.pose_vs.pos.z;
        }
        let solve = |target: f32, s: f32| (total * target - s) / frame.mass;
        let (x, y, z) = (solve(0.0, sx), solve(ground + h, sy), solve(target_z, sz));
        let xs: Vec<f32> = a
            .wheels
            .iter()
            .map(|w| a.parts[w.part].pose_vs.pos.x)
            .collect();
        let track = xs.iter().copied().fold(f32::MIN, f32::max)
            - xs.iter().copied().fold(f32::MAX, f32::min);
        println!("{id} {x:.4} {y:.4} {z:.4}");
        eprintln!("{id}: T/2h {:.2} g", track / (2.0 * h));
    }
}
