use super::*;

async fn seed_ordinary_sandbox(store: &MongoSandboxStore) -> Sandbox {
    let parent = sandbox(Kind::Sandbox.id());
    store.create_sandbox(parent.clone()).await.unwrap();
    // Retained unclaimed ordinary work uses the queue hint. Newly admitted
    // numbered Sandbox operations have their own discovery and custody.
    Kind::Sandbox.set(store, doc! {"work_pending": true}).await;
    parent
}

pub(super) async fn seed_ordinary_work(store: &MongoSandboxStore) {
    let parent = seed_ordinary_sandbox(store).await;
    seed_workspace(store, &parent).await;
}

pub(super) async fn claim_work(
    kind: Kind,
    store: &MongoSandboxStore,
    holder: &str,
    now: String,
    until: String,
) -> Result<Option<u64>, SandboxStoreError> {
    match kind {
        Kind::Sandbox => store
            .claim_sandbox_work(&SandboxId(kind.id().into()), holder, now, until)
            .await
            .map(|row| row.map(|row| row.work.lease.unwrap().fence)),
        Kind::Workspace => kind.claim(store, holder, now, until).await,
    }
}

pub(super) async fn read_claimed_workspace(store: &MongoSandboxStore, kind: Kind) -> Workspace {
    let mut row = store
        .get_workspace(&WorkspaceId(kind.id().into()))
        .await
        .unwrap()
        .unwrap();
    // The aggregate reader omits numbered custody. Retain the persisted
    // operation when exercising the numbered renewal path.
    let stored = kind.row(store).await;
    let operation =
        mongodb::bson::deserialize_from_document(stored.get_document("op_lease").unwrap().clone())
            .unwrap();
    row.hydrate_operation_lease(Some(operation));
    store.workspace_operation(&row).await.unwrap();
    row
}

// The numbered Workspace lease is five seconds from Mongo's clock
// (2b67eb9a04, d578c45416). Its ordinary projection uses whole seconds.
pub(super) fn numbered_workspace_lease(
    row: &Document,
    server_before: i64,
    server_after: i64,
) -> ActiveOpLease {
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 3);
    assert_eq!(
        row["record"]["work"]["authority_protocol"].as_str(),
        Some("renewed_v1")
    );
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
    assert!(!lease.op_id.is_empty());
    let written_at = lease.lease_until_ms - 5_000;
    assert!(
        (server_before..=server_after).contains(&written_at),
        "Workspace lease {:?} outside five seconds from Mongo interval {server_before}..={server_after}",
        lease
    );
    let work = row["record"]["work"]["lease"].as_document().unwrap();
    assert_eq!(work.get_str("holder").unwrap(), lease.owner_member);
    let binding = row.get_document("workspace_operation_claim").unwrap();
    let mut expected = mongodb::bson::serialize_to_document(&lease).unwrap();
    expected.remove("lease_until_ms");
    expected.insert("work_fence", work.get_i64("fence").unwrap());
    expected.insert("originating_fence", lease.originating_fence() as i64);
    assert_eq!(binding, &expected);
    assert_eq!(
        row.get_str("work_lease_expires_at").unwrap(),
        work.get_str("expires_at").unwrap()
    );
    lease
}

