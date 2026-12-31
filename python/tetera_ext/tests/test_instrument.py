"""The instrument's calls: what each one asks of the host, how its answer is read, and when a frame
is released. The host here is the fake host's bench, asked directly."""

import base64
import gc

import numpy as np
import pytest
from fake_host import Bench, Memory

from tetera_ext import (
    Cancelled,
    InstrumentError,
    Made,
    Part,
    Parted,
    Plane,
    Point,
    Position,
    Raw,
    Site,
)
from tetera_ext.instrument import MAX_PART, Camera, Instrument, Light, State, Travel


@pytest.fixture
def bench():
    memory = Memory()
    made = Bench(memory)
    yield made
    made.close()
    memory.close()


@pytest.fixture
def instrument(bench):
    return Instrument(bench)


def released(bench: Bench) -> list[int]:
    """The frames released so far, in order."""
    return [asked["frame"] for asked in bench.asked if asked["call"] == "release"]


def test_each_call_and_its_answer(bench, instrument):
    state = instrument.state()
    assert state == State(
        position=Position(1.0, 2.0, 3.0),
        travel=Travel((0.0, 100.0), (0.0, 100.0), (-50.0, 50.0)),
        camera=Camera(10.0, 1.0, False),
        lights=[Light("transmitted", True, 0.5)],
        objective=None,
    )
    # NumPy's numbers go as plain ones, and what is left out isn't sent.
    assert instrument.move_to(x=np.float32(40), z=-1) == Position(40.0, 2.0, -1.0)
    assert instrument.move_by(y=np.int64(5)) == Position(40.0, 7.0, -1.0)
    assert instrument.move_to(*state.position) == state.position
    assert instrument.light("transmitted", on=np.bool_(False)) == Light("transmitted", False, 0.5)
    instrument.light("transmitted", level=1)
    assert instrument.camera(exposure_ms=np.float32(4)) == Camera(4.0, 1.0, False)
    instrument.camera(gain=2)
    instrument.dataset("Stack", "stack", planned=np.int64(2), metadata={"step": np.float64(2)})
    frame = instrument.snap()
    assert instrument.add(frame, plane=Plane(0, -1.0)) == 0
    assert instrument.add(frame, name="A1", plane=Plane(np.int64(1), np.float32(1))) == 1
    assert instrument.finish() == Made("d-1", 2)
    instrument.progress("Halfway", fraction=0.5, done=1, of=2)
    instrument.progress("Going")
    instrument.log("Moved")
    instrument.log("Too dark", warn=True)
    instrument.sleep(np.float64(1.5))
    instrument.check()
    assert bench.asked == [
        {"call": "state"},
        {"call": "move", "to": {"x": 40.0, "z": -1.0}},
        {"call": "move", "by": {"x": 0.0, "y": 5.0, "z": 0.0}},
        {"call": "move", "to": {"x": 1.0, "y": 2.0, "z": 3.0}},
        {"call": "light", "channel": "transmitted", "on": False},
        {"call": "light", "channel": "transmitted", "level": 1.0},
        {"call": "camera", "exposure_ms": 4.0},
        {"call": "camera", "gain": 2.0},
        {
            "call": "dataset",
            "name": "Stack",
            "kind": "stack",
            "planned": 2,
            "metadata": {"step": 2.0},
        },
        {"call": "snap"},
        {"call": "add", "frame": 1, "place": {"plane": {"index": 0, "offset_um": -1.0}}},
        {
            "call": "add",
            "frame": 1,
            "name": "A1",
            "place": {"plane": {"index": 1, "offset_um": 1.0}},
        },
        {"call": "finish"},
        {
            "call": "progress",
            "message": "Halfway",
            "fraction": 0.5,
            "items": {"done": 1, "of": 2},
        },
        {"call": "progress", "message": "Going"},
        {"call": "log", "message": "Moved", "level": "info"},
        {"call": "log", "message": "Too dark", "level": "warn"},
        {"call": "sleep", "seconds": 1.5},
        {"call": "check"},
    ]
    sent = bench.asked
    assert [type(n) for n in sent[1]["to"].values()] == [float] * 2
    assert type(sent[4]["on"]) is bool
    assert type(sent[8]["planned"]) is int
    assert type(sent[11]["place"]["plane"]["index"]) is int


