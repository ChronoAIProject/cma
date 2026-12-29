//! Startup binding and switch checkpoint integration for activity persistence.

use std::time::Duration;

use cma_platform::{activity::ActivityRecord, runtime_switches::SwitchFailure};
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, DateTime},
    Client, Database,
};

use super::{
    durability::majority_collection,
    migrations::activity_audit_index,
    schema::{Contract, StartupObserver},
};

pub use cma_platform::activity_storage::mongo::MongoActivityStore;
pub(super) use cma_platform::activity_storage::mongo::{ActivityDoc, ACTIVITY};
pub(in crate::store) mod schema;

#[cfg(test)]
pub(crate) async fn open(
    client: &Client,
    database: &str,
    retention: Duration,
) -> Result<MongoActivityStore, StoreError> {
    open_with_schema(
        client,
        database,
        retention,
        &mut StartupObserver::new(Default::default()),
    )
    .await
}

pub(super) async fn open_with_schema(
    client: &Client,
    database: &str,
    retention: Duration,
    observer: &mut StartupObserver,
) -> Result<MongoActivityStore, StoreError> {
    let database = client.database(database);
    let assessment = observer
        .assess(Contract::Activity, schema::inspect(&database, retention))
        .await?;
    tracing::info!(
        audit_index_ready = assessment.capability.audit,
        global_page_index_ready = assessment.capability.global,
        "Activity query index observation"
    );
    Ok(MongoActivityStore::bind(
        &database,
        retention,
        assessment.capability.global,
        assessment
            .capability
            .audit
            .then(|| (activity_audit_index::INDEX, activity_audit_index::filter())),
    ))
}

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "runtime composition is provided by the dependent refresh slice"
    )
)]
pub(super) async fn insert_runtime_switch_activity(
    database: &Database,
    record: &ActivityRecord,
    committed_at_ms: i64,
) -> Result<(), SwitchFailure> {
    let entries = majority_collection::<ActivityDoc>(database, ACTIVITY);
    let entry = ActivityDoc::from_record_at(record, DateTime::from_millis(committed_at_ms));
    match entries.insert_one(entry).await {
        Ok(_) => Ok(()),
        Err(error) if cma_kit_mongo::transactions::is_duplicate_key(&error) => {
            // Another projector may have inserted the deterministic ID. Verify
            // majority visibility before allowing its checkpoint to advance.
            match entries.find_one(doc! {"_id": &record.id.0}).await {
                Ok(Some(_)) => Ok(()),
                Ok(None) => Err(SwitchFailure::Unavailable),
                Err(error) => Err(super::runtime_switches::unavailable(
                    "activity_replay_read",
                    &error,
                )),
            }
        }
        Err(error) => Err(super::runtime_switches::unavailable(
            "activity_project",
            &error,
        )),
    }
}
