use super::*;
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::sandbox::agent_scheduler::{AgentScheduler, DiagnosticOutput};
use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, ScopedAgentConnections, ScopedAgentOperations,
};
use crate::sandbox::agent_worker::ConnectionSweep;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::StartupOnly;
use crate::sandbox::agent_worker_tests::lifecycle_failure_tests::{
    acquisition_backoff::memory_startup_persistence, owner,
};
use crate::sandbox::agent_worker_tests::startup_scheduling_tests::try_claim_memory_startup;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    AgentStartupReady, AgentWorkDiscovery, SandboxStoreError, StartupWorkFilter,
};
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

struct NoLiveConnections;

#[async_trait::async_trait]
impl ScopedAgentConnections for NoLiveConnections {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        Ok(0)
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        Ok(true)
    }

    async fn attach_ready(
        &self,
        _: &AgentOperationClaim,
        _: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        panic!("a blocked bootstrap cannot attach a runtime")
    }
}

pub(super) async fn exercise_bootstrap_poll_cadence() {
    let (ownership, coordinator) = owner().await;
    let fixture = BootstrapHarness::with_worker_config(
        Arc::new(InMemorySandboxStore::default()),
        &InMemoryProfileStore::default(),
        |config| config.with_ownership(Some(coordinator.clone())),
    )
    .await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    h.registry.install_ownership(coordinator.clone());
    h.worker
        .install_agent_persistence(
            ScopedAgentOperations {
                controls: Arc::new(StartupOnly),
                connections: Arc::new(NoLiveConnections),
            },
            memory_startup_persistence(h.store.clone()),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();

    let before = h.stored(&agent.id).await;
    let start = h.store.startup_lease_for_test(&agent.id).unwrap();
    assert_eq!(start.deadline_at_ms - start.lease_until_ms, 60_000);
    let now = SystemTime::now();
    assert!(before.work.ready_at <= rfc3339_at(now));
    assert!(
        now >= SystemTime::UNIX_EPOCH
            + Duration::from_millis(u64::try_from(start.lease_until_ms).unwrap())
    );
    let requests = h.backend.requests().await.len();

    let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
    router
        .replace_membership(&coordinator.subscribe_membership().borrow(), Instant::now())
        .unwrap();
    let routing = DispatchRouting::new(coordinator, router);
    let logs = DiagnosticOutput::default();
    let _subscriber =
        tracing::subscriber::set_default(logs.subscriber(true, "agent_scheduler_failure=debug"));
    let (shutdown, signal) = watch::channel(false);
    let started = Instant::now();
    let scheduler =
        AgentScheduler::new(h.worker.clone(), Arc::new(Notify::new()), routing).spawn(signal);

    assert_empty_discoveries(&logs, 1).await;
    // Leave the due Agent and its Preparing Workspace untouched across the production sweep.
    tokio::time::advance(Duration::from_millis(2_999)).await;
    assert_empty_discoveries(&logs, 1).await;
    tokio::time::advance(Duration::from_millis(1)).await;
    assert_empty_discoveries(&logs, 2).await;
    assert_eq!(started.elapsed(), Duration::from_secs(3));
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    assert_empty_discoveries(&logs, 2).await;

    let waiting = h.stored(&agent.id).await;
    assert_eq!(waiting, before);
    assert_eq!(waiting.status, AgentStatus::Starting);
    assert!(waiting.work.lease.is_none());
    assert!(waiting.has_no_runtime_effects());
    assert_eq!(h.store.startup_lease_for_test(&agent.id), Some(start));
    assert_eq!(h.backend.requests().await.len(), requests);
}

async fn assert_empty_discoveries(logs: &DiagnosticOutput, count: usize) {
    for _ in 0..30 {
        tokio::task::yield_now().await;
    }
    let events = logs.events();
    let discoveries: Vec<_> = events
        .iter()
        .map(|event| &event["fields"])
        .filter(|fields| fields["message"] == "Agent work discovery completed")
        .collect();
    assert_eq!(discoveries.len(), count);
    for fields in discoveries {
        assert_eq!(fields["candidates"], 0);
    }
}

fn startup_scope(shard: &u16) -> WorkScope<'_> {
    WorkScope {
        member_instance_id: "fixture-startup-worker",
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(shard),
        placement_revision: 1,
    }
}

async fn discover_startup(h: &Harness, agent: &Agent, now: SystemTime) -> Vec<AgentId> {
    let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = startup_scope(&shard);
    let holds = Default::default();
    h.store
        .due_in(
            &scope,
            now,
            None,
            1,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap()
        .candidates
        .into_iter()
        .map(|candidate| candidate.id)
        .collect()
}

pub(super) async fn assert_blocked_startup(
    h: &Harness,
    agent: &Agent,
    due: SystemTime,
) -> SystemTime {
    let before = h.stored(&agent.id).await;
    let admitted = h.store.startup_lease_for_test(&agent.id).unwrap();
    let lease_due = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(admitted.lease_until_ms).unwrap());
    let due = due.max(lease_due);
    assert!(before.work.ready_at <= rfc3339_at(due));
    let result = tokio::time::timeout(Duration::from_secs(1), async {
        assert!(discover_startup(h, agent, due).await.is_empty());
        claim_as(h, agent, due, "fixture-startup-worker").await
    })
    .await
    .expect("the blocked observation must return within one polling interval");
    assert!(result.is_none());
    assert_eq!(h.store.startup_lease_for_test(&agent.id), Some(admitted));
    assert_eq!(h.stored(&agent.id).await, before);
    due
}

