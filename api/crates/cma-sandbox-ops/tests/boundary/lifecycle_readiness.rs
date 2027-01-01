use cma_sandbox_ops::lifecycle_readiness_rules::*;

#[test]
fn lifecycle_takeover_retry_rule() {
    assert_eq!(lifecycle_takeover_retry(0, true), Some(100));
    assert_eq!(lifecycle_takeover_retry(1, true), Some(250));
    assert_eq!(lifecycle_takeover_retry(2, true), None);
    assert_eq!(lifecycle_takeover_retry(0, false), None);
}
#[test]
fn lifecycle_readiness_delay_rule() {
    assert_eq!(lifecycle_readiness_delay(0), 25);
    assert_eq!(lifecycle_readiness_delay(2), 25);
    assert_eq!(lifecycle_readiness_delay(3), 100);
    assert_eq!(lifecycle_readiness_delay(9), 100);
    assert_eq!(lifecycle_readiness_delay(10), 500);
    assert_eq!(lifecycle_readiness_delay(u64::MAX), 500);
}
#[test]
fn lifecycle_public_allocation_rule() {
    assert!(lifecycle_public_allocation(true, true, true));
    assert!(!lifecycle_public_allocation(false, true, true));
    assert!(!lifecycle_public_allocation(true, false, true));
    assert!(!lifecycle_public_allocation(true, true, false));
}
#[test]
fn lifecycle_public_initial_rule() {
    assert!(lifecycle_public_initial(true, false, true));
    assert!(!lifecycle_public_initial(true, true, true));
    assert!(!lifecycle_public_initial(false, false, true));
    assert!(!lifecycle_public_initial(true, false, false));
}
#[test]
fn lifecycle_parent_readiness_rule() {
    assert_eq!(
        lifecycle_parent_readiness(true, Some(true)),
        ParentReadiness::Ready
    );
    assert_eq!(
        lifecycle_parent_readiness(true, Some(false)),
        ParentReadiness::Pending
    );
    assert_eq!(
        lifecycle_parent_readiness(true, None),
        ParentReadiness::List
    );
    assert_eq!(
        lifecycle_parent_readiness(false, Some(true)),
        ParentReadiness::Pending
    );
    assert_eq!(
        lifecycle_parent_readiness(false, None),
        ParentReadiness::Pending
    );
}
#[test]
fn lifecycle_commit_rule() {
    assert!(lifecycle_commit(
        b"0123456789abcdefABCDEF0123456789abcdefAB"
    ));
    assert!(lifecycle_commit(&[b'A'; 64]));
    assert!(!lifecycle_commit(&[b'G'; 40]));
    assert!(!lifecycle_commit(&[b'a'; 39]));
    assert!(!lifecycle_commit(&[b'a'; 65]));
}

#[tokio::test(start_paused = true)]
async fn takeover_scan_retries_only_temporary_failure() {
    use cma_sandbox_ops::lifecycle_takeover::scan_with_retry;
    use layer2_core::StoreError;
    use std::{future::ready, time::Duration};
    use tokio::time::Instant;

    let beginning = Instant::now();
    let mut observed = Vec::new();
    let result = scan_with_retry(|| {
        observed.push(beginning.elapsed());
        ready(match observed.len() {
            1 => Err(StoreError::Unavailable("initial read".into())),
            2 => Err(StoreError::Malformed("invalid custody record".into())),
            _ => Ok(()),
        })
    })
    .await;

    assert!(
        matches!(result, Err(StoreError::Malformed(detail)) if detail == "invalid custody record")
    );
    assert_eq!(observed, [Duration::ZERO, Duration::from_millis(100)]);
}

#[test]
fn workspace_and_sandbox_observation_rules() {
    use SandboxObservation::*;
    use WorkspaceObservation::*;

    assert_eq!(
        workspace_observation(false, Some(b"sandbox_create_timeout")),
        ObserveParent
    );
    assert_eq!(
        workspace_observation(true, Some(b"sandbox_create_timeout")),
        ColdSandboxTimeout
    );
    assert_eq!(
        workspace_observation(true, Some(b"sandbox_create_timeout_extra")),
        WorkspaceFailure
    );
    assert_eq!(
        workspace_observation(true, Some(b"repository_missing")),
        RepositoryFailure
    );
    assert_eq!(
        workspace_observation(true, Some(b"repository")),
        WorkspaceFailure
    );
    assert_eq!(workspace_observation(true, None), WorkspaceFailure);

    assert_eq!(
        sandbox_observation(Some("original"), "original", false),
        Accepted
    );
    assert_eq!(
        sandbox_observation(Some("foreign"), "original", true),
        WorkspaceBelongsToAnotherSandbox
    );
    assert_eq!(sandbox_observation(None, "original", true), SandboxFailed);

    assert_eq!(first_ready_workspace(&[]), None);
    assert_eq!(first_ready_workspace(&[false, false]), None);
    assert_eq!(first_ready_workspace(&[false, true, true]), Some(1));
    assert_eq!(first_ready_workspace(&[true, true]), Some(0));
}

#[test]
fn parent_wait_claim_caps_only_the_longer_budgets() {
    use cma_sandbox_ops::lifecycle_parent_progress::lifecycle_claim_wait;
    assert_eq!(lifecycle_claim_wait(0), 0);
    assert_eq!(lifecycle_claim_wait(179_999_999_999), 179_999_999_999);
    assert_eq!(lifecycle_claim_wait(180_000_000_000), 180_000_000_000);
    assert_eq!(lifecycle_claim_wait(180_000_000_001), 180_000_000_000);
    assert_eq!(lifecycle_claim_wait(u128::MAX), 180_000_000_000);
}

