//! Recover a recent legacy reply from a contiguous suffix in the caller's snapshot.
use super::*;
use crate::agent_log_codec::log_id;
use crate::agent_log_segments::active_proof::prepare::tail::check_tail_row;
use suffix_rules::{
    membership_matches, replay_row, reply_action, suffix_limit, suffix_row, suffix_step,
    ReplyAction, SuffixEvent, SuffixStep,
};

// formal: core — Read the original descending legacy suffix on the caller's budget and session. | MongoDB driver | Supply the original collection, session and budget to the bounded suffix. | agent_log_segments::capture_legacy::suffix_rules::suffix_limit
pub(super) async fn preview<P: ReadPort>(
    source: &Collection<Document>,
    agent: &Agent,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
    proof_reads: usize,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let mut reader = MongoSuffix {
        source,
        session,
        budget,
    };
    preview_suffix(&mut reader, agent, proof_reads).await
}

pub trait SuffixRows {
    fn creation(
        &mut self,
        agent: &Agent,
    ) -> impl Future<Output = Result<Document, TransactionLogError>> + Send;
    fn preceding(
        &mut self,
        agent: &str,
        before: Option<i64>,
    ) -> impl Future<Output = Result<RawDocumentBuf, TransactionLogError>> + Send;
    fn check(&mut self) -> Result<(), TransactionLogError>;
}

// formal: core — Walk the bounded original suffix back to an idle boundary and return only the reply of a replayed Turn. | BSON, async reader and Layer 2 fold | Prove the creation row, then check each preceding row and its membership before its step. The checks, the row limit and the kept rows name their own rules. | agent_log_segments::capture_legacy::suffix_rules::suffix_step
pub async fn preview_suffix<R: SuffixRows>(
    reader: &mut R,
    agent: &Agent,
    proof_reads: usize,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let through = agent.conversation.last_seq;
    // One indexed creation point and at most 127 consecutive log rows. The
    // sibling complete-fold reader retains the original short-history contract.
    let creation = reader.creation(agent).await?;
    let creation = read_entry(&creation)?;
    check_tail_row(agent, 1, 1, &creation)?;
    if layer2_core::seconds_from_rfc3339(&creation.appended_at).is_none() {
        return Err(corrupt().into());
    }
    let mut turn = agent.conversation.active_turn;
    let mut candidate = None;
    let mut before = None;
    let mut turn_rows = Vec::new();
    let mut verified_start = false;
    for expected in (1..=through).rev().take(suffix_rows(proof_reads)) {
        let raw = reader.preceding(agent.id.as_str(), before).await?;
        let row = Document::try_from(&raw).map_err(|_| corrupt())?;
        let entry = read_entry(&row)?;
        check_suffix_row(agent, &entry, expected)?;
        match read_step(&row, &entry, turn, verified_start)? {
            SuffixStep::Boundary => {
                reader.check()?;
                return Ok(AgentReplyPreview::Ready {
                    source_through_seq: through,
                    reply: candidate.ok_or_else(corrupt)?,
                });
            }
            SuffixStep::Corrupt => return Err(corrupt().into()),
            SuffixStep::Enter(source) => turn = Some(source),
            SuffixStep::Message(turn_sequence) => {
                candidate = keep_reply(candidate, &entry, turn_sequence)?;
            }
            SuffixStep::ValidateStart => {
                // A queued Turn can inherit an input earlier than its start.
                // A suffix without that original input cannot certify it.
                if AgentLogProjectionState::queued_owner(&entry).is_some() {
                    return Ok(AgentReplyPreview::Unavailable);
                }
                let mut fold = AgentLogProjectionState::default();
                fold.through_seq = entry.seq - 1;
                fold.latest_conversation = agent
                    .conversation
                    .conversation_id
                    .clone()
                    .zip(agent.conversation.runtime_generation);
                for source in std::iter::once(&entry).chain(turn_rows.iter().rev()) {
                    fold.observe(agent, source, None)
                        .map_err(SandboxStoreError::Corrupt)?;
                }
                if fold.steering.is_some() {
                    return Err(corrupt().into());
                }
                verified_start = candidate.is_some();
                turn_rows.clear();
                turn = None;
            }
            SuffixStep::Keep => {}
        }
        retain_row(&mut turn_rows, turn, entry);
        before = Some(expected as i64);
    }
    Ok(AgentReplyPreview::Unavailable)
}

// formal: core — Keep the proof reads and the suffix within one row limit. | Preview read counter | Subtract the reads that the proof already used. | agent_log_segments::capture_legacy::suffix_rules::suffix_limit
fn suffix_rows(proof_reads: usize) -> usize {
    suffix_limit(MAX_PREVIEW_ROWS as usize, proof_reads)
}

// formal: core — Accept a suffix row only at its own position, for its own Agent and with a valid time. | Layer 2 log entry and time parser | Report any other row as a sequence conflict. | agent_log_segments::capture_legacy::suffix_rules::suffix_row
fn check_suffix_row(
    agent: &Agent,
    entry: &AgentLogEntry,
    expected: u64,
) -> Result<(), SandboxStoreError> {
    if !suffix_row(
        agent.id.as_str(),
        entry.agent_id.as_str(),
        expected,
        entry.seq,
        layer2_core::seconds_from_rfc3339(&entry.appended_at).is_some(),
    ) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(())
}

