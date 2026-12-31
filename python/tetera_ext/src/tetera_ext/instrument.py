"""The instrument, lent to a workflow for its run (ADR-0030): its stage, camera, lights and
objective, the datasets it writes, and the job it runs as.

- **A call is a question to the host,** which answers it with the instrument's own devices, as
  it would a Rust workflow's. The stage, the camera, the lights and the objective need the
  `instrument` permission in the extension's manifest; saying how far the run has got, logging,
  waiting and releasing a frame don't.
- **A call that is refused, or fails,** raises an `InstrumentError` of the kind the host said:
  `invalid_argument` for a move beyond the stage's travel, `hardware` for a device that failed.
  A workflow that lets it go fails with it.
- **Once the run is cancelled, every call raises `Cancelled`,** which ends the workflow. It isn't
  an `Exception`, so `except Exception` doesn't stop it. A move that is under way when the run
  is cancelled is halted. A workflow that goes on without asking anything is stopped, its
  worker with it, once the host has waited long enough.
- **A frame is lent until it is released:** at the end of its `with`, by `release()`, or once
  nothing refers to it. At most 8 are lent at once. Its samples are read-only, and stay as they
  are after it is released, though it can't be added to a dataset then.
- **A dataset is begun by its first frame,** one at a time: `dataset` says what it will be,
  `add` writes each frame with where the instrument was, and `finish` ends it. One the run
  leaves open is finished if the run succeeds, and kept, incomplete, if it fails.
- **An artifact too large for one call is written in parts,** such as a deep-zoom pyramid's
  tiles (ADR-0047): `attach_parts` begins it, of the dataset, which it begins if no frame has
  yet; each `part` writes one, at most 8 MiB; and `finish` keeps it, whole. One abandoned, or
  left open as the run ends, leaves nothing. `parts_of` and `read_part` read the parts of any
  dataset's.

Positions are in µm, and times in ms.
"""

import base64
import math
import numbers
import weakref
from collections import deque
from dataclasses import dataclass
from typing import Any, NamedTuple

import numpy as np

from . import values
from .errors import Cancelled, Error
from .protocol import HostError
from .values import Asks, Raw

# The most frames lent to a run at once.
MAX_FRAMES = 8

# The kinds of dataset a workflow writes.
KINDS = ("capture", "burst", "stack", "scan", "sequence")

# The kinds of artifact, as the host has them. A thumbnail is attached whole.
ARTIFACT_KINDS = (
    "thumbnail",
    "preview",
    "image",
    "pyramid",
    "volume",
    "table",
    "annotations",
    "report",
    "other",
)

# The most bytes of a part, or of an artifact's own, that cross in one call: 8 MiB.
MAX_PART = 8 << 20


class InstrumentError(Error):
    """A call that the host refused, or that failed: its kind, and why."""


class Position(NamedTuple):
    """A position of the stage, µm. `instrument.move_to(*position)` goes back there."""

    x: float
    y: float
    z: float


@dataclass(frozen=True)
class Travel:
    """How far the stage goes along each axis, its least and its most, µm, or `None` for an axis
    it hasn't. A move beyond it is refused."""

    x: tuple[float, float] | None
    y: tuple[float, float] | None
    z: tuple[float, float] | None


@dataclass(frozen=True)
class Light:
    """A light, as it is."""

    channel: str
    """Its name, such as `transmitted`."""
    on: bool
    level: float
    """How bright, from 0 to 1 of its fullest: kept while it is off."""


@dataclass(frozen=True)
class Camera:
    """The camera, as its frames are taken."""

    exposure_ms: float
    gain: float | None
    """Its gain, if it has one."""
    streaming: bool
    """Whether it streams, for the preview: a frame is then the stream's next."""


@dataclass(frozen=True)
class Objective:
    """An objective."""

    name: str
    magnification: float


