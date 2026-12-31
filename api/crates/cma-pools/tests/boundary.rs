use cma_pools::{
    abort_cleanup::{abort_cleanup_action, activate_abort_cleanup, AbortCleanupAction},
    canary_key,
    legacy_drain::{legacy_pool_can_drain, legacy_selected_pool, reconcile_legacy},
    merge_cause,
    prepare_reconcile::{
        pool_needs_convergence, prepare_reconcile, PreparingAction, PreparingLane, PreparingMode,
        PreparingObservation, PreparingTarget,
    },
    prepared_completion::{
        complete_step, PreparedCompletion, PreparedCompletionState, PreparedFailureKind,
    },
    release_step::{active_candidate_deadline_ms, next_sleep_ms, LaneStep},
    released_runtime::ReleasedLane,
    runtime_pointer::valid_digest,
    selection::{effective_replicas, prefer_cached_pool},
    warm_pool::{PoolOpKind, WarmPoolPoint},
    PreparedPassCause,
};

use PreparedPassCause::*;

#[path = "cases/released_runtime.rs"]
mod released_runtime;
#[path = "cases/warm_pool.rs"]
mod warm_pool;

#[test]
fn prepared_ready_claim_step_preserves_the_exact_receiver() {
    use cma_pools::prepared_ready_age::{
        plan_prepared_ready_claim_step, PreparedReadyAge, PreparedReadyClaimStep::*,
        PreparedReceiverObservation::*,
    };
    let token = Held {
        fence: 3,
        token: "stored-token",
    };
    for (proof, lease, receiver, expected) in [
        (PreparedReadyAge::Refuse, None, Unread, RefuseProof),
        (PreparedReadyAge::Fresh, None, Unread, ReadLease),
        (PreparedReadyAge::Fresh, Some(11), token, Busy),
        (PreparedReadyAge::Fresh, Some(10), Unread, ReadReceiver),
        (PreparedReadyAge::Refresh, Some(10), Missing, RefuseReceiver),
        (PreparedReadyAge::Refresh, Some(10), token, Refresh),
        (
            PreparedReadyAge::Fresh,
            Some(10),
            token,
            Claim {
                fence: 3,
                token: "stored-token",
            },
        ),
    ] {
        assert_eq!(
            plan_prepared_ready_claim_step(proof, 10, lease, receiver),
            expected
        );
    }
}

#[test]
fn prepared_ready_search_retains_the_first_refresh() {
    use cma_pools::prepared_ready_age::{
        finish_prepared_ready_search, first_prepared_refresh, PreparedReadyRefresh,
        PreparedReadySearch,
    };
    assert!(matches!(
        first_prepared_refresh(Some("first")),
        PreparedReadyRefresh::Keep("first")
    ));
    assert!(matches!(
        first_prepared_refresh(None::<&str>),
        PreparedReadyRefresh::Record
    ));
    assert!(matches!(
        finish_prepared_ready_search(Some("first"), true, "miss"),
        PreparedReadySearch::Refresh("first")
    ));
    assert!(matches!(
        finish_prepared_ready_search(None::<&str>, true, "miss"),
        PreparedReadySearch::Busy
    ));
    assert!(matches!(
        finish_prepared_ready_search(None::<&str>, false, "last"),
        PreparedReadySearch::Miss("last")
    ));
}

#[test]
fn prepared_ready_age_refuses_future_and_requires_a_stale_refresher() {
    use cma_pools::prepared_ready_age::{plan_prepared_ready_age, PreparedReadyAge::*};

    assert_eq!(plan_prepared_ready_age(100, 101, true), Refuse);
    assert_eq!(plan_prepared_ready_age(100, 100, false), Fresh);
    assert_eq!(plan_prepared_ready_age(100, 55, false), Fresh);
    assert_eq!(plan_prepared_ready_age(100, 54, true), Refresh);
    assert_eq!(plan_prepared_ready_age(100, 54, false), Refuse);
    assert_eq!(plan_prepared_ready_age(u64::MAX, 0, true), Refresh);
}

#[test]
fn armed_pool_wake_retains_a_change_before_first_poll() {
    use cma_pools::armed_wake::ArmedWake;
    use std::future::Future;
    use std::task::{Context, Poll, Waker};
    use tokio::sync::Notify;

    let notify = Notify::new();
    let armed = ArmedWake::arm(Some(&notify));
    notify.notify_waiters();
    let waiter = std::pin::pin!(armed.wait());
    let cx = &mut Context::from_waker(Waker::noop());
    assert_eq!(waiter.poll(cx), Poll::Ready(()));

    let mut waiting = std::pin::pin!(ArmedWake::arm(Some(&notify)).wait());
    assert_eq!(waiting.as_mut().poll(cx), Poll::Pending);
    notify.notify_waiters();
    assert_eq!(waiting.poll(cx), Poll::Ready(()));

    let mut missing = std::pin::pin!(ArmedWake::arm(None).wait());
    assert_eq!(missing.as_mut().poll(cx), Poll::Pending);
    notify.notify_waiters();
    assert_eq!(missing.poll(cx), Poll::Pending);
}

