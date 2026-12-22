//! Every kind of element, with every field set or left out at random, nested in groups and
//! shown under conditions, reads back from its JSON as it was.

use crate::panel::*;
use crate::{Binding, Condition, RichText, Span};
use proptest::prelude::*;
use serde_json::Value;

fn name() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.]{0,8}"
}

fn bind() -> impl Strategy<Value = Binding> {
    (proptest::option::of(name()), name()).prop_map(|(thing, property)| Binding { thing, property })
}

/// Any finite number, as JSON holds none other.
fn number() -> impl Strategy<Value = f64> {
    use proptest::num::f64::{NORMAL, SUBNORMAL, ZERO};
    NORMAL | SUBNORMAL | ZERO
}

fn value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        number().prop_map(Value::from),
        any::<String>().prop_map(Value::from),
    ];
    leaf.prop_recursive(2, 8, 3, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(Value::from),
            prop::collection::btree_map(any::<String>(), inner, 0..3)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

fn text() -> impl Strategy<Value = RichText> {
    let span = (
        any::<String>(),
        any::<bool>(),
        any::<bool>(),
        proptest::option::of(any::<String>()),
    )
        .prop_map(|(text, bold, italic, href)| Span {
            text,
            bold,
            italic,
            href,
        });
    prop::collection::vec(span, 0..3)
        .prop_map(|spans| serde_json::from_value(serde_json::to_value(spans).unwrap()).unwrap())
}

fn field() -> impl Strategy<Value = Field> {
    let help = proptest::option::of(any::<String>());
    (
        bind(),
        any::<String>(),
        help,
        any::<Option<u32>>(),
        any::<bool>(),
    )
        .prop_map(|(bind, label, help, read_back_ms, broken)| Field {
            bind,
            label,
            help,
            read_back_ms,
            broken,
        })
}

fn condition() -> impl Strategy<Value = Condition> {
    let leaf = prop_oneof![
        (bind(), value()).prop_map(|(bind, value)| Condition::Equals { bind, value }),
        (bind(), prop::collection::vec(value(), 0..3))
            .prop_map(|(bind, values)| Condition::OneOf { bind, values }),
    ];
    leaf.prop_recursive(3, 8, 3, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(Condition::All),
            prop::collection::vec(inner.clone(), 0..3).prop_map(Condition::Any),
            inner.prop_map(|c| Condition::Not(Box::new(c))),
        ]
    })
}

fn kind() -> impl Strategy<Value = Kind> {
    let unit = || proptest::option::of(any::<String>());
    let limit = || proptest::option::of(number());
    let label = any::<String>;
    let choice = (any::<String>(), value()).prop_map(|(label, value)| Choice { label, value });
    let success = prop_oneof![
        Just(Success::Output),
        any::<String>().prop_map(Success::Message)
    ];
    let button = (
        (
            proptest::option::of(name()),
            name(),
            label(),
            value(),
            proptest::option::of(any::<String>()),
        ),
        (
            any::<bool>(),
            proptest::option::of(name()),
            any::<bool>(),
            proptest::option::of(success),
        ),
        (any::<bool>(), any::<bool>(), any::<bool>()),
    )
        .prop_map(
            |(
                (thing, action, label, input, confirm),
                (dialog, stream, cancellable, success),
                (refresh, secondary, broken),
            )| Button {
                thing,
                action,
                label,
                input,
                confirm,
                progress: if dialog {
                    ProgressPlace::Dialog
                } else {
                    ProgressPlace::Inline
                },
                stream,
                cancellable,
                success,
                refresh,
                secondary,
                broken,
            },
        );
    let leaf = prop_oneof![
        (field(), unit(), limit(), limit(), limit(), any::<bool>()).prop_map(
            |(field, unit, min, max, step, hms)| {
                let input = if hms {
                    InputStyle::DurationHms
                } else {
                    InputStyle::Default
                };
                Kind::Number(Number {
                    field,
                    unit,
                    min,
                    max,
                    step,
                    input,
                })
            }
        ),
        (
            field(),
            unit(),
            any::<Option<i64>>(),
            any::<Option<i64>>(),
            any::<Option<i64>>()
        )
            .prop_map(|(field, unit, min, max, step)| Kind::Integer(Integer {
                field,
                unit,
                min,
                max,
                step
            })),
        (field(), any::<Option<u32>>(), any::<bool>()).prop_map(
            |(field, max_length, multiline)| Kind::Text(TextField {
                field,
                max_length,
                multiline
            })
        ),
        field().prop_map(|field| Kind::Toggle(Toggle { field })),
        (field(), prop::collection::vec(choice, 0..4))
            .prop_map(|(field, options)| Kind::Select(Select { field, options })),
        (field(), unit(), number(), number(), limit()).prop_map(|(field, unit, min, max, step)| {
            Kind::Slider(Slider {
                field,
                unit,
                min,
                max,
                step,
            })
        }),
        button.prop_map(Kind::Button),
        (bind(), label(), limit(), any::<bool>()).prop_map(|(bind, label, max, broken)| {
            Kind::Progress(ProgressBar {
                bind,
                label,
                max,
                broken,
            })
        }),
        (
            bind(),
            label(),
            unit(),
            any::<Option<u8>>(),
            unit(),
            any::<bool>()
        )
            .prop_map(|(bind, label, unit, decimals, help, broken)| Kind::Value(
                ReadOnly {
                    bind,
                    label,
                    unit,
                    decimals,
                    help,
                    broken
                }
            )),
        (text(), prop::collection::vec(text(), 0..3))
            .prop_map(|(text, bullets)| Kind::Help(Help { text, bullets })),
        (proptest::option::of(name()), unit())
            .prop_map(|(camera, label)| Kind::Stream(Stream { camera, label })),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        let layout = prop_oneof![Just(Layout::Column), Just(Layout::Row)];
        let fold = prop_oneof![Just(Fold::Fixed), Just(Fold::Open), Just(Fold::Closed)];
        let element = (inner, proptest::option::of(condition()))
            .prop_map(|(kind, when)| Element { kind, when });
        (
            proptest::option::of(any::<String>()),
            layout,
            fold,
            prop::collection::vec(element, 0..4),
        )
            .prop_map(|(title, layout, fold, elements)| {
                Kind::Group(Group {
                    title,
                    layout,
                    fold,
                    elements,
                })
            })
    })
}

fn element() -> impl Strategy<Value = Element> {
    (kind(), proptest::option::of(condition())).prop_map(|(kind, when)| Element { kind, when })
}

proptest! {
    #[test]
    fn every_element_reads_back_from_its_json(element in element()) {
        let json = serde_json::to_string(&element).unwrap();
        let again: Element = serde_json::from_str(&json).unwrap();
        prop_assert_eq!(&again, &element, "{}", json);
        let panel = Panel::new(vec![element]);
        let again: Panel = serde_json::from_value(serde_json::to_value(&panel).unwrap()).unwrap();
        prop_assert_eq!(again, panel);
    }
}
