"""A step's inputs and outputs, between messages and Python (ADR-0030).

- An image is a NumPy array, rows by columns, with a third axis for 3 or 4 channels, of
  `uint8`, `uint16` or `float32`.
- A raw mosaic is a `Raw`: its sites, its pattern and its significant bits.
- A mask is a NumPy array of `uint8`, rows by columns: 0 outside, anything else inside. A node
  may give one of `bool` too.
- A scalar is a `float`, and a table a `dict` of what JSON holds.

An input's samples are the host's memory, read-only, and good only during its call: what a node
keeps of one must be a copy. An output's are copied into memory the host makes for it.
"""

import math
import numbers
from dataclasses import dataclass
from typing import Any, Protocol

import numpy as np

from . import shm
from .errors import Error
from .ports import PortType

# Each sample's name in a message, and its type.
SAMPLES = {"u8": np.dtype("u1"), "u16": np.dtype("<u2"), "f32": np.dtype("<f4")}

# A raw mosaic's first 2 × 2 tile, read across its first row then its second.
PATTERNS = ("RGGB", "GRBG", "GBRG", "BGGR")

# The numbers JSON hasn't, as they are sent.
_TEXTS = {"nan": math.nan, "inf": math.inf, "-inf": -math.inf}

# A raster's size, as the host holds one: a 32-bit number.
_MOST = 0xFFFF_FFFF


@dataclass(frozen=True)
class Raw:
    """A raw Bayer mosaic: one sample a site, behind the colour filter."""

    sites: np.ndarray
    """Its sites, rows by columns: `uint8` or `uint16`."""
    pattern: str
    """Its first 2 × 2 tile: `RGGB`, `GRBG`, `GBRG` or `BGGR`."""
    significant_bits: int
    """How many of each site's low bits carry its value: 1 to 8 of a byte, 1 to 16 of a word."""


class Asks(Protocol):
    """What asks the host for an output's memory: the worker's channel."""

    def ask(self, type: str, **fields: Any) -> Any: ...


@dataclass(frozen=True)
class Layout:
    """What a raster's samples are, and its size, as `tetera-node-api`'s `Raster` says them."""

    kind: str
    """`raw`, `image` or `mask`."""
    width: int
    height: int
    sample: str
    channels: int = 1
    pattern: str | None = None
    significant_bits: int | None = None

    @classmethod
    def of(cls, raster: Any) -> "Layout":
        """The raster a message describes, or why it isn't one."""
        bad = Error.invalid_argument
        if not isinstance(raster, dict) or not isinstance(raster.get("kind"), dict):
            raise bad(f"a raster is described by its kind and size, not {raster!r}")
        about, width, height = raster["kind"], raster.get("width"), raster.get("height")
        for n in (width, height):
            if type(n) is not int or not 1 <= n <= _MOST:
                raise bad(f"a raster needs pixels, not {width!r} × {height!r}")
        match about.get("kind"):
            case "image":
                channels, sample = about.get("channels"), about.get("sample")
                if type(channels) is not int or channels not in (1, 3, 4):
                    raise bad(f"an image has 1, 3 or 4 channels, not {channels!r}")
                if sample not in SAMPLES:
                    raise bad(f"an image's samples are u8, u16 or f32, not {sample!r}")
                return cls("image", width, height, sample, channels)
            case "raw":
                pattern, bits = about.get("pattern"), about.get("significant_bits")
                return cls("raw", width, height, about.get("sample"), 1, pattern, bits).checked()
            case "mask":
                return cls("mask", width, height, "u8")
            case other:
                raise bad(f"a raster is a raw mosaic, an image or a mask, not {other!r}")

    def checked(self) -> "Layout":
        """It, if it is a raw mosaic `tetera-node-api` holds: else why not."""
        bad = Error.invalid_argument
        if self.sample not in ("u8", "u16"):
            raise bad(f"a mosaic's sites are u8 or u16, not {self.sample!r}")
        if self.pattern not in PATTERNS:
            raise bad(f"a mosaic's pattern is one of {', '.join(PATTERNS)}, not {self.pattern!r}")
        most = 8 * SAMPLES[self.sample].itemsize
        bits = self.significant_bits
        if type(bits) is not int or not 1 <= bits <= most:
            raise Error.invalid_argument(
                f"a mosaic of {most}-bit sites has 1 to {most} significant bits, not {bits!r}"
            )
        return self

    def json(self) -> dict[str, Any]:
        """As the host's `Raster` says it."""
        kind: dict[str, Any] = {"kind": self.kind}
        if self.kind == "image":
            kind |= {"channels": self.channels, "sample": self.sample}
        elif self.kind == "raw":
            kind |= {
                "pattern": self.pattern,
                "significant_bits": self.significant_bits,
                "sample": self.sample,
            }
        return {"kind": kind, "width": self.width, "height": self.height}

    @property
    def type(self) -> PortType:
        """The type of a port that carries it."""
        if self.kind == "image":
            return PortType("image", self.channels, self.sample)
        return PortType(self.kind)

    @property
    def dtype(self) -> np.dtype:
        return SAMPLES[self.sample]

    @property
    def shape(self) -> tuple[int, ...]:
        """Its samples' shape, as NumPy's: rows, columns, and channels if there are several."""
        if self.channels == 1:
            return (self.height, self.width)
        return (self.height, self.width, self.channels)

    def strides(self, pitch: int) -> tuple[int, ...]:
        """Its samples' strides, in bytes, its rows `pitch` bytes apart."""
        size = self.dtype.itemsize
        if self.channels == 1:
            return (pitch, size)
        return (pitch, self.channels * size, size)

    @property
    def row_bytes(self) -> int:
        """The bytes of a row's samples, without padding."""
        return self.width * self.channels * self.dtype.itemsize


