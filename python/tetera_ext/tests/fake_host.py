"""A fake host, written in Python: the tests' other end of a worker's channel (ADR-0030).

It frames messages as the host does, hears the worker's in a thread of its own, makes named file
mappings for frames as `tetera-shm` does, answers a workflow's calls to the instrument with a
bench of its own, and starts a worker as P2.11b's host will. Every wait is for a condition, with
a limit of `PATIENCE_S` only so that a test that goes wrong fails rather than hangs.
"""

import base64
import itertools
import json
import mmap
import os
import queue
import struct
import subprocess
import sys
import threading
from collections.abc import Callable
from pathlib import Path
from typing import Any

import numpy as np

# Long enough for any machine: only a test gone wrong waits this long.
PATIENCE_S = 60

# The SDK's folder, which the host puts on a worker's path.
SRC = Path(__file__).resolve().parent.parent / "src"

SAMPLES = {"u8": np.dtype("u1"), "u16": np.dtype("<u2"), "f32": np.dtype("<f4")}

_NUMBERS = itertools.count(1)

# What the thread that hears puts last.
_END = object()

Message = dict[str, Any]


def mapping_name() -> str:
    """A new mapping's name, as the host makes one."""
    return f"Local\\tetera-test-{os.getpid()}-{next(_NUMBERS)}"


class Mapping:
    """A named file mapping, as the host makes one: it lasts while it is open here."""

    def __init__(self, length: int, data: bytes = b"") -> None:
        self.name = mapping_name()
        self.length = length
        self.memory = mmap.mmap(-1, length, tagname=self.name)
        self.memory[: len(data)] = data

    def json(self) -> dict[str, Any]:
        return {"name": self.name, "length": self.length}

    def close(self) -> None:
        self.memory.close()


def dtype_of(raster: dict[str, Any]) -> np.dtype:
    """A raster's samples' type."""
    kind = raster["kind"]
    return SAMPLES[kind.get("sample", "u8")] if kind["kind"] != "mask" else np.dtype("u1")


def shape_of(raster: dict[str, Any]) -> tuple[int, ...]:
    """A raster's samples' shape: rows, columns and, for several channels, channels."""
    channels = raster["kind"].get("channels", 1)
    return (raster["height"], raster["width"]) + ((channels,) if channels > 1 else ())


def row_bytes(raster: dict[str, Any]) -> int:
    """The bytes of a raster's row, without padding."""
    channels = raster["kind"].get("channels", 1)
    return raster["width"] * channels * dtype_of(raster).itemsize


def image(width: int, height: int, channels: int, sample: str) -> dict[str, Any]:
    """An image's raster, as a message says it."""
    kind = {"kind": "image", "channels": channels, "sample": sample}
    return {"kind": kind, "width": width, "height": height}


def raw(width: int, height: int, pattern: str, bits: int, sample: str) -> dict[str, Any]:
    """A raw mosaic's raster, as a message says it."""
    kind = {"kind": "raw", "pattern": pattern, "significant_bits": bits, "sample": sample}
    return {"kind": kind, "width": width, "height": height}


def mask(width: int, height: int) -> dict[str, Any]:
    """A mask's raster, as a message says it."""
    return {"kind": {"kind": "mask"}, "width": width, "height": height}


def raster_of(array: np.ndarray) -> dict[str, Any]:
    """An image's raster, from its samples."""
    sample = next(name for name, dtype in SAMPLES.items() if dtype == array.dtype)
    channels = array.shape[2] if array.ndim == 3 else 1
    return image(array.shape[1], array.shape[0], channels, sample)


