"""Tetera3's Python SDK: nodes and workflows written in Python, the panels and card types they
add to the app, and the worker that runs them for the host (ADR-0030).

    import numpy as np
    from tetera_ext import Image, node

    @node("example.invert", "Inverts an image of 8-bit samples.")
    def invert(image: Image(sample="u8")) -> Image(like="image"):
        return 255 - image

Frames come as NumPy arrays that share the host's memory, and go back the same way. A workflow
drives the instrument through the host ([`tetera_ext.workflows`]).
"""

# Before the modules below: the protocol, which they import, tells the host it.
__version__ = "0.1.0"
"""The SDK's version, which a worker tells the host."""

from .errors import Cancelled, Error
from .instrument import (
    Frame,
    Instrument,
    InstrumentError,
    Made,
    Part,
    Parted,
    Parts,
    Plane,
    Point,
    Position,
    Site,
)
from .nodes import Image, Mask, node
from .panels import card_type, panel
from .schema import Between
from .values import Raw
from .workflows import Outcome, workflow

__all__ = [
    "Between",
    "Cancelled",
    "Error",
    "Frame",
    "Image",
    "Instrument",
    "InstrumentError",
    "Made",
    "Mask",
    "Outcome",
    "Part",
    "Parted",
    "Parts",
    "Plane",
    "Point",
    "Position",
    "Raw",
    "Site",
    "__version__",
    "card_type",
    "node",
    "panel",
    "workflow",
]
