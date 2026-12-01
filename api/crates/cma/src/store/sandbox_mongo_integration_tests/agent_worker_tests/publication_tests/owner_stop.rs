use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_settlement_fences_parents_and_retains_partial_output() {
    for segmented in [false, true] {
        check_owner_stop_fences(false, segmented, false, false, false, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_settlement_refuses_expired_lease_without_takeover() {
    for segmented in [false, true] {
        check_owner_stop_fences(true, segmented, false, false, false, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn owner_stop_settlement_reconciles_a_lost_acknowledgement() {
    for segmented in [false, true] {
        check_owner_stop_fences(false, segmented, true, false, false, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_finalizes_a_published_text_prefix_once() {
    for segmented in [false, true] {
        check_owner_stop_fences(false, segmented, false, true, false, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_first_message_settles_atomically() {
    for segmented in [false, true] {
        check_owner_stop_fences(false, segmented, false, false, true, false).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_stop_settlement_commits_when_workspace_is_removing() {
    for segmented in [false, true] {
        check_owner_stop_fences(false, segmented, false, true, false, true).await;
    }
}

async fn check_owner_stop_fences(
    expire: bool,
    segmented: bool,
    lost_ack: bool,
    incremental: bool,
    bootstrap: bool,
    workspace_removing: bool,
) {
    use crate::store::budget_test_fixture::OwnerStopBudgetFixture;
    use layer2_core::sandbox::store::{
        AgentLogPublicationIdentity, AgentWorkPublication, AgentWorkPublicationLineage,
        AgentWorkPublicationParents,
    };
    use std::time::{Duration, SystemTime};

    let (mut client, name) = database("owner_stop_settlement").await;
    let uncertain_replies = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    if lost_ack {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let mut options = ClientOptions::parse(uri).await.unwrap();
        options.app_name = Some(name.clone());
        let seen = Arc::clone(&uncertain_replies);
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Succeeded(event) = event {
                if event.command_name == "commitTransaction"
                    && event
                        .reply
                        .get_document("writeConcernError")
                        .is_ok_and(|error| error.get_i32("code").ok() == Some(50))
                {
                    seen.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
        client = Client::with_options(options).unwrap();
    }
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut startup = claim_startup_fixture(&store, "stop_settlement").await;
    super::ensure_startup_runtime(&store, &mut startup.sandbox).await;
    let ready =
        super::prepare_startup_ready(&store, &startup, "conversation-stop-settlement").await;
    assert_eq!(
        store
            .publish_startup_ready(&startup, &ready, NOW)
            .await
            .unwrap(),
        AgentStartupPublication::Committed,
    );
    let mut agent = store.get_agent(&startup.agent.id).await.unwrap().unwrap();
    store
        .agent_log
        .delete_many(doc! {"agent_id": agent.id.as_str()})
        .await
        .unwrap();
    let mut history = vec![
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "owner prompt".into(),
        },
    ];
    if bootstrap {
        use layer2_core::sandbox::{FirstMessageDelivery, FirstMessagePurpose, FirstMessageRecord};
        let mut first = FirstMessageRecord::new(&agent.creation_key, "owner prompt", NOW).unwrap();
        first.purpose = Some(FirstMessagePurpose::Setup);
        first.fence_dispatch_for(3, 3, 1, NOW.into()).unwrap();
        first.mark_write_confirmed(NOW.into()).unwrap();
        agent.conversation.first_message = Some(first);
        history.push(AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::WriteConfirmed,
            recovery_generation: 0,
        });
    } else if !incremental {
        history.push(AgentLogKind::AgentMessage {
            content: "partial response".into(),
        });
    }
    store
        .agent_log
        .insert_many(history.iter().enumerate().map(|(index, kind)| {
            log_document(&AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: (index + 1) as u64,
                appended_at: NOW.into(),
                kind: kind.clone(),
            })
            .unwrap()
        }))
        .await
        .unwrap();
    agent.status = AgentStatus::Working;
    agent.work.settle(NOW.into());
    agent.conversation.active_turn = Some(3);
    agent.conversation.last_seq = history.len() as u64;
    agent.revision += 1;
    let mut fields = agent_replacement_fields(&agent).unwrap();
    fields.insert("last_seq", agent.conversation.last_seq as i64);
    store.agents.update_one(
        doc! {"_id": agent.id.as_str()},
        doc! {"$set": fields, "$unset": {(crate::store::agent_log_integrity::INTEGRITY_FIELD): ""}},
    ).await.unwrap();

    if segmented {
        use crate::store::agent_log_segments::publication::request_digest;
        use crate::store::agent_worker_transaction::skill_result_test_support::{
            assert_format, enable_segments,
        };

        enable_segments(&store, &agent).await;
        let adopted = AgentLogKind::ConversationGap { frames: 1 };
        store
            .append_agent_log_keyed(
                &agent.id,
                &AgentLogPublicationIdentity {
                    key: "owner-stop-adoption".into(),
                    appended_at: layer2_core::now_rfc3339(),
                    fingerprint: request_digest(&adopted).unwrap().bytes.try_into().unwrap(),
                },
                adopted.clone(),
            )
            .await
            .unwrap();
        assert_format(&store, &agent.id, true).await;
        history.push(adopted);
        agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    }
    if incremental {
        use layer2_core::sandbox::{
            AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder,
        };
        use layer3_adapter::{ContentBlock, ContentChunk, ConversationUpdate, SessionUpdate};
        let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
            Arc::new(store.clone()),
            Arc::default(),
            None,
            false,
            false,
            None,
            true,
        );
        let result = recorder
            .record_update(
                &agent.id,
                1,
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(ContentChunk::new(
                    ContentBlock::from("partial response"),
                ))),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        let suffix = AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: "partial response".into(),
        };
        assert_eq!(result.appended.len(), 1);
        assert_eq!(result.appended[0].kind, suffix);
        history.push(suffix);
        agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    }
    let budget = OwnerStopBudgetFixture::reserve(&store, &agent, 3).await;

    if workspace_removing {
        let removing = store
            .begin_workspace_removal(&agent.workspace_id, &agent.owner, NOW.into())
            .await
            .unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
    }

    let mut stopping = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: NOW.into(),
        })
        .await
        .unwrap()
        .into_agent();
    let started_at = SystemTime::now();
    let claimed_at = layer2_core::rfc3339_at(started_at);
    let lease_duration = Duration::from_secs(if expire { 2 } else { 60 });
    let expires_at = layer2_core::rfc3339_at(started_at + lease_duration);
    let lease = super::claim_fixture_operation(
        &store,
        &mut stopping,
        MajorOpKind::StopAgent,
        "worker",
        &expires_at,
    )
    .await;
    let claimed = stopping;
    let fence = lease.op_fence;
    let sandbox = store
        .get_sandbox(&claimed.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    seed_stop_acknowledgement(&store, &claimed, &lease, &sandbox, &claimed_at).await;
    assert!(store.has_owner_stop_receipt(&claimed).await.unwrap());

    let mut stopped = claimed.clone();
    let mut terminal_logs = stopped.settle_owner_stop(&claimed_at).unwrap();
    terminal_logs.push(AgentLogKind::Stopped {
        reason: "owner".into(),
    });
    stopped.work.settle(claimed_at.clone());
    stopped.hydrate_operation_lease(Some(lease));
    stopped
        .transition(
            AgentStatus::Stopped,
            claimed_at.clone(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    stopped.conversation.last_seq += terminal_logs.len() as u64;
    let proposal = AgentWorkMutation {
        expected_agent_revision: claimed.revision,
        holder: "worker".into(),
        fence,
        agent: stopped.clone(),
        worktree: None,
        appended_at: claimed_at,
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: claimed.status,
            to: AgentStatus::Stopped,
        }),
        agent_logs: terminal_logs,
    };
    let sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let observed = AgentWorkPublicationParents {
        sandbox_revision: sandbox.revision,
        workspace_revision: workspace.revision,
        worktree_revision: worktree.revision,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    assert_eq!(
        store.commit_agent_work(proposal.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    let stale = AgentWorkPublicationParents {
        sandbox_revision: observed.sandbox_revision + 1,
        ..observed
    };
    assert_eq!(
        store.try_publish_agent_work(proposal.clone(), stale).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(claimed.clone())
    );
    if expire {
        let wait = (started_at + lease_duration)
            .duration_since(SystemTime::now())
            .unwrap_or_default();
        tokio::time::sleep(wait).await;
        assert_eq!(
            store.try_publish_agent_work(proposal, observed).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(claimed));
        let actual: Vec<_> = store
            .agent_log(&agent.id, 0, 20)
            .await
            .unwrap()
            .into_iter()
            .map(|entry| entry.kind)
            .collect();
        assert_eq!(actual, history);
        budget.assert_held(&store).await;
        client.database(&name).drop().await.unwrap();
        return;
    }
    let admin = client.database("admin");
    if lost_ack {
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": {"times": 5_i32},
                "data": {
                    "failCommands": ["commitTransaction"],
                    "appName": &name,
                    "writeConcernError": {
                        "code": 50_i32, "codeName": "MaxTimeMSExpired",
                        "errmsg": "injected owner Stop publication ambiguity",
                    },
                },
            })
            .await
            .unwrap();
    }
    let published = store.try_publish_agent_work(proposal, observed).await;
    if lost_ack {
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert!(uncertain_replies.load(Ordering::SeqCst) > 0);
    }
    assert_eq!(published.unwrap(), AgentWorkPublication::Published);
    if incremental {
        stopped.conversation.last_seq += 1;
    }
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(stopped.clone())
    );
    if bootstrap {
        use layer2_core::sandbox::FirstMessageDelivery;
        let first = stopped.conversation.first_message.as_ref().unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert_eq!(first.turn_sequence, Some(3));
        assert_eq!(first.write_confirmed_at.as_deref(), Some(NOW));
        assert!(stopped
            .plan_owner_restart(&worktree, layer2_core::now_rfc3339())
            .is_ok());
    }
    let entries = store.agent_log(&agent.id, 0, 20).await.unwrap();
    let actual: Vec<_> = entries.iter().map(|entry| entry.kind.clone()).collect();
    assert_eq!(&actual[..history.len()], history);
    budget.assert_settled_once(&store).await;
    let mut terminal = vec![];
    if incremental {
        terminal.push(AgentLogKind::AgentMessage {
            content: "partial response".into(),
        });
    }
    terminal.push(AgentLogKind::TurnInterrupted { turn_sequence: 3 });
    if bootstrap {
        terminal.push(AgentLogKind::FirstMessageChanged {
            state: layer2_core::sandbox::FirstMessageDelivery::Failed,
            recovery_generation: 0,
        });
    }
    terminal.push(AgentLogKind::Stopped {
        reason: "owner".into(),
    });
    assert_eq!(&actual[history.len()..], terminal);
    let mut projection = layer2_core::sandbox::AgentLogProjectionState::default();
    for entry in &entries {
        projection
            .observe(
                &stopped,
                entry,
                layer2_core::sandbox::AgentLogProjectionState::queued_owner(entry),
            )
            .unwrap();
    }
    projection.validate_aggregate(&stopped).unwrap();
    if workspace_removing {
        assert_eq!(
            store
                .get_workspace(&agent.workspace_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorkspaceStatus::Removing
        );
    }
    client.database(&name).drop().await.unwrap();
}

async fn seed_stop_acknowledgement(
    store: &MongoSandboxStore,
    agent: &Agent,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
    at: &str,
) {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use layer2_core::sandbox::store::{AgentRuntimeLineage, AgentStopReceipt};
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::AgentSlot;

    let binding = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let lineage = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: binding.provision_generation.unwrap(),
        home_identity: home.identity().unwrap(),
        boot_id: binding.boot_id.clone().unwrap(),
    };
    let receipt = DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: lineage.sandbox_id.to_string(),
                generation: lineage.generation,
                home_identity: lineage.home_identity.clone(),
                boot_id: lineage.boot_id.clone(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        },
        response: FencedReceipt::new(
            lease.op_fence,
            StopAgentReceipt {
                rt_op_id: lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
                live_processes: 0,
            },
        ),
    };
    let stop = AgentStopReceipt {
        agent_id: agent.id.clone(),
        workspace_id: agent.workspace_id.clone(),
        runtime: lineage,
        operation_id: lease.op_id.clone(),
        originating_fence: lease.originating_fence(),
        completed_at: at.into(),
    };
    assert_eq!(
        store
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                doc! {"$set": {"owner_stop_acknowledgement": {
                    "stop": mongodb::bson::serialize_to_bson(&stop).unwrap(),
                    "worktree_id": agent.worktree_id.as_str(),
                    "conversation_id": agent.conversation.conversation_id.as_ref().unwrap(),
                    "receipt": mongodb::bson::serialize_to_bson(&receipt).unwrap(),
                }}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
}
