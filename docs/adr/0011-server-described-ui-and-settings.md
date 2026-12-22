# ADR-0011: Server-described UI and settings

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.11
- **Amended:** 2026-12-22, by P0.14. Settings given as a JSON Schema alone have their values checked against it, with the validator a recipe's check uses ([ADR-0009](0009-nodes-ports-and-recipes.md)), now `tetera_core::schema`, and a schema that can't be checked is refused as its owner registers; and `Settings::check` checks values without keeping them

## Context

Some of the app's panels depend on what the instrument is made of: a camera's settings, which differ between the simulator, the MIChrome 20 and each GenICam camera; a scan workflow's options; the calibration actions. From M2, extensions bring devices and workflows the app has never seen. The plan's answer (§4.2) is that each one describes its own panel, and the app draws it with no change. OpenFlexure has Things describe such panels; it is GPL-3.0, so only the idea is shared (ADR-0003). microscope did the same in its own model (its ADR-0024): a list of elements with a `kind`, rich text as spans rather than HTML, property controls drawn from the Thing Description's schema, and action buttons with progress dialogs.

Here the model is a contract at layer 1, on `tetera-core` alone, so it can't use teta-wot as microscope's did. P1.09 serves each panel as its Thing's `settings_ui`, P1.12 draws it, P1.17 and P1.28 rely on it, and an extension built against it can't be rebuilt by us. The same owners keep settings between runs, through P1.18's store on files, and those settings must still read after an owner changes what they mean.

## Decision

- **A panel is plain data:** a list of elements, each a `kind` and, optionally, a condition under which it shows. Groups hold elements, so a panel nests, at most four groups deep.

  | `kind` | What | Its own fields |
  |---|---|---|
  | `group` | Elements together | `title`, `layout` (`column` or `row`), `fold` (`fixed`, `open` or `closed`), `elements` |
  | `number` | A number | `unit`, `min`, `max`, `step`, `input` (`default` or `duration_hms`) |
  | `integer` | A whole number | `unit`, `min`, `max`, `step` |
  | `text` | Text entered | `max_length`, `multiline` |
  | `toggle` | On or off | |
  | `select` | One of a list | `options`, each a `label` and a `value`, in order |
  | `slider` | A number between two limits | `unit`, `min`, `max`, `step` |
  | `button` | Invokes an action | `thing`, `action`, `label`, `input`, `confirm`, `progress` (`inline` or `dialog`), `stream`, `cancellable`, `success`, `refresh`, `secondary` |
  | `progress` | How far something has come | its property, `label`, `max` |
  | `value` | A property's value, read only | its property, `label`, `unit`, `decimals`, `help` |
  | `help` | A paragraph, with bullets | `text`, `bullets` |
  | `stream` | A camera's small live stream | `camera`, `label` |

  Every input (`number` to `slider`) also has its property, a `label`, `help`, and `read_back_ms`, a delay after which the property is read again, for hardware that adjusts what it is given.
