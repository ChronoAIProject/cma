//! The stored proof that an Agent has stopped: the acknowledged owner Stop, or the Stop of an unfinished Restart.
use cma_kit_mongo::record_bson;
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    sandbox::{
        store::{AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError},
        Agent,
    },
    seconds_from_rfc3339, WorktreeId,
};
use layer3_adapter::wire::v4::{MutationProvenance, StopAgentResponse};
use mongodb::bson::{deserialize_from_bson, doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    agent_restart_predecessor::{evidence, rules::StopEvidence},
    sandbox_transactions::stop_settlement::{stop_effect_matches, StopAuthority, StopEffect},
};

pub mod rules;
use rules::{
    owner_stop, required_value, rollback_stop, stop_acknowledged, stop_source, KeptConversation,
    StopReply, StopTime, StoppedAgent, StoredStop,
};

pub const OWNER_STOP_ACKNOWLEDGEMENT: &str = "owner_stop_acknowledgement";
pub const ROLLBACK_STOP_FINALITY: &str = "agent_restart_rollback_finality";
pub const RESTART_ROLLBACK_STOP: &str = "restart_rollback_stop";

/// Borrow the reply of a stored control receipt when it is one of a Stop.
pub type StopParts<R> =
    for<'a> fn(&'a R) -> Option<(&'a MutationProvenance, &'a StopAgentResponse)>;

