//! Durable identity for one Mongo agent-control invocation.

use cma_core_store::agent_control_receipt::{
    self as control_receipt, corrupt, receipt_belongs_to_agent, validate_receipt, ControlKind,
    ControlReceipt,
};
pub(super) use cma_core_store::agent_control_receipt::{
    ControlOperation, ControlRequest, StoredControlReceipts, DELETE_RECEIPT_FIELD,
    STOP_RECEIPT_FIELD,
};
use layer2_core::sandbox::{store::AgentControlStoreError, Agent, AgentStatus};
use mongodb::bson::Document;

use super::agent_control_lineage::ControlSnapshot;
use super::sandbox_mongo::record_bson;

mod owner_stop;
pub(super) use owner_stop::{
    matches_stop_effect, observe_owner_stop_receipt, read_owner_stop_acknowledgement,
    read_stop_evidence, settlement_predicate, OwnerStopAcknowledgement, OWNER_STOP_ACKNOWLEDGEMENT,
};

#[path = "agent_restart_control_predecessor.rs"]
mod restart;
pub(super) use restart::FIELD as RESTART_PREDECESSOR_FIELD;

pub(super) fn has_owner_stop_receipt(row: &Document, agent: &Agent) -> bool {
    read_owner_stop_acknowledgement(row, agent).is_ok_and(|receipt| receipt.is_some())
}

pub(super) fn matches_restart_predecessor(
    row: &Document,
    acceptance: &layer2_core::sandbox::store::AgentRestartAcceptance,
) -> bool {
    restart::matches_acceptance(row, acceptance)
}

pub(super) fn read_control_receipts(
    document: &Document,
    agent: &Agent,
) -> Result<StoredControlReceipts, AgentControlStoreError> {
    control_receipt::read_control_receipts(document, agent, |stop, delete| {
        restart::validate_predecessor(document, agent, stop, delete)
    })
}
