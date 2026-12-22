//! Units in schemas (ADR-0005, ADR-0021).
//!
//! At the API's edge every length is in micrometres and every time in milliseconds, as
//! `f64`. A property with a unit says it in its Thing Description, as the `unit` of its
//! schema: [`UM`] or [`MS`], or the unit its panel shows it in, such as `%`. Names stay
//! OpenFlexure's: a unit is read from the schema, never from a name.
//!
//! A workflow's setting takes its unit from the `unit` keyword of its schema, if a typed
//! setting gives one, or else from the first element of the workflow's panel that shows it
//! in one ([`of_setting`]).
//!
//! ```
//! use serde_json::json;
//! use tetera_api_core::units;
//! use tetera_ext_api::ui::{Number, Panel};
//!
//! let panel = Panel::new(vec![Number::new("exposure", "Exposure").unit(units::MS).into()]);
//! let schema = json!({"type": "number"});
//! assert_eq!(units::of_setting("exposure", &schema, &panel).as_deref(), Some("ms"));
//! assert_eq!(units::of_setting("gain", &schema, &panel), None);
//! ```

use crate::panels;
use serde_json::Value;
use tetera_ext_api::ui::Panel;

/// Micrometres: every length at the API's edge.
pub const UM: &str = "µm";

/// Milliseconds: every time at the API's edge.
pub const MS: &str = "ms";

/// The unit of the setting `name`, whose schema is `schema`, as its panel `panel` shows it:
/// its schema's `unit`, if it is a string, or else the unit of the first number, integer,
/// slider or value in `panel` that shows it with one.
pub fn of_setting(name: &str, schema: &Value, panel: &Panel) -> Option<String> {
    if let Some(unit) = schema.get("unit").and_then(Value::as_str) {
        return Some(unit.to_owned());
    }
    panels::fields(panel)
        .into_iter()
        .filter(|field| field.property == name)
        .find_map(|field| field.unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tetera_ext_api::ui::{Binding, Element, Group, Integer, ReadOnly, Slider, Toggle};

    #[test]
    fn a_settings_unit_is_its_schemas_or_the_first_its_panel_shows_it_in() {
        let panel = Panel::new(vec![
            Toggle::new("on", "On").into(),
            Element::from(Group::section(
                "Where",
                vec![
                    // Another Thing's property of the same name isn't the setting.
                    ReadOnly::new(Binding::of("stage", "z"), "Stage z")
                        .unit("mm")
                        .into(),
                    Slider::new("z", "Height", 0.0, 10.0).into(),
                    ReadOnly::new("z", "Height").unit(UM).into(),
                    Integer::new("z", "Height again").unit("steps").into(),
                ],
            )),
        ]);
        let number = json!({"type": "number"});
        assert_eq!(of_setting("z", &number, &panel).as_deref(), Some(UM));
        assert_eq!(of_setting("on", &number, &panel), None);
        let typed = json!({"type": "number", "unit": MS});
        assert_eq!(of_setting("z", &typed, &panel).as_deref(), Some(MS));
        // A `unit` that isn't a string is no unit.
        let odd = json!({"type": "number", "unit": 3});
        assert_eq!(of_setting("z", &odd, &panel).as_deref(), Some(UM));
    }
}
