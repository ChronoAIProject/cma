//! Pace the reconnection of one retained conversation against the exact rows that it read.
use std::future::Future;
use std::time::{Duration, SystemTime};

use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentRetryObservation, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, Sandbox, Workspace, Worktree};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::UpdateModifications;
use mongodb::{ClientSession, Collection};
use serde::{Deserialize, Serialize};

use super::{command_generation, rules::pacing_delay, unavailable};
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::agent_capacity_recovery::agent_fence::agent_envelope_filter;
use crate::worktrees::read_worktree;
use crate::{agent_inspection_park as park, CoreStore};
pub use rules::ConnectionRetryRefusal;
use rules::{
    connection_refusal_name, CapturedField, RetryCandidate, RetryLineage, RetryRevisions,
    StoredRetry,
};

mod inspection;
pub mod rules;
#[cfg(test)]
mod tests;

const FIELD: &str = "retained_connection_retry_v1";
const PARENT_FENCE: &str = "runtime_writer_claim_fence";

pub enum ConnectionRetryAdmission {
    Superseded,
    Held,
    PacedUntil(u64),
    Due(ConnectionRetryObservation),
}

/// Captured Agent, command generation, parents, and prior retry marker.
pub struct ConnectionRetryObservation {
    fence: Box<RetryWriteFence>,
    revisions: AgentRetryObservation,
    prior: Option<Bson>,
    inspection: Option<Box<inspection::Retained>>,
    pub parents_ready: bool,
}

#[derive(Clone)]
struct RetryWriteFence {
    owner: Option<OwnershipToken>,
    agent: Document,
    sandbox: Document,
    workspace: Document,
    worktree: Document,
}

/// Stored readers that the calling store still owns.
#[derive(Clone, Copy)]
pub struct RetryReaders {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub workspace: fn(&Document) -> Result<Workspace, SandboxStoreError>,
}

/// One marker change under the exact rows that its observation captured.
pub struct ConnectionRetryWrite {
    fence: RetryWriteFence,
    mutation: UpdateModifications,
    /// The Agent row that this exact write leaves behind, for an unknown commit.
    committed: Option<Document>,
}

impl ConnectionRetryWrite {
    // formal: blocked — Return the owner that admitted the observation. | Rust Option borrow | The stored owner is borrowed unchanged. | retained_retry::only_the_admitting_owner_parks_a_refusal
    pub fn owner(&self) -> Option<&OwnershipToken> {
        self.fence.owner.as_ref()
    }
}

/// The calling store opens, commits and retries the owner's transaction for one write.
pub trait ConnectionRetryWriter: Sync {
    /// Return whether this exact write is stored.
    fn write_connection_retry(
        &self,
        write: &ConnectionRetryWrite,
    ) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send;
}

#[derive(Serialize, Deserialize)]
struct RetryMarker {
    class: ConnectionRetryRefusal,
    agent_revision: u64,
    command_admission_generation: u64,
    sandbox_revision: u64,
    workspace_revision: u64,
    worktree_revision: u64,
    attempts: u32,
    repeats: u32,
    ready_at: String,
    until: String,
}

impl RetryMarker {
    // formal: blocked — Decode the captured marker or ignore it. | BSON and Serde decoder | The decoder yields the whole typed marker or nothing. | retained_retry::a_marker_holds_its_own_observation
    fn read(prior: Option<&Bson>) -> Option<Self> {
        mongodb::bson::deserialize_from_bson(prior?.clone()).ok()
    }

    // formal: blocked — Borrow every stored value and parse the end time. | Layer 2 time parser | The parser yields seconds or nothing; the rules judge every value. | retained_retry::a_marker_holds_its_own_observation
    fn stored(&self) -> StoredRetry<'_> {
        StoredRetry {
            class: connection_refusal_name(self.class),
            revisions: RetryRevisions {
                agent: self.agent_revision,
                command_generation: self.command_admission_generation,
                sandbox: self.sandbox_revision,
                workspace: self.workspace_revision,
                worktree: self.worktree_revision,
            },
            attempts: self.attempts,
            repeats: self.repeats,
            until: layer2_core::seconds_from_rfc3339(&self.until),
        }
    }
}