pub(super) fn numbered_expiry(lease: &ActiveOpLease) -> String {
    layer2_core::rfc3339_at(
        mongodb::bson::DateTime::from_millis(lease.lease_until_ms).to_system_time(),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn startup_refuses_missing_downgraded_or_malformed_retained_floor() {
    let (client, name) = database("work_floor_corrupt").await;
    let store = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_renewable_work(true);
    let parent = seed_ordinary_sandbox(&store).await;
    seed_workspace(&store, &parent).await;
    store
        .claim_sandbox_work(
            &SandboxId(Kind::Sandbox.id().into()),
            "protected",
            at(0),
            at(15),
        )
        .await
        .unwrap()
        .unwrap();
    let rows = client
        .database(&name)
        .collection::<Document>("sandbox_credentials");
    let id = doc! {"_id":"ordinary-work-writer-floor-v1"};
    let original = rows.find_one(id.clone()).await.unwrap().unwrap();
    for change in [
        doc! {"protocol":"unknown"},
        doc! {"document_schema_version":1_i64},
    ] {
        rows.update_one(id.clone(), doc! {"$set":change})
            .await
            .unwrap();
        assert!(MongoSandboxStore::open(&client, &name).await.is_err());
        rows.replace_one(id.clone(), original.clone())
            .await
            .unwrap();
    }
    rows.delete_one(id).await.unwrap();
    assert!(MongoSandboxStore::open(&client, &name).await.is_err());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn short_claims_cap_server_expiry_and_retain_writer_floor_after_switch_off() {
    let (client, name) = database("work_floor_rollback").await;
    let enabled = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_renewable_work(true);
    let off = peer(&name).await;
    seed_ordinary_work(&enabled).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        // An ahead clock cannot stretch the server's takeover bound.
        claim_work(kind, &enabled, "original", at(3600), at(3615))
            .await
            .unwrap()
            .unwrap();
        let protected = kind.row(&off).await;
        assert_eq!(protected.get_i64("document_schema_version").unwrap(), 3);
        assert_eq!(
            protected["record"]["work"]["authority_protocol"].as_str(),
            Some("renewed_v1")
        );
        let hello = client
            .database("admin")
            .run_command(doc! {"hello":1_i32})
            .await
            .unwrap();
        let server_ms = hello.get_datetime("localTime").unwrap().timestamp_millis();
        let expiry_ms =
            layer2_core::seconds_from_rfc3339(protected.get_str("work_lease_expires_at").unwrap())
                .unwrap() as i64
                * 1000;
        assert!((1..=15_000).contains(&(expiry_ms - server_ms)));
        // The old binary's real envelope decoder and version-one update shape
        // both reject this work; a feature switch cannot undo this floor.
        assert!(crate::store::sandbox_mongo::read_record::<serde_json::Value>(&protected).is_err());
        let legacy = kind
            .rows(&off)
            .update_one(
                doc! {"_id":kind.id(),"document_schema_version":1_i64},
                doc! {"$set":{"legacy_write_probe":true}},
            )
            .await
            .unwrap();
        assert_eq!(legacy.matched_count, 0);
        assert_eq!(kind.row(&off).await, protected);
        let expired = at(-1);
        kind.set(
            &off,
            doc! {"work_lease_expires_at":&expired,"record.work.lease.expires_at":&expired,
            "work_ready_at":at(-1),"record.work.ready_at":at(-1)},
        )
        .await;
        if matches!(kind, Kind::Workspace) {
            kind.expire(&off).await;
        }
        claim_work(kind, &off, "compatible-off-successor", at(0), at(1860))
            .await
            .unwrap()
            .unwrap();
        let successor = kind.row(&off).await;
        assert_eq!(successor.get_i64("document_schema_version").unwrap(), 3);
        assert!(successor.get_str("work_lease_expires_at").unwrap() <= at(15).as_str());
        assert_eq!(
            successor["record"]["work"]["lease"]["fence"].as_i64(),
            Some(2)
        );
        // Even the compatible expiry-only API must honor the retained floor.
        let until = match kind {
            Kind::Sandbox => {
                let row = off
                    .get_sandbox(&SandboxId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap();
                off.renew_sandbox_work(&row, &at(0), &at(1860)).await
            }
            Kind::Workspace => {
                let row = read_claimed_workspace(&off, kind).await;
                off.renew_workspace_work(&row, &at(0), &at(1860)).await
            }
        }
        .unwrap()
        .unwrap();
        assert!(until <= at(15));
    }
    // Reopening accepts retained protected work even with activation OFF.
    MongoSandboxStore::open(&client, &name).await.unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn never_activated_off_claims_keep_their_long_lease_and_version_one_shape() {
    let (client, name) = database("work_floor_never_on").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    seed_ordinary_work(&store).await;
    // 3886698770 retains ordinary Sandbox queue custody in OFF mode.
    let kind = Kind::Sandbox;
    let requested = at(1860);
    claim_work(kind, &store, "legacy", at(0), requested.clone())
        .await
        .unwrap()
        .unwrap();
    let row = kind.row(&store).await;
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(row.get_str("work_lease_expires_at").unwrap(), requested);
    assert!(row["record"]["work"]
        .as_document()
        .unwrap()
        .get("authority_protocol")
        .is_none());

    // Workspace always acquires numbered RenewedV1 custody, even with
    // ordinary renewal disabled (e1c349dc18, 3a836ac9f0).
    let floor = client
        .database(&name)
        .collection::<Document>("sandbox_credentials");
    let floor_key = doc! {"_id": "ordinary-work-writer-floor-v1"};
    assert!(floor
        .find_one(floor_key.clone())
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .unwrap()
        .is_none());

    let kind = Kind::Workspace;
    let before = kind.row(&store).await;
    let clock = store.sandbox_phases("provisioning");
    let server_before = clock.server_time_ms().await.unwrap();
    let requested = at(1860);
    assert_eq!(
        claim_work(kind, &store, "legacy", at(0), requested.clone())
            .await
            .unwrap(),
        Some(1)
    );
    let server_after = clock.server_time_ms().await.unwrap();
    let row = kind.row(&store).await;
    let lease = numbered_workspace_lease(&row, server_before, server_after);
    assert_eq!(lease.owner_member, "legacy");
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.originating_fence(), 1);
    assert_eq!(row["record"]["work"]["lease"]["fence"].as_i64(), Some(1));
    assert_eq!(
        row.get_i64("revision").unwrap(),
        before.get_i64("revision").unwrap() + 1
    );
    assert_eq!(
        row.get_str("work_lease_expires_at").unwrap(),
        numbered_expiry(&lease)
    );
    assert!(numbered_expiry(&lease) < requested);
    assert_eq!(
        floor
            .find_one(floor_key)
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .unwrap(),
        Some(doc! {
            "_id": "ordinary-work-writer-floor-v1",
            "document_schema_version": 3_i64,
            "protocol": "ordinary-work-renewed-v1",
        })
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn aggregate_replacement_cannot_remove_a_retained_work_floor() {
    let (client, name) = database("work_floor_replacement").await;
    let store = MongoSandboxStore::open(&client, &name)
        .await
        .unwrap()
        .with_renewable_work(true);
    let parent = seed_ordinary_sandbox(&store).await;
    seed_workspace(&store, &parent).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        match kind {
            Kind::Sandbox => {
                store
                    .claim_sandbox_work(&SandboxId(kind.id().into()), "original", at(0), at(15))
                    .await
                    .unwrap()
                    .unwrap();
            }
            Kind::Workspace => {
                kind.claim(&store, "original", at(0), at(15))
                    .await
                    .unwrap()
                    .unwrap();
            }
        }
        match kind {
            Kind::Sandbox => {
                let mut row = store
                    .get_sandbox(&SandboxId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap();
                let revision = row.revision;
                row.revision += 1;
                row.name = "metadata-change".into();
                row.work.authority_protocol = None;
                store.save_sandbox(revision, row).await.unwrap();
                assert!(store
                    .get_sandbox(&SandboxId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap()
                    .work
                    .authority_protocol
                    .is_some());
            }
            Kind::Workspace => {
                let mut row = store
                    .get_workspace(&WorkspaceId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap();
                let revision = row.revision;
                row.revision += 1;
                row.name = "metadata-change".into();
                row.work.authority_protocol = None;
                store.save_workspace(revision, row).await.unwrap();
                assert!(store
                    .get_workspace(&WorkspaceId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap()
                    .work
                    .authority_protocol
                    .is_some());
            }
        }
        assert_eq!(
            kind.row(&store)
                .await
                .get_i64("document_schema_version")
                .unwrap(),
            3
        );
    }
    client.database(&name).drop().await.unwrap();
}
