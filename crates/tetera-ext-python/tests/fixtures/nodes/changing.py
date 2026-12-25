"""A module whose worker describes other nodes when it is started again, for P2.11b's tests:
`fixture.first` the first time its host starts it, which ends its worker with exit code 9, and
`fixture.second` after, as a file beside the extension's environments says."""

import os
import sys
from pathlib import Path

from tetera_ext import node

# Beside the extension's environments, for the host's process: the worker's parent.
_started = Path(sys.prefix).parent / f"changing-{os.getppid()}"

if _started.exists():

    @node("fixture.second", "Declared when its worker is started again.")
    def second(x: float) -> float:
        return x

else:
    _started.write_text("started once")

    @node("fixture.first", "Declared the first time: ends its worker.")
    def first(x: float) -> float:
        os._exit(9)
