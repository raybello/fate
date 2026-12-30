//! `fate.pak` (FATE-65, spec 07b §11): the files the clients stream, packed
//! as zstd entries behind an index, so a reader fetches any one entry by
//! byte range. The web client reads it over HTTP, the desktop client from
//! disk.
//!
//! ```text
//! head    "FPAK" | version u16 | reserved u16 | index_len u32 | xxh3(index) u64
//! index   volumes u16, { name_len u8, name, size u64 }
//!         entries u32, { path_len u16, path, volume u16, codec u8,
//!                        offset u64, stored u32, raw u32, xxh3(raw) u64 }
//! data    the entries of the volume with the empty name, if there is one
//! ```
//!
//! Integers are little-endian and entries are sorted by path. A **volume** is
//! where entries live. A desktop pak is one file: its only volume has the
//! empty name, and offsets count from the end of the index. A web pak keeps
//! only the index in `fate.pak`; its volumes are files beside it, named by
//! their content hash. Hosts that ignore `Range` (Cloudflare's static assets
//! answer 200 with the whole file) then cost one small volume rather than the
//! whole pack, no file nears their 25 MiB cap, and a volume whose assets did
//! not change keeps its name, so it stays cached across deploys.

#[cfg(feature = "build")]
pub mod build;
#[cfg(feature = "build")]
pub mod cli;

use std::io::Read;
use std::ops::Range;

/// The crate's name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
/// Internal crates this one may depend on (docs/architecture/overview.md).
pub const INTERNAL_DEPS: &[&str] = &[];

const MAGIC: &[u8; 4] = b"FPAK";
const VERSION: u16 = 1;
/// Bytes before the index.
pub const HEAD_LEN: usize = 20;

/// Why a pak, or an entry of it, could not be read.
#[derive(Debug, thiserror::Error)]
pub enum PakError {
    /// Not a pak, or one this build cannot read.
    #[error("not a fate.pak this build can read")]
    BadHead,
    /// The index is cut short, damaged or inconsistent.
    #[error("bad pak index: {0}")]
    BadIndex(&'static str),
    /// An entry's bytes are cut short or damaged.
    #[error("bad pak entry {path}: {why}")]
    BadEntry {
        /// The entry's path.
        path: String,
        /// What is wrong with it.
        why: String,
    },
    /// Reading the file failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// How an entry is stored.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Codec {
    /// As it is: zstd would not have made it usefully smaller (PNG).
    Raw,
    /// One zstd frame.
    Zstd,
}

/// Where entries are stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// The file beside the pak; empty for the pak itself.
    pub name: String,
    /// Bytes of entry data in it.
    pub size: u64,
}

/// One packed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The path clients ask for (`assets/vehicles/pickup/pickup.glb`).
    pub path: String,
    /// Index into [`Index::volumes`].
    pub volume: u16,
    /// How it is stored.
    pub codec: Codec,
    /// First byte in the volume's data.
    pub offset: u64,
    /// Bytes stored.
    pub stored: u32,
    /// Bytes unpacked.
    pub raw: u32,
    /// xxh3-64 of the unpacked bytes.
    pub hash: u64,
}

impl Entry {
    /// Unpacks `stored`, this entry's bytes from its volume, and checks the
    /// result against the index's length and hash.
    pub fn unpack(&self, stored: &[u8]) -> Result<Vec<u8>, PakError> {
        let mut u = self.unpacker(stored)?;
        while !u.step(usize::MAX)? {}
        Ok(u.out)
    }

    /// [`unpack`](Self::unpack) in steps, for a thread that has frames to
    /// draw meanwhile.
    pub fn unpacker<'a>(&self, stored: &'a [u8]) -> Result<Unpacker<'a>, PakError> {
        if stored.len() != self.stored as usize {
            let why = format!("{} bytes, not {}", stored.len(), self.stored);
            return Err(self.bad(why));
        }
        let from: Box<dyn Read + 'a> = match self.codec {
            Codec::Raw => Box::new(stored),
            Codec::Zstd => Box::new(
                ruzstd::decoding::StreamingDecoder::new(stored)
                    .map_err(|e| self.bad(e.to_string()))?,
            ),
        };
        Ok(Unpacker {
            entry: self.clone(),
            // One byte past the length the index gives, so a damaged frame
            // cannot unpack without end.
            from: from.take(u64::from(self.raw) + 1),
            out: Vec::with_capacity(self.raw as usize),
            hash: xxhash_rust::xxh3::Xxh3::new(),
        })
    }

    fn bad(&self, why: String) -> PakError {
        PakError::BadEntry {
            path: self.path.clone(),
            why,
        }
    }
}

/// An entry being unpacked.
pub struct Unpacker<'a> {
    entry: Entry,
    from: std::io::Take<Box<dyn Read + 'a>>,
    hash: xxhash_rust::xxh3::Xxh3,
    /// The bytes so far; the entry's once [`step`](Self::step) says so.
    pub out: Vec<u8>,
}

impl Unpacker<'_> {
    /// Unpacks up to `bytes` more; true once all of it is out and checked.
    pub fn step(&mut self, bytes: usize) -> Result<bool, PakError> {
        let from = self.out.len();
        let got = (&mut self.from)
            .take(bytes as u64)
            .read_to_end(&mut self.out)
            .map_err(|e| self.entry.bad(e.to_string()))?;
        self.hash.update(&self.out[from..]);
        if got > 0 {
            return Ok(false);
        }
        let whole = self.out.len() == self.entry.raw as usize;
        if !whole || self.hash.digest() != self.entry.hash {
            return Err(self.entry.bad("wrong length or hash".into()));
        }
        Ok(true)
    }
}

