use cma_core_store::operation_rules::control_receipts_rules::{
    control_receipt_value, control_receipts_step, ControlReceiptChecks, ControlReceiptField,
    ControlReceiptStep, ControlReceiptValue,
};
use vstd::prelude::*;

verus! {

pub fn check_control_receipts_step() {
    let stop = control_receipts_step(&ControlReceiptChecks {
        read_stop: false, read_delete: false, predecessor_verified: false,
        lineage: None, workflow: None, order: None,
    });
    let predecessor = control_receipts_step(&ControlReceiptChecks {
        read_stop: true, read_delete: true, predecessor_verified: false,
        lineage: Some(false), workflow: Some(false), order: Some(false),
    });
    let wrong_agent = control_receipts_step(&ControlReceiptChecks {
        read_stop: true, read_delete: true, predecessor_verified: true,
        lineage: Some(false), workflow: Some(false), order: Some(false),
    });
    let valid = control_receipts_step(&ControlReceiptChecks {
        read_stop: true, read_delete: true, predecessor_verified: true,
        lineage: Some(true), workflow: Some(true), order: Some(true),
    });
    assert((stop matches ControlReceiptStep::Read(field) && field is Stop) && predecessor is CheckPredecessor && wrong_agent is WrongAgent && valid is Accept); // checks control_receipts_step_result with control_receipts_rules_client::check_control_receipts_step in control_receipts_rules::preserves_the_first_receipt_refusal_and_the_read_order
}

pub fn check_control_receipt_value() {
    let present = control_receipt_value(Some(17u64));
    let absent = control_receipt_value::<u64>(None);
    assert((present matches ControlReceiptValue::Decode(value) && value == 17) && absent is Absent); // checks control_receipt_value_result with control_receipts_rules_client::check_control_receipt_value in control_receipts_rules::only_an_absent_field_avoids_the_decoder
}

}
