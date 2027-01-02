//! Exact fields and ordering for receipts observed after Agent control is claimed.

use super::control_receipts_rules::ControlReceiptField;
use crate::delete_publication::terminal_receipt::DeleteReceiptIdentity;
use cma_sandbox_domain::{
    admission::{classify_request, AdmissionDecision, AdmissionRequest, AdmissionState},
    status::{AgentStatus, SandboxStatus},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_claim_receipt_rules_spec.rs");

// Rule — Accept the original and historical control ID widths with the exact prefix and lowercase hex digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures control_operation_id_result(raw@, valid)))]
pub fn control_operation_id(raw: &[u8]) -> bool {
    if !(raw.len() == 36 || raw.len() == 68)
        || raw[0] != b'c'
        || raw[1] != b't'
        || raw[2] != b'l'
        || raw[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 4 <= index <= raw.len(), control_operation_prefix(raw@),
            forall |i: int| 4 <= i < index ==> crate::rules::lower_hex_digit(#[trigger] raw@[i]),
        decreases raw.len() - index,
    ))]
    while index < raw.len() {
        if !matches!(raw[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimedReceiptShape<'a> {
    pub schema: i64,
    pub expected_schema: i64,
    pub operation: &'a [u8],
    pub kind: ControlReceiptField,
    pub field: ControlReceiptField,
    pub source_status: AgentStatus,
    pub source_revision: u64,
    pub scheduled_revision: i64,
}

// Rule — Require the exact schema, request kind and numbered successor of an admissible stored request.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures claimed_receipt_shape_result(&receipt, valid)))]
pub fn claimed_receipt_shape(receipt: ClaimedReceiptShape<'_>) -> bool {
    let status = match receipt.kind {
        ControlReceiptField::Stop => receipt.source_status.is_live(),
        ControlReceiptField::Delete => {
            let state = AdmissionState {
                sandbox: SandboxStatus::Paused,
                in_flight_update_target: None,
                has_working_agent: false,
            };
            let request = AdmissionRequest::DeleteAgent(receipt.source_status);
            let decision = classify_request(state, request);
            let admitted = matches!(decision, AdmissionDecision::Admit | AdmissionDecision::Preempt);
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(cma_sandbox_domain::admission::admission_result(state, request, decision));
                assert(admitted == !(receipt.source_status is Deleting || receipt.source_status is Deleted)) by {
                    match receipt.source_status {
                        AgentStatus::Starting => {},
                        AgentStatus::Ready => {},
                        AgentStatus::Working => {},
                        AgentStatus::WaitingApproval => {},
                        AgentStatus::Paused => {},
                        AgentStatus::Stopping => {},
                        AgentStatus::Stopped => {},
                        AgentStatus::Restarting => {},
                        AgentStatus::Deleting => {},
                        AgentStatus::Failed => {},
                        AgentStatus::Deleted => {},
                    }
                }
            }
            admitted
        }
    };
    let successor = receipt.source_revision.checked_add(1);
    let successor_matches = matches!(successor, Some(revision) if revision <= i64::MAX as u64
        && revision as i64 == receipt.scheduled_revision);
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(successor_matches == (receipt.source_revision as int + 1 == receipt.scheduled_revision as int)) by {
            if let Some(revision) = successor {
                assert(revision as int == receipt.source_revision as int + 1);
                if revision <= i64::MAX as u64 {
                    assert((revision as i64) as int == revision as int);
                }
            } else {
                assert(receipt.source_revision == u64::MAX);
            }
        }
    }
    let kind_matches = matches!(
        (receipt.kind, receipt.field),
        (ControlReceiptField::Stop, ControlReceiptField::Stop)
            | (ControlReceiptField::Delete, ControlReceiptField::Delete)
    );
    receipt.schema == receipt.expected_schema
        && control_operation_id(receipt.operation)
        && successor_matches
        && kind_matches
        && status
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetainedControlWorkflow<'a> {
    Stop(&'a str),
    Delete(AgentStatus),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedControlReceipt<'a> {
    pub subject: DeleteReceiptIdentity<&'a str>,
    pub revision: i64,
    pub operation: &'a str,
    pub workflow: RetainedControlWorkflow<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlReceiptAgent<'a> {
    pub subject: DeleteReceiptIdentity<&'a str>,
    pub revision: u64,
    pub status: AgentStatus,
    pub requested_stop: Option<&'a str>,
    pub stop_reason: Option<&'a str>,
    pub stopped_at: bool,
    pub deleted_at: bool,
}

// Rule — Any present control receipt belongs to the exact Agent and must not name a future revision.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_control_lineage_result(receipt, agent, valid)))]
pub fn retained_control_lineage(
    receipt: Option<RetainedControlReceipt<'_>>,
    agent: ControlReceiptAgent<'_>,
) -> bool {
    let Some(receipt) = receipt else {
        return true;
    };
    let expected = agent.subject;
    receipt.subject.agent == expected.agent
        && receipt.subject.worktree == expected.worktree
        && receipt.subject.workspace == expected.workspace
        && receipt.subject.sandbox == expected.sandbox
        && receipt.subject.owner == expected.owner
        && receipt.revision >= 0
        && receipt.revision as u64 <= agent.revision
}

// Rule — A retained receipt must agree with its field and with the current Agent lifecycle.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    retained_control_workflow_result(field, receipt, agent, valid),
))]
pub fn retained_control_workflow(
    field: ControlReceiptField,
    receipt: Option<RetainedControlReceipt<'_>>,
    agent: ControlReceiptAgent<'_>,
) -> bool {
    let Some(receipt) = receipt else {
        return true;
    };
    match (field, receipt.workflow) {
        (ControlReceiptField::Stop, RetainedControlWorkflow::Stop(reason)) => {
            if matches!(agent.status, AgentStatus::Stopping) {
                matches!(agent.requested_stop, Some(requested) if requested == reason)
                    && agent.stop_reason.is_none()
                    && !agent.stopped_at
                    && !agent.deleted_at
            } else {
                matches!(
                    agent.status,
                    AgentStatus::Stopped | AgentStatus::Deleting | AgentStatus::Deleted
                ) && agent.requested_stop.is_none()
                    && matches!(agent.stop_reason, Some(stored) if stored == reason)
                    && agent.stopped_at
                    && agent.deleted_at == matches!(agent.status, AgentStatus::Deleted)
            }
        }
        (ControlReceiptField::Delete, RetainedControlWorkflow::Delete(source)) => {
            matches!(agent.status, AgentStatus::Deleting | AgentStatus::Deleted)
                && agent.requested_stop.is_none()
                && agent.deleted_at == matches!(agent.status, AgentStatus::Deleted)
                && !matches!(source, AgentStatus::Deleting | AgentStatus::Deleted)
        }
        _ => false,
    }
}

