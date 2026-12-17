use super::super::lifecycle_failure::{CauseClass, DetailCode, LifecycleAttempt, Origin, Phase};
use super::startup_scheduling_tests::install_memory_startup;
use super::*;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, AgentPlacementTarget, Member, OwnershipCoordinator,
    OwnershipStore, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
#[path = "acquisition_backoff_tests.rs"]
pub(super) mod acquisition_backoff;
#[path = "lifecycle_failure_store.rs"]
pub(super) mod fixture;
#[path = "lifecycle_failure_mongo.rs"]
mod mongo;
#[path = "scheduled_timing_tests.rs"]
mod scheduled_timing_tests;

fn runner(
    h: &Harness,
    store: Arc<fixture::Store>,
    ownership: Option<Arc<OwnershipCoordinator>>,
) -> Arc<AgentWorker> {
    AgentWorker::new(
        AgentWorkerDependencies {
            store,
            adapter: h.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        AgentWorkerConfig::new("observed-worker", DEPLOYMENT_ID).with_ownership(ownership),
    )
}

fn startup_runner(
    h: &Harness,
    store: Arc<fixture::Store>,
    coordinator: Arc<OwnershipCoordinator>,
) -> Arc<AgentWorker> {
    h.backend.record_receiver_observations();
    let worker = runner(h, store, Some(coordinator));
    install_memory_startup(&worker, h.store.clone());
    worker
}

pub(super) async fn owner() -> (Arc<MemoryOwnershipStore>, Arc<OwnershipCoordinator>) {
    owner_with_pacing(false).await
}

async fn owner_with_pacing(
    enabled: bool,
) -> (Arc<MemoryOwnershipStore>, Arc<OwnershipCoordinator>) {
    let store = Arc::new(MemoryOwnershipStore::default());
    let coordinator = OwnershipCoordinator::register_with_cleanup_pacing(
        store.clone(),
        Member {
            instance_id: "fixture-owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 64,
        },
        enabled,
    )
    .await
    .unwrap();
    (store, coordinator)
}

#[tokio::test]
async fn acquisition_stale_and_unavailable_keep_conflict_without_claiming() {
    for stale in [true, false] {
        let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        h.now = SystemTime::now();
        let admitted = h.admit("observed-acquire", vec![]).await;
        let agent = h.stored(&admitted.id).await;
        let store = fixture::Store::new(h.store.clone());
        let (ownership, coordinator) = owner().await;
        if stale {
            // Routing is current, but the ownership store has a different parent.
            ownership.set_parent(agent.id.clone(), SandboxId::generate());
        } else {
            ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
            ownership.partition(true);
        }
        let worker = startup_runner(&h, store.clone(), coordinator);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
        let failure = worker
            .run_scheduled_observed(&agent.id, h.now, &attempt)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, Origin::OwnershipAcquire);
        assert_eq!(
            failure.observation.cause_class,
            if stale {
                CauseClass::OwnershipStale
            } else {
                CauseClass::OwnershipUnavailable
            }
        );
        assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
        assert_eq!(
            worker.run_one(&agent.id, h.now).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            *store.calls.lock().unwrap(),
            BTreeMap::from([("get_agent", if stale { 4 } else { 2 })])
        );
        ownership.partition(false);
        assert!(ownership.owner(&agent.id).await.unwrap().is_none());
        assert_eq!(h.stored(&agent.id).await, agent);
        assert!(h.backend.open_agent_complete_observations().is_empty());
    }
}

