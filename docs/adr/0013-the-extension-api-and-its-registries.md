# ADR-0013: The extension API and its registries

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.13
- **Amended:** 2026-12-22, by P0.01, for P0.14. The `devices` registry also calls `Settings::check_schema`, as a workflow's check does (ADR-0014): settings given as a JSON Schema alone that can't be checked are refused as their owner registers (ADR-0011).
- **Amended:** 2026-12-22, by P0.01, for the extension API's `1.0.0-alpha.2`. The version moves by an alpha for each change to the contracts since P0.14's freeze, and `version`'s documentation lists them.
- **Amended:** 2026-12-27, by P0.01, after P2.23. The API is `1.0.0`, frozen for every 1.x, and an extension built against it asks for `^1.0` (decisions 1 and 3). Ranges are still read as Cargo reads them, and one rule of ours follows: while the API is a release, a range that names a prerelease is refused, naming both versions, as semver takes 1.0.0 into an alpha's range (decision 2). No registered card type may have a standard type's name (decision 4), and a factory's `Setup` is made by `Setup::new` (decision 5). `Manifest` and `Provides` are `#[non_exhaustive]`, and the package's code tables are documented beside the API's `Manifest` (decisions 6 and 7) ([ADR-0035](0035-the-extension-api-1-0.md), decision 13).

## Context

Everything that plugs into Tetera3 comes through one door (plan §4.2): the simulated and real devices, the stock nodes, the capture workflow and the sample extensions in M1, and other people's packages in M2. First-party crates come through it exactly as extensions do, so the door is tried from the first day.

Tetera, the attempt before this one, had the pieces apart:
- a package's manifest, read in two steps, its API range first (its ADR-0025);
- a registry of nodes by ID and version;
- workflows whose IDs are unique among all extensions, a second extension with the same one refused whole (its ADR-0029).

Its registrations came through a C ABI, from Rust libraries and Python modules. In M1 every provider is a Rust crate in the workspace, and the ABI is M2's.

`tetera-ext-api` is a contract, at layer 1, beside the HAL and the other APIs. Like them it is frozen at `1.0.0-alpha.1`, and a change after that costs a phase (plan §7.5).

## Decision

### An extension

- **An extension is a trait,** `Extension`, with:
  - `about()`: who it is, as `About`: its ID, its name, its version, and the range of the extension API it works with;
  - `register(&self, r: &mut Registrar) -> Result<()>`: it registers each thing it provides.

  `register` gives a `Result`, so that an extension can use `?` on what it builds as it registers, such as its settings' schemas.
- **A first-party crate's `register` function is installed as an extension** through `extension::from_fn(about, register)`.
- **An extension's ID** is reverse DNS in lower case, as `org.example.invert`: at most 100 characters, as Tetera's. First-party crates are `tetera.<name>`.

### The registrar and its registries

- **One `Registrar` holds five registries.** Each entry records the ID of the extension that registered it.

  | Registry | Keyed by | Each registration is checked by |
  |---|---|---|
  | `devices` | the provider's kind, as `sim-camera` | its descriptor's problems, settings read by the schema its descriptor shows, `Settings::check_migrations`, and `Settings::check_schema` (ADR-0011) |
  | `nodes` | ID and version | `Descriptor::check` (ADR-0009) |
  | `workflows` | ID | `workflow::check` (ADR-0014) |
  | `panels` | ID | `PanelEntry::check`: its ID, title and Thing, and `Panel::problems` (ADR-0011) |
  | `card_types` | name | `CardType::check` (ADR-0010) |

- **An extension is installed whole or not at all.** `Registrar::install` does this:
  1. checks `about()`;
  2. stages what `register` registers;
  3. checks each registration as it is made, against the registries and against what the extension has staged so far, and hands each refusal back for the extension's `?`;
  4. keeps everything only if no registration was refused, and `register` neither failed nor panicked.

  Otherwise the extension is refused. The refusal names every problem, joined by `; `, and has the kind of the first: `InvalidArgument` for an ID that is taken or a panel with a problem, `Internal` for a gap in a thing's migrations or a panic. Nothing of a refused extension is kept, not even its ID, so a fixed one may be installed after it.
- **A registration outside an install is refused,** as `Internal`, and so is an install within an install. So every entry has the extension that brought it.
- **A taken ID names both extensions:** "workflow `capture` is `tetera.capture`'s already". An ID registered twice within one extension is "registered twice". Nodes clash only at the same ID and version: an extension may add a newer version of another's node, and `NodeRegistry::find` gives the latest of an ID, or the latest in a range.
- **An extension installed already,** by ID, is refused, with the version installed.
- **The registries are read by the host:** `NodeRegistry` is the pipeline's `Catalog`. `WorkflowRegistry` is the `Workflows` that runs find each other in. `DeviceRegistry::create` makes a device. `PanelRegistry::at` gives the panels at a place, and `CardTypeRegistry::card_for` gives a dataset's card. `Registrar::list` lists everything, each with its extension, as serde, for the app.

### What each kind is

