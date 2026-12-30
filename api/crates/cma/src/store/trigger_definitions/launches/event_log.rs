//! Open the existing Launch snapshots and delegate event-log operations.

use cma_trigger::launch_store_event_log;
use layer2_core::ids::{LaunchId, SubjectId};
use layer2_core::trigger_domain::{Launch, LaunchEvent, LaunchStoreError};
use mongodb::ClientSession;

use super::queries::{self, ReadError};
use super::{unavailable, MongoTriggerDefinitionStore};

pub(super) async fn events(
    store: &MongoTriggerDefinitionStore,
    id: &LaunchId,
    owner: &SubjectId,
    after: u64,
    limit: u16,
) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    launch_store_event_log::validate_limit(limit)?;
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let launch = queries::snapshot_owned_launch(store, id, owner, &mut session)
        .await?
        .ok_or(LaunchStoreError::NotFound)?;
    launch_store_event_log::events(
        &store.launch_data.events,
        id,
        launch.event_head,
        after,
        limit,
        &mut session,
    )
    .await
}

pub(super) async fn verify_snapshot(
    store: &MongoTriggerDefinitionStore,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), LaunchStoreError> {
    launch_store_event_log::verify_snapshot(&store.launch_data.events, launch, session).await
}

pub(super) async fn verify_in_session(
    store: &MongoTriggerDefinitionStore,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), ReadError> {
    launch_store_event_log::verify_in_session(&store.launch_data.events, launch, session).await
}

pub(super) async fn exists_in_session(
    store: &MongoTriggerDefinitionStore,
    id: &LaunchId,
    session: &mut ClientSession,
) -> Result<bool, ReadError> {
    launch_store_event_log::exists_in_session(&store.launch_data.events, id, session).await
}

pub(super) async fn snapshot_matches(
    store: &MongoTriggerDefinitionStore,
    launch: &Launch,
    expected: &[LaunchEvent],
    session: &mut ClientSession,
) -> Result<bool, LaunchStoreError> {
    launch_store_event_log::snapshot_matches(&store.launch_data.events, launch, expected, session)
        .await
}
