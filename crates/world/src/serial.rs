//! Chunk serialisation for saves (FATE-26; used from Phase 2): a small
//! header, then the distances and materials run-length encoded and
//! compressed with zstd.
//!
//! ```text
//! "FCHK" | format u8 = 1 | x, y, z i64 LE | lod u8 | version u32 LE | zstd(RLE(P(sdf) ‖ P(mat)))
//! P: samples in column order (z, then x, then y fastest), each minus the
//!    same sample one column back (x − 1, or z − 1 at x = 0), wrapping u8
//! RLE: (run u8 in 1..=255, byte u8) pairs
//! ```
//!
//! Terrain is mostly a height field, so neighbouring columns are nearly
//! equal and the prediction leaves long runs of zeros; that takes a typical
//! surface chunk from 72 KB to under 4 KB.
//!
//! zstd is `ruzstd`, pure Rust, so wasm builds need no C toolchain and the
//! bytes are identical on every platform.

use std::io::Read;

use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{CompressionLevel, compress_to_vec};

use crate::voxel::{Chunk, ChunkCoord, SAMPLE_COUNT, SAMPLES, index};

const MAGIC: &[u8; 4] = b"FCHK";
const FORMAT: u8 = 1;
const HEADER: usize = 4 + 1 + 24 + 1 + 4;

/// Errors from [`decode`].
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DecodeError {
    /// Not a chunk file, or a format this build cannot read.
    #[error("not a chunk record (bad magic or format)")]
    BadHeader,
    /// The compressed body is damaged.
    #[error("bad zstd body: {0}")]
    Zstd(String),
    /// The run-length data has the wrong length.
    #[error("bad run-length body")]
    BadBody,
}

/// Run-length encodes `bytes`.
pub fn rle_encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let mut n = 1;
        while i + n < bytes.len() && bytes[i + n] == b && n < 255 {
            n += 1;
        }
        out.push(n as u8);
        out.push(b);
        i += n;
    }
    out
}

/// Inverse of [`rle_encode`].
pub fn rle_decode(rle: &[u8]) -> Result<Vec<u8>, DecodeError> {
    if !rle.len().is_multiple_of(2) {
        return Err(DecodeError::BadBody);
    }
    let mut out = Vec::with_capacity(2 * SAMPLE_COUNT);
    for p in rle.as_chunks::<2>().0 {
        if p[0] == 0 {
            return Err(DecodeError::BadBody);
        }
        out.extend(std::iter::repeat_n(p[1], p[0] as usize));
    }
    Ok(out)
}

/// The column order: `(z, x)` columns, `y` fastest, as sample indices.
fn column_order() -> impl Iterator<Item = (usize, usize)> {
    (0..SAMPLES).flat_map(|z| {
        (0..SAMPLES).flat_map(move |x| {
            (0..SAMPLES).map(move |y| {
                let prev = if x > 0 {
                    index(x - 1, y, z)
                } else if z > 0 {
                    index(0, y, z - 1)
                } else {
                    usize::MAX
                };
                (index(x, y, z), prev)
            })
        })
    })
}

fn predict(values: &[u8], out: &mut Vec<u8>) {
    for (i, prev) in column_order() {
        let p = values.get(prev).copied().unwrap_or(0);
        out.push(values[i].wrapping_sub(p));
    }
}

fn unpredict(residuals: &[u8], values: &mut [u8]) {
    for ((i, prev), r) in column_order().zip(residuals) {
        let p = if prev == usize::MAX { 0 } else { values[prev] };
        values[i] = r.wrapping_add(p);
    }
}

/// Serialises a chunk and its coordinate.
pub fn encode(coord: ChunkCoord, chunk: &Chunk) -> Vec<u8> {
    let sdf: Vec<u8> = chunk.sdf.iter().map(|&v| v as u8).collect();
    let mut raw = Vec::with_capacity(2 * SAMPLE_COUNT);
    predict(&sdf, &mut raw);
    predict(&chunk.mat[..], &mut raw);
    let body = compress_to_vec(&rle_encode(&raw)[..], CompressionLevel::Fastest);
    let mut out = Vec::with_capacity(HEADER + body.len());
    out.extend_from_slice(MAGIC);
    out.push(FORMAT);
    for v in [coord.x, coord.y, coord.z] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.push(coord.lod);
    out.extend_from_slice(&chunk.version.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Reads a record written by [`encode`].
pub fn decode(bytes: &[u8]) -> Result<(ChunkCoord, Chunk), DecodeError> {
    if bytes.len() < HEADER || &bytes[..4] != MAGIC || bytes[4] != FORMAT {
        return Err(DecodeError::BadHeader);
    }
    let i64_at = |o: usize| i64::from_le_bytes(bytes[o..o + 8].try_into().expect("8 bytes"));
    let coord = ChunkCoord::at_lod(i64_at(5), i64_at(13), i64_at(21), bytes[29]);
    let version = u32::from_le_bytes(bytes[30..34].try_into().expect("4 bytes"));
    let mut dec =
        StreamingDecoder::new(&bytes[HEADER..]).map_err(|e| DecodeError::Zstd(e.to_string()))?;
    let mut rle = Vec::new();
    dec.read_to_end(&mut rle)
        .map_err(|e| DecodeError::Zstd(e.to_string()))?;
    let raw = rle_decode(&rle)?;
    if raw.len() != 2 * SAMPLE_COUNT {
        return Err(DecodeError::BadBody);
    }
    let mut chunk = Chunk::air();
    let mut sdf = vec![0u8; SAMPLE_COUNT];
    unpredict(&raw[..SAMPLE_COUNT], &mut sdf);
    for (d, s) in chunk.sdf.iter_mut().zip(&sdf) {
        *d = *s as i8;
    }
    unpredict(&raw[SAMPLE_COUNT..], &mut chunk.mat[..]);
    chunk.version = version;
    Ok((coord, chunk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, EditOp};
    use crate::source::TestTerrain;
    use crate::voxel::Material;
    use crate::world_data::WorldData;
    use fate_core::{Vec3, WorldPos};

    #[test]
    fn rle_round_trips() {
        let data: Vec<u8> = (0..2000u32)
            .map(|i| (i / 300) as u8)
            .chain([7; 600])
            .collect();
        assert_eq!(rle_decode(&rle_encode(&data)).unwrap(), data);
        assert!(rle_decode(&[0, 1]).is_err());
    }

    #[test]
    fn chunks_round_trip_and_stay_small() {
        let mut w = WorldData::new(9, Box::new(TestTerrain::new(9)));
        let c = ChunkCoord::new(1, 0, -2);
        w.load(c);
        let p = WorldPos::new(c.xyz(), Vec3::new(8.0, 3.0, 8.0));
        w.apply(&Edit::sphere(p, 2.0, EditOp::Remove, Material::Air));
        let chunk = w.chunk(c).unwrap();
        let bytes = encode(c, chunk);
        let (c2, back) = decode(&bytes).unwrap();
        assert_eq!(c2, c);
        assert_eq!(&back, chunk);
        // 06b budget: 8 KB or less for typical terrain.
        assert!(bytes.len() <= 8 * 1024, "{} bytes", bytes.len());
    }

    #[test]
    fn damaged_records_are_rejected() {
        let c = ChunkCoord::new(0, 0, 0);
        let mut bytes = encode(c, &Chunk::air());
        assert!(decode(&bytes[..10]).is_err());
        bytes[0] = b'X';
        assert_eq!(decode(&bytes), Err(DecodeError::BadHeader));
    }
}
