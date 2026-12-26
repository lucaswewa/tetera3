"""The worker: it imports an extension's module, says hello, and answers the host. The tests in
this process serve with the fake host at the other end of two pipes; the rest start a worker
process as the host does, and talk to it as the host will."""

import struct
import textwrap
import threading
from typing import Annotated

import numpy as np
import pytest
from fake_host import PATIENCE_S, image, raster_of

from tetera_ext import Between, Error, Image, node, nodes, shm, worker
from tetera_ext.worker import BROKEN, CLOSED, REFUSED, UNIMPORTED


@pytest.fixture
def served(ends):
    """Serves the nodes declared, in a thread, until the host closes; with the maps given."""
    threads = []

    def serve(maps=None):
        thread = threading.Thread(
            target=worker.serve, args=(ends.channel, nodes.declared(), maps), daemon=True
        )
        thread.start()
        threads.append(thread)
        return ends.host

    yield serve
    ends.host_closes()
    for thread in threads:
        thread.join(PATIENCE_S)
        assert not thread.is_alive()


def declare_twice():
    @node("a.twice", "Twice it, and more.")
    def twice(a: float, *, more: Annotated[float, Between(-9, 9)] = 0) -> float:
        return 2 * a + more


def test_the_worker_describes_checks_and_runs_its_nodes(served):
    declare_twice()
    host = served()
    (only,) = host.value("describe")["nodes"]
    assert only["descriptor"]["id"] == "a.twice"
    assert host.value("check", node="a.twice", parameters={}) == {"parameters": {"more": 0}}
    run = {"node": "a.twice", "parameters": {}, "inputs": [{"kind": "scalar", "value": 4}]}
    made = host.value("run", **run)
    assert made["outputs"] == [{"kind": "scalar", "value": 8.0}]
    (more,) = host.value("run", **run | {"parameters": {"more": 1}})["outputs"]
    assert more["value"] == 9.0


def test_a_call_says_how_long_the_node_took_in_milliseconds(served, monkeypatch):
    clock = iter([10.0, 10.25])
    monkeypatch.setattr(worker.time, "perf_counter", lambda: next(clock))
    declare_twice()
    host = served()
    run = {"node": "a.twice", "parameters": {}, "inputs": [{"kind": "scalar", "value": 1}]}
    assert host.value("run", **run)["work_ms"] == 250.0


@pytest.mark.parametrize(
    ("question", "kind", "message", "at"),
    [
        (
            {"type": "check", "node": "a.thrice", "parameters": {}},
            "not_found",
            "there is no node `a.thrice`; there are `a.twice`",
            None,
        ),
        (
            {"type": "check", "node": "a.twice", "parameters": {"less": 1}},
            "invalid_argument",
            "there is no parameter `less`; there are `more`",
            "/less",
        ),
        (
            {"type": "check", "node": "a.twice", "parameters": {"more": 10}},
            "invalid_argument",
            "`more` is between -9 and 9, not 10.0",
            "/more",
        ),
        (
            {"type": "check", "node": "a.twice"},
            "invalid_argument",
            "parameters are named, not None",
            "",
        ),
        (
            {"type": "run", "node": "a.twice", "parameters": {}, "inputs": None},
            "invalid_argument",
            "a run's inputs are a list, not None",
            None,
        ),
        (
            {"type": "run", "node": "a.twice", "parameters": {}, "inputs": []},
            "invalid_argument",
            "node `a.twice` takes 1 inputs, not 0",
            None,
        ),
        (
            {
                "type": "run",
                "node": "a.twice",
                "parameters": {},
                "inputs": [{"kind": "table", "value": {}}],
            },
            "invalid_argument",
            "node `a.twice`'s input `a` takes a scalar, not a table",
            None,
        ),
        (
            {
                "type": "run",
                "node": "a.twice",
                "parameters": {},
                "inputs": [{"kind": "scalar", "value": [1]}],
            },
            "invalid_argument",
            "a scalar is a number, not [1]",
            None,
        ),
        ({"type": "unmap", "mappings": "all"}, "invalid_argument", "a list of names", None),
        ({"type": "dance"}, "invalid_argument", "it answers no `dance`", None),
    ],
)
def test_a_question_that_wont_do_is_answered_with_why_and_its_kind(
    served, question, kind, message, at
):
    declare_twice()
    host = served()
    answer = host.ask(**question)
    assert (answer["type"], answer["kind"]) == ("error", kind)
    assert message in answer["message"]
    assert answer.get("at") == at
    # And the next is served.
    assert host.value("describe")["nodes"]


