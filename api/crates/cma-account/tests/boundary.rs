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

#[test]
fn checkpoint_admission_binds_committed_receipt_and_fence() {
    use cma_account::deletion::{AccountDeletionError, ErasureCheckpoint};
    let receipt = "acd_0123456789abcdef0123456789abcdef";
    let commit = "1970-01-01T00:02:01Z";
    let mut evidence = serde_json::json!({
        "receipt_id": receipt,
        "sandbox_ids_sha256": "abcdef0123456789".repeat(4),
        "started_at_ms": 1_000,
        "deadline_at_ms": 121_000,
        "deadline_reached_at_ms": 121_000,
        "qualified_minimum_ms": 120_000,
        "fence_recheck_new_rows": 0,
    });
    let checkpoint = ErasureCheckpoint(evidence.to_string());
    assert_eq!(checkpoint.validate_completion(receipt, commit), Ok(()));
    assert_eq!(
        checkpoint.validate_completion(receipt, "1970-01-01T00:02:00Z"),
        Err(AccountDeletionError::Invalid),
    );
    assert_eq!(
        checkpoint.validate_completion("acd_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", commit),
        Err(AccountDeletionError::Invalid),
    );
    evidence["qualified_minimum_ms"] = serde_json::json!(119_999);
    evidence["deadline_at_ms"] = serde_json::json!(120_999);
    assert_eq!(
        ErasureCheckpoint(evidence.to_string()).validate_completion(receipt, commit),
        Err(AccountDeletionError::Invalid),
    );
    evidence["qualified_minimum_ms"] = serde_json::json!(120_000);
    evidence["deadline_at_ms"] = serde_json::json!(121_000);
    evidence["fence_recheck_new_rows"] = serde_json::json!(1);
    assert_eq!(
        ErasureCheckpoint(evidence.to_string()).validate_completion(receipt, commit),
        Err(AccountDeletionError::Invalid),
    );
}

#[test]
fn receipt_readback_refuses_foreign_subject_and_live_tombstone_identity() {
    use cma_account::deletion::{AccountDeletion, AccountDeletionError, AccountDeletionId};
    use cma_account::receipts::{read_record, record_document};
    use cma_types::SubjectId;

    let record = AccountDeletion::request(
        AccountDeletionId("acd_0123456789abcdef0123456789abcdef".into()),
        SubjectId::new("owner"),
        "2026-01-01T00:00:00Z",
    )
    .unwrap();
    let live = record_document(&record, &[], 1).unwrap();
    assert_eq!(read_record(live.clone(), 1), Ok(record));

    let inconsistent = Err(AccountDeletionError::Store(
        "inconsistent account deletion identity".into(),
    ));
    let mut other_subject = live.clone();
    other_subject.insert("subject", "someone-else");
    assert_eq!(read_record(other_subject, 1), inconsistent);

    let mut tombstone = live;
    tombstone.insert("status", "completed");
    tombstone.remove("active_subject_hash");
    assert_eq!(read_record(tombstone.clone(), 1), inconsistent);
    tombstone.remove("subject");
    let stored = read_record(tombstone, 1).unwrap();
    assert_eq!(stored.subject, None);
    assert_eq!(stored.active_subject_hash, None);
}

#[test]
fn active_index_refuses_mismatched_or_malformed_hashes() {
    use cma_account::deletion::AccountDeletionError;
    use cma_account::receipts::{active_hash, recover_subject_hash};
    use mongodb::bson::doc;
    let hash = "0123456789abcdef".repeat(4);
    let matching = doc! {"subject_hash": &hash, "active_subject_hash": &hash};
    assert_eq!(active_hash(&matching), Ok(hash.as_str()));
    let different = doc! {"subject_hash": &hash, "active_subject_hash": "f".repeat(64)};
    let malformed = doc! {"subject_hash": "A".repeat(64), "active_subject_hash": "A".repeat(64)};
    for rejected in [&different, &malformed] {
        assert_eq!(
            active_hash(rejected),
            Err(AccountDeletionError::Store(
                "invalid active account hash identity".into(),
            )),
        );
    }
    assert_eq!(recover_subject_hash(&malformed), None);
}

#[test]
fn receipt_clock_conversion_preserves_milliseconds_and_refuses_overflow() {
    use cma_account::deletion::AccountDeletionError;
    use cma_account::erasure::receipt_millis;
    use cma_account::receipts::date;
    assert_eq!(
        date("1970-01-01T00:00:01Z").unwrap().timestamp_millis(),
        1_000
    );
    assert_eq!(date("bad date"), Err(AccountDeletionError::Invalid));
    assert_eq!(
        receipt_millis(9_223_372_036_854_775),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(receipt_millis(9_223_372_036_854_776), None);
}

#[test]
fn redaction_reloads_changed_identity_and_preserves_terminal_results() {
    use cma_account::erasure::{
        plan_reference_redaction, reference_redaction_outcome, Redaction, RedactionPlan,
    };
    assert_eq!(
        plan_reference_redaction(Redaction::Updated),
        RedactionPlan::ReloadUpdatedRow,
    );
    for outcome in [Redaction::Conflict, Redaction::Waiting] {
        assert_eq!(
            plan_reference_redaction(outcome),
            RedactionPlan::ReturnIdentityOutcome,
        );
    }
    assert_eq!(
        plan_reference_redaction(Redaction::Unchanged),
        RedactionPlan::UseOriginalRow,
    );
    assert_eq!(
        reference_redaction_outcome(Redaction::Updated, Redaction::Unchanged),
        Redaction::Updated,
    );
    assert_eq!(
        reference_redaction_outcome(Redaction::Updated, Redaction::Conflict),
        Redaction::Conflict,
    );
}

#[test]
fn retirement_lease_requires_consistent_native_custody() {
    use cma_account::erasure::{
        retirement_evidence_fields, select_retirement_lease, RetirementLeaseRefused,
    };
    let fields = retirement_evidence_fields();
    assert_eq!(
        fields,
        [
            "retirement_seal",
            "retirement_expected_debt_groups",
            "retirement_no_effect_proofs",
            "retirement_preemption",
        ],
    );
    assert_eq!(
        select_retirement_lease(Some(("lease", true)), [false, false, true, false], true),
        Ok(Some("lease")),
    );
    assert_eq!(
        select_retirement_lease(None::<(u64, bool)>, [false; 4], true),
        Ok(None),
    );
    for field in 0..fields.len() {
        let mut evidence = [false; 4];
        evidence[field] = true;
        assert_eq!(
            select_retirement_lease(None::<(u64, bool)>, evidence, false),
            Err(RetirementLeaseRefused),
        );
    }
    assert_eq!(
        select_retirement_lease(Some((1, false)), [false; 4], true),
        Err(RetirementLeaseRefused),
    );
}

#[test]
fn receipt_writes_distinguish_conflict_from_fence_exhaustion() {
    use cma_account::erasure::{admit_erasure_revision, RevisionAdmission};
    assert_eq!(
        admit_erasure_revision(3, 3, 4, 9, 10, Some(true)),
        RevisionAdmission::Allowed,
    );
    assert_eq!(
        admit_erasure_revision(3, 3, 4, 9, 10, Some(false)),
        RevisionAdmission::Conflict,
    );
    assert_eq!(
        admit_erasure_revision(3, 2, 4, u64::MAX, 0, Some(false)),
        RevisionAdmission::Invalid,
    );
    assert_eq!(
        admit_erasure_revision(3, 3, 4, u64::MAX, u64::MAX, None),
        RevisionAdmission::Allowed,
    );
}

#[test]
fn erasure_recovery_requires_exact_commit_and_checkpoint() {
    use cma_account::erasure::{completion_readback_matches, progress_readback_matches};
    assert!(progress_readback_matches(7, 7, "inventory", "inventory"));
    assert!(!progress_readback_matches(7, 8, "inventory", "inventory"));
    assert!(!progress_readback_matches(7, 7, "inventory", "other"));
    let committed = "2026-01-01T00:00:00Z";
    assert!(completion_readback_matches(
        committed, committed, "done", "done"
    ));
    assert!(!completion_readback_matches(
        committed,
        "2026-01-01T00:00:01Z",
        "done",
        "done",
    ));
    assert!(!completion_readback_matches(
        committed, committed, "done", "other"
    ));
}

#[test]
fn only_the_immediate_successor_can_advance() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionError, AccountDeletionId, ErasureStep,
    };
    use cma_types::SubjectId;
    use std::{collections::BTreeMap, time::Duration};

    let at = "2026-01-01T00:00:00Z";
    let mut account = AccountDeletion::request(
        AccountDeletionId("acd_0123456789abcdef0123456789abcdef".into()),
        SubjectId::new("owner"),
        at,
    )
    .unwrap();
    for expected in [
        ErasureStep::RetireSandboxes,
        ErasureStep::ReleaseHomes,
        ErasureStep::EraseRecords,
        ErasureStep::EraseObjects,
        ErasureStep::RevokeCredentials,
        ErasureStep::VerifyNoResidue,
    ] {
        let fence = account
            .claim("worker", at, Duration::from_secs(60))
            .unwrap();
        account.advance(fence, at, BTreeMap::new()).unwrap();
        assert_eq!(account.step, expected);
    }
    let fence = account
        .claim("worker", at, Duration::from_secs(60))
        .unwrap();
    let before = account.clone();
    assert_eq!(
        account.advance(fence, at, BTreeMap::new()),
        Err(AccountDeletionError::Invalid),
    );
    assert_eq!(account, before);
}

