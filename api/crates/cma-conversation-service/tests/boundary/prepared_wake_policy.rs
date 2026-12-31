use cma_conversation_service::prepared_wake_policy::{prepared_bucket_owned, prepared_handoff_available};

#[test]
fn prepared_handoff_refuses_at_exact_capacity() {
    assert!(prepared_handoff_available(0));
    assert!(prepared_handoff_available(1023));
    assert!(!prepared_handoff_available(1024));
    assert!(!prepared_handoff_available(usize::MAX));
}

#[test]
fn pickup_keeps_only_exact_bucket_membership() {
    assert!(!prepared_bucket_owned(&[], 6));
    assert!(!prepared_bucket_owned(&[4, 6], 5));
    assert!(prepared_bucket_owned(&[4, 6], 4));
    assert!(prepared_bucket_owned(&[4, 6], 6));
    assert!(prepared_bucket_owned(&[8, 4, 4, u16::MAX], u16::MAX));
    assert!(!prepared_bucket_owned(&[u16::MAX], 0));
}
