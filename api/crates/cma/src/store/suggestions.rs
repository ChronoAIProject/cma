use cma_core_store::suggestions::{decode, indexes, unavailable};
use layer2_core::sandbox::task_experience::TaskExperienceWriter;
use layer2_core::sandbox::{agent_io::AnswerContext, suggestions::*, AgentReadError};
use layer2_core::{AgentId, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_transient, start_transaction, CommitOutcome,
    MongoSandboxStore,
};

mod claim;
mod completion;
mod context;
mod parent;
pub(super) use cma_core_store::suggestions::document;
pub(super) use context::enqueue;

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
        Ok(work.reading(context::current(self, &work, &mut session, true).await?))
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
