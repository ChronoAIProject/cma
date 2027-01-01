//! Admit the original scope and route a full sweep or a bounded slice.

use std::time::Duration;

use layer2_core::{
    agent_ownership::{
        DuePage, ForeignReconciliationOwners, OwnershipCoordinator, ScopedCursor, WorkScope,
    },
    sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError, MAX_PAGE_SIZE},
    AgentId,
};
use tokio::time::Instant;

use super::{
    page::{read_connection_page, AdmittedConnectionPage},
    sweep::{ConnectionSweep, ConnectionVisitPort},
};
use crate::{
    agent_worker::{
        connection_batch_rules::CONNECTION_SLICE_PAGE_SIZE,
        startup_discovery_rules::startup_discovery_scope_present,
    },
    rules::retained_live_agents as ordered_selected_positions,
};

// Check between candidates. The background deadline still bounds a single slow
// operation and its cancellation must leave the cursor at the preceding Agent.
const SLICE_BUDGET: Duration = Duration::from_secs(1);

#[async_trait::async_trait]
pub trait ConnectionSweepPort: ConnectionVisitPort {
    fn scope(&self) -> &WorkScope<'_>;
    fn ownership(&self) -> Option<&OwnershipCoordinator>;
    fn defer_foreign_reconciliation(&self) -> bool;
    fn skip_ownership(&self, candidate: &AgentConnectionRecoveryCandidate) -> bool;
    fn migration_configured(&self) -> bool;
    fn set_foreign_wake(&self, earliest: Option<Instant>);

    async fn read_store_page(
        &self,
        after: Option<ScopedCursor<AgentId>>,
        limit: u16,
    ) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError>;
}

// formal: blocked — Finish a complete sweep and publish its original wake only after the last admitted page. | Store, owner coordinator and wake port | startup_discovery_scope_present, connection_page_valid, connection_visit_dispatch | retained_connection::scoped_sweep_entries_keep_page_and_wake_order
pub async fn reconcile_scoped_connections(
    port: &impl ConnectionSweepPort,
) -> Result<usize, SandboxStoreError> {
    let scope = port.scope();
    if !startup_discovery_scope_present(scope.buckets) {
        port.set_foreign_wake(None);
        return Ok(0);
    }
    let mut sweep = ConnectionSweep::default();
    sweep.enter_scope(scope);
    while !reconcile_page(port, &mut sweep, MAX_PAGE_SIZE, None).await? {}
    let (scheduled, earliest) = sweep.finish();
    port.set_foreign_wake(earliest);
    Ok(scheduled)
}

// formal: blocked — Start the original bounded slice, preserve a partial sweep, and publish the wake only on completion. | Store, elapsed clock and wake port | startup_discovery_scope_present, start_connection_slice, connection_slice_should_yield | retained_connection::scoped_sweep_entries_keep_page_and_wake_order
pub async fn reconcile_scoped_connection_slice(
    port: &impl ConnectionSweepPort,
    sweep: &mut ConnectionSweep,
) -> Result<bool, SandboxStoreError> {
    let scope = port.scope();
    if !startup_discovery_scope_present(scope.buckets) {
        *sweep = ConnectionSweep::default();
        port.set_foreign_wake(None);
        return Ok(true);
    }
    sweep.enter_scope(scope);
    sweep.start_slice();
    if reconcile_page(port, sweep, CONNECTION_SLICE_PAGE_SIZE, Some(SLICE_BUDGET)).await? {
        let (_, earliest) = sweep.finish();
        port.set_foreign_wake(earliest);
        return Ok(true);
    }
    Ok(false)
}

// formal: blocked — Sample the page clock before the original Store query. Observe page owners before dispatch and preserve the first error. | scoped Store, ownership coordinator and elapsed clock | connection_page_valid, retained_live_agents, connection_visit_dispatch | retained_connection::scoped_sweep_entries_keep_page_and_wake_order
async fn reconcile_page(
    port: &impl ConnectionSweepPort,
    sweep: &mut ConnectionSweep,
    limit: u16,
    budget: Option<Duration>,
) -> Result<bool, SandboxStoreError> {
    let started = sweep.begin_page();
    let page = read_connection_page(port.scope(), sweep.cursor(), limit, |after, limit| {
        port.read_store_page(after, limit)
    })
    .await?;
    sweep.record_page();
    let owners = match port.ownership() {
        Some(coordinator) if port.defer_foreign_reconciliation() => {
            coordinator
                .observe_foreign_reconciliation_owners(connection_owner_probe(&page, |row| {
                    port.skip_ownership(row)
                }))
                .await
        }
        _ => ForeignReconciliationOwners::default(),
    };
    sweep
        .visit_page(
            port,
            page,
            owners,
            started,
            budget,
            port.migration_configured(),
        )
        .await
}

// formal: core — Select every eligible index in Store order after the original registry observations. | rules::retained_live_agents
pub fn connection_owner_probe(
    page: &AdmittedConnectionPage,
    skip: impl FnMut(&AgentConnectionRecoveryCandidate) -> bool,
) -> Vec<&AgentId> {
    let mut skip = skip;
    let rows = page.candidates();
    let eligible: Vec<_> = rows.iter().map(|row| !skip(&row.id)).collect();
    ordered_selected_positions(&eligible)
        .into_iter()
        .map(|position| &rows[position].id.agent_id)
        .collect()
}
