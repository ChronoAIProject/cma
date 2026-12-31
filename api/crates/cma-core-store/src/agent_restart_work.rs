//! The stored work of an accepted Agent Restart: its acceptance, its recorded Open and its teardown request.
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    sandbox::{
        store::{
            AgentControlStoreError, AgentRestartAcceptance, AgentRestartSource,
            AgentRestartTeardown, AgentRestartWork, AgentRuntimeLineage, SandboxStoreError,
        },
        Agent, AgentEffect, AgentStopReason,
    },
    OperationClaim,
};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, RuntimeStatusRequest};
use mongodb::bson::{
    deserialize_from_bson, deserialize_from_document, doc, spec::BinarySubtype, Binary, Bson,
    Document,
};
use serde::{de::DeserializeOwned, Deserialize};
use sha2::{Digest, Sha256};

use crate::{
    agent_control_receipt::{subject, ControlOperation, ControlRequest},
    agent_restart_predecessor::{
        accepted, qualified_restart_source, restart_agent, rules::LaterRuntime,
        ACTIVE_RESTART_FIELD, FIELD as PREDECESSOR_FIELD,
    },
    DOCUMENT_SCHEMA_VERSION,
};

pub mod rules;
use rules::{
    open_authority, open_continues, open_recorded, restart_ledger, restart_running,
    teardown_present, teardown_requested, AuthorityStanding, LedgerEntry, ProcessEffect,
    RecordedOpen, TeardownRequest,
};

pub const DISPATCH_FIELD: &str = "control_restart_dispatch_v1";
pub const TEARDOWN_FIELD: &str = "control_restart_teardown_v1";
pub const HISTORICAL_RUNTIME: &str = "restart_runtime";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Witness {
    operation_id: String,
    request: ControlRequest,
    restart_operation_id: String,
    predecessor: Bson,
    revision: i64,
}

/// Read the work of a restarting Agent that nobody asked to stop.
// formal: core — Refuse the work of an Agent that does not restart or that has a stop request. | Layer 2 Agent | Borrow the status and the reason, then read the stored record. | agent_restart_work::rules::restart_running
pub fn read_work(row: &Document, agent: &Agent) -> Result<AgentRestartWork, SandboxStoreError> {
    if !restart_running(agent.status, requested(agent)) {
        return Err(SandboxStoreError::Conflict);
    }
    read_restart_record(row, agent)
}

/// Read the stored Restart and check that the work ledger of its Agent agrees.
// formal: core — Return the stored Restart only with a qualified source and a ledger that agrees. | BSON and Serde decoder, Runtime Wire digest | Decode the acceptance and the lease, qualify the source, decode the Open, then compare the ledger. | agent_restart_work::rules::restart_ledger
pub fn read_restart_record(
    row: &Document,
    agent: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    let invalid =
        || SandboxStoreError::Corrupt("stored restart and its Agent work disagree".into());
    let acceptance: AgentRestartAcceptance =
        field(row, ACTIVE_RESTART_FIELD).ok_or_else(invalid)?;
    let lease: ActiveOpLease = field(row, "op_lease").ok_or_else(invalid)?;
    let source: &AgentRestartSource =
        qualified_restart_source(row, agent, &lease, &acceptance).ok_or_else(invalid)?;
    let dispatched_open = row
        .get(DISPATCH_FIELD)
        .map(|value| decode_recorded_open(value, agent, Some(source.runtime())))
        .transpose()?;
    let open = dispatched_open
        .as_ref()
        .map(|open| recorded_open(agent, open));
    let debts: Vec<_> = agent.work.cleanup_debt.iter().map(debt).collect();
    let receipts: Vec<_> = agent.work.receipts.iter().map(receipt).collect();
    let agrees = restart_ledger(
        agent.id.as_str(),
        &accepted(&acceptance),
        open.as_ref(),
        &debts,
        &receipts,
        || {
            dispatched_open
                .as_ref()
                .is_some_and(AgentOpenRequest::has_valid_sha256)
        },
    );
    if !agrees {
        return Err(invalid());
    }
    Ok(AgentRestartWork {
        acceptance,
        lease,
        dispatched_open,
    })
}

/// Report whether an Open continues this Restart.
// formal: core — Compare the Open with the accepted Restart. | Runtime Wire incarnation parser and digest | Borrow both and compute the digest last. | agent_restart_work::rules::open_continues
pub fn valid_open(
    agent: &Agent,
    acceptance: &AgentRestartAcceptance,
    open: &AgentOpenRequest,
) -> bool {
    open_continues(
        agent.id.as_str(),
        &accepted(acceptance),
        &recorded_open(agent, open),
        || open.has_valid_sha256(),
    )
}

