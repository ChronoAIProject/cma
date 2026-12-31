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
fn credential_renewal_event_preserves_the_legacy_record_and_checks_its_marker() {
    let legacy = SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 1,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: SandboxEventKind::CredentialChanged { key_generation: 7 },
    };
    let renewal = SandboxEvent {
        kind: SandboxEventKind::CredentialRenewalApprovalRequired { key_generation: 7 },
        ..legacy.clone()
    };
    let legacy_document = event_document(&legacy).unwrap();
    let mut stored = event_document(&renewal).unwrap();
    assert!(stored.get_bool("credential_renewal_requires_approval").unwrap());
    assert_eq!(read_event(&stored), Ok(renewal));
    stored.remove("credential_renewal_requires_approval");
    assert_eq!(stored, legacy_document);
    assert_eq!(read_event(&stored), Ok(legacy));

    stored.insert("credential_renewal_requires_approval", false);
    assert_eq!(
        read_event(&stored),
        Err(SandboxStoreError::Corrupt(
            "invalid credential renewal marker".into(),
        )),
    );
    let wrong_kind = SandboxEvent {
        sandbox_id: SandboxId("sbx_example".into()),
        seq: 1,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind: SandboxEventKind::Created,
    };
    let mut wrong_record = event_document(&wrong_kind).unwrap();
    wrong_record.insert("credential_renewal_requires_approval", true);
    assert_eq!(
        read_event(&wrong_record),
        Err(SandboxStoreError::Corrupt(
            "invalid credential renewal event".into(),
        )),
    );
}

#[test]
fn sandbox_retry_cursor_uses_latest_progress_or_zero() {
    assert_eq!(sandbox_retry_cursor(None), 0);
    assert_eq!(sandbox_retry_cursor(Some(4)), 4);
    assert_eq!(sandbox_retry_cursor(Some(u64::MAX)), u64::MAX);
}