#[test]
fn delivery_hold_survives_a_disabled_biller() {
    use cma_account::erasure::usage_delivery_pending;
    assert!(!usage_delivery_pending(None, false, false));
    assert!(usage_delivery_pending(None, false, true));
    assert!(usage_delivery_pending(Some(false), true, false));
    assert!(!usage_delivery_pending(Some(true), true, true));
}

#[test]
fn scheduled_purge_keeps_the_original_deadline_and_custody() {
    use cma_account::erasure::retired_purge_deadline;
    let date = Some("2026-01-01T00:00:00Z");
    assert_eq!(retired_purge_deadline(true, true, true, true, date), date);
    assert_eq!(retired_purge_deadline(false, true, true, true, date), None);
    assert_eq!(retired_purge_deadline(true, false, true, true, date), None);
    assert_eq!(retired_purge_deadline(true, true, false, true, date), None);
    assert_eq!(retired_purge_deadline(true, true, true, false, date), None);
    assert_eq!(retired_purge_deadline(true, true, true, true, None), None);
}

#[test]
fn activity_protection_accepts_only_concrete_sandbox_resources() {
    use cma_account::identity_activity::sandbox_target;
    use mongodb::bson::doc;
    for (kind, path, expected) in [
        ("resource", "sandbox:sbx_a-9", Some("sbx_a-9")),
        ("resource", "sandbox:sbx_a-9:events", Some("sbx_a-9")),
        ("resource", "sandbox:sbx_a-9:events:events", None),
        ("resource", "sandbox:sbx%3Aa", None),
        ("resource", "sandbox:sbx_é", None),
        ("resource", "sandbox::events", None),
        ("resource", "workspace:sbx_a-9", None),
        ("person", "sandbox:sbx_a-9", None),
    ] {
        let row = doc! {"record": {"target": {"kind": kind, "id": path}}};
        assert_eq!(sandbox_target(&row), expected);
    }
    let malformed = doc! {"record": {"target": {"kind": "resource", "id": 1}}};
    assert_eq!(sandbox_target(&malformed), None);
}

#[test]
fn channel_markers_hold_removal_even_when_null() {
    use cma_account::sandbox_claims::{exclude_markers, has_marker};
    use mongodb::bson::{doc, Bson};
    let fields = [
        "channel_creation",
        "channel_provisioning",
        "channel_home_provenance",
        "channel_home_prepare_evidence",
        "channel_retirement",
        "channel_storage_retention",
        "channel_history_seal",
        "channel_retirement_finalization",
    ];
    assert!(!has_marker(&doc! {"_id": "sbx_a"}));
    for field in fields {
        assert!(has_marker(&doc! {(field): Bson::Null}));
    }
    let mut filter = doc! {"_id": "sbx_a", "channel_creation": true};
    exclude_markers(&mut filter);
    assert_eq!(filter.len(), 9);
    assert_eq!(filter.get_str("_id").unwrap(), "sbx_a");
    for field in fields {
        assert_eq!(
            filter.get_document(field).unwrap(),
            &doc! {"$exists": false}
        );
    }
}

#[test]
fn profile_reference_scan_has_exact_sources() {
    use cma_account::profile_sources::sources;
    let profile = vec!["record.profile"];
    let worker = vec![
        "record.source.sandbox_profile",
        "record.source.workspace_profile",
        "record.source.agent_profile",
        "record.profiles.sandbox",
        "record.profiles.workspace",
        "record.profiles.agent",
    ];
    assert_eq!(
        sources(),
        vec![
            ("sandboxes", Some("owner"), profile.clone()),
            ("workspaces", Some("owner"), profile.clone()),
            ("agents", Some("owner"), profile),
            (
                "bots",
                Some("owner"),
                vec![
                    "bot.profiles.sandbox",
                    "bot.profiles.workspace",
                    "bot.profiles.agent"
                ],
            ),
            (
                "trigger_definitions",
                Some("owner"),
                vec!["record.draft.target", "record.revisions.content.target"],
            ),
            (
                "trigger_definition_revisions",
                Some("owner"),
                vec!["record.content.target"],
            ),
            ("event_worker_profiles", Some("owner"), worker.clone()),
            ("event_worker_profile_revisions", Some("owner"), worker),
            ("platform_settings", None, vec!["settings.defaults"]),
        ],
    );
}

#[test]
fn retirement_qualification_orders_credential_evidence() {
    use cma_account::erasure::{
        plan_purge_qualification, plan_retirement_credentials, PurgeQualification,
        RetirementCredentials,
    };
    assert_eq!(
        plan_purge_qualification(true, Some(true)),
        PurgeQualification::QualifyRetirement,
    );
    assert_eq!(
        plan_purge_qualification(false, None),
        PurgeQualification::ReadLegacyCredentialCustody,
    );
    assert_eq!(
        plan_purge_qualification(false, Some(true)),
        PurgeQualification::Blocked,
    );
    assert_eq!(
        plan_purge_qualification(false, Some(false)),
        PurgeQualification::QualifyRetirement,
    );
    assert_eq!(
        plan_retirement_credentials(false, None),
        RetirementCredentials::CheckOtherDebts,
    );
    for fence in [None, Some(-1), Some(0)] {
        assert_eq!(
            plan_retirement_credentials(true, fence),
            RetirementCredentials::Blocked,
        );
    }
    assert_eq!(
        plan_retirement_credentials(true, Some(1)),
        RetirementCredentials::ReadLateKey,
    );
}

