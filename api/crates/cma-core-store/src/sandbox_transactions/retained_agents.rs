//! Write a retained Agent together with the operation of its Sandbox.
//!
//! The log of an Agent belongs to another owner. Its steps are passed as
//! functions and run in the same transaction.

use super::{conflict, corrupt, ApplyError};
use crate::agent_commands::records::integer;
use crate::agent_log_segments::publication::{request_digest, result_digest};
use crate::agent_log_segments::read_format;
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::agent_log_segments::writer_plan::AppendCapacity;
use crate::agent_log_storage::publication_admission::PublicationIdentity;
use crate::conversation_checkpoint_storage::carry_fields;
use crate::create_rollback::rollback_home::stored_document;
use crate::create_rollback::rollback_home_rules::held_document;
use crate::guarded::{preempt_with_fence, transition_with_fence_where};
use crate::lifecycle_transaction::integrity_write::materialize_logs;
use crate::retained_revive_agents::rules::revive_agent_query_limit;
use crate::retained_revive_agents::{ready_settlement, RetainedAgentPublication, CAPACITY};
use crate::sandbox_storage::agent_operation::rules::{
    fence_only_envelope, first_child_fence, revive_admission_time, stored_operation_fence,
};
use crate::sandbox_storage::agent_records::agent_replacement_fields;
use crate::CoreStore;
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry, Sandbox};
use layer2_core::SubjectId;
use mongodb::bson::{self, doc, Binary, Bson, Document, RawDocumentBuf};
use mongodb::ClientSession;

#[doc(hidden)]
pub mod attachment;
#[doc(hidden)]
pub mod rules;
use rules::{
    admission_publication, agent_is_unchanged, agent_write_applied, attachment_change,
    child_was_fenced, leaseless_agent_is_owned, leaseless_agents, publication_may_start,
    publishes_after_scope, settled_lease, AgentPublicationKind, AttachmentChange, LeaselessAgents,
    SettledLease,
};

const LEASE: &str = "op_lease";
const SETTLED: &str = "agent_settled_operation";
const ATTACHMENT: &str = "runtime_attachment";
const INTEGRITY: &str = "agent_log_integrity_v1";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// One Agent as it was read, and what the operation makes of it.
#[derive(Clone, Copy)]
pub struct AgentChange<'a> {
    pub current: &'a Agent,
    pub change: &'a SandboxLifecycleAgentMutation,
    pub at: &'a str,
}

/// An Agent whose log is kept in segments, ready to be published.
pub struct SegmentedAgent<'a> {
    pub operation: PublicationIdentity,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: Vec<AgentLogEntry>,
    pub capacity: AppendCapacity,
    pub result_digest: Binary,
    /// The Agent as it was read. The publication adds the guards of its log.
    pub filter: Document,
    pub fields: Document,
}

/// The rows that a log without segments appends, and the record that covers them.
pub struct LogAppend {
    pub integrity: Document,
    pub documents: Vec<RawDocumentBuf>,
}

/// The steps of the owner of the Agent logs. `L` is a complete, audited log.
pub struct RetainedAgentCalls<S, L> {
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub publish:
        for<'a, 's> fn(&'a S, &'a mut TransactionScope<'s>, SegmentedAgent<'a>) -> Step<'a, ()>,
    pub read_log: for<'a> fn(&'a S, &'a mut ClientSession, &'a Agent) -> Step<'a, L>,
    pub append: fn(
        (&Agent, &Agent),
        &[AgentLogEntry],
        AppendCapacity,
        L,
    ) -> Result<LogAppend, SandboxStoreError>,
}

/// The guarded write of an Agent whose log has no segments.
#[doc(hidden)]
pub struct AgentWrite {
    pub predicate: Document,
    pub update: Document,
    pub documents: Vec<RawDocumentBuf>,
}

#[doc(hidden)]
// formal: blocked — Name the stored publication by the tag that the rules decide. | BSON document carried by RetainedAgentPublication | Decided by sandbox_transactions::retained_agents::rules::publication_may_start. | retained_agents::every_publication_meets_the_fence_check_under_its_own_tag
pub fn publication_kind(publication: RetainedAgentPublication<'_>) -> AgentPublicationKind {
    match publication {
        RetainedAgentPublication::PauseAdmission => AgentPublicationKind::PauseAdmission,
        RetainedAgentPublication::PauseCancellation => AgentPublicationKind::PauseCancellation,
        RetainedAgentPublication::UpdateAdmission => AgentPublicationKind::UpdateAdmission,
        RetainedAgentPublication::Revive(..) => AgentPublicationKind::Revive,
        RetainedAgentPublication::UpdateTarget(..) => AgentPublicationKind::UpdateTarget,
        RetainedAgentPublication::UpdateRollback(..) => AgentPublicationKind::UpdateRollback,
    }
}

