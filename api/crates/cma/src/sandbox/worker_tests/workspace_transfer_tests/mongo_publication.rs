use super::*;
use crate::store::MongoSandboxStore;
use futures_util::FutureExt as _;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    ClaimedWork, SandboxTransaction, SandboxTransactionStore, WorkAuthority, WorkspaceAdmission,
    WorkspaceAdmissionKind, WorkspaceAdmissionResult, WorkspaceAdmissionStore, WORK_LEASE_SECONDS,
};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::InitializeWorkspaceRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::RuntimeObservation;
use mongodb::bson::{doc, Document};
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::{options::ClientOptions, Client};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use tokio::sync::Notify;

#[derive(Default)]
struct PublicationGate {
    held: AtomicBool,
    entered: Notify,
    released: Mutex<bool>,
    release: Condvar,
}

impl PublicationGate {
    fn observe(&self, event: CommandEvent) {
        let CommandEvent::Started(event) = event else {
            return;
        };
        // Hold the first read of the terminal transaction before it can
        // establish its snapshot or take the parent write lock.
        if event.command.get_str("find").ok() == Some("workspaces")
            && event.command.get_str("comment").ok() == Some("lifecycle.read_fence")
            && event.command.get_bool("startTransaction").ok() == Some(true)
            && !self.held.swap(true, Ordering::SeqCst)
        {
            self.entered.notify_one();
            let (released, _) = self
                .release
                .wait_timeout_while(
                    self.released.lock().unwrap(),
                    Duration::from_secs(15),
                    |released| !*released,
                )
                .unwrap();
            assert!(*released, "publication gate must be released");
        }
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.release.notify_one();
    }
}

struct RecordingBackend {
    backend: InMemoryHostedBackend,
    initializations: Arc<Mutex<Vec<InitializeWorkspaceRequest>>>,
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
        self.backend.exchange_mutation(handle, request).await
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Workspace publication must retain the parent runtime")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublicationRace {
    Uncontested,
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
    let (pools, parent, mut workspace, completed, _) = owned(&harness).await;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    workspace.work.ready_at = at.clone();
    if !prepared {
        workspace.id = layer2_core::WorkspaceId("wks_publication_cold".into());
        workspace.name = "publication-cold".into();
        workspace.path = "/home/cma/publication-cold".into();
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
    let gate = Arc::new(PublicationGate::default());
    let observe = gate.clone();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler =
        Some(EventHandler::callback(move |event| observe.observe(event)));
    let client = Client::with_options(options).unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let peer = MongoSandboxStore::open(admin, &name).await.unwrap();
    let database = admin.database(&name);
    store.create_sandbox(parent.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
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
    let initializations = Arc::new(Mutex::new(Vec::new()));
    let runtime = CodexAdapter::with_backend(
        RecordingBackend {
            backend: harness.backend.clone(),
            initializations: initializations.clone(),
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
        tokio::spawn(async move {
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
        })
    } else {
        let worker = worker.clone();
        let id = workspace.id.clone();
        tokio::spawn(async move {
            let progressed = worker.run_one(&id, SystemTime::now()).await?;
            assert!(progressed, "Workspace must reach guarded publication");
            Ok(())
        })
    };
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
    let (lease, originating_fence) = peer.workspace_operation(&claimed).await.unwrap();
    let workspaces = database.collection::<Document>("workspaces");
    let row = workspaces
        .find_one(doc! {"_id": workspace.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let target = row.get_document("workspace_effect_target").unwrap();
    assert_eq!(target.get_str("operation").unwrap(), lease.op_id);
    assert_eq!(target.get_str("boot").unwrap(), boot);
    assert_eq!(target.get_str("home").unwrap(), home_identity);
    let mut expected_workspace = claimed.clone();
    let mut expected_parent = parent.status;
    match race {
        PublicationRace::Uncontested => {}
        PublicationRace::ParentRetires => {
            let mut retired = parent.clone();
            let at = rfc3339_at(SystemTime::now());
            let lease = ActiveOpLease::successor(
                parent.operation_lease(),
                format!("retire:{}", parent.id),
                MajorOpKind::RetireSandbox,
                "fixture-worker".into(),
                mongodb::bson::DateTime::now().timestamp_millis(),
            )
            .unwrap();
            retired.begin_retirement(at.clone(), lease.clone()).unwrap();
            peer.commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: parent.revision,
                sandbox: Box::new(retired),
                event_at: at,
                event: SandboxEventKind::StatusChanged {
                    from: parent.status,
                    to: SandboxStatus::Retiring,
                },
            })
            .await
            .unwrap();
            let admitted = database
                .collection::<Document>("sandboxes")
                .update_one(
                    doc! {"_id": parent.id.as_str(), "status": "retiring"},
                    doc! {"$set": {"op_lease": mongodb::bson::serialize_to_document(&lease).unwrap()}},
                )
                .await
                .unwrap();
            assert_eq!(admitted.matched_count, 1);
            expected_parent = SandboxStatus::Retiring;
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
            }
        }
    }
    gate.release();
    let result = pending.await.unwrap();
    let stored = peer.get_workspace(&workspace.id).await.unwrap().unwrap();
    let events = peer.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let ready_events = events.iter().filter(|event| {
        matches!(&event.kind, SandboxEventKind::WorkspaceReady {workspace_id, ..} if workspace_id == &workspace.id)
    }).count();
    let published = race == PublicationRace::Uncontested;
    if published {
        result.unwrap();
        assert_eq!(stored.status, WorkspaceStatus::Ready);
        assert!(stored.work.lease.is_none());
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

impl crate::sandbox::worker::native_create::ColdCreateReceipt {
    pub(crate) fn launch_repair_fixture(
        parent: Sandbox,
        credential: layer2_core::sandbox::SandboxCredentialAuthority,
        bootstrap: layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        (id, profile): (
            layer2_core::WorkspaceId,
            layer2_core::profiles::WorkspaceProfileSnapshot,
        ),
    ) -> Self {
        Self {
            parent,
            credential,
            bootstrap,
            workspace: crate::sandbox::worker::native_create::ColdWorkspaceSeed { id, profile },
        }
    }
}