#[test]
fn parent_progress_qualifies_each_original_observation() {
    use cma_sandbox_domain::status::SandboxStatus::{Active, Provisioning};
    use cma_sandbox_ops::lifecycle_parent_progress::{lifecycle_parent_progress, ParentProgress};

    let neither = ParentProgress {
        sandbox: false,
        credential: false,
    };
    let runtime_only = ParentProgress {
        sandbox: true,
        credential: false,
    };
    let credential_only = ParentProgress {
        sandbox: false,
        credential: true,
    };
    let both = ParentProgress {
        sandbox: true,
        credential: true,
    };
    assert_eq!(
        lifecycle_parent_progress(neither, Provisioning, false, false),
        neither
    );
    assert_eq!(
        lifecycle_parent_progress(neither, Provisioning, true, false),
        runtime_only
    );
    assert_eq!(
        lifecycle_parent_progress(neither, Provisioning, false, true),
        credential_only
    );
    assert_eq!(
        lifecycle_parent_progress(neither, Active, false, false),
        both
    );
    assert_eq!(
        lifecycle_parent_progress(credential_only, Active, false, false),
        runtime_only
    );
    assert_eq!(
        lifecycle_parent_progress(runtime_only, Active, false, false),
        credential_only
    );
    assert_eq!(lifecycle_parent_progress(both, Active, true, true), neither);
}

