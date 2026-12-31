use cma_operation_runner::agent_ownership::OwnershipError;
use cma_operation_runner::manager_renewal::{
    receiver_housekeeping_ends, renewal_failure_effects, renewal_refresh_receipt,
    renewal_refresh_view, renewal_stop, RenewalRefreshReceipt,
};
use cma_operation_runner::receiver_maintenance::MembershipRefresh;

#[test]
fn renewal_stop_rejects_stopped_serving_membership() {
    assert!(renewal_stop("membership_view", true).is_ok());
    let failure = renewal_stop("lifecycle_renewal", false).unwrap_err();
    assert_eq!(failure.phase, "lifecycle_renewal");
    assert_eq!(failure.error, OwnershipError::Stale);
}

#[test]
fn renewal_failure_keeps_labels_and_suppresses_signal_during_drain() {
    for (error, expected) in [
        (OwnershipError::Stale, "stale"),
        (OwnershipError::IncompatibleProtocol, "incompatible_protocol"),
        (OwnershipError::Invalid("invalid".into()), "invalid"),
        (OwnershipError::Unavailable("offline".into()), "unavailable"),
    ] {
        assert_eq!(renewal_failure_effects(&error, false), (expected, true));
        assert_eq!(renewal_failure_effects(&error, true), (expected, false));
    }
}

#[test]
fn renewal_refresh_samples_only_the_selected_evidence() {
    assert!(matches!(renewal_refresh_receipt(Ok(())), RenewalRefreshReceipt::ObserveView));
    assert!(matches!(renewal_refresh_receipt(Err(OwnershipError::Stale)), RenewalRefreshReceipt::ObserveDrain));
    assert!(matches!(
        renewal_refresh_receipt(Err(OwnershipError::Unavailable("offline".into()))),
        RenewalRefreshReceipt::Unavailable
    ));
    let invalid = OwnershipError::Invalid("unexpected".into());
    assert!(matches!(
        renewal_refresh_receipt(Err(invalid.clone())),
        RenewalRefreshReceipt::Failed(error) if error == invalid
    ));
}

#[test]
fn renewal_refresh_keeps_the_observed_view_state() {
    assert_eq!(renewal_refresh_view(true), MembershipRefresh::Confirmed);
    assert_eq!(renewal_refresh_view(false), MembershipRefresh::Unconfirmed);
}
#[test]
fn membership_stream_routes_every_observation() {
    use cma_operation_runner::manager_renewal::{
        membership_stream_action, MembershipStreamAction as Action,
        MembershipStreamEvidence as Evidence,
    };

    for (evidence, expected) in [
        (Evidence::Stopped, Action::Stop),
        (Evidence::Opened(Ok(7u8)), Action::Poll(7)),
        (Evidence::Opened(Err("open")), Action::RetryAfterMs(1_000)),
        (Evidence::Read(Ok(Some(5u8))), Action::Refresh),
        (Evidence::Read(Ok(None)), Action::RetryAfterMs(1_000)),
        (Evidence::Read(Err("read")), Action::RetryAfterMs(1_000)),
    ] {
        assert_eq!(membership_stream_action(evidence), expected);
    }
}

#[test]
fn receiver_housekeeping_ends_with_its_renewal_or_the_drain() {
    assert!(!receiver_housekeeping_ends(true, false));
    assert!(receiver_housekeeping_ends(false, false));
    assert!(receiver_housekeeping_ends(true, true));
    assert!(receiver_housekeeping_ends(false, true));
}
