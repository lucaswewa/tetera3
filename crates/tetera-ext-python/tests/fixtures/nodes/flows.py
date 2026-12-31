"""Workflows for P2.12b's tests: one that takes a stack, one that makes each call once, one that
keeps frames, and some that misbehave: deaf to a cancel, asleep through it, killed, failing,
and saying it was cancelled when it wasn't. With a panel and a card type. And P4.11's: one that
writes a pyramid in parts and reads them back, leaving another open.

A worker that starts while the file `hold` is in the package's folder tells the test on the
port it names, and waits until the file goes, before the module has imported: as one slow to
start would. One that starts while the file `other` is there names its stack otherwise."""

import os
import socket
import threading
import time
from pathlib import Path
from typing import Annotated

from tetera_ext import (
    Between,
    Cancelled,
    Error,
    Instrument,
    InstrumentError,
    Outcome,
    Plane,
    Raw,
    card_type,
    panel,
    workflow,
)

# A port, as a setting: 0 for none.
Port = Annotated[int, Between(0, 65535), "The test's port, to tell it the run is under way."]


def _tell(port: int) -> socket.socket | None:
    """Tells the test listening on `port` that the run is under way, with its worker's ID."""
    if not port:
        return None
    told = socket.create_connection(("127.0.0.1", port))
    told.sendall(f"{os.getpid()}\n".encode())
    return told


_hold = Path("hold")
if _hold.exists():
    _held = _tell(int(_hold.read_text()))
    while _hold.exists():
        time.sleep(0.01)


_name = "Another stack" if Path("other").exists() else "Z-stack"


@workflow("stack", _name, "Takes frames, each a step above the last.", category="scan")
def stack(
    instrument: Instrument,
    *,
    frames: Annotated[int, Between(1, 9), "How many frames."] = 3,
    step_um: Annotated[float, Between(0.1, 100.0), "How far apart, in µm."] = 2.0,
) -> Outcome:
    start = instrument.state().position
    instrument.dataset("Z-stack", "stack", planned=frames, metadata={"step_um": step_um})
    for i in range(frames):
        instrument.move_to(z=start.z + i * step_um)
        with instrument.snap() as frame:
            instrument.add(frame, plane=Plane(i, i * step_um))
        instrument.progress(f"Frame {i + 1}", done=i + 1, of=frames)
    made = instrument.finish()
    instrument.move_to(*start)
    return Outcome(f"Took {made.frames} frames", {"dataset": made.id, "frames": made.frames})


def _state(instrument: Instrument) -> dict:
    """The instrument's state, as JSON holds it."""
    state = instrument.state()
    travel = state.travel
    return {
        "position": None if state.position is None else list(state.position),
        "travel": None if travel is None else [travel.x, travel.y, travel.z],
        "camera": None if state.camera is None else vars(state.camera),
        "lights": [vars(light) for light in state.lights],
        "objective": None if state.objective is None else vars(state.objective),
    }


@workflow("each", "Each call", "Makes each call to the instrument once.", category="capture")
def each(instrument: Instrument, *, channel: str = "transmitted") -> dict:
    seen: dict = {"worker": os.getpid(), "before": _state(instrument)}
    seen["to"] = list(instrument.move_to(x=1_000, y=2_000, z=300))
    seen["by"] = list(instrument.move_by(x=-500))
    seen["light"] = vars(instrument.light(channel, on=True, level=0.25))
    seen["camera"] = vars(instrument.camera(exposure_ms=4))
    instrument.dataset("Each", "capture", planned=1, metadata={"made by": "each"})
    with instrument.snap() as frame:
        raw = isinstance(frame.image, Raw)
        image = frame.image.sites if raw else frame.image
        seen["frame"] = {
            "raw": frame.image.pattern if raw else None,
            "shape": list(image.shape),
            "dtype": str(image.dtype),
            "mean": float(image.mean()),
            "exposure_ms": frame.exposure_ms,
            "position": None if frame.position is None else list(frame.position),
        }
        seen["added"] = instrument.add(frame, name="first")
    seen["made"] = vars(instrument.finish())
    instrument.progress("Halfway", fraction=0.5, done=1, of=2)
    instrument.log("All is well")
    instrument.log("Too dark", warn=True)
    instrument.sleep(0)
    instrument.check()
    seen["after"] = _state(instrument)
    try:
        instrument.light("infrared", on=True)
    except InstrumentError as e:
        seen["refused"] = {"kind": e.kind, "message": e.message}
    return seen


@workflow("frames", "Frames", "Keeps frames, more than it is lent.", category="capture")
def frames(instrument: Instrument) -> dict:
    kept = []
    try:
        while True:
            kept.append(instrument.snap())
    except InstrumentError as e:
        busy = {"kind": e.kind, "message": e.message, "kept": len(kept)}
    kept.pop(0).release()
    kept.append(instrument.snap())
    try:
        instrument.add(kept[0])
    except InstrumentError as e:
        unsaid = {"kind": e.kind, "message": e.message}
    return {"busy": busy, "unsaid": unsaid, "kept": len(kept)}


