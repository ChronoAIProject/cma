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
#[tokio::test(start_paused = true)]
async fn retained_receiver_qualifies_before_polling_the_park() {
    use std::{
        future::poll_fn,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    use cma_sandbox_ops::agent_worker::retained_receiver_admission::qualify_retained_receiver;
    use layer2_core::{
        agent_ownership::{
            test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, ScopedCandidate,
            WorkScope, PROTOCOL_VERSION,
        },
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        sandbox_shard_id, AgentId, SandboxId,
    };

    let sandbox = SandboxId("original-sandbox".into());
    let agent = AgentId("original-agent".into());
    let bucket = sandbox_shard_id(sandbox.as_str());
    let scope = WorkScope {
        member_instance_id: "original-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 31,
    };
    let mut candidate = ScopedCandidate {
        id: AgentConnectionRecoveryCandidate {
            agent_id: agent.clone(),
            sandbox_id: sandbox.clone(),
            conversation_id: "retained".into(),
            runtime_generation: 3,
            revision: 4,
            recovery_eligible: true,
            active_work: true,
            managed_guidance_revision: 0,
            managed_context_eligible: false,
        },
        sandbox_id: sandbox.clone(),
        shard_id: bucket,
        placement_revision: 32,
    };
    assert!(qualify_retained_receiver(
        &scope,
        &candidate,
        None,
        poll_fn(|_| panic!("a displaced scope may not read the park")),
    )
    .await
    .unwrap()
    .is_none());
    candidate.placement_revision = 31;
    candidate.id.sandbox_id = SandboxId("foreign".into());
    assert!(qualify_retained_receiver(
        &scope,
        &candidate,
        None,
        poll_fn(|_| panic!("a foreign Sandbox may not read the park")),
    )
    .await
    .unwrap()
    .is_none());
    candidate.id.sandbox_id = sandbox.clone();
    let reads = AtomicUsize::new(0);
    assert!(qualify_retained_receiver(&scope, &candidate, None, async {
        reads.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    })
    .await
    .unwrap()
    .is_none());
    assert!(matches!(
        qualify_retained_receiver(&scope, &candidate, None, async { Ok(false) }).await,
        Err(SandboxStoreError::Conflict),
    ));
    assert_eq!(reads.load(Ordering::Relaxed), 1);

    let store = Arc::new(MemoryOwnershipStore::default());
    store.set_parent(agent.clone(), sandbox.clone());
    let coordinator = OwnershipCoordinator::register(
        store,
        Member {
            instance_id: scope.member_instance_id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
    )
    .await
    .unwrap();
    let owned =
        qualify_retained_receiver(&scope, &candidate, Some(&coordinator), async { Ok(false) })
            .await
            .unwrap()
            .unwrap();
    assert_eq!(owned.token.agent_id, agent);
    assert_eq!(owned.placement_target().unwrap().sandbox_id, sandbox);
    let routed = owned
        .run(qualify_retained_receiver(&scope, &candidate, None, async {
            Ok(false)
        }))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&owned, &routed));
}
#[tokio::test(start_paused = true)]
async fn retained_execution_parks_only_the_cancelled_receiver() {
    use std::{future::poll_fn, time::Duration};

    use cma_sandbox_ops::agent_worker::retained_execution::{run_parking_retained, RetainedRun};
    use layer2_core::{
        agent_ownership::{execution_authority, Authority, OwnershipToken, PROTOCOL_VERSION},
        sandbox::store::SandboxStoreError,
    };
    use layer3_adapter::owner_protocol::TransportAuthority;
    use tokio::time::Instant;

    let authority = || {
        Authority::new(
            OwnershipToken {
                agent_id: layer2_core::AgentId("receiver".into()),
                instance_id: "worker".into(),
                epoch: 41,
                protocol: PROTOCOL_VERSION,
            },
            Instant::now() + Duration::from_secs(3),
        )
    };
    let active = authority();
    assert_eq!(
        run_parking_retained(
            &active,
            async { Ok(53) },
            poll_fn(|_| panic!("park after success"))
        )
        .await,
        Ok(RetainedRun::Completed(53)),
    );
    assert_eq!(
        run_parking_retained::<u64>(
            &active,
            async { Err(SandboxStoreError::Corrupt("original".into())) },
            poll_fn(|_| panic!("park after ordinary Store error")),
        )
        .await,
        Err(SandboxStoreError::Corrupt("original".into())),
    );

    let revoked = authority();
    revoked.revoke();
    assert_eq!(
        run_parking_retained::<u64>(
            &revoked,
            poll_fn(|_| panic!("poll revoked work")),
            poll_fn(|_| panic!("park after a normal revoke")),
        )
        .await,
        Err(SandboxStoreError::Conflict),
    );

    for (settled, expected) in [
        (Ok(true), Ok(RetainedRun::Parked)),
        (Ok(false), Err(SandboxStoreError::Conflict)),
        (
            Err(SandboxStoreError::Unavailable("Store delayed".into())),
            Err(SandboxStoreError::Unavailable("Store delayed".into())),
        ),
    ] {
        let cancelled = authority();
        let result = run_parking_retained::<u64>(
            &cancelled,
            async {
                assert_eq!(execution_authority().unwrap().token.epoch, 41);
                TransportAuthority::revoke(cancelled.as_ref());
                std::future::pending().await
            },
            async {
                assert!(execution_authority().is_none());
                assert!(cancelled.receiver_cancelled());
                settled
            },
        )
        .await;
        assert_eq!(result, expected);
    }
}
#[tokio::test]
async fn retained_attachment_settlement_confirms_park_before_reporting() {
    use std::sync::Mutex;

    use cma_sandbox_ops::agent_worker::retained_settlement::{
        settle_retained_attachment, RetainedSettlementPort,
    };
    use layer2_core::{sandbox::store::SandboxStoreError, AgentId};

    struct Recorder {
        consumed: bool,
        current: bool,
        confirmed: Result<bool, SandboxStoreError>,
        steps: Mutex<Vec<&'static str>>,
    }

    impl Recorder {
        fn step(&self, name: &'static str) {
            self.steps.lock().unwrap().push(name);
        }
    }

    impl RetainedSettlementPort for Recorder {
        type Retry = u64;

        fn owner_is_current(&self) -> bool {
            self.step("owner");
            self.current
        }

        fn consumed_park(&self, retry: &u64) -> bool {
            self.step("observation");
            assert_eq!(*retry, 47);
            self.consumed
        }

        async fn complete_inspection(&self, retry: &u64) -> Result<bool, SandboxStoreError> {
            self.step("confirm");
            assert_eq!(*retry, 47);
            self.confirmed.clone()
        }

        fn hold_retirement(&self, agent: &AgentId) -> Result<(), SandboxStoreError> {
            self.step("hold");
            assert_eq!(agent.as_str(), "original");
            Ok(())
        }

        fn clear_attachment_request(&self, agent: &AgentId) {
            self.step("clear-demand");
            assert_eq!(agent.as_str(), "original");
        }

        fn wake_agent(&self, agent: &AgentId) {
            self.step("wake");
            assert_eq!(agent.as_str(), "original");
        }

        async fn clear_retry(&self, retry: &u64) -> Result<(), SandboxStoreError> {
            self.step("clear-retry");
            assert_eq!(*retry, 47);
            Ok(())
        }
    }

    let unresolved =
        || SandboxStoreError::Unavailable("consumed Agent inspection park was not retired".into());
    for (consumed, current, confirmed, installed, outcome, steps) in [
        (
            true,
            true,
            Ok(true),
            true,
            Ok(true),
            &[
                "observation",
                "owner",
                "confirm",
                "clear-demand",
                "wake",
                "owner",
                "clear-retry",
            ][..],
        ),
        (
            true,
            true,
            Ok(false),
            true,
            Err(unresolved()),
            &["observation", "owner", "confirm", "hold"][..],
        ),
        (
            true,
            false,
            Ok(true),
            true,
            Err(unresolved()),
            &["observation", "owner", "hold"][..],
        ),
        (
            true,
            true,
            Err(SandboxStoreError::Conflict),
            true,
            Err(unresolved()),
            &["observation", "owner", "confirm", "hold"][..],
        ),
        (
            false,
            true,
            Ok(false),
            false,
            Ok(false),
            &["observation", "clear-demand", "owner", "clear-retry"][..],
        ),
        (
            false,
            false,
            Ok(false),
            true,
            Ok(true),
            &["observation", "clear-demand", "wake", "owner"][..],
        ),
    ] {
        let port = Recorder {
            consumed,
            current,
            confirmed,
            steps: Mutex::new(vec![]),
        };
        let result =
            settle_retained_attachment(&port, &47, &AgentId("original".into()), installed).await;
        assert_eq!(result, outcome);
        assert_eq!(port.steps.into_inner().unwrap(), steps);
    }
}
#[tokio::test]
async fn retained_retry_attempt_keeps_the_claimed_observation() {
    use std::{
        sync::{Mutex, OnceLock},
        time::SystemTime,
    };

    use cma_sandbox_ops::agent_worker::{
        retained_parent_rules::RetainedRetryRead,
        retained_retry_admission::RetainedRetryAdmissionPort,
        retained_retry_attempt::{run_retained_retry_attempt, RetainedRetryAttemptPort},
        retained_retry_outcome_rules::RetainedRetryFailure,
    };
    use layer2_core::sandbox::store::SandboxStoreError;

    #[derive(Clone, Copy)]
    enum Case {
        Installed,
        StoreConflict,
        RetryCurrent,
        RetryLost,
        Other,
    }

    struct Recorder {
        case: Case,
        calls: Mutex<Vec<&'static str>>,
        claimed: OnceLock<u64>,
        start: OnceLock<SystemTime>,
    }

    impl Recorder {
        fn mark(&self, event: &'static str) {
            self.calls.lock().unwrap().push(event);
        }
    }

    impl RetainedRetryAdmissionPort for Recorder {
        type Retry = u64;

        async fn admit(
            &self,
            now: SystemTime,
        ) -> Result<RetainedRetryRead<u64>, SandboxStoreError> {
            self.mark("admit");
            self.start.set(now).unwrap();
            Ok(RetainedRetryRead::Due(41))
        }

        fn parents_ready(&self, retry: &u64) -> bool {
            assert_eq!(*retry, 41);
            true
        }

        fn owner_is_current(&self) -> bool {
            panic!("no parent refusal");
        }

        async fn record_parent_refusal(
            &self,
            _: &u64,
            _: SystemTime,
        ) -> Result<(), SandboxStoreError> {
            panic!("the admitted parent is ready");
        }

        async fn claim(&self, retry: u64) -> Result<RetainedRetryRead<u64>, SandboxStoreError> {
            self.mark("claim");
            assert_eq!(retry, 41);
            Ok(RetainedRetryRead::Due(53))
        }
    }

    impl RetainedRetryAttemptPort for Recorder {
        type AttachmentError = SandboxStoreError;

        async fn attach(&self, retry: u64) -> (&u64, Result<bool, SandboxStoreError>) {
            self.mark("attach");
            self.claimed.set(retry).unwrap();
            let result = match self.case {
                Case::Installed => Ok(true),
                Case::StoreConflict => Err(SandboxStoreError::Conflict),
                Case::RetryCurrent | Case::RetryLost => {
                    Err(SandboxStoreError::Unavailable("runtime".into()))
                }
                Case::Other => Err(SandboxStoreError::Corrupt("original Store error".into())),
            };
            (self.claimed.get().unwrap(), result)
        }

        async fn settle(&self, retry: &u64, installed: bool) -> Result<bool, SandboxStoreError> {
            self.mark("settle");
            assert_eq!(*retry, 53);
            assert_eq!(self.claimed.get(), Some(retry));
            assert!(installed);
            Ok(installed)
        }

        fn observe_failure(
            &self,
            error: SandboxStoreError,
        ) -> RetainedRetryFailure<SandboxStoreError> {
            self.mark("failure");
            match error {
                SandboxStoreError::Conflict => RetainedRetryFailure::StoreConflict,
                error @ SandboxStoreError::Unavailable(_) => {
                    RetainedRetryFailure::AttachmentRetry {
                        current: matches!(self.case, Case::RetryCurrent),
                        error,
                    }
                }
                error => RetainedRetryFailure::Other(error),
            }
        }

        async fn record_runtime_refusal(
            &self,
            retry: &u64,
            at: SystemTime,
        ) -> Result<(), SandboxStoreError> {
            self.mark("record-runtime");
            assert_eq!(*retry, 53);
            assert_eq!(self.claimed.get(), Some(retry));
            assert!(at >= *self.start.get().unwrap());
            Ok(())
        }
    }

    for (case, outcome, calls) in [
        (
            Case::Installed,
            Ok(true),
            &["admit", "claim", "attach", "settle"][..],
        ),
        (
            Case::StoreConflict,
            Ok(false),
            &["admit", "claim", "attach", "failure"][..],
        ),
        (
            Case::RetryCurrent,
            Ok(false),
            &["admit", "claim", "attach", "failure", "record-runtime"][..],
        ),
        (
            Case::RetryLost,
            Err(SandboxStoreError::Unavailable("runtime".into())),
            &["admit", "claim", "attach", "failure"][..],
        ),
        (
            Case::Other,
            Err(SandboxStoreError::Corrupt("original Store error".into())),
            &["admit", "claim", "attach", "failure"][..],
        ),
    ] {
        let port = Recorder {
            case,
            calls: Mutex::new(Vec::new()),
            claimed: OnceLock::new(),
            start: OnceLock::new(),
        };
        assert_eq!(run_retained_retry_attempt(&port, true).await, outcome);
        assert_eq!(port.calls.into_inner().unwrap(), calls);
    }
}
#[tokio::test]
async fn held_retirement_keeps_park_and_command_order() {
    use std::cell::RefCell;

    use cma_sandbox_ops::agent_worker::retained_retirement::{
        finish_attached_retirement, parked_for_reconciliation,
    };
    use layer2_core::{sandbox::store::SandboxStoreError, AgentId};

    for (parked, attached, pending, expected, order) in [
        (false, false, false, false, &["store"][..]),
        (true, false, false, true, &["store", "registry"][..]),
        (true, true, false, true, &["store", "registry", "held"][..]),
        (true, true, true, false, &["store", "registry", "held"][..]),
    ] {
        let events = RefCell::new(Vec::new());
        let blocked = parked_for_reconciliation(
            async {
                events.borrow_mut().push("store");
                Ok(parked)
            },
            || {
                events.borrow_mut().push("registry");
                attached
            },
            || {
                events.borrow_mut().push("held");
                Ok(pending)
            },
        )
        .await
        .unwrap();
        assert_eq!(blocked, expected);
        assert_eq!(events.into_inner(), order);
    }

    let agent = AgentId("original".into());
    for (reply, release, expected, events) in [
        (
            Ok(true),
            Ok(()),
            Ok(()),
            &["complete", "release", "wake"][..],
        ),
        (
            Ok(true),
            Err(SandboxStoreError::Conflict),
            Err(SandboxStoreError::Conflict),
            &["complete", "release"][..],
        ),
        (Ok(false), Ok(()), Ok(()), &["complete"][..]),
        (
            Err(SandboxStoreError::Conflict),
            Ok(()),
            Ok(()),
            &["complete"][..],
        ),
    ] {
        let order = RefCell::new(Vec::new());
        let result = finish_attached_retirement(
            &agent,
            async {
                order.borrow_mut().push("complete");
                reply
            },
            || {
                order.borrow_mut().push("release");
                release
            },
            || {
                order.borrow_mut().push("wake");
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(order.into_inner(), events);
    }
}
#[test]
fn connection_slice_rewinds_after_two_stalls() {
    use cma_sandbox_ops::agent_worker::connection_sweep_rules::{
        start_connection_slice, StalledAdmissions,
    };

    let initial = start_connection_slice(Some("original"), StalledAdmissions::Initial);
    assert_eq!(initial.cursor, Some("original"));
    assert_eq!(initial.stalls, StalledAdmissions::One);
    assert!(!initial.rewound);
    let second = start_connection_slice(initial.cursor, initial.stalls);
    assert_eq!(second.cursor, Some("original"));
    assert_eq!(second.stalls, StalledAdmissions::Two);
    assert!(!second.rewound);
    let rewound = start_connection_slice(second.cursor, second.stalls);
    assert_eq!(rewound.cursor, None);
    assert_eq!(rewound.stalls, StalledAdmissions::Initial);
    assert!(rewound.rewound);
    let stalled_without_cursor = start_connection_slice::<&str>(None, StalledAdmissions::One);
    assert_eq!(stalled_without_cursor.cursor, None);
    assert_eq!(stalled_without_cursor.stalls, StalledAdmissions::One);
    assert!(!stalled_without_cursor.rewound);
}
#[test]
fn connection_sweep_advances_only_after_an_original_order_visit() {
    use cma_sandbox_ops::agent_worker::connection_sweep_rules::connection_visit_cursor;

    assert_eq!(
        connection_visit_cursor("original", false, true),
        Some("original")
    );
    assert_eq!(connection_visit_cursor("original", true, true), None);
    assert_eq!(connection_visit_cursor("original", false, false), None);
    assert_eq!(connection_visit_cursor("original", true, false), None);
}
#[test]
fn connection_page_checks_every_row_and_the_strict_cursor() {
    use cma_sandbox_ops::agent_worker::connection_page_rules::{
        connection_page_valid, ConnectionPageRow,
    };

    let rows = [
        ConnectionPageRow {
            scoped: true,
            observed_sandbox: "one",
            routed_sandbox: "one",
        },
        ConnectionPageRow {
            scoped: true,
            observed_sandbox: "two",
            routed_sandbox: "two",
        },
    ];
    assert!(connection_page_valid(
        &rows,
        2,
        31,
        Some(b"agent"),
        Some((31, b"agent-successor"))
    ));
    assert!(connection_page_valid(&rows, 2, 31, Some(b"agent"), None));
    assert!(connection_page_valid(
        &rows,
        2,
        31,
        None,
        Some((31, b"first-agent"))
    ));
    assert!(!connection_page_valid(&rows, 1, 31, None, None));
    assert!(!connection_page_valid(
        &rows,
        2,
        31,
        None,
        Some((32, b"agent"))
    ));
    assert!(!connection_page_valid(
        &rows,
        2,
        31,
        Some(b"agent"),
        Some((31, b"agent"))
    ));
    assert!(!connection_page_valid(
        &rows,
        2,
        31,
        Some(b"agent"),
        Some((31, b"ag"))
    ));
    let foreign_then_local = [
        ConnectionPageRow {
            scoped: false,
            observed_sandbox: "one",
            routed_sandbox: "one",
        },
        ConnectionPageRow {
            scoped: true,
            observed_sandbox: "two",
            routed_sandbox: "two",
        },
    ];
    assert!(!connection_page_valid(
        &foreign_then_local,
        2,
        31,
        None,
        None
    ));
    let local_then_foreign_parent = [
        ConnectionPageRow {
            scoped: true,
            observed_sandbox: "one",
            routed_sandbox: "one",
        },
        ConnectionPageRow {
            scoped: true,
            observed_sandbox: "other",
            routed_sandbox: "two",
        },
    ];
    assert!(!connection_page_valid(
        &local_then_foreign_parent,
        2,
        31,
        None,
        None
    ));
}
#[test]
fn connection_maintenance_keeps_revision_and_migration_cap() {
    use cma_sandbox_ops::agent_worker::connection_maintenance_rules::{
        connection_maintenance, ConnectionMaintenance,
    };
    assert_eq!(
        connection_maintenance(9, false, 1, Some((9, "original")), 2),
        ConnectionMaintenance::Current
    );
    assert_eq!(
        connection_maintenance(8, false, 1, Some((9, "original")), 0),
        ConnectionMaintenance::Deferred
    );
    assert_eq!(
        connection_maintenance(8, true, 1, Some((9, "original")), 1),
        ConnectionMaintenance::Fresh {
            desired: 9,
            origin: Some("original")
        }
    );
    assert_eq!(
        connection_maintenance(8, true, 1, Some((9, "original")), 2),
        ConnectionMaintenance::Deferred
    );
    assert_eq!(
        connection_maintenance(0, true, 1, None, u64::MAX),
        ConnectionMaintenance::Fresh {
            desired: 1,
            origin: None
        }
    );
}

#[test]
fn connection_slice_yields_only_with_remaining_work() {
    use cma_sandbox_ops::agent_worker::connection_sweep_rules::connection_slice_should_yield;
    assert!(!connection_slice_should_yield(1, Some((9, 10))));
    assert!(connection_slice_should_yield(1, Some((10, 10))));
    assert!(connection_slice_should_yield(1, Some((11, 10))));
    assert!(!connection_slice_should_yield(0, Some((11, 10))));
    assert!(!connection_slice_should_yield(1, None));
}

#[test]
fn connection_sweep_requires_exact_acquired_placement_and_scope() {
    use cma_sandbox_ops::agent_worker::connection_sweep_owner_rules::{
        connection_sweep_owner_matches, ConnectionSweepOwner,
    };

    let exact = ConnectionSweepOwner {
        placement: Some(("agent", "sandbox")),
        member: "member",
        protocol: 4,
    };
    let expected = ("agent", "sandbox", "member", 4);
    assert!(connection_sweep_owner_matches(exact, expected));
    for observed in [
        ConnectionSweepOwner {
            placement: None,
            ..exact
        },
        ConnectionSweepOwner {
            placement: Some(("other", "sandbox")),
            ..exact
        },
        ConnectionSweepOwner {
            placement: Some(("agent", "other")),
            ..exact
        },
        ConnectionSweepOwner {
            member: "other",
            ..exact
        },
        ConnectionSweepOwner {
            protocol: 5,
            ..exact
        },
    ] {
        assert!(!connection_sweep_owner_matches(observed, expected));
    }
}

#[tokio::test]
async fn connection_page_qualifies_the_actual_store_rows() {
    use std::future::ready;

    use cma_sandbox_ops::agent_worker::reconcile::page::read_connection_page;
    use layer2_core::{
        agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope},
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        sandbox_shard_id, AgentId, SandboxId,
    };

    let sandbox = SandboxId("original-sandbox".into());
    let recorded_shard = sandbox_shard_id(sandbox.as_str());
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 4,
        buckets: &[recorded_shard],
        placement_revision: 31,
    };
    let check_read = |after: Option<ScopedCursor<AgentId>>, limit, expected_limit| {
        let after = after.unwrap();
        assert_eq!(after.placement_revision, 31);
        assert_eq!(after.after.as_str(), "agent");
        assert_eq!(limit, expected_limit);
    };
    let row = |id: &str| ScopedCandidate {
        placement_revision: 31,
        shard_id: recorded_shard,
        sandbox_id: sandbox.clone(),
        id: AgentConnectionRecoveryCandidate {
            agent_id: AgentId(id.into()),
            sandbox_id: sandbox.clone(),
            conversation_id: "retained".into(),
            runtime_generation: 3,
            revision: 4,
            recovery_eligible: true,
            active_work: true,
            managed_guidance_revision: 0,
            managed_context_eligible: false,
        },
    };
    let page = |second, revision, continuation: &str| DuePage {
        candidates: vec![row("agent-a"), second],
        next: Some(ScopedCursor {
            placement_revision: revision,
            after: AgentId(continuation.into()),
        }),
    };
    let admitted = read_connection_page(&scope, Some("agent"), 2, |after, limit| {
        check_read(after, limit, 2);
        ready(Ok(page(row("agent-b"), 31, "agent-b")))
    })
    .await
    .unwrap();
    assert_eq!(admitted.candidates()[0].id.agent_id.as_str(), "agent-a");
    assert_eq!(admitted.candidates()[1].id.agent_id.as_str(), "agent-b");
    assert_eq!(admitted.next().unwrap().after.as_str(), "agent-b");

    let mut wrong_parent = row("agent-b");
    wrong_parent.id.sandbox_id = SandboxId("foreign-sandbox".into());
    let mut wrong_revision = row("agent-b");
    wrong_revision.placement_revision = 32;
    let mut wrong_shard = row("agent-b");
    wrong_shard.shard_id = recorded_shard ^ 1;
    for (response, limit) in [
        (page(wrong_parent, 31, "agent-b"), 2),
        (page(wrong_revision, 31, "agent-b"), 2),
        (page(wrong_shard, 31, "agent-b"), 2),
        (page(row("agent-b"), 32, "agent-b"), 2),
        (page(row("agent-b"), 31, "agent"), 2),
        (page(row("agent-b"), 31, "agent-b"), 1),
    ] {
        assert!(matches!(
            read_connection_page(&scope, Some("agent"), limit, |after, read_limit| {
                check_read(after, read_limit, limit);
                ready(Ok(response))
            }).await,
            Err(SandboxStoreError::InvalidTransaction("Invalid scoped Agent connection page"))
        ));
    }
    assert!(matches!(
        read_connection_page(&scope, None, 2, |after, limit| {
            assert!(after.is_none());
            assert_eq!(limit, 2);
            ready(Err(SandboxStoreError::Unavailable("original failure".into())))
        }).await,
        Err(SandboxStoreError::Unavailable(message)) if message == "original failure"
    ));
}

