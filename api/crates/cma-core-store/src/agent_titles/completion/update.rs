//! What both log formats share when they write a title.

use std::future::Future;

use layer2_core::sandbox::{Agent, AgentLogEntry, StoredAgentTitle};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{
    rules::{title_automatic_claim, title_publication_ended},
    TitleWritePort,
};
use crate::{
    agent_log_segments::{read_observation::ReadPort, transaction_scope::TransactionScope},
    agent_title_state::{
        lease_filter,
        mutation::{rules::Effect, TitleMutation, TitleOutcome},
        read_title_state, record_title_value, TitleState, TITLE,
    },
    agent_titles::{
        claims::current_agent_filter,
        effects::publication_filter,
        publication::{
            automatic_agent_guard, automatic_parent_guard, guard_filter, next_title_state,
            publication_fence_write,
        },
        write_errors::{map_domain, ApplyError},
    },
    conversation_checkpoint_storage::carry_fields,
    guarded::RuntimeGenerationField,
    sandbox_storage::agent_records::agent_replacement_fields,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

/// The rows of one title transaction, as its log format reads and writes them.
pub(super) trait TitleRows: Send {
    fn find_row(
        &mut self,
        rows: &Collection<Document>,
        filter: Document,
    ) -> impl Future<Output = Result<Option<Document>, ApplyError>> + Send;

    /// Whether exactly one row still matched.
    fn update_row(
        &mut self,
        rows: &Collection<Document>,
        filter: Document,
        update: Document,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send;
}

impl TitleRows for TransactionScope<'_> {
    // formal: no decision — Read through the scope and keep its driver error.
    async fn find_row(
        &mut self,
        rows: &Collection<Document>,
        filter: Document,
    ) -> Result<Option<Document>, ApplyError> {
        self.find_one(rows, filter)
            .await
            .map_err(ApplyError::Driver)
    }

    // formal: core — Write through the scope and count the matched row. | MongoDB driver | Only a driver error returns early. | worktrees::rules::cas_matched_one
    async fn update_row(
        &mut self,
        rows: &Collection<Document>,
        filter: Document,
        update: Document,
    ) -> Result<bool, ApplyError> {
        let result = self
            .update_one(rows, filter, update)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(cas_matched_one(result.matched_count))
    }
}

impl TitleRows for ClientSession {
    // formal: no decision — Read in the transaction of the session and keep its driver error.
    async fn find_row(
        &mut self,
        rows: &Collection<Document>,
        filter: Document,
    ) -> Result<Option<Document>, ApplyError> {
        rows.find_one(filter)
            .session(&mut *self)
            .await
            .map_err(ApplyError::Driver)
    }

    // formal: core — Write in the transaction of the session and count the matched row. | MongoDB driver | Only a driver error returns early. | worktrees::rules::cas_matched_one
    async fn update_row(
        &mut self,
        rows: &Collection<Document>,
        filter: Document,
        update: Document,
    ) -> Result<bool, ApplyError> {
        let result = rows
            .update_one(filter, update)
            .session(&mut *self)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(cas_matched_one(result.matched_count))
    }
}

/// The Agent row that a title starts from.
pub struct CurrentTitle {
    pub row: Document,
    pub agent: Agent,
    pub state: TitleState,
}

impl CurrentTitle {
    // formal: blocked — Decode the Agent, then its title state. | BSON document and Layer 2 Agent | No choice here. Each decoder keeps its own refusal. | store::sandbox_mongo_integration_tests::agent_title_tests::integrity::corrupt_transcript_and_full_log_capacity_fail_without_partial_writes
    pub(super) fn read<P: ReadPort>(row: Document) -> Result<Self, ApplyError> {
        let agent = P::read_agent(&row).map_err(map_domain)?;
        let state = read_title_state(&row, &agent).map_err(ApplyError::Domain)?;
        Ok(Self { row, agent, state })
    }
}

/// The answer of a title that needs no write.
// formal: core — End an automatic title of a deleted Agent with a retained effect, then ask the settlement of the title state. | Layer 2 Agent and title state | Pass the mutation, the status and the effect. Also decided by settlement. | agent_titles::completion::rules::title_publication_ended
pub fn settled_title(mutation: &TitleMutation, current: &CurrentTitle) -> Option<TitleOutcome> {
    let effect = Effect::from(&current.state.effect);
    if title_publication_ended(mutation, current.agent.status, effect) {
        return Some(TitleOutcome::Automatic(false));
    }
    mutation.settled(&current.state)
}

/// What a title writes on its Agent and adds to its log.
pub struct TitleChange {
    pub next: Agent,
    pub entry: AgentLogEntry,
    pub stored: StoredAgentTitle,
    pub fields: Document,
    /// The part of the fields that names the exact claim or user operation.
    pub completion: Document,
}

// formal: blocked — Advance the Agent and its checkpoint and add the completion of the title. | BSON document and Layer 2 Agent | No choice here. next_title_state and carry_fields decide, in this order. | title_completion::a_title_moves_the_agent_and_its_log_by_one
pub fn prepare_title(
    mutation: &TitleMutation,
    current: &CurrentTitle,
) -> Result<TitleChange, ApplyError> {
    let (next, entry, stored) =
        next_title_state(&current.agent, mutation).map_err(ApplyError::Domain)?;
    let mut fields = agent_replacement_fields(&next).map_err(map_domain)?;
    carry_fields(&current.row, &current.agent, &next, &mut fields).map_err(map_domain)?;
    let completion = mutation.completion_fields();
    fields.extend(completion.clone());
    Ok(TitleChange {
        next,
        entry,
        stored,
        fields,
        completion,
    })
}

/// Touch the Sandbox of an automatic title. False means that its claim no longer holds.
// formal: core — Touch the Sandbox that the claim was bound to; a title of a user needs none. | MongoDB driver and BSON document | automatic_parent_guard compares the lineage, and a changed row no longer matches. | agent_titles::completion::rules::title_automatic_claim
pub(super) async fn fence_parent<P: TitleWritePort>(
    store: &CoreStore,
    mutation: &TitleMutation,
    current: &CurrentTitle,
    rows: &mut impl TitleRows,
) -> Result<bool, ApplyError> {
    if title_automatic_claim(mutation).is_none() {
        return Ok(true);
    }
    let sandbox = current.agent.sandbox_id.as_str();
    let parent = rows
        .find_row(&store.sandboxes(), doc! {"_id": sandbox})
        .await?;
    let guard = automatic_parent_guard(
        &current.row,
        &current.agent,
        parent.as_ref(),
        P::read_sandbox,
    )
    .map_err(ApplyError::Domain)?;
    let Some(guard) = guard else {
        return Ok(false);
    };
    let filter = guard_filter(sandbox, RuntimeGenerationField::SandboxProvision, guard)
        .map_err(ApplyError::Domain)?;
    rows.update_row(&store.sandboxes(), filter, publication_fence_write())
        .await
}

/// Match the unchanged Agent, and touch it under the lease of an automatic title. Nothing means
/// that the claim no longer holds.
// formal: core — Match the unchanged Agent and title; an automatic title also needs its lease and its generation. | MongoDB driver and BSON document | The guard is touched before the filter is given to the write. | agent_titles::completion::rules::title_automatic_claim
pub(super) async fn fence_agent<P: TitleWritePort>(
    port: &P,
    mutation: &TitleMutation,
    current: &CurrentTitle,
    rows: &mut impl TitleRows,
) -> Result<Option<Document>, ApplyError> {
    let CurrentTitle { row, agent, state } = current;
    let mut filter = current_agent_filter(agent);
    filter.insert(TITLE, record_title_value(agent));
    filter.insert("record.title", record_title_value(agent));
    let Some(claim) = title_automatic_claim(mutation) else {
        return Ok(Some(filter));
    };
    filter.extend(lease_filter(claim, state.stored.is_some()));
    publication_filter(&mut filter, claim, state);
    let guard = automatic_agent_guard(filter.clone(), row, agent).map_err(ApplyError::Domain)?;
    let Some(guard) = guard else {
        return Ok(None);
    };
    let field = RuntimeGenerationField::AgentConversation;
    let guard = guard_filter(agent.id.as_str(), field, guard).map_err(ApplyError::Domain)?;
    let touched = rows
        .update_row(port.logs().agents, guard, publication_fence_write())
        .await?;
    Ok(touched.then_some(filter))
}
