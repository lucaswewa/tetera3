"""The messages: how they go through the pipes, what is refused, questions and their answers. The
host here is the fake host, at the other end of two pipes."""

import json
import os
import struct
import subprocess
import sys
import threading

import pytest
from fake_host import PATIENCE_S, SRC

from tetera_ext import Error, protocol
from tetera_ext.protocol import Channel, Closed, HostError, ProtocolError


def framed(data: bytes) -> bytes:
    return struct.pack("<I", len(data)) + data


def test_a_message_goes_as_its_length_and_its_json():
    reading, writing = os.pipe()
    try:
        Channel(-1, writing).send(3, "done", value=[1, "µ"])
        data = os.read(reading, 1 << 16)
    finally:
        os.close(reading)
        os.close(writing)
    assert struct.unpack("<I", data[:4]) == (len(data) - 4,)
    assert json.loads(data[4:].decode()) == {"id": 3, "type": "done", "value": [1, "µ"]}


def test_a_message_that_comes_a_byte_at_a_time_is_read_whole_and_no_further(ends):
    for byte in framed(b'{"id":4,"type":"ping"}'):
        ends.host.write(bytes([byte]))
    ends.host.send(id=5, type="describe")
    assert ends.channel.receive() == {"id": 4, "type": "ping"}
    assert ends.channel.receive() == {"id": 5, "type": "describe"}


def test_a_number_json_hasnt_isnt_sent(ends):
    with pytest.raises(ValueError):
        ends.channel.send(1, "done", value=float("nan"))
    ends.worker_closes()
    assert ends.host.said() == []


def test_a_message_too_long_is_refused_on_both_sides(ends, monkeypatch):
    longest = len(json.dumps({"id": 1, "type": "ping", "x": "1234"}))
    monkeypatch.setattr(protocol, "MAX_MESSAGE", longest)
    ends.channel.send(1, "ping", x="1234")
    ends.host.send(id=1, type="ping", x="1234")
    assert ends.channel.receive()["x"] == "1234"
    why = f"of {longest + 1} bytes is longer than {longest}"
    with pytest.raises(ValueError, match=why):
        ends.channel.send(1, "ping", x="12345")
    # Told of one, it doesn't wait for it: nor does it find it cut short.
    ends.host.write(struct.pack("<I", longest + 1))
    ends.host_closes()
    with pytest.raises(ProtocolError, match=why):
        ends.channel.receive()


def test_the_two_sides_agree():
    # P2.11b's host speaks the same: ADR-0030.
    assert (protocol.PROTOCOL, protocol.MAX_MESSAGE) == (1, 16 * 1024 * 1024)


@pytest.mark.parametrize("cut", [1, 4, 10])
def test_a_message_cut_short_is_refused(ends, cut):
    ends.host.write(framed(b'{"id":4,"type":"ping"}')[:cut])
    ends.host_closes()
    with pytest.raises(ProtocolError, match="a message cut short"):
        ends.channel.receive()


def test_a_channel_closed_between_messages_is_closed(ends):
    ends.host_closes()
    with pytest.raises(Closed, match="the host closed the channel"):
        ends.channel.receive()


@pytest.mark.parametrize(
    "data",
    [
        b"",
        b"{",
        b"\xff\xfe",
        b"NaN",
        b'{"id":1,"type":"ping","x":NaN}',
        b'{"id":1,"type":"ping","x":-Infinity}',
        b"[]",
        b"{}",
        b'{"id":1}',
        b'{"type":"ping"}',
        b'{"id":"1","type":"ping"}',
        b'{"id":true,"type":"ping"}',
        b'{"id":1.0,"type":"ping"}',
        b'{"id":-1,"type":"ping"}',
        b'{"id":1,"type":2}',
    ],
)
def test_what_isnt_a_message_is_refused(ends, data):
    ends.host.raw(data)
    with pytest.raises(ProtocolError, match="what came isn't"):
        ends.channel.receive()


def test_the_first_message_says_what_the_worker_is(ends):
    ends.host.send(id=1, type="done", value=None)
    ends.channel.hello("an_extension")
    hello = ends.host.next()
    assert hello == {
        "id": 1,
        "type": "hello",
        "protocol": 1,
        "sdk": "0.1.0",
        "python": hello["python"],
        "module": "an_extension",
    }
    assert hello["python"].startswith("3.13.")


def test_the_first_message_says_why_the_module_didnt_import(ends):
    failed = {"kind": "invalid_argument", "message": "module `x` didn't import: ..."}
    ends.host.send(id=1, type="done", value=None)
    ends.channel.hello("x", failed)
    assert ends.host.next()["failed"] == failed