def declare_failing():
    @node("a.fails", "Fails as it is told to.")
    def fails(*, how: str) -> float:
        match how:
            case "busy":
                raise Error.busy("every camera is in use")
            case "hardware":
                raise Error.hardware("the stage stalled")
            case "value":
                raise ValueError("a bad value")
            case "timeout":
                raise TimeoutError("it took too long")
            case "exit":
                raise SystemExit(4)
            case "nothing":
                return None
            case "two":
                return 1.0, 2.0
        return 1.0


OUTPUT = "node `a.fails`'s output `number`"


@pytest.mark.parametrize(
    ("how", "kind", "message"),
    [
        ("busy", "busy", "every camera is in use"),
        ("hardware", "hardware", "the stage stalled"),
        ("value", "internal", "ValueError: a bad value"),
        ("timeout", "timeout", "TimeoutError: it took too long"),
        ("exit", "internal", "SystemExit: 4"),
        ("nothing", "internal", f"{OUTPUT} is a scalar, but it gave nothing"),
        ("two", "internal", f"{OUTPUT} is a scalar, but it gave a tuple"),
    ],
)
def test_a_nodes_error_is_said_with_its_kind(served, how, kind, message):
    declare_failing()
    host = served()
    answer = host.ask("run", node="a.fails", parameters={"how": how}, inputs=[])
    assert answer["type"] == "error", answer
    assert (answer["kind"], answer["message"]) == (kind, message)
    assert "Traceback" in answer["trace"]
    assert host.value("run", node="a.fails", parameters={"how": "well"}, inputs=[])


def declare_copy():
    @node("a.copy", "Copies it.")
    def copy(image: Image(channels=3)) -> Image(like="image"):
        return image


def test_an_image_comes_in_a_mapping_and_goes_back_in_another(served):
    declare_copy()
    host = served()
    asked = []
    give = host.give
    host.give = lambda message: asked.append(message) or give(message)
    frame = np.arange(2 * 5 * 3, dtype="<u2").reshape(2, 5, 3)
    sent = host.memory.put(frame, raster_of(frame), pitch=48, offset=16)
    (out,) = host.value("run", node="a.copy", parameters={}, inputs=[sent])["outputs"]
    assert [m["raster"] for m in asked] == [image(5, 2, 3, "u16")]
    assert out["raster"] == image(5, 2, 3, "u16")
    assert np.array_equal(host.memory.samples(out), frame)


def test_the_hosts_error_for_an_outputs_memory_fails_the_run_with_its_kind(served):
    declare_copy()
    host = served()
    host.give = lambda message: {"type": "error", "kind": "busy", "message": "no memory left"}
    frame = np.zeros((2, 2, 3), dtype="u1")
    sent = host.memory.put(frame, raster_of(frame))
    answer = host.ask("run", node="a.copy", parameters={}, inputs=[sent])
    assert (answer["kind"], answer["message"]) == ("busy", "no memory left")


def test_an_input_of_another_type_is_refused_in_the_words_the_host_uses(served):
    declare_copy()
    host = served()
    frame = np.zeros((2, 2), dtype="u1")
    sent = host.memory.put(frame, raster_of(frame))
    answer = host.ask("run", node="a.copy", parameters={}, inputs=[sent])
    assert (answer["kind"], answer["message"]) == (
        "invalid_argument",
        "node `a.copy`'s input `image` takes an image of 3 channels, "
        "not an image of 1 channel of u8",
    )


def test_a_mapping_used_again_is_mapped_once_until_the_host_lets_it_go(served, monkeypatch):
    mapped = []
    real = shm._map
    monkeypatch.setattr(shm, "_map", lambda n, *rest: mapped.append(n) or real(n, *rest))
    declare_copy()
    host = served()
    # The host gives each output the same memory, as it may.
    out = None

    def give(message):
        nonlocal out
        out = out or host.memory.output(message)
        return {"type": "done", "value": out}

    host.give = give
    frame = np.arange(12, dtype="u1").reshape(2, 2, 3)
    sent = host.memory.put(frame, raster_of(frame))
    for _ in range(3):
        host.value("run", node="a.copy", parameters={}, inputs=[sent])
    assert mapped == [sent["mapping"]["name"], out["mapping"]["name"]]
    assert host.value("unmap", mappings=[sent["mapping"]["name"]]) is None
    host.value("run", node="a.copy", parameters={}, inputs=[sent])
    assert mapped[2:] == [sent["mapping"]["name"]]