#[test]
fn release_pointer_port_preserves_the_observed_lane_and_wire_outcome() {
    use async_trait::async_trait;
    use cma_pools::runtime_pointer_source::{
        PointerObservation, PointerUnavailable, RuntimePointerSource,
    };
    use std::task::{Context, Poll, Waker};

    struct Reader;

    #[async_trait]
    impl RuntimePointerSource for Reader {
        async fn observe(
            &self,
            lane: ReleasedLane,
        ) -> Result<Option<PointerObservation>, PointerUnavailable> {
            Ok(Some(match lane {
                ReleasedLane::Agent => PointerObservation::Verified("agent@sha256:tag".into()),
                ReleasedLane::Machine => PointerObservation::Refused {
                    image: "machine@sha256:tag".into(),
                    reason: "contract mismatch",
                },
            }))
        }
    }

    let port: &dyn RuntimePointerSource = &Reader;
    let cx = &mut Context::from_waker(Waker::noop());
    let observed = match port.observe(ReleasedLane::Agent).as_mut().poll(cx) {
        Poll::Ready(result) => result.unwrap(),
        Poll::Pending => panic!("recorded observation must already be ready"),
    };
    assert_eq!(
        observed,
        Some(PointerObservation::Verified("agent@sha256:tag".into()))
    );
    let observed = match port.observe(ReleasedLane::Machine).as_mut().poll(cx) {
        Poll::Ready(result) => result.unwrap(),
        Poll::Pending => panic!("recorded observation must already be ready"),
    };
    assert_eq!(
        observed,
        Some(PointerObservation::Refused {
            image: "machine@sha256:tag".into(),
            reason: "contract mismatch",
        })
    );
    assert_eq!(
        PointerUnavailable.to_string(),
        "released runtime pointer read is unavailable"
    );
}

#[test]
fn qualification_target_read_preserves_raw_bytes() {
    use cma_pools::qualification_read::target_document_bytes;
    use std::future::{ready, Future};
    use std::task::{Context, Poll, Waker};

    let reads = std::cell::Cell::new(0);
    let cx = &mut Context::from_waker(Waker::noop());
    let present = std::pin::pin!(target_document_bytes(
        "pool-a",
        |id| {
            assert_eq!(id, "pool-a");
            reads.set(reads.get() + 1);
            ready(Ok::<_, u8>(Some([9, 0, 7, 255])))
        },
        |raw| raw.to_vec(),
    ));
    assert_eq!(present.poll(cx), Poll::Ready(Ok(Some(vec![9, 0, 7, 255]))));

    let absent = std::pin::pin!(target_document_bytes(
        "pool-b",
        |id| {
            assert_eq!(id, "pool-b");
            reads.set(reads.get() + 1);
            ready(Ok::<Option<()>, u8>(None))
        },
        |_| panic!("absence has no document bytes"),
    ));
    assert_eq!(absent.poll(cx), Poll::Ready(Ok(None)));

    let failed = std::pin::pin!(target_document_bytes(
        "pool-c",
        |id| {
            assert_eq!(id, "pool-c");
            reads.set(reads.get() + 1);
            ready(Err::<Option<()>, _>(17))
        },
        |_| panic!("a failed read has no document bytes"),
    ));
    assert_eq!(failed.poll(cx), Poll::Ready(Err(17)));
    assert_eq!(reads.get(), 3);
}