// formal: core — Require that a row with a stored ordinal belongs to the Turn that the suffix observed. | BSON | Skip a row without an ordinal and report a missing or different Turn as corrupt. | agent_log_segments::capture_legacy::suffix_rules::membership_matches
fn check_membership(
    row: &Document,
    event: &SuffixEvent<'_>,
    turn: Option<u64>,
) -> Result<(), SandboxStoreError> {
    if row
        .get("seq_no")
        .is_some_and(|v| !matches!(v, mongodb::bson::Bson::Null))
    {
        // The codec checks the ordinal against its recorded Turn. The suffix
        // must independently agree with that membership.
        let recorded = row
            .get_str("turn_id")
            .map_err(|_| corrupt())?
            .parse::<u64>()
            .map_err(|_| corrupt())?;
        if !membership_matches(event, turn, recorded) {
            return Err(corrupt());
        }
    }
    Ok(())
}

// formal: core — Keep the newest reply that has visible text. | Layer 2 reply normalization | Normalize an older message only while no reply is kept. | agent_log_segments::capture_legacy::suffix_rules::reply_action
fn keep_reply(
    candidate: Option<AssistantReplyPreview>,
    entry: &AgentLogEntry,
    turn_sequence: u64,
) -> Result<Option<AssistantReplyPreview>, SandboxStoreError> {
    let Some(content) = reply_text(&entry.kind) else {
        return Err(corrupt());
    };
    Ok(match reply_action(candidate) {
        ReplyAction::Retain(reply) => Some(reply),
        ReplyAction::Normalize => {
            normalize_reply_preview(content).map(|(text, truncated)| AssistantReplyPreview {
                text,
                truncated,
                turn_sequence,
                message_sequence: entry.seq,
                appended_at: entry.appended_at.clone(),
            })
        }
    })
}

// formal: core — Keep a row for the replay only while its Turn is open. | Layer 2 log entry | Append it after the newer rows. | agent_log_segments::capture_legacy::suffix_rules::replay_row
fn retain_row(rows: &mut Vec<AgentLogEntry>, turn: Option<u64>, entry: AgentLogEntry) {
    if let Some(entry) = replay_row(turn, entry) {
        rows.push(entry);
    }
}

#[doc(hidden)]
// formal: blocked — Name one stored event for the reverse walk. | Layer 2 event type | Decided by suffix_rules::suffix_step from this view. | agent_log_capture_legacy::the_reverse_walk_sees_every_event_as_its_own_kind
pub fn suffix_event(kind: &AgentLogKind) -> SuffixEvent<'_> {
    match kind {
        AgentLogKind::TurnCompleted { turn_sequence }
        | AgentLogKind::TurnFailed { turn_sequence, .. }
        | AgentLogKind::TurnInterrupted { turn_sequence } => SuffixEvent::Terminal(*turn_sequence),
        AgentLogKind::AgentMessage { .. } => SuffixEvent::Message,
        AgentLogKind::TurnStarted { turn_sequence, .. } => SuffixEvent::Start(*turn_sequence),
        AgentLogKind::ConversationOpened {
            conversation_id,
            runtime_generation,
        } => SuffixEvent::Opened {
            conversation: conversation_id.trim(),
            generation: *runtime_generation,
        },
        AgentLogKind::RuntimeGenerationRetired { .. }
        | AgentLogKind::Stopped { .. }
        | AgentLogKind::Deleted => SuffixEvent::Lifecycle,
        AgentLogKind::Created { .. } => SuffixEvent::Created,
        _ => SuffixEvent::Other,
    }
}

// formal: core — Take the next step of the reverse walk from the original event. | Layer 2 event types and BSON | Name the event with suffix_event and check its membership first. | agent_log_segments::capture_legacy::suffix_rules::suffix_step
fn read_step(
    row: &Document,
    entry: &AgentLogEntry,
    turn: Option<u64>,
    verified_start: bool,
) -> Result<SuffixStep, SandboxStoreError> {
    let event = suffix_event(&entry.kind);
    check_membership(row, &event, turn)?;
    // The preceding idle boundary rules out a nested or overlapping start.
    Ok(suffix_step(entry.seq, turn, verified_start, event))
}

struct MongoSuffix<'a, P> {
    source: &'a Collection<Document>,
    session: &'a mut ClientSession,
    budget: &'a mut PreviewBudget<P>,
}

impl<P: ReadPort> SuffixRows for MongoSuffix<'_, P> {
    // formal: core — Read the exact indexed creation point on the original snapshot. | BSON and MongoDB driver | Use the creation ID and its Agent within the preview budget and report an absent row as corrupt. | agent_log_segments::preview_budget::rules::query_plan
    async fn creation(&mut self, agent: &Agent) -> Result<Document, TransactionLogError> {
        self.budget
            .document(
                self.source,
                doc! {"_id":log_id(&agent.id,1), "agent_id":agent.id.as_str()},
                None,
                self.session,
            )
            .await?
            .ok_or_else(|| corrupt().into())
    }

    // formal: core — Read the next descending original point with the exact preceding bound. | BSON and MongoDB driver | Bound the read below the previous position and report an absent row as a sequence conflict. | agent_log_segments::preview_budget::rules::query_plan
    async fn preceding(
        &mut self,
        agent: &str,
        before: Option<i64>,
    ) -> Result<RawDocumentBuf, TransactionLogError> {
        let filter = match before {
            None => doc! {"agent_id":agent},
            Some(previous) => doc! {"agent_id":agent, "seq":{"$lt":previous}},
        };
        self.budget
            .preceding_log_row(self.source, filter, self.session)
            .await?
            .ok_or_else(|| SandboxStoreError::SequenceConflict.into())
    }

    // formal: core — Apply the original final preview budget guard. | agent_log_reader_rules::permits_preview_read
    fn check(&mut self) -> Result<(), TransactionLogError> {
        self.budget.check()
    }
}
