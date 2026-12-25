"""A module whose worker says it speaks another protocol, for P2.11b's tests."""

import tetera_ext.protocol

from tetera_ext import node

tetera_ext.protocol.PROTOCOL = 2


@node("fixture.stranger", "Never run: its hello is refused.")
def stranger(x: float) -> float:
    return x
