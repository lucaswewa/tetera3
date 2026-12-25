"""Nodes of every kind of value, for P2.11b's tests: images of each sample type, a raw mosaic,
a mask, scalars and tables."""

from typing import Annotated

import numpy as np
from tetera_ext import Between, Error, Image, Mask, Raw, node


@node("fixture.invert", "Inverts an image of bytes.", live=True)
def invert(image: Image(sample="u8")) -> Image(like="image"):
    return 255 - image


@node("fixture.scale", "Scales an image of floats, of any channels.")
def scale(
    image: Image(sample="f32"), *, by: Annotated[float, Between(-100, 100), "The factor."] = 2.0
) -> Image(like="image"):
    return (image * np.float32(by)).astype("float32")


@node("fixture.halve", "Halves a mosaic's sites, and its significant bits with them.")
def halve(raw: Raw) -> Raw:
    return Raw(raw.sites // 2, raw.pattern, max(raw.significant_bits - 1, 1))


@node("fixture.bright", "Marks the pixels of a grey image of words above a level.")
def bright(image: Image(channels=1, sample="u16"), *, level: int = 1000) -> Mask:
    return np.where(image > level, 255, 0).astype("uint8")


@node("fixture.area", "Counts a mask's pixels inside.")
def area(mask: Mask) -> float:
    return float(np.count_nonzero(mask))


@node("fixture.add", "Adds two numbers.")
def add(a: float, b: float) -> float:
    return a + b


@node("fixture.measure", "Measures an image: its size, its mean, and its extremes.")
def measure(image: Image) -> {"table": dict, "mean": float}:
    table = {
        "width": image.shape[1],
        "height": image.shape[0],
        "channels": 1 if image.ndim == 2 else image.shape[2],
        "least": float(image.min()),
        "most": float(image.max()),
    }
    return table, float(image.mean())


@node("fixture.keys", "The keys of a table, and how many there are.")
def keys(table: dict) -> {"table": dict, "count": float}:
    return {"keys": sorted(table)}, float(len(table))


@node("fixture.both", "An image of bytes, as it is and inverted.")
def both(image: Image(sample="u8")) -> {"same": Image(like="image"), "inverted": Image(like="image")}:
    return image.copy(), 255 - image


@node("fixture.picky", "Refuses a level it doesn't like, saying where.")
def picky(x: float, *, level: int = 1) -> float:
    if level == 13:
        error = Error.invalid_argument("13 is unlucky")
        error.at = "/level"
        raise error
    return x * level
