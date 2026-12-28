# Writing docs

The site is MkDocs Material. `mkdocs.yml` sits at the repo root and the pages
are under `docs/`. It deploys to <https://raybello.github.io/fate/> from `main`.

## Set up once

Install the tools once, globally, with pipx. Don't create a virtualenv in the
repo.

```sh
pipx install mkdocs
pipx inject mkdocs mkdocs-material mkdocs-charts-plugin
```

!!! note
    Current pipx refuses `pipx install mkdocs-material` because that package
    has no command of its own, so install `mkdocs` and inject Material into it.
    CI installs the same packages from `docs/requirements.txt`.

```sh
mkdocs serve            # live preview at http://127.0.0.1:8000/fate/
mkdocs build --strict   # what CI runs; any warning fails, including broken links
```

## Layout

| Folder | What goes there | Source of truth |
| --- | --- | --- |
| `docs/design/` | The owner's plan, split by topic | Plane pages 01a and 01b until a feature lands, then the repo |
| `docs/architecture/` | One page per crate, plus the overview and client/server split | The repo |
| `docs/reference/` | Items, parts, perks, rarity, formulas | `data/*.ron`, through `fate-tools docs-gen` |
| `docs/specs/` | Phase specs and conventions | Mirrors Plane; differences listed on each page |
| `docs/adr/` | Engineering decisions | The repo |
| `docs/guides/` | How-tos | The repo |
| `docs/assets/img/` | Screenshots and images | The repo |

## Visual building blocks

Every mechanic should be visible, not only described. These are all enabled.

=== "Mermaid"

    ````markdown
    ```mermaid
    flowchart LR
      input --> sim --> render
    ```
    ````

    ```mermaid
    flowchart LR
      input --> sim --> render
    ```

=== "Math"

    ```markdown
    $$ s = \operatorname{clamp}\!\left(100\,\frac{x - x_{min}}{x_{max} - x_{min}},\ 0,\ 100\right) $$
    ```

    $$ s = \operatorname{clamp}\!\left(100\,\frac{x - x_{min}}{x_{max} - x_{min}},\ 0,\ 100\right) $$

    Inline math uses `\( ... \)`, for example \( F = \mu F_z \).

=== "Charts"

    ````markdown
    ```vegalite
    {"data": {"values": [{"x": 0, "y": 0}, {"x": 1, "y": 1}]},
     "mark": "line", "encoding": {"x": {"field": "x", "type": "quantitative"},
     "y": {"field": "y", "type": "quantitative"}}}
    ```
    ````

    ```vegalite
    {"width": "container", "height": 120,
     "data": {"values": [{"x": 0, "y": 0}, {"x": 1, "y": 1}]},
     "mark": "line", "encoding": {"x": {"field": "x", "type": "quantitative"},
     "y": {"field": "y", "type": "quantitative"}}}
    ```

=== "Admonitions"

    ```markdown
    !!! warning "Proposal, tunable"
        Numbers on this page are proposals.
    ```

    !!! warning "Proposal, tunable"
        Numbers on this page are proposals.

## Reference pages are generated

Tables and charts built from game data are never typed by hand.
`fate-tools docs-gen` reads `data/*.ron` and writes snippets under
`docs/reference/generated/`. Pages include them with the snippets syntax:

```markdown
;--8<-- "reference/generated/rarity-tiers.md"
```

After changing a data file, run:

```sh
cargo run -p fate-tools -- docs-gen
```

The snippets under `docs/reference/generated/` are **not committed** (FATE-134):
the docs build generates them, so two PRs that change data never conflict over
them. Run `cargo run -p fate-tools -- docs-gen` before `mkdocs serve` or
`mkdocs build`. The few generated files that code or other builds read stay
committed (the SpacetimeDB content bundle, the clients' icon table,
`docs/reference/vfx.md` and the icon contact sheets), and CI runs
`docs-gen --check` on those. `docs/reference/generated/` is excluded from the
page list, so the snippets don't appear as pages of their own. A new
generator is a new `crates/tools/src/<name>_gen.rs` with a
`pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError>`;
the build script finds it, so no registry needs a line.

## Adding a page

1. Create the Markdown file in the right folder. It appears in the nav by
   itself, after the folder's listed pages (the awesome-pages plugin,
   FATE-134). To place it, add it to that folder's `.pages` file; there is no
   `nav` in `mkdocs.yml`.
2. Use relative links to `.md` files (`../reference/rarity.md`). Strict mode
   fails on links that don't resolve.
3. Run `cargo run -p fate-tools -- docs-gen`, then `mkdocs build --strict`.

## Adding an ADR

Copy `docs/adr/0000-template.md` to the next number, `NNNN-short-title.md`.
Fill it in, add a row to `docs/adr/index.md`, and add it to `nav`. Link it from
the Plane decision item.

## Mirroring a Plane spec

Spec pages under `docs/specs/` carry an "Mirrors Plane" box naming the Plane
page and date, and a "Differences from Plane" box. When the code departs from
the spec, change neither text silently: add a line to the differences box
saying what differs and why, so the lead can update Plane.
