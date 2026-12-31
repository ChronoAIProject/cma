#[test]
fn reconnect_selects_the_retained_writer() {
    use cma_conversation_service::live_recovery_selection::{
        reconnect_source, reconnect_target_matches, ConnectionEnd,
    };

    assert_eq!(reconnect_source(Some(true)), Some(ConnectionEnd::Recorder));
    assert_eq!(reconnect_source(Some(false)), None);
    assert_eq!(reconnect_source(None), Some(ConnectionEnd::ReconnectRequest));
    assert!(reconnect_target_matches(("active", 3), ("active", 3)));
    assert!(!reconnect_target_matches(("active", 3), ("retired", 3)));
    assert!(!reconnect_target_matches(("active", 3), ("active", 4)));
}
