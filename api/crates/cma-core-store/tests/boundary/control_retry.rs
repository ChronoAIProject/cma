//! The retry of an Agent Stop or Delete, with real Agents, leases, log entries and stored receipts.
use super::{
    agent_log_events::every_event, bson_values::every_value, store_errors::every_store_error,
};
use cma_core_store::{
    agent_control_retry::{
        is_capacity_marker, legacy_capacity_hint, legacy_retry_capacity, published_head_matches,
        retained_retry_matches, retry_admitted, retry_delay, retry_logs,
        rules::{history_kept, starts_now, LegacyAudit},
        same_operation, segmented_retry_capacity, select_capacity_marker, RETRY_FIELD,
    },
    agent_log_segments::{publication::result_digest, writer_plan::AppendCapacity},
    agent_log_storage::LogIntegrity,
};
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{
            SandboxStoreError, AGENT_LOG_CAPACITY_FAILURE, AGENT_RUNTIME_LEDGER_HOLD,
            AGENT_RUNTIME_LEDGER_HOLD_DETAIL, AGENT_RUNTIME_STARTUP_HOLD,
            AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
        },
        Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind, AgentStatus, TypedFailure,
    },
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document, RawDocumentBuf};
use std::time::Duration;

const REFUSED: &str =
    "The cleanup receiver refused the numbered operation. Cleanup remains pending.";

/// The third fence of a Stop or Delete that this member holds.
pub(super) fn lease(kind: MajorOpKind) -> ActiveOpLease {
    let mut lease =
        ActiveOpLease::successor(None, "1".into(), kind, "member".into(), 1_000).unwrap();
    lease.op_fence = 3;
    lease
}

pub(super) fn stopping() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Stopping;
    agent.revision = 5;
    agent.conversation.last_seq = 3;
    agent.hydrate_operation_lease(Some(lease(MajorOpKind::StopAgent)));
    agent
}

fn owner(agent: &Agent) -> OwnershipToken {
    OwnershipToken {
        agent_id: agent.id.clone(),
        instance_id: "member".into(),
        epoch: 1,
        protocol: 1,
    }
}

fn failure(class: &str) -> TypedFailure {
    TypedFailure {
        class: class.into(),
        detail: "stored detail".into(),
    }
}

pub(super) fn entry(agent: &Agent, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind,
    }
}

pub(super) fn refused(agent: &Agent, lease: &ActiveOpLease, class: &str) -> AgentLogEntry {
    let kind = AgentLogKind::ControlOperationFailed {
        op_kind: lease.op_kind,
        op_id: lease.op_id.clone(),
        originating_fence: lease.originating_fence(),
        failure: failure(class),
    };
    entry(agent, kind)
}

fn proof(agent: &Agent) -> LogIntegrity {
    LogIntegrity {
        head_seq: agent.conversation.last_seq,
        entry_count: agent.conversation.last_seq,
        encoded_bytes: 64 * 1024 * 1024,
        head_hash: [7; 32],
        bound_agent_revision: agent.revision,
        history_identity: [8; 32],
        semantic: AgentLogCheckpoint::empty(),
    }
}

fn generic(bytes: &[u8]) -> Bson {
    Bson::Binary(Binary {
        subtype: BinarySubtype::Generic,
        bytes: bytes.to_vec(),
    })
}

fn pending(count: usize) -> Vec<RawDocumentBuf> {
    vec![RawDocumentBuf::try_from(&doc! {"a": 1}).unwrap(); count]
}

