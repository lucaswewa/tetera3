# py-spiral-scan

An extension of Tetera3, in Python: the extension `org.tetera.samples.spiral-scan`, with one workflow, `samples_spiral_scan`. It takes frames along a spiral from where the stage is, into a scan's dataset, and goes back to the middle. Its manifest names the `instrument` permission, so that the workflow may drive the stage and the camera.

| Setting | What it is |
|---|---|
| `frames` | How many frames, from 1 to 10,000: 10 by default, the first where the stage is |
| `spacing_um` | How far apart the spiral's turns are, and its frames along it, in µm: 250 by default |
| `name` | The dataset's name, as the Gallery shows it |

Each frame is named for its point, `point 1` from the middle out, and the dataset keeps the spiral as its plan. Every point is checked against the stage's travel before anything moves. If the run is cancelled, the stage stays where it is, and the dataset keeps what was taken, marked incomplete.

| File | What it is |
|---|---|
| `manifest.toml` | What the server needs to know of it: its ID, its version, what it provides and the permissions it asks for |
| `ext_spiral_scan.py` | The workflow, a function, and its panel |
| `tests/` | Its tests, which run without the server, on an instrument of their own |
| `pyproject.toml`, `uv.lock` | Its libraries, NumPy alone, at exact versions; pytest for the tests. The server brings `tetera_ext` itself |

Test it, in this folder:

```powershell
uv run pytest
```

After a change to `pyproject.toml`:

```powershell
uv lock
```

Pack it, in the workspace's folder: the kit checks its lock with uv, and packs every file here but its tests into `dist\org.tetera.samples.spiral-scan-0.1.0.tetx`.

```powershell
cargo run -p tetera-kit -- pack extensions\samples\py-spiral-scan
```

Install the package from the app's Settings › Extensions, or with `POST /api/v1/extensions/packages`; the server loads it at its next start, and the workflow is then a Thing, `/api/v1/samples_spiral_scan`, which the app shows with its panel. The guide, `docs/extensions/README.md`, says more.