#[test]
fn completion_digest_preserves_wire_framing() {
    use cma_account::receipts::completion_sha256;
    let id = "acd_0123456789abcdef0123456789abcdef";
    let at = "2026-01-01T00:00:00Z";
    let evidence = r#"{"ok":true}"#;
    let digest = completion_sha256(id, at, evidence);
    assert_eq!(
        digest,
        "ecabf30cdc395e20be53ca34b8c066d79a9ac395f644d2a5f1555c5e5d4d5c1e",
    );
    assert_ne!(
        completion_sha256(id, "2026-01-01T00:00:01Z", evidence),
        digest,
    );
}

#[test]
fn account_erasure_admission_orders_owner_consent_key_and_replay() {
    use cma_account::deletion::{AccountReadAuthority, OwnerSessionAuthority};
    use cma_account::erasure::{
        admit_erasure_request, erasure_owner_session_matches, plan_erasure_request,
        ErasureRequestAdmission, ErasureRequestPlan,
    };
    use cma_types::SubjectId;
    let own = OwnerSessionAuthority::verified_personal(SubjectId::new("owner"));
    let own_read: &AccountReadAuthority = &own;
    let foreign = AccountReadAuthority::verified(SubjectId::new("former-owner"));
    assert_eq!(own.subject().as_str(), "owner");
    assert_eq!(own_read.subject().as_str(), "owner");
    assert_eq!(foreign.subject().as_str(), "former-owner");
    assert!(erasure_owner_session_matches("owner", Some("owner")));
    assert!(!erasure_owner_session_matches(
        "owner",
        Some("former-owner")
    ));
    assert!(!erasure_owner_session_matches("owner", None));
    assert_eq!(
        admit_erasure_request(false, false, false),
        ErasureRequestAdmission::RequiresOwnerSession,
    );
    assert_eq!(
        admit_erasure_request(true, false, false),
        ErasureRequestAdmission::AcknowledgementRequired,
    );
    assert_eq!(
        admit_erasure_request(true, true, false),
        ErasureRequestAdmission::InvalidIdempotencyKey,
    );
    assert_eq!(
        admit_erasure_request(true, true, true),
        ErasureRequestAdmission::Allowed,
    );
    assert_eq!(
        plan_erasure_request(Some("receipt-7"), false),
        ErasureRequestPlan::Replay("receipt-7"),
    );
    assert_eq!(
        plan_erasure_request(None::<&str>, false),
        ErasureRequestPlan::Unavailable,
    );
    assert_eq!(
        plan_erasure_request(None::<&str>, true),
        ErasureRequestPlan::Start,
    );
}

#[test]
fn residue_holds_completion_on_every_nonempty_class_or_missing_key_time() {
    use cma_account::deletion::{KeyReceipt, ResidueReport};
    let mut residue = ResidueReport {
        keys: KeyReceipt {
            remaining: 0,
            empty_at: Some("1970-01-01T00:00:00Z".into()),
        },
        ..ResidueReport::default()
    };
    residue.records.insert("agents".into(), 0);
    assert!(residue.is_zero());
    residue.keys.empty_at = None;
    assert!(!residue.is_zero());
    residue.keys.empty_at = Some("malformed".into());
    assert!(!residue.is_zero());
    residue.keys.empty_at = Some("2026-01-01T00:00:00Z".into());
    residue.keys.remaining = 1;
    assert!(!residue.is_zero());
    residue.keys.remaining = 0;
    residue.objects = 1;
    assert!(!residue.is_zero());
    residue.objects = 0;
    residue.homes.push("retained-home".into());
    assert!(!residue.is_zero());
    residue.homes.clear();
    residue.records.insert("sandboxes".into(), 1);
    assert!(!residue.is_zero());
    use cma_account::worker_policy::residue_class_names;
    assert_eq!(
        residue_class_names(
            &[("agents", 1), ("comments", 0), ("documents", 3)],
            2,
            1,
            0,
            false
        ),
        ["agents", "documents", "objects", "homes", "keys"]
    );
    assert_eq!(residue_class_names(&[], 0, 0, 0, true), Vec::<&str>::new());
}

#[test]
fn completion_scrubs_each_personal_inventory_without_losing_aggregate_counts() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionId, AccountDeletionStatus, ErasureBlock, ErasureEventKind,
        ErasureInventory, ErasureStep, KeyReceipt, ResidueReport, StepProgress,
    };
    use cma_types::SubjectId;
    use std::time::Duration;
    let at = "2026-01-01T00:00:00Z";
    let mut account = AccountDeletion::request(
        AccountDeletionId("acd_0123456789abcdef0123456789abcdef".into()),
        SubjectId::new("owner"),
        at,
    )
    .unwrap();
    let original_subject_hash = account.subject_hash.clone();
    let fence = account
        .claim("worker", at, Duration::from_secs(60))
        .unwrap();
    account.step = ErasureStep::VerifyNoResidue;
    account.steps.push(StepProgress {
        step: ErasureStep::Inventory,
        completed_at: at.into(),
        counts: [("sandboxes".into(), 2)].into(),
    });
    account.work.attempts = 3;
    account.block = Some(ErasureBlock::BillingSettlementPending);
    account.residue = Some(ResidueReport {
        keys: KeyReceipt {
            remaining: 0,
            empty_at: Some(at.into()),
        },
        ..ResidueReport::default()
    });
    account.inventory = ErasureInventory {
        sandboxes: vec!["sandbox".into()],
        workspaces: vec!["workspace".into()],
        worktrees: vec!["worktree".into()],
        agents: vec!["agent".into()],
        launches: vec!["launch".into()],
        bindings: vec!["binding".into()],
        triggers: vec!["trigger".into()],
        bots: vec!["bot".into()],
        documents: vec!["document".into()],
        homes: vec!["home".into()],
        pending_key_ids: vec!["pending-key".into()],
        counts: [("objects".into(), 7)].into(),
    };
    let completion = account
        .complete(fence, at, Duration::from_secs(172_800))
        .unwrap();
    assert_eq!(account.status, AccountDeletionStatus::Completed);
    assert_eq!(account.step, ErasureStep::VerifyNoResidue);
    assert_eq!(account.requested_at, at);
    assert_eq!(account.deadline_at, "2026-01-08T00:00:00Z");
    assert_eq!((account.revision, account.event_seq), (3, 3));
    assert_eq!(account.work.attempts, 3);
    assert_eq!(account.work.next_fence, 2);
    assert_eq!(account.work.ready_at, at);
    assert_eq!(
        account.steps,
        [
            StepProgress {
                step: ErasureStep::Inventory,
                completed_at: at.into(),
                counts: [("sandboxes".into(), 2)].into(),
            },
            StepProgress {
                step: ErasureStep::VerifyNoResidue,
                completed_at: at.into(),
                counts: Default::default(),
            },
        ]
    );
    assert_eq!(completion.deletion_id, account.id);
    assert_eq!(completion.seq, 3);
    assert_eq!(completion.at, at);
    assert_eq!(completion.step, ErasureStep::VerifyNoResidue);
    assert_eq!(
        completion.kind,
        ErasureEventKind::Completed {
            counts: Default::default()
        }
    );
    assert_eq!(
        account.residue.as_ref().unwrap().keys.empty_at.as_deref(),
        Some(at)
    );
    assert_eq!(account.subject, None);
    assert_eq!(account.active_subject_hash, None);
    assert_eq!(account.block, None);
    assert_eq!(account.work.lease, None);
    assert_eq!(account.subject_hash, original_subject_hash);
    assert_eq!(account.completed_at.as_deref(), Some(at));
    assert_eq!(account.expire_at.as_deref(), Some("2026-01-03T00:00:00Z"));
    assert_eq!(account.reverify_at.as_deref(), Some("2026-01-02T00:00:00Z"));
    assert_eq!(
        account.inventory,
        ErasureInventory {
            counts: [("objects".into(), 7)].into(),
            ..ErasureInventory::default()
        },
    );
}

