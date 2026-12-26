# data/

Balance data, in RON, loaded with serde. Subfolders arrive with the systems that
use them: `parts/`, `perks/`, `loot/`, `vehicles/`, `weapons/` and `missions/`.

Rules (conventions page 05):

- Every file starts with `version: N`.
- Loaders reject unknown fields.
- A unit test loads every file.
