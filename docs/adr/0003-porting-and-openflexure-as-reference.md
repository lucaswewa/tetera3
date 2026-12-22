# ADR-0003: Porting from Tetera and microscope, and OpenFlexure as a reference only

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.01

## Context

Two earlier attempts hold working, tested code: Tetera (`D:\repos\Tetera`, about 192,000 lines of Rust) and microscope (`D:\repos\microscope`, Windows-native, with the OpenFlexure Microscope's features on a simulator). Both are MIT and the owner's. The OpenFlexure Microscope, whose features and experience Tetera3 keeps, is GPL-3.0.

## Decision

- **Port the proven pieces** as each phase needs them, from Tetera at `407aeb6` and microscope at its `main`: bring their tests, adapt them to this plan, and name each file's source in the phase's notes. The specs' Ports rows say where to start.
- **Rework what assumed WSL or Linux** as it is ported: `/dev/shm`, Unix sockets, journald, systemd, `.so`, and the clock's drift check.
- **Not ported:** Tetera's `xtask`, its estimate and notes process, and its WSL-only code.
- **The OpenFlexure Microscope is a reference for behaviour only.** No code of it is copied, translated or opened while writing. Spec-first phases describe the behaviour in our own words, in their notes, before writing code. Its names for Things and affordances are used, for familiarity, with no promise of compatibility.

## Consequences

- Each phase starts from working code where there is some, so a phase's size is mostly adaptation and tests.
- Ported code carries its source's assumptions until reviewed (R11); the gates catch direct clock calls, and reviews catch the rest.
- Tetera3 stays free to choose its own licence; the owner hasn't set one yet.