#[test]
fn worker_publication_requires_exact_commit_and_completion() {
    use cma_account::worker_policy::{
        plan_final_scan, plan_worker_commit, plan_worker_publication, FinalScan, WorkerCommit,
        WorkerPublication,
    };
    assert_eq!(
        plan_worker_commit(Err(("unknown", false, true))),
        WorkerCommit::ReadBack,
    );
    assert_eq!(
        plan_worker_commit(Err(("lost", true, false))),
        WorkerCommit::Lost,
    );
    assert_eq!(
        plan_worker_commit(Err(("store", false, false))),
        WorkerCommit::Refused("store"),
    );
    assert_eq!(
        plan_worker_publication(5, false, true),
        WorkerPublication::Lost(5),
    );
    assert_eq!(
        plan_worker_publication(5, true, true),
        WorkerPublication::PublishCompletionThenAcknowledge(5),
    );
    assert_eq!(
        plan_worker_publication(5, true, false),
        WorkerPublication::Acknowledge(5),
    );
    assert_eq!(
        plan_final_scan(true, Some("proof")),
        FinalScan::Complete("proof"),
    );
    assert_eq!(plan_final_scan(true, None::<u8>), FinalScan::Invalid);
    assert_eq!(plan_final_scan(false, Some(9)), FinalScan::Invalid);
    assert_eq!(
        plan_final_scan(false, None::<u8>),
        FinalScan::BlockOnResidue,
    );
}

#[test]
fn deletion_counters_and_retry_keep_exact_boundaries() {
    use cma_account::erasure::{advance_erasure_counters, next_erasure_retry};
    let mut revision = 3;
    let mut sequence = u64::MAX;
    assert!(advance_erasure_counters(
        &mut revision,
        &mut sequence,
        false
    ));
    assert_eq!((revision, sequence), (4, u64::MAX));
    assert!(!advance_erasure_counters(
        &mut revision,
        &mut sequence,
        true
    ));
    assert_eq!((revision, sequence), (4, u64::MAX));
    let mut revision = u64::MAX;
    let mut sequence = 3;
    assert!(!advance_erasure_counters(
        &mut revision,
        &mut sequence,
        true
    ));
    assert_eq!((revision, sequence), (u64::MAX, 3));
    for (attempts, expected) in [
        (0, Some((1, 2))),
        (6, Some((7, 128))),
        (7, Some((8, 256))),
        (8, Some((9, 256))),
        (u32::MAX - 1, Some((u32::MAX, 256))),
        (u32::MAX, None),
    ] {
        assert_eq!(next_erasure_retry(attempts), expected);
    }
}

#[test]
fn durable_receipt_rejects_foreign_lease_and_event() {
    use cma_account::store_policy::{
        existing_erasure_receipt, receipt_audit_sequence_matches, receipt_lease_matches,
        ReceiptAuditIdentity, ReceiptLeaseIdentity,
    };
    assert!(receipt_lease_matches(Some("old"), Some(7), None));
    for (token, fence, valid) in [("old", 7, true), ("other", 7, false), ("old", 8, false)] {
        assert_eq!(
            receipt_lease_matches(
                Some("old"),
                Some(7),
                Some(ReceiptLeaseIdentity { token, fence })
            ),
            valid,
        );
    }
    for (deletion_id, sequence, valid) in [
        ("receipt", 9, true),
        ("foreign", 9, false),
        ("receipt", 10, false),
    ] {
        assert_eq!(
            receipt_audit_sequence_matches(
                "receipt",
                8,
                9,
                &[ReceiptAuditIdentity {
                    deletion_id,
                    sequence
                }],
            ),
            valid,
        );
    }
    assert_eq!(
        existing_erasure_receipt(Some("replay"), Some("active")),
        Some("replay")
    );
    assert_eq!(
        existing_erasure_receipt(None, Some("active")),
        Some("active")
    );
    assert_eq!(existing_erasure_receipt::<&str>(None, None), None);

    use cma_account::store_policy::{
        plan_receipt_readback, receipt_lease_time, receipt_write_authority, ReceiptLeaseTime,
        ReceiptReadback,
    };
    assert!(receipt_write_authority(true, Some("prior"), None));
    assert!(!receipt_write_authority(false, Some("prior"), None));
    assert!(receipt_write_authority(false, Some("prior"), Some("prior")));
    assert_eq!(receipt_lease_time(false, None), ReceiptLeaseTime::Malformed);
    assert_eq!(
        receipt_lease_time(true, Some(false)),
        ReceiptLeaseTime::Stale
    );
    assert_eq!(receipt_lease_time(true, Some(true)), ReceiptLeaseTime::Live);
    assert_eq!(
        plan_receipt_readback(false, Some("progress")),
        ReceiptReadback::Different
    );
    assert_eq!(
        plan_receipt_readback(true, Some("progress")),
        ReceiptReadback::ReadProgress("progress")
    );
    assert_eq!(
        plan_receipt_readback(true, None::<&str>),
        ReceiptReadback::ExactWithoutProgress
    );
    use cma_account::store_policy::{
        plan_receipt_readback_evidence, plan_receipt_write_evidence, ReceiptReadbackEvidence,
        ReceiptWriteEvidence,
    };
    assert_eq!(
        plan_receipt_readback_evidence(true, Some("checkpoint"), None::<&str>),
        ReceiptReadbackEvidence::MissingCompletionTime("checkpoint"),
    );
    assert_eq!(
        plan_receipt_readback_evidence(true, None::<&str>, None::<&str>),
        ReceiptReadbackEvidence::MissingCheckpoint,
    );
    assert_eq!(
        plan_receipt_readback_evidence(false, None::<&str>, Some("time")),
        ReceiptReadbackEvidence::Ordinary(None),
    );
    assert_eq!(
        plan_receipt_readback_evidence(true, Some("checkpoint"), Some("time")),
        ReceiptReadbackEvidence::Completed {
            checkpoint: "checkpoint",
            committed_at: "time"
        },
    );
    assert_eq!(
        plan_receipt_write_evidence(true, None::<&str>, Some("time")),
        ReceiptWriteEvidence::InvalidCompletion,
    );
    assert_eq!(
        plan_receipt_write_evidence(true, Some("checkpoint"), Some("time")),
        ReceiptWriteEvidence::ValidateCompletion {
            checkpoint: "checkpoint",
            committed_at: "time"
        },
    );
    assert_eq!(
        plan_receipt_write_evidence(false, Some("checkpoint"), Some("unrelated-time")),
        ReceiptWriteEvidence::SaveProgress("checkpoint"),
    );
}

#[test]
fn receipt_schema_and_replay_keys_refuse_in_order() {
    use cma_account::deletion::AccountDeletionError;
    use cma_account::receipts::{read_record, request_keys};
    use mongodb::bson::doc;
    assert_eq!(
        read_record(doc! {}, 1),
        Err(AccountDeletionError::Store(
            "unsupported account deletion schema".into()
        )),
    );
    assert_eq!(
        read_record(doc! {"document_schema_version": 1_i64}, 1),
        Err(AccountDeletionError::Store(
            "missing account deletion identity".into()
        )),
    );
    assert_eq!(
        read_record(doc! {"document_schema_version": 1_i64, "_id": 1}, 1),
        Err(AccountDeletionError::Store(
            "malformed account deletion".into()
        )),
    );
    assert_eq!(
        request_keys(&doc! {"request_keys": ["second", "first", "second"]}),
        Ok(vec!["second".into(), "first".into(), "second".into()]),
    );
    assert_eq!(
        request_keys(&doc! {"request_keys": ["first", mongodb::bson::Bson::Int32(1), "last"]}),
        Err(AccountDeletionError::Store(
            "invalid request replay identity".into()
        )),
    );
    assert_eq!(
        request_keys(&doc! {"request_keys": "first"}),
        Err(AccountDeletionError::Store(
            "missing request replay identities".into()
        )),
    );
}

