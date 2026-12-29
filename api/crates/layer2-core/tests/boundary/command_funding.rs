use layer2_core::sandbox::model_credit::funding_phase::*;

#[test]
fn exact_identity_wins_before_dispatch_phase() {
    assert!(matches!(
        dispatch_readback(true, false, &PhaseState::InFlight),
        DispatchReadback::CheckpointChanged
    ));
    assert!(matches!(
        dispatch_readback(true, true, &PhaseState::InFlight),
        DispatchReadback::ReconciliationRequired
    ));
    assert!(matches!(
        dispatch_readback(true, true, &PhaseState::Reserved),
        DispatchReadback::Current
    ));
}

#[test]
fn a_failed_dispatch_releases_only_the_exact_reserved_hold() {
    assert!(matches!(
        failed_dispatch_plan(false, &PhaseState::Reserved, 63),
        FailedDispatchPlan::CheckpointChanged
    ));
    assert!(matches!(
        failed_dispatch_plan(true, &PhaseState::Reserved, 63),
        FailedDispatchPlan::SettleReservedAsNotStarted
    ));
    assert!(matches!(
        failed_dispatch_plan(true, &PhaseState::InFlight, 63),
        FailedDispatchPlan::ReconciliationRequired
    ));
    assert!(matches!(
        failed_dispatch_plan(
            true,
            &PhaseState::Settled(Effect::Finished { spent: 63 }),
            63
        ),
        FailedDispatchPlan::ReturnSettled(Effect::Finished { spent: 63 })
    ));
    assert!(matches!(
        failed_dispatch_plan(
            true,
            &PhaseState::Settled(Effect::Finished { spent: 64 }),
            63
        ),
        FailedDispatchPlan::ReconciliationRequired
    ));
}

#[test]
fn reconciling_a_terminal_command_releases_only_an_unstarted_hold() {
    assert!(matches!(
        funding_reconciliation(false, true, &PhaseState::Reserved),
        FundingReconciliation::CheckpointChanged
    ));
    assert!(matches!(
        funding_reconciliation(true, false, &PhaseState::Reserved),
        FundingReconciliation::Retain
    ));
    assert!(matches!(
        funding_reconciliation(true, true, &PhaseState::Reserved),
        FundingReconciliation::SettleReservedAsNotStarted
    ));
    assert!(matches!(
        funding_reconciliation(true, true, &PhaseState::InFlight),
        FundingReconciliation::ObserveGateway
    ));
    assert!(matches!(
        funding_reconciliation(true, true, &PhaseState::Settled(Effect::NotStarted)),
        FundingReconciliation::Retain
    ));
}

#[test]
fn a_funding_transition_requires_the_exact_new_checkpoint() {
    let charged = PhaseState::Settled(Effect::Finished { spent: 63 });
    let wrong_charge = PhaseState::Settled(Effect::Finished { spent: 64 });
    assert!(checkpoint_advanced(true, 9, 10, &charged, &charged));
    assert!(!checkpoint_advanced(true, 9, 9, &charged, &charged));
    assert!(!checkpoint_advanced(false, 9, 10, &charged, &charged));
    assert!(!checkpoint_advanced(
        true,
        9,
        10,
        &charged,
        &PhaseState::InFlight
    ));
    assert!(!checkpoint_advanced(true, 9, 10, &charged, &wrong_charge));
}

#[test]
fn funding_claim_and_dispatch_require_exact_authority() {
    assert_eq!(
        funding_claim_route(true, true, false),
        FundingClaimRoute::FundingUnavailable
    );
    assert_eq!(
        funding_claim_route(true, true, true),
        FundingClaimRoute::RequireFundedMessage
    );
    assert_eq!(
        funding_claim_route(false, true, false),
        FundingClaimRoute::NoFundingNeeded
    );
    assert_eq!(
        funding_claim_route(true, false, false),
        FundingClaimRoute::NoFundingNeeded
    );

    let expected = || FundingDispatchTarget {
        runtime_generation: 3,
        operation_sequence: 7,
    };
    assert!(current_funded_dispatch(
        expected(),
        Some(3),
        Some((7, true))
    ));
    assert!(!current_funded_dispatch(
        expected(),
        Some(4),
        Some((7, true))
    ));
    assert!(!current_funded_dispatch(
        expected(),
        Some(3),
        Some((8, true))
    ));
    assert!(!current_funded_dispatch(
        expected(),
        Some(3),
        Some((7, false))
    ));
    assert!(!current_funded_dispatch(expected(), Some(3), None));
    assert!(!current_funded_dispatch(expected(), None, Some((7, true))));
}
