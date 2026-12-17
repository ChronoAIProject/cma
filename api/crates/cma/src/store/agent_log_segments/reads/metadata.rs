use super::*;
use crate::store::agent_log_segments::capture::preview_budget::PreviewBudget;

pub(in crate::store::agent_log_segments) struct PrefetchedHead {
    pub head: Option<Document>,
    pub corrupt_audit: Option<Document>,
    pub unexpected_seal: Option<Option<Document>>,
    pub creation: Option<Option<Document>>,
    pub outside: Option<bool>,
    pub segments_empty: bool,
}

pub(in crate::store) async fn read_head(
    store: &MongoSandboxStore,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Head> {
    read_head_inner(
        &database(store),
        Some(store),
        aggregate,
        session,
        snapshot,
        None,
        None,
        None,
    )
    .await
}

pub(in crate::store::agent_log_segments) async fn read_head_with_prefetched(
    store: &MongoSandboxStore,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    prefetched: Option<PrefetchedHead>,
) -> Result<Head> {
    read_head_inner(
        &database(store),
        Some(store),
        aggregate,
        session,
        snapshot,
        None,
        None,
        prefetched,
    )
    .await
}

pub(in crate::store::agent_log_segments) async fn read_export_head(
    store: &MongoSandboxStore,
    aggregate: &Document,
    session: &mut ClientSession,
    max_entries: i64,
    max_bytes: i64,
) -> Result<Head> {
    read_head_inner(
        &database(store),
        Some(store),
        aggregate,
        session,
        true,
        Some((max_entries, max_bytes)),
        None,
        None,
    )
    .await
}

pub(in crate::store::agent_log_segments) async fn read_head_from(
    db: &Database,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    tail_budget: Option<(i64, i64)>,
    budget: Option<&mut PreviewBudget>,
    prefetched: Option<PrefetchedHead>,
) -> Result<Head> {
    read_head_inner(
        db,
        None,
        aggregate,
        session,
        snapshot,
        tail_budget,
        budget,
        prefetched,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn read_head_inner(
    db: &Database,
    store: Option<&MongoSandboxStore>,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    tail_budget: Option<(i64, i64)>,
    mut budget: Option<&mut PreviewBudget>,
    prefetched: Option<PrefetchedHead>,
) -> Result<Head> {
    let agent = crate::store::agents::read_agent(aggregate)?;
    if aggregate.contains_key(QUARANTINE_FIELD) {
        return Err(corrupt().into());
    }
    let (incarnation, revision) = read_format(aggregate)?.ok_or_else(corrupt)?;
    let (
        prefetched_head,
        prefetched_audit,
        prefetched_unexpected_seal,
        prefetched_creation,
        prefetched_outside,
        segments_empty,
    ) = match prefetched {
        Some(prefetched) => (
            Some(prefetched.head),
            Some(prefetched.corrupt_audit),
            prefetched.unexpected_seal,
            prefetched.creation,
            prefetched.outside,
            prefetched.segments_empty,
        ),
        None => (None, None, None, None, None, false),
    };
    let has_corrupt_audit = match prefetched_audit {
        Some(None) => false,
        Some(Some(ref row)) if row.get_str("incarnation").ok() == Some(incarnation) => true,
        None | Some(Some(_)) => {
            let audits = majority_collection::<Document>(db, AUDITS);
            one(
                &audits,
                doc! {"agent_id":agent.id.as_str(),"incarnation":incarnation,"status":"corrupt"},
                Some(doc! {"_id":1}),
                None,
                session,
                snapshot,
                budget.as_deref_mut(),
            )
            .await?
            .is_some()
        }
    };
    if has_corrupt_audit {
        return Err(SandboxStoreError::Corrupt(
            "Agent log is quarantined by an integrity audit".into(),
        )
        .into());
    }

    let head_doc = match prefetched_head {
        Some(doc) => doc,
        None => {
            let heads = majority_collection(db, HEADS);
            one(
                &heads,
                doc! {"_id":agent.id.as_str()},
                None,
                None,
                session,
                snapshot,
                budget.as_deref_mut(),
            )
            .await?
        }
    };
    let head = Head::read(head_doc.ok_or_else(corrupt)?)?;
    if head.agent_id != agent.id.as_str()
        || head.incarnation != incarnation
        || head.revision != revision
        || u64::try_from(head.last_seq).ok() != Some(agent.conversation.last_seq)
    {
        return Err(corrupt().into());
    }
    if tail_budget
        .is_some_and(|(entries, bytes)| head.active_count > entries || head.active_bytes > bytes)
    {
        return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
    }
    let has_unexpected_seal = match prefetched_unexpected_seal {
        Some(row) => row.is_some(),
        None if segments_empty && head.active_ordinal == 0 => false,
        None => {
            let seals = majority_collection::<Document>(db, SEGMENTS);
            one(
                &seals,
                doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"ordinal":{"$gte":head.active_ordinal}},
                Some(doc! {"_id":1}),
                None,
                session,
                snapshot,
                budget.as_deref_mut(),
            )
            .await?
            .is_some()
        }
    };
    if has_unexpected_seal {
        return Err(corrupt().into());
    }
    if head.active_ordinal == 0 && head.last_seq > 0 {
        match prefetched_creation {
            Some(Some(row)) => validate_creation_row(&agent, &row)?,
            Some(None) => return Err(corrupt().into()),
            None => {
                validate_unsealed_creation(db, &agent, session, snapshot, budget.as_deref_mut())
                    .await?;
            }
        }
    }
    match store {
        Some(store) => {
            super::super::source_keys::prove_for_store(
                store,
                &head,
                session,
                snapshot,
                budget,
                prefetched_outside,
            )
            .await?;
        }
        None => {
            super::super::source_keys::prove_budgeted(db, &head, session, snapshot, budget).await?;
        }
    }
    Ok(head)
}

fn validate_creation_row(agent: &layer2_core::sandbox::Agent, row: &Document) -> Result<()> {
    let entry = read_entry(row)?;
    if entry.agent_id != agent.id
        || entry.seq != 1
        || !matches!(&entry.kind,
        AgentLogKind::Created { workspace_id, worktree_id }
        if workspace_id == &agent.workspace_id && worktree_id == agent.creation_worktree_id())
    {
        return Err(corrupt().into());
    }
    Ok(())
}

/// Until creation belongs to an immutable seal, even a page that does not
/// deliver that row must bind its lineage to the captured Agent.
pub(super) async fn validate_unsealed_creation(
    db: &Database,
    agent: &layer2_core::sandbox::Agent,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<()> {
    let source = majority_collection::<Document>(db, AGENT_LOG);
    let mut read = crate::store::mongo_read_telemetry::Read::find(source.name());
    let row = if let Some(budget) = budget {
        budget
            .document(
                &source,
                doc! {"agent_id":agent.id.as_str(),"seq":1_i64},
                None,
                session,
            )
            .await?
            .ok_or_else(corrupt)?
    } else {
        let query = crate::store::stale_turns::find_with_proof_budget(
            &source,
            doc! {"agent_id":agent.id.as_str(),"seq":1_i64},
            session,
            snapshot,
        );
        measure_evidence_read(EvidenceRead::SegmentedPoint, query)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?
    };
    let bytes = validate_unsealed_creation_row(agent, &row)?;
    read.document(bytes);
    read.complete();
    Ok(())
}

fn validate_unsealed_creation_row(
    agent: &layer2_core::sandbox::Agent,
    row: &Document,
) -> Result<usize> {
    let bytes = mongodb::bson::serialize_to_vec(row)
        .map_err(|_| corrupt())?
        .len();
    let entry = read_entry(row)?;
    if entry.agent_id != agent.id
        || entry.seq != 1
        || !matches!(&entry.kind,
        AgentLogKind::Created { workspace_id, worktree_id }
        if workspace_id == &agent.workspace_id && worktree_id == agent.creation_worktree_id())
    {
        return Err(corrupt().into());
    }
    Ok(bytes)
}

pub(in crate::store::agent_log_segments) async fn seal_at(
    store: &MongoSandboxStore,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Seal> {
    seal_at_from(&database(store), head, ordinal, session, snapshot, None).await
}

pub(in crate::store::agent_log_segments) async fn seal_at_from(
    db: &Database,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<Seal> {
    let seals = majority_collection(db, SEGMENTS);
    let seal = Seal::read(
        one(
            &seals,
            doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"ordinal":ordinal},
            None,
            None,
            session,
            snapshot,
            budget,
        )
        .await?
        .ok_or_else(corrupt)?,
    )?;
    if seal.agent_id != head.agent_id
        || seal.incarnation != head.incarnation
        || seal.ordinal != ordinal
    {
        return Err(corrupt().into());
    }
    Ok(seal)
}

pub(in crate::store::agent_log_segments) async fn containing(
    store: &MongoSandboxStore,
    head: &Head,
    seq: i64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Seal> {
    containing_from(&database(store), head, seq, session, snapshot, None).await
}

pub(super) async fn containing_from(
    db: &Database,
    head: &Head,
    seq: i64,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget>,
) -> Result<Seal> {
    let seals = majority_collection(db, SEGMENTS);
    let seal = Seal::read(one(&seals, doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"start_seq":{"$lte":seq}}, None, Some(doc! {"start_seq":-1}), session, snapshot, budget.as_deref_mut()).await?.ok_or_else(corrupt)?)?;
    if seal.agent_id != head.agent_id
        || seal.incarnation != head.incarnation
        || seal.start_seq > seq
        || seal.end_seq < seq
        || seal.ordinal >= head.active_ordinal
    {
        return Err(corrupt().into());
    }
    if seal.ordinal > 0 {
        let previous = seal_at_from(
            db,
            head,
            seal.ordinal - 1,
            session,
            snapshot,
            budget.as_deref_mut(),
        )
        .await?;
        seal.follows(&previous)?;
    }
    if seal.ordinal + 1 == head.active_ordinal {
        seal.precedes(head)?;
    } else {
        let next = seal_at_from(db, head, seal.ordinal + 1, session, snapshot, budget).await?;
        next.follows(&seal)?;
    }
    Ok(seal)
}

async fn one(
    source: &mongodb::Collection<Document>,
    filter: Document,
    projection: Option<Document>,
    sort: Option<Document>,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<Option<Document>> {
    if let Some(budget) = budget {
        return budget.document(source, filter, sort, session).await;
    }
    if projection.is_none() && sort.is_none() {
        let query =
            crate::store::stale_turns::find_with_proof_budget(source, filter, session, snapshot);
        return measure_evidence_read(EvidenceRead::SegmentedPoint, query)
            .await
            .map_err(TransactionLogError::Driver);
    }
    let mut find = source.find_one(filter);
    if let Some(projection) = projection {
        find = find.projection(projection);
    }
    if let Some(sort) = sort {
        find = find.sort(sort);
    }
    if snapshot {
        find = find.read_concern(ReadConcern::snapshot());
    }
    measure_evidence_read(EvidenceRead::SegmentedPoint, find.session(session))
        .await
        .map_err(TransactionLogError::Driver)
}

pub(in crate::store::agent_log_segments) async fn preview_head(
    store: &MongoSandboxStore,
    row: &Document,
    session: &mut ClientSession,
    budget: &mut PreviewBudget,
) -> Result<Head> {
    read_head_inner(
        &database(store),
        Some(store),
        row,
        session,
        true,
        None,
        Some(budget),
        None,
    )
    .await
}
pub(in crate::store::agent_log_segments) async fn preview_seal_at(
    store: &MongoSandboxStore,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    budget: &mut PreviewBudget,
) -> Result<Seal> {
    seal_at_from(&database(store), head, ordinal, session, true, Some(budget)).await
}
pub(in crate::store::agent_log_segments) async fn preview_containing(
    store: &MongoSandboxStore,
    head: &Head,
    seq: i64,
    session: &mut ClientSession,
    budget: &mut PreviewBudget,
) -> Result<Seal> {
    containing_from(&database(store), head, seq, session, true, Some(budget)).await
}
