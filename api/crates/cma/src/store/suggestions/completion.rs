//! Publish one retained model result across known-aborted metadata transactions.
use super::*;
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation_where, RuntimeGenerationField, TransitionOutcome,
};
use cma_core_store::suggestions::{parent::ParentFenceInput, rules::ParentFenceRefusal};
use context::ContextError;
use layer2_core::sandbox::Sandbox;

pub(super) async fn publish(
    store: &MongoSandboxStore,
    claim: &SuggestionWork,
    completion: &SuggestionCompletion,
) -> Result<(), AgentReadError> {
    if let Some(control) = &store.suggestion_control {
        control.hold_before_publish(claim, completion).await;
        if completion.status == SuggestionStatus::Ready && completion.set.is_some() {
            match observe_parent_for_hold(store, claim).await {
                Ok(Some(parent)) => {
                    control
                        .hold_before_parent_fence(claim, completion, &parent)
                        .await;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::debug!(%error, "Suggestion publication hold observation failed")
                }
            }
        }
    }
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::task::yield_now().await;
        }
        let mut session = match store.client.start_session().await {
            Ok(session) => session,
            Err(error) if confirmed_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        if let Err(error) = start_transaction(&mut session).await {
            if confirmed_transient(&error) {
                continue;
            }
            return Err(unavailable(error));
        }
        match apply(store, claim, completion, &mut session).await {
            Ok(false) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return Ok(());
            }
            Ok(true) => {}
            Err(ContextError::Driver(error)) if confirmed_transient(&error) => {
                let _ = session.abort_guarded().await;
                continue;
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(error.into_read_error());
            }
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                if let Some(control) = &store.suggestion_control {
                    control.record_commit(claim).await;
                }
                return Ok(());
            }
            CommitOutcome::Retry(_) => continue,
            // An uncertain commit cannot authorize a new transaction. The
            // existing terminal claim semantics also prevent model redispatch.
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                return Err(unavailable(error));
            }
        }
    }
    Err(unavailable("suggestion completion retry budget exhausted"))
}

async fn observe_parent_for_hold(
    store: &MongoSandboxStore,
    claim: &SuggestionWork,
) -> Result<Option<layer2_core::sandbox::Sandbox>, AgentReadError> {
    // Release this read-only snapshot before the operator hold can wait.
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    context::current_lineage(store, claim, &mut session, true)
        .await
        .map(|lineage| lineage.map(|(_, parent)| parent))
        .map_err(ContextError::into_read_error)
}

async fn apply(
    store: &MongoSandboxStore,
    claim: &SuggestionWork,
    completion: &SuggestionCompletion,
    session: &mut ClientSession,
) -> Result<bool, ContextError> {
    let row = store
        .suggestions
        .find_one(doc! {"_id": &claim.id})
        .session(&mut *session)
        .await
        .map_err(ContextError::Driver)?
        .ok_or(ContextError::Domain(AgentReadError::NotFound))?;
    let mut work = decode(&row).map_err(ContextError::Domain)?;
    // Retain the exact generated-for claim, including scope and context. A
    // newer claim or terminal result is supersession, never a retry invitation.
    if work.status != SuggestionStatus::Running || work != *claim {
        return Ok(false);
    }
    let lineage = context::current_lineage(store, &work, session, false).await?;
    if let Some((agent, parent)) = &lineage {
        if !fence_parent(store, &work, parent, &mut *session).await? {
            return Ok(false);
        }
        let revision = i64::try_from(agent.revision)
            .map_err(|error| ContextError::Domain(unavailable(error)))?;
        let generation = agent.conversation.runtime_generation.ok_or_else(|| {
            ContextError::Domain(unavailable("suggestion has no Agent generation"))
        })?;
        let guarded = side_write_with_generation_where(
            &store.agents,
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
        .map_err(context::guard_error)?;
        if guarded != TransitionOutcome::Applied {
            return Ok(false);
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
    store
        .suggestions
        .replace_one(
            doc! {"_id": &work.id},
            document(&work).map_err(ContextError::Domain)?,
        )
        .session(session)
        .await
        .map_err(ContextError::Driver)?;
    Ok(true)
}

impl From<ParentFenceRefusal> for ContextError {
    // formal: no decision — Preserve the fixed storage-unavailable boundary error.
    fn from(refusal: ParentFenceRefusal) -> Self {
        Self::Domain(unavailable(refusal))
    }
}

// formal: blocked — Apply the exact parent fence of Core Store in the existing completion transaction. | MongoDB driver | Core Store proves suggestion_parent_fence and sends the guarded write. This function passes it the work and the parent revision. | store::sandbox_mongo_integration_tests::command_ledger_tests::contextual_suggestions::parent_cutoff::mismatched_parent_envelope_cannot_publish_suggestions
async fn fence_parent(
    store: &MongoSandboxStore,
    work: &SuggestionWork,
    parent: &Sandbox,
    session: &mut ClientSession,
) -> Result<bool, ContextError> {
    store
        .core()
        .fence_suggestion_parent(
            ParentFenceInput {
                sandbox: parent.id.as_str(),
                owner: work.owner.as_str(),
                revision: parent.revision,
                generation: parent
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.provision_generation),
                versions: crate::store::work_schema::versions(),
            },
            session,
            |collection, session, fence| {
                Box::pin(async move {
                    let result = side_write_with_generation_where(
                        &collection,
                        session,
                        fence.sandbox,
                        RuntimeGenerationField::SandboxProvision,
                        fence.generation,
                        fence.predicate,
                        fence.update,
                    )
                    .await
                    .map_err(context::guard_error)?;
                    Ok(result == TransitionOutcome::Applied)
                })
            },
        )
        .await
}
