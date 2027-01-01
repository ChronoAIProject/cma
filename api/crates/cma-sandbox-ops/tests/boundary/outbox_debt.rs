use cma_sandbox_ops::outbox_claim_metadata::{
    outbox_identity_text_valid, stored_attempts, stored_claim_metadata, ClaimMetadata,
    StoredAttemptsError, StoredClaim, StoredField,
};
use cma_sandbox_ops::outbox_debt_rules::*;

#[test]
fn stored_claim_metadata_accepts_only_the_original_qualified_evidence() {
    use StoredField::{Invalid, Missing, Value};

    let claim = |member, expires_at_ms, invalid_metadata| StoredClaim::Document {
        member,
        expires_at_ms,
        invalid_metadata,
    };
    for (revision, stored, expected) in [
        (Missing, StoredClaim::Missing, (None, true)),
        (Invalid, StoredClaim::Missing, (None, false)),
        (Value(0), StoredClaim::Missing, (None, false)),
        (
            Value(i64::MAX),
            StoredClaim::Missing,
            (Some(i64::MAX as u64), true),
        ),
        (Value(15), StoredClaim::Malformed, (Some(15), false)),
        (
            Missing,
            claim(Some("member"), Some(0), Missing),
            (None, false),
        ),
        (
            Value(15),
            claim(Some("member"), Some(-1), Missing),
            (Some(15), true),
        ),
        (
            Value(15),
            claim(Some(" member "), Some(0), Value(false)),
            (Some(15), true),
        ),
        (Value(15), claim(None, Some(0), Missing), (Some(15), false)),
        (
            Value(15),
            claim(Some("\u{a0}"), Some(0), Missing),
            (Some(15), false),
        ),
        (
            Value(15),
            claim(Some("member"), None, Missing),
            (Some(15), false),
        ),
        (
            Value(15),
            claim(Some("member"), Some(0), Value(true)),
            (Some(15), false),
        ),
        (
            Value(15),
            claim(Some("member"), Some(0), Invalid),
            (Some(15), false),
        ),
    ] {
        assert_eq!(
            stored_claim_metadata(revision, stored),
            ClaimMetadata {
                revision: expected.0,
                valid: expected.1,
            }
        );
    }
}

#[test]
fn stored_claim_identity_requires_nonblank_control_free_text() {
    assert!(!outbox_identity_text_valid(""));
    assert!(!outbox_identity_text_valid("\u{a0}\u{2003}"));
    assert!(!outbox_identity_text_valid("a\0b"));
    assert!(!outbox_identity_text_valid("a\u{85}b"));
    assert!(outbox_identity_text_valid(" member "));
    assert!(outbox_identity_text_valid("界\u{a0}"));
    assert!(outbox_identity_text_valid(&"a".repeat(8193)));
}

#[test]
fn stored_claim_attempt_count_preserves_integer_failure_categories() {
    assert_eq!(
        stored_attempts(StoredField::Missing),
        Err(StoredAttemptsError::IntegerRequired)
    );
    assert_eq!(
        stored_attempts(StoredField::Invalid),
        Err(StoredAttemptsError::IntegerRequired)
    );
    assert_eq!(
        stored_attempts(StoredField::Value(-1)),
        Err(StoredAttemptsError::Negative)
    );
    assert_eq!(stored_attempts(StoredField::Value(0)), Ok(0));
    assert_eq!(
        stored_attempts(StoredField::Value(i64::MAX)),
        Ok(i64::MAX as u64)
    );
}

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