#[test]
fn connection_visit_batches_stop_at_the_first_gap_or_cap() {
    use cma_sandbox_ops::agent_worker::connection_batch_rules::connection_visit_batch;

    let mixed = [(true, "one"), (true, "two"), (false, "three"), (true, "four")];
    assert_eq!(connection_visit_batch(&mixed, false), 2);
    assert_eq!(connection_visit_batch(&mixed, true), 1);
    assert_eq!(connection_visit_batch(&mixed[2..], false), 1);
    assert_eq!(connection_visit_batch(&mixed[4..], false), 0);
    assert_eq!(connection_visit_batch(&[(true, "same"); 33], false), 32);
}

#[tokio::test]
async fn connection_sweep_acquires_only_the_original_owner() {
    use std::sync::Arc;

    use cma_sandbox_ops::agent_worker::reconcile::ownership::acquire_connection_owner;
    use layer2_core::{
        agent_ownership::{
            test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, WorkScope,
            PROTOCOL_VERSION,
        },
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        sandbox_shard_id, AgentId, SandboxId,
    };

    let sandbox = SandboxId("sandbox".into());
    let agent = AgentId("agent".into());
    let store = Arc::new(MemoryOwnershipStore::default());
    store.set_parent(agent.clone(), sandbox.clone());
    let coordinator = OwnershipCoordinator::register(
        store,
        Member {
            instance_id: "worker".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
    )
    .await
    .unwrap();
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(sandbox.as_str())],
        placement_revision: 31,
    };
    let candidate = AgentConnectionRecoveryCandidate {
        agent_id: agent.clone(),
        sandbox_id: sandbox.clone(),
        conversation_id: "retained".into(),
        runtime_generation: 3,
        revision: 4,
        recovery_eligible: true,
        active_work: true,
        managed_guidance_revision: 0,
        managed_context_eligible: false,
    };
    let admitted = acquire_connection_owner(&coordinator, &scope, &candidate)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.token.agent_id, agent);
    assert_eq!(admitted.placement_target().unwrap().sandbox_id, sandbox);
    for displaced in [
        WorkScope { member_instance_id: "other-worker", ..scope },
        WorkScope { protocol: PROTOCOL_VERSION + 1, ..scope },
    ] {
        assert!(matches!(
            acquire_connection_owner(&coordinator, &displaced, &candidate).await,
            Err(SandboxStoreError::Conflict)
        ));
    }
}

