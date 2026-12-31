//! Atomic Mongo admission for an agent and its owned worktree.

use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentAdmissionStore, SandboxStoreError,
};
use mongodb::bson::doc;

use super::agent_admission_records::{reconcile_created, replay_after_duplicate, AdmissionReceipt};
use super::sandbox_events::TransactionEventError;
use super::sandbox_mongo::{
    commit_transaction, is_transient, wait_for_reconciliation, CommitOutcome, MongoSandboxStore,
};

pub(in crate::store) use cma_core_store::agent_admission::{
    classify_agent_insert, classify_aggregate_insert, classify_log_insert, command_ids_at,
    input_evidence, next_workspace, startup_evidence, ADMISSION_INPUT,
};
pub(in crate::store) use cma_core_store::agent_admission_errors::helper_error;
pub(in crate::store) use cma_core_store::agent_admission_integrity as initial_integrity;

pub(in crate::store) mod attribution;
mod commit;
use cma_core_store::admission_retry as retry;
pub(in crate::store) mod trigger_protocol;

use super::agent_log_segments::{admission::apply_catalogue, transaction_scope::TransactionScope};

#[cfg(test)]
use super::agent_log_segments::admission::apply as apply_admission;

pub(in crate::store) use cma_core_store::agent_admission_errors::ApplyError;

#[path = "agent_admission/error_port.rs"]
mod errors;

#[cfg(test)]
#[path = "agent_admission_mongo_integration_tests.rs"]
pub(in crate::store) mod mongo_integration_tests;
