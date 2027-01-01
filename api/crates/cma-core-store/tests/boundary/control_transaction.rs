//! What a Stop or Delete still holds after an unknown commit, and what one of its writes names, with real Agents, leases and receipts.
use super::{
    control_lineage::parents,
    control_parents::{rows, READERS},
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    publication_history, retained_decisions,
};
use cma_core_store::{
    agent_control_lineage::snapshot::{ControlSnapshot, LineageError},
    agent_control_receipt::{
        read_control_receipts, rules::ControlKind, ControlOperation, ControlRequest,
        STOP_RECEIPT_FIELD,
    },
    agent_control_retry::RETRY_FIELD,
    agent_control_transaction::{
        advance_fence, control_snapshot_matches, insert_renewed_lease_filter,
        legacy_publication_matches, reconcile_control, reconciliation_error,
        rules::{held_operation, operation_over},
        same_agent_incarnation, same_agent_with_renewed_lease, ApplyError, CONTROL_UNCLAIMED,
    },
    agent_log_codec::log_document,
    agent_log_segments::TransactionLogError,
    agent_log_storage::metadata::hash_raw,
    agent_restart_receipt::RecordedRestart,
    control_publication_error::PublicationError,
    guarded::GuardedWriteError,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::{
        AgentControlResult, AgentControlStoreError, AgentControlTarget, AgentDeleteRequest,
        AgentStopRequest, SandboxStoreError,
    },
    Agent, AgentLogEntry, AgentOrigin, AgentStatus, AgentStopReason,
};
use mongodb::{
    bson::{
        doc, serialize_to_document, spec::BinarySubtype, Binary, Bson, Document, RawDocumentBuf,
        Timestamp,
    },
    error::Error,
};

const NOW: &str = "2026-09-05T00:30:01Z";
const STATUSES: [AgentStatus; 11] = [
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
    AgentStatus::Deleted,
];

fn stop_of(agent: &Agent) -> ControlOperation {
    let request = ControlRequest::Stop(AgentStopRequest {
        target: AgentControlTarget::from(agent),
        reason: AgentStopReason::Owner,
        requested_at: NOW.into(),
    });
    ControlOperation::restore(request, format!("ctl_{}", "a".repeat(32))).unwrap()
}

fn delete_of(agent: &Agent) -> ControlOperation {
    let request = ControlRequest::Delete(AgentDeleteRequest {
        target: AgentControlTarget::from(agent),
        requested_at: NOW.into(),
    });
    ControlOperation::restore(request, format!("ctl_{}", "b".repeat(32))).unwrap()
}

/// The unclaimed lease of a scheduled control.
fn lease(operation: &ControlOperation, kind: MajorOpKind) -> ActiveOpLease {
    let id = operation.id().to_owned();
    let mut lease =
        ActiveOpLease::successor(None, id, kind, CONTROL_UNCLAIMED.into(), 1_000).unwrap();
    lease.op_fence = 9;
    lease
}

/// The row of a scheduled control with its receipt and its lease.
fn row(operation: &ControlOperation, scheduled: &Agent, kind: MajorOpKind) -> Document {
    let mut row = operation.receipt_update(scheduled).unwrap();
    let lease = serialize_to_document(&lease(operation, kind)).unwrap();
    row.insert("op_lease", lease);
    row
}

fn snapshot(agent: &Agent, row: &Document) -> ControlSnapshot {
    let (worktree, workspace) = parents();
    ControlSnapshot {
        row: row.clone(),
        agent: agent.clone(),
        receipts: read_control_receipts(row, agent, |_, _| Ok(())).unwrap(),
        worktree,
        workspace,
        sandbox: retained_decisions::sandbox(),
    }
}

/// A Stop, the Agent that it scheduled and the row of that Agent.
fn stopping() -> (ControlOperation, Agent, Document) {
    let ready = retained_decisions::agent();
    let operation = stop_of(&ready);
    let mut agent = ready;
    agent.status = AgentStatus::Stopping;
    agent.requested_stop_reason = Some(AgentStopReason::Owner);
    agent.revision += 1;
    let row = row(&operation, &agent, MajorOpKind::StopAgent);
    (operation, agent, row)
}

