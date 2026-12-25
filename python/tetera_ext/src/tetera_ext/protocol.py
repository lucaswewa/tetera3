"""The messages between a worker and its host (ADR-0030).

A message is its length, a little-endian 32-bit number, then that many bytes of UTF-8 JSON: an
object with an `id`, a whole number, and a `type`, a text. Either side may ask. An answer,
`done` or `error`, has its question's ID, and each side counts its own questions from 1.

The channel is the worker's standard input and output. `Channel.to_host` takes them for itself
first, so that what the worker prints goes to its standard error, which is its log, and nothing
that reads its standard input can take a message.
"""

import json
import msvcrt
import os
import platform
import queue
import struct
import sys
import threading
from collections.abc import Callable
from typing import Any

from . import __version__
from .errors import KINDS, Cancelled, Error, described

# The protocol's version. Both sides must speak the same one.
PROTOCOL = 1

# The most bytes in a message: frames go through the host's mappings, not in messages.
MAX_MESSAGE = 16 << 20

_LENGTH = struct.Struct("<I")

# The answers' types.
ANSWERS = ("done", "error")

Message = dict[str, Any]


class Closed(Exception):
    """The host closed the channel, or can't be reached through it: the worker's work is over."""


class ProtocolError(Exception):
    """What came isn't a message, or isn't one that can come now: the channel is of no more use."""


class HostError(Error):
    """The host answered a question with an error: its kind, and what it said. A run that it
    ends fails with them."""

    def __init__(self, kind: str, message: str) -> None:
        super().__init__(kind if kind in KINDS else "internal", message)


