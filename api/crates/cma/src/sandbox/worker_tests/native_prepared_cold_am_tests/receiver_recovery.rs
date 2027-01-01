//! Recover a queued Message through paced receiver housekeeping across four Sandbox boots.
use crate::sandbox::worker_tests::native_suspension_tests::{runtime_image, FencedNativeFixture};
use crate::store::MongoSandboxStore;
use cma_core_store::agent_command_store::AgentCommandStore;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::{
    agent_ownership::{
        Authority, MaintenancePolicy, Member, OwnershipCoordinator, OwnershipError, Settlement,
        DEFAULT_LEASE_MS, PROTOCOL_VERSION,
    },
    sandbox::{
        agent_io::AgentResponseStatus,
        store::{AgentStore, SandboxLifecycleCommand, SandboxLifecycleCommandStore},
        AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder, Sandbox,
        SandboxReviveCause, SandboxStatus,
    },
};
use layer3_adapter::{
    hosted::HostedControlTransport, owner_protocol::TransportAuthority, wire::RequestFrame,
    ContentBlock, ContentChunk, ConversationUpdate, PromptResponse, SessionUpdate, TurnStopReason,
};
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, SystemTime},
};
#[path = "receiver_recovery/wire.rs"]
mod wire;
use wire::Wire;

struct Manager {
    coordinator: Arc<OwnershipCoordinator>,
    store: Arc<MongoSandboxStore>,
    heartbeat: tokio::task::JoinHandle<()>,
}

impl Manager {
    async fn owned_count(&self) -> u32 {
        self.coordinator
            .store
            .membership()
            .await
            .unwrap()
            .members
            .into_iter()
            .find(|member| member.instance_id == self.coordinator.instance_id)
            .unwrap()
            .owned_agents
    }

    async fn start(store: &MongoSandboxStore, id: &str) -> Self {
        let store = Arc::new(
            store
                .clone()
                .enable_agent_ownership(id.into())
                .await
                .unwrap(),
        );
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.agent_ownership.as_ref().unwrap().clone(),
            Member {
                instance_id: id.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: format!("http://{id}.invalid"),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
            true,
            MaintenancePolicy::ContainFailures,
        )
        .await
        .unwrap();
        coordinator.install_pause_lookup(store.clone());
        let runner = coordinator.clone();
        let heartbeat = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                runner.maintain().await.unwrap();
            }
        });
        Self {
            coordinator,
            store,
            heartbeat,
        }
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        self.heartbeat.abort();
    }
}

async fn resume(fixture: &FencedNativeFixture, paused: &Sandbox) -> Sandbox {
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    Box::pin(fixture.drive(&paused.id, SandboxStatus::Active, &runtime_image())).await
}

