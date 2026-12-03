use std::sync::Mutex;

use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::workspace_worker::{WorkspaceWorker, WorkspaceWorkerDependencies};
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::{SandboxEventStore, WorkspaceStore, WorkspaceWorkerStore};
use layer2_core::sandbox::{
    CreateInlineWorkspace, InlineWorkspaceSource, SandboxEventKind, SandboxHome, SandboxWorkState,
    Workspace, WorkspaceService, WorkspaceStatus,
};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::InitializeWorkspaceRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{AdapterError, HomeVolumeStore, RuntimeObservation};
use mongodb::{bson::doc, Client, Database};

#[derive(Clone, Copy)]
enum PausePoint {
    BeforeDispatch,
    BeforeReply,
}

struct PreparedWorkspace {
    workspace: Workspace,
    parent: Sandbox,
    homes: Arc<home_tests::Homes>,
    database: Database,
    store: Arc<MongoSandboxStore>,
}

impl PreparedWorkspace {
    async fn read(&self) -> Workspace {
        self.store
            .get_workspace(&self.workspace.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn peer(&self) -> Arc<MongoSandboxStore> {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = Client::with_uri_str(&uri).await.unwrap();
        Arc::new(
            MongoSandboxStore::open(&client, self.database.name())
                .await
                .unwrap(),
        )
    }

    fn assert_runtime(&self, request: &InitializeWorkspaceRequest) {
        let binding = self.parent.runtime.as_ref().unwrap();
        let home_identity = self
            .parent
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap();
        let runtime = &request.provenance.as_ref().unwrap().runtime;
        assert_eq!(runtime.sandbox_id, self.parent.id.as_str());
        assert_eq!(runtime.generation, binding.provision_generation.unwrap());
        assert_eq!(runtime.boot_id, binding.boot_id.as_deref().unwrap());
        assert_eq!(runtime.home_identity, home_identity);
    }
}

#[derive(Default)]
struct PreparationProbe {
    backend: InMemoryHostedBackend,
    requests: Arc<Mutex<Vec<InitializeWorkspaceRequest>>>,
    blocked_dispatch: Mutex<Option<(RuntimeHandle, InitializeWorkspaceRequest)>>,
    pause: Option<PausePoint>,
    entered: Notify,
    release: Notify,
}

impl PreparationProbe {
    async fn wait_for_release(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }
}

#[async_trait::async_trait]
impl HostedBackend for PreparationProbe {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.backend.provision(request).await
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
        let HostedMutation::InitializeWorkspace(initialize) = request else {
            return self.backend.exchange_mutation(handle, request).await;
        };
        if matches!(self.pause, Some(PausePoint::BeforeDispatch)) {
            *self.blocked_dispatch.lock().unwrap() = Some((handle.clone(), initialize.clone()));
            self.wait_for_release().await;
        }
        self.requests.lock().unwrap().push(initialize.clone());
        let result = self.backend.exchange_mutation(handle, request).await;
        if matches!(self.pause, Some(PausePoint::BeforeReply)) {
            self.wait_for_release().await;
        }
        result
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn composed_workspace_renews_while_preparation_response_is_pending() {
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let fixture = prepare_workspace(&h).await;
    let workspace = &fixture.workspace;
    let probe = Arc::new(PreparationProbe {
        backend: h.backend.clone(),
        pause: Some(PausePoint::BeforeReply),
        ..PreparationProbe::default()
    });
    let holder = "renewed-child";
    let worker = workspace_worker(&fixture, fixture.store.clone(), holder, probe.clone());
    let routing = workspace_routing(holder);
    let executing = worker.clone();
    let mut running =
        tokio::spawn(async move { executing.run_due_in(SystemTime::now(), &routing).await });
    tokio::time::timeout(Duration::from_secs(5), probe.entered.notified())
        .await
        .expect("workspace initializer did not reach the reply boundary");
    let claimed = fixture.read().await;
    let (initial_operation, origin_fence) =
        fixture.store.workspace_operation(&claimed).await.unwrap();
    let initial = claimed.work.lease.as_ref().unwrap();
    let held_for = Duration::from_secs(21);
    let renewed = tokio::select! {
        () = tokio::time::sleep(held_for) => fixture.read().await,
        early = &mut running => panic!("Workspace preparation stopped before its held reply: {early:?}"),
    };
    let (extended_operation, extended_origin) =
        fixture.store.workspace_operation(&renewed).await.unwrap();
    let extended = renewed.work.lease.as_ref().unwrap();
    let initial_granted_at = initial_operation.lease_until_ms
        - i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    assert!(
        extended_operation.lease_until_ms
            > initial_granted_at + i64::try_from(held_for.as_millis()).unwrap()
    );
    assert_eq!(
        (&extended.holder, extended.fence),
        (&initial.holder, initial.fence)
    );
    assert!(extended.expires_at > initial.expires_at);
    assert_eq!(extended_operation.op_id, initial_operation.op_id);
    assert_eq!(extended_operation.op_fence, initial_operation.op_fence);
    assert_eq!(
        extended_operation.owner_member,
        initial_operation.owner_member
    );
    assert_eq!(
        extended_operation.deadline_at_ms,
        initial_operation.deadline_at_ms
    );
    assert_eq!(extended_origin, origin_fence);
    assert!(extended_operation.lease_until_ms > initial_operation.lease_until_ms);
    let peer = workspace_worker(&fixture, fixture.peer().await, "survivor", probe.clone());
    assert_eq!(
        peer.run_due_in(SystemTime::now(), &workspace_routing("survivor"))
            .await
            .unwrap(),
        0
    );
    probe.release.notify_one();
    assert_eq!(running.await.unwrap(), Ok(1));
    let finished = finish_workspace(&fixture, &worker, holder).await;
    assert_eq!(finished.status, WorkspaceStatus::Ready);
    assert!(finished.work.lease.is_none());
    {
        let requests = probe.requests.lock().unwrap();
        let [request] = requests.as_slice() else {
            panic!("expected exactly one Workspace initialization");
        };
        assert_eq!(
            request.request.workspace.workspace_id,
            workspace.id.as_str()
        );
        assert_eq!(request.authority_fence, initial_operation.op_fence);
        assert_eq!(
            request.provenance.as_ref().unwrap().originating_fence,
            origin_fence
        );
        fixture.assert_runtime(request);
    }
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn two_instance_workspace_owner_abort_is_taken_over_after_fifteen_seconds_once() {
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let fixture = prepare_workspace(&h).await;
    let workspace = &fixture.workspace;
    let probe = Arc::new(PreparationProbe {
        backend: h.backend.clone(),
        pause: Some(PausePoint::BeforeDispatch),
        ..PreparationProbe::default()
    });
    let owner = workspace_worker(&fixture, fixture.store.clone(), "owner-a", probe.clone());
    let successor_probe = Arc::new(PreparationProbe {
        backend: h.backend.clone(),
        requests: probe.requests.clone(),
        pause: Some(PausePoint::BeforeReply),
        ..PreparationProbe::default()
    });
    let peer = fixture.peer().await;
    let successor = workspace_worker(&fixture, peer.clone(), "owner-b", successor_probe.clone());
    let owner_task = tokio::spawn(async move {
        owner
            .run_due_in(SystemTime::now(), &workspace_routing("owner-a"))
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), probe.entered.notified())
        .await
        .expect("workspace initializer did not reach the dispatch boundary");
    let (handle, original) = probe.blocked_dispatch.lock().unwrap().take().unwrap();
    fixture.assert_runtime(&original);
    let first_claim = fixture.read().await;
    let (admitted, originating_fence) = fixture
        .store
        .workspace_operation(&first_claim)
        .await
        .unwrap();
    assert_eq!(original.authority_fence, admitted.op_fence);
    let fault_at = tokio::time::Instant::now();
    owner_task.abort();
    assert!(owner_task.await.unwrap_err().is_cancelled());
    let successor_task = tokio::spawn({
        let worker = successor.clone();
        async move {
            let routing = workspace_routing("owner-b");
            loop {
                let count = worker.run_due_in(SystemTime::now(), &routing).await?;
                if count != 0 {
                    break Ok::<_, SandboxStoreError>(count);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
    });
    tokio::time::timeout(
        Duration::from_secs(WORK_LEASE_SECONDS),
        successor_probe.entered.notified(),
    )
    .await
    .expect("successor did not reach the reply boundary");
    let takeover_at = tokio::time::Instant::now();
    assert!(takeover_at - fault_at <= Duration::from_secs(WORK_LEASE_SECONDS));
    let claimed = fixture.read().await;
    assert_eq!(claimed.status, WorkspaceStatus::Preparing);
    let (current, origin_after_takeover) = peer.workspace_operation(&claimed).await.unwrap();
    assert_eq!(current.owner_member, "owner-b");
    assert_eq!(current.op_id, admitted.op_id);
    assert_eq!(current.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(origin_after_takeover, originating_fence);
    assert_eq!(
        fixture.store.workspace_operation(&first_claim).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        h.backend.initialize_workspace(&handle, &original).await,
        Err(AdapterError::StaleFence {
            current_fence: current.op_fence,
        })
    );
    successor_probe.release.notify_one();
    assert_eq!(successor_task.await.unwrap(), Ok(1));
    let ready = finish_workspace(&fixture, &successor, "owner-b").await;
    assert_eq!(ready.id, workspace.id);
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert!(ready.work.lease.is_none());
    assert_eq!(
        successor
            .run_due_in(SystemTime::now(), &workspace_routing("owner-b"))
            .await
            .unwrap(),
        0
    );
    {
        let requests = probe.requests.lock().unwrap();
        let [initialized] = requests.as_slice() else {
            panic!("expected exactly one Workspace initialization");
        };
        assert_eq!(
            initialized.request.workspace.workspace_id,
            workspace.id.as_str()
        );
        assert_eq!(initialized.request, original.request);
        assert_eq!(initialized.provenance, original.provenance);
        assert_eq!(initialized.authority_fence, current.op_fence);
        assert!(initialized.authority_fence > original.authority_fence);
    }
    let events = peer
        .sandbox_events(&workspace.sandbox_id, 0, 50)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
        SandboxEventKind::WorkspaceReady { workspace_id, .. } if workspace_id == &workspace.id))
            .count(),
        1
    );
    fixture.database.drop().await.unwrap();
}

async fn prepare_workspace(h: &Harness) -> PreparedWorkspace {
    let mut parent = h.create().await;
    let homes = home_tests::Homes::new(h);
    let adapter = home_tests::adapter(h, homes.clone());
    let mut home = SandboxHome::reserve(&parent.id, home_tests::home_policy()).unwrap();
    home.request.scope = homes.allocation_scope();
    let previous = parent.revision;
    parent.lifecycle.home = Some(Box::new(home.clone()));
    parent.revision += 1;
    h.store
        .save_sandbox(previous, parent.clone())
        .await
        .unwrap();
    home.bind(homes.prepare(&home.request).await.unwrap())
        .unwrap();
    let previous = parent.revision;
    parent.lifecycle.home = Some(Box::new(home));
    parent.revision += 1;
    h.store
        .save_sandbox(previous, parent.clone())
        .await
        .unwrap();

    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let material = h.credentials.issue(&parent, 1, now).await.unwrap();
    parent.credential.current = Some(material.authority.clone());
    let binding = SandboxWorker::bootstrap_fixture_runtime(
        adapter.as_ref(),
        &mut parent,
        material,
        Default::default(),
        at.clone(),
    )
    .await;
    parent.runtime = Some(binding);
    parent.credential.key_generation = 1;
    parent.credential.delivered = true;
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.status = SandboxStatus::Active;
    parent.hydrate_operation_lease(None);
    parent.work = SandboxWorkState::settled(at.clone());
    parent.updated_at = at;
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("workspace_authority_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    // The preparation above used the in-memory store. This is Mongo's first revision.
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    assert_eq!(
        database
            .collection::<mongodb::bson::Document>("sandboxes")
            .update_one(
                doc! {"_id": parent.id.as_str()},
                doc! {"$set": {"shard_id": i32::from(shard)}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let service = WorkspaceService::new(store.clone(), Arc::new(InMemoryProfileStore::default()));
    let workspace = service
        .create_inline(
            &caller(parent.owner.as_str(), [Capability::UseOwnSandboxes]),
            &parent.id,
            CreateInlineWorkspace {
                source: InlineWorkspaceSource::Empty,
                name: Some("receiver-authority".into()),
            },
        )
        .await
        .unwrap();
    PreparedWorkspace {
        workspace,
        parent,
        homes,
        database,
        store,
    }
}

fn workspace_worker(
    fixture: &PreparedWorkspace,
    store: Arc<MongoSandboxStore>,
    holder: &str,
    probe: Arc<PreparationProbe>,
) -> Arc<WorkspaceWorker> {
    let adapter = CodexAdapter::new(probe, CodexSandboxSpec::default())
        .with_home_volumes(fixture.homes.clone());
    WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store,
            adapter: Arc::new(adapter),
        },
        WorkspaceWorkerConfig::new(holder, "test")
            .with_execution(Default::default())
            .with_replicas(true),
    )
}

fn workspace_routing(holder: &str) -> DispatchRouting {
    let (router, routing) = DispatchRouting::standalone(holder.into());
    let now = tokio::time::Instant::now();
    let validity = Duration::from_secs(120);
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: holder.into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://example.invalid".into(),
                        expires_at_ms: i64::try_from(validity.as_millis()).unwrap(),
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: now,
                valid_until: now + validity,
            }),
            now,
        )
        .unwrap();
    routing
}

async fn finish_workspace(
    fixture: &PreparedWorkspace,
    worker: &WorkspaceWorker,
    holder: &str,
) -> Workspace {
    let routing = workspace_routing(holder);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let stored = fixture.read().await;
            if stored.status == WorkspaceStatus::Ready {
                return stored;
            }
            assert_eq!(stored.status, WorkspaceStatus::Preparing);
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Workspace worker publishes Ready")
}
