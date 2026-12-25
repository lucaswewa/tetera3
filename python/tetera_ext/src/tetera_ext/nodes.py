"""Nodes, as functions (ADR-0030).

    from tetera_ext import Image, node

    @node("example.threshold", "Keeps the samples above a level.")
    def threshold(image: Image(sample="u8"), *, level: int = 128) -> Image(like="image"):
        return np.where(image > level, image, 0).astype("uint8")

- **Its inputs** are the function's positional parameters. Each one's type hint says what it
  takes: an `Image`, a `Raw` mosaic, a `Mask`, a `float` (a scalar) or a `dict` (a table).
  `Annotated[float, "The gain."]` says what one is for.
- **Its parameters** are the keyword-only ones, after `*` ([`tetera_ext.schema`]).
- **Its outputs** are its return hint: one of the same, or a `dict` of them by their names, for a
  function that returns a tuple of them in that order.

It is described as `tetera-node-api`'s `Descriptor`, and refused here for what the host's check
would refuse, in the same words.
"""

import inspect
import math
import re
import typing
from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Annotated, Any

from . import schema
from .errors import Error
from .ports import PortType
from .schema import Parameter
from .values import Raw

_WORD = re.compile(r"[a-z0-9_]+")
_ID = re.compile(r"[a-z0-9_]+(\.[a-z0-9_]+)+")

# Semantic Versioning 2.0.0, in ASCII digits.
_NUMBER = r"(?:0|[1-9][0-9]*)"
_PART = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
_BUILD = r"[0-9A-Za-z-]+"
_VERSION = re.compile(
    rf"{_NUMBER}\.{_NUMBER}\.{_NUMBER}(?:-{_PART}(?:\.{_PART})*)?(?:\+{_BUILD}(?:\.{_BUILD})*)?"
)


@dataclass(frozen=True)
class Image:
    """An image: its channels, 1, 3 or 4, and its samples, `u8`, `u16` or `f32`. What is left
    out is any, on an input. On an output it is input `like`'s."""

    channels: int | None = None
    sample: str | None = None
    like: str | None = None
    summary: str = ""

    def __post_init__(self) -> None:
        PortType("image", self.channels, self.sample)


@dataclass(frozen=True)
class Mask:
    """A mask: a byte a pixel, 0 outside and anything else inside."""

    summary: str = ""


@dataclass(frozen=True)
class Port:
    """A node's port, as the pipeline's `PortSpec` says it."""

    name: str
    type: PortType
    summary: str
    follows: str | None = None
    """On an output, the input whose type fills in what its own leaves open."""

    def json(self) -> dict[str, Any]:
        told: dict[str, Any] = {"name": self.name, "type": self.type.json()}
        if self.follows is not None:
            told["follows"] = self.follows
        told["summary"] = self.summary
        return told


def _port(name: str, hint: Any) -> Port:
    """The port `name`, from its type hint."""
    summary = ""
    if typing.get_origin(hint) is Annotated:
        hint, *extras = typing.get_args(hint)
        for extra in extras:
            if not isinstance(extra, str):
                raise TypeError(f"`{name}` is annotated with {extra!r}")
            summary = extra
    if hint is Image:
        hint = Image()
    if hint is Mask:
        hint = Mask()
    if isinstance(hint, Image):
        kind = PortType("image", hint.channels, hint.sample)
        return Port(name, kind, summary or hint.summary or "An image.", hint.like)
    if isinstance(hint, Mask):
        return Port(name, PortType("mask"), summary or hint.summary or "A mask.")
    for type, kind, said in (
        (Raw, "raw", "A raw mosaic."),
        (float, "scalar", "A number."),
        (dict, "table", "A table."),
    ):
        if hint is type:
            return Port(name, PortType(kind), summary or said)
    raise TypeError(f"`{name}` can't be {hint!r}: it is an Image, Raw, Mask, float or dict")


