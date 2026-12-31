//! The record of the Stop that an Agent Restart consumed, apart from current control work.
use cma_kit_mongo::record_bson;
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    sandbox::{
        store::{
            AgentControlStoreError, AgentRestartAcceptance, AgentRestartSource, AgentStopReceipt,
        },
        Agent,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::{AgentCloseRequest, AgentProcessAction, AgentSlot};
use mongodb::bson::{deserialize_from_bson, doc, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::agent_control_receipt::{
    self as control_receipt, corrupt, subject, validate_receipt, ControlKind, ControlReceipt,
    StoredControlReceipts,
};

pub mod rules;
use rules::{
    consumed_operation, record_admitted, record_matches, record_standing, restart_source,
    stop_consumed, AcceptedRestart, ConsumedStop, LaterRuntime, RecordStanding, RestartAgent,
    RestartOrigin, RestartRecord, StopEvidence,
};

pub const FIELD: &str = "control_restart_predecessor_v1";
pub const ACTIVE_RESTART_FIELD: &str = "control_restart_active_v1";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RestartPredecessor {
    restart_revision: i64,
    conversation_id: String,
    provision_generation: u64,
    closed_incarnation: u64,
    restart_incarnation: u64,
    // Existing records carry the numbered Close and its request digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    close_operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    close_request_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop_evidence: Option<AgentStopReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped_at: Option<String>,
    // Keep the original owner command when the Stop had a control receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop: Option<ControlReceipt>,
}

/// Record the consumed Stop beside the accepted Restart.
// formal: core — Encode the Stop that an accepted Restart consumed. | BSON encoder and timestamp decoder | Borrow the accepted Restart and both receipts, then encode the numbers that the rule returns. | agent_restart_predecessor::rules::record_admitted
pub fn predecessor_fields(
    stopped_at: Option<&str>,
    receipts: &StoredControlReceipts,
    acceptance: &AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    let (stop, delete) = (&receipts.stop, &receipts.delete);
    let admitted = record_admitted(
        &accepted(acceptance),
        stop.as_ref().map(consumed_stop).as_ref(),
        delete.as_ref().map(consumed_stop).as_ref(),
        stopped_at.and_then(seconds_from_rfc3339),
    );
    let (Some((restart_revision, closed_incarnation)), Some(source)) =
        (admitted, &acceptance.source)
    else {
        return Err(AgentControlStoreError::Conflict);
    };
    let predecessor = RestartPredecessor {
        restart_revision,
        conversation_id: source.conversation_id.clone(),
        provision_generation: source.stop.runtime.generation,
        closed_incarnation,
        restart_incarnation: acceptance.next_incarnation,
        close_operation_id: None,
        close_request_sha256: None,
        stop_evidence: Some(source.stop.clone()),
        stopped_at: stopped_at.map(str::to_owned),
        stop: stop.clone(),
    };
    Ok(doc! {
        (FIELD): record_bson(&predecessor).map_err(AgentControlStoreError::Corrupt)?,
    })
}

// formal: core — Report whether the stored record belongs to this accepted Restart. | BSON and Serde decoder | An absent or unreadable record belongs to none. | agent_restart_predecessor::rules::record_matches
pub fn matches_acceptance(row: &Document, acceptance: &AgentRestartAcceptance) -> bool {
    decoded::<RestartPredecessor>(row, FIELD)
        .is_some_and(|stored| record_matches(&restart_record(&stored), &accepted(acceptance)))
}

/// Keep the source of a Restart only while it runs for this Agent and its record stands.
// formal: core — Name the source of the running Restart. | Layer 2 Agent and operation lease | Borrow the Agent, observe the lease and read the stored record last. | agent_restart_predecessor::rules::restart_source
pub fn qualified_restart_source<'a>(
    row: &Document,
    agent: &Agent,
    lease: &ActiveOpLease,
    acceptance: &'a AgentRestartAcceptance,
) -> Option<&'a AgentRestartSource> {
    let source = acceptance.source.as_ref()?;
    restart_source(
        &restart_agent(agent),
        &lease.observe(),
        &accepted(acceptance),
        source,
        || matches_acceptance(row, acceptance),
    )
}