@dataclass(frozen=True)
class State:
    """How the instrument is. What it hasn't is none."""

    position: Position | None
    """Where the stage is."""
    travel: Travel | None
    """How far the stage goes."""
    camera: Camera | None
    lights: list[Light]
    objective: Objective | None
    """The objective in the light path, if it is known."""


@dataclass(frozen=True)
class Plane:
    """A frame's plane in a stack: its number, from 0, the lowest first, and its height above
    the stack's centre, µm."""

    index: int
    offset_um: float


@dataclass(frozen=True)
class Site:
    """A frame's site in a scan: its number, from 0, in the order it was visited, and its
    column and row in the scan's grid, if it has one."""

    index: int
    column: int | None = None
    row: int | None = None


@dataclass(frozen=True)
class Point:
    """A frame's point in a sequence: its number, from 0, and the time since the sequence began,
    ms."""

    index: int
    elapsed_ms: float


@dataclass(frozen=True)
class Made:
    """A dataset, finished: its ID, and how many frames it has."""

    id: str
    frames: int


@dataclass(frozen=True)
class Part:
    """A part of an artifact in parts: its name, as `mosaic_files/12/3_4.jpeg`, and how many
    bytes it is."""

    name: str
    bytes: int


@dataclass(frozen=True)
class Parted:
    """An artifact in parts, finished: its ID, its dataset's ID, its name, the folder its parts
    are in, how many parts it has, and their bytes, its own not counted."""

    id: str
    dataset: str
    name: str
    folder: str
    count: int
    bytes: int


class Parts:
    """An artifact being written in parts, a part at a time: kept, whole, once it finishes,
    and nothing of it if it is abandoned. At the end of its `with`, it is abandoned unless it
    finished."""

    name: str
    """Its name, such as `mosaic.dzi`."""
    written: int
    """How many of its parts are written."""

    def __init__(self, instrument: "Instrument", number: int, name: str) -> None:
        self._instrument = instrument
        self._number = number
        self._ended: str | None = None
        self.name = name
        self.written = 0

    @property
    def finished(self) -> bool:
        """Whether it has finished."""
        return self._ended == "finished"

    def part(self, name: str, data: bytes) -> None:
        """Writes part `name`, its bytes `data`, at most 8 MiB. Its name is a path of file
        names, the artifact's folder first, as `mosaic_files/12/3_4.jpeg`, each folder spelled
        as the parts before it spell it. A name is written once, whatever its case."""
        self._writing()
        given = _encoded(data, f"part {name!r}")
        self._instrument._ask("part", parts=self._number, name=name, data=given)
        self.written += 1

    def finish(self, data: bytes) -> Parted:
        """Finishes it, with its own bytes `data`, such as a pyramid's descriptor, at most 8
        MiB: it is kept with its parts, and read as any artifact is."""
        self._writing()
        given = _encoded(data, "the artifact's own bytes")
        answer = self._instrument._ask("finish_parts", parts=self._number, data=given)
        self._ended = "finished"
        return Parted(**answer)

    def abandon(self) -> None:
        """Abandons it: nothing of it is kept. Once it has finished or been abandoned, this does
        nothing."""
        if self._ended is None:
            self._ended = "been abandoned"
            self._instrument._ask("abandon_parts", parts=self._number)

    def _writing(self) -> None:
        if self._ended is not None:
            raise ValueError(f"artifact {self.name!r} has {self._ended}: it takes no more")

    def __enter__(self) -> "Parts":
        return self

    def __exit__(self, kind: type[BaseException] | None, *_: object) -> None:
        if kind is None:
            self.abandon()
            return
        # What ends the `with` is raised: the host abandons the artifact all the same, at the
        # latest as the run ends.
        try:
            self.abandon()
        except (Error, Cancelled):
            pass


