use cma_operation_runner::agent_ownership::{
    maintenance_rules::{
        containment, error_reason, heartbeat_record, heartbeat_refusal, legacy_heartbeat_outcome,
        member_is_serving, observation_is_enough, owner_renewal_end, refused_extension_is_settled,
        rejected_heartbeat, renewal_is_obsolete, retired_owner_is_skipped, retry_expiry_is_asked,
        revoked_renewal_goes_on, stop_is_planned, unconfirmed_write_is_read_back, withdrawn_view,
        Containment, HeartbeatOutcome, OwnerRenewalEnd, ReceiverCancellation,
    },
    HeartbeatError, OwnershipError,
};

fn errors() -> [OwnershipError; 4] {
    [
        OwnershipError::Stale,
        OwnershipError::IncompatibleProtocol,
        OwnershipError::Invalid("row".into()),
        OwnershipError::Unavailable("store".into()),
    ]
}

#[test]
fn a_refused_heartbeat_keeps_its_name() {
    let outcomes = errors().map(|error| rejected_heartbeat::<u64>(&error));
    assert_eq!(
        outcomes,
        [
            HeartbeatOutcome::Stale,
            HeartbeatOutcome::Invalid,
            HeartbeatOutcome::Invalid,
            HeartbeatOutcome::Unavailable,
        ]
    );
}

#[test]
fn a_store_deadline_is_a_timeout() {
    assert_eq!(
        heartbeat_refusal::<u64>(&HeartbeatError::Deadline),
        HeartbeatOutcome::Timeout
    );
    for error in errors() {
        let outcome = rejected_heartbeat::<u64>(&error);
        assert_eq!(heartbeat_refusal(&HeartbeatError::Store(error)), outcome);
    }
}

#[test]
fn an_unavailable_heartbeat_is_stale_once_the_lease_has_ended() {
    let refusal = Some(HeartbeatOutcome::Timeout);
    let unavailable = OwnershipError::Unavailable("store".into());
    for (accepted, refusal, remaining_ns, outcome) in [
        (Ok(Some(9)), refusal, 0, HeartbeatOutcome::Confirmed(9)),
        (Ok(None), refusal, 1, HeartbeatOutcome::Timeout),
        (Ok(None), None, 1, HeartbeatOutcome::Cancelled),
        (Err(&unavailable), refusal, 0, HeartbeatOutcome::Stale),
        (Err(&unavailable), refusal, 1, HeartbeatOutcome::Timeout),
        (Err(&unavailable), None, 1, HeartbeatOutcome::Unavailable),
        (
            Err(&OwnershipError::Stale),
            refusal,
            1,
            HeartbeatOutcome::Stale,
        ),
        (
            Err(&OwnershipError::IncompatibleProtocol),
            refusal,
            0,
            HeartbeatOutcome::Invalid,
        ),
    ] {
        assert_eq!(
            legacy_heartbeat_outcome(accepted, refusal, remaining_ns),
            outcome
        );
    }
}

#[test]
fn only_a_confirmed_heartbeat_records_a_deadline() {
    for (outcome, record) in [
        (HeartbeatOutcome::Confirmed(9), ("confirmed", Some(9))),
        (HeartbeatOutcome::Timeout, ("timeout", None)),
        (HeartbeatOutcome::Unavailable, ("unavailable", None)),
        (HeartbeatOutcome::Stale, ("stale", None)),
        (HeartbeatOutcome::Invalid, ("invalid", None)),
        (HeartbeatOutcome::Cancelled, ("cancelled", None)),
    ] {
        assert_eq!(heartbeat_record(outcome), record);
    }
}

#[test]
fn only_a_confirmed_view_is_withdrawn() {
    assert_eq!(withdrawn_view(Some((3, 5))), Some((4, 6)));
    assert_eq!(withdrawn_view(None), None);
}

#[test]
fn a_member_serves_only_with_a_live_lease() {
    assert!(member_is_serving(1, false, false));
    assert!(!member_is_serving(0, false, false));
    assert!(!member_is_serving(1, true, false));
    assert!(!member_is_serving(1, false, true));
}

#[test]
fn a_failed_drain_is_no_planned_stop() {
    assert!(stop_is_planned(true, false));
    assert!(!stop_is_planned(true, true));
    assert!(!stop_is_planned(false, false));
    assert!(!stop_is_planned(false, true));
}

