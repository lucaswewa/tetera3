"""`samples.threshold`: an image's samples above a level are kept, and the rest are 0.

The level is a fraction of the image's brightest sample, so the node takes any image: a camera's
12 bits in 16-bit samples, as the simulator's live view has them, as much as 8 bits. It is quick,
so it may run in the live view, on every frame."""

from typing import Annotated

import numpy as np

from tetera_ext import Between, Image, node


@node(
    "samples.threshold",
    "Keeps the samples above a level of the brightest, and counts them.",
    live=True,
)
def threshold(
    image: Image(summary="An image, of u8, u16 or f32 samples."),
    *,
    level: Annotated[
        float, Between(0.0, 1.0), "The level, as a fraction of the brightest sample."
    ] = 0.5,
) -> {"image": Image(like="image"), "kept": float}:
    kept = image > level * image.max(initial=0)
    return np.where(kept, image, 0).astype(image.dtype), float(kept.sum())
