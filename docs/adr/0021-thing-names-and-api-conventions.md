# ADR-0021: Thing names and API conventions

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.09

## Context

Six API crates serve M1's Things through teta-wot (ADR-0015): `tetera-api-core` (P1.09), `-devices` (P1.17), `-system` (P1.18), `-data` (P1.19), `-media` (P1.23) and `-sim` (P1.25). Most of them are written side by side, in waves 2 and 3. The app (P1.10 on) and any script read them as one API, so they need the same names, units, errors, lock and panels, settled before they start.

What there was to start from:
- **microscope's ADR-0007** mirrored the OpenFlexure Microscope's Thing names where the concept is the same (`system`, `camera`, `stage`, `illumination`, `autofocus`, `camera_stage_mapping`, `gallery`, `smart_scan` and the workflow Things), with snake_case affordances, and put the API under `/api/v1` to keep it clear of the app at `/`. Plan §4.4 and Q15 took the names, with no promise of compatibility.
- **microscope's ADR-0006** ran teta-wot's server lifecycle itself, because teta-wot v0.1.0 had no way to add routes beside the Things.
- **microscope's ADR-0024 and ADR-0029** served a workflow's panel as `settings_ui`, and made a Thing of each workflow.
- **Tetera's `tetera-api`** had one `workflows` Thing, with a `catalogue` and `run(workflow, parameters)`. Its `error.rs` answered `InvalidArgument` with 422, `NotFound` 404, `Busy` 409 and the rest 500; its `forward.rs` passed a service's events on from a thread.
- **teta-wot v0.2.0** names a Thing with one segment of a URL, and keeps some names for its own routes. It asks a Thing's type for its definition, with no instance to ask. It inlines every `$ref` of a schema into the Thing Description, so a recursive one can't be described. It answers properties and actions with its own problem details, in its `tetathing` profile. Its global lock waits 50 ms. It adds routes beside the Things itself (`ThingServerBuilder::routes`), which P1.00's server uses. Given an `api_prefix`, it serves the Things and its own API routes (`action_invocations`, `thing_descriptions`, …) under it, and its pages (`/docs`, `/redoc`), the OpenAPI document (`/openapi.json`) and discovery (`/.well-known/wot`) at the root.
- **ADR-0011** has panels and settings; **ADR-0012** the jobs and the instrument lock, which says P1.09 maps a workflow's events, `Busy` and `LockUse` to its Thing, and that an action outside a job takes the lock for itself, as briefly as teta-wot's 50 ms; **ADR-0013** the registries, which the host holds; **ADR-0014** a Thing for each workflow; **ADR-0015** the `Host`, the `ThingSet`, the API under `/api/v1`, and the app's three routes at the root.

## Decision

### The prefix

- **The API is under `/api/v1`,** as microscope's ADR-0007 put it, to keep the API clear of the app at `/`. Every Thing, and every route a crate adds, is under `tetera_api_core::API_PREFIX` (ADR-0015), so `http://127.0.0.1:5000/api/v1/stage/position` is the stage's position. teta-wot's own API routes, such as `action_invocations`, are under it too.
- **teta-wot's pages, its OpenAPI document and its discovery are at the root,** as is the app: `/`, `/index.html` and `/assets/…`.
- **A crate writes its routes without the prefix,** as `captures/{id}`, and `ThingSet::add_to` puts them under it.
- **Vite's dev server then forwards the whole API with one rule,** `/api`, whatever Things are served (ADR-0015).

### Thing names

- **OpenFlexure's names, where the concept is the same; our own where it differs.** Every API crate's own Thing has its name in `tetera_api_core::names`, in one list, `GIVEN`:

  | Thing | Crate | Phase | What |
  |---|---|---|---|
  | `panels` | `tetera-api-core` | P1.09 | The panels extensions add to the app |
  | `stage`, `camera`, `illumination`, `objective` | `tetera-api-devices` | P1.17 | The devices, by role |
  | `preview` | `tetera-api-media` | P1.23 | The live image's streams and the latest frame |
  | `gallery` | `tetera-api-data` | P1.19 | The datasets and their cards |
  | `system`, `status`, `settings`, `logs`, `extensions` | `tetera-api-system` | P1.18 | The host, health, settings, the log, and what each registry holds |
  | `power` | `tetera-api-system` | after M1 | Shutting down and restarting (plan §4.4) |
  | `simulation` | `tetera-api-sim` | P1.25 | The simulated instrument's controls |
  | each workflow, by its ID | `tetera-api-core` | P1.09 | `capture`, `autofocus`, `camera_stage_mapping`, `smart_scan`, … |

  Plan §4.4 moves `extensions` to `tetera-api-ext` in M2.
