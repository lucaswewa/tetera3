"""Port types as `tetera-node-api`'s: their JSON, their words, what a port takes, and an output's
type that follows an input's. The cases are the Rust crate's own."""

import pytest

from tetera_ext.ports import PortType

RGB16 = PortType("image", 3, "u16")


@pytest.mark.parametrize(
    ("type", "phrase", "json"),
    [
        (PortType("raw"), "a raw mosaic", {"kind": "raw"}),
        (PortType("mask"), "a mask", {"kind": "mask"}),
        (PortType("scalar"), "a scalar", {"kind": "scalar"}),
        (PortType("table"), "a table", {"kind": "table"}),
        (PortType("image"), "an image", {"kind": "image"}),
        (RGB16, "an image of 3 channels of u16", {"kind": "image", "channels": 3, "sample": "u16"}),
        (PortType("image", 1), "an image of 1 channel", {"kind": "image", "channels": 1}),
        (PortType("image", None, "f32"), "an image of f32", {"kind": "image", "sample": "f32"}),
    ],
)
def test_each_type_has_its_words_and_its_json(type, phrase, json):
    assert (str(type), type.json()) == (phrase, json)


@pytest.mark.parametrize(
    ("made", "why"),
    [
        (("video",), "a port carries one of raw, image, mask, scalar, table, not 'video'"),
        (("encoded",), "not 'encoded'"),
        (("image", 2), "an image has 1, 3 or 4 channels, not 2"),
        (("image", None, "f64"), "an image's samples are u8, u16, f32, not 'f64'"),
        (("mask", 1), "only an image has channels and samples, not mask"),
    ],
)
def test_a_type_the_pipeline_hasnt_is_refused(made, why):
    with pytest.raises(ValueError, match=why):
        PortType(*made)


def test_a_port_takes_what_it_leaves_open_and_nothing_else():
    any_u8 = PortType("image", None, "u8")
    assert PortType("image").accepts(RGB16) and any_u8.accepts(PortType("image", 4, "u8"))
    assert not any_u8.accepts(RGB16)
    assert not PortType("image", 1).accepts(RGB16)
    assert PortType("raw").accepts(PortType("raw"))
    assert not PortType("raw").accepts(PortType("image", 1, "u8"))
    assert not PortType("image").accepts(PortType("mask"))


def test_only_an_image_may_leave_its_type_open():
    assert RGB16.is_concrete() and PortType("raw").is_concrete()
    assert not PortType("image").is_concrete() and not PortType("image", None, "u8").is_concrete()


def test_an_output_takes_what_its_type_leaves_open_from_the_input_it_follows():
    assert PortType("image").following(RGB16) == RGB16
    assert PortType("image", None, "f32").following(RGB16) == PortType("image", 3, "f32")
    assert PortType("image").following(PortType("raw")) == PortType("image")
    assert PortType("mask").following(RGB16) == PortType("mask")
