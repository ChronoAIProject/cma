//! Capacity-only recovery. Storage admission and runtime completion are separate
//! fenced operations; neither permits replaying original input.
mod accepted_authority;
mod accepted_service;
pub(super) mod admission;
mod authority {
    //! Name the recovery authority of Core Store and give it this store's records.
    use crate::store::{
        agents::read_agent,
        resource_access::{read_inventory_policy, records::read_share},
        sandboxes::read_sandbox,
        MongoSandboxStore,
    };
    pub(super) use cma_core_store::agent_capacity_recovery::authority::*;

    // formal: no decision — Supply the application's collections and row readers.
    pub(super) fn records(store: &MongoSandboxStore) -> RecoveryLineageStore<'_> {
        RecoveryLineageStore {
            agents: &store.agents,
            sandboxes: &store.sandboxes,
            workspaces: &store.workspaces,
            worktrees: &store.worktrees,
            policies: &store.resource_policies,
            shares: &store.resource_shares,
            read_agent,
            read_sandbox,
            read_policy: read_inventory_policy,
            read_share,
        }
    }
}
mod preparation;
mod restart;
pub(crate) use restart::RestartDecision;
mod service;
pub(super) mod settlement;
pub(super) mod source {
    //! Name the recovery source of Core Store with this store's row reader.
    use crate::store::agent_log_segments::source_keys::CmaReadPort;
    use layer2_core::sandbox::{store::SandboxStoreError, Agent};
    use mongodb::bson::Document;

    pub(in crate::store) use cma_core_store::agent_capacity_recovery::source::*;

    // formal: no decision — Supply the application's row reader to the shared fence.
    pub(in crate::store) fn envelope_filter(
        agent: &Agent,
        row: &Document,
    ) -> Result<Document, SandboxStoreError> {
        cma_core_store::agent_capacity_recovery::source::envelope_filter::<CmaReadPort>(agent, row)
    }
}
pub(super) mod status;
pub(super) mod transactions;
mod worker_store;

use cma_core_store::agent_capacity_recovery::{discovery, receipts};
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