#[test]
fn parent_wait_routes_the_actual_claim_and_final_reads() {
    use cma_sandbox_ops::lifecycle_parent_progress::{
        parent_claim_route, parent_final_route, ParentClaimObservation, ParentClaimRoute,
        ParentFinalObservation, ParentFinalRoute,
    };

    assert!(matches!(
        parent_claim_route(
            ParentClaimObservation::<&str, _>::TemporarilyUnavailable("original"),
            false,
        ),
        ParentClaimRoute::Propagate("original")
    ));
    assert!(matches!(
        parent_claim_route(
            ParentClaimObservation::<&str, _>::TemporarilyUnavailable("original"),
            true,
        ),
        ParentClaimRoute::RetryAfterClaim
    ));
    assert!(matches!(
        parent_claim_route(ParentClaimObservation::<&str, &str>::TimedOut, false,),
        ParentClaimRoute::Unavailable
    ));
    assert!(matches!(
        parent_claim_route(ParentClaimObservation::<&str, &str>::TimedOut, true,),
        ParentClaimRoute::RetryAfterClaim
    ));
    assert!(matches!(
        parent_claim_route(
            ParentClaimObservation::<&str, _>::Refused("original refusal"),
            true,
        ),
        ParentClaimRoute::Propagate("original refusal")
    ));
    assert!(matches!(
        parent_final_route(ParentFinalObservation::<_, &str>::Ready("workspace")),
        ParentFinalRoute::Ready("workspace")
    ));
    assert!(matches!(
        parent_final_route(ParentFinalObservation::<&str, _>::Refused(
            "original refusal"
        )),
        ParentFinalRoute::Propagate("original refusal")
    ));
    for observation in [
        ParentFinalObservation::<&str, &str>::TemporarilyUnavailable,
        ParentFinalObservation::Pending,
        ParentFinalObservation::TimedOut,
    ] {
        assert!(matches!(
            parent_final_route(observation),
            ParentFinalRoute::ReadinessTimeout
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn parent_wait_keeps_original_budget_and_signal_order() {
    use std::{sync::Mutex, time::Duration};

    use cma_sandbox_ops::{
        agent_lifecycle_readiness::Observation,
        lifecycle_parent_wait::{wait_for_parent_workspace, ParentReadinessPort},
    };
    use layer2_core::WorkspaceId;
    use tokio::{sync::Notify, time::Instant};

    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    enum Error {
        Unavailable,
        Refused,
        Deadline,
    }

    struct Recorder {
        budget: Duration,
        failure: Option<Error>,
        observe_delay: Duration,
        calls: Mutex<Vec<(&'static str, Duration)>>,
        started: Instant,
        notification: Notify,
    }

    impl Recorder {
        fn record(&self, action: &'static str) {
            self.calls
                .lock()
                .unwrap()
                .push((action, self.started.elapsed()));
        }
    }

    #[async_trait::async_trait]
    impl ParentReadinessPort for Recorder {
        type Error = Error;

        async fn budget(&self) -> Result<Duration, Self::Error> {
            self.record("budget");
            Ok(self.budget)
        }

        fn readiness_signal(&self) -> Option<&Notify> {
            self.record("signal");
            Some(&self.notification)
        }

        async fn observe(&self) -> Result<Observation, Self::Error> {
            self.record("observe");
            if self.observe_delay != Duration::ZERO {
                tokio::time::sleep(self.observe_delay).await;
            }
            Err(self.failure.unwrap_or(Error::Unavailable))
        }

        async fn ready_workspace(
            &self,
            _: Observation,
        ) -> Result<Option<WorkspaceId>, Self::Error> {
            panic!("the authentic parent observation failed")
        }

        async fn report_sandbox_ready(&self) -> Result<(), Self::Error> {
            panic!("the authentic parent observation failed")
        }

        async fn report_key_ready(&self) -> Result<(), Self::Error> {
            panic!("the authentic parent observation failed")
        }

        fn is_unavailable(&self, error: &Self::Error) -> bool {
            *error == Error::Unavailable
        }

        fn unavailable(&self) -> Self::Error {
            Error::Unavailable
        }
        fn readiness_timeout(&self) -> Self::Error {
            Error::Deadline
        }
    }

    let recorder = |budget_secs, delay_secs, failure| Recorder {
        budget: Duration::from_secs(budget_secs),
        failure,
        observe_delay: Duration::from_secs(delay_secs),
        calls: Mutex::default(),
        started: Instant::now(),
        notification: Notify::new(),
    };
    let zero = Duration::ZERO;
    let seen = |recorder: Recorder| recorder.calls.into_inner().unwrap();
    let refused = recorder(3, 0, Some(Error::Refused));
    assert_eq!(
        wait_for_parent_workspace(&refused).await,
        Err(Error::Refused)
    );
    assert_eq!(
        seen(refused),
        [("budget", zero), ("signal", zero), ("observe", zero)]
    );

    let early = recorder(600, 601, None);
    assert_eq!(
        wait_for_parent_workspace(&early).await,
        Err(Error::Unavailable)
    );
    assert_eq!(early.started.elapsed(), Duration::from_secs(180));
    assert_eq!(
        seen(early),
        [("budget", zero), ("signal", zero), ("observe", zero)]
    );

    let expired = recorder(3, 6, None);
    assert_eq!(
        wait_for_parent_workspace(&expired).await,
        Err(Error::Deadline)
    );
    assert_eq!(expired.started.elapsed(), Duration::from_secs(5));
    assert_eq!(
        seen(expired),
        [
            ("budget", zero),
            ("signal", zero),
            ("observe", zero),
            ("observe", Duration::from_secs(3)),
        ]
    );

    let final_only = recorder(0, 0, Some(Error::Refused));
    assert_eq!(
        wait_for_parent_workspace(&final_only).await,
        Err(Error::Refused)
    );
    assert_eq!(seen(final_only), [("budget", zero), ("observe", zero)]);
}

#[test]
fn lifecycle_callback_distinguishes_unknown_cleared_and_observed() {
    use cma_sandbox_domain::status::AgentStatus;
    use cma_sandbox_ops::lifecycle_callback_rules::{
        lifecycle_callback, LifecycleCallback, LifecycleCallbackRead,
    };
    assert_eq!(
        lifecycle_callback(LifecycleCallbackRead::Unknown),
        LifecycleCallback::Unknown
    );
    assert_eq!(
        lifecycle_callback(LifecycleCallbackRead::Missing),
        LifecycleCallback::Clear
    );
    assert_eq!(
        lifecycle_callback(LifecycleCallbackRead::Observed {
            status: AgentStatus::Deleted,
            agent_id: "gone",
        }),
        LifecycleCallback::Clear
    );
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
    ] {
        assert_eq!(
            lifecycle_callback(LifecycleCallbackRead::Observed {
                status,
                agent_id: "recorded-agent",
            }),
            LifecycleCallback::Format("recorded-agent")
        );
    }
}

#[tokio::test]
async fn cancellation_requires_original_fence_and_readback() {
    use cma_sandbox_ops::lifecycle_cancel_driver::{
        cancel_unallocated, LifecycleCancelError as Error,
    };
    use std::{collections::VecDeque, sync::Mutex};

    #[derive(Debug, PartialEq, Eq, Clone)]
    struct Record {
        fence: Option<u64>,
        status: &'static str,
        sandbox: Option<&'static str>,
        agent: Option<&'static str>,
    }

    struct Effects {
        grants: (bool, bool),
        enabled: bool,
        reads: Mutex<VecDeque<Result<Option<Record>, ()>>>,
        written: Result<bool, ()>,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Effects {
        async fn run(&self) -> Result<Record, Error> {
            self.calls.lock().unwrap().push("grants");
            cancel_unallocated(
                self.grants,
                || async {
                    self.calls.lock().unwrap().push("read");
                    self.reads.lock().unwrap().pop_front().unwrap()
                },
                |record| record.fence.as_ref(),
                || {
                    self.calls.lock().unwrap().push("enabled");
                    self.enabled
                },
                |record| async move {
                    self.calls.lock().unwrap().push("cancel");
                    assert_eq!(record.fence, Some(47));
                    assert_eq!(record.status, "queued");
                    self.written
                },
                |record| (record.status, record.sandbox, record.agent),
            )
            .await
        }
    }

    let original = Record {
        fence: Some(47),
        status: "queued",
        sandbox: None,
        agent: None,
    };
    let failed = Record {
        status: "failed",
        ..original.clone()
    };
    let setup = |first, second| Effects {
        grants: (true, true),
        enabled: true,
        reads: Mutex::new(VecDeque::from([first, second])),
        written: Ok(true),
        calls: Mutex::default(),
    };
    let missing = || setup(Ok(None), Ok(None));
    let pending = || setup(Ok(Some(original.clone())), Ok(None));
    let after_write = || ["grants", "read", "enabled", "cancel"];
    let complete = || ["grants", "read", "enabled", "cancel", "read"];

    for grants in [(true, false), (false, true), (false, false)] {
        let effects = Effects {
            grants,
            ..missing()
        };
        assert_eq!(effects.run().await, Err(Error::Forbidden));
        assert_eq!(effects.calls.into_inner().unwrap(), ["grants"]);
    }
    for (first, expected) in [
        (Ok(None), Error::NotFound),
        (Err(()), Error::Unavailable),
        (
            Ok(Some(Record {
                fence: None,
                ..original.clone()
            })),
            Error::MissingFence,
        ),
    ] {
        let effects = setup(first, Ok(None));
        assert_eq!(effects.run().await, Err(expected));
        assert_eq!(effects.calls.into_inner().unwrap(), ["grants", "read"]);
    }
    let disabled = Effects {
        enabled: false,
        ..pending()
    };
    assert_eq!(disabled.run().await, Err(Error::Unavailable));
    assert_eq!(
        disabled.calls.into_inner().unwrap(),
        ["grants", "read", "enabled"]
    );
    for (written, expected) in [
        (Ok(false), Error::AllocationStarted),
        (Err(()), Error::Unavailable),
    ] {
        let effects = Effects {
            written,
            ..pending()
        };
        assert_eq!(effects.run().await, Err(expected));
        assert_eq!(effects.calls.into_inner().unwrap(), after_write());
    }
    for second in [
        Err(()),
        Ok(None),
        Ok(Some(original.clone())),
        Ok(Some(Record {
            sandbox: Some("s"),
            ..failed.clone()
        })),
        Ok(Some(Record {
            agent: Some("a"),
            ..failed.clone()
        })),
    ] {
        let effects = setup(Ok(Some(original.clone())), second);
        assert_eq!(effects.run().await, Err(Error::Unavailable));
        assert_eq!(effects.calls.into_inner().unwrap(), complete());
    }
    let effects = setup(Ok(Some(original)), Ok(Some(failed.clone())));
    assert_eq!(effects.run().await, Ok(failed));
    assert_eq!(effects.calls.into_inner().unwrap(), complete());
}

#[test]
fn lifecycle_receipt_preserves_original_http_edges() {
    use axum::http::StatusCode;
    use cma_sandbox_ops::lifecycle_receipt_rules::{
        lifecycle_preparation_lookup, lifecycle_receipt_fields, lifecycle_stored_status,
    };

    assert_eq!(
        lifecycle_receipt_fields(false, None, Some("agent"), None),
        Some(("ready", 200))
    );
    assert_eq!(
        lifecycle_receipt_fields(false, Some("error"), Some("agent"), None),
        Some(("failed", 409))
    );
    assert_eq!(
        lifecycle_receipt_fields(true, Some("error"), Some("agent"), None),
        Some(("failed", 429))
    );
    assert_eq!(
        lifecycle_receipt_fields(true, None, None, Some(503)),
        Some(("failed", 503))
    );
    assert_eq!(lifecycle_receipt_fields(false, None, None, Some(503)), None);
    for stored in i32::from(i16::MIN)..=i32::from(u16::MAX) {
        let old = u16::try_from(stored)
            .ok()
            .and_then(|value| StatusCode::from_u16(value).ok())
            .map(|code| code.as_u16());
        assert_eq!(lifecycle_stored_status(stored), old);
    }
    for stored in [i32::MIN, i32::MAX, 65_636] {
        assert_eq!(lifecycle_stored_status(stored), None);
    }
    assert!(lifecycle_preparation_lookup(
        "failed",
        Some("generic"),
        "generic"
    ));
    assert!(!lifecycle_preparation_lookup(
        "failed",
        Some("other"),
        "generic"
    ));
    assert!(!lifecycle_preparation_lookup(
        "ready",
        Some("generic"),
        "generic"
    ));
    assert!(!lifecycle_preparation_lookup("failed", None, "generic"));
}

#[test]
fn lifecycle_routing_keeps_the_original_member_and_token() {
    use cma_sandbox_ops::lifecycle_route_rules::{
        lifecycle_child_admission, lifecycle_route_member, lifecycle_routing_effect,
        LifecycleRoutingEffect,
    };

    assert_eq!(
        lifecycle_route_member(Some("member"), Some("fixture")),
        Some("member")
    );
    assert_eq!(lifecycle_route_member(Some(""), Some("fixture")), Some(""));
    assert_eq!(
        lifecycle_route_member(None, Some("fixture")),
        Some("fixture")
    );
    assert_eq!(lifecycle_route_member(None, None), None);
    assert_eq!(lifecycle_child_admission(None, "lease"), None);
    assert_eq!(lifecycle_child_admission(Some(""), "lease"), Some("lease"));
    assert_eq!(lifecycle_child_admission(Some("member"), ""), Some(""));
    assert_eq!(
        lifecycle_routing_effect(None::<u64>),
        LifecycleRoutingEffect::Unscoped
    );
    assert_eq!(
        lifecycle_routing_effect(Some(41u64)),
        LifecycleRoutingEffect::Scoped(41)
    );
    assert_eq!(
        lifecycle_routing_effect(Some(72u64)),
        LifecycleRoutingEffect::Scoped(72)
    );
}

#[tokio::test(start_paused = true)]
async fn existing_sandbox_keeps_original_authority_and_workspace() {
    use cma_sandbox_domain::status::WorkspaceStatus;
    use cma_sandbox_ops::existing_sandbox_driver::{
        observe_existing_sandbox, wait_for_existing_workspace,
        ExistingSandboxError as SandboxError, ExistingWorkspaceError as WorkspaceError,
    };
    use std::{
        future::{pending, ready},
        time::Duration,
    };
    use tokio::time::Instant;

    assert_eq!(
        observe_existing_sandbox(None, true, |_| -> std::future::Ready<Result<u64, u8>> {
            panic!("missing identity must not authorize")
        })
        .await,
        Err(SandboxError::Missing)
    );
    for (machine, authorization, expected) in [
        (true, Err(7), Err(SandboxError::Refused(7))),
        (true, Ok(42), Err(SandboxError::MachineConflict)),
        (false, Ok(42), Ok(42)),
    ] {
        let mut reads = Vec::new();
        let observed = observe_existing_sandbox(Some("requested"), machine, |id| {
            reads.push(id);
            ready(authorization)
        })
        .await;
        assert_eq!(observed, expected);
        assert_eq!(reads, ["requested"]);
    }
    let supplied_empty = observe_existing_sandbox(Some(""), false, |id| {
        assert!(id.is_empty());
        ready(Err::<u64, u8>(9))
    })
    .await;
    assert_eq!(supplied_empty, Err(SandboxError::Refused(9)));

    let start = Instant::now();
    let mut reads = Vec::new();
    let ready_workspace = wait_for_existing_workspace(|| {
        reads.push(start.elapsed());
        ready(Ok::<_, u8>(if reads.len() == 1 {
            WorkspaceStatus::Preparing
        } else {
            WorkspaceStatus::Ready
        }))
    })
    .await;
    assert_eq!(ready_workspace, Ok(()));
    assert_eq!(reads, [Duration::ZERO, Duration::from_millis(25)]);
    for status in [
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        assert_eq!(
            wait_for_existing_workspace(|| ready(Ok::<_, u8>(status))).await,
            Err(WorkspaceError::Failed)
        );
    }
    assert_eq!(
        wait_for_existing_workspace(|| ready(Err::<WorkspaceStatus, u8>(6))).await,
        Err(WorkspaceError::Refused(6))
    );
    let start = Instant::now();
    assert_eq!(
        wait_for_existing_workspace(pending::<Result<WorkspaceStatus, u8>>).await,
        Err(WorkspaceError::TimedOut)
    );
    assert_eq!(start.elapsed(), Duration::from_secs(180));
}

#[tokio::test(start_paused = true)]
async fn existing_sandbox_preparation_keeps_mark_report_and_child_order() {
    use cma_sandbox_domain::status::WorkspaceStatus;
    use cma_sandbox_ops::existing_sandbox_driver::{
        prepare_existing_sandbox, PrepareExistingSandboxError as Error,
    };
    use layer2_core::WorkspaceId;
    use std::{cell::RefCell, future::ready};

    let calls = RefCell::new(Vec::new());
    let expected = WorkspaceId("original-workspace".into());
    let outcome = prepare_existing_sandbox(
        Some("sandbox"),
        "sandbox",
        || {
            calls.borrow_mut().push("mark");
            ready(Ok::<_, u8>(()))
        },
        |(_, _, message)| {
            calls.borrow_mut().push(message);
            ready(Ok(()))
        },
        || {
            calls.borrow_mut().push("create");
            ready(Ok(expected.clone()))
        },
        |actual| {
            assert_eq!(actual, expected);
            calls.borrow_mut().push("read");
            ready(Ok(WorkspaceStatus::Ready))
        },
    )
    .await;
    assert_eq!(outcome, Ok(expected));
    assert_eq!(
        calls.into_inner(),
        [
            "mark",
            "Checking the selected Sandbox",
            "Selected Sandbox is ready",
            "Checking Agent key permissions",
            "Agent inherits the existing Sandbox key permissions",
            "Preparing an empty workspace",
            "create",
            "read",
            "Workspace is ready",
        ]
    );

    let refused = prepare_existing_sandbox(
        Some("foreign"),
        "sandbox",
        || -> std::future::Ready<Result<(), u8>> { panic!("foreign must not mark") },
        |_| ready(Ok(())),
        || ready(Ok(WorkspaceId("unused".into()))),
        |_| ready(Ok(WorkspaceStatus::Ready)),
    )
    .await;
    assert_eq!(refused, Err(Error::OriginalSandboxChanged));
    let refused = prepare_existing_sandbox(
        None,
        "sandbox",
        || ready(Ok::<_, u8>(())),
        |_| ready(Err(7u8)),
        || -> std::future::Ready<Result<WorkspaceId, u8>> { panic!("report refused") },
        |_| ready(Ok(WorkspaceStatus::Ready)),
    )
    .await;
    assert_eq!(refused, Err(Error::Refused(7)));
}

#[tokio::test]
async fn existing_workspace_keeps_original_agent_path_and_order() {
    use cma_sandbox_ops::existing_workspace_agent_driver::{
        provision_existing_workspace_agent, ExistingWorkspaceAgentError,
    };
    use layer2_core::AgentId;
    use std::{cell::RefCell, future::ready};

    for recorded in [None, Some("recorded-agent"), Some("")] {
        let trace = RefCell::new(Vec::new());
        let result = provision_existing_workspace_agent(
            (Some("sandbox"), "sandbox"),
            recorded,
            || {
                trace.borrow_mut().push("sandbox");
                ready(Ok::<_, u8>(()))
            },
            |(_, _, message)| {
                trace.borrow_mut().push(message);
                ready(Ok(()))
            },
            |id| {
                assert_eq!(Some(id.as_str()), recorded);
                trace.borrow_mut().push("read");
                ready(Ok(id))
            },
            (
                || {
                    trace.borrow_mut().push("create");
                    ready(Ok(AgentId("new-agent".into())))
                },
                |id| {
                    assert_eq!(id.as_str(), "new-agent");
                    trace.borrow_mut().push("record");
                    ready(Ok(()))
                },
            ),
            |id| {
                assert_eq!(id.as_str(), recorded.unwrap_or("new-agent"));
                trace.borrow_mut().push("wait");
                ready(Ok(()))
            },
        )
        .await;
        assert_eq!(result, Ok(AgentId(recorded.unwrap_or("new-agent").into())));
        let mut expected = vec![
            "sandbox",
            "Checking the selected Sandbox",
            "Selected Sandbox is ready",
            "Checking the selected workspace",
            "Selected workspace is ready",
            "Checking Agent key permissions",
            "Agent inherits the existing Sandbox key permissions",
            "Starting your Agent",
        ];
        if recorded.is_some() {
            expected.push("read");
        } else {
            expected.extend(["create", "record"]);
        }
        expected.extend(["wait", "Your Agent is ready"]);
        assert_eq!(trace.into_inner(), expected);
    }
    let refused = provision_existing_workspace_agent(
        (Some("foreign"), "sandbox"),
        Some("recorded-agent"),
        || -> std::future::Ready<Result<(), u8>> { panic!("foreign parent must not mark") },
        |_| ready(Ok(())),
        |_| ready(Ok(AgentId("unused".into()))),
        (|| ready(Ok(AgentId("unused".into()))), |_| ready(Ok(()))),
        |_| ready(Ok(())),
    )
    .await;
    assert_eq!(
        refused,
        Err(ExistingWorkspaceAgentError::OriginalSandboxChanged)
    );
}

#[test]
fn contextual_workspace_failure_keeps_original_error() {
    use cma_sandbox_ops::existing_workspace_agent_rules::{
        workspace_failure_route, WorkspaceFailureRoute as Route, WorkspaceServiceFailure as Input,
    };
    for (input, expected) in [
        (Input::MissingWorkspace, Route::Forbidden),
        (Input::MissingAgent, Route::Forbidden),
        (
            Input::WorkspaceNotReady("workspace"),
            Route::Conflict("workspace"),
        ),
        (
            Input::SandboxNotReady("sandbox"),
            Route::Conflict("sandbox"),
        ),
        (Input::LimitReached("limit"), Route::Conflict("limit")),
        (Input::Connection(36), Route::Connect(36)),
        (Input::Other("external"), Route::Delegate("external")),
    ] {
        match (workspace_failure_route(input), expected) {
            (Route::Forbidden, Route::Forbidden) => {}
            (Route::Conflict(actual), Route::Conflict(expected))
            | (Route::Delegate(actual), Route::Delegate(expected)) => assert_eq!(actual, expected),
            (Route::Connect(actual), Route::Connect(expected)) => assert_eq!(actual, expected),
            _ => panic!("unexpected contextual Workspace error projection"),
        }
    }
}

#[tokio::test]
async fn desktop_preparation_keeps_the_original_effects() {
    use cma_sandbox_ops::desktop_prepared_driver::prepare_desktop_agent;
    use std::{cell::RefCell, future::ready};

    let cases = [
        (true, false, false, vec![], Ok(())),
        (true, true, false, vec!["pair"], Ok(())),
        (false, false, false, vec!["wait"], Ok(())),
        (false, true, false, vec!["running", "wait", "ready"], Ok(())),
        (false, true, true, vec!["running", "wait"], Err(9u8)),
    ];
    for (already_ready, desktop, refused, expected, answer) in cases {
        let trace = RefCell::new(Vec::new());
        let result = prepare_desktop_agent(
            already_ready,
            desktop,
            |first, second| {
                assert_eq!(
                    first,
                    (
                        "desktop_preparation",
                        "running",
                        "Preparing the Agent desktop; the first task is retained"
                    )
                );
                assert_eq!(
                    second,
                    (
                        "desktop_preparation",
                        "ready",
                        "Desktop prepared; Live requires an observed frame"
                    )
                );
                trace.borrow_mut().push("pair");
                ready(Ok(()))
            },
            |(phase, status, message)| {
                assert_eq!(phase, "desktop_preparation");
                assert_eq!(
                    message,
                    if status == "running" {
                        "Preparing the Agent desktop; the first task is retained"
                    } else {
                        "Desktop prepared; Live requires an observed frame"
                    }
                );
                trace.borrow_mut().push(status);
                ready(Ok(()))
            },
            || {
                trace.borrow_mut().push("wait");
                ready(if refused { Err(9u8) } else { Ok(()) })
            },
        )
        .await;
        assert_eq!(result, answer);
        assert_eq!(trace.into_inner(), expected);
    }
}

#[test]
fn desktop_parent_image_and_pool_keep_original_evidence() {
    use cma_sandbox_domain::status::AgentStatus;
    use cma_sandbox_ops::{
        desktop_prepared_rules::{
            desktop_agent_ready, desktop_image_admission, desktop_parent, desktop_pool,
            desktop_probe_image, DesktopImageAdmission, DesktopProbe,
        },
        lifecycle_authority_rules::ContextualParent,
        lifecycle_provision_rules::{DesktopImageChoice, LifecyclePool},
    };
    assert_eq!(
        desktop_image_admission(false, Some("original")),
        DesktopImageAdmission::Keep(Some("original"))
    );
    assert_eq!(
        desktop_image_admission(true, Some("original")),
        DesktopImageAdmission::Inspect(Some("original"))
    );
    assert_eq!(
        desktop_image_admission(true, None::<&str>),
        DesktopImageAdmission::Inspect(None)
    );
    assert_eq!(
        desktop_parent(Some("w"), Some("s")),
        ContextualParent::Workspace("w")
    );
    assert_eq!(
        desktop_parent(None, Some("s")),
        ContextualParent::Sandbox("s")
    );
    assert_eq!(desktop_parent(None, None), ContextualParent::NoParent);
    assert_eq!(desktop_pool(None, Some("s"), true), LifecyclePool::Existing);
    assert_eq!(
        desktop_pool(Some("w"), None, false),
        LifecyclePool::Existing
    );
    assert_eq!(desktop_pool(None, None, true), LifecyclePool::Machine);
    assert_eq!(desktop_pool(None, None, false), LifecyclePool::Agent);
    for (probe, workspace, sandbox, expected) in [
        (
            DesktopProbe::Available,
            None,
            None,
            DesktopImageChoice::CapabilityImage,
        ),
        (
            DesktopProbe::Available,
            None,
            Some("s"),
            DesktopImageChoice::RetainedImage,
        ),
        (
            DesktopProbe::Available,
            Some("w"),
            None,
            DesktopImageChoice::RetainedImage,
        ),
        (
            DesktopProbe::Unsupported,
            Some("w"),
            Some("s"),
            DesktopImageChoice::Unsupported,
        ),
        (
            DesktopProbe::TemporarilyUnavailable,
            None,
            None,
            DesktopImageChoice::Unavailable,
        ),
    ] {
        assert_eq!(desktop_probe_image(probe, workspace, sandbox), expected);
    }
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        assert_eq!(
            desktop_agent_ready(status),
            status.is_live() && status != AgentStatus::Starting
        );
    }
}

#[tokio::test(start_paused = true)]
async fn worker_ready_wait_preserves_failure_timeout_and_original_status() {
    use cma_sandbox_domain::status::AgentStatus;
    use cma_sandbox_ops::lifecycle_worker_readiness::{wait_for_worker_agent, WorkerReadyError};
    use std::{
        future::{pending, ready},
        time::Duration,
    };
    use tokio::time::Instant;

    let start = Instant::now();
    let mut calls = Vec::new();
    let ready_agent = wait_for_worker_agent(|| {
        calls.push(start.elapsed());
        ready(Ok::<_, u8>(if calls.len() == 1 {
            AgentStatus::Starting
        } else {
            AgentStatus::Paused
        }))
    })
    .await;
    assert_eq!(ready_agent, Ok(()));
    assert_eq!(calls, [Duration::ZERO, Duration::from_millis(25)]);
    assert_eq!(
        wait_for_worker_agent(|| ready(Ok::<_, u8>(AgentStatus::Failed))).await,
        Err(WorkerReadyError::PreparationFailed),
    );
    assert_eq!(
        wait_for_worker_agent(|| ready(Err::<AgentStatus, _>(9u8))).await,
        Err(WorkerReadyError::Refused(9)),
    );
    let start = Instant::now();
    assert_eq!(
        wait_for_worker_agent(pending::<Result<AgentStatus, u8>>).await,
        Err(WorkerReadyError::TimedOut),
    );
    assert_eq!(start.elapsed(), Duration::from_secs(180));
}

#[test]
fn worker_claim_keeps_exact_fence_and_fresh_evidence() {
    use cma_sandbox_ops::lifecycle_worker_claim_rules::{
        worker_creation_fence, worker_fresh_sandbox, WorkerCreationFence,
    };
    assert!(matches!(
        worker_creation_fence(false, None::<u64>),
        WorkerCreationFence::Legacy
    ));
    assert!(matches!(
        worker_creation_fence(true, Some(41)),
        WorkerCreationFence::CheckEpoch(41)
    ));
    assert!(matches!(
        worker_creation_fence(true, None::<u64>),
        WorkerCreationFence::Malformed
    ));
    assert!(matches!(
        worker_creation_fence(false, Some(41)),
        WorkerCreationFence::Malformed
    ));

    assert!(worker_fresh_sandbox(false, false, false, false, false));
    for evidence in 0..5 {
        let mut fields = [false; 5];
        fields[evidence] = true;
        let [request_sandbox, request_workspace, sandbox, agent, canary] = fields;
        assert!(!worker_fresh_sandbox(
            request_sandbox,
            request_workspace,
            sandbox,
            agent,
            canary
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn worker_renewal_precedes_work_and_wins_simultaneous_loss() {
    use cma_sandbox_ops::lifecycle_worker_renewal::run_with_lifecycle_renewal;
    use std::{
        cell::RefCell,
        future::{pending, ready},
        time::Duration,
    };
    use tokio::time::Instant;

    let beat = Duration::from_secs(1);
    let start = Instant::now();
    let calls = RefCell::new(Vec::new());
    let result = run_with_lifecycle_renewal(
        beat,
        || {
            calls.borrow_mut().push(("renew", start.elapsed()));
            ready(Err::<(), _>("lost before work"))
        },
        || "timed out",
        async { panic!("work was polled before the original lease was renewed") },
    )
    .await;
    assert_eq!(result, Err("lost before work"));
    assert_eq!(calls.into_inner(), [("renew", Duration::ZERO)]);

    let start = Instant::now();
    let calls = RefCell::new(Vec::new());
    let result = run_with_lifecycle_renewal(
        beat,
        || {
            let mut trace = calls.borrow_mut();
            trace.push(("renew", start.elapsed()));
            ready(if trace.len() == 1 {
                Ok(())
            } else {
                Err("lost while running")
            })
        },
        || "timed out",
        async {
            calls.borrow_mut().push(("work", start.elapsed()));
            tokio::time::sleep(beat).await;
            "completed"
        },
    )
    .await;
    assert_eq!(result, Err("lost while running"));
    assert_eq!(
        calls.into_inner(),
        [
            ("renew", Duration::ZERO),
            ("work", Duration::ZERO),
            ("renew", beat),
        ]
    );

    let start = Instant::now();
    let result =
        run_with_lifecycle_renewal(beat, pending::<Result<(), &str>>, || "timed out", async {
            panic!("a hanging initial renewal must not start work")
        })
        .await;
    assert_eq!(result, Err("timed out"));
    assert_eq!(start.elapsed(), Duration::from_secs(2));

    let start = Instant::now();
    let result = run_with_lifecycle_renewal(
        beat,
        || ready(Ok::<_, &str>(())),
        || "timed out",
        ready(Err::<(), _>("work refused")),
    )
    .await;
    assert_eq!(result, Ok(Err("work refused")));
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[test]
fn worker_terminal_preserves_original_refusal_and_fenced_route() {
    use cma_sandbox_ops::lifecycle_worker_terminal_rules::*;
    let original = "original-store";
    assert_eq!(
        worker_failed_bootstrap(Some("generic"), "generic", Some(&original)),
        Some(&original)
    );
    assert_eq!(
        worker_failed_bootstrap(Some("other"), "generic", Some(&original)),
        None
    );
    assert_eq!(
        worker_failed_bootstrap(None, "generic", Some(&original)),
        None
    );
    assert_eq!(
        worker_failed_bootstrap(Some("generic"), "generic", None::<&&str>),
        None
    );
    assert!(worker_quota_requeue(true, Some(&41)));
    assert!(!worker_quota_requeue(false, Some(&41)));
    assert!(!worker_quota_requeue(true, None::<&u64>));
    assert!(matches!(
        worker_failure_receipt(Some((2, 3)), true),
        WorkerFailureReceipt::Quota(Some((2, 3)))
    ));
    assert!(matches!(
        worker_failure_receipt(Some((2, 3)), false),
        WorkerFailureReceipt::Quota(None)
    ));
    assert!(matches!(
        worker_failure_receipt(None::<(u16, u64)>, true),
        WorkerFailureReceipt::Ordinary
    ));
    assert!(matches!(
        worker_failure_fence(Some(47), true),
        WorkerFailureFence::Settle(47)
    ));
    assert!(matches!(
        worker_failure_fence(Some(47), false),
        WorkerFailureFence::ReadAvailability(47)
    ));
    assert!(matches!(
        worker_failure_fence(None::<u64>, true),
        WorkerFailureFence::OperationOnly
    ));
    assert!(matches!(
        worker_failure_fence(None::<u64>, false),
        WorkerFailureFence::OperationOnly
    ));

    for (observation, case) in [
        (WorkerOutcome::Provisioned("agent"), 0),
        (WorkerOutcome::Unavailable, 1),
        (WorkerOutcome::Connection("connection"), 2),
        (WorkerOutcome::Repository("repository"), 3),
        (WorkerOutcome::Terminal("original error"), 4),
    ] {
        match (worker_outcome_route(observation), case) {
            (WorkerOutcomeRoute::Succeed("agent"), 0)
            | (WorkerOutcomeRoute::Retry, 1)
            | (WorkerOutcomeRoute::WaitForConnection("connection"), 2)
            | (WorkerOutcomeRoute::WaitForRepository("repository"), 3)
            | (WorkerOutcomeRoute::SettleFailure("original error"), 4) => {}
            _ => panic!("worker routed different authority or evidence"),
        }
    }
}

#[tokio::test]
async fn worker_terminal_effects_keep_cleanup_quota_and_receipt_order() {
    use cma_sandbox_ops::{
        lifecycle_worker_terminal::{
            settle_worker_failure, write_worker_terminal, WorkerFailureWritten,
        },
        lifecycle_worker_terminal_rules::WorkerFailureReceipt,
    };
    use std::{cell::RefCell, future::ready};

    let store = 41u8;
    for (detail, fresh, quota, retired, requeued, trace, expected) in [
        (
            Some("generic"),
            true,
            Some(9u8),
            true,
            false,
            vec!["cleanup"],
            WorkerFailureWritten::Terminal,
        ),
        (
            Some("generic"),
            true,
            Some(9),
            false,
            true,
            vec!["cleanup", "quota"],
            WorkerFailureWritten::Requeued,
        ),
        (
            Some("generic"),
            true,
            Some(9),
            false,
            false,
            vec!["cleanup", "quota", "metadata", "write"],
            WorkerFailureWritten::Terminal,
        ),
        (
            Some("other"),
            false,
            Some(9),
            false,
            false,
            vec!["metadata", "write"],
            WorkerFailureWritten::Terminal,
        ),
        (
            None,
            true,
            None,
            false,
            false,
            vec!["metadata", "write"],
            WorkerFailureWritten::Terminal,
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let result = settle_worker_failure(
            (detail, "generic", Some(&store)),
            (fresh, quota),
            |witness| {
                assert_eq!(*witness, 41);
                calls.borrow_mut().push("cleanup");
                ready(Ok::<_, u8>(retired))
            },
            || {
                calls.borrow_mut().push("quota");
                ready(Ok(requeued))
            },
            || {
                calls.borrow_mut().push("metadata");
                true
            },
            |receipt| {
                calls.borrow_mut().push("write");
                match quota {
                    Some(_) => assert!(matches!(receipt, WorkerFailureReceipt::Quota(Some(9)))),
                    None => assert!(matches!(receipt, WorkerFailureReceipt::Ordinary)),
                }
                ready(Ok(()))
            },
        )
        .await;
        assert_eq!(result, Ok(expected));
        assert_eq!(calls.into_inner(), trace);
    }
    let fence = 47u8;
    for (present, quota, enabled, result, trace, expected) in [
        (false, true, true, Ok(true), vec!["ordinary"], Ok(())),
        (
            true,
            false,
            false,
            Ok(true),
            vec!["enabled", "ordinary"],
            Ok(()),
        ),
        (true, true, false, Ok(true), vec!["fenced"], Ok(())),
        (
            true,
            false,
            true,
            Ok(false),
            vec!["enabled", "fenced", "ordinary"],
            Ok(()),
        ),
        (
            true,
            false,
            true,
            Err(8u8),
            vec!["enabled", "fenced"],
            Err(8),
        ),
    ] {
        let calls = RefCell::new(Vec::new());
        let output = write_worker_terminal(
            present.then_some(&fence),
            quota,
            || {
                calls.borrow_mut().push("enabled");
                enabled
            },
            |original| {
                assert_eq!(*original, 47);
                calls.borrow_mut().push("fenced");
                ready(result)
            },
            || {
                calls.borrow_mut().push("ordinary");
                ready(Ok(()))
            },
        )
        .await;
        assert_eq!(output, expected);
        assert_eq!(calls.into_inner(), trace);
    }
}

#[tokio::test(start_paused = true)]
async fn worker_discovery_keeps_membership_and_pending_scan_order() {
    use cma_sandbox_ops::lifecycle_worker_discovery::run_lifecycle_discovery;
    use std::{
        cell::{Cell, RefCell},
        future::ready,
    };
    use tokio::sync::Notify;

    let submission = Notify::new();
    let membership = Notify::new();
    let seen = RefCell::new(Vec::new());
    let reads = Cell::new(0);
    let worker = run_lifecycle_discovery(
        || {
            let read = reads.get();
            reads.set(read + 1);
            (read < 3).then_some(41u8)
        },
        &submission,
        &membership,
        |worker| {
            assert_eq!(worker, 41);
            seen.borrow_mut().push("recover");
            ready(true)
        },
        |worker| {
            assert_eq!(worker, 41);
            let mut trace = seen.borrow_mut();
            trace.push("pending");
            trace.push("connections");
            match reads.get() {
                1 => membership.notify_one(),
                _ => submission.notify_one(),
            }
            ready(())
        },
    );
    worker.await;
    assert_eq!(reads.get(), 4);
    assert_eq!(
        seen.into_inner(),
        [
            "pending",
            "connections",
            "recover",
            "pending",
            "connections",
            "pending",
            "connections",
        ]
    );

    let submission = Notify::new();
    let membership = Notify::new();
    let seen = RefCell::new(Vec::new());
    run_lifecycle_discovery(
        || Some(41u8),
        &submission,
        &membership,
        |_worker| {
            seen.borrow_mut().push("closed");
            ready(false)
        },
        |_worker| {
            seen.borrow_mut().push("pending");
            membership.notify_one();
            ready(())
        },
    )
    .await;
    assert_eq!(seen.into_inner(), ["pending", "closed"]);
}

#[test]
fn sandbox_worker_roster_keeps_the_original_order() {
    use cma_sandbox_ops::sandbox_worker_registration::register_sandbox_workers;
    use cma_sandbox_ops::sandbox_worker_registration_rules::SandboxWorkerRegistration::*;
    let ordinary = [
        AgentTurnTimeout,
        SandboxReconciliation,
        Agents,
        AgentTitles,
        SandboxFundingRenewal,
        AgentSuggestions,
        Sandboxes,
        Workspaces,
    ];
    let register = |inline, capacity, retirement, stale| {
        let mut seen = Vec::new();
        register_sandbox_workers(inline, capacity, retirement, stale, |worker| {
            seen.push(worker)
        });
        seen
    };
    assert_eq!(register(false, false, false, false), ordinary);
    let mut all = vec![
        InlineLifecycle,
        AgentCapacityRecovery,
        SandboxRetirementWakes,
        AgentStaleTurnReconciliation,
    ];
    all.extend(ordinary);
    assert_eq!(register(true, true, true, true), all);
    let mut mixed = vec![AgentCapacityRecovery, AgentStaleTurnReconciliation];
    mixed.extend(ordinary);
    assert_eq!(register(false, true, false, true), mixed);
}
