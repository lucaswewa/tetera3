# ADR-0015: Assembly and wiring

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.00
- **Amended:** 2026-12-22, by P1.00, for P1.08. `tetera-pipeline` registers its glue nodes, as the extension `tetera.pipeline`, before the stock nodes; and `--emit-api` assembles the instrument on the CPU alone, whatever the machine has.
- **Amended:** 2026-12-22, by P0.01, after M1's wave 1: which entry points their phases have filled, after the table.
- **Amended:** 2026-12-22, by P0.01, after P1.15 and the server's wiring of its recipe (#45): P1.15 has filled its entry point, after the table.
- **Amended:** 2026-12-23, by P0.01, after P1.18 and the server's wiring of its Things (#55): P1.18 has filled its entry points, after the table.
- **Amended:** 2026-12-23, by P0.01, after P1.17's shared frame (#61) and the server's wiring of it (#62): the stage the instrument is given counts in the frame among the host's services.
- **Amended:** 2026-12-23, by P0.01, after P1.22 and P1.24 and the server's wiring of them (#69): the capture workflow is installed once the acquisition has started, given it; and the simulator draws on the GPU when the compute backend has one.
- **Amended:** 2026-12-24, by P2.00, for M2: M2's entry points, each a stub until its phase fills it ("M2's entry points", below); the `extensions` Thing moved to `tetera-api-ext`; the configuration's tables and the data root's folders for M2's phases; and the extensions' members' pattern, `extensions/*/ext-*`, with no row in the layer table.
- **Amended:** 2026-12-25, by P0.01, after P2.21. The `[server] port` serves on the address `[network]` gives: loopback unless the configuration names another (ADR-0033).
- **Amended:** 2026-12-27, by P0.01, after P2.15 (#130): the service's options are `--install` and `--uninstall`, and installing reads the configuration the service will run on ([ADR-0031](0031-the-windows-service.md)); and which of M2's entry points are filled, after their table.
- **Amended:** 2026-12-28, by P3.00, for M3: M3's entry points, each a stub until its phase fills it ("M3's entry points", below); the settings store opened first, then the calibration sets and the ISP over them, whose nodes and workflows are installed as `tetera.nodes-isp` after the built-in extensions and before the packages; the preview's recipe with the ISP's steps in it; and the data root's `calibration` folder.
- **Amended:** 2026-12-31, by P4.00, for M4: M4's entry points, each a stub until its phase fills it ("M4's entry points", below): the scans and their stitching, installed over the calibration sets as `tetera.wf-scan` and `tetera.stitch`, after the ISP's and before the packages; the sequences, built in as `tetera.wf-sequence`; and `tetera-api-media`'s routes of the live mosaics, served with a camera or without.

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

- **A provider registers:** `pub fn register(r: &mut Registrar) -> tetera_core::Result<()>`. These are `tetera-sim-stage`, `tetera-sim-camera`, M2's device providers `tetera-grbl`, `tetera-pylon`, `tetera-vimba` and `tetera-tucsen`, `tetera-pipeline` for its glue nodes (as the extension `tetera.pipeline`, before the stock nodes), `tetera-nodes-stock`, and the samples `ext-invert` and `ext-spiral-scan`.
  - `tetera-wf-capture` registers with `register_with(acquisition) -> impl Fn(&mut Registrar) -> Result<()>`, as the extension `tetera.wf-capture`. The server installs it once the acquisition has started, after the built-in extensions, because a workflow's context has no way to the acquisition's capture buffer or its lossless subscription (P0.01's notes, wave 3; #69). It registers no node, as the engine has taken the registrar's by then.
  - The server installs each as an extension: `extension::from_fn(About::new(id, name, version), register)`.
  - Its ID is `tetera.<crate>` without the crate's `tetera-`, as `tetera.sim-camera`. The samples' are `org.tetera.samples.invert` and `org.tetera.samples.spiral-scan`, as Tetera's were.
  - Its version is the server's.
  - The order is the device providers, the nodes, then the samples; from M3, the workflows' providers come before the samples, and the ISP's nodes after them, given the ISP ("M3's entry points", below); from M4, the scans and their stitching after the ISP's, given the calibration sets ("M4's entry points", below). The capture workflow comes after them all, once the acquisition has started (below).
  - One that is refused stops the server, naming it.
- **An API crate serves:** `pub fn things(host: &Host) -> ThingSet`. These are `tetera-api-core`, `-devices`, `-media`, `-data`, `-system`, `-ext` and `-sim`. `tetera-api-ext` joined at M2's kickoff, with M1's `extensions` Thing moved into it from `-system`, as it was.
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

  Each stub stands on its contract's stand-in, so the server runs from wave 1. By wave 1's end, P1.03, P1.06, P1.07 and P1.08 had filled theirs. P1.15 filled its own in wave 2, its previews made by P1.14's recipe, which the server gives it through `set_preview_recipe`. P1.18 filled the rest in wave 2: the settings, kept under the data root, and the log. The server makes the log with P1.18's `Logs::keeping(file, clock, capacity)`, its ring on the server's clock, and attaches it to the server's invocations once the server is built. It also gives the host `Listening`, where it listens, for the `system` Thing (#55).
- **A phase keeps its entry point's signature.** The server calls it, and the server is P1.00's. A change goes through the orchestrator.

### The `Host`

`tetera-api-core`'s `Host` is what every API crate is given. It holds:
- the `Registrar`, with everything the extensions registered and who registered it;
- the `Instrument`: the devices made, the preview's frames, the store, the settings store, the workflows (the registrar's registry) and the log;
- the job service, with the lock; the clock; and the data root;
- a `Backend`, the compute backend's name and why it was chosen, for people;
- a `Slot` for each role the configuration names: its kind, and why no device fills it, if none does;
- the **services**: what the server gives beyond the contracts, by type.

The server puts these services in: `Acquisition`, `Engine`, `Compute`, `Logs`, `Listening`, and the stage's `StageFrame` when there is a stage. From M2's kickoff, also `tetera_ext_host::Extensions`, what came of the packages installed; `tetera_ext_python::Python`; and `tetera_api_system::PowerSettings`, the configuration's `[power]`.
- A crate takes a service only if its Uses row names the service's crate, as `tetera-api-media` takes `tetera_acquire::Acquisition`.
- `tetera-api-core` uses the contracts and teta-wot alone, so it names none of them. That is why the services are kept by type, and the backend as plain words.

A host is built with `Host::builder(registrar, instrument, jobs, clock)`, then `data_root`, `backend`, `slot` and `service`. A test builds one from `FakeInstrument`.

### The `ThingSet`

- **A `ThingSet` holds an API crate's Things by name,** of any types, and its routes. `add_to` adds them to teta-wot's builder.
- **The server serves the crates' sets in one order:** core, devices, media, data, system, ext, sim. `tetera-api-ext` comes where the `extensions` Thing was, so the Things' order is M1's.
- **A Thing's name that two crates give is refused at start,** naming both: "the Thing `camera` is given by both tetera-api-devices and tetera-api-sim". teta-wot refuses a name one crate gives twice, and its own reserved names.
- **Routes are merged in front of the Things',** as teta-wot's `merge` has it. Two crates' routes must not answer the same path and method: axum refuses the merge at start.
- **The OpenAPI document covers the Things alone.** teta-wot leaves the merged routes out of it, so the app's types for them are written by hand.

### The API's prefix

- **Every Thing, and every route a crate's set gives, is under `/api/v1`,** as microscope's API was (its ADR-0007). `tetera_api_core::API_PREFIX` names it.
  - The server's builder takes `.api_prefix(API_PREFIX)`, so a Thing named `camera` is at `/api/v1/camera/`.
  - `ThingSet::add_to` nests the set's routes under it, so a crate writes `/captures/{id}/zip`, and the server serves `/api/v1/captures/{id}/zip`. A handler sees its path without the prefix, as axum's `nest` gives it; its `OriginalUri` has the whole.
  - teta-wot puts its own lists and records under it too: `things/`, `thing_descriptions/`, `action_invocations`, `blob/{id}` and `directory/things`.
- **teta-wot's pages stay at the root:** `/openapi.json`, `/docs` and `/redoc`, with their assets under `/docs/` and `/redoc/`, and `/.well-known/wot`, which discovery asks for there. So does the app (below).
- **The OpenAPI document's paths are the ones served.** `assembly::http_options()` carries the prefix to the server and to `--emit-api` alike. The document has no `servers` entry, so a client takes each path as it is.
- **Vite's dev server forwards `/api`, and teta-wot's pages at the root,** to the server, and serves the rest itself. The app on 5080 then reaches the API as it does on 5000, from the same paths.

### The assembly

Once, at start, off the runtime's threads:

1. **The registrar,** with every built-in extension installed. Then **the packages installed** in the data root's `extensions`, by `tetera_ext_host::load`, before the devices are made and the engine takes the nodes: one that is refused or fails is kept with why, and the server starts all the same (P2.09).
2. **The settings store and the compute backend.** With a CUDA device, the simulator's renderers are installed on it, before any simulated device is made (P1.22's notes, #69).
3. **The devices the configuration names,** in `Role::ORDER`: stage, objective, illumination, camera.
   - Each comes from its provider, with its settings from the store, kept for the owner `device.<kind>`.
   - Each is given the devices made before it, so the simulated camera finds the stage it images through.
   - Then the stage is framed. The instrument is given a `FramedStage` in the stage's place, over a `StageFrame`, which goes among the services. The `stage` Thing finds the frame there and sets it, so that the workflows count from the origin and along the axes the Control tab shows (P1.17's notes, #61, #62). The devices made after the stage keep the stage itself.
4. **The job service and the store.**
5. **The engine,** over every node registered, and **the acquisition,** on the camera. Then **the capture workflow,** given the acquisition.
6. **The `Instrument` and the `Host`.**
7. **Each API crate's `things(&host)`,** and one teta-wot server of them all, with who may call them as `network::Network` says (P2.21).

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
  | `[server] port` | 5000 | The port, on the address `[network]` gives: loopback unless the configuration names another (P2.21, ADR-0033; plan Q4) |
  | `[data] root` | `C:\ProgramData\Tetera` | The data root |
  | `[log] filter` | `info` | As `RUST_LOG` says it. `RUST_LOG` is read over it. |
  | `[log] file` | true | Whether to log to the data root's `logs` too |
  | `[devices] stage`, `objective`, `illumination`, `camera` | none | The kind that fills each role, as `sim-camera` |
  | `[web] root` | `web\dist`, from the folder the server runs in | The built app's folder, served at `/` |
  | `[network]` | empty | Where it listens, and who may call it: `network::Settings` (P2.21) |
  | `[service]` | empty | The Windows service: `service::Settings` (P2.15) |
  | `[power]` | empty | Restarting and shutting down: `tetera_api_system::PowerSettings` (P2.16) |
  | `[extensions]` | empty | The packages installed: `tetera_ext_host::Settings` (P2.09) |
  | `[python]` | empty | Python, for its extensions: `tetera_ext_python::Settings` (P2.11b) |

  Each of M2's tables is a type its phase owns, which the kickoff made empty: it derives `Debug`, `Clone`, `Default`, `PartialEq` and `Deserialize`, with `#[serde(default, deny_unknown_fields)]`, so its phase adds keys without touching the server.

- **A device's own settings aren't in the file.** They are kept in the settings store, where the app's panels write them.
- **The data root holds a folder for each crate:**

  | Folder | Whose |
  |---|---|
  | `logs` | the server's |
  | `settings` | `tetera-api-system` |
  | `jobs` | `tetera-jobs` |
  | `datasets` | `tetera-store` |
  | `cache\kernels` | `tetera-compute` |
  | `extensions` | `tetera-ext-host` (P2.09) |
  | `cache\python` | `tetera-ext-python` (P2.11b) |

  The server names them (`config::Folders`), so no two crates take the same one.
- **`configs/simulated.toml` names the simulated stage and camera,** and the app's folder, `..\web\dist`. From M2's kickoff, `basler-emulated.toml`, `allied-vision-simulated.toml` and `grblhal-simulated.toml` name each device's stand-in (plan Q2, Q11), and a test reads every file in `configs/`.

### The command line

- **Its options:**
  - `--config <FILE>`;
  - `--port <PORT>`, over the file's, 0 for one the system picks;
  - `--emit-api <FILE>`, `-` for standard output;
  - the service's, `service::Args`, flattened in: `--install` and `--uninstall`, each for an administrator (P2.15, [ADR-0031](0031-the-windows-service.md)).
- **Its exit codes:** 0 when it stopped as asked, 1 when it failed, 2 when the command line or the configuration won't do.
- **It says when it serves.** Once its port is bound, its Things built and its signals heard, it prints `tetera-server: listening on http://<address>` on its standard output.
- **It stops on teta-wot's `shutdown_signal`:** Ctrl-C, Ctrl-Break, the console closing, logging off or shutting down. It stops gracefully: the Things stop first, then the devices close as the host goes.
- **The service is asked first** (`service::run`, P2.15): installing reads the configuration the service will run on, and refuses one that won't do. The Service Control Manager runs the server its own way, through the same `listen` as the console, with its stop for the shutdown.

### Logging

- **Readable lines go to two places,** through `tracing`:
  - standard error, coloured only on a terminal;
  - `logs\tetera-server.log` in the data root. The previous run's is renamed `tetera-server.previous.log`.
- **P1.18's layer joins them:** `Logs::layer()` keeps the ring that the `logs` Thing reads.
- **The same filter applies to each.**
- **Their times come from the clock,** in UTC, as RFC 3339.
- **A run's log entries are records of the target `tetera::run`,** with their job and workflow.
- **Each invocation keeps its own log too,** which its client reads with the invocation. teta-wot's layer, `invocation_log_layer(false)`, copies into it what is logged while the action runs, at INFO and over. Its filter is its own, so `[log] filter` and `RUST_LOG` don't thin it. A run's progress lines reach it so, with their job, and so do its outputs.
- **`--emit-api` logs warnings and errors alone,** to standard error.

### The app, on the API's origin

- **The server serves the built app,** as OpenFlexure's serves its app on its port: at Checkpoint A the app is at `http://127.0.0.1:5000/`, and it reaches the API without crossing origins. Vite's dev server, on 5080, still forwards the API to the server for development (above). The routes are Tetera's (its ADR-0036), in the server's `web` module, at the root:
  - `/` and `/index.html` answer the page, with `Cache-Control: no-cache`, so a new build is seen at once;
  - `/assets/{*path}` answers the build's other files, with `Cache-Control: max-age=31536000, immutable`, as each name holds a hash of what it holds;
  - GET and HEAD alone, each file's type from its extension, with `X-Content-Type-Options: nosniff`. Nothing lists a folder.
- **These three routes are all the app needs.** Vite puts everything but `index.html` under `assets/`, and the app has no public folder; P1.11's router routes by hash. teta-wot's pages are none of them, and the API is under `/api/v1`, so none hides a Thing, and no name is kept from the Things for them.
- **A path that could leave the folder is refused before the disk is asked,** read from the request's own URI, not the router's decoded capture. Windows asks for more than Tetera's Linux did. These are refused:
  - a part that is empty, begins with a dot, as `..` does, or ends with a dot or a space, which Windows drops;
  - a backslash, which Windows reads as a separator, and a colon, which it reads as a drive or a stream;
  - a name Windows keeps for a device, as `CON` or `COM3`, with or without an extension: opening it would open the device, and the stage's controller may be on a COM port;
  - anything percent-encoded or beyond ASCII, as Vite's names never are.

  What is left is resolved, junctions and links and all, and must still be inside the folder. Each refusal is a 404, as a missing file is.
- **The folder is `[web] root`,** from the file's folder. None named, it is `web\dist` in the folder the server runs in, where `npm run build` puts it when run from the repository's root.
- **Without a build there, the server serves the API alone,** and logs a warning saying why, and what to run. Tetera refused to start. Here, the app is built apart from the server, and most phases never build it.

### The app's types

- **`--emit-api` assembles the instrument as serving would,** from the configuration, but on the CPU alone, whatever the machine has, and with a data root of its own in the temporary folder, removed after. It writes teta-wot's OpenAPI document of the Things, with the paths served, as pretty JSON. The document depends only on the code and the devices configured, so it is the same each time, on every computer.
- **`npm run gen` in `web/`:**
  1. runs `tetera-server --config ../configs/simulated.toml --emit-api src/api/generated/openapi.json`;
  2. makes `schema.d.ts` from it with `openapi-typescript`;
  3. formats both with Prettier.

  `web/src/api/generated/` is ignored by git, except its `.gitignore`. `gate pr` runs `npm run gen` before the app's checks.

### Extensions in the workspace

- **A Rust extension's crate is in `extensions/<group>/ext-<name>`, and a Python one's package in `extensions/<group>/py-<name>`.** The workspace's members are `extensions/*/ext-*`, so a Python package, which has no `Cargo.toml`, sits beside the crates; cargo refuses a member's folder without one. The layer check refuses any other folder there, which the members would leave out unseen.
- **An extension needs no row in `xtask/layers.toml`.** The layer check refuses one that depends on anything but `tetera-ext-api`, which re-exports the contracts, serde, serde_json, schemars and semver, and `tetera-ext-sdk`, if it is built as a library the server loads (P2.10). Its dev-dependencies are exempt. The check also refuses an extension whose folder isn't named after it.
- **`gate quick` tests the crate of each extension folder that changed.** It also tests the server when `configs/` changes.
- **The samples join the server behind its cargo feature, `samples`.**

### M2's entry points

P2.00 wrote each as a stub, which the server calls from M2's start, so that no M2 phase edits the server:

| Entry point | Until its phase fills it | Phase |
|---|---|---|
| `tetera_grbl::register`, `tetera_pylon::register`, `tetera_vimba::register`, `tetera_tucsen::register`, as `tetera.grbl`, `tetera.pylon`, `tetera.vimba` and `tetera.tucsen` | registers nothing | P2.07, P2.04, P2.05, P2.01 |
| `tetera_ext_host::load(settings, folder, python, registrar) -> Result<Arc<Extensions>>` | finds nothing installed | P2.09 |
| `tetera_ext_abi::load(about, library) -> Result<Library>`, a library as an `Extension` | refuses every library | P2.10 |
| `tetera_ext_python::Python::new(settings, environments, clock)`, and `Python::load(about, package, entry) -> Result<Module>`, a module as an `Extension` | refuses every module | P2.11b |
| `tetera_api_ext::things(host) -> ThingSet` | M1's `extensions` Thing | P2.14 |
| `network::Network::new(settings, folders)`, its `address(port)` and `secure(builder)`, in the server | loopback alone, and anyone may call | P2.21 |
| `service::run(cli) -> Option<ExitCode>`, in the server | every start runs in the console | P2.15 |
| `xtask/src/gate/libraries.rs`'s step, before both gates' tests | skipped | P2.10 |
| `xtask/src/gate/python.rs`'s steps, in `gate pr` | skipped | P2.11 |

`tetera-ext-host` calls `tetera-ext-python`, and `tetera-ext-abi` once P2.09 depends on it; the server calls the host. `tetera-genicam`, `tetera-shm`, `tetera-ext-sdk` and `tetera-kit` have no entry point the server calls, and got their skeletons alone. A phase keeps its entry point's signature, as in M1; the server, `configs/` and the layer table are P2.00's.

By 2026-12-27, with P2.15, each phase had filled its entry point but two: P2.07's, which waits for grblHAL's simulator, and P2.01's, Tucsen's, which is skipped for now. `tetera.grbl` and `tetera.tucsen` still register nothing.

### M3's entry points

P3.00 wrote each as a stub, which the server calls from M3's start, so that no M3 phase edits the server ([ADR-0039](0039-calibration-what-is-measured-where-it-is-kept-and-who-reads-it.md)):

| Entry point | Until its phase fills it | Phase |
|---|---|---|
| `tetera_wf_autofocus::register`, `tetera_wf_calibration::register`, `tetera_wf_stage::register`, as `tetera.wf-autofocus`, `tetera.wf-calibration` and `tetera.wf-stage`, after the stock nodes | registers nothing; `tetera-wf-calibration`'s calls each of its modules', `camera`, `background` and `mapping` | P3.03; P3.04 and P3.02; P3.05 |
| `tetera_store::calibration::open(folder, settings, clock) -> Result<Arc<Calibrations>>`, the sets in the data root's `calibration`, among the host's services | holds nothing, and touches no file | P3.06 |
| `tetera_nodes_isp::Isp::new(calibrations)`, among the host's services | the sets alone | P3.06, P3.07 |
| `tetera_nodes_isp::register_with(isp) -> impl Fn(&mut Registrar) -> Result<()>`, as `tetera.nodes-isp`, after the built-in extensions and before the packages, so that the engine has its nodes | registers nothing; it calls each of its modules', `dark`, `flat`, `colour` and `denoise` | P3.06, P3.07 |
| `Isp::preview(recipe, shape) -> Result<Recipe>`, which the server's recipe maker and the `preview` Thing's, with a node in the live view, call on P1.14's recipe | gives the recipe back as it came; it calls each of its modules', `dark`, `flat` and `colour` | P3.06, P3.07 |

The settings store opens first, as the calibration sets keep their index in it. `tetera-calibration` has no entry point the server calls: its records are read and written by the workflows. A phase keeps its entry point's signature, as in M1 and M2; the server, `tetera-api-media`'s `live.rs` for the ISP, and the layer table are P3.00's.

### M4's entry points

P4.00 wrote each as a stub, which the server calls from M4's start, so that no M4 phase edits the server ([m4.md](../phases/m4.md)):

| Entry point | Until its phase fills it | Phase |
|---|---|---|
| `tetera_wf_sequence::register`, as `tetera.wf-sequence`, after `tetera.wf-stage` | registers nothing | P4.06 |
| `tetera_wf_scan::register_with(calibrations) -> impl Fn(&mut Registrar) -> Result<()>`, as `tetera.wf-scan`, after `tetera.nodes-isp` | registers nothing | P4.02 |
| `tetera_stitch::register_with(calibrations) -> impl Fn(&mut Registrar) -> Result<()>`, as `tetera.stitch`, after `tetera.wf-scan` and before the packages | registers nothing; it calls its module `stitched`'s | P4.04 |
| `tetera_api_media::mosaic::routes(host) -> Option<Router>`, which `tetera_api_media::things(host)` serves beside the `preview` Thing, with a camera or without, under the root `mosaics` | none | P4.05 |

The scans and their stitching are given the calibration sets the host holds, as the ISP is: a scan names the set its frames are taken under, and the stitch develops each tile through it (ADR-0046). They are installed before the packages, as every built-in extension is, so that a package can't take their workflows' IDs. The root `mosaics` is in `tetera-api-core`'s `names::ROUTES`, so that no workflow's Thing takes it. `tetera-wf-scan`'s `plan` and `tetera-stitch`'s library, its `dzi` and its `live` have no entry point the server calls. A phase keeps its entry point's signature, as in M1 to M3; the server, `tetera-api-media`'s `lib.rs` and manifest, and the layer table are P4.00's.

## Consequences

- **Each M1 phase fills its crate and touches nothing else.** A phase that needs a new entry point, or a new service in the host, asks the orchestrator. The server is P1.00's, and the `Host` is P1.09's from wave 1. P1.09 may add to the host, and keeps what the server calls. In M2 the same holds, the server being P2.00's; in M3, P3.00's; and in M4, P4.00's.
- **M2's built-in device providers are installed before their phases,** registering nothing: the extensions listed include `tetera.grbl`, `tetera.pylon`, `tetera.vimba` and `tetera.tucsen` from M2's start, and a configuration naming `grbl`, `pylon` or `vimba` leaves its role empty, saying no such device is registered, until the phase merges.
- **The simulated configuration logs two errors at start** until P1.01 and P1.13 register `sim-stage` and `sim-camera`.
- **`gate pr` builds the server with its `samples` feature,** in a step of its own: clippy, and the server's tests with the samples installed, so a sample can't break the server unseen. `gate quick` and `gate pr`'s other steps build the default features alone.
- **The app's types follow the devices configured.** A device Thing whose device fails at start is missing from the document, and from the types made from it.
- **`/docs` and `/redoc` load everything from the server,** without the internet. teta-wot's `docs-offline` feature, turned on in the workspace's dependency, compiles Swagger UI 5.33.0 and ReDoc 2.5.4 into the server: about 2.9 MB. Their licences and the notices of what they bundle are in `THIRD_PARTY_NOTICES.md` and `licenses/`.
- **The app served is whatever `npm run build` last made.** The server doesn't build it, and a build left from an older branch is served as it is.
- **A breaking change to the API has `/api/v2` to go to,** beside `/api/v1`, while the app moves.
- **The server's tests keep off the GPU.** Each run of the binary has `TETERA_FORCE_CPU=1`, unless `TETERA_CUDA=1` asks for the GPU, as CLAUDE.md has hardware touched only when its variable is set. A test that assembles the instrument in its own process runs again, alone, in a process that has it. P1.03's `Compute::detect` then makes no CUDA context, and loads none of CUDA's DLLs.
- **A crate that needs a device's own type downcasts it.** The host holds each device as the HAL's trait. P0.14 adds `as_any(&self) -> Option<&dyn Any>` to the HAL's device traits, `None` unless a device says otherwise, so a crate that knows a device's kind, as P1.25's simulation Thing or P1.13's camera reaching the simulated stage, can reach its own type.

## Alternatives considered

- **One `build` naming every Thing, as Tetera's `tetera-api` had.** Each phase that adds a Thing would edit it, and parallel phases would collide in it.
- **A host that names the implementations' types,** such as the acquisition and the backend. `tetera-api-core` would depend on crates its Uses row doesn't name, and every API crate would build them.
- **Registration by link-time collection,** as the `inventory` and `linkme` crates do it. That is a new kind of dependency, its order is the linker's, and it hides which crates join.
- **A device that can't be made failing the start.** A server that won't start can't show what is wrong, and through wave 1 it wouldn't start at all.
- **No prefix,** which P1.09 took at first. Every Thing's name would share the root with the app's files and with Vite's own paths in development, so the dev server's proxy would need each Thing's name. A change that breaks the API would have nowhere to go.
- **The API's description written by hand,** which drifts; or made in a build script, which would build the server inside the app's build.
- **`--emit-api` without the configuration,** as Tetera's `--openapi` was. The Things now follow the devices configured, so it would miss them.
- **The server refusing to start without the app's build,** as Tetera's did. Most phases never build the app, and the orchestrator decided the server serves the API alone, and says so.
- **A static-files crate for the app,** such as tower-http's `ServeDir`. It is a new crate, and it would need Windows' own refusals added all the same; the routes here are three, and each refusal is tested.
- **The docs' assets from jsDelivr,** teta-wot's default. The laptop may have no internet in the lab, and the pages would then be blank.