#[tokio::test]
async fn authority_cancellation_retains_claim_without_inventing_execution_or_replay() {
    let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let key = "observed-cancellation";
    let admitted = h.admit(key, vec![]).await;
    let agent = h.stored(&admitted.id).await;
    let (ownership, owner) = owner().await;
    let target = AgentPlacementTarget {
        agent_id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
    };
    ownership.set_parent(target.agent_id.clone(), target.sandbox_id.clone());
    let authority = owner.acquire_target(&target).await.unwrap().unwrap();
    let shard_id = layer2_core::sandbox_shard_id(target.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: &authority.token.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard_id),
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: target.agent_id.clone(),
        sandbox_id: target.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    let before = h.backend.requests().await;
    let now = SystemTime::now();
    let mut claimed = None;
    let error = authority
        .run(async {
            let claim = h
                .store
                .claim_in(&scope, &candidate, now, None)
                .await
                .unwrap_or_else(|error| panic!("startup claim failed: {}", error.store_error))
                .expect("the original owner can claim startup");
            assert_eq!(
                h.store.startup_custody(&claim, None).await.unwrap(),
                Some(claim.lease.clone())
            );
            claimed = Some(claim);
            authority.revoke();
            std::future::pending::<()>().await;
        })
        .await
        .unwrap_err();
    let failure = attempt.ownership(Origin::AuthorityScope, error);
    assert_eq!(failure.observation.origin, Origin::AuthorityScope);
    assert_eq!(failure.observation.cause_class, CauseClass::OwnershipStale);
    assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
    let claimed = claimed.expect("cancellation followed the committed claim");
    let lease = &claimed.lease;
    assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(
        lease.op_id,
        layer2_core::DeterministicKeyTree::ingress_scope_key(
            agent.owner.as_str(),
            "start_agent",
            key
        )
    );
    assert_eq!(lease.originating_fence(), lease.op_fence);
    assert_eq!(lease.owner_member, scope.member_instance_id);
    assert_eq!(claimed.receiver_epoch, Some(authority.token.epoch));
    owner
        .handoff(&authority, authority.revoke_transports())
        .await
        .unwrap();
    let successor = owner.acquire_target(&target).await.unwrap().unwrap();
    assert!(successor.token.epoch > authority.token.epoch);
    let recovered = successor
        .run(async {
            assert!(matches!(
                h.store.claim_in(&scope, &candidate, now, None).await,
                Ok(None)
            ));

            // At expiry the successor can take over the same numbered operation.
            let expiry = SystemTime::UNIX_EPOCH
                + Duration::from_millis(u64::try_from(lease.lease_until_ms).unwrap());
            let recovered = h
                .store
                .claim_in(&scope, &candidate, expiry, None)
                .await
                .unwrap_or_else(|error| panic!("startup takeover failed: {}", error.store_error))
                .expect("the cancelled attempt's original lease must remain recoverable");
            assert_eq!(
                recovered.lease,
                lease.reacquire_expired(lease.lease_until_ms).unwrap()
            );
            assert_eq!(recovered.receiver_epoch, Some(successor.token.epoch));
            recovered
        })
        .await
        .unwrap();
    let mut expected = agent.clone();
    expected.hydrate_operation_lease(Some(recovered.lease));
    assert_eq!(recovered.agent, expected);
    assert_eq!(h.stored(&agent.id).await, expected);
    assert_eq!(h.backend.requests().await, before);
}

struct Receiver;
#[async_trait::async_trait]
impl ReceiverRevocation for Receiver {
    fn identity(&self) -> String {
        "private-runtime".into()
    }
    async fn revoke(&self) -> layer3_adapter::Result<()> {
        Err(AdapterError::Unavailable("private-receiver-detail".into()))
    }
}

#[tokio::test]
async fn claim_failure_keeps_original_error_and_has_no_effects() {
    for error in [
        SandboxStoreError::Conflict,
        SandboxStoreError::Unavailable("private-claim".into()),
    ] {
        let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        h.now = SystemTime::now();
        let admitted = h.admit("observed-claim", vec![]).await;
        let agent = h.stored(&admitted.id).await;
        let store = fixture::Store::new(h.store.clone());
        store.fail("claim_agent_work", 1, error.clone());
        store.fail("claim_agent_work", 2, error.clone());
        let (ownership, coordinator) = owner().await;
        ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        let before = h.backend.requests().await;
        let worker = startup_runner(&h, store.clone(), coordinator);
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
        let failure = worker
            .run_scheduled_observed(&agent.id, h.now, &attempt)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, Origin::Claim);
        assert_eq!(
            failure.observation.cause_class,
            if error == SandboxStoreError::Conflict {
                CauseClass::StoreConflict
            } else {
                CauseClass::StoreUnavailable
            }
        );
        assert_eq!(failure.into_compatibility(), error);
        assert_eq!(worker.run_one(&agent.id, h.now).await, Err(error));
        assert_eq!(
            store.calls.lock().unwrap().get("claim_agent_work"),
            Some(&2)
        );
        assert_eq!(h.stored(&agent.id).await, agent);
        assert_eq!(h.backend.requests().await, before);
    }
}

