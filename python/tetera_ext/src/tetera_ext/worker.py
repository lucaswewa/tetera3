"""A worker: imports an extension's module, and runs its nodes and workflows for the host
(ADR-0030).

The host starts it in the extension's folder, with the SDK's folder on its path, and talks to it
through its standard input and output:

    python -P -m tetera_ext.worker <module>

It imports the module, tells the host it has, or why it hasn't, and answers the host's questions
until the host closes the channel, which ends it even in the middle of a node's or a workflow's
run. It ignores Ctrl+C and Ctrl+Break: it ends with its host.
"""

import importlib
import os
import signal
import sys
import time
import traceback
from typing import Any

from . import nodes, schema, shm, values
from . import panels as _panels
from . import workflows as _workflows
from .errors import Error
from .instrument import Instrument
from .protocol import Channel, Closed, HostError, Message, ProtocolError

# Its exit codes.
CLOSED = 0
"""The host closed the channel: the worker's work is done."""
UNIMPORTED = 1
"""The module didn't import, and the hello said why."""
BROKEN = 2
"""What came isn't a message, or isn't one that can come now: the worker said so, under id 0."""
REFUSED = 3
"""The host refused the hello: it speaks another protocol, say."""


def serve(
    channel: Channel,
    found: dict[str, nodes.Node],
    maps: shm.Maps | None = None,
    *,
    workflows: dict[str, _workflows.Workflow] | None = None,
    panels: dict[str, dict[str, Any]] | None = None,
    card_types: dict[str, dict[str, Any]] | None = None,
) -> None:
    """Answers the host's questions with the nodes `found`, and the `workflows`, `panels` and
    `card_types`, until it closes the channel.

    - `describe`: each node's descriptor, and its limit if it has one; each workflow's
      descriptor; and each panel and card type.
    - `check`: a node's parameters, checked, with the defaults of those left out.
    - `run`: a node's outputs, from its inputs and parameters, and how long it took.
    - `unmap`: lets go the mappings named, which the host is done with.
    - `work`: runs a workflow with its settings, asking the host to drive the instrument: what
      it did, and what it gives back.
    """
    maps = shm.Maps() if maps is None else maps
    workflows = {} if workflows is None else workflows
    panels = {} if panels is None else panels
    card_types = {} if card_types is None else card_types

    def describe(_: Message) -> Any:
        return {
            "nodes": [node.describe() for node in found.values()],
            "workflows": [flow.describe() for flow in workflows.values()],
            "panels": list(panels.values()),
            "card_types": list(card_types.values()),
        }

    def named(message: Message) -> nodes.Node:
        name = message.get("node")
        node = found.get(name) if isinstance(name, str) else None
        if node is None:
            has = ", ".join(f"`{n}`" for n in found) or "none"
            raise Error.not_found(f"there is no node `{name}`; there are {has}")
        return node

    def check(message: Message) -> Any:
        node = named(message)
        return {"parameters": schema.check(node.parameters, message.get("parameters"))}

    def run(message: Message) -> Any:
        node = named(message)
        sent = message.get("inputs")
        if not isinstance(sent, list):
            raise Error.invalid_argument(f"a run's inputs are a list, not {sent!r}")
        if len(sent) != len(node.inputs):
            raise Error.invalid_argument(
                f"node `{node.id}` takes {len(node.inputs)} inputs, not {len(sent)}"
            )
        inputs, types = [], []
        for port, value in zip(node.inputs, sent):
            taken, kind = values.read(value, maps)
            if not port.type.accepts(kind):
                raise Error.invalid_argument(
                    f"node `{node.id}`'s input `{port.name}` takes {port.type}, not {kind}"
                )
            inputs.append(taken)
            types.append(kind)
        expected = node.output_types(types)
        start = time.perf_counter()
        made = node.run(inputs, message.get("parameters"))
        work_ms = (time.perf_counter() - start) * 1e3
        outputs = [
            values.write(channel, i, m, kind, f"node `{node.id}`'s output `{port.name}`", maps)
            for i, (port, m, kind) in enumerate(zip(node.outputs, made, expected))
        ]
        return {"outputs": outputs, "work_ms": work_ms}

    def unmap(message: Message) -> Any:
        names = message.get("mappings")
        if not isinstance(names, list) or not all(isinstance(n, str) for n in names):
            raise Error.invalid_argument(
                f"the mappings to let go are a list of names, not {names!r}"
            )
        for name in names:
            maps.forget(name)
        return None

    def work(message: Message) -> Any:
        name = message.get("workflow")
        flow = workflows.get(name) if isinstance(name, str) else None
        if flow is None:
            has = ", ".join(f"`{n}`" for n in workflows) or "none"
            raise Error.not_found(f"there is no workflow `{name}`; there are {has}")
        try:
            return flow.run(Instrument(channel), message.get("settings", {}))
        except (Closed, ProtocolError):
            raise
        except (Exception, SystemExit) as e:
            # Its traceback in the server's log, as the run's error says only what went wrong.
            # A cancel, a `BaseException`, isn't caught: it is no failure.
            print("".join(traceback.format_exception(e)), file=sys.stderr, end="")
            raise

    channel.serve(
        {
            "describe": describe,
            "check": check,
            "run": run,
            "unmap": unmap,
            "work": work,
        }
    )


