//! One fresh snapshot fences every selected personal Sandbox before release.
use std::collections::BTreeMap;
use std::time::Duration;

use cma_access::{
    store_inventory::{
        inventory_fence_count_allowed, plan_sandbox_fence, sandbox_fence_shares_allowed,
    },
    store_snapshot::active_shares_allowed,
};
use layer2_core::resource_access::{
    PersonalSandboxFence, PersonalSandboxFenceRoot, ResourceAccessStoreError, ResourcePolicyRecord,
    ResourceSelector, ResourceShare, ResourceTarget,
};
use layer2_core::sandbox::Sandbox;
use layer2_core::SandboxId;
use mongodb::bson::{Bson, Document};

use crate::store::resource_access::{records, ReadError};
use crate::store::sandbox_mongo::{
    i64_field_matches, is_transient, record_bson, signed, string_field_matches, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use crate::store::snapshot_collection::collection;

pub(in crate::store::resource_access) async fn fence(
    store: &MongoSandboxStore,
    sandboxes: &[Sandbox],
) -> Result<Vec<PersonalSandboxFence>, ResourceAccessStoreError> {
    if sandboxes.is_empty() {
        return Ok(Vec::new());
    }
    if !inventory_fence_count_allowed(sandboxes.len())
        || sandboxes
            .windows(2)
            .any(|pair| pair[0].id.as_str() >= pair[1].id.as_str())
    {
        return Err(ResourceAccessStoreError::Invalid);
    }
    for _ in 0..TRANSACTION_ATTEMPTS {
        match read_once(store, sandboxes).await {
            Ok(fences) => return Ok(fences),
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
) -> Result<Vec<PersonalSandboxFence>, ReadError> {
    let timeout = Duration::from_secs(3);
    let ids: Vec<&str> = sandboxes
        .iter()
        .map(|sandbox| sandbox.id.as_str())
        .collect();
    let (pipeline, _, batch_size) = plan_sandbox_fence(
        store.resource_policies.name(),
        store.resource_shares.name(),
        &ids,
    )
    .ok_or(ResourceAccessStoreError::Invalid)?;
    let mut session = store.client.start_session().snapshot(true).await?;
    let sandbox_collection = collection(&store.sandboxes, true);
    let mut cursor = sandbox_collection
        .aggregate(pipeline)
        .batch_size(batch_size)
        .max_time(timeout)
        .session(&mut session)
        .await?;

    let mut current_sandboxes: BTreeMap<String, PersonalSandboxFenceRoot> = BTreeMap::new();
    let mut policies: BTreeMap<String, ResourcePolicyRecord> = BTreeMap::new();
    let mut shares_by_sandbox: BTreeMap<String, Vec<ResourceShare>> = BTreeMap::new();
    let mut total_shares = 0_usize;
    let mut pending_kind: Option<String> = None;

    let mut consume = |kind: &str, document: Document| -> Result<(), ResourceAccessStoreError> {
        match kind {
            "sandbox" => {
                let sandbox = read_sandbox_fence_root(&document)?;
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
                if !sandbox_fence_shares_allowed(ids.len(), total_shares) {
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
                if !active_shares_allowed(entry.len()) {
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

    let mut fences = Vec::with_capacity(sandboxes.len());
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
        let fence = PersonalSandboxFence {
            sandbox,
            policy,
            shares,
        };
        fence.scope(&target)?;
        fences.push(fence);
    }
    Ok(fences)
}

fn read_sandbox_fence_root(
    document: &Document,
) -> Result<PersonalSandboxFenceRoot, ResourceAccessStoreError> {
    if crate::store::sandbox_quarantine::contains(document)
        || crate::store::work_schema::require(document).is_err()
    {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    let record = document
        .get_document("record")
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let root: PersonalSandboxFenceRoot = mongodb::bson::deserialize_from_document(record.clone())
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let revision =
        signed(root.revision, "sandbox revision").map_err(|_| ResourceAccessStoreError::Corrupt)?;
    let status = record_bson(&root.status).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    if root.revision == 0
        || layer2_core::seconds_from_rfc3339(&root.created_at).is_none()
        || !string_field_matches(document, "_id", root.id.as_str())
        || !string_field_matches(document, "owner", root.owner.as_str())
        || document.get("status") != Some(&status)
        || !i64_field_matches(document, "revision", revision)
    {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    Ok(root)
}
