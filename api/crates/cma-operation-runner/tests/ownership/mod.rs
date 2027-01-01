use cma_operation_runner::ownership::{
    AcquiredCustody, LocalRenewal, OwnerIdentity, OwnerRenewalGate, RenewalAdmission,
    RenewalMemberState, RenewalReceipt, acquired_custody, acquisition_identity_matches,
    acquisition_is_newer, admits_transport_observation, lease_span_is_live, local_renewal, owner_renewal_gate,
    renewal_admission, renewal_lifetime_ms, renewal_receipt, same_owner, SampledDeadline,
};
use cma_operation_runner::ownership::{
    next_acquisition_publication, AcquisitionPublication, AcquisitionPublicationObservations,
    AcquisitionPublicationFacts, AcquisitionRefusal, LifecycleClaimFrame, LifecycleResource,
    LifecycleWatchAction, SuccessorObservation, acquisition_publication, signed_duration_difference_ns,
    transport_observation_result,
    lifecycle_confirmation_valid, lifecycle_watch_action, same_lifecycle_claim,
    successor_observation,
};

use cma_sandbox_contract::owner_protocol::ReceiverConfirmationCustody::{NeverSent, PossiblyDelivered, ReceiverObserved};

#[test]
fn receipt_requires_exact_owner_before_deadline() {
    let owner = OwnerIdentity {
        agent_id: "agent-a",
        instance_id: "member-a",
        epoch: 2,
        protocol: 1,
    };
    for changed in [
        OwnerIdentity {
            agent_id: "agent-b",
            ..owner
        },
        OwnerIdentity {
            instance_id: "member-b",
            ..owner
        },
        OwnerIdentity { epoch: 1, ..owner },
        OwnerIdentity {
            protocol: 2,
            ..owner
        },
    ] {
        assert!(!same_owner(owner, changed));
        assert_eq!(
            renewal_receipt(owner, changed, 0),
            RenewalReceipt::WrongOwner
        );
        assert_eq!(
            renewal_receipt(owner, changed, 1),
            RenewalReceipt::WrongOwner
        );
    }
    assert!(same_owner(owner, owner));
    assert_eq!(
        renewal_receipt(owner, owner, -1),
        RenewalReceipt::InvalidDeadline
    );
    assert_eq!(
        renewal_receipt(owner, owner, 0),
        RenewalReceipt::InvalidDeadline
    );
    assert_eq!(renewal_receipt(owner, owner, 1), RenewalReceipt::Accepted);
}

#[test]
fn admission_reuses_only_when_authority_is_current() {
    for retained in [None, Some(false), Some(true)] {
        assert_eq!(renewal_admission(false, retained), RenewalAdmission::Refuse);
    }
    assert_eq!(renewal_admission(true, None), RenewalAdmission::Start);
    assert_eq!(
        renewal_admission(true, Some(false)),
        RenewalAdmission::Reuse
    );
    assert_eq!(
        renewal_admission(true, Some(true)),
        RenewalAdmission::Replace
    );
}

#[test]
fn lifetime_requires_positive_representable_difference() {
    assert_eq!(renewal_lifetime_ms(99, 100), Some(1));
    assert_eq!(renewal_lifetime_ms(100, 100), None);
    assert_eq!(renewal_lifetime_ms(101, 100), None);
    assert_eq!(
        renewal_lifetime_ms(i64::MIN, -1),
        Some(9_223_372_036_854_775_807)
    );
    assert_eq!(renewal_lifetime_ms(i64::MIN, 0), None);
    assert_eq!(renewal_lifetime_ms(i64::MAX, i64::MIN), None);
}

#[test]
fn local_renewal_preserves_terminal_authority() {
    let future = SampledDeadline { deadline: 101, remaining_ns: 1 };
    let equality = SampledDeadline { deadline: 100, remaining_ns: 0 };
    assert_eq!(local_renewal(false, future), LocalRenewal::Preserve);
    assert_eq!(local_renewal(false, equality), LocalRenewal::Preserve);
    assert_eq!(local_renewal(true, future), LocalRenewal::SetDeadline(101));
    assert_eq!(local_renewal(true, equality), LocalRenewal::Revoke);
    assert_eq!(local_renewal(true, SampledDeadline { remaining_ns: -1, ..equality }), LocalRenewal::Revoke);
}

#[test]
fn observation_requires_exact_identity_and_room() {
    let received = OwnerIdentity {
        agent_id: "agent",
        instance_id: "manager",
        epoch: 8,
        protocol: 1,
    };
    let prior = OwnerIdentity {
        epoch: 7,
        ..received
    };
    assert!(admits_transport_observation(None, received, 1, 2));
    assert!(admits_transport_observation(Some(received), received, 1, 2));
    assert!(!admits_transport_observation(Some(prior), received, 1, 2));
    assert!(!admits_transport_observation(
        Some(received),
        received,
        2,
        2
    ));
    assert!(!admits_transport_observation(None, received, 2, 2));
    assert_eq!(transport_observation_result::<u8>(None), Ok(()));
    assert_eq!(transport_observation_result::<u8>(Some(Ok(()))), Ok(()));
    assert_eq!(transport_observation_result(Some(Err(13u8))), Err(13));
}

#[test]
fn acquisition_requires_exact_identity_and_nonzero_epoch() {
    let received = OwnerIdentity {
        agent_id: "agent-a",
        instance_id: "member-a",
        epoch: 1,
        protocol: 1,
    };
    assert!(acquisition_identity_matches(
        "agent-a", "member-a", 1, received
    ));
    assert!(!acquisition_identity_matches(
        "agent-b", "member-a", 1, received
    ));
    assert!(!acquisition_identity_matches(
        "agent-a", "member-b", 1, received
    ));
    assert!(!acquisition_identity_matches(
        "agent-a", "member-a", 2, received
    ));
    assert!(!acquisition_identity_matches(
        "agent-a",
        "member-a",
        1,
        OwnerIdentity {
            epoch: 0,
            ..received
        },
    ));
}

