//! Bounded semantic-row readers for the format-2 Agent log.
//!
//! The segment reader validates every source row and seal in the caller's
//! snapshot. Consumers retain only rows that can affect their fold, so a long
//! history never becomes a second complete-log allocation. Legacy callers keep
//! their existing proof and fallback path.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_reader_rules::authorized_end,
    agent_log_reads::{
        integrity::{LogReadIntegrity, PreparedIntegrity},
        rules::{next_row, window_complete},
        snapshot_session, transaction_error,
    },
    agent_log_segments::{
        answer::FinalAnswerRead,
        capture::{self, CaptureMode, CapturedLog},
        evidence::EvidenceRecord,
        projection, read_format,
        read_observation::ReadPort,
        reads::{
            certified::{read_head, visit_range},
            LogRange,
        },
        TransactionLogError,
    },
    agent_log_storage::{
        agent_log_document,
        legacy_proof::{read::check_creation, rules::reads_legacy},
    },
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentTranscript,
    AgentTranscriptPage, AgentTranscriptPageRequest, AgentUsageReading,
};
use mongodb::ClientSession;

pub mod page;
pub mod reply_preview;
#[doc(hidden)]
pub mod rules;
pub mod transcript;

pub use crate::agent_log_reader_rules::COMPATIBILITY_PAGE_ROWS as PAGE_SIZE;
use rules::{
    admits_snapshot, range_plan, retains_row, same_range_source, selected_history, usage_source,
    RangePlan, SelectedHistory, UsageSource,
};

/// Read the usage of a log that is still in the legacy format.
pub type LegacyUsage<S> =
    for<'a> fn(
        &'a S,
        &'a Agent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<AgentUsageReading>, SandboxStoreError>>;

/// Read one page of a legacy log at the caller's watermark.
pub type LegacyPage<S> =
    for<'a> fn(
        &'a S,
        &'a Agent,
        &'a mut ClientSession,
        &'a AgentTranscriptPageRequest,
        u64,
    ) -> BoxFuture<'a, Result<Option<AgentTranscriptPage>, SandboxStoreError>>;

/// Read one export page of a legacy log.
pub type LegacyExport<S> =
    for<'a> fn(
        &'a S,
        &'a Agent,
        &'a mut ClientSession,
        &'a AgentTranscriptPageRequest,
    ) -> BoxFuture<'a, Result<Option<AgentTranscriptPage>, SandboxStoreError>>;

/// The application's page readers for a log that is still in the legacy format.
pub struct LegacyPages<S> {
    pub page: LegacyPage<S>,
    pub export: LegacyExport<S>,
}

// formal: core — Read only a prefix that the authorized Agent may see. | Layer 2 Agent | Pass both complete Agents to the domain's prefix relation. | agent_log_segment_reads::rules::admits_snapshot
pub async fn transcript_format<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
) -> Result<(Agent, bool), SandboxStoreError> {
    let (current, segmented) = snapshot_format(store, expected, session).await?;
    if !admits_snapshot(expected, &current, Agent::can_read_transcript_prefix) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok((current, segmented))
}

// formal: core — Read the stored Agent and whether its log is segmented. | MongoDB driver and BSON | Report an absent row as not found; a row without a format is a legacy log. | agent_log_storage::legacy_proof::rules::reads_legacy
pub async fn snapshot_format<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
) -> Result<(Agent, bool), SandboxStoreError> {
    let Some(row) = agent_log_document(store.agents, expected.id.as_str(), true)
        .session(&mut *session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
    else {
        return Err(SandboxStoreError::NotFound);
    };
    let agent = P::read_agent(&row)?;
    Ok((agent, !reads_legacy(read_format(&row)?.as_ref())))
}

// formal: core — Read only an output head equal to the authorized one. | Layer 2 Agent | Pass both complete Agents to the domain's output relation. | agent_log_segment_reads::rules::admits_snapshot
pub async fn output_source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
) -> Result<(Agent, bool), SandboxStoreError> {
    let (current, segmented) = snapshot_format(store, expected, session).await?;
    if !admits_snapshot(expected, &current, Agent::has_same_output_head) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok((current, segmented))
}

#[doc(hidden)]
// formal: blocked — Tell a full read from every other refusal. | Layer 2 store error | Decided by agent_log_segment_reads::rules::preview_end and agent_log_reader_rules::shorter_point_window from this view. | agent_log_segment_reads::only_a_full_read_is_a_capacity_refusal
pub fn is_capacity_refusal(error: &SandboxStoreError) -> bool {
    matches!(error, SandboxStoreError::AgentLogCapacityExceeded)
}

