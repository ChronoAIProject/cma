//! CMA collection and record projection for Access's personal inventory query.
use super::*;
use crate::store::resource_access::snapshot_lineage::LineageCollections;
use cma_access::store_inventory::{self, AgentInventoryKey};

pub(in crate::store) use cma_access::store_inventory::frame;

pub(super) fn plan(store: &MongoSandboxStore, agents: &[Agent], captured: bool) -> Vec<Document> {
    plan_from(store.into(), store.resource_shares.name(), agents, captured)
}

pub(super) fn plan_from(
    collections: LineageCollections<'_>,
    shares_collection: &str,
    agents: &[Agent],
    captured: bool,
) -> Vec<Document> {
    let keys: Vec<_> = agents
        .iter()
        .map(|agent| AgentInventoryKey {
            id: agent.id.as_str(),
            sandbox_id: agent.sandbox_id.as_str(),
            workspace_id: agent.workspace_id.as_str(),
            worktree_id: agent.worktree_id.as_str(),
        })
        .collect();
    store_inventory::plan(&collections.names(), shares_collection, &keys, captured)
}