def test_a_stage_without_an_axis_and_no_stage_at_all(bench, instrument):
    bench.travel = {"x": None, "y": None, "z": [-50.0, 50.0]}
    assert instrument.state().travel == Travel(None, None, (-50.0, 50.0))
    bench.travel, bench.position = None, None
    state = instrument.state()
    assert (state.travel, state.position) == (None, None)


def test_a_frames_place_is_its_burst_plane_site_or_point(bench, instrument):
    frame = instrument.snap()
    instrument.add(frame, burst=3)
    instrument.add(frame, site=Site(4, column=1, row=np.int64(2)))
    instrument.add(frame, site=Site(5))
    instrument.add(frame, point=Point(6, elapsed_ms=250))
    instrument.add(frame, site=Site(7), plane=Plane(2, 0.5))
    places = [asked.get("place") for asked in bench.written]
    assert places == [
        {"burst": 3},
        {"site": {"index": 4, "column": 1, "row": 2}},
        {"site": {"index": 5}},
        {"point": {"index": 6, "elapsed_ms": 250.0}},
        {"plane": {"index": 2, "offset_um": 0.5}, "site": {"index": 7}},
    ]


@pytest.mark.parametrize(
    ("call", "error", "why"),
    [
        (lambda i: i.move_to(x="1"), TypeError, "x is a number, not '1'"),
        (lambda i: i.move_to(x=True), TypeError, "x is a number, not True"),
        (lambda i: i.move_by(z=float("nan")), ValueError, "z is a finite number, not nan"),
        (lambda i: i.light("a", on="yes"), TypeError, "whether a light is on is True or False"),
        (lambda i: i.camera(exposure_ms=float("inf")), ValueError, "a finite number, not inf"),
        (lambda i: i.dataset("d", "result"), ValueError, "a dataset's kind is one of capture"),
        (lambda i: i.dataset("d", "burst", planned=2.5), TypeError, "a whole number, not 2.5"),
        (lambda i: i.add("a frame"), TypeError, "only a frame the camera took is added"),
        (lambda i: i.add(i.snap(), burst=-1), ValueError, "burst is 0 or more, not -1"),
        (lambda i: i.add(i.snap(), plane=Plane(1.5, 0)), TypeError, "a plane's index is a whole"),
        (lambda i: i.progress("p", done=1, of=True), TypeError, "of is a whole number, not True"),
        (lambda i: i.sleep("1"), TypeError, "seconds is a number, not '1'"),
        (lambda i: i.dataset("d", "stack", metadata={1}), Exception, "JSON holds no set"),
        (lambda i: i.attach_parts("a.dzi", "mosaic", "x"), ValueError, "an artifact's kind is"),
        (lambda i: i.attach_parts("a.dzi", "image", "x", frame=-1), ValueError, "frame is 0 or"),
        (lambda i: i.parts_of("d-1", "a.dzi", start=True), TypeError, "start is a whole number"),
    ],
)
def test_what_wont_do_is_refused_before_it_is_sent(bench, instrument, call, error, why):
    with pytest.raises(error, match=why):
        call(instrument)
    assert [c for c in bench.calls if c != "snap"] == []