class Channel:
    """A worker's end of the channel to its host: a descriptor it reads, and one it writes."""

    def __init__(self, reading: int, writing: int) -> None:
        self._reading = reading
        self._writing = writing
        self._next = 1
        self._sending = threading.Lock()
        # What was heard, once a thread listens.
        self._heard: queue.SimpleQueue[Message | Exception] | None = None
        self._answering = False
        # Whether the thread that listens has heard the host close the channel.
        self._ended = False

    @classmethod
    def to_host(cls) -> "Channel":
        """The channel the host gave this process: its standard input and output. From then on
        its standard output is its standard error, its log, in UTF-8, and its standard input is
        empty."""
        sys.stdout.flush()
        # Whatever the system's code page: the host's log is UTF-8.
        sys.stderr.reconfigure(encoding="utf-8", errors="backslashreplace")
        # New descriptors aren't handed on to the programs this one starts (PEP 446).
        reading, writing = os.dup(0), os.dup(1)
        for fd in (reading, writing):
            msvcrt.setmode(fd, os.O_BINARY)
        os.dup2(2, 1)
        empty = os.open(os.devnull, os.O_RDONLY)
        try:
            os.dup2(empty, 0)
        finally:
            os.close(empty)
        sys.stdout = sys.stderr
        return cls(reading, writing)

    @property
    def answering(self) -> bool:
        """Whether `serve` is answering a question now."""
        return self._answering

    def send(self, id: int, type: str, **fields: Any) -> None:
        """Sends a message."""
        # No NaN: JSON hasn't one. `values` sends such numbers as text.
        text = json.dumps({"id": id, "type": type, **fields}, allow_nan=False)
        data = text.encode()
        if len(data) > MAX_MESSAGE:
            raise ValueError(f"a message of {len(data)} bytes is longer than {MAX_MESSAGE}")
        with self._sending:
            whole = memoryview(_LENGTH.pack(len(data)) + data)
            while whole:
                try:
                    written = os.write(self._writing, whole)
                except OSError as e:
                    raise Closed(f"the host can't be written to: {e}") from e
                whole = whole[written:]

    def receive(self) -> Message:
        """Waits for the next message."""
        (length,) = _LENGTH.unpack(self._take(_LENGTH.size, at_start=True))
        if length > MAX_MESSAGE:
            raise ProtocolError(f"a message of {length} bytes is longer than {MAX_MESSAGE}")
        data = self._take(length)
        try:
            message = json.loads(data.decode(), parse_constant=_no_constant)
        except ValueError as e:
            raise ProtocolError(f"what came isn't UTF-8 JSON: {e}") from e
        id = message.get("id") if isinstance(message, dict) else None
        if (
            type(id) is not int
            or id < 0
            or not isinstance(message.get("type"), str)
        ):
            raise ProtocolError("what came isn't a message: an object with an id and a type")
        return message

    def _take(self, count: int, *, at_start: bool = False) -> bytes:
        """The next `count` bytes."""
        data = bytearray()
        while len(data) < count:
            try:
                more = os.read(self._reading, min(count - len(data), 1 << 20))
            except OSError as e:
                raise Closed(f"the host can't be read from: {e}") from e
            if not more:
                if at_start and not data:
                    raise Closed("the host closed the channel")
                raise ProtocolError("a message cut short")
            data += more
        return bytes(data)

    def listen(self, closed: Callable[[], None] | None = None) -> threading.Thread:
        """From now on a thread receives: the thread. It answers pings at once, whatever this
        one is doing, and keeps the rest for `ask` and `serve`. Once the host closes the
        channel, it calls `closed`, if it is given, and ends."""
        self._heard = heard = queue.SimpleQueue()

        def listen() -> None:
            try:
                while True:
                    message = self.receive()
                    if message["type"] == "ping":
                        self.send(message["id"], "done", value=None)
                    else:
                        heard.put(message)
            except Closed as e:
                heard.put(e)
                self._ended = True
                if closed is not None:
                    closed()
            except Exception as e:
                heard.put(e)

        thread = threading.Thread(target=listen, name="listen", daemon=True)
        thread.start()
        return thread

    def _hear(self) -> Message:
        """The next message."""
        if self._heard is None:
            return self.receive()
        heard = self._heard.get()
        if isinstance(heard, Exception):
            # For the next question, too.
            self._heard.put(heard)
            raise heard
        return heard

    def hello(self, module: str | None, failed: dict[str, Any] | None = None) -> None:
        """Tells the host what this worker is, and, if `failed` says why, that its module
        didn't import."""
        told: dict[str, Any] = {"module": module}
        if failed is not None:
            told["failed"] = failed
        python = platform.python_version()
        self.ask("hello", protocol=PROTOCOL, sdk=__version__, python=python, **told)

    def ask(self, type: str, **fields: Any) -> Any:
        """Asks the host, and waits for its answer. A ping that comes first is answered."""
        id = self._next
        self._next += 1
        self.send(id, type, **fields)
        while True:
            message = self._hear()
            if message["type"] == "ping":
                self.send(message["id"], "done", value=None)
            elif message["type"] not in ANSWERS or message["id"] != id:
                raise ProtocolError(
                    f"`{message['type']}` came under id {message['id']}, "
                    f"when question {id} was asked"
                )
            elif message["type"] == "error":
                raise HostError(
                    str(message.get("kind", "internal")),
                    str(message.get("message", "it said nothing of why")),
                )
            else:
                return message.get("value")

    def serve(self, answers: dict[str, Callable[[Message], Any]]) -> None:
        """Answers the host's questions, each by its type's function, until the host closes the
        channel. A function that raises answers with the error, and the next is served."""
        while True:
            try:
                message = self._hear()
            except Closed:
                return
            id, kind = message["id"], message["type"]
            if kind == "ping":
                self.send(id, "done", value=None)
                continue
            if kind in ANSWERS:
                raise ProtocolError(f"`{kind}` came under id {id}, when no question was asked")
            answer = answers.get(kind)
            if answer is None:
                self.send(id, "error", kind="invalid_argument", message=f"it answers no `{kind}`")
                continue
            self._answering = True
            try:
                if self._ended:
                    # The host closed the channel after it asked: no one waits for the answer.
                    return
                self.send(id, "done", value=answer(message))
            except (Closed, ProtocolError):
                # The channel is of no more use.
                raise
            except (Exception, SystemExit, Cancelled) as e:
                self.send(id, "error", **described(e))
            finally:
                self._answering = False


def _no_constant(name: str) -> Any:
    """Refuses `NaN` and the infinities, which Python's JSON reads and JSON hasn't."""
    raise ValueError(f"`{name}` isn't a number JSON has")
