//! Panels, served for the app (ADR-0011, ADR-0021).
//!
//! - **A Thing serves its own panel as its property `settings_ui`,** as microscope's Things
//!   do: each workflow's Thing its workflow's, here, and each device's Thing its device's,
//!   in `tetera-api-devices`, through [`serve`].
//! - **A panel is served as it serialises,** an object whose schema is `tetera-ui-api`'s
//!   `schema/panel.schema.json` ([`ServedPanel`]). It isn't typed in the Thing Description:
//!   a panel's groups hold panels' elements, and teta-wot's descriptions can't hold a
//!   schema that refers to itself.
//! - **What its Thing lacks is marked, not refused:** each element that binds a property
//!   or action its Thing doesn't have is marked broken, and the app draws it so, as
//!   [`Panel::mark_missing`] says. A Thing that serves a panel logs what it lacks once,
//!   when the server starts. Another Thing's affordances are known by its name alone: an
//!   element bound to a Thing that isn't served is broken, and one bound to a Thing that is
//!   is taken to be sound.
//! - **The panels an extension adds beyond its devices' and workflows' own,** each with the
//!   place the app shows it in, are served by the Thing [`PANELS`](crate::names::PANELS),
//!   as its property `entries`.
//!
//! ```
//! use tetera_api_core::panels;
//! use tetera_ext_api::ui::{Affordance, AffordanceKind, Number, Panel};
//!
//! let panel = Panel::new(vec![
//!     Number::new("exposure", "Exposure").into(),
//!     Number::new("gain", "Gain").into(),
//! ]);
//! let (served, missing) = panels::serve(&panel, |a: &Affordance| a.name == "exposure");
//! assert_eq!(missing.len(), 1);
//! assert_eq!(served.0["elements"][1]["broken"], true);
//! assert_eq!(served.0["elements"][0].get("broken"), None);
//! ```

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::future::Future;
use std::sync::{Arc, OnceLock};
use teta_wot::ThingDefinition;
use teta_wot::prelude::{FunctionalProperty, PropertyError, Server, Thing, ThingCtx};
use tetera_ext_api::Registered;
use tetera_ext_api::panels::{PanelEntry, PanelPlace};
use tetera_ext_api::ui::{Affordance, Binding, Kind, Panel};

/// A panel, as a Thing serves it for the app: the JSON `tetera-ui-api`'s `Panel` serialises
/// to, whose schema is `schema/panel.schema.json`, with each element whose property or
/// action its Thing lacks marked `"broken": true`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ServedPanel(pub Map<String, Value>);

impl ServedPanel {
    /// `panel` as it serialises.
    pub fn of(panel: &Panel) -> Self {
        match serde_json::to_value(panel) {
            Ok(Value::Object(object)) => Self(object),
            // A panel serialises as an object, with its elements.
            _ => Self(Map::new()),
        }
    }
}

/// `panel`, as a Thing whose affordances `has` tells serves it: each element bound to a
/// property or action it lacks marked broken. With it, every affordance it lacks, for the
/// log.
pub fn serve(panel: &Panel, has: impl Fn(&Affordance) -> bool) -> (ServedPanel, Vec<Affordance>) {
    let mut panel = panel.clone();
    let missing = panel.mark_missing(has);
    (ServedPanel::of(&panel), missing)
}

/// Whether the server has a Thing named `thing`, as far as it is known: all are taken to be
/// there before the server has started, when it can't yet be asked.
pub fn served(server: Option<&Server>, thing: &str) -> bool {
    server.is_none_or(|server| server.thing_names().iter().any(|name| name == thing))
}

/// An input or value of a panel, as [`fields`] finds it: the property it shows, and how.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shown {
    /// The property's Thing, if it isn't the panel's own.
    pub(crate) thing: Option<String>,
    /// The property.
    pub(crate) property: String,
    /// What it is labelled.
    pub(crate) label: String,
    /// The unit it is shown in, if any.
    pub(crate) unit: Option<String>,
    /// The help shown with it, if any.
    pub(crate) help: Option<String>,
}

impl Shown {
    fn of(bind: &Binding, label: &str, unit: Option<&String>, help: Option<&String>) -> Self {
        Self {
            thing: bind.thing.clone(),
            property: bind.property.clone(),
            label: label.to_owned(),
            unit: unit.cloned(),
            help: help.cloned(),
        }
    }
}

/// Every input and value of `panel` bound to its own Thing's properties, from the top, groups'
/// in their places.
pub(crate) fn fields(panel: &Panel) -> Vec<Shown> {
    fn walk(elements: &[tetera_ext_api::ui::Element], out: &mut Vec<Shown>) {
        for element in elements {
            let shown = match &element.kind {
                Kind::Group(group) => {
                    walk(&group.elements, out);
                    continue;
                }
                Kind::Number(k) => {
                    let f = &k.field;
                    Shown::of(&f.bind, &f.label, k.unit.as_ref(), f.help.as_ref())
                }
                Kind::Integer(k) => {
                    let f = &k.field;
                    Shown::of(&f.bind, &f.label, k.unit.as_ref(), f.help.as_ref())
                }
                Kind::Slider(k) => {
                    let f = &k.field;
                    Shown::of(&f.bind, &f.label, k.unit.as_ref(), f.help.as_ref())
                }
                Kind::Text(k) => Shown::of(&k.field.bind, &k.field.label, None, None),
                Kind::Toggle(k) => Shown::of(&k.field.bind, &k.field.label, None, None),
                Kind::Select(k) => Shown::of(&k.field.bind, &k.field.label, None, None),
                Kind::Value(k) => Shown::of(&k.bind, &k.label, k.unit.as_ref(), k.help.as_ref()),
                _ => continue,
            };
            if shown.thing.is_none() {
                out.push(shown);
            }
        }
    }
    let mut out = Vec::new();
    walk(&panel.elements, &mut out);
    out
}