- **A workflow's Thing is named by its ID** (ADR-0014). A workflow that does what one of OpenFlexure's does takes OpenFlexure's name, so `autofocus` and `smart_scan` are served where OpenFlexure users look for them.
- **A Thing's name is one segment of a URL:** ASCII letters, digits, `-` and `_`, as teta-wot checks it. Ours are lower-case snake_case.
- **The server keeps some names,** which no Thing may have, as teta-wot refuses them (`names::reserved`):
  - teta-wot's routes: `things`, `thing_descriptions`, `action_invocations`, `blob`, `docs`, `redoc` and `directory`;
  - the keys of teta-wot's configuration file: `things` and `cls`.

  None is kept for the app's files, which are at the root, with the Things under the prefix (above).
- **No workflow takes a name in `GIVEN`** or one the server keeps. One that would is left out, and the server logs why and starts all the same.
- **A crate that serves a new Thing adds its name to `GIVEN` first.** From P1.09's merge, that is an edit to `tetera-api-core`, through the orchestrator.

### Affordance names

- **snake_case, OpenFlexure's where the concept is the same:** `position`, `move_absolute`, `move_relative`, `settings_ui`, `mjpeg_stream`.
- **Not `ws`,** which teta-wot keeps for a Thing's WebSocket, **nor `properties`, `actions` or `events`,** which it serves for the Thing as a whole.
- **Titled and described by their docs:** `doc("Title.\n\nWhat it is.")`, the first line the title, the rest the description, as teta-wot's `doc` reads them.

### Units

- **At the API's edge, positions and distances are in micrometres and durations in milliseconds** (ADR-0005). `units::UM` (`µm`) and `units::MS` (`ms`) are the strings.
- **Every property and action field with a unit says it** in its schema: `unit`, as a property's `unit(units::UM)`, or `extend("unit" = "µm")` on a schemars field.
- **A workflow setting's unit** is its schema's `unit`, else the unit of the first field of its panel that shows it (`units::of_setting`). A setting given by a JSON Schema alone can't carry `unit`, as `tetera_core::schema` refuses keywords it doesn't check; its panel says it.

### Errors

A `tetera_core::Error` is answered by its kind, with `tetera_api_core::error`:

| Kind | A property's read or write | An action's invocation | A route |
|---|---|---|---|
| `invalid_argument` | 422, as a value refused | `error`: `InvocationError`, "invalid_argument: …" | 422 |
| `not_found` | 422, as a value refused | `error`: `InvocationError`, "not_found: …" | 404 |
| `busy` | 409, `GlobalLockBusyError` | `error`: 409, `GlobalLockBusyError`, "busy: …" | 409 |
| `hardware` | 500, "hardware: …" | `error`: `InvocationError`, "hardware: …" | 502 |
| `timeout` | 500, "timeout: …" | `error`: `InvocationError`, "timeout: …" | 504 |
| `cancelled` | 500, `InvocationCancelledError` | the invocation is `cancelled` | 503 |
| `internal`, and kinds to come | 500, "internal: …" | `error`: 500, logged with its causes | 500 |

