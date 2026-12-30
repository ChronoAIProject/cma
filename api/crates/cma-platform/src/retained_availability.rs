//! Preserve instance scheduling policy after an explicitly authorized catalogue cleanup.
use cma_kit_mongo::majority_collection;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use crate::rules::{
    retained_availability_action, settings_fence_matched, RetainedAvailabilityAction,
};

#[derive(Debug, thiserror::Error)]
pub enum RetainedAvailabilityError {
    #[error(transparent)]
    Driver(#[from] mongodb::error::Error),
    #[error("retained Sandbox availability identity is invalid")]
    Corrupt,
    #[error("retained Sandbox availability changed")]
    Conflict,
}

// formal: blocked — MongoDB and the active BSON codec supply the retained row and fence receipt. | rules::retained_availability_action, rules::settings_fence_matched
pub async fn keep_alive(
    database: &Database,
    id: &str,
    identity: (&str, &str, &str),
    require_version: fn(&Document) -> Result<(), String>,
    session: &mut ClientSession,
) -> Result<bool, RetainedAvailabilityError> {
    let rows = majority_collection::<Document>(database, "sandbox_retained_availability");
    let Some(row) = rows
        .find_one(doc! {"_id":id})
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    require_version(&row).map_err(|_| RetainedAvailabilityError::Corrupt)?;
    let observed = (
        row.get_str("owner").ok(),
        row.get_str("sandbox_created_at").ok(),
        row.get_str("profile_id").ok(),
    );
    match retained_availability_action(identity, observed, row.get_bool("always_keep_alive").ok()) {
        RetainedAvailabilityAction::Corrupt => return Err(RetainedAvailabilityError::Corrupt),
        RetainedAvailabilityAction::KeepAlive => return Ok(true),
        RetainedAvailabilityAction::Fence => {}
    }
    let changed = rows
        .update_one(row, doc! {"$inc":{"inactivity_fence":1_i64}})
        .session(session)
        .await?;
    if !settings_fence_matched(changed.matched_count) {
        return Err(RetainedAvailabilityError::Conflict);
    }
    Ok(false)
}
