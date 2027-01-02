use cma_core_store::create_rollback::terminal_custody::{
    create_terminal_custody, settled_create_read, SettledCreateRead,
};
use cma_core_store::create_rollback::terminal_receipt::{
    confirm_terminal_replay, predicate, status, validate_cleanup, RollbackRecordDecoder,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
    OpExecPhase,
};
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{self, doc};

fn lease() -> ActiveOpLease {
    let mut lease = ActiveOpLease::successor(
        None,
        "create-1".into(),
        MajorOpKind::ProvisionSandbox,
        "member-a".into(),
        0,
    )
    .unwrap();
    lease.op_fence = 7;
    lease
}

#[test]
fn terminal_predicate_replaces_only_the_expression() {
    let replay = doc! {
        "_id": "sbx-fixture",
        "op_lease.op_id": "create-1",
        "op_terminal_result": { "op_fence": 7i64, "sha256": "a".repeat(64) },
        "$expr": { "$eq": [1, 1] },
    };
    assert_eq!(
        predicate(replay),
        doc! {
            "_id": "sbx-fixture",
            "op_lease.op_id": "create-1",
            "op_terminal_result": { "op_fence": 7i64, "sha256": "a".repeat(64) },
            "$expr": {"$and": [
                {"$eq": ["$status", "failed"]},
                {"$eq": ["$record.status", "failed"]},
                {"$eq": ["$op_lease.phase", "fencing_rollback"]},
            ]},
        }
    );
}

#[test]
fn persisted_status_preserves_corruption_order() {
    assert_eq!(
        status(&doc! { "status": "failed", "record": { "status": "failed" } }).unwrap(),
        SandboxStatus::Failed
    );
    for (row, expected) in [
        (doc! {}, "invalid Sandbox status"),
        (
            doc! { "status": 1, "record": { "status": "failed" } },
            "invalid Sandbox status",
        ),
        (doc! { "status": "failed" }, "invalid Sandbox record status"),
        (
            doc! { "status": "failed", "record": { "status": null } },
            "invalid Sandbox record status",
        ),
        (
            doc! { "status": "unknown", "record": { "status": "failed" } },
            "Sandbox query status disagrees with its record",
        ),
        (
            doc! { "status": "unknown", "record": { "status": "unknown" } },
            "invalid Sandbox status",
        ),
    ] {
        assert!(matches!(
            status(&row),
            Err(SandboxStoreError::Corrupt(message)) if message == expected
        ));
    }
}

pub(super) fn cleanup_fixture() -> NativePoolCleanup {
    let home_policy = doc! {
        "mode": "native_vct_full_home_v2", "storage_class": "fixture-storage", "capacity_gib": 1,
    };
    let home =
        doc! { "sandbox_id": "sbx-fixture", "volume_id": "fixture-volume", "policy": &home_policy };
    bson::deserialize_from_document(doc! {
        "request": {"home": home, "runtime_generation": 7_i64, "pool": {
            "name": "fixture-pool", "uid": "pool-uid", "template_name": "fixture-template",
            "template_uid": "template-uid", "config_sha256": "c".repeat(64),
            "spec": {"image": {"uri": format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
                "labels": {
                    "dev.chrono.cma.runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                    "dev.chrono.cma.runtime-bootstrap": layer3_adapter::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
                    "dev.chrono.cma.home-layout": layer3_adapter::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION,
                }}, "cpu_millis": 1, "memory_mib": 1, "home": home_policy},
            "pod_policy": {"service_account": "fixture-runtime", "image_pull_secrets": []},
        }}, "claim": null, "members": [],
    }).unwrap()
}

