//! Capacity-only recovery. Storage admission and runtime completion are separate
//! fenced operations; neither permits replaying original input.
mod accepted_authority {
    //! Give the accepted authority of Core Store this store's records.
    use super::authority;
    use crate::store::MongoSandboxStore;
    use cma_core_store::agent_capacity_recovery::accepted_authority::{self, AcceptedAuthority};
    use layer2_core::sandbox::agent_capacity_recovery::{
        ports::RecoveryError, state::RecoveryRequest,
    };

    // formal: no decision — Supply the application's stores.
    pub(super) async fn authorize(
        store: &MongoSandboxStore,
        request: &RecoveryRequest,
    ) -> Result<AcceptedAuthority, RecoveryError> {
        accepted_authority::authorize(&authority::store(store), store, request).await
    }
}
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

    // formal: no decision — Supply the application's log, Core Store and records.
    pub(super) fn store(store: &MongoSandboxStore) -> RecoveryStore<'_, MongoSandboxStore> {
        RecoveryStore {
            log: store,
            core: store.core(),
            lineage: records(store),
        }
    }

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
pub(super) mod settlement {
    //! Give the settlement of Core Store this store's writer and its count of live Agents.
    use super::authority::{self, RecoveryAuthority};
    use crate::store::{
        agent_log_integrity::TransactionLogError,
        agent_log_segments::transaction_scope::{StoreScope, TransactionScope},
        MongoSandboxStore,
    };
    pub(in crate::store) use cma_core_store::agent_capacity_recovery::settlement::ClaimRequest;
    use cma_core_store::agent_capacity_recovery::settlement::{self, SettlementStore};
    use futures_util::future::BoxFuture;
    use layer2_core::{
        sandbox::agent_capacity_recovery::{
            ports::ClaimOutcome,
            state::{RecoveryClaim, RecoveryConfirmation, RecoveryWork},
        },
        SandboxId, WorkspaceId,
    };

    impl SettlementStore for MongoSandboxStore {
        // formal: no decision — Count with the shared reservations of the application.
        fn live_agents<'a>(
            &'a self,
            sandbox: &'a SandboxId,
            workspace: &'a WorkspaceId,
            scope: &'a mut TransactionScope<'_>,
        ) -> BoxFuture<'a, Result<u64, TransactionLogError>> {
            Box::pin(StoreScope::live_agents(scope, self, sandbox, workspace))
        }
    }

    // formal: no decision — Supply the application's stores.
    pub(in crate::store) async fn claim(
        store: &MongoSandboxStore,
        input: ClaimRequest<'_>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<ClaimOutcome, TransactionLogError> {
        settlement::claim(&authority::store(store), input, scope).await
    }

    // formal: no decision — Supply the application's stores.
    pub(in crate::store) async fn complete(
        store: &MongoSandboxStore,
        authorized: &dyn RecoveryAuthority,
        claim: &RecoveryClaim,
        confirmation: &RecoveryConfirmation,
        now: &str,
        scope: &mut TransactionScope<'_>,
    ) -> Result<RecoveryWork, TransactionLogError> {
        let store = authority::store(store);
        settlement::complete(&store, authorized, claim, confirmation, now, scope).await
    }

    // formal: no decision — Supply the application's stores.
    pub(in crate::store) async fn retry(
        store: &MongoSandboxStore,
        authorized: &dyn RecoveryAuthority,
        claim: &RecoveryClaim,
        now: &str,
        retry_at: &str,
        scope: &mut TransactionScope<'_>,
    ) -> Result<RecoveryWork, TransactionLogError> {
        let store = authority::store(store);
        settlement::retry(&store, authorized, claim, now, retry_at, scope).await
    }
}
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
mod status {
    //! Give the recovery status of Core Store this store's records.
    use super::authority;
    use crate::store::{
        agent_log_integrity::TransactionLogError,
        agent_log_segments::transaction_scope::TransactionScope, MongoSandboxStore,
    };
    use cma_core_store::agent_capacity_recovery::status;
    pub(super) use cma_core_store::agent_capacity_recovery::status::StatusRequest;
    use layer2_core::{
        resource_access::AuthorizedResource,
        sandbox::agent_capacity_recovery::commands::RecoveryStatus,
    };

    // formal: no decision — Supply the application's stores.
    pub(super) async fn read(
        store: &MongoSandboxStore,
        authorized: &AuthorizedResource,
        input: StatusRequest<'_>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<RecoveryStatus, TransactionLogError> {
        status::read(&authority::store(store), authorized, input, scope).await
    }
}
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
