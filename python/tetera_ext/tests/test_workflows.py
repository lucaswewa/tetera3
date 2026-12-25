"""Functions as workflows: what the host is told of one, what is refused, how it is run, and what
its run gives back."""

import threading
from typing import Annotated, Literal

import numpy as np
import pytest
from fake_host import PATIENCE_S

from tetera_ext import (
    Between,
    Cancelled,
    Error,
    Instrument,
    Outcome,
    card_type,
    errors,
    panel,
    panels,
    worker,
    workflow,
    workflows,
)
from tetera_ext.schema import ParameterError
from tetera_ext.workflows import Workflow


def declare_stack():
    @workflow("example_stack", "Z-stack", "Takes frames at some heights.", category="scan")
    def stack(
        instrument: Instrument,
        *,
        name: str = "Stack",
        frames: Annotated[int, Between(1, 100), "How many."] = 5,
        light: Literal["transmitted", "reflected"] = "transmitted",
        keep: bool = True,
        step_um: float | None = None,
    ) -> dict:
        return {"frames": frames, "on": instrument}

    return stack


def test_a_function_describes_itself():
    stack = declare_stack()
    assert list(workflows.declared()) == ["example_stack"]
    described = workflows.declared()["example_stack"].describe()
    assert described == {
        "descriptor": {
            "id": "example_stack",
            "name": "Z-stack",
            "blurb": "Takes frames at some heights.",
            "category": "scan",
            "lock": "exclusive",
            "settings": {
                "version": 1,
                "schema": {
                    "type": "object",
                    "properties": {
                        "name": {"type": "string", "default": "Stack"},
                        "frames": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 100,
                            "description": "How many.",
                            "default": 5,
                        },
                        "light": {"enum": ["transmitted", "reflected"], "default": "transmitted"},
                        "keep": {"type": "boolean", "default": True},
                        "step_um": {"type": ["number", "null"], "default": None},
                    },
                    "required": [],
                    "additionalProperties": False,
                },
                "defaults": {
                    "name": "Stack",
                    "frames": 5,
                    "light": "transmitted",
                    "keep": True,
                    "step_um": None,
                },
            },
            "panel": described["descriptor"]["panel"],
        }
    }
    # The function is as it was, so that its author can test it.
    assert stack("mine", frames=2) == {"frames": 2, "on": "mine"}


def test_without_a_panel_it_has_an_element_for_each_setting_and_a_button_that_runs_it():
    declare_stack()
    panel = workflows.declared()["example_stack"].descriptor()["panel"]
    assert panel == {
        "elements": [
            {"kind": "text", "property": "name", "label": "Name"},
            {
                "kind": "integer",
                "property": "frames",
                "label": "Frames",
                "help": "How many.",
                "min": 1,
                "max": 100,
            },
            {
                "kind": "select",
                "property": "light",
                "label": "Light",
                "options": [
                    {"label": "transmitted", "value": "transmitted"},
                    {"label": "reflected", "value": "reflected"},
                ],
            },
            {"kind": "toggle", "property": "keep", "label": "Keep"},
            {"kind": "number", "property": "step_um", "label": "Step um"},
            {"kind": "button", "action": "run", "label": "Z-stack"},
        ]
    }


def test_a_panel_given_is_its_own_and_its_lock_may_be_opted_out_of():
    elements = [{"kind": "number", "property": "gain", "label": "Gain"}]

    @workflow("a_b", "A", "Does it.", category="focus", lock="opt_out", panel=elements)
    def f(instrument, *, gain: float = 1.0): ...

    descriptor = workflows.declared()["a_b"].descriptor()
    assert (descriptor["lock"], descriptor["panel"]) == ("opt_out", {"elements": elements})
    # A copy: what the author changes after doesn't change what the host is told.
    elements[0]["label"] = "Changed"
    assert descriptor["panel"]["elements"][0]["label"] == "Gain"


def no_instrument(): ...
def named_instrument(*, instrument: Instrument): ...
def any_instruments(*instruments): ...
def another(instrument: str): ...
def before(instrument, frames: int = 2): ...
def unhinted(instrument, *, frames=2): ...
def anything(instrument, **more: int): ...
def odd(instrument, *, frames: list = ()): ...
def undefaulted(instrument, *, frames: int): ...


