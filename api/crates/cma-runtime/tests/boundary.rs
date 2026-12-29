use cma_runtime::decisions::{
    admit_owner, begin_ledger_entry, credential_action, credential_request, restart_delay,
    restart_failure_expired, restart_healthy, revoke_owner, safe_component, stale_fence,
    CredentialAction, CredentialRefusal, LedgerBegin, Phase, RetryDelay, Revocation,
};

#[test]
fn owner_admission_contract() {
    assert!(admit_owner(None, 1, false, false));
    assert!(!admit_owner(Some(7), 6, true, false));
    assert!(!admit_owner(Some(7), 7, false, false));
    assert!(!admit_owner(Some(7), 7, true, true));
    assert!(admit_owner(Some(7), 7, true, false));
    assert!(admit_owner(Some(7), 8, false, true));
}

#[test]
fn owner_revocation_contract() {
    assert_eq!(revoke_owner(None, 7, false), Revocation::Record);
    assert_eq!(revoke_owner(Some(7), 6, false), Revocation::IgnoreObsolete);
    assert_eq!(
        revoke_owner(Some(7), 7, false),
        Revocation::RefuseConflictingOwner
    );
    assert_eq!(revoke_owner(Some(7), 7, true), Revocation::Record);
    assert_eq!(revoke_owner(Some(7), 8, false), Revocation::Record);
}

#[test]
fn fence_refusal_contract() {
    assert_eq!(stale_fence(7, 8), Some(8));
    assert_eq!(stale_fence(8, 8), None);
    assert_eq!(stale_fence(9, 8), None);
    assert_eq!(stale_fence(u64::MAX - 1, u64::MAX), Some(u64::MAX));
    assert_eq!(stale_fence(0, 0), None);
}

#[test]
fn ledger_begin_contract() {
    assert_eq!(begin_ledger_entry(0, false), LedgerBegin::Start);
    assert_eq!(begin_ledger_entry(1, false), LedgerBegin::Resume);
    for state in [2, 3, 4] {
        assert_eq!(begin_ledger_entry(state, true), LedgerBegin::Replay);
        assert_eq!(begin_ledger_entry(state, false), LedgerBegin::Invalid);
    }
    for (state, outcome) in [(-1, false), (0, true), (1, true), (5, true)] {
        assert_eq!(begin_ledger_entry(state, outcome), LedgerBegin::Invalid);
    }
}

#[test]
fn restart_window_contract() {
    assert!(!restart_failure_expired(599));
    assert!(restart_failure_expired(600));
    assert!(!restart_healthy(59));
    assert!(restart_healthy(60));
}

#[test]
fn restart_delay_contract() {
    assert_eq!(restart_delay(5, 1, true), None);
    assert_eq!(restart_delay(usize::MAX, 16, false), None);
    assert_eq!(
        restart_delay(4, 16, true),
        Some(RetryDelay {
            wait_seconds: 1,
            next_seconds: 2,
        })
    );
    assert_eq!(
        restart_delay(4, 16, false),
        Some(RetryDelay {
            wait_seconds: 16,
            next_seconds: 16,
        })
    );
}

#[test]
fn path_component_contract() {
    assert!(safe_component(b"Aa0.-_"));
    assert!(safe_component(&[b'x'; 64]));
    assert!(!safe_component(&[b'x'; 65]));
    for invalid in [
        b"".as_slice(),
        b".a",
        b"a/b",
        b"a\\b",
        b"a\0b",
        "é".as_bytes(),
    ] {
        assert!(!safe_component(invalid), "{invalid:?}");
    }
}

#[test]
fn credential_request_contract() {
    for length in [0, 257] {
        assert_eq!(
            credential_request(length, true, false),
            Err(CredentialRefusal::InvalidOperation)
        );
    }
    assert_eq!(
        credential_request(256, true, false),
        Err(CredentialRefusal::GithubRouteUnavailable)
    );
    assert_eq!(credential_request(256, false, false), Ok(()));
    assert_eq!(credential_request(1, true, true), Ok(()));
}

#[test]
fn credential_phase_contract() {
    assert_eq!(
        credential_action(Phase::Provisioned),
        Err(CredentialRefusal::InstallationPending)
    );
    assert_eq!(
        credential_action(Phase::Installed),
        Ok(CredentialAction::Activate)
    );
    assert_eq!(
        credential_action(Phase::Credentialed),
        Ok(CredentialAction::Replace)
    );
}