/// The publication that parks an Agent for this operation.
#[doc(hidden)]
// formal: blocked — Build the publication that the proved tag names. | BSON document carried by RetainedAgentPublication | Decided by sandbox_transactions::retained_agents::rules::admission_publication. | retained_agents::each_admission_parks_under_its_own_publication
pub fn parking_publication(kind: MajorOpKind) -> Option<RetainedAgentPublication<'static>> {
    match admission_publication(kind)? {
        AgentPublicationKind::PauseAdmission => Some(RetainedAgentPublication::PauseAdmission),
        AgentPublicationKind::UpdateAdmission => Some(RetainedAgentPublication::UpdateAdmission),
        _ => None,
    }
}

#[doc(hidden)]
// formal: core — Borrow the fence of the stored lease in its original type. | create_rollback::rollback_home_rules::held_document
pub fn child_fence(row: &Document) -> Option<&Bson> {
    held_document(stored_document(row, LEASE)).and_then(|lease| lease.get("op_fence"))
}

// formal: core — Decode the row and refuse a change that was prepared for another Agent. | sandbox_transactions::retained_agents::rules::agent_is_unchanged
fn require_unchanged(
    row: &Document,
    agent: AgentChange<'_>,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<(), ApplyError> {
    let stored = read_agent(row).map_err(ApplyError::Domain)?;
    if agent_is_unchanged(
        &stored,
        agent.current,
        agent.change.expected_revision,
        agent.current.revision,
        |stored, read| stored == read,
    ) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// The digests of a publication that also decides the attachment.
// formal: no decision — Hash the same values with the attachment that the caller chose.
fn attached_digests(
    agent: AgentChange<'_>,
    logs: &[AgentLogEntry],
    attachment: Option<&Document>,
) -> (
    Result<Binary, SandboxStoreError>,
    Result<Binary, SandboxStoreError>,
) {
    let next = &agent.change.agent;
    (
        request_digest(&(agent.current, next, logs, attachment)),
        result_digest(&(next, attachment)),
    )
}

/// The complete publication of an Agent whose log is kept in segments.
#[doc(hidden)]
// formal: blocked — Encode the changed Agent, its receipt and the row that it replaces. | BSON, Serde and SHA-256 | Decided by sandbox_transactions::retained_agents::rules::publication_may_start, sandbox_transactions::retained_agents::rules::attachment_change and sandbox_transactions::retained_agents::rules::settled_lease. | retained_agents::a_segmented_agent_is_published_from_the_row_that_was_read
pub fn segmented_agent<'a>(
    row: &Document,
    lease: &ActiveOpLease,
    agent: AgentChange<'a>,
    publication: RetainedAgentPublication<'_>,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<SegmentedAgent<'a>, ApplyError> {
    require_unchanged(row, agent, read_agent)?;
    let fence = child_fence(row);
    if !publication_may_start(publication_kind(publication), fence.and_then(integer)) {
        return Err(conflict());
    }
    let AgentChange {
        current,
        change,
        at,
    } = agent;
    let next = &change.agent;
    let logs = materialize_logs(&current.id, current.conversation.last_seq, &change.logs, at)
        .map_err(ApplyError::Domain)?;
    let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    let marker = ready_settlement(current, next, publication).map_err(ApplyError::Domain)?;
    if let Some(marker) = &marker {
        fields.insert(SETTLED, marker.clone());
    }
    let (fingerprint, result) = match attachment_change(publication.attachment()) {
        AttachmentChange::Keep => (request_digest(&(current, next, &logs)), result_digest(next)),
        AttachmentChange::Set(attachment) => {
            fields.insert(ATTACHMENT, attachment.clone());
            attached_digests(agent, &logs, Some(attachment))
        }
        AttachmentChange::Clear => attached_digests(agent, &logs, None),
    };
    let operation = PublicationIdentity {
        key: lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key(publication.effect())
            .to_string(),
        fingerprint: fingerprint.map_err(ApplyError::Domain)?,
        appended_at: at.to_owned(),
    };
    carry_fields(row, current, next, &mut fields).map_err(ApplyError::Domain)?;
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "sandbox_id": current.sandbox_id.as_str(),
        "owner": current.owner.as_str(),
        "op_lease.op_fence": fence.cloned().unwrap_or(Bson::Null),
        "revision": signed(current.revision, "Agent revision").map_err(corrupt)?,
        "status": current.status.name(),
    };
    match settled_lease(marker.as_ref(), row.get_document(LEASE).ok()) {
        SettledLease::Open => {}
        SettledLease::Exact(lease) => {
            filter.insert(LEASE, lease.clone());
        }
        SettledLease::Missing => return Err(conflict()),
    }
    Ok(SegmentedAgent {
        operation,
        current,
        next,
        logs,
        capacity: AppendCapacity::StopOrFailure,
        result_digest: result.map_err(ApplyError::Domain)?,
        filter,
        fields,
    })
}

