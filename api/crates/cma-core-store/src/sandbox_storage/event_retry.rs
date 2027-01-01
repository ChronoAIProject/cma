use super::{event_records::read_event, event_rules::sandbox_retry_cursor, records::signed};
use crate::CoreStore;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

impl CoreStore {
    // formal: core — Return the earliest retry failure after the last recorded progress. | MongoDB driver and cursor order | Preserve the time floor, event kinds and original sequence sort on both reads. | sandbox_storage::event_rules::sandbox_retry_cursor
    pub async fn lifecycle_retry_started_at(
        &self,
        sandbox_id: &SandboxId,
        admitted_at: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        let base = doc! {
            "sandbox_id": sandbox_id.as_str(),
            "record.appended_at": { "$gte": admitted_at },
            "record.kind.step.kind": "run_lifecycle_operation",
        };
        let mut progress_query = base.clone();
        progress_query.insert("record.kind.type", "work_step_completed");
        let events = self.sandbox_events();
        let latest_progress = events
            .find_one(progress_query)
            .sort(doc! { "seq": -1 })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let after = sandbox_retry_cursor(
            latest_progress
                .as_ref()
                .map(read_event)
                .transpose()?
                .map(|event| event.seq),
        );
        let after = signed(after, "sandbox event sequence").map_err(SandboxStoreError::Corrupt)?;
        let mut failure_query = base;
        failure_query.insert("seq", doc! { "$gt": after });
        failure_query.insert("record.kind.type", "work_step_failed");
        events
            .find_one(failure_query)
            .sort(doc! { "seq": 1 })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .as_ref()
            .map(read_event)
            .transpose()
            .map(|event| event.map(|event| event.appended_at))
    }
}
