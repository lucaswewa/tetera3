"""A node's parameters: their JSON Schema, from the function's type hints, and the parameters the
host sends checked against them (ADR-0030).

A parameter is a `bool`, an `int`, a `float`, a `str`, one of some values (`Literal`), or any of
these or nothing (`float | None`). `Annotated` adds what it is for, and a `Between`:

    level: Annotated[int, Between(0, 255), "Samples above it are kept."] = 128

The schema keeps to `tetera_core::schema`'s subset, so the host can check parameters by it too.
"""

import inspect
import math
import types
import typing
from dataclasses import dataclass
from typing import Annotated, Any, Literal, Union

from .errors import Error

_NAMES = {bool: "boolean", int: "integer", float: "number", str: "string"}

# A default that isn't there.
REQUIRED = object()


class ParameterError(Error):
    """Parameters that a node can't take, saying why, and where in them: `at` is a JSON
    Pointer, empty for the whole. Its kind is `invalid_argument`."""

    def __init__(self, message: str, at: str = "") -> None:
        super().__init__("invalid_argument", message)
        self.at = at


@dataclass(frozen=True)
class Between:
    """A number's least and greatest value."""

    least: float
    greatest: float


def pointer(name: str) -> str:
    """The JSON Pointer to the parameter `name`."""
    return "/" + name.replace("~", "~0").replace("/", "~1")


@dataclass(frozen=True)
class Parameter:
    """A parameter of a node."""

    name: str
    type: type | None
    """Its type; none for one of `choices`."""
    choices: tuple[Any, ...] = ()
    optional: bool = False
    """Whether it may be None."""
    between: Between | None = None
    summary: str = ""
    default: Any = REQUIRED

    @classmethod
    def of(cls, name: str, hint: Any, default: Any = REQUIRED) -> "Parameter":
        """The parameter `name`, from its type hint."""
        between, summary = None, ""

        def annotated(hint: Any) -> Any:
            # `Annotated[int, "What."] | None` says the same as `Annotated[int | None, "What."]`.
            nonlocal between, summary
            if typing.get_origin(hint) is Annotated:
                hint, *extras = typing.get_args(hint)
                for extra in extras:
                    if isinstance(extra, Between):
                        between = extra
                    elif isinstance(extra, str):
                        summary = extra
                    else:
                        raise TypeError(f"parameter `{name}` is annotated with {extra!r}")
            return hint

        hint = annotated(hint)
        optional = False
        if typing.get_origin(hint) in (Union, types.UnionType):
            kinds = [k for k in typing.get_args(hint) if k is not type(None)]
            if len(kinds) != 1:
                raise TypeError(f"parameter `{name}` is of more than one type")
            optional = len(kinds) < len(typing.get_args(hint))
            (hint,) = kinds
            hint = annotated(hint)
        choices: tuple[Any, ...] = ()
        if typing.get_origin(hint) is Literal:
            choices = typing.get_args(hint)
            if len({type(c) for c in choices}) != 1 or type(choices[0]) not in _NAMES:
                raise TypeError(f"parameter `{name}`'s values aren't all of one plain type")
            kind = None
        elif hint in _NAMES:
            kind = hint
        else:
            raise TypeError(f"parameter `{name}` can't be of type {hint!r}")
        if between is not None and kind not in (int, float):
            raise TypeError(f"parameter `{name}` isn't a number to be between two others")
        if between is not None and not all(
            type(end) in (int, float) and math.isfinite(end)
            for end in (between.least, between.greatest)
        ):
            raise TypeError(f"parameter `{name}` is between two finite numbers")
        made = cls(name, kind, choices, optional, between, summary, default)
        if default is not REQUIRED:
            try:
                made.check(default)
            except ParameterError as e:
                raise TypeError(f"its default won't do: {e}") from e
        return made

    @classmethod
    def of_function(cls, p: inspect.Parameter) -> "Parameter":
        """A function's keyword-only parameter `p`."""
        if p.annotation is p.empty:
            raise TypeError(f"`{p.name}` has no type hint")
        return cls.of(p.name, p.annotation, REQUIRED if p.default is p.empty else p.default)

    def schema(self) -> dict[str, Any]:
        """Its JSON Schema."""
        if self.choices:
            values = [*self.choices, None] if self.optional else list(self.choices)
            schema: dict[str, Any] = {"enum": values}
        else:
            assert self.type is not None
            name = _NAMES[self.type]
            schema = {"type": [name, "null"] if self.optional else name}
        if self.between is not None:
            schema |= {"minimum": self.between.least, "maximum": self.between.greatest}
        if self.summary:
            schema["description"] = self.summary
        if self.default is not REQUIRED:
            schema["default"] = self.default
        return schema

    def check(self, value: Any) -> Any:
        """`value`, as the function takes it: or why it won't do."""
        at = pointer(self.name)
        if value is None and self.optional:
            return None
        if self.choices:
            # With its type: 1 is not True, nor 1.0.
            if not any(type(c) is type(value) and c == value for c in self.choices):
                these = ", ".join(repr(c) for c in self.choices)
                raise ParameterError(f"`{self.name}` is one of {these}, not {value!r}", at)
            return value
        if self.type is float and type(value) is int:
            value = float(value)
        if type(value) is not self.type:
            assert self.type is not None
            raise ParameterError(f"`{self.name}` is {_NAMES[self.type]}, not {value!r}", at)
        if self.type is float and not math.isfinite(value):
            raise ParameterError(f"`{self.name}` is a finite number, not {value!r}", at)
        if self.between is not None:
            least, greatest = self.between.least, self.between.greatest
            if not least <= value <= greatest:
                raise ParameterError(
                    f"`{self.name}` is between {least} and {greatest}, not {value!r}", at
                )
        return value


def schema(parameters: list[Parameter]) -> dict[str, Any]:
    """The JSON Schema of `parameters` together."""
    return {
        "type": "object",
        "properties": {p.name: p.schema() for p in parameters},
        "required": [p.name for p in parameters if p.default is REQUIRED],
        "additionalProperties": False,
    }


def check(parameters: list[Parameter], given: Any) -> dict[str, Any]:
    """The parameters `given`, checked, with the defaults of those left out."""
    if not isinstance(given, dict):
        raise ParameterError(f"parameters are named, not {given!r}")
    known = [p.name for p in parameters]
    for name in given:
        if name not in known:
            has = ", ".join(f"`{n}`" for n in known) or "none"
            raise ParameterError(f"there is no parameter `{name}`; there are {has}", pointer(name))
    checked = {}
    for p in parameters:
        if p.name in given:
            checked[p.name] = p.check(given[p.name])
        elif p.default is REQUIRED:
            raise ParameterError(f"`{p.name}` is missing", pointer(p.name))
        else:
            checked[p.name] = p.default
    return checked