// formal: no decision — Project the five observed revisions.
fn revisions(observed: &AgentRetryObservation) -> RetryRevisions {
    RetryRevisions {
        agent: observed.agent_revision,
        command_generation: observed.command_admission_generation,
        sandbox: observed.sandbox_revision,
        workspace: observed.workspace_revision,
        worktree: observed.worktree_revision,
    }
}

// formal: blocked — Borrow every field of the candidate. | Layer 2 recovery candidate | The exhaustive pattern names each field; texts are borrowed and numbers are copied. | retained_retry::only_the_same_candidate_is_current
fn candidate_facts(candidate: &AgentConnectionRecoveryCandidate) -> RetryCandidate<'_> {
    let AgentConnectionRecoveryCandidate {
        agent_id,
        sandbox_id,
        conversation_id,
        runtime_generation,
        revision,
        recovery_eligible,
        active_work,
        managed_guidance_revision,
        managed_context_eligible,
    } = candidate;
    RetryCandidate {
        agent: agent_id.as_str(),
        sandbox: sandbox_id.as_str(),
        conversation: conversation_id,
        runtime_generation: *runtime_generation,
        revision: *revision,
        recovery_eligible: *recovery_eligible,
        active_work: *active_work,
        guidance_revision: *managed_guidance_revision,
        context_eligible: *managed_context_eligible,
    }
}