/// The complete write of an Agent whose log has no segments.
#[doc(hidden)]
// formal: blocked — Encode the changed Agent with its appended log and bind a settlement to the lease that was read. | BSON | Decided by sandbox_transactions::retained_agents::rules::settled_lease and sandbox_transactions::retained_agents::rules::attachment_change. | retained_agents::an_agent_without_segments_keeps_its_guards
pub fn agent_write(
    row: &Document,
    agent: AgentChange<'_>,
    publication: RetainedAgentPublication<'_>,
    append: impl FnOnce(&[AgentLogEntry]) -> Result<LogAppend, SandboxStoreError>,
) -> Result<AgentWrite, ApplyError> {
    let AgentChange {
        current,
        change,
        at,
    } = agent;
    let next = &change.agent;
    let logs = materialize_logs(&current.id, current.conversation.last_seq, &change.logs, at)
        .map_err(ApplyError::Domain)?;
    let appended = append(&logs).map_err(ApplyError::Domain)?;
    let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    let marker = ready_settlement(current, next, publication).map_err(ApplyError::Domain)?;
    let mut predicate = Document::new();
    match settled_lease(marker.as_ref(), row.get_document(LEASE).ok()) {
        SettledLease::Open => {}
        SettledLease::Exact(lease) => {
            predicate.insert(LEASE, lease.clone());
            predicate.insert(
                "revision",
                signed(current.revision, "Agent revision").map_err(corrupt)?,
            );
        }
        SettledLease::Missing => return Err(conflict()),
    }
    if let Some(marker) = marker {
        fields.insert(SETTLED, marker);
    }
    let mut removed = Document::new();
    match attachment_change(publication.attachment()) {
        AttachmentChange::Keep => {}
        AttachmentChange::Set(attachment) => {
            fields.insert(ATTACHMENT, attachment.clone());
        }
        AttachmentChange::Clear => {
            removed.insert(ATTACHMENT, "");
        }
    }
    carry_fields(row, current, next, &mut fields).map_err(ApplyError::Domain)?;
    fields.insert(INTEGRITY, appended.integrity);
    fields.insert(
        "last_seq",
        signed(next.conversation.last_seq, "Agent log cursor").map_err(corrupt)?,
    );
    let mut update = doc! {"$set": fields};
    if !removed.is_empty() {
        update.insert("$unset", removed);
    }
    Ok(AgentWrite {
        predicate,
        update,
        documents: appended.documents,
    })
}

/// The lease of an Agent that its parent operation takes over.
// formal: blocked — Decode the stored lease and take the next fence for the parent. | BSON | Decided by sandbox_storage::agent_operation::rules::stored_operation_fence, sandbox_storage::agent_operation::rules::fence_only_envelope, sandbox_storage::agent_operation::rules::first_child_fence and sandbox_storage::agent_operation::rules::revive_admission_time. | retained_agents::a_child_takes_the_next_fence_of_its_parent
pub fn paused_agent_successor(
    row: &Document,
    parent: &ActiveOpLease,
) -> Result<ActiveOpLease, ApplyError> {
    let invalid = || corrupt("invalid Agent operation envelope");
    let (fence, prior) = match row.get(LEASE) {
        None | Some(Bson::Null) => (0, None),
        Some(Bson::Document(envelope)) => {
            let fence = stored_operation_fence(envelope.get("op_fence").and_then(integer))
                .ok_or_else(invalid)?;
            let prior = if fence_only_envelope(envelope.len()) {
                None
            } else {
                Some(
                    bson::deserialize_from_document::<ActiveOpLease>(envelope.clone())
                        .map_err(|_| invalid())?,
                )
            };
            (fence, prior)
        }
        Some(_) => return Err(invalid()),
    };
    let next = first_child_fence(fence).ok_or_else(conflict)?;
    let mut lease = child_of(parent, prior.as_ref())?;
    lease.op_fence = next;
    Ok(lease)
}