/// Read both control receipts of an Agent and check the Stop that a Restart consumed.
// formal: core — Accept only receipts of this Agent that agree with its workflow and stand in order. | BSON decoder | Decode both receipts, check the consumed Stop, then compare them with the Agent. | agent_control_receipt::rules::receipts_ordered
pub fn read_control_receipts(
    row: &Document,
    agent: &Agent,
) -> Result<StoredControlReceipts, AgentControlStoreError> {
    control_receipt::read_control_receipts(row, agent, |stop, delete| {
        validate_predecessor(row, agent, stop, delete)
    })
}

/// Refuse a stored record that no accepted Restart of this Agent could have left.
// formal: core — Check the stored record against the Agent and its later controls. | BSON decoder and SHA-256 of the close request | Decode the record, check its receipt first, then the consumed operation and the present Restart. | agent_restart_predecessor::rules::record_standing
pub fn validate_predecessor(
    row: &Document,
    agent: &Agent,
    stop: Option<&ControlReceipt>,
    delete: Option<&ControlReceipt>,
) -> Result<(), AgentControlStoreError> {
    let Some(value) = row.get(FIELD) else {
        return Ok(());
    };
    let invalid = || corrupt("stored Agent restart predecessor is inconsistent");
    let stored: RestartPredecessor = deserialize_from_bson(value.clone()).map_err(|_| invalid())?;
    let record = restart_record(&stored);
    let present = restart_agent(agent);
    u64::try_from(stored.restart_revision).map_err(|_| invalid())?;
    if let (Some(receipt), Some(consumed)) = (&stored.stop, &record.stop) {
        validate_receipt(receipt, FIELD, ControlKind::Stop)?;
        if !stop_consumed(consumed, &present, record.revision) {
            return Err(invalid());
        }
    }
    let close = numbered_close(&stored, agent);
    let close = close
        .as_ref()
        .map(|close| (close.operation_id.as_str(), close.request_sha256.as_str()));
    let operation = consumed_operation(&record, &present.subject, close).ok_or_else(invalid)?;
    match record_standing(
        &record,
        &present,
        operation,
        stop.map(ControlReceipt::position),
        delete.map(ControlReceipt::position),
    ) {
        RecordStanding::Refused => Err(invalid()),
        RecordStanding::Consistent => Ok(()),
        RecordStanding::Present => {
            let acceptance = decoded(row, ACTIVE_RESTART_FIELD).ok_or_else(invalid)?;
            let lease = decoded(row, "op_lease").ok_or_else(invalid)?;
            qualified_restart_source(row, agent, &lease, &acceptance)
                .map(|_| ())
                .ok_or_else(invalid)
        }
    }
}

// formal: blocked — Build the numbered close that an older record must name. | Runtime Wire request and SHA-256 | Only a record without evidence needs it; the Agent and the closed incarnation are passed unchanged. | restart_predecessor::an_older_record_names_its_exact_close
fn numbered_close(stored: &RestartPredecessor, agent: &Agent) -> Option<AgentCloseRequest> {
    stored.stop_evidence.is_none().then(|| {
        AgentCloseRequest::new(
            AgentProcessAction::Close.operation_id(agent.id.as_str(), stored.closed_incarnation),
            AgentSlot::new(agent.id.as_str()),
        )
    })
}

// formal: blocked — Decode one field of a row, or nothing. | BSON and Serde decoder | An absent field and an unreadable one both give nothing. | restart_predecessor::scoped_restart_source_requires_the_admitted_stop_and_restart_authority
fn decoded<T: DeserializeOwned>(row: &Document, field: &str) -> Option<T> {
    row.get(field)
        .cloned()
        .and_then(|value| deserialize_from_bson(value).ok())
}

