//! In-engine cutscenes (FATE-37, spec 06b §17): a camera and timeline file
//! per scene, `data/cutscenes/<id>.ron`.
//!
//! A [`Timeline`] has three tracks, all in seconds from its start:
//!
//! - **camera keys**: a Catmull-Rom spline through the keys' positions and
//!   look-at points, with the field of view interpolated linearly;
//! - **event keys**: effects ([`fate_core::vfx::VfxEvent`]), audio cue hooks
//!   and the headlights;
//! - **subtitle keys**: a line of text and when it shows.
//!
//! Positions are in the frame of an area of the mission that plays it
//! ([`AreaFrame`]): +z the way the area faces, +x to its right, +y up. The
//! mission runner ([`crate::mission`]) plays timelines inside the fixed step:
//! it holds the player's vehicle, fires the event keys on their tick and
//! handles skipping. The client only reads the state to place the camera and
//! draw subtitles, so a cutscene replays exactly. The format is in
//! `docs/specs/mission-format.md`.

use std::sync::OnceLock;

use fate_core::vfx::VfxKind;
use fate_core::{Vec3, WorldOrigin, WorldPos};
use serde::Deserialize;

/// Every cutscene file: (repo path, text). A test checks the list against
/// the directory.
pub const CUTSCENE_FILES: &[(&str, &str)] = &[
    (
        "data/cutscenes/m1_intro.ron",
        include_str!("../../../data/cutscenes/m1_intro.ron"),
    ),
    (
        "data/cutscenes/m1_seed.ron",
        include_str!("../../../data/cutscenes/m1_seed.ron"),
    ),
    (
        "data/cutscenes/m2_intro.ron",
        include_str!("../../../data/cutscenes/m2_intro.ron"),
    ),
    (
        "data/cutscenes/m2_outro.ron",
        include_str!("../../../data/cutscenes/m2_outro.ron"),
    ),
];

/// One camera key.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraKey {
    /// Time, s.
    pub t: f32,
    /// Camera position in the anchor frame, m.
    pub pos: Vec3,
    /// What it looks at, in the anchor frame, m.
    pub look_at: Vec3,
    /// Vertical field of view, degrees.
    pub fov_deg: f32,
}

/// What an effect key's effect follows.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Attach {
    /// Nothing: it stays where it starts.
    World,
    /// The player's vehicle (its frame part).
    Host,
    /// Something the mission spawned with this tag.
    Tag(String),
}

/// An effect key.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxCue {
    /// The effect kind, by its [`VfxKind`] name.
    pub kind: String,
    /// Where, in the anchor frame (offset from the attached thing when there
    /// is one).
    pub at: Vec3,
    /// Strength, 0 to 1.
    pub intensity: f32,
    /// What it follows.
    pub attach: Attach,
}

/// What an event key does.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum Cue {
    /// Starts an effect.
    Vfx(VfxCue),
    /// Stops the looping effects on a thing.
    StopVfx(Attach),
    /// An audio cue hook (FATE-39 plays it).
    Audio(String),
    /// The player's vehicle's headlights on or off.
    Headlights(bool),
}

/// One event key.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventKey {
    /// Time, s.
    pub t: f32,
    /// What happens.
    pub cue: Cue,
}

/// One subtitle line.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtitleKey {
    /// Shows from, s.
    pub t: f32,
    /// Until, s.
    pub until: f32,
    /// The line.
    pub text: String,
}

/// One `data/cutscenes/*.ron` file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    /// Format version (1).
    pub version: u32,
    /// Id, the file stem.
    pub id: String,
    /// Length, s.
    pub duration_s: f32,
    /// The mission area whose frame the positions are in.
    pub anchor: String,
    /// Camera keys, in time order (at least two).
    pub cameras: Vec<CameraKey>,
    /// Event keys, in time order.
    pub events: Vec<EventKey>,
    /// Subtitles, in time order.
    pub subtitles: Vec<SubtitleKey>,
}

/// A camera pose sampled from a timeline, in the anchor frame or in local
/// (floating-origin) coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// Camera position, m.
    pub pos: Vec3,
    /// Look-at point, m.
    pub look_at: Vec3,
    /// Vertical field of view, degrees.
    pub fov_deg: f32,
}