#[test]
fn connection_demand_reads_only_an_admitted_idle_agent() {
    use cma_sandbox_ops::agent_worker::reconcile::ownership::defer_connection_ownership;
    use layer2_core::{sandbox::store::AgentConnectionRecoveryCandidate, AgentId, SandboxId};

    let mut candidate = AgentConnectionRecoveryCandidate {
        agent_id: AgentId("original-agent".into()),
        sandbox_id: SandboxId("sandbox".into()),
        conversation_id: "retained".into(),
        runtime_generation: 3,
        revision: 4,
        recovery_eligible: false,
        active_work: false,
        managed_guidance_revision: 0,
        managed_context_eligible: false,
    };
    let unread = |_: &AgentId| panic!("demand must remain unread");
    assert!(!defer_connection_ownership(&candidate, true, true, Some(unread)));
    assert!(defer_connection_ownership(&candidate, false, true, Some(unread)));
    assert!(!defer_connection_ownership(
        &candidate, false, false, None::<fn(&AgentId) -> bool>,
    ));
    let demanded = |id: &AgentId| {
        assert_eq!(id.as_str(), "original-agent");
        true
    };
    let idle = |id: &AgentId| {
        assert_eq!(id.as_str(), "original-agent");
        false
    };
    assert!(!defer_connection_ownership(&candidate, false, false, Some(demanded)));
    candidate.recovery_eligible = true;
    assert!(!defer_connection_ownership(&candidate, false, true, Some(demanded)));
    assert!(defer_connection_ownership(&candidate, false, true, Some(idle)));
    candidate.active_work = true;
    assert!(!defer_connection_ownership(&candidate, false, true, Some(unread)));
}