- **A device provider** has:
  - a `DeviceDescriptor`, with its kind, the `Role` its devices fill, its name, its blurb, its settings' `SettingsSchema` (the configuration the host gives it), and the `Panel` they are shown in;
  - its `Settings`, with their migrations;
  - a factory, `create(&Setup)`, given the clock, the settings, and the devices made before it.

  The host makes the devices in `Role::ORDER`: the stage, the objective, the illumination, then the camera. So a simulated camera finds the stage it images through. A provider whose device fills another role than it says is refused when it is made, as `Internal`. A kind's settings are kept for the owner `device.<kind>`, so one kind's are never read as another's when the configuration names another kind for the role.
- **A kind** is a lower-case letter, then lower-case letters, digits, `_` and `-`: at most 48 characters, so that `device.<kind>` is an owner ID (ADR-0011).
- **A panel entry** is a panel an extension adds beyond its devices' and workflows' own. It has an ID, a title, a place (a tab of its own, a section of Settings, or beside the live image in View), the Thing its elements bind, and the `Panel`.
- **A panel's ID and a card type's name** are lower-case letters, digits, `_`, `-` and `.`, starting with a letter, at most 64 characters, as `tetera-data-api` has a card type's name.

### The API's version

- **The API is versioned apart from Tetera:** `1.0.0-alpha.1` at P0.14's freeze, and a later alpha for each change since, which `version`'s documentation lists; `1.0.0-alpha.2` is the first. An extension's range is checked before anything else of it, and a refusal names both versions: "it needs the extension API ^1.0, and this Tetera offers 1.0.0-alpha.2".
- **Ranges are semver's, as Cargo reads them.** A prerelease is in a range only if the range names a prerelease of the same version. So during the alpha an extension asks for `^` and the alpha it was built against, which `About::new` and `version::compatible()` give: `^1.0.0-alpha.1` takes `1.0.0-alpha.2` and every later 1.x, and `^1.0` waits for 1.0.0 itself.

### The manifest

- **A package's manifest has types here,** for M2. It has the fields of Tetera's: `id`, `name`, `publisher`, `version`, `license`, `description`, `extension_api`, and `provides`, which lists its devices, nodes, workflows, panels and card types by ID. It also names the `permissions` it asks for, `gpu` and `instrument`.
- **It is serde's, in no file format of its own.** M2 chooses the format; the tests read JSON.
- **It is read in two steps,** as Tetera's: the range first, then every field, none unknown. So a manifest for a newer API is refused by its range, naming both versions, rather than for a field this Tetera doesn't know.
- **`Manifest::check` names every problem at once:** each ID checked by its kind's rule, an ID given twice, nothing provided, and a permission named twice.
- **What its code is,** a library or a module, is M2's to add.

### What an extension depends on

- **`tetera-ext-api` alone.** It re-exports the other contracts as `core`, `hal`, `node`, `data`, `ui`, `job` and `workflow`, with `serde`, `serde_json`, `schemars` and `semver`, and gathers what an extension uses most in a `prelude`. An extension's derives name the re-exports, with `#[serde(crate = "tetera_ext_api::serde")]` and `#[schemars(crate = "tetera_ext_api::schemars")]`, as the toy extension in the tests does.

## Consequences

- **P1.00's entry points** are `pub fn register(r: &mut Registrar) -> Result<()>`. The assembly installs each, with `extension::from_fn(About::new("tetera.<crate>", …), register)`, and stops at the first refusal, which names the problem and the crate. It then makes the devices by the configuration's kinds, in `Role::ORDER`.
- **P1.08** fills its engine's registry from `nodes()`, which is a `Catalog`. **P1.09**'s `Host` holds the registries: it makes a Thing of each workflow, and serves the panels.
- **P1.29**'s samples depend on this crate alone, which P1.00's layer rule checks.
- **M2** puts its packages behind `Extension`: a library's or a worker's registrations come in through the same `Registrar`, with the same checks and refusals. It compares what an extension registers against its manifest's `provides`.
- **A refusal costs the whole extension,** including what passed. An extension with one bad panel has none of its workflows until it is fixed.

## Alternatives considered

- **Registering straight into the registries, with no install around it.** Simpler for first-party crates, but a taken ID could name only the extension that had it, and a refused registration would leave the rest of its extension in. Tetera refused a second extension with the same workflow whole, and so does this.
- **Keeping what passed of a refused extension.** A workflow without the node its recipe needs fails later, at a run, far from the cause.
- **The last registration winning, or the first silently.** Either would let an extension replace a first-party workflow unseen.
- **Static registration at link time,** with crates such as `inventory`. It would be a new kind of dependency, its order is unspecified, and it gives no place to refuse an extension whole.
- **Keying devices by role.** A role is filled by one provider at a time, but the registry holds every provider that could fill it, by kind, and the configuration picks one.
- **`^1.0` matching the alpha.** It would need a matcher of our own, which would read ranges otherwise than Cargo does, and surprise authors who know Cargo's rules.
- **The manifest in TOML now,** as Tetera's. It would bring `toml` into the contracts, and the format is M2's choice.
