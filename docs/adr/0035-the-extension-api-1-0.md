# ADR-0035: The extension API 1.0

- **Status:** Accepted
- **Date:** 2026-12-27
- **Phase:** P2.23
- **Amends:** ADR-0013, ADR-0028, ADR-0029, ADR-0030 and ADR-0037, as decision 13 says.
- **Amended:** 2026-12-27, by P2.23, as the owner chose after its merge. The contracts' lists that a new device, driver or kind of workflow adds to are `#[non_exhaustive]` too, and `Role::ORDER` and `Category::ALL` are slices (decision 6).
- **Amended:** 2026-12-27, by P2.27, before the freeze closed. The camera's contract says what a real camera keeps, and the version stays 1.0.0 ([ADR-0038](0038-the-cameras-contract-as-a-real-camera-keeps-it.md)). A run's calls gain `camera.capabilities`, as the orchestrator decided, and ABI 1's calls are frozen with it among them (decision 11): a run's camera keeps the contract too, and no library outside the repository was built for 1.0 before it. Decision 10's additions take ADR-0038's.
- **Amended:** 2026-12-31, by P4.11. The extension API is 1.1.0, by additions alone: artifacts in parts and `Category::Process`. An extension built against it asks for `^1.1`, and one built against 1.0 builds and loads as it did. A run's calls gain those of the parts, which only a library built against 1.1 makes: ABI 1's tables and layouts stay (decisions 1, 3 and 11) ([ADR-0047](0047-artifacts-in-parts-and-the-extension-api-at-1-1.md), decisions 18 and 19).

## Context

- **The extension API is versioned apart from Tetera** (ADR-0013): `1.0.0-alpha.1` at P0.14's freeze, and `1.0.0-alpha.2` since. Plan §4.2 freezes it as 1.0 at Milestone 2's close. An extension depends on `tetera-ext-api` alone, which re-exports the other contracts and `tetera-core`. A library also uses `tetera-ext-sdk` for its glue (ADR-0029), and a Python module the SDK the host carries (ADR-0030).
- **What 1.0 promises:** what an extension builds against 1.0.0 keeps working through every 1.x. In Rust, an addition is a minor version. A change to a type, a trait, a signature or ABI 1's layout is a major one: an extension that built against the old one no longer builds, or no longer loads.
- **Semver takes 1.0.0 into an alpha's range.** `^1.0.0-alpha.2` is `>=1.0.0-alpha.2, <2.0.0`, and 1.0.0 is in it. So an extension built for an alpha would be read as built for 1.0.
- **M2's phases left items for this one** in their notes:
  - **P1.19 and P0.01:** a card type with a standard type's name takes that type's place.
  - **P2.09:** the API's `Manifest`, with the package's code tables beside it.
  - **P2.10 and P2.10b:** ABI 1 frozen with the API, and frames lent without copies.
  - **P2.12:** a run's calls' JSON, which grows as the tables do; whether ABI 1's calls and the Python protocol's become one; a bridge from `tracing` to the library's log; a run's device events and the camera's stream; and the cancel's reason across.
  - **P2.12b:** a Python workflow's settings, at version 1 with no migrations.
  - **P2.13:** the kit writes `version::compatible()` into a new manifest, so its samples are made again.
  - **P2.25:** a device's functions and calls; a camera writing into the host's buffers; a device's threads' log; and whether the grace is one number for every device.

## Decision

### The version

1. **The API is `1.0.0`, and an extension built against it asks for `^1.0`,** `version::compatible()`: this version and every later 1.x. `About::new` asks for it, and so does the kit's `new`, in the manifest it writes.
2. **A range that names a prerelease is refused,** while the API is a release, by `version::check` and `check_for`. The words name both versions, and say what to do: "it needs the extension API ^1.0.0-alpha.2, and this Tetera offers 1.0.0: it is built for a prerelease, and must be built again for ^1.0". It refuses wherever a range is checked: a manifest, as the API's `Manifest::from_json` reads it, and as the host's TOML reader does, by its `api` guard; `About::check`, as the registrar installs an extension; and a library's description, as the ABI's loader reads it.

   *Why:* the range is read as Cargo reads it, as ADR-0013 chose, and then this one rule is added. 1.0.0 changed what an alpha's extension builds against (decisions 4 to 6). An alpha's extension that loaded would fail later, far from the cause. Refused as it is read, it names both versions.
