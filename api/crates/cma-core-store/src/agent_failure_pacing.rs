//! Advisory retry pacing outside the rollback-sensitive Agent record schema.
use std::time::{Duration, SystemTime};

use cma_kit_mongo::signed;
use cma_sandbox_domain::connection_recovery::agent_reattaches;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentRetryObservation, AgentWorkMutation, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentLogKind, TypedFailure};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

use crate::agent_capacity_recovery::agent_fence::agent_envelope_filter;
use crate::agent_log_segments::read_format;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use rules::{
    CommandCounter, FailedRetry, FailureEvidence, ObservedParents, PacedWork, StoredPacing,
};

pub mod discovery;
mod discovery_probe;
pub mod discovery_rules;
pub mod ownership;
pub mod retained_connection;
pub mod rules;

pub const FIELD: &str = "worker_failure_pacing_v1";
const CLASS: &str = "agent_runtime_unavailable";
const PARENT_CLASS: &str = "agent_parent_not_ready";

/// Stored readers that the calling store still owns.
#[derive(Clone, Copy)]
pub struct StoredReaders {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    /// Admit every supported version of the named collection in a version one query.
    pub versions: fn(&str, Document) -> Document,
}

// formal: blocked — Ask whether the Agent may reattach to its conversation. | Layer 2 Agent aggregate without a verified export | Decided by cma_sandbox_domain::connection_recovery::agent_reattaches. | failure_pacing::only_a_quiet_running_agent_reattaches
pub fn retained_recovery_eligible(agent: &Agent) -> bool {
    agent_reattaches(&AgentConnectionRecoveryCandidate::reattach_agent(agent))
}

// formal: core — Read the stored command admission counter. | BSON | Observe the absent, signed or other value. | agent_failure_pacing::rules::command_counter
pub fn command_generation(row: &Document) -> Option<u64> {
    rules::command_counter(match row.get("agent_command_admission_fence") {
        None => CommandCounter::Absent,
        Some(Bson::Int64(value)) => CommandCounter::Signed(*value),
        Some(_) => CommandCounter::Other,
    })
}

