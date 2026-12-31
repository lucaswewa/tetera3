"""Workflows, as functions (ADR-0030).

    from typing import Annotated
    from tetera_ext import Between, Instrument, Outcome, Plane, workflow

    @workflow("example_stack", "Z-stack", "Takes frames above and below where the stage is.",
              category="scan")
    def stack(
        instrument: Instrument,
        *,
        frames: Annotated[int, Between(1, 50), "How many frames."] = 5,
        step_um: Annotated[float, Between(0.1, 100.0), "How far apart, in µm."] = 2.0,
    ) -> Outcome:
        start = instrument.state().position
        instrument.dataset("Z-stack", "stack", planned=frames)
        for i in range(frames):
            offset = (i - (frames - 1) / 2) * step_um
            instrument.move_to(z=start.z + offset)
            with instrument.snap() as frame:
                instrument.add(frame, plane=Plane(i, offset))
        made = instrument.finish()
        instrument.move_to(*start)
        return Outcome(f"Took {frames} frames", {"dataset": made.id})

- **Its ID** names its Thing, its jobs and its settings: a lower-case letter, then lower-case
  letters, digits and `_`, at most 48, which no other workflow of any extension has.
- **Its first parameter** is the instrument, which it drives ([`tetera_ext.instrument`]).
- **Its settings** are its keyword-only parameters, after `*`, as a node's parameters are
  ([`tetera_ext.schema`]), and each has a default: the app shows them in the workflow's panel,
  and the host keeps what was set last.
- **What it returns** is what its caller gets back, anything JSON can hold; or an `Outcome`,
  which says what it did, too.
- **Its panel** is how the app shows its settings: elements as `tetera-ui-api`'s panel schema
  says them. Without one, it is an element for each setting, then a button that runs it.

The host checks a workflow as it checks its own, at once, and refuses the module saying why;
what is refused here is refused in its words.
"""

import inspect
import re
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any

from . import schema, values
from .instrument import Instrument
from .schema import REQUIRED, Parameter

# What a workflow is for, as the app groups them.
CATEGORIES = ("capture", "scan", "calibration", "focus", "process")

# Whether its run holds the instrument lock: `exclusive` for one that moves, lights or
# captures; `opt_out` for one that only computes.
LOCKS = ("exclusive", "opt_out")

# The longest a workflow's ID may be.
MAX_ID = 48

# The version of a workflow's settings. A Python workflow's are at 1: there are no migrations
# from Python yet.
SETTINGS_VERSION = 1

_ID = re.compile(r"[a-z][a-z0-9_]*")


@dataclass(frozen=True)
class Outcome:
    """What a run gives back: what it did, in a sentence, such as "Took 5 frames", and what its
    caller gets, anything JSON can hold."""

    summary: str
    output: Any = None


@dataclass(frozen=True)
class Workflow:
    """A function, as a workflow."""

    id: str
    name: str
    blurb: str
    category: str
    function: Callable[..., Any]
    settings: list[Parameter] = field(default_factory=list)
    lock: str = "exclusive"
    panel: list[dict[str, Any]] = field(default_factory=list)

    @classmethod
    def of(
        cls,
        id: str,
        name: str,
        blurb: str,
        function: Callable[..., Any],
        *,
        category: str,
        lock: str = "exclusive",
        panel: list[dict[str, Any]] | None = None,
    ) -> "Workflow":
        """The workflow `id`, from the function's signature."""
        check_id(id)
        for what, text in (("name", name), ("blurb", blurb)):
            if not isinstance(text, str) or not text.strip():
                raise TypeError(f"its {what} is a text that isn't blank, not {text!r}")
        if category not in CATEGORIES:
            raise TypeError(f"its category is one of {', '.join(CATEGORIES)}, not {category!r}")
        if lock not in LOCKS:
            raise TypeError(f"its lock is one of {', '.join(LOCKS)}, not {lock!r}")
        signature = inspect.signature(function, eval_str=True)
        first, *rest = [*signature.parameters.values()] or [None]
        if first is None or first.kind not in (
            first.POSITIONAL_ONLY,
            first.POSITIONAL_OR_KEYWORD,
        ):
            raise TypeError("its first parameter isn't the instrument")
        if first.annotation not in (first.empty, Instrument):
            raise TypeError(f"`{first.name}`, the instrument, can't be {first.annotation!r}")
        settings = []
        for p in rest:
            if p.kind in (p.VAR_POSITIONAL, p.VAR_KEYWORD):
                raise TypeError(f"`{p}` takes any number of them: a workflow's settings are named")
            if p.kind is not p.KEYWORD_ONLY:
                raise TypeError(f"`{p.name}` comes before `*`: put settings after it")
            setting = Parameter.of_function(p)
            if setting.default is REQUIRED:
                raise TypeError(
                    f"setting `{p.name}` has no default: each has one, which the app starts from"
                )
            settings.append(setting)
        elements = _panel(panel) if panel is not None else _panel_of(name, settings)
        return cls(id, name, blurb, category, function, settings, lock, elements)

    def descriptor(self) -> dict[str, Any]:
        """Its descriptor, as `tetera-workflow-api`'s `WorkflowDescriptor` says it."""
        return {
            "id": self.id,
            "name": self.name,
            "blurb": self.blurb,
            "category": self.category,
            "lock": self.lock,
            "settings": {
                "version": SETTINGS_VERSION,
                "schema": schema.schema(self.settings),
                "defaults": {p.name: p.default for p in self.settings},
            },
            "panel": {"elements": self.panel},
        }

    def describe(self) -> dict[str, Any]:
        """What the host is told of it: its descriptor."""
        return {"descriptor": self.descriptor()}

    def run(self, instrument: Instrument, given: Any) -> dict[str, Any]:
        """Runs it on `instrument` with the settings given: what it did, and what it gives
        back, as the host's answer says them."""
        made = self.function(instrument, **schema.check(self.settings, given))
        if isinstance(made, Outcome):
            if not isinstance(made.summary, str):
                raise TypeError(f"an outcome's summary is a text, not {made.summary!r}")
            summary, output = made.summary, made.output
        else:
            summary, output = f"{self.name} finished", made
        about = f"workflow `{self.id}`'s output"
        return {"summary": summary, "output": values.jsonable(output, about)}