class Frame:
    """A frame the camera took, lent by the host."""

    image: np.ndarray | Raw
    """Its samples: a `Raw` mosaic, or an image of rows by columns, with a third axis for 3 or 4
    channels. They are read-only."""
    exposure_ms: float
    gain: float | None
    position: Position | None
    """Where the stage was, if there is a stage."""

    def __init__(self, instrument: "Instrument", answer: dict[str, Any]) -> None:
        self._number = answer["frame"]
        self._instrument = instrument
        # Only noted when the frame goes, which may be in the middle of another call: the next
        # call tells the host.
        self._free = weakref.finalize(self, instrument._dropped.append, self._number)
        self._free.atexit = False
        # Its own view of its mapping, which stays mapped while the samples are held.
        self.image, _ = values.read(answer["value"])
        self.exposure_ms = answer["exposure_ms"]
        self.gain = answer.get("gain")
        self.position = _position(answer.get("position"))

    @property
    def released(self) -> bool:
        """Whether it has been released."""
        return not self._free.alive

    def release(self) -> None:
        """Releases it, now. A frame released can't be added to a dataset."""
        if self._free.alive:
            self._free()
            self._instrument._release_dropped()

    def __enter__(self) -> "Frame":
        return self

    def __exit__(self, *_: object) -> None:
        self.release()


