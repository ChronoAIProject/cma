//! Explicit parent filters and final Agent fences share bounded snapshot reads.
use super::*;
use crate::store::resource_access::{records, snapshot_lineage};
use cma_access::{
    store_inventory::inventory_fence_count_allowed,
    store_snapshot::{parent_inventory_rows_allowed, ParentInventoryRows},
};
use layer2_core::resource_access::{PersonalAgentInventoryFence, ResourceTarget};

pub(in crate::store) async fn fence(
    store: &MongoSandboxStore,
    agents: &[Agent],
    parents: &[ResourceTarget],
) -> Result<PersonalAgentInventoryFence, ResourceAccessStoreError> {
    if !inventory_fence_count_allowed(agents.len())
        || agents
            .windows(2)
            .any(|pair| pair[0].id.as_str() >= pair[1].id.as_str())
    {
        return Err(ResourceAccessStoreError::Invalid);
    }
    let pipeline = cma_access::store_inventory::plan_parents(
        &snapshot_lineage::LineageCollections::from(store).names(),
        store.resource_shares.name(),
        parents,
    )
    .ok_or(ResourceAccessStoreError::Invalid)?;
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|_| ResourceAccessStoreError::Unavailable)?;
    let mut sources = Sources {
        lineage: vec![Vec::new(); parents.len()],
        shares: vec![Vec::new(); parents.len()],
    };
    let current = read_with_sources(store, agents, &mut session, pipeline, |kind, document| {
        sources.insert(kind, document)
    })
    .await
    .map_err(error)?;
    if current.len() != agents.len()
        || current
            .iter()
            .zip(agents)
            .any(|(row, selected)| row.lineage.agent.as_ref() != Some(selected))
    {
        return Err(ResourceAccessStoreError::Conflict);
    }
    let mut snapshots = Vec::new();
    for ((target, lineage), shares) in parents.iter().zip(sources.lineage).zip(sources.shares) {
        let (lineage, policy) = snapshot_lineage::decode(target, lineage)?;
        let shares = shares
            .iter()
            .map(|document| records::read_share(&lineage.sandbox.id, document))
            .collect::<Result<Vec<_>, _>>()?;
        let snapshot = ResourceAccessSnapshot {
            lineage,
            policy,
            shares,
        };
        snapshot.scope(target)?;
        snapshots.push(snapshot);
    }
    Ok(PersonalAgentInventoryFence {
        agents: current,
        parents: snapshots,
    })
}

struct Sources {
    lineage: Vec<Vec<Document>>,
    shares: Vec<Vec<Document>>,
}
impl Sources {
    fn insert(&mut self, kind: &str, document: Document) -> Result<(), ResourceAccessStoreError> {
        let parts = kind.split('_').collect::<Vec<_>>();
        let ["parent", index, kind] = parts.as_slice() else {
            return Err(ResourceAccessStoreError::Corrupt);
        };
        let index = index
            .parse::<usize>()
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        let (source, rows_kind) = match *kind {
            "lineage" => (&mut self.lineage, ParentInventoryRows::Ancestry),
            "shares" => (&mut self.shares, ParentInventoryRows::Shares),
            _ => return Err(ResourceAccessStoreError::Corrupt),
        };
        let rows = source
            .get_mut(index)
            .ok_or(ResourceAccessStoreError::Corrupt)?;
        rows.push(document);
        if !parent_inventory_rows_allowed(rows_kind, rows.len()) {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        Ok(())
    }
}
