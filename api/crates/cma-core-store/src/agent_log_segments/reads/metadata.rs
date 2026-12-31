use super::*;
use crate::{
    agent_log_reader_rules::{
        active_tail_fits, captured_head_matches, containing_seal, seal_neighbors,
    },
    agent_log_segments::{preview_budget::PreviewBudget, AUDITS, HEADS, SEGMENTS},
    stale_turns::proof_budget::find_with_proof_budget,
};
use mongodb::options::ReadConcern;
use std::future::Future;

pub mod creation;

pub struct PrefetchedHead {
    pub head: Option<Document>,
    pub corrupt_audit: Option<Document>,
    pub unexpected_seal: Option<Option<Document>>,
    pub creation: Option<Option<Document>>,
    pub outside: Option<bool>,
    pub segments_empty: bool,
}

// formal: open — Validate exact captured metadata, lineage and neighboring boundaries in order.
#[allow(clippy::too_many_arguments)]
pub async fn read_head_inner<P: ReadPort>(
    db: &Database,
    index_cache: Option<&AtomicBool>,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    tail_budget: Option<(i64, i64)>,
    mut budget: Option<&mut PreviewBudget<P>>,
    prefetched: Option<PrefetchedHead>,
) -> Result<Head> {
    let agent = P::read_agent(aggregate)?;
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
    if !captured_head_matches(
        head.agent_id == agent.id.as_str(),
        head.incarnation == incarnation,
        head.revision,
        u64::try_from(head.last_seq).ok(),
        revision,
        agent.conversation.last_seq,
    ) {
        return Err(corrupt().into());
    }
    if !active_tail_fits(head.active_count, head.active_bytes, tail_budget) {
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
    source_keys::prove(
        db,
        index_cache,
        &head,
        session,
        snapshot,
        budget,
        index_cache.and(prefetched_outside),
    )
    .await?;
    Ok(head)
}

// formal: core — Bind the decoded creation event to its original Agent, Workspace and Worktree. | BSON and layer2_core AgentLogEntry | reads::metadata::creation::creation_matches
fn validate_creation_row(agent: &layer2_core::sandbox::Agent, row: &Document) -> Result<()> {
    let entry = read_entry(row)?;
    let location = match &entry.kind {
        AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } => Some((workspace_id.as_str(), worktree_id.as_str())),
        _ => None,
    };
    if !creation::creation_matches(
        creation::CreationIdentity {
            agent: agent.id.as_str(),
            workspace: agent.workspace_id.as_str(),
            worktree: agent.creation_worktree_id().as_str(),
        },
        entry.agent_id.as_str(),
        entry.seq,
        location,
    ) {
        return Err(corrupt().into());
    }
    Ok(())
}

/// Until creation belongs to an immutable seal, even a page that does not
/// deliver that row must bind its lineage to the captured Agent.
// formal: core — Preserve the original bounded creation-row read on this session. | MongoDB driver and async observation | creation::lookup_coordinates, creation::creation_matches
pub async fn validate_unsealed_creation<P: ReadPort>(
    db: &Database,
    agent: &layer2_core::sandbox::Agent,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<()> {
    let source = majority_collection::<Document>(db, AGENT_LOG);
    let observation = P::find(source.name());
    let mut reader = MongoCreationReader::<P> {
        source,
        session,
        snapshot,
        budget,
        observation,
    };
    validate_unsealed_creation_with(&mut reader, agent).await
}

pub trait CreationReader {
    fn read(&mut self, filter: Document) -> impl Future<Output = Result<Option<Document>>> + Send;
    fn document(&mut self, bytes: usize);
    fn complete(&mut self);
}

// formal: core — Read the original creation row and account for its encoded bytes only after lineage validation. | BSON and async read | creation::lookup_coordinates, creation::creation_matches
pub async fn validate_unsealed_creation_with<R: CreationReader>(
    reader: &mut R,
    agent: &layer2_core::sandbox::Agent,
) -> Result<()> {
    let (source, sequence) = creation::lookup_coordinates(agent.id.as_str());
    let row = reader
        .read(doc! {"agent_id":source, "seq":sequence})
        .await?
        .ok_or_else(corrupt)?;
    let bytes = validate_unsealed_creation_row(agent, &row)?;
    reader.document(bytes);
    reader.complete();
    Ok(())
}

struct MongoCreationReader<'a, P: ReadPort> {
    source: mongodb::Collection<Document>,
    session: &'a mut ClientSession,
    snapshot: bool,
    budget: Option<&'a mut PreviewBudget<P>>,
    observation: P::Observation,
}