def test_a_mapping_used_again_for_a_longer_frame_is_mapped_again_for_it(served, monkeypatch):
    # A ring (P2.08) writes later frames into a region's mapping, under its name, and a later
    # one may be longer than the first, up to the mapping's whole pages.
    lengths = []
    real = shm._map
    ring = None

    def mapping(name, length, writable):
        if name == ring.name:
            lengths.append(length)
        return real(name, length, writable)

    monkeypatch.setattr(shm, "_map", mapping)
    declare_copy()
    host = served()
    ring = host.memory.mapping(4096)

    def sent(frame):
        raster = raster_of(frame)
        pitch = frame.shape[1] * 3
        host.memory.view(ring, raster, 0, pitch)[...] = frame
        length = pitch * frame.shape[0]
        mapped = {"name": ring.name, "length": length}
        return {"kind": "raster", "raster": raster, "mapping": mapped, "offset": 0, "pitch": pitch}

    small = np.arange(2 * 2 * 3, dtype="u1").reshape(2, 2, 3)
    large = (np.arange(40 * 30 * 3) % 251).astype("u1").reshape(40, 30, 3)
    for frame in (small, large, small):
        (out,) = host.value("run", node="a.copy", parameters={}, inputs=[sent(frame)])["outputs"]
        assert np.array_equal(host.memory.samples(out), frame)
    # Mapped again for the longer frame, and that serves the shorter one after it.
    assert lengths == [small.nbytes, large.nbytes]


def test_a_mapping_lent_as_an_input_then_for_an_output_is_mapped_for_each(served):
    # A ring (P2.08) serves a worker's inputs and outputs alike, so memory lent as an input may
    # be lent for an output the next time, and the other way.
    declare_copy()

    @node("a.scribble", "Writes on its input, if it can.")
    def scribble(image: Image(channels=3)) -> float:
        image.flags.writeable = True
        image[...] = 0
        return 0.0

    host = served()
    frame = np.arange(12, dtype="u1").reshape(2, 2, 3)
    lent = host.memory.put(frame, raster_of(frame))
    host.value("run", node="a.copy", parameters={}, inputs=[lent])
    # For an output, the view kept to read won't do.
    memory = {k: lent[k] for k in ("mapping", "offset", "pitch")}
    host.give = lambda message: {"type": "done", "value": memory}
    turned = np.ascontiguousarray(frame[::-1])
    other = host.memory.put(turned, raster_of(turned))
    (out,) = host.value("run", node="a.copy", parameters={}, inputs=[other])["outputs"]
    assert out["mapping"] == lent["mapping"]
    assert np.array_equal(host.memory.samples(lent), turned)
    # As an input again, the view kept to write isn't lent to a node.
    answer = host.ask("run", node="a.scribble", parameters={}, inputs=[lent])
    assert answer["type"] == "error", answer
    assert answer["kind"] == "internal" and "WRITEABLE" in answer["message"], answer
    assert np.array_equal(host.memory.samples(lent), turned)


# The rest start workers, as the host does.

INVERT = """
    from tetera_ext import Image, node

    @node("example.invert", "Inverts an image of 8-bit samples.")
    def invert(image: Image(sample="u8"), *, top: int = 255) -> Image(like="image"):
        return top - image
"""


def write(folder, name, text):
    (folder / name).write_text(textwrap.dedent(text), encoding="utf-8")


def test_a_node_runs_on_a_frame_in_a_mapping_through_the_host(start, tmp_path):
    write(tmp_path, "invert.py", INVERT)
    worker = start("invert")
    hello = worker.hello()
    assert hello["module"] == "invert" and "failed" not in hello
    assert (hello["id"], hello["protocol"], hello["sdk"]) == (1, 1, "0.1.0")
    (described,) = worker.host.value("describe")["nodes"]
    assert described["descriptor"]["id"] == "example.invert"
    frame = np.arange(4 * 6 * 3, dtype="u1").reshape(4, 6, 3)
    sent = worker.host.memory.put(frame, raster_of(frame), pitch=32, offset=64)
    ran = worker.host.value("run", node="example.invert", parameters={}, inputs=[sent])
    (out,) = ran["outputs"]
    assert out["raster"] == raster_of(frame)
    assert np.array_equal(worker.host.memory.samples(out), 255 - frame)
    assert ran["work_ms"] >= 0
    # The host's frame is as it was.
    assert np.array_equal(worker.host.memory.samples(sent), frame)
    worker.close()
    assert worker.wait() == CLOSED


