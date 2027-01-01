//! Project a failed startup onto its Agent, Worktree, log and event, publish it and read it back.
use cma_kit_mongo::{record_bson, signed};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::{
    agent_io::{CommandFailure, CommandFailureCode, TriggerFirstMessageBinding},
    store::SandboxStoreError,
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, SandboxEvent, SandboxEventKind, TypedFailure,
    Worktree,
};
use mongodb::bson::{
    deserialize_from_bson, doc, serialize_to_bson, Bson, Document, RawDocumentBuf,
};

use super::{
    application::{AppendEvent, CommandFailed, ReadBinding, ReadCommand, StartingLog},
    notice::evidence::starting_agent_for_failed_readback,
    worktree_refusal::{
        rules::{command_end, CommandEnd, FirstCommand},
        FailedStartup,
    },
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_failure_pacing::ownership::SETTLED_OPERATION,
    agent_log_codec,
    agent_log_segment_reads::range_transaction,
    agent_log_segments::{
        log_store::{core_store, AgentLogs},
        publication, read_format,
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_commit::{publish_existing, AggregateUpdate, PublicationInput},
        writer_plan::AppendCapacity,
    },
    agent_log_storage::{
        legacy_append::{audit_checkpoint, carry_integrity_for_revision, prepare_append},
        legacy_proof::trusted_summary,
        publication_admission::PublicationIdentity,
        scan_telemetry::ScanCaller,
        INTEGRITY_FIELD,
    },
    conversation_checkpoint_storage::carry_fields,
    conversation_terminal_text::rules::next_sequence,
    guarded::{check_fence, FenceCheck},
    sandbox_storage::{
        agent_records::agent_replacement_fields,
        event_records::{event_id, read_event},
    },
    startup_open::{startup_command_operation, RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL},
    worktrees::{read_worktree, worktree_replacement_fields},
};

pub mod classification;
#[doc(hidden)]
pub mod rules;
use classification::{invalid, ApplyError};
use rules::{
    binding_kept, digest_recorded, receipt_fits, recorded_skills_fit, row_written, starting_write,
    startup_ended, worktree_may_fail, StartingWrite, StartupRemains, StoredDigest,
};

/// The receipt that a failed startup leaves on its Agent.
pub const WITNESS: &str = "startup_failure_receipt";

/// What the read-back of a failed startup asks of the application.
pub struct FailureReads<A> {
    pub read_binding: ReadBinding<A>,
    pub read_command: ReadCommand<A>,
    pub command_failed: CommandFailed<A>,
}

/// The rows of a startup after its failure.
pub struct FailedProjection {
    pub agent: Agent,
    pub worktree: Worktree,
    pub log: AgentLogEntry,
    pub command_failure: CommandFailure,
}

impl FailedProjection {
    // formal: core — Project a startup only while its Worktree is being created. | Layer 2 Agent and Worktree | The proof gives both rows their end before the Agent fails. | agent_log_segments::startup_failure::projection::rules::worktree_may_fail
    pub fn new(
        agent: &Agent,
        tree: &Worktree,
        failure: &FailedStartup<'_>,
        reservation: &Document,
    ) -> Result<Self, ApplyError> {
        let mut next = agent.clone();
        let mut worktree = tree.clone();
        if !worktree_may_fail(worktree.status) {
            return Err(SandboxStoreError::Conflict.into());
        }
        let reason = failure.project_reason(&mut next, &mut worktree, reservation)?;
        Self::from_reason(next, worktree, reason, &failure.appended_at)
    }

