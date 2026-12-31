//! Majority-durable Mongo execution for agent control plans.

use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStoreError, AgentDeleteRequest, AgentStopRequest,
    SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::doc;

use super::agent_control_lineage::{
    fence_control_lineage, load_control_snapshot, ControlSnapshot, LineageError, READERS,
};
use super::agent_control_receipt::{ControlOperation, ControlRequest};
use super::agent_log_integrity::carry_integrity_for_revision;
use super::agents::agent_replacement_fields;
use super::sandbox_mongo::{
    commit_transaction, is_transient, signed, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};

pub(in crate::store) mod delete;
pub(super) mod restart;
pub(super) mod restart_cancel;
pub(super) mod restart_dispatch;
pub(super) mod restart_publication;
pub(super) mod restart_teardown;
pub(in crate::store) mod stop;
pub(in crate::store) mod undispatched;
pub(super) use restart::schedule_restart;
pub(super) use restart_dispatch::{
    live_restart_expression as restart_live_lease_expression, load_restart_work,
    prepare_restart_dispatch,
};

mod retry;

use cma_core_store::agent_control_errors::{store_error, unavailable, unknown_control};
use cma_core_store::agent_control_retry::{
    is_capacity_marker, legacy_retry_capacity,
    record::{encode_retry_pending, retry_publication_fields},
    retry_admitted, retry_delay, retry_logs,
    rules::starts_now,
    same_operation, segmented_retry_capacity, select_capacity_marker, RETRY_FIELD,
};
use cma_core_store::agent_control_transaction::{
    advance_fence, legacy_publication_matches, reconcile_control, CONTROL_ATTEMPTS,
    CONTROL_WRITER_WAIT,
};
pub(in crate::store) use cma_core_store::agent_control_transaction::{
    insert_renewed_lease_filter, same_agent_with_renewed_lease, ApplyError, CONTROL_UNCLAIMED,
};

pub(super) async fn schedule_stop(
    store: &MongoSandboxStore,
    request: AgentStopRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stop::schedule(store, ControlRequest::Stop(request)).await
}

pub(super) async fn schedule_delete(
    store: &MongoSandboxStore,
    request: AgentDeleteRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stop::schedule(store, ControlRequest::Delete(request)).await
}
