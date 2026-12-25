"""A step's inputs and outputs, between messages and Python. The host here is the fake host's
memory: it makes the mappings an input is in, and those an output asks for."""

import math
import re

import numpy as np
import pytest
from fake_host import Memory, image, mask, raster_of, raw

from tetera_ext import Error, values
from tetera_ext.ports import PortType
from tetera_ext.values import Raw


class Asking:
    """A host that answers `output` with new memory, its rows `padding` bytes longer than they
    need be, and keeps what was asked."""

    def __init__(self, memory: Memory, padding: int = 0) -> None:
        self.memory = memory
        self.padding = padding
        self.asked: list[dict] = []

    def ask(self, type: str, **fields):
        assert type == "output"
        self.asked.append(fields)
        return self.memory.output(fields, self.padding)


@pytest.fixture
def memory():
    made = Memory()
    yield made
    made.close()


@pytest.fixture
def host(memory):
    return Asking(memory)


IMAGES = [
    np.arange(6, dtype="u1").reshape(2, 3),
    np.arange(24, dtype="<u2").reshape(2, 4, 3),
    np.linspace(-1, 1, 8, dtype="<f4").reshape(1, 2, 4),
]


@pytest.mark.parametrize("array", IMAGES)
@pytest.mark.parametrize(("pitch", "offset"), [(0, 0), (64, 0), (40, 24)])
def test_an_image_is_read_where_it_is_and_cant_be_written(memory, array, pitch, offset):
    sent = memory.put(array, raster_of(array), pitch=pitch, offset=offset)
    got, kind = values.read(sent)
    assert got.dtype == array.dtype and np.array_equal(got, array)
    assert kind == PortType("image", raster_of(array)["kind"]["channels"], kind.sample)
    with pytest.raises(ValueError, match="read-only"):
        got[0, 0] = 1


@pytest.mark.parametrize("array", IMAGES)
@pytest.mark.parametrize("padding", [0, 12])
def test_an_image_is_written_into_memory_asked_of_the_host(memory, array, padding):
    host = Asking(memory, padding)
    expected = PortType("image")
    said = values.write(host, 2, array, expected)
    assert host.asked == [{"index": 2, "raster": raster_of(array)}]
    assert said["kind"] == "raster" and said["raster"] == raster_of(array)
    assert said["pitch"] == array.shape[1] * array.itemsize * (array.shape[2:] or (1,))[0] + padding
    assert np.array_equal(memory.samples(said), array)


def test_an_array_that_isnt_in_one_piece_is_written_in_order(host, memory):
    whole = np.arange(24, dtype="<u2").reshape(4, 6)
    for array in (whole[::2, ::-1], whole.T, np.asfortranarray(whole)):
        said = values.write(host, 0, array, PortType("image"))
        assert np.array_equal(memory.samples(said), array)


def test_a_third_axis_of_one_is_one_channel(host, memory):
    array = np.arange(6, dtype="u1").reshape(2, 3, 1)
    said = values.write(host, 0, array, PortType("image", 1, "u8"))
    assert said["raster"] == image(3, 2, 1, "u8")
    assert np.array_equal(memory.samples(said), array[:, :, 0])


@pytest.mark.parametrize("pattern", values.PATTERNS)
@pytest.mark.parametrize(("sample", "bits"), [("u8", 8), ("u16", 12), ("u16", 16)])
def test_a_raw_mosaic_goes_both_ways(host, memory, pattern, sample, bits):
    sites = np.arange(8, dtype=values.SAMPLES[sample]).reshape(2, 4)
    said = values.write(host, 0, Raw(sites, pattern, bits), PortType("raw"))
    assert said["raster"] == raw(4, 2, pattern, bits, sample)
    assert np.array_equal(memory.samples(said), sites)
    got, kind = values.read(said)
    assert (got.pattern, got.significant_bits, kind) == (pattern, bits, PortType("raw"))
    assert np.array_equal(got.sites, sites) and not got.sites.flags.writeable


def test_a_mask_goes_both_ways_and_may_be_given_as_bool(host, memory):
    where = np.array([[True, False, True], [False, False, True]])
    said = values.write(host, 0, where, PortType("mask"))
    assert said["raster"] == mask(3, 2)
    assert memory.samples(said).tolist() == [[255, 0, 255], [0, 0, 255]]
    got, kind = values.read(said)
    assert kind == PortType("mask") and got.dtype == np.dtype("u1")
    assert got.tolist() == [[255, 0, 255], [0, 0, 255]]
    marked = np.array([[0, 7]], dtype="u1")
    assert memory.samples(values.write(host, 0, marked, PortType("mask"))).tolist() == [[0, 7]]