#[tokio::test]
async fn post_work_and_continuation_read_failures_keep_inner_origin() {
    for pacing in [false, true] {
        let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
        let agent = h.admit("observed-read", vec![]).await;
        let now = SystemTime::now();
        let store = fixture::Store::new(h.store.clone());
        let (ownership, coordinator) = owner_with_pacing(pacing).await;
        ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        h.registry.install_ownership(coordinator.clone());
        let worker = startup_runner(&h, store.clone(), coordinator);
        let unavailable = SandboxStoreError::Unavailable("private-read".into());
        // The candidate and Ready attachment have already read the Agent when
        // ownership finishing performs the post-work observation.
        store.fail("get_agent", 3, unavailable.clone());
        let work = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
        let failure = worker
            .run_scheduled_observed(&agent.id, now, &work)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, Origin::PostWorkRead);
        assert_eq!(
            failure.observation.cause_class,
            CauseClass::StoreUnavailable
        );
        assert_eq!(failure.observation.continuation_index, 0);
        assert_eq!(failure.into_compatibility(), unavailable);

        let saved = h.stored(&agent.id).await;
        assert_eq!(saved.status, AgentStatus::Ready);
        assert!(saved.conversation.conversation_id.is_some());
        let worktree = h
            .store
            .get_worktree(&saved.worktree_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(worktree.status, WorktreeStatus::Ready);
        let history = h
            .store
            .agent_log(&agent.id, agent.conversation.last_seq, 10)
            .await
            .unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(h.backend.open_agent_complete_observations().len(), 1);

        let continuation_read = store.calls.lock().unwrap()["get_agent"] + 2;
        store.fail("get_agent", continuation_read, unavailable.clone());
        let continuation = LifecycleAttempt::new(Phase::Execution, Some(&agent.id))
            .with_workspace_wait_revision(agent.revision);
        let failure = worker
            .run_scheduled_observed(&agent.id, now, &continuation)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, Origin::ContinuationRead);
        assert_eq!(
            failure.observation.cause_class,
            CauseClass::StoreUnavailable
        );
        assert_eq!(failure.observation.continuation_index, 1);
        assert_eq!(failure.into_compatibility(), unavailable);
        assert_eq!(h.stored(&agent.id).await, saved);
        assert_eq!(
            h.store.get_worktree(&saved.worktree_id).await.unwrap(),
            Some(worktree)
        );
        assert_eq!(
            h.store
                .agent_log(&agent.id, agent.conversation.last_seq, 10)
                .await
                .unwrap(),
            history
        );
        assert_eq!(h.backend.open_agent_complete_observations().len(), 1);
    }
}

async fn assert_unpublished_open(
    h: &Harness,
    store: &fixture::Store,
    agent: &Agent,
    coordinator: &OwnershipCoordinator,
) {
    let claim = store
        .observed_startup
        .lock()
        .unwrap()
        .clone()
        .expect("the real scoped store granted a startup claim");
    let admitted = agent
        .operation_lease()
        .expect("the admitted startup lease is projected on pre-attempt reads");
    assert_eq!(admitted.op_kind, MajorOpKind::StartAgent);
    assert_eq!(admitted.phase, OpExecPhase::Executing);
    assert_eq!(admitted.owner_member, "unclaimed");
    assert_eq!(claim.lease.op_id, admitted.op_id);
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claim.lease.phase, OpExecPhase::Executing);
    assert_eq!(claim.lease.op_fence, admitted.op_fence);
    assert_eq!(claim.lease.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(claim.lease.owner_member, coordinator.instance_id);
    let mut expected = agent.clone();
    expected.hydrate_operation_lease(Some(claim.lease.clone()));
    assert_eq!(claim.agent, expected);
    let authority = coordinator.acquire(&agent.id).await.unwrap().unwrap();
    assert_eq!(claim.receiver_epoch, Some(authority.token.epoch));
    authority
        .run(async {
            assert_eq!(
                h.store.startup_custody(&claim, None).await.unwrap(),
                Some(claim.lease.clone())
            );
        })
        .await
        .unwrap();
    let opens = h.backend.open_agent_complete_observations();
    let [open] = opens.as_slice() else {
        panic!(
            "expected exactly one numbered Open, observed {}",
            opens.len()
        );
    };
    assert_eq!(open.handle, h.runtime);
    assert_eq!(open.request.authority_fence, claim.lease.op_fence);
    assert_eq!(
        open.request.request.rt_op_id,
        claim
            .lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .to_string()
    );
    assert!(open.response.as_ref().is_some_and(Result::is_ok));
    assert_eq!(h.stored(&agent.id).await, expected);
}

