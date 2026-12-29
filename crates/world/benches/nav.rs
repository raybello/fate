//! FATE-126 navmesh build benchmark, on one core.
//!
//! ```text
//! cargo bench -p fate-world --bench nav -- [--out nav.json]
//! ```
//!
//! Builds the 64 tiles of a 128 m square of test terrain with 12 craters,
//! and the 25 tiles around seed 1's nearest cave district, 5 times each.
//! A tile's time is the median of its 5 runs, gathering the samples
//! included. Checked against `[world]` in `perf-budgets.toml`:
//! `nav_build_ms` is the median over the tiles, `nav_build_max_ms` the
//! slowest tile. CI also runs it as wasm32-wasip1 (`*_wasm_ms`).
//!
//! Then path queries over 256 × 256 m of the hills with 169 steep pits: 200
//! routes of about 100 to 200 m, each the search plus the string pulling, and
//! 1,000 nearest-point and ray queries. `nav_path_ms` is the median route,
//! `nav_path_max_ms` the slowest (each the median of 5 runs).
//!
//! Swarms on the same ground: 24 and 200 agents chase a target that drives
//! around a 60 m square at 12 m/s for 1,200 ticks. `nav_crowd200_ms` is the
//! mean `Crowd::update`, the median of 3 runs.
//!
//! Last, a digger that never stops: 600 ticks with a 1.5 m bite every 4th,
//! moving 6 m/s over the hills, tiles streaming around it. `nav_dig_max_ms`
//! is the longest `NavTiles::tick`: what the sim's thread pays. Natively the
//! builds run on workers; in single-threaded wasm they run inside the tick.
//! `dig_pending_max` is the most tiles queued or building at once.

use std::time::Instant;

use fate_core::{Vec3, WorldPos};
use fate_world::nav::{
    self, AgentParams, Crowd, Goal, NavMesh, NavQuery, NavTiles, TileCoord, TileInput, raycast,
    straight_path,
};
use fate_world::source::TestTerrain;
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;
use fate_world::{ChunkCoord, Edit, EditOp, Material, WorldData};

