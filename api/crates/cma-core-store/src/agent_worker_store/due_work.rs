//! Search for Agents with due work, and page live connections for one placement.
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope},
    sandbox::store::{
        AgentConnectionRecoveryCandidate, AgentWorkDiscovery, Page, PageRequest, SandboxStoreError,
        StartupWorkFilter, MAX_PAGE_SIZE,
    },
    sandbox_shard_id, AgentId,
};
use mongodb::{bson::Document, Cursor};
use std::time::Duration;

use crate::{
    agent_failure_pacing::{
        discovery::{filtered_pipeline_scoped, pipeline_hint, DiscoveryContext},
        discovery_rules::startup_page_accepted,
    },
    workspace_worker_store::due_page::rules::due_page_limit,
    CoreStore,
};

pub mod rules;
use rules::{
    discovery_reader, search_is_empty, search_unrestricted, DiscoveryReader, StartupReach,
};

/// The time for one search among the Agents of this instance, while retry hints are active.
const OWNED_SEARCH: Duration = Duration::from_secs(2);

/// Read the due work of the Agents that this instance may own.
pub type ReadOwnedWork<S> = for<'a> fn(
    &'a S,
    &'a str,
    u16,
    AgentWorkDiscovery<'a>,
) -> BoxFuture<'a, Result<Vec<AgentId>, SandboxStoreError>>;

/// Read one row and count it.
pub type ReadCountedRow<C> = for<'a> fn(
    &'a mut C,
    &'a mut Cursor<Document>,
) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>>;

/// How the application counts the rows of one read. A read that is not completed counts as failed.
pub struct RowCount<C> {
    pub begin: fn(&str) -> C,
    pub next: ReadCountedRow<C>,
    pub complete: fn(&mut C),
}

/// The calls into the application that one search for due work may make.
pub struct DueWorkSource<'a, S, C> {
    pub store: &'a S,
    pub core: &'a CoreStore,
    /// Whether the application already knows that no Agent has pending work.
    pub known_empty: for<'b> fn(&'b S) -> BoxFuture<'b, bool>,
    pub observed: fn(&S, bool),
    /// Present while every Agent belongs to one instance.
    pub owned: Option<ReadOwnedWork<S>>,
    pub hints_active: bool,
    /// The refusal of a search among owned Agents that ran out of time.
    pub late: &'static str,
    pub context: fn(&S) -> DiscoveryContext,
    pub count: RowCount<C>,
}

// formal: blocked — Name what a startup filter leaves out. | Layer 2 startup filter with borrowed sets | Each of the three filters has its own name. | agent_due_work::only_a_search_for_every_agent_uses_the_hint
pub fn startup_reach(filter: StartupWorkFilter<'_>) -> StartupReach {
    match filter {
        StartupWorkFilter::All => StartupReach::Every,
        StartupWorkFilter::Exclude(_) => StartupReach::Without,
        StartupWorkFilter::Probe(_) => StartupReach::One,
    }
}