@pytest.mark.parametrize(
    ("function", "why"),
    [
        (no_instrument, "its first parameter isn't the instrument"),
        (named_instrument, "its first parameter isn't the instrument"),
        (any_instruments, "its first parameter isn't the instrument"),
        (another, "`instrument`, the instrument, can't be <class 'str'>"),
        (before, r"`frames` comes before `\*`"),
        (unhinted, "`frames` has no type hint"),
        (anything, "takes any number of them"),
        (odd, "parameter `frames` can't be of type"),
        (undefaulted, "setting `frames` has no default"),
    ],
)
def test_what_cant_be_a_workflow_says_why(function, why):
    with pytest.raises(TypeError, match=f"workflow `a_b`: .*{why}"):
        workflow("a_b", "A", "Does it.", category="capture")(function)
    assert workflows.declared() == {}


@pytest.mark.parametrize(
    ("id", "args", "why"),
    [
        ("a.b", {}, r"`a.b` isn't a workflow's ID: it has '.': only lower-case letters"),
        ("", {}, "`` isn't a workflow's ID: it is empty"),
        ("A_b", {}, "it starts with a lower-case letter"),
        ("_b", {}, "it starts with a lower-case letter"),
        ("a" * 49, {}, "it is longer than 48 characters"),
        ("a_b", {"name": " "}, "its name is a text that isn't blank"),
        ("a_b", {"blurb": ""}, "its blurb is a text that isn't blank"),
        ("a_b", {"category": "imaging"}, "its category is one of capture, scan"),
        ("a_b", {"lock": "shared"}, "its lock is one of exclusive, opt_out"),
        ("a_b", {"panel": [{"label": "No kind"}]}, "a panel is a list of elements"),
        ("a_b", {"panel": {"elements": []}}, "a panel is a list of elements"),
    ],
)
def test_what_cant_describe_a_workflow_says_why(id, args, why):
    given = {"name": "A", "blurb": "Does it.", "category": "capture"} | args
    name, blurb = given.pop("name"), given.pop("blurb")

    def f(instrument): ...

    with pytest.raises(TypeError, match=why):
        workflow(id, name, blurb, **given)(f)
    assert workflows.declared() == {}


def test_a_workflow_is_declared_once():
    def f(instrument, /): ...

    workflow("a_b", "One", "The first.", category="capture")(f)
    with pytest.raises(ValueError, match="workflow `a_b` is declared twice"):
        workflow("a_b", "Another", "The second.", category="capture")(f)
    assert workflows.declared()["a_b"].name == "One"


def test_its_settings_are_checked_by_a_run():
    ran = []

    def f(instrument, *, times: Annotated[int, Between(1, 3)] = 2):
        ran.append(times)
        return [times]

    made = Workflow.of("a_b", "A", "Does it.", f, category="capture")
    assert made.run(None, {}) == {"summary": "A finished", "output": [2]}
    assert made.run(None, {"times": 3})["output"] == [3]
    with pytest.raises(ParameterError, match="`times` is between 1 and 3, not 4") as refused:
        made.run(None, {"times": 4})
    assert refused.value.at == "/times"
    with pytest.raises(ParameterError, match="there is no parameter `frames`"):
        made.run(None, {"frames": 1})
    assert ran == [2, 3]


def test_a_run_gives_back_what_it_returns_or_an_outcome_as_json():
    given = []

    def f(instrument):
        return given.pop()

    made = Workflow.of("a_b", "A", "Does it.", f, category="capture")
    given.append(Outcome("Took 2 frames", {"frames": np.int64(2), "mean": np.float32(0.5)}))
    assert made.run(None, {}) == {"summary": "Took 2 frames", "output": {"frames": 2, "mean": 0.5}}
    given.append(None)
    assert made.run(None, {}) == {"summary": "A finished", "output": None}
    for wrong, why in [
        (object(), "workflow `a_b`'s output is JSON, and JSON holds no object"),
        ({"x": float("nan")}, "workflow `a_b`'s output is JSON, and JSON has no nan"),
        ({1: "one"}, "its keys are text, not 1"),
    ]:
        given.append(wrong)
        with pytest.raises(Error, match=why) as refused:
            made.run(None, {})
        assert refused.value.kind == "internal"
    given.append(Outcome(None))
    with pytest.raises(TypeError, match="an outcome's summary is a text"):
        made.run(None, {})


@pytest.fixture
def served(ends):
    """Serves the nodes, workflows, panels and card types declared, in a thread, until the host
    closes."""
    threads = []

    def serve():
        thread = threading.Thread(
            target=worker.serve,
            args=(ends.channel, {}),
            kwargs={
                "workflows": workflows.declared(),
                "panels": panels.declared(),
                "card_types": panels.declared_card_types(),
            },
            daemon=True,
        )
        thread.start()
        threads.append(thread)
        return ends.host

    yield serve
    ends.host_closes()
    for thread in threads:
        thread.join(PATIENCE_S)
        assert not thread.is_alive()


