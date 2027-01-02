verus! {

pub open spec fn control_receipts_step_result(
    checks: &ControlReceiptChecks,
    result: ControlReceiptStep,
) -> bool {
    let read_both = checks.read_stop && checks.read_delete;
    let predecessor = read_both && checks.predecessor_verified;
    let lineage = predecessor && (checks.lineage matches Some(exact) && exact);
    let workflow = lineage && (checks.workflow matches Some(continuing) && continuing);
    match result {
        ControlReceiptStep::Read(ControlReceiptField::Stop) => !checks.read_stop,
        ControlReceiptStep::Read(ControlReceiptField::Delete) => checks.read_stop && !checks.read_delete,
        ControlReceiptStep::CheckPredecessor => read_both && !checks.predecessor_verified,
        ControlReceiptStep::CheckLineage => predecessor && checks.lineage is None,
        ControlReceiptStep::CheckWorkflow => lineage && checks.workflow is None,
        ControlReceiptStep::CheckOrder => workflow && checks.order is None,
        ControlReceiptStep::WrongAgent => predecessor && (checks.lineage matches Some(exact) && !exact),
        ControlReceiptStep::WrongWorkflow => lineage && (checks.workflow matches Some(continuing) && !continuing),
        ControlReceiptStep::WrongOrder => workflow && (checks.order matches Some(ordered) && !ordered),
        ControlReceiptStep::Accept => workflow && (checks.order matches Some(ordered) && ordered),
    }
}

pub open spec fn control_receipt_value_result<T>(value: Option<T>, result: ControlReceiptValue<T>) -> bool {
    match result {
        ControlReceiptValue::Absent => value is None,
        ControlReceiptValue::Decode(stored) => value == Some(stored),
    }
}

}
