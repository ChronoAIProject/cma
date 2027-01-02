use super::*;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
    execution_tests::fixture_command_execution, record, work_tests::live_request,
};
use cma_core_store::credit_standing::{CreditAdmission, CreditStart};
use cma_core_store::guarded::TransitionOutcome;
use layer2_core::agent_ownership::{
    Authority, OwnershipToken, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::agent_io::{
    AgentCommandStore, AgentCommandWorker, AgentCommandWorkerStore, AgentResponseStatus,
};
use layer2_core::sandbox::store::owner_restart_ready;
use layer2_core::sandbox::{
    AgentConversationError, AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder,
};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, MutationProvenance, ReopenAgent, Reopened, RestartAgentPayload,
    RestartAgentReceipt, RestartAgentRequest, RuntimeIdentity,
};
use layer3_adapter::wire::FencedReceipt;
use layer3_adapter::{AgentOpenRequest, ConversationId, ConversationMetadata, ConversationUpdate};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn owner_restart_ready_reconciles_ambiguous_commit_and_keeps_history() {
    for segmented in [false, true] {
        Box::pin(publish_ready(segmented)).await;
    }
}

async fn publish_ready(segmented: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!(
        "cma_restart_ready_{}_{}",
        std::process::id(),
        DATABASE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
    );
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let ambiguous_commits = Arc::new(AtomicU64::new(0));
    let observed = ambiguous_commits.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Succeeded(event) = event {
            if event.command_name == "commitTransaction"
                && event.reply.get_document("writeConcernError").is_ok()
            {
                observed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    crate::store::migrations::prepare_bindings_for_test(&client.database(&name)).await;
    crate::store::open_operation_ledger(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let predecessor = ready_conversation_fixture(&store, "restart-publication").await;
    let parent = store
        .get_sandbox(&predecessor.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let old_command = record(
        store
            .reserve_command(live_request(&predecessor, &parent, "before-stop"))
            .await
            .unwrap(),
    );
    let old_id = &old_command.receipt.envelope.command_id;
    let (mut stopped, source) = stop_fixture(&store, predecessor).await;
    let mut cancelled = old_command.clone();
    cancelled.status = AgentResponseStatus::Cancelled;
    cancelled.revision += 1;
    cancelled.work.lease = None;
    cancelled.work.failure = None;
    assert_eq!(
        store.get_command(old_id).await.unwrap(),
        Some(cancelled.clone())
    );
    if segmented {
        cancellation::adopt(&client, &name, &store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    let history = store.agent_log(&stopped.id, 0, 20).await.unwrap();
    let mut original = request(&stopped, &source, "publish-ready", [1; 32]);
    let now = SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    original.requested_at.clone_from(&at);
    let accepted = store
        .schedule_agent_restart(original.clone())
        .await
        .unwrap();
    let starting = store.get_agent(&stopped.id).await.unwrap().unwrap();
    assert_eq!(
        starting.work.pre_restart_command_order,
        Some(old_command.receipt.agent_order)
    );
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    let old_checkpoint = store.agent_message_checkpoint(&starting.id).await.unwrap();
    assert_predecessor_output_refused(&store, &recorder, &starting, &at).await;
    let authority = Authority::new(
        OwnershipToken {
            agent_id: starting.id.clone(),
            instance_id: "restart-worker".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(120),
    );
    let candidate = ScopedCandidate {
        id: starting.id.clone(),
        sandbox_id: starting.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(starting.sandbox_id.as_str()),
        placement_revision: 1,
    };
    let buckets = [candidate.shard_id];
    let scope = WorkScope {
        member_instance_id: &authority.token.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: candidate.placement_revision,
    };
    let (_, sandbox, _, worktree, lease, status, epoch) = authority
        .run(store.claim_scoped_agent_control(&scope, &candidate, now))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(status, AgentStatus::Restarting);
    assert_eq!(epoch, authority.token.epoch);
    let claimed = store.get_agent(&starting.id).await.unwrap().unwrap();
    assert_eq!(claimed.operation_lease(), Some(&lease));
    let mut stored_claim = claimed.clone();
    // A heartbeat can extend this claim between the worker's read and its dispatch.
    if segmented {
        let mut renewed_lease = lease.clone();
        renewed_lease.lease_until_ms += 50;
        let renewed = store.agents.update_one(
            doc! {"_id": claimed.id.as_str(), "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap()},
            doc! {"$set": {"op_lease.lease_until_ms": renewed_lease.lease_until_ms}},
        ).await.unwrap();
        assert_eq!(renewed.modified_count, 1);
        stored_claim.hydrate_operation_lease(Some(renewed_lease));
        let mut other = lease.clone();
        other.owner_member.push_str("-other");
        assert_eq!(
            store.scoped_restart_source(&claimed, &other).await,
            Err(SandboxStoreError::Conflict)
        );
    }
    assert_eq!(
        store.scoped_restart_source(&claimed, &lease).await.unwrap(),
        source
    );
    let (restart, open) = restart_effect((&claimed, &sandbox, &worktree), &lease, &source);
    let dispatch = authority
        .run(store.pin_scoped_restart_dispatch(&claimed, &lease, restart.clone(), open.clone()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let response = FencedReceipt::new(
        lease.op_fence,
        RestartAgentReceipt {
            rt_op_id: restart.request.rt_op_id.clone(),
            reopened: Reopened {
                agent_id: restart.request.agent.agent_id.clone(),
                conversation_id: restart.request.agent.conversation_id.clone(),
            },
        },
    );
    let acknowledgement = DurableAgentControlReceipt::restart(&restart, response.clone()).unwrap();
    assert_predecessor_output_refused(&store, &recorder, &stored_claim, &at).await;
    assert_eq!(
        store.agent_message_checkpoint(&claimed.id).await.unwrap(),
        old_checkpoint
    );
    let mut expected = owner_restart_ready(&claimed, &lease, &response, at.clone()).unwrap();
    expected.conversation.runtime_generation = Some(accepted.next_incarnation);
    expected.conversation.last_seq = claimed.conversation.last_seq + 2;
    let events = store
        .sandbox_events(&claimed.sandbox_id, 0, 100)
        .await
        .unwrap();
    let admin = client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5_i32},
            "data": {
                "failCommands": ["commitTransaction"], "appName": &name,
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous Agent restart publication",
                },
            },
        })
        .await
        .unwrap();
    let publication = authority
        .run(store.publish_scoped_restart_ready(&claimed, &lease, &dispatch, &acknowledgement, &at))
        .await
        .unwrap();
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(ambiguous_commits.load(Ordering::Relaxed), 5);
    assert_eq!(publication.unwrap(), TransitionOutcome::Applied);
    let ready = store.get_agent(&stopped.id).await.unwrap().unwrap();
    assert_eq!(ready, expected);
    assert_eq!(
        ready.conversation.conversation_id,
        stopped.conversation.conversation_id
    );
    assert_eq!(ready.conversation.runtime_generation, Some(2));
    assert_eq!(ready.worktree_id, stopped.worktree_id);
    assert!(ready.work.cleanup_debt.is_empty());
    assert!(ready.operation_lease().is_none());
    let row = store
        .agents
        .find_one(doc! {"_id": ready.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document("agent_settled_operation").unwrap(),
        &doc! {
            "operation_id": &lease.op_id,
            "op_fence": i64::try_from(lease.op_fence).unwrap(),
            "observation_generation": i64::try_from(ready.revision).unwrap(),
        }
    );
    let retained: AgentOpenRequest = mongodb::bson::deserialize_from_document(
        row.get_document("control_restart_connection_v1")
            .unwrap()
            .clone(),
    )
    .unwrap();
    assert_eq!(retained, open);
    assert!(!row.contains_key("control_restart_active_v1"));
    assert!(!row.contains_key("control_restart_dispatch_v1"));
    assert!(!row.contains_key("agent_restart_dispatch"));
    assert_eq!(
        row.get("agent_restart_finality"),
        Some(&mongodb::bson::serialize_to_bson(&acknowledgement).unwrap())
    );
    let after_events = store
        .sandbox_events(&ready.sandbox_id, 0, 100)
        .await
        .unwrap();
    assert_eq!(&after_events[..events.len()], events);
    assert_eq!(after_events.len(), events.len() + 1);
    assert_eq!(
        after_events.last().unwrap().kind,
        SandboxEventKind::AgentStatusChanged {
            agent_id: ready.id.clone(),
            from: AgentStatus::Restarting,
            to: AgentStatus::Ready,
        }
    );
    let after = store.agent_log(&ready.id, 0, 20).await.unwrap();
    assert_eq!(&after[..history.len()], history);
    assert_eq!(
        &after[history.len()..],
        &[
            AgentLogEntry {
                agent_id: ready.id.clone(),
                seq: claimed.conversation.last_seq + 1,
                appended_at: at.clone(),
                kind: AgentLogKind::ConversationOpened {
                    conversation_id: source.conversation_id.clone(),
                    runtime_generation: accepted.next_incarnation,
                },
            },
            AgentLogEntry {
                agent_id: ready.id.clone(),
                seq: claimed.conversation.last_seq + 2,
                appended_at: at.clone(),
                kind: AgentLogKind::StatusChanged {
                    from: AgentStatus::Restarting,
                    to: AgentStatus::Ready,
                },
            }
        ]
    );
    let restarted_history = after;
    original.target = AgentControlTarget::from(&ready);
    original.observed_process = None;
    assert_eq!(
        store.schedule_agent_restart(original).await.unwrap(),
        accepted
    );
    assert_eq!(
        store.get_agent(&ready.id).await.unwrap(),
        Some(ready.clone())
    );
    let observation = recorder
        .record_update(
            &ready.id,
            accepted.next_incarnation,
            &mut AgentMessageAssembly::default(),
            &metadata("/home/cma/successor"),
            at.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(
        observation.appended.as_slice(),
        [AgentLogEntry {
            kind: AgentLogKind::RuntimeMetadataChanged { .. },
            ..
        }]
    ));
    let successor_checkpoint = store.agent_message_checkpoint(&ready.id).await.unwrap();
    assert_ne!(successor_checkpoint, old_checkpoint);
    assert_eq!(
        successor_checkpoint.as_ref().unwrap().runtime_generation,
        accepted.next_incarnation
    );
    let after = store.agent_log(&ready.id, 0, 20).await.unwrap();
    assert_eq!(&after[..restarted_history.len()], restarted_history);
    assert_eq!(after.len(), restarted_history.len() + 1);
    let ready = store.get_agent(&ready.id).await.unwrap().unwrap();
    let (execution, sends) = fixture_command_execution(&store, &ready);
    let worker =
        AgentCommandWorker::new(store.clone(), execution, "command-worker".into()).unwrap();
    worker.run_one(old_id).await.unwrap();
    let refused = store.get_command(old_id).await.unwrap().unwrap();
    assert_eq!(refused, cancelled);
    assert!(refused.work.dispatch.is_none());
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    let parent = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    let new_command = record(
        store
            .reserve_command(live_request(&ready, &parent, "after-restart"))
            .await
            .unwrap(),
    );
    let new_id = &new_command.receipt.envelope.command_id;
    worker.run_one(new_id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    assert!(store
        .get_command(new_id)
        .await
        .unwrap()
        .unwrap()
        .work
        .dispatch
        .is_some());
    let working = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(working.status, AgentStatus::Working);
    let turn = working.conversation.active_turn.unwrap();
    let ended = recorder
        .record_update(
            &ready.id,
            accepted.next_incarnation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(layer3_adapter::PromptResponse::new(
                layer3_adapter::TurnStopReason::EndTurn,
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    assert!(ended.appended.iter().any(|entry| matches!(entry.kind,
        AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn)));
    let idle = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(idle.status, AgentStatus::Ready);
    assert!(idle.conversation.active_turn.is_none());
    assert_eq!(
        store.reconcile_command(new_id).await.unwrap().status,
        AgentResponseStatus::Completed
    );
    assert_restart_skill_claim(&store, &ready.id, &lease, &scope, &candidate).await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_restricted_owner_pins_no_first_restart_effect() {
    let (client, name) = database("restart_effect_credit").await;
    crate::store::open_operation_ledger(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source) = stopped_agent(&store).await;
    let now = SystemTime::now();
    let mut asked = request(&stopped, &source, "credit", [1; 32]);
    asked.requested_at = layer2_core::rfc3339_at(now);
    store.schedule_agent_restart(asked).await.unwrap();
    let claimed = cancellation::claim_restart(&store, &stopped, "restart-worker", 1, now).await;
    let lease = claimed.operation_lease().unwrap().clone();
    let sandbox = store.get_sandbox(&claimed.sandbox_id).await.unwrap();
    let worktree = store.get_worktree(&claimed.worktree_id).await.unwrap();
    let parents = (sandbox.unwrap(), worktree.unwrap());
    let (restart, open) = restart_effect((&claimed, &parents.0, &parents.1), &lease, &source);
    let pin = || store.pin_scoped_restart_dispatch(&claimed, &lease, restart.clone(), open.clone());
    let id = doc! {"_id": claimed.id.as_str()};
    let row = || async { store.agents.find_one(id.clone()).await.unwrap().unwrap() };
    let accepted = row().await;
    let standing = Arc::new(FreshRuntimeStanding::for_start(
        CreditStart::Ordinary,
        CreditAdmission::Restricted,
    ));
    store.install_credit_standing(standing.clone()).unwrap();
    let asked = |times| vec![("session", parents.0.owner.clone()); times];

    assert_eq!(pin().await, Err(SandboxStoreError::CreditRestricted));
    assert_eq!(standing.calls(), asked(1));
    assert_eq!(row().await, accepted);
    standing.set(CreditAdmission::Unavailable);
    assert!(matches!(
        pin().await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(standing.calls(), asked(2));
    assert_eq!(row().await, accepted);

    // The Sandbox of another owner answers for nobody.
    let parent = doc! {"_id": claimed.sandbox_id.as_str()};
    for (owner, refused) in [("another-owner", true), (claimed.owner.as_str(), false)] {
        let owned = doc! {"$set": {"owner": owner, "record.owner": owner}};
        let changed = store.sandboxes.update_one(parent.clone(), owned).await;
        assert_eq!(changed.unwrap().modified_count, 1);
        if refused {
            assert_eq!(pin().await, Err(SandboxStoreError::Conflict));
            assert_eq!(standing.calls(), asked(2));
            assert_eq!(row().await, accepted);
        }
    }

    standing.set(CreditAdmission::Allowed);
    let pinned = pin().await.unwrap().expect("an allowed owner goes on");
    assert_eq!(standing.calls(), asked(3));
    // A pinned effect may be on its way, so it is not asked about again.
    standing.set(CreditAdmission::Restricted);
    assert_eq!(pin().await.unwrap(), Some(pinned));
    assert_eq!(standing.calls(), asked(3));
    client.database(&name).drop().await.unwrap();
}

/// The Restart of the retained conversation on the runtime that the Agent came from.
fn restart_effect(
    (claimed, sandbox, worktree): (&Agent, &Sandbox, &Worktree),
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    source: &AgentRestartSource,
) -> (RestartAgentRequest, AgentOpenRequest) {
    let key = lease
        .effect_keys(claimed.id.as_str())
        .supervisor_operation_key("restart_agent");
    let open = AgentOpenRequest::new(
        key.as_str(),
        crate::sandbox::runtime_options(claimed, sandbox, worktree),
        Some(source.conversation_id.clone()),
    );
    let launch = layer3_adapter::codex::render_launch(&open).unwrap();
    let restart = RestartAgentRequest::new_v4(
        lease.op_fence,
        RestartAgentPayload {
            rt_op_id: key.to_string(),
            agent: ReopenAgent {
                agent_id: launch.agent_id,
                conversation_id: ConversationId::new(source.conversation_id.clone()),
                cwd: launch.cwd,
                home: launch.home,
                launch: AgentProcessPlan {
                    program: launch.program,
                    args: launch.args,
                    env: launch.env,
                },
            },
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: source.stop.runtime.sandbox_id.to_string(),
                generation: source.stop.runtime.generation,
                home_identity: source.stop.runtime.home_identity.clone(),
                boot_id: source.stop.runtime.boot_id.clone(),
            },
            workspace_id: Some(claimed.workspace_id.to_string()),
        },
    );
    (restart, open)
}

async fn assert_restart_skill_claim(
    store: &Arc<MongoSandboxStore>,
    id: &AgentId,
    restart: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
) {
    use layer2_core::profiles::{SkillRef, SkillSource};
    use layer2_core::sandbox::AgentOperationService;
    use layer2_core::SkillId;

    let ready = store.get_agent(id).await.unwrap().unwrap();
    assert_eq!(ready.operation_fence(), restart.op_fence);
    assert!(ready.operation_lease().is_none());
    let reference = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("fixture-restart-skill"),
        version: Some("1.0.0".into()),
    };
    let service = AgentOperationService::new(
        store.clone(),
        Arc::new(crate::sandbox::LiveAgentRegistry::default()),
    );
    let admitted = service
        .install_skill(
            &Caller::new(
                ready.owner.clone(),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            id,
            reference.clone(),
        )
        .await
        .unwrap();
    let pending = admitted.work.pending_skill().unwrap();
    assert_eq!(pending.reference, reference);
    assert_eq!(
        pending.origin.as_ref().unwrap().originating_fence,
        ready.work.next_fence
    );
    let now = SystemTime::now();
    let due = store
        .due_skills_in(scope, now, 10, &Default::default())
        .await
        .unwrap();
    assert_eq!(due.as_slice(), std::slice::from_ref(candidate));
    let claimed = store
        .claim_skill_in(scope, candidate, now, Duration::from_secs(5))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.operation_fence(), restart.op_fence);
    assert!(claimed.operation_lease().is_none());
    assert_eq!(claimed.work.pending_skill(), Some(pending));
    assert!(claimed
        .work
        .owns(scope.member_instance_id, ready.work.next_fence));
    assert_eq!(store.get_agent(id).await.unwrap(), Some(claimed));
}

async fn assert_predecessor_output_refused(
    store: &MongoSandboxStore,
    recorder: &DurableAgentUpdateRecorder,
    starting: &Agent,
    at: &str,
) {
    let checkpoint = store.agent_message_checkpoint(&starting.id).await.unwrap();
    let history = store.agent_log(&starting.id, 0, 20).await.unwrap();
    for update in [
        metadata("/home/cma/delayed"),
        ConversationUpdate::Metadata(ConversationMetadata::default()),
    ] {
        assert!(matches!(
            recorder
                .record_output(
                    &starting.id,
                    1,
                    &mut AgentMessageAssembly::default(),
                    &update,
                    at.into(),
                )
                .await,
            Err(AgentConversationError::StaleGeneration)
        ));
    }
    assert_eq!(
        store.agent_message_checkpoint(&starting.id).await.unwrap(),
        checkpoint
    );
    assert_eq!(store.agent_log(&starting.id, 0, 20).await.unwrap(), history);
    assert_eq!(
        store.get_agent(&starting.id).await.unwrap().as_ref(),
        Some(starting)
    );
}

fn metadata(path: &str) -> ConversationUpdate {
    ConversationUpdate::Metadata(ConversationMetadata {
        working_directory: Some(path.into()),
        ..Default::default()
    })
}