class Memory:
    """The host's mappings, for the frames it gives a worker and those it asks for."""

    def __init__(self) -> None:
        self.made: list[Mapping] = []

    def put(
        self, samples: np.ndarray, raster: dict[str, Any], *, pitch: int = 0, offset: int = 0
    ) -> dict[str, Any]:
        """A raster in a new mapping, as an input is sent: its rows `pitch` bytes apart, or
        packed."""
        pitch = pitch or row_bytes(raster)
        mapping = self.mapping(offset + pitch * raster["height"])
        self.view(mapping, raster, offset, pitch)[...] = samples
        return self.value(mapping, raster, offset, pitch)

    def mapping(self, length: int) -> Mapping:
        """A new mapping, of `length` bytes."""
        made = Mapping(length)
        self.made.append(made)
        return made

    @staticmethod
    def value(mapping: Mapping, raster: dict[str, Any], offset: int, pitch: int) -> dict:
        """A raster's value, as a message says it."""
        return {
            "kind": "raster",
            "raster": raster,
            "mapping": mapping.json(),
            "offset": offset,
            "pitch": pitch,
        }

    @staticmethod
    def view(mapping: Mapping, raster: dict[str, Any], offset: int, pitch: int) -> np.ndarray:
        """A raster's samples in a mapping, as the host sees them."""
        dtype, shape = dtype_of(raster), shape_of(raster)
        if len(shape) == 2:
            strides: tuple[int, ...] = (pitch, dtype.itemsize)
        else:
            strides = (pitch, dtype.itemsize * shape[2], dtype.itemsize)
        return np.ndarray(shape, dtype, buffer=mapping.memory, offset=offset, strides=strides)

    def samples(self, value: dict[str, Any]) -> np.ndarray:
        """The samples of a raster a worker gave, in one of these mappings: a copy."""
        name = value["mapping"]["name"]
        mapping = next(m for m in self.made if m.name == name)
        return self.view(mapping, value["raster"], value["offset"], value["pitch"]).copy()

    def output(self, asked: Message, padding: int = 0) -> dict[str, Any]:
        """Memory for an output a worker asked for, as the host answers: its rows `padding`
        bytes longer than they need be."""
        raster = asked["raster"]
        pitch = row_bytes(raster) + padding
        mapping = self.mapping(pitch * raster["height"])
        return {"mapping": mapping.json(), "offset": 0, "pitch": pitch}

    def close(self) -> None:
        for mapping in self.made:
            mapping.close()


class Host:
    """The host's end of a worker's channel: a descriptor it writes, and one it reads, which a
    thread of its own hears."""

    def __init__(self, writing: int, reading: int, memory: Memory | None = None) -> None:
        self._writing = writing
        self._reading = reading
        self._heard: queue.Queue[Any] = queue.Queue()
        self._ended = False
        self._next = 1
        self.memory = memory if memory is not None else Memory()
        # How an output's memory is asked for and given: what to answer with.
        self.give: Callable[[Message], dict[str, Any]] = lambda asked: {
            "type": "done",
            "value": self.memory.output(asked),
        }
        # How a workflow's call to the instrument is answered.
        self.bench = Bench(self.memory)
        self._thread = threading.Thread(target=self._hear, name="host", daemon=True)
        self._thread.start()

    def _take(self, count: int) -> bytes | None:
        data = bytearray()
        while len(data) < count:
            more = os.read(self._reading, count - len(data))
            if not more:
                if data:
                    raise AssertionError("the worker cut a message short")
                return None
            data += more
        return bytes(data)

    def _hear(self) -> None:
        try:
            while (header := self._take(4)) is not None:
                (length,) = struct.unpack("<I", header)
                data = self._take(length)
                if data is None:
                    raise AssertionError("the worker cut a message short")
                self._heard.put(json.loads(data))
        except Exception as e:
            self._heard.put(e)
        finally:
            self._heard.put(_END)

    def write(self, data: bytes) -> None:
        """Writes `data` as it is, framed or not."""
        whole = memoryview(data)
        while whole:
            whole = whole[os.write(self._writing, whole) :]

    def raw(self, data: bytes) -> None:
        """Sends `data` as a message's JSON."""
        self.write(struct.pack("<I", len(data)) + data)

    def send(self, **message: Any) -> None:
        """Sends a message."""
        self.raw(json.dumps(message).encode())

    def next(self) -> Message | None:
        """The worker's next message, or None once its end closed."""
        if self._ended:
            return None
        heard = self._heard.get(timeout=PATIENCE_S)
        if heard is _END:
            self._ended = True
            return None
        if isinstance(heard, Exception):
            raise heard
        return heard

    def said(self) -> list[Message]:
        """Every message from the worker, until its end closes."""
        messages = []
        while (message := self.next()) is not None:
            messages.append(message)
        return messages

    def wait_for_end(self) -> None:
        """Waits for the thread that hears to see the worker's end close."""
        self._thread.join(PATIENCE_S)
        assert not self._thread.is_alive(), "the worker's end didn't close"

    def ask(self, type: str, **fields: Any) -> Message:
        """Asks the worker, and gives the memory it asks for meanwhile: its answer, `done` or
        `error`."""
        id = self._next
        self._next += 1
        self.send(id=id, type=type, **fields)
        while True:
            message = self.next()
            assert message is not None, f"the worker ended before it answered `{type}`"
            if message["type"] == "output":
                self.send(id=message["id"], **self.give(message))
            elif message["type"] == "instrument":
                self.send(id=message["id"], **self.bench.answer(message))
            else:
                assert message["id"] == id, f"{message} came, when question {id} was asked"
                assert message["type"] in ("done", "error"), message
                return message

    def value(self, type: str, **fields: Any) -> Any:
        """What the worker answers, which must be `done`."""
        answer = self.ask(type, **fields)
        assert answer["type"] == "done", answer
        return answer["value"]