def read(value: Any, maps: shm.Maps | None = None) -> tuple[Any, PortType]:
    """An input, as Python, and its type. A raster shares the host's memory, read-only."""
    if not isinstance(value, dict):
        raise Error.invalid_argument(f"an input is an object, not {value!r}")
    match value.get("kind"):
        case "scalar":
            return _number(value.get("value")), PortType("scalar")
        case "table":
            table = value.get("value")
            if not isinstance(table, dict):
                raise Error.invalid_argument(f"a table is an object, not {table!r}")
            return table, PortType("table")
        case "raster":
            layout = Layout.of(value.get("raster"))
            samples = _samples(layout, value, writable=False, maps=maps)
            if layout.kind == "raw":
                assert layout.pattern is not None and layout.significant_bits is not None
                return Raw(samples, layout.pattern, layout.significant_bits), layout.type
            return samples, layout.type
        case other:
            raise Error.invalid_argument(f"an input of kind {other!r}")


def write(
    host: Asks,
    index: int,
    made: Any,
    expected: PortType,
    about: str = "the output",
    maps: shm.Maps | None = None,
) -> dict[str, Any]:
    """Output `index`, of type `expected`, as the message says it; `about` names it, in an
    error. A raster's samples are copied into memory asked of the host, once they are known to
    be of its type."""
    if expected.kind == "scalar":
        if not isinstance(made, numbers.Real) or isinstance(made, bool | np.bool_):
            raise Error.internal(f"{about} is a scalar, but it gave {_given(made)}")
        return {"kind": "scalar", "value": _sent(made)}
    if expected.kind == "table":
        if not isinstance(made, dict):
            raise Error.internal(f"{about} is a table, but it gave {_given(made)}")
        return {"kind": "table", "value": _json(made, about, "a table")}
    layout, samples = _raster(made, expected, about)
    memory = host.ask("output", index=index, raster=layout.json())
    if not isinstance(memory, dict):
        raise Error.internal(f"the host gave {memory!r} for {about}'s memory")
    view = _samples(layout, memory, writable=True, maps=maps)
    np.copyto(view, samples)
    return {"kind": "raster", "raster": layout.json(), **_memory(memory)}


def _memory(value: dict[str, Any]) -> dict[str, Any]:
    """Where a raster's samples are: its mapping's name and length, its offset in it, and its
    pitch, the bytes from one row's start to the next's."""
    mapping = value.get("mapping")
    if not isinstance(mapping, dict):
        raise Error.invalid_argument(f"a raster's mapping is its name and length, not {mapping!r}")
    name, length = mapping.get("name"), mapping.get("length")
    offset, pitch = value.get("offset"), value.get("pitch")
    if not isinstance(name, str):
        raise Error.invalid_argument(f"a mapping's name is a text, not {name!r}")
    for what, n, least in (("length", length, 1), ("offset", offset, 0), ("pitch", pitch, 1)):
        if type(n) is not int or n < least:
            raise Error.invalid_argument(f"a raster's {what} is a whole number of bytes, not {n!r}")
    return {"mapping": {"name": name, "length": length}, "offset": offset, "pitch": pitch}


def _samples(
    layout: Layout, value: dict[str, Any], *, writable: bool, maps: shm.Maps | None
) -> np.ndarray:
    """A raster's samples, in the mapping `value` names, sharing its memory."""
    memory = _memory(value)
    pitch = memory["pitch"]
    if pitch < layout.row_bytes:
        raise Error.invalid_argument(
            f"a pitch of {pitch} bytes is shorter than a row of {layout.row_bytes}"
        )
    return shm.array(
        memory["mapping"]["name"],
        memory["mapping"]["length"],
        layout.dtype,
        layout.shape,
        offset=memory["offset"],
        strides=layout.strides(pitch),
        writable=writable,
        maps=maps,
    )


