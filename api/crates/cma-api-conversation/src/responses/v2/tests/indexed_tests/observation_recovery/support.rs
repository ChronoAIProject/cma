use super::*;
use cma_conversation_service::agent_command_service::AgentCommandService;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, CommandClaim, CommandDispatch, CommandLedgerError,
        CommandReservation, CommandReservationResult,
    },
    agent_observation::*,
    store::AgentLogStore,
    AgentStopReason,
};
use std::sync::Mutex;

pub(super) struct DynamicBoundCommands(pub(super) Arc<InMemorySandboxStore>);

impl DynamicBoundCommands {
    fn bound(&self, mut command: AdmittedAgentCommand) -> AdmittedAgentCommand {
        command.status = AgentResponseStatus::InProgress;
        command.work.dispatch = Some(CommandDispatch {
            claim: CommandClaim {
                agent_id: command.receipt.envelope.agent_id.clone(),
                command_id: command.receipt.envelope.command_id.clone(),
                holder: "recovery-test".into(),
                fence: 1,
            },
            operation_sequence: 1,
            turn_sequence: 3,
            runtime_generation: 1,
            fenced_at: AT.into(),
            delivery: layer2_core::sandbox::AgentOperationDelivery::DispatchFenced,
        });
        command
    }
}

#[async_trait]
impl AgentCommandStore for DynamicBoundCommands {
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.0.reserve_command(request).await
    }
    async fn get_command(
        &self,
        id: &layer2_core::ids::AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(self.0.get_command(id).await?.map(|c| self.bound(c)))
    }
    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(self
            .0
            .get_response_command(id)
            .await?
            .map(|c| self.bound(c)))
    }
}

pub(super) struct LiveIndexedSource {
    pub(super) store: Arc<InMemorySandboxStore>,
    pub(super) advance_commits: Mutex<Option<Vec<Vec<AgentLogKind>>>>,
    pub(super) non_output_bump: AtomicBool,
    pub(super) advance_on_open: AtomicUsize,
    pub(super) fail_corrupt: AtomicBool,
    pub(super) opens: AtomicUsize,
}

impl LiveIndexedSource {
    async fn build(&self, agent: &Agent, turn: Option<u64>) -> Result<Data, SandboxStoreError> {
        let current = self
            .store
            .get_agent(&agent.id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        let advanced = !agent.has_same_output_head(&current);
        if advanced && !agent.may_have_output_advance(&current, turn) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let rows_vec = self
            .store
            .agent_log(&agent.id, 0, current.conversation.last_seq as u16)
            .await?;
        if advanced {
            let new_rows: Vec<_> = rows_vec
                .iter()
                .filter(|row| row.seq > agent.conversation.last_seq)
                .cloned()
                .collect();
            return Err(
                if turn.is_some_and(|t| agent.proves_output_advance(&current, t, &new_rows)) {
                    SandboxStoreError::CaptureAdvanced
                } else {
                    SandboxStoreError::SequenceConflict
                },
            );
        }
        let mut fold = AgentLogProjectionState::default();
        let mut facts = None;
        let mut index = None;
        let mut changes = vec![];
        let tools = BTreeMap::<String, AgentToolOutputState>::new();
        let mut inside = false;
        for row in &rows_vec {
            for change in fold
                .observe(&current, row, AgentLogProjectionState::queued_owner(row))
                .map_err(SandboxStoreError::Corrupt)?
            {
                if let AgentLogEvidenceChange::Turn(t) = change {
                    if Some(t.turn_sequence) == turn {
                        facts = Some(*t);
                    }
                }
            }
            if matches!(row.kind, AgentLogKind::TurnStarted { .. }) {
                inside = Some(row.seq) == turn;
                if inside {
                    index = Some(AgentTurnOutputIndex::start(row).unwrap());
                }
                continue;
            }
            if !inside {
                continue;
            }
            if let Some(index) = &mut index {
                let delta = index.observe(row, AgentOutputTool::None).unwrap();
                if let Some(change) = delta.change {
                    changes.push(change);
                }
            }
        }
        let metadata = AgentOutputMetadata {
            agent_id: current.id.clone(),
            through: current.conversation.last_seq,
            created_at: current.created_at.clone(),
            runtime_generation: current.conversation.runtime_generation,
            active_turn: current.conversation.active_turn,
            initial_model: current.profile.content.model.clone(),
            index,
            turn: facts.map(|facts| AgentOutputTurn {
                legacy_model_known: facts.legacy_model_known,
                usage_sequence: facts.response_usage_sequence,
                terminal_sequence: facts.end_sequence,
                prewrite_sequence: facts.prewrite_failure_sequence,
                facts,
            }),
        };
        Ok(Data {
            metadata,
            rows: rows_vec.into_iter().map(|r| (r.seq, r)).collect(),
            changes,
            tools,
        })
    }
}

struct LiveReader {
    data: Data,
}

#[async_trait]
impl AgentOutputReader for LiveReader {
    fn metadata(&self) -> &AgentOutputMetadata {
        &self.data.metadata
    }
    async fn verify_command(
        &mut self,
        binding: &layer2_core::sandbox::agent_io::CommandOutputBinding,
    ) -> Result<(), SandboxStoreError> {
        // These fixtures synthesize a command binding for the existing turn.
        assert_eq!(self.data.metadata.agent_id, binding.agent_id);
        assert_eq!(
            self.data.metadata.index.as_ref().unwrap().turn_sequence,
            binding.turn_sequence
        );
        Ok(())
    }
    async fn changes(
        &mut self,
        from: u64,
        limit: u16,
    ) -> Result<Vec<AgentOutputChange>, SandboxStoreError> {
        Ok(self
            .data
            .changes
            .iter()
            .skip(from as usize)
            .take(usize::from(limit))
            .cloned()
            .collect())
    }
    async fn tool(&mut self, call: &str) -> Result<AgentToolOutputState, SandboxStoreError> {
        self.data
            .tools
            .get(call)
            .cloned()
            .ok_or(SandboxStoreError::NotFound)
    }
    async fn points(&mut self, seqs: &[u64]) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        seqs.iter()
            .map(|s| {
                self.data
                    .rows
                    .get(s)
                    .cloned()
                    .ok_or(SandboxStoreError::NotFound)
            })
            .collect()
    }
    async fn source_page(
        &mut self,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        Ok(self
            .data
            .rows
            .range(after + 1..=self.data.metadata.index.as_ref().unwrap().through_sequence)
            .take(usize::from(limit))
            .map(|(_, row)| row.clone())
            .collect())
    }
}

