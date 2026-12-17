use super::rollback::{reserve_restart_rollback, settle_restart_rollback};
use super::*;
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_log_segments::{self as segments, publication, writer_gate as gate},
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
};
use layer2_core::agent_ownership::{
    Authority, OwnershipToken, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::{AgentLogPublicationIdentity, AgentRestartDispatch};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn control_claim_reuses_the_agent_read_with_the_server_clock() {
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;
    use std::sync::{Arc, Mutex};

    let (client, name) = database("control_claim_reads").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (agent, source) = stopped_agent(&store).await;
    store
        .schedule_agent_restart(request(&agent, &source, "claim", [1; 32]))
        .await
        .unwrap();
    let reads = Arc::new(Mutex::new(Vec::new()));
    let captured = reads.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            let op = event.command_name;
            if matches!(op.as_str(), "find" | "aggregate")
                && matches!(event.command.get_bool("autocommit"), Ok(false))
                && matches!(event.command.get_str(&op), Ok("agents"))
            {
                captured.lock().unwrap().push(op);
            }
        }
    }));
    let monitored = Client::with_options(options).unwrap();
    let replica = MongoSandboxStore::open(&monitored, &name).await.unwrap();
    reads.lock().unwrap().clear();
    claim_restart(&replica, &agent, "worker", 1, SystemTime::now()).await;
    assert_eq!(reads.lock().unwrap().as_slice(), ["aggregate"]);
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn claim_restart(
    store: &MongoSandboxStore,
    agent: &Agent,
    member: &str,
    epoch: u64,
    now: SystemTime,
) -> Agent {
    let authority = Authority::new(
        OwnershipToken {
            agent_id: agent.id.clone(),
            instance_id: member.into(),
            epoch,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(120),
    );
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
        placement_revision: 1,
    };
    let scope = WorkScope {
        member_instance_id: member,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&candidate.shard_id),
        placement_revision: candidate.placement_revision,
    };
    let (claimed, _, _, _, lease, status, epoch) = authority
        .run(store.claim_scoped_agent_control(&scope, &candidate, now))
        .await
        .unwrap()
        .unwrap()
        .expect("the numbered Restart must be available to its shard owner");
    assert_eq!(epoch, authority.token.epoch);
    assert_eq!(status, AgentStatus::Restarting);
    assert_eq!(lease.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(lease.owner_member, member);
    assert_eq!(claimed.operation_lease(), Some(&lease));
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap().as_ref(),
        Some(&claimed)
    );
    claimed
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owner_restart_cancellation_preserves_the_closed_process_in_both_log_formats() {
    for segmented in [false, true] {
        for delete in [false, true] {
            Box::pin(exercise_cancellation(segmented, delete)).await;
        }
    }
}

