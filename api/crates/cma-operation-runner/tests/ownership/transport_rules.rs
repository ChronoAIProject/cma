use cma_operation_runner::agent_ownership::transport_rules::{
    fault_names_receiver, live_settlement, may_mask_a_receiver_failure, owner_check_end,
    recorded_reason, revocation_cause, settlement_refusal, LiveSettlement, OwnerCheck,
    SettlementRefusal,
};
use cma_sandbox_contract::owner_protocol::{OwnershipFailureReason, OwnershipPhase};
use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;
use cma_sandbox_domain::ownership::OwnershipError;

#[test]
fn a_check_needs_an_answer_and_a_current_authority() {
    assert_eq!(owner_check_end::<u8>(Ok(()), true), OwnerCheck::Current);
    assert_eq!(owner_check_end::<u8>(Ok(()), false), OwnerCheck::Lost);
    assert_eq!(owner_check_end(Err(7), true), OwnerCheck::Refused(7));
    assert_eq!(owner_check_end(Err(7), false), OwnerCheck::Refused(7));
}

#[test]
fn a_fault_reaches_only_its_receiver() {
    assert!(fault_names_receiver(Some("exact"), "exact"));
    assert!(!fault_names_receiver(Some("exact"), "other"));
    assert!(!fault_names_receiver(None, "exact"));
}

#[test]
fn every_failed_phase_has_its_own_cause() {
    for (failed, cause) in [
        (None, "confirmation_dropped"),
        (Some(OwnershipPhase::Challenge), "receiver_challenge_failed"),
        (Some(OwnershipPhase::Renew), "receiver_renew_failed"),
        (Some(OwnershipPhase::Confirm), "receiver_confirm_failed"),
        (Some(OwnershipPhase::Revoke), "receiver_revoke_failed"),
    ] {
        assert_eq!(revocation_cause(failed), cause);
    }
}

#[test]
fn a_refusal_is_never_reported_as_unsettled() {
    use ReceiverSettlementFailure as Failure;
    for (failure, refusal) in [
        (Failure::Deadline, SettlementRefusal::Unsettled),
        (Failure::Unavailable, SettlementRefusal::Unsettled),
        (
            Failure::IncompatibleProtocol,
            SettlementRefusal::IncompatibleProtocol,
        ),
        (Failure::AuthorityLost, SettlementRefusal::Stale),
        (Failure::Invalid, SettlementRefusal::Invalid),
        (Failure::Unclassified, SettlementRefusal::Invalid),
    ] {
        assert_eq!(settlement_refusal(failure), refusal);
        assert_eq!(
            failure.is_transient(),
            refusal == SettlementRefusal::Unsettled
        );
    }
}

#[test]
fn only_an_unavailable_result_may_mask_a_failure() {
    let unavailable = OwnershipError::Unavailable("late".into());
    assert!(may_mask_a_receiver_failure(&unavailable));
    assert!(!may_mask_a_receiver_failure(&OwnershipError::Stale));
    assert!(!may_mask_a_receiver_failure(
        &OwnershipError::IncompatibleProtocol
    ));
    let invalid = OwnershipError::Invalid("row".into());
    assert!(!may_mask_a_receiver_failure(&invalid));
}

#[test]
fn the_policy_and_the_drain_choose_the_call() {
    assert_eq!(live_settlement(true, false), LiveSettlement::Typed);
    assert_eq!(live_settlement(true, true), LiveSettlement::Typed);
    assert_eq!(live_settlement(false, true), LiveSettlement::Settle);
    assert_eq!(live_settlement(false, false), LiveSettlement::Revoke);
}

#[test]
fn only_the_exact_deadline_text_is_a_deadline() {
    use OwnershipFailureReason as Reason;
    let deadline = cma_operation_runner::agent_ownership::lease_operation::deadline_exceeded();
    for (error, reason) in [
        (deadline, Reason::Deadline),
        (
            OwnershipError::Unavailable("ownership operation exceeded its deadline.".into()),
            Reason::TransportUnavailable,
        ),
        (
            OwnershipError::Unavailable(String::new()),
            Reason::TransportUnavailable,
        ),
        (
            OwnershipError::IncompatibleProtocol,
            Reason::ProtocolMismatch,
        ),
        (OwnershipError::Stale, Reason::AuthorityLost),
        (OwnershipError::Invalid("row".into()), Reason::AuthorityLost),
    ] {
        assert_eq!(recorded_reason(&error), reason);
    }
}
