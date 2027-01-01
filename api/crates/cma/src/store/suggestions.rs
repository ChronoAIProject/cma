use cma_core_store::suggestions::{claim::claim_filter, context::SuggestionSource, indexes};
use layer2_core::sandbox::task_experience::TaskExperienceWriter;
use layer2_core::sandbox::{
    agent_io::AnswerContext, store::SandboxStoreError, suggestions::*, Agent, AgentLogEntry,
    AgentReadError, Sandbox,
};
use layer2_core::{AgentId, StoreError, SubjectId};
use mongodb::{bson::Document, ClientSession, Collection};

use super::agent_log_integrity::TransactionLogError;
use super::sandbox_mongo::MongoSandboxStore;
use super::suggestion_control::SuggestionControl;

#[cfg(test)]
pub(super) use cma_core_store::suggestions::document;

/// The row readers of this application for one suggestion.
struct Source<'a>(&'a MongoSandboxStore);

impl SuggestionSource for Source<'_> {
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, String> {
        super::work_schema::read(row)
    }

    async fn read_segmented(
        &self,
        expected: &Agent,
        after: u64,
        through: u64,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Option<Vec<AgentLogEntry>>, TransactionLogError> {
        super::agent_log_segment_reads::range_transaction(
            self.0.logs(),
            expected,
            session,
            after,
            through,
            snapshot,
        )
        .await
    }
}

pub(super) async fn enqueue(
    store: &MongoSandboxStore,
    agent: &Agent,
    logs: &[AgentLogEntry],
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let allowed = store
        .writer_policy
        .allows_writer(&agent.owner, TaskExperienceWriter::Suggestions);
    store
        .core()
        .enqueue_suggestion(&Source(store), allowed, agent, logs, session)
        .await
}

pub(super) async fn ensure_indexes(collection: &Collection<Document>) -> Result<(), StoreError> {
    crate::store::schema::startup_indexes(collection, indexes())
        .await
        .map_err(|_| StoreError::Unavailable("initialize suggestion indexes".into()))
}

/// Let an operator hold a finished result before it is stored.
async fn hold_result(
    store: &MongoSandboxStore,
    control: &SuggestionControl,
    claim: &SuggestionWork,
    completion: &SuggestionCompletion,
) {
    control.hold_before_publish(claim, completion).await;
    let parent = store.core();
    let parent = parent.suggestion_parent(&Source(store), claim, completion);
    match parent.await {
        Ok(Some(parent)) => {
            control
                .hold_before_parent_fence(claim, completion, &parent)
                .await;
        }
        Ok(None) => {}
        Err(error) => tracing::debug!(%error, "Suggestion publication hold observation failed"),
    }
}

#[async_trait::async_trait]
impl SuggestionStore for MongoSandboxStore {
    async fn read_suggestions(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        scope: AnswerContext,
    ) -> Result<SuggestionReading, AgentReadError> {
        self.core()
            .read_suggestion(&Source(self), owner, agent, &scope)
            .await
    }

    async fn claim_suggestions(
        &self,
        now_ms: u64,
    ) -> Result<Option<SuggestionWork>, AgentReadError> {
        let accounts = self
            .writer_policy
            .writer_accounts(TaskExperienceWriter::Suggestions);
        let Some(mut filter) = claim_filter(accounts.as_deref(), now_ms) else {
            return Ok(None);
        };
        if let Some(control) = &self.suggestion_control {
            control.exclude_held_expiry(&mut filter, now_ms).await;
        }
        self.core()
            .claim_suggestion(&Source(self), &filter, now_ms)
            .await
    }

    async fn complete_suggestions(
        &self,
        claim: &SuggestionWork,
        completion: SuggestionCompletion,
    ) -> Result<(), AgentReadError> {
        if let Some(control) = &self.suggestion_control {
            hold_result(self, control, claim, &completion).await;
        }
        let versions = super::work_schema::versions();
        let stored = self
            .core()
            .complete_suggestion(&Source(self), claim, &completion, &versions)
            .await?;
        if let (true, Some(control)) = (stored, &self.suggestion_control) {
            control.record_commit(claim).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod context {
    use super::*;
    use layer2_core::sandbox::AgentLogKind;
    use mongodb::bson::doc;

    async fn bounded_log(
        store: &MongoSandboxStore,
        expected: &Agent,
        after: u64,
        through: u64,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
        store
            .core()
            .suggestion_log(&Source(store), expected, after, through, session, snapshot)
            .await
    }

    mod tests;
}