#[test]
fn renewal_gate_keeps_the_sampled_deadline_and_distinguishes_drain() {
    use OwnerRenewalGate::{Proceed, Refuse, Skip};
    use RenewalMemberState::{Draining, Serving, Unavailable};

    let deadline = Some(19);
    assert_eq!(owner_renewal_gate(Unavailable, deadline), Refuse);
    assert_eq!(
        owner_renewal_gate(Serving { obsolete: false }, deadline),
        Proceed(19)
    );
    assert_eq!(
        owner_renewal_gate::<u64>(Serving { obsolete: false }, None),
        Refuse
    );
    assert_eq!(
        owner_renewal_gate::<u64>(Serving { obsolete: true }, None),
        Skip
    );

    let scheduled = Draining {
        planned_legacy_stop: true,
        obsolete: false,
    };
    assert_eq!(owner_renewal_gate(scheduled, deadline), Skip);
    assert_eq!(owner_renewal_gate::<u64>(scheduled, None), Refuse);
    let settled = Draining {
        planned_legacy_stop: true,
        obsolete: true,
    };
    assert_eq!(owner_renewal_gate::<u64>(settled, None), Skip);
    let unscheduled = Draining {
        planned_legacy_stop: false,
        obsolete: true,
    };
    assert_eq!(owner_renewal_gate(unscheduled, deadline), Refuse);
}

#[test]
fn acquired_custody_keeps_the_retained_epoch_first() {
    use AcquiredCustody::{Continue, KeepRetained, RemoveSuperseded};

    assert!(!acquisition_is_newer(3, 3));
    assert!(!acquisition_is_newer(2, 3));
    assert!(acquisition_is_newer(4, 3));
    assert_eq!(acquired_custody(3, Some(3), Some(5)), KeepRetained);
    assert_eq!(acquired_custody(3, Some(4), None), KeepRetained);
    assert_eq!(acquired_custody(4, Some(3), Some(5)), RemoveSuperseded);
    assert_eq!(acquired_custody(4, None, Some(5)), RemoveSuperseded);
    assert_eq!(acquired_custody(5, Some(3), Some(5)), Continue);
    assert_eq!(acquired_custody(5, None, None), Continue);
}

#[test]
fn lease_span_is_strictly_positive() {
    assert!(lease_span_is_live(1));
    assert!(lease_span_is_live(1_000_000));
    assert!(lease_span_is_live(i128::MAX));
    assert!(!lease_span_is_live(0));
    assert!(!lease_span_is_live(i128::MIN));
    let largest = (u64::MAX, 999_999_999);
    assert_eq!(signed_duration_difference_ns(largest, (0, 0)), 18_446_744_073_709_551_615_999_999_999i128);
    assert_eq!(signed_duration_difference_ns((0, 0), largest), -18_446_744_073_709_551_615_999_999_999i128);
    assert_eq!(signed_duration_difference_ns((2, 1), (1, 2)), 999_999_999);
    assert_eq!(signed_duration_difference_ns(largest, largest), 0);

    let sample = tokio::time::Instant::now();
    let later = sample + std::time::Duration::from_nanos(1);
    use cma_operation_runner::agent_ownership::remaining_ns;
    assert_eq!(remaining_ns(later, sample), 1);
    assert_eq!(remaining_ns(sample, later), -1);
    assert_eq!(remaining_ns(sample, sample), 0);
}

#[test]
fn next_acquisition_publication_reports_the_first_refusal() {
    use AcquisitionPublication::*;
    use AcquisitionRefusal::*;

    let mut facts = AcquisitionPublicationObservations {
        allowed: true,
        owner_remaining_ns: None,
        member_remaining_ns: None,
        draining: None,
        failed: None,
        dependency_held: None,
        skipped_heartbeats: None,
    };
    let deadline = Some(19);
    assert_eq!(next_acquisition_publication(deadline, facts), SampleOwner(19));
    facts.owner_remaining_ns = Some(1);
    assert_eq!(next_acquisition_publication(deadline, facts), SampleMember);
    facts.member_remaining_ns = Some(1);
    assert_eq!(next_acquisition_publication(deadline, facts), SampleDraining);
    facts.draining = Some(false);
    assert_eq!(next_acquisition_publication(deadline, facts), SampleFailure);
    facts.failed = Some(false);
    assert_eq!(next_acquisition_publication(deadline, facts), SampleDependency);
    facts.dependency_held = Some(false);
    assert_eq!(next_acquisition_publication(deadline, facts), SampleHeartbeats);
    facts.skipped_heartbeats = Some(0);
    assert_eq!(next_acquisition_publication(deadline, facts), Publish(19));

    facts.skipped_heartbeats = Some(1);
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(HeartbeatSkipped));
    facts.dependency_held = Some(true);
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(DependencyHeld));
    facts.failed = Some(true);
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(CoordinatorFailed));
    facts.draining = Some(true);
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(Draining));
    facts.member_remaining_ns = Some(0);
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(MemberExpired));
    facts.owner_remaining_ns = Some(0);
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(OwnerExpired));
    facts.allowed = false;
    assert_eq!(next_acquisition_publication(deadline, facts), Refuse(PublicationDisabled));
    assert_eq!(
        next_acquisition_publication::<u64>(None, facts),
        Refuse(UnconfirmedDeadline)
    );
}

#[test]
fn acquisition_publication_reports_the_first_refusal() {
    use AcquisitionRefusal::*;

    let mut facts = AcquisitionPublicationFacts {
        allowed: true,
        member_remaining_ns: Some(1),
        serving: true,
        coordinator_healthy: true,
        dependency_ready: true,
        skipped_heartbeats: 0,
    };
    let mut deadline = Some(SampledDeadline { deadline: 19, remaining_ns: 1 });
    assert_eq!(acquisition_publication(deadline, facts), Ok(19));
    facts.skipped_heartbeats = 1;
    assert_eq!(
        acquisition_publication(deadline, facts),
        Err(HeartbeatSkipped)
    );
    facts.dependency_ready = false;
    assert_eq!(
        acquisition_publication(deadline, facts),
        Err(DependencyHeld)
    );
    facts.coordinator_healthy = false;
    assert_eq!(
        acquisition_publication(deadline, facts),
        Err(CoordinatorFailed)
    );
    facts.serving = false;
    assert_eq!(acquisition_publication(deadline, facts), Err(Draining));
    facts.member_remaining_ns = Some(0);
    assert_eq!(acquisition_publication(deadline, facts), Err(MemberExpired));
    deadline.as_mut().unwrap().remaining_ns = 0;
    assert_eq!(acquisition_publication(deadline, facts), Err(OwnerExpired));
    facts.allowed = false;
    assert_eq!(
        acquisition_publication(deadline, facts),
        Err(PublicationDisabled)
    );
    assert_eq!(
        acquisition_publication::<u64>(None, facts),
        Err(UnconfirmedDeadline)
    );
}

