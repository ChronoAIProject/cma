use super::*;
use crate::{
    agent_log_segments::{preview_budget::PreviewBudget, AUDITS, HEADS, SEGMENTS},
    stale_turns::proof_budget::find_with_proof_budget,
};
use std::future::Future;

pub mod creation;
pub mod head;
pub mod point;
pub mod seals;

pub struct PrefetchedHead {
    pub head: Option<Document>,
    pub corrupt_audit: Option<Document>,
    pub unexpected_seal: Option<Option<Document>>,
    pub creation: Option<Option<Document>>,
    pub outside: Option<bool>,
    pub segments_empty: bool,
}

// formal: core — Admit only the Head that matches the captured Agent within the tail budget. | MongoDB driver, session and BSON | Check the audit before the Head, then the seals, the creation row and the source keys in this order. Each of these checks names its own rule. | agent_log_segments::reads::metadata::head::head_decision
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
    use head::{head_decision, HeadDecision, HeadIdentity};
    if quarantined(
        db,
        &agent,
        incarnation,
        prefetched_audit,
        session,
        snapshot,
        budget.as_deref_mut(),
    )
    .await?
    {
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
        tail_budget,
    ) {
        HeadDecision::Foreign => return Err(corrupt().into()),
        HeadDecision::Capacity => return Err(SandboxStoreError::AgentLogCapacityExceeded.into()),
        HeadDecision::Current => {}
    }
    if unexpected_seal(
        db,
        &head,
        prefetched_unexpected_seal,
        segments_empty,
        session,
        snapshot,
        budget.as_deref_mut(),
    )
    .await?
    {
        return Err(corrupt().into());
    }
    check_creation(
        db,
        &agent,
        &head,
        prefetched_creation,
        session,
        snapshot,
        budget.as_deref_mut(),
    )
    .await?;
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

