use cma_core_store::guarded::{check_fence, FenceCheck};
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, SandboxEvent, SandboxEventKind, Worktree,
    WorktreeStatus,
};
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, Document};

use super::{
    FailedStartup, Failure, OperationContext, TransactionScope, RESOLVED_SKILLS, SETTLED_OPERATION,
    SKILL_FAILURE, WITNESS, WORKTREE_REFUSAL,
};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::agent_log_integrity::AppendCapacity;
use crate::store::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_commit::{self, AggregateUpdate, PublicationInput},
};
use crate::store::agents::{agent_replacement_fields, read_agent};
use crate::store::sandbox_events;
use crate::store::sandbox_mongo::{record_bson, signed};
use crate::store::worktrees::{read_worktree, worktree_replacement_fields};
use crate::store::MongoSandboxStore;

pub(super) use cma_core_store::agent_log_segments::startup_failure::projection::classification::{
    invalid, unavailable, ApplyError,
};

pub(crate) struct FailedProjection {
    pub(crate) agent: Agent,
    pub(crate) worktree: Worktree,
    log: AgentLogEntry,
    pub(super) command_failure: CommandFailure,
}

impl FailedProjection {
    pub(super) fn new(
        agent: &Agent,
        tree: &Worktree,
        failure: &Failure<'_>,
        reservation: &Document,
    ) -> Result<Self, ApplyError> {
        let at = &failure.appended_at;
        let mut next = agent.clone();
        let mut worktree = tree.clone();
        if worktree.status != WorktreeStatus::Creating {
            return Err(SandboxStoreError::Conflict.into());
        }
        let reason = failure.project_reason(&mut next, &mut worktree, reservation)?;
        Self::from_reason(next, worktree, reason, at)
    }

