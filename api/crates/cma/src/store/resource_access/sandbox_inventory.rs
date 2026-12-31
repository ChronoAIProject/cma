use super::super::{
    sandbox_mongo::{MongoSandboxStore, SANDBOXES},
    sandboxes::read_sandbox,
};
use super::{snapshot, ReadError};
use cma_access::store_discovery::{self, DiscoveryKind, DiscoveryScope as Scope, DiscoverySource};
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceAccessStoreError, ResourceTarget},
    sandbox::{store::PageRequest, OwnerSandboxQuery, Sandbox},
    SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use std::{collections::BTreeMap, time::Duration};

pub(super) async fn read(
    store: &MongoSandboxStore,
    organization: &SubjectId,
    query: &OwnerSandboxQuery,
    session: &mut ClientSession,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    read_scope(store, Scope::Organization(organization), query, session).await
}

pub(super) async fn read_shared(
    store: &MongoSandboxStore,
    recipient: &SubjectId,
    organizations: &[SubjectId],
    query: &OwnerSandboxQuery,
    session: &mut ClientSession,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    read_scope(
        store,
        Scope::Shared {
            recipient,
            organizations,
        },
        query,
        session,
    )
    .await
}

async fn read_scope(
    store: &MongoSandboxStore,
    scope: Scope<'_>,
    query: &OwnerSandboxQuery,
    session: &mut ClientSession,
) -> Result<Vec<ResourceAccessSnapshot>, ReadError> {
    PageRequest::new(query.page.limit, query.page.cursor.clone())
        .map_err(|_| ResourceAccessStoreError::Invalid)?;
    let mut filter = super::super::sandbox_quarantine::exclude(Document::new());
    if let Some(status) = query.status {
        filter.insert("status", status.name());
    }
    if query.exclude_retired {
        filter.insert("$and", vec![doc! { "status": { "$ne": "retired" } }]);
    }
    if let Some(cursor) = &query.page.cursor {
        filter.insert("_id", doc! {"$gt":cursor});
    }
    let limit = store_discovery::discovery_lookahead(query.page.limit);
    let mut candidates = BTreeMap::<String, Sandbox>::new();
    // Each indexed ownership or grant branch still reads independently in
    // this snapshot and returns a bounded, deduplicated prefix.
    for (source, pipeline) in store_discovery::plan(
        DiscoveryKind::Sandbox,
        &scope,
        SANDBOXES,
        &filter,
        query.page.limit,
    ) {
        let collection = match source {
            DiscoverySource::Owner => &store.resource_policies,
            DiscoverySource::SandboxShare | DiscoverySource::AgentShare => &store.resource_shares,
        };
        let mut cursor = collection
            .aggregate(pipeline)
            .max_time(Duration::from_secs(10))
            .session(&mut *session)
            .await?;
        while cursor.advance(&mut *session).await? {
            let sandbox = read_sandbox(&cursor.deserialize_current()?)
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            if let Some(previous) = candidates.insert(sandbox.id.to_string(), sandbox.clone()) {
                if previous != sandbox {
                    return Err(ResourceAccessStoreError::Corrupt.into());
                }
            }
        }
    }
    let mut items = Vec::new();
    for (id, candidate) in candidates.into_iter().take(limit as usize) {
        let value = snapshot::read(
            store,
            &ResourceTarget::Sandbox {
                sandbox_id: SandboxId(id),
            },
            session,
        )
        .await?;
        let sandbox = match &scope {
            Scope::Organization(organization) => value.organization_sandbox(organization)?,
            Scope::Shared {
                recipient,
                organizations,
            } => value.shared_sandbox(recipient, organizations)?,
        };
        if sandbox != &candidate {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        items.push(value);
    }
    Ok(items)
}
