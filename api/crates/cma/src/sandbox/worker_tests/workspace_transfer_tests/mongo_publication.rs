use super::*;
use crate::store::{MongoSandboxStore, WorkspacePublicationGate, WORKSPACE_PUBLICATION_GATE};
use futures_util::FutureExt as _;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    ClaimedWork, SandboxTransactionStore, WorkAuthority, WorkspaceAdmission,
    WorkspaceAdmissionKind, WorkspaceAdmissionResult, WorkspaceAdmissionStore, WORK_LEASE_SECONDS,
};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::InitializeWorkspaceRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::RuntimeObservation;
use mongodb::bson::{doc, Document};
use mongodb::Client;
use std::sync::Mutex;
use tokio::sync::Notify;

#[path = "mongo_publication/renewal.rs"]
mod renewal;

struct RecordingBackend {
    backend: InMemoryHostedBackend,
    initializations: Arc<Mutex<Vec<InitializeWorkspaceRequest>>>,
    initialization_gate: Option<Arc<renewal::InitializationGate>>,
}

#[async_trait::async_trait]
impl HostedBackend for RecordingBackend {
    async fn provision(&self, _: ProviderSandboxRequest) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("Workspace publication must use the retained runtime")
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.backend.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.backend.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if let HostedMutation::InitializeWorkspace(initialize) = request {
            self.initializations
                .lock()
                .unwrap()
                .push(initialize.clone());
        }
        let result = self.backend.exchange_mutation(handle, request).await;
        if let (HostedMutation::InitializeWorkspace(_), Some(gate)) =
            (request, &self.initialization_gate)
        {
            gate.hold_reply().await;
        }
        result
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Workspace publication must retain the parent runtime")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublicationRace {
    Uncontested,
    PeriodicRenewal,
    ParentRetires,
    LeaseExpires,
    SuccessorClaims,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn setup_and_prepared_completion_obey_parent_commit_order() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    for prepared in [false, true] {
        for race in [
            PublicationRace::Uncontested,
            PublicationRace::ParentRetires,
            PublicationRace::LeaseExpires,
            PublicationRace::SuccessorClaims,
        ] {
            exercise_publication(&admin, &uri, prepared, race).await;
        }
    }
}

