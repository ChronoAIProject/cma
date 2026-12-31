//! Durable identity for one Mongo agent-control invocation.

#[cfg(test)]
pub(super) use cma_core_store::agent_control_receipt::DELETE_RECEIPT_FIELD;
pub(super) use cma_core_store::agent_control_receipt::{
    ControlOperation, ControlRequest, STOP_RECEIPT_FIELD,
};
#[cfg(test)]
pub(super) use cma_core_store::agent_restart_predecessor::read_control_receipts;
pub(super) use cma_core_store::agent_restart_predecessor::FIELD as RESTART_PREDECESSOR_FIELD;
use layer2_core::sandbox::Agent;
use mongodb::bson::Document;

mod owner_stop;
pub(super) use owner_stop::{
    matches_stop_effect, observe_owner_stop_receipt, read_owner_stop_acknowledgement,
    read_stop_evidence, settlement_predicate, stop_parts, OwnerStopAcknowledgement,
    OWNER_STOP_ACKNOWLEDGEMENT,
};

pub(super) fn has_owner_stop_receipt(row: &Document, agent: &Agent) -> bool {
    read_owner_stop_acknowledgement(row, agent).is_ok_and(|receipt| receipt.is_some())
}