#[test]
fn prepared_lane_plans_keep_first_error_and_exact_slice() {
    use cma_pools::prepared_plan_set::build_prepared_plans;
    use cma_pools::warm_pool::WarmPoolLane;

    let error = build_prepared_plans::<u8>(2, "agent", 1, None, |_| Err("agent first".into()));
    assert_eq!(error.err().as_deref(), Some("agent first"));

    let error = build_prepared_plans(0, "agent", 1, None, |_| -> Result<u8, String> {
        panic!("disabled Agent lane and missing Machine image never build a plan")
    });
    assert_eq!(
        error.err().as_deref(),
        Some("prepared Machine image missing")
    );

    let mut calls = Vec::new();
    let plans = build_prepared_plans(1, "agent", 2, Some("machine"), |lane| {
        calls.push(lane.image.to_owned());
        Ok((
            lane.image.to_owned(),
            lane.runtime_image.map(str::to_owned),
            lane.machine_environment,
        ))
    })
    .unwrap();
    assert_eq!(calls, ["agent", "machine"]);
    assert_eq!(plans.agent, Some(("agent".to_owned(), None, None)));
    assert_eq!(
        plans.machine,
        Some((
            "machine".to_owned(),
            Some("machine".to_owned()),
            Some(("CMA_MACHINE_INCLUDED", "1"))
        ))
    );
    let selected = plans
        .for_release(WarmPoolLane::Machine, |plan| Ok::<_, String>(plan.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(selected.0, "machine");

    let plans = build_prepared_plans(1, "agent", 0, Some("machine"), |lane| {
        Ok(lane.image.to_owned())
    })
    .unwrap();
    assert_eq!(
        plans.for_release(WarmPoolLane::Machine, |_| -> Result<_, String> {
            panic!("Machine selection must not use the Agent plan")
        }),
        Ok(None)
    );
}

#[test]
fn admin_pool_view_preserves_status_priority_and_watch_counts() {
    use cma_pools::admin_view::{project, AdminWatch};
    use cma_pools::warm_pool::{
        LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    };

    let mut target = WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::LaneDefault,
        status: WarmPoolStatus::Active,
        isolation_profile_sha256: "a".repeat(64),
        target_replicas: 3,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 1,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    let mut selected = LaneRelease::bootstrap(WarmPoolLane::Machine);
    selected.active_default_pool_id = Some("pool".into());
    let watch = AdminWatch {
        observed: true,
        desired: 3,
        ready: 0,
    };
    let degraded = project(&target, true, false, Some(watch), None, &[selected]);
    assert!(degraded.current_runtime);
    assert_eq!(degraded.status, "pending");
    assert_eq!(
        degraded.error,
        Some("Native provider reports zero Ready members; the pool is degraded.")
    );

    let ready = project(
        &target,
        true,
        false,
        Some(AdminWatch { ready: 3, ..watch }),
        None,
        &[],
    );
    assert_eq!(ready.status, "ready");
    assert_eq!(ready.ready, Some(3));
    let unmatched = project(
        &target,
        true,
        false,
        Some(AdminWatch {
            desired: 4,
            ready: 7,
            ..watch
        }),
        None,
        &[],
    );
    assert_eq!(unmatched.status, "pending");
    assert!(!unmatched.observed);
    assert_eq!(unmatched.provider_target, Some(4));
    assert_eq!(unmatched.ready, None);
    assert_eq!(unmatched.error, None);

    target.status = WarmPoolStatus::Draining;
    target.target_replicas = 0;
    let zero = AdminWatch {
        desired: 0,
        ..watch
    };
    let draining = project(&target, true, true, Some(zero), None, &[]);
    assert_eq!(draining.retirement_status, Some("pending"));
    let drained = project(&target, true, false, Some(zero), None, &[]);
    assert_eq!(drained.retirement_status, Some("drained"));
    assert_eq!(drained.status, "disabled");

    target.status = WarmPoolStatus::Preparing;
    let failed = project(
        &target,
        true,
        false,
        Some(zero),
        Some("provider failed"),
        &[],
    );
    assert_eq!(failed.status, "unavailable");
    assert_eq!(failed.error, Some("provider failed"));
    target.status = WarmPoolStatus::Retired;
    let retired = project(&target, true, false, None, Some("provider failed"), &[]);
    assert_eq!(retired.status, "disabled");
    assert_eq!(retired.retirement_status, Some("drained"));
    assert_eq!(retired.error, Some("provider failed"));
}

#[test]
fn provider_mutation_permit_bridge_forwards_exactly_once() {
    use async_trait::async_trait;
    use cma_pools::mutation_permit_bridge::{
        admit_permit, recorded_permit, settle_permit, MutationPermitStore, MutationRequest,
    };
    use cma_pools::warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease};
    use std::future::Future;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Waker};

    struct Store {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl MutationPermitStore for Store {
        type Error = &'static str;

        async fn admit_mutation(
            &self,
            pool_id: &str,
            lease: &PoolOpLease,
            permit: &PoolMutationPermit,
            margin_ms: i64,
            now_ms: i64,
        ) -> Result<PermitAdmission, Self::Error> {
            assert_eq!(self.calls.fetch_add(1, Ordering::Relaxed), 0);
            assert_eq!(pool_id, "pool-a");
            assert_eq!((margin_ms, now_ms), (2500, 10_000));
            assert_eq!(lease.op_id, "op-a");
            assert_eq!(permit.permit_id, "permit-b");
            Ok(PermitAdmission::Pending(permit.clone()))
        }

        async fn settle_mutation(
            &self,
            pool_id: &str,
            permit_id: &str,
        ) -> Result<bool, Self::Error> {
            assert_eq!(self.calls.fetch_add(1, Ordering::Relaxed), 1);
            assert_eq!((pool_id, permit_id), ("pool-a", "permit-b"));
            Ok(false)
        }

        async fn mutation_permit(
            &self,
            pool_id: &str,
        ) -> Result<Option<PoolMutationPermit>, Self::Error> {
            assert_eq!(self.calls.fetch_add(1, Ordering::Relaxed), 2);
            assert_eq!(pool_id, "pool-c");
            Err("read failed")
        }
    }

    let store = Store {
        calls: AtomicUsize::new(0),
    };
    let lease = PoolOpLease::successor(
        None,
        "op-a".into(),
        PoolOpKind::ResizePool,
        "member".into(),
        10_000,
    )
    .unwrap();
    let permit = PoolMutationPermit {
        permit_id: "permit-b".into(),
        op_id: "op-a".into(),
        op_fence: 1,
        owner_member: "member".into(),
        admitted_at_ms: 10_000,
        target_replicas: 3,
    };
    let request = MutationRequest {
        pool_id: "pool-a",
        lease: &lease,
        permit: &permit,
        margin_ms: 2500,
        now_ms: 10_000,
    };
    let cx = &mut Context::from_waker(Waker::noop());
    let admitted = std::pin::pin!(admit_permit(&store, &request));
    assert_eq!(
        admitted.poll(cx),
        Poll::Ready(Ok(PermitAdmission::Pending(permit.clone())))
    );
    let settled = std::pin::pin!(settle_permit(&store, "pool-a", "permit-b"));
    assert_eq!(settled.poll(cx), Poll::Ready(Ok(false)));
    let recorded = std::pin::pin!(recorded_permit(&store, "pool-c"));
    assert_eq!(recorded.poll(cx), Poll::Ready(Err("read failed")));
    assert_eq!(store.calls.load(Ordering::Relaxed), 3);
}

#[test]
fn provider_authority_keeps_receipt_and_refusal_order() {
    use cma_pools::custody::Refusal;
    use cma_pools::provider_authority::Authority;
    use cma_pools::warm_pool::{PoolOpLease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget};

    struct Record {
        target: WarmPoolTarget,
        last_fence: u64,
        revision: u64,
    }
    fn projection(record: &Record) -> (&WarmPoolTarget, u64) {
        (&record.target, record.last_fence)
    }
    let lease = PoolOpLease::successor(
        None,
        "op".into(),
        PoolOpKind::ResizePool,
        "member".into(),
        0,
    )
    .unwrap();
    type Read = Authority<Record, u8, u64>;
    let failed = Read::read(Err(7), 11, Read::BEFORE_PROVIDER, &lease, 10, projection)
        .refused(Refusal::MutationPending);
    assert_eq!(failed.source, "store_read_before_provider");
    assert_eq!(failed.read_at, 11);
    assert_eq!(failed.verdict(), "read_failed");
    assert_eq!(failed.error, Some(7));
    assert!(failed.record.is_none());
    assert_eq!((failed.current_fence, failed.remaining_ms), (None, None));

    let absent = Read::read(
        Ok(None),
        12,
        Read::AFTER_PERMIT_REFUSAL,
        &lease,
        10,
        projection,
    );
    assert_eq!(absent.source, "store_read_after_permit_refusal");
    assert_eq!(absent.verdict(), "target_absent");
    assert!(absent.record.is_none() && absent.error.is_none());

    let record = Record {
        target: WarmPoolTarget {
            pool_id: "pool".into(),
            shard_id: 0,
            lane_machine: false,
            mode: WarmPoolMode::OperatorCustom,
            status: WarmPoolStatus::Active,
            isolation_profile_sha256: "a".repeat(64),
            target_replicas: 1,
            operator_replicas: Some(1),
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: 0,
            idle_ttl_ms: None,
            op_lease: Some(lease.clone()),
        },
        last_fence: 1,
        revision: 19,
    };
    let held = Read::read(
        Ok(Some(record)),
        13,
        Read::BEFORE_PROVIDER,
        &lease,
        2500,
        projection,
    );
    assert_eq!(held.verdict(), "held");
    assert_eq!(held.current_fence, Some(1));
    assert_eq!(held.remaining_ms, Some(2500));
    let refused = held.refused(Refusal::AdmissionRefused);
    assert_eq!(refused.verdict(), "admission_refused");
    assert_eq!(refused.read_at, 13);
    assert_eq!(refused.record.as_ref().unwrap().revision, 19);

    let mut retired = refused.record.unwrap();
    retired.target.status = WarmPoolStatus::Retired;
    retired.last_fence = 17;
    let refused = Read::read(
        Ok(Some(retired)),
        14,
        Read::BEFORE_PROVIDER,
        &lease,
        5001,
        projection,
    );
    assert_eq!(refused.verdict(), "retired");
    assert_eq!(refused.current_fence, Some(17));
    assert_eq!(refused.remaining_ms, Some(-1));
}

#[test]
fn release_step_labels_and_deadlines_are_stable() {
    assert_eq!(LaneStep::Current.label(), "current");
    assert_eq!(LaneStep::Lost.label(), "lost");
    let staged = Ok::<LaneStep, u8>(LaneStep::Staged {
        pool_id: "pool".into(),
    });
    let promoted = Ok::<LaneStep, u8>(LaneStep::Promoted {
        pool_id: "pool".into(),
        superseded_pool_id: None,
    });
    assert_eq!(
        active_candidate_deadline_ms(Some(9), &staged, 20),
        Some(900_020)
    );
    assert_eq!(
        active_candidate_deadline_ms(Some(9), &staged, i64::MAX - 10),
        Some(i64::MAX)
    );
    assert_eq!(active_candidate_deadline_ms(Some(9), &promoted, 20), None);
    assert_eq!(
        active_candidate_deadline_ms(Some(9), &Err(6u8), 20),
        Some(9)
    );

    assert_eq!(next_sleep_ms(0, None), 30_000);
    assert_eq!(next_sleep_ms(100, Some(110)), 50);
    assert_eq!(next_sleep_ms(100, Some(600)), 500);
    assert_eq!(next_sleep_ms(i64::MIN, Some(i64::MAX)), 30_000);
    assert_eq!(next_sleep_ms(i64::MAX, Some(i64::MIN)), 50);
}

#[test]
fn preparing_convergence_uses_binding_and_exact_replica_observation() {
    assert!(pool_needs_convergence(true, false, false, None, 0));
    assert!(!pool_needs_convergence(true, false, false, Some(0), 0));
    assert!(pool_needs_convergence(true, false, false, Some(1), 0));
    assert!(pool_needs_convergence(false, false, false, Some(0), 0));
    assert!(pool_needs_convergence(true, true, false, Some(0), 0));
    assert!(pool_needs_convergence(true, false, true, Some(0), 0));
}

#[test]
fn preparing_respects_lane_and_provider_fence() {
    use PreparingAction::*;

    let target = PreparingTarget {
        id: "target",
        machine: false,
        mode: PreparingMode::LaneDefault,
        desired_replicas: 0,
        operator_replicas: Some(0),
        bound: true,
        leased: false,
        reconcile_requested: false,
        last_fence: 7,
    };
    let watch = PreparingObservation {
        observed: true,
        deleting: false,
        matches_binding: true,
        desired_replicas: 0,
        ready_replicas: 0,
        fence: Some(6),
    };
    let lanes = [PreparingLane {
        machine: false,
        candidate_id: None,
        active_id: Some("active"),
    }];
    assert!(matches!(
        prepare_reconcile(&target, None, &lanes, None),
        Steady
    ));
    assert!(matches!(
        prepare_reconcile(&target, Some(watch), &[], None),
        Steady
    ));
    assert!(matches!(
        prepare_reconcile(&target, Some(watch), &lanes, None),
        ConfirmBoundZero
    ));
    assert!(matches!(
        prepare_reconcile(&target, Some(watch), &lanes, Some(true)),
        Activate(Some(false))
    ));
    assert!(matches!(
        prepare_reconcile(&target, Some(watch), &lanes, Some(false)),
        Steady
    ));
    assert!(matches!(
        prepare_reconcile(
            &target,
            Some(PreparingObservation {
                fence: Some(8),
                ..watch
            }),
            &lanes,
            Some(true)
        ),
        Steady
    ));
    assert!(matches!(
        prepare_reconcile(
            &target,
            Some(PreparingObservation {
                fence: Some(7),
                ..watch
            }),
            &lanes,
            None
        ),
        Activate(Some(false))
    ));
    let staged = [PreparingLane {
        machine: false,
        candidate_id: Some("target"),
        active_id: Some("target"),
    }];
    assert!(matches!(
        prepare_reconcile(&target, Some(watch), &staged, Some(true)),
        Steady
    ));
    let selected = [PreparingLane {
        machine: false,
        candidate_id: None,
        active_id: Some("target"),
    }];
    assert!(matches!(
        prepare_reconcile(&target, Some(watch), &selected, None),
        Activate(Some(true))
    ));
}

#[test]
fn prepared_completion_preserves_publication_and_retry_timing() {
    use PreparedCompletion::*;
    use PreparedCompletionState::*;
    use PreparedFailureKind::*;

    assert!(matches!(
        complete_step(Preparing, Ok((Ready, ("sandbox", Some("proof"))))),
        Publish {
            value: ("sandbox", Some("proof")),
            after_seconds: 5
        }
    ));
    assert!(matches!(
        complete_step(Preparing, Ok((Bootstrapping, ("sandbox", None::<&str>)))),
        Publish {
            value: ("sandbox", None),
            after_seconds: 0
        }
    ));
    for state in [Preparing, Bootstrapping] {
        for failure in [RuntimeStartupHold, Unavailable, NativeClaimNotReady] {
            assert!(matches!(
                complete_step::<()>(state, Err(failure)),
                Retry { after_seconds: 5 }
            ));
        }
    }
    for state in [Ready, Claimed, Retiring, Retired] {
        assert!(matches!(
            complete_step::<()>(state, Err(NativeClaimNotReady)),
            Retire { after_seconds: 30 }
        ));
    }
    assert!(matches!(
        complete_step::<()>(Preparing, Err(Other)),
        Retire { after_seconds: 30 }
    ));
}

#[test]
fn abort_cleanup_wakes_only_after_acknowledgement() {
    assert!(matches!(
        abort_cleanup_action::<u8, u8>(Ok(5)),
        AbortCleanupAction::WakeOutbox
    ));
    assert!(matches!(
        abort_cleanup_action::<u8, u8>(Err(41)),
        AbortCleanupAction::Deferred(41)
    ));

    let wakes = std::cell::Cell::new(0);
    activate_abort_cleanup::<_, &str>(
        Ok("recorded"),
        || wakes.set(wakes.get() + 1),
        |_| panic!("an acknowledged activation must wake the outbox"),
    );
    let deferred = std::cell::Cell::new(None);
    activate_abort_cleanup::<(), _>(
        Err("debt update failed"),
        || wakes.set(wakes.get() + 1),
        |failure| deferred.set(Some(failure)),
    );
    assert_eq!(wakes.get(), 1);
    assert_eq!(deferred.get(), Some("debt update failed"));
}

#[test]
fn legacy_lane_selection_keeps_the_first_record() {
    let lanes = [
        (true, Some("machine")),
        (false, None),
        (false, Some("later")),
    ];
    assert_eq!(legacy_selected_pool(&lanes, false), None);
    assert_eq!(legacy_selected_pool(&lanes[..1], false), None);
    assert_eq!(
        legacy_selected_pool(&[(false, Some("first")), (false, Some("later"))], false),
        Some("first")
    );

    let decision = std::pin::pin!(reconcile_legacy(
        &lanes,
        false,
        1,
        "old",
        |_| -> std::future::Ready<Result<Option<(u32, String)>, &str>> {
            panic!("a later record must not supply the selected pool")
        },
    ));
    let context = &mut std::task::Context::from_waker(std::task::Waker::noop());
    assert_eq!(
        std::future::Future::poll(decision, context),
        std::task::Poll::Ready(Ok(false))
    );
}

#[test]
fn legacy_pool_drain_preserves_nonzero_demand_until_a_distinct_selection() {
    assert!(legacy_pool_can_drain(0, "old", None));
    assert!(!legacy_pool_can_drain(1, "old", None));
    assert!(!legacy_pool_can_drain(1, "old", Some((0, "old"))));
    assert!(legacy_pool_can_drain(1, "old", Some((1, "old"))));
    assert!(legacy_pool_can_drain(1, "old", Some((0, "new"))));

    let lanes = [(false, Some("selected"))];
    let decision = std::pin::pin!(reconcile_legacy(&lanes, false, 0, "old", |id| {
        assert_eq!(id, "selected");
        std::future::ready(Err("read failed"))
    },));
    let context = &mut std::task::Context::from_waker(std::task::Waker::noop());
    assert_eq!(
        std::future::Future::poll(decision, context),
        std::task::Poll::Ready(Err("read failed")),
    );
}

#[test]
fn cache_readiness_precedes_generation_and_ties_keep_the_first_pool() {
    assert!(prefer_cached_pool(false, 0, None));
    assert!(prefer_cached_pool(true, 0, Some((false, u64::MAX))));
    assert!(!prefer_cached_pool(false, u64::MAX, Some((true, 0))));
    assert!(prefer_cached_pool(false, 5, Some((false, 4))));
    assert!(!prefer_cached_pool(true, 5, Some((true, 6))));
    assert!(!prefer_cached_pool(true, 5, Some((true, 5))));
    assert!(!prefer_cached_pool(false, 5, Some((false, 5))));
}

#[test]
fn retained_capacity_overrides_default_and_caps_at_one_thousand() {
    assert_eq!(effective_replicas(24, None), 24);
    assert_eq!(effective_replicas(24, Some(0)), 0);
    assert_eq!(effective_replicas(24, Some(26)), 26);
    assert_eq!(effective_replicas(1000, None), 1000);
    assert_eq!(effective_replicas(1001, None), 1000);
    assert_eq!(effective_replicas(0, Some(u32::MAX)), 1000);
}

#[test]
fn operator_selection_publishes_the_new_pool_and_clears_a_distinct_candidate() {
    use cma_pools::selection::{plan_operator_selection, plan_previous_pool, PreviousPoolAction};
    use cma_pools::warm_pool::{LaneRelease, WarmPoolLane, WarmPoolModelError};
    let base = LaneRelease::bootstrap(WarmPoolLane::Agent);
    let (staged, _) = base
        .stage_candidate("pool-a".into(), "image-a".into(), 0)
        .unwrap();
    assert!(matches!(
        plan_previous_pool(None, "pool-b"),
        PreviousPoolAction::Keep
    ));
    assert!(matches!(
        plan_previous_pool(Some(("pool-b", 3)), "pool-b"),
        PreviousPoolAction::Reuse
    ));
    assert!(matches!(
        plan_previous_pool(Some(("pool-a", 0)), "pool-b"),
        PreviousPoolAction::Keep
    ));
    assert!(matches!(
        plan_previous_pool(Some(("pool-a", 1000)), "pool-b"),
        PreviousPoolAction::Disable { replicas: 0 }
    ));
    let plan = plan_operator_selection(&staged, "pool-b", "image-b", 0).unwrap();
    assert_eq!(
        (plan.pool_id, plan.image, plan.replicas, plan.release_seq),
        ("pool-b", "image-b", 0, 2)
    );
    assert_eq!(plan.drain_candidate, Some("pool-a"));
    assert_eq!(
        plan_operator_selection(&staged, "pool-a", "image-a", 1000)
            .unwrap()
            .drain_candidate,
        None
    );
    let exhausted = LaneRelease {
        release_seq: i64::MAX as u64,
        ..base
    };
    assert_eq!(
        plan_operator_selection(&exhausted, "pool-b", "image-b", 1).err(),
        Some(WarmPoolModelError::SignedRangeOverflow("release_seq"))
    );
}

#[test]
fn pointer_digest_requires_exact_lowercase_hex_form() {
    let hex = "a".repeat(63);
    assert!(valid_digest(&format!("sha256:{hex}0")));
    assert!(!valid_digest(&format!("sha256:{hex}")));
    assert!(!valid_digest(&format!("sha256:{hex}00")));
    assert!(!valid_digest(&format!("sha256:{hex}A")));
    assert!(!valid_digest(&format!("sha256:{hex}g")));
    assert!(!valid_digest(&format!("sha512:{hex}0")));
    assert!(!valid_digest(&format!("sha256:{}é", "a".repeat(62))));
}

#[test]
fn canary_namespace_width_and_decoder_are_independent() {
    let id = "0123456789abcdef".repeat(2);
    let key = canary_key::admission_key(&id);
    assert_eq!(key, format!("runtime-canary/{id}{}", ".".repeat(209)));
    assert_eq!(canary_key::operation_id(&key), Some(id.as_str()));
    assert!(canary_key::is_reserved(&key));
    assert!(!canary_key::is_reserved(&key[..255]));
    assert!(!canary_key::is_reserved(&format!("{key}.")));

    for malformed in [
        format!("runtime-canary/A{}{}", &id[1..], ".".repeat(209)),
        format!("runtime-canary/é{}{}", &id[2..], ".".repeat(209)),
        format!("runtime-canary/{id}{}!", ".".repeat(208)),
    ] {
        assert!(canary_key::is_reserved(&malformed));
        assert_eq!(canary_key::operation_id(&malformed), None);
    }
    assert_eq!(
        canary_key::admission_key("é"),
        format!("runtime-canary/é{}", ".".repeat(239))
    );
    assert_eq!(
        canary_key::profile_key("idé", "agent"),
        "runtime-canary-profile:idé:agent"
    );
}

#[test]
fn captured_release_never_falls_back_between_lanes() {
    assert_eq!(ReleasedLane::Agent.version_in("a", Some("b")), Some("a"));
    assert_eq!(ReleasedLane::Agent.version_in("", Some("b")), None);
    assert_eq!(ReleasedLane::Machine.version_in("a", Some("b")), Some("b"));
    assert_eq!(ReleasedLane::Machine.version_in("a", Some("")), None);
    assert_eq!(ReleasedLane::Machine.version_in("a", None), None);
}

#[test]
fn qualification_labels_and_pool_operation_budgets_are_stable() {
    for (point, tag) in [
        (WarmPoolPoint::ClaimAfterTxn1, "wp.claim.after_txn1"),
        (
            WarmPoolPoint::ClaimAfterClaimCreate,
            "wp.claim.after_claim_create",
        ),
        (WarmPoolPoint::AdoptBeforeTxn2, "wp.adopt.before_txn2"),
        (
            WarmPoolPoint::CleanupBeforeSettle,
            "wp.cleanup.before_settle",
        ),
        (
            WarmPoolPoint::ReconcileBeforeProviderWrite,
            "wp.reconcile.before_provider_write",
        ),
        (WarmPoolPoint::LaneBeforePromote, "wp.lane.before_promote"),
    ] {
        assert_eq!(point.as_str(), tag);
        assert_eq!(WarmPoolPoint::parse(tag), Some(point));
    }
    assert_eq!(WarmPoolPoint::parse("wp.lane.before_promote "), None);
    for (kind, tag, ms) in [
        (PoolOpKind::PrepareCandidate, "prepare_candidate", 900_000),
        (PoolOpKind::PromoteCandidate, "promote_candidate", 30_000),
        (PoolOpKind::EnsureColdPool, "ensure_cold_pool", 60_000),
        (PoolOpKind::ResizePool, "resize_pool", 60_000),
        (PoolOpKind::DrainPool, "drain_pool", 180_000),
        (PoolOpKind::RetirePool, "retire_pool", 180_000),
    ] {
        assert_eq!(kind.hard_deadline().as_millis(), ms);
        assert_eq!(serde_json::to_value(kind).unwrap(), tag);
    }
}

#[test]
fn captured_selection_checks_identity_shape_and_resources() {
    use cma_pools::selection::{matches_selected_pool, SelectedPoolShape};
    use cma_pools::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget};
    let mut pool = WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::LaneDefault,
        status: WarmPoolStatus::Preparing,
        isolation_profile_sha256: "a".repeat(64),
        target_replicas: 0,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 1,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    let matches = |pool: &WarmPoolTarget, lane, id, active, image, cpu, memory| {
        matches_selected_pool(
            lane,
            id,
            active,
            pool,
            "runtime",
            SelectedPoolShape {
                id: "pool",
                image,
                cpu_millis: cpu,
                memory_mib: memory,
            },
        )
    };
    assert!(matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "runtime",
        100,
        10
    ));
    assert!(!matches(
        &pool,
        WarmPoolLane::Machine,
        "pool",
        Some("runtime"),
        "runtime",
        100,
        10
    ));
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "other",
        Some("runtime"),
        "runtime",
        100,
        10
    ));
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        None,
        "runtime",
        100,
        10
    ));
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "old",
        100,
        10
    ));
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "runtime",
        0,
        10
    ));
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "runtime",
        100,
        0
    ));
    pool.status = WarmPoolStatus::Draining;
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "runtime",
        100,
        10
    ));
    pool.status = WarmPoolStatus::Active;
    assert!(matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "runtime",
        100,
        10
    ));
    pool.mode = WarmPoolMode::OperatorCustom;
    assert!(!matches(
        &pool,
        WarmPoolLane::Agent,
        "pool",
        Some("runtime"),
        "runtime",
        100,
        10
    ));
}

