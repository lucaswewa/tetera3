# ADR-0004: Crates, layers and phase ownership

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.01

## Context

Tetera's API crate grew to 29,000 lines that every feature touched, so its phases queued behind each other. Tetera3's phases are to run several at once, in sessions of their own (ADR-0001), so the workspace must keep them apart, and keep its structure from eroding as they add to it.

## Decision

**Many small crates, in layers.** Each crate's layer is in `xtask/layers.toml`:

| Layer | What |
|---|---|
| 0 | `tetera-core` |
| 1 | The contracts: `hal`, `node-api`, `data-api`, `ui-api`, `job-api`, `workflow-api`, `ext-api` |
| 2 | Implementations (compute, imaging, JPEG, jobs, the store, the pipeline, acquisition, shared memory, the extension ABI and the Python worker) and devices (the simulator, the drivers) |
| 3 | What fills the registries: first-party providers, and the extension host that loads packages |
| 4 | The `tetera-api-*` crates: Things |
| 5 | `tetera-server` |
| 6 | Tools: `tetera-client`, `tetera-testkit`, `tetera-kit`, `xtask` |

This differs from the first draft of plan §4.1, which put the extension host above the Things. There, `tetera-api-ext`, which shows the installed packages, would have depended on a higher layer. The host fills registries as first-party providers do, so it sits beside them, and the plan's diagram is corrected to match.

**`cargo xtask layers`, run by both gates, checks that:**

- a crate depends only on crates in lower layers, and within its own layer only along the edges under `[allow]`. Dev-dependencies are exempt, as tests may use anything;
- every crate has a row, so a new crate's layer is decided when it is created;
- restricted third-party crates stay with the crates allowed them: teta-wot with the `tetera-api-*` crates and the server;
- every crate takes the workspace's lints, which forbid unsafe code, except the crates listed under `unsafe-code`;
- a crate's folder under `crates/` is named after it.

**Each phase owns paths,** in `docs/phases/owners.toml`, written at its milestone's kickoff. `cargo xtask owners`, run by `gate pr`, checks that a phase's branch (`p/<id>-name`) changes only its phase's paths, plus its notes and `Cargo.lock`, and names the owner of any other file it changed. Phases that run in the same wave never share a path. Phases that run one after another may: the later owns what the earlier left.

**Shared files are settled at kickoffs** (plan §7.3): the milestone's dependencies, the layer table's rows, module folders declared empty in crates that several phases share, and the server's assembly with stubs for each crate's entry point.

## Consequences

- Phases of a wave can't collide, and a mistake is caught by the gate, not in review.
- Some work moves to the kickoffs, which run alone.
- A contract crate changes only in a phase of its own, run while nothing that uses it is in progress (plan §7.5).
- `Cargo.toml`'s `unused_workspace_dependencies` lint is allowed, as kickoffs declare dependencies before phases use them.
