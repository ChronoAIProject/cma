use cma_sandbox_domain::first_message_shape::{
    first_message_format_matches, first_message_shape_matches, first_message_text_matches,
    first_message_timestamp, FirstMessageDelivery, FirstMessageFormat, FirstMessageRecordView,
    FirstMessageShape, MAX_FIRST_MESSAGE_BYTES, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES,
};
use cma_sandbox_domain::first_message_validation::{first_message_validation, FirstMessageValidation};
use vstd::prelude::*;

verus! {

pub fn check_first_message_validation_order<'a>(
    queued_at: &'a str, content: &'a str, blank: &'a str, wrong_digest: &'a str,
)
    requires
        first_message_timestamp(queued_at),
        first_message_text_matches(content, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES, true),
        first_message_text_matches(content, MAX_FIRST_MESSAGE_BYTES, true),
        first_message_text_matches(blank, MAX_FIRST_MESSAGE_BYTES, false),
        wrong_digest@ != content@,
{
    let record = FirstMessageRecordView {
        origin_key: content,
        text: content,
        payload_sha256: content,
        queued_at,
        delivery: FirstMessageShape {
            state: FirstMessageDelivery::Queued,
            attempt: 0,
            recovery_generation: 0,
            fence_sequence: 0,
            dispatch_generation: 0,
            turn_sequence: None,
            dispatch_fenced_at: None,
            write_confirmed_at: None,
            execution_observed_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
        },
    };
    proof {
        assert(first_message_text_matches(record.origin_key, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES, true));
        assert(first_message_text_matches(record.text, MAX_FIRST_MESSAGE_BYTES, true));
        assert(first_message_format_matches(FirstMessageFormat::Record(&record, Some(content)), true));
        assert(first_message_shape_matches(&record.delivery, true));
    }
    let request = first_message_validation(&record, None);
    assert(request is ReadDigest);
    let complete = first_message_validation(&record, Some(content));
    assert(complete is Valid);

    let invalid_bounds = FirstMessageRecordView { text: blank, ..record };
    assert(first_message_text_matches(invalid_bounds.text, MAX_FIRST_MESSAGE_BYTES, false));
    let refuses_before_digest = first_message_validation(&invalid_bounds, None);
    assert(refuses_before_digest is InvalidFields);

    let crossed = FirstMessageRecordView {
        text: content,
        delivery: FirstMessageShape {
            state: FirstMessageDelivery::RecoveryRequired,
            ..invalid_bounds.delivery
        },
        ..invalid_bounds
    };
    proof {
        assert(first_message_format_matches(FirstMessageFormat::Record(&crossed, Some(content)), true));
        assert(first_message_format_matches(FirstMessageFormat::Record(&crossed, Some(wrong_digest)), false));
        assert(first_message_shape_matches(&crossed.delivery, false));
    }
    let bad_delivery = first_message_validation(&crossed, Some(content));
    assert(bad_delivery is InvalidDelivery);
    let bad_fields_and_delivery = first_message_validation(&crossed, Some(wrong_digest));
    assert(bad_fields_and_delivery is InvalidFields); // checks first_message_validation_result with check_first_message_validation_order in first_message_validation::first_message_validation_preserves_field_refusal_before_delivery
}

}