#[test]
fn successor_requires_valid_exact_newer_evidence() {
    use SuccessorObservation::{Invalid, Retain, Superseded};

    let owner = OwnerIdentity {
        agent_id: "agent-a",
        instance_id: "manager-new",
        epoch: 6,
        protocol: 1,
    };
    assert_eq!(successor_observation("agent-a", 6, 1, None), Retain);
    assert_eq!(
        successor_observation("agent-a", 7, 1, Some((owner, 1))),
        Retain
    );
    assert_eq!(
        successor_observation("agent-a", 6, 1, Some((owner, 1))),
        Retain
    );
    assert_eq!(
        successor_observation("agent-a", 5, 1, Some((owner, 1))),
        Superseded(6)
    );
    assert_eq!(
        successor_observation("agent-a", 7, 1, Some((owner, 0))),
        Invalid
    );
    for invalid in [
        OwnerIdentity {
            agent_id: "agent-b",
            ..owner
        },
        OwnerIdentity {
            instance_id: "",
            ..owner
        },
        OwnerIdentity { epoch: 0, ..owner },
        OwnerIdentity {
            protocol: 2,
            ..owner
        },
    ] {
        assert_eq!(
            successor_observation("agent-a", 7, 1, Some((invalid, 1))),
            Invalid
        );
    }
}

fn lifecycle_frame(lease: &cma_sandbox_domain::lease::ActiveOpLease) -> LifecycleClaimFrame<'_> {
    LifecycleClaimFrame {
        resource: LifecycleResource::Agent,
        resource_id: "agent",
        status: "starting",
        lease,
    }
}

fn executing_lifecycle() -> cma_sandbox_domain::lease::ActiveOpLease {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    lease.lease_until_ms = 6_000;
    lease.deadline_at_ms = 5_900;
    lease
}

#[test]
fn lifecycle_watch_requires_non_regressing_rollback() {
    use LifecycleWatchAction::{Refuse, Replace, Reuse};
    use cma_sandbox_domain::OpExecPhase;

    let executing = executing_lifecycle();
    let retained = lifecycle_frame(&executing);
    assert!(same_lifecycle_claim(retained, retained));
    assert_eq!(
        lifecycle_watch_action(retained, Some(retained), retained),
        Reuse
    );
    assert_eq!(lifecycle_watch_action(retained, None, retained), Refuse);

    let mut older = executing.clone();
    older.op_fence = 0;
    let older = lifecycle_frame(&older);
    assert_eq!(lifecycle_watch_action(retained, Some(older), older), Refuse);

    let mut newer = executing.clone();
    newer.op_fence = 2;
    newer.lease_until_ms -= 1;
    assert_eq!(
        lifecycle_watch_action(retained, None, lifecycle_frame(&newer)),
        Replace
    );

    let mut rollback = executing.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    let ready = lifecycle_frame(&rollback);
    assert_eq!(lifecycle_watch_action(retained, None, ready), Replace);
    let status_changed = LifecycleClaimFrame {
        status: "ready",
        ..ready
    };
    assert_eq!(
        lifecycle_watch_action(retained, None, status_changed),
        Refuse
    );
    rollback.lease_until_ms -= 1;
    assert_eq!(
        lifecycle_watch_action(retained, None, lifecycle_frame(&rollback)),
        Refuse
    );
    assert!(!same_lifecycle_claim(retained, lifecycle_frame(&rollback)));
}

#[test]
fn lifecycle_renewal_skips_only_fresh_observed_leases() {
    use cma_operation_runner::ownership::lifecycle_renewal_due;

    for (expiry, due) in [(4_000, true), (4_001, false), (6_500, false), (6_501, true)] {
        assert_eq!(
            lifecycle_renewal_due(Some(1_000), Some(3_000), expiry, 5_500),
            due
        );
    }
    assert!(lifecycle_renewal_due(None, Some(3_000), 5_000, 5_500));
    assert!(lifecycle_renewal_due(Some(1_000), None, 5_000, 5_500));
    assert!(lifecycle_renewal_due(
        Some(i64::MIN),
        Some(0),
        i64::MAX,
        5_500
    ));
    assert!(!lifecycle_renewal_due(
        Some(i64::MIN),
        Some(0),
        i64::MAX,
        i64::MAX
    ));
    assert!(lifecycle_renewal_due(
        Some(i64::MAX),
        Some(i64::MIN),
        i64::MIN,
        5_500
    ));
}