async fn exercise_publication(admin: &Client, uri: &str, prepared: bool, race: PublicationRace) {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    // Provisioning with a supplied credential has no unsettled provider mint
    // for operator retirement to reconcile. Deliver that exact material to the
    // retained runtime before importing the Sandbox into Mongo.
    let supplied_credential = (race == PublicationRace::ParentRetires).then(|| {
        ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap()
    });
    let (pools, mut parent, mut workspace, completed, _) =
        owned(&harness, supplied_credential.as_ref()).await;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    workspace.work.ready_at = at.clone();
    if !prepared {
        workspace.id = layer2_core::WorkspaceId("wks_publication_cold".into());
        workspace.name = "publication-cold".into();
        workspace.path = "/home/cma/publication-cold".into();
    }
    if race == PublicationRace::PeriodicRenewal {
        workspace.work.execution = None;
    }
    let binding = parent.runtime.as_ref().unwrap();
    let retained_home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let home_identity = retained_home.identity().unwrap();
    let boot = binding.boot_id.as_deref().unwrap();
    let generation = binding.provision_generation.unwrap();
    let status = harness
        .backend
        .exchange(
            &RuntimeHandle::new(&binding.runtime_id),
            RequestFrame::RuntimeStatus(layer3_adapter::RuntimeStatusRequest {
                sandbox_id: parent.id.to_string(),
                generation,
                home_identity: home_identity.clone(),
            }),
        )
        .await
        .unwrap();
    let ResponseFrame::RuntimeStatus(status) = status else {
        panic!("expected the retained runtime status");
    };
    assert_eq!(status.boot_id, boot);
    assert_eq!(status.home_identity, home_identity);
    assert_eq!(generation, parent.lifecycle.runtime_generation_high_water);

    let name = format!("cma_worker_ready_{}", uuid::Uuid::new_v4().simple());
    let gate = Arc::new(WorkspacePublicationGate::default());
    let client = Client::with_uri_str(uri).await.unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let peer = MongoSandboxStore::open(admin, &name)
        .await
        .unwrap()
        .enable_agent_ownership("retirement-fixture".into())
        .await
        .unwrap();
    let database = admin.database(&name);
    // The prepared fixture was updated in memory. Its first Mongo publication
    // starts at revision one with the same runtime and numbered operation.
    parent.revision = 1;
    let parent_lease = parent.in_flight_operation().unwrap().clone();
    store.create_sandbox(parent.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {
                "shard_id": i32::from(shard),
                "op_lease": mongodb::bson::serialize_to_bson(&parent_lease).unwrap(),
            }},
        )
        .await
        .unwrap();
    let admission = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: at,
        })
        .await
        .unwrap();
    let WorkspaceAdmissionResult::Created(workspace) = admission else {
        panic!("expected a newly admitted Workspace");
    };
    let parent = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(parent.in_flight_operation(), Some(&parent_lease));
    let initializations = Arc::new(Mutex::new(Vec::new()));
    let initialization_gate = (race == PublicationRace::PeriodicRenewal)
        .then(|| Arc::new(renewal::InitializationGate::default()));
    let runtime = CodexAdapter::with_backend(
        RecordingBackend {
            backend: harness.backend.clone(),
            initializations: initializations.clone(),
            initialization_gate: initialization_gate.clone(),
        },
        CodexSandboxSpec::default(),
    )
    .with_home_volumes(pools);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(runtime),
        },
        WorkspaceWorkerConfig::new("publication", "test"),
    );

    let mut agent_wake = Box::pin(store.agent_admitted.notified());
    let mut parent_wake = Box::pin(store.agent_parent_ready.notified());
    let mut access_wake = Box::pin(store.access_admitted.notified());
    agent_wake.as_mut().enable();
    parent_wake.as_mut().enable();
    access_wake.as_mut().enable();

    let resolved_commit = completed.prepare.resolved_commit.clone();
    let mut pending = if prepared {
        let claimed = claim(&store, &workspace, "publication").await;
        let (lease, _) = store.workspace_operation(&claimed).await.unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        assert_eq!(lease.owner_member, "publication");
        let worker = worker.clone();
        let store = store.clone();
        let parent = parent.clone();
        tokio::spawn(WORKSPACE_PUBLICATION_GATE.scope(gate.clone(), async move {
            let authority = WorkAuthority::new(
                ClaimedWork::Workspace(Box::new(claimed.clone())),
                tokio::time::Instant::now(),
            )
            .with_parent(parent.clone())?;
            authority
                .run(
                    Box::pin(worker.complete_prepared(&claimed, &parent, completed, now)),
                    || {
                        let at = rfc3339_at(SystemTime::now());
                        let until =
                            rfc3339_at(SystemTime::now() + Duration::from_secs(WORK_LEASE_SECONDS));
                        let store = &store;
                        let claimed = &claimed;
                        async move { store.renew_workspace_authority(claimed, &at, &until).await }
                    },
                )
                .await
        }))
    } else {
        let worker = worker.clone();
        let id = workspace.id.clone();
        tokio::spawn(WORKSPACE_PUBLICATION_GATE.scope(gate.clone(), async move {
            let progressed = worker.run_one(&id, SystemTime::now()).await?;
            assert!(progressed, "Workspace must reach guarded publication");
            Ok(())
        }))
    };
    let workspaces = database.collection::<Document>("workspaces");
    if let Some(gate) = initialization_gate {
        gate.wait_for_renewal(&mut pending, &workspaces, &workspace, &initializations)
            .await;
    }
    tokio::time::timeout(Duration::from_secs(15), async {
        tokio::select! {
            () = gate.entered.notified() => (),
            result = &mut pending => panic!(
                "completion finished before publication: prepared={prepared}, race={race:?}, result={result:?}"
            ),
        }
    }).await.expect("worker must reach the terminal publication gate");
    let claimed = peer.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(claimed.status, WorkspaceStatus::Preparing);
    assert_eq!(claimed.work.lease.as_ref().unwrap().holder, "publication");
    let row = workspaces
        .find_one(doc! {"_id": workspace.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    let originating_fence = lease.originating_fence();
    let target = row.get_document("workspace_effect_target").unwrap();
    assert_eq!(target.get_str("operation").unwrap(), lease.op_id);
    assert_eq!(target.get_str("boot").unwrap(), boot);
    assert_eq!(target.get_str("home").unwrap(), home_identity);
    let mut expected_workspace = claimed.clone();
    let mut expected_parent = parent.status;
    match race {
        PublicationRace::Uncontested | PublicationRace::PeriodicRenewal => {}
        PublicationRace::ParentRetires => {
            assert_eq!(parent.status, SandboxStatus::Provisioning);
            assert!(!parent.credential.source.is_managed());
            let at = rfc3339_at(SystemTime::now());
            // The in-memory provider assigns a handle unrelated to the native
            // claim. It must remain protected until its exact debt is present.
            assert!(matches!(
                peer.admit_operator_retirement(&parent, &at).await,
                Err(SandboxStoreError::Corrupt(_))
            ));
            assert_eq!(
                peer.get_sandbox(&parent.id).await.unwrap(),
                Some(parent.clone())
            );
            assert_eq!(
                peer.get_workspace(&workspace.id).await.unwrap(),
                Some(claimed.clone())
            );
            record_migrated_home(&database, &parent).await;
            let retired = peer.admit_operator_retirement(&parent, &at).await.unwrap();
            let retirement = retired.in_flight_operation().unwrap();
            assert_eq!(retirement.op_kind, MajorOpKind::RetireSandbox);
            assert_eq!(retirement.phase, OpExecPhase::Executing);
            assert!(retirement.op_fence > parent_lease.op_fence);
            expected_parent = SandboxStatus::Retiring;
            assert_eq!(retired.status, expected_parent);
            assert_eq!(peer.get_sandbox(&parent.id).await.unwrap(), Some(retired));
            expected_workspace = peer.get_workspace(&workspace.id).await.unwrap().unwrap();
            assert_eq!(expected_workspace.status, WorkspaceStatus::Removed);
            assert_eq!(expected_workspace.revision, claimed.revision + 1);
            assert!(expected_workspace.work.lease.is_none());
        }
        PublicationRace::LeaseExpires | PublicationRace::SuccessorClaims => {
            let mut expiration = doc! {"op_lease.lease_until_ms": 0_i64};
            if race == PublicationRace::SuccessorClaims {
                let expired = rfc3339_at(SystemTime::now() - Duration::from_secs(1));
                expiration.insert("record.work.lease.expires_at", expired.clone());
                expiration.insert("work_lease_expires_at", expired);
            }
            let changed = workspaces
                .update_one(
                    doc! {"_id": workspace.id.as_str(), "op_lease.owner_member": &lease.owner_member},
                    doc! {"$set": expiration},
                ).await.unwrap();
            assert_eq!(changed.modified_count, 1);
            if race == PublicationRace::SuccessorClaims {
                expected_workspace = claim(&peer, &workspace, "successor").await;
                let (successor, admitted_fence) =
                    peer.workspace_operation(&expected_workspace).await.unwrap();
                assert_eq!(successor.op_id, lease.op_id);
                assert_eq!(admitted_fence, originating_fence);
                assert!(successor.op_fence > lease.op_fence);
                // The final peer read returns the serialized aggregate.
                expected_workspace.hydrate_operation_lease(None);
            }
        }
    }
    gate.released.notify_one();
    let result = pending.await.unwrap();
    let stored = peer.get_workspace(&workspace.id).await.unwrap().unwrap();
    let events = peer.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let ready_events = events.iter().filter(|event| {
        matches!(&event.kind, SandboxEventKind::WorkspaceReady {workspace_id, ..} if workspace_id == &workspace.id)
    }).count();
    let published = matches!(
        race,
        PublicationRace::Uncontested | PublicationRace::PeriodicRenewal
    );
    if published {
        result.unwrap();
        assert_eq!(stored.status, WorkspaceStatus::Ready);
        assert!(stored.work.lease.is_none());
        if race == PublicationRace::PeriodicRenewal {
            assert_eq!(stored.revision, workspace.revision + 3);
            assert_eq!(stored.work.execution, Some(Default::default()));
        }
        if prepared {
            assert_eq!(
                stored.resolved_commit.as_deref(),
                Some(resolved_commit.as_str())
            );
        }
        assert!(!worker
            .run_one(&workspace.id, SystemTime::now())
            .await
            .unwrap());
    } else {
        assert_eq!(result, Err(SandboxStoreError::Conflict), "race={race:?}");
        assert_eq!(stored, expected_workspace);
    }
    assert_eq!(ready_events, usize::from(published));
    assert_eq!(
        events.iter().filter(|event| {
            matches!(&event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id)
        }).count(),
        usize::from(race == PublicationRace::ParentRetires)
    );
    assert_eq!(agent_wake.as_mut().now_or_never().is_some(), published);
    assert_eq!(parent_wake.as_mut().now_or_never().is_some(), published);
    assert_eq!(access_wake.as_mut().now_or_never().is_some(), published);
    {
        let initializations = initializations.lock().unwrap();
        assert_eq!(initializations.len(), usize::from(!prepared));
        if let Some(request) = initializations.first() {
            let provenance = request.provenance.as_ref().unwrap();
            assert_eq!(
                request.request.workspace.workspace_id,
                workspace.id.as_str()
            );
            assert_eq!(request.authority_fence, lease.op_fence);
            assert_eq!(provenance.originating_fence, originating_fence);
            assert_eq!(provenance.runtime.boot_id, boot);
            assert_eq!(provenance.runtime.home_identity, home_identity);
        }
    }
    assert_eq!(
        peer.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        expected_parent
    );
    database.drop().await.unwrap();
}

async fn record_migrated_home(database: &mongodb::Database, parent: &Sandbox) {
    let fence = parent.in_flight_operation().unwrap().op_fence;
    let key = layer2_core::DeterministicKeyTree::new(parent.id.as_str(), "", fence)
        .compensation_debt_key(layer2_core::CompensationDebtKind::HomeStorageRelease);
    let home = parent.lifecycle.home.as_ref().unwrap();
    let payload = doc! {
        "legacy_runtime": mongodb::bson::serialize_to_bson(parent.runtime.as_ref().unwrap()).unwrap(),
        "legacy_home": mongodb::bson::serialize_to_bson(home).unwrap(),
        "home_pvc": &home.receipt.as_ref().unwrap().storage_reference,
    };
    database
        .collection::<Document>("outbox_debts")
        .insert_one(doc! {
            "_id": &key, "debt_key": &key, "sandbox_id": parent.id.as_str(),
            "owner_id": parent.owner.as_str(), "kind": "home_storage_release",
            "op_fence": i64::try_from(fence).unwrap(), "payload": payload,
            "status": "pending", "attempts": 0_i32,
            "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
        })
        .await
        .unwrap();
}

async fn claim(store: &MongoSandboxStore, workspace: &Workspace, holder: &str) -> Workspace {
    let now = SystemTime::now();
    store
        .claim_workspace_work(
            &workspace.id,
            holder,
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(WORK_LEASE_SECONDS)),
        )
        .await
        .unwrap()
        .unwrap()
}
