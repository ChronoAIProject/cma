//! Carry the closed slots of a Sandbox to the runtime that a Revive started.
use std::collections::BTreeSet;

use cma_kit_mongo::signed;
use layer2_core::{
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentRuntimeLineage, SandboxStoreError},
        Agent, RuntimeBinding, Sandbox,
    },
    AgentId,
};
use mongodb::{
    bson::{self, doc, Document},
    Collection,
};
use serde::de::DeserializeOwned;

use super::{
    closed, qualified_closure,
    rules::{carried_incarnation, carry_admitted, first_binding, slot_kept, stopped_carry_parent},
    start, Closure, FIELD,
};
use crate::{
    agent_control_lineage::matches_retained_runtime,
    agent_log_segments::transaction_scope::TransactionScope,
    agent_receiver_pause::RevivePauseProof,
    agent_restart_predecessor::evidence as stop_evidence,
    agent_stop_evidence::{
        read_stop_evidence,
        rules::{required_value, stop_source},
        OwnerStopAcknowledgement, StopParts, OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY,
    },
    retained_revive_agents::{retained_agents, RetainedReviveAgentReadError},
    sandbox_transactions::ApplyError,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

/// What a Revive proved about the runtime that it started.
pub struct ReviveClosureEvidence<'a> {
    pub pause: RevivePauseProof,
    pub predecessor: &'a ActiveOpLease,
    pub revive: &'a ActiveOpLease,
    pub dispatch: &'a str,
    pub receipt: &'a str,
    pub home: &'a str,
    pub boot: &'a str,
    pub generation: u64,
}

/// The decoders that the application lends to a Revive.
pub struct ClosureReaders<R> {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub stop: StopParts<R>,
}

/// Prove every slot that the owner stopped before this Pause closed on the revived runtime.
// formal: core — Carry the closed slots only for a Revive that follows its own Pause and runs a later start. | MongoDB driver, Layer 2 Sandbox | The evidence is judged before the Agents are read. A slot without a readable Stop is left alone. Also decided by agent_stop_runtime::rules::stopped_carry_parent, agent_stop_runtime::rules::slot_kept, and agent_stop_evidence::rules::required_value. | agent_stop_runtime::rules::carry_admitted
pub async fn carry_owner_stop_closure<R: Clone + DeserializeOwned>(
    core: &CoreStore,
    readers: &ClosureReaders<R>,
    scope: &mut TransactionScope<'_>,
    current: &Sandbox,
    next: &Sandbox,
    reopen_slots: &BTreeSet<AgentId>,
    evidence: ReviveClosureEvidence<'_>,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let runtime = AgentRuntimeLineage {
        sandbox_id: current.id.clone(),
        generation: evidence.generation,
        home_identity: evidence.home.to_owned(),
        boot_id: evidence.boot.to_owned(),
    };
    let (pause, revive) = (&evidence.pause, evidence.revive);
    let admitted = carry_admitted(
        &start(&runtime),
        &start(&pause.runtime),
        pause.matches_predecessor(evidence.predecessor, current),
        pause.precedes_revive(&revive.op_id, revive.op_fence),
        matches_retained_runtime(next, &runtime),
        evidence.dispatch.as_bytes(),
        evidence.receipt.as_bytes(),
    );
    if !admitted {
        return Err(conflict());
    }
    let paused = required_value(pause.stop_binding(current), conflict())?;
    let agents = core.agents();
    let rows = retained_agents(scope, &agents, stopped_rows(current))
        .await
        .map_err(read_failure)?;
    for row in rows {
        let agent = (readers.agent)(&row).map_err(ApplyError::Domain)?;
        if !stopped_carry_parent(
            agent.sandbox_id.as_str(),
            agent.owner.as_str(),
            current.id.as_str(),
            current.owner.as_str(),
        ) || !slot_kept(&closed(&agent), reopen_slots.contains(&agent.id))
        {
            continue;
        }
        let Ok(Some(acknowledgement)) = read_stop_evidence(&row, &agent, readers.stop) else {
            continue;
        };
        let closure = carried(&row, &agent, acknowledgement, paused, &runtime, &evidence)
            .map_err(ApplyError::Domain)?;
        if let Some(closure) = closure {
            write_closure(scope, &agents, &row, &agent, &closure).await?;
        }
    }
    Ok(())
}

