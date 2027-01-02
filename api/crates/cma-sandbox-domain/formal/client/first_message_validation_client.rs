use cma_sandbox_domain::first_message_shape::{
    first_message_timestamp, FirstMessageDelivery, FirstMessageRecordView, FirstMessageShape,
};
use cma_sandbox_domain::first_message_validation::{first_message_validation, FirstMessageValidation};
use vstd::prelude::*;

verus! {

pub fn check_first_message_validation_order(queued_at: &str)
    requires first_message_timestamp(queued_at),
{
    proof {
        reveal_strlit("x");
        reveal_strlit("y");
        reveal_strlit(" ");
        vstd::string::is_ascii_spec_bytes("x");
        vstd::string::is_ascii_spec_bytes(" ");
    }
    let record = FirstMessageRecordView {
        origin_key: "x",
        text: "x",
        payload_sha256: "x",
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
    let request = first_message_validation(&record, None);
    let complete = first_message_validation(&record, Some("x"));
    let invalid_bounds = FirstMessageRecordView {
        text: " ",
        ..record
    };
    let refuses_before_digest = first_message_validation(&invalid_bounds, None);
    let crossed = FirstMessageRecordView {
        text: "x",
        delivery: FirstMessageShape {
            state: FirstMessageDelivery::RecoveryRequired,
            ..invalid_bounds.delivery
        },
        ..invalid_bounds
    };
    let bad_delivery = first_message_validation(&crossed, Some("x"));
    let bad_fields_and_delivery = first_message_validation(&crossed, Some("y"));
    assert(request is ReadDigest && complete is Valid && refuses_before_digest is InvalidFields);
    assert(bad_delivery is InvalidDelivery);
    assert(bad_fields_and_delivery is InvalidFields); // checks first_message_validation_result with check_first_message_validation_order in first_message_validation::first_message_validation_preserves_field_refusal_before_delivery
}

}
