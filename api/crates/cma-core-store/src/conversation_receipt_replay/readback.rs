//! Find one publication again on a snapshot, after its commit had no clear answer.

use layer2_core::sandbox::{
    agent_io::{CommandDispatch, CommandLedgerError},
    store::SandboxStoreError,
    AgentLogEntry,
};
use mongodb::{
    bson::{doc, Timestamp},
    options::ReadConcern,
    ClientSession,
};

use super::{
    logs_match,
    rules::{receipt_agent_holds, receipt_command_holds, receipt_includes, receipt_record_holds},
};
use crate::{
    agent_commands::records,
    agent_log_reads::transaction_error,
    agent_log_segments::{
        conversation::ConversationReceipt, log_store::AgentLogs, read_observation::ReadPort,
    },
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        scan_telemetry::ScanCaller,
    },
    conversation_pending_approvals::snapshot_session,
    CoreStore,
};

/// Translates a refusal of the command ledger for the reader of a conversation.
pub type LedgerError = fn(CommandLedgerError) -> SandboxStoreError;

impl CoreStore {
    /// The same answer on a snapshot of its own, at the time of the publication where it is known.
    // formal: blocked — Open the snapshot and read the publication on it. | MongoDB driver | Decided by CoreStore::receipt_is_stored. | conversation_receipt_readback::a_publication_is_found_by_its_agent_and_every_row
    pub async fn receipt_is_stored_at<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        receipt: &ConversationReceipt,
        snapshot_time: Option<Timestamp>,
        ledger_error: LedgerError,
    ) -> Result<bool, SandboxStoreError> {
        let mut session = snapshot_session(store.client, snapshot_time)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        self.receipt_is_stored(store, receipt, &mut session, ledger_error)
            .await
    }

    /// Whether the snapshot holds exactly this publication.
    // formal: core — Compare the Agent, the command and the log, and read nothing more after the first difference. | MongoDB driver and Layer 2 Agent | The command is decided by rules::receipt_command_holds, a segmented log by rules::receipt_record_holds and its own record, every other log by rules::receipt_progress. | conversation_receipt_replay::rules::receipt_agent_holds
    pub async fn receipt_is_stored<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        receipt: &ConversationReceipt,
        session: &mut ClientSession,
        ledger_error: LedgerError,
    ) -> Result<bool, SandboxStoreError> {
        let agent = self
            .read_conversation_receipt_agent(&receipt.agent.id, session, P::read_agent)
            .await?;
        let same_agent = agent.as_ref() == Some(&receipt.agent);
        if !receipt_agent_holds(receipt.segmented.is_some(), same_agent) {
            return Ok(false);
        }
        if let Some(dispatch) = &receipt.command_dispatch {
            if !self.holds_dispatch(dispatch, session, ledger_error).await? {
                return Ok(false);
            }
        }
        let Some(recorded) = &receipt.segmented else {
            return stored_rows(store, receipt, session).await;
        };
        if !receipt_record_holds(
            recorded.next == receipt.agent,
            recorded.logs == receipt.logs,
        ) {
            return Ok(false);
        }
        recorded.matches(store, session).await
    }

    /// The command belongs to the proof: two identical controls leave the same Agent and the same log.
    // formal: core — Compare the dispatch of the stored command with the published one. | MongoDB driver and Layer 2 command | A command that is not there proves nothing. | conversation_receipt_replay::rules::receipt_command_holds
    async fn holds_dispatch(
        &self,
        dispatch: &CommandDispatch,
        session: &mut ClientSession,
        ledger_error: LedgerError,
    ) -> Result<bool, SandboxStoreError> {
        let stored = self
            .command_rows()
            .find_one(doc! { "_id": dispatch.claim.command_id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .map(|row| records::read(&row).map_err(ledger_error))
            .transpose()?
            .map(|command| command.work.dispatch.as_ref() == Some(dispatch));
        Ok(receipt_command_holds(stored))
    }
}

/// Read the complete log and compare its end with the rows of this publication.
// formal: core — Keep each row from the first one of the publication. | MongoDB driver | A publication without a row has no proof. | conversation_receipt_replay::rules::receipt_includes
async fn stored_rows<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    receipt: &ConversationReceipt,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let Some(first) = receipt.logs.first().map(|entry| entry.seq) else {
        return Ok(false);
    };
    let head = receipt.agent.conversation.last_seq;
    let mut logs = Vec::with_capacity(receipt.logs.len());
    let options = CompleteScanOptions {
        snapshot: true,
        failure_policy: IntegrityFailurePolicy::Quarantine,
    };
    let keep = |entry: AgentLogEntry| {
        if receipt_includes(entry.seq, first) {
            logs.push(entry);
        }
        Ok(())
    };
    let caller = ScanCaller::UnknownCommitProof;
    complete(
        store,
        caller,
        &receipt.agent.id,
        head,
        session,
        options,
        keep,
    )
    .await
    .map_err(transaction_error)?;
    logs_match(&logs, &receipt.logs, head)
}