def main(argv: list[str] | None = None) -> int:
    """Imports the module named, tells the host, and answers it: the exit code."""
    args = sys.argv[1:] if argv is None else argv
    channel = Channel.to_host()
    # Ctrl+C in a console the host shares is for the host, which ends its workers.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGBREAK, signal.SIG_IGN)

    def closed() -> None:
        # Between questions, `serve` hears it and returns. In the middle of a node's run,
        # nothing else would stop it: a host that is killed can't stop its workers.
        if channel.answering:
            sys.stderr.flush()
            os._exit(CLOSED)

    channel.listen(closed)
    module = args[0] if len(args) == 1 else None
    failed = imported(module)
    try:
        channel.hello(module, failed)
        if failed is not None:
            return UNIMPORTED
        serve(
            channel,
            nodes.declared(),
            workflows=_workflows.declared(),
            panels=_panels.declared(),
            card_types=_panels.declared_card_types(),
        )
    except Closed:
        return CLOSED
    except HostError as e:
        print(f"the host refused this worker: {e.message}", file=sys.stderr)
        return REFUSED
    except ProtocolError as e:
        print(f"the channel to the host is broken: {e}", file=sys.stderr)
        try:
            channel.send(0, "error", kind="invalid_argument", message=str(e))
        except Closed:
            pass
        return BROKEN
    return CLOSED


def imported(module: str | None) -> dict[str, Any] | None:
    """Imports `module` from the extension's folder, the working directory: or why it didn't
    import, as an `error` answer says it."""
    if module is None:
        why = "a worker imports one module: `python -P -m tetera_ext.worker <module>`"
        return {"kind": "invalid_argument", "message": why}
    if not all(part.isidentifier() for part in module.split(".")):
        return {"kind": "invalid_argument", "message": f"`{module}` isn't a module's name"}
    _extension_on_path(os.getcwd())
    try:
        importlib.import_module(module)
    except (Exception, SystemExit) as e:
        trace = "".join(traceback.format_exception(e))
        print(trace, file=sys.stderr, end="")
        return {
            "kind": "invalid_argument",
            "message": f"module `{module}` didn't import: {type(e).__name__}: {e}",
            "trace": trace,
        }
    return None


def _extension_on_path(folder: str) -> None:
    """Puts the extension's folder on the module path: after the SDK's, so that none of its
    modules can stand in for the SDK, and before Python's own, as a program's folder is."""
    sdk = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

    def same(a: str, b: str) -> bool:
        return os.path.normcase(os.path.abspath(a)) == os.path.normcase(os.path.abspath(b))

    at = next((i + 1 for i, path in enumerate(sys.path) if same(path, sdk)), 0)
    sys.path.insert(at, folder)


if __name__ == "__main__":
    sys.exit(main())