fn stopped(mut agent: Agent) -> Agent {
    agent.status = AgentStatus::Stopped;
    agent.requested_stop_reason = None;
    agent.stop_reason = Some(AgentStopReason::Owner);
    agent.stopped_at = Some(NOW.into());
    agent.revision += 1;
    agent
}

/// A Delete, the Agent that it scheduled and the row of that Agent.
fn deleting() -> (ControlOperation, Agent, Document) {
    let (_, agent, _) = stopping();
    let before = stopped(agent);
    let operation = delete_of(&before);
    let mut agent = before;
    agent.status = AgentStatus::Deleting;
    agent.revision += 1;
    let row = row(&operation, &agent, MajorOpKind::DeleteAgent);
    (operation, agent, row)
}

fn kept(operation: &ControlOperation, expected: &Agent, current: &Agent, row: &Document) -> bool {
    control_snapshot_matches(operation, expected, &snapshot(current, row))
}

#[test]
fn only_a_stop_or_delete_under_way_holds_an_operation() {
    for status in STATUSES {
        let stop = (status == AgentStatus::Stopping).then_some(MajorOpKind::StopAgent);
        assert_eq!(held_operation(ControlKind::Stop, status), stop);
        let deletes = matches!(status, AgentStatus::Deleting | AgentStatus::Deleted);
        let delete = deletes.then_some(MajorOpKind::DeleteAgent);
        assert_eq!(held_operation(ControlKind::Delete, status), delete);
        let over = |kind| operation_over(kind, status);
        assert_eq!(over(MajorOpKind::StopAgent), status == AgentStatus::Stopped);
        assert_eq!(
            over(MajorOpKind::DeleteAgent),
            status == AgentStatus::Deleted
        );
        assert!(!over(MajorOpKind::RestartAgent) && !over(MajorOpKind::StartAgent));
    }
}

#[test]
fn a_scheduled_stop_needs_its_operation_and_receipt() {
    let (operation, agent, row) = stopping();
    assert!(kept(&operation, &agent, &agent, &row));
    for (field, value) in [
        ("op_id", Bson::from("ctl_other")),
        ("op_kind", Bson::from("delete_agent")),
        ("op_fence", Bson::from("nine")),
    ] {
        let mut other = row.clone();
        let lease = other.get_document_mut("op_lease").unwrap();
        lease.insert(field, value);
        assert!(!kept(&operation, &agent, &agent, &other), "{field}");
    }
    for absent in ["op_lease", STOP_RECEIPT_FIELD] {
        let mut other = row.clone();
        other.remove(absent);
        assert!(!kept(&operation, &agent, &agent, &other), "{absent}");
    }
    let mut text = row.clone();
    text.insert("op_lease", "unreadable");
    assert!(!kept(&operation, &agent, &agent, &text));
    // The Agent stands at the scheduled revision or a later one.
    let mut later = agent.clone();
    later.revision += 1;
    assert!(!kept(&operation, &later, &agent, &row));
    assert!(!kept(&operation, &agent, &later, &row));
    // The receipt is the one that this control wrote first.
    let mut ready = retained_decisions::agent();
    ready.revision += 1;
    assert!(!kept(&stop_of(&ready), &agent, &agent, &row));
    ready.revision = u64::MAX;
    assert!(!kept(&stop_of(&ready), &agent, &agent, &row));
}

#[test]
fn a_control_that_is_over_is_kept() {
    let (operation, agent, row) = stopping();
    let mut over = stopped(agent.clone());
    assert!(kept(&operation, &agent, &over, &row));
    over.revision += 7;
    assert!(kept(&operation, &agent, &over, &row));
    let mut other = over.clone();
    other.creation_key = "other".into();
    assert!(!kept(&operation, &agent, &other, &row));
    // A Delete that is on its way is not over in a stopped Agent.
    let (delete, scheduled, delete_row) = deleting();
    assert!(kept(&delete, &scheduled, &scheduled, &delete_row));
    let mut changed = scheduled.clone();
    changed.revision += 1;
    assert!(!kept(&delete, &scheduled, &changed, &delete_row));
}

