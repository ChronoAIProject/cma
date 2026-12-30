use super::*;
use crate::auth::test_resources as resources;
use layer2_core::{
    agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, OwnershipStore,
        RetirementIntent, DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION,
    },
    sandbox::{
        lifecycle::MajorOpKind,
        store::{
            AgentControlStore, AgentControlTarget, AgentDeleteRequest, AgentStore,
            InMemorySandboxStore, SandboxStore, WorkspaceStore, WorktreeStore,
        },
        AgentStatus,
    },
    SandboxId, WorkspaceId,
};
use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[tokio::test]
async fn receiver_maintenance_awaits_steps_in_order() {
    use ReceiverMaintenanceStep::*;

    let legacy = [
        PollAcquisitions,
        RetireInactive,
        RetryContained,
        ClearCompletedTimings,
        RecoverUnconfirmed,
        MaintainHandoffs,
    ];
    let contained = [ServiceRetirements];
    for (contains_failures, fail_at, expected) in [
        (false, None, legacy.as_slice()),
        (false, Some(RetryContained), &legacy[..3]),
        (true, None, contained.as_slice()),
        (true, Some(ServiceRetirements), contained.as_slice()),
    ] {
        let mut calls = Vec::new();
        let result =
            run_receiver_maintenance(contains_failures, &mut calls, |calls, step| async move {
                calls.push((step, "started"));
                tokio::task::yield_now().await;
                calls.push((step, "completed"));
                if fail_at == Some(step) {
                    Err(OwnershipError::Stale)
                } else {
                    Ok(calls)
                }
            })
            .await;
        assert_eq!(
            calls,
            expected
                .iter()
                .flat_map(|&step| [(step, "started"), (step, "completed")])
                .collect::<Vec<_>>()
        );
        if fail_at.is_some() {
            assert_eq!(result, Err(OwnershipError::Stale));
        } else {
            assert_eq!(result, Ok(()));
        }
    }
}

struct ToggleReceiver {
    id: String,
    acknowledge: AtomicBool,
    partition_on_ack: Option<Arc<MemoryOwnershipStore>>,
    calls: AtomicUsize,
}

impl ToggleReceiver {
    fn new(id: &str, acknowledge: bool) -> Arc<Self> {
        Arc::new(Self {
            id: id.into(),
            acknowledge: AtomicBool::new(acknowledge),
            partition_on_ack: None,
            calls: AtomicUsize::new(0),
        })
    }

    fn install(authority: &Authority, receiver: &Arc<Self>) {
        authority.register_receiver(receiver.clone()).unwrap();
        authority
            .begin_receiver_confirmation(&receiver.identity())
            .unwrap();
        authority.receiver_confirmed(&receiver.identity());
    }
}

#[async_trait::async_trait]
impl ReceiverRevocation for ToggleReceiver {
    fn identity(&self) -> String {
        self.id.clone()
    }

    async fn revoke(&self) -> layer3_adapter::Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.acknowledge.load(Ordering::Acquire) {
            if let Some(store) = &self.partition_on_ack {
                store.partition(true);
            }
            Ok(())
        } else {
            Err(layer3_adapter::AdapterError::Unavailable(
                "synthetic receiver revocation unavailable".into(),
            ))
        }
    }
}

async fn legacy_manager(
    cleanup_pacing: bool,
    contain_release_failures: bool,
) -> (
    Arc<MemoryOwnershipStore>,
    Arc<InMemorySandboxStore>,
    Arc<AgentManager>,
) {
    let ownership = Arc::new(MemoryOwnershipStore::default());
    let coordinator = OwnershipCoordinator::register_with_cleanup_pacing(
        ownership.clone(),
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
        cleanup_pacing,
    )
    .await
    .unwrap();
    let agent_store = Arc::new(InMemorySandboxStore::default());
    let manager = AgentManager::for_test(
        coordinator,
        agent_store.clone(),
        Arc::new(LiveAgentRegistry::default()),
    );
    if contain_release_failures {
        manager.enable_receiver_containment();
    }
    (ownership, agent_store, manager)
}

