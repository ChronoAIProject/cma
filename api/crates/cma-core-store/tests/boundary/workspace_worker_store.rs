use cma_core_store::workspace_worker_store::{
    due_lease_filter, lease_fences, numbered_lease_documents, numbered_lease_projection,
    LeaseFences,
};
use mongodb::bson::doc;

#[test]
fn workspace_lease_fence_uses_the_exact_signed_predecessor() {
    assert_eq!(
        lease_fences(0),
        Some(LeaseFences {
            staged: 0,
            previous: -1,
        })
    );
    assert_eq!(
        lease_fences(i64::MAX as u64),
        Some(LeaseFences {
            staged: i64::MAX,
            previous: i64::MAX - 1,
        })
    );
    assert_eq!(lease_fences(i64::MAX as u64 + 1), None);
}

#[test]
fn workspace_numbered_lease_projection_binds_the_prior_fence_and_server_time() {
    let binding = doc! {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]};
    let actual = numbered_lease_projection(binding, lease_fences(12).unwrap());
    let expected = doc! {
        "op_lease": 1,
        "workspace_operation_claim": 1,
        "workspace_effect_target": 1,
        "claim_time_ms": {"$toLong": "$$NOW"},
        "incumbent_matches_claim": {"$and": [
            {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]},
            {"$eq": ["$workspace_operation_claim.work_fence", 11_i64]},
        ]},
    };
    assert_eq!(actual.to_vec().unwrap(), expected.to_vec().unwrap());
}

#[test]
fn workspace_numbered_lease_update_keeps_the_binding_and_expiry_mirrors() {
    let retained = doc! {
        "op_id": "workspace:wsp_fixture:create",
        "op_kind": "create_workspace",
        "op_fence": 5_i64,
        "owner_member": "member-fixture",
        "lease_until_ms": 11_000_i64,
        "deadline_at_ms": 20_000_i64,
    };
    let expires_at = "1970-01-01T00:00:11Z";
    let (operation, update) = numbered_lease_documents(retained.clone(), 8, 2, expires_at);
    assert_eq!(operation.to_vec().unwrap(), retained.to_vec().unwrap());
    assert_eq!(
        update.to_vec().unwrap(),
        doc! {
            "$set": {
                "workspace_operation_claim": {
                    "op_id": "workspace:wsp_fixture:create",
                    "op_kind": "create_workspace",
                    "op_fence": 5_i64,
                    "owner_member": "member-fixture",
                    "deadline_at_ms": 20_000_i64,
                    "work_fence": 8_i64,
                    "originating_fence": 2_i64,
                },
                "work_lease_expires_at": "1970-01-01T00:00:11Z",
                "record.work.lease.expires_at": "1970-01-01T00:00:11Z",
            }
        }
        .to_vec()
        .unwrap()
    );
}

#[test]
fn workspace_discovery_keeps_the_exact_due_and_first_preparation_filter() {
    use mongodb::bson::Bson;
    let expected = doc! {
        "document_schema_version": 7_i64,
        "shard_id": {"$in": [2_i32, 9_i32]},
        "work_pending": true,
        "work_ready_at": {"$lte": "now"},
        "$and": [
            {"$or": [
                {"work_lease_expires_at": Bson::Null},
                {"work_lease_expires_at": {"$lte": "now"}},
            ]},
            {"$or": [
                {"status": "preparing", "op_lease.op_kind": "create_workspace"},
                {"status": "removing", "op_lease.op_kind": "remove_workspace"},
                {
                    "op_lease": {"$exists": false},
                    "status": "preparing",
                    "record.work.lease": Bson::Null,
                    "record.work.next_fence": 1_i64,
                    "record.work.attempts": 0_i64,
                    "record.work.prepare_recovery": Bson::Null,
                    "record.resolved_commit": Bson::Null,
                },
            ]},
        ],
    };
    let actual = due_lease_filter(7, vec![2, 9], "now");
    assert_eq!(actual.to_vec().unwrap(), expected.to_vec().unwrap());
}

