# ADR-0001: Decisions and the delivery process

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.01

## Context

Tetera, the attempt before this one, delivered 221 pull requests with 48 ADRs, estimates in lines, and long notes. Its owner found the process heavy, and its retrospectives found the hardware reached too late ([lessons-learned.md](../lessons-learned.md)). Tetera3 is to be built by several Claude Code sessions at once, with the owner reviewing and merging.

## Decision

- **ADRs only for decisions that are hard to undo,** numbered from 0001, each number assigned to its phase in the specs, so that parallel phases never take the same one. An ADR is *Proposed* in its phase's pull request and *Accepted* when it merges. A later decision that changes one amends it, or supersedes it with a new number.
- **Milestones, waves and phases** (plan §6.1): a milestone ends in a checkpoint the owner runs; a wave is the set of phases whose dependencies have merged; a phase is one pull request on one branch, owning a fixed set of paths, bounded by its size class: S up to 800 changed lines, M up to 1,600, L up to 2,500.
- **A session per phase** (plan §7.1, decided by the owner on 2026-12-21): one Claude Code session orchestrates; each phase runs in a session of its own, with a fresh context, in a git worktree of its own, on its branch. The owner can open any of them. At most four run at once on the laptop.
- **Local gates, no CI:** `cargo xtask gate quick` before each commit, `gate pr` before each pull request (plan §6.4).
- **The owner merges every pull request,** or tells the orchestrator to. Agents never push to `main` and never tag.
- **Notes,** `docs/notes/<id>.md`, short and in a fixed shape (CLAUDE.md).

## Consequences

- Phases that don't depend on each other run at once, and can't collide: `gate pr` refuses a branch that changes another phase's files (ADR-0004).
- Interfaces are written and frozen before the phases that use them, so a wrong one costs a phase of its own to change (plan §7.5).
- The owner's review is the bottleneck by design; standing approvals per wave (Q8) keep it from being a slow one.