#[test]
fn a_retired_or_cancelled_owner_is_obsolete() {
    assert!(renewal_is_obsolete(true, false));
    assert!(renewal_is_obsolete(false, true));
    assert!(!renewal_is_obsolete(false, false));
}

#[test]
fn a_renewal_without_an_answer_contains_its_owner() {
    for obsolete in [false, true] {
        assert_eq!(
            owner_renewal_end(None::<Result<u64, _>>, obsolete),
            OwnerRenewalEnd::Contain("renewal_call_timeout")
        );
        assert_eq!(
            owner_renewal_end(Some(Ok(7)), obsolete),
            OwnerRenewalEnd::Publish(7)
        );
        for error in errors() {
            let end = match &error {
                OwnershipError::Unavailable(_) => {
                    OwnerRenewalEnd::Contain("renewal_store_unavailable")
                }
                OwnershipError::Stale if obsolete => OwnerRenewalEnd::Skip,
                error => OwnerRenewalEnd::Refuse(error.clone()),
            };
            assert_eq!(owner_renewal_end(Some(Err::<u64, _>(error)), obsolete), end);
        }
    }
}

#[test]
fn a_refused_extension_needs_a_live_member() {
    assert!(refused_extension_is_settled(1, true));
    assert!(!refused_extension_is_settled(0, true));
    assert!(!refused_extension_is_settled(1, false));
}

#[test]
fn a_receiver_without_authority_is_an_owner_lost() {
    for (end, retiring, contained) in [
        (
            ReceiverCancellation::CancelledWhileLive,
            false,
            Containment::Cancelled,
        ),
        (
            ReceiverCancellation::CancelledWhileLive,
            true,
            Containment::Cancelled,
        ),
        (
            ReceiverCancellation::AlreadySafelyCancelled,
            false,
            Containment::Settled,
        ),
        (ReceiverCancellation::NotLive, true, Containment::Settled),
        (ReceiverCancellation::NotLive, false, Containment::OwnerLost),
    ] {
        assert_eq!(containment(end, retiring), contained);
    }
}

#[test]
fn owners_are_only_observed_with_time_and_room() {
    assert!(observation_is_enough(true, false, 0, true, true));
    assert!(!observation_is_enough(false, false, 0, true, true));
    assert!(!observation_is_enough(true, true, 0, true, true));
    assert!(!observation_is_enough(true, false, 1, true, true));
    assert!(!observation_is_enough(true, false, 0, false, true));
    assert!(!observation_is_enough(true, false, 0, true, false));
}

#[test]
fn an_unconfirmed_write_is_read_back_before_the_cutoff() {
    assert!(unconfirmed_write_is_read_back(true, true, 1));
    assert!(!unconfirmed_write_is_read_back(true, true, 0));
    assert!(!unconfirmed_write_is_read_back(false, true, 1));
    assert!(!unconfirmed_write_is_read_back(true, false, 1));
}

#[test]
fn every_error_is_reported_under_its_name() {
    assert_eq!(
        errors().map(|error| error_reason(&error)),
        ["stale", "incompatible_protocol", "invalid", "unavailable"]
    );
}

#[test]
fn only_a_serving_containing_member_asks_for_a_retry_expiry() {
    assert!(retry_expiry_is_asked(true, true));
    assert!(!retry_expiry_is_asked(true, false));
    assert!(!retry_expiry_is_asked(false, true));
    assert!(!retry_expiry_is_asked(false, false));
}

#[test]
fn only_a_retired_retry_expiry_is_passed_over() {
    let mut passed = Vec::new();
    for contained in [false, true] {
        for current in [false, true] {
            for retired in [false, true] {
                if retired_owner_is_skipped(contained, current, retired) {
                    passed.push((contained, current, retired));
                }
            }
        }
    }
    assert_eq!(passed, [(true, false, true)]);
}

#[test]
fn a_lost_owner_ends_its_renewal() {
    assert!(revoked_renewal_goes_on(true, false));
    assert!(revoked_renewal_goes_on(false, true));
    assert!(revoked_renewal_goes_on(true, true));
    assert!(!revoked_renewal_goes_on(false, false));
}
