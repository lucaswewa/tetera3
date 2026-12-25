"""Named file mappings seen as NumPy arrays: shared, not copied; read-only unless asked; and
refused, with why, when a mapping isn't one, is gone, or is too small. The mappings here are
the fake host's, named as the host names its own; the host's are in `tetera-shm`'s tests."""

import ctypes
import gc
import mmap
import re
from ctypes import wintypes

import numpy as np
import pytest
from fake_host import Mapping, mapping_name

from tetera_ext import shm


@pytest.fixture
def mapping():
    """Makes mappings holding the bytes given, as the host does, and closes them after."""
    made = []

    def make(data: bytes, length: int | None = None) -> Mapping:
        made.append(Mapping(length or max(len(data), 1), data))
        return made[-1]

    yield make
    for m in made:
        m.close()


@pytest.mark.parametrize("dtype", ["uint8", "<u2", "<f4"])
def test_each_kind_of_sample_is_read_where_it_is(mapping, dtype):
    samples = np.arange(24, dtype=dtype)
    m = mapping(samples.tobytes())
    got = shm.array(m.name, m.length, dtype, (2, 4, 3))
    assert got.dtype == np.dtype(dtype) and got.shape == (2, 4, 3)
    assert np.array_equal(got, samples.reshape(2, 4, 3))


def test_samples_are_read_from_an_offset_and_rows_a_pitch_apart(mapping):
    samples = np.arange(16, dtype="<u2")
    m = mapping(samples.tobytes())
    assert shm.array(m.name, m.length, "<u2", (3,), offset=8).tolist() == [4, 5, 6]
    rows = shm.array(m.name, m.length, "<u2", (2, 3), offset=2, strides=(12, 2))
    assert rows.tolist() == [[1, 2, 3], [7, 8, 9]]


def test_an_output_written_is_the_mappings_own_memory(mapping):
    m = mapping(bytes(8))
    out = shm.array(m.name, m.length, "<u2", (2, 2), writable=True)
    out[1, 0] = 0x0201
    assert m.memory[:] == bytes([0, 0, 0, 0, 1, 2, 0, 0])
    # Two maps of one mapping are one memory.
    again = shm.array(m.name, m.length, "<u2", (2, 2))
    out[0, 0] = 7
    assert again[0, 0] == 7


def test_an_input_is_read_only_and_cant_be_made_writable(mapping):
    m = mapping(bytes(4))
    image = shm.array(m.name, m.length, "uint8", (2, 2))
    assert not image.flags.writeable
    with pytest.raises(ValueError, match="read-only"):
        image[0, 0] = 1
    with pytest.raises(ValueError, match="WRITEABLE"):
        image.flags.writeable = True
    assert m.memory[:] == bytes(4)


def test_a_mapping_that_may_only_be_read_isnt_mapped_to_write():
    name = mapping_name()
    host = mmap.mmap(-1, 16, tagname=name, access=mmap.ACCESS_READ)
    try:
        assert shm.array(name, 16, "uint8", (16,)).tolist() == [0] * 16
        with pytest.raises(shm.MappingError, match=re.escape(f"{name} can't be mapped for 16")):
            shm.array(name, 16, "uint8", (16,), writable=True)
    finally:
        host.close()


def test_an_array_outlives_the_hosts_mapping(mapping):
    m = mapping(b"\x01\x02\x03")
    image = shm.array(m.name, m.length, "uint8", (3,))
    m.close()
    assert image[1:].tolist() == [2, 3]
    # Once no one holds it, its name is gone.
    del image
    gc.collect()
    with pytest.raises(shm.MappingError, match="is gone, or was never made"):
        shm.array(m.name, m.length, "uint8", (3,))


def test_a_mapping_that_is_gone_isnt_made_by_asking_for_it():
    name = mapping_name()
    for _ in range(2):
        with pytest.raises(shm.MappingError) as caught:
            shm.array(name, 4096, "uint8", (16,))
        assert str(caught.value) == f"mapping {name} is gone, or was never made"
        assert caught.value.kind == "invalid_argument"


def test_a_mapping_shorter_than_it_is_said_to_be_is_refused(mapping):
    # The system makes a mapping whole pages: past the last, there is nothing to map.
    m = mapping(bytes(16))
    assert shm.array(m.name, 4096, "uint8", (4096,))[16:].tolist() == [0] * 4080
    with pytest.raises(shm.MappingError, match="can't be mapped for 4097 bytes"):
        shm.array(m.name, 4097, "uint8", (4097,))


def handles() -> int:
    """How many handles this process holds."""
    count = wintypes.DWORD()
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.GetCurrentProcess.restype = wintypes.HANDLE
    kernel32.GetProcessHandleCount.argtypes = (wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD))
    assert kernel32.GetProcessHandleCount(kernel32.GetCurrentProcess(), ctypes.byref(count))
    return count.value