#[test]
fn only_the_running_stop_or_delete_records_a_retry() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    let token = owner(&agent);
    let admitted = |agent: &Agent, lease: &ActiveOpLease, token: Option<&OwnershipToken>| {
        retry_admitted(agent, lease, token, "runtime_busy")
    };
    assert!(admitted(&agent, &held, Some(&token)));
    let mut deleting = agent.clone();
    deleting.status = AgentStatus::Deleting;
    assert!(admitted(
        &deleting,
        &lease(MajorOpKind::DeleteAgent),
        Some(&token)
    ));
    // Each value of the operation, the lease and the owner is needed.
    assert!(!admitted(&deleting, &held, Some(&token)));
    assert!(!admitted(
        &agent,
        &lease(MajorOpKind::DeleteAgent),
        Some(&token)
    ));
    assert!(!admitted(&agent, &held, None));
    let mut changed = held.clone();
    changed.phase = OpExecPhase::FencingRollback;
    assert!(!admitted(&agent, &changed, Some(&token)));
    let mut changed = held.clone();
    changed.op_id.clear();
    assert!(!admitted(&agent, &changed, Some(&token)));
    let mut changed = held.clone();
    changed.op_fence = 0;
    assert!(!admitted(&agent, &changed, Some(&token)));
    let mut changed = held
        .take_over("next".into(), held.lease_until_ms + 1)
        .unwrap();
    assert!(!admitted(&agent, &changed, Some(&token)));
    changed.owner_member = "member".into();
    assert!(admitted(&agent, &changed, Some(&token)));
    changed.op_fence = 2;
    assert!(!admitted(&agent, &changed, Some(&token)));
    let mut other = token.clone();
    other.agent_id = layer2_core::ids::AgentId("agt_other".into());
    assert!(!admitted(&agent, &held, Some(&other)));
    let mut other = token.clone();
    other.instance_id = "next".into();
    assert!(!admitted(&agent, &held, Some(&other)));
    let mut other = token;
    other.epoch = 0;
    assert!(!admitted(&agent, &held, Some(&other)));
}

#[test]
fn a_failure_class_is_short_and_plain() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    let token = owner(&agent);
    let accepted = |class: &str| retry_admitted(&agent, &held, Some(&token), class);
    for class in ["a", "z", "0", "9", "_", "runtime_9", &"a".repeat(96)] {
        assert!(accepted(class), "{class}");
    }
    for class in ["", "A", "`", "{", "/", ":", "a b", "ä", &"a".repeat(97)] {
        assert!(!accepted(class), "{class}");
    }
}

#[test]
fn a_retry_continues_its_own_control() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    assert!(same_operation(&agent, &held));
    // A later member goes on with the same first fence.
    let next = held
        .take_over("next".into(), held.lease_until_ms + 1)
        .unwrap();
    assert!(same_operation(&agent, &next));
    let mut newer = agent.clone();
    newer.hydrate_operation_lease(Some(next));
    assert!(!same_operation(&newer, &held));
    let mut other = held.clone();
    other.op_id = "2".into();
    assert!(!same_operation(&agent, &other));
    assert!(!same_operation(&agent, &lease(MajorOpKind::DeleteAgent)));
    let mut other = held.clone();
    other.op_fence = 4;
    assert!(!same_operation(&agent, &other));
    let mut free = agent;
    free.hydrate_operation_lease(None);
    assert!(!same_operation(&free, &held));
}

#[test]
fn agent_control_retry_preserves_the_floor_and_cap() {
    let delay = |base, attempts| retry_delay(Duration::from_secs(base), attempts).as_secs();
    assert_eq!(delay(0, 0), 1);
    assert_eq!(delay(30, 0), 30);
    assert_eq!(delay(30, 3), 240);
    assert_eq!(delay(30, 4), 300);
    assert_eq!(delay(30, u32::MAX), 300);
    assert_eq!(delay(600, u32::MAX), 600);
    let parked = layer2_core::sandbox::work_retry::WORK_RETRY_PROBE_INTERVAL;
    assert_eq!(retry_delay(parked, 12), parked);
    // Parts of a second are kept, and the longest duration is not shortened.
    assert_eq!(
        retry_delay(Duration::from_millis(1_250), 1),
        Duration::from_millis(2_500)
    );
    assert_eq!(retry_delay(Duration::MAX, 9), Duration::MAX);
}

