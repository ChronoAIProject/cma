//! Atomic Mongo persistence for runtime conversation updates.

#[cfg(test)]
use crate::store::agent_log_telemetry::ScanCaller;
use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::{
    AgentConversationMutation, AgentConversationStore, SandboxStoreError,
};
#[cfg(test)]
use layer2_core::sandbox::AgentLogKind;
use layer2_core::sandbox::{Agent, AgentLogEntry};
#[cfg(test)]
use mongodb::bson::doc;

use super::agent_log_integrity::TransactionLogError;
use super::agents::read_agent;
use super::sandbox_mongo::MongoSandboxStore;
#[cfg(test)]
use super::sandbox_mongo::{commit_transaction, is_transient, start_transaction, CommitOutcome};

mod admission;
#[cfg(test)]
mod admission_tests;
pub(in crate::store) mod checkpoint;
#[cfg(test)]
mod checkpoint_authority_tests;
#[cfg(test)]
mod checkpoint_tests;
#[cfg(test)]
pub(super) use checkpoint_tests::partial as partial_checkpoint;
#[cfg(test)]
pub(super) use cma_core_store::agent_log_segments::conversation::conversation_logs;
pub(super) use cma_core_store::agent_log_segments::conversation::ConversationReceipt;
mod implementation;
#[cfg(test)]
mod interrupt_timing {
    pub(super) use cma_core_store::conversation_interrupt_timing::Stage;

    mod tests;
}
#[cfg(test)]
mod mongo_contracts {
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
    async fn c6_log_duplicate_after_unknown_commit_one_row() {
        super::implementation::mongo_cases::unknown_commit().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c6_replay_five_reconnects_handoff_exact_bytes() {
        for segmented in [false, true] {
            super::implementation::mongo_cases::reconnect(segmented).await;
        }
    }
}
#[cfg(test)]
mod publication;
use super::agent_log_segments::conversation as scoped;
#[cfg(test)]
use super::agent_log_segments::transaction_scope::TransactionScope;
#[cfg(test)]
use publication::apply_mutation;
pub(in crate::store) mod reopen;
#[cfg(test)]
mod reopen_tests;

pub(super) use checkpoint::carry_fields as carry_checkpoint_fields;
#[cfg(test)]
pub(super) use publication::{reconcile_conversation, reconcile_conversation_snapshot};

#[derive(Debug)]
pub(super) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<super::agent_ownership::FenceError> for ApplyError {
    fn from(error: super::agent_ownership::FenceError) -> Self {
        match error {
            super::agent_ownership::FenceError::Domain(error) => Self::Domain(error),
            super::agent_ownership::FenceError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}