    // formal: core — Fail the Agent at the next position of its log. | Layer 2 Agent | Layer 2 fails the Agent and settles its work before the position is taken. | conversation_terminal_text::rules::next_sequence
    pub fn from_reason(
        mut next: Agent,
        worktree: Worktree,
        reason: TypedFailure,
        at: &str,
    ) -> Result<Self, ApplyError> {
        next.fail(reason, at.into()).map_err(invalid)?;
        next.work.settle(at.into());
        let seq =
            next_sequence(next.conversation.last_seq).ok_or(SandboxStoreError::SequenceConflict)?;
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

    // formal: no decision — Encode the receipt of this end in its original fields.
    pub fn witness(
        &self,
        failure: &FailedStartup<'_>,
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

    // formal: no decision — Name the event of this end.
    pub fn event_kind(&self) -> SandboxEventKind {
        SandboxEventKind::AgentStatusChanged {
            agent_id: self.agent.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        }
    }

    // formal: no decision — Append the event of this end on the caller's transaction.
    pub async fn append_event<A>(
        &self,
        store: &A,
        append: AppendEvent<A>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<SandboxEvent, ApplyError> {
        let (sandbox, at) = (&self.agent.sandbox_id, self.log.appended_at.clone());
        append(store, scope.session(), sandbox, at, self.event_kind())
            .await
            .map_err(ApplyError::event)
    }

    // formal: core — Publish the failed Agent only on the row that holds this receipt. | BSON and MongoDB driver | The key and the fingerprint of the publication follow from the operation and its receipt. | agent_log_segments::startup_failure::projection::rules::starting_write
    pub async fn publish_agent<A: Sync, P: ReadPort>(
        &self,
        log: &StartingLog<'_, A, P>,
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
        self.publish_guarded(log, scope, row, current, operation, filter)
            .await
    }

    // formal: core — Publish the failed Agent with its log row under the caller's filter. | BSON | The conversation checkpoint is carried on, and the failure may use the capacity kept for it. | agent_log_segments::startup_failure::projection::rules::starting_write
    pub async fn publish_guarded<A: Sync, P: ReadPort>(
        &self,
        log: &StartingLog<'_, A, P>,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
        operation: PublicationIdentity,
        filter: Document,
    ) -> Result<(), ApplyError> {
        let mut fields = agent_replacement_fields(&self.agent)?;
        carry_fields(row, current, &self.agent, &mut fields)?;
        let input = PublicationInput {
            operation: &operation,
            current,
            next: &self.agent,
            logs: std::slice::from_ref(&self.log),
            capacity: AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(&self.agent)?,
        };
        let aggregate = AggregateUpdate { fields, filter };
        publish_starting_change(log, scope, row, input, aggregate).await
    }

    // formal: core — Replace exactly the claimed Worktree. | BSON and MongoDB driver | The filter names its status, its revision and its whole record. | agent_access_requests::worker_rules::exactly_one_match
    pub async fn publish_worktree(
        &self,
        store: AgentLogs<'_, impl Sync, impl ReadPort>,
        scope: &mut TransactionScope<'_>,
        current: &Worktree,
    ) -> Result<(), ApplyError> {
        let result = scope
            .update_one(
                &core_store(store).worktree_rows(),
                doc! {"_id": current.id.as_str(), "status": "creating",
                "revision": signed(current.revision, "Worktree revision").map_err(invalid)?,
                "record": record_bson(current).map_err(invalid)?},
                doc! {"$set": worktree_replacement_fields(&self.worktree)?},
            )
            .await?;
        if !exactly_one_match(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Require the event, the Worktree and the log row that this end wrote. | BSON and MongoDB driver | Each is read on the caller's transaction, and the first missing one ends the read. | agent_log_segments::startup_failure::projection::rules::row_written
    async fn side_writes_match<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        scope: &mut TransactionScope<'_>,
        event: &SandboxEvent,
    ) -> Result<bool, ApplyError> {
        let own = SandboxEvent {
            sandbox_id: self.agent.sandbox_id.clone(),
            seq: event.seq,
            appended_at: self.log.appended_at.clone(),
            kind: self.event_kind(),
        };
        if !row_written(Some(event), &own, |named, own| named == own) {
            return Ok(false);
        }
        let filter = doc! {"_id": event_id(&event.sandbox_id, event.seq)};
        let core = core_store(store);
        let row = scope.find_one(&core.sandbox_events(), filter).await?;
        let stored = row.as_ref().map(read_event).transpose()?;
        if !row_written(stored.as_ref(), event, |stored, own| stored == own) {
            return Ok(false);
        }
        let filter = doc! {"_id": self.worktree.id.as_str()};
        let row = scope.find_one(&core.worktree_rows(), filter).await?;
        let tree = row.as_ref().map(read_worktree).transpose()?;
        if !row_written(tree.as_ref(), &self.worktree, |stored, own| stored == own) {
            return Ok(false);
        }
        let entry = self.recorded_log(store, scope).await?;
        Ok(row_written(entry.as_ref(), &self.log, |stored, own| {
            stored == own
        }))
    }

    // formal: core — Read the log row at the position of this end. | BSON and MongoDB driver | A log without segments is read by the key of its row. | agent_log_segment_reads::rules::range_plan
    async fn recorded_log<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<AgentLogEntry>, ApplyError> {
        let position = self.log.seq;
        let session = scope.session();
        let range =
            range_transaction(store, &self.agent, session, position - 1, position, false).await;
        if let Some(rows) = range.map_err(ApplyError::log)? {
            let row = <[AgentLogEntry; 1]>::try_from(rows);
            return Ok(row.ok().map(|[entry]| entry));
        }
        let filter = doc! {"_id": agent_log_codec::log_id(&self.agent.id, position)};
        let row = scope.find_one(store.agent_log, filter).await?;
        let entry = row.as_ref().map(agent_log_codec::read_entry).transpose()?;
        Ok(entry)
    }
}

// formal: core — Write one change of a starting Agent with its log. | BSON and MongoDB driver | The Agent row is matched once, then the rows of a log without segments follow. | agent_log_segments::startup_failure::projection::rules::starting_write
pub async fn publish_starting_change<A: Sync, P: ReadPort>(
    log: &StartingLog<'_, A, P>,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    aggregate: AggregateUpdate,
) -> Result<(), ApplyError> {
    let store = log.store;
    let segmented = read_format(row)?.is_some();
    let (documents, AggregateUpdate { fields, filter }) =
        match starting_write(segmented, input.logs.len()) {
            StartingWrite::Segments => {
                publish_existing(store, scope, input, aggregate)
                    .await
                    .map_err(ApplyError::log)?;
                return Ok(());
            }
            StartingWrite::Revision => {
                let mut aggregate = aggregate;
                let fields = &mut aggregate.fields;
                carry_integrity_for_revision(row, input.current, input.next, fields)?;
                (Vec::new(), aggregate)
            }
            StartingWrite::Rows => {
                let mut aggregate = aggregate;
                let fields = &mut aggregate.fields;
                let documents = legacy_rows(log, scope, row, &input, fields).await?;
                (documents, aggregate)
            }
        };
    let updated = scope
        .update_one(store.agents, filter, doc! {"$set": fields})
        .await?;
    if !exactly_one_match(updated.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    if !documents.is_empty() {
        store
            .agent_log
            .clone_with_type::<RawDocumentBuf>()
            .insert_many(documents)
            .session(scope.session())
            .await?;
    }
    Ok(())
}

// formal: core — Prepare the next rows of a log without segments on its proof, or on a complete scan. | BSON and MongoDB driver | The scan reports damage without a quarantine. A proof without a checkpoint is corrupt. | agent_log_storage::legacy_append::rules::append_tip
async fn legacy_rows<A: Sync, P: ReadPort>(
    log: &StartingLog<'_, A, P>,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: &PublicationInput<'_>,
    fields: &mut Document,
) -> Result<Vec<RawDocumentBuf>, ApplyError> {
    let store = log.store;
    let (current, next) = (input.current, input.next);
    let proved = trusted_summary(
        store,
        current,
        row,
        ScanCaller::Other,
        scope.session(),
        false,
    )
    .await;
    let (summary, semantic) = match proved.map_err(ApplyError::log)? {
        Some(summary) => {
            let semantic = summary
                .semantic()
                .cloned()
                .ok_or_else(|| invalid("missing legacy Agent log checkpoint"))?;
            (summary, semantic)
        }
        None => {
            let (summary, entries) = (log.complete)(store.application, current, scope.session())
                .await
                .map_err(ApplyError::log)?;
            let semantic = audit_checkpoint(store, current, &entries, scope.session())
                .await
                .map_err(ApplyError::log)?;
            (summary, semantic)
        }
    };
    let semantic = semantic.after_append(input.logs, next)?;
    let append = prepare_append(
        current,
        &summary,
        input.logs,
        next.revision,
        semantic,
        input.capacity,
    )?;
    fields.insert(INTEGRITY_FIELD, append.integrity);
    fields.insert(
        "last_seq",
        signed(next.conversation.last_seq, "Agent log sequence").map_err(invalid)?,
    );
    Ok(append.documents)
}

// formal: no decision — Borrow the Trigger binding of the first message.
pub fn binding(agent: &Agent) -> Option<&TriggerFirstMessageBinding> {
    let first = agent.conversation.first_message.as_ref();
    first.and_then(|first| first.common_binding.as_ref())
}

/// Custody is checked under the numbered fence. The first message binding also lives outside the
/// serialized Agent and has its own permanent row.
// formal: core — Compare two Agents with the binding of their first message. | BSON | The records are compared as they are stored, before the binding is read. | agent_log_segments::startup_failure::projection::rules::binding_kept
pub async fn matches_agent_record<A>(
    store: &A,
    read_binding: ReadBinding<A>,
    scope: &mut TransactionScope<'_>,
    current: &Agent,
    expected: &Agent,
) -> Result<bool, ApplyError> {
    Ok(
        record_bson(current).map_err(invalid)? == record_bson(expected).map_err(invalid)?
            && binding_matches(store, read_binding, scope, current, expected).await?,
    )
}

// formal: core — Require the claimed binding on the Agent and in its permanent row. | MongoDB driver | The permanent row is read only when the Agent still has the claimed binding. | agent_log_segments::startup_failure::projection::rules::binding_kept
pub async fn binding_matches<A>(
    store: &A,
    read_binding: ReadBinding<A>,
    scope: &mut TransactionScope<'_>,
    current: &Agent,
    expected: &Agent,
) -> Result<bool, ApplyError> {
    let claimed = binding(expected);
    if !binding_kept(binding(current), claimed, |held, claimed| held == claimed) {
        return Ok(false);
    }
    let session = scope.session();
    let stored = read_binding(store, current, session).await?;
    Ok(binding_kept(stored.as_ref(), claimed, |held, claimed| {
        held == claimed
    }))
}

/// The receipt on the row of a failed Agent, as far as it can be read.
struct EndedStartup<'a> {
    receipt: &'a Document,
    reservation: &'a Document,
    skills: Option<Bson>,
    failure: CommandFailure,
}

// formal: core — Read the receipt of the startup that ended this reservation. | BSON | The digest names its own rule, digest_recorded. Skills and both refusals are taken out before the reservations are compared. | agent_log_segments::startup_failure::projection::rules::startup_ended
fn ended_startup<'a>(row: &'a Document, reservation: &Document) -> Option<EndedStartup<'a>> {
    let receipt = row.get_document(WITNESS).ok()?;
    let bound = receipt.get_document("reservation").ok()?;
    let mut recorded = bound.clone();
    let digest = recorded.remove("open_payload_sha256");
    if !digest_recorded(match &digest {
        None => StoredDigest::Absent,
        Some(Bson::Null) => StoredDigest::Null,
        Some(Bson::String(digest)) => StoredDigest::Text(digest.as_bytes()),
        Some(_) => StoredDigest::Other,
    }) {
        return None;
    }
    let skills = recorded
        .remove(RESOLVED_SKILLS)
        .filter(|skills| !matches!(skills, Bson::Null));
    recorded.remove(SKILL_FAILURE);
    recorded.remove(WORKTREE_REFUSAL);
    let remains = StartupRemains {
        open_request: row.contains_key("startup_open_payload"),
        open_receiver: row.contains_key("startup_open_provenance"),
        skills: row.contains_key(RESOLVED_SKILLS),
        skill_refusal: row.contains_key(SKILL_FAILURE),
        checkout_refusal: row.contains_key(WORKTREE_REFUSAL),
    };
    if !startup_ended(&recorded, reservation, remains, |held, own| held == own) {
        return None;
    }
    let failure = receipt.get("command_failure")?.clone();
    Some(EndedStartup {
        receipt,
        reservation: bound,
        skills,
        failure: deserialize_from_bson(failure).ok()?,
    })
}

impl FailedStartup<'_> {
    // formal: core — Confirm an end that this operation has already written. | BSON and MongoDB driver | The fence is checked first. The whole receipt is derived again from the claim, then every other row of the end is read. | agent_log_segments::startup_failure::projection::rules::receipt_fits
    pub async fn read_witness<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        reads: &FailureReads<A>,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Option<Confirmed<()>>, ApplyError> {
        let claim = self.rollback.claim;
        let fence = self.rollback.context.lease.op_fence;
        let id = claim.agent.id.as_str();
        match check_fence(store.agents, scope.session(), id, fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(Some(Confirmed::StaleFence)),
            FenceCheck::Superseded => return Ok(Some(Confirmed::Superseded)),
        }
        let filter = doc! {"_id": id, "status": "failed", "op_lease.op_id": {"$exists": false}};
        let Some(row) = scope.find_one(store.agents, filter).await? else {
            return Ok(None);
        };
        let Some(ended) = ended_startup(&row, reservation) else {
            return Ok(None);
        };
        let original = FailedStartup {
            appended_at: ended.failure.at,
            ..*self
        };
        let persisted = P::read_agent(&row)?;
        let bound = ended.reservation;
        let mut starting =
            starting_agent_for_failed_readback(store, scope, &row, &persisted, claim, bound)
                .await?;
        if let Some(recorded) = ended.skills {
            let recorded = deserialize_from_bson(recorded).map_err(invalid)?;
            let claimed = starting.work.resolved_skills.as_ref();
            if !recorded_skills_fit(claimed, &recorded, |claimed, own| claimed == own) {
                return Ok(None);
            }
            starting.work.resolved_skills = Some(recorded);
        }
        let mut projection = FailedProjection::new(&starting, &claim.worktree, &original, bound)?;
        let mut expected = projection.witness(&original, bound)?;
        let named = ended.receipt.get("sandbox_event").cloned();
        let named = named.and_then(|event| deserialize_from_bson::<SandboxEvent>(event).ok());
        let Some(event) = named else {
            return Ok(None);
        };
        expected.insert("sandbox_event", record_bson(&event).map_err(invalid)?);
        let settled = SETTLED_OPERATION;
        let fits = receipt_fits(
            (ended.receipt, &expected),
            (row.get(settled), expected.get(settled)),
            |stored, own| stored == own,
            |stored, own| stored == own,
        );
        let read_binding = reads.read_binding;
        if !fits
            || !matches_agent_record(
                store.application,
                read_binding,
                scope,
                &persisted,
                &projection.agent,
            )
            .await?
        {
            return Ok(None);
        }
        self.check_startup_command(
            store.application,
            reads.read_command,
            scope,
            &row,
            &persisted,
        )
        .await?;
        // The transaction fence and witness prove custody. History readers
        // must use the decoded persisted record without the in-memory fence.
        projection.agent = persisted;
        if !projection.side_writes_match(store, scope, &event).await?
            || !self
                .settled_command_matches(
                    store.application,
                    reads.command_failed,
                    scope,
                    &row,
                    &projection,
                )
                .await?
        {
            return Ok(None);
        }
        Ok(Some(Confirmed::Replayed(())))
    }

    // formal: core — Require the failure of a first command that failed with its startup. | MongoDB driver | A command that stays queued and a startup without one need none. | agent_log_segments::startup_failure::worktree_refusal::rules::command_end
    async fn settled_command_matches<A>(
        &self,
        store: &A,
        command_failed: CommandFailed<A>,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        projection: &FailedProjection,
    ) -> Result<bool, ApplyError> {
        let claim = self.rollback.claim;
        let lease = &self.rollback.context.lease;
        let hold = claim.first_command_hold.as_deref();
        let claimed = FirstCommand {
            receipt: claim.first_command.as_ref(),
            hold,
        };
        let CommandEnd::Fail(command) = command_end(claimed, self.retains_command()) else {
            return Ok(true);
        };
        let startup = startup_command_operation(row, &projection.agent, lease)?;
        let (fence, failure) = (lease.op_fence, &projection.command_failure);
        let session = scope.session();
        command_failed(store, session, &startup, fence, command, hold, failure)
            .await
            .map_err(ApplyError::command)
    }
}