/// The kinds an effect key may name.
pub fn vfx_kind(name: &str) -> Option<VfxKind> {
    Some(match name {
        "SparkFall" => VfxKind::SparkFall,
        "SparkImpact" => VfxKind::SparkImpact,
        "SparkWake" => VfxKind::SparkWake,
        "GroundFog" => VfxKind::GroundFog,
        "CrystalSeed" => VfxKind::CrystalSeed,
        "Sparks" => VfxKind::Sparks,
        "ImpactDust" => VfxKind::ImpactDust,
        "Explosion" => VfxKind::Explosion,
        "PossessGate" => VfxKind::PossessGate,
        _ => return None,
    })
}

impl Timeline {
    /// Parses and checks a timeline.
    pub fn parse(text: &str) -> Result<Self, String> {
        let t: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported cutscene version {}", t.version));
        }
        if t.cameras.len() < 2 {
            return Err(format!("{}: needs at least two camera keys", t.id));
        }
        let sorted = |ts: &mut dyn Iterator<Item = f32>| {
            let v: Vec<f32> = ts.collect();
            v.windows(2).all(|w| w[0] <= w[1])
        };
        if !sorted(&mut t.cameras.iter().map(|k| k.t))
            || !sorted(&mut t.events.iter().map(|k| k.t))
            || !sorted(&mut t.subtitles.iter().map(|k| k.t))
        {
            return Err(format!("{}: keys must be in time order", t.id));
        }
        if t.cameras.windows(2).any(|w| w[1].t <= w[0].t) {
            return Err(format!("{}: two camera keys at the same time", t.id));
        }
        for e in &t.events {
            if let Cue::Vfx(v) = &e.cue
                && vfx_kind(&v.kind).is_none()
            {
                return Err(format!("{}: unknown effect kind {:?}", t.id, v.kind));
            }
            if e.t < 0.0 || e.t > t.duration_s {
                return Err(format!("{}: event at {} s is outside the scene", t.id, e.t));
            }
        }
        for s in &t.subtitles {
            if s.until <= s.t || s.until > t.duration_s {
                return Err(format!("{}: subtitle {:?} has a bad span", t.id, s.text));
            }
        }
        Ok(t)
    }

    /// The camera at `t` seconds (clamped to the keys), in the anchor frame.
    pub fn camera_at(&self, t: f32) -> Shot {
        let k = &self.cameras;
        let key = |c: &CameraKey| Shot {
            pos: c.pos,
            look_at: c.look_at,
            fov_deg: c.fov_deg,
        };
        if t <= k[0].t {
            return key(&k[0]);
        }
        if t >= k[k.len() - 1].t {
            return key(&k[k.len() - 1]);
        }
        let i = k.windows(2).position(|w| t < w[1].t).unwrap_or(k.len() - 2);
        let (a, b) = (&k[i], &k[i + 1]);
        let u = (t - a.t) / (b.t - a.t);
        let p0 = &k[i.saturating_sub(1)];
        let p3 = &k[(i + 2).min(k.len() - 1)];
        Shot {
            pos: catmull_rom(p0.pos, a.pos, b.pos, p3.pos, u),
            look_at: catmull_rom(p0.look_at, a.look_at, b.look_at, p3.look_at, u),
            fov_deg: a.fov_deg + (b.fov_deg - a.fov_deg) * u,
        }
    }

    /// The subtitle showing at `t`, if any.
    pub fn subtitle_at(&self, t: f32) -> Option<&str> {
        self.subtitles
            .iter()
            .find(|s| s.t <= t && t < s.until)
            .map(|s| s.text.as_str())
    }
}

/// Uniform Catmull-Rom between `p1` and `p2` at `u` in 0..1.
pub fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    let u2 = u * u;
    let u3 = u2 * u;
    0.5 * ((2.0 * p1)
        + (p2 - p0) * u
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * u3)
}

/// Every timeline, parsed once.
pub fn library() -> &'static [Timeline] {
    static LIB: OnceLock<Vec<Timeline>> = OnceLock::new();
    LIB.get_or_init(|| {
        CUTSCENE_FILES
            .iter()
            .map(|(path, text)| Timeline::parse(text).unwrap_or_else(|e| panic!("{path}: {e}")))
            .collect()
    })
}

/// The timeline with `id`.
pub fn get(id: &str) -> Option<&'static Timeline> {
    library().iter().find(|t| t.id == id)
}

/// A frame placed in the world: an area's position and facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaFrame {
    /// Origin, on the ground.
    pub pos: WorldPos,
    /// Unit vector to its right (horizontal).
    pub right: Vec3,
    /// Unit vector it faces (horizontal).
    pub fwd: Vec3,
}

