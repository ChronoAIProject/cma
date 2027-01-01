//! Carry a settled owner Stop across a verified same-home Pause and Revive.
use layer2_core::{
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError},
        Agent, AgentStopReason, RuntimeBinding, Sandbox,
    },
    WorktreeId,
};
use mongodb::bson::{self, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    agent_control_lineage::matches_retained_runtime,
    agent_control_transaction::restart_pin::rules::EffectRuntime,
    agent_receiver_pause::{bound, RevivePauseProof},
    agent_restart_predecessor::evidence,
    agent_stop_evidence::rules::required_value,
    sandbox_transactions::ApplyError,
};

pub mod carry;
pub mod repair;
pub mod rules;
use rules::{
    closure_holds, owner_stopped, pause_source, relay_closure_named, running_closure, ClosedAgent,
    PauseSource, StoredClosure,
};

pub const FIELD: &str = "owner_stop_revive_closure";
pub const PAUSE_PROOF: &str = "op_revive_owner_stop_pause_proof";

/// The proof that a stopped slot stayed closed on the runtime after a Revive.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Closure {
    stop: AgentStopReceipt,
    stopped_revision: u64,
    worktree_id: WorktreeId,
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

impl Closure {
    // formal: blocked — Borrow a stored closure for the rules. | Layer 2 Stop receipt and runtime binding | Each text is borrowed and each number is copied unchanged. | stop_runtime::a_closure_counts_only_for_its_own_stop
    fn stored(&self) -> StoredClosure<'_> {
        StoredClosure {
            stop: evidence(&self.stop),
            revision: self.stopped_revision,
            worktree: self.worktree_id.as_str(),
            conversation: &self.conversation_id,
            incarnation: self.incarnation,
            runtime: start(&self.runtime),
            binding: bound(&self.stop_binding),
            pause: start(&self.pause.runtime),
            revive_fence: self.revive_fence,
            dispatch: self.dispatch_sha256.as_bytes(),
            receipt: self.receipt_sha256.as_bytes(),
        }
    }
}

// formal: blocked — Borrow one start of a runtime for the rules. | Layer 2 runtime lineage | Each text is borrowed and the generation is copied unchanged. | stop_runtime::a_closure_counts_only_for_its_own_stop
pub(crate) fn start(runtime: &AgentRuntimeLineage) -> EffectRuntime<'_> {
    EffectRuntime {
        sandbox: runtime.sandbox_id.as_str(),
        generation: runtime.generation,
        home: &runtime.home_identity,
        boot: &runtime.boot_id,
    }
}

// formal: blocked — Borrow the stopped Agent for the rules. | Layer 2 Agent | Each text is borrowed, and the reason is read as its stored text. | stop_runtime::a_closure_counts_only_for_its_own_stop
fn closed(agent: &Agent) -> ClosedAgent<'_> {
    ClosedAgent {
        agent: agent.id.as_str(),
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        status: agent.status,
        reason: agent.stop_reason.as_ref().map(AgentStopReason::as_str),
        settled: agent.work.is_settled(),
        revision: agent.revision,
        conversation: agent.conversation.conversation_id.as_deref(),
        incarnation: agent.conversation.runtime_generation,
    }
}