3. **What a 1.x may do, and what waits for 2.0.** A 1.x bumps the minor version, and a fix the patch.
   - **A 1.x adds:** new items; provided methods of traits; variants of `#[non_exhaustive]` enums, and fields of `#[non_exhaustive]` structs; functions at the ends of ABI 1's tables (decision 8); fields in what the host sends a library as JSON (decision 9); and calls a library makes, which only a library that asks for that 1.x makes.
   - **2.0 changes** anything else: a type, a required method, a signature, a variant of an exhaustive enum, a public field of an exhaustive struct, and ABI 1's layouts, numbers or functions.
   - **A 1.x host gives a library nothing that its API lacks.** It sends no call, role, variant, kind of value or pixel format that the lowest version in the library's range doesn't have. An extension asks for `^<major>.<minor>` of the API it was built against, so the host knows what it knows. A library refuses what it doesn't know: a call, a variant, a number.

### What 1.0 changes

4. **No card type may have a standard type's name.** The standard types are the dataset kinds' own: `capture`, `burst`, `stack`, `scan`, `sequence` and `result`, `DatasetKind::ALL`'s names, which `CardType::standard` gives. The Gallery shows a dataset with them. A registered type with one of those names took its place (P1.19's notes).
   - **`cards::check(&CardType)`** checks a card type as `CardType::check` does, then refuses a standard name: ``card type "scan": `scan` is a standard card type's name, which no registered type may have: name it for its extension, as `example.scan` ``. **`cards::check_name`** does the same for a name alone.
   - **Every door calls it:** the registrar's `card_type`; the ABI's loader, for a library's description; the Python host, for a module's; and `Manifest::check`, for `provides.card_types`.
   - *Why here:* the registrar's check is the API's, so the refusal is the same in every door, in the same words. Dataset kinds don't grow in a 1.x (ADR-0010: a new kind changes the contract), so these six names stay the only ones through 1.x.
