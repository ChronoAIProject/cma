//! Exercise retained Agent output recovery through the production Bridge transport.
use super::startup_scheduling_tests::{claim_memory_startup, memory_startup_receipt};
use super::*;
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentStartupPublication, SandboxMutationGuard};
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder};
use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use layer3_adapter::{AgentOpenRequest, PromptIdentity};

pub(super) mod recorder;
mod transport;
use transport::Policy::{self, Coordinated, Legacy, Shared};

async fn fixture(
    chunks: u64,
    bounded: bool,
    policy: Policy,
    hold_ready: bool,
) -> (
    Harness,
    Agent,
    Arc<transport::Backend>,
    Arc<transport::Journal>,
    tokio::task::JoinHandle<()>,
) {
    fixture_with_settings(chunks, bounded, policy, hold_ready, false).await
}

async fn fixture_with_settings(
    chunks: u64,
    bounded: bool,
    policy: Policy,
    hold_ready: bool,
    configured: bool,
) -> (
    Harness,
    Agent,
    Arc<transport::Backend>,
    Arc<transport::Journal>,
    tokio::task::JoinHandle<()>,
) {
    let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    h.now = SystemTime::now();
    let admitted = h
        .admit_with_first_message(
            "active-recovery",
            vec![],
            (!configured).then_some("original input"),
        )
        .await;
    let claim = claim_memory_startup(&h, &admitted).await;
    let proof = memory_startup_receipt(&h, &claim).await;
    h.now = SystemTime::now();
    assert_eq!(
        h.store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(h.now))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = h.stored(&admitted.id).await;
    if configured {
        let (request, identity) = attachment_request(&h, &ready, proof.authority_fence).await;
        let (updates, receive) = mpsc::channel(16);
        let channel = with_hosted_attachment_identity(
            identity,
            h.adapter.reconnect_agent(
                &h.runtime,
                proof.authority_fence,
                &request,
                (&request.options).into(),
                &proof.conversation_id,
                updates,
            ),
        )
        .await
        .unwrap();
        let initial = h
            .registry
            .attach(
                ready.id.clone(),
                proof.conversation_id.clone(),
                proof.runtime_generation,
                proof.authority_fence,
                ready.capabilities.clone(),
                channel.input,
                receive,
                h.updates.clone(),
            )
            .unwrap();
        h.registry.publish_and_activate(&initial).unwrap();
        let caller = layer2_core::Caller::new(
            ready.owner.clone(),
            layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
        );
        let operations = AgentOperationService::new(h.store.clone(), h.registry.clone());
        operations
            .update_settings(
                &caller,
                &ready.id,
                layer2_core::sandbox::AgentSettings {
                    model: "gpt-6".into(),
                    reasoning_effort: ThinkingEffort::XHigh,
                    permission_mode: PermissionLevel::Guarded,
                    system_prompt: None,
                },
            )
            .await
            .unwrap();
        operations
            .send_message(&caller, &ready.id, "original input".into())
            .await
            .unwrap();
    } else {
        admit_retained_first_message(&h, ready).await;
    }
    let agent = h.stored(&admitted.id).await;
    assert_eq!(agent.status, AgentStatus::Working);
    assert!(agent.conversation.active_turn.is_some());
    h.registry.fence(
        &agent.id,
        agent.conversation.runtime_generation,
        proof.authority_fence,
    );
    h.now = SystemTime::now();
    h.updates
        .record_update(
            &agent.id,
            proof.runtime_generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(layer3_adapter::SessionUpdate::AgentMessageChunk(
                layer3_adapter::ContentChunk::new("saved prefix".into()),
            )),
            rfc3339_at(h.now),
        )
        .await
        .unwrap();
    let agent = h.stored(&admitted.id).await;
    let bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-recovery-worker",
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&bucket),
        placement_revision: 1,
    };
    let page = h
        .store
        .live_agent_connections_in(&scope, None, 2)
        .await
        .unwrap();
    let [observed] = page.candidates.as_slice() else {
        panic!("expected one retained Agent observation");
    };
    assert!(scope.accepts(observed));
    let candidate = &observed.id;
    assert!(candidate.recovery_eligible);
    assert_eq!(candidate.revision, agent.revision);
    assert_eq!(candidate.conversation_id, proof.conversation_id);
    assert_eq!(candidate.runtime_generation, proof.runtime_generation);
    assert!(!h
        .registry
        .published_target_is_attached(&Harness::target(&agent)));
    let (backend, journal, server) =
        transport::start(&h, agent.clone(), chunks, bounded, policy, hold_ready).await;
    h.adapter = super::ledger_hold_tests::receiver_adapter(&h, backend.clone()).await;
    (h, agent, backend, journal, server)
}