class Bench:
    """The instrument, as the host answers a workflow's calls to it: a stage, a camera that
    takes 4 × 2 frames of 12-bit sites, each the frame's number, and a light; the calls asked,
    in order; and the frames written to datasets. Once `cancel` is called, or the call named
    `cancel_after` is answered, each call is answered as cancelled."""

    def __init__(self, memory: Memory) -> None:
        self.memory = memory
        self.asked: list[Message] = []
        self.position = {"x": 1.0, "y": 2.0, "z": 3.0}
        # How far the stage goes: `None` for an axis it hasn't, or for no stage.
        self.travel: dict[str, list[float] | None] | None = {
            "x": [0.0, 100.0],
            "y": [0.0, 100.0],
            "z": [-50.0, 50.0],
        }
        self.lent: dict[int, Mapping] = {}
        self.taken = 0
        self.dataset: dict[str, Any] | None = None
        self.written: list[dict[str, Any]] = []
        # Each artifact in parts begun, by its number less one: what was asked, and its parts
        # written, each its name and bytes.
        self.parted: list[tuple[Message, list[tuple[str, bytes]]]] = []
        self.cancelled = False
        self.cancel_after: str | None = None
        # Answers given in place of the bench's own, by call.
        self.answers: dict[str, dict[str, Any]] = {}

    def cancel(self) -> None:
        """Cancels the run: each call from now is answered as cancelled."""
        self.cancelled = True

    def answer(self, message: Message) -> dict[str, Any]:
        """The answer to a call, `done` or `error`, as a message's fields."""
        asked = {k: v for k, v in message.items() if k not in ("id", "type")}
        self.asked.append(asked)
        call = asked["call"]
        if call == "release":
            # Released even once cancelled, as the host does.
            self.lent.pop(asked["frame"]).close()
            return {"type": "done", "value": None}
        if self.cancelled:
            return {"type": "error", "kind": "cancelled", "message": "the run was cancelled"}
        if call in self.answers:
            return self.answers[call]
        try:
            value = getattr(self, f"_{call}")(asked)
        except LookupError as e:
            return {"type": "error", "kind": "not_found", "message": str(e)}
        if call == self.cancel_after:
            self.cancel()
        return {"type": "done", "value": value}

    @property
    def calls(self) -> list[str]:
        """The calls asked, in order."""
        return [asked["call"] for asked in self.asked]

    def _state(self, _: Message) -> Any:
        return {
            "position": self.position,
            "travel": self.travel,
            "camera": {"exposure_ms": 10.0, "gain": 1.0, "streaming": False},
            "lights": [{"channel": "transmitted", "on": True, "level": 0.5}],
            "objective": None,
        }

    def _move(self, asked: Message) -> Any:
        if "to" in asked:
            self.position = self.position | asked["to"]
        else:
            self.position = {a: self.position[a] + asked["by"][a] for a in "xyz"}
        return self.position

    def _light(self, asked: Message) -> Any:
        return {"channel": asked["channel"], "on": asked.get("on", True), "level": 0.5}

    def _camera(self, asked: Message) -> Any:
        return {"exposure_ms": asked.get("exposure_ms", 10.0), "gain": 1.0, "streaming": False}

    def _snap(self, _: Message) -> Any:
        self.taken += 1
        number = self.taken
        raster = raw(4, 2, "RGGB", 12, "u16")
        mapping = Mapping(16, np.full(8, number, dtype="<u2").tobytes())
        self.lent[number] = mapping
        return {
            "frame": number,
            "value": Memory.value(mapping, raster, 0, 8),
            "exposure_ms": 10.0,
            "gain": 1.0,
            "position": self.position,
        }

    def _dataset(self, asked: Message) -> Any:
        self.dataset = asked
        return None

    def _add(self, asked: Message) -> Any:
        if asked["frame"] not in self.lent:
            raise LookupError(f"frame {asked['frame']} isn't lent")
        self.written.append(asked)
        return len(self.written) - 1

    def _finish(self, _: Message) -> Any:
        return {"id": "d-1", "frames": len(self.written)}

    def _attach_parts(self, asked: Message) -> Any:
        self.parted.append((asked, []))
        return {"parts": len(self.parted)}

    def _part(self, asked: Message) -> Any:
        _, parts = self.parted[asked["parts"] - 1]
        parts.append((asked["name"], base64.b64decode(asked["data"], validate=True)))
        return None

    def _finish_parts(self, asked: Message) -> Any:
        begun, parts = self.parted[asked["parts"] - 1]
        return {
            "id": f"a-{asked['parts']}",
            "dataset": "d-1",
            "name": begun["name"],
            "folder": parts[0][0].split("/")[0],
            "count": len(parts),
            "bytes": sum(len(data) for _, data in parts),
        }

    def _abandon_parts(self, _: Message) -> Any:
        return None

    def _parted(self, asked: Message) -> list[tuple[str, bytes]]:
        for begun, parts in self.parted:
            if begun["name"] == asked["artifact"]:
                return parts
        raise LookupError(f"dataset {asked['dataset']} has no artifact in parts named that")

    def _parts_of(self, asked: Message) -> Any:
        parts = self._parted(asked)[asked["from"] :][: asked.get("count", 10_000)]
        return [{"name": name, "bytes": len(data)} for name, data in parts]

    def _read_part(self, asked: Message) -> Any:
        for name, data in self._parted(asked):
            if name == asked["name"]:
                return {"data": base64.b64encode(data).decode("ascii")}
        raise LookupError(f"no part {asked['name']!r}")

    def _progress(self, _: Message) -> Any:
        return None

    def _log(self, _: Message) -> Any:
        return None

    def _sleep(self, _: Message) -> Any:
        return None

    def _check(self, _: Message) -> Any:
        return None

    def ask(self, type: str, **fields: Any) -> Any:
        """Answers a call as a worker's channel would give it: its value, or the host's error
        raised."""
        from tetera_ext.protocol import HostError

        assert type == "instrument", type
        answer = self.answer({"id": 0, "type": type, **fields})
        if answer["type"] == "error":
            raise HostError(answer["kind"], answer["message"])
        return answer["value"]

    def close(self) -> None:
        for mapping in self.lent.values():
            mapping.close()