5. **A device's `Setup` is made by `Setup::new(clock, settings, devices)`,** and is `#[non_exhaustive]`. A provider reads its fields as before, and a 1.x may give a factory more, such as the host's buffers for a camera's frames (decision 10).
6. **What a 1.x may add to is `#[non_exhaustive]`:** a panel's place, `PanelPlace`; a permission, `Permission`; the registrar's kinds of thing, `What`, and what it tells of each, `Listed`; and a manifest, `Manifest`, and what it provides, `Provides`. `Provides` is made by `Default` and filled in. A `Manifest` is read, never built. A match outside the API takes a wildcard arm.
   - **What stays as it was:**
     - **`About`:** what more an extension says of itself is its manifest's, which a 1.x may grow.
     - **`Registered`:** a pair, the thing and who registered it. What more a 1.x tells of a thing is the thing's own, or `Listed`'s.
     - **`PanelEntry` and `CardType`:** as they were. The entry is `#[non_exhaustive]` already, and the card type is `tetera-data-api`'s.
   - **The contracts' lists that a new device, driver or kind of workflow adds to are `#[non_exhaustive]` too,** as the owner chose after the merge:
     - `tetera-core`'s `PixelFormat`;
     - the HAL's `Trigger` and `DropReason`, and its events: `CameraEvent`, `StageEvent`, `IlluminationEvent` and `TurretEvent`;
     - the workflow API's `Role`, `Device` and `Category`, with `Role::ORDER` and `Category::ALL` as slices, `&'static [_]`: an array's type carries its length, so a 1.x that added a role or a category would have changed it;
     - the job API's `JobEvent` and `LockEvent`.

     A match on one outside its crate takes a wildcard arm. Where the value matters, as in a converter or a mapping, the arm refuses it, naming it; where it doesn't, as in a log line or a status, it takes the generic case. Each enum's docs show the arm, with a doctest that the match doesn't build without it, and their crates' Frozen paragraphs name them.
   - **The other contracts keep their own choices,** as ADR-0005, ADR-0009 and ADR-0010 made them: `ErrorKind`, `PortType`, `Value` and `ArtifactKind` may grow in a 1.x, and `DatasetKind` doesn't, as each kind takes its own places. Their other exhaustive enums, as `StageState`, can't gain a variant in one: a 1.x that needs one adds a type beside it, or 2.0 changes it. P2.23's notes name those that a new device, driver, panel, card or value would add to.
7. **The manifest's code tables are documented with the API's `Manifest`** (P2.09). The `manifest` module's documentation gives them, `[rust]`'s `library` and `[python]`'s `entry` and `requires_python`, with an example. They are read by the host (ADR-0028), as the API's `Manifest` is the `[extension]` table alone.

### ABI 1, frozen

8. **ABI 1 is frozen as P2.25 left it:** the host's table is 128 bytes, `HostTable::FROZEN`, and the extension's 112, `ExtensionTable::FROZEN`. Every layout, offset, number and function stays as it is through 1.x: the kinds of values, the statuses and the levels.
   - **Each side refuses a table shorter than the freeze, and takes a longer one,** a later 1.x's. The host's loader checks a library's table, and the glue checks a host's. A test lends the glue a host's table 16 bytes longer, and the glue trusts it.
   - **A 1.x adds functions at a table's end alone,** and calls one only once the other side's table is long enough to hold it. Each side takes the other's table whole, as a `&HostTable` or a `&ExtensionTable`, which is sound only while each table is as long as it was at the freeze. So `abi` asserts, as it compiles, that each table's size is the freeze's. A 1.x that adds a function makes those assertions `>=`, keeps the references to the frozen part, and reads the new function by its offset.

   *Why:* a library built for 1.0 then loads in every 1.x. A 1.x's library in a 1.0 host passes the size check, as its table is longer, and is refused by its description's range, naming both versions.
9. **What crosses as JSON grows as the tables do.**
   - **What the host sends a library is read leniently,** a field the library doesn't know let through. That covers a run's start, a call's reply and its answers, a frame's layout and metadata, what the host says of what a run holds, begins, writes, opens and swaps, a device's asks, and the devices lent. A library built for 1.0 ignores a field a 1.x adds. It still refuses a call, a role or a variant it doesn't know, which the host doesn't send (decision 3).
   - **What a library sends the host is read strictly,** a field the host doesn't know refused: a run's request, and the library's description. A library that sends more is built for a later 1.x, and asks for it. The host reads a description's `about` first, its ID, version and range, and checks them, so such a library is refused by its range, naming both versions, rather than for a field.
   - **A failure's kind this side doesn't know is read as `Internal`,** its words kept. `ErrorKind` is `#[non_exhaustive]` (ADR-0005), and may grow in a 1.x.

   *Why:* the older side can't know what a newer one adds. Where the host is newer, its library is told nothing it must know, so it can ignore the rest. Where the library is newer, its range says so before anything else is read.

### What waits, and for which version

