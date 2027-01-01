//! What one accepted title writes, and the two rows that guard an automatic one.
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentTitleStoreError, Sandbox,
    StoredAgentTitle,
};
use mongodb::bson::{doc, Bson, Document};

use super::{
    claims::{title_lineage, title_parent_filter, CLAIM_LINEAGE},
    map_store_error,
};
use crate::{
    agent_title_state::mutation::TitleMutation,
    guarded::{side_write_generation_filter, RuntimeGenerationField},
};

pub mod rules;

use rules::{
    title_guard_generation, title_publication_step, GuardGeneration, StoredGeneration,
    TitlePublicationStep,
};

/// The Agent, the log entry and the stored title after one mutation.
// formal: core — Give the Agent its new title at the next revision and sequence, and describe the same title for the log and the title state. | Layer 2 Agent and log entry | The two exhausted positions keep their own errors. | agent_titles::publication::rules::title_publication_step
pub fn next_title_state(
    current: &Agent,
    mutation: &TitleMutation,
) -> Result<(Agent, AgentLogEntry, StoredAgentTitle), AgentTitleStoreError> {
    let (revision, sequence) =
        match title_publication_step(current.revision, current.conversation.last_seq) {
            TitlePublicationStep::Next { revision, sequence } => (revision, sequence),
            TitlePublicationStep::NoRevision => return Err(AgentTitleStoreError::Unavailable),
            TitlePublicationStep::NoSequence => return Err(AgentTitleStoreError::SequenceConflict),
        };
    let mut next = current.clone();
    next.title = Some(mutation.title().as_str().to_owned());
    next.updated_at = mutation.set_at().to_owned();
    next.revision = revision;
    next.conversation.last_seq = sequence;
    let stored = StoredAgentTitle {
        agent_id: next.id.clone(),
        title: mutation.title().clone(),
        source: mutation.source(),
        set_at: mutation.set_at().to_owned(),
    };
    let entry = AgentLogEntry {
        agent_id: next.id.clone(),
        seq: sequence,
        appended_at: mutation.set_at().to_owned(),
        kind: AgentLogKind::TitleSet {
            title: mutation.title().as_str().to_owned(),
            source: mutation.source().as_str().to_owned(),
        },
    };
    Ok((next, entry, stored))
}

/// The row that must still hold its generation when an automatic title is published.
#[derive(Debug, PartialEq)]
pub struct TitleGuard {
    pub generation: u64,
    pub predicate: Document,
}

/// Guard the Sandbox, or give nothing when the claim no longer has the lineage that it stored.
// formal: blocked — Publish an automatic title only while the Agent and its Sandbox still give the exact lineage of the claim. | BSON document equality and the application's Sandbox reader | The generation is decided by agent_titles::publication::rules::title_guard_generation. | title_publication::a_parent_guard_needs_the_unchanged_lineage
pub fn automatic_parent_guard(
    agent_row: &Document,
    agent: &Agent,
    parent_row: Option<&Document>,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<Option<TitleGuard>, AgentTitleStoreError> {
    let (Ok(admitted), Some(parent_row)) = (agent_row.get_document(CLAIM_LINEAGE), parent_row)
    else {
        return Ok(None);
    };
    let parent = read_sandbox(parent_row).map_err(map_store_error)?;
    if title_lineage(agent, &parent, parent_row)?.as_ref() != Some(admitted) {
        return Ok(None);
    }
    let predicate = title_parent_filter(parent_row, admitted)?;
    title_guard(admitted, "parent_generation", predicate)
}

/// Guard the Agent with the filter of its publication and the stored lineage of the claim.
// formal: blocked — Add the stored lineage, the owner and the Sandbox to the filter and refuse a row without a lineage as corrupt. | BSON document | The generation is decided by agent_titles::publication::rules::title_guard_generation. | title_publication::an_agent_guard_adds_the_stored_lineage
pub fn automatic_agent_guard(
    mut filter: Document,
    row: &Document,
    agent: &Agent,
) -> Result<Option<TitleGuard>, AgentTitleStoreError> {
    let admitted = row
        .get_document(CLAIM_LINEAGE)
        .map_err(|_| AgentTitleStoreError::Corrupt)?;
    filter.extend(doc! {
        CLAIM_LINEAGE: admitted,
        "owner": agent.owner.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
    });
    title_guard(admitted, "agent_generation", filter)
}

// formal: core — Bind the predicate to the generation that the claim stored under this name. | agent_titles::publication::rules::title_guard_generation
fn title_guard(
    lineage: &Document,
    key: &str,
    predicate: Document,
) -> Result<Option<TitleGuard>, AgentTitleStoreError> {
    match title_guard_generation(stored_generation(lineage.get(key))) {
        GuardGeneration::Bound(generation) => Ok(Some(TitleGuard {
            generation,
            predicate,
        })),
        GuardGeneration::Absent => Ok(None),
        GuardGeneration::Corrupt => Err(AgentTitleStoreError::Corrupt),
    }
}

/// Name a stored generation by its type.
// formal: blocked — Name the stored generation by its type. | BSON value | The verifier does not see the value; the test passes a missing field and every numeric type. | title_publication::each_stored_generation_is_named_by_its_type
pub fn stored_generation(value: Option<&Bson>) -> StoredGeneration {
    match value {
        Some(Bson::Int64(value)) => StoredGeneration::Int64(*value),
        Some(Bson::Null) => StoredGeneration::Null,
        _ => StoredGeneration::Malformed,
    }
}

/// Bind a guard to the row that must still hold its generation.
// formal: no decision — Put the generation of the guard on the named field. A guard that cannot be written is corrupt.
pub fn guard_filter(
    id: &str,
    field: RuntimeGenerationField,
    guard: TitleGuard,
) -> Result<Document, AgentTitleStoreError> {
    let TitleGuard {
        generation,
        predicate,
    } = guard;
    side_write_generation_filter(id, field, generation, predicate, &publication_fence_write())
        .map_err(|_| AgentTitleStoreError::Corrupt)
}

/// Touch a guard row, so that a concurrent change of its generation conflicts with this transaction.
// formal: no decision — Build the fixed write of a guard row.
pub fn publication_fence_write() -> Document {
    doc! {"$inc": {"title_publication_fence": 1_i64}}
}
