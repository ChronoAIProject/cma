use cma_runtime::decisions::{
    admit_owner, begin_ledger_entry, credential_plan, credential_request, restart_delay,
    restart_failure_expired, restart_healthy, revoke_owner, safe_component, stale_fence,
    CredentialRefusal, CredentialStep, LedgerBegin, Phase, RetryDelay, Revocation,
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
        credential_plan(Phase::Provisioned),
        Err(CredentialRefusal::InstallationPending)
    );
    assert_eq!(
        credential_plan(Phase::Installed),
        Ok([
            Some(CredentialStep::BindProxies),
            Some(CredentialStep::Deliver),
            Some(CredentialStep::StartProxies),
            Some(CredentialStep::MarkCredentialed),
        ])
    );
    assert_eq!(
        credential_plan(Phase::Credentialed),
        Ok([Some(CredentialStep::Deliver), None, None, None])
    );
}

#[test]
fn session_supersession_contract() {
    use cma_runtime::decisions::supersedes_session;

    assert!(!supersedes_session(None, None, false, false));
    assert!(supersedes_session(Some(8), None, false, false));
    assert!(!supersedes_session(Some(8), Some(9), false, true));
    assert!(!supersedes_session(Some(8), Some(8), true, false));
    assert!(supersedes_session(Some(8), Some(8), true, true));
    assert!(supersedes_session(Some(8), Some(8), false, false));
    assert!(supersedes_session(Some(9), Some(8), false, false));
}

#[test]
fn announcement_contract() {
    use cma_runtime::decisions::advance_announcement;

    assert!(advance_announcement(None, 8, false, false, false));
    assert!(!advance_announcement(Some(8), 7, false, false, true));
    assert!(!advance_announcement(Some(8), 8, true, false, false));
    assert!(!advance_announcement(Some(8), 8, false, false, true));
    assert!(!advance_announcement(Some(8), 8, true, true, true));
    assert!(advance_announcement(Some(8), 8, true, false, true));
    assert!(advance_announcement(Some(8), 9, false, true, false));
}

#[test]
fn origin_fence_contract() {
    use cma_runtime::decisions::valid_origin_fence;

    assert!(!valid_origin_fence(0, 0));
    assert!(!valid_origin_fence(0, 7));
    assert!(valid_origin_fence(1, 7));
    assert!(valid_origin_fence(7, 7));
    assert!(!valid_origin_fence(8, 7));
    assert!(valid_origin_fence(u64::MAX, u64::MAX));
}

#[test]
fn relative_path_contract() {
    use cma_runtime::decisions::relative_path_bytes;

    assert!(relative_path_bytes("one/é".as_bytes()));
    assert!(relative_path_bytes(&[b'a'; 1024]));
    assert!(!relative_path_bytes(&[b'a'; 1025]));
    assert!(!relative_path_bytes(b""));
    assert!(!relative_path_bytes(&[b'a', 0, b'b']));
    assert!(!relative_path_bytes(&[b'a', 92, b'b']));
}

#[test]
fn recover_install_phase_contract() {
    use cma_runtime::decisions::recover_install_phase;

    assert_eq!(recover_install_phase(true, true), Some(Phase::Installed));
    assert_eq!(recover_install_phase(true, false), None);
    assert_eq!(recover_install_phase(false, true), Some(Phase::Provisioned));
    assert_eq!(
        recover_install_phase(false, false),
        Some(Phase::Provisioned)
    );
}

#[test]
fn reconcile_install_phase_contract() {
    use cma_runtime::decisions::reconcile_install_phase;

    assert_eq!(
        reconcile_install_phase(Phase::Installed, Phase::Credentialed),
        Some(Phase::Credentialed)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Installed, Phase::Installed),
        Some(Phase::Installed)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Installed, Phase::Provisioned),
        Some(Phase::Installed)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Provisioned, Phase::Provisioned),
        Some(Phase::Provisioned)
    );
    assert_eq!(
        reconcile_install_phase(Phase::Provisioned, Phase::Installed),
        None
    );
    assert_eq!(
        reconcile_install_phase(Phase::Provisioned, Phase::Credentialed),
        None
    );
    assert_eq!(
        reconcile_install_phase(Phase::Credentialed, Phase::Credentialed),
        None
    );
}

#[test]
fn archive_slot_contract() {
    use cma_runtime::decisions::archive_slot;

    assert!(archive_slot(b"Aa9_-"));
    assert!(archive_slot(&[b'x'; 65]));
    assert!(!archive_slot(b""));
    assert!(!archive_slot(b"agent.name"));
    assert!(!archive_slot(b"agent/another"));
    assert!(!archive_slot("é".as_bytes()));
}