def test_no_handle_is_left_open(mapping):
    m = mapping(bytes(16))
    gone = mapping_name()
    before = handles()
    for _ in range(5):
        arrays = [shm.array(m.name, m.length, "uint8", (16,)) for _ in range(3)]
        with pytest.raises(shm.MappingError):
            shm.array(m.name, 8192, "uint8", (8192,))
        with pytest.raises(shm.MappingError):
            shm.array(gone, 16, "uint8", (16,))
        del arrays
        gc.collect()
    assert handles() == before


@pytest.mark.parametrize(
    "name",
    [
        "",
        "tetera-1",
        "Local\\tetera-",
        "Local\\tetera-A",
        "Local\\tetera-1\n",
        "Local\\tetera-1\\x",
        "Local\\tetera-1/x",
        "local\\tetera-1",
        "Local\\other-1",
        "Global\\tetera-1",
        "Session\\1\\tetera-1",
        "Local\\tetera-١",
        "Local\\tetera-" + "1" * 101,
        None,
        3,
    ],
)
def test_only_a_mappings_name_is_opened(name):
    with pytest.raises(shm.MappingError, match="isn't a mapping's name"):
        shm.array(name, 16, "uint8", (1,))


@pytest.mark.parametrize(
    ("dtype", "shape", "offset", "why"),
    [
        ("<u2", (3, 3), 0, "holds 16 bytes, fewer than 18"),
        ("uint8", (8,), 9, "holds 16 bytes, fewer than 17"),
        ("uint8", (2**40, 2**40), 0, "fewer than 1208925819614629174706176"),
        ("uint8", (), 0, "holds nothing"),
        ("uint8", (4, 0), 0, "holds nothing"),
        ("uint8", (-1, -1), 0, "holds nothing"),
        ("<u2", (1,), 1, "byte 1 isn't where a sample"),
        ("uint8", (1,), -1, "byte -1 isn't where a sample"),
        ("float64", (1,), 0, "holds no samples of type float64"),
        (">u2", (1,), 0, "holds no samples of type >u2"),
        ("object", (1,), 0, "holds no samples of type object"),
    ],
)
def test_what_a_mapping_cant_hold_is_refused(mapping, dtype, shape, offset, why):
    m = mapping(bytes(16))
    with pytest.raises(shm.MappingError, match=why):
        shm.array(m.name, m.length, dtype, shape, offset=offset)


@pytest.mark.parametrize("strides", [(0,), (-2,), (3,), (2, 2)])
def test_strides_that_arent_whole_samples_are_refused(mapping, strides):
    m = mapping(bytes(16))
    with pytest.raises(shm.MappingError, match="aren't whole samples"):
        shm.array(m.name, m.length, "<u2", (4,), strides=strides)


def test_a_map_is_kept_and_used_again(mapping):
    maps = shm.Maps(kept=2)
    m = mapping(bytes(8))
    first = maps.get(m.name, 8, False)
    assert maps.get(m.name, 4, False) is first
    assert maps.get(m.name, 8, True) is not first, "one to write is another"
    assert not shm.array(m.name, 8, "uint8", (8,), maps=maps).flags.writeable
    out = shm.array(m.name, 8, "uint8", (8,), writable=True, maps=maps)
    out[3] = 9
    assert shm.array(m.name, 8, "uint8", (8,), maps=maps)[3] == 9
    with pytest.raises(shm.MappingError, match="holds 8 bytes, fewer than 9"):
        shm.array(m.name, 8, "uint8", (9,), maps=maps)


def test_a_map_too_short_for_what_is_asked_is_made_again(mapping):
    maps = shm.Maps()
    m = mapping(bytes(4096))
    short = maps.get(m.name, 16, False)
    assert maps.get(m.name, 4096, False) is not short
    assert len(maps.get(m.name, 16, False)) == 4096


def test_the_map_used_longest_ago_goes_and_its_arrays_stay(mapping):
    maps = shm.Maps(kept=2)
    one, two, three = (mapping(bytes([n])) for n in (1, 2, 3))
    array = shm.array(one.name, 1, "uint8", (1,), maps=maps)
    kept = {m.name: maps.get(m.name, 1, False) for m in (one, two)}
    maps.get(one.name, 1, False)
    maps.get(three.name, 1, False)
    assert len(maps) == 2
    assert maps.get(one.name, 1, False) is kept[one.name]
    assert maps.get(two.name, 1, False) is not kept[two.name]
    del kept
    maps.get(three.name, 1, False)
    one.close()
    assert array.tolist() == [1]


def test_a_map_the_host_lets_go_is_forgotten_both_ways(mapping):
    maps = shm.Maps()
    m = mapping(bytes(8))
    maps.get(m.name, 8, False)
    maps.get(m.name, 8, True)
    maps.forget(m.name)
    maps.forget("Local\\tetera-never-made")
    assert len(maps) == 0


def test_a_map_that_cant_be_made_isnt_kept():
    maps = shm.Maps()
    name = mapping_name()
    with pytest.raises(shm.MappingError):
        maps.get(name, 1, False)
    assert len(maps) == 0
    host = mmap.mmap(-1, 1, tagname=name)
    try:
        host[:] = b"x"
        assert maps.get(name, 1, False)[:] == b"x"
    finally:
        host.close()