#[test]
fn a_deleted_agent_needs_its_settled_delete() {
    let (operation, scheduled, mut row) = deleting();
    let mut deleted = scheduled.clone();
    deleted.status = AgentStatus::Deleted;
    deleted.deleted_at = Some(NOW.into());
    deleted.revision += 1;
    row.extend(doc! {
        "_id": deleted.id.as_str(),
        "owner": deleted.owner.as_str(),
        "sandbox_id": deleted.sandbox_id.as_str(),
        "workspace_id": deleted.workspace_id.as_str(),
        "worktree_id": deleted.worktree_id.as_str(),
        "revision": deleted.revision as i64,
        "agent_settled_operation": {
            "operation_id": operation.id(), "op_fence": 9_i64,
            "observation_generation": deleted.revision as i64,
        },
        "agent_delete_finality": {"kind": "offline", "sandbox_fence": 3_i64},
    });
    assert!(kept(&operation, &scheduled, &deleted, &row));
    assert!(kept(&operation, &deleted, &deleted, &row));
    row.remove("agent_delete_finality");
    assert!(!kept(&operation, &scheduled, &deleted, &row));
    assert!(!kept(&operation, &deleted, &deleted, &row));
}

#[test]
fn every_other_control_needs_its_workflow() {
    let ready = retained_decisions::agent();
    let operation = stop_of(&ready);
    // This Stop was over with its own admission.
    let agent = stopped(ready);
    let row = operation.receipt_update(&agent).unwrap();
    assert!(kept(&operation, &agent, &agent, &row));
    let mut later = agent.clone();
    later.revision += 2;
    assert!(kept(&operation, &agent, &later, &row));
    later.status = AgentStatus::Deleting;
    assert!(kept(&operation, &agent, &later, &row));
    assert!(!kept(&operation, &later, &agent, &row));
    let mut other = later.clone();
    other.creation_key = "other".into();
    assert!(!kept(&operation, &agent, &other, &row));
    assert!(!kept(&operation, &agent, &agent, &Document::new()));
    // Another control has left this workflow.
    let mut snapshot = snapshot(&later, &row);
    snapshot.agent.stop_reason = Some(AgentStopReason::Operator);
    assert!(!control_snapshot_matches(&operation, &agent, &snapshot));
}

#[test]
fn another_agent_never_answers_for_this_one() {
    let agent = retained_decisions::agent();
    let changes: [(&str, fn(&mut Agent)); 10] = [
        ("id", |agent| agent.id.0 = "other".into()),
        ("worktree", |agent| agent.worktree_id.0 = "other".into()),
        ("workspace", |agent| agent.workspace_id.0 = "other".into()),
        ("sandbox", |agent| agent.sandbox_id.0 = "other".into()),
        ("owner", |agent| agent.owner.0 = "other".into()),
        ("key", |agent| agent.creation_key = "other".into()),
        ("print", |agent| agent.creation_fingerprint = "other".into()),
        ("profile", |agent| agent.profile.digest = "e".repeat(64)),
        ("created", |agent| agent.created_at = NOW.into()),
        ("origin", |agent| {
            agent.origin = AgentOrigin::Trigger {
                trigger_id: "trigger".into(),
                launch_id: "launch".into(),
            }
        }),
    ];
    for (name, change) in changes {
        let mut other = agent.clone();
        change(&mut other);
        assert_ne!(other, agent, "{name}");
        assert!(!same_agent_incarnation(&other, &agent), "{name}");
        assert!(!same_agent_incarnation(&agent, &other), "{name}");
    }
    let mut later = stopped(agent.clone());
    later.title = Some("other".into());
    later.updated_at = NOW.into();
    assert!(same_agent_incarnation(&later, &agent));
}