10. **These are additions, for a 1.x:**
    - **Frames without copies** (P2.10b, P2.12, P2.25). A library's step could be lent the host's samples, or make its outputs in the host's buffers; a run's frames could cross without their copy; a camera could write into the host's buffers. Each is an addition. `Image` keeps its samples privately, behind methods that lend slices of them, so a 1.x can give it storage the host lends. `Context` can gain an allocator, `Setup` the host's buffers (decision 5), and ABI 1 functions at its tables' ends. The rule that a library's step keeps a copy, never the value (ADR-0029, rule 2), keeps it open. It reaches the node API's values, the glue, the host's loans and the pipeline's buffers: a phase of its own, by its size.
    - **A run's device events, and the camera's stream for a run** (P2.12): calls added to the run's JSON, which only a library that asks for that 1.x makes.
    - **The cancel's reason** (P2.12): a field in a reply, which a library built for 1.0 ignores.
    - **A library's `tracing` reaching the server's log** (P2.12): the SDK's glue may forward `tracing`'s events through the host's `log`, during a call. **A device's threads' log** (P2.25): a function at the end of the host's table, on the device's context.
    - **A grace of each device's own** (P2.25). One grace for every device stays, as ADR-0037 decided. A device's own would be a provided method of `DeviceProvider`, or a field of its descriptor read with a default.
    - **A Python workflow's settings migrations** (P2.12b): arguments of `@workflow`, each with a default.
    - **The camera's, from a real camera** (P2.27, [ADR-0038](0038-the-cameras-contract-as-a-real-camera-keeps-it.md), decision 8): a frame's exposure labelled from the camera's chunk; stamps mapped to the clock as frames come; and reading again only what a write changed. A run is told of a change in what its camera can do with a run's device events, above.
11. **Decided, with nothing to wait for:**
    - **A run's calls stay two,** as P2.12 asked: ABI 1's, `calls::Request` and `Reply`, and the Python protocol's. ABI 1's calls are frozen with its tables, and are what a library built for 1.0 makes. The protocol is the host's own on both ends, as the host carries the SDK (ADR-0030, rule 29), so it changes with the host, in any version, under the SDK's API for authors. Made one, the protocol would freeze with ABI 1, or ABI 1's calls would change with the protocol.
    - **The Python SDK stays `tetera_ext` 0.1.0, speaking protocol 1.** Its version names the files the host carries, and its `hello` matches them. A Python extension asks for the API's range, as a Rust one does. What it writes against, the SDK's decorators and types, is under the same promise as the API.
12. **The docs say 1.0:** `version`'s list of versions; the Frozen paragraph of each contract's crate, as P0.14 wrote them, now naming both freezes; plan §4.2; the extensions guide's versions, with what an alpha's extension changes to build again; and Checkpoint A's script, whose About shows `1.0.0`.

### The ADRs it amends

13. **Their text stays as it was.** The orchestrator adds each one's Amended line:
    - **ADR-0013:**
      - *The API's version:* it is 1.0.0, an extension asks for `^1.0`, and an alpha's range is refused (decisions 1 to 3).
      - *What each kind is:* a card type's name is never a standard type's (decision 4), and a factory's `Setup` is made by `new` (decision 5).
      - *The manifest:* `Manifest` and `Provides` are `#[non_exhaustive]` (decision 6), and the code tables are documented beside it (decision 7).
      - *Alternatives:* "`^1.0` matching the alpha" stands. Its reverse, an alpha's range taking 1.0.0, as Cargo's rules allow, is refused by a rule of our own, after Cargo's (decision 2).
    - **ADR-0028, rule 4:** the host's reader checks the range with the API's `version::check_for`, as the rule says, where it had matched the range itself. So an alpha's range is refused there too (decision 2).
    - **ADR-0029:**
      - *Rule 3:* ABI 1 is frozen (decision 8). "Until the API's 1.0 freezes it" is past.
      - *Rule 4:* a failure's kind that a side doesn't know is read as `Internal`, its words kept (decision 9).
      - *Rule 8:* a library's card types are checked with `cards::check`, beyond `CardType::check` (decision 4).
      - *Costs:* "P2.23 may lend samples without a copy" becomes a 1.x's addition (decision 10).
      - *Alternatives:* how the calls' JSON grows (decision 9).
    - **ADR-0030:**
      - *Rules 16 and 29:* the protocol is the host's own, and stays apart from ABI 1's calls (decision 11).
      - *Rule 36:* a module's card types are checked with `cards::check` (decision 4).
    - **ADR-0037:**
      - *Context:* ABI 1 is frozen (decision 8).
      - *Decision 8:* "P2.23 may let a camera write into the host's buffers itself" becomes a 1.x's addition (decision 10).
      - *To watch:* the grace is one number (decision 10).

