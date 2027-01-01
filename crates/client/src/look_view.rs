//! The open world's look (FATE-128, `data/world_look.ron`): each frame the
//! lighting cycle's sample is graded, its sky, sun and fog tinted, by the
//! time of day and the biome around the camera, and the ambient dust follows
//! the biome. Only scenes with the open world's foliage take it, so mission
//! scenes keep their look. The client's alone; it changes no replay.

use fate_core::{Vec3, WorldOrigin};
use fate_game::foliage::Foliage;
use fate_render::{Lighting, Renderer};
use fate_world::look::{LookParams, biome_weights, blend, time_weights};

/// The look's state: the biome blend it follows and the lighting it graded.
#[derive(Default)]
pub struct LookView {
    /// Biome weights now (plains, rocky hills, mesa), following the camera.
    weights: Option<[f32; 3]>,
    /// The ungraded lighting: the cycle's sample, kept while nothing samples
    /// it again (a frozen preset).
    base: Option<Lighting>,
    /// What this view set last frame.
    applied: Option<Lighting>,
    /// Turned off (captures' before frames).
    pub off: bool,
    /// The ambient dust rate's multiplier, from the biome (1 with no look).
    pub dust: f32,
}

impl LookView {
    /// Grades `r.lighting` for the camera at `eye` (local), `dt` seconds on.
    pub fn frame(&mut self, r: &mut Renderer, app: &fate_core::App, eye: Vec3, dt: f64) {
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            return;
        };
        // This frame's sample, or the one graded last frame if nothing
        // sampled the cycle since.
        let base = match (self.applied, self.base) {
            (Some(a), Some(b)) if a == r.lighting => b,
            _ => r.lighting,
        };
        self.base = Some(base);
        if self.off {
            r.lighting = base;
            self.applied = None;
            self.dust = 1.0;
            return;
        }
        let p = LookParams::builtin();
        let origin = *app.world.resource::<WorldOrigin>();
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        let want = biome_weights(&foliage.generator, at.x, at.z, p.blend_radius_m);
        let k = 1.0 - (-p.blend_per_s * dt as f32).exp();
        let w = match self.weights {
            Some(w) => [0, 1, 2].map(|i| w[i] + (want[i] - w[i]) * k),
            None => want,
        };
        self.weights = Some(w);
        let look = blend(p, time_weights(base.sun_dir), w);
        let mut l = base;
        l.grade *= look.grade;
        l.sky *= look.zenith;
        l.horizon *= look.horizon;
        l.sun_color *= look.sun;
        l.moon_color *= look.sun;
        l.fog_density *= look.fog;
        l.height_fog.0 *= look.height_fog;
        l.exposure *= look.exposure;
        r.lighting = l;
        self.applied = Some(l);
        self.dust = look.dust;
    }
}
