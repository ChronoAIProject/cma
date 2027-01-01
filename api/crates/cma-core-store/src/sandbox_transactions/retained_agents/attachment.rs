//! Remove the attachment of an Agent whose old receiver is gone.

use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::guarded::{check_fence, lifecycle_admission_filter, TransitionOutcome};
use crate::sandbox_transactions::{conflict, corrupt, ApplyError};
use crate::CoreStore;
use cma_kit_mongo::signed;
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};

use super::rules::{agent_write_applied, attachment_miss, attachment_write};
use super::ATTACHMENT;

/// The exact Agent whose attachment may be removed.
// formal: blocked — Bind the write to the published Agent, its status and the fence of its child. | BSON | The filter is encoded by the guarded write. Its lifecycle fields come from guarded::rules::lifecycle_schema. | retained_agents::only_the_published_agent_loses_its_attachment
#[doc(hidden)]
pub fn attachment_filter(after: &Agent, child_fence: u64) -> Result<Document, ApplyError> {
    Ok(lifecycle_admission_filter(
        after.id.as_str(),
        Some(child_fence),
        after.status.name(),
        doc! {
            "sandbox_id": after.sandbox_id.as_str(),
            "owner": after.owner.as_str(),
            "revision": signed(after.revision, "Agent revision").map_err(corrupt)?,
        },
    )?)
}

impl CoreStore {
    /// Clear the old receiver only under the exact child fence and the
    /// already published Agent revision in the caller's transaction.
    // formal: core — Go on only after the attachment was removed. | sandbox_transactions::retained_agents::rules::agent_write_applied
    #[doc(hidden)]
    pub async fn clear_agent_attachment(
        &self,
        scope: &mut TransactionScope<'_>,
        after: &Agent,
        child_fence: u64,
    ) -> Result<(), ApplyError> {
        let outcome = self
            .remove_agent_attachment(scope, after, child_fence)
            .await?;
        if agent_write_applied(outcome) {
            Ok(())
        } else {
            Err(conflict())
        }
    }

    /// Remove the attachment, or say why the Agent did not match.
    // formal: blocked — Write once, and read the fence only after a miss. | MongoDB transaction | Decided by sandbox_transactions::retained_agents::rules::attachment_write and sandbox_transactions::retained_agents::rules::attachment_miss. | retained_agents::a_missed_write_names_its_fence
    #[doc(hidden)]
    pub async fn remove_agent_attachment(
        &self,
        scope: &mut TransactionScope<'_>,
        after: &Agent,
        child_fence: u64,
    ) -> Result<TransitionOutcome, ApplyError> {
        let agents = self.agents();
        let filter = attachment_filter(after, child_fence)?;
        let written = scope
            .update_one(&agents, filter, doc! {"$unset": {ATTACHMENT: ""}})
            .await
            .map_err(ApplyError::Driver)?;
        if let Some(applied) = attachment_write(written.matched_count) {
            return Ok(applied);
        }
        let fence = check_fence(&agents, scope.session(), after.id.as_str(), child_fence).await?;
        Ok(attachment_miss(fence))
    }
}