@dataclass(frozen=True)
class Node:
    """A function, as a node."""

    id: str
    summary: str
    version: str
    function: Callable[..., Any]
    inputs: list[Port]
    outputs: list[Port]
    parameters: list[Parameter] = field(default_factory=list)
    live: bool = False
    """Whether it may run in a live recipe, on every frame of a stream: it is quick."""
    timeout_s: float | None = None
    """How long a run may take, if it has a limit of its own."""

    @classmethod
    def of(
        cls,
        id: str,
        summary: str,
        function: Callable[..., Any],
        *,
        version: str = "1.0.0",
        live: bool = False,
        timeout_s: float | None = None,
    ) -> "Node":
        """The node `id`, from the function's signature."""
        if not isinstance(id, str) or _ID.fullmatch(id) is None:
            raise TypeError("an id is lower-case words joined by dots, such as `tetera.crop`")
        if not isinstance(summary, str):
            raise TypeError(f"it says what it does in a text, not {summary!r}")
        if not isinstance(version, str) or _VERSION.fullmatch(version) is None:
            raise TypeError(f"its version is a semantic version such as `1.0.0`, not {version!r}")
        if type(live) is not bool:
            raise TypeError(f"whether it runs live is True or False, not {live!r}")
        if timeout_s is not None and not (
            type(timeout_s) in (int, float) and math.isfinite(timeout_s) and timeout_s > 0
        ):
            raise TypeError(f"its limit is a time in seconds above 0, not {timeout_s!r}")
        signature = inspect.signature(function, eval_str=True)
        inputs, parameters = [], []
        for p in signature.parameters.values():
            if p.annotation is p.empty:
                raise TypeError(f"`{p.name}` has no type hint")
            if p.kind is p.KEYWORD_ONLY:
                parameters.append(Parameter.of_function(p))
            elif p.kind in (p.VAR_POSITIONAL, p.VAR_KEYWORD):
                raise TypeError(f"`{p}` takes any number of them: a node's are named")
            elif p.default is not p.empty:
                raise TypeError(f"input `{p.name}` has a default: put parameters after `*`")
            else:
                port = _port(p.name, p.annotation)
                if port.follows is not None:
                    raise TypeError(f"input `{p.name}` is like another: only an output is")
                inputs.append(port)
        made = signature.return_annotation
        if made is signature.empty or made is None:
            raise TypeError("it has no hint of what it returns")
        if isinstance(made, dict):
            outputs = [_port(name, hint) for name, hint in made.items()]
        else:
            # One output, named for its kind: `raw`, `image`, `mask`, `number` or `table`.
            kind = _port("", made).type.kind
            outputs = [_port({"scalar": "number"}.get(kind, kind), made)]
        if not outputs:
            raise TypeError("it returns nothing")
        for side, ports in (("input", inputs), ("output", outputs)):
            for port in ports:
                if not isinstance(port.name, str) or _WORD.fullmatch(port.name) is None:
                    raise TypeError(f"{side} `{port.name}` isn't a lower-case word")
        names = [p.name for p in inputs]
        for port in outputs:
            if port.follows is not None and port.follows not in names:
                raise TypeError(f"output `{port.name}` follows `{port.follows}`, which is no input")
            if port.follows is None and not port.type.is_concrete():
                raise TypeError(
                    f"output `{port.name}` leaves its type open, and follows no input"
                )
        return cls(id, summary, version, function, inputs, outputs, parameters, live, timeout_s)

    def descriptor(self) -> dict[str, Any]:
        """Its descriptor, as `tetera-node-api`'s `Descriptor` says it."""
        return {
            "id": self.id,
            "version": self.version,
            "summary": self.summary,
            "inputs": [port.json() for port in self.inputs],
            "outputs": [port.json() for port in self.outputs],
            "parameters": schema.schema(self.parameters),
            "backends": "cpu",
            "live": self.live,
            "stateful": False,
        }

    def describe(self) -> dict[str, Any]:
        """What the host is told of it: its descriptor, and its limit if it has one."""
        told: dict[str, Any] = {"descriptor": self.descriptor()}
        if self.timeout_s is not None:
            told["timeout_s"] = self.timeout_s
        return told

    def output_types(self, inputs: list[PortType]) -> list[PortType]:
        """The types of its outputs, given the types of its inputs, in order."""
        names = [port.name for port in self.inputs]
        return [
            port.type.following(inputs[names.index(port.follows)])
            if port.follows is not None
            else port.type
            for port in self.outputs
        ]

    def run(self, inputs: list[Any], given: Any) -> list[Any]:
        """Its outputs, from its inputs and the parameters given: one for each output, in
        order."""
        if len(inputs) != len(self.inputs):
            raise Error.invalid_argument(
                f"node `{self.id}` takes {len(self.inputs)} inputs, not {len(inputs)}"
            )
        parameters = schema.check(self.parameters, given)
        made = self.function(*inputs, **parameters)
        if len(self.outputs) == 1:
            return [made]
        if not isinstance(made, tuple):
            raise Error.internal(
                f"node `{self.id}` has {len(self.outputs)} outputs, so it returns a tuple of "
                f"them, not a `{type(made).__name__}`"
            )
        if len(made) != len(self.outputs):
            raise Error.internal(
                f"node `{self.id}` gave {len(made)} outputs, not {len(self.outputs)}"
            )
        return list(made)


# Every node declared, by its ID.
_NODES: dict[str, Node] = {}


def node(
    id: str,
    summary: str,
    *,
    version: str = "1.0.0",
    live: bool = False,
    timeout_s: float | None = None,
) -> Callable[[Any], Any]:
    """Declares a function as node `id`, which does what `summary` says, at `version`. A `live`
    node may run on every frame of a stream, so it must be quick. A run that takes longer than
    `timeout_s`, or than the host's limit if there is none, is stopped. The function itself
    isn't changed, so it can be called and tested as any other."""

    def declare(function: Callable[..., Any]) -> Callable[..., Any]:
        if id in _NODES:
            raise ValueError(f"node `{id}` is declared twice")
        try:
            made = Node.of(
                id, summary, function, version=version, live=live, timeout_s=timeout_s
            )
        except TypeError as e:
            raise TypeError(f"node `{id}`: {e}") from e
        _NODES[id] = made
        return function

    return declare


def declared() -> dict[str, Node]:
    """Every node declared so far, by its ID."""
    return dict(_NODES)
