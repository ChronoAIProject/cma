//! Project committed runtime switch changes into the majority Activity collection.

use cma_kit_mongo::{majority_collection, transactions::is_duplicate_key};
use mongodb::{
    bson::{doc, DateTime},
    Database,
};

use super::mongo::{ActivityDoc, ACTIVITY};
use crate::{
    activity::ActivityRecord,
    rules::{switch_activity_followup, SwitchActivityFollowup},
    runtime_switches::SwitchFailure,
    switch_storage::mongo::unavailable,
};

/// Finish an Activity insert or confirm that the deterministic ID is majority visible.
// formal: blocked — The MongoDB driver provides the insert receipt and majority readback. | rules::switch_activity_followup, cma_kit_mongo::transactions::rules::duplicate_key
pub async fn insert_runtime_switch_activity(
    database: &Database,
    record: &ActivityRecord,
    committed_at_ms: i64,
) -> Result<(), SwitchFailure> {
    let entries = majority_collection::<ActivityDoc>(database, ACTIVITY);
    let entry = ActivityDoc::from_record_at(record, DateTime::from_millis(committed_at_ms));
    let inserted = entries.insert_one(entry).await;
    let duplicate = inserted.as_ref().err().map(is_duplicate_key);
    match switch_activity_followup(duplicate) {
        SwitchActivityFollowup::Complete => Ok(()),
        SwitchActivityFollowup::Confirm => {
            let observed = entries
                .find_one(doc! {"_id": &record.id.0})
                .await
                .map_err(|error| unavailable("activity_replay_read", &error))?;
            observed.map(|_| ()).ok_or(SwitchFailure::Unavailable)
        }
        SwitchActivityFollowup::Refuse => inserted
            .map(|_| ())
            .map_err(|error| unavailable("activity_project", &error)),
    }
}
