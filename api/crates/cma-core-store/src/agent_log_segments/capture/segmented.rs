//! Bind certified segmented source to the application's capture context.
use super::{
    rules::{head_limit, reads_latest, tail_limit, uses_certificate, CaptureLimit, StorageLimits},
    *,
};
use crate::agent_log_segments::{
    capture_tail, preview_budget::MAX_SOURCE_BYTES, MAX_BYTES, MAX_ENTRIES,
};

pub(super) enum ReadBudget<'a, P> {
    Standard,
    Export,
    Preview(&'a mut PreviewBudget<P>),
}

pub(super) struct PrefetchedFields {
    pub head: metadata::PrefetchedHead,
    pub projection: Option<Document>,
    pub active_proof: Option<Option<Document>>,
}

// formal: core — Read the source without prefetched rows. | agent_log_segments::capture::rules::uses_certificate
pub(super) async fn read<S: CaptureStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext<S::Identity>,
    snapshot: bool,
    limits: ReadBudget<'_, S::Reads>,
) -> Result<CapturedLog<S::Identity>, TransactionLogError> {
    read_with(store, agent, row, session, context, snapshot, limits, None).await
}

// formal: core — Read the Head, projection, preceding seal and rows of one segmented source in this order. | BSON and MongoDB driver | Take every bound from head_limit and tail_limit, use a prefetched row in place of its read, and scan the rows when no certificate matches. | agent_log_segments::capture::rules::uses_certificate
#[allow(clippy::too_many_arguments)]
pub(super) async fn read_with<S: CaptureStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext<S::Identity>,
    snapshot: bool,
    limits: ReadBudget<'_, S::Reads>,
    prefetched: Option<PrefetchedFields>,
) -> Result<CapturedLog<S::Identity>, TransactionLogError> {
    let database = log_database(store);
    let (kind, mut budget) = match limits {
        ReadBudget::Standard => (CaptureLimit::Standard, None),
        ReadBudget::Export => (CaptureLimit::Export, None),
        ReadBudget::Preview(budget) => (CaptureLimit::Preview, Some(budget)),
    };
    let (prefetched_head, prefetched_projection, prefetched_active_proof) = match prefetched {
        Some(prefetched) => (
            Some(prefetched.head),
            Some(prefetched.projection),
            prefetched.active_proof,
        ),
        None => (None, None, None),
    };
    let head = metadata::read_head_inner::<S::Reads>(
        &database,
        Some(store.source_key_index()),
        row,
        session,
        snapshot,
        head_limit(kind),
        budget.as_deref_mut(),
        prefetched_head,
    )
    .await?;
    if let Some(budget) = budget.as_deref_mut() {
        budget.require_bytes(head.active_bytes)?;
    }
    let projection = match prefetched_projection {
        Some(stored) => {
            projection::validate_projection::<S::Reads>(stored.ok_or_else(corrupt)?, agent, &head)?
        }
        None => {
            projection::stored::read_budgeted(store, agent, &head, session, budget.as_deref_mut())
                .await?
        }
    };
    if let Some(ordinal) = preceding_ordinal(head.active_ordinal) {
        metadata::seal_at_from::<S::Reads>(
            &database,
            &head,
            ordinal,
            session,
            snapshot,
            budget.as_deref_mut(),
        )
        .await?
        .precedes(&head)?;
    }
    let leaves = if uses_certificate(kind, store.active_log_proofs()) {
        match prefetched_active_proof {
            Some(stored) => active_proof::decode_optional(stored, &head, agent.revision)?,
            None => {
                active_proof::stored::read(store, &head, agent.revision, session, snapshot).await?
            }
        }
    } else {
        None
    };
    let (latest_entry, leaves) = match leaves {
        Some(leaves) if reads_latest(agent.conversation.last_seq) => {
            let latest = capture_tail::latest::<S::Reads>(
                &database,
                store.agent_log(),
                agent,
                &head,
                &leaves,
                session,
                snapshot,
                None,
            )
            .await?;
            (Some(latest), leaves)
        }
        Some(leaves) => (None, leaves),
        None => {
            let storage = StorageLimits {
                entries: MAX_ENTRIES,
                bytes: MAX_BYTES,
                preview_bytes: MAX_SOURCE_BYTES as i64,
            };
            let tail = capture_tail::scan::<S::Reads>(
                &database,
                store.agent_log(),
                agent,
                &head,
                tail_limit(kind, head.active_count, storage),
                session,
                snapshot,
                budget,
            )
            .await?;
            (tail.latest_entry, tail.leaves)
        }
    };
    Ok(CapturedLog {
        agent: agent.clone(),
        format: CapturedFormat::Segmented,
        incarnation: head.incarnation.clone(),
        latest_entry,
        max_opened_generation: projection.max_opened_generation,
        max_retired_generation: projection.max_retired_generation,
        projection,
        active_head: head,
        active_leaf_digests: leaves,
        context,
    })
}
