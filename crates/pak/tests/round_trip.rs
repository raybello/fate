//! Builds paks and reads them back.
#![cfg(feature = "build")]

use std::path::{Path, PathBuf};

use fate_pak::build::{Built, build, read_files, streamed};
use fate_pak::{Codec, Index, PakError, PakFile};

fn inputs() -> Vec<(String, Vec<u8>)> {
    // Noise does not compress; text does.
    let mut x = 1u32;
    let noise = std::iter::repeat_with(|| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    });
    vec![
        ("b/text".into(), b"scrap and steel ".repeat(500)),
        ("a/noise".into(), noise.take(5000).collect()),
        ("c/empty".into(), Vec::new()),
        ("c/more".into(), b"more text ".repeat(700)),
    ]
}

/// A fresh folder with `built` written into it.
fn write(name: &str, built: &Built) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fate.pak"), &built.pak).unwrap();
    for (n, b) in &built.volumes {
        std::fs::write(dir.join(n), b).unwrap();
    }
    dir.join("fate.pak")
}

#[test]
fn both_layouts_round_trip() {
    for (name, volume) in [("one", None), ("volumes", Some(5010))] {
        let built = build(inputs(), volume, 19).unwrap();
        assert_eq!(built.volumes.is_empty(), volume.is_none());
        let pak = PakFile::open(write(name, &built)).unwrap();
        for (path, bytes) in inputs() {
            assert_eq!(pak.read(&path).unwrap().unwrap(), bytes, "{name} {path}");
        }
        assert!(pak.read("a/nope").is_none());
        let codec = |p| pak.index().find(p).unwrap().codec;
        assert_eq!(codec("a/noise"), Codec::Raw);
        assert_eq!(codec("b/text"), Codec::Zstd);
    }
}

#[test]
fn output_depends_only_on_the_files() {
    let mut reversed = inputs();
    reversed.reverse();
    let (a, b) = (
        build(inputs(), Some(5010), 19).unwrap(),
        build(reversed, Some(5010), 19).unwrap(),
    );
    assert_eq!(a.pak, b.pak);
    assert_eq!(a.volumes, b.volumes);

    // Changing the last file leaves the first volume's name alone.
    let mut edited = inputs();
    edited[3].1.push(b'!');
    let c = build(edited, Some(5010), 19).unwrap();
    assert_eq!(a.volumes[0], c.volumes[0]);
    assert_ne!(a.volumes.last(), c.volumes.last());
    assert_ne!(a.pak, c.pak);
}

#[test]
fn damage_is_an_error() {
    let built = build(inputs(), None, 19).unwrap();
    // Every cut and every flipped byte of the head and index is refused,
    // except the reserved field.
    let index_len = Index::len_from_head(&built.pak).unwrap();
    for i in 0..index_len {
        assert!(Index::parse(&built.pak[..i]).is_err(), "cut at {i}");
        let mut bad = built.pak.clone();
        bad[i] ^= 0x55;
        assert_eq!(Index::parse(&bad).is_ok(), (6..8).contains(&i), "byte {i}");
    }
    // A flipped data byte fails the entry it is in.
    let mut bad = built.pak.clone();
    let e = built.index.find("b/text").unwrap();
    let at = built.index.locate(e).1;
    bad[at.start as usize + 9] ^= 0x55;
    let stored = &bad[at.start as usize..at.end as usize];
    assert!(matches!(e.unpack(stored), Err(PakError::BadEntry { .. })));
    assert!(e.unpack(&stored[1..]).is_err());
}

#[test]
fn a_path_twice_is_refused() {
    let twice = vec![("a".to_string(), vec![1]), ("a".to_string(), vec![2])];
    assert!(build(twice, None, 1).is_err());
}

#[test]
fn the_real_assets_round_trip() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (paths, _) = streamed(&root).unwrap();
    for p in [
        "assets/vehicles/pickup/pickup.glb",
        // Referenced as "….glb#base".
        "assets/weapons/mg_rapid/mg_rapid.glb",
        "assets/ui/title_bg.png",
        "assets/ui/vehicle_topdown_pickup_regions.png",
    ] {
        assert!(paths.iter().any(|x| x == p), "{p} is not streamed");
    }
    let files = read_files(&root, &paths).unwrap();
    let built = build(files.clone(), Some(1 << 20), 1).unwrap();
    // Cloudflare refuses a static file over 25 MiB.
    assert!(built.volumes.iter().all(|(_, b)| b.len() < 25 << 20));
    let pak = PakFile::open(write("real", &built)).unwrap();
    for (path, bytes) in files {
        assert!(pak.read(&path).unwrap().unwrap() == bytes, "{path}");
    }
}