#[test]
fn lifecycle_confirmation_bounds_extensions_and_refuses_changed_claims() {
    use cma_sandbox_domain::OpExecPhase;

    let executing = executing_lifecycle();
    let submitted = lifecycle_frame(&executing);
    let mut renewed = executing.clone();
    renewed.lease_until_ms = 10_899;
    let confirmed = lifecycle_frame(&renewed);
    assert!(lifecycle_confirmation_valid(
        submitted, confirmed, false, 4_999
    ));
    assert!(!lifecycle_confirmation_valid(
        submitted, confirmed, true, 4_999
    ));
    for changed in [
        LifecycleClaimFrame {
            resource: LifecycleResource::Workspace,
            ..confirmed
        },
        LifecycleClaimFrame {
            resource_id: "another-agent",
            ..confirmed
        },
        LifecycleClaimFrame {
            status: "ready",
            ..confirmed
        },
    ] {
        assert!(!lifecycle_confirmation_valid(
            submitted, changed, false, 4_999
        ));
    }

    let mut different_origin = executing
        .reacquire_expired(executing.lease_until_ms)
        .unwrap();
    different_origin.op_fence = executing.op_fence;
    different_origin.lease_until_ms = renewed.lease_until_ms;
    assert_eq!(
        different_origin.originating_fence(),
        executing.originating_fence()
    );
    assert!(!lifecycle_confirmation_valid(
        submitted,
        lifecycle_frame(&different_origin),
        false,
        4_999
    ));

    renewed.lease_until_ms += 1;
    assert!(!lifecycle_confirmation_valid(
        submitted,
        lifecycle_frame(&renewed),
        false,
        4_999
    ));
    renewed.lease_until_ms = 5_999;
    assert!(!lifecycle_confirmation_valid(
        submitted,
        lifecycle_frame(&renewed),
        false,
        4_999
    ));
    renewed.lease_until_ms = 6_000;
    assert!(lifecycle_confirmation_valid(
        submitted,
        lifecycle_frame(&renewed),
        false,
        0
    ));

    let mut rolling_back = executing.clone();
    rolling_back.phase = OpExecPhase::FencingRollback;
    let mut rolled = rolling_back.clone();
    rolled.lease_until_ms = 10_999;
    assert!(lifecycle_confirmation_valid(
        lifecycle_frame(&rolling_back),
        lifecycle_frame(&rolled),
        false,
        4_999
    ));
    rolled.lease_until_ms += 1;
    assert!(!lifecycle_confirmation_valid(
        lifecycle_frame(&rolling_back),
        lifecycle_frame(&rolled),
        false,
        4_999
    ));

    let mut old_deadline = executing.clone();
    old_deadline.deadline_at_ms = i64::MIN;
    assert!(lifecycle_confirmation_valid(
        lifecycle_frame(&old_deadline),
        lifecycle_frame(&old_deadline),
        false,
        4_999
    ));
    let mut largest = executing.clone();
    largest.deadline_at_ms = i64::MAX - 2;
    largest.lease_until_ms = i64::MAX - 1;
    let mut largest_reply = largest.clone();
    largest_reply.lease_until_ms = i64::MAX;
    assert!(lifecycle_confirmation_valid(
        lifecycle_frame(&largest),
        lifecycle_frame(&largest_reply),
        false,
        4_999
    ));
}

#[test]
fn batch_readback_retries_only_partial_and_never_extends_authority() {
    use cma_operation_runner::ownership::{
        batch_readback_action,
        BatchReadbackAction::{Contain, Preserve, Retry},
        BatchReadbackEvidence::{Missing, OwnerLive, OwnerObsolete},
        BatchReadbackMode::{ConfirmUnacknowledgedWrite, ObserveOnly, RetryPartialBatch},
    };

    for mode in [ObserveOnly, ConfirmUnacknowledgedWrite, RetryPartialBatch] {
        assert_eq!(batch_readback_action::<u64>(mode, Missing), Contain);
        assert_eq!(batch_readback_action::<u64>(mode, OwnerObsolete), Preserve);
    }
    let covers = OwnerLive {
        deadline: 19_u64,
        remaining_ns: 10, observed_remaining_ns: 10,
    };
    let short = OwnerLive {
        deadline: 19_u64,
        remaining_ns: 10, observed_remaining_ns: 9,
    };
    assert_eq!(batch_readback_action(ObserveOnly, covers), Preserve);
    assert_eq!(batch_readback_action(ObserveOnly, short), Preserve);
    assert_eq!(
        batch_readback_action(ConfirmUnacknowledgedWrite, covers),
        Preserve
    );
    assert_eq!(
        batch_readback_action(ConfirmUnacknowledgedWrite, short),
        Contain
    );
    assert_eq!(batch_readback_action(RetryPartialBatch, covers), Retry(19));
    assert_eq!(batch_readback_action(RetryPartialBatch, short), Retry(19));
}

#[test]
fn missing_receiver_requires_local_drain_and_no_confirmation() {
    use cma_operation_runner::ownership::{
        missing_receiver_action,
        MissingReceiverAction::{KeepForRetry, RecordInvalid, ReportUnsettled},
    };

    assert_eq!(missing_receiver_action(true, NeverSent, true), KeepForRetry);
    assert_eq!(missing_receiver_action(true, ReceiverObserved, true), RecordInvalid);
    assert_eq!(missing_receiver_action(true, NeverSent, false), KeepForRetry);
    assert_eq!(missing_receiver_action(false, NeverSent, true), RecordInvalid);
    assert_eq!(missing_receiver_action(true, PossiblyDelivered, true), RecordInvalid);
    assert_eq!(missing_receiver_action(false, ReceiverObserved, true), RecordInvalid);
    assert_eq!(missing_receiver_action(false, NeverSent, false), ReportUnsettled);
    assert_eq!(missing_receiver_action(true, PossiblyDelivered, false), ReportUnsettled);
    assert_eq!(
        missing_receiver_action(false, ReceiverObserved, false),
        ReportUnsettled
    );
}

#[test]
fn receiver_registration_reserves_existing_custody_at_capacity() {
    use cma_operation_runner::ownership::{
        receiver_registration_action,
        ReceiverRegistration::{Insert, Preserve, Refuse, ReplaceUnsent},
    };

    assert_eq!(receiver_registration_action(None, 63, 64), Insert);
    assert_eq!(receiver_registration_action(None, 64, 64), Refuse);
    assert_eq!(receiver_registration_action(None, 65, 64), Refuse);
    assert_eq!(receiver_registration_action(None, 0, 0), Refuse);
    assert_eq!(receiver_registration_action(Some(PossiblyDelivered), 64, 64), Preserve);
    assert_eq!(receiver_registration_action(Some(ReceiverObserved), 64, 64), Preserve);
    assert_eq!(
        receiver_registration_action(Some(NeverSent), 64, 64),
        ReplaceUnsent
    );
}

