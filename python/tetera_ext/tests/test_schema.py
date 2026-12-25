"""A node's parameters: their schema from type hints, and what is given checked against them."""

import math
from typing import Annotated, Literal, Optional, Union

import pytest

from tetera_ext import Between, Error
from tetera_ext import schema
from tetera_ext.schema import Parameter, ParameterError

SCHEMAS = [
    (bool, {"type": "boolean"}),
    (int, {"type": "integer"}),
    (float, {"type": "number"}),
    (str, {"type": "string"}),
    (int | None, {"type": ["integer", "null"]}),
    (Optional[float], {"type": ["number", "null"]}),
    (Literal["a", "b"], {"enum": ["a", "b"]}),
    (Literal[1, 2] | None, {"enum": [1, 2, None]}),
    (Annotated[str, "What it is for."], {"type": "string", "description": "What it is for."}),
    (Annotated[float, Between(0, 1.5)], {"type": "number", "minimum": 0, "maximum": 1.5}),
    (
        Annotated[int | None, Between(1, 3), "Few."],
        {"type": ["integer", "null"], "minimum": 1, "maximum": 3, "description": "Few."},
    ),
    (
        Annotated[int, Between(1, 3), "Few."] | None,
        {"type": ["integer", "null"], "minimum": 1, "maximum": 3, "description": "Few."},
    ),
]


@pytest.mark.parametrize(("hint", "expected"), SCHEMAS)
def test_each_hint_has_its_schema(hint, expected):
    assert Parameter.of("p", hint).schema() == expected


def test_a_default_is_in_the_schema_even_none():
    assert Parameter.of("p", int, 3).schema() == {"type": "integer", "default": 3}
    assert Parameter.of("p", int | None, None).schema()["default"] is None
    assert "default" not in Parameter.of("p", int | None).schema()


@pytest.mark.parametrize(
    ("hint", "why"),
    [
        (list, "can't be of type"),
        (dict[str, int], "can't be of type"),
        ("int", "can't be of type"),
        (int | str, "more than one type"),
        (Union[int, float, None], "more than one type"),
        (Literal[1, "a"], "aren't all of one plain type"),
        (Literal[None], "aren't all of one plain type"),
        (Annotated[str, Between(0, 1)], "isn't a number"),
        (Annotated[bool, Between(0, 1)], "isn't a number"),
        (Annotated[int, 5], "is annotated with 5"),
        (Annotated[float, Between(0, math.inf)], "is between two finite numbers"),
        (Annotated[float, Between(math.nan, 1)], "is between two finite numbers"),
        (Annotated[float, Between("0", 1)], "is between two finite numbers"),
    ],
)
def test_a_hint_that_wont_do_is_refused(hint, why):
    with pytest.raises(TypeError, match=why):
        Parameter.of("p", hint)


@pytest.mark.parametrize(
    ("hint", "default"),
    [(int, "3"), (int, None), (int, 1.0), (Literal["a"], "b"), (Annotated[int, Between(0, 5)], 6)],
)
def test_a_default_that_wont_do_is_refused(hint, default):
    with pytest.raises(TypeError, match="its default won't do"):
        Parameter.of("p", hint, default)


@pytest.mark.parametrize(
    ("hint", "value", "taken"),
    [
        (bool, True, True),
        (int, 3, 3),
        (float, 2.5, 2.5),
        (float, 2, 2.0),
        (str, "x", "x"),
        (int | None, None, None),
        (Literal[1, 2], 2, 2),
        (Literal["a"] | None, None, None),
        (Annotated[int, Between(0, 5)], 0, 0),
        (Annotated[int, Between(0, 5)], 5, 5),
        (Annotated[float, Between(0, 1)], 1, 1.0),
        (Annotated[int | None, Between(0, 5)], None, None),
    ],
)
def test_a_value_that_will_do_is_taken(hint, value, taken):
    got = Parameter.of("p", hint).check(value)
    assert got == taken and type(got) is type(taken)


@pytest.mark.parametrize(
    ("hint", "value", "why"),
    [
        (bool, 1, "`p` is boolean, not 1"),
        (int, True, "`p` is integer, not True"),
        (int, 1.0, "`p` is integer, not 1.0"),
        (float, True, "`p` is number, not True"),
        (float, "1", "`p` is number, not '1'"),
        (float, float("nan"), "`p` is a finite number, not nan"),
        (float, float("inf"), "`p` is a finite number, not inf"),
        (str, None, "`p` is string, not None"),
        (Literal[1, 2], 3, "`p` is one of 1, 2, not 3"),
        (Literal[1, 2], True, "`p` is one of 1, 2, not True"),
        (Literal[1, 2], 1.0, "`p` is one of 1, 2, not 1.0"),
        (Literal["a"], None, "`p` is one of 'a', not None"),
        (Annotated[int, Between(0, 5)], -1, "`p` is between 0 and 5, not -1"),
        (Annotated[float, Between(0, 5)], 5.1, "`p` is between 0 and 5, not 5.1"),
    ],
)
def test_a_value_that_wont_do_is_refused_saying_where(hint, value, why):
    with pytest.raises(ParameterError) as caught:
        Parameter.of("p", hint).check(value)
    assert str(caught.value) == why
    assert (caught.value.kind, caught.value.at) == ("invalid_argument", "/p")
    assert isinstance(caught.value, Error)


PARAMETERS = [Parameter.of("level", int), Parameter.of("mode", Literal["a", "b"], "a")]


def test_parameters_together_have_one_schema():
    assert schema.schema(PARAMETERS) == {
        "type": "object",
        "properties": {
            "level": {"type": "integer"},
            "mode": {"enum": ["a", "b"], "default": "a"},
        },
        "required": ["level"],
        "additionalProperties": False,
    }


def test_parameters_given_are_checked_and_the_rest_are_their_defaults():
    assert schema.check(PARAMETERS, {"level": 3}) == {"level": 3, "mode": "a"}
    assert schema.check(PARAMETERS, {"mode": "b", "level": 3}) == {"level": 3, "mode": "b"}
    assert schema.check([], {}) == {}
    for given, why, at in [
        ({}, "`level` is missing", "/level"),
        ({"level": "x"}, "`level` is integer", "/level"),
        (
            {"level": 1, "leval": 2},
            "there is no parameter `leval`; there are `level`, `mode`",
            "/leval",
        ),
        ({"level": 1, "a/b~c": 2}, "there is no parameter `a/b~c`", "/a~1b~0c"),
        ([1], "parameters are named, not [1]", ""),
        (None, "parameters are named, not None", ""),
    ]:
        with pytest.raises(ParameterError) as caught:
            schema.check(PARAMETERS, given)
        assert str(caught.value).startswith(why)
        assert caught.value.at == at
    with pytest.raises(ParameterError, match="there are none"):
        schema.check([], {"x": 1})