#[test]
fn capacity_reconnect_binds_the_candidate_revision() {
    use cma_sandbox_ops::agent_worker::capacity_reconnect_rules::{
        capacity_reconnect_visit, CapacityReconnectVisit, ReconnectAction,
    };

    for (reply, visit) in [
        (ReconnectAction::Ordinary { expected_revision: 7 }, CapacityReconnectVisit::Attach),
        (ReconnectAction::Ordinary { expected_revision: 8 }, CapacityReconnectVisit::Deferred),
        (ReconnectAction::Ordinary { expected_revision: 6 }, CapacityReconnectVisit::Deferred),
        (ReconnectAction::Recovered, CapacityReconnectVisit::Scheduled),
        (ReconnectAction::Deferred, CapacityReconnectVisit::Deferred),
    ] {
        assert_eq!(capacity_reconnect_visit(reply, 7), visit);
    }
}

#[test]
fn connection_visit_settlement_preserves_the_original_store_error() {
    use cma_sandbox_ops::agent_worker::reconcile::page::settle_connection_visit;
    use layer2_core::{sandbox::store::SandboxStoreError, AgentId};

    let agent = AgentId("original-agent".into());
    let completed = settle_connection_visit(&agent, false, true, Ok(())).unwrap();
    assert_eq!(completed.cursor, Some("original-agent"));
    assert!(!completed.warn);
    assert!(!completed.resume_in_order);
    let corrupt = settle_connection_visit(
        &agent, false, true, Err(SandboxStoreError::Corrupt("stored evidence".into())),
    ).unwrap();
    assert_eq!(corrupt.cursor, Some("original-agent"));
    assert!(corrupt.warn);
    let promoted = settle_connection_visit(&agent, true, true, Ok(())).unwrap();
    assert!(promoted.cursor.is_none());
    assert!(promoted.resume_in_order);
    assert!(matches!(
        settle_connection_visit(
            &agent, false, true, Err(SandboxStoreError::Unavailable("original failure".into())),
        ),
        Err(SandboxStoreError::Unavailable(detail)) if detail == "original failure"
    ));
}

