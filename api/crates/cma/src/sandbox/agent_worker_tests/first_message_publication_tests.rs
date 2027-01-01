use super::first_message_cases::memory_ready_first_message;
use super::first_message_contention_tests::{scoped_startup::Fixture, StartupControl};
use super::startup_publication_tests::aborted::{lose_ready_commit_reply, LostReadyReply};
pub(super) use super::startup_publication_tests::aborted::{
    startup_hold, unconfirmed_ready_stays_in_recovery,
};
use super::*;
use cma_core_store::agent_command_store::AgentCommandStore;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer2_core::sandbox::agent_io::{CommandClaimRequest, CommandLedgerError};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use mongodb::bson::{doc, Document};

#[tokio::test]
async fn completed_first_dispatch_preserves_concurrent_agent_metadata_without_resending() {
    let (harness, ready, original, fence) = memory_ready_first_message("Run once").await;
    let sends = Arc::new(AtomicUsize::new(0));
    let input = ConversationInputSender::spawn(1, {
        let store = harness.store.clone();
        let sends = sends.clone();
        let id = ready.id.clone();
        move |_| {
            let store = store.clone();
            let sends = sends.clone();
            let id = id.clone();
            async move {
                sends.fetch_add(1, Ordering::SeqCst);
                for title in [
                    "Draft title",
                    "Edited title",
                    "Owner title during first turn",
                ] {
                    let mut current = store.get_agent(&id).await.unwrap().unwrap();
                    let revision = current.revision;
                    current.revision += 1;
                    current.title = Some(title.into());
                    store.save_agent(revision, current).await.unwrap();
                }
                Ok(())
            }
        }
    });
    let _updates = harness.replace_input(&ready, fence, input);
    let id = &original.envelope.command_id;
    for holder in ["initial-command-worker", "replacement-command-worker"] {
        let worker =
            super::sdk_conformance_tests::command_worker_for_startup(&harness, holder).await;
        worker.run_scheduled(id).await.unwrap();
    }
    let current = harness.stored(&ready.id).await;
    assert_eq!(
        current.title.as_deref(),
        Some("Owner title during first turn")
    );
    let completed = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(completed.receipt, original);
    assert!(completed.work.lease.is_none());
    assert_eq!(
        completed.work.dispatch.unwrap().turn_sequence,
        current.conversation.active_turn.unwrap()
    );
    assert_eq!(sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn expired_command_claim_cannot_release_its_successor_across_timestamp_boundary() {
    let (harness, ready, original, _) = memory_ready_first_message("Run once").await;
    let request = |holder: &str, at: SystemTime| CommandClaimRequest {
        agent_id: ready.id.clone(),
        holder: holder.into(),
        now: rfc3339_at(at),
        expires_at: rfc3339_at(at + Duration::from_secs(30)),
    };
    let old = harness
        .store
        .claim_next_command(request("expired-worker", harness.now))
        .await
        .unwrap()
        .unwrap();
    let renewed_at = harness.now + Duration::from_secs(31);
    let current = harness
        .store
        .claim_next_command(request("successor", renewed_at))
        .await
        .unwrap()
        .unwrap();
    let old_lease = old.work.lease.as_ref().unwrap();
    let current_lease = current.work.lease.as_ref().unwrap();
    assert_ne!(old_lease.claim, current_lease.claim);
    assert_eq!(old.receipt, original);
    assert_eq!(current.receipt, original);
    assert_eq!(
        harness
            .store
            .release_command_claim(&old_lease.claim, rfc3339_at(renewed_at))
            .await,
        Err(CommandLedgerError::StaleClaim)
    );
    assert_eq!(
        harness
            .store
            .get_command(&original.envelope.command_id)
            .await
            .unwrap()
            .unwrap(),
        current
    );
    assert_eq!(harness.stored(&ready.id).await, ready);
}

pub(super) async fn preempt_ready_replay() {
    use layer2_core::ids::AgentCommandId;

    for control in [StartupControl::Stop, StartupControl::Delete] {
        for before_readback in [true, false] {
            let LostReadyReply {
                mut fixture,
                agent,
                lease,
                original,
            } = lose_ready_commit_reply(true, before_readback.then_some(control)).await;
            if !before_readback {
                assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
                let ready = fixture.harness.stored(&agent.id).await;
                control.admit(&fixture, &ready).await;
            }
            let successor = fixture.admitted_lease(&agent.id).await;
            assert_ne!(successor.op_id, lease.op_id);
            assert!(successor.op_fence > lease.op_fence);
            let command = fixture.command(&agent).await.unwrap();
            assert_eq!(command.get("_id"), original.get("_id"));
            let id = AgentCommandId(command.get_str("_id").unwrap().to_owned());
            let worker = super::sdk_conformance_tests::command_worker_for_startup(
                &fixture.harness,
                "preempted-first-command-worker",
            )
            .await;
            let authority = fixture.authority(&agent).await;
            authority
                .run(crate::store::transaction_terminal::box_future(|| {
                    worker.run_scheduled(&id)
                }))
                .await
                .unwrap()
                .unwrap();
            assert!(fixture.wake.is_empty());
            assert!(
                fixture.harness.backend.prompt_acceptances().is_empty(),
                "{control:?} preemption sent a prompt"
            );
            fixture.database.drop().await.unwrap();
        }
    }
}

pub(super) async fn ready_commit_reply_loss(recover_attachment: bool) {
    let LostReadyReply {
        mut fixture,
        agent,
        lease,
        original,
    } = crate::store::transaction_terminal::box_future(|| {
        lose_ready_commit_reply(!recover_attachment, None)
    })
    .await;
    let ready = fixture.harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        fixture.open_calls(),
        1,
        "Ready readback must not repeat Open"
    );
    let retained = fixture.command(&agent).await.unwrap();
    assert_eq!(retained.get("_id"), original.get("_id"));
    assert_eq!(
        retained.get_i64("startup_release_fence").unwrap(),
        lease.op_fence as i64
    );
    assert_eq!(retained.get_str("status").unwrap(), "queued");
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    assert!(fixture.wake.is_empty());
    let snapshot = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert_eq!(snapshot.agents.len(), 1);
    assert_eq!(snapshot.worktrees.len(), 1);
    let command_id = layer2_core::ids::AgentCommandId(retained.get_str("_id").unwrap().to_owned());
    let authority = fixture.authority(&agent).await;
    startup_witness_rejects_changed_origin(&fixture, &agent, &lease, &authority).await;
    if recover_attachment {
        super::first_message_cases::recover_startup_attachment(
            &mut fixture,
            &ready,
            &authority,
            &command_id,
        )
        .await;
    } else {
        let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
        let prompt = layer3_adapter::PromptIdentity::new(
            ready.conversation.conversation_id.as_deref().unwrap(),
            ready.conversation.runtime_generation.unwrap(),
            ready.conversation.last_seq.checked_add(2).unwrap(),
        );
        fixture.harness.backend.lose_next_prompt_acknowledgement(
            &fixture.harness.runtime,
            &slot,
            &prompt,
        );
    }
    for holder in [
        "original-first-command-worker",
        "replacement-first-command-worker",
    ] {
        let worker =
            super::sdk_conformance_tests::command_worker_for_startup(&fixture.harness, holder)
                .await;
        authority
            .run(crate::store::transaction_terminal::box_future(|| {
                worker.run_scheduled(&command_id)
            }))
            .await
            .unwrap()
            .unwrap();
    }
    let prompts = fixture.harness.backend.prompt_acceptances();
    let [prompt] = prompts.as_slice() else {
        panic!(
            "expected exactly one native prompt, received {}",
            prompts.len()
        );
    };
    let current = fixture.harness.stored(&agent.id).await;
    let operation = current.conversation.operation.as_ref().unwrap();
    assert_eq!(
        operation.state,
        layer2_core::sandbox::AgentOperationDelivery::RecoveryRequired,
        "the accepted native prompt lost its separate acknowledgement"
    );
    let turn = current.conversation.active_turn.unwrap();
    let generation = ready.conversation.runtime_generation.unwrap();
    let command = fixture
        .harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.receipt.envelope.command_id, command_id);
    let dispatch = command.work.dispatch.unwrap();
    assert_eq!(dispatch.turn_sequence, turn);
    assert_eq!(dispatch.runtime_generation, generation);
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let conversation = snapshot.agents[&slot].to_string();
    assert_eq!(prompt.slot, slot);
    assert_eq!(
        prompt.conversation_id,
        layer3_adapter::ConversationId::new(conversation.as_str())
    );
    assert_eq!(prompt.handle, fixture.harness.runtime);
    assert_eq!(prompt.authority_fence, lease.op_fence);
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(&conversation, generation, turn)
    );
    assert!(matches!(
        prompt.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == "Run once"
    ));
    fixture.database.drop().await.unwrap();
}

