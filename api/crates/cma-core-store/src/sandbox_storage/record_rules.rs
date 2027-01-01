//! Compare and encode single fields of a stored record.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_rules_spec.rs");

/// Rule — A stored text matches only when it is present as text and equal.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_text_rule(stored, expected, matches)))]
pub fn stored_text_matches(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

/// Rule — A stored number matches only when it is present in its exact type and equal.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_number_rule(stored, expected, matches)))]
pub fn stored_number_matches(stored: Option<i64>, expected: i64) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredField<T> {
    Value(T),
    Null,
}

/// Rule — A present value is stored unchanged. An absent one is stored as an explicit null.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures stored_field_rule(value, field)))]
pub fn stored_field<T>(value: Option<T>) -> StoredField<T> {
    match value {
        Some(value) => StoredField::Value(value),
        None => StoredField::Null,
    }
}

/// Rule — A server that answered and is refused keeps the text of its refusal. A failed question names what was asked.
#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures topology_prefix_rule(answered, prefix)))]
pub fn topology_prefix(answered: bool) -> &'static str {
    if answered {
        ""
    } else {
        "inspect Mongo transaction topology: "
    }
}
