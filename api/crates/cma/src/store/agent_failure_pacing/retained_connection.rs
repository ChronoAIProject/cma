use super::{command_generation, unavailable, MongoSandboxStore, MAX_DELAY};
use crate::store::agent_capacity_recovery::source::envelope_filter;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_ownership::FenceError;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use crate::store::{
    agents::read_agent, sandboxes::read_sandbox, workspaces::read_workspace,
    worktrees::read_worktree,
};
use layer2_core::agent_ownership::{execution_owner, OwnershipToken};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentRetryObservation, SandboxStoreError,
};
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::UpdateModifications;
use mongodb::{ClientSession, Collection};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

mod inspection;

const FIELD: &str = "retained_connection_retry_v1";
const PARENT_FENCE: &str = "runtime_writer_claim_fence";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ConnectionRetryRefusal {
    #[serde(rename = "agent_runtime_unavailable")]
    RuntimeUnavailable,
    #[serde(rename = "agent_parent_not_ready")]
    ParentNotReady,
}

pub(crate) enum ConnectionRetryAdmission {
    Superseded,
    Held,
    PacedUntil(u64),
    Due(ConnectionRetryObservation),
}

/// Captured Agent, command generation, parents, and prior retry marker.
pub(crate) struct ConnectionRetryObservation {
    fence: Box<RetryWriteFence>,
    revisions: AgentRetryObservation,
    prior: Option<Bson>,
    inspection: Option<Box<inspection::Retained>>,
    pub(crate) parents_ready: bool,
}

#[derive(Clone)]
struct RetryWriteFence {
    owner: Option<OwnershipToken>,
    agent: Document,
    sandbox: Document,
    workspace: Document,
    worktree: Document,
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
    fn same_observation(&self, expected: &AgentRetryObservation) -> bool {
        self.agent_revision == expected.agent_revision
            && self.command_admission_generation == expected.command_admission_generation
            && self.sandbox_revision == expected.sandbox_revision
            && self.workspace_revision == expected.workspace_revision
            && self.worktree_revision == expected.worktree_revision
    }
}

