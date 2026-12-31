//! Capacity-only recovery. Storage admission and runtime completion are separate
//! fenced operations; neither permits replaying original input.
mod accepted_authority;
mod accepted_service;
pub(super) mod admission;
mod authority;
mod preparation;
mod receipts;
mod restart;
pub(crate) use restart::RestartDecision;
mod service;
pub(super) mod settlement;
pub(super) mod source;
pub(super) mod status;
pub(super) mod transactions;
mod worker_store;

use cma_core_store::agent_capacity_recovery::discovery;
pub(super) use cma_core_store::agent_capacity_recovery::{lineage, observations};
/// The recovery carrier of Core Store under its former name.
pub(super) mod records {
    #[cfg(test)]
    pub(in crate::store) use super::carrier_fixture as test_support;
    pub(in crate::store) use cma_core_store::agent_capacity_recovery::{records::*, COLLECTION};
}
#[cfg(test)]
#[path = "../../../../cma-core-store/tests/boundary/recovery_carrier_fixture.rs"]
pub(super) mod carrier_fixture;
pub(crate) use discovery::{
    Cursor as RecoveryCursor, Page as RecoveryPage, Stream as RecoveryStream,
};
pub(crate) use layer2_core::sandbox::agent_capacity_recovery::commands::RecoveryStatus;
pub(crate) use service::RecoveryService;
