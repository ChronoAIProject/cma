use cma_core_store::suggestions::{
    context::{ContextError, SuggestionSource},
    decode, indexes, unavailable,
};
use layer2_core::sandbox::task_experience::TaskExperienceWriter;
use layer2_core::sandbox::{
    agent_io::AnswerContext, store::SandboxStoreError, suggestions::*, Agent, AgentLogEntry,
    AgentReadError, Sandbox,
};
use layer2_core::{AgentId, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::agent_log_integrity::TransactionLogError;
use super::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_transient, start_transaction, CommitOutcome,
    MongoSandboxStore,
};

mod claim;
mod completion;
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
            self.0, expected, session, after, through, snapshot,
        )
        .await
    }
}

async fn current_lineage(
    store: &MongoSandboxStore,
    work: &SuggestionWork,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<(Agent, Sandbox)>, ContextError> {
    store
        .core()
        .current_suggestion_lineage(&Source(store), work, session, snapshot)
        .await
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

fn confirmed_transient(error: &mongodb::error::Error) -> bool {
    is_transient(error) && is_confirmed_body_retry(error)
}

#[async_trait::async_trait]
impl SuggestionStore for MongoSandboxStore {
    async fn read_suggestions(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
        scope: AnswerContext,
    ) -> Result<SuggestionReading, AgentReadError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let Some(work) = self
            .core()
            .read_suggestion_work(owner, agent, &scope, &mut session)
            .await?
        else {
            return Ok(SuggestionReading {
                status: SuggestionStatus::Unavailable,
                set: None,
                observation: None,
            });
        };
        let lineage = current_lineage(self, &work, &mut session, true)
            .await
            .map_err(ContextError::into_read_error)?;
        Ok(work.reading(lineage.is_some()))
    }

    async fn claim_suggestions(
        &self,
        now_ms: u64,
    ) -> Result<Option<SuggestionWork>, AgentReadError> {
        claim::acquire(self, now_ms).await
    }

    async fn complete_suggestions(
        &self,
        claim: &SuggestionWork,
        completion: SuggestionCompletion,
    ) -> Result<(), AgentReadError> {
        completion::publish(self, claim, &completion).await
    }
}

#[cfg(test)]
mod context {
    use super::*;
    use layer2_core::sandbox::AgentLogKind;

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