async fn insert_stopped_deleting_agent(store: &InMemorySandboxStore, id: &AgentId) {
    let sandbox_id = SandboxId("sbx-1".into());
    if store.get_sandbox(&sandbox_id).await.unwrap().is_none() {
        store
            .create_sandbox(resources::sandbox("sbx-1", "owner-1"))
            .await
            .unwrap();
    }
    let workspace_id = WorkspaceId("wsp-1".into());
    if store.get_workspace(&workspace_id).await.unwrap().is_none() {
        store
            .create_workspace(resources::workspace("wsp-1", "sbx-1", "owner-1"))
            .await
            .unwrap();
    }
    let worktree = format!("wkt-{}", id.as_str());
    store
        .create_worktree(resources::worktree(
            &worktree,
            "wsp-1",
            "sbx-1",
            id.as_str(),
            "owner-1",
        ))
        .await
        .unwrap();
    let agent = resources::agent(
        id.as_str(),
        &worktree,
        "wsp-1",
        "sbx-1",
        "owner-1",
        AgentStatus::Stopped,
    );
    store.create_agent(agent.clone()).await.unwrap();
    store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&agent),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let deleting = store.get_agent(id).await.unwrap().unwrap();
    assert_eq!(deleting.status, AgentStatus::Deleting);
    assert_eq!(
        deleting.operation_lease().unwrap().op_kind,
        MajorOpKind::DeleteAgent
    );
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_stop_handoff_recovers_after_lease_expiry_with_pending_delete() {
    for cleanup_pacing in [false, true] {
        for contain_release_failures in [false, true] {
            let (ownership, agent_store, manager) =
                legacy_manager(cleanup_pacing, contain_release_failures).await;
            let deleting_id = AgentId("stopped-deleting".into());
            let healthy_id = AgentId("healthy-peer".into());
            insert_stopped_deleting_agent(&agent_store, &deleting_id).await;
            agent_store
                .create_agent(resources::agent(
                    healthy_id.as_str(),
                    "wkt-2",
                    "wsp-2",
                    "sbx-2",
                    "owner-1",
                    AgentStatus::Ready,
                ))
                .await
                .unwrap();

            let old = manager
                .coordinator
                .acquire(&deleting_id)
                .await
                .unwrap()
                .unwrap();
            let healthy = manager
                .coordinator
                .acquire(&healthy_id)
                .await
                .unwrap()
                .unwrap();
            let receiver = ToggleReceiver::new("pre-pause-dead", false);
            ToggleReceiver::install(&old, &receiver);

            // Reproduce Stop finishing via direct coordinator.handoff() (bypassing manager.contained).
            let handoff_err = manager
                .coordinator
                .handoff(&old, old.revoke_transports())
                .await
                .unwrap_err();
            assert!(matches!(handoff_err, OwnershipError::Unavailable(_)));
            assert!(old.is_retiring());
            assert!(!old.receiver_cancelled());
            assert!(!old.is_current());
            assert!(!old.is_unpublished());
            assert_eq!(manager.contained.pending(), 0);

            // While the durable lease is still live, Delete cannot acquire ownership.
            assert!(matches!(
                manager.coordinator.acquire(&deleting_id).await,
                Err(OwnershipError::Stale)
            ));

            // Housekeeping picks up the unconfirmed retirement immediately without harming healthy peers.
            manager.maintain_receivers(vec![]).await.unwrap();
            assert!(manager.is_ready());
            assert!(healthy.is_current());
            assert_eq!(manager.contained.pending(), 1);
            assert!(matches!(
                manager.coordinator.acquire(&deleting_id).await,
                Err(OwnershipError::Stale)
            ));

            // Advance past lease expiry while keeping membership and healthy peer renewed.
            for _ in 0..4 {
                tokio::time::advance(Duration::from_secs(4)).await;
                manager.coordinator.maintain().await.unwrap();
            }
            assert!(ownership.owner(&deleting_id).await.unwrap().is_none());

            // The next housekeeping tick forgets the expired retirement while Delete is pending.
            manager.maintain_receivers(vec![]).await.unwrap();
            assert_eq!(manager.contained.pending(), 0);
            assert!(healthy.is_current());

            // Delete can now acquire a fresh authority with a strictly newer epoch.
            let next = manager
                .coordinator
                .acquire(&deleting_id)
                .await
                .unwrap()
                .expect("Delete must acquire ownership after unconfirmed retirement expires");
            assert!(next.token.epoch > old.token.epoch);
            assert!(next.is_current());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_stop_handoff_recovers_when_receiver_acknowledges_while_delete_pending() {
    let (ownership, agent_store, manager) = legacy_manager(false, true).await;
    let deleting_id = AgentId("stopped-deleting-recover".into());
    insert_stopped_deleting_agent(&agent_store, &deleting_id).await;

    let old = manager
        .coordinator
        .acquire(&deleting_id)
        .await
        .unwrap()
        .unwrap();
    let receiver = ToggleReceiver::new("transient-receiver", false);
    ToggleReceiver::install(&old, &receiver);

    assert!(matches!(
        manager
            .coordinator
            .handoff(&old, old.revoke_transports())
            .await,
        Err(OwnershipError::Unavailable(_))
    ));
    assert!(matches!(
        manager.coordinator.acquire(&deleting_id).await,
        Err(OwnershipError::Stale)
    ));

    // Tick 1: still unavailable -> contained.
    manager.maintain_receivers(vec![]).await.unwrap();
    assert_eq!(manager.contained.pending(), 1);
    assert!(ownership.owner(&deleting_id).await.unwrap().is_some());

    // Receiver recovers while durable lease is still live.
    receiver.acknowledge.store(true, Ordering::Release);
    manager.maintain_receivers(vec![]).await.unwrap();
    assert_eq!(manager.contained.pending(), 0);
    assert!(ownership.owner(&deleting_id).await.unwrap().is_none());

    let next = manager
        .coordinator
        .acquire(&deleting_id)
        .await
        .unwrap()
        .expect("Delete must acquire ownership once recovered receiver confirms revocation");
    assert!(next.token.epoch > old.token.epoch);
    assert!(next.is_current());
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_retirement_forgets_immediately_when_lease_already_expired_even_when_paced() {
    let (ownership, agent_store, manager) = legacy_manager(true, true).await;
    let id = AgentId("paced-expired-retirement".into());
    insert_stopped_deleting_agent(&agent_store, &id).await;

    let old = manager.coordinator.acquire(&id).await.unwrap().unwrap();
    let receiver = ToggleReceiver::new("dead-paced-receiver", false);
    ToggleReceiver::install(&old, &receiver);

    assert!(matches!(
        manager.coordinator.handoff_background(&old).await,
        Err(OwnershipError::Unavailable(_))
    ));
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 1);

    // Expire the durable lease while cleanup_pacing cooldown is still active.
    for _ in 0..4 {
        tokio::time::advance(Duration::from_secs(4)).await;
        manager.coordinator.maintain().await.unwrap();
    }
    assert!(ownership.owner(&id).await.unwrap().is_none());

    // recover_unconfirmed_retirements checks forget_unconfirmed_retirement first, unpaced.
    manager.maintain_receivers(vec![]).await.unwrap();
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 1);
    assert_eq!(manager.contained.pending(), 0);

    let next = manager.coordinator.acquire(&id).await.unwrap().unwrap();
    assert!(next.token.epoch > old.token.epoch);
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_retirement_respects_release_failure_policy() {
    for contain_release_failures in [false, true] {
        let (ownership, agent_store, manager) =
            legacy_manager(false, contain_release_failures).await;
        let id = AgentId("release-policy-agent".into());
        insert_stopped_deleting_agent(&agent_store, &id).await;

        let old = manager.coordinator.acquire(&id).await.unwrap().unwrap();
        let receiver = Arc::new(ToggleReceiver {
            id: "release-policy-receiver".into(),
            acknowledge: AtomicBool::new(false),
            partition_on_ack: Some(ownership.clone()),
            calls: AtomicUsize::new(0),
        });
        ToggleReceiver::install(&old, &receiver);

        assert!(matches!(
            manager
                .coordinator
                .handoff(&old, old.revoke_transports())
                .await,
            Err(OwnershipError::Unavailable(_))
        ));

        // Receiver now acknowledges, but durable store release fails with Unavailable.
        receiver.acknowledge.store(true, Ordering::Release);
        let result = manager.maintain_receivers(vec![]).await;
        if contain_release_failures {
            assert!(result.is_ok());
            assert_eq!(manager.contained.pending(), 1);
        } else {
            assert_eq!(
                result,
                Err(OwnershipError::Unavailable(
                    "synthetic store partition".into()
                ))
            );
            assert_eq!(manager.contained.pending(), 0);
        }

        // Once the store recovers, housekeeping completes release and clears custody.
        ownership.partition(false);
        manager.maintain_receivers(vec![]).await.unwrap();
        assert_eq!(manager.contained.pending(), 0);
        assert!(ownership.owner(&id).await.unwrap().is_none());
        let next = manager.coordinator.acquire(&id).await.unwrap().unwrap();
        assert!(next.token.epoch > old.token.epoch);
    }
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_retirements_rotate_round_robin_without_starvation() {
    let (_ownership, agent_store, manager) = legacy_manager(false, true).await;
    let mut receivers = Vec::new();
    for index in 0..6 {
        let id = AgentId(format!("unconfirmed-{index}"));
        insert_stopped_deleting_agent(&agent_store, &id).await;
        let authority = manager.coordinator.acquire(&id).await.unwrap().unwrap();
        let receiver = ToggleReceiver::new(&format!("rx-{index}"), false);
        ToggleReceiver::install(&authority, &receiver);
        assert!(matches!(
            manager
                .coordinator
                .handoff(&authority, authority.revoke_transports())
                .await,
            Err(OwnershipError::Unavailable(_))
        ));
        receivers.push(receiver);
    }

    // Tick 1 recovers/contains at most 4 unconfirmed retirements.
    manager.maintain_receivers(vec![]).await.unwrap();
    assert_eq!(manager.contained.pending(), 4);
    assert_eq!(
        receivers
            .iter()
            .filter(|rx| rx.calls.load(Ordering::SeqCst) == 2)
            .count(),
        4
    );

    // Tick 2 picks up the remaining 2 without starving them.
    manager.maintain_receivers(vec![]).await.unwrap();
    assert_eq!(manager.contained.pending(), 6);
    assert!(receivers
        .iter()
        .all(|rx| rx.calls.load(Ordering::SeqCst) >= 2));
}

#[tokio::test]
async fn inactive_receiver_retains_each_kind_of_pending_work() {
    use super::super::retirement::inactive_receiver;
    use layer2_core::sandbox::{AgentCleanupDebt, AgentStopReason};

    let store = InMemorySandboxStore::default();
    let id = AgentId("retirement-work".into());
    insert_stopped_deleting_agent(&store, &id).await;
    let mut deleting = store.get_agent(&id).await.unwrap().unwrap();
    deleting.status = AgentStatus::Stopped;
    assert!(!inactive_receiver(&deleting));

    let mut agent = resources::agent(
        id.as_str(),
        "wkt-1",
        "wsp-1",
        "sbx-1",
        "owner-1",
        AgentStatus::Stopped,
    );
    for status in [
        AgentStatus::Stopped,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        agent.status = status;
        assert!(inactive_receiver(&agent));
    }
    for status in [
        AgentStatus::Starting,
        AgentStatus::Working,
        AgentStatus::Ready,
    ] {
        agent.status = status;
        assert!(!inactive_receiver(&agent));
    }

    agent.status = AgentStatus::Stopped;
    agent.conversation.active_turn = Some(1);
    assert!(!inactive_receiver(&agent));
    agent.conversation.active_turn = None;
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    assert!(!inactive_receiver(&agent));
    agent.requested_stop_reason = None;
    agent.work.cleanup_debt.push(AgentCleanupDebt::open(
        "open-operation".into(),
        "a".repeat(64),
    ));
    assert!(!inactive_receiver(&agent));
    agent.work.cleanup_debt.clear();
    assert!(inactive_receiver(&agent));
}

#[tokio::test(start_paused = true)]
async fn retire_inactive_skips_retiring_authorities() {
    let (_ownership, agent_store, manager) = legacy_manager(false, true).await;
    let id = AgentId("already-retiring".into());
    agent_store
        .create_agent(resources::agent(
            id.as_str(),
            "wkt-1",
            "wsp-1",
            "sbx-1",
            "owner-1",
            AgentStatus::Stopped,
        ))
        .await
        .unwrap();

    let old = manager.coordinator.acquire(&id).await.unwrap().unwrap();
    let receiver = ToggleReceiver::new("retiring-rx", false);
    ToggleReceiver::install(&old, &receiver);
    assert!(matches!(
        manager
            .coordinator
            .handoff(&old, old.revoke_transports())
            .await,
        Err(OwnershipError::Unavailable(_))
    ));
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 1);

    manager
        .containment_times
        .lock()
        .unwrap()
        .seed_elapsed(&old.token, RetirementIntent::Inactive);
    manager.retire_inactive().await.unwrap();
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 1);
    assert_eq!(manager.contained.pending(), 0);
}

#[tokio::test(start_paused = true)]
async fn placement_change_does_not_revoke_a_live_turn_after_the_grace_period() {
    let (_ownership, agent_store, manager) = legacy_manager(false, true).await;
    let id = AgentId("working-agent".into());
    let mut agent = resources::agent(
        id.as_str(),
        "wkt-1",
        "wsp-1",
        "sbx-1",
        "owner-1",
        AgentStatus::Working,
    );
    agent.conversation.active_turn = Some(1);
    agent_store.create_agent(agent).await.unwrap();
    let authority = manager.coordinator.acquire(&id).await.unwrap().unwrap();
    let receiver = ToggleReceiver::new("working-receiver", true);
    ToggleReceiver::install(&authority, &receiver);
    manager
        .containment_times
        .lock()
        .unwrap()
        .seed_elapsed(&authority.token, RetirementIntent::Cooperative);

    manager
        .maintain_receivers(vec![authority.clone()])
        .await
        .unwrap();

    assert!(authority.is_current());
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn cooperative_retirement_restarts_grace_for_replacement_epoch() {
    assert_receiver_grace_follows_epoch(RetirementIntent::Cooperative).await;
}

#[tokio::test(start_paused = true)]
async fn inactive_retirement_restarts_grace_for_replacement_epoch() {
    assert_receiver_grace_follows_epoch(RetirementIntent::Inactive).await;
}

async fn assert_receiver_grace_follows_epoch(intent: RetirementIntent) {
    let (ownership, agent_store, manager) = legacy_manager(false, true).await;
    let id = AgentId("retirement-grace".into());
    if matches!(intent, RetirementIntent::Inactive) {
        agent_store
            .create_agent(resources::agent(
                id.as_str(),
                "wkt-1",
                "wsp-1",
                "sbx-1",
                "owner-1",
                AgentStatus::Stopped,
            ))
            .await
            .unwrap();
    }
    let old = manager.coordinator.acquire(&id).await.unwrap().unwrap();
    observe_retirement(&manager, &old, intent).await;
    for _ in 0..21 {
        tokio::time::advance(Duration::from_secs(3)).await;
        manager.coordinator.maintain().await.unwrap();
    }
    // Release outside housekeeping, leaving the old timer to be observed by a successor.
    manager
        .coordinator
        .handoff(&old, old.revoke_transports())
        .await
        .unwrap();
    let next = manager.coordinator.acquire(&id).await.unwrap().unwrap();
    assert!(next.token.epoch > old.token.epoch);
    let receiver = ToggleReceiver::new("replacement-receiver", true);
    ToggleReceiver::install(&next, &receiver);

    observe_retirement(&manager, &next, intent).await;
    assert!(next.is_current());
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        ownership.owner(&id).await.unwrap().unwrap().token,
        next.token
    );

    for _ in 0..20 {
        tokio::time::advance(Duration::from_secs(3)).await;
        manager.coordinator.maintain().await.unwrap();
    }
    assert!(next.is_current());
    observe_retirement(&manager, &next, intent).await;
    assert_eq!(receiver.calls.load(Ordering::SeqCst), 1);
    assert!(ownership.owner(&id).await.unwrap().is_none());
}

async fn observe_retirement(
    manager: &AgentManager,
    authority: &Arc<Authority>,
    intent: RetirementIntent,
) {
    match intent {
        RetirementIntent::Cooperative => manager.maintain_handoffs(vec![authority.clone()]).await,
        RetirementIntent::Inactive => manager.retire_inactive().await,
    }
    .unwrap();
}