// formal: core — Find out if an integrity audit has quarantined this incarnation. | MongoDB driver and BSON | Use the captured audit row when there is one, otherwise read it on the caller's session. | agent_log_segments::reads::metadata::head::audit_plan
async fn quarantined<P: ReadPort>(
    db: &Database,
    agent: &layer2_core::sandbox::Agent,
    incarnation: &str,
    prefetched: Option<Option<Document>>,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<bool> {
    use head::{audit_plan, AuditObservation, AuditPlan};
    let observation = match prefetched.as_ref() {
        None => AuditObservation::Unread,
        Some(None) => AuditObservation::Absent,
        Some(Some(row)) => AuditObservation::Record(row.get_str("incarnation").ok()),
    };
    match audit_plan(incarnation, observation) {
        AuditPlan::Clear => Ok(false),
        AuditPlan::Quarantined => Ok(true),
        AuditPlan::Read => {
            let audits = majority_collection::<Document>(db, AUDITS);
            let row = one(
                &audits,
                doc! {"agent_id":agent.id.as_str(),"incarnation":incarnation,"status":"corrupt"},
                Some(doc! {"_id":1}),
                None,
                session,
                snapshot,
                budget,
            )
            .await?;
            Ok(row.is_some())
        }
    }
}

// formal: core — Find out if a seal exists at or above the active ordinal. | MongoDB driver and BSON | Use the captured observation when there is one, otherwise read the seal on the caller's session. | agent_log_segments::reads::metadata::head::seal_plan
async fn unexpected_seal<P: ReadPort>(
    db: &Database,
    head: &Head,
    prefetched: Option<Option<Document>>,
    segments_empty: bool,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<bool> {
    use head::{seal_plan, SealObservation};
    match seal_plan(
        prefetched.as_ref().map(Option::is_some),
        segments_empty,
        head.active_ordinal,
    ) {
        SealObservation::Unexpected => Ok(true),
        SealObservation::Clear => Ok(false),
        SealObservation::Read => {
            let seals = majority_collection::<Document>(db, SEGMENTS);
            let row = one(
                &seals,
                doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"ordinal":{"$gte":head.active_ordinal}},
                Some(doc! {"_id":1}),
                None,
                session,
                snapshot,
                budget,
            )
            .await?;
            Ok(row.is_some())
        }
    }
}

// formal: core — Bind the creation row to the Agent while no seal covers it. | MongoDB driver and BSON | Use the captured row when there is one, otherwise read it on the caller's session. | agent_log_segments::reads::metadata::head::creation_plan
async fn check_creation<P: ReadPort>(
    db: &Database,
    agent: &layer2_core::sandbox::Agent,
    head: &Head,
    prefetched: Option<Option<Document>>,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<()> {
    use head::{creation_plan, CreationPlan};
    match creation_plan(head.active_ordinal, head.last_seq, prefetched) {
        CreationPlan::Skip => Ok(()),
        CreationPlan::Validate(row) => validate_creation_row(agent, &row),
        CreationPlan::Missing => Err(corrupt().into()),
        CreationPlan::Read => {
            validate_unsealed_creation(db, agent, session, snapshot, budget).await
        }
    }
}

// formal: core — Bind the decoded creation event to its original Agent, Workspace and Worktree. | BSON and layer2_core AgentLogEntry | Compare the exact position, Agent, Workspace and Worktree. | agent_log_segments::reads::metadata::creation::creation_matches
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
// formal: core — Preserve the original bounded creation-row read on this session. | MongoDB driver and async observation | Address the first row and validate its lineage. | agent_log_segments::reads::metadata::creation::lookup_coordinates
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

// formal: core — Read the original creation row and account for its encoded bytes only after lineage validation. | BSON and async read | Validate with creation_matches before the bytes are observed. | agent_log_segments::reads::metadata::creation::lookup_coordinates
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
    // formal: core — Issue the original creation read on the selected path. | MongoDB driver | Read through the preview budget when there is one, otherwise as one measured point on the caller's session. | agent_log_segments::projection::point::rules::read_path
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

// formal: core — Measure the exact creation document before validating its lineage. | BSON serializer | Return the encoded size only for the matching creation row. | agent_log_segments::reads::metadata::creation::creation_matches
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

// formal: core — Read the exact seal point and qualify the decoded address. | MongoDB driver and BSON | Address the exact ordinal and require its row. | agent_log_segments::reads::metadata::seals::seal_matches
pub async fn seal_at_from<P: ReadPort>(
    db: &Database,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Seal> {
    let seals = majority_collection(db, SEGMENTS);
    let row = one(
        &seals,
        doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"ordinal":ordinal},
        None,
        None,
        session,
        snapshot,
        budget,
    )
    .await?
    .ok_or_else(corrupt)?;
    validate_seal_metadata_row(head, ordinal, row)
}

// formal: core — Preserve the BSON seal validator before matching its exact point address. | BSON and seal digest | Validate the stored seal, then compare its scope and ordinal. | agent_log_segments::reads::metadata::seals::seal_matches
pub fn validate_seal_metadata_row(head: &Head, ordinal: i64, row: Document) -> Result<Seal> {
    let seal = Seal::read(row)?;
    if !seals::seal_matches(
        seals::SealScope {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            ordinal,
        },
        seals::SealScope {
            agent: &seal.agent_id,
            incarnation: &seal.incarnation,
            ordinal: seal.ordinal,
        },
    ) {
        return Err(corrupt().into());
    }
    Ok(seal)
}

// formal: core — Check the requested sequence and bind the containing seal and original neighbors. | MongoDB driver, BSON and digest | Supply the original handles, session and budget to the containing read. | agent_log_segments::reads::metadata::seals::containing_neighbors
pub async fn containing_from<P: ReadPort>(
    db: &Database,
    head: &Head,
    seq: i64,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Seal> {
    let mut reader = MongoSeals::<P> {
        db,
        session,
        snapshot,
        budget,
    };
    containing_with(&mut reader, head, seq).await
}

pub trait SealReader {
    fn candidate(
        &mut self,
        filter: Document,
        sort: Document,
    ) -> impl Future<Output = Result<Option<Document>>> + Send;

    fn at(&mut self, head: &Head, ordinal: i64) -> impl Future<Output = Result<Seal>> + Send;
}

// formal: core — Apply the exact range and ordered seal links to one captured Head. | BSON and async seal reads | Select the seal by its range and check both of its neighbors. | agent_log_segments::reads::metadata::seals::containing_neighbors
pub async fn containing_with<R: SealReader>(reader: &mut R, head: &Head, seq: i64) -> Result<Seal> {
    let seal = Seal::read(reader.candidate(
        doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"start_seq":{"$lte":seq}},
        doc! {"start_seq":-1},
    ).await?.ok_or_else(corrupt)?)?;
    let neighbors = seals::containing_neighbors(
        seals::SealScope {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            ordinal: head.active_ordinal,
        },
        seals::SealScope {
            agent: &seal.agent_id,
            incarnation: &seal.incarnation,
            ordinal: seal.ordinal,
        },
        seal.start_seq,
        seal.end_seq,
        seq,
    )
    .ok_or_else(corrupt)?;
    if let Some(ordinal) = neighbors.previous {
        let previous = reader.at(head, ordinal).await?;
        seal.follows(&previous)?;
    }
    if let Some(ordinal) = neighbors.next_seal {
        let next = reader.at(head, ordinal).await?;
        next.follows(&seal)?;
    } else {
        seal.precedes(head)?;
    }
    Ok(seal)
}

struct MongoSeals<'a, P> {
    db: &'a Database,
    session: &'a mut ClientSession,
    snapshot: bool,
    budget: Option<&'a mut PreviewBudget<P>>,
}

impl<P: ReadPort> SealReader for MongoSeals<'_, P> {
    // formal: core — Read the selected candidate with the original session and concern. | MongoDB driver | Supply the original filter and order to the planned point read. | agent_log_segments::reads::metadata::point::rules::metadata_point
    async fn candidate(&mut self, filter: Document, sort: Document) -> Result<Option<Document>> {
        let seals = majority_collection(self.db, SEGMENTS);
        one(
            &seals,
            filter,
            None,
            Some(sort),
            self.session,
            self.snapshot,
            self.budget.as_deref_mut(),
        )
        .await
    }

    // formal: no decision — Forward the original Head, ordinal, session and budget.
    async fn at(&mut self, head: &Head, ordinal: i64) -> Result<Seal> {
        seal_at_from(
            self.db,
            head,
            ordinal,
            self.session,
            self.snapshot,
            self.budget.as_deref_mut(),
        )
        .await
    }
}

// formal: core — Preserve the original filter, options, budget and session in the planned point read. | MongoDB driver | Follow the planned path for this budget and snapshot. | agent_log_segments::reads::metadata::point::rules::metadata_point
async fn one<P: ReadPort>(
    source: &mongodb::Collection<Document>,
    filter: Document,
    projection: Option<Document>,
    sort: Option<Document>,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Option<Document>> {
    let mut reader = point::MongoMetadataReader::<P> {
        source,
        session,
        port: std::marker::PhantomData,
    };
    point::read_metadata_point(&mut reader, filter, projection, sort, snapshot, budget).await
}
