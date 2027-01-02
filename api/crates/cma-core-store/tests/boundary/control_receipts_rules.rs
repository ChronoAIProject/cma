use cma_core_store::operation_rules::control_receipts_rules::{
    control_receipt_value, control_receipts_step, ControlReceiptChecks, ControlReceiptField,
    ControlReceiptStep, ControlReceiptValue,
};

#[test]
fn preserves_the_first_receipt_refusal_and_the_read_order() {
    use ControlReceiptStep::*;
    let mut state = ControlReceiptChecks::default();
    assert_eq!(
        control_receipts_step(&state),
        Read(ControlReceiptField::Stop)
    );
    state.read_stop = true;
    assert_eq!(
        control_receipts_step(&state),
        Read(ControlReceiptField::Delete)
    );
    state.read_delete = true;
    assert_eq!(control_receipts_step(&state), CheckPredecessor);
    state.predecessor_verified = true;
    assert_eq!(control_receipts_step(&state), CheckLineage);
    state.lineage = Some(false);
    state.workflow = Some(false);
    state.order = Some(false);
    assert_eq!(control_receipts_step(&state), WrongAgent);
    state.lineage = Some(true);
    assert_eq!(control_receipts_step(&state), WrongWorkflow);
    state.workflow = None;
    assert_eq!(control_receipts_step(&state), CheckWorkflow);
    state.workflow = Some(true);
    assert_eq!(control_receipts_step(&state), WrongOrder);
    state.order = None;
    assert_eq!(control_receipts_step(&state), CheckOrder);
    state.order = Some(true);
    assert_eq!(control_receipts_step(&state), Accept);
}

#[test]
fn only_an_absent_field_avoids_the_decoder() {
    assert!(matches!(
        control_receipt_value::<u64>(None),
        ControlReceiptValue::Absent
    ));
    assert!(matches!(
        control_receipt_value(Some(17)),
        ControlReceiptValue::Decode(17)
    ));
}
