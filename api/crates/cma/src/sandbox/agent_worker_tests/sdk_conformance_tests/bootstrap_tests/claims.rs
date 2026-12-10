use super::*;
use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
use crate::store::{
    agent_log_segments::startup_failure::MongoAgentStartupCustody, MongoProfileStore,
    MongoSandboxStore,
};
use layer2_core::agent_ownership::{
    AgentPlacementTarget, Authority, Member, OwnershipCoordinator, ScopedCandidate, WorkScope,
    PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::AgentStartupClaim;
use mongodb::Client;

pub(in crate::sandbox::agent_worker_tests) struct ScopedBootstrap {
    pub(super) bootstrap: BootstrapHarness<MongoSandboxStore>,
    pub(in crate::sandbox::agent_worker_tests) database: mongodb::Database,
    pub(in crate::sandbox::agent_worker_tests) coordinator: Arc<OwnershipCoordinator>,
}

impl ScopedBootstrap {
    pub(super) async fn with_client(client: Client) -> Self {
        Self::with_startup_hold(client, false).await
    }

    pub(in crate::sandbox::agent_worker_tests) async fn with_startup_hold(
        client: Client,
        enabled: bool,
    ) -> Self {
        Self::with_options(client, enabled, false).await
    }

    pub(super) async fn with_retry_hints(client: Client) -> Self {
        Self::with_options(client, false, true).await
    }

    async fn with_options(client: Client, startup_hold: bool, retry_hints: bool) -> Self {
        let name = format!("cma_bootstrap_controls_{}", uuid::Uuid::new_v4().simple());
        Self::with_database(client, name, startup_hold, retry_hints, false).await
    }

    pub(super) async fn with_database(
        client: Client,
        name: String,
        startup_hold: bool,
        retry_hints: bool,
        workspace_retry: bool,
    ) -> Self {
        const MEMBER: &str = "bootstrap-worker";
        let database = client.database(&name);
        let store = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .enable_agent_ownership(MEMBER.into())
                .await
                .unwrap()
                .with_workspace_authority_retry(workspace_retry)
                .with_ownership_retry_hints(retry_hints),
        );
        store.install_sandbox_admission_routing_fixture().unwrap();
        let ownership = store.agent_ownership.as_ref().unwrap().clone();
        let coordinator = OwnershipCoordinator::register(
            ownership.clone(),
            Member {
                instance_id: MEMBER.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://bootstrap-fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        let profiles = MongoProfileStore::open(&client, &name).await.unwrap();
        let bootstrap = BootstrapHarness::with_worker_config(store.clone(), &profiles, |config| {
            config
                .with_ownership(Some(coordinator.clone()))
                .with_parent_readiness(store.agent_parent_ready.clone())
                .with_startup_sibling_hold(startup_hold)
                .with_ownership_retry_hints(store.ownership_retry_hints())
        })
        .await;
        let h = &bootstrap.harness;
        h.registry.install_ownership(coordinator.clone());
        h.worker
            .install_scoped_operations(
                ScopedAgentOperations {
                    controls: h.worker.mongo_controls(store.clone()),
                    connections: h.worker.scoped_connections(store.clone()),
                },
                AgentStartupWrites::new(
                    client,
                    database.collection("agents"),
                    Arc::new(MongoAgentStartupCustody::new(store)),
                    ownership,
                ),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();
        Self {
            bootstrap,
            database,
            coordinator,
        }
    }

    pub(in crate::sandbox::agent_worker_tests) async fn admit_startup_with_ready_parent(
        &self,
    ) -> (&Harness<MongoSandboxStore>, Agent) {
        let admitted = self.bootstrap.admit(None).await;
        self.bootstrap.ready().await;
        (&self.bootstrap.harness, admitted)
    }

    pub(super) async fn authority(&self, agent: &Agent) -> Arc<Authority> {
        self.coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: agent.id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap()
    }

    async fn claim_startup(
        &self,
        agent: &Agent,
        owner: &Arc<Authority>,
    ) -> Option<AgentStartupClaim> {
        let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: &owner.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &[shard_id],
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id,
            placement_revision: scope.placement_revision,
        };
        owner
            .run(
                self.bootstrap
                    .harness
                    .store
                    .claim_in(&scope, &candidate, SystemTime::now(), None),
            )
            .await
            .unwrap()
            .unwrap_or_else(|error| panic!("start claim failed: {}", error.store_error))
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn bootstrap_stop_preempts_the_workspace_readiness_lease() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    for reason in [AgentStopReason::Owner, AgentStopReason::SandboxRetired] {
        let fixture = ScopedBootstrap::with_client(client.clone()).await;
        let h = &fixture.bootstrap.harness;
        h.backend.record_receiver_observations();
        let agent = fixture.bootstrap.admit(None).await;
        let owner = fixture.authority(&agent).await;
        let pending = h.stored(&agent.id).await;
        assert_eq!(pending.status, AgentStatus::Starting);
        assert!(pending.has_no_runtime_effects());
        assert!(fixture.claim_startup(&agent, &owner).await.is_none());
        assert_eq!(h.stored(&agent.id).await, pending);
        fixture.bootstrap.ready().await;
        let claim = fixture.claim_startup(&agent, &owner).await.unwrap();
        assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
        assert_eq!(
            owner
                .run(h.store.startup_custody(&claim, None))
                .await
                .unwrap()
                .unwrap(),
            Some(claim.lease.clone())
        );
        let stop_at = SystemTime::now();
        let requests_before = h.backend.requests().await.len();
        h.store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&claim.agent),
                reason: reason.clone(),
                requested_at: rfc3339_at(stop_at),
            })
            .await
            .unwrap();
        let closing = h.stored(&agent.id).await;
        assert_eq!(closing.status, AgentStatus::Stopping);
        assert_eq!(closing.requested_stop_reason, Some(reason.clone()));
        assert!(closing.operation_fence() > claim.lease.op_fence);

        // Even a live StartAgent lease loses custody when Stop wins the row.
        assert!(owner
            .run(h.store.startup_custody(&claim, None))
            .await
            .unwrap()
            .unwrap()
            .is_none());
        assert!(fixture.claim_startup(&agent, &owner).await.is_none());
        assert_eq!(h.stored(&agent.id).await, closing);
        assert!(closing.has_no_runtime_effects());

        h.worker.run_one(&agent.id, stop_at).await.unwrap();
        let stopped = h.stored(&agent.id).await;
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(reason));
        assert_eq!(stopped.stopped_at, Some(rfc3339_at(stop_at)));
        assert!(stopped.has_no_runtime_effects());
        assert_eq!(h.backend.requests().await.len(), requests_before);
        assert!(h.backend.open_agent_complete_observations().is_empty());
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn bootstrap_mongo_workspace_claim_defers_without_mutation_until_parent_install_ready() {
    use layer2_core::sandbox::store::WorkspaceWorkerStore;
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable local Mongo required");
    assert!(uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"));
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_bootstrap_workspace_claim_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = crate::store::MongoSandboxStore::open(&client, db.name())
        .await
        .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let fixture = BootstrapHarness::new().await;
    let h = &fixture.harness;
    let parent = h
        .store
        .get_sandbox(&h.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                parent.clone(),
                SandboxAdmissionName::Exact(parent.name.clone()),
                4,
                rfc3339_at(h.now),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    store.create_workspace(h.workspace.clone()).await.unwrap();
    let now = rfc3339_at(h.now);
    let expires = rfc3339_at(std::time::SystemTime::now() + Duration::from_secs(30));
    assert!(store
        .claim_workspace_work(
            &h.workspace.id,
            "workspace-worker",
            now.clone(),
            expires.clone()
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.get_workspace(&h.workspace.id).await.unwrap().unwrap(),
        h.workspace
    );
    let mut booted = parent.clone();
    booted.runtime = fixture.ready_parent.runtime.clone();
    booted.lifecycle.runtime_generation_high_water =
        fixture.ready_parent.lifecycle.runtime_generation_high_water;
    assert_eq!(booted.status, SandboxStatus::Provisioning);
    assert!(booted.runtime.is_some());
    assert!(!booted.credential.delivered);
    booted.revision += 1;
    store
        .save_sandbox(parent.revision, booted.clone())
        .await
        .unwrap();
    assert!(store
        .claim_workspace_work(
            &h.workspace.id,
            "workspace-worker",
            now.clone(),
            expires.clone()
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.get_workspace(&h.workspace.id).await.unwrap().unwrap(),
        h.workspace
    );
    let revision = booted.revision;
    booted.credential = fixture.ready_parent.credential.clone();
    assert!(booted.credential.delivered);
    booted.revision += 1;
    store.save_sandbox(revision, booted).await.unwrap();
    let claimed = store
        .claim_workspace_work(&h.workspace.id, "workspace-worker", now, expires)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.status, WorkspaceStatus::Preparing);
    assert!(claimed.has_pending_operation());
    assert_eq!(claimed.work.attempts, 0);
    assert_eq!(claimed.revision, h.workspace.revision + 1);
    assert!(claimed.failed.is_none());
    db.drop().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn bootstrap_profile_waits_for_same_claimed_workspace_without_duplicate_effects() {
    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };
    use layer2_core::sandbox::store::WorkspaceWorkerStore;
    for failed in [false, true] {
        let fixture = BootstrapHarness::new().await;
        let h = &fixture.harness;
        let mut parent = fixture.ready_parent.clone();
        parent.status = SandboxStatus::Provisioning;
        parent.revision += 1;
        h.store.save_sandbox(1, parent.clone()).await.unwrap();
        let claimed = h
            .store
            .claim_workspace_work(
                &h.workspace.id,
                "independent-scheduler",
                rfc3339_at(h.now),
                rfc3339_at(h.now + Duration::from_secs(30)),
            )
            .await
            .unwrap()
            .unwrap();
        let worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: h.store.clone(),
                adapter: h.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("profile-worker", DEPLOYMENT_ID),
        );
        let before = h.backend.requests().await.len();
        let (result, ()) = tokio::join!(
            worker.run_until_ready_observing_bootstrap(&h.workspace.id, &parent, h.now),
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let mut published = fixture.ready_workspace.clone();
                published.revision = claimed.revision + 1;
                if failed {
                    published.status = WorkspaceStatus::Failed;
                    published.ready_at = None;
                    published.failed = Some(TypedFailure {
                        class: "fixture_workspace_failure".into(),
                        detail: "retained terminal workspace failure".into(),
                    });
                }
                h.store
                    .save_workspace(claimed.revision, published)
                    .await
                    .unwrap();
            }
        );
        let result = result.unwrap();
        assert_eq!(result.workspace.id, h.workspace.id);
        assert_eq!(
            result.workspace.status,
            if failed {
                WorkspaceStatus::Failed
            } else {
                WorkspaceStatus::Ready
            }
        );
        assert_eq!(result.workspace.revision, claimed.revision + 1);
        assert!(!result.executed_work);
        assert_eq!(h.backend.requests().await.len(), before);
    }
}

#[tokio::test(start_paused = true)]
async fn bootstrap_profile_observation_is_bounded_and_keeps_the_other_workers_lease() {
    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };
    use layer2_core::sandbox::store::WorkspaceWorkerStore;
    let fixture = BootstrapHarness::new().await;
    let h = &fixture.harness;
    let mut parent = fixture.ready_parent.clone();
    parent.status = SandboxStatus::Provisioning;
    parent.revision += 1;
    h.store.save_sandbox(1, parent.clone()).await.unwrap();
    let claimed = h
        .store
        .claim_workspace_work(
            &h.workspace.id,
            "independent-scheduler",
            rfc3339_at(h.now),
            rfc3339_at(h.now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: h.store.clone(),
            adapter: h.adapter.clone(),
        },
        WorkspaceWorkerConfig::new("profile-worker", DEPLOYMENT_ID),
    );
    let before = h.backend.requests().await.len();
    let started = tokio::time::Instant::now();
    let observe = worker.run_until_ready_observing_bootstrap(&h.workspace.id, &parent, h.now);
    let renew = async {
        let mut expected = claimed.clone();
        // Keep the same numbered claim live throughout the observation budget.
        for elapsed in [2, 4, 6, 8] {
            tokio::time::sleep_until(started + Duration::from_secs(elapsed)).await;
            let at = h.now + Duration::from_secs(elapsed);
            let expires_at = h
                .store
                .renew_workspace_work(
                    &claimed,
                    &rfc3339_at(at),
                    &rfc3339_at(at + ActiveOpLease::LEASE_DURATION),
                )
                .await
                .unwrap()
                .expect("independent scheduler retains its live claim");
            expected.work.lease.as_mut().unwrap().expires_at = expires_at;
        }
        expected
    };
    let (result, expected) = tokio::join!(observe, renew);
    let result = result.unwrap();
    assert_eq!(started.elapsed(), Duration::from_secs(10));
    assert_eq!(result.workspace, expected);
    assert_eq!(
        h.store.get_workspace(&h.workspace.id).await.unwrap(),
        Some(expected)
    );
    assert!(!result.executed_work);
    assert_eq!(h.backend.requests().await.len(), before);
}
