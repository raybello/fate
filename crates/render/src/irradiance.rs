//! Incremental, camera-local irradiance probes for the forward scene pass.
//! Each probe stores a diffuse bounce weight in RGB and sky visibility in A.

use std::sync::OnceLock;

use fate_core::{CHUNK_SIZE, WorldOrigin};
use glam::{I64Vec3, Vec3};
use serde::Deserialize;

pub(crate) const SIDE: usize = 5;
const COUNT: usize = SIDE * SIDE * SIDE;
const OPEN_SKY: [u8; 4] = [0, 0, 0, 255];

/// Probe quality. Data selects the default for the native and web clients.
#[derive(Clone, Copy, Debug, Deserialize)]
pub enum Tier {
    /// Legacy ambient shading.
    Off,
    /// Coarse probes with a small per-frame ray budget.
    Low,
    /// Denser probes and more rays per update.
    High,
}

impl Tier {
    /// Parses a launch override.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "low" => Some(Self::Low),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    /// The authored sandbox default on the measured rendering backends.
    pub fn sandbox_default(backend: crate::Backend) -> Self {
        match backend {
            crate::Backend::Metal | crate::Backend::WebGpu => config().sandbox_default,
            _ => Self::platform_default(),
        }
    }

    /// The authored platform default.
    pub fn platform_default() -> Self {
        if cfg!(target_arch = "wasm32") {
            config().web_default
        } else {
            config().native_default
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Quality {
    spacing_m: f32,
    trace_m: f32,
    probes_per_frame: usize,
    rays: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    web_default: Tier,
    native_default: Tier,
    sandbox_default: Tier,
    low: Quality,
    high: Quality,
    ambient_floor: f32,
    bounce: (f32, f32, f32),
    normal_offset_cells: f32,
}

fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let c: Config = ron::from_str(include_str!("../../../data/irradiance.ron"))
            .expect("valid irradiance RON");
        for q in [c.low, c.high] {
            assert!(q.spacing_m > 0.0 && q.trace_m > 0.0);
            assert!((1..=COUNT).contains(&q.probes_per_frame));
            assert!((1..=RAYS.len()).contains(&q.rays));
        }
        c
    })
}

const RAYS: [Vec3; 9] = [
    Vec3::Y,
    Vec3::new(0.8, 0.6, 0.0),
    Vec3::new(-0.8, 0.6, 0.0),
    Vec3::new(0.0, 0.6, 0.8),
    Vec3::new(0.0, 0.6, -0.8),
    Vec3::new(0.671, 0.316, 0.671),
    Vec3::new(-0.671, 0.316, 0.671),
    Vec3::new(0.671, 0.316, -0.671),
    Vec3::new(-0.671, 0.316, -0.671),
];

fn cell(i: usize) -> I64Vec3 {
    I64Vec3::new(
        (i % SIDE) as i64,
        (i / SIDE % SIDE) as i64,
        (i / (SIDE * SIDE)) as i64,
    )
}

fn index(p: I64Vec3) -> usize {
    (p.z as usize * SIDE + p.y as usize) * SIDE + p.x as usize
}

pub(crate) struct Volume {
    pub texels: [[u8; 4]; COUNT],
    pub min: Vec3,
    pub spacing: f32,
}

impl Volume {
    pub fn settings() -> [f32; 4] {
        [
            config().ambient_floor,
            config().normal_offset_cells,
            SIDE as f32,
            0.0,
        ]
    }
}

/// Presentation cache. Cells stay anchored in absolute world space while
/// their volume scrolls with the focus, including across an origin shift.
pub struct Grid {
    quality: Quality,
    min: Option<I64Vec3>,
    texels: [[u8; 4]; COUNT],
    sampled: [bool; COUNT],
    cursor: usize,
}

impl Grid {
    /// Allocates only when probe lighting is enabled.
    pub fn new(tier: Tier) -> Option<Self> {
        let quality = match tier {
            Tier::Off => return None,
            Tier::Low => config().low,
            Tier::High => config().high,
        };
        Some(Self {
            quality,
            min: None,
            texels: [OPEN_SKY; COUNT],
            sampled: [false; COUNT],
            cursor: 0,
        })
    }

