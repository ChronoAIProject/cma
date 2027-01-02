use cma_core_store::delete_publication::terminal_receipt::DeleteReceiptIdentity;
use cma_core_store::operation_rules::control_claim_receipt_rules::*;
use cma_core_store::operation_rules::control_receipts_rules::ControlReceiptField::{Delete, Stop};
use cma_core_store::rules::lower_hex_digit;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

const SUBJECT: DeleteReceiptIdentity<&str> = DeleteReceiptIdentity {
    agent: "agent", owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree",
};

const AGENT: ControlReceiptAgent = ControlReceiptAgent {
    subject: SUBJECT, revision: 11, status: AgentStatus::Deleting, requested_stop: None,
    stop_reason: Some("owner"), stopped_at: true, deleted_at: false,
};

const STOP_ROW: RetainedControlReceipt = RetainedControlReceipt {
    subject: SUBJECT, revision: 9, operation: "stop", workflow: RetainedControlWorkflow::Stop("owner"),
};

const DELETE_ROW: RetainedControlReceipt = RetainedControlReceipt {
    subject: SUBJECT, revision: 10, operation: "delete", workflow: RetainedControlWorkflow::Delete(AgentStatus::Stopped),
};

fn control_ids_preserve_both_widths(short: &[u8], historical: &[u8], upper: &[u8])
    requires
        control_operation_prefix(short@), short@.len() == 36,
        forall |i: int| 4 <= i < short@.len() ==> lower_hex_digit(#[trigger] short@[i]),
        control_operation_prefix(historical@), historical@.len() == 68,
        forall |i: int| 4 <= i < historical@.len() ==> lower_hex_digit(#[trigger] historical@[i]),
        control_operation_prefix(upper@), upper@[4] == b'A',
{
    let present = control_operation_id(short);
    let legacy = control_operation_id(historical);
    let malformed = control_operation_id(upper);
    assert(present && legacy && !malformed); // checks control_operation_id_result with control_claim_receipt_client::control_ids_preserve_both_widths in control_claim_receipt::accepts_both_widths_and_refuses_noncanonical_ids
}

fn shape_checks_schema_kind_successor_and_workflow(raw: &[u8])
    requires control_operation_prefix(raw@),
        forall |i: int| 4 <= i < raw@.len() ==> lower_hex_digit(#[trigger] raw@[i]),
{
    let receipt = ClaimedReceiptShape {
        schema: 2, expected_schema: 2, operation: raw, kind: Delete, field: Delete,
        source_status: AgentStatus::Stopping, source_revision: 7, scheduled_revision: 8,
    };
    let exact = claimed_receipt_shape(receipt);
    let wrong_kind = claimed_receipt_shape(ClaimedReceiptShape {
        schema: 2, expected_schema: 2, operation: raw, kind: Delete, field: Stop,
        source_status: AgentStatus::Stopping, source_revision: 7, scheduled_revision: 8,
    });
    let wrong_schema = claimed_receipt_shape(ClaimedReceiptShape {
        schema: 1, expected_schema: 2, operation: raw, kind: Delete, field: Delete,
        source_status: AgentStatus::Stopping, source_revision: 7, scheduled_revision: 8,
    });
    let wrong_source = claimed_receipt_shape(ClaimedReceiptShape {
        schema: 2, expected_schema: 2, operation: raw, kind: Delete, field: Delete,
        source_status: AgentStatus::Deleting, source_revision: 7, scheduled_revision: 8,
    });
    let overflow = claimed_receipt_shape(ClaimedReceiptShape {
        schema: 2, expected_schema: 2, operation: raw, kind: Delete, field: Delete,
        source_status: AgentStatus::Stopping, source_revision: i64::MAX as u64, scheduled_revision: i64::MAX,
    });
    assert(exact && !wrong_kind && !wrong_schema && !wrong_source && !overflow); // checks claimed_receipt_shape_result with control_claim_receipt_client::shape_checks_schema_kind_successor_and_workflow in control_claim_receipt::requires_the_exact_kind_schema_status_and_numbered_successor
}

fn lineage_rejects_a_foreign_owner_and_future_revision() {
    proof { reveal_strlit("owner"); reveal_strlit("foreign"); }
    let exact = retained_control_lineage(Some(DELETE_ROW), AGENT);
    let foreign = retained_control_lineage(Some(RetainedControlReceipt {
        subject: DeleteReceiptIdentity { owner: "foreign", ..SUBJECT }, ..DELETE_ROW
    }), AGENT);
    let future = retained_control_lineage(Some(RetainedControlReceipt { revision: 12, ..DELETE_ROW }), AGENT);
    let negative = retained_control_lineage(Some(RetainedControlReceipt { revision: -1, ..DELETE_ROW }), AGENT);
    assert(exact && !foreign && !future && !negative); // checks retained_control_lineage_result with control_claim_receipt_client::lineage_rejects_a_foreign_owner_and_future_revision in control_claim_receipt::binds_every_receipt_parent_and_refuses_a_future_revision
}

fn workflow_keeps_stop_reason_and_delete_predecessor() {
    proof { reveal_strlit("owner"); reveal_strlit("operator"); }
    let exact_stop = retained_control_workflow(Stop, Some(STOP_ROW), AGENT);
    let exact_delete = retained_control_workflow(Delete, Some(DELETE_ROW), AGENT);
    let wrong_reason = retained_control_workflow(Stop, Some(STOP_ROW), ControlReceiptAgent {
        stop_reason: Some("operator"), ..AGENT
    });
    let wrong_kind = retained_control_workflow(Delete, Some(STOP_ROW), AGENT);
    let wrong_source = retained_control_workflow(Delete, Some(RetainedControlReceipt {
        workflow: RetainedControlWorkflow::Delete(AgentStatus::Deleting), ..DELETE_ROW
    }), AGENT);
    assert(exact_stop && exact_delete && !wrong_reason && !wrong_kind && !wrong_source); // checks retained_control_workflow_result with control_claim_receipt_client::workflow_keeps_stop_reason_and_delete_predecessor in control_claim_receipt::keeps_the_exact_stop_workflow_and_delete_predecessor
}

fn order_requires_a_distinct_later_delete() {
    proof { reveal_strlit("stop"); reveal_strlit("delete"); }
    let exact = retained_control_order(Some(STOP_ROW), Some(DELETE_ROW));
    let tied = retained_control_order(Some(STOP_ROW), Some(RetainedControlReceipt { revision: 9, ..DELETE_ROW }));
    let equal_key = retained_control_order(Some(STOP_ROW), Some(RetainedControlReceipt { operation: "stop", ..DELETE_ROW }));
    let one = retained_control_order(None, Some(DELETE_ROW));
    assert(exact && !tied && !equal_key && one); // checks retained_control_order_result with control_claim_receipt_client::order_requires_a_distinct_later_delete in control_claim_receipt::delete_follows_stop_and_uses_a_different_operation
}

fn pair_rejects_a_bad_second_receipt() {
    proof { reveal_strlit("stop"); reveal_strlit("delete"); }
    let lineage = retained_control_pair(RetainedReceiptCheck::Lineage, Some(STOP_ROW), Some(DELETE_ROW), AGENT);
    let future = retained_control_pair(RetainedReceiptCheck::Lineage, Some(STOP_ROW),
        Some(RetainedControlReceipt { revision: 12, ..DELETE_ROW }), AGENT);
    let workflow = retained_control_pair(RetainedReceiptCheck::Workflow, Some(STOP_ROW), Some(DELETE_ROW), AGENT);
    let order = retained_control_pair(RetainedReceiptCheck::Order, Some(STOP_ROW), Some(DELETE_ROW), AGENT);
    assert(lineage && !future && workflow && order); // checks retained_control_pair_result with control_claim_receipt_client::pair_rejects_a_bad_second_receipt in control_claim_receipt::checks_both_exact_receipts_in_the_selected_phase
}

}