#[tokio::test(start_paused = true)]
async fn connection_sweep_retains_order_and_failed_cursor() {
    use std::{sync::Mutex, time::Duration};

    use cma_sandbox_ops::agent_worker::reconcile::{
        page::read_connection_page,
        sweep::{ConnectionSweep, ConnectionVisitPort, ReconcileCounts},
    };
    use layer2_core::{
        agent_ownership::{DuePage, ForeignReconciliationOwners, ScopedCandidate, WorkScope},
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        AgentId, SandboxId,
    };
    use tokio::time::Instant;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<(String, &'static str)>>);

    #[async_trait::async_trait]
    impl ConnectionVisitPort for Recorder {
        fn requested(&self, candidate: &AgentConnectionRecoveryCandidate) -> bool {
            self.0.lock().unwrap().push((candidate.agent_id.to_string(), "requested"));
            candidate.agent_id.as_str() == "third"
        }

        fn foreign_deadline(
            &self, _: &mut ForeignReconciliationOwners, id: &AgentId,
        ) -> Option<Instant> {
            self.0.lock().unwrap().push((id.to_string(), "owner"));
            None
        }

        async fn reconcile(
            &self,
            candidate: AgentConnectionRecoveryCandidate,
            counts: &mut ReconcileCounts,
            foreign_deadline: Option<Instant>,
        ) -> Result<(), SandboxStoreError> {
            assert!(foreign_deadline.is_none());
            let id = candidate.agent_id;
            self.0.lock().unwrap().push((id.to_string(), "visit"));
            if id.as_str() == "second" {
                return Err(SandboxStoreError::Unavailable("second".into()));
            }
            counts.scheduled += 1;
            Ok(())
        }
    }

    let shard = layer2_core::sandbox_shard_id("sandbox");
    let rows = ["first", "second", "third"].map(|id| ScopedCandidate {
        placement_revision: 7,
        shard_id: shard,
        sandbox_id: SandboxId("sandbox".into()),
        id: AgentConnectionRecoveryCandidate {
            agent_id: AgentId(id.into()),
            sandbox_id: SandboxId("sandbox".into()),
            conversation_id: "retained".into(),
            runtime_generation: 3,
            revision: 4,
            recovery_eligible: true,
            active_work: false,
            managed_guidance_revision: 0,
            managed_context_eligible: false,
        },
    });
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 4,
        placement_revision: 7,
        buckets: &[shard],
    };
    let mut sweep = ConnectionSweep::default();
    sweep.enter_scope(&scope);
    let started = sweep.begin_page();
    let page = read_connection_page(&scope, sweep.cursor(), 3, |after, limit| {
        assert!(after.is_none());
        assert_eq!(limit, 3);
        std::future::ready(Ok(DuePage { candidates: Vec::from(rows), next: None }))
    }).await.unwrap();
    sweep.record_page();
    let recorder = Recorder::default();
    assert!(matches!(
        sweep.visit_page(
            &recorder,
            page,
            ForeignReconciliationOwners::default(),
            started,
            Some(Duration::from_secs(1)),
            false,
        ).await,
        Err(SandboxStoreError::Unavailable(detail)) if detail == "second"
    ));
    assert_eq!(sweep.cursor(), Some("first"));
    assert_eq!(sweep.visited(), (1, 3));
    let calls: Vec<_> = recorder.0.into_inner().unwrap().into_iter()
        .map(|(id, action)| format!("{id} {action}")).collect();
    assert_eq!(calls, [
        "first requested", "second requested", "third requested",
        "third owner", "third visit", "first owner", "first visit", "second owner", "second visit",
    ]);
    assert_eq!(sweep.finish(), (2, None));
    assert_eq!(sweep.visited(), (0, 0));
}

#[test]
fn connection_visit_dispatch_uses_the_same_original_batch() {
    use cma_sandbox_ops::agent_worker::connection_batch_rules::{
        connection_visit_dispatch, ConnectionVisitDispatch,
    };

    let rows = [(true, "first"), (true, "second"), (false, "gap"), (true, "fourth")];
    assert_eq!(connection_visit_dispatch(&rows[..0], false), ConnectionVisitDispatch::Empty);
    assert_eq!(connection_visit_dispatch(&rows, true), ConnectionVisitDispatch::Single);
    assert_eq!(connection_visit_dispatch(&rows[2..], false), ConnectionVisitDispatch::Single);
    assert_eq!(connection_visit_dispatch(&rows, false), ConnectionVisitDispatch::Parallel(2));
}