async fn startup_witness_rejects_changed_origin(
    fixture: &Fixture,
    admitted: &Agent,
    lease: &ActiveOpLease,
    authority: &layer2_core::agent_ownership::Authority,
) {
    use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady};
    use mongodb::bson;

    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": admitted.id.as_str()};
    let row = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let witness = row.get_document("startup_ready_receipt").unwrap();
    let proof: AgentStartupReady =
        bson::deserialize_from_document(witness.get_document("proof").unwrap().clone()).unwrap();
    let mut lease = lease.clone();
    lease.owner_member.clone_from(&authority.token.instance_id);
    let store = &fixture.harness.store;
    let claim = AgentStartupClaim {
        lease,
        receiver_epoch: Some(authority.token.epoch),
        agent: admitted.clone(),
        sandbox: store
            .get_sandbox(&admitted.sandbox_id)
            .await
            .unwrap()
            .unwrap(),
        sandbox_fence: None,
        workspace: store
            .get_workspace(&admitted.workspace_id)
            .await
            .unwrap()
            .unwrap(),
        workspace_fence: None,
        worktree: bson::deserialize_from_document(
            witness.get_document("worktree_source").unwrap().clone(),
        )
        .unwrap(),
        first_command: bson::deserialize_from_bson(witness.get("first_command").unwrap().clone())
            .unwrap(),
        first_command_hold: bson::deserialize_from_bson(
            witness.get("first_command_hold").unwrap().clone(),
        )
        .unwrap(),
        startup_open_payload: None,
    };
    assert!(store
        .read_runtime_attachment(&authority.token, Some((&claim, &proof)))
        .await
        .unwrap()
        .is_some());
    let origin = witness.get_document("open_provenance").unwrap();
    let wrong_boot = if origin
        .get_document("runtime")
        .unwrap()
        .get_str("boot_id")
        .unwrap()
        == "a".repeat(32)
    {
        "b".repeat(32)
    } else {
        "a".repeat(32)
    };
    for (field, changed) in [
        (
            "startup_ready_receipt.open_provenance.runtime.boot_id",
            bson::Bson::String(wrong_boot),
        ),
        (
            "startup_ready_receipt.open_request_sha256",
            bson::Bson::String("0".repeat(64)),
        ),
        (
            "startup_ready_receipt.originating_fence",
            bson::Bson::Int64(0),
        ),
    ] {
        agents
            .update_one(filter.clone(), doc! {"$set": {field: changed}})
            .await
            .unwrap();
        assert!(
            store
                .read_runtime_attachment(&authority.token, Some((&claim, &proof)))
                .await
                .unwrap()
                .is_none(),
            "accepted changed {field}"
        );
        agents
            .update_one(
                filter.clone(),
                doc! {"$set": {"startup_ready_receipt": witness.clone()}},
            )
            .await
            .unwrap();
    }
    assert!(fixture.wake.is_empty());
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
}