@workflow("obeys", "Obeys", "Waits for its cancel, which ends it.", category="capture")
def obeys(instrument: Instrument, *, port: Port = 0) -> None:
    told = _tell(port)
    while True:
        instrument.check()
        time.sleep(0.01)
    told.close()


@workflow("deaf", "Deaf", "Goes on after its cancel, as each call raises.", category="capture")
def deaf(instrument: Instrument, *, port: Port = 0) -> None:
    told = _tell(port)
    while True:
        try:
            instrument.check()
        except Cancelled:
            pass
        time.sleep(0.01)
    told.close()


@workflow("sleeps", "Sleeps", "Waits for ever, making no call.", category="capture")
def sleeps(instrument: Instrument, *, port: Port = 0) -> None:
    told = _tell(port)
    threading.Event().wait()
    told.close()


@workflow("blocks", "Blocks", "Writes a frame, then waits for ever.", category="capture")
def blocks(instrument: Instrument, *, port: Port = 0) -> None:
    instrument.dataset("Blocked", "capture")
    with instrument.snap() as frame:
        instrument.add(frame)
    told = _tell(port)
    threading.Event().wait()
    told.close()


@workflow("exits", "Exits", "Ends its worker, with exit code 7.", category="capture")
def exits(instrument: Instrument) -> None:
    instrument.snap()
    os._exit(7)


@workflow("moves", "Moves", "Moves the stage along x.", category="capture")
def moves(
    instrument: Instrument, *, x_um: Annotated[float, Between(0, 100_000)] = 50_000
) -> Outcome:
    at = instrument.move_to(x=x_um)
    return Outcome(f"Moved to x {at.x} µm", list(at))


@workflow("fails", "Fails", "Fails with the kind and words it is given.", category="capture")
def fails(instrument: Instrument, *, kind: str = "hardware", words: str = "the lamp is out"):
    raise Error(kind, words)


@workflow("oops", "Oops", "Raises what isn't an `Error`.", category="capture")
def oops(instrument: Instrument) -> None:
    return 1 / 0


@workflow("fibs", "Fibs", "Says it was cancelled, when it wasn't.", category="capture")
def fibs(instrument: Instrument) -> None:
    raise Cancelled("it was not")


# A pyramid's tiles, written in an order of their own.
_TILES = (
    ("mosaic_files/1/0_0.jpeg", b"tile 1"),
    ("mosaic_files/0/0_0.jpeg", b"top"),
    ("mosaic_files/1/1_0.jpeg", b"tile two"),
)


@workflow(
    "parts",
    "Parts",
    "Writes a pyramid in parts, reads them back, and leaves another open.",
    category="process",
    lock="opt_out",
)
def parts(instrument: Instrument) -> dict:
    seen: dict = {}
    instrument.dataset("Mosaic", "scan")
    with instrument.attach_parts("abandoned.dzi", "pyramid", "application/xml") as abandoned:
        abandoned.part("abandoned_files/0/0_0.jpeg", b"abandoned")
    pyramid = ("mosaic.dzi", "pyramid", "application/xml")
    with instrument.attach_parts(*pyramid, summary="The scan, stitched") as tiles:
        for name, data in _TILES:
            tiles.part(name, data)
        try:
            tiles.part("mosaic_files/1/0_0.JPEG", b"again")
        except InstrumentError as e:
            seen["twice"] = {"kind": e.kind, "message": e.message}
        made = tiles.finish(b"<Image/>")
    seen["made"] = vars(made)
    listed = instrument.parts_of(made.dataset, "MOSAIC.dzi", start=1)
    seen["listed"] = [vars(part) for part in listed]
    top = instrument.read_part(made.dataset, "mosaic.dzi", "Mosaic_Files/0/0_0.JPEG")
    seen["top"] = top.decode()
    try:
        instrument.read_part(made.dataset, "mosaic.dzi", "mosaic_files/9/0_0.jpeg")
    except InstrumentError as e:
        seen["none"] = {"kind": e.kind, "message": e.message}
    # Left open: abandoned as the run ends, and then the dataset finished.
    left = instrument.attach_parts("left.dzi", "pyramid", "application/xml")
    left.part("left_files/0/0_0.jpeg", b"left")
    seen["left"] = left.written
    return seen


panel(
    "fixture.stack",
    "Stack",
    place="view",
    thing="stack",
    elements=[{"kind": "button", "action": "run", "label": "Take a stack"}],
)
card_type("fixture.stack", "Stack", icon="stacks", kinds=["stack"], workflow="stack")
