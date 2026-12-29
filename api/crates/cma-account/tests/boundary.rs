use cma_account::erasure::{
    protects_record, purge_deadline_elapsed, purge_snapshot_admitted, redact_comment_receipt,
    retirement_custody_ready, retirement_parent_fenced, retirement_parent_field, unsettled_billing,
    ParentFence,
};

#[test]
fn protection_covers_organization_and_linked_records() {
    assert!(protects_record(true, false));
    assert!(protects_record(false, true));
    assert!(!protects_record(false, false));
}

#[test]
fn billing_requires_all_obligations_to_settle() {
    assert!(unsettled_billing(true, 0));
    assert!(unsettled_billing(false, 1));
    assert!(!unsettled_billing(false, 0));
}

#[test]
fn purge_grace_has_an_inclusive_deadline() {
    assert!(purge_deadline_elapsed(Some(-3), Some(-3)));
    assert!(!purge_deadline_elapsed(Some(-3), Some(-4)));
    assert!(!purge_deadline_elapsed(None, Some(0)));
    assert!(!purge_deadline_elapsed(Some(0), None));
}

#[test]
fn purge_requires_retired_revision_grace_and_settled_revocations() {
    assert!(purge_snapshot_admitted(4, 4, true, true, true));
    assert!(!purge_snapshot_admitted(3, 4, true, true, true));
    assert!(!purge_snapshot_admitted(4, 4, false, true, true));
    assert!(!purge_snapshot_admitted(4, 4, true, false, true));
    assert!(!purge_snapshot_admitted(4, 4, true, true, false));
}

#[test]
fn qualification_refuses_live_or_archived_custody() {
    assert!(retirement_custody_ready(true, false, false, false));
    assert!(!retirement_custody_ready(false, false, false, false));
    assert!(!retirement_custody_ready(true, true, false, false));
    assert!(!retirement_custody_ready(true, false, true, false));
    assert!(!retirement_custody_ready(true, false, false, true));
}

#[test]
fn parent_fences_keep_presence_and_exact_value() {
    assert_eq!(
        cma_account::erasure::retirement_parent_fields("account_erasure_claim_v1"),
        [
            "retirement_seal",
            "retirement_expected_debt_groups",
            "purge_after",
            "account_erasure_claim_v1",
            "credential_issuance_fence"
        ],
    );
    assert_eq!(retirement_parent_field(Some(0)), ParentFence::Equals(0));
    assert_eq!(retirement_parent_field(None::<u64>), ParentFence::Absent);
    assert!(!retirement_parent_fenced(0));
    assert!(retirement_parent_fenced(1));
    assert!(!retirement_parent_fenced(2));
}

#[test]
fn ordinary_sweep_excludes_retained_account_claim_markers() {
    use cma_account::sandbox_claims::without_sandbox_claim;
    use mongodb::bson::doc;

    assert_eq!(
        without_sandbox_claim(
            doc! {"_id": "sandbox-1", "account_erasure_claim_v1": mongodb::bson::Bson::Null}
        ),
        doc! {"_id": "sandbox-1", "account_erasure_claim_v1": {"$exists": false}},
    );
}

#[test]
fn channel_retention_filters_preserve_unrelated_fields() {
    use cma_account::sandbox_claims::{exclude_markers, has_marker};
    use mongodb::bson::{doc, Bson};

    assert!(has_marker(&doc! {"channel_history_seal": Bson::Null}));
    assert!(!has_marker(&doc! {"channel_history": true}));
    let mut filter = doc! {"_id": "sandbox-1"};
    exclude_markers(&mut filter);
    assert_eq!(
        filter,
        doc! {
            "_id": "sandbox-1",
            "channel_creation": {"$exists": false},
            "channel_provisioning": {"$exists": false},
            "channel_home_provenance": {"$exists": false},
            "channel_home_prepare_evidence": {"$exists": false},
            "channel_retirement": {"$exists": false},
            "channel_storage_retention": {"$exists": false},
            "channel_history_seal": {"$exists": false},
            "channel_retirement_finalization": {"$exists": false},
        }
    );
}

#[test]
fn redaction_leaves_other_authors_and_text_intact() {
    let marker = cma_types::DELETED_ACCOUNT_SUBJECT;
    assert_eq!(
        redact_comment_receipt("owner".into(), "private text".into(), true, marker),
        ("deleted-account".into(), String::new()),
    );
    assert_eq!(
        redact_comment_receipt("other".into(), "unrelated".into(), false, marker),
        ("other".into(), "unrelated".into()),
    );
}

#[test]
fn deletion_lease_and_completion_boundaries() {
    use cma_account::erasure::{completion_permitted, live_erasure_fence, work_due};

    assert!(work_due(true, true, None));
    assert!(!work_due(true, true, Some(false)));
    assert!(work_due(true, true, Some(true)));
    assert!(!work_due(true, false, None));
    assert!(live_erasure_fence(true, Some((7, true)), 7));
    assert!(!live_erasure_fence(true, Some((7, false)), 7));
    assert!(!live_erasure_fence(true, Some((6, true)), 7));
    assert!(!live_erasure_fence(false, Some((7, true)), 7));
    assert!(completion_permitted(true, Some(true), true));
    assert!(!completion_permitted(true, None, true));
    assert!(!completion_permitted(true, Some(false), true));
    assert!(!completion_permitted(true, Some(true), false));
}

#[test]
fn receipt_and_audit_rows_keep_the_existing_bson_keys() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionError, AccountDeletionId, ErasureEventKind,
    };
    use cma_account::receipts::{event_document, read_record, record_document};
    use cma_types::SubjectId;

    let id = "acd_0123456789abcdef0123456789abcdef";
    let at = "2026-01-01T00:00:00Z";
    let record =
        AccountDeletion::request(AccountDeletionId(id.into()), SubjectId::new("owner"), at)
            .unwrap();
    let stored = record_document(&record, &["fixture-request".to_owned()], 1).unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), id);
    assert!(!stored.contains_key("id"));
    assert_eq!(stored.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(
        stored.get_array("request_keys").unwrap(),
        &[mongodb::bson::Bson::String("fixture-request".into())]
    );
    assert_eq!(read_record(stored.clone(), 1), Ok(record.clone()));
    assert_eq!(
        read_record(stored, 2),
        Err(AccountDeletionError::Store(
            "unsupported account deletion schema".into()
        ))
    );

    let event = record.current_event(at, ErasureEventKind::Started);
    let audit = event_document(&event, None, 1).unwrap();
    assert_eq!(
        audit.get_str("_id").unwrap(),
        "acd_0123456789abcdef0123456789abcdef:00000000000000000001"
    );
    assert_eq!(audit.get_i64("document_schema_version").unwrap(), 1);
    assert!(!audit.contains_key("expire_at"));
}
