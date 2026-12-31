use super::{
    agent_log_capture::Scope,
    agent_log_legacy_proof::{agent_at, UnansweredStore},
    bson_values::every_value,
};
use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::agent_log_segments::{
    conversation::retirement::{
        plan_retirement, refused_fence, rules::*, stored_lease, RetirementPublication,
    },
    writer_commit::QueuedWrites,
    TransactionLogError,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentStatus,
};
use mongodb::bson::{doc, Bson, Document};

const OPEN: ClosingEntry = ClosingEntry {
    agent: "agt_1",
    sequence: 9,
    event: LogEvent::Deleted,
};

#[test]
fn a_retired_status_is_one_of_three() {
    for status in ["retired", "deleted", "removed"] {
        assert!(retired_status(status));
    }
    for status in ["ready", "failed", "Deleted", "", "retired "] {
        assert!(!retired_status(status), "{status}");
    }
}

#[test]
fn an_agent_is_closed_once_by_its_own_deletion() {
    let facts = RetirementFacts {
        agent: "agt_1",
        entry: Some(OPEN),
        head: 9,
        status: AgentStatus::Deleted,
        active_turn: false,
        operation: Some(b"operation"),
        stored_status: Some("ready"),
    };
    assert!(retirement_closes(facts));
    let entry = |entry| RetirementFacts { entry, ..facts };
    // A row without a readable status is open, as before.
    let unread = RetirementFacts {
        stored_status: None,
        ..facts
    };
    assert!(retirement_closes(unread));
    for refused in [
        entry(None),
        entry(Some(ClosingEntry {
            agent: "agt_11",
            ..OPEN
        })),
        entry(Some(ClosingEntry {
            sequence: 8,
            ..OPEN
        })),
        entry(Some(ClosingEntry {
            sequence: 10,
            ..OPEN
        })),
        RetirementFacts {
            active_turn: true,
            ..facts
        },
        RetirementFacts {
            operation: None,
            ..facts
        },
        RetirementFacts {
            operation: Some(b""),
            ..facts
        },
        RetirementFacts {
            stored_status: Some("removed"),
            ..facts
        },
    ] {
        assert!(!retirement_closes(refused), "{refused:?}");
    }
    for event in [
        LogEvent::TurnStarted(9),
        LogEvent::TurnCompleted(9),
        LogEvent::TurnFailed(9),
        LogEvent::TurnInterrupted(9),
        LogEvent::Stopped,
        LogEvent::Other,
    ] {
        let other = entry(Some(ClosingEntry { event, ..OPEN }));
        assert!(!retirement_closes(other), "{event:?}");
    }
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
    ] {
        let living = RetirementFacts { status, ..facts };
        assert!(!retirement_closes(living), "{status:?}");
    }
}

#[test]
fn a_retirement_takes_the_next_fence() {
    let taken = |current, next| Ok(RetirementFence { current, next });
    assert_eq!(retirement_fence(StoredLease::Absent), taken(None, 1));
    assert_eq!(retirement_fence(StoredLease::Fence(0)), taken(Some(0), 1));
    assert_eq!(retirement_fence(StoredLease::Fence(7)), taken(Some(7), 8));
    let last = i64::MAX - 1;
    let end = retirement_fence(StoredLease::Fence(last));
    assert_eq!(end, taken(Some(last), i64::MAX));
    for (stored, refusal) in [
        (StoredLease::Fence(i64::MAX), FenceRefusal::Exhausted),
        (StoredLease::Fence(-1), FenceRefusal::InvalidFence),
        (StoredLease::Fence(i64::MIN), FenceRefusal::InvalidFence),
        (StoredLease::Unfenced, FenceRefusal::InvalidFence),
        (StoredLease::Other, FenceRefusal::InvalidLease),
    ] {
        assert_eq!(retirement_fence(stored), Err(refusal));
    }
}

#[test]
fn a_retirement_writes_only_the_row_it_read() {
    for current in [None, Some(0), Some(7)] {
        let condition = retirement_condition(current);
        assert_eq!(condition.fence, ("op_lease.op_fence", current));
        assert_eq!(condition.closed.0, "status");
        assert!(condition.closed.1.into_iter().all(retired_status));
        assert_eq!(condition.closed.1, ["retired", "deleted", "removed"]);
    }
}

#[test]
fn a_settlement_records_the_retired_revision() {
    use RetirementSettlement::{Observed, Overflow, Unasked};
    assert_eq!(retirement_settlement(false, 7), Unasked);
    assert_eq!(retirement_settlement(false, u64::MAX), Unasked);
    assert_eq!(retirement_settlement(true, 7), Observed(7));
    let last = i64::MAX as u64;
    assert_eq!(retirement_settlement(true, last), Observed(i64::MAX));
    assert_eq!(retirement_settlement(true, last + 1), Overflow);
}