async fn fixture_client_options() -> mongodb::options::ClientOptions {
    use mongodb::options::{ClientOptions, ServerAddress};
    use std::net::IpAddr;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
    options
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn workspace_lease_store_reads_and_updates_in_the_callers_snapshot() {
    use cma_core_store::workspace_worker_store::{
        compare_and_set_lease, find_due_leases, read_numbered_lease, read_orphan_lease,
    };
    use cma_kit_mongo::session::start_snapshot_transaction;
    use futures_util::TryStreamExt;
    use mongodb::bson::{Bson, Document};
    let options = fixture_client_options().await;
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!(
        "workspace_lease_{}",
        uuid::Uuid::new_v4().simple()
    ));
    database.create_collection("workspaces").await.unwrap();
    let workspaces = database.collection::<Document>("workspaces");
    let before = doc! {
        "_id": "wsp_a", "document_schema_version": 7_i64, "shard_id": 2,
        "work_pending": true, "work_ready_at": "2026-01-02T03:04:05Z",
        "revision": 4_i64, "status": "preparing",
        "op_lease": {"op_id": "fixture", "op_kind": "create_workspace"},
        "workspace_operation_claim": {"op_id": "fixture", "work_fence": 1_i64},
    };
    let mut later = before.clone();
    later.insert("_id", "wsp_b");
    later.insert("work_ready_at", "2026-01-02T03:04:06Z");
    workspaces
        .insert_many([later, before.clone()])
        .await
        .unwrap();
    let due = find_due_leases(
        &workspaces,
        due_lease_filter(7, vec![2], "2026-01-02T03:04:07Z"),
        1,
    )
    .await
    .unwrap()
    .try_collect::<Vec<_>>()
    .await
    .unwrap();
    assert_eq!(due.as_slice(), std::slice::from_ref(&before));

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    assert!(read_orphan_lease(&workspaces, &mut session, "wsp_a", 5)
        .await
        .unwrap()
        .is_none());
    let child = read_orphan_lease(&workspaces, &mut session, "wsp_a", 4)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        child,
        doc! {
            "_id": "wsp_a", "op_lease": {"op_id": "fixture", "op_kind": "create_workspace"}
        }
    );

    let filter = doc! {"_id": "wsp_a", "revision": 4_i64};
    let update = vec![doc! {"$set": {
        "revision": 5_i64,
        "workspace_operation_claim.work_fence": 2_i64,
    }}];
    let advanced = compare_and_set_lease(&workspaces, &mut session, filter.clone(), update.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(advanced.get_i64("revision").unwrap(), 5);
    assert!(
        compare_and_set_lease(&workspaces, &mut session, filter, update)
            .await
            .unwrap()
            .is_none()
    );
    let binding = doc! {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]};
    let matching = read_numbered_lease(
        &workspaces,
        &mut session,
        "wsp_a",
        binding.clone(),
        lease_fences(3).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matching.get_bool("incumbent_matches_claim").unwrap());
    assert!(matches!(matching.get("claim_time_ms"), Some(Bson::Int64(value)) if *value > 0));
    let stale = read_numbered_lease(
        &workspaces,
        &mut session,
        "wsp_a",
        binding,
        lease_fences(2).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!stale.get_bool("incumbent_matches_claim").unwrap());
    let outside = workspaces
        .find_one(doc! {"_id": "wsp_a"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outside, before);
    session.abort_transaction().await.unwrap();
    let after_abort = workspaces
        .find_one(doc! {"_id": "wsp_a"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_abort, before);
    database.drop().await.unwrap();
}

#[test]
fn workspace_orphan_lease_lookup_binds_the_exact_revision() {
    use cma_core_store::workspace_worker_store::orphan_lease_lookup;

    let (filter, projection) = orphan_lease_lookup("wsp_fixture", 19);
    assert_eq!(
        filter.to_vec().unwrap(),
        doc! {"_id": "wsp_fixture", "revision": 19_i64}
            .to_vec()
            .unwrap(),
    );
    assert_eq!(
        projection.to_vec().unwrap(),
        doc! {"op_lease": 1}.to_vec().unwrap()
    );
}

#[test]
fn workspace_orphan_deferral_rules_preserve_owner_and_boundaries() {
    use cma_core_store::workspace_worker_store::orphan_rules::{
        deferral_reason, deferral_revision, deferral_was_applied,
    };

    assert_eq!(deferral_reason("owner-a", None), Some("missing_parent"));
    assert_eq!(
        deferral_reason("owner-a", Some("owner-b")),
        Some("owner_mismatch")
    );
    assert_eq!(deferral_reason("owner-a", Some("owner-a")), None);
    assert_eq!(deferral_revision(0), Some(1));
    assert_eq!(deferral_revision(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(deferral_revision(i64::MAX), None);
    assert!(!deferral_was_applied(0));
    assert!(deferral_was_applied(1));
    assert!(!deferral_was_applied(2));
}

#[test]
fn workspace_orphan_deferral_preserves_exact_filter_and_schedule() {
    use cma_core_store::workspace_worker_store::orphan::{
        deferral_filter, deferral_update, DeferralObservation,
    };
    use mongodb::bson::Bson;

    let status = Bson::from("removing");
    let observed = DeferralObservation {
        id: "wsp_fixture",
        sandbox: "sbx_fixture",
        owner: "owner-fixture",
        revision: 19,
        status: &status,
        ready_at: "2000-01-02T03:04:05Z",
        work_lease_expiry: None,
        operation: None,
    };
    let versions = doc! {"$in": [1_i64, 7_i64]};
    let due = doc! {"work_pending": true};
    let exact_row = doc! {
        "_id": "wsp_fixture",
        "sandbox_id": "sbx_fixture", "record.sandbox_id": "sbx_fixture",
        "owner": "owner-fixture", "record.owner": "owner-fixture",
        "document_schema_version": {"$in": [1_i64, 7_i64]},
        "revision": 19_i64, "record.revision": 19_i64,
        "status": "removing", "record.status": "removing",
        "work_ready_at": "2000-01-02T03:04:05Z",
        "record.work.ready_at": "2000-01-02T03:04:05Z",
        "work_lease_expires_at": Bson::Null,
        "record.work.lease.expires_at": Bson::Null,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
    };
    assert_eq!(
        deferral_filter(&observed, versions.clone(), due.clone()).to_vec().unwrap(),
        doc! {"$and": [exact_row.clone(), {"op_lease": {"$exists": false}}, {"work_pending": true}]}
            .to_vec()
            .unwrap()
    );

    let operation =
        doc! {"op_id": "observed", "op_kind": "remove_workspace", "lease_until_ms": 5_i64};
    let leased = DeferralObservation {
        work_lease_expiry: Some("2000-01-02T03:04:06Z"),
        operation: Some(&operation),
        ..observed
    };
    let mut exact_row = exact_row;
    exact_row.insert("work_lease_expires_at", "2000-01-02T03:04:06Z");
    exact_row.insert("record.work.lease.expires_at", "2000-01-02T03:04:06Z");
    let exact_custody = doc! {
        "op_lease": {"op_id": "observed", "op_kind": "remove_workspace", "lease_until_ms": 5_i64},
        "$expr": {"$and": [
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
            {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            {"$or": [
                {"$and": [
                    {"$eq": ["$status", "preparing"]},
                    {"$eq": ["$op_lease.op_kind", "create_workspace"]},
                ]},
                {"$and": [
                    {"$eq": ["$status", "removing"]},
                    {"$eq": ["$op_lease.op_kind", "remove_workspace"]},
                ]},
            ]},
        ]},
    };
    assert_eq!(
        deferral_filter(&leased, versions, due).to_vec().unwrap(),
        doc! {"$and": [exact_row, exact_custody, {"work_pending": true}]}
            .to_vec()
            .unwrap()
    );

    let retry = doc! {"$dateToString": {
        "date": {"$dateAdd": {"startDate": "$$NOW", "unit": "second", "amount": 30_i64}},
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "timezone": "UTC",
    }};
    let update = deferral_update(20);
    assert_eq!(update.len(), 1);
    assert_eq!(
        update[0].to_vec().unwrap(),
        doc! {"$set": {
            "work_ready_at": retry.clone(),
            "record.work.ready_at": retry,
            "revision": 20_i64,
            "record.revision": 20_i64,
        }}
        .to_vec()
        .unwrap()
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn workspace_orphan_deferral_preserves_current_custody_in_mongo() {
    use std::sync::{Arc, Mutex};

    use cma_core_store::workspace_worker_store::orphan::{
        defer, deferral_filter, deferral_update, DeferralObservation,
    };
    use mongodb::bson::{Bson, Document};
    use mongodb::event::{command::CommandEvent, EventHandler};

    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed_commands = Arc::clone(&commands);
    let mut options = fixture_client_options().await;
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) if event.command_name == "update" => {
            observed_commands.lock().unwrap().push(event.command);
        }
        _ => {}
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!(
        "orphan_deferral_{}",
        uuid::Uuid::new_v4().simple()
    ));
    database.create_collection("workspaces").await.unwrap();
    let workspaces = database.collection::<Document>("workspaces");

    let current_operation = doc! {
        "op_id": "current", "op_kind": "create_workspace", "lease_until_ms": 1_i64,
    };
    let mut replaced_operation = current_operation.clone();
    replaced_operation.insert("op_id", "replaced");
    let ready_at = "2000-01-02T03:04:05Z";
    workspaces
        .insert_one(doc! {
            "_id": "wsp_fixture", "sandbox_id": "sbx_fixture", "owner": "owner-fixture",
            "document_schema_version": 7_i64, "revision": 19_i64, "status": "preparing",
            "work_ready_at": ready_at, "work_pending": true,
            "work_lease_expires_at": Bson::Null,
            "op_lease": current_operation.clone(),
            "record": {
                "sandbox_id": "sbx_fixture", "owner": "owner-fixture",
                "revision": 19_i64, "status": "preparing",
                "work": {"ready_at": ready_at, "lease": Bson::Null},
            },
        })
        .await
        .unwrap();

    let status = Bson::from("preparing");
    let observed = |operation| DeferralObservation {
        id: "wsp_fixture",
        sandbox: "sbx_fixture",
        owner: "owner-fixture",
        revision: 19,
        status: &status,
        ready_at,
        work_lease_expiry: None,
        operation,
    };
    let attempt = |operation| {
        let workspaces = &workspaces;
        let observation = observed(operation);
        async move {
            defer(
                workspaces,
                &observation,
                doc! {"$in": [7_i64]},
                doc! {"work_pending": true},
                20,
            )
            .await
            .unwrap()
        }
    };
    assert!(!attempt(None).await);
    assert!(!attempt(Some(&replaced_operation)).await);
    assert!(attempt(Some(&current_operation)).await);
    assert!(!attempt(Some(&current_operation)).await);

    let recorded = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(recorded.len(), 4);
    let write = &recorded[2];
    assert_eq!(
        write
            .get_document("writeConcern")
            .unwrap()
            .get_str("w")
            .unwrap(),
        "majority"
    );
    let [Bson::Document(operation)] = write.get_array("updates").unwrap().as_slice() else {
        panic!("expected one guarded update");
    };
    let current_filter = deferral_filter(
        &observed(Some(&current_operation)),
        doc! {"$in": [7_i64]},
        doc! {"work_pending": true},
    );
    assert_eq!(
        operation.get_document("q").unwrap().to_vec().unwrap(),
        current_filter.to_vec().unwrap()
    );
    assert_eq!(
        operation.get_array("u").unwrap(),
        Bson::from(deferral_update(20)).as_array().unwrap()
    );

    let after = workspaces
        .find_one(doc! {"_id": "wsp_fixture"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.get_document("op_lease").unwrap(), &current_operation);
    assert_eq!(after.get_i64("revision").unwrap(), 20);
    let record = after.get_document("record").unwrap();
    assert_eq!(record.get_i64("revision").unwrap(), 20);
    let scheduled = after.get_str("work_ready_at").unwrap();
    assert_eq!(
        record
            .get_document("work")
            .unwrap()
            .get_str("ready_at")
            .unwrap(),
        scheduled
    );
    assert!(scheduled > ready_at);
    database.drop().await.unwrap();
}

#[test]
fn workspace_due_page_keeps_the_filter_and_cursor_bounds() {
    use cma_core_store::workspace_worker_store::discovery::{after_workspace, ordinary_due_filter};
    use cma_core_store::workspace_worker_store::discovery_rules::{
        fills_workspace_page, valid_page_limit,
    };
    use mongodb::bson::Bson;

    let now = "2026-01-01T00:00:03Z";
    let ready = "2026-01-01T00:00:01Z";
    let due = ordinary_due_filter(9, now);
    let expected = doc! {
        "document_schema_version": 9_i64,
        "work_pending": true,
        "work_ready_at": {"$lte": now},
        "$or": [
            {"work_lease_expires_at": Bson::Null},
            {"work_lease_expires_at": {"$lte": now}},
        ],
    };
    assert_eq!(due.to_vec().unwrap(), expected.to_vec().unwrap());
    assert_eq!(
        after_workspace(due, ready, "wsp_a").to_vec().unwrap(),
        doc! {"$and": [expected, {"$or": [
            {"work_ready_at": {"$gt": ready}},
            {"work_ready_at": ready, "_id": {"$gt": "wsp_a"}},
        ]}]}
        .to_vec()
        .unwrap()
    );
    assert!(!valid_page_limit(0, 200));
    assert!(valid_page_limit(1, 200));
    assert!(valid_page_limit(200, 200));
    assert!(!valid_page_limit(201, 200));
    assert!(fills_workspace_page(0, 1));
    assert!(!fills_workspace_page(198, 200));
    assert!(fills_workspace_page(199, 200));
    assert!(!fills_workspace_page(200, 200));
    assert!(!fills_workspace_page(0, 0));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn workspace_due_page_preserves_the_recorded_find_and_order() {
    use std::num::NonZeroU16;
    use std::sync::{Arc, Mutex};

    use cma_core_store::workspace_worker_store::discovery::{
        after_workspace, find_due_workspace_rows, ordinary_due_filter,
    };
    use futures_util::TryStreamExt;
    use mongodb::bson::{Bson, Document};
    use mongodb::event::{command::CommandEvent, EventHandler};

    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed_commands = Arc::clone(&commands);
    let mut options = fixture_client_options().await;
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) if event.command_name == "find" => {
            observed_commands.lock().unwrap().push(event.command);
        }
        _ => {}
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!("workspace_due_{}", uuid::Uuid::new_v4().simple()));
    let workspaces = database.collection::<Document>("workspaces");
    let ready = "2026-01-01T00:00:01Z";
    let later = "2026-01-01T00:00:02Z";
    let now = "2026-01-01T00:00:03Z";
    let future = "2026-01-01T00:00:04Z";
    let row = |id, at, expiry, schema| {
        doc! {
            "_id": id, "work_ready_at": at, "work_lease_expires_at": expiry,
            "document_schema_version": schema, "work_pending": true,
            "extra": "exclude from projection",
        }
    };
    workspaces
        .insert_many([
            row("wsp_d", later, Bson::Null, 9_i64),
            row("wsp_c", ready, Bson::from(now), 9_i64),
            row("wsp_active_lease", later, Bson::from(future), 9_i64),
            row("wsp_wrong_schema", later, Bson::Null, 8_i64),
            row("wsp_b", ready, Bson::Null, 9_i64),
            row("wsp_a", ready, Bson::Null, 9_i64),
        ])
        .await
        .unwrap();
    let filter = after_workspace(ordinary_due_filter(9, now), ready, "wsp_a");
    let rows = find_due_workspace_rows(&workspaces, filter.clone(), NonZeroU16::new(2).unwrap())
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    assert_eq!(
        rows,
        [
            doc! {"_id": "wsp_b", "work_ready_at": ready},
            doc! {"_id": "wsp_c", "work_ready_at": ready},
        ]
    );
    let recorded = std::mem::take(&mut *commands.lock().unwrap());
    let [find] = recorded.as_slice() else {
        panic!("expected one bounded Workspace find");
    };
    for (field, expected) in [
        ("filter", filter),
        ("projection", doc! {"_id": 1, "work_ready_at": 1}),
        ("sort", doc! {"work_ready_at": 1, "_id": 1}),
    ] {
        assert_eq!(
            find.get_document(field).unwrap().to_vec().unwrap(),
            expected.to_vec().unwrap(),
            "{field}"
        );
    }
    assert_eq!(find.get_i64("limit").unwrap(), 2);
    database.drop().await.unwrap();
}
