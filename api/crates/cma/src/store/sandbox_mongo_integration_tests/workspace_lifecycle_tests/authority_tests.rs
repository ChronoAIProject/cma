use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, QuiescenceTarget};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use std::time::{Duration, SystemTime};

mod claim_contract_tests;
mod credential_tests;
mod floor_tests;
#[cfg(unix)]
mod process_loss;
mod publication_tests;
mod renewal_tests;
mod snapshot_tests;
mod snapshot_unknown_tests;

#[derive(Clone, Copy)]
enum Kind {
    Sandbox,
    Workspace,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Self::Sandbox => "sbx_server_claim",
            Self::Workspace => "wks_server_claim",
        }
    }

    fn rows(self, store: &MongoSandboxStore) -> &mongodb::Collection<Document> {
        match self {
            Self::Sandbox => &store.sandboxes,
            Self::Workspace => &store.workspaces,
        }
    }

    async fn claim(
        self,
        store: &MongoSandboxStore,
        holder: &str,
        now: String,
        until: String,
    ) -> Result<Option<u64>, SandboxStoreError> {
        match self {
            Self::Sandbox => {
                let Some(current) = self.sandbox_operation(store).await? else {
                    return Ok(None);
                };
                let epoch = if current.lease.owner_member == holder {
                    current.owner_epoch
                } else {
                    current.owner_epoch + 1
                };
                match store
                    .sandbox_phases("provisioning")
                    .claim_expired_operation(&current, holder, epoch)
                    .await?
                {
                    Confirmed::Applied(next) | Confirmed::Replayed(next) => {
                        Ok(Some(next.lease.op_fence))
                    }
                    Confirmed::StaleFence | Confirmed::Superseded => Ok(None),
                }
            }
            Self::Workspace => {
                let Some(workspace) = store.get_workspace(&WorkspaceId(self.id().into())).await?
                else {
                    return Ok(None);
                };
                let shard_id = layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str());
                let candidate = ScopedCandidate {
                    sandbox_id: workspace.sandbox_id.clone(),
                    id: workspace,
                    shard_id,
                    placement_revision: 1,
                };
                let scope = WorkScope {
                    member_instance_id: holder,
                    protocol: PROTOCOL_VERSION,
                    buckets: &[shard_id],
                    placement_revision: candidate.placement_revision,
                };
                let Some(claimed) = store
                    .claim_workspace_work_in(&scope, &candidate, now, until)
                    .await?
                else {
                    return Ok(None);
                };
                let (lease, _) = store.workspace_operation(&claimed).await?;
                assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
                assert_eq!(lease.owner_member, holder);
                Ok(Some(lease.op_fence))
            }
        }
    }

    async fn sandbox_operation(
        self,
        store: &MongoSandboxStore,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        let id = SandboxId(self.id().into());
        store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
    }

    fn first_fence(self) -> u64 {
        match self {
            Self::Sandbox => 2,
            Self::Workspace => 1,
        }
    }

    async fn expire(self, store: &MongoSandboxStore) {
        let expired = at(-1);
        self.set(
            store,
            match self {
                Self::Sandbox => doc! {"op_lease.lease_until_ms": 0_i64},
                Self::Workspace => doc! {
                    "op_lease.lease_until_ms": 0_i64,
                    "work_lease_expires_at": &expired, "record.work.lease.expires_at": &expired,
                },
            },
        )
        .await;
    }

    async fn set_due(self, store: &MongoSandboxStore, offset: i64) {
        let due = at(offset);
        let due_ms = mongodb::bson::DateTime::parse_rfc3339_str(&due)
            .unwrap()
            .timestamp_millis();
        self.set(
            store,
            match self {
                Self::Sandbox => doc! {"op_retry_at_ms": due_ms},
                Self::Workspace => doc! {"work_ready_at": &due, "record.work.ready_at": &due},
            },
        )
        .await;
    }

    async fn row(self, store: &MongoSandboxStore) -> Document {
        self.rows(store)
            .find_one(doc! {"_id":self.id()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn set(self, store: &MongoSandboxStore, fields: Document) {
        self.rows(store)
            .update_one(doc! {"_id":self.id()}, doc! {"$set":fields})
            .await
            .unwrap();
    }
}

fn at(offset: i64) -> String {
    let delta = Duration::from_secs(offset.unsigned_abs());
    layer2_core::rfc3339_at(if offset < 0 {
        SystemTime::now() - delta
    } else {
        SystemTime::now() + delta
    })
}

async fn seed(store: &MongoSandboxStore) {
    let parent = provisioning_sandbox(Kind::Sandbox.id());
    store.create_sandbox(parent.clone()).await.unwrap();
    let now = store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .unwrap();
    let mut lease = ActiveOpLease::successor(
        None,
        "fixture-sandbox-provision".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-admission".into(),
        now,
    )
    .unwrap();
    lease.lease_until_ms = 0;
    let target = QuiescenceTarget::Allocation {
        allocation_id: parent.id.to_string(),
        claim: None,
        controller: None,
    };
    Kind::Sandbox
        .set(
            store,
            doc! {
                "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
                "owner_epoch": 1_i64,
                "runtime_generation": 0_i64,
                "op_attempt": 0_i64,
                "op_quiescence_target": mongodb::bson::serialize_to_document(&target).unwrap(),
            },
        )
        .await;
    seed_workspace(store, &parent).await;
}

async fn seed_workspace(store: &MongoSandboxStore, parent: &Sandbox) {
    // Direct fixture insertion does not install the placement required by scoped claims.
    let shard = i32::from(layer2_core::sandbox_shard_id(parent.id.as_str()));
    let placed = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": shard}},
        )
        .await
        .unwrap();
    assert_eq!(placed.matched_count, 1);
    store
        .create_workspace(workspace(parent, Kind::Workspace.id(), "server-claim"))
        .await
        .unwrap();
}

async fn captured_workspace(store: &MongoSandboxStore) -> Workspace {
    // Capture the aggregate and its numbered custody from the same read.
    let row = Kind::Workspace.row(store).await;
    let mut workspace = crate::store::workspaces::read_workspace(&row).unwrap();
    let lease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    workspace.hydrate_operation_lease(Some(lease));
    workspace
}

async fn peer(name: &str) -> MongoSandboxStore {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    MongoSandboxStore::open(&client, name).await.unwrap()
}

fn refused(result: Result<Option<u64>, SandboxStoreError>) {
    assert!(
        matches!(result, Ok(None) | Err(SandboxStoreError::Conflict)),
        "{result:?}"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn independent_workers_cannot_steal_live_or_future_sandbox_workspace_work() {
    let (client, name) = database("work_server_authority").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    seed(&first).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        kind.set_due(&first, 120).await;
        let before = kind.row(&first).await;
        refused(kind.claim(&first, "delayed", at(-60), at(-30)).await);
        assert_eq!(kind.row(&second).await, before);

        kind.set_due(&first, -1).await;
        let (left, right) = tokio::join!(
            kind.claim(&first, "first", at(0), at(60)),
            kind.claim(&second, "second", at(0), at(60)),
        );
        let claims = [left.unwrap(), right.unwrap()];
        assert_eq!(
            claims.into_iter().flatten().collect::<Vec<_>>(),
            vec![kind.first_fence()]
        );
        let held = kind.row(&first).await;
        refused(kind.claim(&second, "ahead", at(120), at(180)).await);
        assert_eq!(kind.row(&first).await, held);

        kind.expire(&first).await;
        assert_eq!(
            kind.claim(&second, "successor", at(0), at(60))
                .await
                .unwrap(),
            Some(kind.first_fence() + 1)
        );
        kind.expire(&first).await;
        kind.set_due(&first, 120).await;
        let scheduled = kind.row(&first).await;
        refused(kind.claim(&first, "ahead", at(180), at(240)).await);
        assert_eq!(kind.row(&second).await, scheduled);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn delayed_acquisition_write_cannot_install_an_expired_requested_lease() {
    let (admin, name) = database("work_delayed_authority").await;
    let app = format!("work-claim-{}", uuid::Uuid::new_v4());
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    seed(&store).await;
    let failpoint_count = |reply: &Document| {
        reply
            .get_i64("count")
            .or_else(|_| reply.get_i32("count").map(i64::from))
            .unwrap()
    };
    let admin_db = admin.database("admin");
    for kind in [Kind::Sandbox, Kind::Workspace] {
        let before = kind.row(&store).await;
        let configured = admin_db
            .run_command(doc! {
                "configureFailPoint":"failCommand","mode":{"times":1_i32},
                "data":{"failCommands":["update"],"appName":&app,
                    "blockConnection":true,"blockTimeMS":2200_i32}
            })
            .await
            .unwrap();
        let result = kind.claim(&store, "delayed", at(0), at(1)).await;
        let disabled = admin_db
            .run_command(doc! {
                "configureFailPoint":"failCommand","mode":"off"
            })
            .await
            .unwrap();
        assert_eq!(failpoint_count(&disabled), failpoint_count(&configured) + 1);
        match kind {
            Kind::Sandbox => {
                assert_eq!(result.unwrap(), Some(kind.first_fence()));
                let custody = kind.sandbox_operation(&store).await.unwrap().unwrap();
                assert_eq!(custody.lease.owner_member, "delayed");
                assert_eq!(
                    store
                        .sandbox_phases("provisioning")
                        .confirm_claim(&custody)
                        .await
                        .unwrap(),
                    Confirmed::Applied(())
                );
                assert_ne!(kind.row(&store).await, before);
            }
            Kind::Workspace => {
                refused(result);
                assert_eq!(kind.row(&store).await, before);
                assert_eq!(
                    kind.claim(&store, "fresh", at(0), at(60)).await.unwrap(),
                    Some(kind.first_fence())
                );
            }
        }
    }
    admin.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn malformed_work_due_times_refuse_without_advancing_authority() {
    let (client, name) = database("work_corrupt_authority").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    seed(&first).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        if matches!(kind, Kind::Sandbox) {
            kind.expire(&first).await;
        }
        for bad in [
            Bson::String("2000-99-01T00:00:00Z".into()),
            Bson::String(String::new()),
            Bson::Boolean(false),
            Bson::Array(vec![Bson::String(at(-1))]),
        ] {
            let fields = match kind {
                Kind::Sandbox => doc! {"op_retry_at_ms": bad},
                Kind::Workspace => doc! {"work_ready_at": bad.clone(), "record.work.ready_at": bad},
            };
            kind.set(&first, fields).await;
            let before = kind.row(&first).await;
            assert!(!matches!(
                kind.claim(&second, "invalid", at(0), at(60)).await,
                Ok(Some(_))
            ));
            assert_eq!(kind.row(&first).await, before);
        }
        kind.set_due(&first, -60).await;
        assert_eq!(
            kind.claim(&second, "fresh", at(0), at(60)).await.unwrap(),
            Some(kind.first_fence())
        );
        for bad in [
            Bson::String("2000-99-01T00:00:00Z".into()),
            Bson::String(String::new()),
            Bson::Boolean(false),
            Bson::Array(vec![Bson::String(at(-1))]),
            Bson::Array(vec![Bson::String(at(60))]),
        ] {
            let fields = match kind {
                Kind::Sandbox => doc! {"op_lease.lease_until_ms": bad},
                Kind::Workspace => {
                    doc! {"work_lease_expires_at": bad.clone(), "record.work.lease.expires_at": bad}
                }
            };
            kind.set(&first, fields).await;
            let before = kind.row(&first).await;
            assert!(!matches!(
                kind.claim(&second, "invalid", at(120), at(180)).await,
                Ok(Some(_))
            ));
            assert_eq!(kind.row(&first).await, before);
        }
        kind.expire(&first).await;
        assert_eq!(
            kind.claim(&second, "successor", at(0), at(60))
                .await
                .unwrap(),
            Some(kind.first_fence() + 1)
        );
    }
    client.database(&name).drop().await.unwrap();
}
