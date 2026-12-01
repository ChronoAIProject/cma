use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode, CommandLedgerError};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentWorkStep, SandboxEvent, SandboxEventKind,
    TypedFailure, Worktree, WorktreeStatus,
};
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, Document};

use super::{
    invalid, Failure, OperationContext, RollbackCause, TransactionScope, SETTLED_OPERATION, WITNESS,
};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::agent_log_integrity::{AppendCapacity, TransactionLogError};
use crate::store::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_commit::{self, AggregateUpdate, PublicationInput},
};
use crate::store::agents::{agent_replacement_fields, read_agent};
use crate::store::sandbox_events;
use crate::store::sandbox_mongo::{record_bson, signed};
use crate::store::worktrees::{read_worktree, worktree_replacement_fields};
use crate::store::{AgentCommandApplyError, MongoSandboxStore};

pub(super) struct FailedProjection {
    agent: Agent,
    worktree: Worktree,
    log: AgentLogEntry,
    pub(super) command_failure: CommandFailure,
}

impl FailedProjection {
    pub(super) fn new(
        agent: &Agent,
        tree: &Worktree,
        failure: &Failure<'_>,
    ) -> Result<Self, ApplyError> {
        let at = &failure.appended_at;
        let mut next = agent.clone();
        let failure = match failure.cause {
            RollbackCause::Deadline => TypedFailure {
                class: "agent_startup_deadline".into(),
                detail: "The admitted Agent startup deadline elapsed".into(),
            },
            RollbackCause::EffectRefused => TypedFailure {
                class: "agent_startup_refused".into(),
                detail: "The receiver refused the admitted Agent startup".into(),
            },
        };
        next.fail(failure, at.clone()).map_err(invalid)?;
        next.work.schedule(AgentWorkStep::None, at.clone());
        let mut worktree = tree.clone();
        if worktree.status != WorktreeStatus::Creating {
            return Err(SandboxStoreError::Conflict.into());
        }
        worktree
            .remove_abandoned_agent_worktree()
            .and_then(|()| worktree.transition(WorktreeStatus::Removed))
            .map_err(invalid)?;
        let seq = next
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        next.conversation.last_seq = seq;
        Ok(Self {
            log: AgentLogEntry {
                agent_id: agent.id.clone(),
                seq,
                appended_at: at.clone(),
                kind: AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed,
                },
            },
            agent: next,
            worktree,
            command_failure: CommandFailure {
                code: CommandFailureCode::AgentUnavailable,
                at: at.clone(),
            },
        })
    }

    pub(super) fn witness(
        &self,
        failure: &Failure<'_>,
        reservation: &Document,
    ) -> Result<Document, ApplyError> {
        let claim = failure.rollback.claim;
        let lease = &failure.rollback.context.lease;
        Ok(doc! {
            "reservation": reservation,
            (SETTLED_OPERATION): {
                "operation_id": &lease.op_id,
                "op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
                "observation_generation": signed(self.agent.revision, "Agent revision").map_err(invalid)?,
            },
            "purge_proof": serialize_to_bson(failure.proof.observation()).map_err(invalid)?,
            "rollback_cause": serialize_to_bson(&failure.cause).map_err(invalid)?,
            "first_command": record_bson(&claim.first_command).map_err(invalid)?,
            "first_command_hold": record_bson(&claim.first_command_hold).map_err(invalid)?,
            "command_failure": record_bson(&self.command_failure).map_err(invalid)?,
            "worktree": record_bson(&self.worktree).map_err(invalid)?,
            "agent_log": record_bson(&self.log).map_err(invalid)?,
        })
    }

    fn event_kind(&self) -> SandboxEventKind {
        SandboxEventKind::AgentStatusChanged {
            agent_id: self.agent.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        }
    }

    pub(super) async fn append_event(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
    ) -> Result<SandboxEvent, ApplyError> {
        sandbox_events::append_in_transaction(
            store,
            scope.session(),
            &self.agent.sandbox_id,
            self.log.appended_at.clone(),
            self.event_kind(),
        )
        .await
        .map_err(super::event_error)
    }

    pub(super) async fn publish_agent(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
        context: &OperationContext,
        witness: &Document,
    ) -> Result<(), ApplyError> {
        let fence = context.lease.op_fence;
        let guard = doc! {WITNESS: witness};
        if crate::store::agent_log_segments::read_format(row)?.is_none() {
            return self
                .publish_legacy_agent(store, scope, row, current, fence, guard)
                .await;
        }
        let mut fields = agent_replacement_fields(&self.agent)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            row,
            current,
            &self.agent,
            &mut fields,
        )?;
        let operation = PublicationIdentity {
            key: context
                .keys()
                .supervisor_operation_key("publish_agent_failed")
                .to_string(),
            fingerprint: publication::request_digest(witness)?,
            appended_at: self.log.appended_at.clone(),
        };
        writer_commit::publish_existing(
            store,
            scope,
            PublicationInput {
                operation: &operation,
                current,
                next: &self.agent,
                logs: std::slice::from_ref(&self.log),
                capacity: AppendCapacity::StopOrFailure,
                result_digest: publication::result_digest(&self.agent)?,
            },
            AggregateUpdate {
                fields,
                filter: doc! {"$and": [
                    {"_id": current.id.as_str(), "status": "starting",
                    "op_lease.op_fence": signed(fence, "Agent fence").map_err(invalid)?},
                    guard,
                ]},
            },
        )
        .await
        .map_err(ApplyError::log)?;
        Ok(())
    }

    async fn publish_legacy_agent(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
        fence: u64,
        guard: Document,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_log_integrity::{
            audit_checkpoint, prepare_append, scan_complete_log_with_policy, trusted_summary,
            IntegrityFailurePolicy, INTEGRITY_FIELD,
        };
        use crate::store::agent_log_telemetry::ScanCaller;
        let logs = std::slice::from_ref(&self.log);
        let (complete, semantic) = match trusted_summary(
            store,
            current,
            row,
            ScanCaller::Other,
            scope.session(),
            false,
        )
        .await
        .map_err(ApplyError::log)?
        {
            Some(summary) => {
                let semantic = summary
                    .semantic()
                    .cloned()
                    .ok_or_else(|| invalid("missing legacy Agent log checkpoint"))?;
                (summary, semantic)
            }
            None => {
                let mut entries = Vec::new();
                let summary = scan_complete_log_with_policy(
                    ScanCaller::Other,
                    store,
                    &current.id,
                    current.conversation.last_seq,
                    scope.session(),
                    IntegrityFailurePolicy::ReportOnly,
                    |entry| {
                        entries.push(entry);
                        Ok(())
                    },
                )
                .await
                .map_err(ApplyError::log)?;
                let semantic = audit_checkpoint(store, current, &entries, scope.session())
                    .await
                    .map_err(ApplyError::log)?;
                (summary, semantic)
            }
        };
        let semantic = semantic.after_append(logs, &self.agent)?;
        let append = prepare_append(
            current,
            &complete,
            logs,
            self.agent.revision,
            semantic,
            AppendCapacity::StopOrFailure,
        )?;
        let mut fields = agent_replacement_fields(&self.agent)?;
        fields.insert(INTEGRITY_FIELD, append.integrity);
        fields.insert(
            "last_seq",
            signed(self.log.seq, "Agent log sequence").map_err(invalid)?,
        );
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            row,
            current,
            &self.agent,
            &mut fields,
        )?;
        let result = transition_with_fence_where(
            &store.agents,
            scope.session(),
            current.id.as_str(),
            fence,
            "starting",
            guard,
            doc! {"$set": fields},
        )
        .await?;
        if result != TransitionOutcome::Applied {
            return Err(SandboxStoreError::Conflict.into());
        }
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_many(append.documents)
            .session(scope.session())
            .await?;
        Ok(())
    }

    pub(super) async fn remove_worktree(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        current: &Worktree,
    ) -> Result<(), ApplyError> {
        let result = scope
            .update_one(
                &store.worktrees,
                doc! {"_id": current.id.as_str(), "status": "creating",
                "revision": signed(current.revision, "Worktree revision").map_err(invalid)?,
                "record": record_bson(current).map_err(invalid)?},
                doc! {"$set": worktree_replacement_fields(&self.worktree)?},
            )
            .await?;
        if result.matched_count != 1 {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) enum ApplyError {
    Driver(mongodb::error::Error),
    Domain(SandboxStoreError),
    Command(CommandLedgerError),
}

impl ApplyError {
    pub(super) fn log(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Driver(error) => Self::Driver(error),
            TransactionLogError::Domain(error) => Self::Domain(error),
        }
    }
    pub(super) fn command(error: AgentCommandApplyError) -> Self {
        match error {
            AgentCommandApplyError::Driver(error) => Self::Driver(error),
            AgentCommandApplyError::Domain(error) => Self::Command(error),
        }
    }
}

