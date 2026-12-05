//! Carry a settled owner Stop across a verified same-home Pause and Revive.

use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, AgentStopReason, RuntimeBinding, Sandbox};
use mongodb::bson::{self, doc, Document};
use serde::{Deserialize, Serialize};

use super::agent_control_lineage::matches_retained_runtime;
use super::agent_control_receipt::{read_owner_stop_acknowledgement, OWNER_STOP_ACKNOWLEDGEMENT};
use super::agent_log_segments::transaction_scope::TransactionScope;
use super::agent_receiver_pause::RevivePauseProof;
use super::agents::read_agent;
use super::sandbox_mongo::{signed, MongoSandboxStore};
use super::sandbox_transactions::ApplyError;

pub(super) const FIELD: &str = "owner_stop_revive_closure";
pub(super) const PAUSE_PROOF: &str = "op_revive_owner_stop_pause_proof";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Closure {
    stop: AgentStopReceipt,
    stopped_revision: u64,
    worktree_id: layer2_core::WorktreeId,
    conversation_id: String,
    incarnation: u64,
    runtime: AgentRuntimeLineage,
    stop_binding: RuntimeBinding,
    pause: RevivePauseProof,
    revive_operation_id: String,
    revive_fence: u64,
    dispatch_sha256: String,
    receipt_sha256: String,
}

fn owner_stopped(agent: &Agent) -> bool {
    agent.status == AgentStatus::Stopped
        && agent.stop_reason == Some(AgentStopReason::Owner)
        && agent.work.is_settled()
}

fn successor_of(runtime: &AgentRuntimeLineage, previous: &AgentRuntimeLineage) -> bool {
    runtime.sandbox_id == previous.sandbox_id
        && !runtime.home_identity.is_empty()
        && runtime.home_identity == previous.home_identity
        && runtime.generation > previous.generation
        && !runtime.boot_id.is_empty()
        && runtime.boot_id != previous.boot_id
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn qualified_closure(
    row: &Document,
    agent: &Agent,
    stop: &AgentStopReceipt,
) -> Result<Option<Closure>, SandboxStoreError> {
    if !owner_stopped(agent) || !row.contains_key(OWNER_STOP_ACKNOWLEDGEMENT) {
        return Ok(None);
    }
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let witness: Closure = bson::deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok((witness.stop == *stop
        && witness.stopped_revision == agent.revision
        && witness.worktree_id == agent.worktree_id
        && agent.conversation.conversation_id.as_deref() == Some(witness.conversation_id.as_str())
        && witness.incarnation > 0
        && agent.conversation.runtime_generation == Some(witness.incarnation)
        && successor_of(&witness.runtime, &witness.pause.runtime)
        && successor_of(&witness.runtime, &stop.runtime)
        && witness.pause.runtime.home_identity == stop.runtime.home_identity
        && witness.pause.runtime.generation >= stop.runtime.generation
        && witness.stop_binding.provision_generation == Some(stop.runtime.generation)
        && witness.stop_binding.boot_id.as_deref() == Some(stop.runtime.boot_id.as_str())
        && witness
            .pause
            .precedes_revive(&witness.revive_operation_id, witness.revive_fence)
        && valid_digest(&witness.dispatch_sha256)
        && valid_digest(&witness.receipt_sha256))
    .then_some(witness))
}

pub(super) fn qualify_restart_runtime(
    row: &Document,
    agent: &Agent,
    sandbox: &Sandbox,
    stop: &AgentStopReceipt,
) -> Result<Option<AgentRuntimeLineage>, SandboxStoreError> {
    if matches_retained_runtime(sandbox, &stop.runtime) {
        return Ok(None);
    }
    qualified_closure(row, agent, stop)?
        .filter(|closure| matches_retained_runtime(sandbox, &closure.runtime))
        .map(|closure| Some(closure.runtime))
        .ok_or(SandboxStoreError::Conflict)
}

/// The relay's original scope includes the complete runtime binding.
pub(super) fn historical_relay_binding(
    row: &Document,
    source: &layer2_core::sandbox::store::AgentRestartSource,
) -> Result<RuntimeBinding, SandboxStoreError> {
    let value = row.get(FIELD).cloned().ok_or(SandboxStoreError::Conflict)?;
    let closure: Closure = bson::deserialize_from_bson(value)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if source.qualified_runtime.as_ref() != Some(&closure.runtime)
        || source.stop != closure.stop
        || source.conversation_id != closure.conversation_id
        || closure.stop_binding.provision_generation != Some(source.stop.runtime.generation)
        || closure.stop_binding.boot_id.as_deref() != Some(source.stop.runtime.boot_id.as_str())
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(closure.stop_binding)
}

pub(super) struct ReviveClosureEvidence<'a> {
    pub pause: RevivePauseProof,
    pub predecessor: &'a ActiveOpLease,
    pub revive: &'a ActiveOpLease,
    pub dispatch: &'a str,
    pub receipt: &'a str,
    pub home: &'a str,
    pub boot: &'a str,
    pub generation: u64,
}

