"""`samples_spiral_scan`: frames along a spiral from where the stage is, into a dataset, and back.

The frames go into a scan's dataset, and the stage back to the middle. Each frame is named for its
point on the spiral, `point 1` the middle, and the dataset keeps the spiral as its plan. Every
point is checked against the stage's travel before anything moves. If the run is cancelled, the
stage stays where it is, and the dataset keeps what was taken, marked incomplete."""

import math
from collections.abc import Iterator
from itertools import islice
from typing import Annotated

from tetera_ext import Between, Error, Instrument, Outcome, Site, workflow

# Its panel: each setting, the spacing with its unit, then the button that runs it.
PANEL = [
    {"kind": "integer", "property": "frames", "label": "Frames", "min": 1, "max": 10_000},
    {
        "kind": "number",
        "property": "spacing_um",
        "label": "Spacing",
        "unit": "µm",
        "min": 0.1,
        "max": 10_000,
    },
    {"kind": "text", "property": "name", "label": "Name"},
    {"kind": "button", "action": "run", "label": "Scan"},
]


@workflow(
    "samples_spiral_scan",
    "Spiral scan",
    "Takes frames along a spiral from where the stage is, into a dataset.",
    category="scan",
    panel=PANEL,
)
def spiral_scan(
    instrument: Instrument,
    *,
    frames: Annotated[int, Between(1, 10_000), "How many frames, the first where it is."] = 10,
    spacing_um: Annotated[
        float, Between(0.1, 10_000.0), "How far apart its turns are, and its frames along it."
    ] = 250.0,
    name: Annotated[str, "The dataset's name, as the Gallery shows it."] = "Spiral scan",
) -> Outcome:
    state = instrument.state()
    centre = state.position
    if centre is None:
        raise Error.invalid_argument("a spiral scan needs a stage")
    travel = state.travel
    points = [(centre.x + x, centre.y + y) for x, y in islice(spiral(spacing_um), frames)]
    for n, (x, y) in enumerate(points, 1):
        if travel is not None and not (within(travel.x, x) and within(travel.y, y)):
            raise Error.invalid_argument(
                f"the spiral leaves the stage's travel at frame {n} of {frames}"
            )
    plan = {"kind": "spiral", "centre": centre._asdict(), "spacing_um": spacing_um}
    instrument.dataset(name, "scan", planned=frames, metadata={"plan": plan})
    for n, (x, y) in enumerate(points):
        instrument.progress(f"Frame {n + 1} of {frames}", done=n, of=frames)
        instrument.move_to(x, y, centre.z)
        with instrument.snap() as frame:
            instrument.add(frame, name=f"point {n + 1}", site=Site(n))
    made = instrument.finish()
    instrument.progress("Back to the middle", done=frames, of=frames)
    instrument.move_to(*centre)
    output = {"dataset": made.id, "frames": made.frames, "spacing_um": spacing_um}
    return Outcome(f"Took {made.frames} frames along a spiral", output)


def within(span: tuple[float, float] | None, value: float) -> bool:
    """Whether `value` is in `span`, from its least to its most, or there is no span to be in."""
    return span is None or span[0] <= value <= span[1]


def spiral(spacing: float) -> Iterator[tuple[float, float]]:
    """The points of an Archimedean spiral, r = bθ, from its middle: its turns `spacing` apart,
    and the points as far apart along it. Their angles come from the spiral's length,
    b/2 (θ√(1 + θ²) + asinh θ), by Newton's method (E. W. Weisstein, "Archimedes' Spiral",
    MathWorld)."""
    angle, n = 0.0, 0
    while True:
        # Over b, the length to point n, and the length's slope.
        length = n * math.tau
        for _ in range(50):
            root = math.hypot(angle, 1.0)
            step = (0.5 * (angle * root + math.asinh(angle)) - length) / root
            angle -= step
            if abs(step) < 1e-12:
                break
        r = spacing / math.tau * angle
        yield r * math.cos(angle), r * math.sin(angle)
        n += 1