ERRORS = """
    from tetera_ext import Error, node

    @node("a.fails", "Fails.")
    def fails(*, kind: str) -> float:
        if kind == "value":
            raise ValueError("not this")
        raise Error(kind, "it failed so")
"""


def test_a_nodes_errors_are_said_through_the_host(start, tmp_path):
    write(tmp_path, "errors.py", ERRORS)
    worker = start("errors")
    worker.hello()
    for kind in ("busy", "hardware", "timeout", "cancelled", "invalid_argument"):
        answer = worker.host.ask("run", node="a.fails", parameters={"kind": kind}, inputs=[])
        assert (answer["kind"], answer["message"]) == (kind, "it failed so")
    answer = worker.host.ask("run", node="a.fails", parameters={"kind": "value"}, inputs=[])
    assert (answer["kind"], answer["message"]) == ("internal", "ValueError: not this")
    assert 'raise ValueError("not this")' in answer["trace"]
    answer = worker.host.ask("run", node="a.fails", parameters={}, inputs=[])
    assert (answer["kind"], answer["at"]) == ("invalid_argument", "/kind")
    worker.close()
    assert worker.wait() == CLOSED


def framed(data: bytes) -> bytes:
    return struct.pack("<I", len(data)) + data


@pytest.mark.parametrize(
    ("data", "why"),
    [
        (framed(b"{"), "what came isn't UTF-8 JSON"),
        (framed(b"[]"), "what came isn't a message"),
        (framed(b'{"id":7,"type":"done"}'), "`done` came under id 7, when no question"),
        (struct.pack("<I", 2**31 - 1), "a message of 2147483647 bytes is longer than 16777216"),
        (framed(b'{"id":1,"type":"ping"}')[:10], "a message cut short"),
    ],
)
def test_a_bad_message_is_said_and_ends_the_worker(start, tmp_path, data, why):
    write(tmp_path, "invert.py", INVERT)
    worker = start("invert")
    worker.hello()
    worker.host.write(data)
    if why == "a message cut short":
        worker.close()
    said = worker.host.next()
    assert said is not None
    assert (said["id"], said["type"], said["kind"]) == (0, "error", "invalid_argument")
    assert said["message"].startswith(why)
    assert worker.wait() == BROKEN
    assert f"the channel to the host is broken: {why}" in worker.log()


@pytest.mark.parametrize(
    ("files", "module", "why"),
    [
        ({}, "missing", "module `missing` didn't import: ModuleNotFoundError: No module named"),
        (
            {"broken.py": "raise RuntimeError('no camera')"},
            "broken",
            "module `broken` didn't import: RuntimeError: no camera",
        ),
        ({"odd.py": "def ("}, "odd", "module `odd` didn't import: SyntaxError:"),
        (
            {"bad.py": "from tetera_ext import node\n@node('a.b', 'B.')\ndef b(): ..."},
            "bad",
            "module `bad` didn't import: TypeError: node `a.b`: it has no hint of what it returns",
        ),
        (
            {"leaves.py": "import sys\nsys.exit(3)"},
            "leaves",
            "module `leaves` didn't import: SystemExit: 3",
        ),
        ({}, "my-module", "`my-module` isn't a module's name"),
        ({}, "", "`` isn't a module's name"),
    ],
)
def test_a_module_that_wont_import_is_said(start, tmp_path, files, module, why):
    for name, text in files.items():
        write(tmp_path, name, text)
    worker = start(module)
    failed = worker.hello()["failed"]
    assert failed["kind"] == "invalid_argument"
    assert failed["message"].startswith(why), failed
    assert worker.wait() == UNIMPORTED
    if files or module == "missing":
        assert "Traceback" in failed["trace"]
        assert failed["trace"] in worker.log()


def test_a_worker_told_no_module_says_how_it_is_started(start):
    failed = start().hello()["failed"]
    assert failed["message"].startswith("a worker imports one module:")


def test_a_worker_whose_hello_the_host_refuses_ends(start, tmp_path):
    write(tmp_path, "invert.py", INVERT)
    worker = start("invert")
    refusal = {"type": "error", "kind": "invalid_argument", "message": "protocol 2 is spoken"}
    worker.hello(refusal)
    assert worker.wait() == REFUSED
    assert "the host refused this worker: protocol 2 is spoken" in worker.log()


