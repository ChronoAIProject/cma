//! One physical legacy unit: fold once and retain raw leaf hashes, never text.
use super::{
    corrupt, digest,
    preview_budget::PreviewBudget,
    read_observation::{ReadObservation, ReadPort},
    Head, TransactionLogError, MAX_BYTES, MAX_ENTRIES, MIGRATION, READER,
};
use crate::{agent_log_codec::read_entry, agent_log_reader_rules::charge_segment_row};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    normalize_reply_preview, store::SandboxStoreError, Agent, AgentLogEntry,
    AgentLogEvidenceChange, AgentLogKind, AgentLogProjectionState, AgentReplyPreview,
    AgentTranscriptRole, AssistantReplyPreview, BoundedAgentLogFold,
};
use mongodb::{
    bson::{doc, Binary, Document, RawDocumentBuf},
    options::ReadConcern,
    ClientSession, Collection, SessionCursor,
};
use std::future::{Future, IntoFuture};

pub mod preview_rules;
pub mod rules;
pub mod suffix_rules;

pub trait LegacyScan: Send {
    // An explicit Send return lets transaction callers await the observed
    // driver future under a higher-ranked session borrow.
    fn observe<'a, F>(&'a mut self, future: F, record_poll: bool) -> BoxFuture<'a, F::Output>
    where
        F: Future + Send + 'a;

    fn document(&mut self, encoded_bytes: usize);
    fn complete(&mut self);
}

pub struct LegacyCapture {
    pub incarnation: String,
    pub latest_entry: Option<AgentLogEntry>,
    pub projection: AgentLogProjectionState,
    pub max_opened_generation: u64,
    pub max_retired_generation: u64,
    pub active_head: Head,
    pub active_leaf_digests: Binary,
}

// formal: core — Admit and read the full legacy source in its original transaction. | MongoDB driver | Refuse a log above the full capture limit before the first query, then certify every row. | agent_log_segments::capture_legacy::rules::admits_full_capture
pub async fn read<P: ReadPort, S: LegacyScan>(
    source_rows: &Collection<Document>,
    agent: &Agent,
    session: &mut ClientSession,
    snapshot: bool,
    begin_scan: impl FnOnce() -> S + Send,
) -> Result<LegacyCapture, TransactionLogError> {
    if !rules::admits_full_capture(agent.conversation.last_seq, MAX_ENTRIES as u64) {
        return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
    }
    let mut scan = begin_scan();
    let source = source_rows.clone_with_type::<RawDocumentBuf>();
    let read = P::find(source.name());
    let query = source
        .find(doc! {"agent_id":agent.id.as_str()})
        .sort(doc! {"seq":1})
        .limit(MAX_ENTRIES + 1)
        .batch_size(64);
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let cursor = scan
        .observe(query.session(&mut *session).into_future(), false)
        .await
        .map_err(TransactionLogError::Driver)?;
    let mut rows = MongoLegacy::<P, S> {
        cursor,
        session,
        read,
        scan,
    };
    capture_rows(&mut rows, agent).await
}

pub trait LegacyRows {
    fn next(
        &mut self,
    ) -> impl Future<Output = Result<Option<RawDocumentBuf>, TransactionLogError>> + Send;
    fn complete(&mut self);
}

