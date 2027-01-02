use super::{
    agent_log_legacy_proof::{agent_at, LentStore},
    agent_log_segment_readback::published,
    retained_decisions::agent,
};
use cma_core_store::agent_log_segments::{
    command_evidence::{
        points::{read_with_tail, AuditTail},
        rules::*,
    },
    TransactionLogError,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

#[test]
fn a_command_settles_only_from_its_own_certified_facts() {
    let agent = agent();
    let mut changed = agent.clone();
    changed.revision += 1;
    let reads = Cell::new(0);
    let read = |stored: &Agent, format: Result<SourceFormat, &'static str>| {
        source_read(stored, &agent, <Agent as PartialEq>::eq, || {
            reads.set(reads.get() + 1);
            format
        })
    };
    assert!(matches!(
        read(&agent, Ok(SourceFormat::Segmented)),
        Ok(SourceRead::Certified)
    ));
    assert!(matches!(
        read(&agent, Ok(SourceFormat::Legacy)),
        Ok(SourceRead::Legacy)
    ));
    assert!(matches!(read(&agent, Err("format")), Err("format")));
    assert_eq!(reads.get(), 3);
    assert!(matches!(
        read(&changed, Err("format")),
        Ok(SourceRead::Refused)
    ));
    assert!(matches!(
        read(&changed, Ok(SourceFormat::Segmented)),
        Ok(SourceRead::Refused)
    ));
    assert_eq!(
        reads.get(),
        3,
        "a different Agent is refused before its format"
    );

    assert!(dispatch_linked(DispatchLink::Agent("a", "a")));
    assert!(!dispatch_linked(DispatchLink::Agent("a", "b")));
    assert!(dispatch_linked(DispatchLink::Operation(4, 4)));
    assert!(!dispatch_linked(DispatchLink::Operation(4, 5)));

    let turn = |stored: (u64, &'static str), ended, active: Option<_>, completed: Option<_>| {
        let record = |(turn, facts): (u64, &'static &'static str)| TurnRecord { turn, facts };
        let facts: &'static &'static str = match stored.1 {
            "facts" => &"facts",
            _ => &"other",
        };
        turn_current(
            3,
            record((stored.0, facts)),
            ended,
            active.map(record),
            completed.map(record),
            <&str as PartialEq>::eq,
        )
    };
    assert!(turn((3, "facts"), false, Some((3, &"facts")), None));
    assert!(!turn((3, "facts"), false, None, None));
    assert!(!turn((3, "facts"), false, Some((3, &"other")), None));
    assert!(!turn((3, "facts"), false, Some((5, &"other")), None));
    assert!(turn(
        (3, "facts"),
        true,
        Some((5, &"other")),
        Some((3, &"facts"))
    ));
    assert!(turn((3, "facts"), true, None, Some((1, &"other"))));
    assert!(!turn((3, "facts"), true, None, Some((3, &"other"))));
    assert!(!turn((4, "facts"), true, None, None));

    assert_eq!(prewrite_point(true, Some(7)), Some(7));
    assert_eq!(prewrite_point(false, Some(7)), None);

    let scope = |message, end, epoch, live, runtime| {
        let state = ApprovalState {
            epoch,
            live,
            runtime,
        };
        match approval_scope(message, end, 3, 2, state) {
            ApprovalScope::Unneeded => "unneeded".to_owned(),
            ApprovalScope::Pending => "pending".to_owned(),
            ApprovalScope::Closed(at) => format!("closed {at}"),
            ApprovalScope::Contradiction => "contradiction".to_owned(),
        }
    };
    assert_eq!(scope(false, None, 3, true, Some(2)), "unneeded");
    assert_eq!(scope(true, Some(7), 3, true, Some(2)), "unneeded");
    assert_eq!(scope(true, Some(7), 1, false, None), "unneeded");
    assert_eq!(scope(true, None, 3, true, Some(2)), "pending");
    assert_eq!(scope(true, None, 5, false, Some(2)), "closed 5");
    assert_eq!(scope(true, None, 5, true, Some(4)), "closed 5");
    assert_eq!(scope(true, None, 5, true, None), "closed 5");
    assert_eq!(scope(true, None, 5, true, Some(2)), "contradiction");
    assert_eq!(scope(true, None, 1, false, None), "contradiction");

    let request = |id, request, turn, epoch| {
        let fact = ApprovalFact {
            id,
            request,
            turn,
            epoch,
        };
        approval_request(3, "approval", fact)
    };
    assert_eq!(request("approval", Some(6), Some(3), 3), Some(6));
    assert_eq!(request("approval", None, Some(3), 3), None);
    assert_eq!(request("other", Some(6), Some(3), 3), None);
    assert_eq!(request("approval", Some(6), None, 3), None);
    assert_eq!(request("approval", Some(6), Some(3), 4), None);
    assert!(approval_row_proves(Some("approval"), Some("approval")));
    assert!(!approval_row_proves(Some("approval"), Some("other")));
    assert!(!approval_row_proves(Some("approval"), None));
    assert!(approval_row_proves(None, None));
}

