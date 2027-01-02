verus! {

pub open spec fn control_operation_prefix(raw: Seq<u8>) -> bool {
    &&& raw.len() == 36 || raw.len() == 68
    &&& raw[0] == b'c' && raw[1] == b't' && raw[2] == b'l' && raw[3] == b'_'
}

pub open spec fn control_operation_id_result(raw: Seq<u8>, valid: bool) -> bool {
    let digits = forall |i: int| 4 <= i < raw.len() ==> crate::rules::lower_hex_digit(#[trigger] raw[i]);
    &&& (valid ==> control_operation_prefix(raw) && digits)
    &&& (control_operation_prefix(raw) && digits ==> valid)
}

pub open spec fn claimed_receipt_shape_result(receipt: &ClaimedReceiptShape, valid: bool) -> bool {
    let status = match receipt.kind {
        ControlReceiptField::Stop => receipt.source_status is Starting || receipt.source_status is Ready
            || receipt.source_status is Working || receipt.source_status is WaitingApproval
            || receipt.source_status is Paused,
        ControlReceiptField::Delete => !(receipt.source_status is Deleting || receipt.source_status is Deleted),
    };
    let bound = receipt.schema == receipt.expected_schema && receipt.kind == receipt.field
        && receipt.source_revision as int + 1 == receipt.scheduled_revision as int;
    let raw = receipt.operation@;
    let format = control_operation_prefix(raw) && (forall |i: int|
        4 <= i < raw.len() ==> crate::rules::lower_hex_digit(#[trigger] raw[i]));
    &&& (valid ==> bound && format && status)
    &&& (bound && format && status ==> valid)
}

pub open spec fn retained_control_lineage_matches(
    receipt: Option<RetainedControlReceipt>, agent: ControlReceiptAgent,
) -> bool {
    receipt is None || (receipt matches Some(receipt)
        && receipt.subject.agent@ == agent.subject.agent@
        && receipt.subject.worktree@ == agent.subject.worktree@
        && receipt.subject.workspace@ == agent.subject.workspace@
        && receipt.subject.sandbox@ == agent.subject.sandbox@
        && receipt.subject.owner@ == agent.subject.owner@
        && 0 <= receipt.revision as int <= agent.revision as int)
}

pub open spec fn retained_control_lineage_result(
    receipt: Option<RetainedControlReceipt>, agent: ControlReceiptAgent, valid: bool,
) -> bool {
    &&& (valid ==> retained_control_lineage_matches(receipt, agent))
    &&& (retained_control_lineage_matches(receipt, agent) ==> valid)
}

pub open spec fn retained_control_workflow_matches(
    field: ControlReceiptField, receipt: Option<RetainedControlReceipt>, agent: ControlReceiptAgent,
) -> bool {
    let deleting = agent.status is Deleting;
    let deleted = agent.status is Deleted;
    let settled_stop = agent.status is Stopped || deleting || deleted;
    let current_stop = receipt matches Some(row) && row.workflow matches RetainedControlWorkflow::Stop(reason)
        && field is Stop && (
            (agent.status is Stopping && (agent.requested_stop matches Some(requested) && requested@ == reason@)
                && agent.stop_reason is None && !agent.stopped_at && !agent.deleted_at)
            || (settled_stop && agent.requested_stop is None
                && (agent.stop_reason matches Some(observed) && observed@ == reason@)
                && agent.stopped_at && agent.deleted_at == deleted)
        );
    let current_delete = receipt matches Some(row) && row.workflow matches RetainedControlWorkflow::Delete(source)
        && field is Delete && (deleting || deleted) && agent.requested_stop is None
        && agent.deleted_at == deleted && !(source is Deleting || source is Deleted);
    receipt is None || current_stop || current_delete
}

pub open spec fn retained_control_workflow_result(
    field: ControlReceiptField, receipt: Option<RetainedControlReceipt>,
    agent: ControlReceiptAgent, valid: bool,
) -> bool {
    &&& (valid ==> retained_control_workflow_matches(field, receipt, agent))
    &&& (retained_control_workflow_matches(field, receipt, agent) ==> valid)
}

pub open spec fn retained_control_order_result(
    stop: Option<RetainedControlReceipt>, delete: Option<RetainedControlReceipt>, valid: bool,
) -> bool {
    let ordered = (stop, delete) matches (Some(stop), Some(delete))
        && stop.revision < delete.revision && stop.operation@ != delete.operation@;
    &&& (valid ==> stop is None || delete is None || ordered)
    &&& (stop is None || delete is None || ordered ==> valid)
}

pub open spec fn retained_control_pair_result(
    check: RetainedReceiptCheck, stop: Option<RetainedControlReceipt>,
    delete: Option<RetainedControlReceipt>, agent: ControlReceiptAgent, valid: bool,
) -> bool {
    match check {
        RetainedReceiptCheck::Lineage => valid <==>
            retained_control_lineage_matches(stop, agent)
                && retained_control_lineage_matches(delete, agent),
        RetainedReceiptCheck::Workflow => valid <==>
            retained_control_workflow_matches(ControlReceiptField::Stop, stop, agent)
                && retained_control_workflow_matches(ControlReceiptField::Delete, delete, agent),
        RetainedReceiptCheck::Order => retained_control_order_result(stop, delete, valid),
    }
}

}
