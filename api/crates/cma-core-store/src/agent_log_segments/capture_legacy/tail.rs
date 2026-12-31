//! Recover a recent legacy reply from a contiguous suffix in the caller's snapshot.
use super::*;
use crate::agent_log_codec::log_id;
use crate::agent_log_segments::active_proof::prepare::rules::{
    prepared_tail_row, TailEntry, TailOwner,
};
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

// formal: core — Read the bounded original suffix, verify membership and replay its Turn before returning a reply. | BSON, async reader and Layer 2 fold | prepared_tail_row, suffix_rules::suffix_limit, suffix_rules::suffix_row, suffix_rules::membership_matches, suffix_rules::suffix_step, suffix_rules::reply_action, suffix_rules::replay_row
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
    let creation_fields = match &creation.kind {
        AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } => Some((workspace_id.as_str(), worktree_id.as_str())),
        _ => None,
    };
    if !prepared_tail_row(
        TailOwner {
            agent: agent.id.as_str(),
            workspace: agent.workspace_id.as_str(),
            worktree: agent.creation_worktree_id().as_str(),
            last: 1,
        },
        1,
        TailEntry {
            agent: creation.agent_id.as_str(),
            sequence: creation.seq,
            creation: creation_fields,
        },
    ) || layer2_core::seconds_from_rfc3339(&creation.appended_at).is_none()
    {
        return Err(corrupt().into());
    }
    let mut turn = agent.conversation.active_turn;
    let mut candidate = None;
    let mut before = None;
    let mut turn_rows = Vec::new();
    let mut verified_start = false;
    let suffix_rows = suffix_limit(MAX_PREVIEW_ROWS as usize, proof_reads);
    for expected in (1..=through).rev().take(suffix_rows) {
        let raw = reader.preceding(agent.id.as_str(), before).await?;
        let row = Document::try_from(&raw).map_err(|_| corrupt())?;
        let entry = read_entry(&row)?;
        if !suffix_row(
            agent.id.as_str(),
            entry.agent_id.as_str(),
            expected,
            entry.seq,
            layer2_core::seconds_from_rfc3339(&entry.appended_at).is_some(),
        ) {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        let observed_event = event(&entry.kind);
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
            if !membership_matches(&observed_event, turn, recorded) {
                return Err(corrupt().into());
            }
        }
        // The preceding idle boundary rules out a nested or overlapping start.
        match suffix_step(entry.seq, turn, verified_start, observed_event) {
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
                let AgentLogKind::AgentMessage { content } = &entry.kind else {
                    return Err(corrupt().into());
                };
                candidate = match reply_action(candidate) {
                    ReplyAction::Retain(reply) => Some(reply),
                    ReplyAction::Normalize => {
                        normalize_reply_preview(content).map(|(text, truncated)| {
                            AssistantReplyPreview {
                                text,
                                truncated,
                                turn_sequence,
                                message_sequence: entry.seq,
                                appended_at: entry.appended_at.clone(),
                            }
                        })
                    }
                };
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
        if let Some(entry) = replay_row(turn, entry) {
            turn_rows.push(entry);
        }
        before = Some(expected as i64);
    }
    Ok(AgentReplyPreview::Unavailable)
}

// formal: no decision — Carry the original event kind and Turn fields into the view that suffix_step reads.
fn event(kind: &AgentLogKind) -> SuffixEvent<'_> {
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

    // formal: no decision — Apply the original final preview budget guard.
    fn check(&mut self) -> Result<(), TransactionLogError> {
        self.budget.check()
    }
}