## Consequences

- **Gains:**
  - extension authors build against a fixed API, and a library built for 1.0 loads in every 1.x;
  - an extension built for an alpha, or for a later 1.x, is refused as it is read, naming both versions, before anything else of it is;
  - no extension can take a standard card type's place, in any door;
  - a 1.x can add to a run's replies, a frame's metadata, a manifest, a factory's setup, a panel's places and ABI 1's tables without breaking a 1.0 extension;
  - a 1.x can add a pixel format, a trigger, a reason for dropped frames, a device's event, a role with its kind of device, a workflow's category, and a job's or the lock's event too (decision 6).
- **Costs:**
  - every extension built for an alpha is changed and built again: its range, `^1.0`; `Setup::new` for a literal; `Provides` from `Default`; a wildcard arm in a match of a non-exhaustive enum; and a new name for a card type with a standard type's;
  - a match on one of decision 6's open lists, outside its crate, takes a wildcard arm that no test reaches until a 1.x adds a variant: the doctests pin only that the arm is needed, and what each arm does is read, not run;
  - `Role::ORDER` and `Category::ALL` give a role or a category by reference, as a slice does;
  - the other contracts' exhaustive enums, as `DatasetKind` and `StageState`, can't gain a variant before 2.0;
  - frames are still copied across ABI 1, as ADR-0029 and ADR-0037 say, until a 1.x lends them.
- **To watch:**
  - **The rule for a 1.x's host** (decision 3) is one the phase that makes a 1.x keeps. No test of 1.0's can check what a later host sends. A host that sends a 1.0 library a call or a variant it lacks fails that call, as the library refuses it.
  - **A phase that adds a variant to one of decision 6's open lists** finds every match on it outside its crate by searching, as the compiler no longer lists them. Each takes the new variant in its wildcard arm, refused or taken as the generic case, until it is given an arm of its own.
  - **The assertions on the tables' sizes** keep the freeze. A phase that adds a function changes them, and the references with them, deliberately (decision 8).

## Alternatives considered

- **Taking an alpha's range, as semver does.** An alpha's extension would load into 1.0, and fail where 1.0 changed its API, at a call, far from the cause.
- **A range of our own, read otherwise than Cargo's.** Authors know Cargo's rules (ADR-0013). One added refusal, after Cargo's reading, keeps them.
- **Every public struct and enum of every contract `#[non_exhaustive]`.** It would let a 1.x grow anything, at a wildcard arm in every match outside its crate, and a builder for every struct an extension makes. The earlier ADRs chose type by type, and ADR-0010 kept dataset kinds exhaustive on purpose. This phase made `#[non_exhaustive]` what M2 found growing in the extension API's own types, and, as the owner chose after the merge, the contracts' lists that a new device, driver or kind of workflow adds to.
- **Keeping the contracts' lists exhaustive, as the merge first had them.** A 1.x that needed a pixel format, a trigger or an event would add a type beside its enum, or wait for 2.0, so the HAL's and the jobs' events would stay as they are through 1.x. A wildcard arm in each match outside their crates costs less.
- **Keeping `Role::ORDER` and `Category::ALL` as arrays.** A 1.x that added a role would change `ORDER`'s type, and break a caller that destructures it or maps it into an array, or else leave the new role out of every role.
- **A dot in every registered card type's name.** It would keep every future standard name free. But dataset kinds don't grow in a 1.x, so the six names are enough, and a refusal of a name without a dot would refuse more than any clash needs.
- **Lending frames without copies before the freeze.** It is an addition, so it can come in a 1.x, and by its size it is a phase of its own (decision 10).
- **Reading JSON leniently both ways.** A 1.0 host would ignore what a later library meant by a field. The range says it first instead.
- **Reading JSON strictly both ways.** Every field a 1.x added to a reply would break every 1.0 library.
- **One set of calls for ABI 1 and the Python protocol.** One would freeze the other, or follow it (decision 11).
