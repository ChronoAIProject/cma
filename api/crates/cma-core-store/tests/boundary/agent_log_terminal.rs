use super::{
    agent_log_capture::Scope, agent_log_legacy_proof::UnansweredStore, command_row_authority,
};
use cma_core_store::{
    agent_log_segments::{
        terminal::{
            delivery_state, project, reconcile, rules::*, FirstMessageWork, Receipt, TerminalProof,
        },
        TransactionLogError,
    },
    agent_log_storage::legacy_proof::LegacyProofStore as _,
};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as DeliveryState;
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, AgentResponseStatus, AgentSourceKind},
    store::SandboxStoreError,
    FirstMessageDelivery,
};
use mongodb::bson::{doc, Document, Timestamp};
use std::iter;

/// Every lent work only names itself.
const WORK: FirstMessageWork<UnansweredStore> = FirstMessageWork {
    unsegmented: |store, _, _| {
        Box::pin(async move {
            store.effect("unsegmented");
            Ok(())
        })
    },
    binding: |store, _, _| {
        Box::pin(async move {
            store.effect("binding");
            Ok(None)
        })
    },
    fence_owner: |_, _, _| unreachable!("an Agent without a binding is never fenced"),
};

fn proof(store: &UnansweredStore) -> TerminalProof<UnansweredStore> {
    TerminalProof {
        commands: store.agents().clone(),
        binding: |_, _, _| unreachable!("no publication was recorded"),
        settle: |_| unreachable!("no publication was recorded"),
    }
}

/// Every state of a stored first message with its name in the rule.
const DELIVERIES: [(FirstMessageDelivery, DeliveryState); 7] = [
    (FirstMessageDelivery::Queued, DeliveryState::Queued),
    (
        FirstMessageDelivery::DispatchFenced,
        DeliveryState::DispatchFenced,
    ),
    (
        FirstMessageDelivery::WriteConfirmed,
        DeliveryState::WriteConfirmed,
    ),
    (
        FirstMessageDelivery::ExecutionObserved,
        DeliveryState::ExecutionObserved,
    ),
    (FirstMessageDelivery::Completed, DeliveryState::Completed),
    (FirstMessageDelivery::Failed, DeliveryState::Failed),
    (
        FirstMessageDelivery::RecoveryRequired,
        DeliveryState::RecoveryRequired,
    ),
];

#[test]
fn each_delivery_state_keeps_its_name() {
    for (stored, named) in DELIVERIES {
        assert_eq!(delivery_state(stored), named);
        // The match fails to compile when a state is added.
        let place = match stored {
            FirstMessageDelivery::Queued => 0,
            FirstMessageDelivery::DispatchFenced => 1,
            FirstMessageDelivery::WriteConfirmed => 2,
            FirstMessageDelivery::ExecutionObserved => 3,
            FirstMessageDelivery::Completed => 4,
            FirstMessageDelivery::Failed => 5,
            FirstMessageDelivery::RecoveryRequired => 6,
        };
        assert_eq!(DELIVERIES[place].1, named);
    }
}

const ENDED: EndedCommand = EndedCommand {
    terminal: true,
    dispatched: false,
    first_message: true,
    delivery: None,
};

#[test]
fn only_an_undispatched_ended_command_fails_its_message() {
    for terminal in [false, true] {
        for dispatched in [false, true] {
            for first_message in [false, true] {
                for delivery in iter::once(None).chain(DELIVERIES.map(|(_, state)| Some(state))) {
                    let command = EndedCommand {
                        terminal,
                        dispatched,
                        first_message,
                        delivery,
                    };
                    let expected = matches!(
                        (terminal, dispatched, first_message, delivery),
                        (true, false, true, None | Some(DeliveryState::Queued))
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
    let expected = doc! { "_id": "command", "revision": 2_i64 };
    let read = |stored: Option<&Document>| read_row(stored, &expected, Document::eq);
    assert_eq!(read(None), RowEvidence::Absent);
    assert_eq!(read(Some(&expected)), RowEvidence::Same);
    for other in [
        doc! {},
        doc! { "_id": "command", "revision": 3_i64 },
        doc! { "_id": "command", "revision": 2_i64, "later": true },
    ] {
        assert_eq!(read(Some(&other)), RowEvidence::Other, "{other}");
    }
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
    let result = project(&store, command, "2026-12-31T00:00:00Z", &mut scope, &WORK).await;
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
    assert_eq!(
        reconcile(&store, none, Some(at), proof(&store)).await,
        Ok(false)
    );
    assert_eq!(
        reconcile(&store, none, None, proof(&store)).await,
        Ok(false)
    );
}