/// A pak's index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    /// The files entries are in.
    pub volumes: Vec<Volume>,
    /// The entries, sorted by path.
    pub entries: Vec<Entry>,
    /// Bytes before the data of the pak's own volume (head and index).
    data_start: u64,
}

impl Index {
    /// How many bytes the head and index take, from the first [`HEAD_LEN`]
    /// bytes of a pak.
    pub fn len_from_head(head: &[u8]) -> Result<usize, PakError> {
        let mut r = Cursor(head);
        let ok = r.take(4) == Some(MAGIC) && r.u16() == Some(VERSION) && r.u16().is_some();
        let len = r.u32().filter(|_| ok).ok_or(PakError::BadHead)?;
        Ok(HEAD_LEN + len as usize)
    }

    /// Reads the head and index at the start of `pak`; what follows them is
    /// ignored.
    pub fn parse(pak: &[u8]) -> Result<Self, PakError> {
        let end = Self::len_from_head(pak)?;
        let short = PakError::BadIndex("cut short");
        let hash = pak.get(12..HEAD_LEN).ok_or(PakError::BadHead)?;
        let body = pak.get(HEAD_LEN..end).ok_or(short)?;
        if xxhash_rust::xxh3::xxh3_64(body).to_le_bytes() != hash {
            return Err(PakError::BadIndex("wrong hash"));
        }
        let mut index = Self::parse_body(&mut Cursor(body))
            .ok_or(PakError::BadIndex("cut short or not UTF-8"))?;
        index.data_start = end as u64;
        for e in &index.entries {
            let fits = index.volumes.get(usize::from(e.volume)).is_some_and(|v| {
                e.offset
                    .checked_add(u64::from(e.stored))
                    .is_some_and(|end| end <= v.size)
            });
            if !fits {
                return Err(PakError::BadIndex("an entry is outside its volume"));
            }
        }
        if !index.entries.is_sorted_by(|a, b| a.path < b.path) {
            return Err(PakError::BadIndex("entries are not sorted"));
        }
        Ok(index)
    }

    fn parse_body(r: &mut Cursor) -> Option<Self> {
        let mut index = Self::default();
        for _ in 0..r.u16()? {
            let n = r.take(1)?[0];
            index.volumes.push(Volume {
                name: r.str(usize::from(n))?,
                size: r.u64()?,
            });
        }
        for _ in 0..r.u32()? {
            let n = r.u16()?;
            index.entries.push(Entry {
                path: r.str(usize::from(n))?,
                volume: r.u16()?,
                codec: match r.take(1)?[0] {
                    0 => Codec::Raw,
                    1 => Codec::Zstd,
                    _ => return None,
                },
                offset: r.u64()?,
                stored: r.u32()?,
                raw: r.u32()?,
                hash: r.u64()?,
            });
        }
        Some(index)
    }

    /// The entry at `path`.
    pub fn find(&self, path: &str) -> Option<&Entry> {
        let i = self
            .entries
            .binary_search_by(|e| e.path.as_str().cmp(path))
            .ok()?;
        Some(&self.entries[i])
    }

    /// The file holding `e`, empty for the pak itself, and the byte range of
    /// `e` in it.
    pub fn locate(&self, e: &Entry) -> (&str, Range<u64>) {
        let name = self.volumes[usize::from(e.volume)].name.as_str();
        let base = if name.is_empty() { self.data_start } else { 0 };
        let at = base + e.offset;
        (name, at..at + u64::from(e.stored))
    }
}

/// A pak on disk. Only the index stays in memory.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct PakFile {
    path: std::path::PathBuf,
    index: Index,
}

#[cfg(not(target_arch = "wasm32"))]
impl PakFile {
    /// Opens the pak at `path` and reads its index.
    pub fn open(path: impl Into<std::path::PathBuf>) -> Result<Self, PakError> {
        let path = path.into();
        let mut f = std::fs::File::open(&path)?;
        let mut bytes = vec![0; HEAD_LEN];
        f.read_exact(&mut bytes)?;
        let more = Index::len_from_head(&bytes)? - HEAD_LEN;
        f.take(more as u64).read_to_end(&mut bytes)?;
        let index = Index::parse(&bytes)?;
        Ok(Self { path, index })
    }

    /// The index.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// Reads and unpacks the entry at `path`; `None` if there is none.
    pub fn read(&self, path: &str) -> Option<Result<Vec<u8>, PakError>> {
        let e = self.index.find(path)?;
        Some(self.stored(e).and_then(|b| e.unpack(&b)))
    }

    fn stored(&self, e: &Entry) -> Result<Vec<u8>, PakError> {
        use std::io::{Seek, SeekFrom};
        let (name, range) = self.index.locate(e);
        let mut f = if name.is_empty() {
            std::fs::File::open(&self.path)?
        } else {
            std::fs::File::open(self.path.with_file_name(name))?
        };
        f.seek(SeekFrom::Start(range.start))?;
        let mut buf = vec![0; e.stored as usize];
        f.read_exact(&mut buf)?;
        Ok(buf)
    }
}

/// Reads little-endian fields off the front of a slice.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }
    fn str(&mut self, n: usize) -> Option<String> {
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}