impl From<mongodb::error::Error> for ApplyError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<SandboxStoreError> for ApplyError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<GuardedWriteError> for ApplyError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Driver(error),
            GuardedWriteError::Invalid(error) => invalid(error),
        }
    }
}

impl ApplyError {
    pub(super) fn into_store(self) -> SandboxStoreError {
        match self {
            Self::Driver(error) => unavailable(error),
            Self::Domain(error) => error,
            Self::Command(CommandLedgerError::StaleClaim | CommandLedgerError::Conflict) => {
                SandboxStoreError::Conflict
            }
            Self::Command(error) => SandboxStoreError::Corrupt(format!(
                "Original startup settlement refused: {}",
                error.code()
            )),
        }
    }
}

pub(super) fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl Failure<'_> {
    pub(super) async fn read_witness(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Option<Confirmed<()>>, ApplyError> {
        let claim = self.rollback.claim;
        let lease = &self.rollback.context.lease;
        let id = claim.agent.id.as_str();
        match check_fence(&store.agents, scope.session(), id, lease.op_fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(Some(Confirmed::StaleFence)),
            FenceCheck::Superseded => return Ok(Some(Confirmed::Superseded)),
        }
        let Some(row) = scope
            .find_one(
                &store.agents,
                doc! {"_id": id, "status": "failed", "op_lease.op_id": {"$exists": false}},
            )
            .await?
        else {
            return Ok(None);
        };
        let Ok(witness) = row.get_document(WITNESS) else {
            return Ok(None);
        };
        let Ok(bound_reservation) = witness.get_document("reservation") else {
            return Ok(None);
        };
        let mut recorded_identity = bound_reservation.clone();
        match recorded_identity.remove("open_payload_sha256") {
            Some(Bson::Null) => {}
            Some(Bson::String(digest))
                if digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()) => {}
            _ => return Ok(None),
        }
        if &recorded_identity != reservation
            || row.contains_key("startup_open_payload")
            || row.contains_key("startup_open_provenance")
        {
            return Ok(None);
        }
        let Some(failure) = witness
            .get("command_failure")
            .and_then(|value| deserialize_from_bson::<CommandFailure>(value.clone()).ok())
        else {
            return Ok(None);
        };
        let original = Failure {
            appended_at: failure.at,
            ..*self
        };
        let projection = FailedProjection::new(&claim.agent, &claim.worktree, &original)?;
        let mut expected = projection.witness(&original, bound_reservation)?;
        let Some(event) = witness
            .get("sandbox_event")
            .and_then(|value| deserialize_from_bson::<SandboxEvent>(value.clone()).ok())
        else {
            return Ok(None);
        };
        expected.insert("sandbox_event", record_bson(&event).map_err(invalid)?);
        if witness != &expected
            || row.get(SETTLED_OPERATION) != expected.get(SETTLED_OPERATION)
            || read_agent(&row)? != projection.agent
            || !projection.side_writes_match(store, scope, &event).await?
        {
            return Ok(None);
        }
        if let Some(command) = &claim.first_command {
            let identity = doc! {
                "op_id": &lease.op_id,
                "admission_key": lease.effect_keys(id)
                    .supervisor_operation_key("open_agent_complete").as_str(),
            };
            if !store
                .startup_failure_matches(
                    scope.session(),
                    &identity,
                    lease.op_fence,
                    command,
                    claim.first_command_hold.as_deref(),
                    &projection.command_failure,
                )
                .await
                .map_err(ApplyError::command)?
            {
                return Ok(None);
            }
        }
        Ok(Some(Confirmed::Replayed(())))
    }
}