    /// Updates a bounded number of probes with read-only static geometry
    /// rays. The caller returns the first hit distance, or no hit.
    pub fn shade(
        &mut self,
        frame: &mut crate::Frame,
        focus: Vec3,
        origin: WorldOrigin,
        mut trace: impl FnMut(Vec3, Vec3, f32) -> Option<f32>,
    ) {
        let spacing = self.quality.spacing_m;
        let world_origin = origin.0.as_dvec3() * f64::from(CHUNK_SIZE);
        let centre = ((world_origin + focus.as_dvec3()) / f64::from(spacing))
            .floor()
            .as_i64vec3();
        let min = centre - I64Vec3::splat((SIDE / 2) as i64);
        if let Some(old_min) = self.min
            && old_min != min
        {
            let previous = self.texels;
            let sampled = self.sampled;
            let shift = min - old_min;
            for i in 0..COUNT {
                let from = cell(i) + shift;
                if from.min_element() >= 0 && from.max_element() < SIDE as i64 {
                    let from = index(from);
                    self.texels[i] = previous[from];
                    self.sampled[i] = sampled[from];
                } else {
                    self.texels[i] = OPEN_SKY;
                    self.sampled[i] = false;
                }
            }
        }
        self.min = Some(min);
        let min_local = (min.as_dvec3() * f64::from(spacing) - world_origin).as_vec3();
        let extent = self.quality.trace_m;
        let colour = Vec3::from(config().bounce);
        for _ in 0..self.quality.probes_per_frame {
            let i = (0..COUNT)
                .filter(|&i| !self.sampled[i])
                .min_by_key(|&i| (min + cell(i) - centre).abs().element_sum())
                .unwrap_or(self.cursor);
            self.cursor = (i + 1) % COUNT;
            let pos = min_local + (cell(i).as_vec3() + Vec3::splat(0.5)) * spacing;
            let mut open = 0.0;
            let mut nearby = 0.0;
            let mut weights = 0.0;
            for ray in &RAYS[..self.quality.rays] {
                let weight = ray.y;
                weights += weight;
                match trace(pos, ray.normalize(), extent) {
                    Some(distance) => nearby += (1.0 - distance / extent) * weight,
                    None => open += weight,
                }
            }
            let visibility = open / weights;
            let bounce = colour * (nearby / weights) * visibility;
            self.sampled[i] = true;
            self.texels[i] = bounce
                .extend(visibility)
                .to_array()
                .map(|v| (v * 255.0).round() as u8);
        }
        frame.irradiance = Some(Volume {
            texels: self.texels,
            min: min_local,
            spacing,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, Frame};

    #[test]
    fn updates_are_budgeted_and_occlusion_follows_static_geometry() {
        let mut grid = Grid::new(Tier::Low).unwrap();
        let mut frame = Frame::new(Camera::default(), Vec::new());
        let mut rays = 0;
        grid.shade(&mut frame, Vec3::ZERO, WorldOrigin::default(), |_, _, _| {
            rays += 1;
            Some(2.0)
        });
        assert_eq!(rays, grid.quality.probes_per_frame * grid.quality.rays);
        assert_eq!(
            frame.irradiance.as_ref().unwrap().texels[index(I64Vec3::splat((SIDE / 2) as i64))][3],
            0
        );
        for _ in 0..COUNT {
            grid.shade(&mut frame, Vec3::ZERO, WorldOrigin::default(), |_, _, _| {
                None
            });
        }
        assert!(
            frame
                .irradiance
                .as_ref()
                .unwrap()
                .texels
                .iter()
                .all(|&probe| probe == OPEN_SKY)
        );
    }

    #[test]
    fn origin_shift_keeps_absolute_probe_positions() {
        let mut grid = Grid::new(Tier::Low).unwrap();
        let mut frame = Frame::new(Camera::default(), Vec::new());
        let origin = WorldOrigin::default();
        grid.shade(&mut frame, Vec3::ZERO, origin, |_, _, _| None);
        let min = frame.irradiance.as_ref().unwrap().min;
        let shifted = WorldOrigin(glam::IVec3::X);
        grid.shade(&mut frame, -Vec3::X * CHUNK_SIZE, shifted, |_, _, _| None);
        assert_eq!(
            frame.irradiance.as_ref().unwrap().min + Vec3::X * CHUNK_SIZE,
            min
        );
    }
}