#[test]
fn evidence_rows_stay_bounded_and_failures_keep_their_scope() {
    let source = |sequence| match point_source(sequence, 5, 9) {
        PointSource::Refused => "refused",
        PointSource::Sealed => "sealed",
        PointSource::Active => "active",
    };
    assert_eq!([0, 1, 4].map(source), ["refused", "sealed", "sealed"]);
    assert_eq!([5, 9, 10].map(source), ["active", "active", "refused"]);
    assert_eq!(
        retained_bytes(COMMAND_BYTES - 4, 4, COMMAND_BYTES),
        Some(COMMAND_BYTES)
    );
    assert_eq!(retained_bytes(COMMAND_BYTES - 4, 5, COMMAND_BYTES), None);
    assert_eq!(retained_bytes(usize::MAX, 1, AUDIT_BYTES), None);
    assert!([2, 9].map(|row| point_requested(&[2, 9], row)) == [true; 2]);
    assert!(!point_requested(&[2, 9], 5) && !point_requested(&[], 5));
    let retained = |size, previous: Option<&u8>| match retain_point(3, size, 7, previous) {
        PointRetention::Keep(total) => Ok(total),
        PointRetention::Duplicate => Err("duplicate"),
        PointRetention::OverBudget => Err("budget"),
    };
    assert_eq!(retained(4, None), Ok(7));
    assert_eq!(retained(4, Some(&1)), Err("duplicate"));
    assert_eq!(
        retained(5, Some(&1)),
        Err("budget"),
        "the charge comes first"
    );
    assert!(points_complete(&[2, 9], &[2, 9]) && points_complete(&[], &[]));
    assert!(!points_complete(&[2], &[2, 9]));
    assert!(!points_complete(&[2, 8], &[2, 9]), "another row");
    let outcome = |failure| match audit_outcome(audit_mode(2), failure) {
        AuditOutcome::Stop => "stop",
        AuditOutcome::Report => "report",
        AuditOutcome::Corrupt => "corrupt",
    };
    assert_eq!(outcome(EvidenceFailure::Driver), "stop");
    assert_eq!(outcome(EvidenceFailure::Domain), "report");
    assert_eq!(outcome(EvidenceFailure::Missing), "corrupt");
    assert_eq!(outcome(EvidenceFailure::Contradiction), "corrupt");
    assert!(matches!(
        audit_outcome(audit_mode(1), EvidenceFailure::Driver),
        AuditOutcome::Report
    ));
}

#[test]
fn a_failed_visit_shares_nothing() {
    type Shared = Result<SharedTail<u8, u8>, &'static str>;
    let proved: Shared = shared_tail(Ok(()), Some(1));
    assert!(matches!(proved, Ok(SharedTail::Verified(1))));
    let full: Shared = shared_tail(Ok(()), None);
    assert!(matches!(full, Ok(SharedTail::OverBudget)));
    for kept in [Some(1), None] {
        let failed: Shared = shared_tail(Err("refused"), kept);
        assert!(matches!(failed, Err("refused")), "{kept:?}");
    }
}

/// The database never answers, so only already proved rows can be returned.
#[tokio::test]
async fn an_audit_tail_is_shared_only_after_its_proof() {
    let store = LentStore::new(true).await;
    let agent = agent_at(4);
    let (head, _) = published(&agent);
    let row = |seq| {
        let entry = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: "2026-12-31T00:00:00Z".into(),
            kind: AgentLogKind::Deleted,
        };
        (seq, entry)
    };
    let requested = [Some(2), None, Some(4)];
    let mut session = store.client.start_session().await.unwrap();

    let mut proved = AuditTail::Verified([2, 3, 4].map(row).into());
    let rows = read_with_tail(store.logs(), &head, requested, &mut proved, &mut session).await;
    assert_eq!(rows.ok().unwrap(), BTreeMap::from([2, 4].map(row)));
    let mut partial = AuditTail::Verified([2, 3].map(row).into());
    let rows = read_with_tail(store.logs(), &head, requested, &mut partial, &mut session).await;
    assert!(matches!(
        rows.err().unwrap(),
        TransactionLogError::Domain(SandboxStoreError::Corrupt(_))
    ));

    let mut full = AuditTail::OverBudget;
    let rows = read_with_tail(store.logs(), &head, requested, &mut full, &mut session).await;
    assert!(matches!(
        rows.err().unwrap(),
        TransactionLogError::Driver(_)
    ));
    let mut pending = AuditTail::new([2, 4].into_iter());
    let rows = read_with_tail(store.logs(), &head, requested, &mut pending, &mut session).await;
    assert!(matches!(
        rows.err().unwrap(),
        TransactionLogError::Driver(_)
    ));
    match pending {
        AuditTail::Pending(selected) => assert_eq!(selected, BTreeSet::from([2, 4])),
        _ => panic!("an unread range is never shared"),
    }
}
