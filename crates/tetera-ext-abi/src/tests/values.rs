//! A node's values both ways across ABI 1: a scalar and a table, and nothing else yet.

use crate::abi::{Kind, Str, Value as Lent};
use crate::values::{lend, take};
use serde_json::json;
use tetera_node_api::{Channels, Image, Table, Value};

/// `lent`, taken back.
#[allow(unsafe_code)]
fn taken(lent: &Lent) -> Result<Value, String> {
    // SAFETY: each test's text outlives the read.
    unsafe { take(lent) }
}

#[test]
fn a_scalar_and_a_table_are_lent_and_taken_back_as_they_were() {
    let mut texts = Vec::new();
    let scalar = lend(&Value::Scalar(2.5), &mut texts).unwrap();
    assert_eq!((scalar.kind, scalar.scalar), (Kind::SCALAR, 2.5));
    assert!(texts.is_empty(), "a scalar has no text");
    assert_eq!(taken(&scalar), Ok(Value::Scalar(2.5)));

    let table: Table = (json!({ "b": 2, "a": "text", "list": [1, 2] })
        .as_object()
        .cloned())
    .unwrap();
    let tables = [table.clone(), Table::new()];
    let lent: Vec<Lent> = (tables.iter())
        .map(|t| lend(&Value::Table(t.clone()), &mut texts).unwrap())
        .collect();
    // Each text stays where it was lent as more are kept.
    assert_eq!(texts, [r#"{"b":2,"a":"text","list":[1,2]}"#, "{}"]);
    assert_eq!(lent[0].kind, Kind::TABLE);
    assert_eq!(taken(&lent[0]), Ok(Value::Table(table)), "its order kept");
    assert_eq!(taken(&lent[1]), Ok(Value::Table(Table::new())));
}

#[test]
fn what_abi_1_doesnt_carry_is_refused_both_ways() {
    let image = Value::from(Image::new(1, 1, Channels::One, vec![7_u8]).unwrap());
    assert_eq!(
        lend(&image, &mut Vec::new()).unwrap_err(),
        "it is an image of 1 channel of u8, and ABI 1 carries scalars and tables alone"
    );
    for kind in [0, 2, 99] {
        let lent = Lent {
            kind: Kind(kind),
            ..Lent::NONE
        };
        assert_eq!(
            taken(&lent).unwrap_err(),
            format!("its kind is {kind}, and ABI 1 carries scalars and tables alone")
        );
    }
    let table = |text: &str| Lent {
        kind: Kind::TABLE,
        text: Str::of(text),
        ..Lent::NONE
    };
    let list = taken(&table("[1, 2]")).unwrap_err();
    assert!(
        list.starts_with("its table isn't a JSON object: "),
        "{list}"
    );
    let latin1 = [0xe9_u8];
    let bad = Lent {
        kind: Kind::TABLE,
        text: Str {
            ptr: latin1.as_ptr(),
            len: 1,
        },
        ..Lent::NONE
    };
    assert_eq!(taken(&bad).unwrap_err(), "its table isn't UTF-8");
}