#[test]
fn a_wait_starts_at_the_later_time() {
    assert!(starts_now(5_000, 5));
    assert!(starts_now(5_001, 5));
    assert!(!starts_now(4_999, 5));
    assert!(!starts_now(u64::MAX, u64::MAX));
}

#[test]
fn the_same_failure_is_written_once() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    let written = |tail: Option<&AgentLogEntry>| {
        let mut next = agent.clone();
        next.updated_at = "2026-01-01T00:00:09Z".into();
        let logs = retry_logs(&agent, &mut next, &held, tail, "class").unwrap();
        assert_eq!(next.conversation.last_seq, 3 + logs.len() as u64);
        logs
    };
    let same = refused(&agent, &held, "class");
    assert!(written(Some(&same)).is_empty());
    let new = written(None);
    assert_eq!(new.len(), 1);
    assert_eq!((new[0].seq, &new[0].agent_id), (4, &agent.id));
    assert_eq!(new[0].appended_at, "2026-01-01T00:00:09Z");
    let AgentLogKind::ControlOperationFailed {
        op_kind,
        op_id,
        originating_fence,
        failure,
    } = &new[0].kind
    else {
        panic!("{:?}", new[0].kind);
    };
    assert_eq!(
        (*op_kind, op_id.as_str(), *originating_fence),
        (MajorOpKind::StopAgent, "1", 3)
    );
    assert_eq!(
        (failure.class.as_str(), failure.detail.as_str()),
        ("class", REFUSED)
    );
    // A change of any value is a new failure.
    let mut changed = same.clone();
    changed.agent_id = layer2_core::ids::AgentId("agt_other".into());
    assert_eq!(written(Some(&changed)).len(), 1);
    let mut changed = same.clone();
    changed.seq = 2;
    assert_eq!(written(Some(&changed)).len(), 1);
    assert_eq!(written(Some(&refused(&agent, &held, "other"))).len(), 1);
    let deleted = refused(&agent, &lease(MajorOpKind::DeleteAgent), "class");
    assert_eq!(written(Some(&deleted)).len(), 1);
    let mut other = held.clone();
    other.op_id = "2".into();
    assert_eq!(written(Some(&refused(&agent, &other, "class"))).len(), 1);
    let mut other = held.clone();
    other.op_fence = 4;
    assert_eq!(written(Some(&refused(&agent, &other, "class"))).len(), 1);
    // No other kind of entry is a failed control.
    for (name, kind) in every_event() {
        let kind = match kind {
            AgentLogKind::ControlOperationFailed { .. } => continue,
            other => other,
        };
        assert_eq!(written(Some(&entry(&agent, kind))).len(), 1, "{name}");
    }
    let mut last = agent.clone();
    last.conversation.last_seq = u64::MAX;
    let refused = retry_logs(&last, &mut last.clone(), &held, None, "class");
    assert!(matches!(refused, Err(SandboxStoreError::SequenceConflict)));
}

#[test]
fn a_hold_has_its_own_text() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    for (class, expected) in [
        (AGENT_RUNTIME_LEDGER_HOLD, AGENT_RUNTIME_LEDGER_HOLD_DETAIL),
        (
            AGENT_RUNTIME_STARTUP_HOLD,
            AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
        ),
        ("runtime_busy", REFUSED),
    ] {
        let logs = retry_logs(&agent, &mut agent.clone(), &held, None, class).unwrap();
        let AgentLogKind::ControlOperationFailed { failure, .. } = &logs[0].kind else {
            panic!("{class}");
        };
        assert_eq!(
            (failure.class.as_str(), failure.detail.as_str()),
            (class, expected)
        );
    }
}

