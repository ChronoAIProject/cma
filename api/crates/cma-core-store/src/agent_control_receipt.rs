//! Durable identity and stored receipt of one Agent Stop or Delete.
use crate::DOCUMENT_SCHEMA_VERSION;
use cma_kit_mongo::{record_bson, signed};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::{
        store::{AgentControlStoreError, AgentControlTarget, AgentDeleteRequest, AgentStopRequest},
        Agent, Sandbox, TypedFailure,
    },
};
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

pub mod rules;
pub use rules::ControlKind;
use rules::{
    control_id_valid, delete_continues, owner_action, receipt_consistent, receipt_field,
    receipt_replayed, receipt_subject_matches, receipts_ordered, stop_continues,
    stop_outcome_unchanged, teardown_target, ControlSubject, ReceiptFacts, StopOutcome,
    WorkflowState,
};

pub const STOP_RECEIPT_FIELD: &str = "control_stop_receipt";
pub const DELETE_RECEIPT_FIELD: &str = "control_delete_receipt";

pub type ControlRequest = rules::ControlRequest<AgentStopRequest, AgentDeleteRequest>;

impl rules::ControlRequest<AgentStopRequest, AgentDeleteRequest> {
    // formal: core — Borrow the target of the stored request. | Layer 2 control request | Both requests carry the same target type. | agent_control_receipt::rules::ControlRequest::either
    pub fn target(&self) -> &AgentControlTarget {
        self.either(|stop| &stop.target, |delete| &delete.target).1
    }

    // formal: core — Only a Stop can repeat the Stop of a retiring Sandbox. | Layer 2 control request | Layer 2 compares the Agent, its lease and the Sandbox. | agent_control_receipt::rules::ControlRequest::either
    pub fn replays_retirement_stop(&self, agent: &Agent, sandbox: &Sandbox) -> bool {
        self.either(
            |stop| stop.replays_retirement_stop(agent, sandbox),
            |_| false,
        )
        .1
    }

    // formal: core — Report whether the Agent is still in the workflow of this request. | Layer 2 Agent | Borrow the state and the recorded outcome of both Agents. Also decided by rules::stop_continues, rules::delete_continues and rules::stop_outcome_unchanged. | agent_control_receipt::rules::ControlRequest::either
    pub fn durable_replay(&self, current: &Agent, scheduled: &Agent) -> bool {
        let state = workflow_state(current);
        self.either(
            |stop| stop_continues(&state, stop.reason.as_str()),
            |delete| {
                delete_continues(&state, delete.target.expected_status)
                    && stop_outcome_unchanged(
                        stop_outcome(current),
                        stop_outcome(scheduled),
                        |left, right| left == right,
                    )
            },
        )
        .1
    }
}

#[derive(Clone)]
pub struct ControlOperation {
    pub request: ControlRequest,
    operation_id: String,
}

impl ControlOperation {
    // formal: core — Derive the operation ID from the owner, the action and the exact Agent revision. | Layer 2 operation keys | Hash the original scope; the ID keeps the first 32 hexadecimal digits. | agent_control_receipt::rules::owner_action
    pub fn for_owner_request(request: ControlRequest) -> Result<Self, AgentControlStoreError> {
        let target = request.target();
        let action = owner_action(
            request
                .either(|stop| Some(stop.reason.as_str()), |_| None)
                .1,
        );
        let key = DeterministicKeyTree::ingress_scope_key(
            target.owner.as_str(),
            &action,
            &format!("{}:{}", target.agent_id, target.expected_revision),
        );
        // Keep the receipt's existing 128-bit hexadecimal ID format.
        Self::restore(request, format!("ctl_{}", &key[..32]))
    }

    // formal: core — Restore an operation only under a valid stored ID. | Rust String | Borrow the bytes of the ID. | agent_control_receipt::rules::control_id_valid
    pub fn restore(
        request: ControlRequest,
        operation_id: String,
    ) -> Result<Self, AgentControlStoreError> {
        if !control_id_valid(operation_id.as_bytes()) {
            return Err(corrupt("stored Agent control operation ID is invalid"));
        }
        Ok(Self {
            request,
            operation_id,
        })
    }

    // formal: blocked — Borrow the operation ID. | Rust String borrow | The stored text is borrowed unchanged. | control_receipt::an_operation_keeps_its_exact_id
    pub fn id(&self) -> &str {
        &self.operation_id
    }

