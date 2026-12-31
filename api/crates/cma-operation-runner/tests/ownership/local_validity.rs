use cma_operation_runner::{
    agent_ownership::{
        heartbeat_retry::RetryState, validity_is_receiver_cancelled, validity_is_unpublished,
        validity_observe_at_span, Slot, Validity,
    },
    ownership::{
        complete_local_work, local_work_admission, local_work_release, retry_evidence_action,
        AuthorityRetirementState, AuthoritySignal, AuthoritySignalAction, LocalWorkAdmission,
        RetryEvidenceAction,
    },
};
use cma_sandbox_domain::ownership::OwnershipError;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

#[test]
fn local_validity_observations_preserve_exact_state() {
    let live = Validity::Live {
        until: 17u8,
        heartbeat_mark: None,
    };
    let expired = Validity::Expired {
        previous_until: 17u8,
        mark: None,
    };
    let cancelled = Validity::ReceiverCancelled {
        previous_until: 17u8,
        source: "fixture receiver",
    };
    let unpublished = Validity::<u8>::Unpublished;
    let revoked = Validity::<u8>::Revoked("fixture receiver");
    assert_eq!(validity_observe_at_span(live, 1), (live, false));
    assert_eq!(validity_observe_at_span(live, 0), (expired, true));
    assert_eq!(validity_observe_at_span(live, -1), (expired, true));
    for state in [expired, cancelled, unpublished, revoked] {
        assert_eq!(validity_observe_at_span(state, 0), (state, false));
    }
    assert!(validity_is_unpublished(unpublished));
    assert!(!validity_is_unpublished(cancelled));
    assert!(validity_is_receiver_cancelled(cancelled));
    assert!(!validity_is_receiver_cancelled(revoked));
}

#[test]
fn local_authority_rules_preserve_exact_results_and_recording() {
    assert_eq!(complete_local_work(Some(17u8), "receipt"), Ok("receipt"));
    assert_eq!(
        complete_local_work(None::<u8>, "receipt"),
        Err(OwnershipError::Stale),
    );
    assert!(matches!(
        retry_evidence_action(Some(41u8), usize::MAX),
        RetryEvidenceAction::Reuse(41)
    ));
    assert!(matches!(
        retry_evidence_action(None::<u8>, 0),
        RetryEvidenceAction::Install
    ));
    assert!(matches!(
        retry_evidence_action(None::<u8>, 1),
        RetryEvidenceAction::Refuse
    ));
}

#[test]
fn local_work_count_preserves_admission_and_release() {
    assert_eq!(
        local_work_admission(false, usize::MAX),
        LocalWorkAdmission::Refuse
    );
    assert_eq!(local_work_admission(true, 0), LocalWorkAdmission::Admit(1));
    assert_eq!(
        local_work_admission(true, usize::MAX - 1),
        LocalWorkAdmission::Admit(usize::MAX)
    );
    assert_eq!(
        local_work_admission(true, usize::MAX),
        LocalWorkAdmission::Overflow
    );
    assert_eq!(local_work_release(usize::MAX), Some(usize::MAX - 1));
    assert_eq!(local_work_release(1), Some(0));
    assert_eq!(local_work_release(0), None);
}