#[tokio::test]
async fn worker_steps_persist_the_observed_whole_second() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionStore, AccountErasureEffects, AccountErasureWorker,
        ErasureFailure, ErasureInventory, ErasureStep, ErasureTick, MemoryAccountDeletionStore,
        StepOutcome,
    };
    use cma_types::{seconds_from_rfc3339, SubjectId};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct InventoryEffect;

    #[async_trait::async_trait]
    impl AccountErasureEffects for InventoryEffect {
        async fn run(
            &self,
            _: &AccountDeletion,
            step: ErasureStep,
        ) -> Result<StepOutcome, ErasureFailure> {
            assert_eq!(step, ErasureStep::Inventory);
            Ok(StepOutcome::Inventoried {
                inventory: ErasureInventory::default(),
                counts: Default::default(),
                checkpoint: None,
            })
        }
    }

    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = store
        .request(&SubjectId::new("owner"), "request", "1970-01-01T00:00:01Z")
        .await
        .unwrap();
    let worker = AccountErasureWorker::new(
        store.clone(),
        Arc::new(InventoryEffect),
        "worker",
        Duration::from_secs(60),
        Duration::from_secs(86_400),
    );
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(deletion.id.clone()),
    );
    let finished = store.get(&deletion.id).await.unwrap().unwrap();
    let timestamp = finished.steps[0].completed_at.as_str();
    assert_eq!(timestamp.len(), 20);
    assert!(timestamp.ends_with('Z'));
    assert_eq!(finished.work.ready_at, timestamp);
    let seconds = seconds_from_rfc3339(timestamp).unwrap();
    assert!(seconds > 1);
    assert!(
        seconds
            <= SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
    );
}

#[tokio::test]
async fn receipt_lookup_prefers_active_then_time_then_id() {
    use cma_account::store_policy::receipt_rank;
    let active = receipt_rank(true, "2026-01-01T00:00:00Z", "receipt-1");
    let completed = receipt_rank(false, "2026-12-31T00:00:00Z", "receipt-9");
    let newer = receipt_rank(true, "2026-01-02T00:00:00Z", "receipt-1");
    let greater_id = receipt_rank(true, "2026-01-02T00:00:00Z", "receipt-2");
    assert_eq!(active, (true, "2026-01-01T00:00:00Z", "receipt-1"));
    assert!(completed < active && active < newer && newer < greater_id);

    use cma_account::deletion::{
        AccountDeletionId, AccountDeletionStore, ErasureCheckpoint, ErasureCompletionEvidence,
        ErasureStep, KeyReceipt, MemoryAccountDeletionStore, ResidueReport,
    };
    use cma_types::SubjectId;
    use std::time::Duration;

    async fn finish_requested(store: &MemoryAccountDeletionStore) -> AccountDeletionId {
        let at = "2099-01-01T00:00:00Z";
        let mut record = store
            .claim_due("worker", at, Duration::from_secs(60))
            .await
            .unwrap()
            .unwrap();
        let id = record.id.clone();
        let expected = record.revision;
        let lease = record.work.lease.clone().unwrap();
        record.step = ErasureStep::VerifyNoResidue;
        record.residue = Some(ResidueReport {
            keys: KeyReceipt {
                remaining: 0,
                empty_at: Some(at.into()),
            },
            ..ResidueReport::default()
        });
        let event = record
            .complete(lease.fence, at, Duration::from_secs(86_400))
            .unwrap();
        let evidence = serde_json::to_string(&ErasureCompletionEvidence {
            receipt_id: id.as_str().into(),
            sandbox_ids_sha256: "a".repeat(64),
            started_at_ms: 1_000,
            deadline_at_ms: 121_000,
            deadline_reached_at_ms: 121_000,
            qualified_minimum_ms: 120_000,
            fence_recheck_new_rows: 0,
        })
        .unwrap();
        let evidence = ErasureCheckpoint(evidence);
        store
            .commit(
                record.clone(),
                vec![event],
                expected,
                Some(&lease.token),
                Some(evidence.clone()),
            )
            .await
            .unwrap();
        assert!(store.committed(&record, Some(&evidence)).await.unwrap());
        assert_eq!(
            store.committed(&record, None).await,
            Err(cma_account::deletion::AccountDeletionError::Invalid),
        );
        record.completed_at = None;
        assert_eq!(
            store.committed(&record, Some(&evidence)).await,
            Err(cma_account::deletion::AccountDeletionError::Invalid),
        );
        id
    }

    let store = MemoryAccountDeletionStore::default();
    let owner = SubjectId::new("owner");
    let requested_at = "2001-02-03T00:00:00Z";
    let first = store
        .request(&owner, "erase-one", requested_at)
        .await
        .unwrap()
        .id;
    assert_eq!(finish_requested(&store).await, first);
    let second = store
        .request(&owner, "erase-two", requested_at)
        .await
        .unwrap()
        .id;
    assert_eq!(finish_requested(&store).await, second);
    let latest_tombstone = store.latest(&owner).await.unwrap().unwrap();
    assert_eq!(latest_tombstone.id, std::cmp::max(first.clone(), second));

    let active = store
        .request(&owner, "erase-three", "2001-02-01T00:00:00Z")
        .await
        .unwrap();
    store
        .request(
            &SubjectId::new("other"),
            "erase-four",
            "2001-02-04T00:00:00Z",
        )
        .await
        .unwrap();
    assert_eq!(store.latest(&owner).await.unwrap(), Some(active.clone()));
    assert_eq!(store.active(&owner).await.unwrap(), Some(active));
    assert_eq!(
        store
            .request(&owner, "erase-one", requested_at)
            .await
            .unwrap()
            .id,
        first
    );
}

#[tokio::test]
async fn worker_refusal_keeps_its_inventory_and_checkpoint() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionStatus, AccountDeletionStore, AccountErasureEffects,
        AccountErasureWorker, ErasureBlock, ErasureCheckpoint, ErasureFailure, ErasureInventory,
        ErasureStep, ErasureTick, MemoryAccountDeletionStore, StepOutcome,
    };
    use cma_types::SubjectId;
    use std::{sync::Arc, time::Duration};

    struct Refusal;

    #[async_trait::async_trait]
    impl AccountErasureEffects for Refusal {
        async fn run(
            &self,
            _: &AccountDeletion,
            step: ErasureStep,
        ) -> Result<StepOutcome, ErasureFailure> {
            assert_eq!(step, ErasureStep::Inventory);
            Ok(StepOutcome::Refused {
                inventory: ErasureInventory {
                    sandboxes: vec!["sandbox-owned".into()],
                    ..ErasureInventory::default()
                },
                reason: ErasureBlock::BillingSettlementPending,
                checkpoint: Some(ErasureCheckpoint("owed".into())),
            })
        }
    }

    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = store
        .request(&SubjectId::new("owner"), "erase", "1970-01-01T00:00:01Z")
        .await
        .unwrap();
    let worker = AccountErasureWorker::new(
        store.clone(),
        Arc::new(Refusal),
        "worker",
        Duration::from_secs(60),
        Duration::from_secs(86_400),
    );
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(deletion.id.clone())
    );
    let blocked = store.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(blocked.status, AccountDeletionStatus::Blocked);
    assert_eq!(blocked.block, Some(ErasureBlock::BillingSettlementPending));
    assert_eq!(blocked.step, ErasureStep::Inventory);
    assert_eq!(blocked.inventory.sandboxes, ["sandbox-owned"]);
    assert!(store
        .committed(&blocked, Some(&ErasureCheckpoint("owed".into())))
        .await
        .unwrap());
    assert!(!store
        .committed(&blocked, Some(&ErasureCheckpoint("different".into())))
        .await
        .unwrap());
}

