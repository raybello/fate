//! Vehicles assembled from part data (spec 06b §1, FATE-22).
//!
//! A vehicle is a frame plus parts mounted at named anchors. Each part is its
//! own rigid body, joined to its parent by the joint its anchor names:
//!
//! - [`PartDef`] (`data/parts/*.ron`): geometry, mass, inertia scale, health,
//!   anchors and stats.
//! - [`VehicleDef`] (`data/vehicles/*.ron`): the frame, the mounts in order
//!   and extra links (springs).
//! - [`Model`]: a glb with part nodes, `COL_*` hulls and `ANCHOR_*` empties.
//! - [`PartLibrary`]: every part and the models they use.
//! - [`assemble`] builds bodies, colliders and joints through
//!   [`PhysicsWorld`](crate::PhysicsWorld); [`detach`] turns a part into debris.
//!
//! See `docs/specs/part-data-format.md` for the file formats.

use std::collections::BTreeMap;
use std::path::Path;

use crate::Isometry;

mod assembly;
mod def;
mod model;
mod part;

pub use assembly::{
    AssembledJoint, AssembledPart, Debris, VehicleAssembly, WheelRef, assemble, detach,
    groups_attached, groups_debris, is_corner, mount_joints,
};
pub use def::{
    AeroDef, AlignmentDef, AntiRollDef, AxleAlignmentDef, BrakeDef, CargoAreaDef, CargoWallDef,
    ControllerDef, CornerSuspensionDef, DriveReaction, DrivetrainSpec, HitchDef, HitchKind,
    ImpactBoostDef, ImpactBreakDef, LinkDef, MountDef, MountSize, SteeringDef, SuspensionDef,
    TargetsDef, TowedDef, VehicleClass, VehicleDef, WalkingBeamDef, WeaponMountDef,
};
pub use model::{Model, ModelNode};
pub use part::{
    AnchorDef, ArmourKind, JointKindDef, JointTemplate, MeshRef, Obb, PartDef, PartKind, PartStats,
    Prim, PrimShape, Surface, SurfaceGrip, TireStats, TireVertical, WeaponStats,
};

/// Errors from loading part data or assembling a vehicle.
#[derive(Debug, thiserror::Error)]
pub enum VehicleError {
    /// A file could not be read.
    #[error("{path}: {message}")]
    Io {
        /// The file.
        path: String,
        /// What went wrong.
        message: String,
    },
    /// A RON or glb file did not parse.
    #[error("{path}: {message}")]
    Parse {
        /// The file.
        path: String,
        /// The parser message.
        message: String,
    },
    /// A file parsed but its contents are invalid.
    #[error("{path}: {message}")]
    Invalid {
        /// The file.
        path: String,
        /// What is wrong.
        message: String,
    },
    /// A vehicle could not be assembled.
    #[error("assembling {vehicle}: {message}")]
    Assembly {
        /// Vehicle id.
        vehicle: String,
        /// What is wrong.
        message: String,
    },
    /// A detach request was invalid.
    #[error("detach: {0}")]
    Detach(String),
}

/// `a * b`: the frame `b` (given in `a`'s space) in `a`'s parent space.
pub fn iso_mul(a: &Isometry, b: &Isometry) -> Isometry {
    Isometry {
        pos: a.pos + a.rot * b.pos,
        rot: (a.rot * b.rot).normalize(),
    }
}

/// The inverse frame.
pub fn iso_inv(a: &Isometry) -> Isometry {
    let rot = a.rot.inverse();
    Isometry {
        pos: rot * -a.pos,
        rot,
    }
}

/// Every part definition plus the glb models they and the vehicles reference.
#[derive(Clone, Debug, Default)]
pub struct PartLibrary {
    /// Parts by id.
    pub parts: BTreeMap<String, PartDef>,
    /// Models by repo-relative path.
    pub models: Models,
}