impl<P: ReadPort> CreationReader for MongoCreationReader<'_, P> {
    // formal: core — Apply the existing point path using the original session, snapshot and bound. | MongoDB driver | projection::point::rules::read_path
    async fn read(&mut self, filter: Document) -> Result<Option<Document>> {
        use crate::agent_log_segments::projection::point::rules::{read_path, ReadPath};
        match read_path(self.budget.as_deref_mut(), self.snapshot) {
            ReadPath::Budgeted { budget } => {
                budget
                    .document(&self.source, filter, None, self.session)
                    .await
            }
            ReadPath::Point { snapshot } => {
                let query = find_with_proof_budget(&self.source, filter, self.session, snapshot);
                P::measure_segmented_point(query)
                    .await
                    .map_err(TransactionLogError::Driver)
            }
        }
    }

    // formal: no decision — Forward the encoded byte count unchanged.
    fn document(&mut self, bytes: usize) {
        self.observation.document(bytes);
    }

    // formal: no decision — Complete the same observation.
    fn complete(&mut self) {
        self.observation.complete();
    }
}

// formal: core — Measure the exact creation document before validating its lineage. | BSON serializer | reads::metadata::creation::creation_matches
pub fn validate_unsealed_creation_row(
    agent: &layer2_core::sandbox::Agent,
    row: &Document,
) -> Result<usize> {
    let bytes = mongodb::bson::serialize_to_vec(row)
        .map_err(|_| corrupt())?
        .len();
    validate_creation_row(agent, row)?;
    Ok(bytes)
}

// formal: open — Read the exact ordinal and reject a different Agent, incarnation or ordinal.
pub async fn seal_at_from<P: ReadPort>(
    db: &Database,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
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

// formal: open — Check requested sequence and bind both neighboring seals to the containing seal.
pub async fn containing_from<P: ReadPort>(
    db: &Database,
    head: &Head,
    seq: i64,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<P>>,
) -> Result<Seal> {
    let seals = majority_collection(db, SEGMENTS);
    let seal = Seal::read(one(&seals, doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"start_seq":{"$lte":seq}}, None, Some(doc! {"start_seq":-1}), session, snapshot, budget.as_deref_mut()).await?.ok_or_else(corrupt)?)?;
    if !containing_seal(
        seal.agent_id == head.agent_id && seal.incarnation == head.incarnation,
        seal.start_seq,
        seal.end_seq,
        seal.ordinal,
        head.active_ordinal,
        seq,
    ) {
        return Err(corrupt().into());
    }
    let neighbors = seal_neighbors(seal.ordinal, head.active_ordinal);
    if let Some(ordinal) = neighbors.previous {
        let previous =
            seal_at_from(db, head, ordinal, session, snapshot, budget.as_deref_mut()).await?;
        seal.follows(&previous)?;
    }
    if let Some(ordinal) = neighbors.next_seal {
        let next = seal_at_from(db, head, ordinal, session, snapshot, budget).await?;
        next.follows(&seal)?;
    } else {
        seal.precedes(head)?;
    }
    Ok(seal)
}

// formal: open — Preserve projection, sort, budget and snapshot selection for point reads.
async fn one<P: ReadPort>(
    source: &mongodb::Collection<Document>,
    filter: Document,
    projection: Option<Document>,
    sort: Option<Document>,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Option<Document>> {
    if let Some(budget) = budget {
        return budget.document(source, filter, sort, session).await;
    }
    if projection.is_none() && sort.is_none() {
        let query = find_with_proof_budget(source, filter, session, snapshot);
        return P::measure_segmented_point(query)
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
    P::measure_segmented_point(find.session(session))
        .await
        .map_err(TransactionLogError::Driver)
}