- **teta-wot answers properties and actions,** in its `tetathing` profile, with its own problem types (teta-wot's `docs/problems.md`). `error::property` and `error::action` make its errors of ours.
- **An action's failure is its invocation's `error`,** whose `title` says how it failed, and whose `detail` begins with the kind, as Tetera's did: the app reads the kind from it. teta-wot gives an action's own failure no status but its own, so a refused argument is `InvocationError`, not a 422; teta-wot itself answers an input that fails the action's schema with a 422 before the action runs.
- **Whatever is busy is teta-wot's lock-busy problem,** 409, whether teta-wot's global lock or the instrument lock is held, so the app treats them alike. An action's `detail` says what holds it; a property's says teta-wot's words, and ours are logged.
- **A route merged beside the Things answers with a problem of ours,** `error::Problem`, as `application/problem+json`: `type` is `PROBLEM_TYPES_URL#<kind>`, this ADR's section below; `title` the kind's, `status` the table's, and `detail` the error as it shows, its context first.

### Problem types

The `type` of a route's problem is this document, `#`, and the kind's name.

#### `invalid_argument`

422. What was asked can't be done as it was asked: a value out of its range, a name that isn't one, settings a workflow refuses. Asking again the same way fails the same way.

#### `not_found`

404. What was named isn't there: a dataset, a workflow, a project.

#### `busy`

409. Something else holds what was asked for, most often the instrument lock; the detail says who. Asking again later may work.

#### `hardware`

502. A device failed, or answered with something that can't be right.

#### `timeout`

504. A wait ran past its time: a frame, a move, the lock.

#### `cancelled`

503. The work was cancelled, by someone or by the server stopping.

#### `internal`

500. A fault of the server's own, logged with its causes. Any kind the server doesn't know yet is answered as this.

### A Thing for each workflow

- **Every workflow registered is a Thing,** named by its ID, titled with its name and described by its blurb.
- **Each of its settings is a property,** named as the setting:
  - **Its schema** is the setting's type: `number`, `integer`, `boolean` or `string`, with the bounds, multiple and lengths its schema gives; any JSON for anything else, and for a setting with no default, which reads as null until it is set.
  - **Its default** is the setting's, so it can be reset; its unit is as above; its title and description are its schema's, or else its panel field's label and help.
  - **It is read and written through the settings kept for `workflow.<id>`** (ADR-0014), so the app's panel and a run read the same values. A write is checked as the settings check it, and one refused is a 422. The workflow's own `check` runs before each run, not on each write, so a panel can change two settings that must agree one at a time.
- **Its panel is the read-only property `settings_ui`** (below).
- **`run` runs it as a job:**
  - **Its input** is `{project?, settings?, title?, owner?}`, each optional: the project by name, made if there is none, `default` if none is named; settings for this run alone, over those kept, which stay as they are; its job's title, the workflow's name if none; and its job's owner, `app` if none. `{}` runs it as it is set. An input with any other key is a 422.
  - **It is submitted with `run::submit`,** so the job's kind is the workflow's ID and its lock is as the descriptor says. Settings refused are the invocation's error, "invalid_argument: …", and nothing is queued.
  - **The invocation follows the job:** its log tells the job's start, its progress as it changes (`40%, scanning: field 4 of 10`), what it made and its cancel. Cancelling the invocation cancels the job, by "its run's invocation <id>". It ends as the job ends: with the job as its output, cancelled, or with the job's error by its kind, so a job that failed as busy is a 409.
  - **It doesn't take teta-wot's global lock.** Its job takes the instrument lock when its turn comes; queuing never waits.
- **Nothing else is on a workflow's Thing.** Its progress is in its invocation's log and in the job service, which P1.18's `status` shows: ADR-0014 refuses a panel bound to a property of its own Thing that isn't a setting.
- **A workflow that can't be served is left out,** and the server logs why: its ID is in `GIVEN` or kept, or a setting is named `settings_ui`, `run`, `ws`, `properties`, `actions` or `events`, or isn't one segment of a URL.
- **Each Thing is made as the server is built,** through teta-wot's `thing_from_config`: teta-wot asks a Thing's type for its definition with no instance to ask, so the definition waits under a token until the builder makes the Thing, in the same thread.

### Panels

- **A Thing's panel is its read-only property `settings_ui`,** the panel as `tetera-ui-api`'s `schema/panel.schema.json` has it, described as an object, as its schema is recursive.
- **Each element bound to what isn't served is marked `broken`,** once the server has started: a property or action its own Thing lacks, or a Thing the server doesn't serve. Before the server starts, every Thing is taken to be served. Each is logged once, at start. `panels::serve` does it.
- **P1.17's device Things serve each device's panel** (its descriptor's) as their `settings_ui`, with `panels::serve`.
- **The panels extensions add** (ADR-0013's `PanelEntry`, a tab, a section of Settings, or a panel beside the live image) are the `panels` Thing's `entries`: each one's ID, title, place, Thing, the extension that added it, and its panel, marked, by ID.

### The lock for actions

- **A workflow's run takes the instrument lock as its job,** as its descriptor's `LockUse` says (ADR-0012).
- **An action that drives the instrument outside a job takes it for itself,** with `lock::hold(lock, uses, claim)`:
  - `LockUse::Exclusive`: it waits at most `lock::ACTION_WAIT`, 50 ms on the lock's clock, then fails as busy, 409, naming who holds the lock;
  - `LockUse::OptOut`: it takes nothing, and runs beside whoever holds it, as a jog or a halt does.
- **Its claim is its invocation's** (`lock::claim(ctx, kind, title, owner)`): the work is teta-wot's lock owner of the invocation, which an action called from within another shares, so it takes the lock again at once.
- **A property's setter that drives the instrument** takes it in its own thread, with `lock::take`, and answers busy through `error::property`.
- **Such actions set `global_lock(false)`,** so teta-wot's lock doesn't serialise them a second time.

### Following a service

`forward::Forwarder` passes what a service tells through a `std::sync::mpsc` channel to a closure, on a thread of its own, until it is stopped, the closure says so, or the service drops the channel. A workflow's `run` follows its job with one; P1.18 and P1.23 may follow the log's or the devices' events the same way.

### How the later phases follow this

- **P1.17:** `stage`, `camera`, `illumination` and `objective`; positions in µm, exposures in ms; each device's panel as `settings_ui`; moves take the lock with `lock::hold`, jogs and halts opt out; errors through `error::action` and `error::property`.
- **P1.18:** `system`, `status`, `settings`, `logs` and `extensions`; routes answer `error::Problem`.
- **P1.19:** `gallery`; the routes `captures/{id}` (`DELETE`) and `captures/{id}/zip`, written without the prefix, answer `error::Problem`.
- **P1.23:** `preview`, with `mjpeg_stream` and `lores_mjpeg_stream`.
- **P1.25:** `simulation`.
- **Every crate:** names from `names`, never a string of its own for another crate's Thing; its routes without the prefix; nothing that waits on the async threads, as `ctx.blocking` and `spawn_blocking` keep it off them.

## Consequences

- **The app and scripts read one API,** with OpenFlexure's names, micrometres and milliseconds, and problems by kind.
- **The API's description follows the workflows registered,** so the OpenAPI document and the app's types (ADR-0015) change when an extension adds one, and a workflow left out is missing from them.
- **A workflow refused doesn't stop the server.** The log says why.
- **An invocation's log is kept only where teta-wot's `logging::invocation_log_layer` is installed.** P1.00's server installs it; a test that serves a workflow's Thing installs it itself, as `tests/workflows.rs` does.
- **A server's builder that fails before it makes a workflow's Thing** leaves that Thing waiting under its token until the process ends: its memory, and nothing else.
- **Two settings that must agree** are checked together only when a run starts.
- **microscope's own lifecycle (ADR-0006) isn't ported:** teta-wot v0.2.0 adds routes beside the Things, and starts and stops them, itself.

## Alternatives considered

- **One `workflows` Thing,** with a catalogue and `run(workflow, parameters)`, as Tetera had. One description for every workflow, but no property for each setting for the panels to bind (ADR-0011), and ADR-0014 decided on a Thing for each.
- **A Rust type for each workflow's Thing.** Workflows are registered at run time, by any extension, so no type can be written for each; the token stands in for the instance teta-wot doesn't give.
- **A workflow's settings as one property, an object.** Simpler, but a panel binds each setting by name, and each property has its own schema, unit and reset.
- **A `progress` property on each workflow's Thing.** ADR-0014 refuses a panel bound to it, and teta-wot doesn't observe a functional property. The invocation's log and the job service say the same.
- **The workflow's own check on every write.** A panel changes one setting at a time, and two that must agree would be refused in between.
- **A status of our own for an action's failure,** such as 422 for a refused argument. teta-wot gives an action's failure no status of its own, so the kind leads the detail instead.
- **No prefix,** with the Things at the root beside the app. Their URLs would be shorter, but the API would share `/` with the app: the server would have to keep the app's names from the Things, and Vite's dev proxy would need a rule for each Thing.
- **Problems of our own for properties and actions,** in place of teta-wot's. The app's client reads teta-wot's, as microscope's did (its ADR-0014), and teta-wot writes them.