async fn admit_retained_first_message(h: &Harness, mut agent: Agent) {
    let parent = h
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let stamp = rfc3339_at(SystemTime::now());
    if agent.conversation.first_message.is_none() {
        agent.conversation.first_message = Some(
            FirstMessageRecord::new("active-recovery", "original input", stamp.clone()).unwrap(),
        );
        let previous = agent.revision;
        agent.revision += 1;
        h.store.save_agent(previous, agent.clone()).await.unwrap();
    }
    let expected_agent_revision = agent.revision;
    let expected_last_seq = agent.conversation.last_seq;
    let fence_sequence = expected_last_seq + 1;
    let turn_sequence = expected_last_seq + 2;
    let first = agent.conversation.first_message.as_mut().unwrap();
    first
        .fence_dispatch(turn_sequence, fence_sequence, stamp.clone())
        .unwrap();
    first.mark_write_confirmed(stamp.clone()).unwrap();
    let origin_key = first.origin_key.clone();
    agent
        .transition(AgentStatus::Working, stamp.clone(), None)
        .unwrap();
    agent.conversation.active_turn = Some(turn_sequence);
    agent.conversation.last_seq += 4;
    h.store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(SandboxMutationGuard::capture(&parent)),
            expected_agent_revision,
            expected_last_seq,
            runtime_generation: agent.conversation.runtime_generation.unwrap(),
            agent,
            appended_at: stamp,
            agent_logs: vec![
                AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::DispatchFenced,
                    recovery_generation: 0,
                },
                AgentLogKind::TurnStarted {
                    model: None,
                    turn_sequence,
                    origin_key: Some(origin_key),
                },
                AgentLogKind::OwnerMessage {
                    content: "original input".into(),
                },
                AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::WriteConfirmed,
                    recovery_generation: 0,
                },
            ],
        })
        .await
        .unwrap();
}

async fn attachment_request(
    h: &Harness,
    agent: &Agent,
    fence: u64,
) -> (AgentOpenRequest, HostedAttachmentIdentity) {
    let parent = h
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let tree = h
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let receipt = agent.work.original_open.as_ref().unwrap();
    let options = crate::sandbox::runtime_options(agent, &parent, &tree);
    let conversation = agent.conversation.conversation_id.as_deref().unwrap();
    let identity = HostedAttachmentIdentity {
        runtime: h.runtime.clone(),
        slot: options.slot.clone(),
        authority_fence: fence,
        boot_id: parent.runtime.unwrap().boot_id.unwrap(),
        rt_op_id: receipt.operation_id.clone(),
        conversation_id: layer3_adapter::ConversationId::new(conversation),
        stream_id: None,
    };
    let request = AgentOpenRequest::new(
        &receipt.operation_id,
        options,
        agent.conversation.conversation_id.clone(),
    );
    (request, identity)
}

async fn start_recovery(
    h: &Harness,
    agent: &Agent,
    fence: u64,
) -> tokio::task::JoinHandle<Result<(), String>> {
    start_recovery_before_publish(h, agent, fence, std::future::ready(())).await
}

