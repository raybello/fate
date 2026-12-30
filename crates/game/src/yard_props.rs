//! Scrapyard Brawl props (FATE-62): the stacked car shells, shipping
//! container, scrap piles, crane, fences, hold-zone gantry and barrier the
//! Brawl map places. Each is a prefab file in `data/yard/` (its model in
//! `assets/props/<id>/`, made through the asset-3d pipeline and fitted to the
//! map's footprint, origin at ground centre; boxes inside the footprint for
//! collision). Spawn one with [`crate::scavenge::spawn_prefab`].
//!
//! Moving parts: the container's `door_l` and `door_r` (hinged at the
//! outer corners of the door end) and the crane's `cab` (slewing on its
//! tracks), `boom` (luffing at its foot on the cab) and `magnet` (swinging
//! from the jib tip).

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{Quat, Vec3};
use fate_world::prefab::PrefabDef;
use serde::Deserialize;

/// The prop files, compiled in, by id.
const PROP_FILES: &[(&str, &str)] = &[
    (
        "yard_barrier",
        include_str!("../../../data/yard/yard_barrier.ron"),
    ),
    (
        "yard_container",
        include_str!("../../../data/yard/yard_container.ron"),
    ),
    (
        "yard_container_open",
        include_str!("../../../data/yard/yard_container_open.ron"),
    ),
    (
        "yard_crane",
        include_str!("../../../data/yard/yard_crane.ron"),
    ),
    (
        "yard_fence_chain",
        include_str!("../../../data/yard/yard_fence_chain.ron"),
    ),
    (
        "yard_fence_sheet",
        include_str!("../../../data/yard/yard_fence_sheet.ron"),
    ),
    (
        "yard_gantry",
        include_str!("../../../data/yard/yard_gantry.ron"),
    ),
    (
        "yard_pile_large",
        include_str!("../../../data/yard/yard_pile_large.ron"),
    ),
    (
        "yard_pile_medium",
        include_str!("../../../data/yard/yard_pile_medium.ron"),
    ),
    (
        "yard_pile_small",
        include_str!("../../../data/yard/yard_pile_small.ron"),
    ),
    (
        "yard_shell_single",
        include_str!("../../../data/yard/yard_shell_single.ron"),
    ),
    (
        "yard_shell_stack2",
        include_str!("../../../data/yard/yard_shell_stack2.ron"),
    ),
    (
        "yard_shell_stack3",
        include_str!("../../../data/yard/yard_shell_stack3.ron"),
    ),
];

/// Each prop's footprint, m: length (x), depth (z) and height, as the Brawl
/// map's placeholders have it.
pub const FOOTPRINTS: &[(&str, (f32, f32, f32))] = &[
    ("yard_barrier", (4.0, 0.6, 1.0)),
    ("yard_container", (12.2, 2.44, 2.6)),
    ("yard_container_open", (12.2, 2.44, 2.6)),
    ("yard_crane", (5.0, 5.0, 14.0)),
    ("yard_fence_chain", (10.0, 0.4, 4.0)),
    ("yard_fence_sheet", (10.0, 0.4, 4.0)),
    ("yard_gantry", (19.0, 1.2, 7.0)),
    ("yard_pile_large", (9.0, 9.0, 4.0)),
    ("yard_pile_medium", (6.0, 6.0, 2.7)),
    ("yard_pile_small", (3.0, 3.0, 1.3)),
    ("yard_shell_single", (5.0, 2.2, 1.1)),
    ("yard_shell_stack2", (5.0, 2.2, 2.1)),
    ("yard_shell_stack3", (5.0, 2.2, 3.2)),
];

/// Every prop, by id, in id order.
pub fn all() -> &'static [(String, PrefabDef)] {
    static L: OnceLock<Vec<(String, PrefabDef)>> = OnceLock::new();
    L.get_or_init(|| {
        PROP_FILES
            .iter()
            .map(|(id, src)| {
                let p = fate_world::prefab::parse(src)
                    .unwrap_or_else(|e| panic!("data/yard/{id}.ron: {e}"));
                (id.to_string(), p)
            })
            .collect()
    })
}

/// The prop `id` (`"yard_container"`).
pub fn prefab(id: &str) -> Option<&'static PrefabDef> {
    all().iter().find(|(i, _)| i == id).map(|(_, p)| p)
}

/// One moving part of a prop's model.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YardPart {
    /// Its glb node (a child of the prop's root node, origin on its hinge).
    pub node: String,
    /// The part it hangs from, if not the root.
    #[serde(default)]
    pub parent: Option<String>,
    /// Hinge axis in the model frame (unit).
    pub axis: (f32, f32, f32),
    /// The angle it is drawn at, degrees.
    pub angle_deg: f32,
}

