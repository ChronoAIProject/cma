use super::*;
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, WorkScope, DEFAULT_MAX_OWNED_AGENTS, HEARTBEAT_INTERVAL_MS,
    PROTOCOL_VERSION,
};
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
    pub(super) scoped: MongoSandboxStore,
    pub(super) readback: MongoSandboxStore,
    pub(super) coordinator: Arc<OwnershipCoordinator>,
    maintenance: tokio::task::JoinHandle<()>,
}

impl Fixture {
    pub async fn new(history: u64) -> Self {
        Self::with_history(history, true).await
    }

    pub(super) async fn without_retained_failure(history: u64) -> Self {
        Self::with_history(history, false).await
    }

    async fn with_history(history: u64, retain_failure: bool) -> Self {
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
        let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
        parent.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
        parent.lifecycle.home = Some(Box::new(native_home(&parent.id)));
        let revision = parent.revision;
        parent.revision += 1;
        let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
        assert_eq!(
            store
                .sandboxes
                .update_one(
                    doc! {"_id": parent.id.as_str(), "revision": revision as i64},
                    doc! {"$set": fields},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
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
            history as usize - 1 - usize::from(retain_failure),
            AgentLogKind::AgentMessage {
                content: "x".repeat(4096),
            },
        );
        kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
        if retain_failure {
            kinds.push(retained_failure("close_process", "runtime_unavailable"));
        }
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
        let independent = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        let readback = MongoSandboxStore::open(&independent, &name).await.unwrap();
        // Keep ownership traffic out of the legacy writer's command counters.
        let scoped = readback
            .clone()
            .prepare_bounded_admission(std::slice::from_ref(&agent.id))
            .await
            .unwrap()
            .with_bounded_close_retries(true)
            .with_retry_single_marker(true)
            .enable_agent_ownership("worker".into())
            .await
            .unwrap();
        let coordinator = register_member(&scoped, "worker").await;
        let maintainer = coordinator.clone();
        let maintenance = tokio::spawn(async move {
            let interval = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
            let mut ticks =
                tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                if maintainer.maintain().await.is_err() {
                    break;
                }
            }
        });
        let mut fixture = Self {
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
            scoped,
            readback,
            coordinator,
            maintenance,
        };
        fixture.agent = fixture.claim(MINUTE).await;
        assert_eq!(fixture.agent.conversation.last_seq, history);
        assert!(
            parse_integrity(&fixture.row().await)
                .unwrap()
                .unwrap()
                .semantic
                .valid
        );
        fixture
    }

    pub async fn claim(&self, at: &str) -> Agent {
        let authority = self
            .coordinator
            .acquire(&self.agent.id)
            .await
            .unwrap()
            .unwrap();
        let buckets = [layer2_core::sandbox_shard_id(
            self.agent.sandbox_id.as_str(),
        )];
        let scope = WorkScope {
            member_instance_id: &authority.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: 1,
        };
        let now = UNIX_EPOCH + Duration::from_secs(seconds_from_rfc3339(at).unwrap());
        let candidates = self
            .scoped
            .due_scoped_agent_controls(&scope, now, 2, &Default::default())
            .await
            .unwrap();
        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate.id, self.agent.id);
        assert_eq!(candidate.sandbox_id, self.agent.sandbox_id);
        let predecessor = self
            .readback
            .get_agent(&self.agent.id)
            .await
            .unwrap()
            .unwrap();
        let incumbent = predecessor.operation_lease().unwrap();
        if incumbent.lease_until_ms != 0 {
            // Retry tests advance a synthetic schedule. Only advance the fixture's
            // expiry; the store still checks Mongo time and allocates the fence.
            self.expire(incumbent).await;
        }
        let (before, parent, workspace, worktree, lease, status, epoch) = authority
            .run(
                self.scoped
                    .claim_scoped_agent_control(&scope, candidate, now),
            )
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(status, predecessor.status);
        assert_eq!(before.revision, predecessor.revision);
        assert_eq!(parent.id, predecessor.sandbox_id);
        assert_eq!(workspace.id, predecessor.workspace_id);
        assert_eq!(worktree.id, predecessor.worktree_id);
        assert_eq!(epoch, authority.token.epoch);
        assert_eq!(lease.owner_member, authority.token.instance_id);
        assert_eq!(lease.op_id, incumbent.op_id);
        assert_eq!(lease.originating_fence(), incumbent.originating_fence());
        assert_eq!(lease.deadline_at_ms, incumbent.deadline_at_ms);
        assert_eq!(
            lease.op_fence,
            incumbent.op_fence + u64::from(incumbent.lease_until_ms != 0)
        );
        let saved = self
            .readback
            .get_agent(&self.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.operation_lease(), Some(&lease));
        saved
    }

    pub(super) async fn expire(&self, lease: &ActiveOpLease) {
        let update = self.scoped.agents.update_one(
            doc! {"_id": self.agent.id.as_str(), "op_lease": mongodb::bson::serialize_to_bson(lease).unwrap()},
            doc! {"$set": {"op_lease.lease_until_ms": 1_i64}},
        ).await.unwrap();
        assert_eq!(update.modified_count, 1);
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

    pub async fn change(&self, update: Document) {
        self.store
            .agents
            .update_one(doc! { "_id": self.agent.id.as_str() }, update)
            .await
            .unwrap();
    }

    pub(super) async fn stop_maintenance(&mut self) {
        self.maintenance.abort();
        let _ = (&mut self.maintenance).await;
    }

    pub async fn cleanup(mut self) {
        if !self.maintenance.is_finished() {
            self.stop_maintenance().await;
        }
        self.client.database(&self.name).drop().await.unwrap();
    }
}

pub(super) async fn register_member(
    store: &MongoSandboxStore,
    name: &str,
) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: name.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap()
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