def _raster(made: Any, expected: PortType, about: str) -> tuple[Layout, np.ndarray]:
    """A raster a step made, of type `expected`: its layout and its samples."""
    if expected.kind == "raw":
        if not isinstance(made, Raw):
            raise Error.internal(f"{about} is a raw mosaic, but it gave {_given(made)}")
        sites = np.asarray(made.sites)
        sample = _sample_of(sites)
        if sites.ndim != 2 or sample not in ("u8", "u16"):
            raise Error.internal(
                f"{about}'s sites are u8 or u16 in 2 axes, not {sites.dtype} in {sites.ndim}"
            )
        height, width = _size(sites, about)
        bits = made.significant_bits
        if isinstance(bits, numbers.Integral) and not isinstance(bits, bool | np.bool_):
            bits = int(bits)
        layout = Layout("raw", width, height, sample, 1, made.pattern, bits)
        try:
            return layout.checked(), sites
        except Error as e:
            raise Error.internal(f"{about}: {e.message}") from None
    if expected.kind == "mask":
        mask = np.asarray(made) if isinstance(made, np.ndarray) else None
        if mask is None or mask.ndim != 2 or mask.dtype not in (np.dtype(bool), SAMPLES["u8"]):
            raise Error.internal(f"{about} is a mask, but it gave {_given(made)}")
        height, width = _size(mask, about)
        if mask.dtype == np.dtype(bool):
            mask = np.where(mask, np.uint8(255), np.uint8(0))
        return Layout("mask", width, height, "u8"), mask
    image = _image(made)
    if image is None:
        raise Error.internal(f"{about} is {expected}, but it gave {_given(made)}")
    layout, samples = image
    if not expected.accepts(layout.type):
        raise Error.internal(f"{about} is {expected}, but it gave {layout.type}")
    _size(samples, about)
    return layout, samples


def _image(made: Any) -> tuple[Layout, np.ndarray] | None:
    """`made` as an image's layout and samples, if it is one: 2 axes, or 3 with 1, 3 or 4
    channels, of a sample the pipeline has."""
    if not isinstance(made, np.ndarray):
        return None
    sample = _sample_of(made)
    if sample is None or made.ndim not in (2, 3):
        return None
    if made.ndim == 3 and made.shape[2] == 1:
        made = made[:, :, 0]
    channels = made.shape[2] if made.ndim == 3 else 1
    if channels not in (1, 3, 4):
        return None
    height, width = made.shape[:2]
    return Layout("image", width, height, sample, channels), made


def _sample_of(array: np.ndarray) -> str | None:
    """The pipeline's name for an array's samples, if it has one."""
    return next((name for name, t in SAMPLES.items() if array.dtype == t), None)


def _size(array: np.ndarray, about: str) -> tuple[int, int]:
    """An array's rows and columns, if it has pixels the host can hold."""
    height, width = array.shape[:2]
    if not (1 <= width <= _MOST and 1 <= height <= _MOST):
        raise Error.internal(f"{about} needs pixels, not {width} × {height}")
    return height, width


def _given(made: Any) -> str:
    """What a step gave, in words."""
    if isinstance(made, Raw):
        return "a raw mosaic"
    if isinstance(made, np.ndarray):
        image = _image(made)
        if image is not None:
            return str(image[0].type)
        return f"an array of {made.dtype} in {made.ndim} axes"
    if made is None:
        return "nothing"
    return f"a {type(made).__name__}"


def _number(sent: Any) -> float:
    """A number as it was sent."""
    if isinstance(sent, str):
        if sent not in _TEXTS:
            raise Error.invalid_argument(f"{sent!r} isn't a number")
        return _TEXTS[sent]
    if type(sent) not in (int, float):
        raise Error.invalid_argument(f"a scalar is a number, not {sent!r}")
    return float(sent)


def _sent(number: Any) -> float | str:
    """A number, as it is sent: NaN and the infinities as text, as JSON hasn't them."""
    n = float(number)
    if math.isnan(n):
        return "nan"
    if math.isinf(n):
        return "inf" if n > 0 else "-inf"
    return n


def jsonable(value: Any, about: str) -> Any:
    """`value`, as JSON holds it, NumPy's numbers as Python's: or why JSON can't hold it, `about`
    naming it."""
    return _json(value, about, "JSON")


def _json(value: Any, about: str, what: str) -> Any:
    """`value`, as JSON holds it: NumPy's numbers as Python's. `about` is `what`, such as a
    table, in an error."""
    if value is None or isinstance(value, str | bool):
        return value
    if isinstance(value, np.bool_):
        return bool(value)
    if isinstance(value, numbers.Integral):
        return int(value)
    if isinstance(value, numbers.Real):
        n = float(value)
        if not math.isfinite(n):
            raise Error.internal(f"{about} is {what}, and JSON has no {n}")
        return n
    if isinstance(value, dict):
        for key in value:
            if not isinstance(key, str):
                raise Error.internal(f"{about} is {what}, and its keys are text, not {key!r}")
        return {key: _json(item, about, what) for key, item in value.items()}
    if isinstance(value, list | tuple):
        return [_json(item, about, what) for item in value]
    raise Error.internal(f"{about} is {what}, and JSON holds no {type(value).__name__}")