class Ends:
    """A channel between a worker and its host in this process, in two pipes."""

    def __init__(self) -> None:
        from tetera_ext.protocol import Channel

        to_worker, self._host_writes = os.pipe()
        self._host_reads, from_worker = os.pipe()
        self._open = {to_worker, self._host_writes, self._host_reads, from_worker}
        self._worker_reads, self._worker_writes = to_worker, from_worker
        self.channel = Channel(to_worker, from_worker)
        self.host = Host(self._host_writes, self._host_reads)
        self.listening: threading.Thread | None = None

    def _close(self, fd: int) -> None:
        if fd in self._open:
            self._open.discard(fd)
            os.close(fd)

    def host_closes(self) -> None:
        """Closes the host's end: the worker hears the channel close."""
        self._close(self._host_writes)

    def worker_closes(self) -> None:
        """Closes the worker's end: the host hears it close, once it has heard the rest."""
        self._close(self._worker_writes)

    def listen(self, closed: Callable[[], None] | None = None) -> None:
        """Has the worker's channel listen, as a worker's does."""
        self.listening = self.channel.listen(closed)

    def close(self) -> None:
        # Each thread that reads hears its end close before its descriptor goes, so that no
        # thread reads from a descriptor another file has taken.
        self.host_closes()
        if self.listening is not None:
            self.listening.join(PATIENCE_S)
        self.worker_closes()
        self.host.wait_for_end()
        for fd in list(self._open):
            self._close(fd)
        self.host.bench.close()
        self.host.memory.close()