#[test]
fn promotion_custody_checks_the_fence_before_selecting_the_owner() {
    use cma_pools::warm_pool::{
        select_promotion_lease, PoolOpLease, PromotionLeaseAction, PromotionLeaseRefusal,
    };
    let l = PoolOpLease::successor(
        None,
        "op".into(),
        PoolOpKind::PrepareCandidate,
        "a".into(),
        0,
    )
    .unwrap();
    assert_eq!(
        select_promotion_lease(None, None, "a"),
        Ok(PromotionLeaseAction::Start)
    );
    assert_eq!(
        select_promotion_lease(None, Some(1), "a"),
        Err(PromotionLeaseRefusal::Superseded)
    );
    assert_eq!(
        select_promotion_lease(Some(&l), None, "a"),
        Err(PromotionLeaseRefusal::StaleFence)
    );
    assert_eq!(
        select_promotion_lease(Some(&l), Some(2), "a"),
        Err(PromotionLeaseRefusal::StaleFence)
    );
    assert_eq!(
        select_promotion_lease(Some(&l), Some(1), "a"),
        Ok(PromotionLeaseAction::Keep(&l))
    );
    assert_eq!(
        select_promotion_lease(Some(&l), Some(1), "b"),
        Ok(PromotionLeaseAction::TakeOver(&l))
    );
}

