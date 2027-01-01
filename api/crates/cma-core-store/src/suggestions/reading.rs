//! What a reader sees of a suggestion, and which Sandbox its result will fence.

use cma_kit_mongo::snapshot_collection;
use layer2_core::{
    sandbox::{
        agent_io::AnswerContext,
        suggestions::{SuggestionCompletion, SuggestionReading, SuggestionStatus, SuggestionWork},
        AgentReadError, Sandbox,
    },
    AgentId, SubjectId,
};
use mongodb::ClientSession;

use super::{
    context::{ContextError, SuggestionSource},
    rules::suggestion_has_result,
    unavailable,
};
use crate::{conversation_pending_approvals::snapshot_session, CoreStore};

impl CoreStore {
    /// Read the suggestion for one answer. The suggestion and both parents come from one snapshot.
    // formal: blocked — Show the stored suggestion with its current lineage. Without one there is no result. | MongoDB driver and Layer 2 suggestion | Decided by cma_sandbox_domain::suggestion::suggestion_result and suggestions::context::rules::suggestion_lineage_runs. | suggestion_context::a_reader_sees_one_snapshot
    pub async fn read_suggestion(
        &self,
        source: &impl SuggestionSource,
        owner: &SubjectId,
        agent: &AgentId,
        scope: &AnswerContext,
    ) -> Result<SuggestionReading, AgentReadError> {
        let mut session = self.suggestion_snapshot().await?;
        let rows = snapshot_collection(&self.suggestion_rows(), true);
        let Some(work) =
            Self::read_suggestion_work_from(&rows, owner, agent, scope, &mut session).await?
        else {
            return Ok(SuggestionReading {
                status: SuggestionStatus::Unavailable,
                set: None,
                observation: None,
            });
        };
        let lineage = self.current_suggestion_lineage(source, &work, &mut session, true);
        let lineage = lineage.await.map_err(ContextError::into_read_error)?;
        Ok(work.reading(lineage.is_some()))
    }

    /// Read the Sandbox that this result will fence. The snapshot has ended when the caller goes on.
    // formal: core — Read the lineage only for a finished result with replies. | MongoDB driver | The lineage is decided by suggestions::context::rules::suggestion_lineage_runs. | suggestions::rules::suggestion_has_result
    pub async fn suggestion_parent(
        &self,
        source: &impl SuggestionSource,
        claim: &SuggestionWork,
        completion: &SuggestionCompletion,
    ) -> Result<Option<Sandbox>, AgentReadError> {
        let ready = completion.status == SuggestionStatus::Ready;
        if !suggestion_has_result(ready, completion.set.is_some()) {
            return Ok(None);
        }
        let mut session = self.suggestion_snapshot().await?;
        let lineage = self.current_suggestion_lineage(source, claim, &mut session, true);
        let lineage = lineage.await.map_err(ContextError::into_read_error)?;
        Ok(lineage.map(|(_, parent)| parent))
    }

    // formal: no decision — Open a snapshot session and keep the fixed storage error.
    async fn suggestion_snapshot(&self) -> Result<ClientSession, AgentReadError> {
        snapshot_session(self.suggestion_rows().client(), None)
            .await
            .map_err(unavailable)
    }
}
