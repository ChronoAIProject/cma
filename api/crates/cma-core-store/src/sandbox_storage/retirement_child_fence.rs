//! Parent fence shared by child writes and the Sandbox retirement seal.

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub mod rules;
pub use rules::ACTION_FIELD;
use rules::{child_fence_parent_result, child_fence_query, child_fence_write_result};

impl CoreStore {
    /// Fence publication of a new child obligation on the caller's transaction.
    // formal: core — Execute the checked parent guard and fall back to the checked same-parent read on the original session. | MongoDB update and read | Preserve the driver error and original schema expansion. | rules::child_fence_query, rules::child_fence_write_result, rules::child_fence_parent_result
    pub async fn fence_retirement_obligation(
        &self,
        sandbox: &str,
        session: &mut ClientSession,
        work_query: fn(Document) -> Document,
    ) -> mongodb::error::Result<bool> {
        let plan = child_fence_query(sandbox, DOCUMENT_SCHEMA_VERSION);
        let rows = self.sandboxes();
        let (parent_field, parent_id) = plan.parent;
        let (schema_field, schema) = plan.schema;
        let (exists, absent) = plan.exists;
        let (status, excluded, [retiring, retired]) = plan.status;
        let (increment, fence_field, delta) = plan.update;
        let result = rows
            .update_one(
                work_query(doc! {
                    parent_field: parent_id,
                    schema_field: schema,
                    (plan.action): { exists: absent },
                    (plan.seal): { exists: absent },
                    status: { excluded: [retiring, retired] },
                }),
                doc! { increment: { fence_field: delta } },
            )
            .session(&mut *session)
            .await;
        if child_fence_write_result(result.map(|receipt| receipt.matched_count))? {
            return Ok(true);
        }

        let (id_projection, include) = plan.projection;
        let parent = rows
            .find_one(doc! { parent_field: parent_id })
            .projection(doc! { id_projection: include })
            .session(session)
            .await;
        child_fence_parent_result(parent)
    }
}
