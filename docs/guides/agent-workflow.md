# Agent workflow

!!! info "Mirrors Plane"
    This page mirrors Plane page "04 · Engineering workflow for agents" as of 2026-12-26. The text is unchanged apart from heading levels.

??? warning "Differences from Plane"
    - Shared tooling: MkDocs is installed with `pipx install mkdocs` plus `pipx inject mkdocs mkdocs-material mkdocs-charts-plugin`; see [Writing docs](writing-docs.md).
    - Plane page "08 · Documentation and visual standards" adds a required Visuals section to every PR; see [Contributing](contributing.md).

## Code
- Rust for everything, built for wasm32-unknown-unknown (browser) and natively (desktop and servers).
- One crate per agent at a time, with a clear interface and its own tests, so agents rarely edit the same files.
- Use the headless simulation runner to check physics, netcode and balance changes without a screen.
- Golden replays (inputs plus seed) are checked in. Any change that alters them must be reviewed by the owner.
- Performance budgets (step time, memory, download size) are enforced in CI and fail the build when exceeded.
- Balance numbers (stats, perks, loot tables) live in data files, so tuning never needs code changes.

## Workers
- At most 2 workers run at the same time, reviewers included.
- Default worker: Claude Opus 5.5 at medium reasoning, for all normal development, implementation, tooling, research and design.
- Antigravity Neon is used only for targeted optimization or improvement of an existing part of the game (a slow system, a hot path). Never for new features or tooling.
- Label the work item `agent:opus` or `agent:neon` to show who did it.

## Shared tooling and cleanup
- Use the shared tooling already on the machine: the system rustup toolchain and its targets (including wasm32-unknown-unknown), the shared cargo registry, and MkDocs installed once. Do not install private copies per worktree.
- Every worker deletes its worktree and build artifacts (for example `target/`) when it finishes, and frees any disk space it used.

## Docs and tracking
- Every Phase 0 to 3 change lands with its MkDocs docs in the same pull request.
- Branch as `fate-<number>-<slug>`; put `FATE-<number>` in the pull request title.
- Update the Plane item on every state change: In Progress when work starts, In Review when the pull request opens, Done when it merges.
- Decisions go on the Decision log page; engineering decisions also get an ADR in the MkDocs site.


## Lifecycle of a work item

```mermaid
stateDiagram-v2
  direction LR
  [*] --> Backlog
  Backlog --> Todo: pulled into a cycle
  Todo --> InProgress: worker starts, branches fate-N-slug
  InProgress --> InReview: PR open, checks green, visuals in the body
  InReview --> InProgress: changes requested
  InReview --> Done: lead merges
  Todo --> Cancelled
  InProgress: In Progress
  InReview: In Review
```