// formal: core — Read the usage of the captured projection, or leave a legacy log to its reader. | MongoDB driver | Read the output source first and capture only a segmented log. | agent_log_segment_reads::rules::usage_source
pub async fn projected_usage<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
    legacy: LegacyUsage<A>,
) -> Result<Option<AgentUsageReading>, SandboxStoreError> {
    let (current, segmented) = output_source(store, expected, session).await?;
    match usage_source(segmented) {
        UsageSource::Legacy => legacy(store.application, &current, session).await,
        UsageSource::Captured => {
            let source = capture::capture(store, &current, session, CaptureMode::Snapshot)
                .await
                .map_err(transaction_error)?;
            Ok(Some(AgentUsageReading {
                agent_id: expected.id.clone(),
                through_seq: expected.conversation.last_seq,
                usage: source.projection().usage(),
            }))
        }
    }
}

// formal: core — Read the complete transcript of a segmented log. | agent_log_segment_reads::rules::turn_rows
pub async fn projected_transcript<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentTranscript>, SandboxStoreError> {
    transcript::complete(store, expected, session).await
}

/// Reads the evidence of a final answer from one captured log.
pub struct AnswerReader<'a, A, P>(pub AgentLogs<'a, A, P>);

impl<A: Sync, P: ReadPort> FinalAnswerRead for AnswerReader<'_, A, P> {
    type Source = CapturedLog<TransactionIdentity>;

    // formal: core — Read the original Agent snapshot and format using the existing application method. | agent_log_segment_reads::rules::admits_snapshot
    async fn output_source<'a>(
        &'a self,
        expected: &'a Agent,
        session: &'a mut ClientSession,
    ) -> Result<(Agent, bool), SandboxStoreError> {
        output_source(self.0, expected, session).await
    }

    // formal: core — Forward the original Agent and session in snapshot capture mode. | agent_log_segments::capture::rules::capture_source
    async fn capture<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> Result<Self::Source, SandboxStoreError> {
        capture::capture(self.0, agent, session, CaptureMode::Snapshot)
            .await
            .map_err(transaction_error)
    }

    // formal: no decision — Read the watermark carried by the captured source.
    fn through(source: &Self::Source) -> u64 {
        source.through()
    }

    // formal: core — Forward the original sequence positions and snapshot session. | agent_log_segments::capture::rules::snapshot_matches
    async fn points<'a>(
        &'a self,
        source: &'a Self::Source,
        sequences: &'a [u64],
        session: &'a mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        capture::points(self.0, source, sequences, session, CaptureMode::Snapshot)
            .await
            .map_err(transaction_error)
    }

    // formal: core — Read the supplied kind and key against the original captured head and session. | agent_log_segments::evidence::header::record_allowed
    async fn evidence<'a>(
        &'a self,
        source: &'a Self::Source,
        kind: &'a str,
        key: &'a str,
        session: &'a mut ClientSession,
    ) -> Result<Option<EvidenceRecord>, SandboxStoreError> {
        projection::stored::evidence(self.0, source.active_head(), kind, key, session)
            .await
            .map_err(transaction_error)
    }
}

// formal: core — Open one snapshot and read the page in the caller's capture mode. | agent_log_segment_reads::rules::page_span
pub async fn transcript_page<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    request: &AgentTranscriptPageRequest,
    mode: CaptureMode,
    legacy: LegacyPages<A>,
) -> Result<Option<AgentTranscriptPage>, SandboxStoreError> {
    let mut session = snapshot_session(store).await?;
    transcript::page_with_capture(store, agent, &mut session, request, mode, legacy).await
}

/// Read one bounded source range from a certified format-2 history. A
/// transaction-safe form is selected with `snapshot = false`; a transaction
/// already supplies its
/// captured snapshot, so adding Mongo's snapshot read concern to individual
/// operations would be rejected by the driver.
// formal: core — Report a driver error of the range as unavailable. | agent_log_segment_reads::rules::range_plan
pub async fn range_with_snapshot<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
    after: u64,
    through: u64,
    snapshot: bool,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    range_transaction(store, expected, session, after, through, snapshot)
        .await
        .map_err(transaction_error)
}