class Worker:
    """A worker process, started as the host starts one, and the host's end of its channel.
    Its log, its standard error, is heard line by line."""

    def __init__(self, folder: Path, *args: str, env: dict[str, str] | None = None) -> None:
        environment = {**os.environ, "PYTHONPATH": str(SRC), **(env or {})}
        self.process = subprocess.Popen(
            [sys.executable, "-P", "-m", "tetera_ext.worker", *args],
            cwd=folder,
            env=environment,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        assert self.process.stdin and self.process.stdout and self.process.stderr
        self.host = Host(self.process.stdin.fileno(), self.process.stdout.fileno())
        self._lines: list[str] = []
        self._logged = threading.Condition()
        self._log_ended = False
        threading.Thread(target=self._log, name="log", daemon=True).start()

    def _log(self) -> None:
        assert self.process.stderr is not None
        for line in self.process.stderr:
            with self._logged:
                # Its standard error is text, with Windows' line ends.
                self._lines.append(line.decode(errors="replace").replace("\r\n", "\n"))
                self._logged.notify_all()
        with self._logged:
            self._log_ended = True
            self._logged.notify_all()

    def hello(self, answer: dict[str, Any] | None = None) -> Message:
        """The worker's first message, its hello, answered as `answer` says, or done."""
        hello = self.host.next()
        assert hello is not None and hello["type"] == "hello", hello
        self.host.send(id=hello["id"], **(answer or {"type": "done", "value": None}))
        return hello

    def log(self) -> str:
        """What it has logged so far."""
        with self._logged:
            return "".join(self._lines)

    def wait_to_log(self, text: str) -> str:
        """Waits for it to log `text`: all it has logged by then."""
        with self._logged:
            found = self._logged.wait_for(
                lambda: text in "".join(self._lines) or self._log_ended, PATIENCE_S
            )
            logged = "".join(self._lines)
        assert found and text in logged, f"it didn't log {text!r}: {logged}"
        return logged

    def close(self) -> None:
        """Closes the host's end of the channel, as a host does to end a worker."""
        assert self.process.stdin is not None
        if not self.process.stdin.closed:
            self.process.stdin.close()

    def wait(self) -> int:
        """Waits for it to end: its exit code."""
        code = self.process.wait(PATIENCE_S)
        self.host.wait_for_end()
        with self._logged:
            self._logged.wait_for(lambda: self._log_ended, PATIENCE_S)
        return code

    def end(self) -> None:
        """Ends it, if it hasn't ended, and lets go what it held."""
        self.close()
        try:
            self.process.wait(PATIENCE_S)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.host.bench.close()
        self.host.memory.close()
        for stream in (self.process.stdout, self.process.stderr):
            if stream is not None:
                stream.close()