async fn start_recovery_before_publish(
    h: &Harness,
    agent: &Agent,
    fence: u64,
    before_publish: impl std::future::Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<Result<(), String>> {
    let target = Harness::target(agent);
    let (request, mut identity) = attachment_request(h, agent, fence).await;
    identity.stream_id = Some(uuid::Uuid::parse_str(transport::STREAM).unwrap());
    let prompt = PromptIdentity::new(
        &target.conversation_id,
        target.runtime_generation,
        agent.conversation.active_turn.unwrap(),
    );
    let runtime = h.runtime.clone();
    let registry = h.registry.clone();
    let adapter = h.adapter.clone();
    let recorder = h.updates.clone();
    let capabilities = agent.capabilities.clone();
    let settings = agent.conversation.settings.clone();
    tokio::spawn(async move {
        let (updates, receive) = mpsc::channel(256);
        let mut recovery = registry
            .begin_recovery(&target, fence, capabilities, receive, recorder)
            .map_err(|error| error.to_string())?;
        let reconnect = async {
            let channel = with_hosted_attachment_identity(
                identity,
                adapter.reconnect_agent_with_prompt(
                    &runtime,
                    fence,
                    &request,
                    (&request.options).into(),
                    &target.conversation_id,
                    Some(prompt),
                    updates,
                ),
            )
            .await?;
            if let Some(settings) = settings {
                channel.input.send(settings.runtime_input()).await?;
            }
            before_publish.await;
            Ok::<_, AdapterError>(channel)
        };
        let channel = tokio::select! {
            biased;
            result = tokio::time::timeout(Duration::from_secs(2), reconnect) => result
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?,
            _ = recovery.stopped() => return Err("original receiver closed".into()),
        };
        assert_eq!(
            channel.conversation_id.as_deref(),
            Some(target.conversation_id.as_str())
        );
        let attachment = recovery
            .finish(channel.input)
            .map_err(|error| error.to_string())?;
        registry
            .publish_and_activate(&attachment)
            .map_err(|error| error.to_string())
    })
}

fn recovery_fence(agent: &Agent) -> u64 {
    agent.operation_fence().checked_add(1).unwrap()
}

#[tokio::test]
async fn active_recovery_drains_retained_backlog_with_the_worker_consumer() {
    for (chunks, bounded, policy) in [
        (600, true, Legacy),
        (600, true, Shared),
        (600, true, Coordinated),
        (600, false, Legacy),
        (64, true, Legacy),
    ] {
        let (h, original, backend, journal, server) = fixture(chunks, bounded, policy, false).await;
        start_recovery(&h, &original, recovery_fence(&original))
            .await
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if journal.acked.lock().unwrap().last() == Some(&(chunks + 1)) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the production worker records and ACKs the original backlog");
        let finished = h.stored(&original.id).await;
        assert_eq!(finished.status, AgentStatus::Ready);
        assert!(finished.work.is_settled());
        assert_eq!(finished.conversation.active_turn, None);
        assert_eq!(
            finished.conversation.conversation_id,
            original.conversation.conversation_id
        );
        assert_eq!(
            finished.conversation.runtime_generation,
            original.conversation.runtime_generation
        );
        let first = finished.conversation.first_message.as_ref().unwrap();
        let original_first = original.conversation.first_message.as_ref().unwrap();
        assert_eq!(first.text, original_first.text);
        assert_eq!(first.attempt, original_first.attempt);
        assert_eq!(first.turn_sequence, original_first.turn_sequence);
        assert_eq!(first.state, FirstMessageDelivery::Completed);
        assert_eq!(
            *journal.acked.lock().unwrap(),
            (1..=chunks + 1).collect::<Vec<_>>()
        );
        let logs = h.store.agent_log(&original.id, 0, 200).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter_map(|entry| match entry.kind {
                    AgentLogKind::TurnCompleted { turn_sequence } => Some(turn_sequence),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [original.conversation.active_turn.unwrap()]
        );
        assert_eq!(
            logs.iter()
                .filter_map(|entry| match &entry.kind {
                    AgentLogKind::AgentMessage { content } => Some(content.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [format!("saved prefix{}", "x".repeat(chunks as usize))]
        );
        use layer3_adapter::hosted::HostedControlTransport as _;
        backend.transport.retire(&h.runtime).await.unwrap();
        server.abort();
    }
}

async fn acknowledged(journal: &transport::Journal) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if journal.acked.lock().unwrap().last() == Some(&(journal.chunks + 1)) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("original retained stream durably recorded");
}

#[tokio::test]
async fn active_recovery_keeps_pending_record_through_handoff_and_commit_retry() {
    for (chunks, cursor, fault) in [(64, 1, 1), (600, 1, 2), (600, 601, 3)] {
        let (mut h, original, backend, journal, server) =
            fixture(chunks, true, Legacy, false).await;
        let gate = recorder::install(&mut h, cursor, fault);
        let run = start_recovery(&h, &original, recovery_fence(&original)).await;
        tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
            .await
            .unwrap();
        assert!(journal
            .acked
            .lock()
            .unwrap()
            .iter()
            .all(|acked| *acked < cursor));
        if chunks == 64 {
            tokio::time::timeout(Duration::from_secs(1), async {
                while !run.is_finished() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("publication transfers the same held recorder without waiting for its write");
        }
        gate.release.notify_one();
        run.await.unwrap().unwrap();
        acknowledged(&journal).await;
        let finished = h.stored(&original.id).await;
        assert_eq!(finished.status, AgentStatus::Ready);
        let logs = h.store.agent_log(&original.id, 0, 200).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::TurnCompleted { .. }))
                .count(),
            1
        );
        assert_eq!(
            *journal.acked.lock().unwrap(),
            (1..=chunks + 1).collect::<Vec<_>>()
        );
        use layer3_adapter::hosted::HostedControlTransport as _;
        backend.transport.retire(&h.runtime).await.unwrap();
        server.abort();
    }
}

#[tokio::test]
async fn active_recovery_open_timeout_retries_original_unacknowledged_turn() {
    let (h, original, backend, journal, server) = fixture(600, true, Legacy, true).await;
    assert!(start_recovery(&h, &original, recovery_fence(&original))
        .await
        .await
        .unwrap()
        .is_err());
    let failed = h.stored(&original.id).await;
    assert!(failed.conversation.conversation_id.is_some());
    assert_eq!(failed.work, original.work);
    assert!(failed.work.lease.is_none());
    assert_eq!(
        failed.conversation.active_turn,
        original.conversation.active_turn
    );
    assert!(journal.acked.lock().unwrap().is_empty());
    tokio::time::timeout(Duration::from_secs(3), journal.closed.notified())
        .await
        .unwrap();
    start_recovery(&h, &failed, recovery_fence(&original))
        .await
        .await
        .unwrap()
        .unwrap();
    acknowledged(&journal).await;
    assert_eq!(h.stored(&original.id).await.status, AgentStatus::Ready);
    use layer3_adapter::hosted::HostedControlTransport as _;
    backend.transport.retire(&h.runtime).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn active_recovery_cancellation_and_fence_leave_output_for_the_successor() {
    for cancel in [true, false] {
        let (mut h, original, backend, journal, server) = fixture(600, true, Legacy, false).await;
        let gate = recorder::install(&mut h, 1, 1);
        let run = start_recovery_before_publish(
            &h,
            &original,
            recovery_fence(&original),
            std::future::pending(),
        )
        .await;
        tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
            .await
            .unwrap();
        assert!(journal.acked.lock().unwrap().is_empty());
        assert!(!h
            .registry
            .published_target_is_attached(&Harness::target(&original)));
        if cancel {
            run.abort();
            let _ = run.await;
        } else {
            h.registry.fence(
                &original.id,
                original.conversation.runtime_generation,
                recovery_fence(&original),
            );
            assert!(run.await.unwrap().is_err());
        }
        tokio::time::timeout(Duration::from_secs(3), journal.closed.notified())
            .await
            .unwrap();
        assert!(journal.acked.lock().unwrap().is_empty());
        gate.release.notify_one();
        start_recovery(&h, &original, recovery_fence(&original) + 1)
            .await
            .await
            .unwrap()
            .unwrap();
        acknowledged(&journal).await;
        assert_eq!(h.stored(&original.id).await.status, AgentStatus::Ready);
        use layer3_adapter::hosted::HostedControlTransport as _;
        backend.transport.retire(&h.runtime).await.unwrap();
        server.abort();
    }
}

#[tokio::test]
async fn active_recovery_consumes_backlog_while_replaying_persisted_settings() {
    let (h, original, backend, journal, server) =
        fixture_with_settings(600, true, Coordinated, false, true).await;
    start_recovery(&h, &original, recovery_fence(&original))
        .await
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while journal.acked.lock().unwrap().last() != Some(&604) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("settings replies and retained history must both progress before publication");
    assert_eq!(
        *journal.requests.lock().unwrap(),
        [
            "session/set_model",
            "session/set_config_option",
            "session/set_mode"
        ]
    );
    assert!(h.stored(&original.id).await.work.is_settled());
    use layer3_adapter::hosted::HostedControlTransport as _;
    backend.transport.retire(&h.runtime).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn recovery_retries_a_late_failure_without_undoing_the_recorded_terminal() {
    let (h, original, backend, journal, server) =
        fixture_with_settings(600, true, Legacy, false, true).await;
    journal.fail_settings.store(true, Ordering::SeqCst);
    assert!(start_recovery(&h, &original, recovery_fence(&original))
        .await
        .await
        .unwrap()
        .is_err());
    let retry = h.stored(&original.id).await;
    assert_eq!(retry.status, AgentStatus::Ready);
    assert_eq!(retry.conversation.active_turn, None);
    assert!(retry.conversation.conversation_id.is_some());
    assert_eq!(retry.work, original.work);
    assert!(
        retry.work.lease.is_none(),
        "late failure releases only the original claim"
    );
    assert!(journal.acked.lock().unwrap().contains(&601));
    let logs = h.store.agent_log(&original.id, 0, 200).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::TurnCompleted { .. }))
            .count(),
        1
    );
    use layer3_adapter::hosted::HostedControlTransport as _;
    backend.transport.retire(&h.runtime).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn recovery_retry_accepts_only_output_progress_of_the_original_claim() {
    use crate::sandbox::agent_worker::same_recovery_observation;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let (h, mut original, _, _, server) = fixture(64, true, Legacy, false).await;
    let turn = original.conversation.active_turn.unwrap();
    let generation = original.conversation.runtime_generation.unwrap();
    let earlier_checkpoint = h
        .store
        .agent_message_checkpoint(&original.id)
        .await
        .unwrap()
        .unwrap();
    h.updates
        .record_update(
            &original.id,
            generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(layer3_adapter::SessionUpdate::AgentMessageChunk(
                layer3_adapter::ContentChunk::new("more retained output".into()),
            )),
            rfc3339_at(h.now),
        )
        .await
        .unwrap();
    let mut progress = h.stored(&original.id).await;
    assert_eq!(progress.conversation.active_turn, Some(turn));
    let checkpoint = h
        .store
        .agent_message_checkpoint(&original.id)
        .await
        .unwrap()
        .unwrap();
    assert!(checkpoint.matches(&progress));
    assert_ne!(checkpoint.assembly, earlier_checkpoint.assembly);
    assert!(same_recovery_observation(&original, &progress));

    let mut turn_lease = ActiveOpLease::successor(
        original.operation_lease(),
        "retained-recovery-turn".into(),
        MajorOpKind::Turn,
        "fixture-recovery-worker".into(),
        i64::try_from(
            h.now
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap(),
    )
    .unwrap();
    turn_lease.op_fence = original.operation_fence() + 1;
    original.hydrate_operation_lease(Some(turn_lease.clone()));
    progress.hydrate_operation_lease(Some(turn_lease.clone()));
    assert!(same_recovery_observation(&original, &progress));

    let mut renewed = progress.clone();
    let lease = turn_lease.renew(turn_lease.lease_until_ms - 1).unwrap();
    renewed.hydrate_operation_lease(Some(lease));
    assert!(same_recovery_observation(&original, &renewed));

    type ObservationChange = (&'static str, fn(&mut Agent));
    let cases: [ObservationChange; 9] = [
        ("settings", |agent| {
            agent.conversation.settings = Some(agent.settings())
        }),
        ("turn", |agent| {
            agent.conversation.active_turn = Some(agent.conversation.active_turn.unwrap() + 1)
        }),
        ("runtime generation", |agent| {
            agent.conversation.runtime_generation =
                Some(agent.conversation.runtime_generation.unwrap() + 1)
        }),
        ("first input", |agent| {
            agent.conversation.first_message.as_mut().unwrap().text = "new input".into()
        }),
        ("first input attempt", |agent| {
            agent.conversation.first_message.as_mut().unwrap().attempt += 1
        }),
        ("stop intent", |agent| {
            agent.requested_stop_reason = Some(AgentStopReason::Owner)
        }),
        ("stopped status", |agent| {
            agent.status = AgentStatus::Stopped
        }),
        ("operation member", |agent| {
            let mut lease = agent.operation_lease().unwrap().clone();
            lease.owner_member = "successor".into();
            agent.hydrate_operation_lease(Some(lease));
        }),
        ("operation fence", |agent| {
            let mut lease = agent.operation_lease().unwrap().clone();
            lease.op_fence += 1;
            agent.hydrate_operation_lease(Some(lease));
        }),
    ];
    for (change, mutate) in cases {
        let mut current = progress.clone();
        mutate(&mut current);
        assert!(!same_recovery_observation(&original, &current), "{change}");
    }

    let terminal = h
        .updates
        .record_update(
            &original.id,
            generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEndedForPrompt {
                prompt_id: PromptIdentity::new(
                    original.conversation.conversation_id.as_ref().unwrap(),
                    generation,
                    turn,
                ),
                response: layer3_adapter::PromptResponse::new(
                    layer3_adapter::TurnStopReason::EndTurn,
                ),
            },
            rfc3339_at(h.now),
        )
        .await
        .unwrap();
    assert!(terminal.appended.iter().any(|entry| matches!(
        &entry.kind,
        AgentLogKind::AgentMessage { content } if content.ends_with("more retained output")
    )));
    let settled = h.stored(&original.id).await;
    assert_eq!(settled.status, AgentStatus::Ready);
    assert_eq!(settled.conversation.active_turn, None);
    assert!(!same_recovery_observation(&progress, &settled));
    assert!(same_recovery_observation(&settled, &settled));

    let mut before_queue = settled;
    before_queue.conversation.first_message = None;
    let mut after_queue = before_queue.clone();
    after_queue.conversation.first_message = Some(
        FirstMessageRecord::new("late-first", "queued during attachment", rfc3339_at(h.now))
            .unwrap(),
    );
    assert!(same_recovery_observation(&before_queue, &after_queue));

    let mut busy_observed = before_queue.clone();
    let mut busy_current = after_queue.clone();
    for agent in [&mut busy_observed, &mut busy_current] {
        agent.status = AgentStatus::Working;
        agent.conversation.active_turn = Some(turn);
    }
    assert!(!same_recovery_observation(&busy_observed, &busy_current));

    let first = after_queue.conversation.first_message.as_mut().unwrap();
    first
        .fence_dispatch_for(turn, 1, 1, rfc3339_at(h.now))
        .unwrap();
    assert!(!same_recovery_observation(&before_queue, &after_queue));
    server.abort();
}

#[tokio::test]
async fn replacement_writer_revalidates_settings_settlement_and_rollback() {
    use crate::sandbox::agent_worker::{retained_attachment_settings, same_recovery_observation};
    use layer2_core::sandbox::{AgentOperationFailure, AgentOperationIntent, AgentOperationRecord};

    let (h, mut pending, _, _, server) = fixture(1, true, Legacy, false).await;
    pending.status = AgentStatus::Ready;
    pending.conversation.active_turn = None;
    pending.conversation.first_message = None;
    pending.conversation.settings = None;
    for (profile, expected) in [
        (
            PermissionLevel::Guarded,
            layer3_adapter::PermissionLevel::Guarded,
        ),
        (
            PermissionLevel::Autonomous,
            layer3_adapter::PermissionLevel::Autonomous,
        ),
    ] {
        pending.profile.content.permission_level = profile;
        let retained = retained_attachment_settings(&pending);
        assert_eq!(retained.permission, expected);
        assert!(
            retained.model.is_none(),
            "legacy profiles supply only the permission"
        );
    }
    pending.profile.content.permission_level = PermissionLevel::Guarded;
    let guarded = layer2_core::sandbox::AgentSettings {
        model: "fixture-model".into(),
        permission_mode: PermissionLevel::Guarded,
        reasoning_effort: ThinkingEffort::Medium,
        system_prompt: None,
    };
    let mut autonomous = guarded.clone();
    autonomous.permission_mode = PermissionLevel::Autonomous;
    let at = rfc3339_at(h.now);
    let sequence = pending.conversation.last_seq;
    let generation = pending.conversation.runtime_generation.unwrap();
    pending.conversation.settings = Some(autonomous.clone());
    pending.conversation.operation = Some(
        AgentOperationRecord::new(
            sequence,
            generation,
            sequence,
            AgentOperationIntent::UpdateSettings {
                settings: autonomous,
                previous: Some(guarded.clone()),
            },
            at.clone(),
        )
        .unwrap(),
    );
    assert!(pending.settings_pending());
    let retained = retained_attachment_settings(&pending);
    assert_eq!(
        retained.permission,
        layer3_adapter::PermissionLevel::Autonomous
    );
    assert!(
        retained.model.is_none(),
        "guarded replay owns the pending model"
    );
    assert!(same_recovery_observation(&pending, &pending));

    let mut settled = pending.clone();
    settled
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .mark_execution_observed(at.clone())
        .unwrap();
    assert!(!settled.settings_pending());
    assert_eq!(
        retained_attachment_settings(&settled).model.as_deref(),
        Some("fixture-model")
    );
    assert_eq!(settled.conversation.settings, pending.conversation.settings);
    assert!(!same_recovery_observation(&pending, &settled));

    let mut rolled_back = pending.clone();
    rolled_back
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .mark_pre_write_failed(AgentOperationFailure {
            code: "fixture_prewrite_refusal".into(),
            detail: "runtime was not reached".into(),
            occurred_at: at,
        })
        .unwrap();
    rolled_back.conversation.settings = Some(guarded);
    assert!(!rolled_back.settings_pending());
    assert!(!same_recovery_observation(&pending, &rolled_back));
    assert!(same_recovery_observation(&rolled_back, &rolled_back));
    rolled_back.profile.content.permission_level = PermissionLevel::Autonomous;
    assert_eq!(
        retained_attachment_settings(&rolled_back).permission,
        layer3_adapter::PermissionLevel::Guarded
    );
    server.abort();
}
