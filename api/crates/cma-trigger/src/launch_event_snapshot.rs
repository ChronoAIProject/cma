//! Read an event page only after locating the owned Launch in the same snapshot.

use layer2_core::ids::LaunchId;
use layer2_core::trigger_domain::{LaunchEvent, LaunchStoreError};
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection};

use crate::launch_store_event_log;
use crate::launch_store_event_log_rules::require_owned_event_head;

// formal: core — Require the exact owned Launch event head before reading its history. | launch_store_event_log_rules::require_owned_event_head
pub async fn read(
    events: &Collection<Document>,
    id: &LaunchId,
    owned_head: Option<u64>,
    after: u64,
    limit: u16,
    session: &mut ClientSession,
) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    let head = require_owned_event_head(owned_head, LaunchStoreError::NotFound)?;
    launch_store_event_log::events(events, id, head, after, limit, session).await
}
