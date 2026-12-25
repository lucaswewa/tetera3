"""Errors with their kind, and how an `error` answer says one."""

import pytest

from tetera_ext import Error
from tetera_ext.errors import KINDS, described
from tetera_ext.schema import ParameterError


def test_the_kinds_are_tetera_cores():
    # `tetera_core::ErrorKind`, as it serialises.
    assert KINDS == (
        "invalid_argument",
        "not_found",
        "busy",
        "hardware",
        "timeout",
        "cancelled",
        "internal",
    )


@pytest.mark.parametrize("kind", KINDS)
def test_each_kind_has_its_own_way_to_say_it(kind):
    error = getattr(Error, kind)("what went wrong")
    assert (error.kind, error.message, str(error)) == (kind, "what went wrong", "what went wrong")
    assert Error(kind, "x").kind == kind


def test_a_kind_tetera_hasnt_is_refused():
    with pytest.raises(ValueError, match="an error's kind is one of invalid_argument, "):
        Error("sulky", "x")


def raised(error: BaseException) -> BaseException:
    try:
        raise error
    except BaseException as e:
        return e


def test_an_error_is_said_with_its_kind_and_its_trace():
    told = described(raised(Error.hardware("the stage stalled")))
    assert (told["kind"], told["message"]) == ("hardware", "the stage stalled")
    assert "at" not in told
    assert told["trace"].startswith("Traceback") and "raise error" in told["trace"]


def test_parameters_that_wont_do_say_where():
    told = described(raised(ParameterError("`level` is missing", "/level")))
    assert (told["kind"], told["message"], told["at"]) == (
        "invalid_argument",
        "`level` is missing",
        "/level",
    )


@pytest.mark.parametrize(
    ("error", "kind", "message"),
    [
        (TimeoutError("too long"), "timeout", "TimeoutError: too long"),
        (ValueError("bad"), "internal", "ValueError: bad"),
        (KeyError("k"), "internal", "KeyError: 'k'"),
        (SystemExit(3), "internal", "SystemExit: 3"),
    ],
)
def test_any_other_exception_is_internal_but_a_timeout(error, kind, message):
    told = described(raised(error))
    assert (told["kind"], told["message"]) == (kind, message)
