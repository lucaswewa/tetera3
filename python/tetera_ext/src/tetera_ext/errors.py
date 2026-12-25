"""Errors with their kind, as Tetera3's errors have one (`tetera_core::ErrorKind`, ADR-0030).

A node says why it failed by raising `Error`, with one of these kinds:

    raise Error.invalid_argument("the image is too small to find cells in")

Any other exception a node raises is `internal`, and a `TimeoutError` is `timeout`. The host
gives the kind to whatever called the node, as it would a Rust node's error. A workflow's run
that is cancelled ends with `Cancelled`, which is `cancelled`.
"""

import traceback
from typing import Any

# Each kind, as Tetera3's `ErrorKind` serialises it.
KINDS = (
    "invalid_argument",
    "not_found",
    "busy",
    "hardware",
    "timeout",
    "cancelled",
    "internal",
)


class Error(Exception):
    """A failure, with its kind and what it says: the kinds are `KINDS`."""

    def __init__(self, kind: str, message: str) -> None:
        if kind not in KINDS:
            raise ValueError(f"an error's kind is one of {', '.join(KINDS)}, not {kind!r}")
        super().__init__(message)
        self.kind = kind
        self.message = message

    @classmethod
    def invalid_argument(cls, message: str) -> "Error":
        """The request is wrong: a value out of range, an input that won't do."""
        return cls("invalid_argument", message)

    @classmethod
    def not_found(cls, message: str) -> "Error":
        """What was asked for isn't there."""
        return cls("not_found", message)

    @classmethod
    def busy(cls, message: str) -> "Error":
        """It can't be done now: a resource is in use, or used up."""
        return cls("busy", message)

    @classmethod
    def hardware(cls, message: str) -> "Error":
        """A device failed."""
        return cls("hardware", message)

    @classmethod
    def timeout(cls, message: str) -> "Error":
        """It took longer than allowed."""
        return cls("timeout", message)

    @classmethod
    def cancelled(cls, message: str) -> "Error":
        """It was cancelled before it finished."""
        return cls("cancelled", message)

    @classmethod
    def internal(cls, message: str) -> "Error":
        """Something went wrong inside: the node's own fault, not its caller's."""
        return cls("internal", message)


class Cancelled(BaseException):
    """A workflow's run was cancelled: each call to the instrument raises it from then on, and
    it ends the workflow, whose run is then cancelled. It isn't an `Exception`, so that
    `except Exception` doesn't stop it."""

    def __init__(self, message: str = "the run was cancelled") -> None:
        super().__init__(message)
        self.message = message


def described(e: BaseException) -> dict[str, Any]:
    """An exception as an `error` answer says it: its kind, its message, its traceback, and,
    for parameters that won't do, where in them (`at`, a JSON Pointer)."""
    if isinstance(e, Cancelled):
        told = {"kind": "cancelled", "message": e.message}
    elif isinstance(e, Error):
        told: dict[str, Any] = {"kind": e.kind, "message": e.message}
        at = getattr(e, "at", None)
        if at is not None:
            told["at"] = at
    else:
        kind = "timeout" if isinstance(e, TimeoutError) else "internal"
        told = {"kind": kind, "message": f"{type(e).__name__}: {e}"}
    told["trace"] = "".join(traceback.format_exception(e))
    return told