// formal: core — Require one owner and one parent chain for the Agent. | Layer 2 types | Project the stored names. | agent_failure_pacing::retained_connection::rules::retry_lineage_intact
fn lineage_intact(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> bool {
    rules::retry_lineage_intact(&RetryLineage {
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        sandbox: sandbox.id.as_str(),
        sandbox_owner: sandbox.owner.as_str(),
        workspace: workspace.id.as_str(),
        workspace_owner: workspace.owner.as_str(),
        workspace_sandbox: workspace.sandbox_id.as_str(),
        worktree_owner: worktree.owner.as_str(),
        worktree_sandbox: worktree.sandbox_id.as_str(),
        worktree_workspace: worktree.workspace_id.as_str(),
        worktree_agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
    })
}

impl CoreStore {
    /// Qualify unnumbered recovery before attempting a retained receiver read.
    // formal: core — Admit only the same eligible candidate under its own owner, and hold it until its marker ends. | MongoDB driver and Layer 2 types | Read the Agent, Sandbox, Workspace and Worktree in this order and capture their exact values. The retained inspection is read only where its rule applies, and its answer is only forwarded. Also decided by agent_failure_pacing::retained_connection::rules::retained_inspection_applies. | agent_failure_pacing::retained_connection::rules::retry_held_until
    pub async fn admit_connection_retry(
        &self,
        readers: RetryReaders,
        candidate: &AgentConnectionRecoveryCandidate,
        owner: Option<OwnershipToken>,
        now: SystemTime,
        parking: bool,
    ) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
        use ConnectionRetryAdmission::{Due, PacedUntil, Superseded};

        if !rules::retry_owner_accepted(
            owner.as_ref().map(|token| token.agent_id.as_str()),
            candidate.agent_id.as_str(),
        ) {
            return Ok(Superseded);
        }
        let Some(row) = find_id(self.agents(), candidate.agent_id.as_str()).await? else {
            return Ok(Superseded);
        };
        let agent = (readers.agent)(&row)?;
        let current = AgentConnectionRecoveryCandidate::from_agent(&agent);
        if !rules::retry_candidate_current(
            agent.deleted_at.is_some(),
            current.as_ref().map(candidate_facts),
            &candidate_facts(candidate),
        ) {
            return Ok(Superseded);
        }
        let Some(command_generation) = command_generation(&row) else {
            return Ok(Superseded);
        };
        let Some(sandbox_row) = find_id(self.sandboxes(), agent.sandbox_id.as_str()).await? else {
            return Ok(Superseded);
        };
        let Some(workspace_row) =
            find_id(self.workspace_rows(), agent.workspace_id.as_str()).await?
        else {
            return Ok(Superseded);
        };
        let Some(worktree_row) = find_id(self.worktree_rows(), agent.worktree_id.as_str()).await?
        else {
            return Ok(Superseded);
        };
        let sandbox = (readers.sandbox)(&sandbox_row)?;
        let workspace = (readers.workspace)(&workspace_row)?;
        let worktree = read_worktree(&worktree_row)?;
        if !lineage_intact(&agent, &sandbox, &workspace, &worktree) {
            return Ok(Superseded);
        }
        let observed = AgentRetryObservation {
            agent_revision: agent.revision,
            command_admission_generation: command_generation,
            sandbox_revision: sandbox.revision,
            workspace_revision: workspace.revision,
            worktree_revision: worktree.revision,
        };
        let prior = row.get(FIELD).cloned();
        let marker = RetryMarker::read(prior.as_ref());
        if let Some(until) = rules::retry_held_until(
            marker.as_ref().map(RetryMarker::stored),
            &revisions(&observed),
            now.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        ) {
            return Ok(PacedUntil(until));
        }
        Ok(Due(ConnectionRetryObservation {
            fence: Box::new(RetryWriteFence {
                owner,
                agent: agent_filter(&agent, &row)?,
                sandbox: parent_filter(&sandbox_row, &["runtime", "lifecycle"]),
                workspace: parent_filter(&workspace_row, &["sandbox_id", "resolved_commit"]),
                worktree: parent_filter(
                    &worktree_row,
                    &[
                        "sandbox_id",
                        "workspace_id",
                        "agent_id",
                        "path",
                        "branch",
                        "base_commit",
                    ],
                ),
            }),
            revisions: observed,
            prior,
            // Executing Turns use numbered operation custody. The eligibility
            // check above excludes other in-flight operations.
            inspection: if rules::retained_inspection_applies(
                parking,
                agent.operation_lease().is_some(),
            ) {
                inspection::Retained::observe(&row, &sandbox_row)?.map(Box::new)
            } else {
                None
            },
            parents_ready: rules::retry_parents_ready(
                sandbox.status,
                workspace.status,
                worktree.status,
            ),
        }))
    }

    /// Fence the Sandbox, Workspace and Worktree in this order, then write the Agent.
    // formal: core — Apply one write only while all four captured rows are the same and readable. | MongoDB driver | Read, decode and advance each parent, then read, decode and change the Agent, on the caller's session. | agent_access_requests::worker_rules::exactly_one_match
    pub async fn apply_connection_retry(
        &self,
        readers: RetryReaders,
        write: &ConnectionRetryWrite,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        let fence = &write.fence;
        let sandbox = |row: &Document| (readers.sandbox)(row).is_ok();
        let workspace = |row: &Document| (readers.workspace)(row).is_ok();
        let worktree = |row: &Document| read_worktree(row).is_ok();
        let agent = |row: &Document| (readers.agent)(row).is_ok();
        if !advance_parent(self.sandboxes(), &fence.sandbox, session, sandbox).await? {
            return Ok(false);
        }
        if !advance_parent(self.workspace_rows(), &fence.workspace, session, workspace).await? {
            return Ok(false);
        }
        if !advance_parent(self.worktree_rows(), &fence.worktree, session, worktree).await? {
            return Ok(false);
        }
        if !retry_source_valid(&self.agents(), &fence.agent, session, agent).await? {
            return Ok(false);
        }
        let written = self
            .agents()
            .update_one(fence.agent.clone(), write.mutation.clone())
            .session(session)
            .await?;
        Ok(exactly_one_match(written.modified_count))
    }

    /// Settle an unknown commit by the row that this write alone leaves behind.
    // formal: core — Report success only for a named result that is stored; otherwise keep the commit error. | MongoDB driver | Read the named Agent row once. | agent_failure_pacing::retained_connection::rules::unknown_retry_committed
    pub async fn unknown_connection_retry(
        &self,
        write: &ConnectionRetryWrite,
        error: mongodb::error::Error,
    ) -> Result<bool, SandboxStoreError> {
        let stored = match &write.committed {
            Some(committed) => self
                .agents()
                .find_one(committed.clone())
                .await
                .map_err(unavailable)?
                .is_some(),
            None => false,
        };
        if rules::unknown_retry_committed(write.committed.is_some(), stored) {
            Ok(true)
        } else {
            Err(unavailable(error))
        }
    }
}

