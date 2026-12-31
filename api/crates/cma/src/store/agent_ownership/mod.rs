//! The program's side of the Agent ownership store.

pub(super) use cma_operation_runner::agent_ownership::incarnation::terminated_incarnation_filter;
pub(crate) use cma_operation_runner::agent_ownership::member_admission as admission;
use cma_operation_runner::agent_ownership::{records, store};
use futures_util::TryStreamExt;
use layer2_core::agent_ownership::{
    Member, Membership, OwnershipError, OwnershipLease, OwnershipStore, OwnershipToken,
    PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};

mod binding_diagnostics;
mod effects;
mod program_port;
#[cfg(feature = "qualification-hooks")]
mod qualification;
#[cfg(feature = "qualification-hooks")]
pub(crate) use qualification::prepare_qualification_renewal;
mod work_discovery;
pub(in crate::store) use effects::{CapturedFenceError, WORK_EPOCH};
pub(crate) use store::active_member;
pub(in crate::store) use store::MEMBERS;
pub(super) use store::OWNERS;

pub(crate) type MongoAgentOwnership =
    store::MongoAgentOwnership<super::transaction_terminal::GuardedSession>;
pub(crate) type FenceError = store::FenceError<SandboxStoreError>;
pub(in crate::store) type ObservedFenceError = store::ObservedFenceError<SandboxStoreError>;

pub(super) fn member_from(row: &Document) -> Result<Member, OwnershipError> {
    records::member_from(row, super::sandbox_mongo::require_version)
}

pub(super) fn owner_from(row: &Document) -> Result<OwnershipLease, OwnershipError> {
    records::owner_from(row, super::sandbox_mongo::require_version)
}

#[cfg(test)]
use {
    super::sandbox_mongo::{commit_transaction, is_transient, start_transaction, CommitOutcome},
    layer2_core::{
        agent_ownership::{
            HeartbeatError, LifecycleLeaseClaim, LifecycleResource, OwnershipFailure,
            DEFAULT_LEASE_MS, MEMBER_LEASE_MS,
        },
        sandbox_shard_id,
    },
    mongodb::Client,
    records::{invalid, unavailable},
    store::{fence_write_error, known_aborted},
};

/// Fence once and keep the classification of callers without their own retry.
#[cfg(test)]
pub(crate) trait SingleFence {
    async fn fence_transaction(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError>;
}

#[cfg(test)]
impl SingleFence for MongoAgentOwnership {
    async fn fence_transaction(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        self.fence_transaction_typed(token, session)
            .await
            .map_err(FenceError::into_store)
    }
}

#[cfg(test)]
pub(crate) mod command_test_support;
#[cfg(test)]
mod fence_error_tests;
#[cfg(test)]
mod mongo_failure_containment_tests;
#[cfg(test)]
pub(crate) mod mongo_renewal_faults;
#[cfg(test)]
mod mongo_tests;
