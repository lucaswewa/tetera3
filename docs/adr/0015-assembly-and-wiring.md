# ADR-0015: Assembly and wiring

- **Status:** Proposed
- **Date:** 2026-12-22
- **Phase:** P1.00

## Context

M1 has thirty-one phases, most of them writing a crate each, side by side (plan §7.3). Each crate has to reach the server without editing it, or any crate but its own.

M0 gave them the contracts:
- `tetera-ext-api`'s `Registrar`, which installs an extension whole or not at all, and `extension::from_fn`, which makes one of a crate's `register` (ADR-0013);
- the `Instrument` a workflow runs on, with its devices, frames, store, settings, workflows and log (ADR-0014);
- the job service and the instrument lock (ADR-0012), the store (ADR-0010) and the settings store (ADR-0011).

Tetera's server assembled its instrument in one crate, `tetera-api`, whose `build` named every service and every Thing. Each phase that added a Thing edited it. teta-wot serves Things through a `ThingServerBuilder`, with routes merged beside them, and makes their OpenAPI document without serving.

## Decision

### The entry points

Each crate has one entry point of a fixed signature. P1.00 wrote each as a stub, so the server calls them all from the start of M1.

- **A provider registers:** `pub fn register(r: &mut Registrar) -> tetera_core::Result<()>`. These are `tetera-sim-stage`, `tetera-sim-camera`, `tetera-nodes-stock` and `tetera-wf-capture`, and the samples `ext-invert` and `ext-spiral-scan`.
  - The server installs each as an extension: `extension::from_fn(About::new(id, name, version), register)`.
  - Its ID is `tetera.<crate>` without the crate's `tetera-`, as `tetera.sim-camera`. The samples' are `org.tetera.samples.invert` and `org.tetera.samples.spiral-scan`, as Tetera's were.
  - Its version is the server's.
  - The order is the device providers, the nodes, the workflows, then the samples.
  - One that is refused stops the server, naming it.
- **An API crate serves:** `pub fn things(host: &Host) -> ThingSet`. These are `tetera-api-core`, `-devices`, `-media`, `-data`, `-system` and `-sim`; `tetera-api-ext` joins in M2.
- **A service opens, once, at start.** The server calls each:

  | Entry point | Until its phase fills it | Phase |
  |---|---|---|
  | `tetera_api_system::settings(folder) -> Result<Arc<dyn SettingsStore>>` | `MemorySettings` | P1.18 |
  | `tetera_api_system::Logs::new(file)` and `Logs::layer()` | no layer | P1.18 |
  | `tetera_compute::Compute::detect(cache) -> Result<Compute>` | the CPU | P1.03 |
  | `tetera_jobs::open(folder, clock) -> Result<Arc<dyn JobService>>` | `FakeJobService` | P1.06 |
  | `tetera_store::open(folder, clock) -> Result<Arc<dyn Store>>` | `MemoryStore` | P1.07 |
  | `tetera_pipeline::Engine::new(nodes, compute) -> Engine` | holds them | P1.08 |
  | `tetera_acquire::Acquisition::start(camera, engine, clock) -> Result<Acquisition>`, and `frames()` | no frames | P1.15 |

  Each stub stands on its contract's stand-in, so the server runs from wave 1.
- **A phase keeps its entry point's signature.** The server calls it, and the server is P1.00's. A change goes through the orchestrator.

### The `Host`

`tetera-api-core`'s `Host` is what every API crate is given. It holds:
- the `Registrar`, with everything the extensions registered and who registered it;
- the `Instrument`: the devices made, the preview's frames, the store, the settings store, the workflows (the registrar's registry) and the log;
- the job service, with the lock; the clock; and the data root;
- a `Backend`, the compute backend's name and why it was chosen, for people;
- a `Slot` for each role the configuration names: its kind, and why no device fills it, if none does;
- the **services**: what the server gives beyond the contracts, by type.