impl ConnectionRetryObservation {
    /// Record a read-only refusal once against the captured observation, and name the exact end of its hold.
    // formal: core — Count on only the same refusal of the same observation, and double its delay. | BSON and timestamp format | Render both times and the marker. | agent_failure_pacing::retained_connection::rules::retry_step
    pub fn refusal(
        &self,
        class: ConnectionRetryRefusal,
        now: SystemTime,
        base: Duration,
    ) -> Result<(ConnectionRetryWrite, String), SandboxStoreError> {
        let observed = &self.revisions;
        let previous = RetryMarker::read(self.prior.as_ref());
        let step = rules::retry_step(
            previous.as_ref().map(RetryMarker::stored),
            connection_refusal_name(class),
            &revisions(observed),
            base.as_secs(),
        );
        let stamp = |seconds| {
            now.checked_add(Duration::from_secs(seconds))
                .map(layer2_core::rfc3339_at)
                .ok_or(SandboxStoreError::Conflict)
        };
        let marker = RetryMarker {
            class,
            agent_revision: observed.agent_revision,
            command_admission_generation: observed.command_admission_generation,
            sandbox_revision: observed.sandbox_revision,
            workspace_revision: observed.workspace_revision,
            worktree_revision: observed.worktree_revision,
            attempts: step.attempts,
            repeats: step.repeats,
            ready_at: stamp(step.base)?,
            until: stamp(pacing_delay(step.base, step.repeats))?,
        };
        let until = marker.until.clone();
        let marker = mongodb::bson::serialize_to_bson(&marker)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok((self.write(doc! {"$set": {(FIELD): marker}}, None), until))
    }

    /// Clear the captured retry marker after verifying the retained attachment.
    // formal: core — Remove the marker that the observation captured, or write nothing without one. | MongoDB update document | Bind the fixed removal to the captured rows. | agent_failure_pacing::retained_connection::rules::marker_cleared
    pub fn cleared(&self) -> Option<ConnectionRetryWrite> {
        rules::marker_cleared(self.prior.as_ref())
            .then(|| self.write(doc! {"$unset": {(FIELD): ""}}, None))
    }

    // formal: blocked — Bind one change to the captured rows. | BSON and MongoDB update types | The captured filters are cloned unchanged. | retained_retry::captured_fields_keep_their_value_or_absence
    fn write(
        &self,
        mutation: impl Into<UpdateModifications>,
        committed: Option<Document>,
    ) -> ConnectionRetryWrite {
        ConnectionRetryWrite {
            fence: (*self.fence).clone(),
            mutation: mutation.into(),
            committed,
        }
    }
}

// formal: blocked — Read one row by its identity. | MongoDB driver | The driver returns the row or none. | retained_retry::every_parent_names_the_same_chain
async fn find_id(
    rows: Collection<Document>,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    rows.find_one(doc! {"_id": id}).await.map_err(unavailable)
}

// formal: blocked — Read the captured row on the caller's session and report whether it decodes. | MongoDB driver and caller decoder | The driver matches the captured row and the supplied reader judges it. | retained_retry::captured_fields_keep_their_value_or_absence
async fn retry_source_valid(
    collection: &Collection<Document>,
    filter: &Document,
    session: &mut ClientSession,
    valid: impl Fn(&Document) -> bool,
) -> mongodb::error::Result<bool> {
    Ok(collection
        .find_one(filter.clone())
        .session(session)
        .await?
        .as_ref()
        .is_some_and(valid))
}