// formal: blocked — Decode one stored record. | BSON and Serde decoder | An unreadable record is corrupt and keeps the text of the decoder. | stop_runtime::a_closure_counts_only_for_its_own_stop
fn decoded<T: DeserializeOwned>(stored: &Bson) -> Result<T, SandboxStoreError> {
    bson::deserialize_from_bson(stored.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// The stored closure of this Stop. One of another Stop counts as none.
// formal: core — Read the closure only of a slot that the owner stopped, and return it only when it proves this Stop. | BSON and Serde decoder | The slot is judged before the closure is decoded. An unreadable closure is corrupt. Also decided by agent_stop_runtime::rules::owner_stopped. | agent_stop_runtime::rules::closure_holds
fn qualified_closure(
    row: &Document,
    agent: &Agent,
    stop: &AgentStopReceipt,
) -> Result<Option<Closure>, SandboxStoreError> {
    let agent = closed(agent);
    if !owner_stopped(&agent) {
        return Ok(None);
    }
    let Some(stored) = row.get(FIELD) else {
        return Ok(None);
    };
    let closure: Closure = decoded(stored)?;
    let precedes = closure
        .pause
        .precedes_revive(&closure.revive_operation_id, closure.revive_fence);
    let holds = closure_holds(&agent, &evidence(stop), &closure.stored(), precedes);
    Ok(if holds { Some(closure) } else { None })
}

/// The later runtime on which a Restart may continue. The runtime of the Stop itself needs no closure.
// formal: core — Name the runtime of a closure only while the Sandbox still runs it. | BSON and Serde decoder | The runtime of the Stop is compared before the closure is read. Without a running closure the Restart is a conflict. Also decided by restart_ready_custody::retained_runtime_binding_matches and agent_stop_evidence::rules::required_value. | agent_stop_runtime::rules::running_closure
pub fn qualify_restart_runtime(
    row: &Document,
    agent: &Agent,
    sandbox: &Sandbox,
    stop: &AgentStopReceipt,
) -> Result<Option<AgentRuntimeLineage>, SandboxStoreError> {
    if matches_retained_runtime(sandbox, &stop.runtime) {
        return Ok(None);
    }
    let closure = qualified_closure(row, agent, stop)?;
    let running = match &closure {
        Some(closure) => matches_retained_runtime(sandbox, &closure.runtime),
        None => false,
    };
    let closure = required_value(
        running_closure(closure, running),
        SandboxStoreError::Conflict,
    )?;
    Ok(Some(closure.runtime))
}

/// The relay's original scope includes the complete runtime binding.
// formal: core — Return the binding of the Stop only from the closure that the Restart was accepted on. | BSON and Serde decoder | A missing closure is a conflict and an unreadable one is corrupt. Also decided by agent_stop_evidence::rules::required_value. | agent_stop_runtime::rules::relay_closure_named
pub fn historical_relay_binding(
    row: &Document,
    source: &AgentRestartSource,
) -> Result<RuntimeBinding, SandboxStoreError> {
    let stored = required_value(row.get(FIELD), SandboxStoreError::Conflict)?;
    let closure: Closure = decoded(stored)?;
    let named = relay_closure_named(
        &source.conversation_id,
        &evidence(&source.stop),
        source.qualified_runtime.as_ref().map(start),
        &closure.stored(),
    );
    if named {
        Ok(closure.stop_binding)
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// The Pause that a new Revive follows, kept across a Revive that was rolled back.
// formal: core — Take the committed Pause, or after a rollback the kept one of the same predecessor. | BSON and Serde decoder | A stored null is no kept Pause. The kept Pause is decoded before its predecessor is compared. Also decided by agent_receiver_pause::rules::pause_kept and agent_stop_evidence::rules::required_value. | agent_stop_runtime::rules::pause_source
pub fn capture_pause_proof_for_revive(
    row: &Document,
    source: &Sandbox,
    predecessor: Option<&ActiveOpLease>,
) -> Result<Option<RevivePauseProof>, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let previous = source.operation_lease();
    let previous = previous.map(|lease| (lease.op_kind, lease.phase));
    let followed = predecessor.map(|lease| lease.op_kind);
    let kept = row
        .get(PAUSE_PROOF)
        .filter(|stored| !matches!(stored, Bson::Null));
    match pause_source(source.status, previous, followed, kept.is_some()) {
        PauseSource::Committed => Ok(RevivePauseProof::capture(row, source)),
        PauseSource::Absent => Ok(None),
        PauseSource::Lost => Err(conflict()),
        PauseSource::Kept => {
            let proof: RevivePauseProof =
                decoded(required_value(kept, conflict())?).map_err(ApplyError::Domain)?;
            let lease = required_value(predecessor, conflict())?;
            if proof.matches_predecessor(lease, source) {
                Ok(Some(proof))
            } else {
                Err(conflict())
            }
        }
    }
}