/// The first lease of an Agent that never had one.
#[doc(hidden)]
// formal: core — Admit the child at the time of its parent. | sandbox_storage::agent_operation::rules::revive_admission_time
pub fn child_of(
    parent: &ActiveOpLease,
    prior: Option<&ActiveOpLease>,
) -> Result<ActiveOpLease, ApplyError> {
    let admitted_at = revive_admission_time(
        parent.deadline_at_ms,
        parent.op_kind.hard_deadline().as_millis(),
    )
    .ok_or_else(conflict)?;
    ActiveOpLease::successor(
        prior,
        parent.op_id.clone(),
        parent.op_kind,
        parent.owner_member.clone(),
        admitted_at,
    )
    .ok_or_else(conflict)
}

/// The Agent as its row looks after the fence was taken.
#[doc(hidden)]
// formal: blocked — Put the applied lease into the row and into the Agent. | BSON | No choice here. | retained_agents::an_agent_without_segments_is_published_under_its_new_fence
pub fn fenced_agent(
    row: &Document,
    current: &Agent,
    lease: &ActiveOpLease,
) -> Result<(Document, Agent), ApplyError> {
    let mut stored = bson::serialize_to_document(lease).map_err(corrupt)?;
    stored.insert(
        "op_fence",
        signed(lease.op_fence, "Agent fence").map_err(corrupt)?,
    );
    let mut fenced = row.clone();
    fenced.insert(LEASE, stored);
    let mut agent = current.clone();
    agent.hydrate_operation_lease(Some(lease.clone()));
    Ok((fenced, agent))
}

/// The name of an Agent without a lease.
#[doc(hidden)]
// formal: core — Refuse an Agent of another owner before its name is read. | sandbox_transactions::retained_agents::rules::leaseless_agent_is_owned
pub fn leaseless_agent_id(row: &Document, owner: &SubjectId) -> Result<String, ApplyError> {
    if !leaseless_agent_is_owned(row.get_str("owner").ok(), owner.as_str()) {
        return Err(conflict());
    }
    row.get_str("_id").map(str::to_owned).map_err(corrupt)
}

impl CoreStore {
    /// Publish an Agent with log segments in the scope of its Sandbox.
    // formal: blocked — Read the Agent again, publish it, and remove an attachment that ended. | MongoDB transaction | Decided by sandbox_transactions::retained_agents::rules::attachment_change and sandbox_storage::agent_operation::rules::stored_operation_fence. | retained_agents::a_segmented_agent_is_published_from_the_row_that_was_read
    pub async fn publish_retained_agent<S, L>(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
        lease: &ActiveOpLease,
        agent: AgentChange<'_>,
        publication: RetainedAgentPublication<'_>,
        calls: &RetainedAgentCalls<S, L>,
    ) -> Result<(), ApplyError> {
        let row = scope
            .find_one(&self.agents(), doc! {"_id": agent.current.id.as_str()})
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let prepared = segmented_agent(&row, lease, agent, publication, calls.read_agent)?;
        (calls.publish)(store, scope, prepared).await?;
        if let AttachmentChange::Clear = attachment_change(publication.attachment()) {
            let fence =
                stored_operation_fence(child_fence(&row).and_then(integer)).ok_or_else(conflict)?;
            self.clear_agent_attachment(scope, &agent.change.agent, fence)
                .await?;
        }
        Ok(())
    }