impl AreaFrame {
    /// A point of the frame in local coordinates.
    pub fn to_local(&self, origin: &WorldOrigin, p: Vec3) -> Vec3 {
        origin.to_local(self.pos) + self.right * p.x + Vec3::Y * p.y + self.fwd * p.z
    }

    /// A shot of the frame in local coordinates.
    pub fn shot_local(&self, origin: &WorldOrigin, s: Shot) -> Shot {
        Shot {
            pos: self.to_local(origin, s.pos),
            look_at: self.to_local(origin, s.look_at),
            fov_deg: s.fov_deg,
        }
    }
}

/// A cutscene being played by the mission runner.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    /// The timeline.
    pub timeline: &'static Timeline,
    /// The tick it started on.
    pub start_tick: u32,
    /// The anchor area's frame.
    pub frame: AreaFrame,
    /// The next event key to fire.
    pub next_event: usize,
    /// Ticks Interact has been held to skip.
    pub skip_ticks: u32,
    /// Skip needs Interact released first (it may be held from before).
    pub skip_armed: bool,
    /// The headlights cue's last value.
    pub headlights: bool,
}

impl Playing {
    /// Seconds into the scene at the start of `tick`, plus `alpha` of a tick.
    pub fn time(&self, tick: u32, alpha: f32) -> f32 {
        (tick.saturating_sub(self.start_tick) as f32 + alpha) / fate_core::TICK_HZ as f32
    }

    /// Whether `t` is past the end.
    pub fn finished(&self, t: f32) -> bool {
        t >= self.timeline.duration_s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_parses_and_is_listed() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/cutscenes");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/cutscenes")
            .flatten()
            .map(|e| format!("data/cutscenes/{}", e.file_name().to_string_lossy()))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = CUTSCENE_FILES.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(on_disk, listed);
        for (path, _) in CUTSCENE_FILES {
            let id = path.rsplit('/').next().unwrap().trim_end_matches(".ron");
            assert_eq!(get(id).map(|t| t.id.as_str()), Some(id), "{path}");
        }
    }

    #[test]
    fn the_scenes_match_the_spec() {
        // Spec 06b §17: the intro is 25 s with the spark at 3 s, the impact
        // flash at 9 s and the headlights at 14 s; the seed scene is 8 s.
        let intro = get("m1_intro").unwrap();
        assert_eq!(intro.duration_s, 25.0);
        let at = |c: fn(&Cue) -> bool| intro.events.iter().find(|e| c(&e.cue)).map(|e| e.t);
        assert_eq!(
            at(|c| matches!(c, Cue::Audio(a) if a == "m1.spark.whistle")),
            Some(3.0)
        );
        assert_eq!(
            at(|c| matches!(c, Cue::Vfx(v) if v.kind == "SparkImpact")),
            Some(9.0)
        );
        assert_eq!(at(|c| matches!(c, Cue::Headlights(true))), Some(14.0));
        assert_eq!(get("m1_seed").unwrap().duration_s, 8.0);
    }

    #[test]
    fn the_spline_passes_through_its_keys() {
        let t = get("m1_intro").unwrap();
        for k in &t.cameras {
            let s = t.camera_at(k.t);
            assert!((s.pos - k.pos).length() < 1e-3, "{} {:?}", k.t, s.pos);
            assert!((s.look_at - k.look_at).length() < 1e-3);
            assert!((s.fov_deg - k.fov_deg).abs() < 1e-3);
        }
        // Clamped outside, smooth between.
        assert_eq!(t.camera_at(-1.0).pos, t.cameras[0].pos);
        assert_eq!(t.camera_at(99.0).pos, t.cameras.last().unwrap().pos);
        let a = t.camera_at(10.0).pos;
        let b = t.camera_at(10.0 + 1.0 / 60.0).pos;
        assert!(
            (a - b).length() < 0.5,
            "a frame's move {}",
            (a - b).length()
        );
        assert_eq!(t.subtitle_at(2.0), Some("A spark falls on a dead world."));
        assert_eq!(t.subtitle_at(7.0), None);
    }

    #[test]
    fn bad_timelines_are_rejected() {
        let good = CUTSCENE_FILES[1].1;
        assert!(Timeline::parse(&good.replace("CrystalSeed", "Nope")).is_err());
        assert!(Timeline::parse(&good.replace("version: 1", "version: 2")).is_err());
        assert!(Timeline::parse(&good.replace("(t: 4.0, pos", "(t: 9.0, pos")).is_err());
    }
}