// formal: blocked — Name the stopped Agents of a Sandbox that hold a proof of their Stop. | BSON and MongoDB filter | Both proofs count. The returned owner and Sandbox are checked by stopped_carry_parent. | stop_runtime::a_revive_carries_each_closed_slot
fn stopped_rows(sandbox: &Sandbox) -> Document {
    doc! {
        "sandbox_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "status": "stopped",
        "$or": [
            {(OWNER_STOP_ACKNOWLEDGEMENT): {"$exists": true}},
            {(ROLLBACK_STOP_FINALITY): {"$exists": true}},
        ],
    }
}

// formal: blocked — Keep the category of a failed page read. | Layer 2 store error and MongoDB driver error | Both categories keep their own error. | stop_runtime::a_failed_page_read_keeps_its_category
fn read_failure(error: RetainedReviveAgentReadError) -> ApplyError {
    match error {
        RetainedReviveAgentReadError::Domain(error) => ApplyError::Domain(error),
        RetainedReviveAgentReadError::Driver(error) => ApplyError::Driver(error),
    }
}

/// The closure of one slot on the revived runtime, or nothing when its Stop ended elsewhere.
// formal: core — Carry a Stop only from the runtime that this Pause stopped, with the binding on which it ran. | BSON and Serde decoder | An unreadable earlier closure is corrupt. Also decided by agent_stop_runtime::rules::closure_holds and agent_stop_runtime::rules::first_binding. | agent_stop_runtime::rules::carried_incarnation
fn carried<R>(
    row: &Document,
    agent: &Agent,
    acknowledgement: OwnerStopAcknowledgement<R>,
    paused: &RuntimeBinding,
    runtime: &AgentRuntimeLineage,
    evidence: &ReviveClosureEvidence<'_>,
) -> Result<Option<Closure>, SandboxStoreError> {
    let earlier = qualified_closure(row, agent, &acknowledgement.stop)?;
    let incarnation = carried_incarnation(
        &closed(agent),
        &stop_evidence(&acknowledgement.stop),
        earlier.as_ref().map(|closure| start(&closure.runtime)),
        &start(&evidence.pause.runtime),
    );
    let Some(incarnation) = incarnation else {
        return Ok(None);
    };
    let earlier = earlier.map(|closure| closure.stop_binding);
    Ok(Some(Closure {
        stop: acknowledgement.stop,
        stopped_revision: agent.revision,
        worktree_id: agent.worktree_id.clone(),
        conversation_id: acknowledgement.conversation_id,
        incarnation,
        runtime: runtime.clone(),
        stop_binding: first_binding(earlier, paused.clone()),
        pause: evidence.pause.clone(),
        revive_operation_id: evidence.revive.op_id.clone(),
        revive_fence: evidence.revive.op_fence,
        dispatch_sha256: evidence.dispatch.to_owned(),
        receipt_sha256: evidence.receipt.to_owned(),
    }))
}

// formal: core — Write the closure only beside the unchanged revision and the unchanged proof of the Stop. | MongoDB driver, BSON encoder | The acknowledgement is compared when the row has one, and the stopped Restart only without it. A write that reaches no row is a conflict. Also decided by agent_stop_evidence::rules::stop_source. | worktrees::rules::cas_matched_one
async fn write_closure(
    scope: &mut TransactionScope<'_>,
    agents: &Collection<Document>,
    row: &Document,
    agent: &Agent,
    closure: &Closure,
) -> Result<(), ApplyError> {
    let corrupt = |detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail));
    let closure =
        bson::serialize_to_document(closure).map_err(|error| corrupt(error.to_string()))?;
    let proof = stop_source(
        row.get(OWNER_STOP_ACKNOWLEDGEMENT),
        |_| OWNER_STOP_ACKNOWLEDGEMENT,
        || ROLLBACK_STOP_FINALITY,
    );
    let filter = doc! {
        "_id": agent.id.as_str(),
        "revision": signed(agent.revision, "stopped Agent revision").map_err(corrupt)?,
        "status": "stopped",
        (proof): row.get(proof).cloned(),
    };
    let written = scope
        .update_one(agents, filter, doc! {"$set": {(FIELD): closure}})
        .await
        .map_err(ApplyError::Driver)?;
    if cas_matched_one(written.matched_count) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}
