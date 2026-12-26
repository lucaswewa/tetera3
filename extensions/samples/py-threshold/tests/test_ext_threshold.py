"""The node, run without the server: as a function, and as the SDK tells the host of it."""

import numpy as np
import pytest

from tetera_ext import Error
from tetera_ext.nodes import declared

from ext_threshold import threshold


def test_the_samples_above_the_level_of_the_brightest_are_kept_and_counted():
    image = np.array([[0, 10], [100, 200]], dtype="uint8")
    out, kept = threshold(image, level=0.25)
    assert out.tolist() == [[0, 0], [100, 200]]
    assert out.dtype == np.uint8
    assert kept == 2


def test_any_image_keeps_its_type_and_its_channels():
    rgb = np.full((2, 3, 3), 4095, dtype="uint16")
    rgb[0, 0] = 100
    out, kept = threshold(rgb, level=0.5)
    assert out.dtype == np.uint16 and out.shape == (2, 3, 3)
    assert out[0, 0].tolist() == [0, 0, 0] and out[1, 2].tolist() == [4095] * 3
    assert kept == 15
    out, _ = threshold(np.array([[0.5, 1.0]], dtype="float32"), level=0.75)
    assert out.tolist() == [[0.0, 1.0]]


def test_at_a_level_of_1_nothing_is_kept():
    out, kept = threshold(np.array([[1, 2], [3, 4]], dtype="uint8"), level=1.0)
    assert not out.any() and kept == 0


def test_it_may_run_in_the_live_view_and_its_level_is_checked():
    node = declared()["samples.threshold"]
    assert node.live
    assert [port.name for port in node.inputs] == ["image"]
    assert [port.name for port in node.outputs] == ["image", "kept"]
    with pytest.raises(Error):
        node.run([np.zeros((1, 1), dtype="uint8")], {"level": 2.0})