#[test]
fn persisted_cleanup_selects_and_compares_the_original_record() {
    use MajorOpKind::{ClaimPreparedSandbox, PauseSandbox, ProvisionSandbox};

    let cleanup = cleanup_fixture();
    let encoded = bson::serialize_to_document(&cleanup).unwrap();
    let prepared_row = doc! { "op_prepared_claim_cleanup": &encoded };
    let mut detached_row = prepared_row.clone();
    detached_row.insert("warm_pool_v2_detached_authority", bson::Bson::Null);
    let journal_row =
        doc! { "op_create_provider_posts": { "claim": { "claim_cleanup": &encoded } } };
    for (row, kind, selector) in [
        (
            &prepared_row,
            ClaimPreparedSandbox,
            "op_prepared_claim_cleanup",
        ),
        (&detached_row, ProvisionSandbox, "op_prepared_claim_cleanup"),
        (
            &journal_row,
            ProvisionSandbox,
            "op_create_provider_posts.claim.claim_cleanup",
        ),
    ] {
        assert_eq!(
            validate_cleanup(row, kind, Some(&cleanup)).unwrap(),
            Some((selector, &encoded))
        );
    }
    assert_eq!(
        validate_cleanup(&journal_row, ProvisionSandbox, None).unwrap(),
        None
    );
    assert_eq!(
        validate_cleanup(&detached_row, PauseSandbox, None).unwrap(),
        None
    );
    for (row, kind, requested) in [
        (&prepared_row, ClaimPreparedSandbox, None),
        (&detached_row, ProvisionSandbox, None),
        (&journal_row, ClaimPreparedSandbox, Some(&cleanup)),
        (&prepared_row, ProvisionSandbox, Some(&cleanup)),
    ] {
        assert!(matches!(
            validate_cleanup(row, kind, requested),
            Err(SandboxStoreError::Conflict)
        ));
    }

    let mut different = encoded.clone();
    different
        .get_document_mut("request")
        .unwrap()
        .insert("runtime_generation", 7_i32);
    let wrong_width = doc! { "op_prepared_claim_cleanup": &different };
    different.insert("extra", true);
    let wrong_shape = doc! { "op_prepared_claim_cleanup": &different };
    for row in [&wrong_width, &wrong_shape] {
        assert!(matches!(
            validate_cleanup(row, ClaimPreparedSandbox, Some(&cleanup)),
            Err(SandboxStoreError::Conflict)
        ));
    }

    let mut unencodable = cleanup;
    unencodable.request.runtime_generation = u64::MAX;
    assert!(matches!(
        validate_cleanup(&journal_row, ClaimPreparedSandbox, Some(&unencodable)),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        validate_cleanup(&prepared_row, ClaimPreparedSandbox, Some(&unencodable)),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn wrong_type_cleanup_path_refuses_before_encoding() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

    let mut cleanup = cleanup_fixture();
    cleanup.request.runtime_generation = u64::MAX;
    let missing = doc! {};
    let prepared_scalar = doc! { "op_prepared_claim_cleanup": "bad" };
    let posts_scalar = doc! { "op_create_provider_posts": "bad" };
    let claim_scalar = doc! { "op_create_provider_posts": { "claim": "bad" } };
    let cleanup_scalar =
        doc! { "op_create_provider_posts": { "claim": { "claim_cleanup": "bad" } } };
    for (row, kind) in [
        (&missing, ClaimPreparedSandbox),
        (&prepared_scalar, ClaimPreparedSandbox),
        (&missing, ProvisionSandbox),
        (&posts_scalar, ProvisionSandbox),
        (&claim_scalar, ProvisionSandbox),
        (&cleanup_scalar, ProvisionSandbox),
    ] {
        assert!(matches!(
            validate_cleanup(row, kind, Some(&cleanup)),
            Err(SandboxStoreError::Conflict)
        ));
    }
    let found = doc! { "op_create_provider_posts": { "claim": { "claim_cleanup": {} } } };
    assert!(matches!(
        validate_cleanup(&found, ProvisionSandbox, Some(&cleanup)),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn confirmation_requires_the_original_custody() {
    let expected = lease();
    let mut stored = lease();
    stored.phase = OpExecPhase::FencingRollback;
    assert!(create_terminal_custody(
        SandboxStatus::Failed,
        &stored,
        &expected,
        Some(7)
    ));
    for fence in [None, Some(-1), Some(6), Some(8)] {
        assert!(!create_terminal_custody(
            SandboxStatus::Failed,
            &stored,
            &expected,
            fence
        ));
    }
    assert!(!create_terminal_custody(
        SandboxStatus::Retired,
        &stored,
        &expected,
        Some(7)
    ));
    assert!(!create_terminal_custody(
        SandboxStatus::Failed,
        &expected,
        &expected,
        Some(7)
    ));
    let mut foreign = stored.clone();
    foreign.owner_member = "member-b".into();
    assert!(!create_terminal_custody(
        SandboxStatus::Failed,
        &foreign,
        &expected,
        Some(7)
    ));
    let mut wrong_kind = stored.clone();
    wrong_kind.op_kind = MajorOpKind::ClaimPreparedSandbox;
    assert!(!create_terminal_custody(
        SandboxStatus::Failed,
        &wrong_kind,
        &expected,
        Some(7)
    ));
    let mut wrong_id = stored.clone();
    wrong_id.op_id = "create-2".into();
    assert!(!create_terminal_custody(
        SandboxStatus::Failed,
        &wrong_id,
        &expected,
        Some(7)
    ));
    let mut wrong_fence = stored.clone();
    wrong_fence.op_fence = 8;
    assert!(!create_terminal_custody(
        SandboxStatus::Failed,
        &wrong_fence,
        &expected,
        Some(8)
    ));
}

#[test]
fn first_read_checks_fence_before_phase_and_cleanup() {
    use SettledCreateRead::*;

    let expected = lease();
    let mut stale = lease();
    stale.op_fence = 6;
    let mut rollback = lease();
    rollback.phase = OpExecPhase::FencingRollback;
    let mut different_owner = lease();
    different_owner.owner_member = "member-b".into();
    assert_eq!(
        settled_create_read(SandboxStatus::Provisioning, None, &expected, None),
        Superseded
    );
    assert_eq!(
        settled_create_read(SandboxStatus::Provisioning, Some(&stale), &expected, None),
        StaleFence
    );
    assert_eq!(
        settled_create_read(
            SandboxStatus::Provisioning,
            Some(&expected),
            &expected,
            Some(7)
        ),
        ContinueProvisioning
    );
    assert_eq!(
        settled_create_read(
            SandboxStatus::Failed,
            Some(&different_owner),
            &expected,
            Some(7)
        ),
        WrongPhase
    );
    assert_eq!(
        settled_create_read(SandboxStatus::Failed, Some(&rollback), &expected, Some(7)),
        CheckCleanup
    );
    assert_eq!(
        settled_create_read(SandboxStatus::Failed, Some(&expected), &expected, None),
        CheckCleanup
    );
}

#[test]
fn persisted_confirmation_keeps_decode_and_custody_refusals_in_order() {
    let expected = lease();
    let mut stored = expected.clone();
    stored.phase = OpExecPhase::FencingRollback;
    let mut row = doc! {
        "status": "failed",
        "record": {"status": "failed"},
        "op_lease": bson::serialize_to_document(&stored).unwrap(),
        "op_terminal_result": {"op_fence": 7i64, "sha256": "a".repeat(64)},
    };
    let decoder = RollbackRecordDecoder {
        require_schema: |_| Ok(()),
        read_lease: |row| {
            let stored = row.get_document("op_lease").unwrap();
            Ok(Some(
                bson::deserialize_from_document(stored.clone()).unwrap(),
            ))
        },
    };
    assert!(confirm_terminal_replay(&row, &expected, None, decoder).is_ok());

    let receipt = row.get_document_mut("op_terminal_result").unwrap();
    receipt.insert("op_fence", 6i64);
    assert!(matches!(
        confirm_terminal_replay(&row, &expected, None, decoder),
        Err(SandboxStoreError::Corrupt(message)) if message == "invalid settled Create rollback custody"
    ));

    let receipt = row.get_document_mut("op_terminal_result").unwrap();
    receipt.insert("sha256", "A".repeat(64));
    assert!(matches!(
        confirm_terminal_replay(&row, &expected, None, decoder),
        Err(SandboxStoreError::Corrupt(message)) if message == "invalid op_terminal_result sha256"
    ));
}

#[test]
fn a_gone_parent_is_superseded() {
    use cma_core_store::create_rollback::terminal_custody::settled_parent;

    assert_eq!(settled_parent(Some("row")), Ok("row"));
    assert_eq!(
        settled_parent(None::<&str>),
        Err(SettledCreateRead::Superseded)
    );
}

#[test]
fn a_recorded_cleanup_is_compared_only_when_present() {
    use cma_core_store::create_rollback::terminal_custody::recorded_cleanup;

    assert_eq!(
        recorded_cleanup(Some(7), |found| Ok::<_, &str>(found == 7)),
        Ok(Some(7))
    );
    assert_eq!(
        recorded_cleanup(Some(7), |found| Ok::<_, &str>(found == 8)),
        Ok(None)
    );
    assert_eq!(
        recorded_cleanup(Some(7), |_| Err::<bool, _>("encoding")),
        Err("encoding")
    );
    assert_eq!(
        recorded_cleanup(None::<u8>, |_| -> Result<bool, &str> {
            panic!("a missing record has nothing to compare")
        }),
        Ok(None)
    );
}

#[test]
fn a_confirmation_reports_custody_before_cleanup() {
    use cma_core_store::create_rollback::terminal_custody::{
        settled_confirmation, SettledConfirmation::*,
    };

    let cleanup_refuses = || Err("cleanup");
    assert_eq!(
        settled_confirmation(Some(7), |_| Ok(true), || Ok::<_, &str>(())),
        Confirmed
    );
    assert_eq!(
        settled_confirmation(Some(7), |_| Ok(true), cleanup_refuses),
        Failed("cleanup")
    );
    assert_eq!(
        settled_confirmation(Some(7), |_| Ok(false), cleanup_refuses),
        WrongCustody
    );
    assert_eq!(
        settled_confirmation(Some(7), |_| Err("fence"), cleanup_refuses),
        Failed("fence")
    );
    assert_eq!(
        settled_confirmation(None::<u8>, |_| Ok(true), cleanup_refuses),
        WrongCustody
    );
}

#[test]
fn a_replay_needs_a_matching_row_and_its_confirmation() {
    use cma_core_store::create_rollback::terminal_custody::settled_replay;

    assert_eq!(settled_replay(Some(7), |_| Ok::<_, &str>(())), Ok(true));
    assert_eq!(settled_replay(Some(7), |_| Err("refused")), Err("refused"));
    assert_eq!(settled_replay(None::<u8>, |_| Err("refused")), Ok(false));
}

#[tokio::test]
async fn an_unread_parent_settles_nothing() {
    use mongodb::options::{ClientOptions, ServerAddress};

    let options = ClientOptions::builder()
        .hosts(vec![ServerAddress::Tcp {
            host: "127.0.0.1".into(),
            port: Some(1),
        }])
        .server_selection_timeout(std::time::Duration::from_millis(20))
        .build();
    let client = mongodb::Client::with_options(options).unwrap();
    let store = cma_core_store::CoreStore::new(client.database("settled_create_fixture"));
    let mut session = client.start_session().await.unwrap();
    let decoder = RollbackRecordDecoder {
        require_schema: |_| panic!("no row was read"),
        read_lease: |_| panic!("no row was read"),
    };
    let read = store
        .read_settled_create_rollback(
            &mut session,
            &layer2_core::SandboxId("sbx-fixture".into()),
            &lease(),
            &doc! {},
            None,
            decoder,
        )
        .await;
    assert!(matches!(read, Err(SandboxStoreError::Unavailable(_))));
}
