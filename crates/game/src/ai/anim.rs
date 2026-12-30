//! How a drone's moving parts move (FATE-50 part 2), for drawing. The models
//! (`assets/enemies/hollow_*`) ship split into parts, each a glb node whose
//! origin is its hinge; `data/enemies/hollow.ron` says how each part moves:
//!
//! | Motion | Parts | Angle |
//! | --- | --- | --- |
//! | `Spin` | Wasp rotors | `rpm / 60 × 2π × t` about the model's up axis |
//! | `Bank` | Wasp arms | `max_deg × clamp(v · side / speed)` about the arm, leaning the duct into the flight direction |
//! | `Gait` | Skitter legs | swing `swing_deg × sin φ` about up, lift `lift_deg × max(0, cos φ)` about the side axis, with `φ = 2π × walked / stride + group × π` |
//!
//! None of it feeds back into the sim: the drone's body never turns, and
//! these functions run only in the clients, so they may use `sin` and `cos`.

use fate_core::{Mat4, Quat, Vec3};
use serde::Deserialize;

use super::{Drone, KindDef};

/// How one part moves. Axes are in glTF model space (y up, the model faces
/// −z).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum PartMotion {
    /// Spins about the model's up axis.
    Spin {
        /// Turns per minute.
        rpm: f32,
    },
    /// Banks about `axis` (the arm's length) toward the flight direction.
    Bank {
        /// Unit axis.
        axis: (f32, f32, f32),
        /// Bank at full speed sideways to the arm, degrees.
        max_deg: f32,
    },
    /// A walking leg.
    Gait {
        /// Swing about the hip's vertical axis, degrees each way.
        swing_deg: f32,
        /// Unit axis for the lift (along the body's side at the hip).
        lift_axis: (f32, f32, f32),
        /// Lift at the top of the step, degrees.
        lift_deg: f32,
        /// Ground covered per full step cycle, m.
        stride_m: f32,
        /// Tripod: 0 or 1, half a cycle apart.
        group: u8,
    },
}

/// One moving part.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartDef {
    /// The glb node.
    pub node: String,
    /// The moving part it hangs from, if any (a rotor on its arm).
    #[serde(default)]
    pub parent: Option<String>,
    /// How it moves.
    pub motion: PartMotion,
}

fn v3(a: (f32, f32, f32)) -> Vec3 {
    Vec3::new(a.0, a.1, a.2)
}

/// The part's turn about its own origin at `time_s`, for drone `d`
/// moving in the model's frame.
pub fn part_rotation(def: &KindDef, part: &PartDef, d: &Drone, time_s: f32) -> Quat {
    match &part.motion {
        PartMotion::Spin { rpm } => {
            let a = (rpm / 60.0 * time_s).fract() * std::f32::consts::TAU;
            Quat::from_rotation_y(a)
        }
        PartMotion::Bank { axis, max_deg } => {
            let axis = v3(*axis).normalize_or_zero();
            // The velocity in the model's frame: undo the drawn heading.
            let local = facing(d).inverse() * Vec3::new(d.vel.x, 0.0, d.vel.z);
            let side = Vec3::Y.cross(axis);
            let k = (local.dot(side) / def.speed_mps).clamp(-1.0, 1.0);
            Quat::from_axis_angle(axis, max_deg.to_radians() * k)
        }
        PartMotion::Gait {
            swing_deg,
            lift_axis,
            lift_deg,
            stride_m,
            group,
        } => {
            let phase = std::f32::consts::TAU * d.gait_m / stride_m.max(0.01)
                + *group as f32 * std::f32::consts::PI;
            // Still when it stands, full steps from 30 % of top speed.
            let speed = Vec3::new(d.vel.x, 0.0, d.vel.z).length();
            let k = (speed / (0.3 * def.speed_mps)).clamp(0.0, 1.0);
            let swing = Quat::from_rotation_y(swing_deg.to_radians() * libm::sinf(phase) * k);
            let lift = Quat::from_axis_angle(
                v3(*lift_axis).normalize_or_zero(),
                lift_deg.to_radians() * libm::cosf(phase).max(0.0) * k,
            );
            swing * lift
        }
    }
}

/// The drawn heading: the model's −z turned onto the drone's facing.
pub fn facing(d: &Drone) -> Quat {
    let f = Vec3::new(d.facing.x, 0.0, d.facing.z).normalize_or(Vec3::NEG_Z);
    Quat::from_rotation_arc(Vec3::NEG_Z, f)
}