#[test]
fn worker_renewal_classifies_store_conflict_without_accepting_it() {
    use cma_account::worker_policy::{plan_renewal, RenewalPlan};
    assert_eq!(
        plan_renewal::<u64, &str>(false, Err(("stale", true, false))),
        RenewalPlan::Lost
    );
    assert_eq!(
        plan_renewal::<u64, &str>(true, Err(("conflict", false, true))),
        RenewalPlan::Lost
    );
    assert_eq!(
        plan_renewal::<u64, &str>(false, Err(("conflict", false, true))),
        RenewalPlan::Refused("conflict")
    );
    assert_eq!(
        plan_renewal::<u64, &str>(true, Err(("unknown", false, false))),
        RenewalPlan::Refused("unknown")
    );
    assert_eq!(
        plan_renewal::<u64, &str>(true, Ok(12)),
        RenewalPlan::Continue(12)
    );
    use cma_account::deletion::AccountDeletionError;
    use cma_account::worker_policy::{worker_renewal_error, worker_store_error};
    assert_eq!(
        worker_store_error(AccountDeletionError::RecoveryRequired),
        (AccountDeletionError::RecoveryRequired, false, true),
    );
    assert_eq!(
        worker_renewal_error(AccountDeletionError::Conflict),
        (AccountDeletionError::Conflict, false, true),
    );
    assert_eq!(
        worker_renewal_error(AccountDeletionError::RecoveryRequired),
        (AccountDeletionError::RecoveryRequired, false, false),
    );
    assert_eq!(
        AccountDeletionError::Store("fixture detail".into()).to_string(),
        "account deletion store unavailable: fixture detail",
    );
    assert_eq!(
        AccountDeletionError::InProgress.to_string(),
        "account deletion is in progress"
    );
}

#[test]
fn retirement_qualification_requires_exact_retained_authority() {
    use cma_account::retirement_policy::{
        late_credential_discovery_allowed, late_credential_issuance_allowed,
        plan_retirement_credential_action, plan_retirement_parent, plan_retirement_reference,
        retirement_seal_permission, RetirementAdmission, RetirementCredentialAction,
        RetirementCredentialObservation, RetirementParent, RetirementReference,
        RetirementReferenceAction,
    };
    assert_eq!(
        plan_retirement_parent::<&str>(None, 7),
        RetirementAdmission::Ready
    );
    for (custody_ready, shard, expected) in [
        (true, Some(7), RetirementAdmission::CheckSeal("lease-7")),
        (false, Some(7), RetirementAdmission::Blocked),
        (true, Some(8), RetirementAdmission::Blocked),
        (true, None, RetirementAdmission::Blocked),
    ] {
        assert_eq!(
            plan_retirement_parent(
                Some(RetirementParent {
                    lease: "lease-7",
                    custody_ready,
                    shard
                }),
                7
            ),
            expected,
        );
    }
    assert!(late_credential_discovery_allowed(true, false, false, 0));
    assert!(!late_credential_discovery_allowed(true, false, true, 0));
    assert!(!late_credential_discovery_allowed(true, false, false, 1));
    assert!(late_credential_issuance_allowed(true, "owner", "owner"));
    assert!(!late_credential_issuance_allowed(true, "foreign", "owner"));
    assert!(!late_credential_issuance_allowed(false, "owner", "owner"));
    assert_eq!(retirement_seal_permission(false, "refused-lease"), None);
    assert_eq!(retirement_seal_permission(true, "lease-7"), Some("lease-7"));
    assert_eq!(
        plan_retirement_credential_action(RetirementCredentialObservation::LateKey(Some("late"))),
        RetirementCredentialAction::ReadSealThenSchedule("late")
    );
    assert_eq!(
        plan_retirement_credential_action(RetirementCredentialObservation::ScheduledSupplement(
            Some("written")
        )),
        RetirementCredentialAction::Deferred,
    );
    assert_eq!(
        plan_retirement_credential_action::<&str>(
            RetirementCredentialObservation::ScheduledSupplement(None)
        ),
        RetirementCredentialAction::Blocked,
    );
    assert_eq!(
        plan_retirement_reference::<&str>(RetirementReference::Adopted {
            prepared_adoption: false,
            settled: Some(true)
        }),
        RetirementReferenceAction::Blocked,
    );
    assert_eq!(
        plan_retirement_reference::<&str>(RetirementReference::Adopted {
            prepared_adoption: true,
            settled: None
        }),
        RetirementReferenceAction::ReadAdopted,
    );
    assert_eq!(
        plan_retirement_reference(RetirementReference::Supplemental {
            keys: Some("late"),
            settled: None
        }),
        RetirementReferenceAction::ReadSupplemental("late"),
    );
    assert_eq!(
        plan_retirement_reference(RetirementReference::Supplemental {
            keys: Some("late"),
            settled: Some(false)
        }),
        RetirementReferenceAction::Blocked,
    );
    assert_eq!(
        plan_retirement_reference(RetirementReference::Supplemental {
            keys: Some("late"),
            settled: Some(true)
        }),
        RetirementReferenceAction::Cleared,
    );
    use cma_account::retirement_policy::{
        plan_supplement_settlement, supplemental_debt_envelope_valid, supplemental_debt_keys_valid,
        SupplementSettlement, SupplementalDebtEnvelope,
    };
    let envelope = |target, generation| SupplementalDebtEnvelope {
        identity_fields: 3,
        generation: 4,
        captured_generation: generation,
        shard: 2,
        expected_shard: 2,
        fence: 8,
        resource_kind: Some("sandbox"),
        resource_id: Some("example"),
        sandbox: "example",
        kind: Some("revoke"),
        credential_kind: "revoke",
        null_source_guard: true,
        exact_target: target,
    };
    assert!(supplemental_debt_envelope_valid(envelope(true, Some(4))));
    assert!(!supplemental_debt_envelope_valid(envelope(false, Some(4))));
    assert!(!supplemental_debt_envelope_valid(envelope(true, Some(5))));
    assert!(supplemental_debt_keys_valid(
        Some("bound"),
        Some("bound"),
        "bound"
    ));
    assert!(!supplemental_debt_keys_valid(
        Some("different"),
        Some("bound"),
        "bound"
    ));
    assert_eq!(
        plan_supplement_settlement(true, "bound"),
        SupplementSettlement::Consume("bound")
    );
    assert_eq!(
        plan_supplement_settlement(false, "bound"),
        SupplementSettlement::Reject
    );
    use cma_account::retirement_policy::{
        allow_retirement_late_key, bind_retirement_credential_route,
        retirement_provider_key_allowed, RetirementRouteRefused,
    };
    assert!(retirement_provider_key_allowed(true, true, false));
    assert!(!retirement_provider_key_allowed(true, true, true));
    assert!(!retirement_provider_key_allowed(true, false, false));
    assert!(!retirement_provider_key_allowed(false, true, false));
    assert_eq!(
        bind_retirement_credential_route(Some("pinned".into()), None),
        Ok(Some("pinned".into())),
    );
    assert_eq!(
        bind_retirement_credential_route(None, Some(("captured".into(), true))),
        Ok(Some("captured".into())),
    );
    assert_eq!(
        bind_retirement_credential_route(Some("pinned".into()), Some(("foreign".into(), true))),
        Err(RetirementRouteRefused),
    );
    assert_eq!(
        bind_retirement_credential_route(Some("pinned".into()), Some(("pinned".into(), false))),
        Err(RetirementRouteRefused),
    );
    assert_eq!(allow_retirement_late_key("same-key", true), None);
    assert_eq!(
        allow_retirement_late_key("owned-key", false),
        Some("owned-key")
    );
}