pub(super) async fn crash_before_first_prompt_write_keeps_the_original_binding() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::ids::AgentCommandId;
    use layer2_core::sandbox::AgentOperationDelivery;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let mut fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let agent = fixture
        .harness
        .admit_with_first_message("crash-before-write", Vec::new(), Some("Run once"))
        .await;
    fixture.run_startup(&agent.id).await;
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    let ready = fixture.harness.stored(&agent.id).await;
    let command = fixture.command(&agent).await.unwrap();
    let lease_fence = u64::try_from(command.get_i64("startup_release_fence").unwrap()).unwrap();
    let id = AgentCommandId(command.get_str("_id").unwrap().into());
    let authority = fixture.authority(&agent).await;
    fixture.harness.registry.detach_owner(&authority.token);
    let (entered, before_write) = tokio::sync::oneshot::channel();
    let (mut cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
    let gate = Arc::new(Mutex::new(Some((entered, cancelled))));
    let input = ConversationInputSender::spawn(1, move |input| {
        let gate = gate.lock().unwrap().take();
        async move {
            assert!(matches!(
                input,
                ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
            ));
            let (entered, cancelled) =
                gate.expect("only the original dispatch can reach the writer");
            entered.send(()).unwrap();
            cancelled.await.unwrap();
            Err(AdapterError::PromptNotWritten(
                "fixture writer retired".into(),
            ))
        }
    });
    let (_updates, receive) = mpsc::channel(4);
    authority
        .run(async {
            let registry = &fixture.harness.registry;
            let attachment = registry
                .attach(
                    agent.id.clone(),
                    ready.conversation.conversation_id.clone().unwrap(),
                    ready.conversation.runtime_generation.unwrap(),
                    lease_fence,
                    ready.capabilities.clone(),
                    input,
                    receive,
                    Arc::new(NoopRecorder),
                )
                .unwrap();
            registry.publish_and_activate(&attachment).unwrap();
        })
        .await
        .unwrap();
    let worker = super::sdk_conformance_tests::command_worker_for_startup(
        &fixture.harness,
        "crashed-command",
    )
    .await;
    tokio::time::timeout(Duration::from_secs(10), async {
        let run = authority.run(crate::store::transaction_terminal::box_future(|| {
            worker.run_scheduled(&id)
        }));
        tokio::pin!(run);
        tokio::select! {
            reached = before_write => reached.expect("dispatch reached its writer"),
            result = &mut run => panic!("dispatch completed before the write boundary: {result:?}"),
        }
        let bound = fixture
            .harness
            .store
            .get_command(&id)
            .await
            .unwrap()
            .unwrap();
        assert!(bound.work.dispatch.is_some());
        assert!(!cancel.is_closed());
        assert_eq!(
            fixture
                .harness
                .stored(&agent.id)
                .await
                .conversation
                .operation
                .unwrap()
                .state,
            AgentOperationDelivery::DispatchFenced
        );
    })
    .await
    .expect("bounded pause after the durable dispatch bind");
    // The worker disappeared before the proof returned. A later worker can
    // reconcile the binding, but has no durable permission to send again.
    tokio::time::timeout(Duration::from_secs(5), cancel.closed())
        .await
        .expect("the abandoned send must stop the blocked writer");
    let original = fixture
        .harness
        .store
        .get_command(&id)
        .await
        .unwrap()
        .unwrap();
    let successor = super::sdk_conformance_tests::command_worker_for_startup(
        &fixture.harness,
        "successor-after-crash",
    )
    .await;
    authority
        .run(crate::store::transaction_terminal::box_future(|| {
            successor.run_scheduled(&id)
        }))
        .await
        .unwrap()
        .unwrap();
    let retained = fixture
        .harness
        .store
        .get_command(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.receipt, original.receipt);
    assert_eq!(retained.work.dispatch, original.work.dispatch);
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
    assert!(fixture.wake.is_empty());
    fixture.database.drop().await.unwrap();
}