FOREVER = """
    import sys
    import threading

    from tetera_ext import node

    @node("a.forever", "Never ends.")
    def forever() -> float:
        print("in the node", file=sys.stderr, flush=True)
        threading.Event().wait()
"""


def test_a_worker_ends_with_its_host_even_in_the_middle_of_a_node(start, tmp_path):
    write(tmp_path, "forever.py", FOREVER)
    worker = start("forever")
    worker.hello()
    worker.host.send(id=1, type="run", node="a.forever", parameters={}, inputs=[])
    worker.wait_to_log("in the node")
    # It still answers pings, as the host checks on it.
    worker.host.send(id=2, type="ping")
    assert worker.host.next() == {"id": 2, "type": "done", "value": None}
    worker.close()
    assert worker.wait() == CLOSED
    assert worker.host.said() == []


def test_a_worker_whose_host_closes_between_questions_ends(start, tmp_path):
    write(tmp_path, "invert.py", INVERT)
    worker = start("invert")
    worker.hello()
    worker.close()
    assert worker.wait() == CLOSED


NOISY = """
    import subprocess
    import sys

    from tetera_ext import node

    @node("a.noisy", "Prints, reads and starts a program.")
    def noisy() -> float:
        print("printed by the node: 2 µm → 3 µm")
        try:
            input()
        except EOFError:
            print("read nothing")
        child = "print('printed by a child', flush=True); print(input())"
        subprocess.run([sys.executable, "-c", child])
        return 1.0
"""


def test_what_a_node_prints_or_reads_doesnt_touch_the_channel(start, tmp_path):
    write(tmp_path, "noisy.py", NOISY)
    worker = start("noisy")
    worker.hello()
    made = worker.host.value("run", node="a.noisy", parameters={}, inputs=[])
    assert made["outputs"] == [{"kind": "scalar", "value": 1.0}]
    log = worker.wait_to_log("printed by a child")
    # In UTF-8, whatever the system's code page.
    assert "printed by the node: 2 µm → 3 µm" in log and "read nothing" in log
    worker.close()
    assert worker.wait() == CLOSED


def test_the_extensions_folder_comes_after_the_sdk_on_the_path(start, tmp_path):
    # A module of the extension's named like the SDK can't stand in for it; its other modules
    # are found in its folder.
    (tmp_path / "tetera_ext").mkdir()
    write(tmp_path, "tetera_ext/__init__.py", "raise RuntimeError('an impostor')")
    write(tmp_path, "helpers.py", "LEVEL = 3.0")
    write(
        tmp_path,
        "uses.py",
        """
        import os
        import sys

        import tetera_ext
        from helpers import LEVEL
        from tetera_ext import node

        def at(folder):
            same = os.path.normcase(os.path.abspath(folder))
            return next(
                i for i, p in enumerate(sys.path) if os.path.normcase(os.path.abspath(p)) == same
            )

        @node("a.level", "The level, and where each folder is on the path.")
        def level() -> {"level": float, "path": dict}:
            sdk = os.path.dirname(os.path.dirname(tetera_ext.__file__))
            python = os.path.dirname(os.__file__)
            return LEVEL, {"sdk": at(sdk), "folder": at(os.getcwd()), "python": at(python)}
        """,
    )
    worker = start("uses")
    assert "failed" not in worker.hello()
    made = worker.host.value("run", node="a.level", parameters={}, inputs=[])
    level, path = made["outputs"]
    assert level == {"kind": "scalar", "value": 3.0}
    where = path["value"]
    assert where["sdk"] < where["folder"] < where["python"], where


def test_a_mask_and_a_table_go_through_the_host(start, tmp_path):
    write(
        tmp_path,
        "count.py",
        """
        import numpy as np
        from tetera_ext import Image, Mask, node

        @node("a.bright", "Where it is bright, and how much of it.")
        def bright(image: Image(channels=1, sample="u8")) -> {"mask": Mask, "table": dict}:
            where = image > 127
            return where, {"bright": int(where.sum()), "of": image.size}
        """,
    )
    worker = start("count")
    worker.hello()
    frame = np.array([[0, 200, 255], [100, 128, 3]], dtype="u1")
    sent = worker.host.memory.put(frame, raster_of(frame))
    made = worker.host.value("run", node="a.bright", parameters={}, inputs=[sent])
    mask, table = made["outputs"]
    assert mask["raster"] == {"kind": {"kind": "mask"}, "width": 3, "height": 2}
    assert worker.host.memory.samples(mask).tolist() == [[0, 255, 255], [0, 255, 0]]
    assert table == {"kind": "table", "value": {"bright": 3, "of": 6}}



