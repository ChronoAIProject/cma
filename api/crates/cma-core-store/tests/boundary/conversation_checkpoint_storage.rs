use cma_core_store::conversation_checkpoint_storage::{read, rules::*, FIELD};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson};

#[test]
fn live_publication_installs_the_lease_before_the_checkpoint() {
    assert_eq!(
        fields(PublicationKind::Live),
        (Some(FieldWrite::Lease), FieldWrite::Checkpoint)
    );
    assert_eq!(
        fields(PublicationKind::Settlement),
        (None, FieldWrite::Checkpoint)
    );
    assert!(read(&doc! {}).unwrap().is_none());
    assert!(
        matches!(read(&doc! {FIELD: Bson::Null}), Err(SandboxStoreError::Corrupt(text)) if text == "invalid agent message checkpoint")
    );
}

#[test]
fn stream_carry_requires_matching_validated_generation() {
    assert!(may_reopen(8, 8, true));
    assert!(!may_reopen(7, 8, true));
    assert!(!may_reopen(8, 8, false));
}