#[async_trait]
impl AgentResponseLogStore for LiveIndexedSource {
    async fn agent_output_available(&self, _: &Agent) -> Result<bool, SandboxStoreError> {
        Ok(true)
    }
    async fn agent_output_reader(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + '_>>, SandboxStoreError> {
        let open_number = self.opens.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_corrupt.load(Ordering::SeqCst) {
            return Err(SandboxStoreError::Corrupt(
                "corrupted indexed turn evidence".into(),
            ));
        }
        let target_open = self.advance_on_open.load(Ordering::SeqCst);
        if target_open == 0 || open_number == target_open {
            if self.non_output_bump.swap(false, Ordering::SeqCst) {
                bump_non_output_metadata(&self.store, &agent.id).await?;
            }
            let pending = self.advance_commits.lock().unwrap().take();
            if let Some(commits) = pending {
                for (idx, kinds) in commits.into_iter().enumerate() {
                    let at = format!("2026-09-05T00:00:{:02}Z", idx + 1);
                    append_turn_commit(&self.store, &agent.id, &at, kinds).await?;
                }
            }
        }
        let data = self.build(agent, turn).await?;
        Ok(Some(Box::new(LiveReader { data })))
    }
    async fn agent_response_log_window(
        &self,
        _: &Agent,
        _: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        panic!("indexed response must not select legacy window")
    }
}

pub(super) async fn bump_non_output_metadata(
    store: &InMemorySandboxStore,
    agent_id: &AgentId,
) -> Result<(), SandboxStoreError> {
    let mut latest = store
        .get_agent(agent_id)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    let rev = latest.revision;
    latest.revision = rev + 1;
    latest.title = Some("Generated title".into());
    latest.updated_at = "2026-09-05T00:00:08Z".into();
    store.save_agent(rev, latest.clone()).await?;
    latest.revision = rev + 2;
    latest.requested_stop_reason = Some(AgentStopReason::Owner);
    latest.updated_at = "2026-09-05T00:00:09Z".into();
    store.save_agent(rev + 1, latest).await
}

pub(super) async fn append_turn_commit(
    store: &InMemorySandboxStore,
    agent_id: &AgentId,
    at: &str,
    kinds: Vec<AgentLogKind>,
) -> Result<(), SandboxStoreError> {
    let mut latest = store
        .get_agent(agent_id)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    let rev = latest.revision;
    for kind in kinds {
        match &kind {
            AgentLogKind::TurnCompleted { .. }
            | AgentLogKind::TurnFailed { .. }
            | AgentLogKind::TurnInterrupted { .. } => {
                latest.conversation.active_turn = None;
            }
            AgentLogKind::StatusChanged { to, .. } => {
                latest.status = *to;
            }
            _ => {}
        }
        let entry = store.append_agent_log(agent_id, at.into(), kind).await?;
        latest.conversation.last_seq = entry.seq;
    }
    latest.revision += 1;
    latest.updated_at = at.into();
    store.save_agent(rev, latest).await
}

pub(super) struct ControllableFacts {
    pub(super) store: Arc<InMemorySandboxStore>,
    pub(super) commands: Arc<dyn AgentCommandStore>,
    pub(super) moved: AtomicBool,
    pub(super) fail_fresh: AtomicBool,
    pub(super) fail_commands: AtomicBool,
    pub(super) read_queued_once: AtomicBool,
    pub(super) revoke_on_output_generation: Mutex<Option<Arc<AgentObservationAuthority>>>,
}