The server puts four services in: `Acquisition`, `Engine`, `Compute` and `Logs`.
- A crate takes a service only if its Uses row names the service's crate, as `tetera-api-media` takes `tetera_acquire::Acquisition`.
- `tetera-api-core` uses the contracts and teta-wot alone, so it names none of them. That is why the services are kept by type, and the backend as plain words.

A host is built with `Host::builder(registrar, instrument, jobs, clock)`, then `data_root`, `backend`, `slot` and `service`. A test builds one from `FakeInstrument`.

### The `ThingSet`

- **A `ThingSet` holds an API crate's Things by name,** of any types, and its routes. `add_to` adds them to teta-wot's builder.
- **The server serves the crates' sets in one order:** core, devices, media, data, system, sim.
- **A Thing's name that two crates give is refused at start,** naming both: "the Thing `camera` is given by both tetera-api-devices and tetera-api-sim". teta-wot refuses a name one crate gives twice, and its own reserved names.
- **Routes are merged in front of the Things',** as teta-wot's `merge` has it. Two crates' routes must not answer the same path and method: axum refuses the merge at start.
- **The OpenAPI document covers the Things alone.** teta-wot leaves the merged routes out of it, so the app's types for them are written by hand.

### The assembly

Once, at start, off the runtime's threads:

1. **The registrar,** with every built-in extension installed.
2. **The settings store and the compute backend.**
3. **The devices the configuration names,** in `Role::ORDER`: stage, objective, illumination, camera.
   - Each comes from its provider, with its settings from the store, kept for the owner `device.<kind>`.
   - Each is given the devices made before it, so the simulated camera finds the stage it images through.
4. **The job service and the store.**
5. **The engine,** over every node registered, and **the acquisition,** on the camera.
6. **The `Instrument` and the `Host`.**
7. **Each API crate's `things(&host)`,** and one teta-wot server of them all.

**A device that can't be made leaves its role empty.** This happens when:
- its kind isn't registered;
- its kind is another role's;
- its settings won't read;
- or making it fails.

It is logged as an error, and its `Slot` says why. The server serves on: it shows what is missing rather than refusing to start, and it starts on the simulated configuration while the providers are still stubs.

### The configuration

- **The file is `C:\ProgramData\Tetera\tetera.toml`** if it is there, unless `--config` names another. Without one, the defaults hold.
- **Every key has a default,** so a file names only what it changes. A key the server doesn't know is refused, with its name. A relative path is from the file's own folder.

  | Key | Default | What it is |
  |---|---|---|
  | `[server] port` | 5000 | The port, on 127.0.0.1 alone in M1 (plan Q4). There is no address key until M2. |
  | `[data] root` | `C:\ProgramData\Tetera` | The data root |
  | `[log] filter` | `info` | As `RUST_LOG` says it. `RUST_LOG` is read over it. |
  | `[log] file` | true | Whether to log to the data root's `logs` too |
  | `[devices] stage`, `objective`, `illumination`, `camera` | none | The kind that fills each role, as `sim-camera` |

- **A device's own settings aren't in the file.** They are kept in the settings store, where the app's panels write them.
- **The data root holds a folder for each crate:**

  | Folder | Whose |
  |---|---|
  | `logs` | the server's |
  | `settings` | `tetera-api-system` |
  | `jobs` | `tetera-jobs` |
  | `datasets` | `tetera-store` |
  | `cache\kernels` | `tetera-compute` |

  The server names them (`config::Folders`), so no two crates take the same one.
- **`configs/simulated.toml` names the simulated stage and camera.**

### The command line

- **Its options:**
  - `--config <FILE>`;
  - `--port <PORT>`, over the file's, 0 for one the system picks;
  - `--emit-api <FILE>`, `-` for standard output.
