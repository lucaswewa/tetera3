# ADR-0009: Nodes, ports and recipes

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.09
- **Amended:** 2026-12-22, by P0.14. The validator moved from this crate into `tetera-core`, as `tetera_core::schema`, so that settings given as a schema alone are checked with it too ([ADR-0011](0011-server-described-ui-and-settings.md))

## Context

Every processing step in Tetera3 is a node: the stock nodes of the live view (P1.14), the engine's glue (P1.08), and from M2 nodes in Rust and Python extensions. The engine runs them on the CPU and the laptop's GPU, live on every frame of the camera's stream or in batches. The app shows recipes, and the problems with them, to the person editing one. Every one of these builds on `tetera-node-api`, and an extension built against it can't be rebuilt by us, so its shapes are hard to change once M1 starts.

Tetera's pipeline (its ADR-0012) held up through five milestones: descriptors with ports whose types may follow an input's, nodes prepared into steps, recipes as JSON with a check that reports every problem at once. Its values lived in `tetera-imaging` and `tetera-compute`, with GPU values behind a cargo feature, and its extension ABI (its ADR-0026) had value kinds of its own. Here the contract sits at layer 1, below compute and imaging, so it can name neither.

## Decision

- **Ports carry six kinds of value,** `PortType`:
  - **raw mosaics,** of 8-bit or 16-bit sites, each value with its Bayer pattern and significant bits;
  - **images** of `u8`, `u16` or `f32` samples with 1, 3 or 4 interleaved channels and a stride. An input may leave the channels or the sample type open, and an output may *follow* an input, filling what it leaves open from that input's type;
  - **masks,** a byte a pixel, 0 outside;
  - **scalars;**
  - **tables,** as JSON objects;
  - **encoded images,** JPEG for now, for the preview's stream.

  `PortType`, `Value` and `ProblemKind` are `non_exhaustive`, so a kind can be added without breaking a node.
- **Where a value lives:**
  - **on the host,** rasters share their samples by reference count, and a step that changes a shared one copies it first;
  - **on a GPU,** a raster is a `DeviceValue`, its samples in a `DeviceBuffer` that `tetera-compute` implements (P1.03), and a `Gpu` copies rasters there and back. A backend finds its own buffer and GPU types by downcasting, so this crate needs no CUDA;
  - **the rule for a step:** run on a GPU, its raster inputs are on that GPU and it gives its rasters there; run on the CPU, everything is on the host. Scalars, tables and encoded images are always on the host. The engine moves values between the two.
- **`tetera-core`'s pixel formats are reused where they fit:** the Bayer pattern, and frames copied into values with `Value::from_frame`. Images keep their own sample type and channels, because the frame formats have no interleaved floats and no 16-bit RGBA. `Raster::pixel_format` names the frame format that holds a value, where there is one.
- **A node's descriptor** has a dotted id (`tetera.crop`, the first word its provider's), a semver version, a summary, its inputs and outputs, its parameters as a JSON Schema for an object, where it runs (`cpu`, `gpu` or `both`), whether it may run live, and whether it keeps state from run to run. `Descriptor::check` refuses one that isn't sound.
- **`Node` and `Step`:** a node is prepared once with its parameters into a step, which runs on one set of inputs after another, with a `Context` that gives the GPU, if any, and a cancellation token. Preparing does nothing slow, because a recipe's check prepares every node; a step sets up anything costly on its first run.
- **Recipes** are JSON: a name, inputs and their types, nodes with an id in the recipe, the node and the versions they take (a Cargo-style range, the newest when left out), their parameters and what feeds each input, and outputs. A reference is an input's name, or `node.port`. Keys given twice are refused. The schema is made by `schemars`, checked in at `crates/tetera-node-api/schema/recipe.schema.json`, and a test fails when it is stale.
- **The check** belongs to the contract, not the engine, so that the engine, the API and the app's editor agree on what a valid recipe is. `check(recipe, catalog, target)` finds the nodes in a `Catalog`, for a `Target` that says whether there is a GPU and whether the run is live. It gives either every problem, each with a `ProblemKind`, its JSON Pointer into the recipe and a message in words, or the nodes prepared in the order they run, each input's source and every value's type. Each problem is said once: what a broken node feeds isn't reported again.
- **Parameters are checked against their node's schema** by our own validator, so each problem is placed at its JSON path, such as `/nodes/2/parameters/levels/0/black`. The node's own reading is the last word, and it places its own problems with `wrong_at`. The owner chose our own validator over a new dependency, on 2026-12-21. It was this crate's until P0.14 moved it into `tetera-core`, as `tetera_core::schema`, where `tetera-ui-api` checks settings with it too (ADR-0011): the two contracts share it and still depend on none of each other.
- **The validator checks a subset of JSON Schema's draft 2020-12,** what `schemars` writes for Rust types, and refuses the rest:
  - **checked:** `$ref` to `#` and a JSON Pointer within the schema; `type`; `enum` and `const`; `minimum`, `maximum`, `exclusiveMinimum` and `exclusiveMaximum`; `minLength` and `maxLength`, in characters; `items`, `prefixItems`, `minItems`, `maxItems` and `uniqueItems`; `required`, `properties` and `additionalProperties`; `allOf`, `anyOf`, `oneOf` and `not`; and the schemas `true` and `false`;
  - **read as annotations,** which constrain nothing: `$schema`, `$defs`, `$comment`, `title`, `description`, `default`, `examples`, `deprecated`, `readOnly`, `writeOnly`, and `format`, which the draft reads as an annotation too;
  - **refused:** every other keyword, such as `pattern`, `multipleOf`, `if`, `unevaluatedProperties` or `$id`; a keyword whose value has the wrong shape; and a `$ref` that leads outside the schema or nowhere. `Descriptor::check` refuses a node whose schema has any of these, and the recipe check reports it as a problem with the node's parameters, so no schema passes checked in part;
  - **an integer** is one JSON writes without a fraction or an exponent, as serde reads one.

  It is revisited at M2, when extensions bring schemas written by hand, for their nodes and their settings.

## Consequences

- A node written against this crate alone runs in the engine on the CPU and, if it says so, on the GPU; an extension's node is the same type as a stock one.
- The engine (P1.08) uses this check against its registry instead of porting Tetera's, and adds residency, live runs and timing on top of what it returns.
- A raster on the GPU is opaque here: only its backend reads it. A test can stand in a fake GPU in host memory.
- The validator covers what `schemars` writes, not all of JSON Schema. A node that needs more, such as a pattern for a string, leaves it out of its schema and checks it in its own reading, placing the problem with `wrong_at`. An extension's hand-written schema may need a wider subset or a full validator at M2.
- Recipes written in Tetera's form need `params` renamed `parameters`, and a version number turned into a range.
