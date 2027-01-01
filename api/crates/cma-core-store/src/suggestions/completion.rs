//! Store the one result of a claimed suggestion.

use layer2_core::sandbox::{
    suggestions::{SuggestionCompletion, SuggestionStatus, SuggestionWork},
    Agent, AgentReadError, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    attempts::{driver_end, end_attempt, AttemptEnd},
    context::{ContextError, SuggestionSource},
    decode, document,
    parent::{parent_fence_write, ParentFenceInput},
    rules::{suggestion_agent_fence, suggestion_next, suggestion_still_claimed, SuggestionNext},
    unavailable,
};
use crate::{
    guarded::{
        side_write_with_generation_where, GuardedWriteError, RuntimeGenerationField,
        TransitionOutcome,
    },
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    CoreStore,
};

impl CoreStore {
    /// Store the result of this exact claim. `versions` names the Sandbox rows that this application may write. The answer says whether the result was stored.
    // formal: core — Repeat only an aborted transaction. An uncertain result is never stored a second time. | suggestions::rules::suggestion_next
    pub async fn complete_suggestion(
        &self,
        source: &impl SuggestionSource,
        claim: &SuggestionWork,
        completion: &SuggestionCompletion,
        versions: &Document,
    ) -> Result<bool, AgentReadError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let attempt = self.completion_attempt(source, claim, completion, versions);
            match suggestion_next(attempt.await) {
                SuggestionNext::Answer(stored) => return Ok(stored.is_some()),
                SuggestionNext::Refuse(error) => return Err(error),
                SuggestionNext::Unavailable(error) => return Err(unavailable(error)),
                SuggestionNext::Again => {}
            }
        }
        Err(unavailable("suggestion completion retry budget exhausted"))
    }

    // formal: no decision — Store one result in its own transaction.
    async fn completion_attempt(
        &self,
        source: &impl SuggestionSource,
        claim: &SuggestionWork,
        completion: &SuggestionCompletion,
        versions: &Document,
    ) -> AttemptEnd<()> {
        let mut session = match self.suggestion_session().await {
            Ok(session) => session,
            Err(error) => return driver_end(error),
        };
        let stored = self
            .write_completion(source, claim, completion, versions, &mut session)
            .await;
        end_attempt(&mut session, stored).await
    }

    // formal: core — Store the result only for the exact claim that still runs, and only while both parents keep their fences. | MongoDB driver and Layer 2 suggestion | What a reader sees is decided by cma_sandbox_domain::suggestion::suggestion_result. | suggestions::rules::suggestion_still_claimed
    async fn write_completion(
        &self,
        source: &impl SuggestionSource,
        claim: &SuggestionWork,
        completion: &SuggestionCompletion,
        versions: &Document,
        session: &mut ClientSession,
    ) -> Result<Option<()>, ContextError> {
        let rows = self.suggestion_rows();
        let row = rows
            .find_one(doc! {"_id": &claim.id})
            .session(&mut *session)
            .await
            .map_err(ContextError::Driver)?
            .ok_or(ContextError::Domain(AgentReadError::NotFound))?;
        let mut work = decode(&row).map_err(ContextError::Domain)?;
        // A newer claim or a stored result takes the place of this one. Neither invites a repetition.
        if !suggestion_still_claimed(work.status == SuggestionStatus::Running, work == *claim) {
            return Ok(None);
        }
        let lineage = self
            .current_suggestion_lineage(source, &work, session, false)
            .await?;
        if let Some((agent, parent)) = &lineage {
            let sandbox = self.fence_parent(&work, parent, versions, session).await?;
            if sandbox != TransitionOutcome::Applied {
                return Ok(None);
            }
            let agent = self.fence_agent(&work, agent, parent, session).await?;
            if agent != TransitionOutcome::Applied {
                return Ok(None);
            }
        }
        work.complete(
            lineage.is_some(),
            SuggestionCompletion {
                status: completion.status,
                set: completion.set.clone(),
                observation: completion.observation.clone(),
            },
        );
        rows.replace_one(
            doc! {"_id": &work.id},
            document(&work).map_err(ContextError::Domain)?,
        )
        .session(session)
        .await
        .map_err(ContextError::Driver)?;
        Ok(Some(()))
    }

    // formal: blocked — Write the exact fence of the Sandbox on the caller's session. | MongoDB driver | Decided by suggestions::rules::suggestion_parent_fence. | suggestion_transactions::parent_fence_writes_once_on_the_original_session
    async fn fence_parent(
        &self,
        work: &SuggestionWork,
        parent: &Sandbox,
        versions: &Document,
        session: &mut ClientSession,
    ) -> Result<TransitionOutcome, ContextError> {
        let fence = parent_fence_write(ParentFenceInput {
            sandbox: parent.id.as_str(),
            owner: work.owner.as_str(),
            revision: parent.revision,
            generation: parent
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation),
            versions: versions.clone(),
        })?;
        side_write_with_generation_where(
            &self.sandboxes(),
            session,
            fence.sandbox,
            RuntimeGenerationField::SandboxProvision,
            fence.generation,
            fence.predicate,
            fence.update,
        )
        .await
        .map_err(guard_error)
    }

    // formal: core — Fence the ready Agent at the revision and the generation that were read. | suggestions::rules::suggestion_agent_fence
    async fn fence_agent(
        &self,
        work: &SuggestionWork,
        agent: &Agent,
        parent: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<TransitionOutcome, ContextError> {
        let (revision, generation) =
            suggestion_agent_fence(agent.revision, agent.conversation.runtime_generation)?;
        side_write_with_generation_where(
            &self.agents(),
            session,
            agent.id.as_str(),
            RuntimeGenerationField::AgentConversation,
            generation,
            doc! {
                "record.id": agent.id.as_str(),
                "owner": work.owner.as_str(), "record.owner": work.owner.as_str(),
                "sandbox_id": parent.id.as_str(), "record.sandbox_id": parent.id.as_str(),
                "status": "ready", "record.status": "ready",
                "revision": revision, "record.revision": revision,
            },
            doc! {"$inc": {"suggestion_completion_fence": 1_i64}},
        )
        .await
        .map_err(guard_error)
    }
}

// formal: no decision — Keep a driver error. An invalid fence is unavailable storage.
fn guard_error(error: GuardedWriteError) -> ContextError {
    match error {
        GuardedWriteError::Mongo(error) => ContextError::Driver(error),
        GuardedWriteError::Invalid(error) => ContextError::Domain(unavailable(error)),
    }
}
