use super::super::lifecycle_failure::{CauseClass, DetailCode, LifecycleAttempt, Origin, Phase};
use super::cleanup_scheduling_tests::{admit_stopped, ScopedDeleteFixture};
use super::connection_recovery_cases::settled_agent_fence;
use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
use super::lifecycle_failure_tests::acquisition_backoff::memory_startup_persistence;
use super::startup_scheduling_tests::install_memory_startup;
use super::*;
use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, AgentPlacementTarget, Member, OwnershipCoordinator,
    WorkScope, PROTOCOL_VERSION,
};
use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};

struct Receiver;
#[async_trait::async_trait]
impl ReceiverRevocation for Receiver {
    fn identity(&self) -> String {
        "test-binding".into()
    }
    async fn revoke(&self) -> layer3_adapter::Result<()> {
        Err(AdapterError::Unavailable("test refusal".into()))
    }
}

async fn runner<S: FixtureStore>(
    h: &Harness<S>,
    agent: &Agent,
    peers: &[&Agent],
    enabled: bool,
    cancelled: bool,
) -> (
    Arc<AgentWorker>,
    Arc<OwnershipCoordinator>,
    Arc<MemoryOwnershipStore>,
) {
    let ownership = Arc::new(MemoryOwnershipStore::default());
    for target in std::iter::once(agent).chain(peers.iter().copied()) {
        ownership.set_parent(target.id.clone(), target.sandbox_id.clone());
    }
    let coordinator = OwnershipCoordinator::register_with_cleanup_pacing(
        ownership.clone(),
        Member {
            instance_id: "pacing-fixture".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
        enabled,
    )
    .await
    .unwrap();
    let authority = coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    authority.register_receiver(Arc::new(Receiver)).unwrap();
    // Cancelled custody may be reacquired only at a newer epoch, independently
    // of whether background scheduling currently chooses to make the attempt.
    if cancelled {
        TransportAuthority::revoke(authority.as_ref());
        assert!(coordinator.handoff_background(&authority).await.is_err());
    }
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: h.store.clone(),
            adapter: h.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        AgentWorkerConfig::new("paced-worker", DEPLOYMENT_ID)
            .with_ownership(Some(coordinator.clone())),
    );
    (worker, coordinator, ownership)
}