    // formal: blocked — Write the receipt at the revision of the scheduled Agent. | Kit integer conversion | A revision above the signed range is a conflict. | control_receipt::a_stored_receipt_keeps_its_exact_form
    pub fn receipt_update(&self, scheduled: &Agent) -> Result<Document, AgentControlStoreError> {
        let scheduled_revision = signed(scheduled.revision, "scheduled revision")
            .map_err(|_| AgentControlStoreError::Conflict)?;
        self.receipt_at(scheduled_revision)
    }

    // formal: core — Encode the receipt under the field of its kind. | BSON and Serde encoder | Clone the request and the ID into the versioned record. | agent_control_receipt::rules::receipt_field
    pub fn receipt_at(&self, scheduled_revision: i64) -> Result<Document, AgentControlStoreError> {
        let receipt = ControlReceipt {
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            operation_id: self.operation_id.clone(),
            scheduled_revision,
            request: self.request.clone(),
        };
        let receipt = record_bson(&receipt).map_err(AgentControlStoreError::Corrupt)?;
        let mut update = Document::new();
        update.insert(receipt_field(self.request.kind()), receipt);
        Ok(update)
    }

    // formal: core — Expect the stopped Agent after a restart teardown. | Layer 2 control request | Clone the operation and write the selected status and revision. | agent_control_receipt::rules::teardown_target
    pub fn delete_after_restart_teardown(&self, revision: u64) -> Self {
        let expected = self.request.target();
        let (status, revision) = teardown_target(
            self.request.kind(),
            (expected.expected_status, expected.expected_revision),
            revision,
        );
        let mut operation = self.clone();
        let target = match &mut operation.request {
            rules::ControlRequest::Stop(stop) => &mut stop.target,
            rules::ControlRequest::Delete(delete) => &mut delete.target,
        };
        target.expected_status = status;
        target.expected_revision = revision;
        operation
    }