impl CoreStore {
    /// The command admission counter of one Agent. This is only a pacing hint: admission and
    /// publication still establish their own current authority.
    // formal: blocked — Report the counter only of a readable Agent row. | MongoDB driver and BSON | Decided by rules::envelope_mode and agent_failure_pacing::rules::command_counter. | agent_due_work::a_counter_needs_a_readable_agent
    pub async fn agent_command_admission_generation(
        &self,
        id: &AgentId,
    ) -> Result<Option<u64>, SandboxStoreError> {
        let row = self
            .agents()
            .find_one(doc! {"_id": id.as_str()})
            .projection(doc! {"agent_command_admission_fence": 1,
            "document_schema_version": 1, "agent_log_format": 1,
            "agent_log_incarnation": 1, "agent_log_head_revision": 1})
            .await
            .map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        read_format(&row)?;
        Ok(command_generation(&row))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Pacing {
    class: String,
    agent_revision: u64,
    #[serde(default)]
    command_admission_generation: u64,
    attempts: u32,
    repeats: u32,
    sandbox_revision: u64,
    workspace_revision: u64,
    worktree_revision: u64,
    ready_at: String,
    until: String,
}

impl Pacing {
    // formal: blocked — Decode the stored hint or ignore it. | BSON and Serde decoder | The decoder yields the whole typed hint or nothing. | failure_pacing::a_hint_delays_only_its_own_attempt
    fn read(row: &Document) -> Option<Self> {
        mongodb::bson::deserialize_from_bson(row.get(FIELD)?.clone()).ok()
    }

    // formal: blocked — Borrow every stored value and parse the end time. | Layer 2 time parser | The parser yields seconds or nothing; the rules judge every value. | failure_pacing::a_hint_delays_only_its_own_attempt
    fn stored(&self) -> StoredPacing<'_> {
        StoredPacing {
            class: &self.class,
            agent_revision: self.agent_revision,
            parents: ObservedParents {
                command_generation: self.command_admission_generation,
                sandbox: self.sandbox_revision,
                workspace: self.workspace_revision,
                worktree: self.worktree_revision,
            },
            attempts: self.attempts,
            repeats: self.repeats,
            ready_at: &self.ready_at,
            until: layer2_core::seconds_from_rfc3339(&self.until),
        }
    }

    // formal: core — Apply the hint only to the exact retry that it recorded. | Layer 2 Agent and timestamp parser | Project the current work and parse the current time. | agent_failure_pacing::rules::pacing_applies
    fn applies(&self, agent: &Agent, now: &str) -> bool {
        rules::pacing_applies(
            &self.stored(),
            &PacedWork {
                reattachable: retained_recovery_eligible(agent),
                ready_at: &agent.work.ready_at,
                attempts: agent.work.attempts,
            },
            layer2_core::seconds_from_rfc3339(now),
        )
    }
}

pub enum Decision {
    Ordinary,
    Hold,
    Wake,
}

impl CoreStore {
    /// Publication has already committed. Missing this optional CAS (including a
    /// crash here) can only cause an extra ordinary retry, never lose pending work.
    // formal: core — Record the next delay of one repeated connection failure beside its exact Agent. | MongoDB, Layer 2 types and timestamp parser | Read the evidence and the first delay before the row, then replace only the hint that was read. | agent_failure_pacing::rules::pacing_repeats
    pub async fn record_failure_pacing(
        &self,
        readers: StoredReaders,
        mutation: &AgentWorkMutation,
        observed: &AgentRetryObservation,
        repeated: Option<&AgentLogKind>,
    ) -> Result<(), SandboxStoreError> {
        let next = &mutation.agent;
        let logs = mutation.agent_logs.as_slice();
        let evidence = match rules::failure_evidence(logs.len(), repeated.is_some()) {
            Some(FailureEvidence::PublishedLog) => logs.first(),
            Some(FailureEvidence::RepeatedMarker) => repeated,
            None => None,
        };
        let Some(failure) = evidence.and_then(retained_connection_failure) else {
            return Ok(());
        };
        let class = failure.class.as_str();
        let appended_at = layer2_core::seconds_from_rfc3339(&mutation.appended_at);
        let Some(base) = rules::pacing_base(&FailedRetry {
            class,
            reattachable: retained_recovery_eligible(next),
            leased: next.work.lease.is_some(),
            appended_at,
            ready_at: layer2_core::seconds_from_rfc3339(&next.work.ready_at),
        }) else {
            return Ok(());
        };
        let Some(row) = self
            .agents()
            .find_one(doc! {"_id": next.id.as_str()})
            .await
            .map_err(unavailable)?
        else {
            return Ok(());
        };
        // Publication may have settled capacity or another writer may have advanced
        // the Agent. A hint must never describe a different resulting record.
        if (readers.agent)(&row)? != *next {
            return Ok(());
        }
        let (Some(at), Some(observed_publication_revision)) =
            (appended_at, observed.agent_revision.checked_add(1))
        else {
            return Ok(());
        };
        let previous = Pacing::read(&row);
        let repeats = rules::pacing_repeats(
            previous.as_ref().map(Pacing::stored),
            class,
            &ObservedParents {
                command_generation: observed.command_admission_generation,
                sandbox: observed.sandbox_revision,
                workspace: observed.workspace_revision,
                worktree: observed.worktree_revision,
            },
            next.revision,
            next.work.attempts,
        );
        let delay = rules::pacing_delay(base, repeats);
        let pacing = Pacing {
            class: class.into(),
            // Connection failure publication may adopt concurrent first-message or
            // log metadata. Preserve the inspected revision so that change wakes
            // work instead of becoming a fresh but unobserved hold.
            agent_revision: observed_publication_revision,
            // Never adopt the generation read after publication. Keeping the
            // pre-inspection generation fences this hint even if admission commits
            // before, during, or after this CAS: both readers must wake on mismatch.
            command_admission_generation: observed.command_admission_generation,
            attempts: next.work.attempts,
            repeats,
            sandbox_revision: observed.sandbox_revision,
            workspace_revision: observed.workspace_revision,
            worktree_revision: observed.worktree_revision,
            ready_at: next.work.ready_at.clone(),
            until: layer2_core::rfc3339_at(
                SystemTime::UNIX_EPOCH + Duration::from_secs(at + delay),
            ),
        };
        let mut filter = agent_envelope_filter(next, &row)?;
        filter.insert(FIELD, row.get(FIELD).cloned().unwrap_or(Bson::Null));
        self.agents()
            .update_one(
                filter,
                doc! {"$set": {FIELD: mongodb::bson::serialize_to_bson(&pacing)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?}},
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    /// Decide whether the stored hint still delays this claim.
    // formal: core — Hold only while the Agent and its three parents keep the observed revisions. | MongoDB | Read the parents in order and wake at the first change. | agent_failure_pacing::rules::parent_unchanged
    pub async fn failure_pacing_decision(
        &self,
        readers: StoredReaders,
        row: &Document,
        agent: &Agent,
        now: &str,
    ) -> Result<Decision, SandboxStoreError> {
        let Some(pacing) = Pacing::read(row).filter(|pacing| pacing.applies(agent, now)) else {
            return Ok(Decision::Ordinary);
        };
        if !rules::agent_unchanged(&pacing.stored(), agent.revision, command_generation(row)) {
            return Ok(Decision::Wake);
        }
        for (collection, id, revision) in [
            (
                self.sandboxes(),
                agent.sandbox_id.as_str(),
                pacing.sandbox_revision,
            ),
            (
                self.workspace_rows(),
                agent.workspace_id.as_str(),
                pacing.workspace_revision,
            ),
            (
                self.worktree_rows(),
                agent.worktree_id.as_str(),
                pacing.worktree_revision,
            ),
        ] {
            let parent = collection
                .find_one((readers.versions)(
                    collection.name(),
                    doc! {"_id": id,
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION},
                ))
                .projection(doc! {"revision": 1, "record.revision": 1})
                .await
                .map_err(unavailable)?;
            let Some(parent) = parent else {
                return Ok(Decision::Wake);
            };
            let expected =
                signed(revision, "parent revision").map_err(SandboxStoreError::Corrupt)?;
            let record = parent
                .get_document("record")
                .ok()
                .and_then(|record| record.get_i64("revision").ok());
            if !rules::parent_unchanged(expected, parent.get_i64("revision").ok(), record) {
                return Ok(Decision::Wake);
            }
        }
        Ok(Decision::Hold)
    }
}

// formal: core — Decode the failure only from the historical connection step. | Serde JSON | Read the type and step texts of the stored payload. | agent_failure_pacing::rules::connection_failure_step
fn retained_connection_failure(entry: &AgentLogKind) -> Option<TypedFailure> {
    let AgentLogKind::Historical { payload, .. } = entry else {
        return None;
    };
    if !rules::connection_failure_step(payload["type"].as_str(), payload["step"].as_str()) {
        return None;
    }
    serde_json::from_value(payload["failure"].clone()).ok()
}

// formal: blocked — Keep the driver text of a failed read or write. | MongoDB error text | The driver formats its own error. | work_discovery_documents::an_unreachable_store_keeps_the_driver_text
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