fn load(w: &mut WorldData, x: std::ops::Range<i64>, z: std::ops::Range<i64>) {
    for z in z {
        for x in x.clone() {
            let (lo, hi) = w.source().deep_layers(x, z, 0);
            for y in lo..=hi {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
}

/// Times and polygon counts of the tiles, sorted.
fn time(w: &WorldData, tiles: impl Iterator<Item = TileCoord>) -> (Vec<f64>, Vec<usize>) {
    let cfg = nav::config();
    let (mut ms, mut polys) = (Vec::new(), Vec::new());
    for c in tiles {
        let mut n = 0;
        let mut reps: Vec<f64> = (0..5)
            .map(|_| {
                let s = Instant::now();
                let i = TileInput::gather(std::hint::black_box(w), c, cfg).expect("loaded");
                let t = nav::build_tile(&i, cfg);
                let ms = s.elapsed().as_secs_f64() * 1e3;
                n = std::hint::black_box(t).polys.len();
                ms
            })
            .collect();
        reps.sort_by(f64::total_cmp);
        ms.push(reps[2]);
        polys.push(n);
    }
    ms.sort_by(f64::total_cmp);
    polys.sort();
    (ms, polys)
}

/// Median of 5 runs of `f`, ms.
fn median(mut f: impl FnMut()) -> f64 {
    let mut v: Vec<f64> = (0..5)
        .map(|_| {
            let s = Instant::now();
            f();
            s.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    v.sort_by(f64::total_cmp);
    v[2]
}

/// The query part of the report, as JSON fields.
fn queries() -> String {
    let t = TestTerrain::new(1);
    let mut w = WorldData::new(1, Box::new(t));
    load(&mut w, -9..9, -9..9);
    for k in 0..169 {
        let (x, z) = ((k % 13 - 6) as f32 * 19.0, (k / 13 - 6) as f32 * 19.0);
        for d in 0..2 {
            let p = Vec3::new(x, t.height(x, z) - d as f32 * 2.0, z);
            let p = WorldPos::new(I64Vec3::ZERO, p);
            w.apply(&Edit::sphere(p, 4.0, EditOp::Remove, Material::Air));
        }
    }
    let cfg = nav::config();
    let mut m = NavMesh::new();
    for z in -8..8 {
        for x in -8..8 {
            let i = TileInput::gather(&w, TileCoord::new(x, z), cfg).expect("loaded");
            m.insert(nav::build_tile(&i, cfg).into());
        }
    }
    let polys: usize = m.tiles().map(|t| t.polys.len()).sum();
    let reach = Vec3::new(4.0, 6.0, 4.0);
    let spot = |k: i32, a: i32, b: i32| {
        let f = |a: i32| ((k * a) % 241) as f32 - 120.0;
        let (x, z) = (f(a), f(b));
        m.nearest(Vec3::new(x, t.height(x, z), z), reach)
    };
    let mut q = NavQuery::new();
    let mut corners = Vec::new();
    let (mut ms, mut visited, mut routes) = (Vec::new(), Vec::new(), Vec::new());
    for k in 1.. {
        let (Some(a), Some(b)) = (spot(k, 37, 101), spot(k, 149, 59)) else {
            continue;
        };
        if !(100.0..200.0).contains(&a.pos.distance(b.pos)) {
            continue;
        }
        ms.push(median(|| {
            let p = q.find_path(&m, a, b, 2048).expect("fresh");
            straight_path(&m, a.pos, b.pos, &p.polys, 64, &mut corners);
            std::hint::black_box(&corners);
        }));
        visited.push(q.visited());
        routes.push((a, b));
        if routes.len() == 200 {
            break;
        }
    }
    let each = |f: &mut dyn FnMut(usize)| median(|| (0..1000).for_each(&mut *f)) * 1e3 / 1000.0;
    let near_us = each(&mut |i| {
        let p = routes[i % 200].0.pos + Vec3::new(0.3, 0.4, -0.2);
        std::hint::black_box(m.nearest(p, Vec3::new(1.0, 2.0, 1.0)));
    });
    let ray_us = each(&mut |i| {
        let (a, b) = routes[i % 200];
        let to = a.pos + (b.pos - a.pos).normalize_or_zero() * 20.0;
        std::hint::black_box(raycast(&m, a, to));
    });
    ms.sort_by(f64::total_cmp);
    visited.sort();
    let swarm = swarm(&m, t);
    format!(
        "{swarm}, \"nav_path_ms\": {:.4}, \"nav_path_max_ms\": {:.4}, \"nearest_us\": {near_us:.3}, \"raycast_us\": {ray_us:.3}, \"visited\": {}, \"mesh_polys\": {polys}",
        ms[100], ms[199], visited[100]
    )
}

/// The digging part of the report, as JSON fields.
fn digging() -> String {
    let t = TestTerrain::new(1);
    let mut w = WorldData::new(1, Box::new(t));
    load(&mut w, -10..10, -8..8);
    w.drain_events();
    let spot = |x: f32| {
        let z = (x * 0.7).rem_euclid(12.0);
        WorldPos::new(I64Vec3::ZERO, Vec3::new(x, t.height(x, z), z))
    };
    // The slowest tick of each run; the median run is reported.
    let mut runs: Vec<(f64, f64, usize, usize)> = (0..3)
        .map(|run| {
            let mut n = NavTiles::new(*nav::config());
            n.prime(&w, &[spot(-30.0)]);
            let (mut ms, mut tiles, mut longest) = (Vec::new(), 0, 0);
            for k in 0..600 {
                let x = -30.0 + k as f32 * 0.1;
                if k % 4 == 0 {
                    let mut p = spot(x);
                    p.local.y -= run as f32;
                    w.apply(&Edit::sphere(p, 1.5, EditOp::Remove, Material::Air));
                }
                let events = w.drain_events();
                // Let the workers finish, as a real tick's 16.7 ms does. Spin:
                // after a sleep the core is cold, and that is what is timed.
                let idle = Instant::now();
                while idle.elapsed().as_micros() < 1000 {
                    std::hint::spin_loop();
                }
                let s = Instant::now();
                n.changed(&events);
                tiles += n.tick(&w, &[spot(x)]).len();
                ms.push(s.elapsed().as_secs_f64() * 1e3);
                longest = longest.max(n.pending());
            }
            ms.sort_by(f64::total_cmp);
            (ms[599], ms[300], tiles, longest)
        })
        .collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (max, mid, tiles, longest) = runs[1];
    format!(
        "\"nav_dig_max_ms\": {max:.4}, \"dig_median_ms\": {mid:.4}, \"dig_tiles\": {tiles}, \"dig_pending_max\": {longest}"
    )
}

/// The swarm part of the report, as JSON fields.
fn swarm(m: &NavMesh, t: TestTerrain) -> String {
    let target = |k: usize| {
        // 12 m/s around a 60 m square.
        let d = k as f32 * 0.2;
        let (side, s) = ((d / 60.0) as i32 % 4, d % 60.0 - 30.0);
        let (x, z) = match side {
            0 => (s, -30.0),
            1 => (30.0, s),
            2 => (-s, 30.0),
            _ => (-30.0, -s),
        };
        Vec3::new(x, t.height(x, z), z)
    };
    // Mean and 99th percentile tick of `n` agents, the median of 3 runs.
    let run = |n: u32| {
        let mut runs: Vec<(f64, f64)> = (0..3)
            .map(|_| {
                let mut c = Crowd::new(nav::config().crowd);
                let mut id = 0;
                for k in 0.. {
                    if id == n {
                        break;
                    }
                    let (x, z) = ((k % 40) as f32 * 2.5 - 50.0, (k / 40) as f32 * 2.5 - 80.0);
                    let p = Vec3::new(x, t.height(x, z), z);
                    let skitter = AgentParams {
                        radius_m: 0.6,
                        speed_mps: 14.0,
                        accel_mps2: 20.0,
                    };
                    id += u32::from(c.add(m, id, p, skitter));
                }
                let mut ms: Vec<f64> = (0..1200)
                    .map(|k| {
                        for i in 0..n {
                            if let Some(a) = c.get_mut(i) {
                                a.goal = Goal::Go(target(k));
                            }
                        }
                        let s = Instant::now();
                        c.update(m, 1.0 / 60.0);
                        s.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                let mean = ms.iter().sum::<f64>() / ms.len() as f64;
                ms.sort_by(f64::total_cmp);
                (mean, ms[ms.len() * 99 / 100])
            })
            .collect();
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        runs[1]
    };
    let (a, b) = (run(24), run(200));
    format!(
        "\"nav_crowd24_ms\": {:.4}, \"nav_crowd24_p99_ms\": {:.4}, \"nav_crowd200_ms\": {:.4}, \"nav_crowd200_tick_p99_ms\": {:.4}",
        a.0, a.1, b.0, b.1
    )
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let hills = TestTerrain::new(1);
    let mut w = WorldData::new(1, Box::new(hills));
    load(&mut w, -5..5, -5..5);
    for k in 0..12 {
        let (x, z) = (k as f32 * 9.0 - 50.0, k as f32 * -7.0 + 40.0);
        let p = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, hills.height(x, z), z));
        w.apply(&Edit::sphere(p, 3.0, EditOp::Remove, Material::Air));
    }
    let square = |x: i64, z: i64, r: i64, n: i64| {
        (z - r..z - r + n).flat_map(move |z| (x - r..x - r + n).map(move |x| TileCoord::new(x, z)))
    };
    let (mut ms, polys) = time(&w, square(0, 0, 4, 8));

    let g = Generator::new(1);
    let (cx, cz) = (-60..=60i64)
        .flat_map(|z| (-60..=60i64).map(move |x| (x, z)))
        .filter(|&(x, z)| {
            let (px, pz) = (x as f32 * 16.0, z as f32 * 16.0);
            g.cave_strength(px, pz) >= 1.0 && g.column(px, pz).height > g.params().sea_level_m + 2.0
        })
        .min_by_key(|(x, z)| x * x + z * z)
        .expect("a cave district");
    let mut w = WorldData::new(1, Box::new(g));
    load(&mut w, cx - 3..cx + 4, cz - 3..cz + 4);
    let (caves, cave_polys) = time(&w, square(cx, cz, 2, 5));

    let mid = |v: &[f64]| v[v.len() / 2];
    let (hills_ms, caves_ms) = (mid(&ms), mid(&caves));
    ms.extend(caves);
    ms.sort_by(f64::total_cmp);
    let json = format!(
        "{{\"tiles\": {}, \"nav_build_ms\": {:.4}, \"nav_build_max_ms\": {:.4}, \"hills_ms\": {hills_ms:.4}, \"caves_ms\": {caves_ms:.4}, \"polys_hills\": {}, \"polys_caves\": {}, {}, {}, \"platform\": \"{}-{}\"}}",
        ms.len(),
        mid(&ms),
        ms[ms.len() - 1],
        polys[polys.len() / 2],
        cave_polys[cave_polys.len() / 2],
        queries(),
        digging(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
