//! Terminal Trigger first-message evidence in the original command transaction.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as DeliveryState;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, CommandLedgerError, TriggerFirstMessageBinding,
        TriggerFirstMessagePolicy,
    },
    store::SandboxStoreError,
    Agent, AgentLogEntry, AgentLogKind, FirstMessageDelivery,
};
use layer2_core::AgentId;
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    ClientSession, Collection,
};

use super::{
    capture::CaptureScope,
    publication::{self, PublicationIdentity},
    read_format,
    read_observation::ReadPort,
    writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
    writer_plan::AppendCapacity,
    TransactionLogError,
};
use crate::{
    agent_commands::records::read as read_command, conversation_checkpoint_storage,
    sandbox_storage::agent_records::agent_replacement_fields,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    closing_position, closing_writer, first_message_fails, read_row, terminal_evidence,
    ClosingPosition, ClosingWriter, EndedCommand, RowEvidence, TerminalEvidence, TerminalFacts,
};

/// Fail the first message of an Agent whose log has no segments.
pub type FailUnsegmented<S> = for<'a> fn(
    &'a S,
    &'a AdmittedAgentCommand,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// Read the Trigger binding that admitted the first message.
pub type ReadBinding<S> =
    for<'a> fn(
        &'a S,
        &'a Agent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<TriggerFirstMessageBinding>, SandboxStoreError>>;

/// Fence the ownership of the Agent that the running work holds.
pub type FenceMessageOwner<S> = for<'a> fn(
    &'a S,
    &'a AgentId,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// What the end of a first message borrows from the application, in the caller's transaction.
pub struct FirstMessageWork<S> {
    pub unsegmented: FailUnsegmented<S>,
    pub binding: ReadBinding<S>,
    pub fence_owner: FenceMessageOwner<S>,
}

/// Prove the binding and its command on the snapshot of the session.
pub type ProveCommandBinding<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), SandboxStoreError>>;

/// Finish the proof of an uncertain commit even when the caller goes away.
pub type SettleTerminal =
    fn(
        BoxFuture<'static, Result<bool, CommandLedgerError>>,
    ) -> BoxFuture<'static, Result<Result<bool, CommandLedgerError>, String>>;

/// What the proof of an uncertain commit borrows from the application.
pub struct TerminalProof<S> {
    pub commands: Collection<Document>,
    pub binding: ProveCommandBinding<S>,
    pub settle: SettleTerminal,
}

// formal: blocked — Pass the state of a first message as the state of the same name. | layer2_core FirstMessageDelivery | The stored type has no specification here. Each of its seven states has exactly one name in the rule. | agent_log_terminal::each_delivery_state_keeps_its_name
pub fn delivery_state(state: FirstMessageDelivery) -> DeliveryState {
    match state {
        FirstMessageDelivery::Queued => DeliveryState::Queued,
        FirstMessageDelivery::DispatchFenced => DeliveryState::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed => DeliveryState::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved => DeliveryState::ExecutionObserved,
        FirstMessageDelivery::Completed => DeliveryState::Completed,
        FirstMessageDelivery::Failed => DeliveryState::Failed,
        FirstMessageDelivery::RecoveryRequired => DeliveryState::RecoveryRequired,
    }
}

/// The publication of a failed first message, with what proves it after an uncertain commit.
#[derive(Clone)]
pub struct Receipt {
    recorded: Recorded,
    command: AdmittedAgentCommand,
    /// Another command that the same transaction wrote.
    pub related: Option<Document>,
}

/// Fail the first message of an Agent whose command ended before its dispatch.
// formal: core — Read the Agent and its binding, fence its owner and publish the failed first message. | MongoDB transaction, BSON and domain validation | The domain binding compares the command and the domain message records its failure. Also decided by agent_log_segments::terminal::rules::closing_writer, agent_log_segments::terminal::rules::closing_position. | agent_log_segments::terminal::rules::first_message_fails
pub async fn project<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    command: &AdmittedAgentCommand,
    at: &str,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    work: &FirstMessageWork<A>,
) -> Result<Option<Receipt>, TransactionLogError> {
    let mut ended = EndedCommand {
        terminal: command.status.is_terminal(),
        dispatched: command.work.dispatch.is_some(),
        first_message: command.receipt.envelope.is_first_message(),
        delivery: None,
    };
    if !first_message_fails(ended) {
        return Ok(None);
    }
    let id = command.receipt.envelope.agent_id.as_str();
    let row = scope
        .find_agent(store.agents, doc! {"_id": id})
        .await
        .map_err(TransactionLogError::Driver)?;
    let segmented = match &row {
        Some(row) => Some(read_format(row)?.is_some()),
        None => None,
    };
    let row = match (closing_writer(segmented), row) {
        (ClosingWriter::Segmented, Some(row)) => row,
        (ClosingWriter::Unsegmented, _) => {
            (work.unsegmented)(store.application, command, scope.session()).await?;
            return Ok(None);
        }
        _ => return Ok(None),
    };
    let current = P::read_agent(&row)?;
    let binding = (work.binding)(store.application, &current, scope.session())
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    binding
        .require_command(command)
        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
    let first = current
        .conversation
        .first_message
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    ended.delivery = Some(delivery_state(first.state));
    if !first_message_fails(ended) {
        return Ok(None);
    }
    (work.fence_owner)(store.application, &current.id, scope.session()).await?;
    let mut next = current.clone();
    next.conversation
        .first_message
        .as_mut()
        .ok_or(SandboxStoreError::Conflict)?
        .fail_common_before_dispatch(at.into())
        .map_err(|e| SandboxStoreError::Corrupt(e.to_string()))?;
    match closing_position(current.revision, current.conversation.last_seq) {
        ClosingPosition::RevisionFull => return Err(SandboxStoreError::Conflict.into()),
        ClosingPosition::SequenceFull => return Err(SandboxStoreError::SequenceConflict.into()),
        ClosingPosition::Next { revision, sequence } => {
            next.revision = revision;
            next.conversation.last_seq = sequence;
        }
    }
    next.updated_at = at.into();
    let entry = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: at.into(),
        kind: AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            recovery_generation: 0,
        },
    };
    let operation = PublicationIdentity {
        key: format!(
            "trigger-terminal:{}:{}",
            command.receipt.envelope.command_id, command.revision
        ),
        fingerprint: publication::request_digest(command)?,
        appended_at: at.into(),
    };
    let mut fields = agent_replacement_fields(&next)?;
    conversation_checkpoint_storage::carry_fields(&row, &current, &next, &mut fields)?;
    let recorded = Box::pin(writer_commit::publish_existing(
        store,
        scope,
        PublicationInput {
            operation: &operation,
            current: &current,
            next: &next,
            logs: std::slice::from_ref(&entry),
            capacity: AppendCapacity::Normal,
            result_digest: publication::result_digest(&(&next, &entry, command))?,
        },
        AggregateUpdate {
            filter: doc! {"_id":current.id.as_str(),"channel_history_seal":{"$exists":false}},
            fields,
        },
    ))
    .await?;
    Ok(Some(Receipt {
        recorded,
        command: command.clone(),
        related: None,
    }))
}

