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

#[test]
fn native_pool_reads_keep_status_and_yield_boundaries() {
    use cma_pools::{non_retired_pool_statuses, target_scan_should_yield};

    assert_eq!(
        non_retired_pool_statuses(),
        ["preparing", "active", "draining", "removing"],
    );
    for (rows, expected) in [(0, true), (3, false), (4, true), (5, false), (8, true)] {
        assert_eq!(target_scan_should_yield(rows), expected);
    }
}


#[path = "cases/admin_receipt.rs"]
mod admin_receipt;
#[path = "cases/released_snapshot.rs"]
mod released_snapshot;
#[path = "cases/claim_lease.rs"]
mod claim_lease;
#[path = "cases/lane_default.rs"]
mod lane_default;
#[path = "cases/lane_release_bson.rs"]
mod lane_release_bson;
#[path = "cases/operator_write.rs"]
mod operator_write;
#[path = "cases/mutation_permit.rs"]
mod mutation_permit;
#[path = "cases/op_lease.rs"]
mod op_lease;
#[path = "cases/prepared_ready_health.rs"]
mod prepared_ready_health;
#[path = "cases/released_runtime.rs"]
mod released_runtime;
#[path = "cases/runtime_activity_identity.rs"]
mod runtime_activity_identity;
#[path = "cases/runtime_activity_lease.rs"]
mod runtime_activity_lease;
#[path = "cases/runtime_activity_update_settlement.rs"]
mod runtime_activity_update_settlement;
#[path = "cases/runtime_activity_projection.rs"]
mod runtime_activity_projection;
#[path = "cases/selected_lane.rs"]
mod selected_lane;
#[path = "cases/target_operation.rs"]
mod target_operation;
#[path = "cases/canary_grant.rs"]
mod canary_grant;
#[path = "cases/canary_policy_fields.rs"]
mod canary_policy_fields;

#[path = "cases/ready_probe.rs"]
mod ready_probe;
#[path = "cases/cold_activation.rs"]
mod cold_activation;
#[path = "cases/cold_generation.rs"]
mod cold_generation;
#[path = "cases/cold_provision.rs"]
mod cold_provision;
#[path = "cases/desired_release.rs"]
mod desired_release;
#[path = "cases/startup.rs"]
mod startup;
#[path = "cases/target_step.rs"]
mod target_step;
#[path = "cases/transaction_retry.rs"]
mod transaction_retry;
#[path = "cases/target_bson.rs"]
mod target_bson;
#[path = "cases/warm_pool.rs"]
mod warm_pool;
#[path = "cases/writable_shape_scan.rs"]
mod writable_shape_scan;

#[test]
fn prepared_work_requires_exactly_one_matching_reservation() {
    use cma_pools::prepared_write_matched;

    assert!(!prepared_write_matched(0));
    assert!(prepared_write_matched(1));
    assert!(!prepared_write_matched(2));
    assert!(!prepared_write_matched(u64::MAX));
}