#[test]
fn pending_pass_keeps_the_higher_priority_cause() {
    let incoming = [Startup, SafetyTick, Consumption, Reflector, Cutover, Relay];
    let expected = [
        (
            None,
            [Startup, SafetyTick, Consumption, Reflector, Cutover, Relay],
        ),
        (
            Some(Startup),
            [Startup, Startup, Consumption, Startup, Cutover, Startup],
        ),
        (
            Some(SafetyTick),
            [Startup, SafetyTick, Consumption, Reflector, Cutover, Relay],
        ),
        (Some(Consumption), [Consumption; 6]),
        (
            Some(Reflector),
            [Startup, Reflector, Consumption, Reflector, Cutover, Relay],
        ),
        (
            Some(Cutover),
            [Cutover, Cutover, Consumption, Cutover, Cutover, Cutover],
        ),
        (
            Some(Relay),
            [Startup, Relay, Consumption, Relay, Cutover, Relay],
        ),
    ];

    for (pending, row) in expected {
        for (next, winner) in incoming.into_iter().zip(row) {
            assert_eq!(merge_cause(pending, next), winner, "{pending:?} + {next:?}");
        }
    }
}

#[test]
fn cause_tags_and_traits_keep_their_public_contract() {
    fn copy_through_bound<T: Copy>(value: &T) -> T {
        *value
    }

    fn clone_through_bound<T: Clone>(value: &T) -> T {
        value.clone()
    }

    fn require_eq<T: Eq>(_: &T) {}

    const ALL: [PreparedPassCause; 6] = PreparedPassCause::ALL;
    let as_str: fn(PreparedPassCause) -> &'static str = PreparedPassCause::as_str;
    let expected = [
        (Startup, "startup", "Startup"),
        (SafetyTick, "safety_tick", "SafetyTick"),
        (Consumption, "consumption", "Consumption"),
        (Reflector, "reflector", "Reflector"),
        (Cutover, "cutover", "Cutover"),
        (Relay, "relay", "Relay"),
    ];

    assert_eq!(ALL, expected.map(|(cause, _, _)| cause));
    for (index, (cause, tag, debug)) in expected.into_iter().enumerate() {
        assert_eq!(cause as usize, index);
        assert_eq!(as_str(cause), tag);
        assert_eq!(format!("{cause:?}"), debug);
        assert_eq!(copy_through_bound(&cause), cause);
        assert_eq!(clone_through_bound(&cause), cause);
        require_eq(&cause);
        for (other_index, (other, _, _)) in expected.into_iter().enumerate() {
            assert_eq!(cause == other, index == other_index);
        }
    }
}