#[tokio::test]
async fn paced_discovery_and_stale_queue_preserve_unclaimed_work_and_healthy_peers() {
    for enabled in [false, true] {
        let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        h.backend.record_receiver_observations();
        let agent = h.admit("paced-agent", vec![]).await;
        let agent = h.stored(&agent.id).await;
        let healthy = h.admit("healthy-agent", vec![]).await;
        let now = SystemTime::now();
        let (worker, coordinator, _) = runner(&h, &agent, &[&healthy], enabled, true).await;
        h.registry.install_ownership(coordinator.clone());
        install_memory_startup(&worker, h.store.clone());
        let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: &coordinator.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: std::slice::from_ref(&shard_id),
            placement_revision: 1,
        };
        let before = h.backend.requests().await.len();
        let due = worker.due_work_in(now, 100, &scope).await.unwrap();
        assert_eq!(
            due.iter().any(|candidate| candidate.id == agent.id),
            !enabled
        );
        assert!(due.iter().any(|candidate| candidate.id == healthy.id));
        assert!(!worker.run_scheduled(&agent.id, now).await.unwrap());
        assert_eq!(h.stored(&agent.id).await, agent);
        assert_eq!(h.backend.requests().await.len(), before);
        assert!(h.backend.open_agent_complete_observations().is_empty());
        assert!(coordinator.store.owner(&agent.id).await.unwrap().is_some());
        assert!(worker.run_scheduled(&healthy.id, now).await.unwrap());
        assert_eq!(h.stored(&healthy.id).await.status, AgentStatus::Ready);
        assert_eq!(h.backend.open_agent_complete_observations().len(), 1);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn real_stop_and_delete_intents_bypass_the_background_cooldown_without_losing_fences() {
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{AgentStopRequest, SandboxStoreError};

    for delete in [false, true] {
        let fixture = ScopedDeleteFixture::new().await;
        let h = &fixture.harness;
        let current = if delete {
            admit_stopped(&fixture, "delete-during-cooldown").await
        } else {
            let admitted = h.admit("stop-during-cooldown", vec![]).await;
            let candidate = fixture.candidate(&admitted.id).await;
            assert_eq!(
                fixture.run(&candidate).await,
                crate::sandbox::agent_worker::ScheduleOutcome::Completed
            );
            h.stored(&admitted.id).await
        };
        let (worker, coordinator, ownership) = runner(h, &current, &[], true, true).await;
        let scope_buckets = [layer2_core::sandbox_shard_id(current.sandbox_id.as_str())];
        let scope = WorkScope {
            member_instance_id: &coordinator.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &scope_buckets,
            placement_revision: 1,
        };
        // The Mongo control fixture owns the real admission and discovery.
        // The receiver store below can refuse ownership independently of it.
        worker
            .install_agent_persistence(
                ScopedAgentOperations {
                    controls: worker.mongo_controls(h.store.clone()),
                    connections: worker.scoped_connections(h.store.clone()),
                },
                memory_startup_persistence(Arc::new(InMemorySandboxStore::default())),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();
        let now = SystemTime::now();
        if delete {
            h.store
                .schedule_agent_delete(AgentDeleteRequest {
                    target: AgentControlTarget::from(&current),
                    requested_at: rfc3339_at(now),
                })
                .await
                .unwrap();
        } else {
            h.store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&current),
                    reason: AgentStopReason::Owner,
                    requested_at: rfc3339_at(now),
                })
                .await
                .unwrap();
        }

        let intent = h.stored(&current.id).await;
        let lease = fixture.lease(&current.id).await;
        assert_eq!(
            lease.op_kind,
            if delete {
                MajorOpKind::DeleteAgent
            } else {
                MajorOpKind::StopAgent
            }
        );
        let incumbent = coordinator.store.owner(&current.id).await.unwrap().unwrap();
        let before = h.backend.requests().await.len();
        assert!(coordinator.background_cleanup_deferred(&current.id).await);
        assert!(worker
            .due_work_in(SystemTime::now(), 100, &scope)
            .await
            .unwrap()
            .iter()
            .any(|candidate| candidate.id == current.id));
        assert!(!worker
            .run_scheduled(&current.id, SystemTime::now())
            .await
            .unwrap());
        assert_eq!(h.stored(&current.id).await, intent);
        assert_eq!(fixture.lease(&current.id).await, lease);
        assert_eq!(h.backend.requests().await.len(), before);
        assert_eq!(
            coordinator
                .store
                .owner(&current.id)
                .await
                .unwrap()
                .unwrap()
                .token,
            incumbent.token
        );

        // The coordinator remains routable while its store refuses acquisition.
        ownership.partition(true);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&current.id));
        let failure = worker
            .run_scheduled_observed(&current.id, SystemTime::now(), &attempt)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, Origin::OwnershipAcquire);
        assert_eq!(
            failure.observation.cause_class,
            CauseClass::OwnershipUnavailable
        );
        assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
        assert_eq!(h.stored(&current.id).await, intent);
        assert_eq!(fixture.lease(&current.id).await, lease);
        assert_eq!(h.backend.requests().await.len(), before);
        ownership.partition(false);
        assert_eq!(
            coordinator
                .store
                .owner(&current.id)
                .await
                .unwrap()
                .unwrap()
                .token,
            incumbent.token
        );
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_agent_handoff_records_cleanup_debt_without_replaying_terminal_work() {
    for enabled in [false, true] {
        let (fixture, receiver) = scoped_receiver().await;
        let h = &fixture.harness;
        let agent = h.admit("failed-agent-handoff", vec![]).await;
        let admitted = fixture.lease(&agent.id).await;
        receiver.refuse(
            ReceiverEffect::Open,
            AdapterError::Rejected("open refused".into()),
        );
        let candidate = fixture.candidate(&agent.id).await;
        fixture.run(&candidate).await;
        let failed = h.stored(&agent.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        let settled_fence = settled_agent_fence(&fixture, &agent.id).await;
        assert!(settled_fence >= admitted.op_fence);
        let (worker, coordinator, _) = runner(h, &agent, &[], enabled, false).await;
        let before = h.backend.requests().await.len();
        let mutations_before = receiver.mutations().len();
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
        let initial = attempt.terminated(false);
        // Numbered dispatch only runs this handoff after work has completed.
        // Exercise that same terminal completion boundary with the refusal
        // active, without reissuing an already-settled StartAgent operation.
        let authority = coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: agent.id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        let failure = worker
            .finish_ownership_attempt(&agent.id, &coordinator, &authority, &attempt)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, Origin::Handoff);
        assert_eq!(
            failure.observation.cause_class,
            CauseClass::OwnershipUnavailable
        );
        assert_eq!(
            failure.observation.detail_code,
            DetailCode::ReceiverRevocationUnconfirmed
        );
        assert_eq!(failure.observation.attempt_id, initial.attempt_id);
        assert_eq!(failure.observation.agent_hash, initial.agent_hash);
        assert_eq!(failure.observation.continuation_index, 0);
        assert_eq!(
            failure.into_compatibility(),
            layer2_core::sandbox::store::SandboxStoreError::Conflict
        );
        assert_eq!(
            coordinator.background_cleanup_deferred(&agent.id).await,
            enabled
        );
        assert_eq!(
            fixture.run(&candidate).await,
            crate::sandbox::agent_worker::ScheduleOutcome::Idle
        );
        assert_eq!(h.stored(&agent.id).await, failed);
        assert_eq!(h.backend.requests().await.len(), before);
        assert_eq!(receiver.mutations().len(), mutations_before);
        assert!(coordinator.store.owner(&agent.id).await.unwrap().is_some());
        assert_eq!(
            settled_agent_fence(&fixture, &agent.id).await,
            settled_fence
        );
        fixture.database.drop().await.unwrap();
    }
}