#[test]
fn only_a_full_log_ends_with_a_marker() {
    let agent = stopping();
    let exhausted = |class: &str| {
        let kind = AgentLogKind::LifecycleCapacityExhausted {
            failure: failure(class),
        };
        is_capacity_marker(Some(&entry(&agent, kind)))
    };
    assert!(exhausted(AGENT_LOG_CAPACITY_FAILURE));
    assert!(!exhausted("other"));
    assert!(!is_capacity_marker(None));
    // The class counts only in an entry about the capacity.
    let held = lease(MajorOpKind::StopAgent);
    let other = refused(&agent, &held, AGENT_LOG_CAPACITY_FAILURE);
    assert!(!is_capacity_marker(Some(&other)));
    for (name, kind) in every_event() {
        assert!(!is_capacity_marker(Some(&entry(&agent, kind))), "{name}");
    }
}

#[test]
fn a_full_log_uses_the_reserve() {
    use AppendCapacity::{Normal, StopOrFailure};
    let limit = 64 * 1024 * 1024;
    let bytes = 2 * pending(1)[0].as_bytes().len() as i64;
    let segmented = |count, stored| segmented_retry_capacity((count, stored), &pending(2), false);
    assert_eq!(segmented(9_998, limit - bytes), Normal);
    assert_eq!(segmented(9_999, 0), StopOrFailure);
    assert_eq!(segmented(0, limit - bytes + 1), StopOrFailure);
    let unequal = [
        RawDocumentBuf::try_from(doc! {"entry": "a"}).unwrap(),
        RawDocumentBuf::try_from(doc! {"entry": "a longer document"}).unwrap(),
    ];
    let exact = (unequal[0].as_bytes().len() + unequal[1].as_bytes().len()) as i64;
    for (used, expected) in [(limit - exact, Normal), (limit - exact + 1, StopOrFailure)] {
        assert_eq!(
            segmented_retry_capacity((0, used), &unequal, false),
            expected
        );
    }
    assert_eq!(segmented(i64::MAX, 0), StopOrFailure);
    assert_eq!(segmented(0, i64::MAX), StopOrFailure);
    assert_eq!(segmented_retry_capacity((0, 0), &[], true), StopOrFailure);
    assert_eq!(legacy_retry_capacity(false, || Ok(())).unwrap(), Normal);
    let full = || Err(SandboxStoreError::AgentLogCapacityExceeded);
    assert_eq!(legacy_retry_capacity(false, full).unwrap(), StopOrFailure);
    assert!(matches!(
        legacy_retry_capacity(false, || Err(SandboxStoreError::Conflict)),
        Err(SandboxStoreError::Conflict)
    ));
    // A kept marker needs no audit.
    let unasked = || -> Result<(), SandboxStoreError> { panic!("audited") };
    assert_eq!(legacy_retry_capacity(true, unasked).unwrap(), StopOrFailure);
}

#[test]
fn only_a_full_log_is_a_full_audit() {
    assert!(matches!(LegacyAudit::from(Ok(())), LegacyAudit::Fits));
    for (name, error) in every_store_error() {
        let expected = format!("{error:?}");
        match LegacyAudit::from(Err(error)) {
            LegacyAudit::Full => assert_eq!(name, "AgentLogCapacityExceeded"),
            LegacyAudit::Failed(kept) => {
                assert_ne!(name, "AgentLogCapacityExceeded");
                assert_eq!(format!("{kept:?}"), expected);
            }
            LegacyAudit::Fits => panic!("{name}"),
        }
    }
}