/// A stopping Agent under this lease.
fn holding(lease: &ActiveOpLease) -> Agent {
    let (_, mut agent, _) = stopping();
    agent.hydrate_operation_lease(Some(lease.clone()));
    agent
}

#[test]
fn a_renewed_lease_is_the_only_accepted_change() {
    let (operation, ..) = stopping();
    let mut held = lease(&operation, MajorOpKind::StopAgent);
    held.lease_until_ms = 10;
    let expected = holding(&held);
    let mut renewed = held.clone();
    renewed.lease_until_ms = 20;
    let current = holding(&renewed);
    assert!(same_agent_with_renewed_lease(&expected, &expected, &held));
    assert!(same_agent_with_renewed_lease(&current, &expected, &held));
    assert!(same_agent_with_renewed_lease(&current, &expected, &renewed));
    // An earlier lease renews neither the asked one nor the expected one.
    assert!(!same_agent_with_renewed_lease(
        &expected, &expected, &renewed
    ));
    assert!(!same_agent_with_renewed_lease(&expected, &current, &held));
    let mut other = renewed.clone();
    other.owner_member = "other".into();
    assert!(!same_agent_with_renewed_lease(
        &holding(&other),
        &expected,
        &held
    ));
    let mut changed = current.clone();
    changed.title = Some("other".into());
    assert!(!same_agent_with_renewed_lease(&changed, &expected, &held));
    // Without an expected lease the stored one is compared with the asked one alone.
    let mut unhydrated = expected.clone();
    unhydrated.hydrate_operation_lease(None);
    assert!(same_agent_with_renewed_lease(&current, &unhydrated, &held));
    assert!(!same_agent_with_renewed_lease(
        &unhydrated,
        &expected,
        &held
    ));
}

#[test]
fn a_write_names_every_field_of_its_lease() {
    let (operation, ..) = stopping();
    let mut held = lease(&operation, MajorOpKind::StopAgent);
    held.deadline_at_ms = 30;
    held.lease_until_ms = 20;
    let write = |lease: &ActiveOpLease| {
        let mut filter = doc! {"_id": "agent"};
        let bound = insert_renewed_lease_filter(&mut filter, lease).unwrap();
        assert_eq!(bound, doc! {"$gte": ["$op_lease.lease_until_ms", 20_i64]});
        filter
    };
    let mut expected = doc! {
        "_id": "agent",
        "op_lease.op_id": operation.id(),
        "op_lease.op_kind": "stop_agent",
        "op_lease.op_fence": 9_i64,
        "op_lease.owner_member": CONTROL_UNCLAIMED,
        "op_lease.deadline_at_ms": 30_i64,
        "op_lease.phase": "executing",
        "op_lease.admitted_fence": {"$exists": false},
    };
    assert_eq!(write(&held), expected);
    // A member that takes the operation over keeps its first fence.
    let mut taken = held.take_over("member".into(), 25).unwrap();
    taken.lease_until_ms = 20;
    expected.extend(doc! {
        "op_lease.op_fence": 10_i64,
        "op_lease.owner_member": "member",
        "op_lease.admitted_fence": 9_i64,
    });
    assert_eq!(write(&taken), expected);
}

#[test]
fn the_next_fence_fits_its_column() {
    let last = i64::MAX as u64;
    for (fence, next) in [(0, 1), (8, 9), (last - 1, last)] {
        assert_eq!(advance_fence(fence).unwrap(), next);
    }
    for fence in [last, last + 1, u64::MAX] {
        assert!(matches!(
            advance_fence(fence),
            Err(ApplyError::Domain(AgentControlStoreError::Conflict))
        ));
    }
}

