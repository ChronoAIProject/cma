use futures_util::future::BoxFuture;
use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceTarget,
};
use mongodb::bson::doc;
use mongodb::ClientSession;

use super::super::{
    sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox, snapshot_collection::collection,
};
use super::{records, snapshot_lineage, snapshot_lineage::SandboxReader, ReadError};

pub(super) async fn read(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
) -> Result<ResourceAccessSnapshot, ReadError> {
    read_in_transaction(store, target, session, read_sandbox).await
}

pub(in crate::store) async fn read_in_transaction(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
    read_parent: SandboxReader,
) -> Result<ResourceAccessSnapshot, ReadError> {
    read_with_sandbox(store, target, session, false, false, read_parent).await
}

pub(super) async fn read_with_concern(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
    snapshot_session: bool,
    observe_absence: bool,
) -> Result<ResourceAccessSnapshot, ReadError> {
    read_with_sandbox(
        store,
        target,
        session,
        snapshot_session,
        observe_absence,
        read_sandbox,
    )
    .await
}

fn read_with_sandbox<'a>(
    store: &'a MongoSandboxStore,
    target: &'a ResourceTarget,
    session: &'a mut ClientSession,
    snapshot_session: bool,
    observe_absence: bool,
    read_parent: SandboxReader,
) -> BoxFuture<'a, Result<ResourceAccessSnapshot, ReadError>> {
    // Keep the lineage and share query future out of the authorization frames.
    Box::pin(read_lineage_and_shares(
        store,
        target,
        session,
        snapshot_session,
        observe_absence,
        read_parent,
    ))
}

async fn read_lineage_and_shares(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
    snapshot_session: bool,
    observe_absence: bool,
    read_parent: SandboxReader,
) -> Result<ResourceAccessSnapshot, ReadError> {
    let (lineage, policy) = snapshot_lineage::read_initial(
        store.into(),
        target,
        session,
        snapshot_session,
        observe_absence,
        read_parent,
    )
    .await?;
    let sandbox_id = lineage.sandbox.id.clone();
    let mut selectors = vec![doc! {"selector_kind":"sandbox","selector_id":sandbox_id.as_str()}];
    if let Some(agent) = &lineage.agent {
        selectors.push(doc! {"selector_kind":"agent","selector_id":agent.id.as_str()});
    }
    let shares_collection = collection(&store.resource_shares, snapshot_session);
    let mut cursor = shares_collection
        .find(doc! {"sandbox_id":sandbox_id.as_str(),"revoked":false,"$or":selectors})
        .sort(doc! {"_id": 1})
        .limit(layer2_core::resource_access::MAX_ACTIVE_RESOURCE_SHARES as i64 + 1)
        .session(&mut *session)
        .await?;
    let mut shares = Vec::new();
    while cursor.advance(&mut *session).await? {
        let document = cursor.deserialize_current()?;
        shares.push(records::read_share(&sandbox_id, &document)?);
        if shares.len() > layer2_core::resource_access::MAX_ACTIVE_RESOURCE_SHARES {
            return Err(ResourceAccessStoreError::Capacity.into());
        }
    }
    let snapshot = ResourceAccessSnapshot {
        lineage,
        policy,
        shares,
    };
    snapshot.scope(target)?;
    Ok(snapshot)
}
