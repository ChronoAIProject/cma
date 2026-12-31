//! Bind certified segmented source to the application's capture context.
use super::super::{corrupt, projection, reads, source_keys::CmaReadPort, MAX_BYTES, MAX_ENTRIES};
use super::*;
use cma_core_store::agent_log_segments::capture_tail;

// Source verification has its own ceiling before the tail query. The download
// is separately limited after projecting the verified page.
const EXPORT_TAIL_ENTRIES: i64 = 1_024;
const EXPORT_TAIL_BYTES: i64 = 8 * 1024 * 1024;

pub(super) enum ReadBudget<'a> {
    Standard,
    Export,
    Preview(&'a mut preview_budget::PreviewBudget),
}

pub(super) struct PrefetchedFields {
    pub head: reads::PrefetchedHead,
    pub projection: Option<Document>,
    pub active_proof: Option<Option<Document>>,
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext,
    snapshot: bool,
    limits: ReadBudget<'_>,
) -> Result<CapturedLog, TransactionLogError> {
    read_inner(store, agent, row, session, context, snapshot, limits, None).await
}

pub(super) async fn read_prefetched(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext,
    prefetched: PrefetchedFields,
) -> Result<CapturedLog, TransactionLogError> {
    read_inner(
        store,
        agent,
        row,
        session,
        context,
        false,
        ReadBudget::Standard,
        Some(prefetched),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn read_inner(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext,
    snapshot: bool,
    limits: ReadBudget<'_>,
    prefetched: Option<PrefetchedFields>,
) -> Result<CapturedLog, TransactionLogError> {
    let database = store.client.database(&store.agent_log.namespace().db);
    let (export, mut budget) = match limits {
        ReadBudget::Standard => (false, None),
        ReadBudget::Export => (true, None),
        ReadBudget::Preview(budget) => (false, Some(budget)),
    };
    let (prefetched_head, prefetched_projection, prefetched_active_proof) = match prefetched {
        Some(prefetched) => (
            Some(prefetched.head),
            Some(prefetched.projection),
            prefetched.active_proof,
        ),
        None => (None, None, None),
    };
    let (head, entry_limit, byte_limit) = if let Some(budget) = budget.as_deref_mut() {
        let head = reads::preview_head(store, row, session, budget).await?;
        budget.require_bytes(head.active_bytes)?;
        let count = head.active_count;
        (head, count, preview_budget::MAX_SOURCE_BYTES as i64)
    } else if export {
        let head =
            reads::read_export_head(store, row, session, EXPORT_TAIL_ENTRIES, EXPORT_TAIL_BYTES)
                .await?;
        let count = head.active_count;
        (head, count, EXPORT_TAIL_BYTES)
    } else if let Some(prefetched_head) = prefetched_head {
        (
            reads::read_head_with_prefetched(store, row, session, snapshot, Some(prefetched_head))
                .await?,
            MAX_ENTRIES,
            MAX_BYTES,
        )
    } else {
        (
            super::super::read_head(store, row, session, snapshot).await?,
            MAX_ENTRIES,
            MAX_BYTES,
        )
    };
    let projection = match prefetched_projection {
        Some(doc) => projection::validate_projection(doc.ok_or_else(corrupt)?, agent, &head)?,
        None => {
            projection::read_budgeted(store, agent, &head, session, budget.as_deref_mut()).await?
        }
    };
    if head.active_ordinal > 0 {
        let seal = if let Some(budget) = budget.as_deref_mut() {
            reads::preview_seal_at(store, &head, head.active_ordinal - 1, session, budget).await?
        } else {
            reads::seal_at(store, &head, head.active_ordinal - 1, session, snapshot).await?
        };
        seal.precedes(&head)?;
    }
    if !export && budget.is_none() && store.active_log_proofs {
        let leaves = match prefetched_active_proof {
            Some(proof_row) => {
                super::super::active_proof::decode_optional(proof_row, &head, agent.revision)?
            }
            None => {
                super::super::active_proof::read(store, &head, agent.revision, session, snapshot)
                    .await?
            }
        };
        if let Some(leaves) = leaves {
            let mut captured = CapturedLog {
                agent: agent.clone(),
                format: CapturedFormat::Segmented,
                incarnation: head.incarnation.clone(),
                latest_entry: None,
                max_opened_generation: projection.max_opened_generation,
                max_retired_generation: projection.max_retired_generation,
                projection,
                active_head: head,
                active_leaf_digests: leaves,
                context,
            };
            if captured.through() > 0 {
                captured.latest_entry = Some(
                    capture_tail::latest::<CmaReadPort>(
                        &database,
                        &store.agent_log,
                        agent,
                        &captured.active_head,
                        &captured.active_leaf_digests,
                        session,
                        snapshot,
                        None,
                    )
                    .await?,
                );
            }
            return Ok(captured);
        }
    }
    let tail = capture_tail::scan::<CmaReadPort>(
        &database,
        &store.agent_log,
        agent,
        &head,
        (entry_limit, byte_limit),
        session,
        snapshot,
        budget,
    )
    .await?;
    Ok(CapturedLog {
        agent: agent.clone(),
        format: CapturedFormat::Segmented,
        incarnation: head.incarnation.clone(),
        latest_entry: tail.latest_entry,
        max_opened_generation: projection.max_opened_generation,
        max_retired_generation: projection.max_retired_generation,
        projection,
        active_head: head,
        active_leaf_digests: tail.leaves,
        context,
    })
}