STACK = """
    from typing import Annotated

    from tetera_ext import Between, Instrument, Outcome, Plane, card_type, panel, workflow

    @workflow("stack", "Z-stack", "Takes frames above and below where the stage is.",
              category="scan")
    def stack(instrument: Instrument, *, frames: Annotated[int, Between(1, 9)] = 3) -> Outcome:
        start = instrument.state().position
        instrument.dataset("Stack", "stack", planned=frames)
        for i in range(frames):
            offset = float(i - (frames - 1) // 2)
            instrument.move_to(z=start.z + offset)
            with instrument.snap() as frame:
                instrument.add(frame, plane=Plane(i, offset))
        made = instrument.finish()
        return Outcome(f"Took {made.frames} frames", {"dataset": made.id})

    panel("stack.view", "Stack", place="view", thing="stack", elements=[])
    card_type("stack.card", "Stack", icon="stacks", kinds=["stack"], workflow="stack")
"""


def test_a_workflow_runs_in_a_worker_through_the_hosts_instrument(start, tmp_path):
    write(tmp_path, "stacks.py", STACK)
    worker = start("stacks")
    worker.hello()
    described = worker.host.value("describe")
    assert [w["descriptor"]["id"] for w in described["workflows"]] == ["stack"]
    assert [p["id"] for p in described["panels"]] == ["stack.view"]
    assert [c["name"] for c in described["card_types"]] == ["stack.card"]
    done = worker.host.value("work", workflow="stack", settings={"frames": 3})
    assert done == {"summary": "Took 3 frames", "output": {"dataset": "d-1"}}
    bench = worker.host.bench
    assert bench.calls == ["state", "dataset"] + ["move", "snap", "add", "release"] * 3 + [
        "finish"
    ]
    assert [w["place"]["plane"] for w in bench.written] == [
        {"index": 0, "offset_um": -1.0},
        {"index": 1, "offset_um": 0.0},
        {"index": 2, "offset_um": 1.0},
    ]
    assert bench.position["z"] == 4.0
    assert bench.lent == {}
    worker.close()
    assert worker.wait() == CLOSED


WAITS = """
    import sys
    import threading

    from tetera_ext import Instrument, workflow

    @workflow("waits", "Waits", "Takes a frame, then waits for ever.", category="capture")
    def waits(instrument: Instrument):
        frame = instrument.snap()
        print("in the workflow", file=sys.stderr, flush=True)
        threading.Event().wait()
"""


def test_a_worker_ends_with_its_host_even_in_the_middle_of_a_workflow(start, tmp_path):
    write(tmp_path, "waits.py", WAITS)
    worker = start("waits")
    worker.hello()
    worker.host.send(id=1, type="work", workflow="waits", settings={})
    snap = worker.host.next()
    assert (snap["type"], snap["call"]) == ("instrument", "snap")
    worker.host.send(id=snap["id"], **worker.host.bench.answer(snap))
    worker.wait_to_log("in the workflow")
    worker.close()
    assert worker.wait() == CLOSED
    assert worker.host.said() == []


FAILS = """
    from tetera_ext import Cancelled, Error, Instrument, workflow

    @workflow("fails", "Fails", "Fails at once.", category="capture")
    def fails(instrument: Instrument):
        raise Error.hardware("the lamp is out")

    @workflow("fibs", "Fibs", "Says it was cancelled.", category="capture")
    def fibs(instrument: Instrument):
        raise Cancelled("it wasn't")
"""


def test_a_workflow_that_fails_answers_why_and_logs_its_traceback(start, tmp_path):
    write(tmp_path, "fails.py", FAILS)
    worker = start("fails")
    worker.hello()
    worker.host.send(id=1, type="work", workflow="fails", settings={})
    answer = worker.host.next()
    assert (answer["type"], answer["kind"], answer["message"]) == (
        "error",
        "hardware",
        "the lamp is out",
    )
    logged = worker.wait_to_log('raise Error.hardware("the lamp is out")')
    assert "Traceback" in logged
    # A cancel is no failure: nothing is logged of it.
    worker.host.send(id=2, type="work", workflow="fibs", settings={})
    answer = worker.host.next()
    told = (answer["type"], answer["kind"], answer["message"])
    assert told == ("error", "cancelled", "it wasn't")
    worker.close()
    assert worker.wait() == CLOSED
    assert "it wasn't" not in worker.log()
