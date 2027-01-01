//! Accept an Agent that changed after its startup claim only when owner titles are the whole change.
use crate::{
    agent_log_segments::{
        log_store::AgentLogs,
        read_format,
        read_observation::ReadPort,
        reads::{
            certified::{read_head, visit_range},
            LogRange,
        },
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_proof::rules::reads_legacy,
        scan_telemetry::ScanCaller,
    },
    startup_open::matches_new_skill_pin,
};
use cma_kit_mongo::record_bson;
use layer2_core::{
    profiles::SkillRef,
    sandbox::{
        store::{AgentStartupClaim, MAX_PAGE_SIZE},
        Agent, AgentLogEntry, AgentLogKind, AgentTitleSource, ResolvedAgentSkill,
    },
};
use mongodb::{bson::Document, ClientSession};

#[doc(hidden)]
pub mod rules;
use rules::{
    advanced_by_entries, next_page, takes_new_pin, title_entry, LoggedTitle, TitleSpan, TitledAgent,
};

/// The history could not be checked. The text keeps the original refusal.
#[derive(Debug)]
pub enum TitleHistoryError {
    Invalid(String),
    Driver(mongodb::error::Error),
}

impl From<TransactionLogError> for TitleHistoryError {
    // formal: blocked — Keep a driver error and turn a store refusal into its text. | MongoDB driver error and Layer 2 store error | One arm for each of the two kinds. | title_history::a_failed_read_keeps_its_kind_and_text
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Driver(error) => Self::Driver(error),
            TransactionLogError::Domain(error) => invalid(error),
        }
    }
}

// formal: no decision — Keep the text of the refusal.
fn invalid(error: impl std::fmt::Display) -> TitleHistoryError {
    TitleHistoryError::Invalid(error.to_string())
}

/// Borrow one entry. Only a title event has a title and a source.
#[doc(hidden)]
// formal: blocked — Borrow the title and the source of a title event, and nothing of every other event. | Layer 2 log event with String fields | Copy the position and borrow the texts. | title_history::only_a_title_event_has_a_title
pub fn logged_title(entry: &AgentLogEntry) -> LoggedTitle<'_> {
    LoggedTitle {
        seq: entry.seq,
        agent: entry.agent_id.as_str(),
        title: match &entry.kind {
            AgentLogKind::TitleSet { title, source } => Some((title.as_str(), source.as_str())),
            _ => None,
        },
        appended_at: &entry.appended_at,
    }
}

/// Compare the row with the claim, then read every entry behind the claim on the caller's session.
// formal: core — Accept only owner titles behind the claim, and read the log in the format of its row. | MongoDB driver, BSON and Layer 2 Agent | Compare the counters and the whole record before the first read. Also decided by title_history::rules::advanced_by_entries, title_history::rules::takes_new_pin, title_history::rules::next_page and agent_log_storage::legacy_proof::rules::reads_legacy. | agent_worker_transaction::title_history::rules::title_entry
pub async fn matches<A: Sync, P: ReadPort, E>(
    store: AgentLogs<'_, A, P>,
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    validate_selection: impl FnOnce(&[SkillRef], &[ResolvedAgentSkill]) -> Result<(), E>,
    session: &mut ClientSession,
) -> Result<bool, TitleHistoryError> {
    let claimed = &claim.agent;
    let span = TitleSpan {
        after: claimed.conversation.last_seq,
        through: current.conversation.last_seq,
        claimed: claimed.revision,
        current: current.revision,
    };
    let same_first = current.conversation.first_message == claimed.conversation.first_message;
    if !advanced_by_entries(span, same_first) {
        return Ok(false);
    }

    let mut expected = claimed.clone();
    expected.title.clone_from(&current.title);
    expected.updated_at.clone_from(&current.updated_at);
    expected.revision = current.revision;
    expected.conversation.last_seq = span.through;
    let unresolved = claimed.work.resolved_skills.is_none();
    let pinned = unresolved
        && matches_new_skill_pin(row, current, claim, validate_selection).map_err(invalid)?;
    if takes_new_pin(unresolved, pinned) {
        expected
            .work
            .resolved_skills
            .clone_from(&current.work.resolved_skills);
    }
    if record_bson(&expected).map_err(invalid)? != record_bson(current).map_err(invalid)? {
        return Ok(false);
    }

    let now = TitledAgent {
        agent: current.id.as_str(),
        title: current.title.as_deref(),
        updated_at: &current.updated_at,
    };
    let mut titles_only = true;
    let mut check = |entry: AgentLogEntry| {
        titles_only = title_entry(
            titles_only,
            span,
            now,
            AgentTitleSource::User.as_str(),
            logged_title(&entry),
        );
        Ok(())
    };
    if reads_legacy(read_format(row).map_err(invalid)?.as_ref()) {
        complete(
            store,
            ScanCaller::Other,
            &current.id,
            span.through,
            session,
            CompleteScanOptions {
                snapshot: false,
                failure_policy: IntegrityFailurePolicy::ReportOnly,
            },
            &mut check,
        )
        .await?;
    } else {
        let head = read_head(store, row, session, false).await?;
        let mut page = Some(span.after);
        while let Some(after) = page {
            let range = LogRange {
                after,
                through: span.through,
                limit: MAX_PAGE_SIZE,
            };
            visit_range(store, &head, range, session, false, &mut check).await?;
            page = next_page(after, span.through, MAX_PAGE_SIZE);
        }
    }
    Ok(titles_only)
}
