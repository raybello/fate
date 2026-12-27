//! FATE-52: a glb whose texture is a JPEG (as the GenCraft + TRELLIS.2
//! pipeline exports) renders textured. The fixture is a 2 m plane with a
//! 64 × 64 texture, red on its left half and blue on its right, seen from
//! above: both colours must show where the halves are.
//!
//! Needs a GPU adapter; it skips (with a note) where there is none.

use fate_core::{Mat4, Vec3};
use fate_render::{Camera, GlbModel, RenderConfig, Renderer};

const FIXTURE: &[u8] = include_bytes!("data/jpeg_plane.glb");

#[test]
fn a_jpeg_textured_glb_renders_textured() {
    let model = GlbModel::parse(FIXTURE).expect("parse");
    let mut cfg = RenderConfig::new(128, 128);
    cfg.vsync = false;
    let mut r = match pollster::block_on(Renderer::headless(cfg)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipped: no GPU adapter ({e})");
            return;
        }
    };
    let draws = r.upload_glb(&model);
    // From above, +X to the right of the image and −Z up it.
    let cam = Camera {
        eye: Vec3::new(0.0, 2.2, 0.0),
        target: Vec3::ZERO,
        up: Vec3::NEG_Z,
        fov_y: 60f32.to_radians(),
        near: 0.05,
        far: 20.0,
    };
    let mut f = r.begin_frame(&cam);
    for (name, node) in &model.nodes {
        for (mesh, mat) in draws.get(name).into_iter().flatten() {
            f.draw(*mesh, *mat, node.world * Mat4::IDENTITY);
        }
    }
    let img = r.capture(f);
    // `JPEG_TEST_PPM=<file>` keeps the frame (for the PR's picture).
    if let Ok(path) = std::env::var("JPEG_TEST_PPM") {
        let mut ppm = format!("P6 {} {} 255\n", img.width, img.height).into_bytes();
        for px in img.rgba.as_chunks::<4>().0 {
            ppm.extend_from_slice(&px[..3]);
        }
        std::fs::write(path, ppm).expect("write the frame");
    }
    let px = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        [
            img.rgba[i] as i32,
            img.rgba[i + 1] as i32,
            img.rgba[i + 2] as i32,
        ]
    };
    let (left, right) = (px(40, 64), px(88, 64));
    eprintln!("left half {left:?}, right half {right:?}");
    assert!(left[0] > left[2] + 30, "the left half is not red: {left:?}");
    assert!(
        right[2] > right[0] + 30,
        "the right half is not blue: {right:?}"
    );
}