/// Find Agents with due work, each with the filter of the caller applied before the limit.
// formal: core — Use and renew the hint about an empty collection only for a search that leaves no Agent out. | MongoDB driver and clock | Check the limit, then search among the owned Agents or all of them. Also decided by agent_worker_store::due_work::rules::search_is_empty, agent_worker_store::due_work::rules::discovery_reader, workspace_worker_store::due_page::rules::due_page_limit. | agent_worker_store::due_work::rules::search_unrestricted
pub async fn due_agent_work<S: Sync, C: Send>(
    source: &DueWorkSource<'_, S, C>,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Result<Vec<AgentId>, SandboxStoreError> {
    let limit = due_page_limit(limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
    let cooldowns = filter.acquisition_cooldowns.is_some();
    let reach = startup_reach(filter.startup);
    let unrestricted = search_unrestricted(reach, cooldowns);
    let store = source.store;
    let known_empty = if unrestricted {
        (source.known_empty)(store).await
    } else {
        false
    };
    if search_is_empty(reach, cooldowns, known_empty) {
        return Ok(Vec::new());
    }
    let ids = match discovery_reader(source.owned, source.hints_active) {
        DiscoveryReader::OwnedInTime(read) => {
            tokio::time::timeout(OWNED_SEARCH, read(store, now, limit, filter))
                .await
                .map_err(|_| SandboxStoreError::Unavailable(source.late.into()))??
        }
        DiscoveryReader::Owned(read) => read(store, now, limit, filter).await?,
        DiscoveryReader::Every => unclaimed_work(source, now, limit, filter).await?,
    };
    if unrestricted {
        (source.observed)(store, ids.is_empty());
    }
    Ok(ids)
}

// formal: blocked — Search all Agents through the index of the first arm with work, and send no search without one. | MongoDB cursor and BSON | Decided by agent_failure_pacing::discovery_rules::discovery_index. A row without its ID is corrupt. | agent_due_work::a_search_of_all_agents_probes_before_it_reads
async fn unclaimed_work<S: Sync, C: Send>(
    source: &DueWorkSource<'_, S, C>,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Result<Vec<AgentId>, SandboxStoreError> {
    let context = (source.context)(source.store);
    let scope = source.core.probe_agent_work(&context, now, false).await?;
    if scope.is_empty() {
        return Ok(Vec::new());
    }
    let agents = source.core.agents();
    let mut count = (source.count.begin)(agents.name());
    let pipeline = filtered_pipeline_scoped(&context, now, limit, filter, scope);
    let mut search = agents.aggregate(pipeline);
    if let Some(hint) = pipeline_hint(scope) {
        search = search.hint(hint);
    }
    let mut cursor = search.await.map_err(unavailable)?;
    let mut ids = Vec::new();
    while let Some(row) = (source.count.next)(&mut count, &mut cursor)
        .await
        .map_err(unavailable)?
    {
        let id = row
            .get_str("_id")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        ids.push(AgentId(id.to_string()));
    }
    (source.count.complete)(&mut count);
    Ok(ids)
}

/// The page of live connections after this position, in the placement of the caller.
// formal: core — Continue only a position of the same placement, within the page bounds. | Layer 2 page | Read whether the position names the current placement. | agent_failure_pacing::discovery_rules::startup_page_accepted
pub fn connection_page(
    scope: &WorkScope<'_>,
    after: Option<&ScopedCursor<AgentId>>,
    limit: u16,
) -> Result<PageRequest, SandboxStoreError> {
    let current = after.map(|cursor| scope.accepts_cursor(cursor));
    if !startup_page_accepted(limit, MAX_PAGE_SIZE, current) {
        return Err(SandboxStoreError::InvalidPage);
    }
    PageRequest::new(limit, after.map(|cursor| cursor.after.to_string()))
}

/// Give every connection of a page the shard of its Sandbox and the placement of the search.
// formal: blocked — Name each connection by its own Sandbox and the placement of the search. | Rust String and iterator | Order, identity and next position are kept. | agent_due_work::a_connection_page_keeps_its_placement
pub fn placed_connections(
    scope: &WorkScope<'_>,
    page: Page<AgentConnectionRecoveryCandidate>,
) -> DuePage<AgentConnectionRecoveryCandidate, AgentId> {
    let placement_revision = scope.placement_revision;
    let placed = page.items.into_iter().map(|id| ScopedCandidate {
        shard_id: sandbox_shard_id(id.sandbox_id.as_str()),
        sandbox_id: id.sandbox_id.clone(),
        placement_revision,
        id,
    });
    DuePage {
        candidates: placed.collect(),
        next: page.next.map(|id| ScopedCursor {
            placement_revision,
            after: AgentId(id),
        }),
    }
}

// formal: blocked — Report a driver failure with its text. | Rust formatting | The text of the driver is kept. | agent_due_work::a_failed_search_is_not_an_empty_one
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
