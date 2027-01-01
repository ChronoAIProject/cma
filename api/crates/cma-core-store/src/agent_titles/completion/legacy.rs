//! Publish a title in a log without segments.

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::{Agent, AgentLogCheckpoint, AgentTitleStoreError};
use mongodb::{
    bson::{doc, RawDocumentBuf},
    ClientSession,
};

use super::{
    rules::title_without_agent,
    update::{
        fence_agent, fence_parent, prepare_title, settled_title, CurrentTitle, TitleRows as _,
    },
    LegacyTitle, TitleEvidence, TitleReceipt, TitleWrite, TitleWritePort, SUPERSEDED,
};
use crate::{
    agent_log_segments::{
        log_store::AgentLogs, read_observation::ReadPort, writer_plan::capacity::AppendCapacity,
    },
    agent_log_storage::{
        complete_scan::{self, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_append::{audit_checkpoint, prepare_append},
        scan_telemetry::ScanCaller,
        summary::LogSummary,
    },
    agent_title_state::mutation::TitleMutation,
    agent_titles::write_errors::{map_domain, map_transaction_log, ApplyError},
    CoreStore,
};

// formal: blocked — Write the Agent and one log row in the transaction of the session. | Awaited MongoDB driver | settled_title, fence_parent, prepare_append and fence_agent decide in this order, and only early returns follow. | store::sandbox_mongo_integration_tests::agent_title_tests::user_titles_are_write_once_and_atomically_fence_automatic_work
pub(super) async fn write<P: TitleWritePort>(
    store: &CoreStore,
    port: &P,
    mutation: &TitleMutation,
    session: &mut ClientSession,
) -> Result<TitleWrite, ApplyError> {
    let logs = port.logs();
    let id = mutation.id().as_str();
    let Some(row) = session.find_row(logs.agents, doc! {"_id": id}).await? else {
        return title_without_agent(mutation)
            .map(TitleWrite::Settled)
            .ok_or(ApplyError::Domain(AgentTitleStoreError::NotFound));
    };
    let current = CurrentTitle::read::<P::Reads>(row)?;
    if let Some(outcome) = settled_title(mutation, &current) {
        return Ok(TitleWrite::Settled(outcome));
    }
    if !fence_parent::<P>(store, mutation, &current, session).await? {
        return Ok(SUPERSEDED);
    }
    let (summary, checkpoint) = audited_log(logs, &current.agent, session).await?;
    let mut change = prepare_title(mutation, &current)?;
    let entries = std::slice::from_ref(&change.entry);
    let append = prepare_append(
        &current.agent,
        &summary,
        entries,
        change.next.revision,
        checkpoint
            .after_append(entries, &change.next)
            .map_err(map_domain)?,
        AppendCapacity::Normal,
    )
    .map_err(map_domain)?;
    change
        .fields
        .insert("agent_log_integrity_v1", append.integrity);
    let last_seq = i64::try_from(change.next.conversation.last_seq)
        .map_err(|_| ApplyError::Domain(AgentTitleStoreError::SequenceConflict))?;
    change.fields.insert("last_seq", last_seq);
    let Some(filter) = fence_agent(port, mutation, &current, session).await? else {
        return Ok(SUPERSEDED);
    };
    if !session
        .update_row(logs.agents, filter, doc! {"$set": change.fields})
        .await?
    {
        return Err(ApplyError::Domain(AgentTitleStoreError::Unavailable));
    }
    logs.agent_log
        .clone_with_type::<RawDocumentBuf>()
        .insert_one(&append.documents[0])
        .session(session)
        .await
        .map_err(log_row_failure)?;
    Ok(TitleWrite::Written(Box::new(TitleReceipt {
        outcome: mutation.success_outcome(),
        evidence: TitleEvidence::Legacy(Box::new(LegacyTitle {
            agent: change.next,
            entry: change.entry,
            stored: change.stored,
            proof: mutation.proof(),
        })),
    })))
}

/// Title discovery keeps complete validation while maintaining append metadata.
// formal: blocked — Scan every row of the log, then audit the same rows. | Awaited MongoDB driver | No choice here. complete_scan::complete and audit_checkpoint refuse. | store::sandbox_mongo_integration_tests::agent_title_tests::integrity::corrupt_transcript_and_full_log_capacity_fail_without_partial_writes
async fn audited_log<A: Sync, P: ReadPort>(
    logs: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(LogSummary, AgentLogCheckpoint), ApplyError> {
    let mut entries = Vec::new();
    let summary = complete_scan::complete(
        logs,
        ScanCaller::TitleDiscovery,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await
    .map_err(map_transaction_log)?;
    let checkpoint = audit_checkpoint(logs, agent, &entries, session)
        .await
        .map_err(map_transaction_log)?;
    Ok((summary, checkpoint))
}

/// Name why a log row was not added.
// formal: blocked — Report a row that is already stored as a changed sequence and keep every other driver error. | MongoDB driver error | The verifier does not see the error; the test passes both kinds. | title_completion::a_stored_log_row_is_a_changed_sequence
pub fn log_row_failure(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(AgentTitleStoreError::SequenceConflict)
    } else {
        ApplyError::Driver(error)
    }
}