#[tokio::test(start_paused = true)]
async fn bootstrap_only_confirmed_due_workspace_release_requests_rediscovery() {
    let fixture = BootstrapHarness::new().await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let waiting = h.stored(&agent.id).await;
    let original = h.store.startup_lease_for_test(&agent.id).unwrap();
    let ready_at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&waiting.work.ready_at).unwrap());
    let lease_due = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(original.lease_until_ms).unwrap());
    let due = ready_at.max(lease_due);
    assert!(discover_startup(h, &agent, due).await.is_empty());
    assert!(try_claim_memory_startup(h, &agent).await.is_none());
    tokio::time::advance(Duration::from_secs(1)).await;
    let released = h.stored(&agent.id).await;
    assert_eq!(released, waiting);
    assert_eq!(released.status, AgentStatus::Starting);
    assert!(released.has_no_runtime_effects());

    fixture.ready().await;
    assert!(discover_startup(h, &agent, due - Duration::from_millis(1))
        .await
        .is_empty());
    assert_eq!(
        discover_startup(h, &agent, due).await.as_slice(),
        std::slice::from_ref(&agent.id)
    );
    let claim = claim_as(h, &agent, due, "fixture-startup-worker")
        .await
        .unwrap();
    assert_eq!(claim.lease.op_id, original.op_id);
    assert_eq!(
        claim.lease.originating_fence(),
        original.originating_fence()
    );
    assert_eq!(
        h.store.startup_custody(&claim, None).await.unwrap(),
        Some(claim.lease.clone())
    );
    assert_eq!(claim.workspace.status, WorkspaceStatus::Ready);
    assert_eq!(h.backend.requests().await.len(), before);
}

#[tokio::test(start_paused = true)]
async fn bootstrap_stopped_or_unclaimed_workspace_wait_does_not_request_rediscovery() {
    let fixture = BootstrapHarness::new().await;
    let h = &fixture.harness;
    let agent = fixture.admit(None).await;
    let before = h.backend.requests().await.len();
    let now = SystemTime::now();
    assert!(discover_startup(h, &agent, now).await.is_empty());
    fixture.ready().await;
    let claimed = try_claim_memory_startup(h, &agent).await.unwrap();
    assert!(discover_startup(h, &agent, now).await.is_empty());
    assert_eq!(
        h.store.startup_custody(&claimed, None).await.unwrap(),
        Some(claimed.lease.clone())
    );

    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&claimed.agent),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    let stopped = h.stored(&agent.id).await;
    let successor = stopped.operation_lease().unwrap();
    assert_eq!(successor.op_kind, MajorOpKind::StopAgent);
    assert!(successor.op_fence > claimed.lease.op_fence);
    assert!(discover_startup(h, &agent, now + Duration::from_secs(30))
        .await
        .is_empty());
    assert!(try_claim_memory_startup(h, &agent).await.is_none());
    assert!(stopped.has_no_runtime_effects());
    assert_eq!(h.backend.requests().await.len(), before);
}

pub(super) async fn claim_as(
    h: &Harness,
    agent: &Agent,
    now: SystemTime,
    member_instance_id: &str,
) -> Option<layer2_core::sandbox::store::AgentStartupClaim> {
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id,
        ..startup_scope(&shard_id)
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    h.store
        .claim_in(&scope, &candidate, now, None)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "startup claim failed: {} ({:?})",
                error.store_error, error.detail
            )
        })
}

pub(super) async fn exercise_readiness_preserves_startup_custody() {
    for leased in [false, true] {
        let fixture = BootstrapHarness::new().await;
        let h = &fixture.harness;
        let agent = fixture.admit(None).await;
        let now = SystemTime::now();
        let owner_claim = if leased {
            fixture.ready().await;
            let claim = claim_as(h, &agent, now, "other-worker").await.unwrap();
            assert_eq!(claim.lease.owner_member, "other-worker");
            Some(claim)
        } else {
            let mut future = agent.clone();
            future.work.ready_at = rfc3339_at(now + Duration::from_secs(60));
            future.revision += 1;
            h.store.save_agent(agent.revision, future).await.unwrap();
            None
        };
        let before = h.stored(&agent.id).await;
        let lease = h.store.startup_lease_for_test(&agent.id).unwrap();
        let requests = h.backend.requests().await.len();
        fixture.ready().await;
        assert!(
            claim_as(h, &agent, now + Duration::from_secs(1), "bootstrap-worker")
                .await
                .is_none()
        );
        assert_eq!(h.store.startup_lease_for_test(&agent.id), Some(lease));
        assert_eq!(h.stored(&agent.id).await, before);
        assert_eq!(h.backend.requests().await.len(), requests);
        if let Some(claim) = owner_claim {
            assert_eq!(
                h.store.startup_custody(&claim, None).await.unwrap(),
                Some(claim.lease)
            );
        }
    }
}