impl MongoSandboxStore {
    // formal: blocked — MongoDB reads the exact Agent's live, queued Message for sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn waiting_message_for_connection_retry(
        &self,
        agent_id: &AgentId,
    ) -> Result<bool, CommandLedgerError> {
        // A claim can still be live while the command waits for a receiver.
        // Dispatch evidence, rather than the claim lease, excludes a send.
        let result = self
            .agent_commands
            .find_one(doc! {
                "agent_id": agent_id.as_str(),
                "status": "queued",
                "record.receipt.envelope.command.type": "message",
                "queue_deadline": {"$gt": layer2_core::now_rfc3339(), "$not": {"$type": "array"}},
                "record.work.dispatch": null,
            })
            .projection(doc! {"_id": 1})
            .max_time(crate::worker_supervision::DISCOVERY_DEADLINE)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        Ok(result.is_some())
    }

    /// Qualify unnumbered recovery before attempting a retained receiver read.
    // formal: blocked — MongoDB checks the current Agent and parent records before returning the persisted hold to sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn admit_connection_retry(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        now: SystemTime,
    ) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
        use ConnectionRetryAdmission::{Due, PacedUntil, Superseded};

        let owner = execution_owner();
        if owner
            .as_ref()
            .is_some_and(|token| token.agent_id != candidate.agent_id)
        {
            return Ok(Superseded);
        }
        let Some(row) = self
            .agents
            .find_one(doc! {"_id": candidate.agent_id.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(Superseded);
        };
        let agent = read_agent(&row)?;
        if agent.deleted_at.is_some()
            || AgentConnectionRecoveryCandidate::from_agent(&agent)
                .as_ref()
                .filter(|current| current.recovery_eligible)
                != Some(candidate)
        {
            return Ok(Superseded);
        }
        let Some(command_generation) = command_generation(&row) else {
            return Ok(Superseded);
        };
        let Some(sandbox_row) = self
            .sandboxes
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(Superseded);
        };
        let Some(workspace_row) = self
            .workspaces
            .find_one(doc! {"_id": agent.workspace_id.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(Superseded);
        };
        let Some(worktree_row) = self
            .worktrees
            .find_one(doc! {"_id": agent.worktree_id.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(Superseded);
        };
        let sandbox = read_sandbox(&sandbox_row)?;
        let workspace = read_workspace(&workspace_row)?;
        let worktree = read_worktree(&worktree_row)?;
        if sandbox.owner != agent.owner
            || workspace.owner != agent.owner
            || workspace.sandbox_id != sandbox.id
            || worktree.owner != agent.owner
            || worktree.sandbox_id != sandbox.id
            || worktree.workspace_id != workspace.id
            || worktree.agent_id.as_ref() != Some(&agent.id)
        {
            return Ok(Superseded);
        }
        let revisions = AgentRetryObservation {
            agent_revision: agent.revision,
            command_admission_generation: command_generation,
            sandbox_revision: sandbox.revision,
            workspace_revision: workspace.revision,
            worktree_revision: worktree.revision,
        };
        let prior = row.get(FIELD).cloned();
        let now = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Some(until) = prior
            .as_ref()
            .and_then(|value| {
                mongodb::bson::deserialize_from_bson::<RetryMarker>(value.clone()).ok()
            })
            .filter(|marker| marker.same_observation(&revisions))
            .and_then(|marker| layer2_core::seconds_from_rfc3339(&marker.until))
            .filter(|&until| until > now && until - now <= MAX_DELAY)
        {
            return Ok(PacedUntil(until));
        }
        let mut filter = envelope_filter(&agent, &row)?;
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
            crate::store::agent_inspection_park::FIELD,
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
            exact_record(&mut filter, &row, field);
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
        Ok(Due(ConnectionRetryObservation {
            fence: Box::new(RetryWriteFence {
                owner,
                agent: filter,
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
            revisions,
            prior,
            // Executing Turns use numbered operation custody. The eligibility
            // check above excludes other in-flight operations.
            inspection: if self.agent_inspection_parking && agent.operation_lease().is_none() {
                inspection::Retained::observe(&row, &sandbox_row)?.map(Box::new)
            } else {
                None
            },
            parents_ready: sandbox.status == SandboxStatus::Active
                && workspace.status == WorkspaceStatus::Ready
                && worktree.status == WorktreeStatus::Ready,
        }))
    }

    #[cfg(test)]
    // formal: no decision — Test-only projection of the original fenced write result.
    pub(crate) async fn record_connection_retry(
        &self,
        observed: &ConnectionRetryObservation,
        class: ConnectionRetryRefusal,
        now: SystemTime,
        base: Duration,
    ) -> Result<bool, SandboxStoreError> {
        self.record_connection_retry_deadline(observed, class, now, base)
            .await
            .map(|deadline| deadline.is_some())
    }

    /// Record a read-only refusal once and return the exact persisted hold end.
    // formal: blocked — MongoDB commits the fenced marker before the checked scheduler in sandbox::live_agents::recovery::wake_rule::connection_retry_wake receives its deadline. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn record_connection_retry_deadline(
        &self,
        observed: &ConnectionRetryObservation,
        class: ConnectionRetryRefusal,
        now: SystemTime,
        base: Duration,
    ) -> Result<Option<String>, SandboxStoreError> {
        let revisions = &observed.revisions;
        let previous = observed
            .prior
            .as_ref()
            .and_then(|value| {
                mongodb::bson::deserialize_from_bson::<RetryMarker>(value.clone()).ok()
            })
            .filter(|prior| prior.same_observation(revisions) && prior.class == class);
        let attempts = previous
            .as_ref()
            .map_or(1, |prior| prior.attempts.saturating_add(1));
        let repeats = previous
            .as_ref()
            .map_or(0, |prior| prior.repeats.saturating_add(1).min(4));
        let base = base.as_secs().clamp(1, MAX_DELAY);
        let delay = base.saturating_mul(1 << repeats).min(MAX_DELAY);
        let stamp = |seconds| {
            now.checked_add(Duration::from_secs(seconds))
                .map(layer2_core::rfc3339_at)
                .ok_or(SandboxStoreError::Conflict)
        };
        let marker = RetryMarker {
            class,
            agent_revision: revisions.agent_revision,
            command_admission_generation: revisions.command_admission_generation,
            sandbox_revision: revisions.sandbox_revision,
            workspace_revision: revisions.workspace_revision,
            worktree_revision: revisions.worktree_revision,
            attempts,
            repeats,
            ready_at: stamp(base)?,
            until: stamp(delay)?,
        };
        let until = marker.until.clone();
        let marker = mongodb::bson::serialize_to_bson(&marker)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let written = self
            .write_connection_retry(&observed.fence, doc! {"$set": {(FIELD): marker}}, None)
            .await?;
        Ok(written.then_some(until))
    }

    /// Clear the captured retry marker after verifying the retained attachment.
    pub(crate) async fn clear_connection_retry(
        &self,
        observed: &ConnectionRetryObservation,
    ) -> Result<bool, SandboxStoreError> {
        if observed.prior.is_none() {
            return Ok(false);
        }
        self.write_connection_retry(&observed.fence, doc! {"$unset": {(FIELD): ""}}, None)
            .await
    }

    /// `committed` names the Agent row this exact write leaves behind, for an unknown commit.
    async fn write_connection_retry(
        &self,
        fence: &RetryWriteFence,
        mutation: impl Into<UpdateModifications>,
        committed: Option<Document>,
    ) -> Result<bool, SandboxStoreError> {
        let mutation = mutation.into();
        let (Some(ownership), Some(owner)) = (&self.agent_ownership, &fence.owner) else {
            return Ok(false);
        };
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let (mut session, admission) = self
                .open_admitted_session(
                    Some(owner.instance_id.as_str()),
                    store_deadline(),
                    "connection_retry_marker",
                )
                .await
                .map_err(AdmittedOpenError::into_store::<SandboxStoreError>)?;
            let step = with_member_permit(admission, async {
                start_transaction(&mut session).await.map_err(unavailable)?;
                let write = async {
                    ownership
                        .fence_transaction_typed(owner, &mut session)
                        .await?;
                    self.apply_connection_retry(fence, &mutation, &mut session)
                        .await
                        .map_err(FenceError::Driver)
                }
                .await;
                match write {
                    Ok(true) => match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => Ok(Some(Ok(true))),
                        CommitOutcome::Retry(_) => Ok(None),
                        CommitOutcome::Unknown(error) => Ok(Some(Err(error))),
                        CommitOutcome::Failed(error) => Err(unavailable(error)),
                    },
                    outcome => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        match outcome {
                            Ok(false) | Err(FenceError::Domain(SandboxStoreError::Conflict)) => {
                                Ok(Some(Ok(false)))
                            }
                            Err(FenceError::Driver(ref error)) if is_transient(error) => Ok(None),
                            Err(error) => Err(error.into_store()),
                            Ok(true) => unreachable!(),
                        }
                    }
                }
            })
            .await?;
            match step {
                None => continue,
                Some(Ok(applied)) => return Ok(applied),
                Some(Err(error)) => {
                    let Some(committed) = &committed else {
                        return Err(unavailable(error));
                    };
                    return match self
                        .agents
                        .find_one(committed.clone())
                        .await
                        .map_err(unavailable)?
                    {
                        Some(_) => Ok(true),
                        None => Err(unavailable(error)),
                    };
                }
            }
        }
        Err(SandboxStoreError::Unavailable(
            "retained connection retry transaction did not settle".into(),
        ))
    }

    async fn apply_connection_retry(
        &self,
        fence: &RetryWriteFence,
        mutation: &UpdateModifications,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        for (collection, filter, valid) in [
            (
                &self.sandboxes,
                &fence.sandbox,
                (|row: &Document| read_sandbox(row).is_ok()) as fn(&Document) -> bool,
            ),
            (&self.workspaces, &fence.workspace, |row| {
                read_workspace(row).is_ok()
            }),
            (&self.worktrees, &fence.worktree, |row| {
                read_worktree(row).is_ok()
            }),
        ] {
            if !retry_source_valid(collection, filter, session, valid).await? {
                return Ok(false);
            }
            let locked = collection
                .update_one(filter.clone(), doc! {"$inc": {(PARENT_FENCE): 1_i64}})
                .session(&mut *session)
                .await?;
            if locked.modified_count != 1 {
                return Ok(false);
            }
        }
        if !retry_source_valid(&self.agents, &fence.agent, session, |row| {
            read_agent(row).is_ok()
        })
        .await?
        {
            return Ok(false);
        }
        let written = self
            .agents
            .update_one(fence.agent.clone(), mutation.clone())
            .session(session)
            .await?;
        Ok(written.modified_count == 1)
    }
}

async fn retry_source_valid(
    collection: &Collection<Document>,
    filter: &Document,
    session: &mut ClientSession,
    valid: fn(&Document) -> bool,
) -> mongodb::error::Result<bool> {
    Ok(collection
        .find_one(filter.clone())
        .session(session)
        .await?
        .as_ref()
        .is_some_and(valid))
}

fn parent_filter(row: &Document, fields: &[&str]) -> Document {
    let mut filter = doc! {
        "$or": [
            {(PARENT_FENCE): {"$exists": false}},
            {(PARENT_FENCE): {"$type": "long", "$gte": 0_i64, "$lt": i64::MAX}},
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

fn exact_record(filter: &mut Document, row: &Document, field: &str) {
    exact(
        filter,
        &format!("record.{field}"),
        row.get_document("record")
            .ok()
            .and_then(|record| record.get(field)),
    );
}

fn exact(filter: &mut Document, field: &str, value: Option<&Bson>) {
    let predicate = match value {
        Some(value) => doc! {"$eq": value.clone(), "$exists": true},
        None => doc! {"$exists": false},
    };
    filter.insert(field, predicate);
}