class Instrument:
    """The instrument, during a workflow's run."""

    def __init__(self, host: Asks) -> None:
        self._host = host
        # The numbers of the frames that went, and that the host isn't told of yet.
        self._dropped: deque[int] = deque()

    def _call(self, call: str, **fields: Any) -> Any:
        """The host's answer to call `call`: `Cancelled` once the run is cancelled, and an
        `InstrumentError` if the host refused it."""
        asked = {name: value for name, value in fields.items() if value is not None}
        try:
            return self._host.ask("instrument", call=call, **asked)
        except HostError as e:
            if e.kind == "cancelled":
                raise Cancelled(e.message) from None
            raise InstrumentError(e.kind, e.message) from None

    def _release_dropped(self) -> None:
        while self._dropped:
            self._call("release", frame=self._dropped.popleft())

    def _ask(self, call: str, **fields: Any) -> Any:
        self._release_dropped()
        return self._call(call, **fields)

    def state(self) -> State:
        """How it is: where the stage is and how far it goes, the camera, the lights, and the
        objective."""
        answer = self._ask("state")
        travel = answer.get("travel")
        camera = answer.get("camera")
        objective = answer.get("objective")
        return State(
            position=_position(answer.get("position")),
            travel=None if travel is None else Travel(**{a: _span(travel.get(a)) for a in "xyz"}),
            camera=None if camera is None else Camera(**camera),
            lights=[Light(**light) for light in answer.get("lights", [])],
            objective=None if objective is None else Objective(**objective),
        )

    def move_to(
        self, x: float | None = None, y: float | None = None, z: float | None = None
    ) -> Position:
        """Moves the stage to `x`, `y` and `z`, each where it is if it is left out, and waits
        until it is still: where it is then."""
        to = {axis: _number(v, axis) for axis, v in zip("xyz", (x, y, z)) if v is not None}
        return Position(**self._ask("move", to=to))

    def move_by(self, x: float = 0.0, y: float = 0.0, z: float = 0.0) -> Position:
        """Moves the stage by `x`, `y` and `z`, and waits until it is still: where it is then."""
        by = {axis: _number(v, axis) for axis, v in zip("xyz", (x, y, z))}
        return Position(**self._ask("move", by=by))

    def light(self, channel: str, *, on: bool | None = None, level: float | None = None) -> Light:
        """Turns light `channel` on or off, or sets its level, from 0 to 1: as it is then. What
        is left out stays as it is."""
        if on is not None and not isinstance(on, bool | np.bool_):
            raise TypeError(f"whether a light is on is True or False, not {on!r}")
        answer = self._ask(
            "light",
            channel=channel,
            on=None if on is None else bool(on),
            level=None if level is None else _number(level, "level"),
        )
        return Light(**answer)

    def camera(self, *, exposure_ms: float | None = None, gain: float | None = None) -> Camera:
        """Sets the camera's exposure and gain, as the camera rounds them: as it is then. What is
        left out stays as it is. It stays so after the run."""
        answer = self._ask(
            "camera",
            exposure_ms=None if exposure_ms is None else _number(exposure_ms, "exposure_ms"),
            gain=None if gain is None else _number(gain, "gain"),
        )
        return Camera(**answer)

    def snap(self) -> Frame:
        """Takes a frame, as the camera is set: the stream's next, if it streams for the
        preview. It is lent until it is released."""
        return Frame(self, self._ask("snap"))

    def dataset(
        self, name: str, kind: str, *, planned: int | None = None, metadata: Any = None
    ) -> None:
        """Says what the run's next dataset is: its name, as the Gallery shows it; its kind,
        `capture`, `burst`, `stack`, `scan` or `sequence`; the frames it is planned to hold,
        if that is known; and anything else to keep with it, such as a scan's plan. Its first
        frame begins it. There is one at a time."""
        if kind not in KINDS:
            raise ValueError(f"a dataset's kind is one of {', '.join(KINDS)}, not {kind!r}")
        if planned is not None and (
            isinstance(planned, bool) or not isinstance(planned, numbers.Integral)
        ):
            raise TypeError(f"the frames planned are a whole number, not {planned!r}")
        self._ask(
            "dataset",
            name=name,
            kind=kind,
            planned=None if planned is None else int(planned),
            metadata=None if metadata is None else values.jsonable(metadata, "the metadata"),
        )

    def add(
        self,
        frame: Frame,
        *,
        name: str | None = None,
        burst: int | None = None,
        plane: Plane | None = None,
        site: Site | None = None,
        point: Point | None = None,
    ) -> int:
        """Writes `frame` to the dataset, with where the instrument was: its number in the
        dataset, from 0. `name` names it, such as a scan's site; `burst`, `plane`, `site` and
        `point` are its place in a burst, a stack, a scan or a sequence, as its dataset's kind
        needs."""
        if not isinstance(frame, Frame):
            raise TypeError(f"only a frame the camera took is added, not {frame!r}")
        place: dict[str, Any] = {}
        if burst is not None:
            place["burst"] = _whole(burst, "burst")
        if plane is not None:
            place["plane"] = {
                "index": _whole(plane.index, "a plane's index"),
                "offset_um": _number(plane.offset_um, "a plane's offset_um"),
            }
        if site is not None:
            place["site"] = {
                "index": _whole(site.index, "a site's index"),
                **{
                    axis: _whole(n, f"a site's {axis}")
                    for axis, n in (("column", site.column), ("row", site.row))
                    if n is not None
                },
            }
        if point is not None:
            place["point"] = {
                "index": _whole(point.index, "a point's index"),
                "elapsed_ms": _number(point.elapsed_ms, "a point's elapsed_ms"),
            }
        return self._ask("add", frame=frame._number, name=name, place=place or None)

    def finish(self) -> Made:
        """Finishes the dataset: its ID, and how many frames it has. An artifact of it in
        parts finishes, or is abandoned, first."""
        return Made(**self._ask("finish"))

    def attach_parts(
        self,
        name: str,
        kind: str,
        media_type: str,
        *,
        summary: str | None = None,
        frame: int | None = None,
    ) -> Parts:
        """Begins artifact `name` of the dataset, to write in parts: its kind, such as
        `pyramid`; its media type, such as `application/xml`; what it is, in a sentence; and the
        frame it is of, if it is of one, by its number in the dataset. If no frame has begun the
        dataset, this begins it, as `dataset` said it, and it then holds no frames."""
        if kind not in ARTIFACT_KINDS:
            raise ValueError(
                f"an artifact's kind is one of {', '.join(ARTIFACT_KINDS)}, not {kind!r}"
            )
        answer = self._ask(
            "attach_parts",
            name=name,
            kind=kind,
            media_type=media_type,
            summary=summary,
            frame=None if frame is None else _whole(frame, "frame"),
        )
        return Parts(self, answer["parts"], name)

    def parts_of(
        self, dataset: str, artifact: str, *, start: int = 0, count: int | None = None
    ) -> list[Part]:
        """The parts of artifact `artifact` of dataset `dataset`, by its ID, in the order they
        were written: from the `start`th, at most `count` of them, and at most 10,000 at a
        time."""
        fields: dict[str, Any] = {
            "dataset": dataset,
            "artifact": artifact,
            "from": _whole(start, "start"),
        }
        if count is not None:
            fields["count"] = _whole(count, "count")
        return [Part(**part) for part in self._ask("parts_of", **fields)]

    def read_part(self, dataset: str, artifact: str, name: str) -> bytes:
        """Part `name` of artifact `artifact` of dataset `dataset`, by its ID: its bytes, at
        most 8 MiB."""
        answer = self._ask("read_part", dataset=dataset, artifact=artifact, name=name)
        return base64.b64decode(answer["data"], validate=True)

    def progress(
        self,
        message: str,
        *,
        fraction: float | None = None,
        done: int | None = None,
        of: int | None = None,
    ) -> None:
        """Says how far the run has got: what it is doing, and how far, from 0 to 1, or as
        `done` items of `of`."""
        items = None
        if done is not None:
            items = {"done": _whole(done, "done")}
            if of is not None:
                items["of"] = _whole(of, "of")
        self._ask(
            "progress",
            message=message,
            fraction=None if fraction is None else _number(fraction, "fraction"),
            items=items,
        )

    def log(self, message: str, *, warn: bool = False) -> None:
        """Logs `message` with the job, as a warning if `warn`."""
        self._ask("log", message=message, level="warn" if warn else "info")

    def sleep(self, seconds: float) -> None:
        """Waits `seconds` on the host's clock, unless the run is cancelled first."""
        self._ask("sleep", seconds=_number(seconds, "seconds"))

    def check(self) -> None:
        """Raises `Cancelled` if the run is cancelled: for a workflow that computes for long
        between calls."""
        self._ask("check")