/// Read a recorded Open. An older record also names the runtime for which it was accepted.
// formal: core — Return the recorded Open only for this Agent and, in an older record, for the retained runtime. | BSON and Serde decoder, Runtime Wire digest | An unreadable record is corrupt; another runtime is a conflict before the Open is decoded. | agent_restart_work::rules::open_authority
pub fn decode_recorded_open(
    value: &Bson,
    agent: &Agent,
    retained: Option<&AgentRuntimeLineage>,
) -> Result<AgentOpenRequest, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("stored Agent restart Open is invalid".into());
    let mut document = value.as_document().ok_or_else(invalid)?.clone();
    if let Some(authority) = document.remove(HISTORICAL_RUNTIME) {
        let authority = authority.as_document().ok_or_else(invalid)?;
        let status = historical_runtime(authority);
        let runtime = status.as_ref().map(|(runtime, boot)| LaterRuntime {
            sandbox: &runtime.sandbox_id,
            generation: runtime.generation,
            home: &runtime.home_identity,
            boot,
        });
        let retained = retained.map(retained_runtime);
        match open_authority(
            authority.len(),
            runtime.as_ref(),
            agent.sandbox_id.as_str(),
            retained.as_ref(),
        ) {
            AuthorityStanding::Invalid => return Err(invalid()),
            AuthorityStanding::Stale => return Err(SandboxStoreError::Conflict),
            AuthorityStanding::Current => {}
        }
    }
    let open: AgentOpenRequest = deserialize_from_document(document).map_err(|_| invalid())?;
    if !open_recorded(open.options.slot.as_str(), agent.id.as_str(), || {
        open.has_valid_sha256()
    }) {
        return Err(invalid());
    }
    Ok(open)
}

/// Read the stored request that ends an unfinished Restart, with the operation that it names.
// formal: core — Return the teardown only when it belongs to this Restart and to its consumed Stop. | BSON and Serde decoder | Decode the request, read the Restart, then compare both; the operation ID is checked last. | agent_restart_work::rules::teardown_requested
pub fn read_teardown(
    row: &Document,
    agent: &Agent,
) -> Result<(AgentRestartTeardown, ControlOperation), SandboxStoreError> {
    let corrupt =
        || SandboxStoreError::Corrupt("stored Agent restart teardown is inconsistent".into());
    let stored = teardown_present(agent.status, row.get(TEARDOWN_FIELD))
        .ok_or(SandboxStoreError::Conflict)?;
    let witness: Witness =
        deserialize_from_document(stored.as_document().ok_or_else(corrupt)?.clone())
            .map_err(|_| corrupt())?;
    let work = read_restart_record(row, agent)?;
    let open = work.dispatched_open.ok_or_else(corrupt)?;
    if !teardown_requested(
        &teardown_request(&witness),
        &restart_agent(agent).subject,
        agent.revision,
        requested(agent),
        &accepted(&work.acceptance),
        || row.get(PREDECESSOR_FIELD) == Some(&witness.predecessor),
    ) {
        return Err(corrupt());
    }
    let operation =
        ControlOperation::restore(witness.request, witness.operation_id).map_err(|_| corrupt())?;
    Ok((
        AgentRestartTeardown {
            operation_id: operation.id().into(),
            acceptance: work.acceptance,
            lease: work.lease,
            open,
        },
        operation,
    ))
}

/// The key under which one Restart request is stored.
// formal: blocked — Build the key of a Restart receipt. | BSON document builder | The three fields of the claim are copied in their stored order. | restart_work::a_restart_receipt_is_found_by_its_claim
pub fn receipt_key(claim: &OperationClaim) -> Document {
    doc! {
        "subject": claim.subject().as_str(),
        "operation": claim.operation(),
        "key": claim.key(),
    }
}

/// The operation ID that a Restart request always gets again.
// formal: blocked — Derive the operation ID of a Restart request. | SHA-256 and Rust formatting | The domain text and each length-prefixed field are hashed in the stored order. | restart_work::a_restart_receipt_is_found_by_its_claim
pub fn restart_operation_id(claim: &OperationClaim) -> String {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent.restart.operation.v1\0");
    for value in [claim.subject().as_str(), claim.operation(), claim.key()] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    format!("arst_{:x}", hash.finalize())
}

