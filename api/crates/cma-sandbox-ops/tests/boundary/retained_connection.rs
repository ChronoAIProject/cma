use cma_sandbox_ops::agent_worker::retained_connection_rules::{
    retained_park_retirement_plan, retained_park_still_blocks, retained_recovery_candidate_allowed,
    retained_recovery_receiver_matches, RecoveryPlacement, RecoveryReceiver,
    RetainedParkRetirement,
};

#[test]
fn retained_recovery_rejects_a_foreign_or_ineligible_candidate() {
    assert!(retained_recovery_candidate_allowed(
        true, "sandbox", "sandbox", true
    ));
    assert!(!retained_recovery_candidate_allowed(
        false, "sandbox", "sandbox", true
    ));
    assert!(!retained_recovery_candidate_allowed(
        true, "foreign", "sandbox", true
    ));
    assert!(!retained_recovery_candidate_allowed(
        true, "sandbox", "sandbox", false
    ));
}

#[test]
fn receiver_requires_the_routed_placement_and_member() {
    let matches = |placement, agent, member, protocol| {
        retained_recovery_receiver_matches(
            placement,
            "sandbox",
            RecoveryReceiver {
                agent,
                member,
                protocol,
            },
            RecoveryReceiver {
                agent: "agent",
                member: "worker",
                protocol: 2,
            },
        )
    };
    let placement = || {
        Some(RecoveryPlacement {
            agent: "agent",
            sandbox: "sandbox",
        })
    };

    assert!(matches(placement(), "agent", "worker", 2));
    assert!(!matches(None, "agent", "worker", 2));
    assert!(!matches(placement(), "other", "worker", 2));
    assert!(!matches(placement(), "agent", "other", 2));
    assert!(!matches(placement(), "agent", "worker", 3));
    assert!(!matches(
        Some(RecoveryPlacement {
            agent: "agent",
            sandbox: "other"
        }),
        "agent",
        "worker",
        2,
    ));
    assert!(!matches(
        Some(RecoveryPlacement {
            agent: "other",
            sandbox: "sandbox"
        }),
        "agent",
        "worker",
        2,
    ));
}

#[test]
fn only_a_current_owner_can_confirm_a_consumed_park() {
    use RetainedParkRetirement::{Confirm, Continue, KeepPending};

    assert_eq!(retained_park_retirement_plan(true, true), Confirm);
    assert_eq!(retained_park_retirement_plan(true, false), KeepPending);
    assert_eq!(retained_park_retirement_plan(false, true), Continue);
    assert_eq!(retained_park_retirement_plan(false, false), Continue);
}

#[test]
fn parked_target_requires_its_own_pending_retirement() {
    assert!(!retained_park_still_blocks(true, true));
    assert!(retained_park_still_blocks(false, true));
    assert!(retained_park_still_blocks(true, false));
    assert!(retained_park_still_blocks(false, false));
}
#[test]
fn retained_parent_pacing_defers_only_the_enabled_unready_parent() {
    use cma_sandbox_ops::agent_worker::retained_parent_rules::retained_parent_defers_reconnect;
    assert!(!retained_parent_defers_reconnect(false, false));
    assert!(retained_parent_defers_reconnect(true, false));
    assert!(!retained_parent_defers_reconnect(true, true));
    assert!(!retained_parent_defers_reconnect(false, true));
}

