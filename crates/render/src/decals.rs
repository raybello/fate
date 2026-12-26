//! Projected box decals for damage and dirt (FATE-30), at most
//! [`fate_core::visual::MAX_DECALS`].
//!
//! A decal is a box in world space. Every lit and terrain fragment inside it
//! is tinted: the shader moves the fragment into the box's unit cube, fades
//! by the distance from the projection axis's ends and by how much the
//! surface faces the projection, and draws a procedural pattern for the
//! kind. Decals are evaluated in the forward shaders, so they work with MSAA
//! and on WebGL2 without a depth read-back.

use fate_core::{Mat4, Vec3};

/// What a decal looks like.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DecalKind {
    /// Splattered mud and dust.
    Dirt,
    /// Burn marks from heat and explosions.
    Scorch,
    /// Scratched paint with bright metal showing.
    Scratch,
}

impl DecalKind {
    fn code(self) -> f32 {
        match self {
            DecalKind::Dirt => 0.0,
            DecalKind::Scorch => 1.0,
            DecalKind::Scratch => 2.0,
        }
    }
}

/// A projected decal.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Decal {
    /// Maps the unit cube (−0.5..0.5) to the decal's world box. Its local
    /// −Y is the projection direction.
    pub transform: Mat4,
    /// The pattern.
    pub kind: DecalKind,
    /// Linear RGB tint and strength (alpha).
    pub color: [f32; 4],
    /// Pattern seed.
    pub seed: u32,
}

impl Decal {
    /// A decal of `size` metres (width, depth, length) at `centre`, projected
    /// along `-normal` onto the surface.
    pub fn on_surface(centre: Vec3, normal: Vec3, size: Vec3, kind: DecalKind) -> Self {
        let n = normal.normalize_or(Vec3::Y);
        let rot = fate_core::Quat::from_rotation_arc(Vec3::Y, n);
        let color = match kind {
            DecalKind::Dirt => [0.15, 0.11, 0.075, 0.85],
            DecalKind::Scorch => [0.02, 0.018, 0.015, 0.9],
            DecalKind::Scratch => [0.75, 0.74, 0.72, 0.9],
        };
        Self {
            transform: Mat4::from_scale_rotation_translation(size, rot, centre),
            kind,
            color,
            seed: 1,
        }
    }
}

/// Handle to a live decal. A handle whose slot was reused is stale and is
/// ignored.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct DecalId {
    slot: u32,
    generation: u32,
}

/// One decal as the shader reads it (6 × vec4: inverse, colour, params).
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct DecalRaw {
    /// World to unit cube.
    pub inv: [[f32; 4]; 4],
    pub color: [f32; 4],
    /// kind, seed, unused, unused.
    pub params: [f32; 4],
}

/// The live decals: a ring of slots, oldest replaced first.
pub struct DecalSet {
    slots: Vec<Option<(Decal, u32)>>,
    generation: u32,
    next: usize,
}

impl DecalSet {
    /// `cap` slots.
    pub fn new(cap: usize) -> Self {
        Self {
            slots: vec![None; cap.max(1)],
            generation: 0,
            next: 0,
        }
    }

    /// Adds a decal, replacing the oldest when full.
    pub fn add(&mut self, d: Decal) -> DecalId {
        let free = self.slots.iter().position(Option::is_none);
        let slot = free.unwrap_or(self.next);
        if free.is_none() {
            self.next = (self.next + 1) % self.slots.len();
        }
        self.generation = self.generation.wrapping_add(1);
        self.slots[slot] = Some((d, self.generation));
        DecalId {
            slot: slot as u32,
            generation: self.generation,
        }
    }

    fn live_mut(&mut self, id: DecalId) -> Option<&mut Option<(Decal, u32)>> {
        self.slots
            .get_mut(id.slot as usize)
            .filter(|s| s.as_ref().is_some_and(|(_, g)| *g == id.generation))
    }

    /// Moves a decal (one on a moving part). Stale ids are ignored.
    pub fn set_transform(&mut self, id: DecalId, transform: Mat4) {
        if let Some(Some((d, _))) = self.live_mut(id) {
            d.transform = transform;
        }
    }

    /// Removes a decal. Stale ids are ignored.
    pub fn remove(&mut self, id: DecalId) {
        if let Some(s) = self.live_mut(id) {
            *s = None;
        }
    }

    /// Removes every decal.
    pub fn clear(&mut self) {
        self.slots.iter_mut().for_each(|s| *s = None);
    }

    /// Live decals.
    pub fn len(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    /// No live decals.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Changes the slot count (a preset switch), keeping the newest decals.
    pub fn resize(&mut self, cap: usize) {
        let mut live: Vec<(Decal, u32)> = self.slots.iter().flatten().copied().collect();
        live.sort_by_key(|(_, g)| *g);
        let cap = cap.max(1);
        let keep = live.split_off(live.len().saturating_sub(cap));
        self.slots = vec![None; cap];
        for (i, d) in keep.into_iter().enumerate() {
            self.slots[i] = Some(d);
        }
        self.next = 0;
    }

    /// The shader records, live slots only.
    pub(crate) fn raw(&self) -> Vec<DecalRaw> {
        self.slots
            .iter()
            .flatten()
            .map(|(d, _)| {
                DecalRaw {
                    inv: d.transform.inverse().to_cols_array_2d(),
                    color: d.color,
                    // The shader reads the projection axis from the
                    // inverse's second row.
                    params: [d.kind.code(), (d.seed % 97) as f32, 0.0, 0.0],
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d() -> Decal {
        Decal::on_surface(Vec3::ZERO, Vec3::Y, Vec3::ONE, DecalKind::Dirt)
    }

    #[test]
    fn full_sets_replace_the_oldest_and_stale_ids_do_nothing() {
        let mut s = DecalSet::new(3);
        let a = s.add(d());
        let _b = s.add(d());
        let _c = s.add(d());
        let e = s.add(d());
        assert_eq!(s.len(), 3);
        // `a` was replaced by `e`; removing `a` must not remove `e`.
        s.remove(a);
        assert_eq!(s.len(), 3);
        s.remove(e);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn the_inverse_maps_the_box_to_the_unit_cube() {
        let dec = Decal::on_surface(
            Vec3::new(2.0, 1.0, 0.0),
            Vec3::X,
            Vec3::new(1.0, 0.4, 2.0),
            DecalKind::Scorch,
        );
        let mut s = DecalSet::new(4);
        s.add(dec);
        let raw = s.raw()[0];
        let inv = Mat4::from_cols_array_2d(&raw.inv);
        let local = inv.transform_point3(Vec3::new(2.0, 1.0, 0.0));
        assert!(local.length() < 1e-5);
        // The inverse's second row is the projection axis: the normal.
        let row1 = Vec3::new(inv.x_axis.y, inv.y_axis.y, inv.z_axis.y).normalize();
        assert!((row1 - Vec3::X).length() < 1e-5, "{row1}");
        let edge = inv.transform_point3(Vec3::new(2.2, 1.0, 0.0));
        assert!((edge.y - 0.5).abs() < 1e-4, "{edge}");
    }

    #[test]
    fn shrinking_keeps_the_newest() {
        let mut s = DecalSet::new(4);
        for k in 0..4u32 {
            let mut x = d();
            x.seed = k;
            s.add(x);
        }
        s.resize(2);
        let seeds: Vec<f32> = s.raw().iter().map(|r| r.params[1]).collect();
        assert_eq!(seeds, vec![2.0, 3.0]);
    }
}