#[test]
fn a_stored_lease_keeps_its_fence() {
    let read = |lease: Bson| stored_lease(&doc! { "op_lease": lease });
    let fence = |fence: Bson| read(doc! { "op_id": "one", "op_fence": fence }.into());
    assert_eq!(stored_lease(&doc! {}), StoredLease::Absent);
    assert_eq!(read(doc! {}.into()), StoredLease::Unfenced);
    // Each stored type as the lease itself, and as the fence inside it.
    for (name, value) in every_value() {
        let lease = match name {
            "Null" => StoredLease::Absent,
            "Document" => StoredLease::Unfenced,
            _ => StoredLease::Other,
        };
        assert_eq!(read(value.clone()), lease, "{name}");
        let inner = match name {
            "Int32" => StoredLease::Fence(2),
            "Int64" => StoredLease::Fence(3),
            _ => StoredLease::Unfenced,
        };
        assert_eq!(fence(value), inner, "{name}");
    }
    for (stored, value) in [
        (Bson::Int32(i32::MIN), i64::from(i32::MIN)),
        (Bson::Int32(i32::MAX), i64::from(i32::MAX)),
        (Bson::Int64(-7), -7),
        (Bson::Int64(i64::MAX), i64::MAX),
    ] {
        assert_eq!(fence(stored), StoredLease::Fence(value));
    }
}

#[test]
fn a_refused_fence_keeps_its_message() {
    for (refusal, expected) in [
        (FenceRefusal::InvalidFence, "invalid stored op_fence"),
        (FenceRefusal::InvalidLease, "invalid stored op_lease"),
        (
            FenceRefusal::Exhausted,
            "op_fence exceeds the BSON integer range",
        ),
    ] {
        let SandboxStoreError::Corrupt(message) = refused_fence(refusal) else {
            panic!("a refused fence is stored corruption");
        };
        assert_eq!(message, expected);
    }
}

/// A refused retirement never reaches the batch.
fn no_writes(batch: &mut ()) -> QueuedWrites<'_, ()> {
    QueuedWrites {
        batch,
        insert_row: |(), _, _| unreachable!("no row is queued"),
        insert: |(), _, _| unreachable!("nothing is inserted"),
        update: |(), _, _, _| unreachable!("nothing is updated"),
        replace: |(), _, _, _| unreachable!("nothing is replaced"),
        put_proof: |(), _, _, _| unreachable!("no proof is written"),
    }
}

/// The deleted successor of the fixture Agent and its closing entry.
fn retired(current: &Agent) -> (Agent, AgentLogEntry) {
    let mut next = agent_at(current.conversation.last_seq + 1);
    next.status = AgentStatus::Deleted;
    let entry = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Deleted,
    };
    (next, entry)
}

async fn refusal(row: Document, lease: Document, logs: &[AgentLogEntry]) -> String {
    let store = UnansweredStore::new(true).await;
    let mut scope = Scope::without_row(&store).await;
    let current = agent_at(4);
    let (next, _) = retired(&current);
    let retirement = RetirementPublication {
        current: &current,
        next: &next,
        logs,
        lease,
    };
    let planned = plan_retirement(
        &store,
        &mut scope,
        retirement,
        &row,
        None,
        true,
        no_writes(&mut ()),
    )
    .await;
    match planned.err().unwrap() {
        TransactionLogError::Domain(SandboxStoreError::Conflict) => "conflict".into(),
        TransactionLogError::Domain(SandboxStoreError::Corrupt(message)) => message,
        TransactionLogError::Domain(other) => format!("domain {other:?}"),
        TransactionLogError::Driver(_) => "driver".into(),
    }
}

#[tokio::test]
async fn a_refused_retirement_reads_and_writes_nothing() {
    let (_, entry) = retired(&agent_at(4));
    let closing = [entry];
    let lease = || doc! { "op_id": "operation" };
    let row = |status: &str| doc! { "last": 4_i64, "status": status };
    assert_eq!(refusal(row("ready"), lease(), &[]).await, "conflict");
    assert_eq!(refusal(row("ready"), doc! {}, &closing).await, "conflict");
    let unnamed = doc! { "op_id": "" };
    assert_eq!(refusal(row("ready"), unnamed, &closing).await, "conflict");
    assert_eq!(refusal(row("deleted"), lease(), &closing).await, "conflict");
    for (stored, message) in [
        (Bson::from(doc! {}), "invalid stored op_fence"),
        (Bson::Int64(7), "invalid stored op_lease"),
        (
            doc! { "op_fence": i64::MAX }.into(),
            "op_fence exceeds the BSON integer range",
        ),
    ] {
        let mut stored_row = row("ready");
        stored_row.insert("op_lease", stored);
        assert_eq!(refusal(stored_row, lease(), &closing).await, message);
    }
}
