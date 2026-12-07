//! One fresh snapshot fences every selected personal Sandbox before release.
use std::collections::BTreeMap;
use std::time::Duration;

use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceLineage, ResourcePolicyRecord,
    ResourceSelector, ResourceShare, ResourceTarget, MAX_ACTIVE_RESOURCE_SHARES,
};
use layer2_core::sandbox::{store::MAX_PAGE_SIZE, Sandbox};
use layer2_core::SandboxId;
use mongodb::bson::doc;

use crate::store::resource_access::{records, ReadError};
use crate::store::sandbox_mongo::{is_transient, MongoSandboxStore, TRANSACTION_ATTEMPTS};
use crate::store::sandboxes::read_sandbox;
use crate::store::snapshot_collection::collection;

pub(in crate::store::resource_access) async fn fence(
    store: &MongoSandboxStore,
    sandboxes: &[Sandbox],
) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
    if sandboxes.is_empty() {
        return Ok(Vec::new());
    }
    if sandboxes.len() > usize::from(MAX_PAGE_SIZE) + 1
        || sandboxes
            .windows(2)
            .any(|pair| pair[0].id.as_str() >= pair[1].id.as_str())
    {
        return Err(ResourceAccessStoreError::Invalid);
    }
    for _ in 0..TRANSACTION_ATTEMPTS {
        match read_once(store, sandboxes).await {
            Ok(snapshots) => return Ok(snapshots),
            Err(ReadError::Domain(error)) => return Err(error),
            Err(ReadError::Driver(error)) if is_transient(&error) => continue,
            Err(ReadError::Driver(_)) => return Err(ResourceAccessStoreError::Unavailable),
        }
    }
    Err(ResourceAccessStoreError::Unavailable)
}

async fn read_once(
    store: &MongoSandboxStore,
    sandboxes: &[Sandbox],
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    let timeout = Duration::from_secs(3);
    let ids: Vec<&str> = sandboxes
        .iter()
        .map(|sandbox| sandbox.id.as_str())
        .collect();
    let mut session = store.client.start_session().snapshot(true).await?;

    let sandbox_collection = collection(&store.sandboxes, true);
    let mut cursor = sandbox_collection
        .find(doc! { "_id": { "$in": &ids } })
        .sort(doc! { "_id": 1 })
        .limit(ids.len() as i64 + 1)
        .max_time(timeout)
        .session(&mut session)
        .await?;
    let mut current_sandboxes: BTreeMap<String, Sandbox> = BTreeMap::new();
    while cursor.advance(&mut session).await? {
        let sandbox = read_sandbox(&cursor.deserialize_current()?)
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        if current_sandboxes
            .insert(sandbox.id.to_string(), sandbox)
            .is_some()
        {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
    }
    if current_sandboxes.len() != ids.len() {
        return Err(ResourceAccessStoreError::NotFound.into());
    }

    let policy_collection = collection(&store.resource_policies, true);
    let mut cursor = policy_collection
        .find(doc! { "_id": { "$in": &ids } })
        .sort(doc! { "_id": 1 })
        .limit(ids.len() as i64 + 1)
        .max_time(timeout)
        .session(&mut session)
        .await?;
    let mut policies: BTreeMap<String, ResourcePolicyRecord> = BTreeMap::new();
    while cursor.advance(&mut session).await? {
        let policy = records::read_policy(&cursor.deserialize_current()?)?;
        if policies
            .insert(policy.sandbox_id.to_string(), policy)
            .is_some()
        {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
    }

    let share_limit = ids.len() * (MAX_ACTIVE_RESOURCE_SHARES + 1);
    let share_collection = collection(&store.resource_shares, true);
    let mut cursor = share_collection
        .find(doc! {
            "sandbox_id": { "$in": &ids },
            "revoked": false,
            "selector_kind": "sandbox",
            "selector_id": { "$in": &ids },
        })
        .sort(doc! { "_id": 1 })
        .limit(share_limit as i64 + 1)
        .max_time(timeout)
        .session(&mut session)
        .await?;
    let mut shares_by_sandbox: BTreeMap<String, Vec<ResourceShare>> = BTreeMap::new();
    let mut total_shares = 0_usize;
    while cursor.advance(&mut session).await? {
        total_shares += 1;
        if total_shares > share_limit {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
        let document = cursor.deserialize_current()?;
        let parent = document
            .get_str("sandbox_id")
            .map_err(|_| ResourceAccessStoreError::Corrupt)?
            .to_owned();
        let share = records::read_share(&SandboxId(parent.clone()), &document)?;
        let ResourceSelector::Sandbox { sandbox_id } = &share.selector else {
            return Err(ResourceAccessStoreError::Corrupt.into());
        };
        if sandbox_id.as_str() != parent {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        let entry = shares_by_sandbox.entry(parent).or_default();
        entry.push(share);
        if entry.len() > MAX_ACTIVE_RESOURCE_SHARES {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
    }

    let mut snapshots = Vec::with_capacity(sandboxes.len());
    for selected in sandboxes {
        let sandbox = current_sandboxes
            .remove(selected.id.as_str())
            .ok_or(ResourceAccessStoreError::NotFound)?;
        let policy = policies.remove(selected.id.as_str());
        let shares = shares_by_sandbox
            .remove(selected.id.as_str())
            .unwrap_or_default();
        let target = ResourceTarget::Sandbox {
            sandbox_id: selected.id.clone(),
        };
        let snapshot = ResourceAccessSnapshot {
            lineage: ResourceLineage {
                sandbox,
                workspace: None,
                worktree: None,
                agent: None,
            },
            policy,
            shares,
        };
        snapshot.scope(&target)?;
        snapshots.push(snapshot);
    }
    Ok(snapshots)
}
