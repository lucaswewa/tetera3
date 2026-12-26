"""The workflow, run without the server on an instrument of the test's own, which records what it
is asked; and as the SDK tells the host of it."""

import math
from itertools import islice

import numpy as np
import pytest

from tetera_ext import Error, Made, Outcome, Position
from tetera_ext.instrument import State, Travel
from tetera_ext.workflows import declared

from ext_spiral_scan import spiral, spiral_scan


class Frame:
    """A blank frame, lent until its `with` ends."""

    def __init__(self, position):
        self.image = np.zeros((2, 2), dtype="uint16")
        self.position = position
        self.released = False

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.released = True


class Instrument:
    """An instrument whose stage moves at once, and whose camera's frames are blank: what it was
    asked, in `moves`, `dataset_asked`, `added` and `said`."""

    def __init__(self, position=Position(1000.0, 2000.0, 300.0), span=(0.0, 10_000.0)):
        self.position = position
        self.travel = Travel(x=span, y=span, z=(0.0, 1000.0))
        self.moves = []
        self.dataset_asked = None
        self.added = []
        self.said = []

    def state(self):
        return State(self.position, self.travel, camera=None, lights=[], objective=None)

    def move_to(self, x=None, y=None, z=None):
        at = self.position
        self.position = Position(
            at.x if x is None else x, at.y if y is None else y, at.z if z is None else z
        )
        self.moves.append(self.position)
        return self.position

    def snap(self):
        return Frame(self.position)

    def dataset(self, name, kind, *, planned=None, metadata=None):
        self.dataset_asked = {"name": name, "kind": kind, "planned": planned, "metadata": metadata}

    def add(self, frame, *, name=None, site=None, **place):
        assert not frame.released, "a frame is added while it is lent"
        self.added.append((name, site, frame.position))
        return len(self.added) - 1

    def finish(self):
        return Made("a-dataset", len(self.added))

    def progress(self, message, *, fraction=None, done=None, of=None):
        self.said.append(message)


def test_a_scan_takes_its_frames_along_the_spiral_into_a_dataset_and_goes_back():
    instrument = Instrument()
    middle = instrument.position
    done = spiral_scan(instrument, frames=4, spacing_um=100.0, name="Cells")
    assert done == Outcome(
        "Took 4 frames along a spiral",
        {"dataset": "a-dataset", "frames": 4, "spacing_um": 100.0},
    )
    asked = instrument.dataset_asked
    assert (asked["name"], asked["kind"], asked["planned"]) == ("Cells", "scan", 4)
    assert asked["metadata"]["plan"]["kind"] == "spiral"
    assert [name for name, _, _ in instrument.added] == [f"point {n}" for n in range(1, 5)]
    assert [site.index for _, site, _ in instrument.added] == [0, 1, 2, 3]
    assert instrument.added[0][2] == middle, "the first where the stage was"
    assert instrument.position == middle, "back in the middle"
    assert instrument.said[-1] == "Back to the middle"


def test_the_spirals_points_are_a_spacing_apart_along_it():
    points = list(islice(spiral(50.0), 40))
    assert points[0] == (0.0, 0.0)
    # Straight across, a little less than along it, the most where it curls the most.
    steps = [math.dist(a, b) for a, b in zip(points, points[1:])]
    assert all(step <= 50.0 + 1e-9 for step in steps)
    assert steps[-1] == pytest.approx(50.0, rel=0.01)


def test_a_spiral_past_the_stages_travel_is_refused_before_anything_moves():
    instrument = Instrument(position=Position(1000.0, 1000.0, 300.0), span=(0.0, 1500.0))
    with pytest.raises(Error, match="the spiral leaves the stage's travel at frame"):
        spiral_scan(instrument, frames=50, spacing_um=200.0)
    assert instrument.moves == [] and instrument.dataset_asked is None


def test_its_settings_have_defaults_and_its_panel_their_unit():
    descriptor = declared()["samples_spiral_scan"].descriptor()
    settings = descriptor["settings"]
    assert settings["version"] == 1
    assert settings["defaults"] == {"frames": 10, "spacing_um": 250.0, "name": "Spiral scan"}
    elements = descriptor["panel"]["elements"]
    spacing = next(e for e in elements if e.get("property") == "spacing_um")
    assert spacing["unit"] == "µm"
