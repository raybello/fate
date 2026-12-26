//! Material properties from `data/materials.ron` (FATE-26): density for mined
//! yield, the tyre surface class, what mining returns, and a debug colour.
//!
//! The file is compiled in, so native, wasm and the servers read the same
//! numbers with no file system. [`MaterialTable::builtin`] parses it once.

use std::sync::OnceLock;

use serde::Deserialize;

use crate::voxel::Material;

/// The tyre model's surface classes (06b §4).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum TireSurface {
    /// Asphalt and concrete.
    Asphalt,
    /// Dirt and grass.
    Dirt,
    /// Sand.
    Sand,
    /// Wet dirt.
    Mud,
    /// Rock and ore.
    Rock,
}

/// One row of `data/materials.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialProps {
    /// The material.
    pub id: Material,
    /// Solid density, kg/m³.
    pub density: f32,
    /// What the tyre model reads on this material.
    pub surface: TireSurface,
    /// Mined output per kilogram: `(material, fraction)`, fractions summing to 1.
    pub yields: Vec<(Material, f32)>,
    /// Linear RGB for the debug terrain renderer.
    pub colour: (f32, f32, f32),
}

/// The whole file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialTable {
    /// File format version.
    pub version: u32,
    /// One entry per solid material.
    pub materials: Vec<MaterialProps>,
}

/// The data file, compiled in.
pub const MATERIALS_RON: &str = include_str!("../../../data/materials.ron");

impl MaterialTable {
    /// Parses and validates a materials file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let t: MaterialTable = ron::from_str(src).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        for m in &Material::ALL[1..] {
            if !t.materials.iter().any(|p| p.id == *m) {
                return Err(format!("{m:?} has no entry"));
            }
        }
        for p in &t.materials {
            if p.id == Material::Air {
                return Err("Air must not have an entry".into());
            }
            let sum: f32 = p.yields.iter().map(|y| y.1).sum();
            if (sum - 1.0).abs() > 1e-4 {
                return Err(format!("{:?} yields sum to {sum}, not 1", p.id));
            }
            if p.density <= 0.0 {
                return Err(format!("{:?} density must be positive", p.id));
            }
        }
        Ok(t)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static MaterialTable {
        static T: OnceLock<MaterialTable> = OnceLock::new();
        T.get_or_init(|| MaterialTable::parse(MATERIALS_RON).expect("data/materials.ron is valid"))
    }

    /// Properties of `m`, or `None` for [`Material::Air`].
    pub fn get(&self, m: Material) -> Option<&MaterialProps> {
        self.materials.iter().find(|p| p.id == m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_file_loads_and_covers_every_material() {
        let t = MaterialTable::builtin();
        assert_eq!(t.materials.len(), Material::ALL.len() - 1);
        assert_eq!(t.get(Material::Dirt).unwrap().density, 1500.0);
        assert_eq!(t.get(Material::Rock).unwrap().density, 2600.0);
        assert_eq!(
            t.get(Material::Concrete).unwrap().surface,
            TireSurface::Asphalt
        );
        assert!(t.get(Material::Air).is_none());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let bad = MATERIALS_RON.replacen("density: 1500.0,", "density: 1500.0, hardness: 3,", 1);
        assert!(MaterialTable::parse(&bad).is_err());
    }
}
