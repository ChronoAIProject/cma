use cma_core_store::command_lane;
use layer2_core::sandbox::agent_io::{CommandLane, CommandLedgerError};
use mongodb::bson::Document;

use super::super::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;

pub(super) use command_lane::{
    diagnose_invalid_counters as invalid_counters, require_destructive_settlement,
};

pub(in crate::store) fn read(
    document: &Document,
    agent_id: &str,
) -> Result<CommandLane, CommandLedgerError> {
    command_lane::read(document, agent_id, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn fields(lane: &CommandLane) -> Result<Document, CommandLedgerError> {
    command_lane::fields(lane, DOCUMENT_SCHEMA_VERSION)
}
