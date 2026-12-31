# ADR-0030: Python extensions: uv, the worker and its protocol

- **Status:** Accepted
- **Date:** 2026-12-24; P2.11b's half, rules 26 to 35, 2026-12-25; P2.12b's workflows, panels and card types, rules 36 to 46, 2026-12-25
- **Phase:** P2.11, the Python package: the worker's half and the authors' API. P2.11b adds the host's half, and P2.12b workflows and panels.
- **Amended:** 2026-12-27, by P0.01, after P2.23. The protocol stays the host's own on both ends, apart from ABI 1's calls, which froze with the extension API's 1.0 (rules 16 and 29). A module's card types are checked with `cards::check`, so none has a standard type's name (rule 36) ([ADR-0035](0035-the-extension-api-1-0.md), decisions 4, 11 and 13).
- **Amended:** 2026-12-31, by P4.11, for the extension API's 1.1.0. A workflow's instrument gains the calls of artifacts in parts, `attach_parts`, `part`, `finish_parts`, `abandon_parts`, `parts_of` and `read_part`, their bytes in base64, at most 8 MiB a part (rule 39). `attach_parts` may begin the dataset `dataset` said, with no frames, and an artifact in parts left open is abandoned as the run ends (rule 43) ([ADR-0047](0047-artifacts-in-parts-and-the-extension-api-at-1-1.md), decision 20).

## Context

- **Tetera ran each Python extension in a worker process of its own** (its ADR-0028), so that one that crashes or hangs can't take the server with it. The worker had a socket pair as file descriptor 3, frames in `/dev/shm` segments, and JSON messages, each with its length first. Its SDK, `tetera_ext`, had nodes, workflows and artifacts.
- **Tetera3 runs on Windows alone** (ADR-0002). A child process gets no descriptor 3, and there is no `/dev/shm`. Frames go in named file mappings that the host makes (P2.08, ADR-0027).
- **A node is `tetera-node-api`'s** (ADR-0009): a descriptor with its ports and its parameters' JSON Schema, and values that are raw mosaics, images, masks, scalars, tables and encoded images. A raster's samples are described by its `Raster`.
- **Errors have a kind** (`tetera_core::ErrorKind`), which the host gives whatever called the node.
- **Frames are large:** 40 MB for a 20 MP frame of 16-bit samples. Python reads images as NumPy's arrays, which can sit on memory something else owns.
- **Python is a new kind of dependency,** and the owner's to allow (P2.00's notes).
- **P2.11b writes the host's half from this ADR alone,** P2.12b adds workflows and panels to the same protocol, and P2.13's kit makes an extension from a template.

## Decision

### Python, uv and the package

1. **The owner allowed Python 3.13, uv, NumPy 2.5.5 and pytest on 2026-12-24.** The question put was: "May M2 use Python 3.13, uv, NumPy 2.5.5 and pytest on the terms I gave earlier, and shall I start wave 1's first four sessions now: shared memory (P2.08), the Rust extension interface (P2.10), the Python package (P2.11) and installing packages (P2.09)?" The owner answered "Yes, start them". The terms:
   - **Python's packages follow the two rules** that crates and npm packages follow. Each version is at least two weeks old, to the hour, by PyPI's upload time. Its licences are as ADR-0007's tiers have them, with 0BSD read as public domain.
   - **NumPy's bundled licences are allowed for NumPy alone,** as IJG is for `turbojpeg-sys`. Besides OpenBLAS and LAPACK, under BSD licences, NumPy 2.5.5's Windows wheel bundles two runtimes. The orchestrator read both as within this term on 2026-12-24, and told the owner:
     - **GCC's runtime,** libgfortran, statically linked into OpenBLAS's DLL, under `GPL-3.0-or-later WITH GCC-exception-3.1`. The question put to the owner said that the builders' licence file names Flang's runtime, that P2.00 recalled GCC's, and that only the wheel shows which. The owner's yes covered either.
     - **Microsoft's C++ runtime, `msvcp140.dll`,** which the wheel's licence file doesn't name. It is inside NumPy's wheel, and delvewheel renamed it, so that only NumPy's own modules load it. It is under Visual Studio's terms for shipping it with programs, the terms of the C runtime DLL that our own binaries load (`.cargo/config.toml`).
   - **The versions are pinned** in `python/tetera_ext/uv.lock`, made with `exclude-newer` two weeks back. Nothing goes into the system's Python.
   - **The gates may fetch from PyPI the first time,** into uv's cache and a `.venv` beside the package, as cargo and `npm ci` fetch theirs. The tests themselves never touch the network.