fn every_control_error() -> [AgentControlStoreError; 11] {
    use AgentControlStoreError::*;
    [
        NotFound,
        StatusConflict {
            status: AgentStatus::Paused,
        },
        WorkConflict {
            op_kind: MajorOpKind::Turn,
        },
        StopReasonConflict,
        Conflict,
        RestartEvidenceRequired,
        RestartTurnUnsettled,
        WorktreeRecoveryConflict,
        LimitReached { limit: 4, live: 5 },
        Corrupt("damaged".into()),
        Unavailable("away".into()),
    ]
}

/// The driver error or the domain error of one attempt.
fn split(error: ApplyError) -> Result<AgentControlStoreError, String> {
    match error {
        ApplyError::Domain(error) => Ok(error),
        ApplyError::Driver(error) => Err(error.to_string()),
    }
}

#[test]
fn each_refusal_keeps_its_kind_and_text() {
    use AgentControlStoreError as Control;
    let driver = || Error::custom("no answer");
    let text = driver().to_string();
    for error in every_control_error() {
        let kept = split(LineageError::Domain(error.clone()).into());
        assert_eq!(kept, Ok(error));
    }
    let damaged = split(LineageError::ReceiptCorrupt("receipt".into()).into());
    assert_eq!(damaged, Ok(Control::Corrupt("receipt".into())));
    assert_eq!(
        split(LineageError::Driver(driver()).into()),
        Err(text.clone())
    );
    let published = |error: PublicationError| split(error.into());
    for (error, expected) in [
        (
            PublicationError::LegacyTurnUnsettled,
            Control::RestartTurnUnsettled,
        ),
        (
            SandboxStoreError::AgentLogCapacityExceeded.into(),
            Control::RestartTurnUnsettled,
        ),
        (PublicationError::LegacyConflict, Control::Conflict),
        (SandboxStoreError::NotFound.into(), Control::NotFound),
        (
            SandboxStoreError::Corrupt("log".into()).into(),
            Control::Corrupt("log".into()),
        ),
        (
            SandboxStoreError::Conflict.into(),
            Control::Unavailable(SandboxStoreError::Conflict.to_string()),
        ),
    ] {
        assert_eq!(published(error), Ok(expected));
    }
    let log = TransactionLogError::Driver(driver());
    assert_eq!(published(log.into()), Err(text.clone()));
    let guarded = |error: GuardedWriteError| split(error.into());
    assert_eq!(guarded(GuardedWriteError::Mongo(driver())), Err(text));
    assert_eq!(
        guarded(GuardedWriteError::Invalid("guard".into())),
        Ok(Control::Corrupt("guard".into()))
    );
}

#[test]
fn an_unknown_commit_keeps_its_text() {
    let commit = Error::custom("lost reply");
    let unknown = format!("agent control commit remained unknown: {commit}");
    for error in every_control_error() {
        assert_eq!(
            reconciliation_error(LineageError::Domain(error), &commit),
            AgentControlStoreError::Unavailable(unknown.clone())
        );
    }
    assert_eq!(
        reconciliation_error(LineageError::ReceiptCorrupt("receipt".into()), &commit),
        AgentControlStoreError::Corrupt("receipt".into())
    );
    let driver = Error::custom("no answer");
    let text = format!("{unknown}; reconciliation failed: {driver}");
    assert_eq!(
        reconciliation_error(LineageError::Driver(driver), &commit),
        AgentControlStoreError::Unavailable(text)
    );
}

/// The row of a retry that was published on the end of this log.
fn retried(agent: &Agent, log: &[AgentLogEntry]) -> Document {
    let last = log_document(log.last().unwrap()).unwrap();
    let raw = RawDocumentBuf::try_from(&last).unwrap();
    let hash = Binary {
        subtype: BinarySubtype::Generic,
        bytes: hash_raw(raw.as_bytes()).to_vec(),
    };
    let mut row = publication_history::stored(agent, log);
    row.insert(RETRY_FIELD, doc! {"published_raw_tail_hash": hash});
    row
}

