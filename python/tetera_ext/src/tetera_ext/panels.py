"""Panels, and card types, as data (ADR-0030).

    from tetera_ext import card_type, panel

    panel(
        "example.settings",
        "Example",
        place="settings",
        thing="example_stack",
        elements=[{"kind": "integer", "property": "frames", "label": "Frames", "min": 1}],
    )

    card_type(
        "example.stack",
        "Example stack",
        icon="stacks",
        kinds=["stack"],
        workflow="example_stack",
        fields={"Frames": "frames", "Size": "size", "Exposure": "exposure"},
    )

- **A panel** is one the app shows beyond those of devices and workflows: its ID, its title,
  where it goes (`tab`, `settings` or `view`), the Thing its elements bind unless they name
  another, and its elements, as `tetera-ui-api`'s panel schema says them.
- **A card type** is how the Gallery shows a kind of dataset: its name, its title, its icon (a
  Material Symbol's name), the kinds of dataset it shows, the workflow whose datasets alone it
  shows if one is named, its fields, actions and downloads, and its viewer, as
  `tetera-data-api`'s `CardType` says them. A field's value may be given by its name alone, as
  `"frames"`, and the viewer too, as `"frames"` or `"none"`.

They are data: the host checks each as it checks its own, at once, and refuses the module,
saying which and why. Only their shape is checked here.
"""

from typing import Any

# Where the app shows a panel.
PLACES = ("tab", "settings", "view")

# Every panel declared, by its ID, as the host is told of it.
_PANELS: dict[str, dict[str, Any]] = {}

# Every card type declared, by its name, as the host is told of it.
_CARD_TYPES: dict[str, dict[str, Any]] = {}


def panel(
    id: str,
    title: str,
    *,
    place: str,
    thing: str,
    elements: list[dict[str, Any]],
) -> None:
    """Declares panel `id`, titled `title`, shown at `place`, `tab`, `settings` or `view`, its
    `elements` binding `thing`'s properties and actions unless they name another Thing."""
    try:
        for what, text in (("ID", id), ("title", title), ("Thing", thing)):
            _text(what, text)
        if place not in PLACES:
            raise TypeError(f"its place is one of {', '.join(PLACES)}, not {place!r}")
        made = {
            "id": id,
            "title": title,
            "place": place,
            "thing": thing,
            "panel": {"elements": _list("elements", elements)},
        }
    except TypeError as e:
        raise TypeError(f"panel `{id}`: {e}") from e
    if id in _PANELS:
        raise ValueError(f"panel `{id}` is declared twice")
    _PANELS[id] = made


def card_type(
    name: str,
    title: str,
    *,
    icon: str,
    kinds: list[str],
    workflow: str | None = None,
    fields: dict[str, Any] | list[dict[str, Any]] | None = None,
    actions: list[dict[str, Any]] | None = None,
    downloads: list[dict[str, Any]] | None = None,
    viewer: str | dict[str, Any] = "frames",
) -> None:
    """Declares card type `name`, titled `title` in the Gallery's filter, with `icon`, for
    datasets of `kinds`: only `workflow`'s, if it is named. `fields` are what its cards show, in
    order, each a label and where its value comes from; `actions` and `downloads` what they
    offer; `viewer` how the viewer opens one of its datasets."""
    try:
        for what, text in (("name", name), ("title", title), ("icon", icon)):
            _text(what, text)
        made: dict[str, Any] = {
            "name": name,
            "title": title,
            "icon": icon,
            "kinds": [_text("a kind", kind) for kind in _list("kinds", kinds)],
        }
        if workflow is not None:
            made["workflow"] = _text("workflow", workflow)
        made["fields"] = _fields(fields)
        made["actions"] = _list("actions", actions or [])
        made["downloads"] = _list("downloads", downloads or [])
        if isinstance(viewer, str):
            viewer = {"type": viewer}
        if not isinstance(viewer, dict):
            raise TypeError(f"its viewer is a name or an object, not {viewer!r}")
        made["viewer"] = dict(viewer)
    except TypeError as e:
        raise TypeError(f"card type `{name}`: {e}") from e
    if name in _CARD_TYPES:
        raise ValueError(f"card type `{name}` is declared twice")
    _CARD_TYPES[name] = made


def declared() -> dict[str, dict[str, Any]]:
    """Every panel declared so far, by its ID."""
    return dict(_PANELS)


def declared_card_types() -> dict[str, dict[str, Any]]:
    """Every card type declared so far, by its name."""
    return dict(_CARD_TYPES)


def _fields(given: dict[str, Any] | list[dict[str, Any]] | None) -> list[dict[str, Any]]:
    """A card type's fields, each a label and where its value comes from: a value given by its
    name alone is `{"from": <name>}`."""
    if given is None:
        return []
    if isinstance(given, dict):
        given = [{"label": label, "value": value} for label, value in given.items()]
    fields = []
    for field in _list("fields", given):
        value = field.get("value")
        if isinstance(value, str):
            field = {**field, "value": {"from": value}}
        fields.append(field)
    return fields


def _text(what: str, given: Any) -> str:
    """`given`, if it is a text that isn't blank."""
    if not isinstance(given, str) or not given.strip():
        raise TypeError(f"its {what} is a text that isn't blank, not {given!r}")
    return given


def _list(what: str, given: Any) -> list[Any]:
    """`given`, if it is a list of objects, or of texts for `kinds`, as a list of copies."""
    if not isinstance(given, list | tuple):
        raise TypeError(f"its {what} are a list, not {given!r}")
    wanted = str if what == "kinds" else dict
    if not all(isinstance(item, wanted) for item in given):
        said = "texts" if wanted is str else "objects"
        raise TypeError(f"its {what} are a list of {said}, not {given!r}")
    return [dict(item) if isinstance(item, dict) else item for item in given]