2. **The SDK is `python/tetera_ext`:** its code in `src/tetera_ext`, its tests in `tests`, its `pyproject.toml` and `uv.lock`.
   - **It isn't built into a wheel.** The host puts `src` on each worker's path (P2.11b).
   - **NumPy is its one dependency,** as frames reach Python as NumPy's arrays. pytest is for its tests alone.
   - **The lock is for Windows alone** (`environments`), on the system's Python 3.13. uv neither fetches a Python nor uses one of its own (`python-preference = "only-system"`, `python-downloads = "never"`).
   - **The versions it holds,** each checked on 2026-12-24 against PyPI's upload times and licences, are in [P2.11's notes](../notes/P2.11.md#dependencies). So is what NumPy's Windows wheel bundles.
3. **`gate pr` runs its tests:** `uv run --locked pytest` in the package's folder (`xtask/src/gate/python.rs`). uv is found on the path, or where its installer puts it, `%USERPROFILE%\.local\bin`. A gate that can't run it fails, saying what to install. `--locked` fails when the lock is behind `pyproject.toml`.

### The worker

4. **The host starts a worker for an extension** in the extension's folder, with the SDK's `src` on `PYTHONPATH`:

   ```
   <python> -P -m tetera_ext.worker <module>
   ```

   - `<python>` is the extension's environment's (P2.11b). `-P` keeps the working directory off the front of the path.
   - The worker puts the extension's folder after the SDK's folder, and before Python's own modules. So none of the extension's modules can stand in for the SDK, and its own modules import as a program's do.
5. **At its start, the worker takes its standard input and output for the channel:**
   - it duplicates them, so that no program it starts inherits them;
   - its standard output becomes its standard error, so that a `print` can't break a message;
   - its standard input becomes `NUL`, so that whatever reads it finds nothing.

   **Its standard error is its log,** in UTF-8 whatever the system's code page, with Windows' line ends. A program the worker starts writes there too, in that program's own encoding. The worker ignores Ctrl+C and Ctrl+Break: it ends with its host.
6. **Then it imports the module,** which declares its nodes, and sends `hello`. A module that doesn't import is said in the `hello`, and in the log with its traceback.
7. **The host ends a worker by closing its standard input.** The worker ends at once, answering nothing more, even in the middle of a node. So a host that is killed, whose pipes the system closes, leaves no worker computing.
8. **Its exit codes:**

   | Code | Why |
   |---|---|
   | 0 | The host closed the channel |
   | 1 | The module didn't import. The `hello` said why |
   | 2 | The channel broke: what came isn't a message, or isn't one that can come now. The worker said so, under id 0, if it could |
   | 3 | The host refused the `hello`: it speaks another protocol, say |

### The messages

9. **A message is its length, then its JSON:**
   - the length is a little-endian 32-bit number, of at most 16 MiB (16,777,216 bytes);
   - then that many bytes of UTF-8 JSON, an object with an `id`, a whole number of 0 or more, and a `type`, a text;
   - **JSON has no NaN and no infinity:** neither side sends them. A scalar sends those three numbers as the texts `"nan"`, `"inf"` and `"-inf"`.

   Each side refuses a message longer than 16 MiB as soon as its length is read.
10. **Either side may ask.** Each side numbers its own questions from 1. An answer has its question's `id` and one of two types:
    - `done`, with a `value`: the answer;
    - `error`, with a `kind`, one of `ErrorKind`'s names (`invalid_argument`, `not_found`, `busy`, `hardware`, `timeout`, `cancelled`, `internal`), a `message`, and, if it has them, a `trace`, the Python traceback, and an `at`, a JSON Pointer into the parameters, `""` for the whole.

    While the host waits for a `run`'s answer, the worker asks it for each output's memory. Id 0 is never a question: it is the worker's last word, when the channel broke.
11. **`ping`, from the host, is answered at once,** `done` with `null`, even in the middle of a node: a thread in the worker listens all the time. A node in native code that holds Python's lock for long delays the answer.
12. **The worker's questions:**

    | Type | Fields | The host answers |
    |---|---|---|
    | `hello` | `protocol`, 1; `sdk`, the SDK's version, `"0.1.0"`; `python`, its version, `"3.13.17"`; `module`, the module named, or null; and `failed`, if the module didn't import: `kind`, `message` and `trace` | `done`, to go on; or `error`, to refuse it, and the worker ends |
    | `output` | `index`, the output's place among the node's outputs; `raster`, its `Raster` | `done`, with where to write it: `{"mapping": {"name", "length"}, "offset", "pitch"}` |

    `hello` is the worker's first message, question 1. The host's first message, besides pings, answers it.
13. **The host's questions:**

    | Type | Fields | The worker answers `done` with |
    |---|---|---|
    | `describe` | none | `{"nodes": [{"descriptor": …, "timeout_s": …}], "workflows": …, "panels": …, "card_types": …}`: each node's `Descriptor`, and its own time limit, if it has one; and its workflows, panels and card types (rule 36) |
    | `check` | `node`, its id; `parameters`, an object | `{"parameters": …}`: the parameters checked, with the defaults of those left out |
    | `run` | `node`; `parameters`; `inputs`, a value for each input, in order | `{"outputs": […], "work_ms": …}`: a value for each output, in order, and the milliseconds the node took, by the worker's clock |
    | `unmap` | `mappings`, a list of names | `null`, once it has let them go |
    | `work` | `workflow`, its id; `settings`, an object | `{"summary": …, "output": …}`: what the run did, in a sentence, and what it gives back (rule 38) |

14. **A question that won't do is answered with an error, under its id,** and the next is served. The node isn't there: `not_found`. Its parameters or inputs won't do: `invalid_argument`. A type the worker doesn't answer: `invalid_argument`, "it answers no `dance`". A node that fails: its error's kind.
15. **A message that isn't one breaks the channel.** The worker sends `{"id": 0, "type": "error", "kind": "invalid_argument", "message": …}`, logs it, and ends with 2. These break it:
    - a message cut short;
    - one longer than 16 MiB;
    - one that isn't UTF-8 JSON, or isn't an object with an `id` and a `type`;
    - an answer to no question;
    - anything but its answer, or a ping, while the worker waits for an answer.
16. **The protocol's version is 1.** A change that adds a message, or a field, keeps it. The `hello` names the SDK's version too, and the host carries the SDK its workers use (P2.11b), so the two sides match.

### Values and frames

17. **A value, in a message:**

    | Kind | JSON | In Python |
    |---|---|---|
    | A scalar | `{"kind": "scalar", "value": 1.5}`, or `"nan"`, `"inf"`, `"-inf"` | a `float` |
    | A table | `{"kind": "table", "value": {…}}` | a `dict` of what JSON holds |
    | A raster | `{"kind": "raster", "raster": {…}, "mapping": {"name": …, "length": …}, "offset": …, "pitch": …}` | an image is a NumPy array; a raw mosaic a `Raw`; a mask a NumPy array of `uint8` |

    An encoded image has no port in Python, so no value of one is sent.
18. **A raster's `raster` is `tetera-node-api`'s `Raster`, as serde writes it:**
    - `{"kind": {"kind": "image", "channels": 3, "sample": "u16"}, "width": 5472, "height": 3648}`;
    - `{"kind": {"kind": "raw", "pattern": "RGGB", "significant_bits": 12, "sample": "u16"}, "width": …, "height": …}`;
    - `{"kind": {"kind": "mask"}, "width": …, "height": …}`.

    A mosaic's sites are `u8`, with 1 to 8 significant bits, or `u16`, with 1 to 16. A mask is a byte a pixel: 0 outside, anything else inside.
19. **Its samples are in the mapping named, from byte `offset`:**
    - little-endian `u8`, `u16` or `f32`, a pixel's channels side by side;
    - each row `pitch` bytes after the one before. The pitch is at least a row's bytes, and a whole number of samples;
    - the mapping is `length` bytes or longer, and holds the last row's last sample.
20. **The host makes each mapping and names it:** `Local\tetera-`, then 1 to 100 lower-case letters, digits and dashes. The worker opens nothing else. P2.08's names are `Local\tetera-<pid>-<n>`: the host's process id and a counter, in decimal.
    - **It opens a mapping before it maps it,** and never makes one. `mmap` given a name that is gone would make a new, empty mapping.
    - **An input's mapping is mapped read-only:** a node that writes to its input gets an exception, and can't make it writable.
    - **An output's memory is the host's answer to `output`.** The worker checks an output's type before it asks, copies its samples in, and names the same memory in its answer.
    - **The worker keeps the last 8 views it used,** one for each mapping and access, for the next run, until the host lets the mapping go with `unmap`. A mapping lasts while any process maps it, so its memory is the system's until the worker lets go.
    - **A name is never made twice.** P2.08's host passes over a name that is taken, so a name a worker still maps is never made anew.
    - **A ring uses a region's mapping again,** under its name, for later frames: the same memory, so a view the worker keeps stays good. A later frame may be longer than the first, up to the mapping's whole pages. When a message's `length` is greater than the view the worker keeps, the worker maps the mapping again, for that length.
    - **Memory lent as an input may be lent for an output the next time,** and the other way, as a ring serves a worker's inputs and outputs alike. The worker keeps a view for each access, so an input is mapped read-only whatever view of it the worker keeps to write.

### Nodes

21. **A node is a Python function,** declared with `@node(id, summary, *, version="1.0.0", live=False, timeout_s=None)`:
    - **its inputs** are its positional parameters, each one's hint its port: `Image(channels, sample, summary)`, `Raw`, `Mask`, `float` (a scalar) or `dict` (a table). `Annotated[float, "…"]` says what one is for;
    - **its parameters** are its keyword-only parameters: a `bool`, `int`, `float` or `str`, a `Literal`, or any of these or `None`, with `Annotated` for a `Between` and what it is for. Their JSON Schema keeps to `tetera_core::schema`'s subset, and they are checked before the function is called;
    - **its outputs** are its return hint: one port, named for its kind (`image`, `raw`, `mask`, `number` or `table`), or a `dict` of ports by name for a function that returns a tuple of them. `Image(like="input")` follows that input;
    - **the function itself isn't changed,** so its author can call and test it.
22. **Its descriptor is `tetera-node-api`'s `Descriptor`.** Its backends are `cpu`, and it is never `stateful`: a worker keeps nothing between runs that the host must know of. What `Descriptor::check` refuses, the SDK refuses as the node is declared, in the same words, so its module doesn't import. Its id is two or more lower-case words joined by dots, and its version is a semantic one.
23. **A run checks what `Descriptor::check_inputs` and `check_outputs` check, in their words:**
    - each input's type against its port: "node `a.b`'s input `image` takes an image of 3 channels, not an image of 1 channel of u8";
    - each output's type, from the inputs' types for one that follows an input: "node `a.b`'s output `number` is a scalar, but it gave nothing". This is before its memory is asked for.
24. **A node fails by raising `Error`, with a kind:** `Error.busy("every camera is in use")`. Any other exception is `internal`, with its type's name in the message, and a `TimeoutError` is `timeout`. The host's error answer to `output` fails the run with the host's kind.
25. **A node's time limit, `timeout_s`, is the host's to keep:** past it, the host stops the worker. The worker keeps no limit of its own.

### What P2.11b decides, and what it must know

- **How the SDK reaches the worker.** Tetera's server carried it, and wrote it out for its workers, so that both sides always agreed and an extension's lock didn't pin it. P2.11b puts `src` on `PYTHONPATH`. An extension's environment must have NumPy, which the SDK imports.
- **A virtual environment's `python.exe` is a launcher:** the worker is its child, with another process id. On this machine, killing the launcher ended the worker, and the launcher ended with the worker's exit code.
  - The host assigns a process to its job straight after the spawn (P2.08), and the launcher may start the interpreter before then. A process started before the assignment isn't in the job.
  - The worker starts no process of its own, and imports an extension's module long after its start. A program a node starts is started from the interpreter.
  - So P2.11b's tests should see P2.08's job end the launcher, the interpreter, and a program a node starts. P2.11b decides whether to close the window, by making the worker in the job rather than assigning it after.
- **The log may mix encodings:** the worker's own lines are UTF-8, and a program it starts writes in its own. Read it leniently.
- **Pings,** above: native code that holds Python's lock delays the answer. A node's time limit is the surer stop.
- **Mappings,** above: the worker may keep a mapping's memory until it is told `unmap`, or ends. P2.08 adds two things for this to `tetera-shm`:
  - **`Region::capacity()`,** the mapping's whole length. Sent as the mapping's `length`, it lets one view serve the region for every frame it is taken for. A region's own length works too: the worker maps again when a later frame is longer.
  - **`Ring::gone()`,** the names a ring has let go since it was last asked: replaced by a larger mapping, or given up. The host sends `unmap` for each, so that the section really goes.
- **An output's answer must name the memory the host gave for it,** and the raster it was given for. Otherwise the host refuses it: a worker can't make the host read memory it chose.

### The host's half (P2.11b)

`tetera-ext-python` keeps these, in [P2.11b's notes](../notes/P2.11b.md)' words where they say more.

26. **Each extension's environment is made by uv, once, from its lock,** in the data root's `cache\python\<id>\<digest>`. The digest is the first 16 hexadecimal digits of the SHA-256 of its `pyproject.toml` and `uv.lock`. So a package whose lock changes gets an environment of its own, and one made is never changed.
    - **uv is asked:** `uv sync --frozen --no-dev --no-install-project --no-config --no-progress --color never --link-mode copy --compile-bytecode --python-preference only-system --no-python-downloads`, in the package's folder, with `UV_PROJECT_ENVIRONMENT` naming the folder, and `--offline` when `[python] offline` says. Nothing goes into the system's Python, and uv never fetches one.
    - **uv runs in a job of its own,** its output in the log. Past `[python] environment_s`, 600 s by default, it is ended. An error names how it ended and its last lines.
    - **One maker at a time** for each extension, by a lock file, `making.lock` beside its environments. A record, `tetera-environment.json`, written last, says an environment was made whole. One without it is made again, from nothing.
    - **uv is found** as `[python] uv` names it, else as `TETERA_UV` does, else on the `PATH`, else in `%USERPROFILE%\.local\bin`. A setting that names no file is an error: it is never looked for elsewhere.
27. **The worker is the environment's interpreter, not its launcher.** The host starts `pyvenv.cfg`'s `home\python.exe`, with `__PYVENV_LAUNCHER__` naming the environment's `Scripts\python.exe`. The interpreter then takes the environment as its own, as it does when the launcher starts it: its `sys.prefix`, its `sys.executable` and its `site-packages`. It clears the variable for the programs it starts. So the process the host puts in the job straight after the spawn is the one that runs Python: the window that the launcher left (above) is closed, as the interpreter starts nothing before a node does.
    - **Its environment variables:** every one whose name begins with `PYTHON`, and `VIRTUAL_ENV`, removed; then `PYTHONPATH` the SDK's folder, and `PYTHONNOUSERSITE`, `PYTHONDONTWRITEBYTECODE` and `PYTHONUNBUFFERED` set.
28. **Each worker has a job of its own:** P2.08's `Job`, which ends its processes as it closes. Ending a worker for its time ends what its nodes started too, and a server that is killed leaves nothing, as the system closes its handles.
29. **The host carries the SDK:** `tetera-ext-python` holds the files of `python/tetera_ext/src/tetera_ext`, and writes them once into `cache\python\sdk\<digest>\tetera_ext`, named for what they hold. That folder goes on `PYTHONPATH`. A `hello` that names another protocol, another SDK or another module is refused, and the worker ended.
30. **A worker's start and each run have a time limit, on the clock:** its start, to the answer to `describe`, `[python] start_s`, 120 s; a run, its node's `timeout_s`, else `[python] run_s`, 120 s. Past it, the host ends the worker's job, and the step fails with `timeout`.
31. **A worker that dies or is ended is started again, after a pause:**
    - **the step it was running fails** with `internal`, saying how the worker ended, and the last lines of its log;
    - **its steps fail at once meanwhile,** saying when it starts again;
    - **the pause** is `[python] restart_s`, 1 s, doubled at each failure in a row, up to `[python] restart_most_s`, 60 s. A run the worker answers, done or with the node's error, ends the row;
    - **it starts again at the first run after the pause,** and must describe the nodes it described as it was loaded, or it fails again.
32. **One question at a time:** the runs of one extension's nodes wait for each other, as its worker runs one at a time.
33. **A worker stops once its module and its nodes have dropped,** as the server's registries do when it stops. Its standard input is closed and its job ended, and the host waits until it has ended. A run in progress isn't stopped before its limit: `Context::cancelled()` is asked before each run.
34. **A module is refused** (`invalid_argument`) if it doesn't import, in its `hello`'s words, or if it describes a node the host won't take: one that `Descriptor::check` refuses, one that runs other than on the CPU alone, one that is stateful, one named twice, or one with a limit that isn't above 0. One whose worker ends or breaks as it starts fails (`internal`), and one that takes longer than its limit, `timeout`.
35. **The host checks a step's parameters as it is prepared,** against the node's schema, at the parameter that won't do, and the worker checks them again at each run. The host sends no `check`. **`Module::check(&provides)`** compares the nodes its worker described with its manifest's `provides`, as `Library::check` does (ADR-0029, rule 9), and P2.09's host calls it before the registrar installs the module.

### Workflows, panels and card types (P2.12b)

`tetera-ext-python` keeps these too, in [P2.12b's notes](../notes/P2.12b.md)' words where they say more. They add messages and fields to version 1 of the protocol (rule 16).

36. **`describe` names a module's workflows, panels and card types,** beside its nodes, as serde writes `tetera-workflow-api`'s `WorkflowDescriptor`, `tetera-ext-api`'s `PanelEntry` and `tetera-data-api`'s `CardType`: `"workflows": [{"descriptor": …}]`, `"panels": […]`, `"card_types": […]`. A list left out is none.
    - **The host checks each as its registries check their own,** and refuses the module (`invalid_argument`) for one it won't take, in their words: a workflow as `workflow::check` does, its descriptor and its settings, their schema made again with `SettingsSchema::new`, as serde doesn't check it; a panel with `PanelEntry::check`; a card type with `CardType::check`. One named twice is refused.
    - **A Python workflow's settings are at version 1,** with no migrations, until the SDK can write them.
    - **`Module::check(&provides)` compares them with the manifest's `provides`,** as it compares the nodes (rule 35).
37. **In Python, a workflow is a function,** declared with `@workflow(id, name, blurb, *, category, lock="exclusive", panel=None)`:
    - **its id** is a lower-case letter, then lower-case letters, digits and `_`, at most 48. It names the workflow's Thing, its jobs and its settings;
    - **its first parameter is the instrument,** an `Instrument`;
    - **its settings are its keyword-only parameters,** each with a default, as a node's parameters are (rule 21). The app shows them in its panel, and the host keeps those set last;
    - **it returns what its caller gets back,** anything JSON holds, or an `Outcome(summary, output)`, which says what it did too. A run that returns another value says "`<name>` finished";
    - **its panel** is a list of `tetera-ui-api`'s panel elements; without one, it is an element for each setting, then a button that runs it.

    `panel(id, title, *, place, thing, elements)` declares a panel, and `card_type(name, title, *, icon, kinds, workflow=None, fields=(), actions=(), downloads=(), viewer="frames")` a card type. What the host's checks refuse, the SDK refuses as they are declared, in the same words, so the module doesn't import.
38. **Each run has a worker of its own,** started for it as the module's is (rules 27 to 30), and ended with it, with whatever it started. It must describe the workflow as the module's worker did as the module was loaded, or the run fails (`internal`). The module's own worker stays free for the nodes, so that a run's frame can go through a recipe of the same extension's nodes. The host asks it `work`, with the run's settings, which the host has checked against the workflow's schema, with the defaults of those left out; the worker checks them again.
    - **It answers `done`** with `{"summary", "output"}`, or `error`: the exception's kind, as a node's is (rule 24). The traceback of one that fails goes to the worker's log, and so to the server's.
    - **`Cancelled`, raised and not caught, answers `cancelled`.** Raised when the run wasn't cancelled, the job fails: "`<id>` says it was cancelled, and it wasn't".
39. **While it works, the worker asks `instrument`,** with a `call`, and the call's own fields; it waits for each answer, and rule 15 holds:

    | `call` | Fields | The host answers `done` with |
    |---|---|---|
    | `state` | none | `{"position", "travel", "camera", "lights", "objective"}`: where the stage is, `{x, y, z}` in µm; how far it goes, `{x: [least, most], y, z}`, `null` for an axis it hasn't; the camera, `{exposure_ms, gain, streaming}`; each light, `{channel, on, level}`; the objective, `{name, magnification}`. `null` for what the instrument hasn't |
    | `move` | `to`, `{x?, y?, z?}`, µm, an axis left out staying where it is; or `by`, `{x, y, z}` | where the stage is, once it is still |
    | `light` | `channel`; `on?`; `level?`, 0 to 1 | the light, as it is then |
    | `camera` | `exposure_ms?`; `gain?` | the camera, as it is then |
    | `snap` | none | `{"frame", "value", "exposure_ms", "gain", "position"}`: the frame's number, and its samples, a raster's value (rule 17) |
    | `release` | `frame` | `null` |
    | `dataset` | `name`; `kind`, a `DatasetKind`, such as `stack`; `planned?`; `metadata?`, an object | `null` |
    | `add` | `frame`; `name?`; `place?`, `{burst?, plane?: {index, offset_um}, site?: {index, column?, row?}, point?: {index, elapsed_ms}}` | the frame's number in the dataset, from 0 |
    | `finish` | none | `{"id", "frames"}` |
    | `progress` | `message`; `fraction?`; `items?`, `{done, of?}` | `null` |
    | `log` | `message`; `level`, `info` or `warn` | `null` |
    | `sleep` | `seconds` | `null`, once they have passed on the job's clock |
    | `check` | none | `null`, or `cancelled` |

    A call that won't do answers `invalid_argument` saying why; a device the instrument hasn't, `not_found`; a move beyond the stage's travel, `invalid_argument`; a device that fails, `hardware`. The SDK raises an `InstrumentError` with the kind and the words.
40. **The devices are lent only to an extension whose manifest names the `instrument` permission:** without it, `state`, `move`, `light`, `camera` and `snap` answer `invalid_argument`, "the instrument isn't lent: the manifest doesn't name the `instrument` permission". The rest are the run's own. The host gives a module its manifest's permissions as it loads it, beside its check: `Loader::module` is given them, as `Loader::library` is, and calls `Module::permit`. A module not given a permission doesn't have it, and a run reads them as it starts. The orchestrator decided this seam on 2026-12-25, in P0.01's notes, "P2.12's and P2.12b's rows": the `Loader`'s change is P2.12b's, and a library's call, `Library::permit`, P2.12's.
41. **Once the job is cancelled, every call but `release` answers `cancelled`,** with the job's reason, and the run is told. The SDK raises `Cancelled`, a `BaseException`, so that an `except Exception` doesn't catch it. A move under way when the cancel comes is halted, and waited for. A run told of its cancel that then ends well counts as cancelled.
    - **A run still going `[python] grace_s` after the cancel,** 10 s on the clock by default, is stopped, its worker ended: "`<id>` was cancelled, and was stopped: it still ran 10 s later".
    - **A run cancelled while its worker starts** is stopped at once, as none of the workflow's own code has run.
42. **A frame is lent in a mapping of its own,** made for it and never used again, so that what a workflow keeps of its samples stays as it was after it is released. The host keeps a copy of the frame, out of the camera's pool, and what the instrument was as it was taken, until it is released or the run ends. At most 8 frames are lent at once: a 9th `snap` answers `busy`. The SDK releases a frame as it goes, as `release()` is called or its `with` ends, telling the host at the next call.
    - **A camera that streams, for the preview,** gives its stream's next frame; one that doesn't exposes one.
43. **A dataset is said by `dataset`, begun by its first `add`,** with that frame's shape, and its pixel size from the objective, and ended by `finish`. One the run leaves open is finished if the run succeeds, and abandoned, kept incomplete with the run's error as its reason, if it fails. Each is the job's, as a Rust workflow's are.
44. **A call that works the instrument takes the instrument lock first:** a move, a light, the camera's settings, or a snap that exposes. A workflow whose run holds it, `lock="exclusive"`, has it at once; one that opts out waits for it, up to 60 s. Reading a streaming camera's next frame takes none.
45. **A run has no time limit,** as a time-lapse may take hours, **and its worker isn't pinged as it runs:** a run that hangs is stopped by cancelling it.
46. **A worker that dies in the middle of a run fails its job** (`internal`): "extension `<ext>`'s worker failed during `<id>`", saying how it ended, and the last lines of its log. The frames it was lent go, its dataset is abandoned, the server goes on, and the next run has a worker of its own.

## Consequences

- **Gains:**
  - a frame reaches Python without a copy, and goes back in one, into the host's memory;
  - a `print`, an `input()` or a program a node starts can't break a message;
  - the host's words for a node that won't do, or an input or output of another type, are the SDK's too, so an author sees them before the host does;
  - P2.11b, P2.12b and P2.13 have the whole protocol here;
  - a workflow that hangs, crashes or is killed fails or is stopped alone: its worker is its run's, and the module's own worker and the server go on.
- **Costs:**
  - one copy of each output, as a node makes its own array;
  - the parameters are checked at each run, as well as by the host;
  - a worker keeps up to 8 mappings' memory between runs;
  - each frame lent to a workflow is two copies: out of the camera's pool, and into its mapping. Each run starts a worker, which takes a second or two;
  - the gate needs uv and Python 3.13, and the network the first time.
- **To watch:**
  - **a node in native code holding Python's lock** answers no ping meanwhile;
  - **a worker could write past its output's samples,** within the mapping. Extensions are trusted code, and the SDK never does;
  - **NumPy's Windows wheel bundles OpenBLAS, GCC's runtime and Microsoft's C++ runtime** (decision 1). A later NumPy may bundle others, so whoever moves the lock on reads its wheel's licence file again.
  - **uv's cache is its user's:** a service that runs as another account has a cache of its own, which `UV_CACHE_DIR` can name (P2.11b's notes).

## Alternatives considered

- **Descriptor 3 with a socket pair, as Tetera had:** on Windows a child has no descriptor 3. The host would pass a handle's number for the worker to open, inherited through the environment's launcher. The standard input and output, taken for the channel at the start, give the same safety from a stray `print`, with nothing to pass.
- **A named pipe:** a name to choose and secure, for what the standard handles already give.
- **`mmap(-1, length, tagname=name)` alone:** it makes a new, empty mapping when the name is gone, so a worker would compute on zeros and say nothing.
- **Frames in the messages:** several copies of 40 MB each way, and messages too long for 16 MiB.
- **MessagePack or CBOR:** a dependency, for messages that carry no frames.
- **Reading on after a message that isn't one:** once a message is cut short or its length is wrong, where the next begins can't be known.
- **The SDK as a wheel in each environment:** each extension would pin its own, and the two sides of the protocol could disagree.
