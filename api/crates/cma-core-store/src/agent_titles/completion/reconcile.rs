//! Read a title whose commit had an unknown result.

use layer2_core::sandbox::AgentTitleStoreError;
use mongodb::{
    bson::{doc, Timestamp},
    options::ReadConcern,
};

use super::{
    rules::{title_entry_read, title_state_stands, CompletionMark, TitleEntryRead},
    LegacyTitle, TitleEvidence, TitleWritePort,
};
use crate::{
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort},
    agent_log_storage::{
        complete_scan::{self, CompleteScanOptions, IntegrityFailurePolicy},
        scan_telemetry::ScanCaller,
    },
    agent_title_state::{mutation::CompletionProof, read_title_state, TitleState},
    agent_titles::{
        map_store_error, snapshot_session, unavailable, write_errors::map_reconciliation_log,
    },
};

/// Whether a title stands at the time of its commit.
// formal: blocked — Open one snapshot at that time and ask the evidence of the log format. | Awaited MongoDB driver | Recorded::matches and legacy_title_stands decide. | store::sandbox_mongo_integration_tests::agent_title_tests::title_claim_and_completion_reconcile_ambiguous_majority_commits
pub(super) async fn title_write_stands(
    port: &impl TitleWritePort,
    evidence: &TitleEvidence,
    at: Timestamp,
) -> Result<bool, AgentTitleStoreError> {
    let logs = port.logs();
    let mut session = snapshot_session(logs.client, Some(at)).await?;
    match evidence {
        // Immutable publication identity survives later title-independent
        // appends and metadata changes; a newer Agent is not lost success.
        TitleEvidence::Segmented(recorded) => recorded
            .matches(logs, &mut session)
            .await
            .map_err(map_store_error),
        TitleEvidence::Legacy(written) => legacy_title_stands(logs, written, &mut session).await,
    }
}

// formal: core — Require the exact Agent, its title and its claim or token, then the exact log row. | MongoDB driver and Layer 2 Agent | A missing or changed Agent is no title; the log is read only after the title was found. Also decided by title_state_stands. | agent_titles::completion::rules::title_entry_read
async fn legacy_title_stands<A: Sync, P: ReadPort>(
    logs: AgentLogs<'_, A, P>,
    written: &LegacyTitle,
    session: &mut mongodb::ClientSession,
) -> Result<bool, AgentTitleStoreError> {
    let row = logs
        .agents
        .find_one(doc! {"_id": written.agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let agent = P::read_agent(&row).map_err(map_store_error)?;
    if agent != written.agent {
        return Ok(false);
    }
    let state = read_title_state(&row, &agent)?;
    let same_title = state.stored.as_ref() == Some(&written.stored);
    if !title_state_stands(same_title, completion_mark(&written.proof, &state)) {
        return Ok(false);
    }
    let mut same_entry = None;
    complete_scan::complete(
        logs,
        ScanCaller::UnknownCommitProof,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: true,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            if entry.seq == written.entry.seq {
                same_entry = Some(entry == written.entry);
            }
            Ok(())
        },
    )
    .await
    .map_err(map_reconciliation_log)?;
    match title_entry_read(same_entry) {
        TitleEntryRead::Written => Ok(true),
        TitleEntryRead::Missing => Ok(false),
        TitleEntryRead::Other => Err(AgentTitleStoreError::SequenceConflict),
    }
}

/// Name what the title state keeps about one change.
// formal: blocked — Compare the completed claim of an automatic title and borrow the stored token of a user title. | Layer 2 claim and title state | The verifier does not see the claim; the test passes the exact and another claim and a token. | title_completion::a_completion_mark_names_its_own_change
pub fn completion_mark<'a>(
    proof: &'a CompletionProof,
    state: &'a TitleState,
) -> CompletionMark<'a> {
    match proof {
        CompletionProof::Automatic(claim) => CompletionMark::Claim {
            completed: state.completed_by(claim),
        },
        CompletionProof::User(token) => CompletionMark::Token {
            stored: state.user_commit_token.as_deref(),
            written: token,
        },
    }
}
