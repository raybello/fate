# Contributing

## Branches and pull requests

- Branch from `main` as `fate-<N>-<slug>`, for example `fate-10-docs`.
- Start the PR title with `[FATE-N]`.
- Keep a PR to one work item. Small PRs land faster.
- No AI attribution anywhere: no `Co-Authored-By` lines for tools and no
  generated-by footers in commits or PR bodies.
- Open the PR only when CI is green, then move the Plane item to In Review
  with a comment linking the PR.

## The PR template

`.github/pull_request_template.md` has four sections:

| Section | What goes in it |
| --- | --- |
| What | What changed and why; link the Plane item and spec section |
| **Visuals (required)** | Screenshots of anything rendered, plots of changed numbers, Mermaid diagrams of new flows, before/after tables for data changes |
| Testing | Commands run and their results |
| Checklist | Docs updated (path), specs still match Plane, fmt/clippy/test pass, Plane item updated |

A PR without visuals fails review unless it is a pure refactor and says so.
Put images in `docs/assets/img/` so they stay with the docs.

## Checks before you push

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p fate-tools -- docs-gen --check
cargo run -p fate-tools -- docs-gen
mkdocs build --strict
```

See [CI](ci.md) for what runs on GitHub.

## Avoiding conflicts

Several workers merge into `main` every day. A conflict costs a rebase and a
full CI run, and nearly all of them used to hit the same central lists, which
every feature appended to. Since FATE-134 those lists build themselves, so a
feature adds files instead of editing shared ones:

| To add | Add this | Not this (gone) |
| --- | --- | --- |
| A scenario | A file in `crates/game/src/scenarios/` with `pub(super) fn scenarios() -> Vec<super::Factory>`; override `Scenario::view` for a chase or orbit camera | `mod`, `pub use` and registry lines in `scenarios/mod.rs`; scene tables in the client's `demo.rs` |
| A reference page generator | `crates/tools/src/<name>_gen.rs` with `pub fn generate(root)` | A `pub mod` in `lib.rs` and a line in `docs_gen::generate` |
| A docs page | The page in its folder; to place it, a line in that folder's `.pages` | `nav` in `mkdocs.yml` |
| A credited asset | `<name>.credit.md` beside it, one table row | A row in `assets/CREDITS.md` (now assembled, not committed) |
| A streamed model | Its `"assets/....glb"` reference in `data/` | A pattern in `scripts/copy-streamed-assets.sh` |
| A golden replay | `<name>.fatereplay`, `.hashes` and an optional one-line `<name>.md` | A row in `tests/golden/README.md` |
| A generated reference table | Nothing to commit: the docs build runs `docs-gen` | Committed files under `docs/reference/generated/` |

How it works:

- **Build scripts discover files.** `crates/game/build.rs` declares every
  scenario module (`#[path]`), re-exports its public items and collects its
  `scenarios()`; `crates/tools/build.rs` does the same for `*_gen.rs`. The
  registry is sorted by id.
- **Per-folder nav.** The awesome-pages plugin reads each docs folder's
  `.pages` file, and `...` at its end takes every page not listed.
- **Row files.** `fate_core::credits_files::assemble` joins
  `assets/CREDITS.base.md` and the `*.credit.md` files in path order; the
  credits screen, `credits-check`, `credits-gen` and the desktop package all
  use it (the package script in shell, byte for byte the same).
- **The lists that stay** are kept sorted, so two additions land on different
  lines: `mod` lines in every `lib.rs` (a test in `fate-tools` checks it), and
  any table you still edit by hand.

Before you ask for review, rebase onto `origin/main` and check that
`gh pr view <n> --json mergeable` says `MERGEABLE`.

## Docs and specs

Every PR in Phases 0 to 3 updates the docs pages it affects. If the
implementation differs from a Plane spec, edit the matching page under
`docs/specs/` and list the difference in its "Differences from Plane" box, so
the lead can update Plane. See [Writing docs](writing-docs.md).

## Review and merge

```mermaid
sequenceDiagram
  participant W as Worker
  participant GH as GitHub
  participant L as Lead (Tiny)
  participant P as Plane
  W->>P: item → In Progress
  W->>GH: push fate-N-slug, open PR
  GH-->>W: CI green
  W->>P: item → In Review, comment with PR link
  W->>L: ask for review
  L->>GH: review
  alt changes requested
    L-->>W: comments
    W->>GH: fixes
  else approved
    L->>GH: squash-merge
    L->>P: item → Done, docs link
  end
```
