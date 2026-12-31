//! Certified Heads and ranges read through one application store.
use super::{
    metadata::{
        self,
        head::{head_decision, HeadDecision, HeadIdentity},
        PrefetchedHead,
    },
    visit_range_from, LogRange, PrefetchedTail, Result,
};
use crate::{
    agent_log_reader_rules::{authorized_end, needs_active_proof},
    agent_log_segments::{
        active_proof::{self, prepare::rules::preceding_ordinal},
        corrupt,
        log_store::{log_database, SegmentLogStore},
        read_format,
        read_observation::ReadPort,
        Head, TransactionLogError,
    },
    stale_turns::proof_budget::find_with_proof_budget,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

// formal: core — Check the seal immediately before the active segment against this Head. | MongoDB driver | Skip the read when no seal exists and keep the original snapshot read concern. | agent_log_segments::active_proof::prepare::rules::preceding_ordinal
pub async fn verify_terminal_seal<S: SegmentLogStore>(
    store: &S,
    head: &Head,
    session: &mut ClientSession,
) -> Result<()> {
    if let Some(ordinal) = preceding_ordinal(head.active_ordinal) {
        metadata::seal_at_from::<S::Reads>(
            &log_database(store),
            head,
            ordinal,
            session,
            true,
            None,
        )
        .await?
        .precedes(head)?;
    }
    Ok(())
}

// formal: core — Supply the original namespace and index cache to the retained metadata reader. | agent_log_segments::reads::metadata::head::head_decision
pub async fn read_head<S: SegmentLogStore>(
    store: &S,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Head> {
    read_head_with_prefetched(store, aggregate, session, snapshot, None).await
}

// formal: core — Forward the captured metadata and unchanged snapshot mode. | agent_log_segments::reads::metadata::head::head_decision
pub async fn read_head_with_prefetched<S: SegmentLogStore>(
    store: &S,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    prefetched: Option<PrefetchedHead>,
) -> Result<Head> {
    metadata::read_head_inner::<S::Reads>(
        &log_database(store),
        Some(store.source_key_index()),
        aggregate,
        session,
        snapshot,
        None,
        None,
        prefetched,
    )
    .await
}

/// Validate all requested rows even when the caller has filled its projected
/// byte budget. Corruption in an undelivered source row must not be truncation.
// formal: core — Read the certificate only when the requested range reaches the active rows. | MongoDB driver and layer2_core Agent | Bind the Agent read on this session to the Head, then deliver the range with the original storage settings. | agent_log_reader_rules::needs_active_proof
pub async fn visit_range<S: SegmentLogStore, F>(
    store: &S,
    head: &Head,
    range: LogRange,
    session: &mut ClientSession,
    snapshot: bool,
    visit: F,
) -> Result<()>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let end = authorized_end(range.after, range.through, range.limit);
    let leaves = if needs_active_proof(
        store.active_log_proofs(),
        range.after,
        end,
        head.active_start_seq as u64,
    ) {
        let query = find_with_proof_budget(
            store.agents(),
            doc! {"_id":&head.agent_id},
            session,
            snapshot,
        );
        let row = measure_evidence_read(EvidenceRead::Agent, query)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?;
        let agent = S::Reads::read_agent(&row)?;
        require_current_agent(&agent, &row, head)?;
        active_proof::stored::read(store, head, agent.revision, session, snapshot).await?
    } else {
        None
    };
    visit_range_from::<S::Reads, _>(
        &log_database(store),
        Some(store.source_key_index()),
        head,
        range,
        session,
        snapshot,
        leaves.as_ref(),
        None,
        None,
        false,
        visit,
    )
    .await
}

// formal: core — Use the captured Agent row and prefer its prefetched certificate for the active rows. | MongoDB driver and layer2_core Agent | Bind the supplied Agent row to the Head, then deliver the range with the original prefetched evidence. | agent_log_reader_rules::needs_active_proof
#[allow(clippy::too_many_arguments)]
pub async fn visit_range_with_agent<S: SegmentLogStore, F>(
    store: &S,
    head: &Head,
    agent_row: &Document,
    prefetched: PrefetchedTail,
    range: LogRange,
    session: &mut ClientSession,
    snapshot: bool,
    visit: F,
) -> Result<()>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let end = authorized_end(range.after, range.through, range.limit);
    let leaves = if needs_active_proof(
        store.active_log_proofs(),
        range.after,
        end,
        head.active_start_seq as u64,
    ) {
        let agent = S::Reads::read_agent(agent_row)?;
        require_current_agent(&agent, agent_row, head)?;
        match prefetched.active_proof {
            Some(row) => active_proof::decode_optional(row, head, agent.revision)?,
            None => {
                active_proof::stored::read(store, head, agent.revision, session, snapshot).await?
            }
        }
    } else {
        None
    };
    visit_range_from::<S::Reads, _>(
        &log_database(store),
        Some(store.source_key_index()),
        head,
        range,
        session,
        snapshot,
        leaves.as_ref(),
        prefetched.prev_seal,
        prefetched.witness,
        prefetched.source_keys_proved,
        visit,
    )
    .await
}

/// A certificate may only be read for the Agent that still owns this exact Head.
// formal: core — Refuse an Agent whose log identity, revision or last position differs from the Head. | BSON and layer2_core Agent | Read the original format fields and compare them without a tail limit. | agent_log_segments::reads::metadata::head::head_decision
#[doc(hidden)]
pub fn require_current_agent(agent: &Agent, row: &Document, head: &Head) -> Result<()> {
    // A foreign Agent is refused before its format fields are read.
    if agent.id.as_str() != head.agent_id {
        return Err(corrupt().into());
    }
    let (incarnation, revision) = read_format(row)?.ok_or_else(corrupt)?;
    match head_decision(
        HeadIdentity {
            agent: agent.id.as_str(),
            incarnation,
            revision,
            sequence: agent.conversation.last_seq,
        },
        HeadIdentity {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            revision: head.revision,
            sequence: head.last_seq,
        },
        head.active_count,
        head.active_bytes,
        None,
    ) {
        HeadDecision::Current => Ok(()),
        HeadDecision::Foreign | HeadDecision::Capacity => Err(corrupt().into()),
    }
}