async fn active_authority(
    left: Manager,
    right: Manager,
    id: &layer2_core::AgentId,
) -> (Manager, Manager, Arc<Authority>) {
    left.coordinator.maintain().await.unwrap();
    right.coordinator.maintain().await.unwrap();
    if let Some(owner) = left.coordinator.acquire(id).await.unwrap() {
        (left, right, owner)
    } else {
        let owner = right
            .coordinator
            .acquire(id)
            .await
            .unwrap()
            .expect("one eligible member owns the parent shard");
        (right, left, owner)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn queued_messages_revive_a_twice_paused_sandbox_after_the_receiver_lease() {
    Box::pin(exercise(false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn manual_resume_dispatches_a_message_blocked_on_the_first_boot_receiver() {
    Box::pin(exercise(true)).await;
}

async fn exercise(manual: bool) {
    let mut fixture = FencedNativeFixture::new().await;
    fixture.store.prepare_receiver_command_bindings().await;
    let image = runtime_image();
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let first = Box::pin(fixture.drive(&created.id, SandboxStatus::Active, &image)).await;
    let agent = Box::pin(fixture.prepare_agent(&first, SystemTime::now(), 1)).await;
    let left = Manager::start(&fixture.store, "fixture-member").await;
    let right = Manager::start(&fixture.store, "receiver-peer").await;
    let (owner, peer, authority) = active_authority(left, right, &agent.id).await;
    let wire = Wire::start(&first).await;
    let original_pod = wire.original_pod();
    let mut active = first.clone();
    // Three earlier physical Pods have confirmed this exact Agent epoch.
    for expected_boots in 1..=3 {
        wire.bind(&active).await;
        authority
            .run(
                wire.transport
                    .exchange(&wire.handle, RequestFrame::Resources),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(wire.confirmed_boots(&authority.owner()), expected_boots);
        wire.transport.retire(&wire.handle).await.unwrap();
        let paused = Box::pin(fixture.pause(&active)).await;
        wire.reflect(&paused);
        active = Box::pin(resume(&fixture, &paused)).await;
    }
    wire.bind(&active).await;
    assert!(Arc::ptr_eq(
        &authority,
        &owner.coordinator.acquire(&agent.id).await.unwrap().unwrap()
    ));
    // Keep the fourth boot's exchange active so its real periodic renewal runs.
    let (resources, release_resources) = wire.hold_reply("control");
    let mut exchange = Box::pin(
        authority.run(
            wire.transport
                .exchange(&wire.handle, RequestFrame::Resources),
        ),
    );
    tokio::select! {
        reply = &mut exchange => panic!("Resources completed before its held reply: {reply:?}"),
        result = tokio::time::timeout(Duration::from_secs(10), resources) => result.unwrap().unwrap(),
    }
    assert_eq!(wire.confirmed_boots(&authority.owner()), 4);
    // The Message is durable while the fourth boot is still Active. Its first
    // worker attempt below observes the in-flight Pause and fenced Agent owner.
    let ready = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    let mut commands = Vec::new();
    for key in if manual {
        &["one"][..]
    } else {
        &["one", "two"][..]
    } {
        commands.push(
            fixture
                .store
                .receiver_fixture_message(&ready, &active, key)
                .await,
        );
    }
    let first_id = &commands[0].receipt.envelope.command_id;
    let (worker, sends) = owner
        .store
        .receiver_fixture_worker(&ready, owner.coordinator.clone());
    let (peer_worker, peer_sends) = peer
        .store
        .receiver_fixture_worker(&ready, peer.coordinator.clone());

    let (challenged, allow_renewal) = wire.hold_reply("challenge");
    let (renewed, release_confirm) = wire.hold_reply("confirm");
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            None,
        ))
        .await
        .unwrap();
    // Gate the challenge reply as well: even on a slow host, the durable renewal
    // cannot start until the accepting Pause transaction above has returned.
    tokio::time::timeout(Duration::from_secs(8), challenged)
        .await
        .unwrap()
        .unwrap();
    allow_renewal.send(()).unwrap();
    // A Confirm on the wire proves the challenge and durable Agent lease renewal finished.
    tokio::time::timeout(Duration::from_secs(8), renewed)
        .await
        .expect("the live receiver must renew after Pause acceptance")
        .unwrap();
    drop(exchange);
    wire.transport.retire(&wire.handle).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), authority.revoked())
        .await
        .unwrap();
    assert!(authority.receiver_cancelled());
    drop((release_resources, release_confirm));
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Pausing
    );
    assert_eq!(
        owner.coordinator.retirement_background(&authority).await,
        Err(OwnershipError::Stale)
    );
    assert!(matches!(
        owner.coordinator.acquire(&agent.id).await,
        Err(OwnershipError::Stale)
    ));

    worker.run_scheduled(first_id).await.unwrap();
    peer_worker.run_scheduled(first_id).await.unwrap();
    assert_eq!(
        fixture.store.get_command(first_id).await.unwrap().unwrap(),
        commands[0]
    );
    assert_eq!(
        (
            sends.load(Ordering::SeqCst),
            peer_sends.load(Ordering::SeqCst)
        ),
        (0, 0)
    );
    assert_eq!(owner.owned_count().await, 1);
    let paused = Box::pin(fixture.drive(&first.id, SandboxStatus::Paused, &image)).await;
    let committed_at = tokio::time::Instant::now();
    wire.reflect(&paused);
    if manual {
        // Keep the oldest Pod visible across one due housekeeping pass. Neither manager
        // can dispatch the Message on this evidence, even after the owner lease elapses.
        wire.set_pod(original_pod);
        tokio::time::sleep(Duration::from_millis(DEFAULT_LEASE_MS + 1)).await;
        assert!(matches!(
            owner.coordinator.retirement_background(&authority).await,
            Err(_) | Ok(None)
        ));
        worker.run_scheduled(first_id).await.unwrap();
        peer_worker.run_scheduled(first_id).await.unwrap();
        assert_eq!(owner.owned_count().await, 1);
        assert_eq!(
            fixture.store.get_command(first_id).await.unwrap().unwrap(),
            commands[0]
        );
        assert_eq!(
            (
                sends.load(Ordering::SeqCst),
                peer_sends.load(Ordering::SeqCst)
            ),
            (0, 0)
        );
        let resumed = Box::pin(resume(&fixture, &paused)).await;
        wire.reflect(&resumed);
    }
    assert!(!owner.heartbeat.is_finished() && !peer.heartbeat.is_finished());
    // These are the same discovery and paced retirement calls as service_retirements.
    // A worker waiting for ownership only retries ordinary acquire.
    let mut eligible_at = None;
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let pending = owner.coordinator.cancelled_receivers().await;
            assert_eq!(pending.len(), 1);
            assert!(Arc::ptr_eq(&pending[0], &authority));
            if !owner
                .coordinator
                .background_cleanup_deferred(&agent.id)
                .await
            {
                eligible_at.get_or_insert_with(tokio::time::Instant::now);
            }
            match owner.coordinator.retirement_background(&pending[0]).await {
                Ok(Some(Settlement::Released)) => break,
                Ok(None) => tokio::time::sleep(Duration::from_secs(1)).await,
                result => {
                    panic!("ordinary housekeeping retained the earlier boot receivers: {result:?}")
                }
            }
        }
    })
    .await
    .expect("ordinary housekeeping must settle all four boots and release the exact owner");
    if !manual {
        let delay = eligible_at.unwrap().duration_since(committed_at);
        assert!(
            delay <= Duration::from_secs(6),
            "first due housekeeping pass after Pause took {delay:?}"
        );
    }
    assert!(owner.coordinator.cancelled_receivers().await.is_empty());
    assert_eq!(owner.owned_count().await, 0);
    assert!(owner
        .coordinator
        .store
        .owner(&agent.id)
        .await
        .unwrap()
        .is_none());
    worker.run_scheduled(first_id).await.unwrap();
    if manual {
        assert_eq!(
            sends.load(Ordering::SeqCst),
            1,
            "queued Message must dispatch after manual Resume"
        );
    } else {
        assert_eq!(fixture.stored(&first.id).await.status, SandboxStatus::Reviving,
            "the Message already waiting at Pause commit must schedule Revive after housekeeping releases ownership");
        Box::pin(fixture.drive(&first.id, SandboxStatus::Active, &image)).await;
    }
    let next = owner.coordinator.acquire(&agent.id).await.unwrap().unwrap();
    assert!(next.token.epoch > authority.token.epoch);
    if let [first_command, second_command] = commands.as_slice() {
        assert_eq!(
            second_command.receipt.agent_order,
            first_command.receipt.agent_order + 1
        );
        let second_id = &second_command.receipt.envelope.command_id;
        worker.run_scheduled(second_id).await.unwrap();
        assert_eq!(
            owner.store.get_command(second_id).await.unwrap().unwrap(),
            *second_command
        );
        assert_eq!(sends.load(Ordering::SeqCst), 0);
    }
    let mut last_turn = None;
    for (index, command) in commands.iter().enumerate() {
        let id = &command.receipt.envelope.command_id;
        worker.run_scheduled(id).await.unwrap();
        worker.run_scheduled(id).await.unwrap();
        let working = owner.store.get_agent(&agent.id).await.unwrap().unwrap();
        let turn = working
            .conversation
            .active_turn
            .expect("the queued Message owns a turn");
        assert!(last_turn.is_none_or(|previous| previous < turn));
        last_turn = Some(turn);
        assert_eq!(sends.load(Ordering::SeqCst), index + 1);
        let generation = working.conversation.runtime_generation.unwrap();
        let recorder = DurableAgentUpdateRecorder::new(owner.store.clone());
        let mut assembly = AgentMessageAssembly::default();
        for reply in [
            ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(ContentChunk::new(
                ContentBlock::from("Reply"),
            ))),
            ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
        ] {
            next.run(recorder.record_update(
                &agent.id,
                generation,
                &mut assembly,
                &reply,
                layer2_core::now_rfc3339(),
            ))
            .await
            .unwrap()
            .unwrap();
        }
        owner.store.reconcile_command(id).await.unwrap();
        worker.run_scheduled(id).await.unwrap();
        let completed = owner.store.get_command(id).await.unwrap().unwrap();
        assert_eq!(completed.receipt, command.receipt);
        assert_eq!(completed.status, AgentResponseStatus::Completed);
        assert_eq!(sends.load(Ordering::SeqCst), index + 1);
    }
    drop((owner, peer));
    fixture.finish().await;
}