#[test]
fn a_proof_of_this_agent_expects_a_full_log() {
    let agent = stopping();
    let proof = proof(&agent);
    let hint = |agent: &Agent, proof: Option<&LogIntegrity>, count, marker| {
        legacy_capacity_hint(agent, proof, &pending(count), marker)
    };
    assert!(hint(&agent, Some(&proof), 1, false));
    assert!(!hint(&agent, Some(&proof), 0, false));
    assert!(!hint(&agent, None, 1, false));
    assert!(hint(&agent, None, 0, true));
    let mut small = proof.clone();
    small.encoded_bytes -= pending(1)[0].as_bytes().len();
    assert!(!hint(&agent, Some(&small), 1, false));
    assert!(hint(&agent, Some(&small), 2, false));
    let mut large = proof.clone();
    large.encoded_bytes = usize::MAX;
    assert!(hint(&agent, Some(&large), 1, false));
    let mut changed = agent.clone();
    changed.revision = 6;
    assert!(!hint(&changed, Some(&proof), 1, false));
    let mut changed = agent.clone();
    changed.conversation.last_seq = 4;
    assert!(!hint(&changed, Some(&proof), 1, false));
    changed.conversation.last_seq = 9_999;
    assert!(!hint(&changed, None, 1, false));
    changed.conversation.last_seq = 10_000;
    assert!(hint(&changed, None, 0, false));
}

#[test]
fn a_full_log_keeps_one_marker() {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    let select = |capacity, marker, count: usize| {
        let mut next = agent.clone();
        next.conversation.last_seq = 3 + count as u64;
        let mut logs = vec![refused(&agent, &held, "class"); count];
        select_capacity_marker(&agent, &mut next, capacity, marker, &mut logs);
        (next.conversation.last_seq, logs)
    };
    let entry = refused(&agent, &held, "class");
    // A kept marker stands alone.
    assert_eq!(
        select(AppendCapacity::StopOrFailure, true, 1),
        (3, Vec::new())
    );
    // The first entry becomes the marker and the others stay.
    let (last, logs) = select(AppendCapacity::StopOrFailure, false, 2);
    assert_eq!((last, logs.len()), (5, 2));
    assert!(is_capacity_marker(logs.first()));
    let AgentLogKind::LifecycleCapacityExhausted { failure } = &logs[0].kind else {
        panic!("{:?}", logs[0].kind);
    };
    assert_eq!(
        failure.detail,
        "Agent history has reached its normal capacity. Cleanup remains pending."
    );
    assert_eq!(logs[1], entry);
    assert_eq!(
        select(AppendCapacity::StopOrFailure, false, 0),
        (3, Vec::new())
    );
    for marker in [false, true] {
        assert_eq!(
            select(AppendCapacity::Normal, marker, 1),
            (4, vec![entry.clone()])
        );
    }
}

#[test]
fn a_kept_history_needs_a_recent_audit() {
    assert!(history_kept(0, false, true, true, true));
    assert!(history_kept(1, true, true, true, true));
    assert!(!history_kept(1, false, true, true, true));
    assert!(!history_kept(0, true, false, true, true));
    assert!(!history_kept(0, true, true, false, true));
    assert!(!history_kept(0, true, true, true, false));
}

/// A stored retry of the third fence at the third entry, with its last entry and the proof of the log.
fn retained() -> (Agent, ActiveOpLease, AgentLogEntry, LogIntegrity, Document) {
    let agent = stopping();
    let held = lease(MajorOpKind::StopAgent);
    let tail = refused(&agent, &held, "class");
    let proof = proof(&agent);
    let retry = doc! {
        "operation_id": "1",
        "originating_fence": 3_i64,
        "published_tail_seq": 3_i64,
        "published_tail_digest": Bson::Binary(result_digest(&tail).unwrap()),
        "published_raw_tail_hash": generic(&[7; 32]),
    };
    (agent, held, tail, proof, doc! {RETRY_FIELD: retry})
}

fn with(row: &Document, field: &str, value: Option<Bson>) -> Document {
    let mut row = row.clone();
    let retry = row.get_document_mut(RETRY_FIELD).unwrap();
    match value {
        Some(value) => retry.insert(field, value),
        None => retry.remove(field),
    };
    row
}