    pub(super) fn from_reason(
        mut next: Agent,
        worktree: Worktree,
        reason: layer2_core::sandbox::TypedFailure,
        at: &str,
    ) -> Result<Self, ApplyError> {
        next.fail(reason, at.into()).map_err(invalid)?;
        next.work.settle(at.into());
        let seq = next
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        next.conversation.last_seq = seq;
        Ok(Self {
            log: AgentLogEntry {
                agent_id: next.id.clone(),
                seq,
                appended_at: at.into(),
                kind: AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed,
                },
            },
            agent: next,
            worktree,
            command_failure: CommandFailure {
                code: CommandFailureCode::AgentUnavailable,
                at: at.into(),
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
            "purge_proof": failure.purge_proof()?,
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
        let filter = doc! {"$and": [
            {"_id": current.id.as_str(), "status": "starting",
                "op_lease.op_fence": signed(context.lease.op_fence, "Agent fence").map_err(invalid)?},
            {WITNESS: witness},
        ]};
        let operation = PublicationIdentity {
            key: context
                .keys()
                .supervisor_operation_key("publish_agent_failed")
                .to_string(),
            fingerprint: publication::request_digest(witness)?,
            appended_at: self.log.appended_at.clone(),
        };
        self.publish_guarded(store, scope, row, current, operation, filter)
            .await
    }

    pub(super) async fn publish_guarded(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
        operation: PublicationIdentity,
        filter: Document,
    ) -> Result<(), ApplyError> {
        let mut fields = agent_replacement_fields(&self.agent)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            row,
            current,
            &self.agent,
            &mut fields,
        )?;
        publish_starting_change(
            store,
            scope,
            row,
            PublicationInput {
                operation: &operation,
                current,
                next: &self.agent,
                logs: std::slice::from_ref(&self.log),
                capacity: AppendCapacity::StopOrFailure,
                result_digest: publication::result_digest(&self.agent)?,
            },
            AggregateUpdate { fields, filter },
        )
        .await
    }

    pub(super) async fn publish_worktree(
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

pub(super) async fn publish_starting_change(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
) -> Result<(), ApplyError> {
    use crate::store::agent_log_integrity::{
        audit_checkpoint, carry_integrity_for_revision, prepare_append,
        scan_complete_log_with_policy, trusted_summary, IntegrityFailurePolicy, INTEGRITY_FIELD,
    };
    use crate::store::agent_log_telemetry::ScanCaller;

    if crate::store::agent_log_segments::read_format(row)?.is_some() {
        writer_commit::publish_existing(store, scope, input, aggregate)
            .await
            .map_err(ApplyError::log)?;
        return Ok(());
    }
    let PublicationInput {
        current,
        next,
        logs,
        capacity,
        ..
    } = input;
    let AggregateUpdate { mut fields, filter } = aggregate;
    let documents = if logs.is_empty() {
        carry_integrity_for_revision(row, current, next, &mut fields)?;
        Vec::new()
    } else {
        let (summary, semantic) = match trusted_summary(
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
        let semantic = semantic.after_append(logs, next)?;
        let append = prepare_append(current, &summary, logs, next.revision, semantic, capacity)?;
        fields.insert(INTEGRITY_FIELD, append.integrity);
        fields.insert(
            "last_seq",
            signed(next.conversation.last_seq, "Agent log sequence").map_err(invalid)?,
        );
        append.documents
    };
    let updated = scope
        .update_one(&store.agents, filter, doc! {"$set": fields})
        .await?;
    if updated.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }
    if !documents.is_empty() {
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_many(documents)
            .session(scope.session())
            .await?;
    }
    Ok(())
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
        let pinned_skills = recorded_identity
            .remove(RESOLVED_SKILLS)
            .filter(|value| !matches!(value, Bson::Null));
        recorded_identity.remove(SKILL_FAILURE);
        recorded_identity.remove(WORKTREE_REFUSAL);
        if &recorded_identity != reservation
            || row.contains_key("startup_open_payload")
            || row.contains_key("startup_open_provenance")
            || row.contains_key(RESOLVED_SKILLS)
            || row.contains_key(SKILL_FAILURE)
            || row.contains_key(WORKTREE_REFUSAL)
        {
            return Ok(None);
        }
        let Some(failure) = witness
            .get("command_failure")
            .and_then(|value| deserialize_from_bson::<CommandFailure>(value.clone()).ok())
        else {
            return Ok(None);
        };
        let original = Failure(FailedStartup {
            appended_at: failure.at,
            ..self.0
        });
        let persisted = read_agent(&row)?;
        let mut starting = super::notice::starting_agent_for_failed_readback(
            store,
            scope,
            &row,
            &persisted,
            claim,
            bound_reservation,
        )
        .await?;
        if let Some(pinned) = pinned_skills {
            let material = deserialize_from_bson(pinned).map_err(invalid)?;
            if starting
                .work
                .resolved_skills
                .as_ref()
                .is_some_and(|claimed| claimed != &material)
            {
                return Ok(None);
            }
            starting.work.resolved_skills = Some(material);
        }
        let mut projection =
            FailedProjection::new(&starting, &claim.worktree, &original, bound_reservation)?;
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
            || !super::matches_agent_record(store, scope, &persisted, &projection.agent).await?
        {
            return Ok(None);
        }
        self.check_startup_command(store, scope, &row, &persisted)
            .await?;
        // The transaction fence and witness prove custody. History readers
        // must use the decoded persisted record without the in-memory fence.
        projection.agent = persisted;
        if !projection.side_writes_match(store, scope, &event).await? {
            return Ok(None);
        }
        if let Some(command) = claim
            .first_command
            .as_ref()
            .filter(|_| !self.retains_command())
        {
            let identity = crate::store::startup_open::startup_command_operation(
                &row,
                &projection.agent,
                lease,
            )?;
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
        use crate::store::agent_log_segment_reads;
        use cma_core_store::agent_log_codec;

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

#[cfg(test)]
mod tests;