@pytest.mark.parametrize(
    ("number", "sent"),
    [
        (1.5, 1.5),
        (3, 3.0),
        (np.float32(0.25), 0.25),
        (np.uint16(7), 7.0),
        (math.inf, "inf"),
        (-math.inf, "-inf"),
        (math.nan, "nan"),
    ],
)
def test_a_scalar_goes_both_ways(number, sent):
    one = values.write(None, 0, number, PortType("scalar"))
    assert one == {"kind": "scalar", "value": sent}
    got, kind = values.read(one)
    assert type(got) is float and kind == PortType("scalar")
    assert got == number or (math.isnan(got) and math.isnan(number))


def test_a_table_goes_both_ways_as_json_holds_it():
    made = {
        "count": np.int64(3),
        "mean": np.float32(0.5),
        "ok": np.True_,
        "cells": [{"x": 1, "y": (2.5, None)}],
        "name": "a",
    }
    said = values.write(None, 0, made, PortType("table"))
    assert said == {
        "kind": "table",
        "value": {
            "count": 3,
            "mean": 0.5,
            "ok": True,
            "cells": [{"x": 1, "y": [2.5, None]}],
            "name": "a",
        },
    }
    assert values.read(said) == (said["value"], PortType("table"))


@pytest.mark.parametrize(
    ("made", "expected", "why"),
    [
        (None, "scalar", "the output is a scalar, but it gave nothing"),
        (True, "scalar", "is a scalar, but it gave a bool"),
        (np.True_, "scalar", "is a scalar, but it gave a bool"),
        ("text", "scalar", "is a scalar, but it gave a str"),
        ([1, 2], "table", "is a table, but it gave a list"),
        ({"n": math.nan}, "table", "is a table, and JSON has no nan"),
        ({"n": {1, 2}}, "table", "is a table, and JSON holds no set"),
        ({1: 2}, "table", "is a table, and its keys are text, not 1"),
        (np.zeros((2, 2)), "image", "is an image, but it gave an array of float64 in 2 axes"),
        (np.zeros((2, 2), dtype=">u2"), "image", "is an image, but it gave an array of >u2"),
        (np.zeros(4, dtype="u1"), "image", "but it gave an array of uint8 in 1 axes"),
        (np.zeros((1, 2, 3, 4), dtype="u1"), "image", "but it gave an array of uint8 in 4 axes"),
        (np.zeros((2, 2, 2), dtype="u1"), "image", "but it gave an array of uint8 in 3 axes"),
        (np.zeros((0, 2), dtype="u1"), "image", "the output needs pixels, not 2 × 0"),
        (np.zeros((2, 2), dtype="u1"), "mask_u16", "is an image of u16, but it gave an image"),
        (np.zeros((2, 2), dtype="u1"), "raw", "is a raw mosaic, but it gave an image of 1"),
        (Raw(np.zeros((2, 2), dtype="<f4"), "RGGB", 8), "raw", "u8 or u16 in 2 axes, not float32"),
        (Raw(np.zeros((2, 2, 1), dtype="<u2"), "RGGB", 8), "raw", "not uint16 in 3"),
        (Raw(np.zeros((2, 2), dtype="<u2"), "rggb", 8), "raw", "pattern is one of RGGB"),
        (Raw(np.zeros((2, 2), dtype="u1"), "RGGB", 9), "raw", "8-bit sites has 1 to 8"),
        (Raw(np.zeros((2, 2), dtype="<u2"), "RGGB", 0), "raw", "16-bit sites has 1 to 16"),
        (Raw(np.zeros((2, 2), dtype="<u2"), "RGGB", True), "raw", "significant bits, not True"),
        (np.zeros((2, 2), dtype="<u2"), "mask", "is a mask, but it gave an image of 1 channel"),
        (Raw(np.zeros((2, 2), dtype="u1"), "RGGB", 8), "mask", "is a mask, but it gave a raw"),
    ],
)
def test_what_isnt_its_output_is_refused_before_the_host_is_asked(host, made, expected, why):
    port = {
        "mask_u16": PortType("image", None, "u16"),
        "image": PortType("image"),
    }.get(expected) or PortType(expected)
    with pytest.raises(Error, match=re.escape(why)) as caught:
        values.write(host, 0, made, port)
    assert caught.value.kind == "internal"
    assert host.asked == []


