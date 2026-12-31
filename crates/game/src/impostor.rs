//! Tree impostor atlases (FATE-128): far trees drawn as camera-facing cards
//! that pick one of eight views. `tools/blender/bake_impostor.py` bakes each
//! tree's `<id>.impostor.png` (unlit colour with alpha), `<id>.impostor_normal.png`
//! (camera-frame normals) and `<id>.impostor.ron` (this file's [`ImpostorDef`])
//! from its committed glb, next to it in `assets/props/<id>/`.

use serde::Deserialize;

/// `<id>.impostor.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpostorDef {
    /// Format version (1).
    pub version: u32,
    /// The colour atlas, beside this file.
    pub colour: String,
    /// The normal atlas, beside this file, if baked.
    pub normal: Option<String>,
    /// Views around +Y; view k is at yaw k * 360 / views degrees from the
    /// front (+Z), counter-clockwise seen from above.
    pub views: u32,
    /// Columns and rows of views (row 0 at the top).
    pub grid: (u32, u32),
    /// Pixels per view side.
    pub view_px: u32,
    /// Metres per view side (orthographic, centred on the trunk).
    pub view_m: f32,
    /// The trunk base's height in a view, as a share of the view from its
    /// bottom edge.
    pub base_v: f32,
    /// The tree's height above its base, m.
    pub height_m: f32,
    /// Its widest reach from the trunk, m.
    pub radius_m: f32,
}

impl ImpostorDef {
    /// Parses and checks one file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let d: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if d.version != 1 {
            return Err(format!("impostor version {}", d.version));
        }
        if d.views == 0 || d.grid.0 * d.grid.1 < d.views || d.view_px == 0 {
            return Err("impostor: views must fit the grid".into());
        }
        if d.view_m <= 0.0 || d.height_m <= 0.0 || !(0.0..1.0).contains(&d.base_v) {
            return Err("impostor: view_m, height_m positive and base_v in 0..1".into());
        }
        Ok(d)
    }

    /// The view to draw for a camera at `yaw` radians about +Y from the
    /// tree's front (+Z), counter-clockwise seen from above: the nearest.
    pub fn view_for(&self, yaw: f32) -> u32 {
        let turn = core::f32::consts::TAU;
        let t = (yaw.rem_euclid(turn) / turn) * self.views as f32;
        (t + 0.5) as u32 % self.views
    }

    /// The atlas cell of view `k`: (column, row), row 0 at the top.
    pub fn cell(&self, k: u32) -> (u32, u32) {
        (k % self.grid.0, k / self.grid.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every baked impostor parses, names atlases that exist and are the
    /// size its grid says, and matches its tree.
    #[test]
    fn every_baked_impostor_is_complete() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/props"));
        let mut n = 0;
        for e in std::fs::read_dir(root).expect("assets/props") {
            let dir = e.expect("entry").path();
            let id = dir.file_name().unwrap().to_string_lossy().to_string();
            let f = dir.join(format!("{id}.impostor.ron"));
            if !f.exists() {
                continue;
            }
            let d = ImpostorDef::parse(&std::fs::read_to_string(&f).unwrap())
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(dir.join(format!("{id}.glb")).exists(), "{id}: no glb");
            for png in std::iter::once(&d.colour).chain(d.normal.as_ref()) {
                let bytes = std::fs::read(dir.join(png)).unwrap_or_else(|_| panic!("{id}: {png}"));
                // PNG IHDR: width and height, big-endian, at bytes 16..24.
                let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
                let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
                assert_eq!(
                    (w, h),
                    (d.grid.0 * d.view_px, d.grid.1 * d.view_px),
                    "{id}: {png}"
                );
            }
            n += 1;
        }
        assert!(n >= 5, "{n} impostors");
    }

    #[test]
    fn the_nearest_view_wraps_round() {
        let d = ImpostorDef {
            version: 1,
            colour: String::new(),
            normal: None,
            views: 8,
            grid: (4, 2),
            view_px: 512,
            view_m: 10.0,
            base_v: 0.02,
            height_m: 9.5,
            radius_m: 3.0,
        };
        let deg = |a: f32| a.to_radians();
        assert_eq!(d.view_for(deg(0.0)), 0);
        assert_eq!(d.view_for(deg(44.0)), 1);
        assert_eq!(d.view_for(deg(350.0)), 0);
        assert_eq!(d.view_for(deg(-90.0)), 6);
        assert_eq!(d.cell(5), (1, 1));
    }
}
