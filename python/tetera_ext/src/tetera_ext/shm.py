"""The host's named file mappings, as NumPy arrays (ADR-0030).

The host makes each mapping, in the session's `Local\\` namespace, and owns it (`tetera-shm`,
ADR-0027); a worker opens it by its name and length, and maps it. An array here is the
mapping's own memory: nothing is copied. An input's is read-only, an output's is written in
place.

A mapping is opened before it is mapped: `mmap` with a tag name would quietly make a new,
empty mapping of a name that is gone.
"""

import ctypes
import math
import mmap
import re
from collections import OrderedDict
from ctypes import wintypes
from typing import Any

import numpy as np

from .errors import Error

# A name as the host gives one. Nothing else is opened: no other namespace, and no other
# program's memory.
NAME = re.compile(r"Local\\tetera-[a-z0-9-]{1,100}")

# The samples a mapping holds: 8-bit, 16-bit and float, little-endian.
_SAMPLES = ("|u1", "<u2", "<f4")

_FILE_MAP_WRITE = 0x0002
_FILE_MAP_READ = 0x0004
_ERROR_FILE_NOT_FOUND = 2

_kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
_kernel32.OpenFileMappingW.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR)
_kernel32.OpenFileMappingW.restype = wintypes.HANDLE
_kernel32.CloseHandle.argtypes = (wintypes.HANDLE,)
_kernel32.CloseHandle.restype = wintypes.BOOL


class MappingError(Error):
    """A mapping that can't be mapped as asked, saying why."""

    def __init__(self, message: str) -> None:
        super().__init__("invalid_argument", message)


def array(
    name: str,
    length: int,
    dtype: Any,
    shape: tuple[int, ...],
    *,
    offset: int = 0,
    strides: tuple[int, ...] | None = None,
    writable: bool = False,
    maps: "Maps | None" = None,
) -> np.ndarray:
    """The samples of mapping `name`, `length` bytes long, from byte `offset`, sharing its
    memory: packed in C's order, or `strides` bytes apart.

    Read-only unless `writable`: a step's inputs are the host's. The memory stays mapped for as
    long as the array, or a view of it, is held; and for longer, if it is one of `maps`'.
    """
    if not isinstance(name, str) or NAME.fullmatch(name) is None:
        raise MappingError(f"{name!r} isn't a mapping's name")
    sample = np.dtype(dtype)
    if sample.str not in _SAMPLES:
        raise MappingError(f"a mapping holds no samples of type {sample}")
    if not shape or any(n < 1 for n in shape):
        raise MappingError(f"an array of shape {shape} holds nothing")
    if strides is None:
        # Python's own numbers: they can't wrap around, as NumPy's can.
        strides = tuple(math.prod(shape[i + 1 :]) * sample.itemsize for i in range(len(shape)))
    if len(strides) != len(shape) or any(s < 1 or s % sample.itemsize for s in strides):
        raise MappingError(f"strides {strides} aren't whole samples of type {sample}")
    if offset < 0 or offset % sample.itemsize:
        raise MappingError(f"byte {offset} isn't where a sample of type {sample} can be")
    end = offset + sum((n - 1) * s for n, s in zip(shape, strides)) + sample.itemsize
    if end > length:
        raise MappingError(f"mapping {name} holds {length} bytes, fewer than {end}")
    mapped = _map(name, length, writable) if maps is None else maps.get(name, length, writable)
    return np.ndarray(shape, sample, buffer=mapped, offset=offset, strides=strides)


class Maps:
    """Mappings kept mapped from one call to the next, as the host uses them again: mapping
    40 MB takes longer than copying it. The last few used are kept, until the host says to let
    one go."""

    def __init__(self, kept: int = 8) -> None:
        self._kept = kept
        self._maps: OrderedDict[tuple[str, bool], mmap.mmap] = OrderedDict()

    def get(self, name: str, length: int, writable: bool) -> mmap.mmap:
        """Mapping `name`, mapped for `length` bytes or more."""
        key = (name, writable)
        mapped = self._maps.get(key)
        if mapped is None or len(mapped) < length:
            mapped = _map(name, length, writable)
            self._maps[key] = mapped
            if len(self._maps) > self._kept:
                # An array that still uses it keeps it.
                self._maps.popitem(last=False)
        self._maps.move_to_end(key)
        return mapped

    def forget(self, name: str) -> None:
        """Lets mapping `name` go: once no array uses it, the worker holds none of its memory."""
        for writable in (False, True):
            self._maps.pop((name, writable), None)

    def __len__(self) -> int:
        return len(self._maps)


def _map(name: str, length: int, writable: bool) -> mmap.mmap:
    """Mapping `name`, mapped for `length` bytes: read-only unless `writable`."""
    wanted = _FILE_MAP_WRITE if writable else _FILE_MAP_READ
    handle = _kernel32.OpenFileMappingW(wanted, False, name)
    if not handle:
        error = ctypes.get_last_error()
        if error == _ERROR_FILE_NOT_FOUND:
            raise MappingError(f"mapping {name} is gone, or was never made")
        raise MappingError(f"mapping {name} can't be opened: {ctypes.FormatError(error)}")
    try:
        # Held open meanwhile, so that the name can't go before it is mapped.
        access = mmap.ACCESS_WRITE if writable else mmap.ACCESS_READ
        return mmap.mmap(-1, length, tagname=name, access=access)
    except OSError as e:
        why = e.strerror or str(e)
        raise MappingError(f"mapping {name} can't be mapped for {length} bytes: {why}") from e
    finally:
        _kernel32.CloseHandle(handle)