/// One prop's moving parts.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropParts {
    /// The prop id.
    pub id: String,
    /// The prop whose model it draws (`yard_container_open` draws
    /// `yard_container`'s), if not its own.
    pub model_of: Option<String>,
    /// Its moving parts.
    pub parts: Vec<YardPart>,
}

/// `data/yard/parts.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartsFile {
    /// Format version (1).
    pub version: u32,
    /// By prop.
    pub props: Vec<PropParts>,
}

/// The compiled-in moving parts.
pub fn parts_file() -> &'static PartsFile {
    static F: OnceLock<PartsFile> = OnceLock::new();
    F.get_or_init(|| {
        ron::from_str(include_str!("../../../data/yard/parts.ron")).expect("data/yard/parts.ron")
    })
}

/// Prop `id`'s moving parts (none for a static prop).
pub fn parts(id: &str) -> &'static [YardPart] {
    parts_file()
        .props
        .iter()
        .find(|p| p.id == id)
        .map_or(&[], |p| p.parts.as_slice())
}

/// On a spawned prop with moving parts: what the clients draw as its child
/// nodes, each turned to its angle about its hinge.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct YardParts(pub Vec<YardPart>);

impl YardPart {
    /// Its turn from the rest pose.
    pub fn turn(&self) -> Quat {
        let (x, y, z) = self.axis;
        let axis = Vec3::new(x, y, z).normalize_or_zero();
        if axis == Vec3::ZERO {
            return Quat::IDENTITY;
        }
        Quat::from_axis_angle(axis, self.angle_deg.to_radians())
    }
}

/// Spawns prop `id` at `pos` (local, on the ground) turned by `yaw` about
/// up: its collision boxes, its model and its moving parts.
pub fn spawn(world: &mut World, id: &str, pos: Vec3, yaw: f32) -> Option<Entity> {
    let p = prefab(id)?;
    let e = crate::scavenge::spawn_prefab_in(world, p, pos, Quat::from_rotation_y(yaw), 0);
    let ps = parts(id);
    if !ps.is_empty() {
        world.entity_mut(e).insert(YardParts(ps.to_vec()));
    }
    Some(e)
}

/// The footprint of prop `id`, m: (length, depth, height).
pub fn footprint(id: &str) -> Option<(f32, f32, f32)> {
    FOOTPRINTS.iter().find(|(i, _)| *i == id).map(|(_, f)| *f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prop_has_its_model_and_collision_inside_its_footprint() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        assert_eq!(all().len(), FOOTPRINTS.len());
        for (id, p) in all() {
            let (l, d, h) = footprint(id).expect("a footprint");
            let (model, node) = p.model.as_ref().expect("a model");
            let own = parts_file()
                .props
                .iter()
                .find(|q| &q.id == id)
                .and_then(|q| q.model_of.clone())
                .unwrap_or_else(|| id.clone());
            assert_eq!(node, &own);
            assert!(
                std::path::Path::new(root).join(model).exists(),
                "{model} missing"
            );
            let tol = 1e-3;
            for pc in &p.pieces {
                assert!(
                    pc.offset.x.abs() + pc.half.x <= l / 2.0 + tol,
                    "{id} {} x",
                    pc.name
                );
                assert!(
                    pc.offset.z.abs() + pc.half.z <= d / 2.0 + tol,
                    "{id} {} z",
                    pc.name
                );
                assert!(
                    pc.offset.y - pc.half.y >= -tol,
                    "{id} {} under ground",
                    pc.name
                );
                assert!(pc.offset.y + pc.half.y <= h + tol, "{id} {} y", pc.name);
            }
        }
        // The gantry leaves 5.5 m clear under its beam, and the crane's base
        // stays under 6 m (its jib may overhang only above).
        let g = prefab("yard_gantry").expect("gantry");
        let beam = g.pieces.iter().find(|p| p.name == "beam").expect("beam");
        assert!(beam.offset.y - beam.half.y >= 5.5);
        let c = prefab("yard_crane").expect("crane");
        assert!(c.pieces.iter().all(|p| p.offset.y + p.half.y <= 6.0));
    }

    #[test]
    fn the_moving_parts_name_props_that_exist() {
        assert_eq!(parts_file().version, 1);
        for p in &parts_file().props {
            assert!(prefab(&p.id).is_some(), "{}", p.id);
            for part in &p.parts {
                if let Some(parent) = &part.parent {
                    assert!(p.parts.iter().any(|q| &q.node == parent));
                }
            }
        }
        assert_eq!(parts("yard_container_open").len(), 2);
        assert!(parts("yard_barrier").is_empty());
    }
}
