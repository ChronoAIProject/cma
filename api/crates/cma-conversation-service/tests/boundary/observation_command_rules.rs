use cma_conversation_service::observation_command_rules::*;

#[test]
fn command_request_checks_the_full_identifier_byte_bound() {
    assert!(response_read_id(&[b'x']));
    assert!(response_read_id(&[b'x'; 256]));
    assert!(!response_read_id(&[]));
    assert!(!response_read_id(&[b'x'; 257]));
    assert!(response_read_id("é".repeat(128).as_bytes()));
    assert!(!response_read_id("é".repeat(129).as_bytes()));
}

#[test]
fn observation_command_batch_keeps_the_cap_and_the_original_received_request() {
    use ObservationCommandBatch::{Append, Dispatch, Poll};
    assert!(matches!(observation_command_batch::<u64, u8>(4, 5, None), Poll));
    assert!(matches!(observation_command_batch::<u64, u8>(5, 5, None), Dispatch));
    assert!(matches!(observation_command_batch::<u64, u8>(4, 5, Some(Ok(91))), Append(91)));
    assert!(matches!(observation_command_batch::<u64, u8>(4, 5, Some(Err(7))), Dispatch));
}

#[test]
fn observation_command_reply_returns_the_original_record_or_original_error() {
    use ObservationCommandReply::{Missing, Retained};
    assert!(matches!(observation_command_reply(Some(Ok::<u64, u8>(7))), Retained(Ok(7))));
    assert!(matches!(observation_command_reply(Some(Err::<u64, u8>(19))), Retained(Err(19))));
    assert!(matches!(observation_command_reply::<u64, u8>(None), Missing));
}