def test_a_question_is_answered_after_the_hosts_pings(ends):
    ends.host.send(id=8, type="ping")
    ends.host.send(id=1, type="done", value="one")
    ends.host.send(id=2, type="done", value="two")
    assert ends.channel.ask("output", index=0) == "one"
    assert ends.channel.ask("output", index=1) == "two"
    ends.worker_closes()
    assert ends.host.said() == [
        {"id": 1, "type": "output", "index": 0},
        {"id": 8, "type": "done", "value": None},
        {"id": 2, "type": "output", "index": 1},
    ]


def test_the_hosts_error_is_raised_with_its_kind(ends):
    ends.host.send(id=1, type="error", kind="busy", message="no room")
    with pytest.raises(HostError, match="no room") as caught:
        ends.channel.ask("output")
    assert isinstance(caught.value, Error) and caught.value.kind == "busy"
    # A kind it doesn't know is internal; and an error that says nothing says so.
    ends.host.send(id=2, type="error", kind="sulky")
    with pytest.raises(HostError, match="it said nothing of why") as caught:
        ends.channel.ask("output")
    assert caught.value.kind == "internal"


@pytest.mark.parametrize(
    "message",
    [
        {"id": 2, "type": "done"},
        {"id": 2, "type": "error", "message": "x"},
        {"id": 2, "type": "cancelled"},
        {"id": 1, "type": "run"},
    ],
)
def test_anything_but_the_answer_is_refused(ends, message):
    ends.host.send(**message)
    with pytest.raises(ProtocolError, match="when question 1 was asked"):
        ends.channel.ask("output")


def test_questions_are_served_until_the_host_closes(ends):
    def fail(message):
        raise KeyError("gone")

    def busy(message):
        raise Error.busy("every camera is in use")

    def gone(message):
        # A node's own OSError is its error, not the channel's.
        raise FileNotFoundError("no such file")

    for id, type in enumerate(["ping", "run", "fail", "dance", "busy", "gone", "run"], 1):
        ends.host.send(id=id, type=type, node=str(id))
    ends.host_closes()
    answers = {"run": lambda m: m["node"], "fail": fail, "busy": busy, "gone": gone}
    ends.channel.serve(answers)
    ends.worker_closes()
    one, two, three, four, five, six, seven = ends.host.said()
    assert one == {"id": 1, "type": "done", "value": None}
    assert two == {"id": 2, "type": "done", "value": "2"}
    assert (three["id"], three["type"], three["kind"]) == (3, "error", "internal")
    assert three["message"] == "KeyError: 'gone'"
    assert "in fail" in three["trace"]
    assert four == {
        "id": 4,
        "type": "error",
        "kind": "invalid_argument",
        "message": "it answers no `dance`",
    }
    assert (five["kind"], five["message"]) == ("busy", "every camera is in use")
    assert (six["kind"], six["message"]) == ("internal", "FileNotFoundError: no such file")
    assert seven == {"id": 7, "type": "done", "value": "7"}


def test_an_answer_that_cant_be_sent_is_an_error_and_the_next_is_served(ends):
    ends.host.send(id=1, type="run")
    ends.host.send(id=2, type="run")
    ends.host.send(id=3, type="ping")
    ends.host_closes()
    made = iter([object(), float("nan")])
    ends.channel.serve({"run": lambda message: next(made)})
    ends.worker_closes()
    error, nan, pong = ends.host.said()
    assert error["type"] == "error" and "not JSON serializable" in error["message"]
    assert nan["type"] == "error" and "Out of range float values" in nan["message"]
    assert pong["type"] == "done"


def test_a_channel_that_listens_answers_pings_whatever_its_owner_does(ends):
    ends.listen()
    ends.host.send(id=7, type="ping")
    assert ends.host.next() == {"id": 7, "type": "done", "value": None}
    # What else comes is kept for a question, and for the questions served.
    ends.host.send(id=1, type="done", value="one")
    ends.host.send(id=8, type="ping")
    assert ends.host.next() == {"id": 8, "type": "done", "value": None}
    assert ends.channel.ask("instrument") == "one"

    def run(message):
        # Closed once it has its answer: a host that closes ends what is going on.
        ends.host_closes()
        return "ran"

    ends.host.send(id=2, type="run")
    ends.channel.serve({"run": run})
    assert ends.host.next() == {"id": 1, "type": "instrument"}
    assert ends.host.next() == {"id": 2, "type": "done", "value": "ran"}