    /// Publish an Agent whose log has no segments under its stored fence.
    // formal: blocked — Audit the log, write the Agent and then append the log. | MongoDB transaction | Decided by sandbox_storage::agent_operation::rules::stored_operation_fence and sandbox_transactions::retained_agents::rules::agent_write_applied. | retained_agents::an_agent_without_segments_keeps_its_guards
    pub async fn publish_unsegmented_agent<S, L>(
        &self,
        store: &S,
        session: &mut ClientSession,
        row: &Document,
        agent: AgentChange<'_>,
        publication: RetainedAgentPublication<'_>,
        calls: &RetainedAgentCalls<S, L>,
    ) -> Result<(), ApplyError> {
        require_unchanged(row, agent, calls.read_agent)?;
        let fence =
            stored_operation_fence(child_fence(row).and_then(integer)).ok_or_else(conflict)?;
        let current = agent.current;
        let log = (calls.read_log)(store, session, current).await?;
        let write = agent_write(row, agent, publication, |logs| {
            (calls.append)(
                (current, &agent.change.agent),
                logs,
                AppendCapacity::StopOrFailure,
                log,
            )
        })?;
        let written = transition_with_fence_where(
            &self.agents(),
            session,
            current.id.as_str(),
            fence,
            current.status.name(),
            write.predicate,
            write.update,
        )
        .await?;
        if !agent_write_applied(written) {
            return Err(conflict());
        }
        let log = self.agent_log_rows().clone_with_type::<RawDocumentBuf>();
        for entry in write.documents {
            log.insert_one(entry)
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
        }
        Ok(())
    }

    /// Take the fence of an Agent for the operation that parks it.
    // formal: blocked — Preempt the Agent, then publish it when its log has no segments. | MongoDB transaction | Decided by sandbox_transactions::retained_agents::rules::admission_publication, sandbox_transactions::retained_agents::rules::child_was_fenced and sandbox_transactions::retained_agents::rules::publishes_after_scope. | retained_agents::an_agent_without_segments_is_published_under_its_new_fence
    pub async fn fence_retained_agent<S, L>(
        &self,
        store: &S,
        session: &mut ClientSession,
        row: &Document,
        agent: AgentChange<'_>,
        parent: &ActiveOpLease,
        calls: &RetainedAgentCalls<S, L>,
    ) -> Result<u64, ApplyError> {
        let publishes = publishes_after_scope(read_format(row).map_err(ApplyError::Domain)?);
        let publication = parking_publication(parent.op_kind).ok_or_else(conflict)?;
        let child = paused_agent_successor(row, parent)?;
        let id = agent.current.id.as_str();
        let lease = bson::serialize_to_document(&child).map_err(corrupt)?;
        let written =
            preempt_with_fence(&self.agents(), session, id, lease, doc! {"$set": {}}).await?;
        if !child_was_fenced(written, child.op_fence) {
            return Err(conflict());
        }
        if publishes {
            let (fenced, current) = fenced_agent(row, agent.current, &child)?;
            let agent = AgentChange {
                current: &current,
                ..agent
            };
            self.publish_unsegmented_agent(store, session, &fenced, agent, publication, calls)
                .await?;
        }
        Ok(child.op_fence)
    }

    /// A retained Paused Agent may predate numbered operations. Give it an
    /// initial fence in the same admission as the Revive of its Sandbox.
    // formal: blocked — Read the Agents without a lease and fence every one of them. | MongoDB transaction | Decided by sandbox_transactions::retained_agents::rules::leaseless_agents and sandbox_transactions::retained_agents::rules::child_was_fenced. | retained_agents::an_agent_without_a_lease_belongs_to_the_owner
    pub async fn fence_leaseless_agents(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        revive: &ActiveOpLease,
    ) -> Result<(), ApplyError> {
        let agents = self.agents();
        let mut cursor = agents
            .find(doc! {
                "sandbox_id": sandbox.id.as_str(),
                "status": "paused",
                LEASE: Bson::Null,
            })
            .projection(doc! {"_id": 1, "owner": 1})
            .limit(revive_agent_query_limit(CAPACITY))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut found = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            let row = row.map_err(ApplyError::Driver)?;
            found.push(leaseless_agent_id(&row, &sandbox.owner)?);
        }
        match leaseless_agents(found.len(), CAPACITY) {
            LeaselessAgents::TooMany => {
                return Err(corrupt("too many retained Agents for Op 7"));
            }
            LeaselessAgents::Empty => return Ok(()),
            LeaselessAgents::Fence => {}
        }
        let child = child_of(revive, None)?;
        let lease = bson::serialize_to_document(&child).map_err(corrupt)?;
        for id in found {
            let written =
                preempt_with_fence(&agents, session, &id, lease.clone(), doc! {"$set": {}}).await?;
            if !child_was_fenced(written, child.op_fence) {
                return Err(conflict());
            }
        }
        Ok(())
    }
}