#[test]
fn deletion_audit_removes_exactly_the_three_sandbox_ids() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionId, ErasureBlock, ErasureEventKind,
    };
    use cma_types::SubjectId;

    let at = "2001-02-03T04:05:06Z";
    let deletion = AccountDeletion::request(
        AccountDeletionId("acd_00000000000000000000000000000001".into()),
        SubjectId::new("owner"),
        at,
    )
    .unwrap();
    let id = "sbx-fixture";
    let digest = "32b79adc0b1ea3d578ce29df32cd43e5e42914134a87f7dda6c28557e4911c17";
    for (source, expected) in [
        (
            ErasureBlock::RetirementArchiveHold {
                sandbox_id: id.into(),
            },
            ErasureBlock::RetirementArchiveHold {
                sandbox_id: digest.into(),
            },
        ),
        (
            ErasureBlock::SandboxRetirementFailed {
                sandbox_id: id.into(),
            },
            ErasureBlock::SandboxRetirementFailed {
                sandbox_id: digest.into(),
            },
        ),
        (
            ErasureBlock::HomeNotFinal {
                sandbox_id: id.into(),
            },
            ErasureBlock::HomeNotFinal {
                sandbox_id: digest.into(),
            },
        ),
        (
            ErasureBlock::CorruptRecord {
                collection: id.into(),
            },
            ErasureBlock::CorruptRecord {
                collection: id.into(),
            },
        ),
    ] {
        let event = deletion.current_event(at, ErasureEventKind::Blocked { reason: source });
        assert_eq!(event.kind, ErasureEventKind::Blocked { reason: expected });
        assert_eq!(
            event.deletion_id.as_str(),
            "acd_00000000000000000000000000000001"
        );
        assert_eq!(event.seq, 1);
        assert_eq!(event.at, "2001-02-03T04:05:06Z");
    }
}