def test_an_artifact_in_parts_is_written_a_part_at_a_time_and_read_back(bench, instrument):
    instrument.dataset("Mosaic", "scan")
    pyramid = ("mosaic.dzi", "pyramid", "application/xml")
    with instrument.attach_parts(*pyramid, summary="The scan, stitched", frame=0) as parts:
        parts.part("mosaic_files/0/0_0.jpeg", b"top")
        parts.part("mosaic_files/1/0_0.jpeg", bytearray(b"tile"))
        parts.part("mosaic_files/1/1_0.jpeg", memoryview(b""))
        made = parts.finish(b"<Image/>")
    assert made == Parted("a-1", "d-1", "mosaic.dzi", "mosaic_files", 3, 7)
    assert (parts.written, parts.finished) == (3, True)
    # What each asked: the bytes in base64, and nothing abandoned at the `with`'s end.
    asked = bench.asked
    assert asked[1] == {
        "call": "attach_parts",
        "name": "mosaic.dzi",
        "kind": "pyramid",
        "media_type": "application/xml",
        "summary": "The scan, stitched",
        "frame": 0,
    }
    assert asked[2] == {
        "call": "part",
        "parts": 1,
        "name": "mosaic_files/0/0_0.jpeg",
        "data": base64.b64encode(b"top").decode(),
    }
    assert asked[5] == {"call": "finish_parts", "parts": 1, "data": "PEltYWdlLz4="}
    assert "abandon_parts" not in bench.calls
    # Finished, it takes no more.
    with pytest.raises(ValueError, match="artifact 'mosaic.dzi' has finished: it takes no more"):
        parts.part("mosaic_files/2/0_0.jpeg", b"late")
    # Its parts, read back, of any dataset.
    assert instrument.parts_of(made.dataset, "mosaic.dzi") == [
        Part("mosaic_files/0/0_0.jpeg", 3),
        Part("mosaic_files/1/0_0.jpeg", 4),
        Part("mosaic_files/1/1_0.jpeg", 0),
    ]
    one = instrument.parts_of(made.dataset, "mosaic.dzi", start=np.int64(1), count=1)
    assert one == [Part("mosaic_files/1/0_0.jpeg", 4)]
    assert bench.asked[-1] == {
        "call": "parts_of",
        "dataset": "d-1",
        "artifact": "mosaic.dzi",
        "from": 1,
        "count": 1,
    }
    assert instrument.read_part("d-1", "mosaic.dzi", "mosaic_files/1/0_0.jpeg") == b"tile"
    with pytest.raises(InstrumentError, match="no part 'mosaic_files/9/0_0.jpeg'") as none:
        instrument.read_part("d-1", "mosaic.dzi", "mosaic_files/9/0_0.jpeg")
    assert none.value.kind == "not_found"


def test_an_artifact_in_parts_is_abandoned_at_its_withs_end_unless_it_finished(bench, instrument):
    with instrument.attach_parts("a.dzi", "pyramid", "application/xml") as left:
        left.part("a_files/0/0_0.jpeg", b"a")
    assert bench.asked[-1] == {"call": "abandon_parts", "parts": 1}
    assert not left.finished
    with pytest.raises(ValueError, match="'a.dzi' has been abandoned: it takes no more"):
        left.finish(b"late")
    left.abandon()
    assert bench.calls.count("abandon_parts") == 1, "once"
    # A `with` that ends raising abandons it too, and what it raised goes on.
    with pytest.raises(RuntimeError, match="the stitch went wrong"):
        with instrument.attach_parts("b.dzi", "pyramid", "application/xml"):
            raise RuntimeError("the stitch went wrong")
    assert bench.asked[-1] == {"call": "abandon_parts", "parts": 2}
    # Even once the run is cancelled, which the abandon then raises, unheard.
    with pytest.raises(RuntimeError, match="and then this"):
        with instrument.attach_parts("c.dzi", "pyramid", "application/xml"):
            bench.cancel()
            raise RuntimeError("and then this")
    assert bench.calls[-1] == "abandon_parts"