#[test]
fn receiver_handshake_requires_exact_custody() {
    use cma_operation_runner::ownership::{
        receiver_handshake_action,
        ReceiverHandshake::{AcknowledgeConfirmation, BeginConfirmation, Observe},
        ReceiverHandshakeAction::{
            Ignore, RecordAcknowledgement, RecordObservation, RecordPossibleDelivery,
            RefuseConfirmation,
        },
    };

    assert_eq!(receiver_handshake_action(Observe(None)), Ignore);
    assert_eq!(receiver_handshake_action(Observe(Some(ReceiverObserved))), Ignore);
    assert_eq!(receiver_handshake_action(Observe(Some(PossiblyDelivered))), Ignore);
    assert_eq!(
        receiver_handshake_action(Observe(Some(NeverSent))),
        RecordObservation
    );
    for (current, registered, expected_send, expected_ack) in [
        (false, false, RefuseConfirmation, Ignore),
        (false, true, RefuseConfirmation, Ignore),
        (true, false, RefuseConfirmation, Ignore),
        (true, true, RecordPossibleDelivery, RecordAcknowledgement),
    ] {
        assert_eq!(
            receiver_handshake_action(BeginConfirmation {
                current,
                registered
            }),
            expected_send
        );
        assert_eq!(
            receiver_handshake_action(AcknowledgeConfirmation {
                current,
                registered
            }),
            expected_ack
        );
    }
}

#[test]
fn heartbeat_write_window_keeps_exact_retry_room() {
    use cma_operation_runner::ownership::{heartbeat_attempt_admission, HeartbeatAttemptAdmission::*};
    assert_eq!(heartbeat_attempt_admission(true, None), Refuse);
    assert_eq!(heartbeat_attempt_admission(true, Some(1)), Refuse);
    assert_eq!(heartbeat_attempt_admission(false, None), ReadSpan);
    assert_eq!(heartbeat_attempt_admission(false, Some(0)), Refuse);
    assert_eq!(heartbeat_attempt_admission(false, Some(-1)), Refuse);
    assert_eq!(heartbeat_attempt_admission(false, Some(1)), Live(1));
    use cma_operation_runner::ownership::{
        heartbeat_write_window,
        HeartbeatWriteWindow::{ShareLease, UseStoreBudget},
    };

    for (remaining, failures, expected) in [
        (1_000_000_000, 0, ShareLease { reserve_ns: 500_000_000 }),
        (999_999_999, 0, UseStoreBudget { latch_final: false }),
        (2_499_999_999, 0, ShareLease { reserve_ns: 1_000_000_000 }),
        (2_500_000_000, 0, UseStoreBudget { latch_final: false }),
        (2_499_999_999, 1, UseStoreBudget { latch_final: false }),
        (749_999_999, 0, UseStoreBudget { latch_final: true }),
        (750_000_000, 0, UseStoreBudget { latch_final: false }),
        (999_999_999, 1, UseStoreBudget { latch_final: true }),
        (1_000_000_000, 1, UseStoreBudget { latch_final: false }),
        (1_499_999_999, u32::MAX, UseStoreBudget { latch_final: true }),
        (1_500_000_000, u32::MAX, UseStoreBudget { latch_final: false }),
    ] {
        assert_eq!(heartbeat_write_window(remaining, failures, 2000, 500_000_000), expected);
    }
}

#[test]
fn heartbeat_episode_reuse_precedes_generation_exhaustion() {
    use cma_operation_runner::ownership::{
        heartbeat_episode_start,
        HeartbeatEpisodeStart::{Exhausted, Keep, Start},
    };

    assert_eq!(heartbeat_episode_start(false, 0), Start(1));
    assert_eq!(
        heartbeat_episode_start(false, u64::MAX - 1),
        Start(u64::MAX)
    );
    assert_eq!(heartbeat_episode_start(true, u64::MAX), Keep);
    assert_eq!(heartbeat_episode_start(false, u64::MAX), Exhausted);
}

#[test]
fn expiry_wins_over_authority_signals() {
    use cma_operation_runner::ownership::{
        authority_signal_action, AuthorityObservation as Observed, AuthoritySignal as Signal,
        AuthoritySignalAction as Action,
    };

    for signal in [
        Signal::Observe,
        Signal::Revoke("revoke"),
        Signal::CancelReceiver("cancel"),
    ] {
        assert_eq!(
            authority_signal_action(
                Observed::Live {
                    until: 51,
                    heartbeat_mark: Some(8),
                    remaining_ns: 0
                },
                signal
            ),
            Action::Expire {
                until: 51,
                heartbeat_mark: Some(8)
            }
        );
    }
    let live = Observed::Live {
        until: 51,
        heartbeat_mark: Some(8),
        remaining_ns: 1,
    };
    assert_eq!(
        authority_signal_action(live, Signal::<&str>::Observe),
        Action::Keep
    );
    assert_eq!(
        authority_signal_action(live, Signal::Revoke("revoke")),
        Action::Revoke("revoke")
    );
    assert_eq!(
        authority_signal_action(live, Signal::CancelReceiver("cancel")),
        Action::CancelReceiver {
            until: 51,
            reason: "cancel"
        }
    );
    assert_eq!(
        authority_signal_action(
            Observed::<u64, u64>::ReceiverCancelled,
            Signal::CancelReceiver("late")
        ),
        Action::AlreadyCancelled
    );
    assert_eq!(
        authority_signal_action(
            Observed::<u64, u64>::ReceiverCancelled,
            Signal::Revoke("late")
        ),
        Action::Keep
    );
    assert_eq!(
        authority_signal_action(Observed::<u64, u64>::Closed, Signal::CancelReceiver("late")),
        Action::Keep
    );
}

#[test]
fn authority_retirement_preserves_existing_custody() {
    use cma_operation_runner::ownership::{
        authority_retirement, AuthorityRetirement as Action, AuthorityRetirementState as State,
    };

    for (state, expected) in [
        (State::Live, Action::Start("requested")),
        (State::Expired, Action::Refuse),
        (State::Revoked, Action::Refuse),
        (State::Unpublished, Action::Continue),
        (State::ReceiverCancelled, Action::Continue),
        (State::Retiring, Action::Continue),
        (State::RetryExpired, Action::Continue),
    ] {
        assert_eq!(authority_retirement(state, "requested"), expected);
    }
}

