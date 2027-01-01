use cma_core_store::sandbox_storage::event_append::rules::{
    event_batch, event_sequence, grant_event_admitted, EventBatch, GrantEvent,
};

#[test]
fn a_batch_is_named_by_its_exact_length() {
    assert_eq!(event_batch(0), EventBatch::Empty);
    assert_eq!(event_batch(1), EventBatch::One);
    assert_eq!(event_batch(2), EventBatch::Many);
    assert_eq!(event_batch(usize::MAX), EventBatch::Many);
}

#[test]
fn every_event_takes_the_next_unbroken_sequence() {
    let batch: Vec<_> = (0..3).map(|offset| event_sequence(41, offset)).collect();
    assert_eq!(batch, [Some(41), Some(42), Some(43)]);
    assert_eq!(event_sequence(u64::MAX, 0), Some(u64::MAX));
    assert_eq!(event_sequence(u64::MAX, 1), None);
}

#[test]
fn only_an_access_revision_uses_the_grant_append() {
    assert_eq!(
        grant_event_admitted(GrantEvent::<_, &str>::AccessRevised("scope")),
        Ok("scope")
    );
    assert_eq!(
        grant_event_admitted(GrantEvent::<&str, _>::Other("granted")),
        Err(GrantEvent::Other("granted"))
    );
}
