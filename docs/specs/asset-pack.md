# Asset pack (`fate.pak`)

FATE-65, spec 07b §11. The files the clients load on demand (vehicle, prop,
enemy and weapon models, the title backdrop, VFX geometry) ship as one
archive: zstd entries behind an index, so a reader takes any one entry by
byte range. The format and its reader are `crates/pak` (`fate-pak`). The
builder is a feature of the same crate, run by `scripts/build-pak.sh` or
`fate-tools pak`.

!!! warning "Differences from Plane (07b §11)"
    - **The web pack is split into volumes.** Plane asks for one `fate.pak`
      read by HTTP range requests. Our web host, Cloudflare Workers static
      assets, ignores `Range`: it answers 200 with the whole file (checked on
      the live site, 2026-12-30). It also refuses files over 25 MiB, and the
      pack is 36 MB. So on the web `fate.pak` holds only the index, and the
      data is in volumes of about 256 KB beside it. The reader still uses range
      requests on a host that answers them, such as GitHub Pages.
    - **Some entries are stored as they are.** An entry that zstd shrinks by
      less than 5% (PNG images) is not compressed.

```mermaid
flowchart LR
  D["data/*.ron: every quoted glb<br/>icons.ron: stream: true<br/>VFX geometry, silhouettes"] --> B["build-pak.sh<br/>(fate-pak, zstd -19)"]
  S["fate-game build.rs<br/>sim models"] -->|web only| B
  B -->|web| W["fate.pak: index, 8 KB<br/>fate-vol.&lt;hash&gt;.pak × 53"]
  B -->|desktop| N["fate.pak: index and data, 33 MB"]
  W -->|"host answers ranges:<br/>one range per entry"| A["demo::assets::file"]
  W -->|"host ignores ranges:<br/>whole volume, shared"| A
  N -->|"seek and read"| A
```

## Layout

Integers are little-endian. Entries are sorted by path.

| Part | Fields |
| --- | --- |
| Head, 20 bytes | `"FPAK"`, version `u16` = 1, reserved `u16`, index length `u32`, xxh3-64 of the index |
| Index: volumes | count `u16`, then for each: name (`u8` length, UTF-8), size `u64` |
| Index: entries | count `u32`, then for each: path (`u16` length, UTF-8), volume `u16`, codec `u8` (0 raw, 1 zstd), offset `u64`, stored size `u32`, unpacked size `u32`, xxh3-64 of the unpacked bytes |
| Data | The entries of the volume with the empty name (the desktop pack) |

An entry's bytes are at

$$
\text{start} = b_v + o, \qquad \text{end} = \text{start} + s
$$

where $o$ is its offset, $s$ its stored size, and $b_v$ is 20 plus the index
length for the volume inside `fate.pak`, and 0 for a volume in its own file.

!!! example "Worked example"
    A desktop pack with a 5,000-byte index holds an entry at offset 1,000,
    stored in 300 bytes. Its data starts at 20 + 5,000 = 5,020, so the reader
    takes bytes 6,020 to 6,319: `Range: bytes=6020-6319`. In a web volume the
    same entry is at bytes 1,000 to 1,299 of `fate-vol.<hash>.pak`.

The reader checks the index's hash before it uses it, and each entry's length
and hash after unpacking.

## Volumes

Entries fill a volume in path order until the next one would take it past
256 KiB; a larger entry gets its own. A volume's name is the hash of its
content. That gives three things:

- a host without range requests sends little more than the entry, not 36 MB;
- a release that changes one model changes one volume or a few, and players
  keep the others in their cache;
- a page that was open during a deploy finds out: a volume it asks for is
  gone, so it reloads `fate.pak` once and reads the entry from the new index.

The hosted page names its index by content hash too
([Caching](../guides/running-web-and-native.md#caching)).

The build is deterministic: the same files give the same bytes and names.

## Sizes

MB are 2²⁰ bytes; the files of 2026-12-30.

| Files | Count | As files | Packed | Saved |
| --- | --- | --- | --- | --- |
| Models | 33 | 35.16 MB | 30.66 MB | 13% |
| Sim models (web only) | 31 | 5.08 MB | 3.02 MB | 41% |
| VFX geometry and textures | 17 | 4.09 MB | 1.49 MB | 64% |
| UI images | 13 | 1.17 MB | 1.14 MB | 3% |
| **Web** | **94** | **45.50 MB** | **36.33 MB** | **20%** |
| **Desktop** | **63** | **40.42 MB** | **33.30 MB** | **18%** |

```vegalite
{"width": "container", "height": 170,
 "title": "Streamed assets, as files and packed (MB)",
 "data": {"values": [
   {"k": "Models", "as": "files", "mb": 35.16}, {"k": "Models", "as": "packed", "mb": 30.66},
   {"k": "Sim models", "as": "files", "mb": 5.08}, {"k": "Sim models", "as": "packed", "mb": 3.02},
   {"k": "VFX", "as": "files", "mb": 4.09}, {"k": "VFX", "as": "packed", "mb": 1.49},
   {"k": "UI images", "as": "files", "mb": 1.17}, {"k": "UI images", "as": "packed", "mb": 1.14}
 ]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {"y": {"field": "k", "type": "nominal", "title": null, "sort": null},
              "yOffset": {"field": "as"},
              "x": {"field": "mb", "type": "quantitative", "title": "MB"},
              "color": {"field": "as", "type": "nominal", "title": null}}}
```

The volume size came from measuring the hosted playtest: cold loads at
50 Mbps from a local server that ignores ranges, as Cloudflare does
(`scripts/web-coi.mjs --headers --mbps 50 --runs 4`, gzip, headless Chrome on
the Mac mini). The scene waits for its sim models, so files it does not need
in the same volume delay the menu.

| Build | First frame, median (range) | Sent by then, median | Models in, median |
| --- | --- | --- | --- |
| Single files (before) | 2.07 s (2.00–2.53) | 8.52 MB | 2.61 s |
| 1 MiB volumes | 2.39 s (2.37–2.49) | 13.46 MB | 2.82 s |
| **256 KiB volumes** | **2.03 s (2.00–2.05)** | **8.01 MB** | **2.34 s** |

The before row is CI's build of f5ece85, whose wasm did not go through
`wasm-opt`; the other two are one local build that did.

## Reading it

| Client | Order |
| --- | --- |
| Desktop | Under each of `$FATE_ASSETS`, the executable's folder, `Contents/Resources`, the current folder and the checkout: the loose file, then that folder's `fate.pak`. A checkout needs no pack. |
| Web | The index the page names in `<html data-pak>`, or else `fate.pak` next to the page, then the entry's volume from the index's folder. |

`fate-tools pak <dir> --list` prints every entry with its volume, codec and
sizes. The tests in `crates/pak/tests/round_trip.rs` pack and read back both
layouts and the real assets, and flip every byte of the head and index.