/// Encode an accepted Restart under its claim.
// formal: blocked — Encode the receipt of an accepted Restart. | Serde JSON encoder and BSON binary | The fingerprint and the outcome are stored as generic binaries; an encoder error is corrupt. | restart_work::a_restart_receipt_is_found_by_its_claim
pub fn encode_acceptance(
    claim: &OperationClaim,
    acceptance: &AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    let outcome = serde_json::to_vec(acceptance).map_err(|_| {
        AgentControlStoreError::Corrupt("stored Agent restart acceptance is invalid".into())
    })?;
    Ok(doc! {
        "_id": receipt_key(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "fingerprint": generic_binary(claim.fingerprint().to_vec()),
        "outcome": generic_binary(outcome),
    })
}

// formal: blocked — Store bytes as a generic binary. | BSON binary | The bytes are moved unchanged. | restart_work::a_restart_receipt_is_found_by_its_claim
fn generic_binary(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}

// formal: blocked — Decode one field of the row, or nothing. | BSON and Serde decoder | An absent field and an unreadable one both give nothing. | restart_work::a_recorded_open_is_the_only_unresolved_effect
fn field<T: DeserializeOwned>(row: &Document, name: &str) -> Option<T> {
    row.get(name)
        .cloned()
        .and_then(|value| deserialize_from_bson(value).ok())
}

// formal: blocked — Decode the runtime that an older record names. | BSON and Serde decoder, Runtime Wire identity check | A missing field, an unreadable one and a runtime that its own check refuses all give nothing. | restart_work::numbered_open_keeps_its_original_identity_after_the_receiver_cutover
fn historical_runtime(authority: &Document) -> Option<(RuntimeStatusRequest, String)> {
    let boot = authority.get_str("boot_id").ok()?.to_owned();
    let runtime: RuntimeStatusRequest =
        deserialize_from_document(authority.get_document("runtime").ok()?.clone()).ok()?;
    runtime.validate().ok()?;
    Some((runtime, boot))
}

// formal: blocked — Borrow the retained runtime. | Layer 2 runtime lineage | Each text is borrowed and the generation is copied. | restart_work::numbered_open_keeps_its_original_identity_after_the_receiver_cutover
fn retained_runtime(retained: &AgentRuntimeLineage) -> LaterRuntime<'_> {
    LaterRuntime {
        sandbox: retained.sandbox_id.as_str(),
        generation: retained.generation,
        home: &retained.home_identity,
        boot: &retained.boot_id,
    }
}

// formal: blocked — Borrow a recorded Open and read the incarnation of its operation ID. | Runtime Wire Open request and incarnation parser | Each text is borrowed; an ID of another Agent has no incarnation. | restart_work::a_recorded_open_is_the_only_unresolved_effect
fn recorded_open<'a>(agent: &Agent, open: &'a AgentOpenRequest) -> RecordedOpen<'a> {
    RecordedOpen {
        slot: open.options.slot.as_str(),
        operation: &open.operation_id,
        digest: &open.request_sha256,
        incarnation: AgentProcessAction::Open.incarnation(agent.id.as_str(), &open.operation_id),
        resume: open.resume_conversation.as_deref(),
    }
}

// formal: blocked — Name the process effect of one ledger entry. | Layer 2 effect enum | Every effect has its own arm, so a new one does not compile without a choice. | restart_work::a_recorded_open_is_the_only_unresolved_effect
fn process_effect(effect: AgentEffect) -> ProcessEffect {
    match effect {
        AgentEffect::OpenConversation => ProcessEffect::Open,
        AgentEffect::CloseProcess => ProcessEffect::Close,
        AgentEffect::AddWorktree
        | AgentEffect::MaterializeHome
        | AgentEffect::RemoveHome
        | AgentEffect::RemoveWorktree => ProcessEffect::Other,
    }
}

// formal: blocked — Borrow one unresolved effect. | Layer 2 cleanup debt | Each text is borrowed and the effect is named. | restart_work::a_recorded_open_is_the_only_unresolved_effect
fn debt(debt: &layer2_core::sandbox::AgentCleanupDebt) -> LedgerEntry<'_> {
    LedgerEntry {
        effect: process_effect(debt.effect),
        operation: &debt.operation_id,
        digest: &debt.request_sha256,
    }
}

// formal: blocked — Borrow one receipt of the ledger. | Layer 2 work receipt | Each text is borrowed and the effect is named. | restart_work::a_recorded_open_is_the_only_unresolved_effect
fn receipt(receipt: &layer2_core::sandbox::AgentWorkReceipt) -> LedgerEntry<'_> {
    LedgerEntry {
        effect: process_effect(receipt.effect),
        operation: &receipt.operation_id,
        digest: &receipt.request_sha256,
    }
}

// formal: blocked — Borrow the requested stop reason by its fixed name. | Layer 2 stop reason | An absent reason stays absent. | restart_work::a_teardown_belongs_to_its_restart
fn requested(agent: &Agent) -> Option<&'static str> {
    agent
        .requested_stop_reason
        .as_ref()
        .map(AgentStopReason::as_str)
}

// formal: blocked — Borrow a stored teardown request. A Delete always stops for the owner. | Layer 2 control request | Each text is borrowed and each number is copied unchanged. | restart_work::a_teardown_belongs_to_its_restart
fn teardown_request(witness: &Witness) -> TeardownRequest<'_> {
    let target = witness.request.target();
    let reason = match &witness.request {
        ControlRequest::Stop(request) => &request.reason,
        ControlRequest::Delete(_) => &AgentStopReason::Owner,
    };
    TeardownRequest {
        subject: subject(target),
        status: target.expected_status,
        expected: target.expected_revision,
        revision: witness.revision,
        reason: reason.as_str(),
        restart: &witness.restart_operation_id,
    }
}