// formal: blocked — Borrow what the runtime confirmed about one Stop. | Layer 2 Stop receipt and timestamp decoder | Each text is borrowed, each number is copied and the time is also read in seconds. | restart_predecessor::restart_predecessor_matches_the_exact_typed_stop
pub(crate) fn evidence(stop: &AgentStopReceipt) -> StopEvidence<'_> {
    StopEvidence {
        agent: stop.agent_id.as_str(),
        workspace: stop.workspace_id.as_str(),
        sandbox: stop.runtime.sandbox_id.as_str(),
        generation: stop.runtime.generation,
        home: &stop.runtime.home_identity,
        boot: &stop.runtime.boot_id,
        operation: &stop.operation_id,
        fence: stop.originating_fence,
        completed: &stop.completed_at,
        completed_at: seconds_from_rfc3339(&stop.completed_at),
    }
}

// formal: blocked — Borrow one accepted Restart. | Layer 2 Restart acceptance, timestamp decoder and Rust text trimming | Each text is borrowed and each number is copied unchanged. | restart_predecessor::scoped_restart_source_requires_the_admitted_stop_and_restart_authority
pub(crate) fn accepted(acceptance: &AgentRestartAcceptance) -> AcceptedRestart<'_> {
    AcceptedRestart {
        operation: &acceptance.operation_id,
        agent: acceptance.agent_id.as_str(),
        worktree: acceptance.worktree_id.as_str(),
        revision: acceptance.revision,
        incarnation: acceptance.next_incarnation,
        stop_operation: &acceptance.predecessor_stop_operation,
        accepted_at: seconds_from_rfc3339(&acceptance.accepted_at),
        origin: acceptance.source.as_ref().map(|source| RestartOrigin {
            conversation: &source.conversation_id,
            trimmed: source.conversation_id.trim(),
            evidence: evidence(&source.stop),
            runtime: source
                .qualified_runtime
                .as_ref()
                .map(|runtime| LaterRuntime {
                    sandbox: runtime.sandbox_id.as_str(),
                    generation: runtime.generation,
                    home: &runtime.home_identity,
                    boot: &runtime.boot_id,
                }),
        }),
    }
}

// formal: blocked — Borrow the control receipt of a consumed Stop. | Layer 2 control request and timestamp decoder | The reason is borrowed by its fixed name; a Delete has none. | restart_predecessor::a_record_keeps_only_the_owner_stop_it_consumed
fn consumed_stop(receipt: &ControlReceipt) -> ConsumedStop<'_> {
    let (reason, requested) = match &receipt.request {
        control_receipt::ControlRequest::Stop(request) => {
            (Some(request.reason.as_str()), &request.requested_at)
        }
        control_receipt::ControlRequest::Delete(request) => (None, &request.requested_at),
    };
    ConsumedStop {
        operation: &receipt.operation_id,
        reason,
        subject: subject(receipt.request.target()),
        requested_at: seconds_from_rfc3339(requested),
        revision: receipt.scheduled_revision,
    }
}

// formal: blocked — Borrow the compared fields of a stored record. | Rust String borrow, timestamp decoder and text trimming | Each text is borrowed and each number is copied unchanged. | restart_predecessor::an_older_record_names_its_exact_close
fn restart_record(stored: &RestartPredecessor) -> RestartRecord<'_> {
    RestartRecord {
        revision: stored.restart_revision,
        conversation: &stored.conversation_id,
        trimmed: stored.conversation_id.trim(),
        generation: stored.provision_generation,
        closed: stored.closed_incarnation,
        restarted: stored.restart_incarnation,
        close: (
            stored.close_operation_id.as_deref(),
            stored.close_request_sha256.as_deref(),
        ),
        evidence: stored.stop_evidence.as_ref().map(evidence),
        stopped_at: stored.stopped_at.as_deref().and_then(seconds_from_rfc3339),
        stop: stored.stop.as_ref().map(consumed_stop),
    }
}

// formal: blocked — Borrow the present Agent. | Layer 2 Agent | Each text is borrowed and each number is copied unchanged. | restart_predecessor::scoped_restart_source_requires_the_admitted_stop_and_restart_authority
pub(crate) fn restart_agent(agent: &Agent) -> RestartAgent<'_> {
    RestartAgent {
        subject: crate::agent_control_receipt::rules::ControlSubject {
            agent: agent.id.as_str(),
            worktree: agent.worktree_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
        },
        status: agent.status,
        revision: agent.revision,
        conversation: agent.conversation.conversation_id.as_deref(),
        incarnation: agent.conversation.runtime_generation,
    }
}
