use cma_core_store::delete_publication::terminal_receipt::DeleteReceiptIdentity;
use cma_core_store::operation_rules::control_claim_receipt_rules::*;
use cma_core_store::operation_rules::control_receipts_rules::ControlReceiptField::{Delete, Stop};
use cma_sandbox_domain::status::AgentStatus;

const ID: &[u8] = b"ctl_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SUBJECT: DeleteReceiptIdentity<&str> = DeleteReceiptIdentity {
    agent: "agent",
    owner: "owner",
    sandbox: "sandbox",
    workspace: "workspace",
    worktree: "tree",
};
const AGENT: ControlReceiptAgent = ControlReceiptAgent {
    subject: SUBJECT,
    revision: 11,
    status: AgentStatus::Deleting,
    requested_stop: None,
    stop_reason: Some("owner"),
    stopped_at: true,
    deleted_at: false,
};
const STOP_ROW: RetainedControlReceipt = RetainedControlReceipt {
    subject: SUBJECT,
    revision: 9,
    operation: "stop",
    workflow: RetainedControlWorkflow::Stop("owner"),
};
const DELETE_ROW: RetainedControlReceipt = RetainedControlReceipt {
    subject: SUBJECT,
    revision: 10,
    operation: "delete",
    workflow: RetainedControlWorkflow::Delete(AgentStatus::Stopped),
};

#[test]
fn accepts_both_widths_and_refuses_noncanonical_ids() {
    assert!(control_operation_id(ID));
    assert!(control_operation_id(
        b"ctl_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(!control_operation_id(
        b"ctl_Aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(!control_operation_id(
        b"ctl_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
}

#[test]
fn requires_the_exact_kind_schema_status_and_numbered_successor() {
    let receipt = || ClaimedReceiptShape {
        schema: 2,
        expected_schema: 2,
        operation: ID,
        kind: Delete,
        field: Delete,
        source_status: AgentStatus::Stopping,
        source_revision: 7,
        scheduled_revision: 8,
    };
    assert!(claimed_receipt_shape(receipt()));
    assert!(!claimed_receipt_shape(ClaimedReceiptShape {
        field: Stop,
        ..receipt()
    }));
    assert!(!claimed_receipt_shape(ClaimedReceiptShape {
        schema: 1,
        ..receipt()
    }));
    assert!(!claimed_receipt_shape(ClaimedReceiptShape {
        source_status: AgentStatus::Deleting,
        ..receipt()
    }));
    assert!(!claimed_receipt_shape(ClaimedReceiptShape {
        source_revision: i64::MAX as u64,
        scheduled_revision: i64::MAX,
        ..receipt()
    }));
}

#[test]
fn binds_every_receipt_parent_and_refuses_a_future_revision() {
    assert!(retained_control_lineage(Some(DELETE_ROW), AGENT));
    for subject in [
        DeleteReceiptIdentity {
            agent: "other",
            ..SUBJECT
        },
        DeleteReceiptIdentity {
            workspace: "other",
            ..SUBJECT
        },
        DeleteReceiptIdentity {
            sandbox: "other",
            ..SUBJECT
        },
        DeleteReceiptIdentity {
            worktree: "other",
            ..SUBJECT
        },
        DeleteReceiptIdentity {
            owner: "other",
            ..SUBJECT
        },
    ] {
        assert!(!retained_control_lineage(
            Some(RetainedControlReceipt {
                subject,
                ..DELETE_ROW
            }),
            AGENT
        ));
    }
    assert!(!retained_control_lineage(
        Some(RetainedControlReceipt {
            revision: 12,
            ..DELETE_ROW
        }),
        AGENT
    ));
    assert!(!retained_control_lineage(
        Some(RetainedControlReceipt {
            revision: -1,
            ..DELETE_ROW
        }),
        AGENT
    ));
}

#[test]
fn keeps_the_exact_stop_workflow_and_delete_predecessor() {
    assert!(retained_control_workflow(Stop, Some(STOP_ROW), AGENT));
    assert!(retained_control_workflow(Delete, Some(DELETE_ROW), AGENT));
    assert!(!retained_control_workflow(
        Stop,
        Some(STOP_ROW),
        ControlReceiptAgent {
            stop_reason: Some("operator"),
            ..AGENT
        }
    ));
    assert!(!retained_control_workflow(Delete, Some(STOP_ROW), AGENT));
    assert!(!retained_control_workflow(
        Delete,
        Some(RetainedControlReceipt {
            workflow: RetainedControlWorkflow::Delete(AgentStatus::Deleting),
            ..DELETE_ROW
        }),
        AGENT
    ));
}

#[test]
fn delete_follows_stop_and_uses_a_different_operation() {
    assert!(retained_control_order(Some(STOP_ROW), Some(DELETE_ROW)));
    assert!(!retained_control_order(
        Some(STOP_ROW),
        Some(RetainedControlReceipt {
            revision: 9,
            ..DELETE_ROW
        })
    ));
    assert!(!retained_control_order(
        Some(STOP_ROW),
        Some(RetainedControlReceipt {
            operation: "stop",
            ..DELETE_ROW
        })
    ));
    assert!(retained_control_order(None, Some(DELETE_ROW)));
}

#[test]
fn checks_both_exact_receipts_in_the_selected_phase() {
    for check in [
        RetainedReceiptCheck::Lineage,
        RetainedReceiptCheck::Workflow,
        RetainedReceiptCheck::Order,
    ] {
        assert!(retained_control_pair(
            check,
            Some(STOP_ROW),
            Some(DELETE_ROW),
            AGENT
        ));
    }
    assert!(!retained_control_pair(
        RetainedReceiptCheck::Lineage,
        Some(STOP_ROW),
        Some(RetainedControlReceipt {
            revision: 12,
            ..DELETE_ROW
        }),
        AGENT
    ));
}
