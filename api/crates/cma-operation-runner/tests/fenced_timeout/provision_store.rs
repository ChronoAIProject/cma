use cma_operation_runner::fenced_timeout::provision_store_rules::{
    cold_home_ack_write, cold_home_grant, cold_home_replay, cold_publication_receipt_matches,
    cold_roster_publication, ColdHomeAck, ColdHomeAckObservation, ColdHomeAckWrite, ColdHomeGrant,
    ColdHomeGrantObservation, ColdHomeMarker, ColdHomeReplay, ColdRosterAction,
    ColdRosterObservation,
};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};
use cma_sandbox_domain::lease::OpExecPhase;

#[test]
fn cold_publication_requires_the_complete_pinned_roster() {
    use ColdRosterAction::{Build, Publish, Refuse, UseSlot};
    use ColdRosterObservation::{Admissions, Revisions, Slot};

    let plan = cold_roster_publication::<u64, u64>;
    assert!(matches!(plan(1, Revisions(None)), Refuse));
    assert!(matches!(plan(0, Revisions(None)), Publish(rows) if rows.is_empty()));
    assert!(matches!(plan(1, Revisions(Some(47))), Build(47)));
    assert!(matches!(plan(2, Admissions(vec![41, 47])), Publish(rows) if rows == [41, 47]));
    assert!(matches!(plan(2, Admissions(vec![41])), Refuse));
    assert!(matches!(plan(1, Admissions(vec![41, 47])), Refuse));
    assert!(matches!(
        plan(0, Slot(u16::MAX as usize)),
        UseSlot(u16::MAX)
    ));
    assert!(matches!(plan(0, Slot(u16::MAX as usize + 1)), Refuse));
}

#[test]
fn bootstrap_receipt_keeps_the_original_key_and_current_fence() {
    for (kind, fence, key, allowed) in [
        (ProvisionSandbox, 9, "initial", true),
        (ProvisionSandbox, 8, "initial", false),
        (ProvisionSandbox, 9, "replacement", false),
        (ClaimPreparedSandbox, 9, "initial", false),
    ] {
        assert_eq!(
            cold_publication_receipt_matches(kind, 9, "initial", fence, key),
            allowed,
        );
    }
}

#[test]
fn home_grant_and_late_ack_use_independent_cas_outcomes() {
    let grant = cold_home_grant::<u64>;
    use ColdHomeGrantObservation::{Phase, Read, WriteMatched};
    assert_eq!(
        grant(Phase(OpExecPhase::FencingRollback)),
        ColdHomeGrant::Conflict
    );
    assert_eq!(grant(Phase(OpExecPhase::Executing)), ColdHomeGrant::Write);
    assert_eq!(grant(WriteMatched(1)), ColdHomeGrant::First);
    assert_eq!(grant(WriteMatched(0)), ColdHomeGrant::ReadExisting);
    assert_eq!(grant(WriteMatched(2)), ColdHomeGrant::ReadExisting);
    assert_eq!(grant(Read(None)), ColdHomeGrant::NoGrant);
    assert_eq!(grant(Read(Some(41))), ColdHomeGrant::Replay(41));
    assert_eq!(
        cold_home_ack_write(ColdHomeAckObservation::WriteMatched(1)),
        ColdHomeAckWrite::Retained
    );
    assert_eq!(
        cold_home_ack_write(ColdHomeAckObservation::WriteMatched(0)),
        ColdHomeAckWrite::ReadCustody
    );
    assert_eq!(
        cold_home_ack_write(ColdHomeAckObservation::CustodyFound(true)),
        ColdHomeAckWrite::Conflict
    );
    assert_eq!(
        cold_home_ack_write(ColdHomeAckObservation::CustodyFound(false)),
        ColdHomeAckWrite::Superseded
    );
}

#[test]
fn home_replay_decodes_before_refusing_legacy_acknowledgements() {
    use ColdHomeAck::{Absent, Decoded, Qualified, Stored};
    use ColdHomeMarker::{Legacy, Other, SingleSend};
    use ColdHomeReplay::{Accept, Conflict, Decode, Observe, VerifyOriginal};

    for (marker, acknowledgement, route) in [
        (Other, Stored, Conflict),
        (Legacy, Absent, Observe),
        (Legacy, Stored, Decode),
        (Legacy, Decoded, Conflict),
        (Legacy, Qualified(true), Conflict),
        (SingleSend, Absent, Observe),
        (SingleSend, Stored, Decode),
        (SingleSend, Decoded, VerifyOriginal),
        (SingleSend, Qualified(true), Accept),
        (SingleSend, Qualified(false), Conflict),
    ] {
        assert_eq!(cold_home_replay(marker, acknowledgement), route);
    }
}