/// Every node's pose in the drone's frame at `time_s`: `rest(node)` gives a
/// node's model-space rest pose (from the glb). A part turns about its
/// origin and carries its children:
/// `pose(n) = pose(parent) · rest(parent)⁻¹ · rest(n) · R(n)`. Nodes not in
/// the part list keep their rest pose. The heading is applied on top.
pub fn node_poses(
    def: &KindDef,
    d: &Drone,
    time_s: f32,
    nodes: &[(String, Mat4)],
) -> Vec<(String, Mat4)> {
    let rest = |n: &str| nodes.iter().find(|(k, _)| k == n).map(|(_, m)| *m);
    let turn = Mat4::from_quat(facing(d));
    let mut posed: Vec<(String, Mat4)> = Vec::with_capacity(nodes.len());
    fn pose_of(
        name: &str,
        def: &KindDef,
        d: &Drone,
        time_s: f32,
        rest: &dyn Fn(&str) -> Option<Mat4>,
        depth: u32,
    ) -> Mat4 {
        let base = rest(name).unwrap_or(Mat4::IDENTITY);
        let Some(part) = def.parts.iter().find(|p| p.node == name) else {
            return base;
        };
        let r = Mat4::from_quat(part_rotation(def, part, d, time_s));
        match (&part.parent, depth < 8) {
            (Some(parent), true) => {
                let pp = pose_of(parent, def, d, time_s, rest, depth + 1);
                let pr = rest(parent).unwrap_or(Mat4::IDENTITY);
                pp * pr.inverse() * base * r
            }
            _ => base * r,
        }
    }
    for (name, _) in nodes {
        posed.push((name.clone(), turn * pose_of(name, def, d, time_s, &rest, 0)));
    }
    posed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{HollowBrain, hollow};
    use fate_sim::BodyHandle;

    fn drone(kind: usize, vel: Vec3, gait_m: f32) -> Drone {
        Drone {
            id: 0,
            kind,
            hp: 1.0,
            brain: HollowBrain::Chase,
            since: 0,
            nest: None,
            home: Vec3::ZERO,
            target: None,
            seen: 0,
            next_attack: 0,
            disabled_until: 0,
            ram_rearm: 0,
            clear: true,
            gait_m,
            facing: Vec3::NEG_Z,
            body: BodyHandle(0),
            pos: Vec3::ZERO,
            vel,
            hp_max: 1.0,
            offset: Vec3::ZERO,
            pace_mps: None,
        }
    }

    #[test]
    fn every_kind_names_its_model_and_parts() {
        let f = hollow();
        for k in &f.kinds {
            let m = k.model.as_deref().expect("a model");
            assert!(std::path::Path::new(&format!("../../{m}")).exists(), "{m}");
            assert!(!k.parts.is_empty());
            for p in &k.parts {
                if let Some(parent) = &p.parent {
                    assert!(k.parts.iter().any(|q| &q.node == parent), "{}", p.node);
                }
            }
        }
    }

    #[test]
    fn a_rotor_turns_with_time_and_rides_its_banking_arm() {
        let f = hollow();
        let w = f.kind_index("hollow.wasp").unwrap();
        let def = &f.kinds[w];
        // Flying across the front-left arm at full speed: it banks fully.
        let arm = def.parts.iter().find(|p| p.node == "arm_fl").unwrap();
        let PartMotion::Bank { axis, .. } = arm.motion else {
            panic!("arm_fl banks")
        };
        let across = Vec3::Y.cross(v3(axis).normalize());
        let d = drone(w, across * def.speed_mps, 0.0);
        let q = part_rotation(def, arm, &d, 0.0);
        let angle = 2.0 * libm::acosf(q.w.clamp(-1.0, 1.0));
        assert!(
            (angle.to_degrees() - 25.0).abs() < 0.5,
            "{}",
            angle.to_degrees()
        );
        // The rotor's pose moves with the arm and spins.
        let nodes = vec![
            (
                "arm_fl".to_string(),
                Mat4::from_translation(Vec3::new(-0.17, 0.04, -0.17)),
            ),
            (
                "rotor_fl".to_string(),
                Mat4::from_translation(Vec3::new(-0.52, 0.04, -0.51)),
            ),
        ];
        let still = drone(w, Vec3::ZERO, 0.0);
        let a = node_poses(def, &still, 0.0, &nodes);
        let b = node_poses(def, &d, 0.0, &nodes);
        let pa = a[1].1.w_axis.truncate();
        assert!((pa - Vec3::new(-0.52, 0.04, -0.51)).length() < 1e-4);
        // The arm banks about its own length, which runs through the
        // rotor: the rotor stays put and its spin axis tilts with the arm.
        let up_b = b[1].1.transform_vector3(Vec3::Y);
        let tilt = up_b.angle_between(Vec3::Y).to_degrees();
        assert!(
            (tilt - 25.0).abs() < 1.0,
            "the banked arm tilts its rotor ({tilt})"
        );
        let later = node_poses(def, &still, 0.01, &nodes);
        assert_ne!(a[1].1, later[1].1, "the rotor spins");
    }

    #[test]
    fn legs_stand_still_and_alternate_tripods_when_walking() {
        let f = hollow();
        let s = f.kind_index("hollow.skitter").unwrap();
        let def = &f.kinds[s];
        let l1 = def.parts.iter().find(|p| p.node == "leg_l1").unwrap();
        let r1 = def.parts.iter().find(|p| p.node == "leg_r1").unwrap();
        let standing = drone(s, Vec3::ZERO, 0.2);
        assert_eq!(part_rotation(def, l1, &standing, 0.0), Quat::IDENTITY);
        // A quarter stride in: l1 swings one way, r1 (the other tripod) the other.
        let walking = drone(s, Vec3::new(0.0, 0.0, -def.speed_mps), 0.6);
        let yl = part_rotation(def, l1, &walking, 0.0)
            .to_euler(fate_core::math::EulerRot::YXZ)
            .0;
        let yr = part_rotation(def, r1, &walking, 0.0)
            .to_euler(fate_core::math::EulerRot::YXZ)
            .0;
        assert!(yl > 0.3 && yr < -0.3, "{yl} {yr}");
    }
}
