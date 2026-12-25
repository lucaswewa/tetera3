"""Panels and card types, declared as data: what the host is told of each, and what isn't shaped as
one."""

import pytest

from tetera_ext import card_type, panel, panels


def test_a_panel_is_told_as_the_host_reads_one():
    elements = [{"kind": "toggle", "property": "enabled", "label": "Simulate"}]
    panel("sim.settings", "Simulation", place="settings", thing="simulation", elements=elements)
    assert panels.declared() == {
        "sim.settings": {
            "id": "sim.settings",
            "title": "Simulation",
            "place": "settings",
            "thing": "simulation",
            "panel": {"elements": elements},
        }
    }
    # A copy: what the author changes after doesn't change what the host is told.
    elements[0]["label"] = "Changed"
    assert panels.declared()["sim.settings"]["panel"]["elements"][0]["label"] == "Simulate"


def test_a_card_type_is_told_as_the_host_reads_one_its_values_and_viewer_by_name():
    card_type(
        "example.stack",
        "Example stack",
        icon="stacks",
        kinds=["stack"],
        workflow="example_stack",
        fields={"Frames": "frames", "Mode": {"from": "setting", "name": "mode"}},
        actions=[{"label": "Redo", "thing": "example_stack", "action": "run"}],
        downloads=[{"label": "Everything (ZIP)", "file": {"of": "archive"}}],
    )
    card_type(
        "example.result",
        "Example result",
        icon="auto_awesome",
        kinds=["result"],
        fields=[{"label": "Size", "value": "size"}],
        viewer={"type": "image", "artifact": "result.png"},
    )
    assert panels.declared_card_types() == {
        "example.stack": {
            "name": "example.stack",
            "title": "Example stack",
            "icon": "stacks",
            "kinds": ["stack"],
            "workflow": "example_stack",
            "fields": [
                {"label": "Frames", "value": {"from": "frames"}},
                {"label": "Mode", "value": {"from": "setting", "name": "mode"}},
            ],
            "actions": [{"label": "Redo", "thing": "example_stack", "action": "run"}],
            "downloads": [{"label": "Everything (ZIP)", "file": {"of": "archive"}}],
            "viewer": {"type": "frames"},
        },
        "example.result": {
            "name": "example.result",
            "title": "Example result",
            "icon": "auto_awesome",
            "kinds": ["result"],
            "fields": [{"label": "Size", "value": {"from": "size"}}],
            "actions": [],
            "downloads": [],
            "viewer": {"type": "image", "artifact": "result.png"},
        },
    }


@pytest.mark.parametrize(
    ("args", "why"),
    [
        ({"id": ""}, "panel ``: its ID is a text that isn't blank"),
        ({"title": None}, "its title is a text that isn't blank, not None"),
        ({"thing": " "}, "its Thing is a text that isn't blank"),
        ({"place": "sidebar"}, "its place is one of tab, settings, view, not 'sidebar'"),
        ({"elements": {"kind": "group"}}, "its elements are a list, not"),
        ({"elements": ["toggle"]}, "its elements are a list of objects"),
    ],
)
def test_what_isnt_shaped_as_a_panel_is_refused(args, why):
    given = {"id": "a.b", "title": "A", "place": "tab", "thing": "a", "elements": []} | args
    with pytest.raises(TypeError, match=why):
        panel(given.pop("id"), given.pop("title"), **given)
    assert panels.declared() == {}


@pytest.mark.parametrize(
    ("args", "why"),
    [
        ({"name": 3}, "card type `3`: its name is a text that isn't blank"),
        ({"icon": ""}, "its icon is a text that isn't blank"),
        ({"kinds": "stack"}, "its kinds are a list, not 'stack'"),
        ({"kinds": [{"kind": "stack"}]}, "its kinds are a list of texts"),
        ({"workflow": ""}, "its workflow is a text that isn't blank"),
        ({"fields": [("Frames", "frames")]}, "its fields are a list of objects"),
        ({"actions": "run"}, "its actions are a list, not 'run'"),
        ({"viewer": 3}, "its viewer is a name or an object, not 3"),
    ],
)
def test_what_isnt_shaped_as_a_card_type_is_refused(args, why):
    given = {"name": "a.b", "title": "A", "icon": "image", "kinds": ["capture"]} | args
    with pytest.raises(TypeError, match=why):
        card_type(given.pop("name"), given.pop("title"), **given)
    assert panels.declared_card_types() == {}


def test_each_is_declared_once():
    panel("a.b", "One", place="tab", thing="a", elements=[])
    with pytest.raises(ValueError, match="panel `a.b` is declared twice"):
        panel("a.b", "Another", place="tab", thing="a", elements=[])
    card_type("a.b", "One", icon="image", kinds=["capture"])
    with pytest.raises(ValueError, match="card type `a.b` is declared twice"):
        card_type("a.b", "Another", icon="image", kinds=["capture"])
    assert panels.declared()["a.b"]["title"] == "One"
    assert panels.declared_card_types()["a.b"]["title"] == "One"
