"""Functions as nodes: the descriptor the host is told of one, what is refused, and how it runs."""

from typing import Annotated

import numpy as np
import pytest

from tetera_ext import Between, Error, Image, Mask, Raw, node, nodes
from tetera_ext.nodes import Node
from tetera_ext.ports import PortType
from tetera_ext.schema import ParameterError

# `tetera_core::schema`'s keywords: what a parameters' schema may say, for the host to check it.
KEYWORDS = {
    "$ref", "type", "enum", "const", "minimum", "maximum", "exclusiveMinimum",
    "exclusiveMaximum", "minLength", "maxLength", "items", "prefixItems", "minItems",
    "maxItems", "uniqueItems", "required", "properties", "additionalProperties", "allOf",
    "anyOf", "oneOf", "not", "$schema", "$defs", "$comment", "title", "description",
    "default", "examples", "deprecated", "readOnly", "writeOnly", "format",
}  # fmt: skip


def described(function):
    return Node.of("a.b", "Does it.", function).descriptor()


def image(name, **more):
    return {"name": name, "type": {"kind": "image", **more}, "summary": "An image."}


def test_a_function_describes_itself_as_a_descriptor():
    @node("example.threshold", "Keeps the samples above a level.", version="3.1.0")
    def threshold(
        picture: Image(channels=1, sample="u8"), *, level: Annotated[int, Between(0, 255)] = 9
    ) -> Image(like="picture"):
        return picture

    assert list(nodes.declared()) == ["example.threshold"]
    assert nodes.declared()["example.threshold"].describe() == {
        "descriptor": {
            "id": "example.threshold",
            "version": "3.1.0",
            "summary": "Keeps the samples above a level.",
            "inputs": [image("picture", channels=1, sample="u8")],
            "outputs": [
                {
                    "name": "image",
                    "type": {"kind": "image"},
                    "follows": "picture",
                    "summary": "An image.",
                }
            ],
            "parameters": {
                "type": "object",
                "properties": {
                    "level": {"type": "integer", "minimum": 0, "maximum": 255, "default": 9}
                },
                "required": [],
                "additionalProperties": False,
            },
            "backends": "cpu",
            "live": False,
            "stateful": False,
        }
    }
    # The function is as it was, so that its author can test it.
    assert threshold("x") == "x"


def test_each_kind_of_port():
    def f(
        a: Image,
        b: Raw,
        c: float,
        d: dict,
        e: Mask,
        f: Image(summary="The dark."),
        g: Annotated[float, "The gain."],
        h: Mask(summary="Where."),
    ) -> float: ...

    inputs = described(f)["inputs"]
    kinds = [p["type"]["kind"] for p in inputs]
    assert kinds == ["image", "raw", "scalar", "table", "mask", "image", "scalar", "mask"]
    assert [p["name"] for p in inputs] == list("abcdefgh")
    assert inputs[0] == image("a")
    assert [inputs[i]["summary"] for i in (5, 6, 7)] == ["The dark.", "The gain.", "Where."]
    assert all(p["summary"] for p in inputs)


def test_one_output_has_its_kinds_name_and_several_have_their_own():
    def to_image() -> Image(sample="u8", channels=3): ...
    def to_raw() -> Raw: ...
    def to_mask() -> Mask: ...
    def to_number() -> float: ...
    def to_table() -> dict: ...
    def to_two() -> {"mask": Mask, "count": float}: ...

    names = [
        [p["name"] for p in described(f)["outputs"]]
        for f in (to_image, to_raw, to_mask, to_number, to_table, to_two)
    ]
    assert names == [["image"], ["raw"], ["mask"], ["number"], ["table"], ["mask", "count"]]
    assert described(to_two)["outputs"][0]["type"] == {"kind": "mask"}


