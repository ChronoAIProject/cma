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
