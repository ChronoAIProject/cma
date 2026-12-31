use cma_core_store::sandbox_storage::{
    event_records::{event_document, read_event},
    event_rules::sandbox_retry_cursor,
};
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, SandboxStoreError};
use layer2_core::SandboxId;
use mongodb::bson::Bson;

#[test]
fn sandbox_event_bson_requires_exact_identity_and_signed_sequence() {
    let event = SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 1,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: SandboxEventKind::Created,
    };
    let original = event_document(&event).unwrap();
    assert_eq!(
        original.get_str("_id").unwrap(),
        "sbx_example:00000000000000000001"
    );
    assert_eq!(original.get_i64("seq").unwrap(), 1);
    assert_eq!(read_event(&original), Ok(event));
    for (field, other) in [
        ("_id", Bson::String("sbx_other:00000000000000000001".into())),
        ("sandbox_id", Bson::String("sbx_other".into())),
        ("seq", Bson::Int32(1)),
    ] {
        let mut stored = original.clone();
        stored.insert(field, other);
        assert_eq!(
            read_event(&stored),
            Err(SandboxStoreError::Corrupt(
                "sandbox event query fields disagree with its record".into()
            )),
        );
    }
}

#[test]
fn sandbox_retry_cursor_uses_latest_progress_or_zero() {
    assert_eq!(sandbox_retry_cursor(None), 0);
    assert_eq!(sandbox_retry_cursor(Some(4)), 4);
    assert_eq!(sandbox_retry_cursor(Some(u64::MAX)), u64::MAX);
}

#[test]
fn snapshot_confirmation_distinguishes_missing_and_conflicting_events() {
    use cma_core_store::sandbox_storage::event_rules::{
        confirm_snapshot_event, SnapshotEventConflict,
    };

    assert_eq!(
        confirm_snapshot_event(Some((1, "created")), &(1, "created"), PartialEq::eq),
        Ok(Some((1, "created")))
    );
    assert_eq!(
        confirm_snapshot_event(Some((1, "changed")), &(1, "created"), PartialEq::eq),
        Err(SnapshotEventConflict)
    );
    assert_eq!(
        confirm_snapshot_event(None, &(1, "created"), |_, _| panic!("no event to compare")),
        Ok(None)
    );
}