- **The panel carries what the input needs:** units, limits, steps and choices are in the element, so the renderers need no Thing Description to draw it. microscope drew one property control from the property's schema; the spec asks for the kinds by name, and this keeps the app's renderers simple.
- **Bindings are by name:** an element names a property of the panel's own Thing, or of another named Thing, such as `stage`. A button names an action the same way, with its input as JSON. A `stream`, and a button's progress dialog, name a camera's Thing: `camera` unless set.
- **Conditions are small:** `equals`, `one_of`, `all`, `any` and `not`, of properties' values. A value not known yet reads as `null`; numbers compare by value, so `1` equals `1.0`. `Condition::holds` is the reference; P1.12's renderers decide the same way.
- **Rich text, never markup** (from microscope's ADR-0024): text is a list of spans, each with its text and, optionally, `bold`, `italic` or `href`. Links are kept only to `http` or `https` URLs with a host. The builders drop control characters and other links; `Panel::problems` finds them in a panel read from JSON, such as an extension's; and the app checks a link's scheme again before it makes one.
- **Checking:** `Panel::problems` names everything wrong with a panel, each with its JSON Pointer and why: a name that isn't one, an empty label, limits that cross, a step that doesn't move, a choice offered twice, a group that is empty, nests too deep, or folds with no title, an empty condition, and the text above. `Panel::check` refuses a panel with any, as one `InvalidArgument` error, like the HAL's configuration check (ADR-0008).
- **What a Thing lacks is marked, not refused** (from microscope): `Panel::mark_missing` takes a test of each property and action a panel names, marks broken each element whose Thing lacks it, and gives every one missing, for the log. P1.09 calls it with the Thing the panel is served by; the app draws a broken element as broken, and the rest as usual.
- **The JSON Schema** of a panel is made by `schemars` and checked in at `crates/tetera-ui-api/schema/panel.schema.json`, with an example panel for every kind in `schema/examples/`. Tests fail when the schema is stale, when a kind has no example, or when an example doesn't read as a panel and write back as it was. P1.12's types and renderers are built from it, and its tests draw the examples.
- **A kind may be added later.** The app draws one it doesn't know as a short note and the rest of the panel as usual; a Rust reader refuses it, as it is built with the server it reads.
- **Settings belong to an owner:** a device, a workflow, an extension or a part of the app, by an `OwnerId` that is also a file name on Windows (lower-case letters, digits, `_`, `-` and `.`; no device names such as `con`), so P1.18 can keep each owner's in a file.
- **What settings are,** `SettingsSchema`, is data a descriptor carries: a version from 1, a JSON Schema for an object, and a default for every setting.
- **How they are read and written,** `Settings`, adds code: a migration from each older version to the next, and a check of values.
  - **The check:** `Settings::typed` makes one by reading the values as their Rust type. Settings given as a JSON Schema alone, as an extension's may be, are checked against it by `tetera_core::schema`, the validator and subset ADR-0009 gives, which P0.14 moved into `tetera-core` from `tetera-node-api`. Each problem is named at its JSON Pointer, as `/speed: it is a string, not a number`. Either way, the values are checked overlaid on the defaults, and `Settings::check` checks them without keeping them, for a caller that keeps values of its own, such as a run's.
  - **Reading** gives the defaults overlaid with what is kept, migrated one version at a time and written back, once, if it was older. A name the schema doesn't know is left out.
  - **Writing** keeps values at the current version, after checking them; a name the schema doesn't know is refused. `set` changes one value in one step of the store.
  - **Refused:** values written in a newer version than the code knows (`InvalidArgument`, and nothing is lost), a missing migration (`Internal`), and a migration that fails, with the version it was from. `check_migrations` finds a gap without reading anything, for an owner's tests and the registries. A schema given alone that steps outside the subset, or whose defaults it refuses, is its owner's mistake: every check fails with `Internal`, whatever the values, so no schema is checked in part. `check_schema` finds it without any value, and the registries call it with `check_migrations`, so such an owner is refused as it registers, naming the setting, rather than at its first write.
- **The store knows nothing of what settings mean:** `SettingsStore` loads, updates in one step, and lists owners; `save` and `remove` are made of `update`. Its rules are a contract suite, `contract::all`, which `MemorySettings` passes here and P1.18's store passes in its tests, with a store flawed on purpose for each rule that can be broken deterministically.
- **Floats read back exactly:** this crate turns on `serde_json`'s `float_roundtrip` feature, as the default parser reads some floats one unit in the last place off, which the round-trip property test found.

## Consequences

- A device or workflow describes its panel and its settings in Rust, or as JSON from an extension, and the app needs no change for it.
- A panel can't inject markup or style, and its links go only to the web.
- A panel's limits and its settings' schema can disagree, as both are written by the owner. `mark_missing` checks only that names exist; a value written is checked against the schema or the type, but nothing compares the panel's limits with either.
- Settings written by an older version of an owner read in a newer one, as long as it keeps a migration from each version; settings written by a newer one are refused, not lost.
- Settings given as a JSON Schema alone, as an extension's in M2 may be, have their values checked as a node's parameters are. A hand-written schema with a keyword outside the subset, such as `pattern`, refuses every value until it is written within it, or until M2 widens the subset (ADR-0009).
- With `float_roundtrip` on in one crate, Cargo turns it on for every crate in the same build, and off in a build without this crate. The next kickoff moves it to the root, so every build parses floats the same.

## Alternatives considered

- **microscope's property control, drawn from the Thing Description's schema.** One element instead of six, but the renderers would need each property's schema, and the spec asks for the kinds by name.
- **Types from teta-wot.** Not at layer 1 (ADR-0004); the server turns this data into its Things.
- **HTML, sanitised, or a Markdown subset** (microscope's ADR-0024 weighed both). Spans need neither a sanitiser nor a parser.
- **A generic JSON Schema form library in the app.** It covers no actions with progress dialogs, and brings its own styles.
- **Migrations inside the store.** The store would need every owner's schema; kept apart, one store serves every owner, and the same migrations serve every owner of a kind.
- **One migration function for every version.** Steps of one version each are smaller, and `check_migrations` can find the one missing.
- **An edge from `tetera-ui-api` to `tetera-node-api`,** to use the validator where it was (P0.14). Wave 2's contracts depend on none of each other, and the edge would keep `tetera-node-api` from ever using `tetera-ui-api`, for a node's panel say, without a cycle. The validator stands on `serde_json` alone, so `tetera-core` holds it instead, as the orchestrator decided on 2026-12-22.
- **Checking typed settings against their schema too.** Their schema is made from the type they are read as, so it says much what reading them does, and would mostly place the problems that serde names. A type whose schema stepped outside the subset would then refuse every value.