def _position(given: dict[str, float] | None) -> Position | None:
    """A position the host gave, if it gave one."""
    return None if given is None else Position(given["x"], given["y"], given["z"])


def _span(given: list[float] | None) -> tuple[float, float] | None:
    """An axis's travel the host gave, if the stage has the axis."""
    return None if given is None else (given[0], given[1])


def _number(given: Any, what: str) -> float:
    """`given`, a finite number, as Python's: NumPy's aren't all JSON's."""
    if isinstance(given, bool | np.bool_) or not isinstance(given, numbers.Real):
        raise TypeError(f"{what} is a number, not {given!r}")
    n = float(given)
    if not math.isfinite(n):
        raise ValueError(f"{what} is a finite number, not {n}")
    return n


def _encoded(data: Any, what: str) -> str:
    """`data`, bytes of at most `MAX_PART`, in base64."""
    if not isinstance(data, bytes | bytearray | memoryview):
        raise TypeError(
            f"{what} is bytes, not {type(data).__name__}: an array gives its own by tobytes()"
        )
    given = bytes(data)
    if len(given) > MAX_PART:
        raise ValueError(
            f"{what} is {len(given)} bytes, and a call gives at most {MAX_PART}: 8 MiB"
        )
    return base64.b64encode(given).decode("ascii")


def _whole(given: Any, what: str) -> int:
    """`given`, a whole number of 0 or more, as Python's."""
    if isinstance(given, bool | np.bool_) or not isinstance(given, numbers.Integral):
        raise TypeError(f"{what} is a whole number, not {given!r}")
    if given < 0:
        raise ValueError(f"{what} is 0 or more, not {given}")
    return int(given)