#[tokio::test(start_paused = true)]
async fn connection_sweep_merges_parallel_results_in_visit_order() {
    use std::{sync::Mutex, time::Duration};

    use cma_sandbox_ops::agent_worker::reconcile::{
        page::read_connection_page,
        sweep::{ConnectionSweep, ConnectionVisitPort, ReconcileCounts},
    };
    use layer2_core::{
        agent_ownership::{DuePage, ForeignReconciliationOwners, ScopedCandidate, WorkScope},
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        AgentId, SandboxId,
    };
    use tokio::time::Instant;

    struct Recorder {
        seen: Mutex<Vec<&'static str>>,
        sampled: Instant,
    }

    #[async_trait::async_trait]
    impl ConnectionVisitPort for Recorder {
        fn requested(&self, _: &AgentConnectionRecoveryCandidate) -> bool {
            true
        }

        fn foreign_deadline(
            &self, _: &mut ForeignReconciliationOwners, id: &AgentId,
        ) -> Option<Instant> {
            let (name, offset) = match id.as_str() {
                "first" => ("first owner", 10),
                "second" => ("second owner", 5),
                other => panic!("unexpected owner query: {other}"),
            };
            self.seen.lock().unwrap().push(name);
            Some(self.sampled + Duration::from_millis(offset))
        }

        async fn reconcile(
            &self,
            candidate: AgentConnectionRecoveryCandidate,
            counts: &mut ReconcileCounts,
            deadline: Option<Instant>,
        ) -> Result<(), SandboxStoreError> {
            counts.earliest_foreign_deadline = deadline;
            match candidate.agent_id.as_str() {
                "first" => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    self.seen.lock().unwrap().push("first complete");
                    counts.scheduled += 1;
                    Ok(())
                }
                "second" => {
                    self.seen.lock().unwrap().push("second refused");
                    Err(SandboxStoreError::Unavailable("second".into()))
                }
                other => panic!("unexpected visit: {other}"),
            }
        }
    }

    let shard = layer2_core::sandbox_shard_id("sandbox");
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 4,
        placement_revision: 7,
        buckets: &[shard],
    };
    let rows = ["first", "second"].map(|id| ScopedCandidate {
        placement_revision: 7,
        shard_id: shard,
        sandbox_id: SandboxId("sandbox".into()),
        id: AgentConnectionRecoveryCandidate {
            agent_id: AgentId(id.into()),
            sandbox_id: SandboxId("sandbox".into()),
            conversation_id: "retained".into(),
            runtime_generation: 3,
            revision: 4,
            recovery_eligible: true,
            active_work: false,
            managed_guidance_revision: 0,
            managed_context_eligible: false,
        },
    });
    let mut sweep = ConnectionSweep::default();
    sweep.enter_scope(&scope);
    let started = sweep.begin_page();
    let page = read_connection_page(&scope, sweep.cursor(), 2, |_, _| {
        std::future::ready(Ok(DuePage { candidates: Vec::from(rows), next: None }))
    }).await.unwrap();
    sweep.record_page();
    let recorder = Recorder { seen: Mutex::default(), sampled: started };
    assert!(matches!(
        sweep.visit_page(
            &recorder, page, ForeignReconciliationOwners::default(), started,
            Some(Duration::from_secs(1)), false,
        ).await,
        Err(SandboxStoreError::Unavailable(detail)) if detail == "second"
    ));
    assert_eq!(sweep.cursor(), Some("first"));
    assert_eq!(sweep.visited(), (1, 2));
    assert_eq!(recorder.seen.into_inner().unwrap(), [
        "first owner", "second owner", "second refused", "first complete",
    ]);
    assert_eq!(sweep.finish(), (1, Some(started + Duration::from_millis(5))));
}
#[tokio::test]
async fn connection_maintenance_reads_runtime_before_throttle() {
    use std::{cell::RefCell, future::ready};

    use cma_sandbox_ops::agent_worker::reconcile::{
        maintenance::maintain_attached_connection, sweep::ReconcileCounts,
    };
    use layer2_core::{sandbox::store::AgentConnectionRecoveryCandidate, AgentId, SandboxId};

    let mut candidate = AgentConnectionRecoveryCandidate {
        agent_id: AgentId("original-agent".into()),
        sandbox_id: SandboxId("sandbox".into()),
        conversation_id: "retained".into(),
        runtime_generation: 3,
        revision: 4,
        recovery_eligible: true,
        active_work: false,
        managed_guidance_revision: 0,
        managed_context_eligible: true,
    };
    let observations = RefCell::new(Vec::new());
    let mut counts = ReconcileCounts::default();
    for (connection, ready_hint, throttle_allowed, expected) in [
        (Some("input"), false, true, &["resolve", "ready"][..]),
        (Some("input"), true, false, &["resolve", "ready", "throttle"][..]),
        (None, false, true, &["resolve", "throttle", "refresh"][..]),
    ] {
        maintain_attached_connection(
            &candidate, None, &mut counts,
            || {
                observations.borrow_mut().push("resolve");
                ready(connection)
            },
            |input| {
                assert_eq!(input, "input");
                observations.borrow_mut().push("ready");
                ready(ready_hint)
            },
            |observed, desired| {
                assert_eq!(observed.agent_id.as_str(), "original-agent");
                assert_eq!(desired, 1);
                observations.borrow_mut().push("throttle");
                throttle_allowed
            },
            |desired, origin| {
                assert_eq!((desired, origin), (1, None));
                observations.borrow_mut().push("refresh");
                ready(Ok::<_, &str>(true))
            },
        ).await;
        assert_eq!(observations.take(), expected);
    }
    assert_eq!(counts.context_runtime_deferred, 1);
    assert_eq!(counts.context_throttled, 1);
    assert_eq!(counts.context_checks, 1);

    candidate.managed_guidance_revision = 1;
    maintain_attached_connection(
        &candidate, None, &mut counts,
        || -> std::future::Ready<Option<&str>> { panic!("current guidance may not resolve") },
        |_| ready(false), |_, _| false, |_, _| ready(Ok::<_, &str>(false)),
    ).await;
    assert_eq!(counts.context_current, 1);
}

#[tokio::test]
async fn connection_migration_refunds_only_the_confirmed_no_write() {
    use std::{cell::RefCell, future::ready};

    use cma_sandbox_ops::agent_worker::reconcile::{
        maintenance::maintain_attached_connection, sweep::ReconcileCounts,
    };
    use layer2_core::{sandbox::store::AgentConnectionRecoveryCandidate, AgentId, SandboxId};

    let candidate = AgentConnectionRecoveryCandidate {
        agent_id: AgentId("original-agent".into()),
        sandbox_id: SandboxId("sandbox".into()),
        conversation_id: "retained".into(),
        runtime_generation: 3,
        revision: 4,
        recovery_eligible: true,
        active_work: false,
        managed_guidance_revision: 1,
        managed_context_eligible: true,
    };
    let observations = RefCell::new(Vec::new());
    let mut counts = ReconcileCounts::default();
    for (result, attempts) in [(Ok(false), 0), (Ok(true), 1), (Err("unknown"), 2)] {
        maintain_attached_connection(
            &candidate, Some((2, "origin")), &mut counts,
            || {
                observations.borrow_mut().push("resolve");
                ready(Some("input"))
            },
            |_| -> std::future::Ready<bool> { panic!("migration may not read readiness") },
            |observed, desired| {
                assert_eq!(observed.agent_id.as_str(), "original-agent");
                assert_eq!(desired, 2);
                observations.borrow_mut().push("throttle");
                true
            },
            |desired, origin| {
                assert_eq!((desired, origin), (2, Some("origin")));
                observations.borrow_mut().push("refresh");
                ready(result)
            },
        ).await;
        assert_eq!(observations.take(), ["resolve", "throttle", "refresh"]);
        assert_eq!(counts.transport_attempts, attempts);
    }
    maintain_attached_connection(
        &candidate, Some((2, "origin")), &mut counts,
        || -> std::future::Ready<Option<&str>> { panic!("at the cap, do no runtime reads") },
        |_| ready(false), |_, _| false, |_, _| ready(Ok::<_, &str>(false)),
    ).await;
    assert_eq!(counts.context_deferred, 1);
    assert_eq!(counts.context_checks, 3);
    assert_eq!(counts.transport_attempts, 2);
}

