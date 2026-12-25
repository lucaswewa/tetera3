"""Nodes that misbehave, for P2.11b's tests of supervision: they block, die, fail, print, start
programs and say where they run."""

import os
import socket
import subprocess
import sys
import threading

import numpy as np
from tetera_ext import Error, Image, node, shm

# Every set of mappings the worker keeps, so that `fixture.views` can count them.
_kept: list[shm.Maps] = []
_made = shm.Maps.__init__


def _kept_too(self: shm.Maps, *args, **kwargs) -> None:
    _made(self, *args, **kwargs)
    _kept.append(self)


shm.Maps.__init__ = _kept_too


def _tell(port: int) -> socket.socket:
    """Tells the test listening on `port` that a run is under way, with this process's ID."""
    told = socket.create_connection(("127.0.0.1", port))
    told.sendall(f"{os.getpid()}\n".encode())
    return told


@node("fixture.block", "Tells the test on `port` it runs, then waits until it is ended.")
def block(x: float, *, port: int) -> float:
    told = _tell(port)
    threading.Event().wait()
    told.close()
    return x


@node("fixture.slow", "As `fixture.block`, with a limit of its own.", timeout_s=2.5)
def slow(x: float, *, port: int) -> float:
    return block(x, port=port)


@node("fixture.crash", "Ends its worker in the middle of a run, with exit code 7.")
def crash(x: float) -> float:
    print("crashing now", file=sys.stderr, flush=True)
    os._exit(7)


@node("fixture.fail", "Fails with the kind and words it is given.")
def fail(x: float, *, kind: str = "busy", words: str = "every camera is in use") -> float:
    raise Error(kind, words)


@node("fixture.oops", "Raises what isn't an `Error`.")
def oops(x: float) -> float:
    return x / 0


@node("fixture.noisy", "Prints to its standard output and error, as an author's code may.")
def noisy(x: float) -> float:
    print("to standard output, which is the log")
    print("to standard error, caf\u00e9", file=sys.stderr)
    sys.stdout.flush()
    return x + 1


@node("fixture.spawn", "Starts a program that waits forever: its process ID.")
def spawn(x: float) -> float:
    waits = subprocess.Popen(
        [sys.executable, "-c", "import threading; threading.Event().wait()"],
        stdin=subprocess.DEVNULL,
    )
    return float(waits.pid)


@node("fixture.where", "Where it runs: its process, its Python and its environment.")
def where(x: float) -> dict:
    return {
        "pid": os.getpid(),
        "executable": sys.executable,
        "prefix": sys.prefix,
        "base_prefix": sys.base_prefix,
        "path": sys.path,
        "launcher": os.environ.get("__PYVENV_LAUNCHER__"),
        "cwd": os.getcwd(),
        "numpy": np.__version__,
    }


@node("fixture.grey", "A grey image of bytes, `width` by `height`, each `value`.")
def grey(x: float, *, width: int = 4, height: int = 3, value: int = 9) -> Image(channels=1, sample="u8"):
    return np.full((height, width), value, dtype="uint8")


@node("fixture.views", "How many mappings its worker keeps mapped.")
def views(x: float) -> float:
    return float(sum(len(maps) for maps in _kept))


@node("fixture.linger", "Leaves a thread running that never ends, as a careless node might.")
def linger(x: float) -> float:
    # Not a daemon: Python waits for it as it exits, so its worker never ends by itself.
    threading.Thread(target=threading.Event().wait, name="linger").start()
    return x