def declare_moves():
    @workflow("moves", "Moves", "Moves the stage, and takes a frame there.", category="capture")
    def moves(instrument: Instrument, *, x: Annotated[float, Between(0, 100)] = 10.0) -> Outcome:
        at = instrument.move_to(x=x)
        with instrument.snap() as frame:
            mean = float(frame.image.sites.mean())
        return Outcome(f"Moved to {at.x}", {"x": at.x, "mean": mean})


def test_the_worker_describes_its_workflows_panels_and_card_types_and_works_them(served):
    declare_moves()
    panel("a.extra", "Extra", place="view", thing="moves", elements=[])
    card_type("a.moved", "Moved", icon="photo_camera", kinds=["capture"])
    host = served()
    described = host.value("describe")
    assert described["nodes"] == []
    assert [w["descriptor"]["id"] for w in described["workflows"]] == ["moves"]
    assert [p["id"] for p in described["panels"]] == ["a.extra"]
    assert [c["name"] for c in described["card_types"]] == ["a.moved"]
    done = host.value("work", workflow="moves", settings={"x": 40})
    assert done == {"summary": "Moved to 40.0", "output": {"x": 40.0, "mean": 1.0}}
    bench = host.bench
    assert bench.asked == [
        {"call": "move", "to": {"x": 40.0}},
        {"call": "snap"},
        {"call": "release", "frame": 1},
    ]
    assert bench.lent == {}


@pytest.mark.parametrize(
    ("question", "kind", "message", "at"),
    [
        (
            {"workflow": "stays"},
            "not_found",
            "there is no workflow `stays`; there are `moves`",
            None,
        ),
        (
            {"workflow": "moves", "settings": {"x": 101}},
            "invalid_argument",
            "`x` is between 0 and 100, not 101.0",
            "/x",
        ),
        (
            {"workflow": "moves", "settings": {"y": 1}},
            "invalid_argument",
            "there is no parameter `y`; there are `x`",
            "/y",
        ),
    ],
)
def test_a_run_that_wont_do_is_answered_with_why_and_its_kind(served, question, kind, message, at):
    declare_moves()
    host = served()
    answer = host.ask("work", **question)
    assert (answer["type"], answer["kind"]) == ("error", kind)
    assert message in answer["message"]
    assert answer.get("at") == at
    assert host.bench.asked == []
    # And the next is served.
    assert host.value("work", workflow="moves", settings={})["summary"] == "Moved to 10.0"


def test_a_call_the_host_refuses_fails_the_run_with_its_kind_unless_it_is_caught(served):
    @workflow("tries", "Tries", "Moves, and says whether it could.", category="capture")
    def tries(instrument: Instrument, *, catch: bool = False):
        try:
            instrument.move_to(x=1e9)
        except Error as e:
            if not catch:
                raise
            return {"refused": e.kind}

    host = served()
    host.bench.answers["move"] = {
        "type": "error",
        "kind": "invalid_argument",
        "message": "x 1000000000 µm is beyond the stage's travel",
    }
    answer = host.ask("work", workflow="tries", settings={})
    assert (answer["type"], answer["kind"]) == ("error", "invalid_argument")
    assert answer["message"] == "x 1000000000 µm is beyond the stage's travel"
    caught = host.value("work", workflow="tries", settings={"catch": True})
    assert caught["output"] == {"refused": "invalid_argument"}


def test_a_cancelled_run_ends_cancelled_though_it_catches_every_exception(served):
    reached = []

    @workflow("stubborn", "Stubborn", "Goes on, whatever it is told.", category="capture")
    def stubborn(instrument: Instrument):
        frame = instrument.snap()
        with frame:
            try:
                instrument.progress("Halfway", fraction=0.5)
            except Exception:
                reached.append("an except")
            reached.append("the next line")

    host = served()
    # The run is cancelled once its frame is taken, between its calls.
    host.bench.cancel_after = "snap"
    answer = host.ask("work", workflow="stubborn", settings={})
    assert (answer["type"], answer["kind"]) == ("error", "cancelled")
    assert answer["message"] == "the run was cancelled"
    assert reached == []
    # Its frame is released all the same.
    assert host.bench.calls == ["snap", "progress", "release"]
    assert host.bench.lent == {}


def test_cancelled_isnt_an_exception_and_says_its_kind():
    assert not issubclass(Cancelled, Exception)
    told = errors.described(Cancelled("the job was cancelled by the app"))
    assert (told["kind"], told["message"]) == ("cancelled", "the job was cancelled by the app")
    assert "Cancelled" in told["trace"]