#[tokio::test(start_paused = true)]
async fn scoped_sweep_entries_keep_page_and_wake_order() {
    use std::{sync::Mutex, time::Duration};

    use cma_sandbox_ops::agent_worker::reconcile::{
        driver::{connection_owner_probe, reconcile_scoped_connection_slice,
                 reconcile_scoped_connections, ConnectionSweepPort},
        page::read_connection_page,
        sweep::{ConnectionSweep, ConnectionVisitPort, ReconcileCounts},
    };
    use layer2_core::{
        agent_ownership::{DuePage, ForeignReconciliationOwners, OwnershipCoordinator,
                          ScopedCandidate, ScopedCursor, WorkScope},
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError, MAX_PAGE_SIZE},
        AgentId, SandboxId,
    };
    use tokio::time::Instant;

    struct Recorder<'a> {
        scope: WorkScope<'a>,
        rows: Vec<&'static str>,
        slow: bool,
        failure: bool,
        next: Option<&'static str>,
        calls: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl ConnectionVisitPort for Recorder<'_> {
        fn requested(&self, _: &AgentConnectionRecoveryCandidate) -> bool { false }

        fn foreign_deadline(
            &self, _: &mut ForeignReconciliationOwners, id: &AgentId,
        ) -> Option<Instant> {
            self.calls.lock().unwrap().push(format!("owner {id}"));
            None
        }

        async fn reconcile(
            &self,
            candidate: AgentConnectionRecoveryCandidate,
            counts: &mut ReconcileCounts,
            deadline: Option<Instant>,
        ) -> Result<(), SandboxStoreError> {
            assert!(deadline.is_none());
            self.calls.lock().unwrap().push(format!("visit {}", candidate.agent_id));
            if self.slow {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            counts.scheduled += 1;
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl ConnectionSweepPort for Recorder<'_> {
        fn scope(&self) -> &WorkScope<'_> { &self.scope }
        fn ownership(&self) -> Option<&OwnershipCoordinator> { None }
        fn defer_foreign_reconciliation(&self) -> bool { panic!("absent coordinator") }
        fn skip_ownership(&self, _: &AgentConnectionRecoveryCandidate) -> bool {
            panic!("absent coordinator may not check its roster")
        }
        fn migration_configured(&self) -> bool { false }
        fn set_foreign_wake(&self, earliest: Option<Instant>) {
            assert!(earliest.is_none());
            self.calls.lock().unwrap().push("wake".into());
        }

        async fn read_store_page(
            &self, after: Option<ScopedCursor<AgentId>>, limit: u16,
        ) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError> {
            let after = after.as_ref().map(|cursor| {
                assert_eq!(cursor.placement_revision, 7);
                cursor.after.as_str()
            });
            self.calls.lock().unwrap().push(format!("page {limit} {after:?}"));
            if self.failure {
                return Err(SandboxStoreError::Unavailable("page read".into()));
            }
            let shard = self.scope.buckets[0];
            let candidates = self.rows.iter().copied()
                .filter(|id| after.is_none_or(|after| *id > after))
                .map(|id| ScopedCandidate {
                    placement_revision: 7,
                    shard_id: shard,
                    sandbox_id: SandboxId("sandbox".into()),
                    id: AgentConnectionRecoveryCandidate {
                        agent_id: AgentId(id.into()),
                        sandbox_id: SandboxId("sandbox".into()),
                        conversation_id: "retained".into(),
                        runtime_generation: 3,
                        revision: 4,
                        recovery_eligible: true,
                        active_work: false,
                        managed_guidance_revision: 0,
                        managed_context_eligible: false,
                    },
                }).collect();
            let next = self.next.filter(|next| after.is_none_or(|after| *next > after))
                .map(|id| ScopedCursor { placement_revision: 7, after: AgentId(id.into()) });
            Ok(DuePage { candidates, next })
        }
    }

    let shard = layer2_core::sandbox_shard_id("sandbox");
    let recorder = |buckets, slow, failure, next| Recorder {
        scope: WorkScope {
            member_instance_id: "member",
            protocol: 4,
            placement_revision: 7,
            buckets,
        },
        rows: vec!["first", "second", "third"],
        slow, failure, next,
        calls: Mutex::default(),
    };
    let none = recorder(&[], false, false, None);
    assert_eq!(reconcile_scoped_connections(&none).await.unwrap(), 0);
    assert_eq!(none.calls.into_inner().unwrap(), ["wake"]);

    let buckets = [shard];
    let full = recorder(&buckets[..], false, false, None);
    assert_eq!(reconcile_scoped_connections(&full).await.unwrap(), 3);
    let calls = full.calls.into_inner().unwrap();
    assert_eq!(calls[0], format!("page {MAX_PAGE_SIZE} None"));
    assert_eq!(&calls[1..], [
        "owner first", "visit first", "owner second", "visit second",
        "owner third", "visit third", "wake",
    ]);

    let partial = recorder(&buckets[..], true, false, None);
    let mut sweep = ConnectionSweep::default();
    assert!(!reconcile_scoped_connection_slice(&partial, &mut sweep).await.unwrap());
    assert_eq!(sweep.cursor(), Some("first"));
    assert_eq!(*partial.calls.lock().unwrap(), ["page 32 None", "owner first", "visit first"]);
    assert!(!reconcile_scoped_connection_slice(&partial, &mut sweep).await.unwrap());
    assert_eq!(sweep.cursor(), Some("second"));
    assert!(reconcile_scoped_connection_slice(&partial, &mut sweep).await.unwrap());
    assert_eq!(sweep.visited(), (0, 0));
    assert_eq!(partial.calls.into_inner().unwrap(), [
        "page 32 None", "owner first", "visit first",
        "page 32 Some(\"first\")", "owner second", "visit second",
        "page 32 Some(\"second\")", "owner third", "visit third", "wake",
    ]);

    let failed = recorder(&buckets[..], false, true, None);
    assert!(matches!(
        reconcile_scoped_connections(&failed).await,
        Err(SandboxStoreError::Unavailable(detail)) if detail == "page read"
    ));
    assert_eq!(failed.calls.into_inner().unwrap(), [format!("page {MAX_PAGE_SIZE} None")]);

    let roster = recorder(&buckets[..], false, false, None);
    let page = read_connection_page(roster.scope(), None, 3, |after, limit| {
        roster.read_store_page(after, limit)
    }).await.unwrap();
    let mut observed = Vec::new();
    let selected = connection_owner_probe(&page, |candidate| {
        observed.push(candidate.agent_id.to_string());
        candidate.agent_id.as_str() == "second"
    });
    assert_eq!(observed, ["first", "second", "third"]);
    assert_eq!(selected.iter().map(|id| id.as_str()).collect::<Vec<_>>(), ["first", "third"]);
}

