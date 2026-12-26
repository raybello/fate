//! Criterion bench: cost of one 60 Hz tick (4 substeps) of `bench.vehicles30`
//! after 120 ticks of settling and driving. Single-threaded.
#![allow(missing_docs)]

use criterion::{Criterion, criterion_group, criterion_main};
use fate_sim::bench::{self, SceneParams};
use fate_sim::*;

fn bench_engine<W: PhysicsWorld>(c: &mut Criterion, name: &str, mut w: W) {
    let cfg = StepConfig::default();
    let mut scene = bench::vehicles30(&mut w, &SceneParams::default());
    let mut events = Vec::new();
    let mut tick = 0u32;
    while tick < 120 {
        scene.drive(&mut w, tick);
        w.step(&cfg, &mut events);
        tick += 1;
    }
    let mut g = c.benchmark_group("vehicles30");
    g.sample_size(100);
    g.bench_function(name, |b| {
        b.iter(|| {
            scene.drive(&mut w, tick);
            events.clear();
            w.step(&cfg, &mut events);
            tick += 1;
        })
    });
    g.finish();
}

fn step(c: &mut Criterion) {
    bench_engine(c, "step_60hz_4substeps", RapierWorld::new());
    #[cfg(feature = "jolt")]
    bench_engine(c, "jolt_step_60hz_4substeps", JoltWorld::new());
}

criterion_group!(benches, step);
criterion_main!(benches);
