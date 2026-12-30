//! Parent fence shared by child writes and the Sandbox retirement seal.

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub mod rules;
use rules::{child_fence_step, FenceObservation, FenceStep};

pub const ACTION_FIELD: &str = "native_retirement_action_v1";
const CHILD_WRITE_FENCE: &str = "native_retirement_writer_fence";

impl CoreStore {
    /// Fence publication of a new child obligation on the caller's transaction.
    // formal: blocked — Use MongoDB's acknowledgement and an exact parent read on the original session for child_fence_step.
    pub async fn fence_retirement_obligation(
        &self,
        sandbox: &str,
        session: &mut ClientSession,
        work_query: fn(Document) -> Document,
    ) -> mongodb::error::Result<bool> {
        let rows = self.sandboxes();
        let result = rows
            .update_one(
                work_query(doc! {
                    "_id": sandbox,
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    (ACTION_FIELD): { "$exists": false },
                    "retirement_seal": { "$exists": false },
                    "status": { "$nin": ["retiring", "retired"] },
                }),
                doc! { "$inc": { (CHILD_WRITE_FENCE): 1_i64 } },
            )
            .session(&mut *session)
            .await?;
        if matches!(
            child_fence_step(FenceObservation::WriteMatched(result.matched_count)),
            FenceStep::Allow
        ) {
            return Ok(true);
        }
        let parent = rows
            .find_one(doc! { "_id": sandbox })
            .projection(doc! { "_id": 1 })
            .session(session)
            .await?;
        Ok(matches!(
            child_fence_step(FenceObservation::ParentPresent(parent.is_some())),
            FenceStep::Allow
        ))
    }
}