def no_hint(a) -> float: ...
def no_output(a: Image): ...
def none_output(a: Image) -> None: ...
def empty_output(a: Image) -> {}: ...
def any_number(*a: Image) -> float: ...
def any_named(**a: int) -> float: ...
def input_default(a: Image = None) -> float: ...
def input_like(a: Image, b: Image(like="a")) -> float: ...
def like_nothing(a: Image) -> Image(like="b"): ...
def open_output(a: float) -> Image(channels=3): ...
def odd_input(a: int) -> float: ...
def odd_output(a: Image) -> list: ...
def odd_summary(a: Annotated[float, 5]) -> float: ...
def capital(A: Image) -> float: ...
def capital_later(aB: Image) -> float: ...
def capital_output(a: Image) -> {"Out": float}: ...
def odd_parameter(a: Image, *, p: list) -> float: ...
def no_parameter_hint(a: Image, *, p=1) -> float: ...


@pytest.mark.parametrize(
    ("function", "why"),
    [
        (no_hint, "`a` has no type hint"),
        (no_output, "it has no hint of what it returns"),
        (none_output, "it has no hint of what it returns"),
        (empty_output, "it returns nothing"),
        (any_number, "takes any number of them"),
        (any_named, "takes any number of them"),
        (input_default, "input `a` has a default"),
        (input_like, "input `b` is like another"),
        (like_nothing, "output `image` follows `b`, which is no input"),
        (open_output, "output `image` leaves its type open, and follows no input"),
        (odd_input, "`a` can't be <class 'int'>: it is an Image, Raw, Mask, float or dict"),
        (odd_output, "can't be <class 'list'>"),
        (odd_summary, "`a` is annotated with 5"),
        (capital, "input `A` isn't a lower-case word"),
        (capital_later, "input `aB` isn't a lower-case word"),
        (capital_output, "output `Out` isn't a lower-case word"),
        (odd_parameter, "parameter `p` can't be of type"),
        (no_parameter_hint, "`p` has no type hint"),
    ],
)
def test_a_function_that_cant_be_a_node_is_refused_naming_it(function, why):
    with pytest.raises(TypeError) as caught:
        node("a.b", "Does it.")(function)
    assert str(caught.value).startswith("node `a.b`: ") and why in str(caught.value)
    assert nodes.declared() == {}


def f() -> float: ...


@pytest.mark.parametrize(
    "id", ["Bad", "a", "a.", ".a", "a..b", "a.B", "a-b.c", "á.b", "a.b ", "", 3]
)
def test_an_id_is_lower_case_words_joined_by_dots(id):
    with pytest.raises(TypeError, match="an id is lower-case words joined by dots"):
        node(id, "Does it.")(f)


@pytest.mark.parametrize("id", ["a.b", "tetera.crop", "my_lab.find_2_cells.v2"])
def test_an_id_that_will_do(id):
    node(id, "Does it.")(f)
    assert nodes.declared()[id].id == id


@pytest.mark.parametrize("version", ["1.0.0", "0.1.0-alpha.1", "2.10.3+build.5", "1.0.0-rc.1+x"])
def test_a_version_is_a_semantic_one(version):
    assert Node.of("a.b", "", f, version=version).descriptor()["version"] == version


@pytest.mark.parametrize(
    "version", ["1", "1.0", "01.0.0", "1.0.0-", "1.0.0-01", "v1.0.0", "1.0.0 ", "１.0.0", 1]
)
def test_a_version_that_isnt_semantic_is_refused(version):
    with pytest.raises(TypeError, match="its version is a semantic version such as `1.0.0`"):
        Node.of("a.b", "", f, version=version)


def test_a_node_says_what_it_does_in_a_text():
    with pytest.raises(TypeError, match="it says what it does in a text"):
        node("a.b", None)(f)


def test_hints_written_as_text_are_read():
    # As `from __future__ import annotations` makes every hint.
    def g(a: "Image(channels=3)", *, level: "int" = 1) -> "float": ...

    told = described(g)
    assert told["inputs"] == [image("a", channels=3)]
    assert told["parameters"]["properties"]["level"]["type"] == "integer"


def test_an_image_is_one_the_pipeline_has():
    for channels in (None, 1, 3, 4):
        Image(channels=channels)
    with pytest.raises(ValueError, match="1, 3 or 4 channels, not 2"):
        Image(channels=2)
    with pytest.raises(ValueError, match="u8, u16, f32, not 'f64'"):
        Image(sample="f64")


