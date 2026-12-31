use super::{
    agent_log_capture::Scope, agent_log_legacy_proof::UnansweredStore, command_row_authority,
};
use cma_core_store::agent_log_segments::{
    terminal::{project, reconcile, rules::*, Receipt, TerminalStore},
    TransactionLogError,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentResponseStatus, AgentSourceKind, CommandLedgerError,
            TriggerFirstMessageBinding,
        },
        store::SandboxStoreError,
        Agent,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    ClientSession, Collection,
};

impl TerminalStore for UnansweredStore {
    fn agent_commands(&self) -> &Collection<Document> {
        unreachable!("no publication was recorded")
    }
    fn project_unsegmented<'a>(
        &'a self,
        _: &'a AdmittedAgentCommand,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async {
            self.effect("unsegmented");
            Ok(())
        })
    }
    fn require_receipt<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<TriggerFirstMessageBinding>, SandboxStoreError>> {
        Box::pin(async {
            self.effect("binding");
            Ok(None)
        })
    }
    fn require_command_receipt<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
        Box::pin(async { unreachable!("no publication was recorded") })
    }
    fn fence_effect<'a>(
        &'a self,
        _: &'a AgentId,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async { unreachable!("an Agent without a binding is never fenced") })
    }
    fn settle(
        proof: BoxFuture<'static, Result<bool, CommandLedgerError>>,
    ) -> BoxFuture<'static, Result<Result<bool, CommandLedgerError>, String>> {
        Box::pin(async { Ok(proof.await) })
    }
}

const ENDED: EndedCommand = EndedCommand {
    terminal: true,
    dispatched: false,
    first_message: true,
    waiting: None,
};

#[test]
fn only_an_undispatched_ended_command_fails_its_message() {
    for terminal in [false, true] {
        for dispatched in [false, true] {
            for first_message in [false, true] {
                for waiting in [None, Some(false), Some(true)] {
                    let command = EndedCommand {
                        terminal,
                        dispatched,
                        first_message,
                        waiting,
                    };
                    let expected = matches!(
                        (terminal, dispatched, first_message, waiting),
                        (true, false, true, None | Some(true))
                    );
                    assert_eq!(first_message_fails(command), expected, "{command:?}");
                }
            }
        }
    }
    assert!(first_message_fails(ENDED));
}

#[test]
fn the_stored_format_selects_the_writer() {
    assert_eq!(closing_writer(None), ClosingWriter::Nobody);
    assert_eq!(closing_writer(Some(false)), ClosingWriter::Unsegmented);
    assert_eq!(closing_writer(Some(true)), ClosingWriter::Segmented);
}

#[test]
fn a_failed_message_advances_by_one() {
    let next = |revision, sequence| ClosingPosition::Next { revision, sequence };
    assert_eq!(closing_position(7, 4), next(8, 5));
    let last = u64::MAX - 1;
    assert_eq!(closing_position(last, last), next(u64::MAX, u64::MAX));
    // The revision is refused first, as before.
    for sequence in [4, u64::MAX] {
        let position = closing_position(u64::MAX, sequence);
        assert_eq!(position, ClosingPosition::RevisionFull);
    }
    assert_eq!(closing_position(7, u64::MAX), ClosingPosition::SequenceFull);
}

#[test]
fn a_read_row_is_the_expected_one_or_not() {
    assert_eq!(read_row(None), RowEvidence::Absent);
    assert_eq!(read_row(Some(false)), RowEvidence::Other);
    assert_eq!(read_row(Some(true)), RowEvidence::Same);
}

#[test]
fn every_row_proves_the_uncertain_commit() {
    use RowEvidence::{Absent, Other, Same, Unneeded, Unread};
    use TerminalEvidence::{Corrupt, Exact, Open, Unproved};
    let judge = |recorded, related, command| {
        terminal_evidence(TerminalFacts {
            receipt: true,
            committed_at: true,
            recorded,
            related,
            command,
        })
    };
    for (command, expected) in [
        (Same, Exact),
        (Unread, Open),
        (Other, Corrupt),
        (Absent, Unproved),
        (Unneeded, Unproved),
    ] {
        for related in [Unneeded, Same] {
            assert_eq!(judge(Some(true), related, command), expected);
        }
        // The log and the related row are asked first, so a changed command reports nothing there.
        assert_eq!(judge(None, Unread, command), Open);
        assert_eq!(judge(Some(false), Unneeded, command), Unproved);
        assert_eq!(judge(Some(true), Unread, command), Open);
        assert_eq!(judge(Some(true), Absent, command), Unproved);
        assert_eq!(judge(Some(true), Other, command), Unproved);
    }
    for (receipt, committed_at) in [(false, true), (true, false), (false, false)] {
        let evidence = terminal_evidence(TerminalFacts {
            receipt,
            committed_at,
            recorded: Some(true),
            related: Unneeded,
            command: Same,
        });
        assert_eq!(evidence, Unproved);
    }
}

fn ended() -> AdmittedAgentCommand {
    let mut command = command_row_authority::command();
    command.receipt.envelope.source.kind = AgentSourceKind::Trigger;
    command.status = AgentResponseStatus::Failed;
    command
}

/// What the scope and the store were asked for, and how the projection ended.
async fn projected(
    command: &AdmittedAgentCommand,
    row: Option<Document>,
) -> (&'static str, Vec<&'static str>) {
    let store = UnansweredStore::new(true).await;
    let mut scope = Scope::with_row(&store, row).await;
    let result = project(&store, command, "2026-12-31T00:00:00Z", &mut scope).await;
    let result = match result {
        Ok(None) => "unchanged",
        Ok(Some(_)) => "published",
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict)) => "conflict",
        Err(TransactionLogError::Domain(_)) => "domain",
        Err(TransactionLogError::Driver(_)) => "driver",
    };
    (result, store.effects())
}

#[tokio::test]
async fn a_message_fails_only_through_the_writer_of_its_agent() {
    let legacy = doc! { "last": 4_i64, "document_schema_version": 1_i64 };
    let segmented = doc! {
        "last": 4_i64,
        "document_schema_version": 2_i64,
        "agent_log_format": cma_core_store::agent_log_segments::FORMAT,
        "agent_log_incarnation": "a".repeat(64),
        "agent_log_head_revision": 1_i64,
    };
    let mixed = doc! {
        "last": 4_i64,
        "document_schema_version": 1_i64,
        "agent_log_head_revision": 1_i64,
    };
    let command = ended();
    for (row, expected, asked) in [
        (None, "unchanged", &[][..]),
        (Some(legacy.clone()), "unchanged", &["unsegmented"][..]),
        (Some(segmented), "conflict", &["binding"][..]),
        (Some(mixed), "domain", &[][..]),
    ] {
        assert_eq!(projected(&command, row).await, (expected, asked.to_vec()));
    }
    // A command that still runs and an ordinary message leave the Agent alone.
    let mut running = ended();
    running.status = AgentResponseStatus::Queued;
    let mut ordinary = ended();
    ordinary.receipt.envelope.source.kind = AgentSourceKind::UserInterface;
    for command in [running, ordinary] {
        let unchanged = ("unchanged", vec![]);
        assert_eq!(projected(&command, Some(legacy.clone())).await, unchanged);
    }
}

#[tokio::test]
async fn a_commit_without_a_receipt_stays_unknown() {
    let store = UnansweredStore::new(true).await;
    let at = Timestamp {
        time: 5,
        increment: 1,
    };
    let none: Option<&Receipt> = None;
    assert_eq!(reconcile(&store, none, Some(at)).await, Ok(false));
    assert_eq!(reconcile(&store, none, None).await, Ok(false));
}
