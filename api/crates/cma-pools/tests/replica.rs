use std::{net::IpAddr, time::Duration};

use cma_pools::{
    clear_pool_lease_and_advance_fence, insert_pool_admin_receipt, install_monotonic_pool_lease,
    pool_admin_receipt_id, renew_pool_lease_in_place, settle_pool_admin_receipt,
    warm_pool::{
        PoolOpKind, PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    },
    AdminOpSettlementKey, AdminSettledOutcome, PoolAdminReceiptInput, PoolClaimDetachError,
    PoolLeaseCasOutcome, PoolLeaseFenceReadback, PoolLeaseReadback, PoolLeaseTarget,
    PoolLeaseUpdate, PoolOpLeaseFieldError, PoolsStore, SelectedLaneKey,
};
use mongodb::{
    bson::{doc, oid::ObjectId, Bson, Document},
    options::{ClientOptions, ServerAddress},
    Client, ClientSession, Collection, Database,
};

async fn replica_database(collections: &[&str]) -> (Client, Database) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set URI");
    let mut options = ClientOptions::parse(uri).await.expect("parse fixture URI");
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(options.repl_set_name.is_some());
    assert!(
        matches!(options.hosts.as_slice(), [ServerAddress::Tcp { host, .. }]
        if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()))
    );
    options.server_selection_timeout = Some(Duration::from_secs(5));
    let client = Client::with_options(options).unwrap();
    let db = client.database(&format!("pools_test_{}", ObjectId::new().to_hex()));
    for name in collections {
        db.create_collection(*name).await.unwrap();
    }
    (client, db)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn canary_grant_slot_read_uses_the_caller_session_and_exact_lane() {
    use cma_pools::{read_canary_grant_slot, CanaryLane, CanarySlotReadError};
    use mongodb::bson::{self, DateTime};

    let (client, db) = replica_database(&["sandbox_admissions"]).await;
    let admissions = db.collection::<Document>("sandbox_admissions");
    let mut session = client.start_session().await.unwrap();
    let grant = doc! {
        "id": "agent-grant",
        "revision": 7_i64,
        "release_key": "agent-release",
        "manifest_digest": "manifest",
        "descriptor_sha256": "descriptor",
        "consent_sha256": "consent",
        "expires_at": DateTime::from_millis(80),
        "policy_revision": 2_i64,
        "state": { "kind": "consumed", "operation_id": "op-a" },
    };
    assert_eq!(CanaryLane::Agent.path(), "runtime_canary_slots.agent");
    assert_eq!(
        CanaryLane::DebianDesktop.path(),
        "runtime_canary_slots.debian_desktop"
    );
    assert_eq!(
        bson::serialize_to_bson(&CanaryLane::DebianDesktop).unwrap(),
        Bson::String("debian_desktop".into())
    );

    admissions
        .insert_many([
            doc! { "_id": "no_namespace" },
            doc! { "_id": "wrong_namespace", "runtime_canary_slots": ["not a document"] },
            doc! { "_id": "wrong_grant", "runtime_canary_slots": { "agent": "not a grant" } },
            doc! { "_id": "other", "runtime_canary_slots": { "agent": grant.clone() } },
        ])
        .await
        .unwrap();
    for owner in ["missing", "no_namespace"] {
        assert!(
            read_canary_grant_slot(&admissions, owner, CanaryLane::Agent, &mut session)
                .await
                .unwrap()
                .is_none()
        );
    }
    for owner in ["wrong_namespace", "wrong_grant"] {
        assert!(matches!(
            read_canary_grant_slot(&admissions, owner, CanaryLane::Agent, &mut session).await,
            Err(CanarySlotReadError::Invalid),
        ));
    }

    session.start_transaction().await.unwrap();
    admissions
        .insert_one(doc! { "_id": "owner", "runtime_canary_slots": { "agent": grant.clone() } })
        .session(&mut session)
        .await
        .unwrap();
    let record = read_canary_grant_slot(&admissions, "owner", CanaryLane::Agent, &mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bson::serialize_to_document(&record).unwrap(), grant);
    assert!(read_canary_grant_slot(
        &admissions,
        "owner",
        CanaryLane::DebianDesktop,
        &mut session
    )
    .await
    .unwrap()
    .is_none());
    session.abort_transaction().await.unwrap();
    assert!(
        read_canary_grant_slot(&admissions, "owner", CanaryLane::Agent, &mut session)
            .await
            .unwrap()
            .is_none()
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn canary_grant_slot_write_fences_authority_and_database_time() {
    use cma_pools::canary_grant::CanaryGrantState;
    use cma_pools::{
        read_canary_grant_slot, replace_canary_grant_slot, CanaryGrantSlot, CanaryLane,
        CanarySlotWriteError,
    };
    use mongodb::bson::DateTime;

    let (client, db) = replica_database(&["sandbox_admissions"]).await;
    let admissions = db.collection::<Document>("sandbox_admissions");
    let mut session = client.start_session().await.unwrap();
    let lane = CanaryLane::Agent;
    let owner = "canary-owner";
    admissions.insert_one(doc! { "_id": owner }).await.unwrap();
    let first = CanaryGrantSlot {
        id: "first".into(),
        revision: 1,
        release_key: "release".into(),
        manifest_digest: "manifest".into(),
        descriptor_sha256: "descriptor".into(),
        consent_sha256: "consent".into(),
        expires_at: DateTime::from_millis(4_102_444_800_000),
        policy_revision: 1,
        state: CanaryGrantState::Issued,
    };
    let expired = CanaryGrantSlot {
        expires_at: DateTime::from_millis(0),
        ..first.clone()
    };
    assert!(matches!(
        replace_canary_grant_slot(&admissions, owner, lane, None, &expired, &mut session).await,
        Err(CanarySlotWriteError::Refused),
    ));
    replace_canary_grant_slot(&admissions, owner, lane, None, &first, &mut session)
        .await
        .unwrap();
    let next = CanaryGrantSlot {
        id: "second".into(),
        revision: 2,
        ..first.clone()
    };
    let revoked = CanaryGrantSlot {
        revision: 2,
        state: CanaryGrantState::Revoked,
        ..first.clone()
    };
    let consumed = CanaryGrantSlot {
        revision: 2,
        state: CanaryGrantState::Consumed {
            operation_id: "op".into(),
        },
        ..first.clone()
    };
    for expected in [None, Some(&first)] {
        assert!(matches!(
            replace_canary_grant_slot(&admissions, owner, lane, expected, &next, &mut session)
                .await,
            Err(CanarySlotWriteError::Refused),
        ));
    }
    let stale = CanaryGrantSlot {
        id: "different".into(),
        ..first.clone()
    };
    assert!(matches!(
        replace_canary_grant_slot(
            &admissions,
            owner,
            lane,
            Some(&stale),
            &revoked,
            &mut session
        )
        .await,
        Err(CanarySlotWriteError::Refused),
    ));

    session.start_transaction().await.unwrap();
    replace_canary_grant_slot(
        &admissions,
        owner,
        lane,
        Some(&first),
        &consumed,
        &mut session,
    )
    .await
    .unwrap();
    let in_transaction = read_canary_grant_slot(&admissions, owner, lane, &mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(in_transaction.revision, 2);
    assert_eq!(
        in_transaction.state,
        CanaryGrantState::Consumed {
            operation_id: "op".into()
        }
    );
    session.abort_transaction().await.unwrap();
    let after_abort = read_canary_grant_slot(&admissions, owner, lane, &mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_abort.revision, 1);
    assert_eq!(after_abort.state, CanaryGrantState::Issued);

    admissions
        .update_one(
            doc! { "_id": owner },
            doc! { "$set": { "runtime_canary_slots.agent.expires_at": expired.expires_at } },
        )
        .await
        .unwrap();
    assert!(matches!(
        replace_canary_grant_slot(
            &admissions,
            owner,
            lane,
            Some(&expired),
            &consumed,
            &mut session
        )
        .await,
        Err(CanarySlotWriteError::Refused),
    ));
    session.start_transaction().await.unwrap();
    replace_canary_grant_slot(
        &admissions,
        owner,
        lane,
        Some(&expired),
        &revoked,
        &mut session,
    )
    .await
    .unwrap();
    session.abort_transaction().await.unwrap();

    session.start_transaction().await.unwrap();
    replace_canary_grant_slot(
        &admissions,
        owner,
        lane,
        Some(&expired),
        &next,
        &mut session,
    )
    .await
    .unwrap();
    session.commit_transaction().await.unwrap();
    let after_commit = read_canary_grant_slot(&admissions, owner, lane, &mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_commit.id, "second");
    assert_eq!(after_commit.revision, 2);
    assert_eq!(after_commit.state, CanaryGrantState::Issued);
    assert!(
        read_canary_grant_slot(&admissions, owner, CanaryLane::DebianDesktop, &mut session)
            .await
            .unwrap()
            .is_none()
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn canary_policy_configuration_and_fence_preserve_the_named_record() {
    use cma_pools::{
        configure_canary_policy, fence_canary_policy, CanaryPolicyAuthority, CanaryPolicyKind,
        CanaryPolicyStoreError,
    };

    let (client, db) = replica_database(&["settings"]).await;
    let settings = cma_kit_mongo::majority_collection::<Document>(&db, "settings");
    let session_settings = db.collection::<Document>("settings");
    let catalog = "a".repeat(64);
    let scope = "b".repeat(64);
    let initial = CanaryPolicyAuthority {
        kind: CanaryPolicyKind::Fresh,
        schema_version: 3,
        revision: 0,
        catalog_sha256: &catalog,
        owner_scope_sha256: &scope,
    };
    let retained = CanaryPolicyAuthority {
        kind: CanaryPolicyKind::Retained,
        ..initial
    };
    assert_eq!(
        configure_canary_policy(&settings, &initial, true)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        configure_canary_policy(&settings, &retained, false)
            .await
            .unwrap(),
        1
    );
    assert!(matches!(
        configure_canary_policy(&settings, &initial, true).await,
        Err(CanaryPolicyStoreError::Refused),
    ));
    let filter = doc! { "_id": "runtime_canary_policy_v1" };
    assert_eq!(
        settings.find_one(filter.clone()).await.unwrap().unwrap(),
        doc! {
            "_id": "runtime_canary_policy_v1",
            "document_schema_version": 3_i64,
            "revision": 1_i64,
            "open": true,
            "catalog_sha256": &catalog,
            "owner_scope_sha256": &scope,
            "fence": 0_i64,
        },
    );

    let current = CanaryPolicyAuthority {
        revision: 1,
        ..initial
    };
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    for wrong in [
        CanaryPolicyAuthority {
            kind: CanaryPolicyKind::Retained,
            ..current
        },
        CanaryPolicyAuthority {
            schema_version: 4,
            ..current
        },
        CanaryPolicyAuthority {
            revision: 2,
            ..current
        },
        CanaryPolicyAuthority {
            catalog_sha256: &scope,
            ..current
        },
        CanaryPolicyAuthority {
            owner_scope_sha256: &catalog,
            ..current
        },
    ] {
        assert!(matches!(
            fence_canary_policy(&session_settings, &wrong, &mut session).await,
            Err(CanaryPolicyStoreError::Closed),
        ));
    }
    fence_canary_policy(&session_settings, &current, &mut session)
        .await
        .unwrap();
    let row = session_settings
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("fence").unwrap(), 1);
    session.abort_transaction().await.unwrap();
    let row = settings.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(row.get_i64("fence").unwrap(), 0);

    let changed = CanaryPolicyAuthority {
        catalog_sha256: &scope,
        ..current
    };
    assert_eq!(
        configure_canary_policy(&settings, &changed, false)
            .await
            .unwrap(),
        2
    );
    assert!(matches!(
        configure_canary_policy(&settings, &changed, true).await,
        Err(CanaryPolicyStoreError::Refused),
    ));
    let row = settings.find_one(filter).await.unwrap().unwrap();
    assert_eq!(row.get_i64("revision").unwrap(), 2);
    assert!(!row.get_bool("open").unwrap());
    assert_eq!(row.get_str("catalog_sha256").unwrap(), scope);
    assert_eq!(row.get_i64("fence").unwrap(), 0);
    let retained = settings
        .find_one(doc! { "_id": "retained_runtime_canary_policy_v1" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.get_i64("revision").unwrap(), 1);
    assert_eq!(retained.get_i64("fence").unwrap(), 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn canary_policy_fences_only_exact_scalar_authority() {
    use cma_pools::{
        configure_canary_policy, fence_canary_policy, CanaryPolicyAuthority, CanaryPolicyKind,
        CanaryPolicyStoreError,
    };

    let (client, db) = replica_database(&["settings"]).await;
    let settings = cma_kit_mongo::majority_collection::<Document>(&db, "settings");
    let session_settings = db.collection::<Document>("settings");
    let catalog = "a".repeat(64);
    let scope = "b".repeat(64);
    for (kind, id) in [
        (CanaryPolicyKind::Fresh, "runtime_canary_policy_v1"),
        (CanaryPolicyKind::Retained, "retained_runtime_canary_policy_v1"),
    ] {
        let expected = CanaryPolicyAuthority {
            kind, schema_version: 3, revision: 7,
            catalog_sha256: &catalog, owner_scope_sha256: &scope,
        };
        let filter = doc! { "_id": id };
        let good = doc! {
            "_id": id,
            "document_schema_version": 3_i32,
            "revision": 7_i32,
            "open": true,
            "catalog_sha256": &catalog,
            "owner_scope_sha256": &scope,
            "fence": 0_i64,
        };
        settings.insert_one(good.clone()).await.unwrap();
        for (field, value, configuration_cas) in [
            ("open", Bson::Array(vec![Bson::Boolean(true)]), false),
            ("catalog_sha256", Bson::Array(vec![Bson::String(catalog.clone())]), false),
            ("owner_scope_sha256", Bson::Array(vec![Bson::String(scope.clone())]), false),
            ("document_schema_version", Bson::Array(vec![Bson::Int32(3)]), true),
            ("document_schema_version", Bson::Double(3.0), true),
            ("revision", Bson::Array(vec![Bson::Int64(7)]), true),
            ("revision", Bson::Double(7.0), true),
        ] {
            let mut malformed = good.clone();
            malformed.insert(field, value);
            settings.replace_one(filter.clone(), malformed.clone()).await.unwrap();

            let mut session = client.start_session().await.unwrap();
            session.start_transaction().await.unwrap();
            assert!(matches!(
                fence_canary_policy(&session_settings, &expected, &mut session).await,
                Err(CanaryPolicyStoreError::Closed),
            ), "{id} {field}");
            session.commit_transaction().await.unwrap();
            if configuration_cas {
                assert!(matches!(
                    configure_canary_policy(&settings, &expected, false).await,
                    Err(CanaryPolicyStoreError::Refused),
                ), "{id} {field}");
            }
            assert_eq!(
                settings.find_one(filter.clone()).await.unwrap().unwrap(), malformed,
                "{id} {field}"
            );
        }
        settings.replace_one(filter.clone(), good).await.unwrap();
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        fence_canary_policy(&session_settings, &expected, &mut session).await.unwrap();
        session.commit_transaction().await.unwrap();
        assert_eq!(configure_canary_policy(&settings, &expected, false).await.unwrap(), 8);
        let row = settings.find_one(filter).await.unwrap().unwrap();
        assert_eq!(row.get_i64("fence").unwrap(), 1);
        assert_eq!(row.get_i64("revision").unwrap(), 8);
        assert!(!row.get_bool("open").unwrap());
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn prepared_target_snapshot_keeps_the_exact_document_and_session() {
    use cma_pools::{prepared_target_document_id, PreparedTargetSnapshot};

    let (client, db) = replica_database(&["native_prepared_sandboxes"]).await;
    let reservations = db.collection::<Document>("native_prepared_sandboxes");
    let plan = doc! { "runtime_image": "qualified-image", "replicas": 3_i32 };
    let agent = PreparedTargetSnapshot::new(WarmPoolLane::Agent, 3, &Some(&plan), 2).unwrap();
    let machine =
        PreparedTargetSnapshot::new(WarmPoolLane::Machine, 0, &None::<Document>, 2).unwrap();
    assert_eq!(prepared_target_document_id(WarmPoolLane::Agent), "target");
    assert_eq!(
        prepared_target_document_id(WarmPoolLane::Machine),
        "machine-target"
    );
    assert!(!agent.is_current(&reservations).await.unwrap());

    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    agent
        .write_in_session(&reservations, &mut session)
        .await
        .unwrap();
    let filter = doc! { "_id": "target" };
    let row = reservations
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row,
        doc! {
            "_id": "target", "fence": 1_i64, "kind": "target", "target": 3_i32,
            "plan": plan.clone(), "document_schema_version": 2_i64,
        }
    );
    session.abort_transaction().await.unwrap();
    assert!(!agent.is_current(&reservations).await.unwrap());

    session.start_transaction().await.unwrap();
    agent
        .write_in_session(&reservations, &mut session)
        .await
        .unwrap();
    machine
        .write_in_session(&reservations, &mut session)
        .await
        .unwrap();
    agent
        .write_in_session(&reservations, &mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    assert!(agent.is_current(&reservations).await.unwrap());
    assert!(machine.is_current(&reservations).await.unwrap());
    let agent_row = reservations
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent_row.get_i64("fence").unwrap(), 2);
    let mut changed_plan = agent_row.clone();
    changed_plan.insert(
        "plan",
        doc! { "runtime_image": "qualified-image", "replicas": 3.0_f64 },
    );
    reservations
        .replace_one(filter.clone(), changed_plan.clone())
        .await
        .unwrap();
    assert!(!agent.is_current(&reservations).await.unwrap());
    assert_eq!(
        reservations.find_one(filter.clone()).await.unwrap(),
        Some(changed_plan)
    );
    reservations.replace_one(filter, agent_row).await.unwrap();
    assert!(agent.is_current(&reservations).await.unwrap());
    let machine_row = reservations
        .find_one(doc! { "_id": "machine-target" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        machine_row,
        doc! {
            "_id": "machine-target", "fence": 1_i64, "kind": "target", "target": 0_i32,
            "plan": Bson::Null, "document_schema_version": 2_i64,
        }
    );
    let stale_schema =
        PreparedTargetSnapshot::new(WarmPoolLane::Agent, 3, &Some(&plan), 1).unwrap();
    let stale_target =
        PreparedTargetSnapshot::new(WarmPoolLane::Agent, 2, &Some(&plan), 2).unwrap();
    let stale_plan =
        PreparedTargetSnapshot::new(WarmPoolLane::Agent, 3, &None::<Document>, 2).unwrap();
    assert!(!stale_schema.is_current(&reservations).await.unwrap());
    assert!(!stale_target.is_current(&reservations).await.unwrap());
    assert!(!stale_plan.is_current(&reservations).await.unwrap());
    let target = reservations
        .find_one(doc! { "_id": "target" })
        .await
        .unwrap()
        .unwrap();
    let required = Bson::Document(plan.clone());
    assert_eq!(
        cma_pools::prepared_slot_target_capacity(WarmPoolLane::Agent, 2, &required, &target),
        Some(3),
    );
    assert_eq!(
        cma_pools::prepared_slot_target_capacity(WarmPoolLane::Machine, 2, &required, &target),
        None,
    );
    for (field, wrong) in [
        ("target", Bson::Int64(3)),
        ("kind", Bson::Array(vec![Bson::from("target")])),
        ("document_schema_version", Bson::Double(2.0)),
        ("plan", Bson::Array(vec![required.clone()])),
        ("plan", Bson::Document(doc! { "runtime_image": "qualified-image", "replicas": 3.0_f64 })),
    ] {
        let mut damaged = target.clone();
        damaged.insert(field, wrong);
        assert_eq!(
            cma_pools::prepared_slot_target_capacity(WarmPoolLane::Agent, 2, &required, &damaged),
            None,
            "{field}",
        );
    }
    let machine_filter = doc! { "_id": "machine-target" };
    let mut missing_plan = machine_row.clone();
    missing_plan.remove("plan");
    let mut array_target = machine_row.clone();
    array_target.insert("target", Bson::Array(vec![Bson::Int32(0)]));
    let mut double_schema = machine_row.clone();
    double_schema.insert("document_schema_version", Bson::Double(2.0));
    let mut array_kind = machine_row.clone();
    array_kind.insert("kind", Bson::Array(vec![Bson::String("target".into())]));
    let mut array_plan = machine_row.clone();
    array_plan.insert("plan", Bson::Array(vec![Bson::Null]));
    for malformed in [missing_plan, array_target, double_schema, array_kind, array_plan] {
        reservations.replace_one(machine_filter.clone(), malformed.clone()).await.unwrap();
        assert!(!machine.is_current(&reservations).await.unwrap());
        assert_eq!(reservations.find_one(machine_filter.clone()).await.unwrap(), Some(malformed));
    }
    reservations.replace_one(machine_filter, machine_row).await.unwrap();
    assert!(machine.is_current(&reservations).await.unwrap());

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn runtime_activity_fence_preserves_the_row_and_signed_counter_in_the_session() {
    use cma_pools::{fence_runtime_activity, RuntimeActivityFenceError};

    let (client, db) = replica_database(&["activity"]).await;
    let rows = db.collection::<Document>("activity");
    let field = "runtime_migration_admission_fence";
    rows.insert_many([
        doc! { "_id": "current", "revision": 7_i64, "last_seq": 19_i64 },
        doc! { "_id": "last", (field): i64::MAX - 1 },
        doc! { "_id": "negative", (field): -1_i64 },
        doc! { "_id": "short", (field): 2_i32 },
        doc! { "_id": "string", (field): "2" },
    ])
    .await
    .unwrap();
    let mut session = client.start_session().await.unwrap();
    for (id, revision, sequence) in [
        ("missing", None, None),
        ("current", Some(6), Some(19)),
        ("current", Some(7), Some(18)),
        ("current", Some(u64::MAX), None),
        ("current", None, Some(u64::MAX)),
        ("negative", None, None),
        ("short", None, None),
        ("string", None, None),
    ] {
        assert!(
            matches!(
                fence_runtime_activity(&rows, id, revision, sequence, &mut session).await,
                Err(RuntimeActivityFenceError::Invalid),
            ),
            "{id}, {revision:?}, {sequence:?}"
        );
    }
    session.start_transaction().await.unwrap();
    fence_runtime_activity(&rows, "current", Some(7), Some(19), &mut session)
        .await
        .unwrap();
    fence_runtime_activity(&rows, "current", Some(7), Some(19), &mut session)
        .await
        .unwrap();
    let filter = doc! { "_id": "current" };
    let inside = rows
        .find_one(filter.clone())
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inside.get_i64(field).unwrap(), 2);
    assert_eq!(inside.get_i64("revision").unwrap(), 7);
    assert_eq!(inside.get_i64("last_seq").unwrap(), 19);
    session.abort_transaction().await.unwrap();
    let outside = rows.find_one(filter).await.unwrap().unwrap();
    assert!(!outside.contains_key(field));

    session.start_transaction().await.unwrap();
    fence_runtime_activity(&rows, "last", None, None, &mut session)
        .await
        .unwrap();
    assert!(matches!(
        fence_runtime_activity(&rows, "last", None, None, &mut session).await,
        Err(RuntimeActivityFenceError::Invalid),
    ));
    session.commit_transaction().await.unwrap();
    let last = rows
        .find_one(doc! { "_id": "last" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(last.get_i64(field).unwrap(), i64::MAX);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn claim_lease_writes_and_detaches_share_the_callers_transaction() {
    let (client, db) = replica_database(&["pool_claim_leases", "warm_pool_targets_v2"]).await;
    let store = PoolsStore::new(db.clone());
    let leases = db.collection::<Document>("pool_claim_leases");
    let targets = db.collection::<Document>("warm_pool_targets_v2");
    targets
        .insert_one(doc! {
            "_id": "pool-a", "active_claims": 2_i64, "updated_at_ms": 10_i64,
        })
        .await
        .unwrap();

    let mut tx = client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    let first = doc! {"_id": "claim-a", "pool_id": "pool-a", "sandbox_id": "sandbox-a"};
    let second = doc! {"_id": "claim-b", "pool_id": "pool-a", "sandbox_id": "sandbox-b"};
    store
        .insert_native_claim_lease_in_session(first.clone(), &mut tx)
        .await
        .unwrap();
    client
        .bulk_write([store.insert_native_claim_lease_model(second.clone())])
        .session(&mut tx)
        .await
        .unwrap();
    client
        .bulk_write([store.delete_native_claim_lease_model("claim-b", "pool-other")])
        .session(&mut tx)
        .await
        .unwrap();
    assert_eq!(
        store
            .native_claim_lease_in_session("claim-a", &mut tx)
            .await
            .unwrap(),
        Some(first)
    );
    assert_eq!(
        store
            .native_claim_lease_in_session("claim-b", &mut tx)
            .await
            .unwrap(),
        Some(second)
    );
    assert!(!store
        .has_native_claim_lease_for_sandbox("sandbox-a")
        .await
        .unwrap());
    tx.commit_transaction().await.unwrap();
    assert!(store
        .has_native_claim_lease_for_sandbox("sandbox-a")
        .await
        .unwrap());
    assert!(!store
        .has_native_claim_lease_for_sandbox("sandbox-other")
        .await
        .unwrap());

    tx.start_transaction().await.unwrap();
    assert_eq!(
        store
            .detach_cleanup_claim_in_session(&mut tx, "claim-a", "pool-a", 21)
            .await
            .unwrap()
            .as_deref(),
        Some("pool-a"),
    );
    assert_eq!(
        store
            .detach_cleanup_claim_in_session(&mut tx, "claim-a", "pool-a", 22)
            .await
            .unwrap(),
        None
    );
    let read_target = doc! {"_id": "pool-a"};
    let row = targets
        .find_one(read_target.clone())
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("active_claims").unwrap(), 1);
    assert_eq!(row.get_i64("updated_at_ms").unwrap(), 10);
    assert_eq!(row.get_i64("last_detached_at_ms").unwrap(), 21);
    assert_eq!(
        store
            .detach_adopted_claim_in_session(&mut tx, "claim-b", "pool-a", 30)
            .await
            .unwrap()
            .as_deref(),
        Some("pool-a"),
    );
    tx.commit_transaction().await.unwrap();
    let row = targets
        .find_one(read_target.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("active_claims").unwrap(), 0);
    assert_eq!(row.get_i64("updated_at_ms").unwrap(), 30);
    assert_eq!(row.get_i64("last_detached_at_ms").unwrap(), 30);
    assert_eq!(leases.count_documents(doc! {}).await.unwrap(), 0);

    let orphan = doc! {"_id": "claim-c", "pool_id": "pool-a", "sandbox_id": "sandbox-c"};
    leases.insert_one(orphan.clone()).await.unwrap();
    tx.start_transaction().await.unwrap();
    assert!(matches!(
        store
            .detach_cleanup_claim_in_session(&mut tx, "claim-c", "pool-a", 40)
            .await,
        Err(PoolClaimDetachError::TargetUnmatched)
    ));
    assert_eq!(
        store
            .native_claim_lease_in_session("claim-c", &mut tx)
            .await
            .unwrap(),
        None
    );
    tx.abort_transaction().await.unwrap();
    assert_eq!(
        leases.find_one(doc! {"_id":"claim-c"}).await.unwrap(),
        Some(orphan)
    );
    assert_eq!(targets.find_one(read_target).await.unwrap(), Some(row));

    tx.start_transaction().await.unwrap();
    client
        .bulk_write([store.delete_native_claim_lease_model("claim-c", "pool-a")])
        .session(&mut tx)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    assert_eq!(leases.count_documents(doc! {}).await.unwrap(), 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn prepared_and_predecessor_leases_require_exact_stored_identity() {
    use cma_pools::{
        plan_predecessor_claim_lease, plan_prepared_pool_claim_lease,
        predecessor_retirement::PredecessorGuard,
    };

    let (client, db) = replica_database(&["pool_claim_leases"]).await;
    let store = PoolsStore::new(db.clone());
    let leases = db.collection::<Document>("pool_claim_leases");
    let prepared =
        plan_prepared_pool_claim_lease("claim", "pool", "sandbox", "provider", "operation", 1)
            .unwrap();
    let open = plan_predecessor_claim_lease(PredecessorGuard::Open, prepared.identity);
    let settled = plan_predecessor_claim_lease(PredecessorGuard::Settled, prepared.identity);
    let ended = plan_predecessor_claim_lease(PredecessorGuard::Ended, prepared.identity);
    let good = doc! {
        "_id": "claim", "pool_id": "pool", "sandbox_id": "sandbox",
        "owner_id": "__cma_system_warm_pool__", "claim_name": "provider",
        "op_id": "operation", "op_fence": 1_i64,
    };
    let mut tx = client.start_session().await.unwrap();
    for (field, stored, accepted) in [
        ("_id", Bson::from("other-claim"), false),
        ("pool_id", Bson::from("other-pool"), false),
        ("sandbox_id", Bson::from("other-sandbox"), false),
        ("owner_id", Bson::from("other-owner"), false),
        (
            "owner_id",
            Bson::Array(vec![Bson::from("__cma_system_warm_pool__")]),
            false,
        ),
        ("claim_name", Bson::from("other-provider"), false),
        ("op_id", Bson::from("other-operation"), false),
        ("op_fence", Bson::Int64(2), false),
        ("op_fence", Bson::Double(1.0), false),
        ("op_fence", Bson::Int32(1), true),
        ("op_fence", Bson::Int64(1), true),
    ] {
        tx.start_transaction().await.unwrap();
        let mut row = good.clone();
        row.insert(field, stored);
        leases.insert_one(row).session(&mut tx).await.unwrap();
        assert_eq!(
            store
                .has_prepared_claim_lease_in_session(&prepared, &mut tx)
                .await
                .unwrap(),
            accepted,
            "{field}"
        );
        assert_eq!(
            store
                .has_predecessor_claim_lease_in_session(&open, &mut tx)
                .await
                .unwrap(),
            accepted,
            "{field}"
        );
        assert_eq!(
            store
                .has_predecessor_claim_lease_in_session(&settled, &mut tx)
                .await
                .unwrap(),
            field != "_id"
        );
        assert!(!store
            .has_predecessor_claim_lease_in_session(&ended, &mut tx)
            .await
            .unwrap());
        tx.abort_transaction().await.unwrap();
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn cleanup_detach_refuses_the_lease_of_another_pool() {
    let (client, db) = replica_database(&["pool_claim_leases", "warm_pool_targets_v2"]).await;
    let store = PoolsStore::new(db.clone());
    let leases = db.collection::<Document>("pool_claim_leases");
    let targets = db.collection::<Document>("warm_pool_targets_v2");
    let pool_a = doc! { "_id": "pool-a", "active_claims": 1_i64 };
    let pool_b = doc! { "_id": "pool-b", "active_claims": 1_i64 };
    targets
        .insert_many([pool_a.clone(), pool_b.clone()])
        .await
        .unwrap();
    let mut tx = client.start_session().await.unwrap();
    for stored_pool in [
        Bson::from("pool-b"),
        Bson::Array(vec![Bson::from("pool-a")]),
    ] {
        let lease = doc! { "_id": "claim", "pool_id": stored_pool };
        leases
            .replace_one(doc! { "_id": "claim" }, lease.clone())
            .upsert(true)
            .await
            .unwrap();
        tx.start_transaction().await.unwrap();
        for refusal in [
            store
                .detach_cleanup_claim_in_session(&mut tx, "claim", "pool-a", 19)
                .await,
            store
                .detach_adopted_claim_in_session(&mut tx, "claim", "pool-a", 20)
                .await,
        ] {
            assert!(matches!(
                refusal,
                Err(PoolClaimDetachError::DifferentPool | PoolClaimDetachError::PoolIdType)
            ));
        }
        let deleted = client
            .bulk_write([store.delete_native_claim_lease_model("claim", "pool-a")])
            .session(&mut tx)
            .await
            .unwrap();
        assert_eq!(deleted.deleted_count, 0);
        assert_eq!(
            leases
                .find_one(doc! { "_id": "claim" })
                .session(&mut tx)
                .await
                .unwrap(),
            Some(lease)
        );
        assert_eq!(
            targets
                .find_one(doc! { "_id": "pool-a" })
                .session(&mut tx)
                .await
                .unwrap(),
            Some(pool_a.clone())
        );
        assert_eq!(
            targets
                .find_one(doc! { "_id": "pool-b" })
                .session(&mut tx)
                .await
                .unwrap(),
            Some(pool_b.clone())
        );
        tx.abort_transaction().await.unwrap();
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn selection_snapshot_and_fences_keep_the_exact_lane_and_target() {
    let (client, db) = replica_database(&["lane_releases", "warm_pool_targets_v2"]).await;
    let store = PoolsStore::new(db.clone());
    let lanes = db.collection::<Document>("lane_releases");
    let targets = db.collection::<Document>("warm_pool_targets_v2");
    let agent = doc! {
        "_id": "agent", "release_seq": 4_i64, "active_default_pool_id": "pool-a",
        "active_image": "runtime-a", "prepared_fence": 0_i64,
    };
    lanes
        .insert_many([
            agent.clone(),
            doc! {"_id": "machine"},
            doc! {"_id": "unrecognized"},
        ])
        .await
        .unwrap();
    let pool = doc! {
        "_id": "pool-a", "lane_machine": false, "release_seq": 4_i64,
        "status": "active", "target_replicas": 3_i64,
    };
    targets.insert_many([
        pool.clone(),
        doc! {"_id":"pool-b", "lane_machine":false, "release_seq":4_i64, "status":"active"},
        doc! {"_id":"pool-old", "lane_machine":false, "release_seq":3_i64, "status":"draining"},
        doc! {"_id":"pool-machine", "lane_machine":true, "release_seq":8_i64, "status":"preparing"},
        doc! {"_id":"pool-retired", "lane_machine":false, "release_seq":8_i64, "status":"retired"},
    ]).await.unwrap();
    assert_eq!(
        store.native_lane(WarmPoolLane::Agent).await.unwrap(),
        Some(agent)
    );

    let mut expected = store
        .native_selected_lane(WarmPoolLane::Agent, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        expected.remove("selected"),
        Some(Bson::Array(vec![Bson::Document(pool.clone())]))
    );
    assert_eq!(expected.get_i64("release_seq").unwrap(), 4);
    let current = SelectedLaneKey {
        lane: WarmPoolLane::Agent,
        release_seq: 4,
        pool_id: "pool-a",
        image: "runtime-a",
    };
    let mut tx = client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    assert_eq!(
        store
            .native_selected_lane(WarmPoolLane::Agent, Some(&mut tx))
            .await
            .unwrap()
            .unwrap()
            .get_array("selected")
            .unwrap()
            .as_slice(),
        &[Bson::Document(pool)],
    );
    for stale in [
        SelectedLaneKey {
            release_seq: 3,
            ..current
        },
        SelectedLaneKey {
            pool_id: "pool-b",
            ..current
        },
        SelectedLaneKey {
            image: "runtime-b",
            ..current
        },
        SelectedLaneKey {
            lane: WarmPoolLane::Machine,
            ..current
        },
    ] {
        assert!(!store
            .native_selection_is_current(&mut tx, stale)
            .await
            .unwrap());
        assert!(!store.fence_native_selection(&mut tx, stale).await.unwrap());
    }
    assert!(store
        .native_selection_is_current(&mut tx, current)
        .await
        .unwrap());
    assert!(store
        .fence_native_selection(&mut tx, current)
        .await
        .unwrap());
    let target = WarmPoolTarget {
        pool_id: "pool-a".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::LaneDefault,
        status: WarmPoolStatus::Active,
        isolation_profile_sha256: "a".repeat(64),
        target_replicas: 3,
        operator_replicas: Some(3),
        active_claims: 0,
        release_seq: 4,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    assert!(!store
        .fence_native_lane_activation(&mut tx, &target, Some(false))
        .await
        .unwrap());
    assert!(store
        .fence_native_lane_activation(&mut tx, &target, Some(true))
        .await
        .unwrap());
    lanes
        .update_one(
            doc! {"_id": "agent"},
            doc! {"$set": {"candidate": {"pool_id": "pool-a"}}},
        )
        .session(&mut tx)
        .await
        .unwrap();
    assert!(!store
        .fence_native_lane_activation(&mut tx, &target, Some(true))
        .await
        .unwrap());
    tx.commit_transaction().await.unwrap();
    assert_eq!(
        store
            .native_lane(WarmPoolLane::Agent)
            .await
            .unwrap()
            .unwrap()
            .get_i64("prepared_fence")
            .unwrap(),
        2
    );

    let mut snapshot = client.start_session().snapshot(true).await.unwrap();
    let mut lane_cursor = store.native_lanes_in_snapshot(&mut snapshot).await.unwrap();
    let mut lane_ids = Vec::new();
    while let Some(row) = lane_cursor.next(&mut snapshot).await.transpose().unwrap() {
        lane_ids.push(row.get_str("_id").unwrap().to_owned());
    }
    lane_ids.sort();
    assert_eq!(lane_ids, ["agent", "machine"]);
    targets
        .update_one(doc! {"_id":"pool-a"}, doc! {"$set": {"status": "retired"}})
        .await
        .unwrap();
    let mut target_cursor = store
        .native_targets_in_snapshot(&mut snapshot)
        .await
        .unwrap();
    let mut target_ids = Vec::new();
    while let Some(row) = target_cursor.next(&mut snapshot).await.transpose().unwrap() {
        target_ids.push(row.get_str("_id").unwrap().to_owned());
    }
    assert_eq!(target_ids, ["pool-a", "pool-b", "pool-old", "pool-machine"]);
    db.drop().await.unwrap();
}

#[derive(Debug, thiserror::Error)]
enum LeaseError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid fence field {0}")]
    Field(&'static str),
}

impl From<PoolOpLeaseFieldError> for LeaseError {
    fn from(error: PoolOpLeaseFieldError) -> Self {
        Self::Field(error.0)
    }
}

fn lease_filter(
    pool_id: &str,
    fence: Option<u64>,
    status: &str,
    mut predicate: Document,
) -> Result<Document, LeaseError> {
    predicate.insert("_id", pool_id);
    predicate.insert("status", status);
    match fence {
        Some(fence) => predicate.insert("op_lease.op_fence", i64::try_from(fence).unwrap()),
        None => predicate.insert("op_lease", Bson::Null),
    };
    Ok(predicate)
}

fn read_held_fence<'a>(
    targets: &'a Collection<Document>,
    session: &'a mut ClientSession,
    pool_id: &'a str,
    expected: u64,
) -> PoolLeaseReadback<'a, LeaseError> {
    Box::pin(async move {
        let row = targets
            .find_one(doc! {"_id": pool_id})
            .session(session)
            .await?
            .unwrap();
        let actual = row
            .get_document("op_lease")
            .unwrap()
            .get_i64("op_fence")
            .unwrap();
        if u64::try_from(actual).unwrap() == expected {
            Ok(PoolLeaseFenceReadback::Current)
        } else {
            Ok(PoolLeaseFenceReadback::StaleFence)
        }
    })
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn lease_cas_and_renewal_preserve_fence_revision_and_readback() {
    let (client, db) = replica_database(&["warm_pool_targets_v2"]).await;
    let targets = db.collection::<Document>("warm_pool_targets_v2");
    let filter = doc! {"_id": "pool-a"};
    targets
        .insert_one(doc! {
            "_id": "pool-a", "status": "active", "op_lease": Bson::Null, "revision": 9_i64,
        })
        .await
        .unwrap();
    let mut tx = client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    let first = PoolLeaseTarget {
        pool_id: "pool-a",
        status: WarmPoolStatus::Active,
        revision: 9,
        last_op_fence: 0,
        held_fence: None,
    };
    let lease = PoolOpLease::successor(
        None,
        "op-a".into(),
        PoolOpKind::ResizePool,
        "member-a".into(),
        20,
    )
    .unwrap();
    let (outcome, mut lease) = install_monotonic_pool_lease(
        &targets,
        &mut tx,
        first,
        lease,
        PoolLeaseUpdate {
            fields: doc! {"reason": "installed"},
            bump_revision: true,
        },
        lease_filter,
        read_held_fence,
    )
    .await
    .unwrap();
    assert_eq!(outcome, PoolLeaseCasOutcome::Applied { fence: 1 });
    assert_eq!(lease.op_fence, 1);
    assert_eq!(
        targets
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap()
            .get("op_lease"),
        Some(&Bson::Null)
    );

    let held = PoolLeaseTarget {
        revision: 10,
        last_op_fence: 1,
        held_fence: Some(1),
        ..first
    };
    lease.lease_until_ms = 5_100;
    assert!(
        renew_pool_lease_in_place(&targets, &mut tx, held, &lease, 100, lease_filter)
            .await
            .unwrap()
    );
    lease.owner_member = "member-b".into();
    assert!(
        !renew_pool_lease_in_place(&targets, &mut tx, held, &lease, 101, lease_filter)
            .await
            .unwrap()
    );
    let row = targets
        .find_one(filter.clone())
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("revision").unwrap(), 10);
    assert_eq!(row.get_i64("last_op_fence").unwrap(), 1);
    assert_eq!(row.get_i64("updated_at_ms").unwrap(), 100);
    assert_eq!(row.get_str("reason").unwrap(), "installed");
    let stored = row.get_document("op_lease").unwrap();
    assert_eq!(stored.get_i64("lease_until_ms").unwrap(), 5_100);
    assert_eq!(stored.get_i64("op_fence").unwrap(), 1);

    targets
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_lease.op_fence": 6_i64, "last_op_fence": 6_i64}},
        )
        .session(&mut tx)
        .await
        .unwrap();
    assert_eq!(
        clear_pool_lease_and_advance_fence(
            &targets,
            &mut tx,
            held,
            PoolLeaseUpdate {
                fields: doc! {"reason": "wrong"},
                bump_revision: true
            },
            lease_filter,
            read_held_fence,
        )
        .await
        .unwrap(),
        PoolLeaseCasOutcome::StaleFence,
    );
    let latest = PoolLeaseTarget {
        last_op_fence: 6,
        held_fence: Some(6),
        ..held
    };
    assert_eq!(
        clear_pool_lease_and_advance_fence(
            &targets,
            &mut tx,
            latest,
            PoolLeaseUpdate {
                fields: doc! {"reason": "cleared"},
                bump_revision: false
            },
            lease_filter,
            read_held_fence,
        )
        .await
        .unwrap(),
        PoolLeaseCasOutcome::Applied { fence: 7 },
    );
    tx.commit_transaction().await.unwrap();
    let row = targets.find_one(filter).await.unwrap().unwrap();
    assert_eq!(row.get_i64("revision").unwrap(), 10);
    assert_eq!(row.get_i64("last_op_fence").unwrap(), 7);
    assert_eq!(row.get_str("reason").unwrap(), "cleared");
    assert_eq!(row.get("op_lease"), Some(&Bson::Null));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn admin_receipt_commits_once_under_the_exact_scoped_key() {
    let (client, db) = replica_database(&["operation_claims"]).await;
    let claims = db.collection::<Document>("operation_claims");
    let mut tx = client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    let key = AdminOpSettlementKey {
        subject: "operator-a".into(),
        route: "resize".into(),
        idempotency_key: "request-a".into(),
        status_code: 202,
    };
    let id = pool_admin_receipt_id("operator-a", "resize", "request-a");
    assert_eq!(id.get_str("subject").unwrap(), "operator-a");
    assert_eq!(id.get_str("operation").unwrap(), "resize");
    assert_ne!(
        id,
        pool_admin_receipt_id("operator-b", "resize", "request-a")
    );
    assert_ne!(
        id,
        pool_admin_receipt_id("operator-a", "remove", "request-a")
    );
    assert_ne!(
        id,
        pool_admin_receipt_id("operator-a", "resize", "request-b")
    );
    let input = PoolAdminReceiptInput {
        id: &id,
        schema_version: 1,
        op_id: "op-a",
        fingerprint: &[7; 32],
        payload_digest: "digest",
        pool_id: "pool-a",
        now_ms: 80,
    };
    insert_pool_admin_receipt(&claims, &mut tx, input, None)
        .await
        .unwrap();
    assert_eq!(claims.count_documents(doc! {}).await.unwrap(), 0);
    let filter = doc! {"_id": id};
    let accepted = claims
        .find_one(filter.clone())
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(accepted.get_str("admin_state").unwrap(), "accepted");
    assert_eq!(accepted.get("outcome"), Some(&Bson::Null));
    let outcome = AdminSettledOutcome {
        pool_id: "pool-a".into(),
        status_code: 202,
        status: WarmPoolStatus::Active,
        target_replicas: 3,
        settled_at_ms: 90,
    };
    let another_route = AdminOpSettlementKey {
        route: "remove".into(),
        ..key.clone()
    };
    settle_pool_admin_receipt(&claims, &mut tx, &another_route, &outcome, 90, None)
        .await
        .unwrap();
    assert_eq!(
        claims
            .find_one(filter.clone())
            .session(&mut tx)
            .await
            .unwrap(),
        Some(accepted)
    );
    settle_pool_admin_receipt(&claims, &mut tx, &key, &outcome, 90, Some("op-b"))
        .await
        .unwrap();
    let later = AdminSettledOutcome {
        target_replicas: 5,
        settled_at_ms: 200,
        ..outcome
    };
    settle_pool_admin_receipt(&claims, &mut tx, &key, &later, 200, Some("op-c"))
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    let settled = claims.find_one(filter).await.unwrap().unwrap();
    assert_eq!(settled.get_str("admin_state").unwrap(), "settled");
    assert_eq!(settled.get_str("superseded_by").unwrap(), "op-b");
    assert_eq!(
        settled
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        86_400_090
    );
    assert_eq!(
        settled.get_binary_generic("outcome").unwrap().as_slice(),
        br#"{"pool_id":"pool-a","status_code":202,"status":"active","target_replicas":3,"settled_at_ms":90}"#,
    );
    assert_eq!(claims.count_documents(doc! {}).await.unwrap(), 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn operator_lane_publication_is_fenced_and_rolls_back_with_the_session() {
    use cma_pools::{publish_operator_lane, read_operator_lane, PoolOperatorLaneError};

    let (client, db) = replica_database(&["lane_releases"]).await;
    let lanes = db.collection::<Document>("lane_releases");
    let old = doc! {
        "_id": "agent", "status": "active", "shard_id": 157_i64,
        "release_seq": 4_i64, "active_default_pool_id": "old-pool",
        "active_image": "runtime-a", "active_operator_replicas": 3_i64,
        "candidate": {
            "pool_id": "candidate-pool", "release_seq": 8_i64,
            "target_image": "runtime-b", "registered_at_ms": 100_i64,
            "deadline_at_ms": 200_i64,
        },
        "prepared_fence": 7_i64,
    };
    lanes.insert_one(old.clone()).await.unwrap();
    let mut tx = client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    assert!(read_operator_lane(&lanes, &mut tx, WarmPoolLane::Machine)
        .await
        .unwrap()
        .is_none());
    let observed = read_operator_lane(&lanes, &mut tx, WarmPoolLane::Agent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.release_seq, 4);
    assert_eq!(observed.active_default_pool_id.as_deref(), Some("old-pool"));
    let published =
        publish_operator_lane(&lanes, &mut tx, &observed, "new-pool", "runtime-a", 5, 130)
            .await
            .unwrap();
    assert_eq!(published.release_seq, 9);
    assert_eq!(published.drain_candidate, Some("candidate-pool"));
    assert!(matches!(
        publish_operator_lane(
            &lanes,
            &mut tx,
            &observed,
            "another-pool",
            "runtime-a",
            6,
            131
        )
        .await,
        Err(PoolOperatorLaneError::Superseded),
    ));
    let filter = doc! {"_id": "agent"};
    let row = lanes
        .find_one(filter.clone())
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("active_default_pool_id").unwrap(), "new-pool");
    assert_eq!(row.get_str("active_image").unwrap(), "runtime-a");
    assert_eq!(row.get_i64("active_operator_replicas").unwrap(), 5);
    assert_eq!(row.get_i64("release_seq").unwrap(), 9);
    assert_eq!(row.get_i64("prepared_fence").unwrap(), 7);
    assert_eq!(row.get_i64("updated_at_ms").unwrap(), 130);
    assert_eq!(row.get("candidate"), Some(&Bson::Null));
    tx.abort_transaction().await.unwrap();
    assert_eq!(lanes.find_one(filter.clone()).await.unwrap(), Some(old));

    tx.start_transaction().await.unwrap();
    let published = publish_operator_lane(
        &lanes,
        &mut tx,
        &observed,
        "candidate-pool",
        "runtime-b",
        5,
        132,
    )
    .await
    .unwrap();
    assert_eq!(published.release_seq, 9);
    assert_eq!(published.drain_candidate, None);
    tx.commit_transaction().await.unwrap();
    let row = lanes.find_one(filter).await.unwrap().unwrap();
    assert_eq!(
        row.get_str("active_default_pool_id").unwrap(),
        "candidate-pool"
    );
    assert_eq!(row.get_str("active_image").unwrap(), "runtime-b");
    assert_eq!(row.get_i64("release_seq").unwrap(), 9);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn lane_bootstrap_preserves_the_stored_pointer_and_the_read_order() {
    use cma_pools::{bootstrap_native_lane_releases, PoolLaneBootstrapError};

    let (_, db) = replica_database(&["lane_releases"]).await;
    let lanes = cma_kit_mongo::majority_collection::<Document>(&db, "lane_releases");
    let corrupt_agent = doc! {"_id": "agent", "status": "retired"};
    lanes.insert_one(corrupt_agent.clone()).await.unwrap();
    assert!(matches!(
        bootstrap_native_lane_releases(&lanes, Some("runtime-agent"), Some("runtime-machine"), 150)
            .await,
        Err(PoolLaneBootstrapError::Invalid("lane_release.status")),
    ));
    assert_eq!(
        lanes.find_one(doc! {"_id": "agent"}).await.unwrap(),
        Some(corrupt_agent)
    );
    assert_eq!(lanes.find_one(doc! {"_id": "machine"}).await.unwrap(), None);
    lanes.delete_one(doc! {"_id": "agent"}).await.unwrap();

    let empty = bootstrap_native_lane_releases(
        &lanes,
        Some("runtime-agent"),
        Some(" runtime-machine "),
        160,
    )
    .await
    .unwrap();
    assert_eq!(empty.len(), 2);
    assert_eq!(empty[0].release.lane, WarmPoolLane::Agent);
    assert_eq!(
        empty[0].release.active_image.as_deref(),
        Some("runtime-agent")
    );
    assert_eq!(empty[1].release.lane, WarmPoolLane::Machine);
    assert_eq!(
        empty[1].release.active_image.as_deref(),
        Some(" runtime-machine ")
    );
    lanes.delete_many(doc! {}).await.unwrap();

    let retained = doc! {
        "_id": "machine", "status": "active", "shard_id": 900_i64, "release_seq": 14_i64,
        "active_image": "runtime-old", "active_default_pool_id": "pool-machine",
        "active_operator_replicas": 4_i64, "updated_at_ms": 120_i64, "foreign_field": "retained",
    };
    lanes.insert_one(retained.clone()).await.unwrap();
    let first = bootstrap_native_lane_releases(&lanes, Some(" \t"), Some("runtime-new"), 170)
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].release.lane, WarmPoolLane::Agent);
    assert_eq!(first[0].release.active_image, None);
    assert_eq!(first[0].release.release_seq, 0);
    assert_eq!(first[0].updated_at_ms, 170);
    assert_eq!(first[1].release.lane, WarmPoolLane::Machine);
    assert_eq!(
        first[1].release.active_image.as_deref(),
        Some("runtime-old")
    );
    assert_eq!(
        first[1].release.active_default_pool_id.as_deref(),
        Some("pool-machine")
    );
    assert_eq!(first[1].release.active_operator_replicas, Some(4));
    assert_eq!(first[1].release.release_seq, 14);
    assert_eq!(first[1].updated_at_ms, 120);
    assert_eq!(
        bootstrap_native_lane_releases(&lanes, Some("runtime-agent"), None, 180)
            .await
            .unwrap(),
        first,
    );
    assert_eq!(
        lanes.find_one(doc! {"_id": "machine"}).await.unwrap(),
        Some(retained)
    );
    assert_eq!(lanes.count_documents(doc! {}).await.unwrap(), 2);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn lane_retarget_writes_only_the_selected_active_default() {
    use cma_pools::retarget_native_lane_default;

    let (client, db) = replica_database(&["lane_releases", "targets"]).await;
    let lanes = cma_kit_mongo::majority_collection::<Document>(&db, "lane_releases");
    let targets = cma_kit_mongo::majority_collection::<Document>(&db, "targets");
    lanes
        .insert_one(doc! {
            "_id": "agent", "status": "active", "shard_id": 157_i64, "release_seq": 4_i64,
            "active_default_pool_id": "pool-current", "active_operator_replicas": 0_i64,
        })
        .await
        .unwrap();
    let mut previous = doc! {
        "_id": "pool-current", "status": "preparing", "target_replicas": 3_i64,
        "revision": 11_i64, "updated_at_ms": 120_i64, "unrelated": "keep",
    };
    let stale = doc! {
        "_id": "pool-stale", "status": "active", "target_replicas": 7_i64,
        "revision": 31_i64, "updated_at_ms": 116_i64,
    };
    targets.insert_one(previous.clone()).await.unwrap();
    targets.insert_one(stale.clone()).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    assert!(!retarget_native_lane_default(
        &lanes,
        &targets,
        &mut session,
        WarmPoolLane::Agent,
        "pool-current",
        0,
        170,
    )
    .await
    .unwrap());
    session.commit_transaction().await.unwrap();
    assert_eq!(
        targets
            .find_one(doc! {"_id": "pool-current"})
            .await
            .unwrap(),
        Some(previous.clone())
    );

    let current_filter = doc! { "_id": "pool-current" };
    let mut array_status = previous.clone();
    array_status.insert("status", Bson::Array(vec![Bson::String("active".into())]));
    targets.replace_one(current_filter.clone(), array_status.clone()).await.unwrap();
    session.start_transaction().await.unwrap();
    assert!(!retarget_native_lane_default(
        &lanes, &targets, &mut session, WarmPoolLane::Agent, "pool-current", 0, 170,
    ).await.unwrap());
    session.commit_transaction().await.unwrap();
    assert_eq!(targets.find_one(current_filter).await.unwrap(), Some(array_status));

    targets
        .update_one(
            doc! {"_id": "pool-current"},
            doc! {"$set": {"status": "active"}},
        )
        .await
        .unwrap();
    previous.insert("status", "active");
    session.start_transaction().await.unwrap();
    assert!(!retarget_native_lane_default(
        &lanes,
        &targets,
        &mut session,
        WarmPoolLane::Machine,
        "pool-current",
        0,
        170,
    )
    .await
    .unwrap());
    assert!(!retarget_native_lane_default(
        &lanes,
        &targets,
        &mut session,
        WarmPoolLane::Agent,
        "pool-stale",
        0,
        170,
    )
    .await
    .unwrap());
    assert!(!retarget_native_lane_default(
        &lanes,
        &targets,
        &mut session,
        WarmPoolLane::Agent,
        "pool-current",
        1,
        170,
    )
    .await
    .unwrap());
    assert!(retarget_native_lane_default(
        &lanes,
        &targets,
        &mut session,
        WarmPoolLane::Agent,
        "pool-current",
        0,
        170,
    )
    .await
    .unwrap());
    let mut expected = previous.clone();
    expected.insert("target_replicas", 0_i64);
    expected.insert("revision", 12_i64);
    expected.insert("updated_at_ms", 170_i64);
    assert_eq!(
        targets
            .find_one(doc! {"_id": "pool-current"})
            .session(&mut session)
            .await
            .unwrap(),
        Some(expected.clone()),
    );
    session.abort_transaction().await.unwrap();
    assert_eq!(
        targets
            .find_one(doc! {"_id": "pool-current"})
            .await
            .unwrap(),
        Some(previous)
    );

    session.start_transaction().await.unwrap();
    assert!(retarget_native_lane_default(
        &lanes,
        &targets,
        &mut session,
        WarmPoolLane::Agent,
        "pool-current",
        0,
        170,
    )
    .await
    .unwrap());
    session.commit_transaction().await.unwrap();
    assert_eq!(
        targets
            .find_one(doc! {"_id": "pool-current"})
            .await
            .unwrap(),
        Some(expected)
    );
    assert_eq!(
        targets.find_one(doc! {"_id": "pool-stale"}).await.unwrap(),
        Some(stale)
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn lane_candidate_withdrawal_and_drain_share_the_caller_session() {
    use std::{future::Future, pin::Pin};

    use cma_pools::{
        encode_pool_lane_release, withdraw_native_lane_candidate,
        warm_pool::{pool_shard_id, LaneRelease},
        LaneReleaseDoc, PoolCandidateWithdrawal, PoolLaneWithdrawalError,
    };

    fn refused<'a>(
        _: &'a Collection<Document>,
        _: &'a mut ClientSession,
        lane: &'a str,
        fence: u64,
        mutation: Document,
    ) -> Pin<Box<dyn Future<Output = Result<(), &'static str>> + Send + 'a>> {
        assert_eq!(lane, "agent");
        assert_eq!(fence, 7);
        assert_eq!(mutation, doc! {"$set": {"candidate": Bson::Null, "updated_at_ms": 170_i64}});
        Box::pin(async { Err("stale fence") })
    }

    let (client, db) = replica_database(&["lanes", "targets"]).await;
    let lanes = db.collection::<Document>("lanes");
    let targets = db.collection::<Document>("targets");
    let (release, _) = LaneRelease::bootstrap(WarmPoolLane::Agent)
        .stage_candidate("pool-a".into(), "runtime-a".into(), 100)
        .unwrap();
    let lane = encode_pool_lane_release(&LaneReleaseDoc {
        release,
        candidate_target_replicas: Some(2),
        updated_at_ms: 100,
    })
    .unwrap();
    let target = doc! {
        "_id": "pool-a",
        "shard_id": i64::from(pool_shard_id("pool-a")),
        "lane_machine": false,
        "mode": "lane_default",
        "image": "runtime-a",
        "status": "preparing",
        "target_replicas": 2_i64,
        "active_claims": 0_i64,
        "release_seq": 1_i64,
        "isolation_profile_sha256": "0".repeat(64),
        "op_lease": Bson::Null,
        "last_op_fence": 3_i64,
        "revision": 11_i64,
        "updated_at_ms": 100_i64,
    };
    lanes.insert_one(lane.clone()).await.unwrap();
    targets.insert_one(target.clone()).await.unwrap();
    let request = PoolCandidateWithdrawal {
        lane: WarmPoolLane::Agent,
        expected_release_seq: Some(0),
        expected_lane_fence: None,
        pool_id: "pool-a",
        require_expired: false,
        now_ms: 170,
    };
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let wrong = PoolCandidateWithdrawal { expected_release_seq: Some(2), ..request };
    assert!(!withdraw_native_lane_candidate::<Document, Document, _>(
        &lanes, &targets, &mut session, wrong, refused,
    ).await.unwrap());
    let fenced = PoolCandidateWithdrawal { expected_lane_fence: Some(7), ..request };
    assert!(matches!(
        withdraw_native_lane_candidate::<Document, Document, _>(
            &lanes, &targets, &mut session, fenced, refused,
        ).await,
        Err(PoolLaneWithdrawalError::Fenced("stale fence")),
    ));
    assert_eq!(lanes.find_one(doc! {"_id": "agent"}).session(&mut session).await.unwrap(), Some(lane.clone()));
    assert_eq!(targets.find_one(doc! {"_id": "pool-a"}).session(&mut session).await.unwrap(), Some(target.clone()));

    assert!(withdraw_native_lane_candidate::<Document, Document, _>(
        &lanes, &targets, &mut session, request, refused,
    ).await.unwrap());
    let written_lane = lanes.find_one(doc! {"_id": "agent"}).session(&mut session).await.unwrap().unwrap();
    assert_eq!(written_lane.get("candidate"), Some(&Bson::Null));
    assert_eq!(written_lane.get_i64("updated_at_ms").unwrap(), 170);
    let written_target = targets.find_one(doc! {"_id": "pool-a"}).session(&mut session).await.unwrap().unwrap();
    assert_eq!(written_target.get_str("status").unwrap(), "draining");
    assert_eq!(written_target.get_i64("target_replicas").unwrap(), 0);
    assert_eq!(written_target.get_i64("last_op_fence").unwrap(), 3);
    assert_eq!(written_target.get_i64("revision").unwrap(), 12);
    session.abort_transaction().await.unwrap();
    assert_eq!(lanes.find_one(doc! {"_id": "agent"}).await.unwrap(), Some(lane));
    assert_eq!(targets.find_one(doc! {"_id": "pool-a"}).await.unwrap(), Some(target));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn withdrawn_candidate_drain_keeps_the_exact_target_and_fence() {
    use cma_pools::{
        drain_withdrawn_native_candidate, encode_pool_op_lease, warm_pool::pool_shard_id,
        PoolCandidateDrainError,
    };

    let (client, db) = replica_database(&["warm_pool_targets_v2"]).await;
    let targets = cma_kit_mongo::majority_collection::<Document>(&db, "warm_pool_targets_v2");
    let mut lease = PoolOpLease::successor(
        None,
        "op-withdrawal".into(),
        PoolOpKind::PrepareCandidate,
        "member-a".into(),
        100,
    )
    .unwrap();
    lease.op_fence = 7;
    let raw_lease = encode_pool_op_lease(&lease).unwrap();
    let target = |id: &str, status: &str, replicas: i64, fence: i64| {
        doc! {
            "_id": id,
            "shard_id": i64::from(pool_shard_id(id)),
            "lane_machine": false,
            "mode": "lane_default",
            "image": "runtime-a",
            "status": status,
            "target_replicas": replicas,
            "active_claims": 0_i64,
            "release_seq": 4_i64,
            "isolation_profile_sha256": "0".repeat(64),
            "op_lease": raw_lease.clone(),
            "last_op_fence": fence,
            "revision": 11_i64,
            "updated_at_ms": 120_i64,
            "unrelated": "keep",
        }
    };
    let active = target("pool-a", "active", 3, 6);
    let preparing = target("pool-b", "preparing", 4, 9);
    let draining = target("pool-c", "draining", 0, 16);
    let mut malformed = target("pool-d", "active", 4, 10);
    malformed.insert("configuration", true);
    targets
        .insert_many([
            active.clone(),
            preparing.clone(),
            draining.clone(),
            malformed.clone(),
        ])
        .await
        .unwrap();

    let mut tx = client.start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    assert!(matches!(
        drain_withdrawn_native_candidate::<Document, Document>(&targets, &mut tx, "pool-d", 170)
            .await,
        Err(PoolCandidateDrainError::Invalid("configuration")),
    ));
    for id in ["missing", "pool-c", "pool-a"] {
        drain_withdrawn_native_candidate::<Document, Document>(&targets, &mut tx, id, 170)
            .await
            .unwrap();
    }
    let expected = |mut row: Document, fence: i64| {
        row.insert("status", "draining");
        row.insert("target_replicas", 0_i64);
        row.insert("retire_eligible_after_ms", 170_i64);
        row.insert("op_lease", Bson::Null);
        row.insert("last_op_fence", fence);
        row.insert("revision", 12_i64);
        row.insert("updated_at_ms", 170_i64);
        row
    };
    assert_eq!(
        targets
            .find_one(doc! {"_id": "pool-a"})
            .session(&mut tx)
            .await
            .unwrap(),
        Some(expected(active.clone(), 7)),
    );
    tx.abort_transaction().await.unwrap();
    assert_eq!(
        targets.find_one(doc! {"_id": "pool-a"}).await.unwrap(),
        Some(active)
    );

    tx.start_transaction().await.unwrap();
    drain_withdrawn_native_candidate::<Document, Document>(&targets, &mut tx, "pool-c", 170)
        .await
        .unwrap();
    drain_withdrawn_native_candidate::<Document, Document>(&targets, &mut tx, "pool-b", 170)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    assert_eq!(
        targets.find_one(doc! {"_id": "pool-b"}).await.unwrap(),
        Some(expected(preparing, 9)),
    );
    assert_eq!(
        targets.find_one(doc! {"_id": "pool-c"}).await.unwrap(),
        Some(draining)
    );
    assert_eq!(
        targets.find_one(doc! {"_id": "pool-d"}).await.unwrap(),
        Some(malformed)
    );
    assert_eq!(targets.count_documents(doc! {}).await.unwrap(), 4);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn writable_shape_cursor_preserves_its_selection_and_refusal_order() {
    use cma_pools::{warm_pool::pool_shard_id, PoolWritableShapeError};

    let (_, db) = replica_database(&["lane_releases", "warm_pool_targets_v2"]).await;
    let lanes = cma_kit_mongo::majority_collection::<Document>(&db, "lane_releases");
    let targets = cma_kit_mongo::majority_collection::<Document>(&db, "warm_pool_targets_v2");
    let store = PoolsStore::new(db.clone());
    lanes
        .insert_one(doc! {
            "_id": "agent", "status": "active", "shard_id": 157_i64, "release_seq": 4_i64,
            "active_default_pool_id": "pool-a", "active_image": "runtime-a",
        })
        .await
        .unwrap();

    let (selected, mut empty) = store
        .native_writable_shape_targets(WarmPoolLane::Machine, "runtime-missing")
        .await
        .unwrap();
    assert_eq!(selected, None);
    assert!(empty
        .next_target::<Document, Document>()
        .await
        .unwrap()
        .is_none());

    let raw = doc! {
        "_id": "pool-a", "shard_id": i64::from(pool_shard_id("pool-a")),
        "lane_machine": false, "mode": "lane_default", "status": "active",
        "target_replicas": 3_i64, "active_claims": 0_i64, "release_seq": 4_i64,
        "image": "runtime-a", "isolation_profile_sha256": "0".repeat(64),
        "configuration": {"generation": 7_i64}, "binding": {"generation": 9_i64},
    };
    targets
        .insert_many([raw, doc! {"_id": "other-image", "image": "runtime-b"}])
        .await
        .unwrap();
    let (selected, mut matching) = store
        .native_writable_shape_targets(WarmPoolLane::Agent, "runtime-a")
        .await
        .unwrap();
    assert_eq!(selected.as_deref(), Some("pool-a"));
    let row = matching
        .next_target::<Document, Document>()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.target.pool_id, "pool-a");
    assert_eq!(row.target.target_replicas, 3);
    assert_eq!(row.target.release_seq, 4);
    assert_eq!(row.configuration, Some(doc! {"generation": 7_i64}));
    assert_eq!(row.binding, Some(doc! {"generation": 9_i64}));
    assert!(matching
        .next_target::<Document, Document>()
        .await
        .unwrap()
        .is_none());

    targets
        .update_one(doc! {"_id": "pool-a"}, doc! {"$set": {"status": "damaged"}})
        .await
        .unwrap();
    let (_, mut damaged) = store
        .native_writable_shape_targets(WarmPoolLane::Agent, "runtime-a")
        .await
        .unwrap();
    assert!(matches!(
        damaged.next_target::<Document, Document>().await,
        Err(PoolWritableShapeError::Invalid("status"))
    ));

    lanes
        .update_one(doc! {"_id": "agent"}, doc! {"$set": {"status": "retired"}})
        .await
        .unwrap();
    assert!(matches!(
        store
            .native_writable_shape_targets(WarmPoolLane::Agent, "runtime-a")
            .await,
        Err(PoolWritableShapeError::Invalid("lane_release.status"))
    ));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn admin_inventory_keeps_one_snapshot_and_the_original_query_order() {
    use cma_pools::{warm_pool::pool_shard_id, PoolAdminInventoryError};

    let (_, db) = replica_database(&["lane_releases", "warm_pool_targets_v2"]).await;
    let lanes = cma_kit_mongo::majority_collection::<Document>(&db, "lane_releases");
    let targets = cma_kit_mongo::majority_collection::<Document>(&db, "warm_pool_targets_v2");
    let store = PoolsStore::new(db.clone());
    lanes
        .insert_many([
            doc! {"_id": "machine", "status": "active", "shard_id": 900_i64, "release_seq": 8_i64},
            doc! {"_id": "agent", "status": "active", "shard_id": 157_i64, "release_seq": 4_i64,
            "active_default_pool_id": "pool-b"},
            doc! {"_id": "unrecognized"},
        ])
        .await
        .unwrap();
    let row = |id: &str, status: &str, lane_machine: bool, sequence: i64| {
        doc! {
            "_id": id, "shard_id": i64::from(pool_shard_id(id)), "lane_machine": lane_machine,
            "mode": "lane_default", "status": status, "target_replicas": 0_i64,
            "active_claims": 0_i64, "release_seq": sequence, "image": "runtime-a",
            "isolation_profile_sha256": "0".repeat(64),
            "configuration": {"provider_generation": sequence},
        }
    };
    let mut invalid = row("pool-z", "draining", false, 2);
    invalid.insert("configuration", "damaged");
    targets
        .insert_many([
            row("pool-machine", "preparing", true, 8),
            row("pool-a", "active", false, 3),
            row("pool-c", "removing", false, 4),
            invalid,
            row("pool-b", "active", false, 4),
            doc! {"_id": "pool-retired", "status": "retired"},
        ])
        .await
        .unwrap();
    lanes
        .update_one(
            doc! {"_id": "agent"},
            doc! {"$set": {"release_seq": "damaged"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.native_admin_inventory::<Document, Document>().await,
        Err(PoolAdminInventoryError::Invalid("release_seq"))
    ));
    lanes
        .update_one(doc! {"_id": "agent"}, doc! {"$set": {"release_seq": 4_i64}})
        .await
        .unwrap();
    assert!(matches!(
        store.native_admin_inventory::<Document, Document>().await,
        Err(PoolAdminInventoryError::Invalid("configuration"))
    ));
    targets.delete_one(doc! {"_id": "pool-z"}).await.unwrap();

    let inventory = store
        .native_admin_inventory::<Document, Document>()
        .await
        .unwrap();
    assert_eq!(inventory.lanes.len(), 2);
    let agent = inventory
        .lanes
        .iter()
        .find(|doc| doc.release.lane == WarmPoolLane::Agent)
        .unwrap();
    let machine = inventory
        .lanes
        .iter()
        .find(|doc| doc.release.lane == WarmPoolLane::Machine)
        .unwrap();
    assert_eq!(
        agent.release.active_default_pool_id.as_deref(),
        Some("pool-b")
    );
    assert_eq!(machine.release.release_seq, 8);
    assert_eq!(
        inventory
            .targets
            .iter()
            .map(|doc| doc.target.pool_id.as_str())
            .collect::<Vec<_>>(),
        ["pool-b", "pool-c", "pool-a", "pool-machine"]
    );
    assert_eq!(
        inventory.targets[0].configuration,
        Some(doc! {"provider_generation": 4_i64})
    );
    assert_eq!(inventory.targets[1].target.status, WarmPoolStatus::Removing);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn owned_target_reads_keep_shards_order_and_exact_errors() {
    use cma_pools::PoolReadError;

    let (_, db) = replica_database(&["warm_pool_targets_v2"]).await;
    let targets = cma_kit_mongo::majority_collection::<Document>(&db, "warm_pool_targets_v2");
    let store = PoolsStore::new(db.clone());
    let row = |id: &str, shard: i64, status: &str| {
        doc! {
            "_id": id, "shard_id": shard, "lane_machine": false, "mode": "lane_default",
            "status": status, "image": "runtime-a", "target_replicas": 2_i64,
            "active_claims": 0_i64, "release_seq": 4_i64, "isolation_profile_sha256": "0".repeat(64),
        }
    };
    targets
        .insert_many([
            row("owned-866", 425, "active"),
            row("owned-0", 425, "active"),
            row("owned-2174", 425, "draining"),
            row("owned-2328", 425, "preparing"),
            row("owned-2", 133, "removing"),
            row("owned-3", 19, "retired"),
            doc! {"_id": "unowned-broken", "shard_id": 12_i64, "status": "active"},
        ])
        .await
        .unwrap();

    let live = store
        .list_native_live_targets::<Document, Document>(&[425, 19, 133])
        .await
        .unwrap();
    let ids: Vec<_> = live.iter().map(|row| row.target.pool_id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "owned-2",
            "owned-0",
            "owned-866",
            "owned-2174",
            "owned-2328"
        ]
    );
    assert_eq!(live[0].target.status, WarmPoolStatus::Removing);
    assert_eq!(live[1].revision, 1);
    assert_eq!(live[1].last_op_fence, 0);
    assert!(store
        .list_native_live_targets::<Document, Document>(&[])
        .await
        .unwrap()
        .is_empty());
    let retired = store
        .read_native_target::<Document, Document>("owned-3")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retired.target.status, WarmPoolStatus::Retired);
    assert!(store
        .read_native_target::<Document, Document>("missing")
        .await
        .unwrap()
        .is_none());

    targets
        .update_one(
            doc! {"_id": "owned-0"},
            doc! {"$set": {"target_replicas": "bad"}},
        )
        .await
        .unwrap();
    targets
        .update_one(doc! {"_id": "owned-866"}, doc! {"$set": {"image": ""}})
        .await
        .unwrap();
    assert!(matches!(
        store
            .list_native_live_targets::<Document, Document>(&[425])
            .await,
        Err(PoolReadError::Invalid("target_replicas"))
    ));
    assert!(matches!(
        store
            .read_native_target::<Document, Document>("owned-866")
            .await,
        Err(PoolReadError::Invalid("image"))
    ));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn owned_lane_reads_keep_shards_order_and_exact_errors() {
    use cma_pools::PoolReadError;

    let (_, db) = replica_database(&["lane_releases"]).await;
    let lanes = cma_kit_mongo::majority_collection::<Document>(&db, "lane_releases");
    let store = PoolsStore::new(db.clone());

    assert_eq!(
        store.read_native_lane(WarmPoolLane::Machine).await.unwrap(),
        None
    );
    lanes
        .insert_many([
            doc! {
                "_id": "machine", "shard_id": 900_i64, "status": "active",
                "release_seq": 8_i64, "active_image": "runtime-m", "updated_at_ms": 121_i64,
            },
            doc! {
                "_id": "agent", "shard_id": 157_i64, "status": "active",
                "release_seq": 4_i64, "active_image": "runtime-a", "updated_at_ms": 120_i64,
            },
            doc! {"_id": "unowned-broken", "shard_id": 42_i64},
        ])
        .await
        .unwrap();

    let releases = store
        .list_native_lane_releases(&[900, 157, 900])
        .await
        .unwrap();
    let summaries: Vec<_> = releases
        .iter()
        .map(|doc| {
            (
                doc.release.lane,
                doc.release.release_seq,
                doc.release.active_image.as_deref(),
                doc.updated_at_ms,
            )
        })
        .collect();
    assert_eq!(
        summaries,
        [
            (WarmPoolLane::Agent, 4, Some("runtime-a"), 120),
            (WarmPoolLane::Machine, 8, Some("runtime-m"), 121),
        ]
    );
    assert_eq!(
        store.read_native_lane(WarmPoolLane::Machine).await.unwrap(),
        Some(releases[1].clone())
    );
    assert!(store
        .list_native_lane_releases(&[])
        .await
        .unwrap()
        .is_empty());

    lanes
        .update_one(
            doc! {"_id": "agent"},
            doc! {"$set": {"release_seq": "broken"}},
        )
        .await
        .unwrap();
    lanes
        .update_one(
            doc! {"_id": "machine"},
            doc! {"$set": {"status": "retired"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store.list_native_lane_releases(&[900, 157]).await,
        Err(PoolReadError::Invalid("release_seq"))
    ));
    assert!(matches!(
        store.read_native_lane(WarmPoolLane::Machine).await,
        Err(PoolReadError::Invalid("lane_release.status"))
    ));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable loopback replica set"]
async fn cold_target_ensure_keeps_its_original_row_and_lease() {
    use cma_pools::{ensure_native_cold_target, EnsureColdTargetInput, PoolColdTargetError};

    let (client, db) = replica_database(&["warm_pool_targets_v2"]).await;
    let targets = cma_kit_mongo::majority_collection::<Document>(&db, "warm_pool_targets_v2");
    let id = "pools-cold-target";
    let configuration = doc! {"provider_generation": 4_i64};
    let mut input = EnsureColdTargetInput {
        pool_id: id.into(),
        lane: WarmPoolLane::Machine,
        image: "runtime-a".into(),
        isolation_profile_sha256: "0".repeat(64),
        configuration: Some(configuration.clone()),
        idle_ttl_ms: Some(-1),
        op_id: "ensure-cold".into(),
        owner_member: "member-a".into(),
        now_ms: 100,
    };
    assert!(matches!(
        input.validate(),
        Err(PoolColdTargetError::Invalid("ensure_cold_target_input"))
    ));
    input.idle_ttl_ms = None;
    let admitted = input.validate().unwrap();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let created = ensure_native_cold_target::<Document, Document>(&targets, &mut session, &admitted)
        .await
        .unwrap();
    assert_eq!(created.target.pool_id, id);
    assert_eq!(created.target.shard_id, 611);
    assert_eq!(created.target.mode, WarmPoolMode::OnDemandCold);
    assert_eq!(created.target.status, WarmPoolStatus::Preparing);
    assert_eq!(created.target.target_replicas, 0);
    assert_eq!(created.target.idle_ttl_ms, Some(300_000));
    assert_eq!(created.image, "runtime-a");
    assert_eq!(created.configuration, Some(configuration.clone()));
    assert_eq!(created.binding, None);
    assert_eq!(created.revision, 1);
    assert_eq!(created.last_op_fence, 1);
    assert_eq!(created.created_at_ms, 100);
    assert_eq!(created.updated_at_ms, 100);
    assert!(targets.find_one(doc! {"_id": id}).await.unwrap().is_none());
    session.commit_transaction().await.unwrap();

    let original = targets.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert!(original.get_bool("lane_machine").unwrap());
    assert_eq!(original.get_i64("shard_id").unwrap(), 611);
    assert_eq!(original.get_i64("idle_ttl_ms").unwrap(), 300_000);
    assert_eq!(original.get_i64("last_detached_at_ms").unwrap(), 100);
    assert_eq!(original.get_document("configuration").unwrap(), &configuration);
    assert_eq!(
        original.get_document("op_lease").unwrap(),
        &doc! {
            "op_id": "ensure-cold", "op_kind": "ensure_cold_pool", "op_fence": 1_i64,
            "owner_member": "member-a", "lease_until_ms": 5_100_i64,
            "deadline_at_ms": 60_100_i64, "phase": "executing",
        }
    );

    input.image = "runtime-b".into();
    input.idle_ttl_ms = Some(0);
    input.now_ms = 201;
    let admitted = input.validate().unwrap();
    session.start_transaction().await.unwrap();
    let existing = ensure_native_cold_target::<Document, Document>(&targets, &mut session, &admitted)
        .await
        .unwrap();
    assert_eq!(existing, created);
    session.commit_transaction().await.unwrap();
    assert_eq!(
        targets.find_one(doc! {"_id": id}).await.unwrap(),
        Some(original)
    );

    targets
        .update_one(doc! {"_id": id}, doc! {"$set": {"status": "draining"}})
        .await
        .unwrap();
    session.start_transaction().await.unwrap();
    assert!(matches!(
        ensure_native_cold_target::<Document, Document>(&targets, &mut session, &admitted).await,
        Err(PoolColdTargetError::NotWritable { status: WarmPoolStatus::Draining })
    ));
    session.abort_transaction().await.unwrap();

    input.pool_id = "pools-cold-other".into();
    let admitted = input.validate().unwrap();
    session.start_transaction().await.unwrap();
    let explicit = ensure_native_cold_target::<Document, Document>(&targets, &mut session, &admitted)
        .await
        .unwrap();
    assert_eq!(explicit.target.idle_ttl_ms, Some(0));
    session.abort_transaction().await.unwrap();
    assert!(targets
        .find_one(doc! {"_id": "pools-cold-other"})
        .await
        .unwrap()
        .is_none());
    db.drop().await.unwrap();
}
