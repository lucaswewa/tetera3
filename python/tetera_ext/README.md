# tetera_ext

Tetera3's Python SDK ([ADR-0030](../../docs/adr/0030-python-extensions-uv-the-worker-and-its-protocol.md)): nodes written in Python, and the worker that runs them for the host. A node is a function:

```python
from typing import Annotated

import numpy as np
from tetera_ext import Between, Image, node

@node("example.threshold", "Keeps the samples above a level, and counts them.")
def threshold(
    image: Image(channels=1, sample="u8"),
    *,
    level: Annotated[int, Between(0, 255), "Samples above it are kept."] = 128,
) -> {"image": Image(like="image"), "kept": float}:
    kept = image > level
    return np.where(kept, image, 0).astype("uint8"), float(kept.sum())
```

- **Its inputs** come first. Each one's hint says what it takes: an `Image`, a `Raw` mosaic, a `Mask`, a `float` (a scalar) or a `dict` (a table). An image's channels, 1, 3 or 4, and its samples, `u8`, `u16` or `f32`, are any where they are left out. `Image(summary="…")`, or `Annotated[float, "…"]`, says what an input is for.
- **An input can't be written,** and is good only during its call: it is the host's memory. Copy what you keep.
- **Its parameters** come after `*`: a `bool`, `int`, `float` or `str`, a choice (`Literal["a", "b"]`), or any of these or nothing (`int | None`). `Between` limits a number, and a text says what it is for. The host is told their JSON Schema, and each is checked before the function is called.
- **Its outputs** are the return hint: one, named for its kind (`image`, `raw`, `mask`, `number` or `table`), or a `dict` of them by name, for a function that returns a tuple in that order. `Image(like="image")` is an image whose channels and samples, where it leaves them out, are that input's.
- **`@node(…, version="1.2.0")`** gives its version, a semantic one; `live=True` says it is quick enough to run on every frame of a stream; `timeout_s=30` gives it a time limit of its own, past which the host stops it.
- **To fail,** raise `Error`, with a kind: `raise Error.invalid_argument("the image is too small to find cells in")`. The kinds are Tetera's own: `invalid_argument`, `not_found`, `busy`, `hardware`, `timeout`, `cancelled` and `internal`. Any other exception is `internal`, and a `TimeoutError` is `timeout`.
- **The function isn't changed,** so it can be called and tested as any other.

| A value | In Python |
|---|---|
| an image | a NumPy array, rows by columns, and by channels if 3 or 4, of `uint8`, `uint16` or `float32` |
| a raw mosaic | `Raw(sites, pattern, significant_bits)`: its sites `uint8` or `uint16`, its pattern `RGGB`, `GRBG`, `GBRG` or `BGGR` |
| a mask | a NumPy array of `uint8`, rows by columns: 0 outside, anything else inside. An output may be `bool` |
| a scalar | a `float` |
| a table | a `dict` of what JSON holds |

## The worker

The host starts a worker for an extension, in the extension's folder, with this package's `src` on its path:

```
python -P -m tetera_ext.worker <module>
```

It imports the module, which declares its nodes, and tells the host it has, or why it hasn't. It then answers the host's questions, in messages on its standard input and output, until the host closes the channel; that ends it, even in the middle of a node. What a node prints goes to its standard error, the worker's log, and what it reads finds nothing. The messages are in [ADR-0030](../../docs/adr/0030-python-extensions-uv-the-worker-and-its-protocol.md).

## Frames

A frame is in a named file mapping that the host makes ([`tetera-shm`](../../crates/tetera-shm/)), which the worker opens by its name and sees as a NumPy array: nothing is copied.

```python
from tetera_ext import shm

frame = shm.array("Local\\tetera-1234-0", 39_923_712, "<u2", (3648, 5472))   # an input: read-only
out = shm.array("Local\\tetera-1234-1", 39_923_712, "<u2", (3648, 5472), writable=True)
out[:] = 4095 - frame
```

- **An input can't be written,** and can't be made writable: it is mapped read-only.
- **The samples** are `uint8`, `<u2` (`uint16`) or `<f4` (`float32`), at an offset, with rows a pitch apart.
- **`shm.MappingError`** says why a mapping can't be mapped: a name that isn't one, a mapping that is gone, or one too small for its array. A name that is gone is never made by asking for it.
- **A worker keeps the last 8 views it used,** one for each mapping and access, as the host uses them again, until the host lets the mapping go.

## How to try it

```powershell
cd python\tetera_ext
uv run --locked pytest
```

uv makes the environment from `uv.lock` the first time, on the system's Python 3.13: NumPy, and pytest for the tests. No version is newer than `pyproject.toml`'s `exclude-newer`. To move them on, set it to two weeks ago and run `uv lock --upgrade`, then check each version as CLAUDE.md says. `cargo xtask gate pr` runs the tests too.

The tests' host is [`tests/fake_host.py`](tests/fake_host.py): it frames messages as the host does, makes mappings for frames, and starts workers as the host will.