#[test]
fn lease_writes_keep_the_exact_work_fields() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionError, AccountDeletionId, AccountDeletionStatus,
        ErasureStep,
    };
    use cma_types::SubjectId;
    use std::time::Duration;

    let at = "2001-02-03T04:05:06Z";
    assert_eq!(
        AccountDeletion::request(
            AccountDeletionId("invalid".into()),
            SubjectId::new("owner"),
            at
        ),
        Err(AccountDeletionError::Invalid),
    );
    assert_eq!(
        AccountDeletion::request(
            AccountDeletionId("acd_00000000000000000000000000000001".into()),
            SubjectId::new("  "),
            at,
        ),
        Err(AccountDeletionError::Invalid),
    );
    let mut deletion = AccountDeletion::request(
        AccountDeletionId("acd_00000000000000000000000000000001".into()),
        SubjectId::new("owner"),
        at,
    )
    .unwrap();
    assert_eq!(deletion.deadline_at, "2001-02-10T04:05:06Z");
    assert_eq!(deletion.status, AccountDeletionStatus::Running);
    assert_eq!(deletion.step, ErasureStep::Inventory);
    assert_eq!((deletion.revision, deletion.event_seq), (1, 1));
    assert_eq!(deletion.work.next_fence, 1);
    assert!(deletion.work.lease.is_none());
    let initial = deletion.clone();
    assert_eq!(
        deletion.claim("worker", at, Duration::ZERO),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(deletion, initial);
    assert_eq!(
        deletion.claim("worker", at, Duration::MAX),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(deletion, initial);

    let fence = deletion
        .claim("exact holder", at, Duration::from_secs(30))
        .unwrap();
    assert_eq!(fence, 1);
    assert_eq!(
        deletion.renew(fence + 1, "!", Duration::from_secs(3)),
        Err(AccountDeletionError::StaleFence)
    );
    assert_eq!(
        deletion.renew(fence, "!", Duration::from_secs(3)),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(deletion.rearm(at), Err(AccountDeletionError::Invalid));
    assert_eq!(deletion.work.next_fence, 2);
    let original = deletion.work.lease.clone().unwrap();
    assert_eq!(original.holder, "exact holder");
    assert_eq!(original.expires_at, "2001-02-03T04:05:36Z");
    assert_eq!((deletion.revision, deletion.event_seq), (2, 2));
    deletion.renew(fence, at, Duration::from_secs(60)).unwrap();
    let renewed = deletion.work.lease.as_ref().unwrap();
    assert_eq!(renewed.fence, 1);
    assert_eq!(renewed.holder, "exact holder");
    assert_eq!(renewed.token, original.token);
    assert_eq!(renewed.expires_at, "2001-02-03T04:06:06Z");
    assert_eq!((deletion.revision, deletion.event_seq), (3, 2));

    deletion.work.attempts = 3;
    deletion.defer(fence, at, "2001-02-03T04:05:10Z").unwrap();
    assert_eq!((deletion.revision, deletion.event_seq), (4, 2));
    assert_eq!(deletion.work.ready_at, "2001-02-03T04:05:10Z");
    assert_eq!(deletion.work.attempts, 3);
    assert_eq!(deletion.work.next_fence, 2);
    assert!(deletion.work.lease.is_none());
}

#[test]
fn event_receipt_uses_exact_key_schema_and_expiry() {
    use cma_account::deletion::{
        AccountDeletionError, AccountDeletionId, ErasureEvent, ErasureEventKind, ErasureStep,
    };
    use cma_account::receipts::event_document;
    use mongodb::bson::DateTime;

    let event = ErasureEvent {
        deletion_id: AccountDeletionId("acd_01234567890123456789012345678901".into()),
        seq: i64::MAX as u64,
        at: "2001-02-03T04:05:06Z".into(),
        step: ErasureStep::Inventory,
        kind: ErasureEventKind::Started,
    };
    let expired = event_document(&event, Some("1970-01-02T00:00:00Z"), 8).unwrap();
    assert_eq!(
        expired.get_str("_id").unwrap(),
        "acd_01234567890123456789012345678901:09223372036854775807"
    );
    assert_eq!(expired.get_i64("document_schema_version").unwrap(), 8);
    assert_eq!(
        expired.get_datetime("expire_at").unwrap(),
        &DateTime::from_millis(86_400_000)
    );
    assert_eq!(expired.get_str("at").unwrap(), "2001-02-03T04:05:06Z");
    let no_expiry = event_document(
        &ErasureEvent {
            seq: 7,
            ..event.clone()
        },
        None,
        1,
    )
    .unwrap();
    assert_eq!(
        no_expiry.get_str("_id").unwrap(),
        "acd_01234567890123456789012345678901:00000000000000000007"
    );
    assert!(!no_expiry.contains_key("expire_at"));
    assert_eq!(
        event_document(&event, Some("not-a-time"), 8),
        Err(AccountDeletionError::Invalid)
    );
}

#[test]
fn lease_and_audit_keep_the_existing_serde_layout() {
    use cma_account::deletion::{ErasureBlock, ErasureFailureCode, ErasureLease, ErasureWork};
    use serde_json::json;

    let without_lease = json!({"ready_at": "due", "attempts": 3, "next_fence": 8});
    let idle: ErasureWork = serde_json::from_value(without_lease.clone()).unwrap();
    assert!(idle.lease.is_none());
    assert_eq!(serde_json::to_value(idle).unwrap(), without_lease);

    let with_lease = json!({
        "ready_at": "due", "attempts": 3, "next_fence": 8,
        "lease": {"holder": "holder", "fence": 7, "token": "token", "expires_at": "deadline"}
    });
    let claimed: ErasureWork = serde_json::from_value(with_lease.clone()).unwrap();
    assert_eq!(claimed.lease.as_ref().unwrap().fence, 7);
    assert_eq!(
        serde_json::to_string(&claimed).unwrap(),
        r#"{"ready_at":"due","attempts":3,"next_fence":8,"lease":{"holder":"holder","fence":7,"token":"token","expires_at":"deadline"}}"#
    );
    assert_eq!(serde_json::to_value(claimed).unwrap(), with_lease);
    assert!(serde_json::from_value::<ErasureLease>(
        json!({"holder": "holder", "fence": 7, "token": "token", "expires_at": "deadline", "other": true})
    ).unwrap_err().to_string().contains("unknown field"));

    for (reason, wire) in [
        (
            ErasureBlock::CapacityExceeded {
                class: "records".into(),
                limit: 2,
            },
            json!({"kind": "capacity_exceeded", "class": "records", "limit": 2}),
        ),
        (
            ErasureBlock::RetainedReferencePending {
                collection: "documents".into(),
            },
            json!({"kind": "retained_reference_pending", "collection": "documents"}),
        ),
        (
            ErasureBlock::HomeNotFinal {
                sandbox_id: "sandbox".into(),
            },
            json!({"kind": "home_not_final", "sandbox_id": "sandbox"}),
        ),
        (
            ErasureBlock::ObjectStoreRefused {
                reason: ErasureFailureCode::RateLimited,
            },
            json!({"kind": "object_store_refused", "reason": "rate_limited"}),
        ),
        (
            ErasureBlock::ResidueFound {
                classes: vec!["homes".into(), "keys".into()],
            },
            json!({"kind": "residue_found", "classes": ["homes", "keys"]}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&reason).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<ErasureBlock>(wire).unwrap(),
            reason
        );
    }
    assert!(serde_json::from_value::<ErasureBlock>(json!({"kind": "unknown"})).is_err());
}

#[test]
fn erasure_transitions_write_exact_audits_and_refuse_atomically() {
    use cma_account::deletion::{
        AccountDeletion, AccountDeletionError, AccountDeletionId, AccountDeletionStatus,
        ErasureBlock, ErasureEventKind, ErasureFailureCode, ErasureStep, StepProgress,
    };
    use cma_types::SubjectId;
    use std::{collections::BTreeMap, time::Duration};

    let at = "2026-01-03T00:00:00Z";
    let retry_at = "2026-01-03T00:00:02Z";
    let lease = Duration::from_secs(60);
    let id = AccountDeletionId("acd_00000000000000000000000000000001".into());
    let mut record = AccountDeletion::request(id.clone(), SubjectId::new("owner"), at).unwrap();
    let fence = record.claim("worker", at, lease).unwrap();
    let counts = BTreeMap::from([("sandboxes".to_owned(), 12)]);
    let mut saturated = record.clone();
    saturated.event_seq = u64::MAX;
    let prior = saturated.clone();
    assert_eq!(
        saturated.advance(fence, at, counts.clone()),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(saturated, prior);
    assert_eq!(
        saturated.retry(fence, at, ErasureFailureCode::RateLimited),
        Err(AccountDeletionError::Invalid),
    );
    assert_eq!(saturated, prior);
    assert_eq!(
        saturated.block(fence, at, ErasureBlock::BillingSettlementPending),
        Err(AccountDeletionError::Invalid),
    );
    assert_eq!(saturated, prior);
    saturated.revision = u64::MAX;
    let prior = saturated.clone();
    assert_eq!(
        saturated.renew(fence, at, lease),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(saturated, prior);
    assert_eq!(
        saturated.defer(fence, at, retry_at),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(saturated, prior);

    let event = record.advance(fence, at, counts.clone()).unwrap();
    assert_eq!(
        (event.deletion_id, event.seq, event.at.as_str(), event.step),
        (id.clone(), 3, at, ErasureStep::Inventory)
    );
    assert_eq!(
        event.kind,
        ErasureEventKind::Completed {
            counts: counts.clone()
        }
    );
    assert_eq!(
        record.steps,
        [StepProgress {
            step: ErasureStep::Inventory,
            completed_at: at.into(),
            counts
        }]
    );
    assert_eq!(record.step, ErasureStep::RetireSandboxes);
    assert_eq!((record.revision, record.event_seq), (3, 3));

    let fence = record.claim("worker", at, lease).unwrap();
    let event = record
        .retry(fence, at, ErasureFailureCode::RateLimited)
        .unwrap();
    assert_eq!((event.seq, event.step), (5, ErasureStep::RetireSandboxes));
    assert_eq!(
        event.kind,
        ErasureEventKind::Retried {
            failure: ErasureFailureCode::RateLimited
        }
    );
    assert_eq!(record.work.ready_at, retry_at);
    assert_eq!(record.work.attempts, 1);
    assert!(record.work.lease.is_none());

    let fence = record.claim("worker", retry_at, lease).unwrap();
    let reason = ErasureBlock::BillingSettlementPending;
    let event = record.block(fence, retry_at, reason.clone()).unwrap();
    assert_eq!((event.seq, event.step), (7, ErasureStep::RetireSandboxes));
    assert_eq!(
        event.kind,
        ErasureEventKind::Blocked {
            reason: reason.clone()
        }
    );
    assert_eq!(record.block, Some(reason));
    assert_eq!(record.status, AccountDeletionStatus::Blocked);
    assert_eq!(
        (record.work.ready_at.as_str(), record.work.attempts),
        (retry_at, 1)
    );
    assert!(record.work.lease.is_none());
    let mut saturated = record.clone();
    saturated.event_seq = u64::MAX;
    let prior = saturated.clone();
    assert_eq!(
        saturated.rearm(retry_at),
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(saturated, prior);

    let event = record.rearm(retry_at).unwrap();
    assert_eq!(
        (event.deletion_id, event.seq, event.step),
        (id, 8, ErasureStep::RetireSandboxes)
    );
    assert_eq!(event.kind, ErasureEventKind::Rearmed);
    assert_eq!((record.revision, record.event_seq), (8, 8));
    assert_eq!(record.status, AccountDeletionStatus::Running);
    assert_eq!(record.block, None);
    assert_eq!(
        (record.work.ready_at.as_str(), record.work.attempts),
        (retry_at, 0)
    );
    assert!(record.work.lease.is_none());
    assert_eq!(record.steps.len(), 1);
    assert_eq!(
        serde_json::to_value(&record.steps[0]).unwrap(),
        serde_json::json!({
            "step": "inventory",
            "completed_at": at,
            "counts": {"sandboxes": 12},
        }),
    );
    assert_eq!(
        serde_json::to_value(&event.kind).unwrap(),
        serde_json::json!({"kind": "rearmed"}),
    );
    assert_eq!(
        serde_json::from_value::<ErasureEventKind>(serde_json::json!({
            "kind": "completed", "counts": {"sandboxes": 12},
        }))
        .unwrap(),
        ErasureEventKind::Completed {
            counts: BTreeMap::from([("sandboxes".into(), 12)])
        },
    );
}