#[test]
fn retry_expiry_requires_generation_and_deadline() {
    use cma_operation_runner::ownership::{retry_expiry_mark, RetryExpiryEvidence};

    let evidence = RetryExpiryEvidence { generation: 7, deadline_delta_ns: 0 };
    assert_eq!(retry_expiry_mark(7, Some(evidence)), Some(evidence));
    assert_eq!(retry_expiry_mark(8, Some(evidence)), None);
    assert_eq!(retry_expiry_mark(7, None), None);
    for deadline_delta_ns in [-1, 1] {
        let wrong = RetryExpiryEvidence { deadline_delta_ns, ..evidence };
        assert_eq!(retry_expiry_mark(7, Some(wrong)), None);
    }
}

#[test]
fn cleanup_replacement_needs_confirmed_inactive_custody() {
    use cma_operation_runner::ownership::{cleanup_replacement_clears, CleanupReplacement};
    let evidence = CleanupReplacement {
        prior_epoch: 5,
        observed_epoch: 5,
        confirmed: true,
        prior_binding: [0; 32],
        observed_binding: {
            let mut binding = [0; 32];
            binding[31] = 1;
            binding
        },
    };
    assert!(cleanup_replacement_clears(false, Some(evidence)));
    assert!(!cleanup_replacement_clears(true, Some(evidence)));
    assert!(!cleanup_replacement_clears(false, None));
    for invalid in [
        CleanupReplacement {
            confirmed: false,
            ..evidence
        },
        CleanupReplacement {
            observed_binding: evidence.prior_binding,
            ..evidence
        },
        CleanupReplacement {
            observed_epoch: 4,
            ..evidence
        },
    ] {
        assert!(!cleanup_replacement_clears(false, Some(invalid)));
    }
}

#[test]
fn cleanup_history_keeps_the_latest_epoch_and_original_binding() {
    use cma_operation_runner::ownership::{
        cleanup_history_action, CleanupHistory,
        CleanupHistoryAction::{Clear, Preserve, RecordFailure},
    };
    let prior = CleanupHistory {
        epoch: 5,
        binding: "prior",
    };
    assert_eq!(cleanup_history_action(true, None, 4, Some(prior)), Preserve);
    assert_eq!(cleanup_history_action(true, None, 5, Some(prior)), Clear);
    assert_eq!(cleanup_history_action(true, None::<&str>, 5, None), Clear);
    assert_eq!(
        cleanup_history_action(false, None, 6, Some(prior)),
        Preserve
    );
    assert_eq!(
        cleanup_history_action(false, Some("later"), 4, Some(prior)),
        RecordFailure(prior)
    );
    assert_eq!(
        cleanup_history_action(false, Some("later"), 6, Some(prior)),
        RecordFailure(CleanupHistory {
            epoch: 6,
            binding: "prior"
        })
    );
    assert_eq!(
        cleanup_history_action(false, Some("later"), 6, None),
        RecordFailure(CleanupHistory {
            epoch: 6,
            binding: "later"
        })
    );
}

#[test]
fn prompt_requires_each_applicable_lease_past_the_heartbeat() {
    use cma_operation_runner::ownership::prompt_admitted;
    let window = 3_000_000_000;
    assert!(prompt_admitted(3_000_000_001, Some(3_000_000_001), window));
    assert!(prompt_admitted(3_000_000_001, None, window));
    assert!(!prompt_admitted(3_000_000_001, Some(3_000_000_000), window));
    for member in [None, Some(3_000_000_000), Some(3_000_000_001)] {
        assert!(!prompt_admitted(3_000_000_000, member, window));
    }
}

#[test]
fn retirement_entry_replays_the_exact_receipt_before_slot_admission() {
    use cma_operation_runner::ownership::{
        retirement_entry,
        RetirementEntry::{Proceed, Refuse, Replay},
    };
    assert_eq!(
        retirement_entry(Some("original receipt"), false),
        Replay("original receipt")
    );
    assert_eq!(
        retirement_entry(Some("original receipt"), true),
        Replay("original receipt")
    );
    assert_eq!(retirement_entry(None::<&str>, true), Proceed);
    assert_eq!(retirement_entry(None::<&str>, false), Refuse);
}

#[test]
fn retirement_completion_keeps_pending_acquisitions() {
    use cma_operation_runner::ownership::{
        retirement_completion, RetirementCompletion,
        RetirementSlotAction::{ClearPacing, ClearPacingAndRemove, Preserve},
    };
    for (pending, slot) in [
        (None, Preserve),
        (Some(true), ClearPacing),
        (Some(false), ClearPacingAndRemove),
    ] {
        assert_eq!(
            retirement_completion("settled", pending),
            RetirementCompletion {
                slot,
                settlement: "settled"
            }
        );
    }
}

#[test]
fn heartbeat_wake_keeps_the_reserved_retry_window() {
    use cma_operation_runner::ownership::heartbeat_wake_interval_ns;
    for (remaining, expected) in [
        (0, 250_000_000),
        (1_000_000_000, 250_000_000),
        (1_500_000_000, 250_000_000),
        (1_500_000_001, 250_000_001),
        (3_600_000_000, 2_350_000_000),
        (15_000_000_000, 3_000_000_000),
        (u128::MAX, 3_000_000_000),
    ] {
        assert_eq!(
            heartbeat_wake_interval_ns(remaining, 1_250_000_000, 250_000_000, 3_000_000_000),
            expected
        );
    }
    assert_eq!(heartbeat_wake_interval_ns(0, u64::MAX, 8, 8), 8);
    assert_eq!(
        heartbeat_wake_interval_ns(u128::MAX, 0, 0, u64::MAX),
        u64::MAX
    );
}

#[test]
fn heartbeat_retry_spacing_backoff_saturates() {
    use cma_operation_runner::ownership::heartbeat_retry_spacing_ms;

    for (prior_failures, spacing_ms) in [(0, 250), (1, 500), (2, 1000), (u32::MAX, 1000)] {
        assert_eq!(heartbeat_retry_spacing_ms(prior_failures), spacing_ms);
    }
}

