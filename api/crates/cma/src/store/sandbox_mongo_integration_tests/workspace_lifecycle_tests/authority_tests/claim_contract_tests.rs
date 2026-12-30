use super::super::paused_removal_tests::retain_test_home;
use super::*;
use crate::store::stored_format_pins_tests::workspace_tests::legacy_workspace;
use crate::store::workspaces::read_workspace;

struct ClaimFixture {
    client: Client,
    database: String,
    store: MongoSandboxStore,
    parent: Sandbox,
}

impl ClaimFixture {
    async fn new() -> Self {
        let (client, database) = database("workspace_claim").await;
        let store = MongoSandboxStore::open(&client, &database).await.unwrap();
        let mut parent = sandbox("sbx_workspace_format_pin");
        retain_test_home(&mut parent);
        parent.runtime = Some(layer2_core::sandbox::RuntimeBinding {
            boot_id: Some("a".repeat(32)),
            runtime_id: "fixture-runtime".into(),
            runtime_version: "fixture-image".into(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        });
        store.create_sandbox(parent.clone()).await.unwrap();
        place_sandbox(&store, &parent).await;
        let mut other = sandbox("sbx_other_workspace_claim");
        other.name = "unrelated".into();
        store.create_sandbox(other.clone()).await.unwrap();
        store
            .create_workspace(workspace(&other, "wks_other_workspace_claim", "unrelated"))
            .await
            .unwrap();
        Self {
            client,
            database,
            store,
            parent,
        }
    }

    async fn candidate(&self) -> ScopedCandidate<Workspace> {
        let mut page = self
            .store
            .due_workspace_work_in(&scope("member-a"), &at(0), None, 10)
            .await
            .unwrap();
        assert_eq!(page.candidates.len(), 1);
        page.candidates.remove(0)
    }

    async fn row(&self) -> Document {
        self.store
            .workspaces
            .find_one(doc! {"_id": "wks_workspace_format_pin"})
            .await
            .unwrap()
            .unwrap()
    }

    async fn snapshot(&self) -> (Vec<Vec<u8>>, Vec<SandboxEvent>) {
        use futures_util::TryStreamExt;
        let floor = self
            .client
            .database(&self.database)
            .collection::<Document>(crate::store::work_schema::floor::COLLECTION);
        let mut rows = Vec::new();
        for collection in [&self.store.sandboxes, &self.store.workspaces, &floor] {
            let documents: Vec<Document> = collection
                .find(doc! {})
                .sort(doc! {"_id": 1})
                .await
                .unwrap()
                .try_collect()
                .await
                .unwrap();
            rows.extend(documents.into_iter().map(|row| row.to_vec().unwrap()));
        }
        (
            rows,
            self.store
                .sandbox_events(&self.parent.id, 0, 10)
                .await
                .unwrap(),
        )
    }

    async fn unrelated_rows(&self) -> [Vec<u8>; 2] {
        let sandbox = self
            .store
            .sandboxes
            .find_one(doc! {"_id": "sbx_other_workspace_claim"})
            .await
            .unwrap()
            .unwrap();
        let workspace = self
            .store
            .workspaces
            .find_one(doc! {"_id": "wks_other_workspace_claim"})
            .await
            .unwrap()
            .unwrap();
        [sandbox.to_vec().unwrap(), workspace.to_vec().unwrap()]
    }

    async fn close(self) {
        self.client.database(&self.database).drop().await.unwrap();
    }
}

fn scope(member: &str) -> WorkScope<'_> {
    WorkScope {
        member_instance_id: member,
        protocol: PROTOCOL_VERSION,
        buckets: &[342],
        placement_revision: 11,
    }
}

async fn claim(
    store: &MongoSandboxStore,
    candidate: &ScopedCandidate<Workspace>,
    member: &str,
) -> Result<Option<Workspace>, SandboxStoreError> {
    store
        .claim_workspace_work_in(&scope(member), candidate, at(0), at(15))
        .await
}