#[tokio::test]
async fn connection_custody_keeps_original_before_park() {
    use std::{cell::Cell, future::{poll_fn, ready}, sync::Arc, time::Duration};

    use cma_sandbox_ops::agent_worker::reconcile::{
        ownership::qualify_connection_custody, sweep::ReconcileCounts,
    };
    use layer2_core::{
        agent_ownership::{
            test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION,
        },
        sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        sandbox_shard_id, AgentId, SandboxId,
    };
    use tokio::time::Instant;

    let sandbox = SandboxId("sandbox".into());
    let agent = AgentId("agent".into());
    let store = Arc::new(MemoryOwnershipStore::default());
    store.set_parent(agent.clone(), sandbox.clone());
    let coordinator = OwnershipCoordinator::register(
        store,
        Member {
            instance_id: "worker".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
    ).await.unwrap();
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[sandbox_shard_id(sandbox.as_str())],
        placement_revision: 7,
    };
    let candidate = AgentConnectionRecoveryCandidate {
        agent_id: agent.clone(),
        sandbox_id: sandbox.clone(),
        conversation_id: "retained".into(),
        runtime_generation: 3,
        revision: 4,
        recovery_eligible: true,
        active_work: false,
        managed_guidance_revision: 0,
        managed_context_eligible: false,
    };
    let mut counts = ReconcileCounts::default();
    let skip_reads = Cell::new(0);
    let skip = |value| {
        skip_reads.set(skip_reads.get() + 1);
        value
    };
    let earliest = Instant::now() + Duration::from_secs(1);
    assert!(matches!(
        qualify_connection_custody(
            None, &scope, &candidate, &mut counts, Some(earliest),
            || panic!("no coordinator"), poll_fn(|_| panic!("no coordinator")),
        ).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(qualify_connection_custody(
        Some(&coordinator), &scope, &candidate, &mut counts, Some(earliest),
        || skip(true), poll_fn(|_| panic!("skip before park")),
    ).await.unwrap().is_none());
    assert_eq!(counts.ownership_skipped, 1);
    assert_eq!(counts.recovery_deferred, 1);
    assert_eq!(counts.foreign_ownership_deferred, 0);

    assert!(qualify_connection_custody(
        Some(&coordinator), &scope, &candidate, &mut counts, Some(earliest),
        || skip(false), poll_fn(|_| panic!("foreign owner before park")),
    ).await.unwrap().is_none());
    assert_eq!(counts.foreign_ownership_deferred, 1);
    assert_eq!(counts.earliest_foreign_deadline, Some(earliest));
    assert!(qualify_connection_custody(
        Some(&coordinator), &scope, &candidate, &mut counts, None,
        || skip(false), ready(Ok(true)),
    ).await.unwrap().is_none());
    assert_eq!(counts.ownership_skipped, 2);
    assert_eq!(counts.ownership_attempted, 0);
    assert!(matches!(
        qualify_connection_custody(
            Some(&coordinator), &scope, &candidate, &mut counts, None,
            || skip(false), ready(Err(SandboxStoreError::Unavailable("park read".into()))),
        ).await,
        Err(SandboxStoreError::Unavailable(detail)) if detail == "park read"
    ));
    assert_eq!(counts.ownership_attempted, 0);
    let admitted = qualify_connection_custody(
        Some(&coordinator), &scope, &candidate, &mut counts, None,
        || skip(false), ready(Ok(false)),
    ).await.unwrap().unwrap();
    assert_eq!(admitted.token.agent_id, agent);
    assert_eq!(admitted.placement_target().unwrap().sandbox_id, sandbox);
    assert_eq!(counts.ownership_attempted, 1);
    assert_eq!(skip_reads.get(), 5);
}

#[tokio::test]
async fn connection_candidate_keeps_maintenance_and_retained_recovery_disjoint() {
    use std::sync::Mutex;

    use cma_sandbox_ops::agent_worker::{
        capacity_reconnect_rules::ReconnectAction,
        reconcile::{
            candidate::{reconcile_connection_candidate, ConnectionCandidatePort},
            sweep::ReconcileCounts,
        },
    };
    use layer2_core::{
        agent_ownership::{ScopedCandidate, WorkScope},
        sandbox::{
            agent_capacity_recovery::{ports::RecoveryError, CapacityRecoveryDisposition},
            store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
        },
        AgentId, SandboxId,
    };

    #[derive(Default)]
    struct Recorder {
        attached: bool,
        demand: Option<bool>,
        invalid_retirement: bool,
        capacity: Option<Result<ReconnectAction, RecoveryError>>,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Recorder {
        fn record(&self, call: &'static str) {
            self.calls.lock().unwrap().push(call);
        }
    }

    #[async_trait::async_trait]
    impl ConnectionCandidatePort for Recorder {
        fn attached(&self) -> bool {
            self.record("attached");
            self.attached
        }

        fn clear_demand(&self, agent: &AgentId) {
            assert_eq!(agent.as_str(), "original-agent");
            self.record("clear");
        }

        fn demand_configured(&self) -> bool {
            self.record("demand installed");
            self.demand.is_some()
        }

        fn demand_requested(&self, agent: &AgentId) -> bool {
            assert_eq!(agent.as_str(), "original-agent");
            self.record("demand");
            self.demand.unwrap()
        }

        async fn complete_attached_retirement(&self) -> Result<(), SandboxStoreError> {
            self.record("retirement");
            if self.invalid_retirement {
                Err(SandboxStoreError::Unavailable("retirement".into()))
            } else {
                Ok(())
            }
        }

        async fn maintain(&self, candidate: &AgentConnectionRecoveryCandidate, _: &mut ReconcileCounts) {
            assert_eq!(candidate.agent_id.as_str(), "original-agent");
            self.record("maintenance");
        }

        async fn capacity_reconnect(
            &self, agent: &AgentId,
        ) -> Option<Result<ReconnectAction, RecoveryError>> {
            assert_eq!(agent.as_str(), "original-agent");
            self.record("capacity");
            self.capacity.clone()
        }

        async fn attach_retained(
            &self, candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
        ) -> Result<bool, SandboxStoreError> {
            assert_eq!(candidate.sandbox_id.as_str(), "sandbox");
            assert_eq!(candidate.id.agent_id.as_str(), "original-agent");
            assert_eq!(candidate.id.conversation_id, "retained");
            assert_eq!(candidate.id.runtime_generation, 3);
            assert_eq!(candidate.placement_revision, 7);
            assert_eq!(candidate.shard_id, layer2_core::sandbox_shard_id("sandbox"));
            self.record("attach");
            Ok(true)
        }
    }

    let shard = layer2_core::sandbox_shard_id("sandbox");
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 4,
        placement_revision: 7,
        buckets: &[shard],
    };
    let candidate = AgentConnectionRecoveryCandidate {
        agent_id: AgentId("original-agent".into()),
        sandbox_id: SandboxId("sandbox".into()),
        conversation_id: "retained".into(),
        runtime_generation: 3,
        revision: 4,
        recovery_eligible: true,
        active_work: false,
        managed_guidance_revision: 0,
        managed_context_eligible: false,
    };
    let attached = Recorder { attached: true, ..Default::default() };
    let mut counts = ReconcileCounts::default();
    reconcile_connection_candidate(&attached, &scope, candidate.clone(), &mut counts, true)
        .await.unwrap();
    assert_eq!(attached.calls.into_inner().unwrap(), ["attached", "clear", "retirement", "maintenance"]);

    let maintenance_disabled = Recorder { attached: true, ..Default::default() };
    reconcile_connection_candidate(&maintenance_disabled, &scope, candidate.clone(), &mut counts, false)
        .await.unwrap();
    assert_eq!(maintenance_disabled.calls.into_inner().unwrap(), ["attached", "clear", "retirement"]);

    let failed = Recorder { attached: true, invalid_retirement: true, ..Default::default() };
    assert!(matches!(
        reconcile_connection_candidate(&failed, &scope, candidate.clone(), &mut counts, true).await,
        Err(SandboxStoreError::Unavailable(detail)) if detail == "retirement"
    ));
    assert_eq!(failed.calls.into_inner().unwrap(), ["attached", "clear", "retirement"]);

    let idle = Recorder { demand: Some(false), ..Default::default() };
    reconcile_connection_candidate(&idle, &scope, candidate.clone(), &mut counts, true)
        .await.unwrap();
    assert_eq!(idle.calls.into_inner().unwrap(), ["attached", "demand installed", "demand"]);
    assert_eq!(counts.recovery_deferred, 1);

    let ineligible = Recorder { demand: Some(true), ..Default::default() };
    let mut paused = candidate.clone();
    paused.recovery_eligible = false;
    reconcile_connection_candidate(&ineligible, &scope, paused, &mut counts, true)
        .await.unwrap();
    assert_eq!(ineligible.calls.into_inner().unwrap(), ["attached", "demand installed"]);

    for (reply, attach, scheduled) in [
        (None, true, 1),
        (Some(Ok(ReconnectAction::Ordinary { expected_revision: 4 })), true, 1),
        (Some(Ok(ReconnectAction::Ordinary { expected_revision: 5 })), false, 0),
        (Some(Ok(ReconnectAction::Recovered)), false, 1),
        (Some(Ok(ReconnectAction::Deferred)), false, 0),
        (Some(Err(RecoveryError::InvalidEvidence)), false, 0),
        (Some(Err(RecoveryError::Unavailable)), false, 0),
        (Some(Err(RecoveryError::Disabled)), false, 0),
        (Some(Err(RecoveryError::Unauthorized)), false, 0),
        (Some(Err(RecoveryError::Conflict)), false, 0),
        (Some(Err(RecoveryError::WorkspaceCapacityFull { limit: 1, live: 1 })), false, 0),
        (Some(Err(RecoveryError::Disposition(CapacityRecoveryDisposition::SourceChanged))), false, 0),
    ] {
        let recorder = Recorder { capacity: reply, ..Default::default() };
        let mut counts = ReconcileCounts::default();
        reconcile_connection_candidate(&recorder, &scope, candidate.clone(), &mut counts, true)
            .await.unwrap();
        let mut expected = vec!["attached", "demand installed", "capacity"];
        if attach {
            expected.push("attach");
        }
        assert_eq!(recorder.calls.into_inner().unwrap(), expected);
        assert_eq!(counts.scheduled, scheduled);
        assert_eq!(counts.recovery_deferred, 1 - scheduled as u64);
    }
}