def test_an_image_of_another_type_than_its_port_is_refused(host):
    rgb16 = np.zeros((2, 2, 3), dtype="<u2")
    with pytest.raises(Error) as caught:
        values.write(host, 0, rgb16, PortType("image", 3, "u8"), "node `a.b`'s output `out`")
    assert caught.value.message == (
        "node `a.b`'s output `out` is an image of 3 channels of u8, "
        "but it gave an image of 3 channels of u16"
    )


def test_memory_the_host_gives_that_isnt_any_is_refused(memory):
    class Odd:
        def ask(self, type, **fields):
            return "somewhere"

    with pytest.raises(Error, match="the host gave 'somewhere' for the output's memory"):
        values.write(Odd(), 0, np.zeros((1, 1), dtype="u1"), PortType("image"))


def test_a_whole_number_comes_as_a_float():
    got, _ = values.read({"kind": "scalar", "value": 3})
    assert type(got) is float


@pytest.mark.parametrize(
    ("value", "why"),
    [
        ({"kind": "video"}, "an input of kind 'video'"),
        ("scalar", "an input is an object, not 'scalar'"),
        ({"kind": "scalar", "value": "NaN"}, "'NaN' isn't a number"),
        ({"kind": "scalar", "value": True}, "a scalar is a number, not True"),
        ({"kind": "scalar"}, "a scalar is a number, not None"),
        ({"kind": "table", "value": [1]}, "a table is an object, not [1]"),
    ],
)
def test_an_input_that_isnt_one_is_refused(value, why):
    with pytest.raises(Error, match=re.escape(why)) as caught:
        values.read(value)
    assert caught.value.kind == "invalid_argument"


@pytest.mark.parametrize(
    ("raster", "why"),
    [
        (None, "a raster is described by its kind and size, not None"),
        ({"kind": "image"}, "a raster is described by its kind and size"),
        ({**image(2, 2, 1, "u8"), "width": 0}, "a raster needs pixels, not 0 × 2"),
        ({**image(2, 2, 1, "u8"), "height": 2**32}, "not 2 × 4294967296"),
        ({**image(2, 2, 1, "u8"), "width": 2.0}, "not 2.0 × 2"),
        (image(2, 2, 2, "u8"), "an image has 1, 3 or 4 channels, not 2"),
        (image(2, 2, 1, "f64"), "an image's samples are u8, u16 or f32, not 'f64'"),
        (raw(2, 2, "RGGB", 12, "f32"), "a mosaic's sites are u8 or u16, not 'f32'"),
        (raw(2, 2, "rggb", 12, "u16"), "a mosaic's pattern is one of RGGB, GRBG, GBRG, BGGR"),
        (raw(2, 2, "RGGB", 17, "u16"), "a mosaic of 16-bit sites has 1 to 16"),
        (raw(2, 2, "RGGB", 9, "u8"), "a mosaic of 8-bit sites has 1 to 8 significant bits, not 9"),
        (
            {"kind": {"kind": "encoded", "format": "jpeg"}, "width": 2, "height": 2},
            "a raster is a raw mosaic, an image or a mask, not 'encoded'",
        ),
    ],
)
def test_a_raster_that_isnt_one_is_refused(memory, raster, why):
    sent = memory.put(np.zeros((2, 2), dtype="u1"), mask(2, 2))
    with pytest.raises(Error, match=re.escape(why)) as caught:
        values.read(sent | {"raster": raster})
    assert caught.value.kind == "invalid_argument"


@pytest.mark.parametrize(
    ("change", "why"),
    [
        ({"mapping": None}, "a raster's mapping is its name and length, not None"),
        ({"mapping": {"length": 16}}, "a mapping's name is a text, not None"),
        ({"mapping": {"name": "Local\\tetera-x", "length": 0}}, "length is a whole number"),
        ({"offset": -1}, "a raster's offset is a whole number of bytes, not -1"),
        ({"offset": 1.0}, "a raster's offset is a whole number of bytes, not 1.0"),
        ({"pitch": 0}, "a raster's pitch is a whole number of bytes, not 0"),
        ({"pitch": 3}, "a pitch of 3 bytes is shorter than a row of 4"),
    ],
)
def test_where_a_raster_is_must_be_said_whole(memory, change, why):
    sent = memory.put(np.zeros((2, 4), dtype="u1"), mask(4, 2))
    with pytest.raises(Error, match=re.escape(why)):
        values.read(sent | change)