// formal: core — Read every row of one range of the unchanged log. | BSON and MongoDB driver | Refuse a reversed range before any read, bind the Agent before its format, and check each row and the complete count. | agent_log_segment_reads::rules::range_plan
pub async fn range_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
    after: u64,
    through: u64,
    snapshot: bool,
) -> Result<Option<Vec<AgentLogEntry>>, TransactionLogError> {
    if after > through {
        return Err(SandboxStoreError::InvalidPage.into());
    }
    let Some(row) = agent_log_document(store.agents, expected.id.as_str(), snapshot)
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
    else {
        return Err(SandboxStoreError::NotFound.into());
    };
    let agent = P::read_agent(&row)?;
    if !same_range_source(
        (agent.id.as_str(), agent.conversation.last_seq),
        (expected.id.as_str(), expected.conversation.last_seq),
    ) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    if read_format(&row)?.is_none() {
        return Ok(None);
    }
    let segmented = read_head(store, &row, session, snapshot).await?;
    let (through, limit) = match range_plan(after, through, agent.conversation.last_seq) {
        RangePlan::Conflict => return Err(SandboxStoreError::SequenceConflict.into()),
        RangePlan::Invalid => return Err(SandboxStoreError::InvalidPage.into()),
        RangePlan::Read { through, limit } => (through, limit),
    };
    let mut entries: Vec<AgentLogEntry> = Vec::new();
    visit_range(
        store,
        &segmented,
        LogRange {
            after,
            through,
            limit,
        },
        session,
        snapshot,
        |entry| {
            check_creation(expected, &entry)?;
            if !next_row(
                expected.id.as_str(),
                entry.agent_id.as_str(),
                entry.seq,
                after,
                entries.len() as u64,
            ) {
                return Err(SandboxStoreError::SequenceConflict);
            }
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    if !window_complete(entries.len() as u64, after, through) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    Ok(Some(entries))
}

/// Read selected rows from a trusted segmented history in one snapshot.
///
/// `None` is returned for legacy histories so the caller can use its existing
/// compatibility reader. Every row in each requested page is still validated
/// by the segment reader; filtering only changes the retained output.
// formal: core — Select rows without a terminal prefix. | agent_log_segment_reads::rules::selected_history
pub async fn selected<A: Sync, P: ReadPort, F>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
    keep: F,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>
where
    F: FnMut(&AgentLogKind) -> bool + Send,
{
    selected_until(store, expected, session, keep, |_| false).await
}

/// Variant for consumers whose exact fold has a terminal prefix (for example,
/// first-turn title discovery). Source rows after the terminal result are
/// still validated, but are not retained.
// formal: core — Validate every row of a short segmented log and retain the selected ones. | MongoDB driver | Ask the caller about each row in order, and about its result only for a selected row. | agent_log_segment_reads::rules::selected_history
pub async fn selected_until<A: Sync, P: ReadPort, F, D>(
    store: AgentLogs<'_, A, P>,
    expected: &Agent,
    session: &mut ClientSession,
    mut keep: F,
    mut done: D,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>
where
    F: FnMut(&AgentLogKind) -> bool + Send,
    D: FnMut(&[AgentLogEntry]) -> bool + Send,
{
    let Some(head) = PreparedIntegrity
        .read_head(&store, &expected.id, session)
        .await?
    else {
        return Err(SandboxStoreError::NotFound);
    };
    let segmented = match selected_history(
        head.segmented.as_ref(),
        head.last_seq,
        expected.conversation.last_seq,
        PAGE_SIZE,
    ) {
        SelectedHistory::Conflict => return Err(SandboxStoreError::SequenceConflict),
        SelectedHistory::Legacy => return Ok(None),
        SelectedHistory::Paged => {
            return Err(SandboxStoreError::Unavailable(
                "segmented semantic history requires pagination".into(),
            ))
        }
        SelectedHistory::Read(segmented) => segmented,
    };
    let mut selected = Vec::new();
    let mut after = 0_u64;
    while after < head.last_seq {
        let through = authorized_end(after, head.last_seq, PAGE_SIZE as u16);
        let mut rows = 0_u64;
        visit_range(
            store,
            segmented,
            LogRange {
                after,
                through,
                limit: u16::try_from(through - after)
                    .map_err(|_| SandboxStoreError::InvalidPage)?,
            },
            session,
            true,
            |entry| {
                head.validate_lineage(&entry)?;
                if !next_row(
                    expected.id.as_str(),
                    entry.agent_id.as_str(),
                    entry.seq,
                    after,
                    rows,
                ) {
                    return Err(SandboxStoreError::SequenceConflict);
                }
                rows += 1;
                if retains_row(keep(&entry.kind), || done(&selected)) {
                    selected.push(entry);
                }
                Ok(())
            },
        )
        .await
        .map_err(transaction_error)?;
        if !window_complete(rows, after, through) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        after = through;
    }
    Ok(Some(selected))
}