// formal: core — Return the capture only of a log whose every position was read. | Raw BSON, SHA-256 and driver cursor | Check each owner, position and size and fold the semantic order before the final count. Each check names its own rule. | agent_log_segments::capture_legacy::rules::capture_complete
pub async fn capture_rows<R: LegacyRows>(
    rows: &mut R,
    agent: &Agent,
) -> Result<LegacyCapture, TransactionLogError> {
    check_capture_limit(agent, MAX_ENTRIES as u64)?;
    let incarnation = digest::incarnation(agent);
    let mut fold = BoundedAgentLogFold::default();
    let mut leaves = Vec::new();
    let mut count = 0_i64;
    let mut bytes = 0_i64;
    let mut latest_entry = None;
    let mut generations = (0, 0);
    while let Some(raw) = rows.next().await? {
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        count = next_count(agent, &entry, count)?;
        bytes = charge_source(bytes, &raw)?;
        generations = observe_generations(generations, &entry);
        // The shared fold validates original creation lineage, semantic order,
        // native identity and the exact aggregate, including queued input hashes.
        fold.observe(agent, &entry)
            .map_err(SandboxStoreError::Corrupt)?;
        leaves.extend_from_slice(
            &digest::leaf(agent.id.as_str(), &incarnation, count, raw.as_bytes()).bytes,
        );
        latest_entry = Some(entry);
    }
    if !rules::capture_complete(count, agent.conversation.last_seq) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    let projection = fold.finish(agent).map_err(SandboxStoreError::Corrupt)?;
    let head = Head {
        agent_id: agent.id.to_string(),
        format_version: 1,
        incarnation: incarnation.clone(),
        revision: i64::try_from(agent.revision).map_err(|_| corrupt())?,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: count,
        active_count: count,
        active_bytes: bytes,
        previous_seal: None,
        lifetime_count: count,
        lifetime_bytes: bytes,
        projection_format: 1,
        evidence_generation: "captured-legacy".into(),
        projection_through: count,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    head.validate()?;
    rows.complete();
    Ok(LegacyCapture {
        incarnation,
        latest_entry,
        projection,
        max_opened_generation: generations.0,
        max_retired_generation: generations.1,
        active_head: head,
        active_leaf_digests: digest::binary(leaves),
    })
}

// formal: core — Refuse a log above the caller's row limit. | Layer 2 Agent | Report it as exceeded capacity. | agent_log_segments::capture_legacy::rules::admits_full_capture
fn check_capture_limit(agent: &Agent, limit: u64) -> Result<(), SandboxStoreError> {
    if !rules::admits_full_capture(agent.conversation.last_seq, limit) {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    Ok(())
}

// formal: core — Accept the next row only at its own position and for its own Agent. | Layer 2 log entry | Report any other row as a sequence conflict. | agent_log_segments::capture_legacy::rules::capture_row
fn next_count(agent: &Agent, entry: &AgentLogEntry, count: i64) -> Result<i64, SandboxStoreError> {
    rules::capture_row(
        agent.id.as_str(),
        entry.agent_id.as_str(),
        count,
        entry.seq,
        agent.conversation.last_seq,
        MAX_ENTRIES,
    )
    .ok_or(SandboxStoreError::SequenceConflict)
}

// formal: core — Charge one original row against the capture limit. | BSON | Count the raw bytes, report an overrun as exceeded capacity and an unrepresentable size as corrupt. | agent_log_reader_rules::charge_segment_row
fn charge_source(bytes: i64, raw: &RawDocumentBuf) -> Result<i64, SandboxStoreError> {
    let length = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
    charge_segment_row(bytes, length, MAX_BYTES).ok_or(SandboxStoreError::AgentLogCapacityExceeded)
}

#[doc(hidden)]
// formal: blocked — Name one stored event for the generation rule. | Layer 2 event type | Decided by rules::observe_generation from this view. | agent_log_capture_legacy::a_capture_sees_only_the_opened_and_the_new_generation
pub fn generation_event(kind: &AgentLogKind) -> rules::Generation {
    match kind {
        AgentLogKind::ConversationOpened {
            runtime_generation, ..
        } => rules::Generation::Opened(*runtime_generation),
        AgentLogKind::RuntimeGenerationRetired {
            runtime_generation, ..
        } => rules::Generation::Retired(*runtime_generation),
        _ => rules::Generation::Other,
    }
}

// formal: core — Keep the highest opened and retired runtime generation. | Layer 2 log events | Name the event with generation_event. | agent_log_segments::capture_legacy::rules::observe_generation
fn observe_generations((opened, retired): (u64, u64), entry: &AgentLogEntry) -> (u64, u64) {
    rules::observe_generation(opened, retired, generation_event(&entry.kind))
}

struct MongoLegacy<'a, P: ReadPort, S> {
    cursor: SessionCursor<RawDocumentBuf>,
    session: &'a mut ClientSession,
    read: P::Observation,
    scan: S,
}

impl<P: ReadPort, S: LegacyScan> LegacyRows for MongoLegacy<'_, P, S> {
    // formal: core — Observe the exact size of each returned row before decoding. | MongoDB cursor and scan observer | Advance the original cursor on the caller's session and report no size at its end. | agent_log_segments::capture_legacy::rules::observed_bytes
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        let row = self
            .scan
            .observe(
                self.read.next_in_session(&mut self.cursor, self.session),
                true,
            )
            .await
            .map_err(TransactionLogError::Driver)?;
        let bytes = rules::observed_bytes(row.as_ref().map(|row| row.as_bytes()));
        if let Some(bytes) = bytes {
            self.scan.document(bytes);
        }
        Ok(row)
    }

    // formal: no decision — Complete the original read and scan observations in order.
    fn complete(&mut self) {
        self.read.complete();
        self.scan.complete();
    }
}

mod tail;
#[doc(hidden)]
pub use tail::suffix_event;

pub use tail::{preview_suffix, SuffixRows};

const MAX_PREVIEW_ROWS: u64 = 128;

// formal: core — Apply the exact preview route on the caller's MongoDB session and budget. | MongoDB driver | Choose the complete fold or the bounded suffix from the captured length and the reads already used. | agent_log_segments::capture_legacy::preview_rules::preview_route
pub async fn preview<P: ReadPort>(
    source: &Collection<Document>,
    agent: &Agent,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
    before_proof: usize,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let through = agent.conversation.last_seq;
    match preview_rules::preview_route(through, MAX_PREVIEW_ROWS, before_proof, budget.reads) {
        preview_rules::PreviewRoute::Complete => {
            let mut reader = MongoPreview {
                source,
                session,
                budget,
            };
            preview_with_reader(&mut reader, agent).await
        }
        preview_rules::PreviewRoute::Suffix(proof_reads) => {
            // Keep the original underflow behavior if the observed read counter regresses.
            let proof_reads = proof_reads.unwrap_or_else(|| budget.reads - before_proof);
            tail::preview(source, agent, session, budget, proof_reads).await
        }
    }
}