#[test]
fn heartbeat_transient_retry_respects_cutoff_and_latch() {
    use cma_operation_runner::ownership::{heartbeat_retry_wake_bound, HeartbeatWakeBound::*};
    assert_eq!(heartbeat_retry_wake_bound(1, 0), Now);
    assert_eq!(heartbeat_retry_wake_bound(-1, 1), Now);
    assert_eq!(heartbeat_retry_wake_bound(1, 1), Proposed);
    assert_eq!(heartbeat_retry_wake_bound(1, 2), Proposed);
    assert_eq!(heartbeat_retry_wake_bound(2, 1), FinalWindow);
    use cma_operation_runner::ownership::{
        heartbeat_transient_retry, HeartbeatRetryWake::*, HeartbeatTransientRetry,
    };

    let budget = 2_000_000_000;
    for (prior, latched, remaining, expected) in [
        (
            0,
            false,
            budget as u128,
            HeartbeatTransientRetry {
                failures: 1,
                spacing_ms: 250,
                wake: FromReport,
            },
        ),
        (
            0,
            false,
            (budget - 1) as u128,
            HeartbeatTransientRetry {
                failures: 1,
                spacing_ms: 250,
                wake: FromEpisodeStart,
            },
        ),
        (
            1,
            false,
            0,
            HeartbeatTransientRetry {
                failures: 2,
                spacing_ms: 500,
                wake: FromReport,
            },
        ),
        (
            u32::MAX,
            true,
            0,
            HeartbeatTransientRetry {
                failures: u32::MAX,
                spacing_ms: 1000,
                wake: ConfirmedExpiry,
            },
        ),
    ] {
        assert_eq!(
            heartbeat_transient_retry(prior, latched, remaining, budget),
            expected
        );
    }
}

#[test]
fn heartbeat_transient_witness_needs_a_failure() {
    use cma_operation_runner::ownership::heartbeat_transient_generation;

    assert_eq!(heartbeat_transient_generation(0, 7), None);
    assert_eq!(heartbeat_transient_generation(1, u64::MAX), Some(u64::MAX));
    assert_eq!(heartbeat_transient_generation(u32::MAX, 7), Some(7));
}

mod membership_receipt;

#[test]
fn membership_watch_counts_withdrawals_and_confirmations() {
    use cma_operation_runner::ownership::{
        membership_watch_plan, MembershipWatchPlan::*, MembershipWatchState::*,
    };

    let withdraw_none = Withdraw {
        generation_increment: 0,
    };
    let withdraw_one = Withdraw {
        generation_increment: 1,
    };
    let confirm_none = Confirm {
        generation_increment: 0,
    };
    let confirm_one = Confirm {
        generation_increment: 1,
    };
    let confirm_two = Confirm {
        generation_increment: 2,
    };
    for (previous, live, changed, expected) in [
        (Unavailable, false, false, withdraw_none),
        (Unavailable, false, true, withdraw_none),
        (Unavailable, true, false, confirm_one),
        (Unavailable, true, true, confirm_one),
        (Live, false, false, withdraw_one),
        (Live, false, true, withdraw_one),
        (Live, true, false, confirm_none),
        (Live, true, true, confirm_one),
        (Expired, false, false, withdraw_one),
        (Expired, false, true, withdraw_one),
        (Expired, true, false, confirm_two),
        (Expired, true, true, confirm_two),
    ] {
        assert_eq!(membership_watch_plan(previous, live, changed), expected);
    }
}

#[test]
fn reconciliation_owner_lifetime_requires_first_valid_foreign_evidence() {
    use cma_operation_runner::ownership::reconciliation_owner_lifetime;

    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "peer",
        epoch: 1,
        protocol: 1,
    };
    assert_eq!(
        reconciliation_owner_lifetime(true, owner, "local", 0),
        Some(0)
    );
    assert_eq!(
        reconciliation_owner_lifetime(true, owner, "local", u64::MAX),
        Some(u64::MAX)
    );
    assert_eq!(
        reconciliation_owner_lifetime(false, owner, "local", 10),
        None
    );
    assert_eq!(reconciliation_owner_lifetime(true, owner, "peer", 10), None);
    for invalid in [
        OwnerIdentity {
            protocol: 2,
            ..owner
        },
        OwnerIdentity { epoch: 0, ..owner },
        OwnerIdentity {
            instance_id: "",
            ..owner
        },
    ] {
        assert_eq!(
            reconciliation_owner_lifetime(true, invalid, "local", 10),
            None
        );
    }
}

#[test]
fn reconciliation_preference_uses_projected_store_time_and_current_capacity() {
    use cma_operation_runner::ownership::preferred_reconciliation_defer;
    use cma_sandbox_domain::ownership::{Member, OwnershipError, PROTOCOL_VERSION};

    let member = Member {
        instance_id: "peer".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "fixture".into(),
        expires_at_ms: 30,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 1,
    };
    assert!(preferred_reconciliation_defer(
        Ok(Some(&member)),
        "local",
        20,
        9
    ));
    assert!(!preferred_reconciliation_defer(
        Ok(Some(&member)),
        "local",
        20,
        10
    ));
    assert!(!preferred_reconciliation_defer(
        Ok(Some(&member)),
        "local",
        i64::MAX,
        1
    ));
    assert!(preferred_reconciliation_defer(
        Ok(Some(&member)),
        "local",
        i64::MIN,
        -1
    ));
    assert!(!preferred_reconciliation_defer(
        Ok(Some(&member)),
        "peer",
        20,
        9
    ));
    assert!(!preferred_reconciliation_defer(Ok(None), "local", 20, 9));
    assert!(!preferred_reconciliation_defer(
        Err(OwnershipError::Stale),
        "local",
        20,
        9
    ));
    let capped = Member {
        owned_agents: 1,
        ..member
    };
    assert!(!preferred_reconciliation_defer(
        Ok(Some(&capped)),
        "local",
        20,
        9
    ));
}