#[test]
fn a_stored_retry_names_its_operation() {
    let (agent, held, tail, proof, row) = retained();
    let kept =
        |row: &Document| retained_retry_matches(&agent, &held, row, Some(&tail), Some(&proof));
    assert!(kept(&row).unwrap());
    for (field, other) in [
        ("operation_id", Bson::from("2")),
        ("originating_fence", Bson::Int64(4)),
        ("published_tail_seq", Bson::Int64(4)),
    ] {
        assert!(!kept(&with(&row, field, Some(other))).unwrap(), "{field}");
        assert!(!kept(&with(&row, field, None)).unwrap(), "{field}");
    }
    // Without a last entry, a receipt or a proof nothing is kept.
    assert!(!retained_retry_matches(&agent, &held, &row, None, Some(&proof)).unwrap());
    assert!(!retained_retry_matches(&agent, &held, &row, Some(&tail), None).unwrap());
    assert!(!kept(&Document::new()).unwrap());
    let mut large = agent.clone();
    large.conversation.last_seq = u64::MAX;
    assert!(matches!(
        retained_retry_matches(&large, &held, &row, Some(&tail), Some(&proof)),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn a_digest_is_kept_with_its_subtype() {
    let (agent, held, tail, proof, row) = retained();
    let kept = |row: &Document, tail: &AgentLogEntry, proof: &LogIntegrity| {
        retained_retry_matches(&agent, &held, row, Some(tail), Some(proof)).unwrap()
    };
    assert!(kept(&row, &tail, &proof));
    assert!(!kept(&row, &refused(&agent, &held, "other"), &proof));
    let mut old = proof.clone();
    old.head_seq = 2;
    assert!(!kept(&row, &tail, &old));
    let mut other = proof.clone();
    other.head_hash = [6; 32];
    assert!(!kept(&row, &tail, &other));
    assert!(published_head_matches(&row, &proof).unwrap());
    assert!(!published_head_matches(&row, &other).unwrap());
    for subtype in [
        BinarySubtype::Function,
        BinarySubtype::Uuid,
        BinarySubtype::UserDefined(128),
    ] {
        let hash = Bson::Binary(Binary {
            subtype,
            bytes: vec![7; 32],
        });
        let row = with(&row, "published_raw_tail_hash", Some(hash));
        assert!(!kept(&row, &tail, &proof), "{subtype:?}");
        assert!(!published_head_matches(&row, &proof).unwrap());
    }
    assert!(matches!(
        published_head_matches(&Document::new(), &proof),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn each_stored_type_is_read_by_its_retry_field() {
    let (agent, held, _, proof, row) = retained();
    // The samples hold the numbers one, two and three, so each number is expected once.
    for expected in 1..=3_u64 {
        let mut agent = agent.clone();
        agent.conversation.last_seq = expected;
        let mut held = held.clone();
        held.op_fence = expected;
        let tail = refused(&agent, &held, "class");
        let mut proof = proof.clone();
        proof.head_seq = expected;
        let digest = Bson::Binary(result_digest(&tail).unwrap());
        let mut row = with(&row, "published_tail_digest", Some(digest));
        row = with(
            &row,
            "originating_fence",
            Some(Bson::Int64(expected as i64)),
        );
        row = with(
            &row,
            "published_tail_seq",
            Some(Bson::Int64(expected as i64)),
        );
        let kept = |row: &Document| {
            retained_retry_matches(&agent, &held, row, Some(&tail), Some(&proof)).unwrap()
        };
        assert!(kept(&row));
        for (name, value) in every_value() {
            let read = |field: &str| kept(&with(&row, field, Some(value.clone())));
            assert_eq!(read("operation_id"), name == "String", "{name}");
            let number = name == "Int64" && expected == 3;
            assert_eq!(read("originating_fence"), number, "{name}");
            assert_eq!(read("published_tail_seq"), number, "{name}");
            assert!(!read("published_tail_digest"), "{name}");
            assert!(!read("published_raw_tail_hash"), "{name}");
        }
    }
}
