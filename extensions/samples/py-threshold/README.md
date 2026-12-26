# py-threshold

An extension of Tetera3, in Python: the extension `org.tetera.samples.threshold`, with one node, `samples.threshold`. It keeps an image's samples above a level, a fraction of its brightest sample, makes the rest 0, and counts the ones kept. It takes any image, and is quick, so it may run in the live view.

| File | What it is |
|---|---|
| `manifest.toml` | What the server needs to know of it: its ID, its version, and what it provides |
| `ext_threshold.py` | The node, a function |
| `tests/` | Its tests, which run without the server |
| `pyproject.toml`, `uv.lock` | Its libraries, NumPy alone, at exact versions; pytest for the tests. The server brings `tetera_ext` itself |

Test it, in this folder:

```powershell
uv run pytest
```

After a change to `pyproject.toml`:

```powershell
uv lock
```

Pack it, in the workspace's folder: the kit checks its lock with uv, and packs every file here but its tests into `dist\org.tetera.samples.threshold-0.1.0.tetx`.

```powershell
cargo run -p tetera-kit -- pack extensions\samples\py-threshold
```

Install the package from the app's Settings › Extensions, or with `POST /api/v1/extensions/packages`; the server loads it at its next start, and its node is then one the live view can run. The guide, `docs/extensions/README.md`, says more.
