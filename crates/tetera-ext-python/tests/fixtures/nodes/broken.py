"""A module that doesn't import, for P2.11b's tests."""

from tetera_ext import node


@node("fixture.never", "Never declared: the module fails first.")
def never(x: float) -> float:
    return x


print("about to fail", flush=True)
1 / 0