impl FailedProjection {
    async fn side_writes_match(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        event: &SandboxEvent,
    ) -> Result<bool, ApplyError> {
        use crate::store::{agent_log_codec, agent_log_segment_reads};

        if event.sandbox_id != self.agent.sandbox_id
            || event.appended_at != self.log.appended_at
            || event.kind != self.event_kind()
            || !super::recorded_event_matches(store, scope, event).await?
        {
            return Ok(false);
        }
        let tree = scope
            .find_one(&store.worktrees, doc! {"_id": self.worktree.id.as_str()})
            .await?
            .as_ref()
            .map(read_worktree)
            .transpose()?;
        if tree.as_ref() != Some(&self.worktree) {
            return Ok(false);
        }
        if let Some(logs) = agent_log_segment_reads::range_transaction(
            store,
            &self.agent,
            scope.session(),
            self.log.seq - 1,
            self.log.seq,
            false,
        )
        .await
        .map_err(ApplyError::log)?
        {
            return Ok(logs == std::slice::from_ref(&self.log));
        }
        let filter = doc! {"_id": agent_log_codec::log_id(&self.agent.id, self.log.seq)};
        let entry = scope.find_one(&store.agent_log, filter).await?;
        let legacy = entry
            .as_ref()
            .map(agent_log_codec::read_entry)
            .transpose()?;
        Ok(legacy.as_ref() == Some(&self.log))
    }
}
