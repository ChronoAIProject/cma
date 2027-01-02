use cma_sandbox_domain::first_message_shape::{
    FirstMessageDelivery, FirstMessageFailureShape, FirstMessageRecordView, FirstMessageShape,
    MAX_FIRST_MESSAGE_BYTES, MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES,
};
use cma_sandbox_domain::first_message_validation::{
    first_message_validation, FirstMessageValidation,
};

const NOW: &str = "2027-01-02T12:30:00Z";

fn record() -> FirstMessageRecordView<'static> {
    FirstMessageRecordView {
        origin_key: "creation",
        text: "Describe the test case",
        payload_sha256: "computed",
        queued_at: NOW,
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
    }
}

#[test]
fn first_message_validation_preserves_field_refusal_before_delivery() {
    use FirstMessageValidation::*;

    let mut input = record();
    assert_eq!(first_message_validation(&input, None), ReadDigest);
    assert_eq!(first_message_validation(&input, Some("computed")), Valid);

    input.delivery.state = FirstMessageDelivery::RecoveryRequired;
    assert_eq!(
        first_message_validation(&input, Some("computed")),
        InvalidDelivery
    );
    assert_eq!(
        first_message_validation(&input, Some("changed")),
        InvalidFields
    );
    input.delivery.failed_at = Some("invalid time");
    assert_eq!(
        first_message_validation(&input, Some("computed")),
        InvalidFields
    );
    input.delivery.failed_at = None;
    input.delivery.failure = Some(FirstMessageFailureShape {
        code: " ",
        detail: "A failure",
        retryable: false,
        occurred_at: NOW,
    });
    assert_eq!(
        first_message_validation(&input, Some("computed")),
        InvalidFields
    );
}

#[test]
fn first_message_validation_checks_utf8_limits_before_digest() {
    use FirstMessageValidation::*;

    let largest = "é".repeat(MAX_FIRST_MESSAGE_BYTES / 2);
    let over = format!("{largest}a");
    let longest = "é".repeat(MAX_FIRST_MESSAGE_ORIGIN_KEY_BYTES / 2);
    let long_origin = format!("{longest}a");
    let mut input = FirstMessageRecordView {
        origin_key: &longest,
        text: &largest,
        ..record()
    };
    assert_eq!(first_message_validation(&input, None), ReadDigest);
    input.text = &over;
    assert_eq!(first_message_validation(&input, None), InvalidFields);
    input.text = &largest;
    input.origin_key = &long_origin;
    assert_eq!(first_message_validation(&input, None), InvalidFields);
    input.origin_key = &longest;
    input.text = "\u{2003}";
    assert_eq!(first_message_validation(&input, None), InvalidFields);
}