#[tokio::test]
async fn retained_retry_keeps_parent_refusal_before_the_claim() {
    use std::{
        sync::Mutex,
        time::{Duration, SystemTime},
    };

    use cma_sandbox_ops::agent_worker::{
        retained_parent_rules::RetainedRetryRead,
        retained_retry_admission::{admit_retained_retry, RetainedRetryAdmissionPort},
    };
    use layer2_core::sandbox::store::SandboxStoreError;

    #[derive(Clone, Copy, Debug)]
    enum Case {
        Held,
        Superseded,
        Deferred,
        Lost,
        Ready,
        PacingDisabled,
        ClaimDisplaced,
    }

    struct Recorder {
        case: Case,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Recorder {
        fn record(&self, event: &'static str) {
            self.calls.lock().unwrap().push(event);
        }
    }

    impl RetainedRetryAdmissionPort for Recorder {
        type Retry = u64;

        async fn admit(
            &self,
            now: SystemTime,
        ) -> Result<RetainedRetryRead<u64>, SandboxStoreError> {
            self.record("admit");
            assert_eq!(now, SystemTime::UNIX_EPOCH);
            Ok(match self.case {
                Case::Held => RetainedRetryRead::Held,
                Case::Superseded => RetainedRetryRead::Superseded,
                _ => RetainedRetryRead::Due(41),
            })
        }

        fn parents_ready(&self, retry: &u64) -> bool {
            assert_eq!(*retry, 41);
            matches!(self.case, Case::Ready | Case::ClaimDisplaced)
        }

        fn owner_is_current(&self) -> bool {
            self.record("owner");
            !matches!(self.case, Case::Lost)
        }

        async fn record_parent_refusal(
            &self,
            retry: &u64,
            at: SystemTime,
        ) -> Result<(), SandboxStoreError> {
            self.record("parent-refusal");
            assert_eq!(*retry, 41);
            assert_eq!(at, SystemTime::UNIX_EPOCH + Duration::from_millis(17));
            Ok(())
        }

        async fn claim(&self, retry: u64) -> Result<RetainedRetryRead<u64>, SandboxStoreError> {
            self.record("claim");
            assert_eq!(retry, 41);
            Ok(if matches!(self.case, Case::ClaimDisplaced) {
                RetainedRetryRead::Superseded
            } else {
                RetainedRetryRead::Due(53)
            })
        }
    }

    for (case, outcome, calls) in [
        (Case::Held, None, &["admit"][..]),
        (Case::Superseded, None, &["admit"][..]),
        (
            Case::Deferred,
            None,
            &["admit", "owner", "elapsed", "parent-refusal"][..],
        ),
        (Case::Lost, None, &["admit", "owner"][..]),
        (Case::Ready, Some(53), &["admit", "claim"][..]),
        (Case::PacingDisabled, Some(53), &["admit", "claim"][..]),
        (Case::ClaimDisplaced, None, &["admit", "claim"][..]),
    ] {
        let port = Recorder {
            case,
            calls: Mutex::new(Vec::new()),
        };
        let result = admit_retained_retry(
            &port,
            !matches!(case, Case::PacingDisabled),
            SystemTime::UNIX_EPOCH,
            || {
                port.record("elapsed");
                Duration::from_millis(17)
            },
        )
        .await;
        assert_eq!(result.unwrap(), outcome, "{case:?}");
        assert_eq!(port.calls.into_inner().unwrap(), calls, "{case:?}");
    }
}
#[test]
fn retained_retry_outcome_preserves_conflict_and_original_failures() {
    use cma_sandbox_ops::agent_worker::retained_retry_outcome_rules::{
        retained_retry_outcome, RetainedRetryFailure, RetainedRetryOutcome,
    };
    assert_eq!(
        retained_retry_outcome::<&str>(RetainedRetryFailure::StoreConflict),
        RetainedRetryOutcome::Skip,
    );
    assert_eq!(
        retained_retry_outcome(RetainedRetryFailure::AttachmentRetry {
            current: true,
            error: "temporary",
        }),
        RetainedRetryOutcome::RecordRuntimeUnavailable,
    );
    assert_eq!(
        retained_retry_outcome(RetainedRetryFailure::AttachmentRetry {
            current: false,
            error: "owner lost",
        }),
        RetainedRetryOutcome::Propagate("owner lost"),
    );
    assert_eq!(
        retained_retry_outcome(RetainedRetryFailure::Other("store corrupt")),
        RetainedRetryOutcome::Propagate("store corrupt"),
    );
}
