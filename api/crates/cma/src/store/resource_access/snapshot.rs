use futures_util::future::BoxFuture;
use layer2_core::resource_access::{ResourceAccessSnapshot, ResourceTarget};
use mongodb::ClientSession;

use super::super::{sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox};
use super::{snapshot_lineage, snapshot_lineage::SandboxReader, ReadError};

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
    let (lineage, policy, shares) = snapshot_lineage::read_initial_with_shares(
        store,
        target,
        session,
        snapshot_session,
        observe_absence,
        read_parent,
    )
    .await?;
    let snapshot = ResourceAccessSnapshot {
        lineage,
        policy,
        shares,
    };
    snapshot.scope(target)?;
    Ok(snapshot)
}