    // formal: core — Report whether the stored receipt of this kind records this operation. | Layer 2 control request | Borrow the receipt of the same kind and compare the derived request equality. | agent_control_receipt::rules::receipt_replayed
    pub fn was_recorded(&self, receipts: &StoredControlReceipts, scheduled: &Agent) -> bool {
        let receipt = self
            .request
            .either(|_| receipts.stop.as_ref(), |_| receipts.delete.as_ref())
            .1;
        receipt_replayed(
            receipt.map(|receipt| {
                (
                    receipt.operation_id.as_str(),
                    receipt.scheduled_revision,
                    &receipt.request,
                )
            }),
            (&self.operation_id, scheduled.revision, &self.request),
            |stored, given| stored == given,
        )
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlReceipt {
    document_schema_version: i64,
    pub operation_id: String,
    pub scheduled_revision: i64,
    pub request: ControlRequest,
}

pub struct StoredControlReceipts {
    pub stop: Option<ControlReceipt>,
    pub delete: Option<ControlReceipt>,
}

/// Read both receipts. The caller checks a restart that consumed an earlier Stop
/// after both are decoded and before they are compared with the Agent.
// formal: core — Accept only receipts of this Agent that agree with its workflow and stand in order. | BSON decoder and the restart check of the caller | Decode Stop before Delete, ask the caller, then compare lineage, workflow and order. | agent_control_receipt::rules::receipts_ordered
pub fn read_control_receipts(
    document: &Document,
    agent: &Agent,
    restart: impl FnOnce(
        Option<&ControlReceipt>,
        Option<&ControlReceipt>,
    ) -> Result<(), AgentControlStoreError>,
) -> Result<StoredControlReceipts, AgentControlStoreError> {
    let stop = read_receipt(document, ControlKind::Stop)?;
    let delete = read_receipt(document, ControlKind::Delete)?;
    restart(stop.as_ref(), delete.as_ref())?;
    if stop
        .iter()
        .chain(&delete)
        .any(|receipt| !receipt_belongs_to_agent(receipt, agent))
    {
        return Err(corrupt(
            "stored agent control receipt does not match its agent",
        ));
    }
    let state = workflow_state(agent);
    let continues = |receipt: &ControlReceipt| {
        receipt
            .request
            .either(
                |stop| stop_continues(&state, stop.reason.as_str()),
                |delete| delete_continues(&state, delete.target.expected_status),
            )
            .1
    };
    if !stop.iter().chain(&delete).all(continues) {
        return Err(corrupt(
            "stored agent control receipt disagrees with the current workflow",
        ));
    }
    if !receipts_ordered(
        stop.as_ref().map(ControlReceipt::position),
        delete.as_ref().map(ControlReceipt::position),
    ) {
        return Err(corrupt("stored agent control receipts are out of order"));
    }
    Ok(StoredControlReceipts { stop, delete })
}

impl ControlReceipt {
    // formal: blocked — Borrow the revision and the operation ID. | Rust String borrow | The number is copied and the text is borrowed. | control_receipt::a_delete_follows_its_stop
    pub(crate) fn position(&self) -> (i64, &str) {
        (self.scheduled_revision, &self.operation_id)
    }
}

// formal: core — Report whether the receipt names this Agent at its revision or an earlier one. | Layer 2 Agent | Borrow both lineages. | agent_control_receipt::rules::receipt_subject_matches
pub fn receipt_belongs_to_agent(receipt: &ControlReceipt, agent: &Agent) -> bool {
    receipt_subject_matches(
        &subject(receipt.request.target()),
        &ControlSubject {
            agent: agent.id.as_str(),
            worktree: agent.worktree_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
        },
        receipt.scheduled_revision,
        agent.revision,
    )
}

// formal: core — Decode the receipt of one kind, or nothing when the row has none. | BSON and Serde decoder | Decode the typed record under the field of the kind. | agent_control_receipt::rules::receipt_field
fn read_receipt(
    document: &Document,
    kind: ControlKind,
) -> Result<Option<ControlReceipt>, AgentControlStoreError> {
    let field = receipt_field(kind);
    let Some(value) = document.get(field) else {
        return Ok(None);
    };
    let receipt: ControlReceipt = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| corrupt(&format!("stored {field} is invalid: {error}")))?;
    validate_receipt(&receipt, field, kind)?;
    Ok(Some(receipt))
}

// formal: core — Refuse a receipt that the admission of this kind could not have written. | Layer 2 control request | Borrow the stored ID and copy the target state. | agent_control_receipt::rules::receipt_consistent
pub fn validate_receipt(
    receipt: &ControlReceipt,
    field: &str,
    kind: ControlKind,
) -> Result<(), AgentControlStoreError> {
    let target = receipt.request.target();
    let facts = ReceiptFacts {
        version: receipt.document_schema_version,
        operation: receipt.operation_id.as_bytes(),
        scheduled: receipt.scheduled_revision,
        kind: receipt.request.kind(),
        expected_status: target.expected_status,
        expected_revision: target.expected_revision,
    };
    if !receipt_consistent(&facts, kind) {
        return Err(corrupt(&format!("stored {field} is inconsistent")));
    }
    Ok(())
}

// formal: blocked — Borrow the lineage of one control target. | Layer 2 control target | Each text is borrowed unchanged. | control_receipt::a_receipt_belongs_to_one_agent
pub(crate) fn subject(target: &AgentControlTarget) -> ControlSubject<'_> {
    ControlSubject {
        agent: target.agent_id.as_str(),
        worktree: target.worktree_id.as_str(),
        workspace: target.workspace_id.as_str(),
        sandbox: target.sandbox_id.as_str(),
        owner: target.owner.as_str(),
    }
}

// formal: blocked — Borrow the state that shows how far a request has come. | Layer 2 Agent | Each reason is borrowed by its fixed name and both times are borrowed unchanged. | control_receipt::a_receipt_follows_the_workflow_of_its_agent
fn workflow_state(agent: &Agent) -> WorkflowState<'_> {
    WorkflowState {
        status: agent.status,
        requested: agent
            .requested_stop_reason
            .as_ref()
            .map(|reason| reason.as_str()),
        reason: agent.stop_reason.as_ref().map(|reason| reason.as_str()),
        stopped_at: agent.stopped_at.as_deref(),
        deleted_at: agent.deleted_at.as_deref(),
    }
}

// formal: blocked — Borrow the recorded outcome of an earlier Stop. | Layer 2 Agent | The three stored values are borrowed unchanged. | control_receipt::a_repeated_delete_keeps_the_stop_outcome
fn stop_outcome(agent: &Agent) -> StopOutcome<'_, TypedFailure> {
    StopOutcome {
        reason: agent.stop_reason.as_ref().map(|reason| reason.as_str()),
        stopped_at: agent.stopped_at.as_deref(),
        failure: agent.failure.as_ref(),
    }
}

// formal: blocked — Construct the corruption error with its text. | Rust String conversion | The text is copied into the shared error. | control_receipt::a_stored_receipt_keeps_its_exact_form
pub fn corrupt(detail: &str) -> AgentControlStoreError {
    AgentControlStoreError::Corrupt(detail.into())
}