thread_local! {
    /// The model paths looked up on this thread while [`record_models`] runs.
    static RECORDED: std::cell::RefCell<Option<std::collections::BTreeSet<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` and returns, with its result, every model path that a
/// [`Models::get`] or [`Models::contains_key`] on this thread looked up
/// meanwhile, loaded or not. The web client streams the sim's models, so
/// each scene declares the ones it can use (FATE-132); a test records
/// what a scene really touches and checks it against the declaration.
pub fn record_models<R>(f: impl FnOnce() -> R) -> (R, std::collections::BTreeSet<String>) {
    RECORDED.with(|r| *r.borrow_mut() = Some(Default::default()));
    let out = f();
    let seen = RECORDED.with(|r| r.borrow_mut().take()).unwrap_or_default();
    (out, seen)
}

/// The library's models by repo-relative path: a map that notes each
/// lookup while [`record_models`] runs.
#[derive(Clone, Debug, Default)]
pub struct Models(BTreeMap<String, Model>);

impl Models {
    fn note(path: &str) {
        RECORDED.with(|r| {
            if let Some(seen) = r.borrow_mut().as_mut()
                && !seen.contains(path)
            {
                seen.insert(path.to_owned());
            }
        });
    }

    /// The model at `path`, if loaded.
    pub fn get(&self, path: &str) -> Option<&Model> {
        Self::note(path);
        self.0.get(path)
    }

    /// Whether the model at `path` is loaded.
    pub fn contains_key(&self, path: &str) -> bool {
        Self::note(path);
        self.0.contains_key(path)
    }

    /// Adds or replaces the model at `path`.
    pub fn insert(&mut self, path: String, model: Model) -> Option<Model> {
        self.0.insert(path, model)
    }

    /// Loaded paths, sorted (not recorded).
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    /// How many models are loaded.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether no model is loaded.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl PartLibrary {
    /// An empty library.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds parts from `(path, text)` pairs. Duplicate ids fail.
    pub fn add_parts<'a>(
        &mut self,
        files: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<(), VehicleError> {
        for (path, text) in files {
            let p = PartDef::parse(text, path)?;
            if self.parts.contains_key(&p.id) {
                return Err(VehicleError::Invalid {
                    path: path.into(),
                    message: format!("duplicate part id {}", p.id),
                });
            }
            self.parts.insert(p.id.clone(), p);
        }
        Ok(())
    }

    /// Adds a glb model under its repo-relative path.
    pub fn add_model(&mut self, path: &str, bytes: &[u8]) -> Result<(), VehicleError> {
        let m = Model::from_glb(bytes, path)?;
        self.models.insert(path.into(), m);
        Ok(())
    }

    /// The glb paths that the parts (and `extra`) reference but are not loaded.
    pub fn missing_models<'a>(&self, extra: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut out: Vec<String> = self
            .parts
            .values()
            .filter_map(|p| match p.mesh_ref() {
                MeshRef::Node { path, .. } => Some(path),
                _ => None,
            })
            .chain(extra.into_iter().map(str::to_owned))
            .filter(|p| !self.models.contains_key(p))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Loads every `data/parts/*.ron` under `root` (sorted by file name) and
    /// every glb they reference. Native only: the web client embeds the files.
    pub fn load_dir(root: &Path) -> Result<Self, VehicleError> {
        let io = |p: &Path, e: std::io::Error| VehicleError::Io {
            path: p.display().to_string(),
            message: e.to_string(),
        };
        let dir = root.join("data/parts");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .map_err(|e| io(&dir, e))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "ron"))
            .collect();
        files.sort();
        let mut texts = Vec::new();
        for f in &files {
            texts.push((
                f.display().to_string(),
                std::fs::read_to_string(f).map_err(|e| io(f, e))?,
            ));
        }
        let mut lib = Self::new();
        lib.add_parts(texts.iter().map(|(p, t)| (p.as_str(), t.as_str())))?;
        lib.load_models(root, std::iter::empty())?;
        Ok(lib)
    }

    /// Loads, from `root`, every model the parts reference plus `extra`
    /// (a vehicle's `model`).
    pub fn load_models<'a>(
        &mut self,
        root: &Path,
        extra: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), VehicleError> {
        for path in self.missing_models(extra) {
            let full = root.join(&path);
            let bytes = std::fs::read(&full).map_err(|e| VehicleError::Io {
                path: full.display().to_string(),
                message: e.to_string(),
            })?;
            self.add_model(&path, &bytes)?;
        }
        Ok(())
    }

    /// A part by id.
    pub fn part(&self, id: &str) -> Option<&PartDef> {
        self.parts.get(id)
    }
}