- **Its exit codes:** 0 when it stopped as asked, 1 when it failed, 2 when the command line or the configuration won't do.
- **It says when it serves.** Once its port is bound, its Things built and its signals heard, it prints `tetera-server: listening on http://<address>` on its standard output.
- **It stops on teta-wot's `shutdown_signal`:** Ctrl-C, Ctrl-Break, the console closing, logging off or shutting down. It stops gracefully: the Things stop first, then the devices close as the host goes.

### Logging

- **Readable lines go to two places,** through `tracing`:
  - standard error, coloured only on a terminal;
  - `logs\tetera-server.log` in the data root. The previous run's is renamed `tetera-server.previous.log`.
- **P1.18's layer joins them:** `Logs::layer()` keeps the ring that the `logs` Thing reads.
- **The same filter applies to each.**
- **Their times come from the clock,** in UTC, as RFC 3339.
- **A run's log entries are records of the target `tetera::run`,** with their job and workflow.
- **`--emit-api` logs warnings and errors alone,** to standard error.

### The app's types

- **`--emit-api` assembles the instrument as serving would,** from the configuration, but with a data root of its own in the temporary folder, removed after. It writes teta-wot's OpenAPI document of the Things, as pretty JSON. The document depends only on the code and the devices configured, so it is the same each time, on every computer.
- **`npm run gen` in `web/`:**
  1. runs `tetera-server --config ../configs/simulated.toml --emit-api src/api/generated/openapi.json`;
  2. makes `schema.d.ts` from it with `openapi-typescript`;
  3. formats both with Prettier.

  `web/src/api/generated/` is ignored by git, except its `.gitignore`. `gate pr` runs `npm run gen` before the app's checks.

### Extensions in the workspace

- **An extension's crate is in `extensions/<group>/<crate>`.** The workspace's members include `extensions/*/*`. Each has a row in `xtask/layers.toml`, at layer 3.
- **The layer check refuses an extension that depends on anything but `tetera-ext-api`,** which re-exports the contracts, serde, serde_json, schemars and semver. Its dev-dependencies are exempt. The check also refuses an extension whose folder isn't named after it.
- **`gate quick` tests the crate of each extension folder that changed.** It also tests the server when `configs/` changes.
- **The samples join the server behind its cargo feature, `samples`.**

## Consequences

- **Each M1 phase fills its crate and touches nothing else.** A phase that needs a new entry point, or a new service in the host, asks the orchestrator. The server is P1.00's, and the `Host` is P1.09's from wave 1. P1.09 may add to the host, and keeps what the server calls.
- **The simulated configuration logs two errors at start** until P1.01 and P1.13 register `sim-stage` and `sim-camera`.
- **The `samples` feature isn't built by the gates,** which build the default features. P1.29 runs `cargo test -p tetera-server --features samples`.
- **The app's types follow the devices configured.** A device Thing whose device fails at start is missing from the document, and from the types made from it.
- **`/docs` loads Swagger UI's assets from jsDelivr,** as teta-wot does by default. Offline, its page doesn't load. teta-wot's `docs-offline` feature compiles them in.
- **A crate that needs a device's own type can't get it from the host.** The host holds each device as the HAL's trait. P1.25's simulation Thing needs the simulators' own handles, so it needs a way to them.

## Alternatives considered

- **One `build` naming every Thing, as Tetera's `tetera-api` had.** Each phase that adds a Thing would edit it, and parallel phases would collide in it.
- **A host that names the implementations' types,** such as the acquisition and the backend. `tetera-api-core` would depend on crates its Uses row doesn't name, and every API crate would build them.
- **Registration by link-time collection,** as the `inventory` and `linkme` crates do it. That is a new kind of dependency, its order is the linker's, and it hides which crates join.
- **A device that can't be made failing the start.** A server that won't start can't show what is wrong, and through wave 1 it wouldn't start at all.
- **The API's description written by hand,** which drifts; or made in a build script, which would build the server inside the app's build.
- **`--emit-api` without the configuration,** as Tetera's `--openapi` was. The Things now follow the devices configured, so it would miss them.