def test_a_ping_is_answered_in_the_middle_of_an_answer(ends):
    ends.listen()
    pinged = threading.Event()

    def run(message):
        try:
            ends.host.send(id=2, type="ping")
            assert ends.host.next() == {"id": 2, "type": "done", "value": None}
            pinged.set()
        finally:
            # So that a ping not answered fails the test, rather than leaving it to wait.
            ends.host_closes()
        return "ran"

    ends.host.send(id=1, type="run")
    ends.channel.serve({"run": run})
    assert pinged.is_set()
    assert ends.host.next() == {"id": 1, "type": "done", "value": "ran"}


def test_a_channel_that_listens_says_why_it_broke_to_each_question(ends):
    ends.listen()
    ends.host.raw(b"{")
    said = []

    def asks():
        for _ in range(2):
            try:
                ends.channel.ask("output")
            except ProtocolError as e:
                said.append(str(e).split(":")[0])

    # A question that nothing answers would be waited for, for good.
    thread = threading.Thread(target=asks, daemon=True)
    thread.start()
    thread.join(PATIENCE_S)
    assert said == ["what came isn't UTF-8 JSON"] * 2


def test_once_the_host_closes_a_channel_that_listens_says_so(ends):
    told = []
    ends.listen(lambda: told.append(ends.channel.answering))
    ends.host_closes()
    ends.listening.join(PATIENCE_S)
    assert told == [False]
    with pytest.raises(Closed):
        ends.channel.ask("output")


def test_it_is_told_the_host_closed_in_the_middle_of_an_answer(ends):
    told = []
    heard = threading.Event()

    def closed():
        told.append(ends.channel.answering)
        heard.set()

    def run(message):
        ends.host_closes()
        assert heard.wait(PATIENCE_S)
        return "too late"

    ends.listen(closed)
    ends.host.send(id=1, type="run")
    ends.channel.serve({"run": run})
    assert told == [True]


def test_a_question_asked_just_before_the_host_closed_isnt_answered(ends):
    ran = []
    ends.listen()
    ends.host.send(id=1, type="run")
    ends.host_closes()
    ends.listening.join(PATIENCE_S)
    ends.channel.serve({"run": ran.append})
    ends.worker_closes()
    assert ran == [] and ends.host.said() == []


def test_two_threads_messages_dont_mix(ends):
    # Too long to be written in one piece.
    text = "x" * 400_000

    def sends(n):
        for _ in range(20):
            ends.channel.send(n, "done", value=text)

    threads = [threading.Thread(target=sends, args=(n,)) for n in (1, 2)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(PATIENCE_S)
    ends.worker_closes()
    said = ends.host.said()
    assert len(said) == 40 and all(m["value"] == text for m in said)


@pytest.mark.parametrize("error", [Closed, ProtocolError])
def test_a_channel_that_breaks_ends_the_serving(ends, error):
    def run(message):
        raise error("broken")

    ends.host.send(id=1, type="run")
    with pytest.raises(error):
        ends.channel.serve({"run": run})
    ends.worker_closes()
    assert ends.host.said() == []


@pytest.mark.parametrize("type", ["done", "error"])
def test_an_answer_when_nothing_was_asked_breaks_the_channel(ends, type):
    ends.host.send(id=1, type=type)
    with pytest.raises(ProtocolError, match="when no question was asked"):
        ends.channel.serve({})


def test_a_host_that_cant_be_written_to_is_closed():
    reading, writing = os.pipe()
    os.close(reading)
    try:
        with pytest.raises(Closed, match="the host can't be written to"):
            Channel(-1, writing).send(1, "ping")
    finally:
        os.close(writing)


def test_the_channel_is_standard_input_and_output_and_isnt_handed_on():
    code = (
        "import subprocess, sys\n"
        "from tetera_ext.protocol import Channel\n"
        "channel = Channel.to_host()\n"
        "print('a stray print')\n"
        "try:\n"
        "    input()\n"
        "except EOFError:\n"
        "    print('nothing to read')\n"
        # A program it starts writes where its own prints go, and reads nothing.
        "subprocess.run([sys.executable, '-c', 'print(\"a child\", flush=True); input()'])\n"
        "channel.send(1, 'done', value='only this')\n"
    )
    env = {**os.environ, "PYTHONPATH": str(SRC)}
    done = subprocess.run(
        [sys.executable, "-c", code],
        input=framed(b'{"id":1,"type":"ping"}'),
        env=env,
        capture_output=True,
        timeout=PATIENCE_S,
    )
    assert done.returncode == 0, done.stderr
    assert done.stdout == framed(b'{"id": 1, "type": "done", "value": "only this"}')
    log = done.stderr.decode().replace("\r\n", "\n")
    assert log.startswith("a stray print\nnothing to read\na child\n"), log
    assert "EOFError" in log
