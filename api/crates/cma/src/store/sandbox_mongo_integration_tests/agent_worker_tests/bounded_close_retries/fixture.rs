use super::*;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, AgentEffect};
use layer2_core::seconds_from_rfc3339;
use mongodb::event::cmap::CmapEvent;
use mongodb::event::command::CommandEvent;

pub(super) struct Fixture {
    pub client: Client,
    pub name: String,
    pub store: MongoSandboxStore,
    pub agent: Agent,
    pub checkouts: Arc<AtomicU64>,
    pub commands: Arc<AtomicU64>,
    pub attempts: Arc<AtomicU64>,
    pub updates: Arc<AtomicU64>,
    pub complete_reads: Arc<AtomicU64>,
    pub ambiguous_commits: Arc<AtomicU64>,
    pub app: String,
}

impl Fixture {
    pub async fn new(history: u64) -> Self {
        let name = format!("cma_close_retry_{}", uuid::Uuid::new_v4().simple());
        let app = name.clone();
        let checkouts = Arc::new(AtomicU64::new(0));
        let captured = checkouts.clone();
        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        options.app_name = Some(app.clone());
        options.cmap_event_handler = Some(EventHandler::callback(move |event| {
            if matches!(event, CmapEvent::ConnectionCheckedOut(_)) {
                captured.fetch_add(1, Ordering::SeqCst);
            }
        }));
        let complete_reads = Arc::new(AtomicU64::new(0));
        let ambiguous_commits = Arc::new(AtomicU64::new(0));
        let commands = Arc::new(AtomicU64::new(0));
        let attempts = Arc::new(AtomicU64::new(0));
        let updates = Arc::new(AtomicU64::new(0));
        let update_count = updates.clone();
        let command_count = commands.clone();
        let attempt_count = attempts.clone();
        let complete = complete_reads.clone();
        let ambiguous = ambiguous_commits.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = &event {
                command_count.fetch_add(1, Ordering::SeqCst);
                if event.command_name == "update" {
                    update_count.fetch_add(1, Ordering::SeqCst);
                }
                if event.command.get_bool("startTransaction").unwrap_or(false) {
                    attempt_count.fetch_add(1, Ordering::SeqCst);
                }
            }
            match event {
                CommandEvent::Started(event)
                    if event.command.get_str("find").ok() == Some(AGENT_LOG)
                        && event.command.get_document("filter").is_ok_and(|filter| {
                            filter.len() == 1 && filter.contains_key("agent_id")
                        })
                        && event.command.get_document("sort").ok() == Some(&doc! { "seq": 1 }) =>
                {
                    complete.fetch_add(1, Ordering::SeqCst);
                }
                CommandEvent::Succeeded(event)
                    if event.command_name == "commitTransaction"
                        && event
                            .reply
                            .get_document("writeConcernError")
                            .is_ok_and(|error| error.get_i32("code").ok() == Some(50)) =>
                {
                    ambiguous.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        }));
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let mut agent = ready_conversation_fixture(&store, "bounded_close").await;
        store.agent_log.delete_many(doc! {}).await.unwrap();
        let mut kinds = vec![
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.creation_worktree_id().clone(),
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
                content: "fixture task".into(),
            },
        ];
        kinds.resize(
            history as usize - 2,
            AgentLogKind::AgentMessage {
                content: "x".repeat(4096),
            },
        );
        kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
        kinds.push(retained_failure("close_process", "runtime_unavailable"));
        for (batch, kinds) in kinds.chunks(200).enumerate() {
            let rows = kinds.iter().enumerate().map(|(offset, kind)| {
                log_document(&AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq: (batch * 200 + offset + 1) as u64,
                    appended_at: NOW.into(),
                    kind: kind.clone(),
                })
                .unwrap()
            });
            store.agent_log.insert_many(rows).await.unwrap();
        }
        agent.conversation.last_seq = history;
        agent.work.settle(NOW.into());
        agent.revision += 1;
        let mut fields = agent_replacement_fields(&agent).unwrap();
        fields.insert("last_seq", history as i64);
        store
            .agents
            .update_one(
                doc! { "_id": agent.id.as_str() },
                doc! { "$set": fields, "$unset": { INTEGRITY_FIELD: "" } },
            )
            .await
            .unwrap();
        store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&agent),
                reason: AgentStopReason::Owner,
                requested_at: MINUTE.into(),
            })
            .await
            .unwrap();
        let store = store
            .prepare_bounded_admission(std::slice::from_ref(&agent.id))
            .await
            .unwrap()
            .with_bounded_close_retries(true);
        let agent = claim(&store, &agent.id, MINUTE).await;
        assert_eq!(agent.conversation.last_seq, history);
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert!(parse_integrity(&row).unwrap().unwrap().semantic.valid);
        Self {
            client,
            name,
            store,
            agent,
            checkouts,
            commands,
            attempts,
            updates,
            complete_reads,
            ambiguous_commits,
            app,
        }
    }

    pub async fn row(&self) -> Document {
        self.store
            .agents
            .find_one(doc! { "_id": self.agent.id.as_str() })
            .await
            .unwrap()
            .unwrap()
    }

    pub async fn reset(&self, row: Document) {
        self.store.agent_log.delete_many(doc! { "agent_id": self.agent.id.as_str(), "seq": { "$gt": self.agent.conversation.last_seq as i64 } }).await.unwrap();
        self.store
            .agents
            .replace_one(doc! { "_id": self.agent.id.as_str() }, row)
            .await
            .unwrap();
    }

    /// Age the audit of this Agent to its exact limit.
    pub fn expire_audit(&self) {
        let interval = std::time::Duration::from_secs(60 * 60);
        self.store
            .retry_audits
            .record(&self.agent, std::time::Instant::now() - interval);
    }

    pub async fn change(&self, update: Document) {
        self.store
            .agents
            .update_one(doc! { "_id": self.agent.id.as_str() }, update)
            .await
            .unwrap();
    }

    pub async fn cleanup(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

pub(super) async fn claim(store: &MongoSandboxStore, id: &AgentId, at: &str) -> Agent {
    let key = doc! {"_id": id.as_str()};
    let row = store.agents.find_one(key.clone()).await.unwrap().unwrap();
    let incumbent: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    let now_ms = i64::try_from(seconds_from_rfc3339(at).unwrap()).unwrap() * 1_000;
    assert!(incumbent.lease_until_ms <= now_ms);
    let lease = if incumbent.lease_until_ms == 0 {
        let mut admitted = incumbent;
        admitted.owner_member = "worker".into();
        admitted.lease_until_ms =
            now_ms + i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
        admitted
    } else {
        assert_eq!(incumbent.owner_member, "worker");
        incumbent.reacquire_expired(now_ms).unwrap()
    };
    let mut query = key;
    query.insert("op_lease", row.get_document("op_lease").unwrap().clone());
    query.insert("revision", row.get_i64("revision").unwrap());
    let update = store
        .agents
        .update_one(
            query,
            doc! {"$set": {"op_lease": mongodb::bson::serialize_to_document(&lease).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(update.modified_count, 1);
    let mut agent = store.get_agent(id).await.unwrap().unwrap();
    agent.hydrate_operation_lease(Some(lease));
    agent
}

pub(super) fn retry(agent: &Agent) -> AgentWorkMutation {
    let fence = agent.operation_lease().unwrap().op_fence;
    let mut next = agent.clone();
    next.work.ready_at = TWO_MINUTES.into();
    next.work.attempts += 1;
    next.updated_at = MINUTE.into();
    next.revision += 1;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "worker".into(),
        fence,
        agent: next,
        worktree: None,
        appended_at: MINUTE.into(),
        sandbox_event: None,
        agent_logs: Vec::new(),
    }
}

/// Seed a validated historical marker for readback and metadata-only retries.
pub(super) fn retained_failure(step: &str, class: &str) -> AgentLogKind {
    AgentLogKind::Historical {
        payload: serde_json::json!({
            "type": "work_step_failed",
            "step": step,
            "failure": {"class": class, "detail": "retry"},
        }),
        preparation_failure: None,
    }
}

pub(super) async fn repeated_retry(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
) -> layer2_core::sandbox::store::AgentRepeatedFailure {
    let marker = store
        .agent_log_entry(&mutation.agent.id, mutation.agent.conversation.last_seq)
        .await
        .unwrap()
        .expect("retry fixture must retain the exact history tail");
    layer2_core::sandbox::store::AgentRepeatedFailure { mutation, marker }
}

pub(super) fn stop_publication(agent: &Agent, at: &str) -> AgentWorkMutation {
    let lease = agent.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    let mut next = agent.clone();
    next.work.settle(at.into());
    next.transition(
        AgentStatus::Stopped,
        at.into(),
        Some(AgentStopReason::Owner),
    )
    .unwrap();
    next.conversation.last_seq += 1;
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        appended_at: at.into(),
        worktree: None,
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Stopping,
            to: AgentStatus::Stopped,
        }),
        agent_logs: vec![AgentLogKind::Stopped {
            reason: "owner".into(),
        }],
    }
}

pub(super) fn close_receipt(agent: &Agent, at: &str) -> AgentWorkReceipt {
    let lease = agent.operation_lease().unwrap();
    AgentWorkReceipt {
        effect: AgentEffect::CloseProcess,
        operation_id: lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("stop_agent")
            .to_string(),
        request_sha256: "b".repeat(64),
        completed_at: at.into(),
    }
}
