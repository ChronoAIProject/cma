use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use super::*;
use cma_conversation_service::AgentOperationService;
use layer2_core::sandbox::{ AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeRegistry,
    AgentRuntimeTarget,
};
use layer3_adapter::{ConversationInput, ConversationInputSender, PromptResponse, TurnStopReason};
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn plain_stop_ack_preserves_immediate_peer_appends_in_fifo_order() {
    use super::super::super::super::{
        execution_tests, work_tests::live_request, worker_permit_tests,
    };
    use execution_tests::cancel_wake_tests::replica;
    use layer2_core::sandbox::agent_io::ControlRevisionPolicy;

    let (client, name) = database("stop_peer_append").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let (store, agent) = execution_tests::prepare_log_fixture(store, agent, 6).await;
    let (store, agent, mut stop, source) = compose_active(store, agent, parent).await;
    // Stop targets a running Turn, after the initial dispatch fence has cleared.
    append(
        &DurableAgentUpdateRecorder::new(Arc::new(store.clone())),
        &agent,
        &mut AgentMessageAssembly::default(),
        "answer",
    )
    .await;
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let _ = public_service(&Arc::new(store.clone()), &agent).await;
    let other = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (store, first_owner) = worker_permit_tests::register(store, &client.database(&name)).await;
    let store = Arc::new(store);
    let (peer, second_owner) = replica(&other, "successor", 1).await;
    let parent = peer.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut next = live_request(&agent, &parent, "next");
    next.queue_capacity = 8;
    let mut later = live_request(&agent, &parent, "later");
    later.queue_capacity = 8;

    // The Stop acknowledgement is admission, before even a single worker poll.
    let original = first_owner.acquire(&agent.id).await.unwrap().unwrap();
    stop.command.expected_agent_revision = agent.revision;
    stop.observed_agent_revision = agent.revision;
    stop.command.admitted_at = layer2_core::now_rfc3339();
    let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    stop.command.queue_deadline = layer2_core::rfc3339_at(deadline);
    stop.revision_policy = ControlRevisionPolicy::PublicCancel;
    let accepted = store.reserve_targeted_control(stop.clone()).await.unwrap();
    let control_id = &accepted.record.receipt.envelope.command_id;
    let next = record(peer.reserve_command(next).await.unwrap());
    let later = record(peer.reserve_command(later).await.unwrap());
    let next_id = &next.receipt.envelope.command_id;
    let later_id = &later.receipt.envelope.command_id;
    assert!(accepted.record.receipt.agent_order < next.receipt.agent_order);
    assert!(next.receipt.agent_order < later.receipt.agent_order);
    assert_eq!(next.target_turn, None);
    assert_eq!(later.target_turn, None);

    let input = ConversationInputSender::spawn(1, |input| async move {
        assert!(matches!(input, ConversationInput::Cancel));
        Ok(())
    });
    let (execution, stops) =
        execution_tests::fixture_interruptible_command_execution(&store, &agent, input);
    let first = AgentCommandWorker::new(store.clone(), execution, "first".into())
        .unwrap()
        .with_ownership(Some(first_owner.clone()));
    let (execution, sends) = execution_tests::fixture_command_execution(&peer, &agent);
    let second = AgentCommandWorker::new(peer.clone(), execution, "second".into())
        .unwrap()
        .with_ownership(Some(second_owner.clone()));
    second.run_scheduled(next_id).await.unwrap();
    // Park an ordinary member writer before the Stop worker enters dispatch.
    let held = worker_permit_tests::hold_member(&store).await;
    let mut ordinary = Box::pin(worker_permit_tests::hold_member(&store));
    assert!(futures_util::poll!(&mut ordinary).is_pending());
    let inspect_order = async {
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while held.waiting_writers() < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the ordinary writer and the pending Stop must share the occupied member");
        let queued = peer.get_command(control_id).await.unwrap().unwrap();
        assert_eq!(
            queued, accepted.record,
            "no claim is visible until dispatch"
        );
        drop(held);
        let _ordinary = ordinary.await;
        let bound = peer.get_command(control_id).await.unwrap().unwrap();
        assert_eq!(
            bound.work.dispatch.as_ref().map(|d| d.turn_sequence),
            Some(accepted.binding.turn_sequence),
            "the Stop must bind its original Turn before the earlier ordinary writer acquires"
        );
    };
    let (stopped, ()) = tokio::join!(first.run_scheduled(control_id), inspect_order);
    stopped.unwrap();
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    // Runtime accepted Cancel but has not reported the end of the original Turn.
    second.run_scheduled(later_id).await.unwrap();
    second.run_scheduled(next_id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    assert_eq!(
        peer.get_command(next_id).await.unwrap().as_ref(),
        Some(&next)
    );
    assert_eq!(
        peer.get_command(later_id).await.unwrap().as_ref(),
        Some(&later)
    );

    first_owner.begin_drain().await;
    first_owner
        .handoff(&original, async { Ok(()) })
        .await
        .unwrap();
    let successor = second_owner.acquire(&agent.id).await.unwrap().unwrap();
    assert!(successor.token.epoch > original.token.epoch);
    let recorder = DurableAgentUpdateRecorder::new(peer.clone());
    let finish = |reason| {
        let recorder = recorder.clone();
        let target = agent.id.clone();
        async move {
            recorder
                .record_update(
                    &target,
                    1,
                    &mut AgentMessageAssembly::default(),
                    &ConversationUpdate::TurnEnded(PromptResponse::new(reason)),
                    layer2_core::now_rfc3339(),
                )
                .await
                .unwrap();
        }
    };
    successor
        .run(finish(TurnStopReason::Cancelled))
        .await
        .unwrap();
    let source_id = &source.receipt.envelope.command_id;
    assert_eq!(
        peer.get_command(source_id).await.unwrap().unwrap().status,
        AgentResponseStatus::Cancelled
    );
    assert_eq!(
        peer.get_command(control_id).await.unwrap().unwrap().status,
        AgentResponseStatus::Completed
    );

    // A stale poll for the newest message cannot jump ahead of Next.
    first.run_scheduled(next_id).await.unwrap();
    second.run_scheduled(later_id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    second.run_scheduled(next_id).await.unwrap();
    let dispatched = peer.get_command(next_id).await.unwrap().unwrap();
    assert_eq!(dispatched.receipt, next.receipt);
    let turn = dispatched.work.dispatch.as_ref().unwrap().turn_sequence;
    assert!(turn > accepted.binding.turn_sequence);
    // Delayed replay of Stop must address its original receipt only.
    stop.observed_agent_revision = peer.get_agent(&agent.id).await.unwrap().unwrap().revision;
    assert_eq!(
        peer.reserve_targeted_control(stop).await.unwrap().binding,
        accepted.binding
    );
    first.run_scheduled(control_id).await.unwrap();
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert_eq!(
        peer.get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .active_turn,
        Some(turn)
    );
    assert_eq!(
        peer.get_command(later_id).await.unwrap().as_ref(),
        Some(&later)
    );
    successor
        .run(finish(TurnStopReason::EndTurn))
        .await
        .unwrap();
    second.run_scheduled(later_id).await.unwrap();
    let last = store.get_command(later_id).await.unwrap().unwrap();
    assert_eq!(last.receipt, later.receipt);
    assert!(last.work.dispatch.unwrap().turn_sequence > turn);
    assert_eq!(sends.load(Ordering::SeqCst), 2);
    client.database(&name).drop().await.unwrap();
}

struct OutputBeforeFence {
    writer: Arc<MongoSandboxStore>,
    recorder: Arc<DurableAgentUpdateRecorder>,
    agent: Agent,
    command_id: AgentCommandId,
    input: ConversationInputSender,
    checkpoints: AtomicUsize,
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for OutputBeforeFence {
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        assert_eq!(target.agent_id, self.agent.id);
        let command = self
            .writer
            .get_command(&self.command_id)
            .await
            .unwrap()
            .unwrap();
        if command.work.dispatch.is_none() {
            assert!(
                command.work.lease.is_none(),
                "a peer must never see the Stop claim without its dispatch binding"
            );
            // The operation service has already read the Agent. Complete one
            // checkpoint on a second store before returning its runtime handle.
            append(
                &self.recorder,
                &self.agent,
                &mut AgentMessageAssembly::default(),
                "answer",
            )
            .await;
            self.checkpoints.fetch_add(1, Ordering::SeqCst);
        }
        Ok(AgentRuntimeConnection {
            capabilities: self.agent.capabilities.clone(),
            input: self.input.clone(),
        })
    }

    async fn fence(&self, _: &layer2_core::AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        panic!("a Stop cannot retire a runtime")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn claimed_interrupt_dispatches_once_across_a_same_turn_output_checkpoint() {
    use crate::store::agent_log_segments::writer_gate::COLLECTION as GATES;

    for (segmented, terminal_first) in [(false, true), (true, true), (false, false), (true, false)]
    {
        let name = format!("cma_claimed_interrupt_{}", uuid::Uuid::new_v4().simple());
        let commands = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = commands.clone();
        let mut options = mongodb::options::ClientOptions::parse(
            std::env::var("CHRONO_TEST_MONGODB_URI").unwrap(),
        )
        .await
        .unwrap();
        options.command_event_handler =
            Some(mongodb::event::EventHandler::callback(move |event| {
                if let mongodb::event::command::CommandEvent::Started(event) = event {
                    let cmd = event.command;
                    if matches!(
                        cmd.get_str("find").ok(),
                        Some("agents" | "agent_command_orders" | "agent_commands" | GATES)
                    ) || cmd.get_str("aggregate").ok() == Some("agent_command_orders")
                        || cmd.contains_key("bulkWrite")
                        || cmd.get_str("insert").ok() == Some("command_authorization_audits")
                        || matches!(
                            cmd.get_str("update").ok(),
                            Some("agent_commands" | "agent_command_orders" | "sandboxes")
                        )
                    {
                        observed.lock().unwrap().push(cmd);
                    }
                }
            }));
        let client = Client::with_options(options).unwrap();
        let (store, agent, parent) = fixture(&name, &client).await;
        let (store, agent) =
            super::super::super::super::execution_tests::prepare_log_fixture(store, agent, 6).await;
        let (store, agent, mut request, _) = compose_active(store, agent, parent).await;
        {
            let observed = commands.lock().unwrap();
            let admission = observed
                .iter()
                .find(|cmd| {
                    cmd.get_str("update").ok() == Some("sandboxes")
                        && cmd.get_array("updates").unwrap().iter().any(|item| {
                            item.as_document()
                                .and_then(|u| u.get_document("u").ok())
                                .and_then(|u| u.get_document("$inc").ok())
                                .is_some_and(|inc| {
                                    inc.contains_key("agent_conversation_admission_fence")
                                })
                        })
                })
                .expect("the source message fences its parent");
            let source = observed
                .iter()
                .filter(|cmd| {
                    cmd.get("lsid") == admission.get("lsid")
                        && cmd.get("txnNumber") == admission.get("txnNumber")
                })
                .filter_map(|cmd| cmd.get_str("update").ok())
                .collect::<Vec<_>>();
            assert_eq!(
                source,
                ["sandboxes", "agent_commands"],
                "a previously claimed message must not rewrite the unchanged lane"
            );
        }
        if segmented {
            super::super::super::super::execution_tests::adopt_log_fixture(
                &store,
                &agent,
                AgentLogKind::ModeChanged {
                    mode: "fixture".into(),
                },
            )
            .await;
        }
        let store = Arc::new(store.with_segment_adoption_enabled(true));
        let _ = public_service(&store, &agent).await;
        let writer = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
            writer.clone(),
            Arc::default(),
            None,
            false,
            false,
            None,
            true,
        );
        append(
            &recorder,
            &agent,
            &mut AgentMessageAssembly::default(),
            "answer",
        )
        .await;
        let current = store.get_agent(&agent.id).await.unwrap().unwrap();
        request.command.expected_agent_revision = current.revision;
        request.observed_agent_revision = current.revision;
        request.command.admitted_at = layer2_core::now_rfc3339();
        let deadline = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        request.command.queue_deadline = layer2_core::rfc3339_at(deadline);
        let admitted = store.reserve_targeted_control(request).await.unwrap();
        let id = admitted.record.receipt.envelope.command_id;
        let writes = Arc::new(AtomicUsize::new(0));
        let count = writes.clone();
        let terminal = {
            let target = agent.id.clone();
            let terminal = recorder.clone();
            move || {
                let recorder = terminal.clone();
                let target = target.clone();
                async move {
                    recorder
                        .record_update(
                            &target,
                            1,
                            &mut AgentMessageAssembly::default(),
                            &ConversationUpdate::TurnEnded(PromptResponse::new(
                                TurnStopReason::Cancelled,
                            )),
                            layer2_core::now_rfc3339(),
                        )
                        .await
                        .unwrap();
                }
            }
        };
        let before = terminal.clone();
        let input = ConversationInputSender::spawn(1, move |input| {
            assert!(matches!(input, ConversationInput::Cancel));
            count.fetch_add(1, Ordering::SeqCst);
            let observe = before();
            async move {
                if terminal_first {
                    observe.await;
                }
                Ok(())
            }
        });
        let runtime = Arc::new(OutputBeforeFence {
            writer,
            recorder,
            agent: agent.clone(),
            command_id: id.clone(),
            input,
            checkpoints: AtomicUsize::new(0),
        });
        let (mut execution, _) =
            super::super::super::super::execution_tests::fixture_command_execution(&store, &agent);
        Arc::get_mut(&mut execution).unwrap().operations =
            AgentOperationService::new(store.clone(), runtime.clone());
        let worker = AgentCommandWorker::new(store.clone(), execution, "worker".into()).unwrap();
        commands.lock().unwrap().clear();
        worker.run_scheduled(&id).await.unwrap();
        if !terminal_first {
            terminal().await;
        }
        let first = store.get_command(&id).await.unwrap().unwrap();
        if first.work.dispatch.is_none() {
            tokio::time::sleep(
                deadline
                    .duration_since(std::time::SystemTime::now())
                    .unwrap_or_default(),
            )
            .await;
            worker.run_scheduled(&id).await.unwrap();
        }
        let settled = store.get_command(&id).await.unwrap().unwrap();
        assert_eq!(
            writes.load(Ordering::SeqCst),
            1,
            "checkpoints={} status={:?} failure={:?} bound={}",
            runtime.checkpoints.load(Ordering::SeqCst),
            settled.status,
            settled.work.failure.map(|f| f.code),
            settled.work.dispatch.is_some()
        );
        assert_eq!(runtime.checkpoints.load(Ordering::SeqCst), 1);
        {
            let commands = commands.lock().unwrap();
            let audit = commands
                .iter()
                .position(|cmd| {
                    cmd.get_array("ops").is_ok_and(|ops| {
                        ops.iter().any(|op| {
                            op.as_document()
                                .and_then(|op| op.get_document("document").ok())
                                .and_then(|d| d.get_str("command_id").ok())
                                == Some(id.as_str())
                        })
                    })
                })
                .expect("the Stop binding writes its own authorization audit");
            assert!(
                commands
                    .iter()
                    .all(|cmd| cmd.get_str("find").ok() != Some(GATES)),
                "a Stop must stay on the current format through write confirmation, segmented={segmented}, terminal_first={terminal_first}"
            );
            let binding = &commands[audit];
            assert!(binding.get_bool("ordered").unwrap());
            let namespaces = binding.get_array("nsInfo").unwrap();
            let ops = binding.get_array("ops").unwrap();
            assert_eq!(ops.len(), 3);
            for (op, (kind, collection)) in ops.iter().zip([
                ("update", "agent_commands"),
                ("update", "agent_command_orders"),
                ("insert", "command_authorization_audits"),
            ]) {
                let index = op.as_document().unwrap().get_i32(kind).unwrap() as usize;
                let ns = namespaces[index]
                    .as_document()
                    .unwrap()
                    .get_str("ns")
                    .unwrap();
                assert_eq!(ns, format!("{name}.{collection}"));
            }
            let session = binding.get_document("lsid").unwrap();
            let txn = binding.get_i64("txnNumber").unwrap();
            let in_binding = |cmd: &&mongodb::bson::Document| {
                cmd.get_document("lsid").ok() == Some(session)
                    && cmd.get_i64("txnNumber").ok() == Some(txn)
            };
            let writes = commands
                .iter()
                .filter(in_binding)
                .filter_map(|cmd| {
                    if cmd.contains_key("bulkWrite") {
                        return Some("bulkWrite");
                    }
                    cmd.get_str("update")
                        .or_else(|_| cmd.get_str("insert"))
                        .ok()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                writes,
                ["sandboxes", "bulkWrite"],
                "bind the Stop, lane and audit in one batch under the parent fence"
            );
            let reads = commands[..audit]
                .iter()
                .filter(in_binding)
                .filter(|cmd| {
                    cmd.get_str("find").ok() == Some("agents")
                        && cmd.get_document("filter").ok() == Some(&doc! {"_id": agent.id.as_str()})
                })
                .count();
            assert_eq!(reads, 1, "reuse the binding transaction's observed Agent");
            let lane_reads = commands[..audit]
                .iter()
                .filter(in_binding)
                .filter_map(|cmd| {
                    if cmd.get_str("aggregate").ok() == Some("agent_command_orders") {
                        Some("lane_and_candidates")
                    } else {
                        cmd.get_str("find").ok().filter(|name| {
                            matches!(*name, "agent_commands" | "agent_command_orders")
                        })
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(lane_reads, ["lane_and_candidates"]);
        }
        let bound = store.get_command(&id).await.unwrap().unwrap();
        let dispatch = bound.work.dispatch.unwrap();
        assert_eq!(dispatch.turn_sequence, admitted.binding.turn_sequence);
        let logs = store
            .agent_log(&agent.id, current.conversation.last_seq, 20)
            .await
            .unwrap();
        assert!(matches!(
            logs[0].kind,
            AgentLogKind::AgentMessageDelta { .. }
        ));
        assert_eq!(logs[1].seq, dispatch.operation_sequence);
        assert!(logs.iter().any(|e| matches!(e.kind, AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == dispatch.turn_sequence)));
        worker.run_scheduled(&id).await.unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        client.database(&name).drop().await.unwrap();
    }
}
