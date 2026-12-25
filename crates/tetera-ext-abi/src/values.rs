//! A node's values as ABI 1 carries them, both ways: a scalar, its number; a table, its
//! JSON, lent for the call. Frames and images wait for P2.10b.

use crate::abi::{Kind, Str, Value as Lent};
use tetera_node_api::{Table, Value};

/// What ABI 1 carries, for the words that refuse the rest.
const CARRIES: &str = "ABI 1 carries scalars and tables alone";

/// `value`, lent as ABI 1's: a table's JSON kept in `texts`, which must outlive the loan.
pub(crate) fn lend(value: &Value, texts: &mut Vec<String>) -> Result<Lent, String> {
    match value {
        Value::Scalar(number) => Ok(Lent {
            kind: Kind::SCALAR,
            scalar: *number,
            ..Lent::NONE
        }),
        Value::Table(table) => {
            let json = serde_json::to_string(table)
                .map_err(|e| format!("its table won't serialise: {e}"))?;
            // A string's text stays where it is when `texts` grows: only the string moves.
            texts.push(json);
            let text = texts.last().map_or(Str::EMPTY, |json| Str::of(json));
            Ok(Lent {
                kind: Kind::TABLE,
                text,
                ..Lent::NONE
            })
        }
        other => Err(format!("it is {}, and {CARRIES}", other.port_type())),
    }
}

/// The value `lent` holds, read.
///
/// # Safety
///
/// A table's text must be readable, and unchanged, for the length of the call.
#[allow(unsafe_code)]
pub(crate) unsafe fn take(lent: &Lent) -> Result<Value, String> {
    match lent.kind {
        Kind::SCALAR => Ok(Value::Scalar(lent.scalar)),
        Kind::TABLE => {
            // SAFETY: as the caller promises.
            let text = unsafe { lent.text.as_str() }.ok_or("its table isn't UTF-8")?;
            serde_json::from_str::<Table>(text)
                .map(Value::Table)
                .map_err(|e| format!("its table isn't a JSON object: {e}"))
        }
        Kind(other) => Err(format!("its kind is {other}, and {CARRIES}")),
    }
}