async fn exercise_cancellation(segmented: bool, delete: bool) {
    let (client, name) = database("owner_restart_cancel").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (mut stopped, source) = stopped_agent(&store).await;
    if segmented {
        adopt(&client, &name, &store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    let before = store
        .agents
        .find_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut original = request(&stopped, &source, "cancel-restart", [1; 32]);
    let now = SystemTime::now();
    let timestamp = layer2_core::rfc3339_at(now);
    if delete {
        original.requested_at.clone_from(&timestamp);
    }
    let accepted = store
        .schedule_agent_restart(original.clone())
        .await
        .unwrap();
    let claimed = claim_restart(&store, &stopped, "restart-worker", 1, now).await;
    let reserved_row = store
        .agents
        .find_one(doc! {"_id": claimed.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let predecessor = reserved_row
        .get_document(RESTART_PREDECESSOR_FIELD)
        .unwrap();
    assert_eq!(predecessor.get("stop"), before.get(STOP_RECEIPT_FIELD));
    assert_eq!(
        store
            .scoped_restart_source(&claimed, claimed.operation_lease().unwrap())
            .await
            .unwrap(),
        source
    );
    let work = store.agent_restart_work(&claimed).await.unwrap();
    let sandbox = store
        .get_sandbox(&claimed.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let open = AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(claimed.id.as_str(), accepted.next_incarnation),
        crate::sandbox::runtime_options(&claimed, &sandbox, &worktree),
        Some(source.conversation_id.clone()),
    );
    let delayed_dispatch = AgentRestartDispatch {
        claimed: claimed.clone(),
        work,
        open,
        dispatched_at: timestamp.clone(),
    };
    let target = AgentControlTarget::from(&claimed);
    let cancelled = if delete {
        let AgentControlResult::Scheduled(cancelled) = store
            .schedule_agent_delete(AgentDeleteRequest {
                target,
                requested_at: timestamp.clone(),
            })
            .await
            .unwrap()
        else {
            panic!("the Delete must supersede the Restart atomically");
        };
        assert_eq!(cancelled.status, AgentStatus::Deleting);
        assert_eq!(cancelled.stopped_at, stopped.stopped_at);
        assert_eq!(cancelled.work.cleanup_debt, stopped.work.cleanup_debt);
        let lease = cancelled.operation_lease().unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
        assert_eq!(lease.op_fence, cancelled.operation_fence());
        assert!(lease.op_fence > claimed.operation_fence());
        assert_eq!(cancelled.work.next_fence, lease.op_fence + 1);
        cancelled
    } else {
        let pending =
            reserve_restart_rollback(&store, &claimed, RollbackCause::Deadline, &timestamp).await;
        assert_eq!(
            store
                .prepare_agent_restart_dispatch(delayed_dispatch.clone())
                .await,
            Err(SandboxStoreError::Conflict),
        );
        let restored =
            settle_restart_rollback(&store, &pending, &stopped, &source, &timestamp).await;
        assert_eq!(restored.work.next_fence, claimed.work.next_fence);
        restored
    };
    assert_eq!(cancelled.stop_reason, stopped.stop_reason);
    assert_eq!(cancelled.conversation, stopped.conversation);
    assert_eq!(cancelled.work.receipts, stopped.work.receipts);
    assert!(cancelled.work.lease.is_none());
    assert_eq!(cancelled.revision, claimed.revision + 1);
    assert_eq!(
        store.prepare_agent_restart_dispatch(delayed_dispatch).await,
        Err(SandboxStoreError::Conflict)
    );
    original.target = AgentControlTarget::from(&cancelled);
    original.observed_process = None;
    assert_eq!(
        store.schedule_agent_restart(original).await.unwrap(),
        accepted
    );
    assert_eq!(
        store.get_agent(&stopped.id).await.unwrap(),
        Some(cancelled.clone())
    );
    assert_eq!(
        store
            .agents
            .count_documents(doc! {
                "workspace_id": stopped.workspace_id.as_str(),
                "status": {"$in": crate::store::agents::LIVE_STATUSES},
            })
            .await
            .unwrap(),
        0
    );
    let row = store
        .agents
        .find_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(STOP_RECEIPT_FIELD));
    assert_eq!(
        row.get_document(RESTART_PREDECESSOR_FIELD).unwrap(),
        predecessor
    );
    if delete {
        assert_eq!(
            row.get("control_restart_active_v1"),
            reserved_row.get("control_restart_active_v1"),
        );
    } else {
        assert!(!row.contains_key("control_restart_active_v1"));
    }
    assert!(!row.contains_key("control_restart_dispatch_v1"));
    assert!(read_control_receipts(&row, &cancelled).is_ok());
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn adopt(client: &Client, name: &str, store: &MongoSandboxStore, agent: &Agent) {
    adopt_with_entry(
        client,
        name,
        store,
        agent,
        AgentLogKind::ConversationGap { frames: 1 },
        layer2_core::now_rfc3339(),
    )
    .await;
}

pub(super) async fn adopt_with_entry(
    client: &Client,
    name: &str,
    store: &MongoSandboxStore,
    agent: &Agent,
    kind: AgentLogKind,
    appended_at: String,
) {
    use crate::store::agent_log::log_document;
    for (seq, kind) in [
        (
            1,
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
        ),
        (
            2,
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        ),
    ] {
        let row = log_document(&AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: NOW.into(),
            kind,
        })
        .unwrap();
        let replaced = store
            .agent_log
            .replace_one(
                doc! {"agent_id": agent.id.as_str(), "seq": i64::try_from(seq).unwrap()},
                row,
            )
            .await
            .unwrap();
        assert_eq!(replaced.matched_count, 1);
    }
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$unset": {crate::store::agent_log_integrity::INTEGRITY_FIELD: ""}},
        )
        .await
        .unwrap();
    let db = client.database(name);
    segments::schema::migrate(&db).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    gate::replace(
        &db,
        gate::GateName::Segments,
        0,
        gate::Policy {
            enabled: true,
            agents: vec![agent.id.to_string()],
            ..Default::default()
        },
        &mut session,
    )
    .await
    .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    store
        .append_agent_log_keyed(
            &agent.id,
            &AgentLogPublicationIdentity {
                key: "restart-cancellation-adoption".into(),
                appended_at,
                fingerprint: publication::request_digest(&kind)
                    .unwrap()
                    .bytes
                    .try_into()
                    .unwrap(),
            },
            kind,
        )
        .await
        .unwrap();
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 2);
}
