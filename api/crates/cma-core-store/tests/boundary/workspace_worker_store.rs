use cma_core_store::workspace_worker_store::{
    due_lease_filter, lease_fences, numbered_lease_documents, numbered_lease_lookup, LeaseFences,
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
    let (filter, actual) = numbered_lease_lookup("wsp_fixture", binding, lease_fences(12).unwrap());
    assert_eq!(filter, doc! {"_id": "wsp_fixture"});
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

#[test]
fn workspace_due_query_order_is_ready_then_id_with_the_exact_limit() {
    use cma_core_store::workspace_worker_store::query_rules::due_order;

    let order = due_order(u16::MAX);
    assert_eq!(order.first, ("work_ready_at", 1));
    assert_eq!(order.second, ("_id", 1));
    assert_eq!(order.limit, 65_535);
    assert_eq!(due_order(0).limit, 0);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn workspace_lease_store_reads_and_updates_in_the_callers_snapshot() {
    use std::net::IpAddr;

    use cma_core_store::workspace_worker_store::{
        compare_and_set_lease, find_due_leases, read_numbered_lease, read_orphan_lease,
    };
    use cma_kit_mongo::session::start_snapshot_transaction;
    use futures_util::TryStreamExt;
    use mongodb::bson::{Bson, Document};
    use mongodb::options::{ClientOptions, ServerAddress};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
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