// formal: core — Advance the fence of one parent that is still the captured readable row. | MongoDB driver | Read the row, then increment its fence under the same filter. | agent_access_requests::worker_rules::exactly_one_match
async fn advance_parent(
    collection: Collection<Document>,
    filter: &Document,
    session: &mut ClientSession,
    valid: impl Fn(&Document) -> bool,
) -> mongodb::error::Result<bool> {
    if !retry_source_valid(&collection, filter, session, valid).await? {
        return Ok(false);
    }
    let locked = collection
        .update_one(filter.clone(), doc! {"$inc": {(PARENT_FENCE): 1_i64}})
        .session(session)
        .await?;
    Ok(exactly_one_match(locked.modified_count))
}

// formal: core — Bind the Agent envelope, custody, record identity and conversation that were read. | BSON | Name every captured field in the original order. | agent_capacity_recovery::agent_fence::recovery_agent_fence_plan
fn agent_filter(agent: &Agent, row: &Document) -> Result<Document, SandboxStoreError> {
    let mut filter = agent_envelope_filter(agent, row)?;
    for field in [
        "agent_command_admission_fence",
        "op_lease",
        "runtime_attachment",
        "runtime_generation",
        "shard_id",
        "status",
        "workspace_id",
        "worktree_id",
        FIELD,
        park::FIELD,
    ] {
        exact(&mut filter, field, row.get(field));
    }
    for field in [
        "status",
        "revision",
        "created_at",
        "owner",
        "sandbox_id",
        "workspace_id",
        "worktree_id",
        "requested_stop_reason",
        "deleted_at",
    ] {
        exact_record(&mut filter, row, field);
    }
    let conversation = row
        .get_document("record")
        .and_then(|record| record.get_document("conversation"))
        .ok();
    for field in ["conversation_id", "runtime_generation"] {
        exact(
            &mut filter,
            &format!("record.conversation.{field}"),
            conversation.and_then(|conversation| conversation.get(field)),
        );
    }
    Ok(filter)
}

// formal: core — Bind one parent row and require a fence that can still advance. | BSON | Name every captured field in the original order. | agent_failure_pacing::retained_connection::rules::parent_fence_range
fn parent_filter(row: &Document, fields: &[&str]) -> Document {
    let range = rules::parent_fence_range();
    let mut filter = doc! {
        "$or": [
            {(PARENT_FENCE): {"$exists": false}},
            {(PARENT_FENCE): {"$type": range.stored_type, "$gte": range.from, "$lt": range.below}},
        ],
    };
    for field in [
        "_id",
        "owner",
        "sandbox_id",
        "workspace_id",
        "shard_id",
        "status",
        "revision",
        "document_schema_version",
        "op_lease",
        "owned_workspace_cleanup_admission_v1",
        "channel_reuse_cleanup_execution",
        "ledger_maintenance",
    ] {
        exact(&mut filter, field, row.get(field));
    }
    for field in ["id", "owner", "status", "revision", "created_at"]
        .iter()
        .chain(fields)
    {
        exact_record(&mut filter, row, field);
    }
    filter
}

// formal: core — Name one captured field of the stored record. | BSON | Read the field of the stored record and require it, or its absence. | agent_failure_pacing::retained_connection::rules::captured_field
fn exact_record(filter: &mut Document, row: &Document, field: &str) {
    exact(
        filter,
        &format!("record.{field}"),
        row.get_document("record")
            .ok()
            .and_then(|record| record.get(field)),
    );
}

// formal: core — Require the captured value, or its absence. | BSON | Encode the query condition. | agent_failure_pacing::retained_connection::rules::captured_field
fn exact(filter: &mut Document, field: &str, value: Option<&Bson>) {
    let predicate = match (rules::captured_field(value.is_some()), value) {
        (CapturedField::SameValue, Some(value)) => doc! {"$eq": value.clone(), "$exists": true},
        _ => doc! {"$exists": false},
    };
    filter.insert(field, predicate);
}