def test_a_node_is_declared_once():
    node("a.b", "One.")(f)
    with pytest.raises(ValueError, match="node `a.b` is declared twice"):
        node("a.b", "Another.")(f)
    assert nodes.declared()["a.b"].summary == "One."


def test_a_live_node_says_so():
    node("a.quick", "Quick.", live=True)(f)
    assert nodes.declared()["a.quick"].descriptor()["live"] is True
    with pytest.raises(TypeError, match="whether it runs live is True or False, not 1"):
        node("a.b", "B.", live=1)(f)


def test_a_node_may_have_a_limit_of_its_own():
    node("a.slow", "Slow.", timeout_s=90)(f)
    assert nodes.declared()["a.slow"].describe()["timeout_s"] == 90
    assert "timeout_s" not in Node.of("a.b", "", f).describe()
    for bad in (0, -1, float("nan"), float("inf"), True, "5"):
        with pytest.raises(TypeError, match="its limit is a time in seconds above 0"):
            node("a.bad", "Bad.", timeout_s=bad)(f)


def test_it_is_run_with_its_inputs_and_parameters():
    def g(a: float, b: float, *, times: int = 2) -> float:
        return (a - b) * times

    made = Node.of("a.b", "", g)
    assert made.run([5.0, 1.0], {}) == [8.0]
    assert made.run([5.0, 1.0], {"times": 3}) == [12.0]
    with pytest.raises(Error, match="node `a.b` takes 2 inputs, not 1") as caught:
        made.run([5.0], {})
    assert caught.value.kind == "invalid_argument"
    with pytest.raises(ParameterError, match="no parameter `time`"):
        made.run([5.0, 1.0], {"time": 3})


def test_several_outputs_are_a_tuple_of_as_many():
    def two(a: float) -> {"x": float, "y": float}:
        return (a, 2 * a) if a > 0 else a

    made = Node.of("a.b", "", two)
    assert made.run([1.0], {}) == [1.0, 2.0]
    with pytest.raises(Error, match="has 2 outputs, so it returns a tuple of them, not a `float`"):
        made.run([-1.0], {})

    def three(a: float) -> {"x": float, "y": float}:
        return a, a, a

    with pytest.raises(Error, match="node `a.b` gave 3 outputs, not 2") as caught:
        Node.of("a.b", "", three).run([1.0], {})
    assert caught.value.kind == "internal"

    # One output is never taken apart: a tuple is then a mistake of its own.
    def one(a: float) -> float:
        return (a,)

    assert Node.of("a.b", "", one).run([1.0], {}) == [(1.0,)]


def test_an_output_like_an_input_takes_what_its_type_leaves_open_from_it():
    def g(a: Image, b: Raw) -> {
        "same": Image(like="a"),
        "deeper": Image(sample="f32", like="a"),
        "from_raw": Image(channels=3, like="b"),
        "mask": Mask,
    }: ...

    made = Node.of("a.b", "", g)
    rgb8 = PortType("image", 3, "u8")
    assert made.output_types([rgb8, PortType("raw")]) == [
        rgb8,
        PortType("image", 3, "f32"),
        PortType("image", 3, None),
        PortType("mask"),
    ]


def test_a_parameters_schema_is_within_what_the_host_checks():
    def g(
        a: float,
        *,
        on: bool = True,
        n: Annotated[int, Between(1, 9), "How many."] = 3,
        gain: float | None = None,
        name: str = "x",
        mode: Annotated[str, "How."] = "a",
        pick: Annotated[int, "Which."] | None = None,
    ) -> float: ...

    told = described(g)["parameters"]

    def keywords(schema):
        found = set(schema)
        for key in ("properties",):
            for inner in schema.get(key, {}).values():
                found |= keywords(inner)
        return found

    assert told["type"] == "object"
    assert keywords(told) <= KEYWORDS


def test_a_numpy_function_is_a_node_too():
    @node("a.invert", "Inverted.")
    def invert(image: Image(sample="u8")) -> Image(like="image"):
        return 255 - image

    (made,) = nodes.declared()["a.invert"].run([np.array([[0, 255]], dtype="u1")], {})
    assert made.tolist() == [[255, 0]]