#[test]
fn local_validity_expires_at_equality_before_signals() {
    let until = Instant::now() + Duration::from_secs(1);
    let before = until - Duration::from_nanos(1);
    let live = Validity::Live {
        until,
        heartbeat_mark: None,
    };
    let expired = Validity::Expired {
        previous_until: until,
        mark: None,
    };

    let mut revoked = live;
    revoked.observe(before);
    assert_eq!(revoked.deadline(), Some(until));
    assert_eq!(revoked.retirement_state(), AuthorityRetirementState::Live);
    revoked.revoke(before, "first");
    revoked.revoke(until, "late");
    assert_eq!(revoked, Validity::Revoked("first"));

    let mut cancelled = live;
    let signal = AuthoritySignal::CancelReceiver("receiver");
    assert_eq!(
        cancelled.signal(before, signal),
        AuthoritySignalAction::CancelReceiver {
            until,
            reason: "receiver",
        }
    );
    assert_eq!(
        cancelled.signal(until, AuthoritySignal::CancelReceiver("late")),
        AuthoritySignalAction::AlreadyCancelled,
    );
    assert_eq!(
        cancelled,
        Validity::ReceiverCancelled {
            previous_until: until,
            source: "receiver",
        }
    );

    for signal in [
        AuthoritySignal::Observe,
        AuthoritySignal::Revoke("late"),
        signal,
    ] {
        let mut state = live;
        assert_eq!(
            state.signal(until, signal),
            AuthoritySignalAction::Expire {
                until,
                heartbeat_mark: None,
            }
        );
        assert_eq!(state, expired);
        assert_eq!(state.deadline(), None);
        assert_eq!(state.retirement_state(), AuthorityRetirementState::Expired);
    }
}

#[test]
fn retry_expiry_requires_the_exact_mark_generation_and_deadline() {
    let now = Instant::now();
    let until = now + Duration::from_secs(2);
    let mut tracker = RetryState::default();
    let episode = tracker.begin(until).unwrap();
    let generation = episode.generation();
    episode.unavailable(now);
    let transient = episode.proof().unwrap();
    let live = Validity::Live {
        until,
        heartbeat_mark: None,
    };

    let mut marked = live;
    marked.mark_heartbeat(now, generation);
    assert!(!marked.retire_retry_expiry(until - Duration::from_nanos(1), transient));
    marked.observe(until);
    let Validity::Expired {
        mark: Some(mark), ..
    } = marked
    else {
        panic!("expiry must preserve the live heartbeat mark");
    };
    for previous_until in [
        until - Duration::from_nanos(1),
        until + Duration::from_nanos(1),
    ] {
        let mismatched = Validity::Expired {
            previous_until,
            mark: Some(mark),
        };
        let mut state = mismatched;
        assert!(!state.retire_retry_expiry(previous_until, transient));
        assert_eq!(state, mismatched);
    }
    assert!(marked.retire_retry_expiry(until, transient));
    assert_eq!(
        marked.retirement_state(),
        AuthorityRetirementState::RetryExpired
    );
    let retained = marked;
    assert!(!marked.retire_retry_expiry(until, transient));
    assert_eq!(marked, retained);

    let mut foreign = live;
    foreign.mark_heartbeat(now, generation + 1);
    assert!(!foreign.retire_retry_expiry(until, transient));
    assert_eq!(
        foreign.retirement_state(),
        AuthorityRetirementState::Expired
    );

    let mut expired_before_mark = live;
    expired_before_mark.mark_heartbeat(until, generation);
    assert_eq!(
        expired_before_mark,
        Validity::Expired {
            previous_until: until,
            mark: None,
        }
    );
    assert!(!expired_before_mark.retire_retry_expiry(until, transient));
}

#[test]
fn coordinator_slot_owns_only_the_retained_allocation() {
    #[derive(PartialEq, Eq)]
    struct Owner(u64);
    struct Lease;

    let current = Arc::new(Owner(7));
    let equal_value = Arc::new(Owner(7));
    let mut slot = Slot::<Owner, Lease>::default();
    assert!(slot.authority.is_none() && slot.acquisition.is_none());
    assert!(!slot.owns(&current));
    slot.acquisition = Some(Arc::new(Lease));
    assert!(!slot.owns(&current));
    slot.authority = Some(Arc::clone(&current));
    assert!(slot.owns(&Arc::clone(&current)));
    assert!(!slot.owns(&equal_value));
    slot.authority = Some(Arc::clone(&equal_value));
    assert!(!slot.owns(&current));
    assert!(slot.owns(&equal_value));
    assert!(slot.acquisition.is_some());
}
