use crate::first_message_shape::{
    first_message_format_matches, first_message_shape_matches, first_message_text_matches,
};

verus! {

pub open spec fn first_message_validation_result(
    record: &FirstMessageRecordView,
    computed_digest: Option<&str>,
    result: FirstMessageValidation,
) -> bool {
    let bounded_origin = exists |valid: bool|
        #[trigger] first_message_text_matches(record.origin_key, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES, valid)
            && valid;
    let bounded_text = exists |valid: bool|
        #[trigger] first_message_text_matches(record.text, MAX_FIRST_MESSAGE_BYTES, valid) && valid;
    let bounded = bounded_origin && bounded_text;
    let formatted = exists |valid: bool|
        #[trigger] first_message_format_matches(FirstMessageFormat::Record(record, computed_digest), valid)
            && valid;
    let delivery = exists |valid: bool|
        #[trigger] first_message_shape_matches(&record.delivery, valid) && valid;
    match result {
        FirstMessageValidation::ReadDigest => computed_digest is None && bounded,
        FirstMessageValidation::InvalidFields =>
            (computed_digest is None && !bounded) || (computed_digest is Some && !formatted),
        FirstMessageValidation::InvalidDelivery => computed_digest is Some && formatted && !delivery,
        FirstMessageValidation::Valid => computed_digest is Some && formatted && delivery,
    }
}

}