#[test]
fn lease_span_must_exceed_the_requested_minimum() {
    use cma_operation_runner::ownership::lease_span_exceeds_minimum;

    assert!(!lease_span_exceeds_minimum(199, 200));
    assert!(!lease_span_exceeds_minimum(200, 200));
    assert!(lease_span_exceeds_minimum(201, 200));
    assert!(!lease_span_exceeds_minimum(0, 0));
    assert!(lease_span_exceeds_minimum(u128::MAX, u128::MAX - 1));
}

#[test]
fn placement_grant_refresh_boundary() {
    use cma_operation_runner::ownership::{grant_placement_refresh, GrantPlacementRefresh::*};

    for (remaining, contained, episode, expected) in [
        (199, true, None, ReadPlacement),
        (199, true, Some(true), ReadPlacement),
        (199, true, Some(false), RenewMember),
        (200, true, Some(false), RenewMember),
        (201, true, Some(false), ReadPlacement),
        (200, false, None, RenewMember),
        (200, false, Some(true), RenewMember),
        (201, false, Some(false), ReadPlacement),
    ] {
        assert_eq!(
            grant_placement_refresh(remaining, 200, contained, episode),
            expected,
        );
    }
}

#[test]
fn heartbeat_receipt_uses_current_and_captured_deadlines() {
    use cma_operation_runner::ownership::heartbeat_receipt_is_current;

    assert!(heartbeat_receipt_is_current(1, 1));
    assert!(!heartbeat_receipt_is_current(2, 1));
    assert!(!heartbeat_receipt_is_current(1, 2));
    assert!(!heartbeat_receipt_is_current(0, 0));
    assert!(!heartbeat_receipt_is_current(-1, -1));
}
#[test]
fn serving_member_and_owner_lifetime_keep_first_match_and_strict_expiry() {
    use cma_operation_runner::ownership::{live_owner_lifetime, select_serving_member, OwnerIdentity};
    use cma_sandbox_domain::ownership::{Member, Membership, PROTOCOL_VERSION};

    let row = |expires_at_ms, draining| Member {
        instance_id: "member".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "local".into(),
        expires_at_ms,
        draining,
        owned_agents: 1,
        max_owned_agents: 1,
    };
    let membership = Membership {
        now_ms: 10,
        members: vec![row(10, false), row(90, true), row(12, false), row(20, false)],
    };
    assert_eq!(select_serving_member(&membership, "member"), Some(12));
    assert_eq!(select_serving_member(&membership, "other"), None);
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "member", epoch: 3, protocol: 1 };
    assert_eq!(live_owner_lifetime(owner, owner, 10, 12, 20), Some(2));
    assert_eq!(live_owner_lifetime(owner, owner, 10, 12, 11), Some(1));
    assert_eq!(live_owner_lifetime(owner, owner, 10, 12, 10), None);
    assert_eq!(live_owner_lifetime(owner, owner, i64::MIN, i64::MAX, i64::MAX), None);
    assert_eq!(
        live_owner_lifetime(owner, OwnerIdentity { epoch: 2, ..owner }, 10, 12, 20),
        None,
    );
}

#[test]
fn late_acquisition_readback_keeps_exact_owner_and_minimum_expiry() {
    use cma_operation_runner::ownership::{late_acquisition_readback_matches, OwnerIdentity};
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "peer",
        epoch: 7,
        protocol: 1,
    };
    let granted = (owner, 100);
    assert!(late_acquisition_readback_matches(granted, Some((owner, 100))));
    assert!(late_acquisition_readback_matches(granted, Some((owner, 101))));
    assert!(!late_acquisition_readback_matches(granted, Some((owner, 99))));
    assert!(!late_acquisition_readback_matches(granted, None));
    for other in [
        OwnerIdentity {
            agent_id: "other",
            ..owner
        },
        OwnerIdentity {
            instance_id: "other",
            ..owner
        },
        OwnerIdentity { epoch: 8, ..owner },
        OwnerIdentity { protocol: 2, ..owner },
    ] {
        assert!(!late_acquisition_readback_matches(granted, Some((other, 101))));
    }
}

#[test]
fn legacy_retirement_readbacks_keep_their_distinct_rules() {
    use cma_operation_runner::ownership::{
        legacy_cancelled_successor, legacy_unconfirmed_may_forget, OwnerIdentity,
    };
    assert_eq!(legacy_cancelled_successor(7, None), None);
    assert_eq!(legacy_cancelled_successor(7, Some(6)), None);
    assert_eq!(legacy_cancelled_successor(7, Some(7)), None);
    assert_eq!(legacy_cancelled_successor(7, Some(8)), Some(8));
    assert_eq!(legacy_cancelled_successor(u64::MAX, Some(u64::MAX)), None);
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "peer",
        epoch: 7,
        protocol: 1,
    };
    assert!(!legacy_unconfirmed_may_forget(owner, Some(owner)));
    assert!(legacy_unconfirmed_may_forget(owner, None));
    assert!(legacy_unconfirmed_may_forget(
        owner,
        Some(OwnerIdentity { epoch: 8, ..owner })
    ));
}

#[test]
fn acquisition_requires_both_captured_placement_ids() {
    use cma_operation_runner::ownership::{acquisition_placement_matches, AcquisitionPlacement};
    use cma_types::{AgentId, SandboxId};

    let agent = AgentId("agent".into());
    let sandbox = SandboxId("sandbox".into());
    let foreign_agent = AgentId("foreign-agent".into());
    let foreign_sandbox = SandboxId("foreign-sandbox".into());
    let requested = AcquisitionPlacement {
        agent: &agent,
        sandbox: &sandbox,
    };
    assert!(acquisition_placement_matches(requested, Some(requested)));
    assert!(!acquisition_placement_matches(requested, None));
    let wrong_agent = AcquisitionPlacement {
        agent: &foreign_agent,
        ..requested
    };
    assert!(!acquisition_placement_matches(requested, Some(wrong_agent)));
    let wrong_parent = AcquisitionPlacement {
        sandbox: &foreign_sandbox,
        ..requested
    };
    assert!(!acquisition_placement_matches(requested, Some(wrong_parent)));
}
