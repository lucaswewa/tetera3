"""Tetera3's Python SDK: nodes written in Python, and the worker that runs them for the host
(ADR-0030).

    import numpy as np
    from tetera_ext import Image, node

    @node("example.invert", "Inverts an image of 8-bit samples.")
    def invert(image: Image(sample="u8")) -> Image(like="image"):
        return 255 - image

Frames come as NumPy arrays that share the host's memory, and go back the same way.
"""

from .errors import Error
from .nodes import Image, Mask, node
from .schema import Between
from .values import Raw

__version__ = "0.1.0"
"""The SDK's version, which a worker tells the host."""

__all__ = ["Between", "Error", "Image", "Mask", "Raw", "__version__", "node"]