/// The acknowledged owner Stop beside its Agent. The receipt type belongs to the runtime owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerStopAcknowledgement<R> {
    pub stop: AgentStopReceipt,
    pub worktree_id: WorktreeId,
    pub conversation_id: String,
    pub receipt: R,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackReservation {
    operation_id: String,
    originating_fence: u64,
    write_fence: u64,
    authority_fence: u64,
    action_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackStopFinality<R> {
    reservation: RollbackReservation,
    receipt: R,
    conversation_id: String,
    completed_at: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettledRestart {
    operation_id: String,
    op_fence: u64,
    observation_generation: u64,
}

impl<R: Clone> OwnerStopAcknowledgement<R> {
    /// Keep the reply of an executing owner Stop.
    // formal: core — Build the acknowledgement only from a reply that proves this Stop. | Layer 2 effect key, timestamp decoder and Rust text trimming | Borrow the Agent, the lease and the reply, then copy the proved values. | agent_stop_evidence::rules::owner_stop
    pub fn from_effect(
        agent: &Agent,
        lease: &ActiveOpLease,
        receipt: &R,
        parts: StopParts<R>,
        completed_at: String,
    ) -> Result<Self, SandboxStoreError> {
        let effect = stop_key(agent, lease);
        let proved = owner_stop(
            &stopped_agent(agent),
            &lease.observe(),
            &effect,
            &parts(receipt).map(stop_reply),
            stop_time(&completed_at),
        )
        .ok_or(SandboxStoreError::Conflict)?;
        Ok(Self {
            stop: stop_receipt(agent, &proved),
            worktree_id: agent.worktree_id.clone(),
            conversation_id: kept_conversation(agent)?,
            receipt: receipt.clone(),
        })
    }
}

impl<R: Serialize> OwnerStopAcknowledgement<R> {
    /// Add the acknowledgement to the update that settles this operation under its live fence.
    // formal: blocked — Encode the acknowledgement under its field. | BSON and Serde encoder | The field is a constant and an encoder error is returned as corruption. | stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
    pub fn settlement_fields(&self) -> Result<Document, SandboxStoreError> {
        let acknowledgement = record_bson(self).map_err(SandboxStoreError::Corrupt)?;
        Ok(doc! {(OWNER_STOP_ACKNOWLEDGEMENT): acknowledgement})
    }
}

/// Report whether a reply answers exactly this Stop.
// formal: core — Compare the reply with the Agent, the lease and its effect key. | Layer 2 effect key | Borrow every compared value. | sandbox_transactions::stop_settlement::stop_effect_matches
pub fn matches_stop_effect(
    agent: &Agent,
    lease: &ActiveOpLease,
    provenance: &MutationProvenance,
    response: &StopAgentResponse,
) -> bool {
    let effect = stop_key(agent, lease);
    stop_effect_matches(
        StopAuthority {
            sandbox: agent.sandbox_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            origin_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
            effect: &effect,
            agent: agent.id.as_str(),
        },
        stop_reply((provenance, response)).effect,
    )
}

/// Read the acknowledged owner Stop of a row, or the Stop of an unfinished Restart.
// formal: core — Read the acknowledgement when the row has one, and the stopped Restart only without it. | BSON document lookup | Hand over the stored value and both readers. | agent_stop_evidence::rules::stop_source
pub fn read_stop_evidence<R: Clone + DeserializeOwned>(
    row: &Document,
    agent: &Agent,
    parts: StopParts<R>,
) -> Result<Option<OwnerStopAcknowledgement<R>>, SandboxStoreError> {
    stop_source(
        row.get(OWNER_STOP_ACKNOWLEDGEMENT),
        |stored| acknowledged(stored, row, agent, parts).map(Some),
        || {
            let Some((stop, receipt)) = read_rollback_stop_evidence(row, agent, parts)? else {
                return Ok(None);
            };
            Ok(Some(OwnerStopAcknowledgement {
                stop,
                worktree_id: agent.worktree_id.clone(),
                conversation_id: kept_conversation(agent)?,
                receipt,
            }))
        },
    )
}

/// Read the acknowledged owner Stop of a row. A row without one has none.
// formal: core — Return the acknowledgement only when its own reply proves it again. | BSON document lookup | An absent field gives nothing. | agent_stop_evidence::rules::stop_acknowledged
pub fn read_owner_stop_acknowledgement<R: Clone + DeserializeOwned>(
    row: &Document,
    agent: &Agent,
    parts: StopParts<R>,
) -> Result<Option<OwnerStopAcknowledgement<R>>, SandboxStoreError> {
    match row.get(OWNER_STOP_ACKNOWLEDGEMENT) {
        Some(stored) => acknowledged(stored, row, agent, parts).map(Some),
        None => Ok(None),
    }
}

// formal: core — Decode the acknowledgement and its lease, prove the reply again and compare. | BSON and Serde decoder, timestamp decoder | An unreadable value is corrupt, a missing lease is a conflict. | agent_stop_evidence::rules::stop_acknowledged
fn acknowledged<R: Clone + DeserializeOwned>(
    stored: &Bson,
    row: &Document,
    agent: &Agent,
    parts: StopParts<R>,
) -> Result<OwnerStopAcknowledgement<R>, SandboxStoreError> {
    let stored: OwnerStopAcknowledgement<R> = decoded(stored)?;
    let lease: ActiveOpLease = required(row, "op_lease")?;
    let effect = stop_key(agent, &lease);
    let stopped = stopped_agent(agent);
    let proved = owner_stop(
        &stopped,
        &lease.observe(),
        &effect,
        &parts(&stored.receipt).map(stop_reply),
        stop_time(&stored.stop.completed_at),
    );
    let kept = StoredStop {
        evidence: evidence(&stored.stop),
        worktree: stored.worktree_id.as_str(),
        conversation: &stored.conversation_id,
    };
    if stop_acknowledged(&stopped, &kept, &proved) {
        Ok(stored)
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// Read the Stop that ended an unfinished Restart under its higher fence.
// formal: core — Return the Stop of a settled Restart rollback with its receipt. | BSON and Serde decoder, Layer 2 effect key, timestamp decoder | Decode the finality, the lease and the settled operation in this order; an unreadable value is corrupt and a missing one a conflict. | agent_stop_evidence::rules::rollback_stop
pub fn read_rollback_stop_evidence<R: DeserializeOwned>(
    row: &Document,
    agent: &Agent,
    parts: StopParts<R>,
) -> Result<Option<(AgentStopReceipt, R)>, SandboxStoreError> {
    let Some(value) = row.get(ROLLBACK_STOP_FINALITY) else {
        return Ok(None);
    };
    let finality: RollbackStopFinality<R> = decoded(value)?;
    let lease: ActiveOpLease = required(row, "op_lease")?;
    let settled: SettledRestart = required(row, "agent_settled_operation")?;
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(RESTART_ROLLBACK_STOP)
        .to_string();
    let proved = rollback_stop(
        &stopped_agent(agent),
        &lease.observe(),
        &effect,
        &reservation(&finality.reservation),
        &rules::SettledRestart {
            operation: &settled.operation_id,
            fence: settled.op_fence,
            revision: settled.observation_generation,
        },
        &KeptConversation {
            text: &finality.conversation_id,
            trimmed: finality.conversation_id.trim(),
        },
        &parts(&finality.receipt).map(stop_reply),
        stop_time(&finality.completed_at),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let stop = stop_receipt(agent, &proved);
    Ok(Some((stop, finality.receipt)))
}

// formal: blocked — Decode one stored value. | BSON and Serde decoder | A decoder error is returned as corruption with its text. | stop_evidence::a_stopped_restart_proves_its_stop_once
pub(crate) fn decoded<T: DeserializeOwned>(value: &Bson) -> Result<T, SandboxStoreError> {
    deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

// formal: core — Decode one field that the row must have. | BSON document lookup | A missing field is a conflict; the answer of the decoder is returned unchanged. | agent_stop_evidence::rules::required_value
pub(crate) fn required<T: DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<T, SandboxStoreError> {
    decoded(required_value(row.get(field), SandboxStoreError::Conflict)?)
}

// formal: blocked — Build the key under which this Stop was sent. | Layer 2 effect key tree | The Agent and the lease are passed unchanged. | stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
fn stop_key(agent: &Agent, lease: &ActiveOpLease) -> String {
    lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("stop_agent")
        .to_string()
}

// formal: core — Copy the conversation that the Agent keeps. | Rust String clone | An Agent without one is a conflict. | agent_stop_evidence::rules::required_value
fn kept_conversation(agent: &Agent) -> Result<String, SandboxStoreError> {
    required_value(
        agent.conversation.conversation_id.clone(),
        SandboxStoreError::Conflict,
    )
}

// formal: blocked — Read the end of a Stop. | timestamp decoder | The text is borrowed; an unreadable time has no seconds. | stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
fn stop_time(completed: &str) -> StopTime<'_> {
    StopTime {
        text: completed,
        seconds: seconds_from_rfc3339(completed),
    }
}

// formal: blocked — Borrow the runtime's answer to a Stop. | Runtime Wire response and provenance | Each text is borrowed and each number is copied unchanged. | stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
pub(crate) fn stop_reply<'a>(
    (provenance, response): (&'a MutationProvenance, &'a StopAgentResponse),
) -> StopReply<'a> {
    StopReply {
        effect: StopEffect {
            sandbox: &provenance.runtime.sandbox_id,
            workspace: provenance.workspace_id.as_deref(),
            origin_fence: provenance.originating_fence,
            authority_fence: response.authority_fence,
            effect: &response.receipt.rt_op_id,
            slot: response.receipt.slot.as_str(),
            live_processes: response.receipt.live_processes,
        },
        generation: provenance.runtime.generation,
        boot: &provenance.runtime.boot_id,
        home: &provenance.runtime.home_identity,
    }
}

// formal: blocked — Borrow the stored reservation. | Rust String borrow | Each text is borrowed and each number is copied unchanged. | stop_evidence::a_stopped_restart_proves_its_stop_once
fn reservation(stored: &RollbackReservation) -> rules::RollbackReservation<'_> {
    rules::RollbackReservation {
        operation: &stored.operation_id,
        origin: stored.originating_fence,
        write: stored.write_fence,
        authority: stored.authority_fence,
        effect: &stored.action_key,
    }
}

// formal: blocked — Borrow the Agent whose Stop is read. | Layer 2 Agent and Rust text trimming | Each text is borrowed and each number is copied unchanged. | stop_evidence::a_stopped_restart_proves_its_stop_once
fn stopped_agent(agent: &Agent) -> StoppedAgent<'_> {
    let conversation = agent.conversation.conversation_id.as_deref();
    StoppedAgent {
        agent: agent.id.as_str(),
        worktree: agent.worktree_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        status: agent.status,
        reason: agent.stop_reason.as_ref().map(|reason| reason.as_str()),
        requested: agent
            .requested_stop_reason
            .as_ref()
            .map(|reason| reason.as_str()),
        stopped_at: agent.stopped_at.as_deref(),
        revision: agent.revision,
        conversation,
        trimmed: conversation.map(str::trim),
        operation: agent.operation_lease().map(|lease| lease.op_id.as_str()),
        fence: agent.operation_fence(),
    }
}

// formal: blocked — Copy the proved values into the stored Stop. | Layer 2 Stop receipt | The names come from the Agent that the rule compared, all other values from the rule. | stop_evidence::a_stopped_restart_proves_its_stop_once
fn stop_receipt(agent: &Agent, proved: &StopEvidence<'_>) -> AgentStopReceipt {
    AgentStopReceipt {
        agent_id: agent.id.clone(),
        workspace_id: agent.workspace_id.clone(),
        runtime: AgentRuntimeLineage {
            sandbox_id: agent.sandbox_id.clone(),
            generation: proved.generation,
            boot_id: proved.boot.to_owned(),
            home_identity: proved.home.to_owned(),
        },
        operation_id: proved.operation.to_owned(),
        originating_fence: proved.fence,
        completed_at: proved.completed.to_owned(),
    }
}
