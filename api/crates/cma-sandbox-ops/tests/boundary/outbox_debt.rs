use cma_sandbox_ops::outbox_debt_rules::*;

#[test]
fn outbox_claim_revision_rule() {
    assert_eq!(outbox_claim_revision(Some(0)), None);
    assert_eq!(outbox_claim_revision(Some(-1)), None);
    assert_eq!(outbox_claim_revision(Some(1)), Some(1));
}

#[test]
fn outbox_claim_metadata_rule() {
    assert!(outbox_claim_metadata(
        ClaimShape::Missing,
        false,
        false,
        false,
        false,
        false
    ));
    assert!(outbox_claim_metadata(
        ClaimShape::Document,
        true,
        true,
        true,
        true,
        true
    ));
    assert!(!outbox_claim_metadata(
        ClaimShape::Document,
        true,
        true,
        true,
        true,
        false
    ));
    assert!(!outbox_claim_metadata(
        ClaimShape::Malformed,
        true,
        true,
        true,
        true,
        true
    ));
}

#[test]
fn outbox_counter_exhaustion_rule() {
    let limit = i64::MAX as u64;
    assert!(outbox_counter_exhaustion(0, Some(limit)));
    assert!(outbox_counter_exhaustion(limit, None));
    assert!(!outbox_counter_exhaustion(limit - 1, Some(limit - 1)));
}

#[test]
fn outbox_mint_anchor_rule() {
    assert_eq!(outbox_mint_anchor(None, None), None);
    assert_eq!(outbox_mint_anchor(Some(-10), None), Some(-10));
    assert_eq!(outbox_mint_anchor(Some(10), Some(20)), Some(20));
}

#[test]
fn credential_custody_action_rule() {
    assert_eq!(
        credential_custody_action(false, false, false),
        CustodyAction::Ordinary
    );
    assert_eq!(
        credential_custody_action(true, false, false),
        CustodyAction::Superseded
    );
    assert_eq!(
        credential_custody_action(false, true, true),
        CustodyAction::Fence
    );
}

#[test]
fn refill_guard_rule() {
    assert!(refill_guard(true, true, true, true));
    assert!(!refill_guard(true, true, false, true));
    assert!(!refill_guard(true, true, true, false));
}

#[test]
fn historical_credential_evidence_rule() {
    assert!(historical_credential_evidence(false, 0, true));
    assert!(historical_credential_evidence(false, 1, false));
    assert!(!historical_credential_evidence(false, 0, false));
}

#[test]
fn linked_guard_scope_rule() {
    assert!(linked_guard_scope(true, true, true, 7, 8));
    assert!(!linked_guard_scope(true, true, true, 7, 7));
    assert!(!linked_guard_scope(true, false, true, 7, 8));
}

#[test]
fn outbox_debt_phase_rule() {
    let pool = DebtPhaseEvidence {
        phase: DebtPhase::Settled,
        resolution: Resolution::Missing,
        class: DebtClass::PoolCleanup,
        sandbox_origin: true,
        source: false,
        reservation: false,
        successor: false,
        settlement: true,
    };
    assert_eq!(outbox_debt_phase(pool), Ok(()));
    assert_eq!(
        outbox_debt_phase(DebtPhaseEvidence {
            settlement: false,
            ..pool
        }),
        Err(PhaseRefusal::Resolution)
    );
    assert_eq!(
        outbox_debt_phase(DebtPhaseEvidence {
            phase: DebtPhase::Pending,
            ..pool
        }),
        Err(PhaseRefusal::SettlementOutsideTerminal)
    );

    let mint = DebtPhaseEvidence {
        class: DebtClass::MintGuard,
        resolution: Resolution::Transferred,
        reservation: true,
        settlement: false,
        ..pool
    };
    assert_eq!(outbox_debt_phase(mint), Ok(()));
    assert_eq!(
        outbox_debt_phase(DebtPhaseEvidence {
            successor: true,
            ..mint
        }),
        Err(PhaseRefusal::Resolution)
    );
    assert_eq!(
        outbox_debt_phase(DebtPhaseEvidence {
            resolution: Resolution::NeverReserved,
            reservation: false,
            ..mint
        }),
        Ok(())
    );
}
