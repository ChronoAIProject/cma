//! Validate the format and delivery of a stored first message in their original order.

use crate::first_message_shape::{
    valid_first_message_format, valid_first_message_shape, valid_first_message_text,
    FirstMessageFormat, FirstMessageRecordView, MAX_FIRST_MESSAGE_BYTES,
    MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("first_message_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMessageValidation {
    ReadDigest,
    InvalidFields,
    InvalidDelivery,
    Valid,
}

// Rule — Bound the original text before hashing. Reject invalid fields before considering the delivery state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    first_message_validation_result(record, computed_digest, result),
))]
pub fn first_message_validation(
    record: &FirstMessageRecordView<'_>,
    computed_digest: Option<&str>,
) -> FirstMessageValidation {
    use FirstMessageValidation::*;

    let Some(digest) = computed_digest else {
        return if valid_first_message_text(record.origin_key, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES)
            && valid_first_message_text(record.text, MAX_FIRST_MESSAGE_BYTES)
        {
            ReadDigest
        } else {
            InvalidFields
        };
    };
    if !valid_first_message_format(FirstMessageFormat::Record(record, Some(digest))) {
        return InvalidFields;
    }
    if !valid_first_message_shape(&record.delivery) {
        return InvalidDelivery;
    }
    Valid
}