// Rule — When both receipts exist, Delete must follow Stop and name a distinct operation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_control_order_result(stop, delete, valid)))]
pub fn retained_control_order(
    stop: Option<RetainedControlReceipt<'_>>,
    delete: Option<RetainedControlReceipt<'_>>,
) -> bool {
    match (stop, delete) {
        (Some(stop), Some(delete)) => {
            delete.revision > stop.revision && delete.operation != stop.operation
        }
        _ => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedReceiptCheck {
    Lineage,
    Workflow,
    Order,
}

// Rule — Inspect the exact pair in its selected validation phase, with Stop preceding Delete.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    retained_control_pair_result(check, stop, delete, agent, valid),
))]
pub fn retained_control_pair(
    check: RetainedReceiptCheck,
    stop: Option<RetainedControlReceipt<'_>>,
    delete: Option<RetainedControlReceipt<'_>>,
    agent: ControlReceiptAgent<'_>,
) -> bool {
    match check {
        RetainedReceiptCheck::Lineage => {
            retained_control_lineage(stop, agent) && retained_control_lineage(delete, agent)
        }
        RetainedReceiptCheck::Workflow => {
            retained_control_workflow(ControlReceiptField::Stop, stop, agent)
                && retained_control_workflow(ControlReceiptField::Delete, delete, agent)
        }
        RetainedReceiptCheck::Order => retained_control_order(stop, delete),
    }
}