#[tokio::test]
async fn a_retry_ends_the_same_proved_log() {
    let (agent, log) = publication_history::stopping();
    let last = log.last().unwrap().clone();
    let stored = log_document(&last).unwrap();
    let peer = Peer::start(move |command| {
        let point = command.get_document("filter").unwrap().contains_key("_id");
        found(command, if point { vec![stored.clone()] } else { vec![] })
    })
    .await;
    let store = HistoryLog::new(&peer, Ok(vec![]));
    let mut session = peer.client.start_session().await.unwrap();
    let row = retried(&agent, &log);
    let mut other = last.clone();
    other.appended_at = NOW.into();
    let mut older = agent.clone();
    older.revision += 1;
    let mut elsewhere = row.clone();
    let hash = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![1; 32],
    };
    elsewhere.insert(RETRY_FIELD, doc! {"published_raw_tail_hash": hash});
    for (name, agent, row, expected, kept, reads) in [
        ("the same entry", &agent, &row, Some(&last), true, 2),
        ("another entry", &agent, &row, Some(&other), false, 2),
        ("no entry", &agent, &row, None, false, 2),
        ("a later Agent", &older, &row, Some(&last), false, 0),
        ("another head", &agent, &elsewhere, Some(&last), false, 0),
        ("no proof", &agent, &Document::new(), Some(&last), false, 0),
    ] {
        let matches = legacy_publication_matches(store.logs(), agent, row, expected, &mut session)
            .await
            .unwrap();
        assert_eq!((matches, peer.sent().len()), (kept, reads), "{name}");
    }
    let mut without = row.clone();
    without.remove(RETRY_FIELD);
    let refused =
        legacy_publication_matches(store.logs(), &agent, &without, Some(&last), &mut session).await;
    assert!(matches!(refused, Err(SandboxStoreError::Corrupt(_))));
}

#[tokio::test]
async fn an_unknown_commit_is_read_at_its_own_time() {
    let (operation, agent, control) = stopping();
    let (_, log) = publication_history::stopping();
    let at = Timestamp {
        time: 41,
        increment: 7,
    };
    let mut stored = rows(&agent, &retained_decisions::sandbox());
    stored[0].as_mut().unwrap().extend(control);
    let entry = log_document(&log[0]).unwrap();
    for (name, held, published, reads) in [
        ("kept", true, true, 5),
        ("another operation", false, true, 4),
        ("no published entry", true, false, 5),
    ] {
        let mut rows = stored.clone();
        if !held {
            let row = rows[0].as_mut().unwrap();
            row.get_document_mut("op_lease")
                .unwrap()
                .insert("op_id", "ctl_other");
        }
        let entry = entry.clone();
        let peer = Peer::start(move |command| {
            let row = match command.get_str("find").ok()? {
                "agents" => rows[0].clone(),
                "worktrees" => rows[1].clone(),
                "workspaces" => rows[2].clone(),
                "sandboxes" => rows[3].clone(),
                "agent_log" => published.then(|| entry.clone()),
                other => panic!("{other}"),
            };
            found(command, row.into_iter().collect())
        })
        .await;
        let result = reconcile_control(
            (HistoryLog::new(&peer, Ok(vec![])).logs(), &peer.store()),
            READERS,
            (&operation, &agent),
            &[RecordedRestart::Legacy(vec![log[0].clone()])],
            at,
            super::store_errors::driver_error("lost reply"),
        )
        .await;
        let sent = peer.sent();
        assert_eq!(sent.len(), reads, "{name}");
        for command in &sent {
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "snapshot", "{name}");
            assert_eq!(concern.get("atClusterTime"), Some(&Bson::Timestamp(at)));
        }
        match (name, result) {
            ("kept", Ok(AgentControlResult::Scheduled(found))) => assert_eq!(found, agent),
            ("another operation", Err(AgentControlStoreError::Unavailable(text))) => {
                assert!(text.contains("lost reply"), "{text}");
            }
            ("no published entry", Err(AgentControlStoreError::Unavailable(text))) => {
                assert!(text.ends_with("restart publication is absent"), "{text}");
            }
            (name, result) => panic!("{name}: {result:?}"),
        }
    }
}