fn assert_claim_row(row: &Document, holder: &str, work_fence: i64, lease: &ActiveOpLease) {
    let actual = row.get_document("op_lease").unwrap();
    let mut expected = doc! {
        "op_id": "workspace:wks_workspace_format_pin:create",
        "op_kind": "create_workspace",
        "op_fence": i64::try_from(lease.op_fence).unwrap(),
    };
    if lease.op_fence != 1 {
        expected.insert("admitted_fence", 1_i64);
    }
    expected.extend(doc! {
        "owner_member": holder, "lease_until_ms": lease.lease_until_ms,
        "deadline_at_ms": lease.deadline_at_ms, "phase": "executing",
    });
    assert_eq!(actual.to_vec().unwrap(), expected.to_vec().unwrap());
    expected.remove("lease_until_ms");
    expected.extend(doc! {"work_fence": work_fence, "originating_fence": 1_i64});
    let binding = row.get_document("workspace_operation_claim").unwrap();
    assert_eq!(binding.to_vec().unwrap(), expected.to_vec().unwrap());
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 3);
    assert_eq!(
        row["record"]["work"]["lease"],
        Bson::Document(doc! {
            "holder": holder, "fence": work_fence,
            "expires_at": layer2_core::rfc3339_at(mongodb::bson::DateTime::from_millis(lease.lease_until_ms).to_system_time()),
        })
    );
    assert_eq!(
        row["work_lease_expires_at"],
        row["record"]["work"]["lease"]["expires_at"]
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn create_workspace_mongo_claim_orders_through_production_store() {
    for (admitted, renew, next_member) in [
        (false, false, "member-a"),
        (false, true, "member-b"),
        (true, false, "member-b"),
        (true, true, "member-a"),
    ] {
        let f = ClaimFixture::new().await;
        let legacy = legacy_workspace();
        if admitted {
            let mut input = workspace_admission(read_workspace(&legacy).unwrap());
            input.event_at = at(0);
            input.workspace.profile.digest =
                layer2_core::profiles::content_digest(&input.workspace.profile.content).unwrap();
            assert!(matches!(
                f.store.admit_workspace(input).await.unwrap(),
                WorkspaceAdmissionResult::Created(_)
            ));
        } else {
            f.store.workspaces.insert_one(&legacy).await.unwrap();
            assert_eq!(f.row().await.to_vec().unwrap(), legacy.to_vec().unwrap());
        }
        let initial = f.candidate().await;
        let initial_row = f.row().await;
        let unrelated = f.unrelated_rows().await;
        let parent = f.store.get_sandbox(&f.parent.id).await.unwrap().unwrap();
        let events = f.store.sandbox_events(&f.parent.id, 0, 10).await.unwrap();
        let peer = peer(&f.database).await;
        let (first, concurrent) = tokio::join!(
            claim(&f.store, &initial, "member-a"),
            claim(&peer, &initial, "member-b"),
        );
        let first = first.unwrap();
        let concurrent = concurrent.unwrap();
        assert_ne!(
            first.is_some(),
            concurrent.is_some(),
            "exactly one transaction must win"
        );
        let first = first.or(concurrent).unwrap();
        let (lease, origin) = f.store.workspace_operation(&first).await.unwrap();
        let first_fence = if admitted { 2 } else { 1 };
        assert_eq!(lease.op_fence, first_fence);
        assert_eq!(origin, 1);
        assert_eq!(first.revision, 2);
        assert_claim_row(&f.row().await, &lease.owner_member, 1, &lease);
        f.store
            .pin_workspace_effect_target(&first, &lease, &parent, &[])
            .await
            .unwrap();
        let target = f
            .row()
            .await
            .get_document("workspace_effect_target")
            .unwrap()
            .clone();
        if admitted {
            assert_eq!(
                lease.deadline_at_ms,
                initial_row["op_lease"]["deadline_at_ms"].as_i64().unwrap()
            );
        }
        assert!(f
            .store
            .due_workspace_work_in(&scope(next_member), &at(0), None, 10)
            .await
            .unwrap()
            .candidates
            .is_empty());
        if renew {
            tokio::time::sleep(Duration::from_millis(25)).await;
            assert!(f
                .store
                .renew_workspace_work(&first, &at(0), &at(15))
                .await
                .unwrap()
                .is_some());
            assert_eq!(f.row().await.get_i64("revision").unwrap(), 2);
            assert!(
                f.row().await["op_lease"]["lease_until_ms"]
                    .as_i64()
                    .unwrap()
                    > lease.lease_until_ms
            );
        }

        // Move only the ordinary expiry in this fixture. Neither the same
        // member nor a peer may claim it while numbered custody is alive.
        let expired = at(-1);
        f.store
            .workspaces
            .update_one(
                doc! {"_id": first.id.as_str()},
                doc! {"$set": {
                    "work_lease_expires_at": &expired, "record.work.lease.expires_at": &expired,
                }},
            )
            .await
            .unwrap();
        let due = f.candidate().await;
        let before = f.snapshot().await;
        for member in [lease.owner_member.as_str(), "another-member"] {
            assert_eq!(claim(&peer, &due, member).await.unwrap(), None);
            assert_eq!(f.snapshot().await, before);
        }

        // Use server expiry from the persisted operation, including renewal.
        let until = f.row().await["op_lease"]["lease_until_ms"]
            .as_i64()
            .unwrap();
        let server_time = f
            .store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(
            (until - server_time).max(0) as u64 + 5,
        ))
        .await;
        let next_member = if next_member == "member-a" {
            lease.owner_member.as_str()
        } else {
            "another-member"
        };
        let successor = claim(&peer, &due, next_member).await.unwrap().unwrap();
        let (next, origin) = f.store.workspace_operation(&successor).await.unwrap();
        assert_eq!(origin, 1);
        assert_eq!(next.op_fence, first_fence + 1);
        assert_eq!(next.deadline_at_ms, lease.deadline_at_ms);
        assert_eq!(successor.revision, 3);
        assert_eq!(successor.profile, first.profile);
        assert_eq!(successor.source, first.source);
        assert_eq!(
            next.effect_keys(first.id.as_str())
                .supervisor_operation_key("initialize-workspace"),
            lease
                .effect_keys(first.id.as_str())
                .supervisor_operation_key("initialize-workspace")
        );
        let row = f.row().await;
        assert_claim_row(&row, next_member, 2, &next);
        assert_eq!(
            row.get_document("workspace_effect_target").unwrap(),
            &target
        );
        let before = f.snapshot().await;
        assert_eq!(claim(&peer, &initial, next_member).await.unwrap(), None);
        assert_eq!(
            peer.renew_workspace_work(&first, &at(0), &at(15))
                .await
                .unwrap(),
            None
        );
        let mut stale = first.clone();
        stale.resolved_commit = Some("b".repeat(40));
        assert_eq!(
            peer.publish_workspace_initialization(&first, &parent, &lease, stale, &at(0))
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(f.snapshot().await, before);
        assert_eq!(
            f.store.sandbox_events(&f.parent.id, 0, 10).await.unwrap(),
            events
        );
        let mut initialized = successor.clone();
        initialized.record_resolved_commit("b".repeat(40)).unwrap();
        let ready = peer
            .publish_workspace_initialization(&successor, &parent, &next, initialized, &at(0))
            .await
            .unwrap();
        assert_eq!(ready.status, WorkspaceStatus::Ready);
        assert_eq!(ready.revision, 4);
        assert!(ready.work.lease.is_none());
        assert_eq!(f.store.get_workspace(&ready.id).await.unwrap(), Some(ready));
        let published = f.store.sandbox_events(&f.parent.id, 0, 10).await.unwrap();
        assert_eq!(&published[..events.len()], events.as_slice());
        assert_eq!(published.len(), events.len() + 1);
        assert_eq!(
            published.last().unwrap().kind,
            SandboxEventKind::WorkspaceReady {
                workspace_id: first.id,
                resolved_commit: "b".repeat(40),
            }
        );
        assert_eq!(f.unrelated_rows().await, unrelated);
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn create_workspace_mongo_binding_refuses_before_decoding_and_leaves_both_rows_intact() {
    let f = ClaimFixture::new().await;
    let row = legacy_workspace();
    f.store.workspaces.insert_one(&row).await.unwrap();
    let candidate = f.candidate().await;
    let valid = doc! {
        "op_id": "workspace:wks_workspace_format_pin:create", "op_kind": "create_workspace",
        "op_fence": 1_i32, "owner_member": "workspace-admission",
        "lease_until_ms": 0_i64, "deadline_at_ms": 180_000_i64, "phase": "executing",
    };
    let mut explicit_origin = valid.clone();
    explicit_origin.insert("admitted_fence", 1_i32);
    let mut null_origin = valid.clone();
    null_origin.insert("admitted_fence", Bson::Null);
    let mut exhausted = valid.clone();
    exhausted.insert("op_fence", i64::MAX);
    let mut wrong_kind = valid.clone();
    wrong_kind.insert("op_kind", "remove_workspace");
    let mut unknown_phase = valid.clone();
    unknown_phase.insert("phase", "unknown");
    for (operation, binding, expected) in [
        (Some(Bson::Null), Some(Bson::Null), Ok(None)),
        (None, Some(Bson::Null), Ok(None)),
        (Some(Bson::Null), None, Err("corrupt")),
        (Some(Bson::Document(unknown_phase)), None, Err("corrupt")),
        (Some(Bson::Document(explicit_origin)), None, Ok(None)),
        (Some(Bson::Document(null_origin)), None, Ok(None)),
        (Some(Bson::Document(wrong_kind)), None, Ok(None)),
        (Some(Bson::Document(exhausted)), None, Err("conflict")),
    ] {
        let mut input = row.clone();
        input.extend(operation.map(|operation| ("op_lease".to_owned(), operation)));
        input.extend(binding.map(|binding| ("workspace_operation_claim".to_owned(), binding)));
        f.store
            .workspaces
            .replace_one(doc! {"_id": candidate.id.id.as_str()}, input)
            .await
            .unwrap();
        let before = f.snapshot().await;
        let result = claim(&f.store, &candidate, "member-a").await;
        match expected {
            Ok(None::<Workspace>) => assert_eq!(result.unwrap(), None),
            Err("corrupt") => assert!(
                matches!(result, Err(SandboxStoreError::Corrupt(_))),
                "{result:?}"
            ),
            Err("conflict") => assert_eq!(result, Err(SandboxStoreError::Conflict)),
            _ => unreachable!(),
        }
        assert_eq!(f.snapshot().await, before);
    }
    let mut input = row;
    input.insert("op_lease", valid);
    f.store
        .workspaces
        .replace_one(doc! {"_id": candidate.id.id.as_str()}, input)
        .await
        .unwrap();
    let claimed = claim(&f.store, &candidate, "member-a")
        .await
        .unwrap()
        .unwrap();
    let (lease, origin) = f.store.workspace_operation(&claimed).await.unwrap();
    assert_eq!(lease.op_fence, 2);
    assert_eq!(origin, 1);
    assert_claim_row(&f.row().await, "member-a", 1, &lease);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn create_workspace_mongo_claim_aborts_between_leases_and_handles_unknown_commit() {
    let f = ClaimFixture::new().await;
    f.store
        .workspaces
        .insert_one(legacy_workspace())
        .await
        .unwrap();
    let candidate = f.candidate().await;
    let before = f.snapshot().await;
    let admin = f.client.database("admin");
    let app = format!("workspace-claim-{}", uuid::Uuid::new_v4());
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    options.app_name = Some(app.clone());
    let writer = MongoSandboxStore::open(&Client::with_options(options).unwrap(), &f.database)
        .await
        .unwrap();
    let set_failpoint = |mode: Bson, data: Document| {
        admin.run_command(doc! {
            "configureFailPoint": "failCommand", "mode": mode, "data": data,
        })
    };
    let namespace = f.store.workspaces.namespace().to_string();
    let configured = set_failpoint(Bson::Document(doc! {"times": 1_i32}), doc! {
        "failCommands": ["update"], "namespace": &namespace, "appName": &app, "errorCode": 2_i32,
    }).await.unwrap();
    let result = claim(&writer, &candidate, "member-a").await;
    let cleared = set_failpoint("off".into(), doc! {}).await.unwrap();
    let entries = |row: &Document| {
        row.get_i64("count")
            .or_else(|_| row.get_i32("count").map(i64::from))
            .unwrap()
    };
    assert_eq!(entries(&cleared), entries(&configured) + 1);
    assert!(
        matches!(result, Err(SandboxStoreError::Unavailable(_))),
        "{result:?}"
    );
    assert_eq!(f.snapshot().await, before);

    set_failpoint("alwaysOn".into(), doc! {
        "failCommands": ["commitTransaction"], "appName": &app,
        "writeConcernError": {"code": 64_i32, "codeName": "WriteConcernFailed", "errmsg": "fixture commit acknowledgement"},
        "errorLabels": ["UnknownTransactionCommitResult"],
    }).await.unwrap();
    let result = claim(&writer, &candidate, "member-a").await;
    set_failpoint("off".into(), doc! {}).await.unwrap();
    assert!(
        matches!(result, Err(SandboxStoreError::Unavailable(_))),
        "{result:?}"
    );

    // The failpoint can return before this commit becomes majority-visible.
    // Order the independent read after the commit before checking the pair.
    crate::store::test_visibility::majority_barrier(&f.client, &f.database).await;
    let row = f
        .store
        .workspaces
        .find_one(doc! {"_id": candidate.id.id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
        .unwrap();
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(lease.op_fence, 1);
    assert_eq!(row.get_i64("revision").unwrap(), 2);
    assert_claim_row(&row, "member-a", 1, &lease);
    assert_eq!(claim(&f.store, &candidate, "member-b").await.unwrap(), None);
    assert_eq!(f.row().await.to_vec().unwrap(), row.to_vec().unwrap());
    f.close().await;
}
