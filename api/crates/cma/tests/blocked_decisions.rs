//! Literal cases for the same policies the Agent Manager calls.

#[path = "../src/agent_access/approval_consent_policy.rs"]
mod approval_consent_policy;
#[path = "../src/store/agent_access_requests/consent_chain.rs"]
mod consent_chain;
#[path = "../src/store/outbox_debts/worker/custody_policy.rs"]
mod custody_policy;
#[path = "../src/store/outbox_debts/worker/expiry_policy.rs"]
mod expiry_policy;

use approval_consent_policy::observes_provider_consent;
use cma_kit_mongo::transactions::CommitResolution;
use consent_chain::{consent_row_allows, read_consent_chain, select_consent_leaf, ConsentRowCheck};
use custody_policy::{
    custody_abort, custody_commit, custody_readback, custody_stage, AbortStep, CommitStep,
    StageFailure, StageStep,
};
use expiry_policy::{
    count_expiry_settlement, expiry_receipt_allows, expiry_stage_allows, reset_expiry_cursor,
    scan_expiry_page, ExpiryReceiptCheck, ExpiryStageCheck,
};
use layer2_core::{resource_access::CredentialSource, OutboxStatus};

#[test]
fn approval_consent_keeps_credential_sources_distinct() {
    assert!(observes_provider_consent(CredentialSource::Independent {
        expires_at: Some(5_u64),
    }));
    assert!(observes_provider_consent(
        CredentialSource::<u64>::Independent { expires_at: None }
    ));
    for source in [
        CredentialSource::Retained,
        CredentialSource::Delegated {
            grant_digest: [0; 32],
        },
        CredentialSource::Binding,
        CredentialSource::IdentityProxy {
            grant_digest: [0; 32],
        },
        CredentialSource::RequestBoundRead { expires_at: 5_u64 },
    ] {
        assert!(!observes_provider_consent(source));
    }
}

#[test]
fn consent_history_is_one_exact_chain() {
    assert!(!read_consent_chain(0));
    assert!(read_consent_chain(1));
    assert_eq!(select_consent_leaf(&[]), Ok(None));
    assert_eq!(select_consent_leaf(&[Some(2), None, Some(1)]), Ok(Some(0)));
    assert_eq!(select_consent_leaf(&[None, Some(0), Some(1)]), Ok(Some(2)));
    for invalid in [
        &[None, Some(2), Some(1)][..],
        &[Some(1), Some(0)],
        &[Some(1)],
        &[None, Some(0), Some(0)],
        &[None, None],
    ] {
        assert_eq!(select_consent_leaf(invalid), Err(()));
    }
    assert!(!consent_row_allows(ConsentRowCheck::Custody {
        same_owner: false,
        same_sandbox: true,
    }));
    assert!(consent_row_allows(ConsentRowCheck::Scope {
        same_services: true,
        stored_floor: Some(7),
        current_floor: 7,
    }));
    assert!(!consent_row_allows(ConsentRowCheck::Scope {
        same_services: true,
        stored_floor: Some(8),
        current_floor: 7,
    }));
    assert!(!consent_row_allows(ConsentRowCheck::Links {
        repeated_parent: true,
        duplicate_id: false,
    }));
    assert!(!consent_row_allows(ConsentRowCheck::Links {
        repeated_parent: false,
        duplicate_id: true,
    }));
}

#[test]
fn custody_attempt_keeps_error_and_readback_disposition() {
    assert!(matches!(custody_stage::<u8>(Ok(true)), StageStep::Commit));
    assert!(matches!(
        custody_stage::<u8>(Ok(false)),
        StageStep::Abort(None)
    ));
    assert!(matches!(
        custody_stage(Err(19_u8)),
        StageStep::Abort(Some(19))
    ));
    assert!(matches!(
        custody_abort::<u8>(None, true),
        AbortStep::Superseded
    ));
    assert!(matches!(
        custody_abort::<u8>(Some(StageFailure::Superseded), true),
        AbortStep::Superseded
    ));
    assert!(matches!(
        custody_abort(Some(StageFailure::Retryable(19_u8)), true),
        AbortStep::Retry
    ));
    assert!(matches!(
        custody_abort(Some(StageFailure::Retryable(19_u8)), false),
        AbortStep::Failed(19)
    ));
    assert!(matches!(
        custody_abort(Some(StageFailure::Failed(23_u8)), true),
        AbortStep::Failed(23)
    ));
    assert!(matches!(
        custody_commit::<u8>(CommitResolution::Committed, false),
        CommitStep::Applied
    ));
    assert!(matches!(
        custody_commit(CommitResolution::Retry(7_u8), true),
        CommitStep::Retry
    ));
    assert!(matches!(
        custody_commit(CommitResolution::Retry(7_u8), false),
        CommitStep::Failed(7)
    ));
    assert!(matches!(
        custody_commit(CommitResolution::Unknown(9_u8), true),
        CommitStep::Readback(9)
    ));
    assert!(matches!(
        custody_commit(CommitResolution::Failed(5_u8), true),
        CommitStep::Failed(5)
    ));
    assert_eq!(custody_readback(true, 9_u8), Ok(()));
    assert_eq!(custody_readback(false, 9_u8), Err(9));
}

#[test]
fn expiry_scan_respects_page_and_settlement_boundaries() {
    assert!(scan_expiry_page(1, 1));
    assert!(!scan_expiry_page(0, 1));
    assert!(!scan_expiry_page(1, 0));
    assert!(reset_expiry_cursor(2, 3));
    assert!(!reset_expiry_cursor(3, 3));
    assert!(count_expiry_settlement(Some(OutboxStatus::Settled)));
    assert!(!count_expiry_settlement(None));
    for status in [
        OutboxStatus::GuardPending,
        OutboxStatus::Pending,
        OutboxStatus::DeadLetter,
    ] {
        assert!(!count_expiry_settlement(Some(status)));
    }
    assert!(expiry_stage_allows(ExpiryStageCheck::CurrentShard(true)));
    assert!(!expiry_stage_allows(ExpiryStageCheck::CurrentShard(false)));
    assert!(!expiry_stage_allows(ExpiryStageCheck::ExactWrite(0)));
    assert!(expiry_stage_allows(ExpiryStageCheck::ExactWrite(1)));
    assert!(!expiry_stage_allows(ExpiryStageCheck::ExactWrite(2)));
}

#[test]
fn expiry_receipt_refuses_wrong_debt_and_custody() {
    assert!(expiry_receipt_allows(ExpiryReceiptCheck::Debt {
        credential: true,
        parked: true,
    }));
    assert!(!expiry_receipt_allows(ExpiryReceiptCheck::Debt {
        credential: false,
        parked: true,
    }));
    assert!(!expiry_receipt_allows(ExpiryReceiptCheck::Debt {
        credential: true,
        parked: false,
    }));
    for (fields, reauthorization, time_present, expected) in [
        (2, true, true, true),
        (3, true, true, false),
        (2, false, true, false),
        (2, true, false, false),
    ] {
        assert_eq!(
            expiry_receipt_allows(ExpiryReceiptCheck::Hold {
                fields,
                reauthorization,
                time_present,
            }),
            expected
        );
    }
    assert!(expiry_receipt_allows(ExpiryReceiptCheck::SealedParent(
        true
    )));
    assert!(!expiry_receipt_allows(ExpiryReceiptCheck::SealedParent(
        false
    )));
    assert!(expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(None)));
    assert!(expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(
        Some(true)
    )));
    assert!(!expiry_receipt_allows(ExpiryReceiptCheck::LinkedGuard(
        Some(false)
    )));
}
