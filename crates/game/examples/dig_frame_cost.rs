//! FATE-131 round 3 item 4: what a dig costs the frame when the chunks it
//! changes are on screen, measured on one thread as the single-threaded web
//! build runs it.
//!
//! ```text
//! cargo run --release -p fate-game --example dig_frame_cost
//! ```
//!
//! Plays `test.dig.drive` headless. For every tick it times the sim tick
//! (the edits, the collider swaps and everything else), and the remesh of
//! each chunk the tick made dirty, gathered and meshed one after another.
//! Prints the ticks whose sim plus remesh cost is in the top 2 %, with the
//! split, and per edit tick: chunks remeshed, gather and mesh ms, and the
//! collider work the tick did.

use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios;
use fate_game::terrain::Terrain;
use fate_world::mesher::{MeshInput, MeshOptions, surface_nets};
use fate_world::world_data::ChunkEvent;

fn main() {
    let mut s = scenarios::make("test.dig.drive").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    app.world.resource_mut::<Terrain>().keep_events = true;
    app.world.resource_mut::<Terrain>().events.clear();
    let mut rows = Vec::new();
    for t in 0..720u32 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        let t0 = Instant::now();
        app.step_ticks(1);
        let sim_ms = t0.elapsed().as_secs_f64() * 1e3;
        let mut tr = app.world.resource_mut::<Terrain>();
        let events = std::mem::take(&mut tr.events);
        let dirty: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                ChunkEvent::Dirty(c) => Some(*c),
                _ => None,
            })
            .collect();
        let tr = app.world.resource::<Terrain>();
        let (mut gather_ms, mut mesh_ms, mut tris) = (0.0, 0.0, 0usize);
        for c in &dirty {
            let g0 = Instant::now();
            let Some(input) = MeshInput::gather(&tr.world, *c) else {
                continue;
            };
            gather_ms += g0.elapsed().as_secs_f64() * 1e3;
            let m0 = Instant::now();
            let mesh = surface_nets(&input, MeshOptions::default());
            mesh_ms += m0.elapsed().as_secs_f64() * 1e3;
            tris += mesh.indices.len() / 3;
        }
        let col = tr.colliders.history.last().copied().unwrap_or_default();
        rows.push((
            t,
            sim_ms,
            dirty.len(),
            gather_ms,
            mesh_ms,
            tris,
            col.ms,
            col.rebuilds,
        ));
    }
    let mut total: Vec<f64> = rows.iter().map(|r| r.1 + r.3 + r.4).collect();
    total.sort_by(f64::total_cmp);
    let cut = total[total.len() * 98 / 100];
    println!(
        "| Tick | Sim (ms) | Colliders (ms, rebuilds) | Dirty chunks | Gather (ms) | Mesh (ms) | Triangles |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for r in &rows {
        if r.1 + r.3 + r.4 >= cut {
            println!(
                "| {} | {:.2} | {:.2}, {} | {} | {:.2} | {:.2} | {} |",
                r.0, r.1, r.6, r.7, r.2, r.3, r.4, r.5
            );
        }
    }
    let edits: Vec<_> = rows.iter().filter(|r| r.2 > 0).collect();
    let n = edits.len().max(1) as f64;
    println!(
        "edit ticks {}: mean dirty {:.1}, gather {:.2} ms, mesh {:.2} ms, per chunk {:.2} ms; sim {:.2} ms (colliders {:.2} ms)",
        edits.len(),
        edits.iter().map(|r| r.2 as f64).sum::<f64>() / n,
        edits.iter().map(|r| r.3).sum::<f64>() / n,
        edits.iter().map(|r| r.4).sum::<f64>() / n,
        edits.iter().map(|r| r.4 / r.2 as f64).sum::<f64>() / n,
        edits.iter().map(|r| r.1).sum::<f64>() / n,
        edits.iter().map(|r| f64::from(r.6)).sum::<f64>() / n,
    );
}
