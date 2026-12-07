//! One fresh snapshot fences every selected personal Sandbox before release.
use std::collections::BTreeMap;
use std::time::Duration;

use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceLineage, ResourcePolicyRecord,
    ResourceSelector, ResourceShare, ResourceTarget, MAX_ACTIVE_RESOURCE_SHARES,
};
use layer2_core::sandbox::{store::MAX_PAGE_SIZE, Sandbox};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};

use super::query::frame;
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
    let share_limit = ids.len() * (MAX_ACTIVE_RESOURCE_SHARES + 1);
    let mut session = store.client.start_session().snapshot(true).await?;

    let mut pipeline = vec![
        doc! { "$match": { "_id": { "$in": &ids } } },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$limit": ids.len() as i64 + 1 },
    ];
    pipeline.extend(frame("sandbox"));

    let mut policy_branch = vec![
        doc! { "$match": { "_id": { "$in": &ids } } },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$limit": ids.len() as i64 + 1 },
    ];
    policy_branch.extend(frame("policy"));
    pipeline.push(doc! { "$unionWith": {
        "coll": store.resource_policies.name(),
        "pipeline": policy_branch,
    } });

    let mut share_branch = vec![
        doc! { "$match": {
            "sandbox_id": { "$in": &ids },
            "revoked": false,
            "selector_kind": "sandbox",
            "selector_id": { "$in": &ids },
        } },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$limit": share_limit as i64 + 1 },
    ];
    share_branch.extend(frame("share"));
    pipeline.push(doc! { "$unionWith": {
        "coll": store.resource_shares.name(),
        "pipeline": share_branch,
    } });

    let sandbox_collection = collection(&store.sandboxes, true);
    let mut cursor = sandbox_collection
        .aggregate(pipeline)
        .batch_size((ids.len() * (3 + MAX_ACTIVE_RESOURCE_SHARES + 1) + 64) as u32)
        .max_time(timeout)
        .session(&mut session)
        .await?;

    let mut current_sandboxes: BTreeMap<String, Sandbox> = BTreeMap::new();
    let mut policies: BTreeMap<String, ResourcePolicyRecord> = BTreeMap::new();
    let mut shares_by_sandbox: BTreeMap<String, Vec<ResourceShare>> = BTreeMap::new();
    let mut total_shares = 0_usize;
    let mut pending_kind: Option<String> = None;

    let mut consume = |kind: &str, document: Document| -> Result<(), ResourceAccessStoreError> {
        match kind {
            "sandbox" => {
                let sandbox =
                    read_sandbox(&document).map_err(|_| ResourceAccessStoreError::Corrupt)?;
                if current_sandboxes
                    .insert(sandbox.id.to_string(), sandbox)
                    .is_some()
                {
                    return Err(ResourceAccessStoreError::Corrupt);
                }
            }
            "policy" => {
                let policy = records::read_policy(&document)?;
                if policies
                    .insert(policy.sandbox_id.to_string(), policy)
                    .is_some()
                {
                    return Err(ResourceAccessStoreError::Corrupt);
                }
            }
            "share" => {
                total_shares += 1;
                if total_shares > share_limit {
                    return Err(ResourceAccessStoreError::Capacity);
                }
                let parent = document
                    .get_str("sandbox_id")
                    .map_err(|_| ResourceAccessStoreError::Corrupt)?
                    .to_owned();
                let share = records::read_share(&SandboxId(parent.clone()), &document)?;
                let ResourceSelector::Sandbox { sandbox_id } = &share.selector else {
                    return Err(ResourceAccessStoreError::Corrupt);
                };
                if sandbox_id.as_str() != parent {
                    return Err(ResourceAccessStoreError::Corrupt);
                }
                let entry = shares_by_sandbox.entry(parent).or_default();
                entry.push(share);
                if entry.len() > MAX_ACTIVE_RESOURCE_SHARES {
                    return Err(ResourceAccessStoreError::Capacity);
                }
            }
            _ => return Err(ResourceAccessStoreError::Corrupt),
        }
        Ok(())
    };

    while cursor.advance(&mut session).await? {
        let mut document = cursor.deserialize_current()?;
        if let Some(kind) = pending_kind.take() {
            consume(&kind, document)?;
        } else {
            let value = document.remove("value");
            if document.len() != 1 {
                return Err(ResourceAccessStoreError::Corrupt.into());
            }
            let kind = document
                .get_str("personal_inventory_source")
                .map_err(|_| ResourceAccessStoreError::Corrupt)?
                .to_owned();
            match value {
                Some(Bson::Document(source)) => consume(&kind, source)?,
                None => pending_kind = Some(kind),
                _ => return Err(ResourceAccessStoreError::Corrupt.into()),
            }
        }
    }
    if pending_kind.is_some() {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    if current_sandboxes.len() != ids.len() {
        return Err(ResourceAccessStoreError::NotFound.into());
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
