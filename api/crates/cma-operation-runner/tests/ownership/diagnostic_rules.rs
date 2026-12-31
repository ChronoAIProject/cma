use cma_operation_runner::agent_ownership::diagnostic_rules::{
    applied_outcome, cleanup_record, event_record, failure_is_recorded, recording_end,
    settlement_outcome, EventRecord, NegotiationEvent,
};
use cma_operation_runner::agent_ownership::Settlement;
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase, ReceiverCleanup,
};

#[test]
fn a_challenge_lease_is_applied_or_rejected() {
    assert_eq!(applied_outcome(true), "applied");
    assert_eq!(applied_outcome(false), "rejected");
}

#[test]
fn a_settlement_is_recorded_under_its_kind() {
    assert_eq!(settlement_outcome(Settlement::Released), "released");
    let superseded = Settlement::Superseded { newer_epoch: 8 };
    assert_eq!(settlement_outcome(superseded), "superseded");
}

#[test]
fn every_proof_of_a_stopped_receiver_has_its_own_name() {
    for (cleanup, name) in [
        (ReceiverCleanup::Acknowledged, Some("acknowledged")),
        (
            ReceiverCleanup::StoppedAfterPause,
            Some("stopped_after_pause"),
        ),
        (
            ReceiverCleanup::StoppedBeforeRevive,
            Some("stopped_before_revive"),
        ),
        (
            ReceiverCleanup::StoppedBeforeImageUpdate,
            Some("stopped_before_image_update"),
        ),
        (
            ReceiverCleanup::StoppedAfterRetirement,
            Some("stopped_after_retirement"),
        ),
        (ReceiverCleanup::NoReceiver, None),
    ] {
        assert_eq!(cleanup_record(cleanup).map(|record| record.0), name);
    }
}

#[test]
fn only_a_stored_failure_is_information() {
    let reason = OwnershipFailureReason::Deadline;
    let failure = OwnershipFailure {
        phase: OwnershipPhase::Renew,
        reason,
        http_status: Some(503),
        protocol: Some(2),
        lease_ms: Some(900),
    };
    let first = event_record(NegotiationEvent::First(failure));
    assert_eq!(
        first,
        EventRecord {
            warns: true,
            message: "Receiver ownership negotiation failed",
            phase: Some(OwnershipPhase::Renew),
            stage: None,
            reason: Some(reason),
            http_status: Some(503),
            protocol: Some(2),
            lease_ms: Some(900),
        }
    );
    let empty = EventRecord {
        phase: None,
        reason: None,
        http_status: None,
        protocol: None,
        lease_ms: None,
        ..first
    };
    assert_eq!(
        event_record(NegotiationEvent::Operation {
            stage: "receiver_membership",
            reason
        }),
        EventRecord {
            message: "Receiver ownership operation failed",
            stage: Some("receiver_membership"),
            reason: Some(reason),
            ..empty
        }
    );
    assert_eq!(
        event_record(NegotiationEvent::Recorded),
        EventRecord {
            warns: false,
            message: "Receiver ownership failure durably recorded",
            ..empty
        }
    );
    assert_eq!(
        event_record(NegotiationEvent::Unconfirmed(reason)),
        EventRecord {
            message: "Receiver ownership failure persistence unconfirmed",
            reason: Some(reason),
            ..empty
        }
    );
}

#[test]
fn only_an_enabled_store_records_a_failure() {
    assert!(failure_is_recorded(Some(true)));
    assert!(!failure_is_recorded(Some(false)));
    assert!(!failure_is_recorded(None));
}

#[test]
fn an_unconfirmed_write_keeps_its_reason() {
    assert_eq!(recording_end(Ok(())), NegotiationEvent::Recorded);
    for reason in [
        OwnershipFailureReason::Deadline,
        OwnershipFailureReason::AuthorityLost,
    ] {
        let end = recording_end(Err(reason));
        assert_eq!(end, NegotiationEvent::Unconfirmed(reason));
    }
}
