#[test]
fn linear_input_requires_current_predecessor_and_metadata() {
    use cma_conversation_service::linear_input::rules::{linear_metadata, linear_predecessor};
    assert!(linear_metadata(&[]));
    assert!(linear_metadata(&[(64, 512); 16]));
    assert!(!linear_metadata(&[(1, 1); 17]));
    assert!(!linear_metadata(&[(1, 1), (65, 0)]));
    assert!(!linear_metadata(&[(1, 1), (64, 513)]));
    assert!(linear_predecessor(None, None));
    assert!(linear_predecessor(Some(4), Some(4)));
    assert!(!linear_predecessor(Some(4), None));
    assert!(!linear_predecessor(None, Some(4)));
    assert!(!linear_predecessor(Some(4), Some(3)));
}
