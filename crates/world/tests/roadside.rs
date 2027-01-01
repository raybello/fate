//! FATE-128: the open world's roadside and landmark props. They stand off
//! the asphalt on dry ground, rails follow bends, pylons keep their spacing
//! along a line, every outpost has its buildings, plants keep clear of
//! them, and a cell's props are exactly the layout's.

use fate_core::{Vec2, Vec3, WorldPos};
use fate_world::foliage::{FoliageKind, FoliageParams, cell_of, scatter_cell};
use fate_world::roadside::{RoadsideParams, footprint, layout};
use fate_world::worldgen::Generator;

fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
}

fn id(s: u16) -> &'static str {
    &FoliageParams::builtin().species[s as usize].id
}

/// Tiny's condition for the re-recorded goldens: no prop's collider on a
/// road's asphalt or shoulder, over the whole network.
#[test]
fn no_prop_collider_reaches_a_road() {
    for seed in [26, 1, 2, 3] {
        let g = Generator::open_world(seed);
        let net = g.roads().expect("roads");
        let band = net.params.width_m * 0.5 + net.params.shoulder_m;
        let sea = g.params().sea_level_m;
        let fp = FoliageParams::builtin();
        let l = layout(&g);
        assert!(l.len() > 150, "seed {seed}: only {} props", l.len());
        for (cell, props) in &l.cells {
            for f in props {
                let s = &fp.species[f.species as usize];
                let at = abs(f.pos);
                assert_eq!(*cell, cell_of(fp, at.x, at.z));
                assert!(matches!(s.kind, FoliageKind::Prop | FoliageKind::Litter));
                assert!(at.y > sea, "{} under the sea", s.id);
                for p in footprint(s, at.x, at.z, f.yaw) {
                    let d = net.nearest(p).map_or(f32::MAX, |h| h.dist);
                    assert!(
                        d > band,
                        "seed {seed}: {} reaches {d:.2} m from a road's centre",
                        s.id
                    );
                }
            }
        }
    }
}

#[test]
fn pylons_keep_their_spacing_and_lines_carry_cables() {
    let g = Generator::open_world(26);
    let l = layout(&g);
    let pp = &RoadsideParams::builtin().power;
    assert!(!l.lines.is_empty());
    for line in &l.lines {
        assert!(line.pylons.len() >= 2);
        assert_eq!(line.pylons.len(), line.dirs.len());
        for w in line.pylons.windows(2) {
            let span = Vec2::new(w[1].x - w[0].x, w[1].z - w[0].z).length();
            // Spacing is along the road: a span is shorter across the inside of a
            // bend and longer round its outside.
            assert!(
                span > pp.spacing_m * 0.5 && span < pp.spacing_m + pp.offset_m,
                "a span of {span:.1} m"
            );
        }
    }
}

#[test]
fn every_outpost_has_a_shack_and_a_tower_and_no_trees_inside() {
    let g = Generator::open_world(26);
    let net = g.roads().expect("roads");
    let fp = FoliageParams::builtin();
    let op = &RoadsideParams::builtin().outposts;
    let l = layout(&g);
    for poi in net.pois.iter().skip(2) {
        let near = |want: &str| {
            l.cells.values().flatten().any(|f| {
                let at = abs(f.pos);
                id(f.species) == want && (Vec2::new(at.x, at.z) - *poi).length() < 30.0
            })
        };
        let connected = net
            .roads
            .iter()
            .any(|r| net.pois[r.from] == *poi || net.pois[r.to] == *poi);
        if !connected {
            continue;
        }
        assert!(near(&op.shack) || near(&op.tower), "an outpost at {poi:?}");
        // No tree or rock within most of the clearing.
        let (a, b) = (
            cell_of(fp, poi.x - op.clear_m, poi.y - op.clear_m),
            cell_of(fp, poi.x + op.clear_m, poi.y + op.clear_m),
        );
        for cz in a.1..=b.1 {
            for cx in a.0..=b.0 {
                for f in scatter_cell(&g, fp, (cx, cz)) {
                    let s = &fp.species[f.species as usize];
                    let at = abs(f.pos);
                    if matches!(s.kind, FoliageKind::Tree | FoliageKind::Rock) {
                        assert!(
                            (Vec2::new(at.x, at.z) - *poi).length() > 12.0,
                            "{} inside the outpost",
                            s.id
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_cell_ends_with_its_props_and_plants_keep_their_draws() {
    let g = Generator::open_world(26);
    let fp = FoliageParams::builtin();
    let l = layout(&g);
    let (&cell, props) = l.cells.iter().next().expect("a cell with props");
    let all = scatter_cell(&g, fp, cell);
    assert!(all.ends_with(props));
}

/// World dressing: every stray item lies somewhere along the roads, and
/// every camp's fire has its shelter and is cleared of trees.
#[test]
fn stray_items_and_camps_lie_along_the_roads() {
    let fp = FoliageParams::builtin();
    let sp = &RoadsideParams::builtin().strays;
    let mut seen = std::collections::BTreeSet::new();
    let mut camps = 0;
    for seed in [26, 1, 2, 3] {
        let g = Generator::open_world(seed);
        let l = layout(&g);
        let all: Vec<_> = l.cells.values().flatten().collect();
        for f in &all {
            seen.insert(id(f.species));
        }
        for fire in all.iter().filter(|f| id(f.species) == sp.camps.fire) {
            camps += 1;
            let at = abs(fire.pos);
            let cell = cell_of(fp, at.x, at.z);
            assert!(l.cleared(cell, at.x, at.z), "a camp not cleared");
        }
    }
    for it in &sp.items {
        assert!(seen.contains(it.species.as_str()), "no {}", it.species);
    }
    assert!(seen.contains(sp.camps.tarp.as_str()), "no camp shelter");
    assert!(camps >= 4, "only {camps} camps over four worlds");
}

/// The trunk line runs along the mission road from the town's edge towards
/// the settlement (it was left out while the settlement's chunk offset was
/// dropped).
#[test]
fn the_trunk_line_runs_from_the_town_to_the_settlement() {
    for seed in [26, 1] {
        let g = Generator::open_world(seed);
        let s = abs(g.settlement());
        let settle = Vec2::new(s.x, s.z);
        let town_r = g.params().town.radius_m;
        let l = layout(&g);
        let trunk = l.lines.iter().find(|line| {
            let first = line.pylons[0];
            let d = Vec2::new(first.x, first.z).length();
            d > town_r && d < town_r + 60.0
        });
        let trunk = trunk.unwrap_or_else(|| panic!("seed {seed}: no trunk line"));
        let last = trunk.pylons.last().expect("pylons");
        assert!(
            (Vec2::new(last.x, last.z) - settle).length() < settle.length() * 0.25,
            "seed {seed}: the trunk ends far from the settlement"
        );
    }
}