def test_a_part_that_isnt_bytes_or_is_more_than_8_mib_is_refused_before_it_is_sent(
    bench, instrument
):
    parts = instrument.attach_parts("a.dzi", "pyramid", "application/xml")
    with pytest.raises(TypeError, match="part 'a_files/0.jpeg' is bytes, not str"):
        parts.part("a_files/0.jpeg", "top")
    with pytest.raises(TypeError, match="is bytes, not ndarray: an array gives its own by"):
        parts.part("a_files/0.jpeg", np.zeros(4, dtype="u1"))
    with pytest.raises(ValueError, match=f"is {MAX_PART + 1} bytes, and a call gives at most"):
        parts.part("a_files/0.jpeg", bytes(MAX_PART + 1))
    with pytest.raises(ValueError, match="the artifact's own bytes is 8388609 bytes"):
        parts.finish(bytes(MAX_PART + 1))
    assert bench.calls == ["attach_parts"]
    parts.part("a_files/0.jpeg", bytes(MAX_PART))
    assert (bench.calls, parts.written) == (["attach_parts", "part"], 1)


def test_a_frame_is_its_samples_and_where_and_how_it_was_taken(bench, instrument):
    bench.position = {"x": 5.0, "y": 6.0, "z": 7.0}
    frame = instrument.snap()
    assert isinstance(frame.image, Raw)
    assert (frame.image.pattern, frame.image.significant_bits) == ("RGGB", 12)
    assert frame.image.sites.dtype == np.dtype("<u2")
    assert frame.image.sites.tolist() == [[1] * 4] * 2
    with pytest.raises(ValueError, match="read-only"):
        frame.image.sites[0, 0] = 9
    assert (frame.exposure_ms, frame.gain) == (10.0, 1.0)
    assert frame.position == Position(5.0, 6.0, 7.0)


def test_a_frame_is_released_when_nothing_refers_to_it_and_its_samples_stay(bench, instrument):
    kept = [instrument.snap() for _ in range(3)]
    sites = kept[1].image.sites
    del kept[1]
    gc.collect()
    # It is told at the next call, and before it.
    assert released(bench) == []
    instrument.progress("Halfway")
    assert released(bench) == [2]
    assert bench.calls[-1] == "progress"
    # The host has let its mapping go: what was kept of it is as it was.
    assert 2 not in bench.lent
    assert sites.tolist() == [[2] * 4] * 2
    # A snap releases first too, so that there is room for its frame.
    del kept[0]
    gc.collect()
    instrument.snap()
    assert released(bench) == [2, 1]
    assert bench.calls[-1] == "snap"


def test_a_frame_is_released_once_by_hand_or_at_its_withs_end(bench, instrument):
    with instrument.snap() as one:
        assert released(bench) == []
        assert not one.released
    assert released(bench) == [1]
    assert one.released
    one.release()
    two = instrument.snap()
    two.release()
    assert released(bench) == [1, 2]
    del one, two
    gc.collect()
    instrument.progress("Done")
    assert released(bench) == [1, 2]


def test_a_call_that_fails_raises_its_kind_and_why(bench, instrument):
    bench.answers["move"] = {
        "type": "error",
        "kind": "invalid_argument",
        "message": "x 1000000000 µm is beyond the stage's travel",
    }
    with pytest.raises(InstrumentError, match="^x 1000000000 µm is beyond") as refused:
        instrument.move_to(x=1e9)
    assert refused.value.kind == "invalid_argument"
    # A frame released can't be added: the host says it isn't lent.
    frame = instrument.snap()
    frame.release()
    with pytest.raises(InstrumentError, match="frame 1 isn't lent") as gone:
        instrument.add(frame)
    assert gone.value.kind == "not_found"


def test_cancelled_every_call_says_so_and_except_exception_doesnt_stop_it(bench, instrument):
    frame = instrument.snap()
    bench.cancel()
    reached = []

    def work():
        with frame:
            try:
                instrument.progress("Halfway")
            except Exception:
                reached.append("an except")
            reached.append("the next line")

    with pytest.raises(Cancelled, match="the run was cancelled"):
        work()
    assert reached == []
    # Its frame is released all the same.
    assert released(bench) == [1]
    for call in (instrument.state, instrument.snap, instrument.check):
        with pytest.raises(Cancelled):
            call()