pub(super) fn capture_pause_proof_for_revive(
    row: &Document,
    source: &Sandbox,
    predecessor: Option<&ActiveOpLease>,
) -> Result<Option<RevivePauseProof>, ApplyError> {
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};

    if source.status == SandboxStatus::Paused
        && source.operation_lease().is_some_and(|previous| {
            previous.op_kind == MajorOpKind::ReviveSandbox
                && previous.phase == OpExecPhase::FencingRollback
        })
    {
        let Some(raw) = row
            .get(PAUSE_PROOF)
            .filter(|value| **value != bson::Bson::Null)
        else {
            if predecessor.is_some_and(|lease| lease.op_kind == MajorOpKind::PauseSandbox) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            return Ok(None);
        };
        let proof: RevivePauseProof = bson::deserialize_from_bson(raw.clone())
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        if !predecessor.is_some_and(|lease| proof.matches_predecessor(lease, source)) {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        return Ok(Some(proof));
    }
    Ok(RevivePauseProof::capture(row, source))
}

impl MongoSandboxStore {
    pub(super) async fn carry_owner_stop_closure(
        &self,
        scope: &mut TransactionScope<'_>,
        current: &Sandbox,
        next: &Sandbox,
        reopen_slots: &std::collections::BTreeSet<layer2_core::AgentId>,
        evidence: ReviveClosureEvidence<'_>,
    ) -> Result<(), ApplyError> {
        let runtime = AgentRuntimeLineage {
            sandbox_id: current.id.clone(),
            generation: evidence.generation,
            home_identity: evidence.home.to_owned(),
            boot_id: evidence.boot.to_owned(),
        };
        if !evidence
            .pause
            .matches_predecessor(evidence.predecessor, current)
            || !evidence
                .pause
                .precedes_revive(&evidence.revive.op_id, evidence.revive.op_fence)
            || !valid_digest(evidence.dispatch)
            || !valid_digest(evidence.receipt)
            || !successor_of(&runtime, &evidence.pause.runtime)
            || !matches_retained_runtime(next, &runtime)
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let predecessor_binding = evidence
            .pause
            .stop_binding(current)
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        let rows = self
            .retained_agents_in_scope(
                scope,
                doc! {
                    "sandbox_id": current.id.as_str(),
                    "owner": current.owner.as_str(),
                    "status": "stopped",
                    (OWNER_STOP_ACKNOWLEDGEMENT): {"$exists": true},
                },
            )
            .await?;
        let corrupt = |detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail));
        for row in rows {
            let agent = read_agent(&row).map_err(ApplyError::Domain)?;
            if !owner_stopped(&agent) || reopen_slots.contains(&agent.id) {
                continue;
            }
            let Ok(Some(acknowledgement)) = read_owner_stop_acknowledgement(&row, &agent) else {
                continue;
            };
            let prior = qualified_closure(&row, &agent, &acknowledgement.stop)
                .map_err(ApplyError::Domain)?;
            if prior
                .as_ref()
                .map_or(&acknowledgement.stop.runtime, |closure| &closure.runtime)
                != &evidence.pause.runtime
            {
                continue;
            }
            let stop_binding = prior.map_or_else(
                || predecessor_binding.clone(),
                |closure| closure.stop_binding,
            );
            let Some(incarnation) = agent.conversation.runtime_generation.filter(|n| *n > 0) else {
                continue;
            };
            let witness = Closure {
                stop: acknowledgement.stop,
                stopped_revision: agent.revision,
                worktree_id: agent.worktree_id.clone(),
                conversation_id: acknowledgement.conversation_id,
                incarnation,
                runtime: runtime.clone(),
                stop_binding,
                pause: evidence.pause.clone(),
                revive_operation_id: evidence.revive.op_id.clone(),
                revive_fence: evidence.revive.op_fence,
                dispatch_sha256: evidence.dispatch.to_owned(),
                receipt_sha256: evidence.receipt.to_owned(),
            };
            let witness = bson::serialize_to_document(&witness)
                .map_err(|error| corrupt(error.to_string()))?;
            let result = scope.update_one(
                &self.agents,
                doc! {
                    "_id": agent.id.as_str(),
                    "revision": signed(agent.revision, "stopped Agent revision").map_err(corrupt)?,
                    "status": "stopped",
                    (OWNER_STOP_ACKNOWLEDGEMENT): row.get(OWNER_STOP_ACKNOWLEDGEMENT).cloned(),
                },
                doc! {"$set": {(FIELD): witness}},
            ).await.map_err(ApplyError::Driver)?;
            if result.matched_count != 1 {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        Ok(())
    }
}