#[test]
fn prepared_work_deadline_keeps_epoch_and_refuses_millisecond_overflow() {
    use cma_pools::prepared_timestamp_millis;

    assert_eq!(prepared_timestamp_millis(None), None);
    assert_eq!(prepared_timestamp_millis(Some(0)), Some(0));
    assert_eq!(prepared_timestamp_millis(Some(1)), Some(1000));
    assert_eq!(
        prepared_timestamp_millis(Some(9_223_372_036_854_775)),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(prepared_timestamp_millis(Some(9_223_372_036_854_776)), None);
    assert_eq!(prepared_timestamp_millis(Some(u64::MAX)), None);
}

#[test]
fn prepared_state_keeps_its_tag_target_and_custody_rules() {
    use cma_pools::can_finish_prepared_work;
    use cma_pools::WarmSandboxState::*;

    let states = [Preparing, Bootstrapping, Ready, Claimed, Retiring, Retired];
    for (state, tag, owns_runtime, counts, completion) in [
        (
            Preparing,
            "preparing",
            true,
            true,
            [true, true, false, false, true, false],
        ),
        (
            Bootstrapping,
            "installing",
            true,
            true,
            [false, true, true, false, true, false],
        ),
        (
            Ready,
            "ready",
            true,
            true,
            [false, false, true, false, true, false],
        ),
        (Claimed, "claimed", false, false, [false; 6]),
        (
            Retiring,
            "retiring",
            true,
            false,
            [false, false, false, false, true, true],
        ),
        (Retired, "retired", false, false, [false; 6]),
    ] {
        let encoded = serde_json::to_value(state).unwrap();
        assert_eq!(encoded, serde_json::Value::String(tag.into()));
        assert_eq!(
            serde_json::from_value::<cma_pools::WarmSandboxState>(encoded).unwrap(),
            state
        );
        assert_eq!(state.owns_runtime(), owns_runtime);
        assert_eq!(state.counts_toward_target(), counts);
        for (next, expected) in states.into_iter().zip(completion) {
            assert_eq!(
                can_finish_prepared_work(state, next),
                expected,
                "{state:?} → {next:?}"
            );
        }
    }
    assert!(serde_json::from_str::<cma_pools::WarmSandboxState>(r#""bootstrapping""#).is_err());
}

#[test]
fn pool_claim_detach_write_preserves_adoption_and_cleanup_frames() {
    use cma_pools::claim_cleanup_policy::{pool_claim_detach_write, PoolClaimDetachKind::*};

    for (kind, pool, now, expected_update) in [
        (Adoption, "", i64::MIN, Some(i64::MIN)),
        (Adoption, "pool\u{7f}", 12, Some(12)),
        (Cleanup, "pool", 12, None),
    ] {
        let plan = pool_claim_detach_write(kind, pool, now).unwrap();
        assert_eq!(plan.pool_id, pool);
        assert_eq!(plan.min_active_claims, 1);
        assert_eq!(plan.active_claims_delta, -1);
        assert_eq!(plan.detached_at_ms, now);
        assert_eq!(plan.updated_at_ms, expected_update);
    }
    assert!(pool_claim_detach_write(Cleanup, "", 0).is_none());
    assert!(pool_claim_detach_write(Cleanup, "pool\u{7f}", 0).is_none());
}

#[test]
fn pool_write_requires_exactly_one_match() {
    use cma_pools::claim_cleanup_policy::pool_write_matched;

    for (matched, accepted) in [(0, false), (1, true), (2, false), (u64::MAX, false)] {
        assert_eq!(pool_write_matched(matched), accepted);
    }
}

#[test]
fn pool_claim_cleanup_needs_finality_and_applied_settlement() {
    use cma_pools::claim_cleanup_policy::{
        pool_claim_cleanup_step, PoolClaimCleanupStep, PoolClaimFinish,
    };
    use cma_types::OutboxStatus;

    for (finish, allowed_step) in [
        (PoolClaimFinish::NotAttempted, PoolClaimCleanupStep::Finish),
        (PoolClaimFinish::Superseded, PoolClaimCleanupStep::Stop),
        (
            PoolClaimFinish::Applied(OutboxStatus::Pending),
            PoolClaimCleanupStep::Stop,
        ),
        (
            PoolClaimFinish::Applied(OutboxStatus::GuardPending),
            PoolClaimCleanupStep::Stop,
        ),
        (
            PoolClaimFinish::Applied(OutboxStatus::DeadLetter),
            PoolClaimCleanupStep::Stop,
        ),
        (
            PoolClaimFinish::Applied(OutboxStatus::Settled),
            PoolClaimCleanupStep::DeleteLease,
        ),
    ] {
        assert_eq!(
            pool_claim_cleanup_step(false, finish),
            PoolClaimCleanupStep::Defer
        );
        assert_eq!(pool_claim_cleanup_step(true, finish), allowed_step);
    }
}

#[test]
fn pool_lease_write_reads_back_only_a_held_predecessor_after_a_miss() {
    use cma_pools::{
        pool_lease_write_step, PoolLeaseFenceReadback, PoolLeasePredecessor, PoolLeaseWriteStep,
    };

    let held = PoolLeasePredecessor::Held(7);
    for readback in [
        None,
        Some(PoolLeaseFenceReadback::Current),
        Some(PoolLeaseFenceReadback::Superseded),
        Some(PoolLeaseFenceReadback::StaleFence),
    ] {
        assert_eq!(
            pool_lease_write_step(1, held, readback),
            PoolLeaseWriteStep::Applied
        );
    }
    for matched in [0, 2, u64::MAX] {
        assert_eq!(
            pool_lease_write_step(matched, held, None),
            PoolLeaseWriteStep::ReadHeldFence(7),
        );
        for (observed, expected) in [
            (
                PoolLeaseFenceReadback::Current,
                PoolLeaseWriteStep::Superseded,
            ),
            (
                PoolLeaseFenceReadback::Superseded,
                PoolLeaseWriteStep::Superseded,
            ),
            (
                PoolLeaseFenceReadback::StaleFence,
                PoolLeaseWriteStep::StaleFence,
            ),
        ] {
            assert_eq!(
                pool_lease_write_step(matched, held, Some(observed)),
                expected
            );
        }
        for predecessor in [
            PoolLeasePredecessor::Unfenced,
            PoolLeasePredecessor::Durable(7),
        ] {
            assert_eq!(
                pool_lease_write_step(matched, predecessor, None),
                PoolLeaseWriteStep::Superseded,
            );
        }
    }
}

#[test]
fn cleanup_pool_lease_identity_rejects_malformed_strings() {
    use cma_pools::claim_cleanup_policy::cleanup_pool_id_valid;

    for accepted in ["pool", " pool ", "池"] {
        assert!(cleanup_pool_id_valid(accepted));
    }
    for refused in ["", " ", "\u{2003}", "a\n", "a\u{7f}", "a\u{9f}"] {
        assert!(!cleanup_pool_id_valid(refused));
    }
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
fn prepared_release_matching_uses_only_the_captured_lane() {
    use cma_pools::prepared_plan_set::{prepared_release_matches, PreparedLaneReleaseChanged};
    use cma_pools::{released_runtime::ReleasedLane, warm_pool::WarmPoolLane};

    assert_eq!(
        prepared_release_matches(WarmPoolLane::Agent, "agent", Some("machine"), "agent"),
        Ok(ReleasedLane::Agent),
    );
    assert_eq!(
        prepared_release_matches(WarmPoolLane::Machine, "agent", Some("machine"), "machine"),
        Ok(ReleasedLane::Machine),
    );
    assert_eq!(
        prepared_release_matches(WarmPoolLane::Agent, "agent", Some("machine"), "machine"),
        Err(PreparedLaneReleaseChanged),
    );
    assert_eq!(
        prepared_release_matches(WarmPoolLane::Machine, "agent", None, "agent"),
        Err(PreparedLaneReleaseChanged),
    );
    assert_eq!(
        prepared_release_matches(WarmPoolLane::Machine, "agent", Some(""), ""),
        Ok(ReleasedLane::Machine),
    );
}

#[test]
fn prepared_lane_plan_checks_keep_release_and_target_refusal_order() {
    use cma_pools::prepared_plan_set::{
        prepared_selected_capacity, validate_prepared_lane_target, PreparedLaneReleaseChanged,
        PreparedLaneTargetError,
    };

    assert_eq!(prepared_selected_capacity::<u8>(None, "agent"), Ok(None));
    assert_eq!(prepared_selected_capacity(Some(("agent", 7)), "agent"), Ok(Some(7)));
    assert_eq!(
        prepared_selected_capacity(Some(("agent", 7)), "machine"),
        Err(PreparedLaneReleaseChanged),
    );
    for target in [i32::MIN, -1, 0] {
        assert_eq!(validate_prepared_lane_target(target, None, false), Ok(()));
    }
    for replicas in [None, Some(0)] {
        for has_plan in [true, false] {
            assert_eq!(
                validate_prepared_lane_target(1, replicas, has_plan),
                Err(PreparedLaneTargetError::Disabled),
            );
        }
    }
    assert_eq!(
        validate_prepared_lane_target(1, Some(1), false),
        Err(PreparedLaneTargetError::MissingPlan),
    );
    assert_eq!(validate_prepared_lane_target(i32::MAX, Some(1), true), Ok(()));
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
fn lane_candidate_generation_keeps_abort_and_collision_order() {
    use cma_pools::release_step::{
        lane_generation_step, LaneGenerationStep::*, MAX_RELEASE_GENERATIONS,
    };
    use cma_pools::warm_pool::{LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget};

    assert_eq!(MAX_RELEASE_GENERATIONS, 1_024);
    let mut lane = LaneRelease::bootstrap(WarmPoolLane::Agent);
    lane.release_seq = 7;
    let mut stored = WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::LaneDefault,
        status: WarmPoolStatus::Draining,
        isolation_profile_sha256: "0".repeat(64),
        target_replicas: 0,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 8,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    let step = |target: &WarmPoolTarget, image: &str, generation| {
        lane_generation_step(Some((target, image)), &lane, "desired", generation)
    };
    assert_eq!(lane_generation_step(None, &lane, "desired", 1_023), UseCurrent);
    assert_eq!(step(&stored, "desired", 1_023), WaitingForRetirement);
    assert_eq!(step(&stored, "other", 1_022), TryNext);
    assert_eq!(step(&stored, "other", 1_023), Exhausted);
    stored.mode = WarmPoolMode::OperatorCustom;
    assert_eq!(step(&stored, "desired", 1_022), TryNext);
    stored.mode = WarmPoolMode::LaneDefault;
    stored.lane_machine = true;
    assert_eq!(step(&stored, "desired", 1_022), TryNext);
    stored.lane_machine = false;
    stored.status = WarmPoolStatus::Retired;
    assert_eq!(step(&stored, "desired", 1_022), TryNext);
    stored.status = WarmPoolStatus::Removing;
    stored.release_seq = 7;
    assert_eq!(step(&stored, "desired", 1_022), TryNext);
    stored.status = WarmPoolStatus::Preparing;
    assert_eq!(step(&stored, "desired", 1_023), UseCurrent);
}

#[test]
fn lane_candidate_readiness_keeps_exact_observed_count() {
    use cma_pools::{
        reconcile_pool_policy::PoolObservation,
        release_step::lane_candidate_readiness,
    };

    let view = PoolObservation {
        matches_binding: false,
        desired_replicas: 4,
        ready_replicas: 2,
        observed: true,
        deleting: false,
        op_fence: None,
    };
    assert_eq!(lane_candidate_readiness(None, 0), (0, false));
    assert_eq!(lane_candidate_readiness(Some(view), 2), (2, true));
    assert_eq!(lane_candidate_readiness(Some(view), 3), (2, false));
    assert_eq!(
        lane_candidate_readiness(Some(PoolObservation { deleting: true, ..view }), 0),
        (2, false),
    );
    assert_eq!(
        lane_candidate_readiness(Some(PoolObservation { observed: false, ..view }), 0),
        (2, false),
    );
}

#[test]
fn lane_retention_respects_exact_release_and_active_size() {
    use cma_pools::release_step::{expired_lane_release_suppressed, lane_default_needs_retarget};
    use cma_pools::warm_pool::{WarmPoolMode, WarmPoolStatus, WarmPoolTarget};

    assert!(!expired_lane_release_suppressed(None, 7, "image"));
    assert!(expired_lane_release_suppressed(Some((7, "image")), 7, "image"));
    assert!(!expired_lane_release_suppressed(Some((7, "image")), 8, "image"));
    assert!(!expired_lane_release_suppressed(Some((7, "image")), 7, "other"));

    let mut target = WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::LaneDefault,
        status: WarmPoolStatus::Active,
        isolation_profile_sha256: "0".repeat(64),
        target_replicas: 2,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 7,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    assert!(!lane_default_needs_retarget(&target, 2));
    assert!(lane_default_needs_retarget(&target, 0));
    assert!(lane_default_needs_retarget(&target, 3));
    for status in [
        WarmPoolStatus::Preparing,
        WarmPoolStatus::Draining,
        WarmPoolStatus::Removing,
        WarmPoolStatus::Retired,
    ] {
        target.status = status;
        assert!(!lane_default_needs_retarget(&target, 0));
    }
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

#[test]
fn pool_drain_diagnostic_uses_earliest_wait_and_strict_cooldown() {
    use cma_pools::{
        reconcile_pool_policy::{plan_drain_claim_diagnostic, DrainClaimDiagnosticPlan::*},
        warm_pool::WarmPoolStatus::*,
    };

    for (status, claims, first, durable, now, expected) in [
        (Active, 1, Some(0), Some(-1), i64::MAX, Skip),
        (Draining, 0, Some(0), Some(-1), i64::MAX, Skip),
        (Draining, 1, None, Some(0), i64::MAX, ObserveWait),
        (Draining, 1, Some(30), Some(10), 120_010, Skip),
        (Draining, 1, Some(30), Some(10), 120_011, ReadOnce),
        (Draining, 1, Some(10), Some(30), 120_011, ReadOnce),
        (
            Draining,
            1,
            Some(i64::MAX),
            Some(i64::MIN),
            i64::MAX,
            ReadOnce,
        ),
        (Draining, 1, Some(i64::MAX), None, i64::MIN, Skip),
    ] {
        assert_eq!(
            plan_drain_claim_diagnostic(status, claims, first, durable, now),
            expected
        );
    }
}

#[test]
fn pool_reconcile_stage_preserves_legacy_drain_and_terminal_dispatch() {
    use cma_pools::{
        reconcile_pool_policy::{pool_reconcile_stage, PoolReconcileStage::*},
        warm_pool::{WarmPoolMode::*, WarmPoolStatus::*},
    };

    for (mode, status, expected) in [
        (LaneDefault, Preparing, Prepare),
        (LaneDefault, Active, Serve),
        (LaneDefault, Draining, Drain),
        (LaneDefault, Removing, Remove),
        (LaneDefault, Retired, Steady),
        (OnDemandCold, Preparing, Prepare),
        (OnDemandCold, Active, Serve),
        (OnDemandCold, Draining, Drain),
        (OnDemandCold, Removing, Remove),
        (OnDemandCold, Retired, Steady),
        (OperatorCustom, Preparing, DrainLegacy),
        (OperatorCustom, Active, DrainLegacy),
        (OperatorCustom, Draining, Drain),
        (OperatorCustom, Removing, Remove),
        (OperatorCustom, Retired, Steady),
    ] {
        assert_eq!(pool_reconcile_stage(mode, status), expected);
    }
}

#[test]
fn pool_serving_prioritizes_expiry_and_inflight_claims() {
    use cma_pools::{
        reconcile_pool_policy::{plan_pool_serve, PoolServePlan::*},
        warm_pool::{WarmPoolMode, WarmPoolStatus, WarmPoolTarget},
    };

    let mut target = WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::OnDemandCold,
        status: WarmPoolStatus::Active,
        isolation_profile_sha256: String::new(),
        target_replicas: 0,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 0,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 5,
        idle_ttl_ms: Some(5),
        op_lease: None,
    };
    assert_eq!(
        plan_pool_serve(&target, true, false, Some(0), 9),
        IdleUntil(10)
    );
    assert_eq!(
        plan_pool_serve(&target, false, true, None, 10),
        ExpiredIdle(10)
    );
    assert_eq!(
        plan_pool_serve(&target, true, false, Some(0), 11),
        ExpiredIdle(11)
    );
    assert_eq!(plan_pool_serve(&target, true, false, None, 9), Resize);
    target.active_claims = 1;
    assert_eq!(
        plan_pool_serve(&target, true, false, Some(1), 10),
        WaitingForClaims
    );
    assert_eq!(plan_pool_serve(&target, true, true, Some(0), 10), Resize);
    assert_eq!(plan_pool_serve(&target, true, false, Some(0), 10), Steady);
}

#[test]
fn candidate_withdrawal_requires_exact_lane_authority() {
    use cma_pools::{
        reconcile_pool_policy::{plan_candidate_withdrawal, CandidateWithdrawal::*},
        warm_pool::{LaneCandidateRelease, LaneRelease, WarmPoolLane},
    };

    let mut lane = LaneRelease::bootstrap(WarmPoolLane::Machine);
    lane.release_seq = 4;
    assert_eq!(
        plan_candidate_withdrawal(None, None, None, "", true, 10),
        InvalidId
    );
    assert_eq!(
        plan_candidate_withdrawal(None, None, None, "pool", true, 10),
        ReadLane
    );
    assert_eq!(
        plan_candidate_withdrawal(Some(&lane), Some(4), None, "pool", true, 10),
        Refuse
    );
    lane.candidate = Some(LaneCandidateRelease {
        pool_id: "pool".into(),
        target_image: "example.invalid/runtime:v1".into(),
        release_seq: 5,
        registered_at_ms: 0,
        deadline_at_ms: 10,
    });
    for (seq, fence, pool, require_expired, now, expected) in [
        (Some(4), Some(7), "pool", true, 10, Fenced(7)),
        (Some(4), Some(7), "pool", true, 9, Refuse),
        (Some(4), None, "pool", false, 9, AtReleaseSequence(4)),
        (Some(5), None, "pool", false, 10, Refuse),
        (None, Some(7), "other", false, 10, Refuse),
    ] {
        assert_eq!(
            plan_candidate_withdrawal(Some(&lane), seq, fence, pool, require_expired, now),
            expected
        );
    }
}

#[test]
fn withdrawn_candidate_drain_preserves_its_greatest_fence() {
    use cma_pools::{
        reconcile_pool_policy::plan_withdrawn_candidate_drain, warm_pool::WarmPoolStatus::*,
    };

    assert_eq!(
        plan_withdrawn_candidate_drain(Preparing, None, 2),
        Some((Preparing, 2))
    );
    assert_eq!(
        plan_withdrawn_candidate_drain(Active, Some(7), 6),
        Some((Active, 7))
    );
    assert_eq!(
        plan_withdrawn_candidate_drain(Active, Some(7), 8),
        Some((Active, 8))
    );
    assert_eq!(plan_withdrawn_candidate_drain(Removing, Some(7), 6), None);
}

#[test]
fn pool_status_write_requires_exact_predecessor_and_frames_the_mutation() {
    use cma_pools::{
        reconcile_pool_policy::{plan_pool_status_write, PoolStatusWrite, PoolStatusWritePlan},
        warm_pool::{
            WarmPoolMode::LaneDefault, WarmPoolStatus::*, WarmPoolTarget, WarmPoolTransitionError,
        },
    };
    let mut target = WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: LaneDefault,
        status: Removing,
        isolation_profile_sha256: String::new(),
        target_replicas: 0,
        operator_replicas: Some(0),
        active_claims: 0,
        release_seq: 0,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    assert_eq!(
        plan_pool_status_write(&target, 1, 2, Removing, Preparing, None, 0),
        Ok(None),
    );
    assert_eq!(
        plan_pool_status_write(&target, 1, 1, Draining, Removing, None, 0),
        Ok(None),
    );
    assert_eq!(
        plan_pool_status_write(&target, 1, 1, Removing, Preparing, None, 0),
        Err(WarmPoolTransitionError::InvalidEdge {
            from: Removing,
            to: Preparing
        }),
    );
    assert_eq!(
        plan_pool_status_write(&target, 1, 1, Removing, Retired, Some(5), 6),
        Ok(Some(PoolStatusWritePlan {
            require_no_claims: true,
            clear_replicas: true,
            require_no_permit: true,
            write: PoolStatusWrite::Retire {
                held_fence: 5,
                durable_fence: 6
            },
        })),
    );

    target.status = Preparing;
    assert_eq!(
        plan_pool_status_write(&target, 2, 2, Preparing, Active, None, 5),
        Ok(Some(PoolStatusWritePlan {
            require_no_claims: false,
            clear_replicas: false,
            require_no_permit: false,
            write: PoolStatusWrite::Unfenced {
                fence_lane_activation: true
            },
        })),
    );
    assert_eq!(
        plan_pool_status_write(&target, 2, 2, Preparing, Draining, Some(5), 5),
        Ok(Some(PoolStatusWritePlan {
            require_no_claims: false,
            clear_replicas: true,
            require_no_permit: false,
            write: PoolStatusWrite::Fenced(5),
        })),
    );
    target.status = Draining;
    target.active_claims = 1;
    assert_eq!(
        plan_pool_status_write(&target, 2, 2, Draining, Removing, None, 5),
        Err(WarmPoolTransitionError::ActiveClaimsRemaining {
            from: Draining,
            to: Removing,
            active_claims: 1,
        }),
    );
}

#[test]
fn a_reference_in_any_lane_holds_a_draining_pool() {
    use cma_pools::{
        reconcile_pool_policy::{plan_pool_drain, PoolDrainPlan::*},
        warm_pool::{LaneRelease, WarmPoolLane, WarmPoolStatus::Draining},
    };

    let free = LaneRelease::bootstrap(WarmPoolLane::Agent);
    let mut holds = LaneRelease::bootstrap(WarmPoolLane::Machine);
    holds.active_default_pool_id = Some("pool".to_owned());
    for (lanes, expected) in [
        (vec![holds.clone(), free.clone()], WaitingForClaims),
        (vec![free.clone(), holds.clone()], WaitingForClaims),
        (
            vec![free.clone(), holds.clone(), free.clone()],
            WaitingForClaims,
        ),
        (vec![free.clone(), free], CheckRemoval),
    ] {
        assert_eq!(
            plan_pool_drain(Draining, 0, None, "pool", &lanes, None, 20),
            expected
        );
    }
}

#[test]
fn pool_drain_prioritizes_live_replicas_then_custody_and_cooldown() {
    use cma_pools::{
        reconcile_pool_policy::{plan_pool_drain, pool_scale_down_holds_claims, PoolDrainPlan::*},
        warm_pool::{
            LaneCandidateRelease, LaneRelease, WarmPoolLane,
            WarmPoolStatus::{Active, Draining},
        },
    };

    assert!(pool_scale_down_holds_claims(1, Some(1), 0));
    assert!(!pool_scale_down_holds_claims(1, None, 0));
    assert!(!pool_scale_down_holds_claims(1, Some(0), 0));
    assert!(!pool_scale_down_holds_claims(1, Some(1), 1));
    assert!(!pool_scale_down_holds_claims(0, Some(1), 0));
    let mut lane = LaneRelease::bootstrap(WarmPoolLane::Agent);
    lane.active_default_pool_id = Some("pool".to_owned());
    let referenced = &[lane][..];
    let none: &[LaneRelease] = &[];
    for (status, claims, replicas, observed_lanes, after, now, expected) in [
        (
            Draining,
            0,
            Some(1),
            referenced,
            Some(20),
            10,
            StopSpareCreation,
        ),
        (Draining, 1, Some(1), none, None, 10, WaitingForClaims),
        (Draining, 1, None, none, Some(20), 10, WaitingForClaims),
        (
            Draining,
            0,
            Some(0),
            referenced,
            Some(20),
            10,
            WaitingForClaims,
        ),
        (Draining, 0, None, none, Some(20), 10, WaitingUntil(20)),
        (Draining, 0, Some(0), none, Some(20), 20, CheckRemoval),
        (Draining, 0, None, none, None, i64::MIN, CheckRemoval),
        (Active, 0, None, none, None, 20, WaitingForClaims),
    ] {
        assert_eq!(
            plan_pool_drain(status, claims, replicas, "pool", observed_lanes, after, now),
            expected
        );
    }
    let mut other_lane = LaneRelease::bootstrap(WarmPoolLane::Machine);
    other_lane.candidate = Some(
        LaneCandidateRelease::new("pool".into(), "example.invalid/runtime:v1".into(), 1, 0)
            .unwrap(),
    );
    let observed = [LaneRelease::bootstrap(WarmPoolLane::Agent), other_lane];
    assert_eq!(
        plan_pool_drain(Draining, 0, None, "pool", &observed, None, 20),
        WaitingForClaims
    );
    assert_eq!(
        plan_pool_drain(Draining, 0, None, "different", &observed, None, 20),
        CheckRemoval
    );
}

#[test]
fn sequential_claim_requires_a_writable_target_and_exact_bootstrap_lane() {
    use cma_pools::{
        plan_claim_target_admission,
        warm_pool::{WarmPoolMode::*, WarmPoolStatus::*},
        ClaimBootstrapLane::*,
        ClaimTargetAdmission::*,
    };

    let observed = |active_default, candidate| Observed {
        active_default,
        candidate,
    };
    for (mode, status, replicas, refill, fallback, lane, expected) in [
        (LaneDefault, Active, 1, true, false, Unread, IncrementActive),
        (LaneDefault, Active, 0, false, true, Unread, Refuse),
        (LaneDefault, Preparing, 0, false, true, Unread, Refuse),
        (
            LaneDefault,
            Preparing,
            1,
            false,
            false,
            Unread,
            ReadBootstrapLane,
        ),
        (
            LaneDefault,
            Preparing,
            1,
            true,
            true,
            observed(None, None),
            PromoteBootstrap,
        ),
        (
            LaneDefault,
            Preparing,
            1,
            false,
            true,
            observed(None, Some("pool")),
            PromoteBootstrap,
        ),
        (
            LaneDefault,
            Preparing,
            1,
            false,
            true,
            observed(None, Some("Pool")),
            Refuse,
        ),
        (
            LaneDefault,
            Preparing,
            1,
            false,
            true,
            observed(Some("pool"), Some("pool")),
            Refuse,
        ),
        (
            LaneDefault,
            Preparing,
            1,
            false,
            false,
            observed(None, None),
            Refuse,
        ),
        (LaneDefault, Draining, 1, false, true, Unread, Refuse),
        (
            OnDemandCold,
            Active,
            0,
            false,
            false,
            Unread,
            IncrementActive,
        ),
        (OnDemandCold, Active, 0, true, false, Unread, Refuse),
        (OnDemandCold, Preparing, 0, false, true, Unread, Refuse),
        (OperatorCustom, Active, 1, false, true, Unread, Refuse),
    ] {
        assert_eq!(
            plan_claim_target_admission("pool", mode, status, replicas, refill, fallback, lane),
            expected,
        );
    }
}

#[test]
fn pool_claim_replay_preserves_the_exact_provider_name() {
    use cma_pools::{normalize_pool_claim_name, pool_claim_replay_matches, PoolClaimIdentity};

    for (stored, normalized) in [
        ("", "cma-claim-"),
        ("cma-claim-", "cma-claim-"),
        ("cma-claim-x", "cma-claim-x"),
        ("cma-claim", "cma-claim-cma-claim"),
        ("CMA-claim-x", "cma-claim-CMA-claim-x"),
        ("é", "cma-claim-é"),
    ] {
        assert_eq!(normalize_pool_claim_name(stored), normalized);
    }
    let requested = || PoolClaimIdentity {
        pool_id: "pool",
        sandbox_id: "sandbox",
        claim_name: "cma-claim-x",
        owner_id: "owner",
        op_id: "create",
        origin_fence: 1,
    };
    for (pool_id, sandbox_id, claim_name, accepted) in [
        ("pool", "sandbox", "x", true),
        ("pool", "sandbox", "cma-claim-x", true),
        ("pool", "sandbox", "X", false),
        ("pool", "other", "x", false),
        ("other", "sandbox", "x", false),
    ] {
        assert_eq!(
            pool_claim_replay_matches(
                PoolClaimIdentity {
                    pool_id,
                    sandbox_id,
                    claim_name,
                    ..requested()
                },
                requested()
            ),
            accepted,
        );
    }
    for foreign in [
        PoolClaimIdentity {
            owner_id: "other-owner",
            ..requested()
        },
        PoolClaimIdentity {
            op_id: "other-operation",
            ..requested()
        },
        PoolClaimIdentity {
            origin_fence: 2,
            ..requested()
        },
    ] {
        assert!(!pool_claim_replay_matches(foreign, requested()));
    }
}

#[test]
fn claim_adoption_evidence_requires_the_original_settled_debt() {
    use cma_pools::pool_claim_adopted_evidence;

    for (key, status, evidence, accepted) in [
        (
            Some("debt"),
            Some("settled"),
            Some("pool_claim_adopted"),
            true,
        ),
        (
            Some("other"),
            Some("settled"),
            Some("pool_claim_adopted"),
            false,
        ),
        (
            Some("debt"),
            Some("guard_pending"),
            Some("pool_claim_adopted"),
            false,
        ),
        (
            Some("debt"),
            Some("settled"),
            Some("provider_deleted"),
            false,
        ),
        (None, Some("settled"), Some("pool_claim_adopted"), false),
        (Some("debt"), None, Some("pool_claim_adopted"), false),
        (Some("debt"), Some("settled"), None, false),
    ] {
        assert_eq!(
            pool_claim_adopted_evidence("debt", key, status, evidence),
            accepted
        );
    }
}

#[test]
fn claim_detach_pool_requires_the_settled_pool() {
    use cma_pools::claim_cleanup_policy::{
        authorize_claim_detach_pool, CleanupLeasePoolError, PoolClaimDetachKind::*,
    };

    assert_eq!(
        authorize_claim_detach_pool(Cleanup, "pool-a", "pool-a"),
        Ok(())
    );
    assert_eq!(
        authorize_claim_detach_pool(Adoption, "pool-a", "pool-b"),
        Err(CleanupLeasePoolError::DifferentPool)
    );
    assert_eq!(
        authorize_claim_detach_pool(Cleanup, "pool-a", " "),
        Err(CleanupLeasePoolError::Malformed)
    );
    assert_eq!(authorize_claim_detach_pool(Adoption, " ", " "), Ok(()));
}

#[test]
fn parent_claim_receipt_only_reads_back_a_superseded_guard() {
    use cma_pools::{
        plan_pool_claim_parent_receipt, PoolClaimFenceReadback, PoolClaimParentDecision::*,
        PoolClaimParentReceipt::*, PoolClaimParentWrite::*,
    };
    for (write, receipt, observed, expected) in [
        (Guard, Applied, None, Accept),
        (Adopt, StaleFence, None, RefuseStaleFence),
        (Guard, Superseded, None, ReadFence),
        (
            Guard,
            Superseded,
            Some(PoolClaimFenceReadback::StaleFence),
            RefuseStaleFence,
        ),
        (
            Guard,
            Superseded,
            Some(PoolClaimFenceReadback::Current),
            RefuseSuperseded,
        ),
        (
            Guard,
            Superseded,
            Some(PoolClaimFenceReadback::Superseded),
            RefuseSuperseded,
        ),
        (Adopt, Superseded, None, RefuseSuperseded),
        (
            Adopt,
            Superseded,
            Some(PoolClaimFenceReadback::StaleFence),
            RefuseSuperseded,
        ),
    ] {
        assert_eq!(
            plan_pool_claim_parent_receipt(write, receipt, observed),
            expected
        );
    }
}

#[test]
fn cold_pool_order_uses_active_state_generation_and_pool_identity() {
    use cma_pools::prefer_cold_pool;

    assert!(prefer_cold_pool((false, 0, "pool-z"), None));
    assert!(prefer_cold_pool(
        (true, 0, "pool-a"),
        Some((false, u64::MAX, "pool-z")),
    ));
    assert!(!prefer_cold_pool(
        (false, u64::MAX, "pool-z"),
        Some((true, 0, "pool-a")),
    ));
    assert!(prefer_cold_pool(
        (true, 2, "pool-a"),
        Some((true, 1, "pool-z")),
    ));
    assert!(prefer_cold_pool(
        (true, 2, "pool-z"),
        Some((true, 2, "pool-a")),
    ));
    assert!(prefer_cold_pool(
        (true, 2, "pool-aa"),
        Some((true, 2, "pool-a")),
    ));
    assert!(!prefer_cold_pool(
        (true, 2, "pool-a"),
        Some((true, 2, "pool-a")),
    ));
}

#[test]
fn occupied_pool_generation_keeps_every_prior_observation() {
    use cma_pools::observe_occupied_pool_generation;

    assert_eq!(observe_occupied_pool_generation(None, 0), 0);
    assert_eq!(observe_occupied_pool_generation(Some(9), 3), 9);
    assert_eq!(observe_occupied_pool_generation(Some(9), 12), 12);
}

#[test]
fn writable_pool_resolution_keeps_cold_before_transition_and_saturates_generation() {
    use cma_pools::{finish_writable_pool, WritablePoolShape};

    assert_eq!(
        finish_writable_pool(Some((false, 2, "pool-cold".to_owned())), true, Some(8)),
        WritablePoolShape::Live {
            pool_id: "pool-cold".to_owned(),
            active: false,
        },
    );
    assert_eq!(
        finish_writable_pool(None, true, Some(8)),
        WritablePoolShape::Transitioning,
    );
    for (occupied, next_generation) in [(None, 0), (Some(8), 9), (Some(u64::MAX), u64::MAX)] {
        assert_eq!(
            finish_writable_pool(None, false, occupied),
            WritablePoolShape::Absent { next_generation },
        );
    }
}

#[test]
fn writable_shape_selection_and_cold_drain_veto_are_exact() {
    use cma_pools::{
        plan_writable_shape_row,
        warm_pool::{WarmPoolLane::*, WarmPoolMode::*, WarmPoolStatus::*},
        WritableShapeRow::*,
    };

    let row = |mode, status, replicas, selected| {
        plan_writable_shape_row(Agent, Agent, mode, status, replicas, "pool", selected)
    };
    assert_eq!(
        row(LaneDefault, Active, 1, Some("pool")),
        SelectedDefault { active: true }
    );
    assert_eq!(
        row(LaneDefault, Preparing, 1, Some("pool")),
        SelectedDefault { active: false }
    );
    assert_eq!(row(LaneDefault, Active, 0, Some("pool")), Ignore);
    assert_eq!(row(LaneDefault, Active, 1, Some("other")), Ignore);
    assert_eq!(row(OnDemandCold, Active, 0, None), Cold { active: true });
    assert_eq!(
        row(OnDemandCold, Preparing, 0, None),
        Cold { active: false }
    );
    assert_eq!(row(OnDemandCold, Draining, 0, None), Transitioning);
    assert_eq!(row(OnDemandCold, Removing, 0, None), Transitioning);
    assert_eq!(row(OnDemandCold, Retired, 0, None), Ignore);
    assert_eq!(row(OperatorCustom, Active, 2, None), Ignore);
    assert_eq!(
        plan_writable_shape_row(Agent, Machine, OnDemandCold, Active, 1, "pool", None),
        Ignore
    );
}

#[test]
fn text_order_is_the_byte_order_of_str() {
    use cma_pools::text_order::text_after;

    let texts = [
        "",
        "2027-01-01T00:00:00Z",
        "2027-01-01T00:00:01Z",
        "2027-01-01",
        "a",
        "aa",
        "b",
        "é",
        "pool-1",
        "pool-10",
        "pool-2",
    ];
    for text in texts {
        for other in texts {
            assert_eq!(text_after(text, other), text > other, "{text} {other}");
        }
    }
}

#[test]
fn a_create_waits_only_for_the_pool_that_can_still_come() {
    use cma_pools::provision_route::{
        absent_pool_route, awaited_cold_pool, awaits_first_default, AbsentPoolRoute, StagedDefault,
    };

    assert_eq!(awaited_cold_pool(false, Some("cold")), Some("cold"));
    assert_eq!(awaited_cold_pool(true, Some("cold")), None);
    assert_eq!(awaited_cold_pool::<&str>(false, None), None);

    assert!(awaits_first_default(None));
    assert!(awaits_first_default(Some(None)));
    assert!(!awaits_first_default(Some(Some("pool"))));

    let staged = |same_shape, same_pod_policy| {
        Some(StagedDefault {
            same_shape,
            same_pod_policy,
        })
    };
    for cold in [None, Some("cold")] {
        for generation in [0, 1, u64::MAX] {
            assert_eq!(
                absent_pool_route(staged(true, true), cold, generation),
                AbsentPoolRoute::AwaitDefault
            );
        }
    }
    for other in [
        None,
        staged(true, false),
        staged(false, true),
        staged(false, false),
    ] {
        for generation in [0, 1, u64::MAX] {
            assert_eq!(
                absent_pool_route(other, Some("cold"), generation),
                AbsentPoolRoute::CreateCold("cold")
            );
        }
        assert_eq!(
            absent_pool_route::<&str>(other, None, 0),
            AbsentPoolRoute::UseCached
        );
        for retired in [1, u64::MAX] {
            assert_eq!(
                absent_pool_route::<&str>(other, None, retired),
                AbsentPoolRoute::AwaitReplacement
            );
        }
    }
}

#[test]
fn a_refused_claim_moves_on_only_to_another_pool() {
    use cma_pools::provision_route::{
        claim_refusal, cold_refusal, failed_detach_cleans_up, ClaimRefusal, ColdRefusal,
        StoreFailure,
    };
    use cma_pools::warm_pool::WarmPoolStatus;

    let draining = StoreFailure::NotWritable(WarmPoolStatus::Draining);
    assert_eq!(claim_refusal(draining, 0, 3), ClaimRefusal::Reroute);
    assert_eq!(claim_refusal(draining, 1, 3), ClaimRefusal::Reroute);
    for (attempt, attempts) in [(2, 3), (0, 1), (0, 0), (usize::MAX, usize::MAX)] {
        assert_eq!(
            claim_refusal(draining, attempt, attempts),
            ClaimRefusal::NotWritable(WarmPoolStatus::Draining)
        );
    }
    for (failure, claim, cold, cleans) in [
        (
            StoreFailure::CustodyLost,
            ClaimRefusal::CustodyLost,
            ColdRefusal::Retry,
            true,
        ),
        (
            StoreFailure::Invalid("shape"),
            ClaimRefusal::Permanent("shape"),
            ColdRefusal::Permanent("shape"),
            false,
        ),
        (
            StoreFailure::Other,
            ClaimRefusal::Retry,
            ColdRefusal::Retry,
            false,
        ),
        (
            draining,
            ClaimRefusal::Reroute,
            ColdRefusal::NextGeneration,
            false,
        ),
    ] {
        assert_eq!(claim_refusal(failure, 0, 3), claim);
        assert_eq!(cold_refusal(failure), cold);
        assert_eq!(failed_detach_cleans_up(failure), cleans);
    }
}

#[test]
fn a_failed_adoption_is_cleaned_up_only_when_it_can_never_finish() {
    use cma_pools::provision_route::{failed_adoption, AdoptionFailure, FailedAdoption};

    let end = |failure| failed_adoption(failure, "spent", "refused");
    assert_eq!(
        end(AdoptionFailure::IdentityConflict("foreign")),
        FailedAdoption::CleanUp("foreign")
    );
    for closed in ["spent", "refused"] {
        assert_eq!(
            end(AdoptionFailure::Rejected(closed)),
            FailedAdoption::CleanUp(closed)
        );
    }
    for open in ["busy", "", "spent ", "Refused"] {
        assert_eq!(
            end(AdoptionFailure::Rejected(open)),
            FailedAdoption::KeepClaim
        );
    }
    assert_eq!(end(AdoptionFailure::Other), FailedAdoption::KeepClaim);
}

#[test]
fn a_chosen_pool_is_counted_under_one_name() {
    use cma_pools::{provision_route::pool_hit_label, warm_pool::WarmPoolMode::*};

    for (ready, mode, awaited, label) in [
        (0, OnDemandCold, true, "cold_pool_created"),
        (2, OnDemandCold, true, "cold_pool_created"),
        (2, OnDemandCold, false, "warm_hit"),
        (0, OnDemandCold, false, "cold_pool_hit"),
        (2, LaneDefault, true, "warm_hit"),
        (2, LaneDefault, false, "warm_hit"),
        (0, LaneDefault, true, "warm_empty_cold_create"),
        (0, LaneDefault, false, "warm_empty_cold_create"),
        (2, OperatorCustom, true, "warm_hit"),
        (2, OperatorCustom, false, "warm_hit"),
        (0, OperatorCustom, true, "warm_empty_cold_create"),
        (0, OperatorCustom, false, "warm_empty_cold_create"),
    ] {
        assert_eq!(pool_hit_label(ready, mode, awaited), label);
    }
}

#[test]
fn a_lost_write_is_counted_again_until_the_last_attempt() {
    use cma_pools::spare_retirement::{recount_spares, SPARE_RETIREMENT_ATTEMPTS};

    let lost = Some("surplus_cas_lost");
    for attempt in 0..SPARE_RETIREMENT_ATTEMPTS {
        assert_eq!(recount_spares(attempt, lost), attempt < 7);
        assert!(!recount_spares(attempt, None));
    }
    assert!(!recount_spares(usize::MAX, lost));
}

#[test]
fn only_the_conflict_of_a_lost_write_is_counted_again() {
    use cma_pools::spare_retirement::{recount_spares, SPARE_RETIREMENT_ATTEMPTS};

    for attempt in 0..SPARE_RETIREMENT_ATTEMPTS {
        for other in [
            "",
            "prepared_target_changed",
            "surplus_cas_lost ",
            "surplus_cas_los",
            "Surplus_cas_lost",
            "warm pool operation conflicts with current durable state: surplus_cas_lost",
        ] {
            assert!(!recount_spares(attempt, Some(other)), "{other}");
        }
    }
}

#[test]
fn only_an_unowned_ready_spare_with_an_ended_lease_may_go() {
    use cma_pools::spare_retirement::{retirable_spare, StoredSpare};

    let at = "2027-01-01T00:00:10Z";
    let spare = StoredSpare {
        id: Some("spare"),
        state: Some("ready"),
        owned: false,
        payload_state: Some("ready"),
        revision: Some(3),
        payload_revision: Some(3),
        lease_until: Some("2027-01-01T00:00:09Z"),
        lease_is_time: true,
    };
    assert_eq!(retirable_spare(&spare, at), Some(3));
    let same_second = StoredSpare {
        lease_until: Some(at),
        ..spare
    };
    assert_eq!(retirable_spare(&same_second, at), Some(3));
    for kept in [
        StoredSpare {
            state: Some("installing"),
            ..spare
        },
        StoredSpare {
            state: None,
            ..spare
        },
        StoredSpare {
            owned: true,
            ..spare
        },
        StoredSpare {
            payload_state: Some("retiring"),
            ..spare
        },
        StoredSpare {
            payload_state: None,
            ..spare
        },
        StoredSpare {
            revision: None,
            ..spare
        },
        StoredSpare {
            payload_revision: Some(4),
            ..spare
        },
        StoredSpare {
            payload_revision: None,
            ..spare
        },
        StoredSpare {
            lease_until: Some("2027-01-01T00:00:11Z"),
            ..spare
        },
        StoredSpare {
            lease_until: None,
            ..spare
        },
        StoredSpare {
            lease_is_time: false,
            ..spare
        },
    ] {
        assert_eq!(retirable_spare(&kept, at), None, "{kept:?}");
    }
}

#[test]
fn every_spare_above_the_kept_rows_that_may_go_is_named_once_from_the_last() {
    use cma_pools::spare_retirement::{retiring_spares, RetiringSpare, StoredSpare};

    let at = "2027-01-01T00:00:10Z";
    let free = StoredSpare {
        id: Some("spare"),
        state: Some("ready"),
        owned: false,
        payload_state: Some("ready"),
        revision: Some(3),
        payload_revision: Some(3),
        lease_until: Some("2027-01-01T00:00:09Z"),
        lease_is_time: true,
    };
    let held = StoredSpare {
        owned: true,
        ..free
    };
    for total in 0..6_usize {
        for pattern in 0..1_u32 << total {
            let may_go = |row: usize| (pattern >> row) & 1 == 1;
            let rows: Vec<_> = (0..total)
                .map(|row| if may_go(row) { free } else { held })
                .collect();
            for kept in 0..7 {
                let chosen = retiring_spares(&rows, kept, at);
                let positions: Vec<_> = chosen.iter().map(|spare| spare.position).collect();
                let expected: Vec<_> = (kept.min(total)..total)
                    .rev()
                    .filter(|row| may_go(*row))
                    .collect();
                assert_eq!(positions, expected, "{pattern:b} {kept}");
            }
        }
    }
    let rows = [
        StoredSpare {
            id: Some("early"),
            ..free
        },
        StoredSpare { id: None, ..free },
        StoredSpare {
            id: Some("late"),
            revision: Some(5),
            payload_revision: Some(5),
            ..free
        },
    ];
    let named = |id, position, revision| RetiringSpare {
        id,
        position,
        revision,
    };
    assert_eq!(
        retiring_spares(&rows, 0, at),
        [named("late", 2, 5), named("early", 0, 3)]
    );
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

#[test]
fn prepared_completion_checks_custody_time_and_home_debt_action() {
    use cma_pools::{
        plan_prepared_completion, PreparedCompletionEvidence, PreparedHomeEffect,
        WarmSandboxState::*,
    };

    let evidence = PreparedCompletionEvidence {
        same_id: true,
        same_plan: true,
        same_creation_time: true,
        observation_in_order: true,
        check_in_order: true,
        valid_observation: true,
        valid_check_time: true,
    };
    for (current, next, expected) in [
        (Ready, Retiring, Some(PreparedHomeEffect::Upsert)),
        (Retiring, Retiring, None),
        (Retiring, Retired, Some(PreparedHomeEffect::Settle)),
        (Ready, Ready, None),
    ] {
        let plan = plan_prepared_completion(current, next, 4, 4, evidence).unwrap();
        assert_eq!(plan.revision, 5);
        assert_eq!(plan.home, expected);
    }
    assert!(plan_prepared_completion(Ready, Retired, 4, 4, evidence).is_none());
    assert!(plan_prepared_completion(Ready, Retiring, 5, 4, evidence).is_none());
    assert!(plan_prepared_completion(Ready, Retiring, u64::MAX, u64::MAX, evidence).is_none());
    for refused in [
        PreparedCompletionEvidence {
            same_id: false,
            ..evidence
        },
        PreparedCompletionEvidence {
            same_plan: false,
            ..evidence
        },
        PreparedCompletionEvidence {
            same_creation_time: false,
            ..evidence
        },
        PreparedCompletionEvidence {
            observation_in_order: false,
            ..evidence
        },
        PreparedCompletionEvidence {
            check_in_order: false,
            ..evidence
        },
        PreparedCompletionEvidence {
            valid_observation: false,
            ..evidence
        },
        PreparedCompletionEvidence {
            valid_check_time: false,
            ..evidence
        },
    ] {
        assert!(plan_prepared_completion(Ready, Retiring, 4, 4, refused).is_none());
    }
}

#[test]
fn prepared_completion_retries_only_confirmed_transient_results_below_the_limit() {
    use cma_pools::{prepared_completion_retries, PreparedRetryObservation::*};

    for attempt in [4, 5, 6] {
        for (observation, transient) in [
            (CommitRetry, true),
            (CommitUnknown, false),
            (CommitFailed, false),
            (BodyError { transient: true }, true),
            (BodyError { transient: false }, false),
        ] {
            assert_eq!(
                prepared_completion_retries(observation, attempt, 5),
                transient && attempt == 4
            );
        }
    }
}

#[test]
fn prepared_home_requires_exact_unreleased_request_and_owned_state() {
    use cma_pools::{prepared_home_authority, PreparedHomeEvidence, WarmSandboxState::*};

    for (state, owned) in [
        (Preparing, true),
        (Bootstrapping, true),
        (Ready, true),
        (Retiring, true),
        (Claimed, false),
        (Retired, false),
    ] {
        assert!(!prepared_home_authority(state, None));
        for released in [false, true] {
            for request_matches in [false, true] {
                let evidence = PreparedHomeEvidence {
                    released,
                    request_matches,
                };
                assert_eq!(
                    prepared_home_authority(state, Some(evidence)),
                    owned && !released && request_matches,
                );
            }
        }
    }
}

#[test]
fn prepared_runtime_requires_attached_live_native_claim_and_owned_state() {
    use cma_pools::{
        prepared_runtime_authority, PreparedNativeClaim, PreparedRuntimeHome, WarmSandboxState::*,
    };

    let home = |receipt_present, cleaned, claim_present| {
        Some(PreparedRuntimeHome {
            released: false,
            receipt_present,
            native_claim: Some(PreparedNativeClaim {
                cleaned,
                claim_present,
            }),
        })
    };
    for state in [Preparing, Bootstrapping, Ready, Retiring] {
        assert!(prepared_runtime_authority(
            state,
            1,
            home(true, false, true),
            None,
            "runtime"
        ));
    }
    for state in [Claimed, Retired] {
        assert!(!prepared_runtime_authority(
            state,
            1,
            home(true, false, true),
            None,
            "runtime"
        ));
    }
    assert!(!prepared_runtime_authority(
        Ready,
        1,
        home(true, true, true),
        None,
        "runtime"
    ));
    assert!(!prepared_runtime_authority(
        Ready,
        1,
        home(true, false, false),
        None,
        "runtime"
    ));
    assert!(!prepared_runtime_authority(
        Ready,
        1,
        home(false, false, true),
        None,
        "runtime"
    ));
    assert!(!prepared_runtime_authority(
        Ready,
        2,
        home(true, false, true),
        None,
        "runtime"
    ));
    assert!(!prepared_runtime_authority(
        Ready,
        1,
        home(true, false, true),
        Some("foreign"),
        "runtime"
    ));
}

#[test]
fn pool_claim_custody_reads_only_a_detached_settled_guard() {
    use cma_pools::{plan_pool_claim_custody, PoolClaimCustodyDecision::*};
    use cma_types::OutboxStatus;

    for (guard, lease, adoption, decision) in [
        (None, false, None, Admit),
        (None, true, None, Replay),
        (Some(OutboxStatus::GuardPending), true, None, Replay),
        (Some(OutboxStatus::GuardPending), false, None, Mismatch),
        (Some(OutboxStatus::Settled), false, None, ReadAdoption),
        (Some(OutboxStatus::Settled), false, Some(true), Replay),
        (Some(OutboxStatus::Settled), false, Some(false), Closed),
        (Some(OutboxStatus::Settled), true, Some(true), Closed),
        (Some(OutboxStatus::Pending), false, Some(true), Closed),
        (Some(OutboxStatus::DeadLetter), false, Some(true), Closed),
    ] {
        assert_eq!(plan_pool_claim_custody(guard, lease, adoption), decision);
    }
}

#[test]
fn bulk_claim_requires_the_exact_count_for_each_write_set() {
    use cma_pools::{pool_claim_bulk_applied, PoolClaimBulkEffect::*};

    let unbound = Admit {
        parent_write: false,
    };
    let bound = Admit { parent_write: true };
    assert!(pool_claim_bulk_applied(unbound, 1, 2, 0));
    assert!(!pool_claim_bulk_applied(unbound, 2, 2, 0));
    assert!(pool_claim_bulk_applied(bound, 2, 2, 0));
    assert!(!pool_claim_bulk_applied(bound, 1, 2, 0));
    assert!(!pool_claim_bulk_applied(bound, 2, 1, 0));
    assert!(pool_claim_bulk_applied(Adopt, 3, 0, 1));
    assert!(!pool_claim_bulk_applied(Adopt, 3, 0, 0));
    assert!(!pool_claim_bulk_applied(Adopt, 2, 0, 1));
}

#[test]
fn pool_lease_fence_exceeds_both_authorities_without_wrapping() {
    use cma_pools::pool_lease_successor;

    assert_eq!(pool_lease_successor(3, Some(1)), Some(4));
    assert_eq!(pool_lease_successor(1, Some(3)), Some(4));
    assert_eq!(pool_lease_successor(1, None), Some(2));
    assert_eq!(pool_lease_successor(u64::MAX, Some(1)), None);
    assert_eq!(pool_lease_successor(1, Some(u64::MAX)), None);
    assert_eq!(pool_lease_successor(i64::MAX as u64, None), Some(1 << 63));
}

#[test]
fn pool_lease_cas_keeps_fence_and_revision_observations() {
    use cma_pools::{
        plan_pool_lease_cas, PoolLeaseCasPlan, PoolLeasePredecessor, PoolLeaseRevision,
    };

    assert_eq!(
        plan_pool_lease_cas(9, Some(7), u64::MAX, false),
        PoolLeaseCasPlan {
            predecessor: PoolLeasePredecessor::Held(7),
            revision: PoolLeaseRevision::Keep,
        },
    );
    assert_eq!(
        plan_pool_lease_cas(0, None, 0, true),
        PoolLeaseCasPlan {
            predecessor: PoolLeasePredecessor::Unfenced,
            revision: PoolLeaseRevision::Set(1),
        },
    );
    assert_eq!(
        plan_pool_lease_cas(6, None, i64::MAX as u64 - 1, true),
        PoolLeaseCasPlan {
            predecessor: PoolLeasePredecessor::Durable(6),
            revision: PoolLeaseRevision::Set(i64::MAX),
        },
    );
    assert_eq!(
        plan_pool_lease_cas(6, None, i64::MAX as u64, true),
        PoolLeaseCasPlan {
            predecessor: PoolLeasePredecessor::Durable(6),
            revision: PoolLeaseRevision::Overflow,
        },
    );
}

#[test]
fn fast_pool_claim_uses_the_original_resource_and_fence() {
    use cma_pools::{admit_fast_pool_claim, FastPoolClaimInput};

    let claim = FastPoolClaimInput {
        resource_sandbox: Some("sandbox-a"),
        sandbox_id: "sandbox-a",
        owner_id: "owner-a",
        op_id: "op-a",
        claim_key: "claim-key",
        pool_id: "pool-a",
        claim_name: "claim-a",
        op_fence: 7,
        write_fence: 9,
        prepared_refill: false,
    };
    assert_eq!(admit_fast_pool_claim(&claim), Some(7));
    assert_eq!(
        admit_fast_pool_claim(&FastPoolClaimInput {
            resource_sandbox: Some("sandbox-b"),
            ..claim
        }),
        None,
    );
    assert_eq!(
        admit_fast_pool_claim(&FastPoolClaimInput {
            write_fence: 6,
            ..claim
        }),
        None,
    );
    assert_eq!(
        admit_fast_pool_claim(&FastPoolClaimInput {
            write_fence: i64::MAX as u64 + 1,
            ..claim
        }),
        None,
    );
    assert_eq!(
        admit_fast_pool_claim(&FastPoolClaimInput {
            prepared_refill: true,
            ..claim
        }),
        None,
    );
    assert_eq!(
        admit_fast_pool_claim(&FastPoolClaimInput {
            prepared_refill: true,
            owner_id: "__cma_system_warm_pool__",
            ..claim
        }),
        Some(7),
    );
    assert_eq!(
        admit_fast_pool_claim(&FastPoolClaimInput {
            claim_name: "claim\u{7f}",
            ..claim
        }),
        None,
    );
}

fn member_runtime() -> cma_pools::member_custody::MemberRuntime<'static> {
    cma_pools::member_custody::MemberRuntime {
        id: "runtime",
        generation: Some(1),
        version: "v1",
        boot: Some("boot"),
    }
}

#[test]
fn a_member_belongs_only_to_the_create_that_took_it() {
    use cma_pools::member_custody::{
        member_belongs, same_member_runtime, same_optional_text, AskingSandbox, MemberOwner,
        MemberRuntime,
    };
    for (left, right, same) in [
        (None, None, true),
        (Some("a"), Some("a"), true),
        (Some("a"), Some("b"), false),
        (Some("a"), None, false),
        (None, Some("a"), false),
    ] {
        assert_eq!(same_optional_text(left, right), same, "{left:?} {right:?}");
    }
    let runtime = member_runtime();
    assert!(same_member_runtime(Some(runtime), Some(runtime)));
    for other in [
        None,
        Some(MemberRuntime {
            id: "other",
            ..runtime
        }),
        Some(MemberRuntime {
            generation: Some(2),
            ..runtime
        }),
        Some(MemberRuntime {
            generation: None,
            ..runtime
        }),
        Some(MemberRuntime {
            version: "v2",
            ..runtime
        }),
        Some(MemberRuntime {
            boot: Some("later"),
            ..runtime
        }),
        Some(MemberRuntime {
            boot: None,
            ..runtime
        }),
    ] {
        assert!(!same_member_runtime(Some(runtime), other), "{other:?}");
        assert!(!same_member_runtime(other, Some(runtime)), "{other:?}");
    }
    assert!(!same_member_runtime(None, None));
    let owned = MemberOwner {
        operation: "create",
        owner: "person",
    };
    let sandbox = AskingSandbox {
        operation: Some("create"),
        owner: "person",
        runtime: Some(runtime),
    };
    assert!(member_belongs(&owned, Some(runtime), &sandbox, true, true));
    for other in [
        AskingSandbox {
            operation: None,
            ..sandbox
        },
        AskingSandbox {
            operation: Some("later"),
            ..sandbox
        },
        AskingSandbox {
            owner: "other",
            ..sandbox
        },
        AskingSandbox {
            runtime: None,
            ..sandbox
        },
    ] {
        assert!(
            !member_belongs(&owned, Some(runtime), &other, true, true),
            "{other:?}"
        );
    }
    assert!(!member_belongs(&owned, None, &sandbox, true, true));
    assert!(!member_belongs(
        &owned,
        Some(runtime),
        &sandbox,
        false,
        true
    ));
    assert!(!member_belongs(
        &owned,
        Some(runtime),
        &sandbox,
        true,
        false
    ));
}

#[test]
fn a_prepared_machine_keeps_one_provenance() {
    use cma_pools::member_custody::{
        machine_origin_proved, HomeStorage, MemberHome, MemberOwner, PreparedMachine,
        RetainedMachine,
    };
    use cma_pools::WarmSandboxState;
    let storage = HomeStorage {
        reference: "disk",
        generation: "1",
    };
    let home = MemberHome {
        volume: "volume",
        storage: Some(storage),
        claim: Some("uid"),
    };
    let owner = MemberOwner {
        operation: "create",
        owner: "person",
    };
    let member = PreparedMachine {
        id: "sandbox",
        state: WarmSandboxState::Claimed,
        machine: true,
        owner: Some(owner),
        home: Some(home),
    };
    let sandbox = RetainedMachine {
        id: "sandbox",
        operation: "create",
        owner: "person",
        home: Some(home),
    };
    assert!(machine_origin_proved(&member, &sandbox, true, true));
    assert!(!machine_origin_proved(&member, &sandbox, false, true));
    assert!(!machine_origin_proved(&member, &sandbox, true, false));
    use WarmSandboxState::*;
    for state in [Preparing, Bootstrapping, Ready, Retiring, Retired] {
        assert!(
            !machine_origin_proved(&PreparedMachine { state, ..member }, &sandbox, true, true),
            "{state:?}"
        );
    }
    for other in [
        PreparedMachine {
            id: "other",
            ..member
        },
        PreparedMachine {
            machine: false,
            ..member
        },
        PreparedMachine {
            owner: None,
            ..member
        },
        PreparedMachine {
            owner: Some(MemberOwner {
                owner: "other",
                ..owner
            }),
            ..member
        },
        PreparedMachine {
            owner: Some(MemberOwner {
                operation: "later",
                ..owner
            }),
            ..member
        },
    ] {
        assert!(
            !machine_origin_proved(&other, &sandbox, true, true),
            "{other:?}"
        );
    }
    for other in [
        None,
        Some(MemberHome {
            volume: "other",
            ..home
        }),
        Some(MemberHome {
            storage: None,
            ..home
        }),
        Some(MemberHome {
            storage: Some(HomeStorage {
                reference: "other",
                ..storage
            }),
            ..home
        }),
        Some(MemberHome {
            storage: Some(HomeStorage {
                generation: "2",
                ..storage
            }),
            ..home
        }),
        Some(MemberHome {
            claim: None,
            ..home
        }),
        Some(MemberHome {
            claim: Some("other"),
            ..home
        }),
    ] {
        let changed = RetainedMachine {
            home: other,
            ..sandbox
        };
        assert!(
            !machine_origin_proved(&member, &changed, true, true),
            "{other:?}"
        );
        let prepared = PreparedMachine {
            home: other,
            ..member
        };
        assert!(
            !machine_origin_proved(&prepared, &sandbox, true, true),
            "{other:?}"
        );
        // A part that is missing on both sides proves nothing.
        if other.is_none_or(|home| home.storage.is_none() || home.claim.is_none()) {
            assert!(
                !machine_origin_proved(&prepared, &changed, true, true),
                "{other:?}"
            );
        }
    }
}

#[test]
fn only_a_create_that_rolls_back_cleans_up_its_claim() {
    use cma_pools::member_custody::{claim_cleanup, ClaimCleanup};
    use cma_sandbox_domain::{lease::MajorOpKind::*, OpExecPhase};
    for kind in [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        let expected = match kind {
            ClaimPreparedSandbox => ClaimCleanup::Prepared,
            ProvisionSandbox => ClaimCleanup::Detached,
            _ => ClaimCleanup::Foreign,
        };
        assert_eq!(
            claim_cleanup(kind, OpExecPhase::FencingRollback),
            expected,
            "{kind:?}"
        );
        assert_eq!(
            claim_cleanup(kind, OpExecPhase::Executing),
            ClaimCleanup::Running,
            "{kind:?}"
        );
    }
}

#[test]
fn a_rollback_reads_only_the_reserved_agent() {
    use cma_pools::member_custody::{reserved_agent, MemberAgent};
    let member = MemberAgent {
        sandbox: "sandbox",
        owner: "person",
        workspace: "workspace",
        worktree: "worktree",
    };
    assert!(reserved_agent(&member, &member, true));
    assert!(!reserved_agent(&member, &member, false));
    for other in [
        MemberAgent {
            sandbox: "other",
            ..member
        },
        MemberAgent {
            owner: "other",
            ..member
        },
        MemberAgent {
            workspace: "other",
            ..member
        },
        MemberAgent {
            worktree: "other",
            ..member
        },
    ] {
        assert!(!reserved_agent(&other, &member, true), "{other:?}");
    }
}

#[test]
fn a_prepared_install_counts_only_before_the_first_key() {
    use cma_pools::member_custody::{prepared_install_reusable, FirstCredential};
    use cma_sandbox_domain::{lease::MajorOpKind::*, status::SandboxStatus, OpExecPhase::*};
    let first = FirstCredential {
        managed: true,
        key_generation: 0,
        delivered: false,
        current: false,
        pending: false,
        revoke_debt: false,
        service_grants: false,
        service_scope: false,
    };
    let running = Some((ClaimPreparedSandbox, Executing));
    let fresh = SandboxStatus::Provisioning;
    assert!(prepared_install_reusable(
        fresh, running, true, &first, true
    ));
    assert!(!prepared_install_reusable(
        SandboxStatus::Active,
        running,
        true,
        &first,
        true
    ));
    for operation in [
        None,
        Some((ProvisionSandbox, Executing)),
        Some((ClaimPreparedSandbox, FencingRollback)),
    ] {
        assert!(
            !prepared_install_reusable(fresh, operation, true, &first, true),
            "{operation:?}"
        );
    }
    assert!(!prepared_install_reusable(
        fresh, running, false, &first, true
    ));
    assert!(!prepared_install_reusable(
        fresh, running, true, &first, false
    ));
    for other in [
        FirstCredential {
            managed: false,
            ..first
        },
        FirstCredential {
            key_generation: 1,
            ..first
        },
        FirstCredential {
            delivered: true,
            ..first
        },
        FirstCredential {
            current: true,
            ..first
        },
        FirstCredential {
            pending: true,
            ..first
        },
        FirstCredential {
            revoke_debt: true,
            ..first
        },
        FirstCredential {
            service_grants: true,
            ..first
        },
        FirstCredential {
            service_scope: true,
            ..first
        },
    ] {
        assert!(
            !prepared_install_reusable(fresh, running, true, &other, true),
            "{other:?}"
        );
    }
}

#[test]
fn a_prepared_workspace_counts_only_for_its_own_create() {
    use cma_pools::member_custody::{
        prepared_workspace_counts, AdoptingSandbox, MemberWorkspace, WaitingWorkspace,
    };
    use cma_sandbox_domain::{
        lease::MajorOpKind::*,
        status::{SandboxStatus, WorkspaceStatus},
        OpExecPhase::*,
    };
    let names = MemberWorkspace {
        id: "workspace",
        owner: "person",
        sandbox: "sandbox",
        name: "main",
        path: "/work",
    };
    let waiting = WaitingWorkspace {
        profile_index: Some(0),
        same_profile: true,
        empty_source: true,
        same_execution: true,
        status: WorkspaceStatus::Preparing,
        leased: true,
        commit: None,
    };
    let sandbox = AdoptingSandbox {
        id: "sandbox",
        status: SandboxStatus::Provisioning,
        operation: Some((ClaimPreparedSandbox, Executing, "create:sandbox")),
        credential_delivered: true,
        capture: false,
    };
    let counts = |stored: &MemberWorkspace<'_>,
                  waiting: &WaitingWorkspace<'_>,
                  sandbox: &AdoptingSandbox<'_>| {
        prepared_workspace_counts(true, stored, &names, waiting, "commit", sandbox)
    };
    assert!(counts(&names, &waiting, &sandbox));
    assert!(!prepared_workspace_counts(
        false, &names, &names, &waiting, "commit", &sandbox
    ));
    assert!(counts(
        &names,
        &WaitingWorkspace {
            commit: Some("commit"),
            ..waiting
        },
        &sandbox
    ));
    for other in [
        MemberWorkspace {
            id: "other",
            ..names
        },
        MemberWorkspace {
            owner: "other",
            ..names
        },
        MemberWorkspace {
            sandbox: "other",
            ..names
        },
        MemberWorkspace {
            name: "other",
            ..names
        },
        MemberWorkspace {
            path: "other",
            ..names
        },
    ] {
        assert!(!counts(&other, &waiting, &sandbox), "{other:?}");
    }
    for other in [
        WaitingWorkspace {
            profile_index: Some(1),
            ..waiting
        },
        WaitingWorkspace {
            profile_index: Some(u16::MAX),
            ..waiting
        },
        WaitingWorkspace {
            profile_index: None,
            ..waiting
        },
        WaitingWorkspace {
            same_profile: false,
            ..waiting
        },
        WaitingWorkspace {
            empty_source: false,
            ..waiting
        },
        WaitingWorkspace {
            same_execution: false,
            ..waiting
        },
        WaitingWorkspace {
            leased: false,
            ..waiting
        },
        WaitingWorkspace {
            commit: Some("other"),
            ..waiting
        },
    ] {
        assert!(!counts(&names, &other, &sandbox), "{other:?}");
    }
    use WorkspaceStatus::{Failed, Ready, Removed, Removing};
    for status in [Ready, Removing, Failed, Removed] {
        assert!(
            !counts(&names, &WaitingWorkspace { status, ..waiting }, &sandbox),
            "{status:?}"
        );
    }
    use SandboxStatus as Status;
    for status in [
        Status::Provisioning,
        Status::Active,
        Status::Pausing,
        Status::Paused,
        Status::Reviving,
        Status::Rotating,
        Status::Retiring,
        Status::Failed,
        Status::Retired,
    ] {
        let expected = matches!(status, Status::Provisioning | Status::Active);
        assert_eq!(
            counts(&names, &waiting, &AdoptingSandbox { status, ..sandbox }),
            expected,
            "{status:?}"
        );
    }
    for other in [
        AdoptingSandbox {
            operation: None,
            ..sandbox
        },
        AdoptingSandbox {
            operation: Some((ProvisionSandbox, Executing, "create:sandbox")),
            ..sandbox
        },
        AdoptingSandbox {
            operation: Some((ClaimPreparedSandbox, FencingRollback, "create:sandbox")),
            ..sandbox
        },
        // The Create of another Sandbox with an ID of the same length.
        AdoptingSandbox {
            id: "another",
            ..sandbox
        },
        AdoptingSandbox {
            credential_delivered: false,
            ..sandbox
        },
        AdoptingSandbox {
            capture: true,
            ..sandbox
        },
    ] {
        assert!(!counts(&names, &waiting, &other), "{other:?}");
    }
    for operation in [
        "create:sandbos",
        "delete:sandbox",
        "create:sandbox2",
        "create:",
        "sandbox",
        "",
    ] {
        let other = AdoptingSandbox {
            operation: Some((ClaimPreparedSandbox, Executing, operation)),
            ..sandbox
        };
        assert!(!counts(&names, &waiting, &other), "{operation}");
    }
}

#[test]
fn only_the_reserved_workspace_and_agent_are_adopted() {
    use cma_pools::member_custody::{
        agent_adoption, asks_first_workspace, reserved_workspace, AgentAdoption, AgentRequest,
        MemberOwner,
    };
    use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
    for (index, candidate, expected) in [
        (Some(0), "sandbox", true),
        (Some(1), "sandbox", false),
        (Some(u16::MAX), "sandbox", false),
        (None, "sandbox", false),
        (Some(0), "other", false),
    ] {
        assert_eq!(asks_first_workspace(index, candidate, "sandbox"), expected);
    }
    for (same_profile, candidate, expected) in [
        (true, "person", true),
        (false, "person", false),
        (true, "other", false),
    ] {
        assert_eq!(
            reserved_workspace(same_profile, candidate, "person"),
            expected
        );
    }
    let owned = MemberOwner {
        operation: "create",
        owner: "person",
    };
    let request = AgentRequest {
        operation: Some("create"),
        owner: "person",
        bound: false,
        same_content: true,
        same_workspace_profile: true,
        workspace: "workspace",
    };
    let active = SandboxStatus::Active;
    let ready = WorkspaceStatus::Ready;
    let commits = (Some("commit"), Some("commit"));
    let answer = |request: &AgentRequest<'_>, sandbox, workspace, commits| {
        agent_adoption(&owned, "workspace", request, sandbox, workspace, commits)
    };
    assert_eq!(
        answer(&request, active, ready, commits),
        AgentAdoption::Adopt
    );
    assert_eq!(
        answer(&request, active, ready, (None, None)),
        AgentAdoption::Adopt
    );
    for other in [
        AgentRequest {
            operation: None,
            ..request
        },
        AgentRequest {
            operation: Some("later"),
            ..request
        },
        AgentRequest {
            owner: "other",
            ..request
        },
        AgentRequest {
            bound: true,
            ..request
        },
        AgentRequest {
            same_content: false,
            ..request
        },
        AgentRequest {
            same_workspace_profile: false,
            ..request
        },
        AgentRequest {
            workspace: "other",
            ..request
        },
    ] {
        // A request that means another Agent never reports a Sandbox or Workspace that is not ready.
        for (sandbox, workspace) in [
            (active, ready),
            (SandboxStatus::Paused, WorkspaceStatus::Failed),
        ] {
            assert_eq!(
                answer(&other, sandbox, workspace, commits),
                AgentAdoption::NotReserved,
                "{other:?}"
            );
        }
    }
    use SandboxStatus as Status;
    for status in [
        Status::Provisioning,
        Status::Pausing,
        Status::Paused,
        Status::Reviving,
        Status::Rotating,
        Status::Retiring,
        Status::Failed,
        Status::Retired,
    ] {
        assert_eq!(
            answer(&request, status, WorkspaceStatus::Preparing, commits),
            AgentAdoption::SandboxNotReady,
            "{status:?}"
        );
    }
    use WorkspaceStatus::{Failed, Preparing, Removed, Removing};
    for status in [Preparing, Removing, Failed, Removed] {
        assert_eq!(
            answer(&request, active, status, commits),
            AgentAdoption::WorkspaceNotReady,
            "{status:?}"
        );
    }
    for commits in [
        (Some("commit"), Some("other")),
        (Some("commit"), None),
        (None, Some("commit")),
    ] {
        assert_eq!(
            answer(&request, active, ready, commits),
            AgentAdoption::WorkspaceNotReady,
            "{commits:?}"
        );
    }
}

#[test]
fn a_create_uses_only_its_own_receipt_and_plan() {
    use cma_pools::member_custody::{create_receipt_belongs, install_matches_plan};
    use cma_sandbox_domain::lease::MajorOpKind::*;
    for (execution, reaches) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(
            install_matches_plan(execution, reaches),
            execution && reaches
        );
    }
    for kind in [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        for prepared in [true, false] {
            let expected = match kind {
                ClaimPreparedSandbox => prepared,
                ProvisionSandbox => !prepared,
                _ => false,
            };
            let belongs =
                |fences, operations| create_receipt_belongs(prepared, kind, fences, operations);
            assert_eq!(
                belongs((7, 7), ("op", "op")),
                expected,
                "{kind:?} {prepared}"
            );
            assert!(!belongs((7, 8), ("op", "op")), "{kind:?} {prepared}");
            assert!(!belongs((7, 7), ("op", "other")), "{kind:?} {prepared}");
        }
    }
}

#[test]
fn an_old_member_goes_only_with_its_own_provider_objects() {
    use cma_pools::predecessor_retirement::{detached_member_agrees, DetachedMember, DetachedRow};
    type Change = fn(&mut DetachedMember<'static>);
    let stored = DetachedMember {
        claim: "claim",
        claim_uid: "claim-uid",
        sandbox: Some("member"),
        sandbox_uid: "member-uid",
        volume: "volume",
        volume_uid: "volume-uid",
        pool: "pool",
        image: "image",
    };
    let row = DetachedRow {
        claim: "claim",
        image: Some("image"),
        generation: 1,
        same_receipt: true,
        same_request: true,
    };
    assert!(detached_member_agrees(&stored, &stored, &row));
    let changes: [(&str, Change); 9] = [
        ("claim", |member| member.claim = "other"),
        ("claim UID", |member| member.claim_uid = "other"),
        ("member", |member| member.sandbox = Some("other")),
        ("no member", |member| member.sandbox = None),
        ("member UID", |member| member.sandbox_uid = "other"),
        ("volume", |member| member.volume = "other"),
        ("volume UID", |member| member.volume_uid = "other"),
        ("pool", |member| member.pool = "other"),
        ("image", |member| member.image = "other"),
    ];
    for (case, change) in changes {
        let mut other = stored;
        change(&mut other);
        assert!(!detached_member_agrees(&stored, &other, &row), "{case}");
        assert!(!detached_member_agrees(&other, &stored, &row), "{case}");
    }
    for (case, row) in [
        (
            "another claim name",
            DetachedRow {
                claim: "other",
                ..row
            },
        ),
        (
            "another image",
            DetachedRow {
                image: Some("other"),
                ..row
            },
        ),
        ("no image", DetachedRow { image: None, ..row }),
        (
            "no generation",
            DetachedRow {
                generation: 0,
                ..row
            },
        ),
        (
            "a later generation",
            DetachedRow {
                generation: 2,
                ..row
            },
        ),
        (
            "another receipt",
            DetachedRow {
                same_receipt: false,
                ..row
            },
        ),
        (
            "another request",
            DetachedRow {
                same_request: false,
                ..row
            },
        ),
    ] {
        assert!(!detached_member_agrees(&stored, &stored, &row), "{case}");
    }
}

#[test]
fn a_cleanup_keeps_every_stored_identity() {
    use cma_pools::predecessor_retirement::{
        cleanup_fields_kept, cleanup_identities_missing, cleanup_waits,
    };
    use cma_types::OutboxStatus;
    assert!(cleanup_fields_kept(&[]));
    assert!(cleanup_fields_kept(&[true; 9]));
    for changed in 0..9 {
        let mut fields = [true; 9];
        fields[changed] = false;
        assert!(!cleanup_fields_kept(&fields), "field {changed}");
    }
    for (stored, missing) in [(0, true), (5, true), (8, true), (9, false), (10, true)] {
        assert_eq!(cleanup_identities_missing(stored, 9), missing, "{stored}");
    }
    for (status, waits) in [
        (OutboxStatus::GuardPending, false),
        (OutboxStatus::Pending, true),
        (OutboxStatus::Settled, false),
        (OutboxStatus::DeadLetter, false),
    ] {
        assert_eq!(cleanup_waits(status), waits, "{status:?}");
    }
}

#[test]
fn only_the_receipt_of_this_claim_proves_its_absence() {
    use cma_pools::predecessor_retirement::{claim_absence_proved, CleanupReceipt, EndedClaim};
    let named = "k8s-claim-absent:claim";
    let (uid, member) = (Some("uid-1"), Some("member"));
    for (evidence, uid, stored, claimed, proved) in [
        (Some(named), uid, member, member, true),
        (
            Some("k8s-claim-absent:claim:uid:uid-1"),
            uid,
            member,
            member,
            true,
        ),
        (Some(named), None, member, member, true),
        (Some(named), uid, None, None, true),
        (None, uid, member, member, false),
        (Some(""), uid, member, member, false),
        (Some("k8s-claim-absent:other"), uid, member, member, false),
        (
            Some("k8s-claim-absent:claim:uid:uid-2"),
            uid,
            member,
            member,
            false,
        ),
        (
            Some("k8s-claim-absent:claim:uid:"),
            uid,
            member,
            member,
            false,
        ),
        (
            Some("k8s-claim-absent:claim:uid:"),
            Some(""),
            member,
            member,
            false,
        ),
        (
            Some("k8s-claim-absent:claim:uid:uid-1"),
            None,
            member,
            member,
            false,
        ),
        (Some(named), uid, Some("other"), member, false),
        (Some(named), uid, None, member, false),
        (Some(named), uid, member, None, false),
    ] {
        let receipt = CleanupReceipt {
            evidence,
            member: stored,
        };
        let claim = EndedClaim {
            absent: named,
            uid,
            member: claimed,
        };
        assert_eq!(
            claim_absence_proved(&receipt, &claim),
            proved,
            "{receipt:?} {claim:?}"
        );
    }
}

#[test]
fn an_old_row_goes_only_after_its_claim_has_ended() {
    use cma_pools::predecessor_retirement::{
        predecessor_guard, predecessor_step, PredecessorGuard::*, PredecessorRefusal::*,
        PredecessorStep::*,
    };
    use cma_types::OutboxStatus;
    for (status, guard) in [
        (OutboxStatus::GuardPending, Open),
        (OutboxStatus::Pending, Open),
        (OutboxStatus::Settled, Settled),
        (OutboxStatus::DeadLetter, Ended),
    ] {
        assert_eq!(predecessor_guard(Some(status.as_str())), guard);
    }
    for status in [None, Some(""), Some("Pending"), Some("settled ")] {
        assert_eq!(predecessor_guard(status), Ended, "{status:?}");
    }
    // The answers without and with a stored lease, for each absence and adoption.
    for (guard, absent, adopted, free, leased) in [
        (Open, false, false, Refuse(LeaseMissing), EndClaim),
        (Open, false, true, Refuse(LeaseMissing), EndClaim),
        (Open, true, false, Refuse(LeaseMissing), EndClaim),
        (Open, true, true, Refuse(LeaseMissing), EndClaim),
        (
            Settled,
            false,
            false,
            Refuse(AdoptionUnproved),
            Refuse(LeaseRemains),
        ),
        (Settled, false, true, CheckRetirement, Refuse(LeaseRemains)),
        (Settled, true, false, Delete, Refuse(LeaseRemains)),
        (Settled, true, true, Delete, Refuse(LeaseRemains)),
        (Ended, false, false, Refuse(GuardEnded), Refuse(GuardEnded)),
        (Ended, false, true, Refuse(GuardEnded), Refuse(GuardEnded)),
        (Ended, true, false, Refuse(GuardEnded), Refuse(GuardEnded)),
        (Ended, true, true, Refuse(GuardEnded), Refuse(GuardEnded)),
    ] {
        for (lease, step) in [(false, free), (true, leased)] {
            assert_eq!(
                predecessor_step(guard, lease, absent, adopted),
                step,
                "{guard:?} lease {lease} absent {absent} adopted {adopted}"
            );
        }
    }
}

#[test]
fn an_adopted_old_row_waits_for_its_second_cleanup() {
    use cma_pools::predecessor_retirement::{retirement_step, RetirementDebt, RetirementStep::*};
    assert_eq!(retirement_step(None), Start);
    for status in [
        None,
        Some("guard_pending"),
        Some("pending"),
        Some("settled"),
        Some("dead_letter"),
    ] {
        for (same_member, absent) in [(false, false), (false, true), (true, false), (true, true)] {
            let step = match status {
                Some("pending") if same_member => Wait,
                Some("settled") if absent => Delete,
                _ => Refuse,
            };
            let debt = RetirementDebt {
                status,
                same_member,
                absent,
            };
            assert_eq!(retirement_step(Some(debt)), step, "{debt:?}");
        }
    }
}

#[test]
fn an_old_row_with_a_stored_sandbox_is_refused_before_anything_else() {
    use cma_pools::predecessor_retirement::{predecessor_owner_refusal, PredecessorRefusal::Owned};
    assert_eq!(predecessor_owner_refusal(true), Some(Owned));
    assert_eq!(predecessor_owner_refusal(false), None);
}

#[test]
fn every_refusal_of_an_old_row_has_its_own_text() {
    use cma_pools::predecessor_retirement::{predecessor_refusal, PredecessorRefusal::*};
    for (refusal, text) in [
        (Owned, "predecessor_prepared_is_owned"),
        (LeaseMissing, "predecessor_prepared_lease_unproven"),
        (LeaseRemains, "predecessor_prepared_lease_remains"),
        (AdoptionUnproved, "predecessor_prepared_adoption_unproven"),
        (GuardEnded, "predecessor_prepared_guard_terminal"),
    ] {
        assert_eq!(predecessor_refusal(refusal), text);
    }
}

#[test]
fn only_a_retiring_reservation_is_cleaned_up() {
    use cma_pools::{
        prepared_retirement::{retirement_gate, RetirementGate::*},
        WarmSandboxState,
    };
    for (state, gate) in [
        (WarmSandboxState::Preparing, NotRetiring),
        (WarmSandboxState::Bootstrapping, NotRetiring),
        (WarmSandboxState::Ready, NotRetiring),
        (WarmSandboxState::Claimed, NotRetiring),
        (WarmSandboxState::Retiring, Start),
        (WarmSandboxState::Retired, Ended),
    ] {
        assert_eq!(retirement_gate(state), gate, "{state:?}");
    }
}

#[test]
fn a_home_without_its_claim_is_never_removed() {
    use cma_pools::prepared_retirement::{home_cleanup, HomeCleanup::*, RetiringHome};
    assert_eq!(home_cleanup(None), Nothing);
    for planned in [false, true] {
        for cleaned in [false, true] {
            let home = |owned| {
                Some(RetiringHome {
                    owned,
                    planned,
                    cleaned,
                })
            };
            assert_eq!(home_cleanup(home(false)), OwnerUnknown);
            assert_eq!(
                home_cleanup(home(true)),
                CleanUp {
                    reads_again: planned && !cleaned
                }
            );
        }
    }
}

#[test]
fn only_an_unavailable_provider_is_read_again() {
    use cma_pools::prepared_retirement::cleanup_read_repeats;
    for (unavailable, expired, repeats) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
        (false, true, false),
    ] {
        assert_eq!(cleanup_read_repeats(unavailable, expired), repeats);
    }
}

#[test]
fn pool_claim_adoption_binds_claim_and_optional_pool() {
    use cma_pools::pool_claim_adoption_matches;

    assert!(pool_claim_adoption_matches(
        "a",
        Some("pool-a"),
        "a",
        "pool-a"
    ));
    assert!(pool_claim_adoption_matches("a", None, "a", "pool-a"));
    assert!(!pool_claim_adoption_matches("b", None, "a", "pool-a"));
    assert!(!pool_claim_adoption_matches(
        "a",
        Some("pool-b"),
        "a",
        "pool-a"
    ));
}

#[test]
fn prepared_target_readback_requires_its_exact_snapshot() {
    use cma_pools::{
        qualify_prepared_target_readback, PreparedTargetCount, PreparedTargetReadback,
    };

    let stored = || PreparedTargetReadback {
        id: Some("target"),
        kind: Some("target"),
        target: Some(3),
        schema: Some(2),
        same_bson_plan: true,
    };
    for different in [
        PreparedTargetReadback {
            id: Some("machine-target"),
            ..stored()
        },
        PreparedTargetReadback {
            kind: None,
            ..stored()
        },
        PreparedTargetReadback {
            kind: Some("reservation"),
            ..stored()
        },
        PreparedTargetReadback {
            target: None,
            ..stored()
        },
        PreparedTargetReadback {
            target: Some(0),
            ..stored()
        },
        PreparedTargetReadback {
            target: Some(i64::from(i32::MAX) + 1),
            ..stored()
        },
        PreparedTargetReadback {
            schema: None,
            ..stored()
        },
        PreparedTargetReadback {
            schema: Some(1),
            ..stored()
        },
        PreparedTargetReadback {
            same_bson_plan: false,
            ..stored()
        },
    ] {
        assert_eq!(
            qualify_prepared_target_readback(
                "target",
                2,
                PreparedTargetCount::Capacity,
                &different
            ),
            None,
        );
    }
    let good = stored();
    assert_eq!(
        qualify_prepared_target_readback("target", 2, PreparedTargetCount::Capacity, &good),
        Some(3)
    );
    assert_eq!(
        qualify_prepared_target_readback("target", 2, PreparedTargetCount::Exact(3), &good),
        Some(3)
    );
    assert_eq!(
        qualify_prepared_target_readback("target", 2, PreparedTargetCount::Exact(2), &good),
        None
    );
    assert_eq!(
        qualify_prepared_target_readback(
            "target",
            2,
            PreparedTargetCount::Exact(0),
            &PreparedTargetReadback {
                target: Some(0),
                ..good
            }
        ),
        Some(0),
    );
}
