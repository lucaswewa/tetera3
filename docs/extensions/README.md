# Writing an extension

An extension adds to Tetera3 what its server doesn't have built in: **nodes**, the steps of the live view and of recipes; **workflows**, which drive the instrument and fill datasets; **panels**, which the app draws; and **card types**, which the Gallery shows datasets by. It is written in **Rust**, as a library the server loads, or in **Python**, as a module the server runs in a worker process of its own. Either way it reaches the server as a **package**, a `.tetx` file, which is installed while the server runs and loaded at its next start.

This guide takes you from nothing to an installed extension, with the developer kit, `tetera-kit`: `new` makes an extension from a template, `pack` makes its package, and `check` reads a package as the server would. Then it says what the manifest holds, which versions an extension is built for, and what its permissions lend it.

| | |
|---|---|
| [1. Make one](#1-make-one) | `tetera-kit new` |
| [2. Write it](#2-write-it) | In Rust, or in Python |
| [3. Test it](#3-test-it) | Without the server |
| [4. Pack it](#4-pack-it) | `tetera-kit pack` |
| [5. Install it](#5-install-it) | From the app, or by the API, on a server to try it on |
| [The manifest](#the-manifest) | Its tables and their fields |
| [The versions](#the-versions) | The extension API's, the ABI's and the protocol's |
| [The permissions](#the-permissions) | What an extension is lent |
| [Devices](#devices) | Cameras, stages and lights from a library |

The samples, in [`extensions/samples`](../../extensions/samples), are what `new` makes of their IDs, and each runs in the server in the kit's own tests:

| Sample | What it is |
|---|---|
| [`ext-hello`](../../extensions/samples/ext-hello) | In Rust, `org.tetera.samples.hello`: a node that multiplies an image by a gain, and a workflow that takes frames along x into a dataset |
| [`py-threshold`](../../extensions/samples/py-threshold) | In Python, `org.tetera.samples.threshold`: a node for the live view, which keeps the samples above a level of the brightest |
| [`py-spiral-scan`](../../extensions/samples/py-spiral-scan) | In Python, `org.tetera.samples.spiral-scan`: a workflow that takes frames along a spiral into a dataset |

## Before you start

- **A checkout of Tetera3,** built as its README says: an extension is made in it, in a folder of `extensions`. The workspace builds a Rust extension with everything else, and a Python extension's tests use the SDK in it, `python/tetera_ext`. Every command here is run in the checkout's folder, unless it says otherwise.
- **For Python,** uv 0.13 or later and Python 3.13 or later, installed as [ADR-0030](../adr/0030-python-extensions-uv-the-worker-and-its-protocol.md) says. Nothing goes into the system's Python: uv makes each extension an environment of its own.

The kit is run through cargo, which builds it the first time:

```powershell
cargo run -p tetera-kit -- --help
```

## 1. Make one

```powershell
cargo run -p tetera-kit -- new rust org.example.mine --into extensions\mine
```

`new` takes a template, an extension's ID, and the group folder to make it in, `extensions\<group>`, which it makes if it isn't there. Its templates:

| Template | What it makes | Its folder |
|---|---|---|
| `rust` | A library, with a node and a workflow, and their tests | `ext-<name>` |
| `python` | A module with a node for the live view, and its tests | `py-<name>` |
| `python-workflow` | A module with a workflow and its panel, and its tests | `py-<name>` |

**An extension's ID** is lower-case labels joined by dots, at least two: each label letters, digits and `-`, neither starting nor ending with `-`. It is the extension's name everywhere: in its manifest, its package's name, the folder it is installed in. Make it yours, as a domain of yours backwards, so that no one else's is the same: `org.example.mine`. Its last label names the rest:

| Of `org.example.my-scan` | Is | Where |
|---|---|---|
| Its folder | `ext-my-scan`, or `py-my-scan` | `extensions\<group>\`; in Rust, the crate's name too |
| Its module | `ext_my_scan` | The library's file, `ext_my_scan.dll`, or the Python module, `ext_my_scan.py` |
| Its node | `example.my_scan` | The label before the last, then the last |
| Its workflow | `example_my_scan` | Its Thing, `/api/v1/example_my_scan` |
| Its name and publisher | `My scan`, by `Example` | Its manifest, as the app shows it |

`new` says what it made, and how to test and pack it:

```text
Made org.example.mine in extensions\mine\ext-mine
Test it:  cargo test -p ext-mine
Pack it:  cargo run -p tetera-kit -- pack extensions\mine\ext-mine
```

It refuses an ID that won't do, saying why, and a folder that is there already, and makes nothing then.

## 2. Write it

Each extension's README says what its files are. Its **manifest**, `manifest.toml`, says what the server needs to know of it before it runs any of its code: its ID and version, what it provides, by ID, and the permissions it asks for. [The manifest](#the-manifest) below says each field. Whatever you add to the extension, add its ID to the manifest's `[extension.provides]` too: the server refuses an extension that registers more, or less, than its manifest provides.

### Rust or Python?

| | Rust | Python |
|---|---|---|
| Speed | Fast: in the server's own process | Slower: each image goes to another process, and its outputs come back |
| Libraries | `tetera-ext-api` and `tetera-ext-sdk` alone, in this workspace (`cargo xtask layers`) | Any that its lock pins, such as SciPy |
| If it crashes | **It can end the server.** A panic is caught at the boundary, and said as the call's error, but not a crash in code beneath it | Only its own worker ends, and the server starts it again |
| If it hangs | The server can't stop it | The server ends its worker past the call's time limit, 120 s by default |

**An extension is trusted:** it can do whatever the server can, with the server's rights. Install only what you trust.

**A node** is given what its inputs are, and gives new outputs: an input isn't changed, and lasts only for its call, so copy what you keep. Refuse a wrong parameter as the node is prepared, `prepare` in Rust or its hint in Python, and the step is refused before any image comes. **In the live view,** a node is given each frame resized for the preview, before the display transform: the camera's samples, as 16-bit samples of 12-bit values from the simulated camera. A node that fails there is taken out of the live view at once, and `preview`'s `live_node_error` says why; a slow one lowers the preview's rate, and stalls nothing else ([ADR-0034](../adr/0034-a-node-in-the-live-view.md)).

**A workflow** runs as a job, which holds the instrument while it runs. **While the camera streams** for the live view, as it does while the app shows it, a Rust workflow's `snap` is refused as busy: take the preview's newest frame then, `Context::latest_frame`, as the template's `exposed` does. In Python, `snap` gives the stream's next frame itself. It can be cancelled: then its next call to the instrument fails, and that should end it, by `?` in Rust, and in Python by not catching `Cancelled`. The stage and the lights stay where it leaves them, and a dataset it began and didn't finish is kept, marked incomplete.

### In Rust

The crate, `ext-mine`, depends on `tetera-ext-api` and `tetera-ext-sdk` alone, as the workspace's layers require (`cargo xtask layers`). Its `src/lib.rs` exports the extension, once:

```rust
tetera_ext_sdk::export!(About::new(ID, NAME, VERSION), register);
```

`About`'s ID and version must be the manifest's, which the server checks as it loads the library. `register` is given a `Registrar`, and registers each node, workflow, panel and card type with it, as the template's does.

- **A node** is a `Node`, with its `NodeDescriptor`: its ports, its parameters, a struct whose schema `schemars` derives, and whether it is quick enough for the live view, `.live()`. `prepare` checks its parameters once, and gives the `Step` that runs on each input. The live view runs a node that is live and takes one image, and gives one image among its outputs.
- **A workflow** is a `Workflow`, with its `WorkflowDescriptor`, its settings, `Settings::typed` at version 1, and its panel. `run` drives the instrument through its `Context`: the stage, the camera, datasets and progress.
- **Units are the panel's,** not the schema's: a setting's schema is a number, and its panel's element says what it is in, `Number::new("step_um", "Step").unit("µm")`.

The API's reference is its rustdoc, which says every type, with examples:

```powershell
cargo doc -p tetera-ext-sdk -p tetera-ext-api --no-deps --open
```

### In Python

The module, `ext_mine.py`, imports `tetera_ext`, the SDK, which the server brings: an extension never pins it.

- **A node is a function,** declared with `@node(id, summary, *, live=False)`. Its inputs are its positional parameters, by their type hints, such as `Image()`; its parameters are keyword-only, each with a default, as `Annotated[float, Between(0.0, 1.0), "what it is"]`; its return hint says its outputs. NumPy's arrays carry the images.
- **A workflow is a function too,** declared with `@workflow(id, name, blurb, *, category, panel=None)`. Its first parameter is the instrument, an `Instrument`; its settings are its keyword-only parameters, each with a default, at version 1, with no migrations. It returns an `Outcome(summary, output)`. Its panel, a list of the app's panel elements, gives each setting its unit; without one, the SDK makes one, with none.
- **The SDK's reference is its docstrings,** in [`python/tetera_ext/src/tetera_ext`](../../python/tetera_ext/src/tetera_ext): `nodes.py` for nodes, `workflows.py` for workflows, `instrument.py` for what a workflow drives, `errors.py` for saying why something failed.

**Its libraries** are its `pyproject.toml`'s dependencies, pinned in its `uv.lock`, which the server makes its environment from. After a change to `pyproject.toml`, in the extension's folder:

```powershell
uv lock
```

The template's lock takes only what was released before its `exclude-newer` date, as the SDK's does, so that what the server installs has been public a while.

## 3. Test it

Without the server: a node is run on images of the test's own, and a workflow on a fake instrument.

**In Rust,** in the checkout's folder. The template's tests run its node through `run_once`, and its workflow on `FakeInstrument`, whose clock the test moves on:

```powershell
cargo test -p ext-mine
```

**In Python,** in the extension's folder: uv makes the tests an environment the first time, `.venv`, from the lock. The template's tests call its functions as they are, and run its workflow on an instrument of their own:

```powershell
uv run pytest
```

## 4. Pack it

In the checkout's folder:

```powershell
cargo run -p tetera-kit -- pack extensions\mine\ext-mine
```

`pack` makes the extension's package in its folder's `dist`, named for its ID and version, `org.example.mine-0.1.0.tetx`, and says what it holds:

- **A Rust extension's** holds its manifest, its README and its licence, if it has one, and its library, which `pack` builds with cargo, in release, and puts where the manifest's `[rust]` table says. `--library <file>` packs one built already.
- **A Python extension's** holds every file of its folder but its tests, its `dist` and its packages, what is hidden, such as `.venv`, and what Python makes, `__pycache__`; once uv says that its lock is what its `pyproject.toml` asks for.

The package is read back as the server reads one it is given, by every guard, before it is written, so a package that wouldn't install isn't made, saying why, and one that was there stays as it was. The same files make the same package, byte for byte, and its SHA-256 is its identity. `--into <folder>` puts it elsewhere; several folders are packed one after the other.

`check` reads a package as the server would, and says what it is and holds:

```powershell
cargo run -p tetera-kit -- check extensions\mine\ext-mine\dist\org.example.mine-0.1.0.tetx
```

## 5. Install it

A package is installed while the server runs, and loads at its next start: a library loaded is never unloaded, and Windows can't replace a DLL a process has loaded ([ADR-0028](../adr/0028-packages-the-tetx-its-manifest-and-installing-one.md)). An install, a new version, a removal, and enabling or disabling one, are each done at the next start.

### A server to try it on

Try an extension on a server of its own, with the simulated instrument and a data root of its own, so that your instrument's data, in `C:\ProgramData\Tetera`, is left alone. Save this as `target\try.toml`:

```toml
# A server to try extensions on: the simulated instrument, on port 5001, with its data in
# target\try, from this file's folder.
[server]
port = 5001

[data]
root = 'try'

[devices]
stage = "sim-stage"
camera = "sim-camera"

[web]
root = '..\web\dist'
```

And start it, in a PowerShell window of its own:

```powershell
cargo run -p tetera-server -- --config target\try.toml
```

The app is at <http://127.0.0.1:5001/> once `npm run build` in `web\` has built it, and the API at <http://127.0.0.1:5001/docs>.

### From the app

In **Settings › Extensions**, upload the package. The page lists it as installed, for the next start, and offers the restart.

### By the API

`POST /api/v1/extensions/packages`, with the package's bytes as the body. In another PowerShell window:

```powershell
Invoke-RestMethod -Method Post http://127.0.0.1:5001/api/v1/extensions/packages -ContentType application/octet-stream -InFile extensions\mine\ext-mine\dist\org.example.mine-0.1.0.tetx
```

The answer is what was installed: its `id`, `version` and `sha256`, and whether that `changed` anything. A package that is refused says why, naming the guard that refused it. On the lab's network, the request takes the server's token too, `-Headers @{ Authorization = 'Bearer <token>' }`.

`restart_needed` says why the server should start again:

```powershell
Invoke-RestMethod http://127.0.0.1:5001/api/v1/extensions/restart_needed
```

Stop the server with **Ctrl+C**, in its window, and start it again, as above. `plan` then says what came of each package, `load` for one loaded:

```powershell
Invoke-RestMethod http://127.0.0.1:5001/api/v1/extensions/plan
```

**Its nodes** are then the live view's to choose, if they are live: in the app's View tab, or by `preview`'s `live_node`, which takes the node and its parameters, and is reset to take it out again. `live_nodes` lists the nodes it can run:

```powershell
(Invoke-RestMethod http://127.0.0.1:5001/api/v1/preview/live_nodes).node
Invoke-RestMethod -Method Put http://127.0.0.1:5001/api/v1/preview/live_node -ContentType application/json -Body '{"node":"example.mine","parameters":{"gain":0.5}}'
Invoke-RestMethod -Method Post http://127.0.0.1:5001/api/v1/preview/live_node/reset
```

A browser shows the live image at <http://127.0.0.1:5001/api/v1/preview/lores_mjpeg_stream>, without the app.

**Its workflows** are Things, which the app shows with their panels, and runs:

```powershell
Invoke-RestMethod -Method Post http://127.0.0.1:5001/api/v1/example_mine/run -ContentType application/json -Body '{"settings":{"frames":3}}'
```

The answer is the run's invocation, `pending`. `/api/v1/action_invocations/<its id>` gives its output once it has completed, and the Gallery shows its dataset.

**The `extensions` Thing** says the rest: `installed`, each package as the next start will find it; `registered`, what each extension registered; and its actions, `enable`, `disable` and `remove`, each for the next start too. [P2.14's notes](../notes/P2.14.md) say each.

### Change it

1. Change its code, and its tests.
2. Give it a new version, such as `0.1.1`, in its manifest, and in Rust in `src/lib.rs`'s `VERSION` too. The server refuses a package with the ID and version of one installed from other bytes. A Rust crate's own version, in its `Cargo.toml`, is the workspace's, and stays as it is.
3. Test it, pack it, install it and restart the server, as above. The new version replaces the old one at the start.

### If it doesn't work

| What you see | What to do |
|---|---|
| `new` says the ID `won't do` | Give it as the [ID's rules](#1-make-one) say |
| `pack` says `its package wouldn't install`, and the guard | Fix what it says, and pack it again |
| `pack` says its `uv.lock isn't what its pyproject.toml asks for` | Run `uv lock` in its folder, and pack it again |
| The upload is refused, 422, naming a guard | As `pack`'s: `check` says the same of the package |
| The upload is refused: `give this one another version` | [Change its version](#change-it) |
| `restart_needed` names it | Restart the server |
| `plan` says `refused` or `failed`, and why | Fix what it says, give it a new version, and install it again. The server's log says more, and a Python extension's traceback |
| Its node isn't in the live view's `live_nodes` | It must be live, take one image, and give one image |
| `live_node_error` names it | The node failed on a frame, saying why: it was taken out of the live view |

## The manifest

`manifest.toml` is at the package's root. It has three tables: `[extension]`, which says what the extension is, and one of `[rust]` and `[python]`, which says what its code is. A field or a table the server doesn't know is refused, so that a typo is caught. [ADR-0028](../adr/0028-packages-the-tetx-its-manifest-and-installing-one.md) says how the server reads it.

**`[extension]`,** the extension API's `Manifest`:

| Field | What it is |
|---|---|
| `id` | Its ID, as above. Its first label can't be a name Windows keeps for a device, as `con` |
| `name` | Its name, as the app shows it |
| `publisher` | Who made it |
| `version` | Its version, as semver has it: `0.1.0`. A package of another version installs beside it, and replaces it at the next start |
| `license` | Its licence, as an SPDX expression: `MIT` |
| `description` | What it does, in a sentence |
| `extension_api` | The versions of the extension API it is built for, a semver range: [The versions](#the-versions) |
| `permissions` | What it asks to be lent, `instrument` and `gpu`: [The permissions](#the-permissions). None if left out |

**`[extension.provides]`:** everything it registers, by ID, each list empty if left out. The server refuses an extension that registers what isn't listed, or doesn't register what is.

| List | Its IDs |
|---|---|
| `nodes` | Words of lower-case letters, digits and `_`, joined by dots: `example.my_scan` |
| `workflows` | A lower-case letter, then lower-case letters, digits and `_`, at most 48: `example_my_scan` |
| `panels` | A lower-case letter, then lower-case letters, digits, `_`, `.` and `-` |
| `card_types` | The same, and never the name of one of the Gallery's standard types, `capture`, `burst`, `stack`, `scan`, `sequence` and `result`: name it for its extension, as `example.scan` |
| `devices` | A device's kind, from a library: [Devices](#devices) |

**`[rust]`:** `library`, the path of its DLL in the package, with `/`: `lib/ext_mine.dll`.

**`[python]`:** `entry`, the module the worker imports, by its dotted name: `ext_mine`; and `requires_python`, the versions of Python it runs on, as its `pyproject.toml` gives them: `>=3.13`. Its `pyproject.toml` and `uv.lock` are at the package's root.

## The versions

| Version | Now | What it is |
|---|---|---|
| **The extension API** | `1.1.0` | `tetera-ext-api`'s, which every extension is written against, in Rust or through the Python SDK. A manifest's `extension_api` is the range it is built for: `new` writes `^1.1`, the range of this Tetera's. A package whose range doesn't take this Tetera's API is refused as it is read, by the `api` guard, naming both: by `pack`, by `check` and by the server. So is one whose range names a prerelease, as an alpha's `^1.0.0-alpha.2` does |
| **The ABI** | `1` | How the server and a library call each other, which `tetera-ext-sdk` keeps: `export!` writes it into the library. It froze with the extension API's 1.0, so a library built for 1.0 loads in every 1.x. A library built for another ABI installs, and the server refuses it as it loads it, saying which it is built for and which it loads. Build it again with this Tetera's SDK ([ADR-0029](../adr/0029-the-rust-abi.md)) |
| **The protocol** | `1` | What the server and a Python extension's worker say to each other, which the SDK, `tetera_ext` 0.1.0, speaks. The server brings its own SDK, so a module always speaks the server's protocol ([ADR-0030](../adr/0030-python-extensions-uv-the-worker-and-its-protocol.md)) |

**The extension API is 1.1.0, frozen for every 1.x** since Milestone 2's close (P2.23, [ADR-0035](../adr/0035-the-extension-api-1-0.md)). What an extension builds against 1.0.0 keeps working through 1.x, which may add to the API and to ABI 1, and changes nothing they have: a change that would break an extension waits for 2.0. 1.1.0 added artifacts in parts, such as a deep-zoom pyramid's tiles, and the workflow category `process` (P4.11, [ADR-0047](../adr/0047-artifacts-in-parts-and-the-extension-api-at-1-1.md)). An extension built against 1.0 asks for `^1.0`, and loads as it did; one built against 1.1 asks for `^1.1`, which a 1.0 Tetera refuses, naming both versions. An extension made for an alpha asks for its range, as `^1.0.0-alpha.2`, and is refused, naming both versions. Change its `extension_api` to `^1.1`, then build and test it again. Its code may need changing too, where 1.0 changed the alpha's API: a device's `Setup` is made by `Setup::new`, a manifest's `Provides` is filled in from its `Default`, a `match` of a panel's place or a permission has an arm for the rest, and no card type may have a standard type's name. ADR-0035 lists each change.

## The permissions

An extension is lent only what its manifest's `permissions` name: none, by default.

| Permission | What it lends |
|---|---|
| `instrument` | The stage, the camera, the lights and the objective, to its workflows. Without it, a run's call to any of them is refused, saying that the manifest doesn't name the permission |
| `gpu` | The host's GPU. It is asked for, but not yet enforced: an extension's nodes run on the CPU, and a library's node for the GPU alone is refused |

A workflow that doesn't drive the instrument needs neither: one that reads datasets, say.

## Devices

A library can provide devices too: a camera, a stage or a light, which the server makes for its role as it makes a built-in device, from the configuration's `[devices]`. They are [P2.25](../phases/m2.md#p225-devices-from-libraries-a-camera-a-stage-and-a-light-across-the-abi)'s, written against `tetera-ext-api`'s devices and the HAL's traits, and named in the manifest's `provides.devices`. `new` has no template for them: `tetera-ext-sdk`'s rustdoc says how they are written, with its fixture, `extensions/fixtures/ext-fixture-devices`, as the worked example, and `pack` packs it as it packs any library.

```powershell
cargo doc -p tetera-ext-sdk --no-deps --open
```

## Before you share it

1. Its tests pass, and `pack` takes it.
2. It works in a server, as [Install it](#5-install-it) says: its node in the live view, and its workflow run.
3. Its README says what it does, and its manifest has its licence.
4. Its version is new.

The guide's steps are ported from Tetera's, `docs/extensions/guide.md` at `407aeb6`, and adapted to Tetera3: [P2.13's notes](../notes/P2.13.md) say what changed.
