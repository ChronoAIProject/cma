use super::{command_generation, unavailable, MongoSandboxStore, MAX_DELAY};
use crate::store::agent_capacity_recovery::source::envelope_filter;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentRetryObservation, SandboxStore, SandboxStoreError,
    WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

const FIELD: &str = "retained_connection_retry_v1";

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
    Due(ConnectionRetryObservation),
}

/// Captured Agent, command generation, parents, and prior retry marker.
pub(crate) struct ConnectionRetryObservation {
    filter: Box<Document>,
    revisions: AgentRetryObservation,
    prior: Option<Bson>,
    pub(crate) parents_ready: bool,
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
    /// Qualify unnumbered recovery before attempting a retained receiver read.
    pub(crate) async fn admit_connection_retry(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        now: SystemTime,
    ) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
        use ConnectionRetryAdmission::{Due, Held, Superseded};

        let Some(row) = self
            .agents
            .find_one(doc! {"_id": candidate.agent_id.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(Superseded);
        };
        let agent = crate::store::agents::read_agent(&row)?;
        if AgentConnectionRecoveryCandidate::from_agent(&agent)
            .as_ref()
            .filter(|current| current.recovery_eligible)
            != Some(candidate)
        {
            return Ok(Superseded);
        }
        let Some(command_generation) = command_generation(&row) else {
            return Ok(Superseded);
        };
        let Some(sandbox) = self.get_sandbox(&agent.sandbox_id).await? else {
            return Ok(Superseded);
        };
        let Some(workspace) = self.get_workspace(&agent.workspace_id).await? else {
            return Ok(Superseded);
        };
        let Some(worktree) = self.get_worktree(&agent.worktree_id).await? else {
            return Ok(Superseded);
        };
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
        if prior
            .as_ref()
            .and_then(|value| {
                mongodb::bson::deserialize_from_bson::<RetryMarker>(value.clone()).ok()
            })
            .is_some_and(|marker| {
                marker.same_observation(&revisions)
                    && layer2_core::seconds_from_rfc3339(&marker.until)
                        .is_some_and(|until| until > now && until - now <= MAX_DELAY)
            })
        {
            return Ok(Held);
        }
        let mut filter = envelope_filter(&agent, &row)?;
        for field in [
            "agent_command_admission_fence",
            "op_lease",
            "runtime_attachment",
            FIELD,
        ] {
            filter.insert(
                field,
                row.get(field)
                    .cloned()
                    .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
            );
        }
        Ok(Due(ConnectionRetryObservation {
            filter: Box::new(filter),
            revisions,
            prior,
            parents_ready: sandbox.status == SandboxStatus::Active
                && workspace.status == WorkspaceStatus::Ready
                && worktree.status == WorktreeStatus::Ready,
        }))
    }

    /// Record a read-only refusal once against the captured observation.
    pub(crate) async fn record_connection_retry(
        &self,
        observed: &ConnectionRetryObservation,
        class: ConnectionRetryRefusal,
        now: SystemTime,
        base: Duration,
    ) -> Result<bool, SandboxStoreError> {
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
        let marker = mongodb::bson::serialize_to_bson(&marker)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(self
            .agents
            .update_one(
                observed.filter.as_ref().clone(),
                doc! {"$set": {(FIELD): marker}},
            )
            .await
            .map_err(unavailable)?
            .modified_count
            == 1)
    }

    /// Clear the captured retry marker after verifying the retained attachment.
    pub(crate) async fn clear_connection_retry(
        &self,
        observed: &ConnectionRetryObservation,
    ) -> Result<bool, SandboxStoreError> {
        if observed.prior.is_none() {
            return Ok(false);
        }
        Ok(self
            .agents
            .update_one(
                observed.filter.as_ref().clone(),
                doc! {"$unset": {(FIELD): ""}},
            )
            .await
            .map_err(unavailable)?
            .modified_count
            == 1)
    }
}