mod promotion_writes {
    use cma_pools::{
        custody::{
            current_fence, decide, has_provider_margin, remaining_ms, Refusal, MIN_REMAINING_MS,
        },
        promotion_writes::{
            distinct_predecessor, observed_drain_status, plan_activation, plan_drain, plan_writes,
            valid_request, ActivationRefusal, CooldownOverflow, PromotionDrain, PromotionWrite,
        },
        warm_pool::{
            PoolOpKind, PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
            WarmPoolTransitionError,
        },
    };

    fn target(id: &str, status: WarmPoolStatus) -> WarmPoolTarget {
        WarmPoolTarget {
            pool_id: id.into(),
            lane_machine: false,
            shard_id: 0,
            mode: WarmPoolMode::LaneDefault,
            status,
            isolation_profile_sha256: "a".repeat(64),
            release_seq: 1,
            operator_replicas: None,
            target_replicas: 2,
            active_claims: 0,
            retire_eligible_after_ms: None,
            last_detached_at_ms: 0,
            idle_ttl_ms: None,
            op_lease: None,
        }
    }

    #[test]
    fn custody_refuses_in_order_and_keeps_the_half_lease_boundary() {
        let lease = PoolOpLease::successor(
            None,
            "op".into(),
            PoolOpKind::ResizePool,
            "member".into(),
            0,
        )
        .unwrap();
        let mut pool = target("pool", WarmPoolStatus::Active);
        pool.op_lease = Some(lease.clone());
        assert_eq!(MIN_REMAINING_MS, 2500);
        assert_eq!(current_fence(0, Some(&lease)), 1);
        assert_eq!(current_fence(8, Some(&lease)), 8);
        assert_eq!(current_fence(2, None), 2);
        assert_eq!(remaining_ms(i64::MAX, i64::MIN), i64::MAX);
        assert_eq!(remaining_ms(i64::MIN, i64::MAX), i64::MIN);
        assert_eq!(remaining_ms(5000, 2501), 2499);
        assert!(has_provider_margin(2500));
        assert!(!has_provider_margin(2499));
        assert_eq!(decide(Some((&pool, 1)), &lease, 2500), Ok(()));
        assert_eq!(decide(Some((&pool, 1)), &lease, i64::MIN), Ok(()));
        assert_eq!(
            decide(Some((&pool, 1)), &lease, 2501),
            Err(Refusal::LeaseLapsing)
        );
        assert_eq!(
            decide(Some((&pool, 2)), &lease, 5000),
            Err(Refusal::FenceSuperseded)
        );
        assert_eq!(decide(None, &lease, 0), Err(Refusal::TargetAbsent));
        pool.op_lease.as_mut().unwrap().op_id = "wrong".into();
        assert_eq!(
            decide(Some((&pool, 1)), &lease, 5000),
            Err(Refusal::LeaseReleased)
        );
        pool.status = WarmPoolStatus::Removing;
        assert_eq!(
            decide(Some((&pool, 2)), &lease, 5000),
            Err(Refusal::RetirementStarted)
        );
        pool.status = WarmPoolStatus::Retired;
        assert_eq!(
            decide(Some((&pool, 2)), &lease, 5000),
            Err(Refusal::Retired)
        );
    }