/// Absence remains unknown. This only reads the original receipt and immutable
/// terminal command in one snapshot, including after unrelated Agent appends.
// formal: core — Start the proof only with a receipt and the time of its commit. | Tokio | The application keeps the proof running when its caller goes away. | agent_log_segments::terminal::rules::terminal_evidence
pub async fn reconcile<A: Clone + Send + Sync + 'static, P: ReadPort + 'static>(
    application: &A,
    logs: for<'a> fn(&'a A) -> AgentLogs<'a, A, P>,
    receipt: Option<&Receipt>,
    at: Option<Timestamp>,
    proof: TerminalProof<A>,
) -> Result<bool, CommandLedgerError> {
    let facts = TerminalFacts {
        receipt: receipt.is_some(),
        committed_at: at.is_some(),
        recorded: None,
        related: RowEvidence::Unread,
        command: RowEvidence::Unread,
    };
    let (TerminalEvidence::Open, Some(receipt), Some(at)) = (terminal_evidence(facts), receipt, at)
    else {
        return Ok(false);
    };
    let (application, receipt) = (application.clone(), receipt.clone());
    let TerminalProof {
        commands,
        binding,
        settle,
    } = proof;
    settle(Box::pin(async move {
        reconcile_at(logs(&application), &receipt, at, &commands, binding).await
    }))
    .await
    .map_err(|_| CommandLedgerError::Unavailable)?
}

// formal: core — Compare the publication, the related row and the command on one snapshot. | MongoDB snapshot session and typed equality | A failed read leaves the commit unknown. Also decided by agent_log_segments::terminal::rules::read_row. | agent_log_segments::terminal::rules::terminal_evidence
async fn reconcile_at<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    receipt: &Receipt,
    at: Timestamp,
    commands: &Collection<Document>,
    prove_binding: ProveCommandBinding<A>,
) -> Result<bool, CommandLedgerError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    let recorded = Box::pin(receipt.recorded.matches(store, &mut session))
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    let related = match &receipt.related {
        Some(_) => RowEvidence::Unread,
        None => RowEvidence::Unneeded,
    };
    let mut facts = TerminalFacts {
        receipt: true,
        committed_at: true,
        recorded: Some(recorded),
        related,
        command: RowEvidence::Unread,
    };
    let TerminalEvidence::Open = terminal_evidence(facts) else {
        return Ok(false);
    };
    if let Some(expected) = &receipt.related {
        let id = expected
            .get_str("_id")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let actual = read_row_of(commands, id, &mut session).await?;
        facts.related = read_row(actual.as_ref(), expected, <Document as PartialEq>::eq);
        let TerminalEvidence::Open = terminal_evidence(facts) else {
            return Ok(false);
        };
    }
    let id = receipt.command.receipt.envelope.command_id.as_str();
    let actual = match read_row_of(commands, id, &mut session).await? {
        Some(row) => Some(read_command(&row)?),
        None => None,
    };
    facts.command = read_row(
        actual.as_ref(),
        &receipt.command,
        <AdmittedAgentCommand as PartialEq>::eq,
    );
    match terminal_evidence(facts) {
        TerminalEvidence::Exact => {}
        TerminalEvidence::Corrupt => return Err(CommandLedgerError::Corrupt),
        TerminalEvidence::Open | TerminalEvidence::Unproved => return Ok(false),
    }
    prove_binding(store.application, &receipt.recorded.next, &mut session)
        .await
        .map_err(|_| CommandLedgerError::Corrupt)?;
    Ok(true)
}

// formal: no decision — Read one command row on the snapshot of the session.
async fn read_row_of(
    commands: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, CommandLedgerError> {
    commands
        .find_one(doc! {"_id": id})
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)
}