pub trait LegacyPreviewRows {
    fn row_at(
        &mut self,
        agent: &str,
        offset: u64,
    ) -> impl Future<Output = Result<Option<RawDocumentBuf>, TransactionLogError>> + Send;
    fn check(&mut self) -> Result<(), TransactionLogError>;
}

// formal: core — Walk the complete original source and retain its qualified reply. | BSON, async reader and Layer 2 fold | Require each contiguous row and the exact end and take the reply from its own evidence. The limit, the end and the reply name their own rules. | agent_log_segments::capture_legacy::preview_rules::preview_row
pub async fn preview_with_reader<R: LegacyPreviewRows>(
    reader: &mut R,
    agent: &Agent,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let through = agent.conversation.last_seq;
    check_capture_limit(agent, MAX_PREVIEW_ROWS)?;
    let mut fold = BoundedAgentLogFold::default();
    let mut reply = None;
    // The bounded offset traverses the whole ordered source, including malformed
    // sequence keys that a numeric seek could skip.
    for offset in 0..=through {
        let raw = reader.row_at(agent.id.as_str(), offset).await?;
        let Some(raw) = raw else {
            check_end(offset, through)?;
            break;
        };
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        if !preview_rules::preview_row(
            agent.id.as_str(),
            entry.agent_id.as_str(),
            offset,
            through,
            entry.seq,
        ) {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        let changes = fold
            .observe(agent, &entry)
            .map_err(SandboxStoreError::Corrupt)?;
        if let Some(content) = reply_text(&entry.kind) {
            let turn_sequence = reply_turn(changes, entry.seq)?;
            if let Some((text, truncated)) = normalize_reply_preview(content) {
                reply = Some(AssistantReplyPreview {
                    text,
                    truncated,
                    message_sequence: entry.seq,
                    turn_sequence,
                    appended_at: entry.appended_at,
                });
            }
        }
    }
    fold.finish(agent).map_err(SandboxStoreError::Corrupt)?;
    reader.check()?;
    Ok(match reply {
        Some(reply) => AgentReplyPreview::Ready {
            source_through_seq: through,
            reply,
        },
        None => AgentReplyPreview::None {
            source_through_seq: through,
        },
    })
}

// formal: core — Accept the end of the source only after the last captured row. | Async read port | Report an earlier end as a sequence conflict. | agent_log_segments::capture_legacy::preview_rules::preview_absence
fn check_end(offset: u64, through: u64) -> Result<(), SandboxStoreError> {
    if !preview_rules::preview_absence(offset, through) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Read the text of an Agent message and of no other event. | Layer 2 event type | The stored text is returned unchanged. | agent_log_capture_legacy::only_an_agent_message_has_reply_text
pub fn reply_text(kind: &AgentLogKind) -> Option<&str> {
    match kind {
        AgentLogKind::AgentMessage { content } => Some(content),
        _ => None,
    }
}

#[doc(hidden)]
// formal: blocked — Name the evidence of an Agent message and of no other change. | Layer 2 evidence type | Decided by preview_rules::reply_turn from this view. | agent_log_capture_legacy::only_an_agent_message_is_reply_evidence
pub fn reply_evidence(change: AgentLogEvidenceChange) -> Option<preview_rules::ReplyEvidence> {
    match change {
        AgentLogEvidenceChange::Message {
            sequence,
            turn_sequence,
            role: AgentTranscriptRole::Agent,
        } => Some(preview_rules::ReplyEvidence {
            sequence,
            turn: turn_sequence,
        }),
        _ => None,
    }
}

// formal: core — Take the Turn of a reply from the evidence of its own row. | Layer 2 fold | Keep the reply_evidence of this fold step and report missing evidence as corrupt. | agent_log_segments::capture_legacy::preview_rules::reply_turn
fn reply_turn(
    changes: impl IntoIterator<Item = AgentLogEvidenceChange>,
    sequence: u64,
) -> Result<u64, SandboxStoreError> {
    let replies: Vec<_> = changes.into_iter().filter_map(reply_evidence).collect();
    let (_, turn) = preview_rules::reply_turn(&replies, sequence).ok_or_else(corrupt)?;
    Ok(turn)
}

struct MongoPreview<'a, P> {
    source: &'a Collection<Document>,
    session: &'a mut ClientSession,
    budget: &'a mut PreviewBudget<P>,
}

impl<P: ReadPort> LegacyPreviewRows for MongoPreview<'_, P> {
    // formal: core — Read the original sorted Agent offset on the caller's session. | MongoDB driver and BSON | Use the exact offset and the original order within the preview budget. | agent_log_segments::preview_budget::rules::query_plan
    async fn row_at(
        &mut self,
        agent: &str,
        offset: u64,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.budget
            .raw_at_offset(
                self.source,
                doc! {"agent_id": agent},
                Some(doc! {"seq": 1}),
                offset,
                self.session,
            )
            .await
    }

    // formal: core — Apply the original final preview budget check. | agent_log_reader_rules::permits_preview_read
    fn check(&mut self) -> Result<(), TransactionLogError> {
        self.budget.check()
    }
}