def check_id(id: Any) -> None:
    """Whether `id` may be a workflow's, as the host's check says: or why not."""
    if not isinstance(id, str):
        raise TypeError(f"a workflow's ID is a text, not {id!r}")
    if not id:
        why = "it is empty"
    elif len(id) > MAX_ID:
        why = f"it is longer than {MAX_ID} characters"
    elif not ("a" <= id[0] <= "z"):
        why = "it starts with a lower-case letter"
    elif _ID.fullmatch(id) is None:
        c = next(c for c in id if not (c.isascii() and (c.islower() or c.isdigit() or c == "_")))
        why = f"it has {c!r}: only lower-case letters, digits and `_`"
    else:
        return
    raise TypeError(f"`{id}` isn't a workflow's ID: {why}")


def _panel(given: Any) -> list[dict[str, Any]]:
    """A panel's elements as they were given, if they are a list of elements: the host checks
    what each is."""
    if not isinstance(given, list | tuple) or not all(
        isinstance(e, dict) and isinstance(e.get("kind"), str) for e in given
    ):
        raise TypeError(f"a panel is a list of elements, each with its kind, not {given!r}")
    return [dict(e) for e in given]


def _panel_of(name: str, settings: list[Parameter]) -> list[dict[str, Any]]:
    """The panel of a workflow that gives none: an element for each setting, by its type, then
    a button that runs it."""
    elements = []
    for setting in settings:
        element: dict[str, Any] = {"property": setting.name, "label": _label(setting.name)}
        if setting.summary:
            element["help"] = setting.summary
        if setting.choices:
            options = [{"label": str(c), "value": c} for c in setting.choices]
            element = {"kind": "select", **element, "options": options}
        elif setting.type is bool:
            element = {"kind": "toggle", **element}
        elif setting.type is str:
            element = {"kind": "text", **element}
        else:
            kind = "integer" if setting.type is int else "number"
            element = {"kind": kind, **element}
            if setting.between is not None:
                element |= {"min": setting.between.least, "max": setting.between.greatest}
        elements.append(element)
    elements.append({"kind": "button", "action": "run", "label": name})
    return elements


def _label(name: str) -> str:
    """A setting's name, for people: `step_um` is "Step um"."""
    words = name.replace("_", " ").strip()
    return words[:1].upper() + words[1:]


# Every workflow declared, by its ID.
_WORKFLOWS: dict[str, Workflow] = {}


def workflow(
    id: str,
    name: str,
    blurb: str,
    *,
    category: str,
    lock: str = "exclusive",
    panel: list[dict[str, Any]] | None = None,
) -> Callable[[Any], Any]:
    """Declares a function as workflow `id`, named `name`, which does what `blurb` says, for
    `category`: `capture`, `scan`, `calibration`, `focus`, or `process` for one that makes a
    dataset from others, such as a stitch (ADR-0047). Its run holds the instrument lock
    unless `lock` is `opt_out`. `panel` is its settings' panel, if it isn't made from them. The
    function itself isn't changed, so it can be called and tested as any other, with an
    instrument of the test's own."""

    def declare(function: Callable[..., Any]) -> Callable[..., Any]:
        if id in _WORKFLOWS:
            raise ValueError(f"workflow `{id}` is declared twice")
        try:
            made = Workflow.of(
                id, name, blurb, function, category=category, lock=lock, panel=panel
            )
        except TypeError as e:
            raise TypeError(f"workflow `{id}`: {e}") from e
        _WORKFLOWS[id] = made
        return function

    return declare


def declared() -> dict[str, Workflow]:
    """Every workflow declared so far, by its ID."""
    return dict(_WORKFLOWS)