    #[test]
    fn custody_telemetry_preserves_the_nine_refusal_labels() {
        for (refusal, tag) in [
            (Refusal::ReadFailed, "read_failed"),
            (Refusal::TargetAbsent, "target_absent"),
            (Refusal::Retired, "retired"),
            (Refusal::RetirementStarted, "retirement_started"),
            (Refusal::FenceSuperseded, "fence_superseded"),
            (Refusal::LeaseReleased, "lease_released"),
            (Refusal::LeaseLapsing, "lease_lapsing"),
            (Refusal::MutationPending, "mutation_pending"),
            (Refusal::AdmissionRefused, "admission_refused"),
        ] {
            assert_eq!(refusal.as_str(), tag);
        }
    }

    #[test]
    fn promotion_snapshot_checks_identity_and_status_before_assigning_writes() {
        use WarmPoolStatus::*;
        assert!(valid_request("new", "member", 0));
        assert!(!valid_request("", "member", 0));
        assert!(!valid_request("new", "", 0));
        assert!(!valid_request("new", "member", -1));
        let mut pool = target("old", Preparing);
        let image = "runtime";
        assert_eq!(
            plan_activation(WarmPoolLane::Agent, &pool, image, image),
            Ok(Some(Preparing))
        );
        assert_eq!(
            plan_activation(WarmPoolLane::Machine, &pool, image, image),
            Err(ActivationRefusal::WrongTarget)
        );
        assert_eq!(
            plan_activation(WarmPoolLane::Agent, &pool, "other", image),
            Err(ActivationRefusal::WrongTarget)
        );
        assert_eq!(observed_drain_status("old", &pool), Some(Preparing));
        assert_eq!(observed_drain_status("other", &pool), None);
        pool.status = Active;
        assert_eq!(
            plan_activation(WarmPoolLane::Agent, &pool, image, image),
            Ok(None)
        );
        assert_eq!(observed_drain_status("old", &pool), Some(Active));
        pool.status = Retired;
        assert_eq!(
            plan_activation(WarmPoolLane::Agent, &pool, image, image),
            Err(ActivationRefusal::Transition(
                WarmPoolTransitionError::TerminalTombstoneImmutable
            ))
        );
        assert_eq!(observed_drain_status("old", &pool), None);
        pool.status = Draining;
        assert_eq!(
            plan_activation(WarmPoolLane::Agent, &pool, image, image),
            Err(ActivationRefusal::Transition(
                WarmPoolTransitionError::InvalidEdge {
                    from: Draining,
                    to: Active
                }
            ))
        );
        assert_eq!(distinct_predecessor(Some("old"), "new"), Some("old"));
        assert_eq!(distinct_predecessor(Some("new"), "new"), None);
        assert_eq!(distinct_predecessor(None, "new"), None);
    }

