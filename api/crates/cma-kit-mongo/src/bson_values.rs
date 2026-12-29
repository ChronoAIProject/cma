use bson::Bson;
use serde::Serialize;

use crate::integer::{signed_value, unsigned_value};

mod rules;

pub use rules::finish_record_serialization;
#[cfg(verus_keep_ghost)]
pub use rules::record_serialization_result;

// formal: core — Convert a serializable value to BSON and report driver serialization errors verbatim. | BSON boundary | Serialize once with the driver's BSON serializer and supply its original Display renderer. | bson_values::rules::finish_record_serialization
pub fn record_bson<T: Serialize>(record: &T) -> Result<Bson, String> {
    finish_record_serialization(bson::serialize_to_bson(record), |error| error.to_string())
}

// formal: core — Convert to a signed BSON integer or report the original field-specific range error. | integer::signed_value
pub fn signed(value: u64, field: &str) -> Result<i64, String> {
    signed_value(value).ok_or_else(|| format!("{field} exceeds the BSON integer range"))
}

// formal: core — Convert a stored integer to unsigned or report the original field-specific negative error. | integer::unsigned_value
pub fn unsigned(value: i64, field: &str) -> Result<u64, String> {
    unsigned_value(value).ok_or_else(|| format!("{field} must not be negative"))
}
