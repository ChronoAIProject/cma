//! Application schema wiring for stored Agent access requests.

use crate::store::sandbox_mongo::{read_record, DOCUMENT_SCHEMA_VERSION};
use cma_core_store::agent_access_requests as core;
use layer2_core::sandbox::agent_access::AgentAccessError;
use mongodb::bson::Document;

pub(super) use core::{digest, request_id};
pub(crate) use core::{
    AgentAccessDecision, AgentAccessHotUpdate, AgentAccessLease, AgentAccessNotificationIntent,
    AgentAccessPhase, AgentAccessProgress, AgentAccessRecord, AgentAccessScopeMode,
    ConnectionApprovalBinding,
};

pub(in crate::store) fn read(value: &Document) -> Result<AgentAccessRecord, AgentAccessError> {
    core::read(value, read_record)
}

pub(in crate::store) fn document(record: &AgentAccessRecord) -> Result<Document, AgentAccessError> {
    core::document(record, DOCUMENT_SCHEMA_VERSION)
}

pub(in crate::store) fn lease_filter(lease: &AgentAccessLease, now: i64) -> Document {
    core::lease_filter(lease, now, DOCUMENT_SCHEMA_VERSION)
}