    #[test]
    fn promotion_write_order_keeps_the_lane_first_and_drain_last() {
        use WarmPoolStatus::*;
        let expected = PromotionDrain {
            pool_id: "old",
            guard: Active,
            eligible_after_ms: 120_900,
        };
        assert_eq!(plan_drain("old", Active, 900, 120_000), Ok(expected));
        assert_eq!(plan_drain("old", (), i64::MAX, 1), Err(CooldownOverflow));
        assert_eq!(plan_drain("old", (), i64::MIN, -1), Err(CooldownOverflow));
        assert_eq!(
            plan_writes(Some(Preparing), Some(expected)),
            [
                Some(PromotionWrite::PublishLane),
                Some(PromotionWrite::Activate {
                    from: Preparing,
                    to: Active
                }),
                Some(PromotionWrite::Drain {
                    pool: expected,
                    to: Draining,
                    target_replicas: 0,
                    revision_delta: 1
                }),
            ],
        );
        assert_eq!(
            plan_writes(None, Some(expected))
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            [
                PromotionWrite::PublishLane,
                PromotionWrite::Drain {
                    pool: expected,
                    to: Draining,
                    target_replicas: 0,
                    revision_delta: 1
                },
            ]
        );
        assert_eq!(
            plan_writes::<()>(Some(Preparing), None),
            [
                Some(PromotionWrite::PublishLane),
                Some(PromotionWrite::Activate {
                    from: Preparing,
                    to: Active
                }),
                None,
            ]
        );
        assert_eq!(
            plan_writes::<()>(None, None),
            [Some(PromotionWrite::PublishLane), None, None]
        );
    }
}
