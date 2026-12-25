"""What the tests share: a channel in this process with its fake host, workers started as the host
starts them, and nodes declared afresh for each test."""

import pytest
from fake_host import Ends, Worker

from tetera_ext import nodes


@pytest.fixture(autouse=True)
def none_declared(monkeypatch):
    """Each test declares its own nodes."""
    monkeypatch.setattr(nodes, "_NODES", {})


@pytest.fixture
def ends():
    """A worker's channel, and its host, at either end of two pipes."""
    made = Ends()
    yield made
    made.close()


@pytest.fixture
def start(tmp_path):
    """Starts workers in an extension's folder, `tmp_path`, as the host does, and ends them
    after the test."""
    started = []

    def start(*args, env=None):
        worker = Worker(tmp_path, *args, env=env)
        started.append(worker)
        return worker

    yield start
    for worker in started:
        worker.end()
