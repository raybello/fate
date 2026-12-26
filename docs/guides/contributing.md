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
mkdocs build --strict
```

See [CI](ci.md) for what runs on GitHub.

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