#[async_trait]
impl AgentObservationStore for ControllableFacts {
    fn ready(&self) -> bool {
        true
    }
    async fn commands(
        &self,
        ids: &[layer2_core::ids::AgentResponseId],
    ) -> Result<
        Vec<Result<layer2_core::sandbox::agent_observation::ObservedCommand, AgentReadError>>,
        AgentReadError,
    > {
        if self.fail_commands.load(Ordering::SeqCst) {
            return Err(AgentReadError::Unavailable(
                "read observation: command batcher failed".into(),
            ));
        }
        let commands = if self.read_queued_once.swap(false, Ordering::SeqCst) {
            self.store.as_ref() as &dyn AgentCommandStore
        } else {
            self.commands.as_ref()
        };
        let mut rows = Vec::new();
        for id in ids {
            rows.push(
                commands
                    .get_response_command(id)
                    .await
                    .map_err(|_| AgentReadError::Unavailable("command store failed".into()))
                    .and_then(|r| r.ok_or(AgentReadError::NotFound))
                    .map(
                        |record| layer2_core::sandbox::agent_observation::ObservedCommand {
                            record,
                            review_required: false,
                        },
                    ),
            );
        }
        Ok(rows)
    }
    async fn source_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        if let Some(authority) = self.revoke_on_output_generation.lock().unwrap().take() {
            authority.revoke();
            return Err(SandboxStoreError::Unavailable("read custody ended".into()));
        }
        let current = self.store.get_agent(&agent.id).await?;
        Ok((current.as_ref() == Some(agent)).then(|| serde_json::to_vec(agent).unwrap()))
    }
    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError> {
        if self.fail_fresh.load(Ordering::SeqCst) {
            return Err(AgentReadError::Unavailable(
                "read observation: cohort timeout".into(),
            ));
        }
        if self.moved.load(Ordering::SeqCst) {
            return Ok(tokens
                .iter()
                .map(|_| {
                    Err(AgentReadError::Unavailable(
                        "read observation: native placement changed; reconnect".into(),
                    ))
                })
                .collect());
        }
        let mut rows = Vec::new();
        for token in tokens {
            rows.push(
                self.store
                    .resource_access_snapshot(&ResourceTarget::Agent {
                        agent_id: token.agent_id.clone(),
                    })
                    .await
                    .map_err(|e| AgentReadError::Access(e.into())),
            );
        }
        Ok(rows)
    }
    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        Ok(tokens
            .iter()
            .cloned()
            .zip(self.fresh(tokens).await?)
            .map(|(token, snapshot)| AgentObservationRefresh {
                token,
                snapshot: Some(snapshot),
                until: tokio::time::Instant::now() + Duration::from_secs(15),
            })
            .collect())
    }
}

pub(super) async fn setup_live(
    initial_kinds: Vec<AgentLogKind>,
    advance_commits: Option<Vec<Vec<AgentLogKind>>>,
) -> (
    IndexedFixture,
    Arc<LiveIndexedSource>,
    Arc<ControllableFacts>,
    Arc<AgentObservationAuthority>,
    axum::Router,
) {
    let f = make(initial_kinds).await;
    for row in f.source.data.rows.values() {
        f.store
            .append_agent_log(&f.agent.id, row.appended_at.clone(), row.kind.clone())
            .await
            .unwrap();
    }
    let live_source = Arc::new(LiveIndexedSource {
        store: f.store.clone(),
        advance_commits: Mutex::new(advance_commits),
        non_output_bump: AtomicBool::new(false),
        advance_on_open: AtomicUsize::new(0),
        fail_corrupt: AtomicBool::new(false),
        opens: AtomicUsize::new(0),
    });
    let base_reads = f.reads.with_response_logs(Some(live_source.clone()));
    let command_store: Arc<dyn AgentCommandStore> = Arc::new(DynamicBoundCommands(f.store.clone()));
    let facts = Arc::new(ControllableFacts {
        store: f.store.clone(),
        commands: command_store.clone(),
        moved: AtomicBool::new(false),
        fail_fresh: AtomicBool::new(false),
        fail_commands: AtomicBool::new(false),
        read_queued_once: AtomicBool::new(false),
        revoke_on_output_generation: Mutex::new(None),
    });
    let observer = AgentObservationService::new(base_reads.clone(), facts.clone());
    let reads = base_reads.with_observation(observer);
    let custody = AgentObservationAuthority::new(
        AgentObservationToken {
            agent_id: f.agent.id.clone(),
            created_at: f.agent.created_at.clone(),
            instance_id: "recovery-replica".into(),
            epoch: 1,
        },
        tokio::time::Instant::now() + Duration::from_secs(15),
    );
    let commands = AgentCommandService::new(command_store, f.access.clone(), Arc::new(Authority));
    let state = crate::responses::v2::ResponsesV2State::new(
        f.state.agent_page_origin.clone(),
        commands,
        reads,
    )
    .with_paged_events(true);
    let router = crate::responses::v2::router(state);
    (f, live_source, facts, custody, router)
}
