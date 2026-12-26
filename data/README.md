# data/

Balance data, in RON, loaded with serde. Subfolders arrive with the systems that
use them: `parts/`, `perks/`, `loot/`, `vehicles/`, `weapons/` and `missions/`.

Rules (conventions page 05):

- Every file starts with `version: N`.
- Loaders reject unknown fields.
- A unit test loads every file.

`rarity.ron` is the first file. `materials.ron` (FATE-26) holds the voxel terrain materials. `fate-tools docs-gen` renders it into
`docs/reference/generated/`; regenerate after every data change (see
`docs/guides/writing-docs.md`).