#[tokio::test]
async fn execute_failure_keeps_claim_and_is_not_relabelled_by_outer_ownership() {
    let (h, ownership, coordinator) =
        Harness::with_scoped_startup(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = h.admit("observed-execute", vec![]).await;
    let agent = h.stored(&admitted.id).await;
    let now = SystemTime::now();
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    let store = fixture::Store::new(h.store.clone());
    // An uncertain Ready write must leave the original numbered Open recoverable.
    let error = SandboxStoreError::Unavailable("unknown commit".into());
    store.fail("commit_agent_work", 1, error.clone());
    let worker = startup_runner(&h, store.clone(), coordinator.clone());
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    let failure = worker
        .run_scheduled_observed(&agent.id, now, &attempt)
        .await
        .unwrap_err();
    assert_eq!(failure.observation.origin, Origin::Execute);
    assert_eq!(
        failure.observation.cause_class,
        CauseClass::StoreUnavailable
    );
    assert_eq!(failure.into_compatibility(), error);
    assert_eq!(
        store.calls.lock().unwrap().get("commit_agent_work"),
        Some(&1)
    );
    assert_unpublished_open(&h, &store, &agent, &coordinator).await;
}

#[tokio::test]
async fn sequential_claim_failure_retains_admission_context_and_prior_committed_progress() {
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let (h, ownership, coordinator) =
        Harness::with_scoped_startup(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = h.admit("observed-continuation", vec![]).await;
    let now = SystemTime::now();
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    let store = fixture::Store::new(h.store.clone());
    let worker = startup_runner(&h, store.clone(), coordinator);
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id))
        .with_workspace_wait_revision(agent.revision);
    let initial = attempt.terminated(false);
    assert_eq!(
        worker
            .run_scheduled_outcome(&agent.id, now, &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Completed
    );
    let saved = h.stored(&agent.id).await;
    assert_eq!(saved.status, AgentStatus::Ready);
    assert!(saved.conversation.conversation_id.is_some());
    assert!(saved.operation_lease().is_none());
    let history = h
        .store
        .agent_log(&agent.id, agent.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(history.len(), 2);

    assert_eq!(
        worker
            .run_scheduled_outcome(&agent.id, now, &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::WorkspaceWaitRetrySuperseded
    );
    store.fail("claim_agent_work", 3, SandboxStoreError::Conflict);
    let failure = worker
        .run_scheduled_observed(&agent.id, now, &attempt)
        .await
        .unwrap_err();
    assert_eq!(failure.observation.attempt_id, initial.attempt_id);
    assert_eq!(failure.observation.agent_hash, initial.agent_hash);
    assert_eq!(failure.observation.continuation_index, 1);
    assert_eq!(failure.observation.origin, Origin::Claim);
    assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
    assert_eq!(
        store.calls.lock().unwrap().get("claim_agent_work"),
        Some(&3)
    );
    assert_eq!(h.stored(&agent.id).await, saved);
    assert_eq!(
        h.store
            .agent_log(&agent.id, agent.conversation.last_seq, 10)
            .await
            .unwrap(),
        history
    );
    assert_eq!(h.backend.open_agent_complete_observations().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn slow_observations_do_not_consume_the_healthy_discovery_budget() {
    let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let (ownership, coordinator) = owner_with_pacing(true).await;
    let store = fixture::Store::new(h.store.clone());
    let worker = startup_runner(&h, store.clone(), coordinator.clone());
    let healthy = h.admit("healthy-control", vec![]).await;
    ownership.set_parent(healthy.id.clone(), healthy.sandbox_id.clone());
    let shard_id = layer2_core::sandbox_shard_id(healthy.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: &coordinator.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard_id),
        placement_revision: 1,
    };
    let mut owned = Vec::new();
    for key in ["failed-first", "failed-second", "failed-third"] {
        let agent = h.admit(key, vec![]).await;
        let target = AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        };
        ownership.set_parent(target.agent_id.clone(), target.sandbox_id.clone());
        let auth = coordinator.acquire_target(&target).await.unwrap().unwrap();
        auth.register_receiver(Arc::new(Receiver)).unwrap();
        assert!(coordinator.handoff_background(&auth).await.is_err());
        store.delayed_observations.lock().unwrap().push(agent.id);
        owned.push(auth);
    }
    tokio::time::advance(Duration::from_millis(3301)).await;
    for auth in &owned {
        assert!(coordinator.handoff_background(auth).await.is_err());
    }
    let now = SystemTime::now();
    let due = crate::worker_supervision::discover(
        None,
        worker.due_work_in(now, 200, &scope),
        SandboxStoreError::Unavailable("discovery deadline".into()),
    )
    .await;
    assert!(
        due.as_ref().is_ok_and(|candidates| candidates
            .iter()
            .any(|candidate| candidate.id == healthy.id)),
        "healthy work was lost: {due:?}"
    );
    assert!(!store.calls.lock().unwrap().contains_key("get_agent"));
}

#[tokio::test]
async fn paced_prefix_does_not_consume_the_discovery_limit() {
    let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let first = h.admit("first-candidate", vec![]).await;
    let second = h.admit("second-candidate", vec![]).await;
    let now = SystemTime::now();
    let (ownership, coordinator) = owner_with_pacing(true).await;
    for agent in [&first, &second] {
        ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    }
    let shard_id = layer2_core::sandbox_shard_id(first.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: &coordinator.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard_id),
        placement_revision: 1,
    };
    let store = fixture::Store::new(h.store.clone());
    let worker = startup_runner(&h, store.clone(), coordinator.clone());
    let candidates = worker.due_work_in(now, 4, &scope).await.unwrap();
    let [prefix, next] = candidates.as_slice() else {
        panic!("expected the two admitted startup candidates: {candidates:?}");
    };
    assert_eq!(
        worker.due_work_in(now, 1, &scope).await.unwrap(),
        vec![prefix.clone()]
    );
    let target = AgentPlacementTarget {
        agent_id: prefix.id.clone(),
        sandbox_id: prefix.sandbox_id.clone(),
    };
    let authority = coordinator.acquire_target(&target).await.unwrap().unwrap();
    authority.register_receiver(Arc::new(Receiver)).unwrap();
    assert!(coordinator.handoff_background(&authority).await.is_err());

    // A fresh cursor must exclude the held prefix before it spends the page budget.
    let worker = startup_runner(&h, store, coordinator.clone());
    assert_eq!(
        worker.due_work_in(now, 1, &scope).await.unwrap(),
        vec![next.clone()]
    );
}

#[tokio::test]
async fn single_attempt_diagnostics_preserve_claim_and_exhausted_publication_conflicts() {
    for (method, origin) in [
        ("claim_agent_work", Origin::Claim),
        ("commit_agent_work", Origin::Execute),
    ] {
        let (h, ownership, coordinator) =
            Harness::with_scoped_startup(Arc::new(EmptyAgentSkillResolver)).await;
        let admitted = h.admit("diagnostic-attempt", vec![]).await;
        let agent = h.stored(&admitted.id).await;
        let now = SystemTime::now();
        ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        let store = fixture::Store::new(h.store.clone());
        // The numbered worker gives Ready publication one write per run.
        store.fail(method, 1, SandboxStoreError::Conflict);
        let requests = h.backend.requests().await;
        let worker = startup_runner(&h, store.clone(), coordinator.clone());
        let failure = worker.run_one_diagnostic(&agent.id, now).await.unwrap_err();
        assert_eq!(failure.observation.origin, origin);
        assert_eq!(failure.observation.cause_class, CauseClass::StoreConflict);
        assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
        assert_eq!(
            store.calls.lock().unwrap().get("claim_agent_work"),
            Some(&1)
        );
        if origin == Origin::Execute {
            assert_eq!(
                store.calls.lock().unwrap().get("commit_agent_work"),
                Some(&1)
            );
            assert_unpublished_open(&h, &store, &agent, &coordinator).await;
        } else {
            assert!(!store
                .calls
                .lock()
                .unwrap()
                .contains_key("commit_agent_work"));
            assert!(store.observed_startup.lock().unwrap().is_none());
            assert!(h.backend.open_agent_complete_observations().is_empty());
            assert_eq!(h.backend.requests().await, requests);
            assert_eq!(h.stored(&agent.id).await, agent);
        }
    }
}