/// A panel an extension adds to the app, as the `panels` Thing serves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    /// Its ID, which no other panel has, as `sim.settings`.
    pub id: String,
    /// What the app calls it.
    pub title: String,
    /// Where the app shows it: a tab of its own, a section of Settings, or beside the live
    /// image in View.
    pub place: PanelPlace,
    /// The Thing whose properties and actions its elements bind, unless they name another.
    pub thing: String,
    /// The extension that added it.
    pub by: String,
    /// The panel, each element bound to a Thing that isn't served marked broken.
    pub panel: ServedPanel,
}

/// The Thing that serves the panels extensions add to the app ([`crate::names::PANELS`]).
pub(crate) struct PanelsThing {
    entries: Vec<Registered<PanelEntry>>,
    server: OnceLock<Server>,
}

impl PanelsThing {
    /// The Thing, serving `entries`.
    pub(crate) fn new(entries: Vec<Registered<PanelEntry>>) -> Self {
        Self {
            entries,
            server: OnceLock::new(),
        }
    }

    /// Each entry, as it is served, with what it lacks.
    fn served(&self) -> Vec<(Entry, Vec<Affordance>)> {
        let server = self.server.get();
        (self.entries.iter())
            .map(|Registered { item, by }| {
                let has =
                    |a: &Affordance| served(server, a.thing.as_deref().unwrap_or(&item.thing));
                let (panel, missing) = serve(&item.panel, has);
                let entry = Entry {
                    id: item.id.clone(),
                    title: item.title.clone(),
                    place: item.place,
                    thing: item.thing.clone(),
                    by: by.clone(),
                    panel,
                };
                (entry, missing)
            })
            .collect()
    }
}

impl Thing for PanelsThing {
    fn definition() -> ThingDefinition<Self> {
        let entries = FunctionalProperty::getter(|thing: Arc<Self>| async move {
            Ok::<_, PropertyError>(
                thing
                    .served()
                    .into_iter()
                    .map(|(e, _)| e)
                    .collect::<Vec<_>>(),
            )
        })
        .doc(
            "The panels extensions add.\n\nEach panel an extension adds to the app beyond its \
             devices' and workflows' own: its ID, title, place and Thing, the extension that \
             added it, and the panel, each element bound to a Thing the server lacks marked \
             broken. By ID.",
        );
        ThingDefinition::new("Panels")
            .description(
                "The panels extensions add to the app: tabs of their own, sections of \
                 Settings, and panels beside the live image.",
            )
            .property("entries", entries)
    }

    fn start(self: Arc<Self>, ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let _ = self.server.set(ctx.server().clone());
        for (entry, missing) in self.served() {
            for affordance in missing {
                tracing::warn!(
                    panel = %entry.id,
                    "panel `{}` binds {affordance}, which isn't served: it is drawn broken",
                    entry.id
                );
            }
        }
        async { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::ui::{AffordanceKind, Button, Element, Group, Number, ReadOnly, Toggle};

    fn panel() -> Panel {
        Panel::new(vec![
            Number::new("exposure", "Exposure").unit("ms").into(),
            Element::from(Group::section(
                "More",
                vec![
                    Toggle::new("auto", "Auto").into(),
                    ReadOnly::new(Binding::of("stage", "z"), "Height").into(),
                    Button::new("run", "Run").into(),
                ],
            )),
        ])
    }

    #[test]
    fn a_panel_is_served_as_it_serialises_with_what_its_thing_lacks_marked() {
        let panel = panel();
        let (all, none) = serve(&panel, |_| true);
        assert!(none.is_empty());
        assert_eq!(Value::Object(all.0), serde_json::to_value(&panel).unwrap());
        let (served, missing) = serve(&panel, |a| a.kind == AffordanceKind::Property);
        let names: Vec<&str> = missing.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["run"]);
        let button = &served.0["elements"][1]["elements"][2];
        assert_eq!(button["broken"], true, "{button}");
        // The panel it was given is as it was.
        assert_eq!(serve(&panel, |_| true).1, []);
    }

    #[test]
    fn a_panels_fields_are_its_own_things_inputs_and_values_in_order() {
        let fields = fields(&panel());
        let found: Vec<(&str, &str, Option<&str>)> = (fields.iter())
            .map(|f| (f.property.as_str(), f.label.as_str(), f.unit.as_deref()))
            .collect();
        assert_eq!(
            found,
            [("exposure", "Exposure", Some("ms")), ("auto", "Auto", None)]
        );
    }

    #[test]
    fn before_the_server_starts_every_thing_is_taken_to_be_served() {
        assert!(served(None, "stage"));
        assert!(!served(Some(&Server::detached()), "stage"));
    }
}
