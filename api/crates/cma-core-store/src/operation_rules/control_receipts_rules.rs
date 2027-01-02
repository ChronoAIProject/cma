//! Validate retained Agent control receipts in the same order as their store reader.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_receipts_rules_spec.rs");

/// The fields used for retained owner-control receipts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlReceiptField {
    Stop,
    Delete,
}

/// The known results from reading and validating the two retained receipts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ControlReceiptChecks {
    pub read_stop: bool,
    pub read_delete: bool,
    pub predecessor_verified: bool,
    pub lineage: Option<bool>,
    pub workflow: Option<bool>,
    pub order: Option<bool>,
}

/// The next validation or the exact final answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlReceiptStep {
    Read(ControlReceiptField),
    CheckPredecessor,
    CheckLineage,
    CheckWorkflow,
    CheckOrder,
    WrongAgent,
    WrongWorkflow,
    WrongOrder,
    Accept,
}

// Rule — Read Stop before Delete, then require the predecessor, exact lineage,
// continuing workflow and successor order before accepting either receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_receipts_step_result(checks, result)))]
pub fn control_receipts_step(checks: &ControlReceiptChecks) -> ControlReceiptStep {
    use ControlReceiptStep::*;
    if !checks.read_stop {
        return Read(ControlReceiptField::Stop);
    }
    if !checks.read_delete {
        return Read(ControlReceiptField::Delete);
    }
    if !checks.predecessor_verified {
        return CheckPredecessor;
    }
    match checks.lineage {
        None => return CheckLineage,
        Some(false) => return WrongAgent,
        Some(true) => {}
    }
    match checks.workflow {
        None => return CheckWorkflow,
        Some(false) => return WrongWorkflow,
        Some(true) => {}
    }
    match checks.order {
        None => CheckOrder,
        Some(false) => WrongOrder,
        Some(true) => Accept,
    }
}

/// Reading an absent field completes without decoding an optional receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlReceiptValue<T> {
    Absent,
    Decode(T),
}

// Rule — Decode the exact stored value whenever the field is present. Presence with a malformed
// value remains a decoder error and is distinct from absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_receipt_value_result(value, result)))]
pub fn control_receipt_value<T>(value: Option<T>) -> ControlReceiptValue<T> {
    match value {
        None => ControlReceiptValue::Absent,
        Some(stored) => ControlReceiptValue::Decode(stored),
    }
}
