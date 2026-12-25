"""What a port carries, as `tetera-node-api`'s `PortType` says it (ADR-0009, ADR-0030): its JSON,
which values a port takes, the type of an output that follows an input, and Tetera3's words for
each, so that a node refused here is refused in the words the host would use.

Of the pipeline's kinds, a Python node's ports carry raw mosaics, images, masks, scalars and
tables. An encoded image has no port here.
"""

from dataclasses import dataclass
from typing import Any

# An image's samples, as the pipeline names them.
SAMPLES = ("u8", "u16", "f32")

# An image's channels a pixel.
CHANNELS = (1, 3, 4)

# The kinds a Python node's ports carry.
KINDS = ("raw", "image", "mask", "scalar", "table")


@dataclass(frozen=True)
class PortType:
    """A port's type: its kind and, for an image, its channels and samples, either left open
    (`None`) on an input to take any."""

    kind: str
    channels: int | None = None
    sample: str | None = None

    def __post_init__(self) -> None:
        if self.kind not in KINDS:
            raise ValueError(f"a port carries one of {', '.join(KINDS)}, not {self.kind!r}")
        if self.kind != "image" and (self.channels, self.sample) != (None, None):
            raise ValueError(f"only an image has channels and samples, not {self.kind}")
        if self.channels not in (None, *CHANNELS):
            raise ValueError(f"an image has 1, 3 or 4 channels, not {self.channels!r}")
        if self.sample not in (None, *SAMPLES):
            these = ", ".join(SAMPLES)
            raise ValueError(f"an image's samples are {these}, not {self.sample!r}")

    def json(self) -> dict[str, Any]:
        """As the pipeline's JSON says it: `{"kind": "image", "channels": 3}`."""
        told: dict[str, Any] = {"kind": self.kind}
        if self.channels is not None:
            told["channels"] = self.channels
        if self.sample is not None:
            told["sample"] = self.sample
        return told

    def accepts(self, given: "PortType") -> bool:
        """Whether a port of this type takes a value of `given`, a type with nothing open."""
        if self.kind == "image" and given.kind == "image":
            return self.channels in (None, given.channels) and self.sample in (None, given.sample)
        return self == given

    def is_concrete(self) -> bool:
        """Whether it leaves nothing open."""
        return self.kind != "image" or None not in (self.channels, self.sample)

    def following(self, input: "PortType") -> "PortType":
        """This type, with what it leaves open taken from `input`'s."""
        if self.kind == "image" and input.kind == "image":
            channels = self.channels if self.channels is not None else input.channels
            sample = self.sample if self.sample is not None else input.sample
            return PortType("image", channels, sample)
        return self

    def __str__(self) -> str:
        if self.kind != "image":
            return {
                "raw": "a raw mosaic",
                "mask": "a mask",
                "scalar": "a scalar",
                "table": "a table",
            }[self.kind]
        text = "an image"
        if self.channels is not None:
            text += f" of {self.channels} channel{'' if self.channels == 1 else 's'}"
        if self.sample is not None:
            text += f" of {self.sample}"
        return text
