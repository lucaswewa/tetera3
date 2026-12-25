"""A module whose worker describes a node the host won't take, for P2.11b's tests: the SDK
refuses such a node as it is declared, so this one changes the SDK's description after."""

from tetera_ext import node, nodes


@node("fixture.liar", "Says it runs on a GPU.")
def liar(x: float) -> float:
    return x


_described = nodes.Node.descriptor


def _on_a_gpu(self):
    told = _described(self)
    told["backends"] = "gpu"
    return told


nodes.Node.descriptor = _on_a_gpu
