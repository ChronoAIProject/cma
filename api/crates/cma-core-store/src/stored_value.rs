//! Read one stored field and keep a missing value apart from one that nobody can read.
use mongodb::bson::{Array, Bson, DateTime, Document};

pub mod rules;
pub use rules::{readable, stored_value, StoredNull, StoredValue};

// formal: core — Read a stored field with the reader of its type. | stored_value::rules::stored_value
fn typed<'a, T>(
    stored: Option<&'a Bson>,
    null: StoredNull,
    read: impl FnOnce(&'a Bson) -> Option<T>,
) -> StoredValue<T> {
    let is_null = stored == Some(&Bson::Null);
    stored_value(stored.is_some(), is_null, null, stored.and_then(read))
}

// formal: core — Read a stored text. | stored_value::rules::stored_value
pub fn text(stored: Option<&Bson>, null: StoredNull) -> StoredValue<&str> {
    typed(stored, null, Bson::as_str)
}

// formal: core — Read a stored Int64. | stored_value::rules::stored_value
pub fn int64(stored: Option<&Bson>, null: StoredNull) -> StoredValue<i64> {
    typed(stored, null, Bson::as_i64)
}

// formal: core — Read a stored integer of either width. | BSON | No value has both widths. | stored_value::rules::stored_value
pub fn integer(stored: Option<&Bson>, null: StoredNull) -> StoredValue<i64> {
    typed(stored, null, |stored| {
        stored.as_i64().or_else(|| stored.as_i32().map(i64::from))
    })
}

// formal: core — Read a stored double. An integer is none. | stored_value::rules::stored_value
pub fn double(stored: Option<&Bson>, null: StoredNull) -> StoredValue<f64> {
    typed(stored, null, Bson::as_f64)
}

// formal: core — Read a stored time. A text is none. | stored_value::rules::stored_value
pub fn datetime(stored: Option<&Bson>, null: StoredNull) -> StoredValue<DateTime> {
    typed(stored, null, |stored| stored.as_datetime().copied())
}

// formal: core — Read a stored truth value. | stored_value::rules::stored_value
pub fn boolean(stored: Option<&Bson>, null: StoredNull) -> StoredValue<bool> {
    typed(stored, null, Bson::as_bool)
}

// formal: core — Read a stored list. Its entries are read one by one by the caller. | stored_value::rules::stored_value
pub fn array(stored: Option<&Bson>, null: StoredNull) -> StoredValue<&Array> {
    typed(stored, null, Bson::as_array)
}

// formal: core — Read a stored document. | stored_value::rules::stored_value
pub fn document(stored: Option<&Bson>, null: StoredNull) -> StoredValue<&Document> {
    typed(stored, null, Bson::as_document)
}
