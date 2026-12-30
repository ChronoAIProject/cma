use cma_pools::warm_pool::*;
use cma_sandbox_domain::OpExecPhase;

const VALID_PROFILE_SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const VALID_CLAIM_KEY: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

// Exercise every transition in the five-state admission matrix.
mod matrix {
    use super::*;
    use WarmPoolAdmissionDecision::*;
    use WarmPoolAdmissionRequest::*;

    macro_rules! matrix_row {
        ($name:ident, $status:ident, $mode:ident; $($case:ident: $req:expr => $expected:ident),+ $(,)?) => {
            mod $name {
                use super::*;

                $(
                    #[test]
                    fn $case() {
                        let state = WarmPoolAdmissionState::new(
                            WarmPoolStatus::$status,
                            WarmPoolMode::$mode,
                        );
                        assert_eq!(decide_admission(state, $req), $expected);
                    }
                )+
            }
        };
    }

    matrix_row!(preparing_default, Preparing, LaneDefault;
        claim_blocked_before_promotion: Claim => RejectNotReady,
        promote_blocked_before_ready: PromoteCandidate => Conflict409,
        resize_admitted_while_preparing: Resize { target_replicas: 4 } => Admit,
        new_candidate_preempts_old_candidate: NewCandidateArrived => Preempt,
        retire_or_delete_preempts_preparation: RetireOrDelete => Preempt,
    );

    matrix_row!(active_custom, Active, OperatorCustom;
        claim_admitted: Claim => Admit,
        promote_idempotent_200: PromoteCandidate => Idempotent200,
        resize_admitted: Resize { target_replicas: 6 } => Admit,
        new_candidate_keeps_active_until_cutover: NewCandidateArrived => KeepActiveUntilCutover,
        retire_or_delete_non_default_admitted: RetireOrDelete => Admit,
    );

    matrix_row!(draining_pool, Draining, LaneDefault;
        claim_reroutes_to_current_active: Claim => RerouteToCurrentActive,
        promote_conflicts: PromoteCandidate => Conflict409,
        resize_conflicts: Resize { target_replicas: 2 } => Conflict409,
        new_candidate_is_noop: NewCandidateArrived => NoOp,
        retire_or_delete_idempotent_202: RetireOrDelete => Idempotent202,
    );

    matrix_row!(removing_pool, Removing, LaneDefault;
        claim_is_gone: Claim => Gone410,
        promote_is_gone: PromoteCandidate => Gone410,
        resize_is_gone: Resize { target_replicas: 2 } => Gone410,
        new_candidate_is_noop: NewCandidateArrived => NoOp,
        retire_or_delete_idempotent_202: RetireOrDelete => Idempotent202,
    );

    matrix_row!(retired_tombstone, Retired, LaneDefault;
        claim_is_gone: Claim => Gone410,
        promote_is_gone: PromoteCandidate => Gone410,
        resize_is_gone: Resize { target_replicas: 2 } => Gone410,
        new_candidate_requires_new_generation: NewCandidateArrived => CreateNewGeneration,
        retire_or_delete_idempotent_200: RetireOrDelete => Idempotent200,
    );

    #[test]
    fn preparing_sole_bootstrap_default_promotes_directly_when_cold_fallback_enabled() {
        let mut state =
            WarmPoolAdmissionState::new(WarmPoolStatus::Preparing, WarmPoolMode::LaneDefault);
        state.is_sole_bootstrap_default = true;
        state.allow_cold_fallback_activation = true;
        assert_eq!(decide_admission(state, Claim), PromoteToActiveAndAdmit);

        // Disabled fallback or non-default mode must not promote directly on claim.
        state.allow_cold_fallback_activation = false;
        assert_eq!(decide_admission(state, Claim), RejectNotReady);

        state.allow_cold_fallback_activation = true;
        state.is_sole_bootstrap_default = false;
        assert_eq!(decide_admission(state, Claim), RejectNotReady);

        state.is_sole_bootstrap_default = true;
        state.mode = WarmPoolMode::OperatorCustom;
        assert_eq!(decide_admission(state, Claim), RejectNotReady);
    }

    #[test]
    fn preparing_candidate_promotes_only_once_ready_replicas_meet_target() {
        let mut state =
            WarmPoolAdmissionState::new(WarmPoolStatus::Preparing, WarmPoolMode::LaneDefault);
        assert_eq!(decide_admission(state, PromoteCandidate), Conflict409);

        state.candidate_ready_for_promotion = true;
        assert_eq!(decide_admission(state, PromoteCandidate), Admit);
    }

    #[test]
    fn active_sole_lane_default_refuses_retire_or_delete_with_conflict() {
        let mut state =
            WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault);
        state.is_sole_active_lane_default = true;
        assert_eq!(decide_admission(state, RetireOrDelete), Conflict409);

        state.is_sole_active_lane_default = false;
        assert_eq!(decide_admission(state, RetireOrDelete), Admit);
    }

    #[test]
    fn resize_respects_lane_minimum_bounds_and_cold_pool_zero_replica_rule() {
        let mut active =
            WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::LaneDefault);
        assert_eq!(
            decide_admission(active, Resize { target_replicas: 0 }),
            Admit
        );
        assert_eq!(
            decide_admission(
                active,
                Resize {
                    target_replicas: MAX_TARGET_REPLICAS
                }
            ),
            Admit
        );
        assert_eq!(
            decide_admission(
                active,
                Resize {
                    target_replicas: MAX_TARGET_REPLICAS + 1
                }
            ),
            Conflict409
        );

        active.violates_lane_minimum_replicas = true;
        assert_eq!(
            decide_admission(active, Resize { target_replicas: 1 }),
            Conflict409
        );

        let cold = WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::OnDemandCold);
        assert_eq!(decide_admission(cold, Resize { target_replicas: 0 }), Admit);
        assert_eq!(
            decide_admission(cold, Resize { target_replicas: 1 }),
            Conflict409
        );
    }
}

#[test]
fn status_transitions_enforce_directed_graph_and_invariant_i2() {
    use WarmPoolStatus::*;

    let legal_with_zero_claims = [
        (Preparing, Active),
        (Preparing, Draining),
        (Active, Draining),
        (Draining, Removing),
        (Removing, Retired),
    ];

    for from in WarmPoolStatus::ALL {
        for to in WarmPoolStatus::ALL {
            let expected_ok = legal_with_zero_claims.contains(&(from, to));
            let res_zero = validate_status_transition(from, to, 0);
            assert_eq!(
                res_zero.is_ok(),
                expected_ok,
                "transition {from} -> {to} with 0 claims"
            );

            let res_nonzero = validate_status_transition(from, to, 1);
            if from == Retired {
                assert_eq!(
                    res_nonzero,
                    Err(WarmPoolTransitionError::TerminalTombstoneImmutable)
                );
            } else if expected_ok && to.requires_zero_active_claims() {
                assert_eq!(
                    res_nonzero,
                    Err(WarmPoolTransitionError::ActiveClaimsRemaining {
                        from,
                        to,
                        active_claims: 1,
                    })
                );
            } else {
                assert_eq!(
                    res_nonzero.is_ok(),
                    expected_ok,
                    "transition {from} -> {to} with 1 claim"
                );
            }
        }
    }
}

#[test]
fn enum_wire_representations_match_storage_contract() {
    for (status, wire) in [
        (WarmPoolStatus::Preparing, "preparing"),
        (WarmPoolStatus::Active, "active"),
        (WarmPoolStatus::Draining, "draining"),
        (WarmPoolStatus::Removing, "removing"),
        (WarmPoolStatus::Retired, "retired"),
    ] {
        assert_eq!(status.as_str(), wire);
        assert_eq!(status.to_string(), wire);
        let encoded = serde_json::to_string(&status).unwrap();
        assert_eq!(encoded, format!("\"{wire}\""));
        assert_eq!(
            serde_json::from_str::<WarmPoolStatus>(&encoded).unwrap(),
            status
        );
    }
    assert_eq!(TERMINAL_STATUS_NAMES, ["retired"]);
    assert!(WarmPoolStatus::Retired.is_terminal());
    assert!(!WarmPoolStatus::Removing.is_terminal());
    assert!(WarmPoolStatus::Active.accepts_claims());
    assert!(!WarmPoolStatus::Draining.accepts_claims());
    assert!(WarmPoolStatus::Removing.requires_zero_active_claims());
    assert!(WarmPoolStatus::Retired.requires_zero_active_claims());

    for (mode, wire) in [
        (WarmPoolMode::LaneDefault, "lane_default"),
        (WarmPoolMode::OperatorCustom, "operator_custom"),
        (WarmPoolMode::OnDemandCold, "on_demand_cold"),
    ] {
        assert_eq!(mode.as_str(), wire);
        assert_eq!(mode.to_string(), wire);
        let encoded = serde_json::to_string(&mode).unwrap();
        assert_eq!(encoded, format!("\"{wire}\""));
        assert_eq!(
            serde_json::from_str::<WarmPoolMode>(&encoded).unwrap(),
            mode
        );
    }

    for (lane, wire, is_machine, shard) in [
        (WarmPoolLane::Agent, "agent", false, 157),
        (WarmPoolLane::Machine, "machine", true, 900),
    ] {
        assert_eq!(lane.as_str(), wire);
        assert_eq!(lane.to_string(), wire);
        assert_eq!(lane.is_machine(), is_machine);
        assert_eq!(WarmPoolLane::from_lane_machine(is_machine), lane);
        assert_eq!(lane.shard_id(), shard);
        assert_eq!(lane.shard_id(), pool_shard_id(wire));
        let encoded = serde_json::to_string(&lane).unwrap();
        assert_eq!(encoded, format!("\"{wire}\""));
        assert_eq!(
            serde_json::from_str::<WarmPoolLane>(&encoded).unwrap(),
            lane
        );
    }
}

#[test]
fn warm_pool_target_validates_invariants_and_roundtrips_json() {
    let pool_id = "pool-target-alpha".to_owned();
    let target = WarmPoolTarget {
        pool_id: pool_id.clone(),
        shard_id: pool_shard_id(&pool_id),
        lane_machine: false,
        mode: WarmPoolMode::LaneDefault,
        status: WarmPoolStatus::Active,
        isolation_profile_sha256: VALID_PROFILE_SHA.to_owned(),
        target_replicas: 3,
        operator_replicas: Some(3),
        active_claims: 2,
        release_seq: 4,
        retire_eligible_after_ms: Some(1_000 + DEFAULT_SUPERSEDED_COOLDOWN_MS),
        last_detached_at_ms: 1_000,
        idle_ttl_ms: None,
        op_lease: PoolOpLease::successor(
            None,
            "op-resize-1".to_owned(),
            PoolOpKind::ResizePool,
            "member-a".to_owned(),
            1_000,
        ),
    };
    assert_eq!(target.lane(), WarmPoolLane::Agent);
    assert!(target.validate().is_ok());
    assert!(!target.is_ready_for_removal());
    let mut draining = target.clone();
    draining.status = WarmPoolStatus::Draining;
    assert!(!draining.is_ready_for_removal());
    draining.active_claims = 0;
    assert!(draining.is_ready_for_removal());
    assert!(!target.is_superseded_cooldown_elapsed(120_999));
    assert!(target.is_superseded_cooldown_elapsed(121_000));

    let encoded = serde_json::to_string(&target).unwrap();
    assert!(encoded.contains("\"isolation_profile_sha256\""));
    assert_eq!(
        serde_json::from_str::<WarmPoolTarget>(&encoded).unwrap(),
        target
    );

    // Invariant I2 violations must fail validation.
    let mut bad_removing = target.clone();
    bad_removing.status = WarmPoolStatus::Removing;
    bad_removing.active_claims = 1;
    assert_eq!(
        bad_removing.validate(),
        Err(WarmPoolModelError::NonZeroActiveClaimsInRemoval {
            status: WarmPoolStatus::Removing,
            active_claims: 1,
        })
    );

    let mut bad_retired = target.clone();
    bad_retired.status = WarmPoolStatus::Retired;
    bad_retired.active_claims = 1;
    assert_eq!(
        bad_retired.validate(),
        Err(WarmPoolModelError::NonZeroActiveClaimsInRemoval {
            status: WarmPoolStatus::Retired,
            active_claims: 1,
        })
    );

    let mut bad_shard = target.clone();
    bad_shard.shard_id = (target.shard_id + 1) % SHARD_BUCKET_COUNT;
    assert!(matches!(
        bad_shard.validate(),
        Err(WarmPoolModelError::ShardMismatch { .. })
    ));

    let mut bad_cold = target.clone();
    bad_cold.mode = WarmPoolMode::OnDemandCold;
    bad_cold.target_replicas = 1;
    assert_eq!(
        bad_cold.validate(),
        Err(WarmPoolModelError::ColdPoolNonZeroReplicas { value: 1 })
    );

    bad_cold.target_replicas = 0;
    bad_cold.active_claims = 0;
    bad_cold.last_detached_at_ms = 5_000;
    bad_cold.idle_ttl_ms = Some(DEFAULT_COLD_IDLE_TTL_MS);
    assert!(bad_cold.validate().is_ok());
    assert!(!bad_cold.is_cold_idle_expired(304_999));
    assert!(bad_cold.is_cold_idle_expired(305_000));
}

#[test]
fn cold_idle_deadline_is_last_detach_plus_ttl_only_for_unclaimed_active_cold_pools() {
    let pool_id = "pool-cold-alpha".to_owned();
    let base = WarmPoolTarget {
        pool_id: pool_id.clone(),
        shard_id: pool_shard_id(&pool_id),
        lane_machine: false,
        mode: WarmPoolMode::OnDemandCold,
        status: WarmPoolStatus::Active,
        isolation_profile_sha256: VALID_PROFILE_SHA.to_owned(),
        target_replicas: 0,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 1,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 5_000,
        idle_ttl_ms: None,
        op_lease: None,
    };
    for mode in [
        WarmPoolMode::LaneDefault,
        WarmPoolMode::OperatorCustom,
        WarmPoolMode::OnDemandCold,
    ] {
        for status in [
            WarmPoolStatus::Preparing,
            WarmPoolStatus::Active,
            WarmPoolStatus::Draining,
        ] {
            for active_claims in [0, 1] {
                let target = WarmPoolTarget {
                    mode,
                    status,
                    active_claims,
                    ..base.clone()
                };
                let eligible = mode == WarmPoolMode::OnDemandCold
                    && status == WarmPoolStatus::Active
                    && active_claims == 0;
                assert_eq!(
                    target.cold_idle_deadline_ms(),
                    eligible.then_some(5_000 + DEFAULT_COLD_IDLE_TTL_MS),
                    "{mode:?} {status} {active_claims}"
                );
                assert_eq!(target.is_cold_idle_expired(i64::MAX), eligible);
            }
        }
    }

    // One TTL authority: the predicate flips exactly at the deadline.
    for (idle_ttl_ms, ttl) in [
        (None, DEFAULT_COLD_IDLE_TTL_MS),
        (Some(-1), DEFAULT_COLD_IDLE_TTL_MS),
        (Some(5_000), 5_000),
    ] {
        let target = WarmPoolTarget {
            idle_ttl_ms,
            ..base.clone()
        };
        let deadline = target.cold_idle_deadline_ms().unwrap();
        assert_eq!(deadline, 5_000 + ttl);
        assert!(!target.is_cold_idle_expired(deadline - 1));
        assert!(target.is_cold_idle_expired(deadline));
    }
    let saturated = WarmPoolTarget {
        last_detached_at_ms: i64::MAX,
        ..base
    };
    assert_eq!(saturated.cold_idle_deadline_ms(), Some(i64::MAX));
}

#[test]
fn lane_release_enforces_monotonic_sequence_and_900s_candidate_deadline() {
    let lane = LaneRelease::bootstrap(WarmPoolLane::Machine);
    assert!(lane.validate().is_ok());
    assert_eq!(lane.status, LaneReleaseStatus::Active);
    assert_eq!(lane.status.as_str(), LANE_RELEASE_ACTIVE_STATUS);
    assert_eq!(lane.status.to_string(), "active");
    assert_eq!(lane.release_seq, 0);
    assert_eq!(lane.shard_id, pool_shard_id("machine"));
    let lane_json = serde_json::to_string(&lane).unwrap();
    assert!(lane_json.contains("\"status\":\"active\""));
    assert_eq!(
        serde_json::from_str::<LaneRelease>(&lane_json).unwrap(),
        lane
    );

    let (staged_1, preempted_1) = lane
        .stage_candidate(
            "pool-gen-1".to_owned(),
            "registry.example/runtime@sha256:1111".to_owned(),
            10_000,
        )
        .unwrap();
    assert!(preempted_1.is_none());
    let cand_1 = staged_1.candidate.as_ref().unwrap();
    assert_eq!(cand_1.release_seq, 1);
    assert_eq!(cand_1.deadline_at_ms, 10_000 + 900_000);
    assert!(!cand_1.is_expired(909_999));
    assert!(cand_1.is_expired(910_000));
    assert!(staged_1.is_pool_referenced("pool-gen-1"));

    // Staging a newer candidate preempts the previous one and keeps release_seq strictly monotonic.
    let (staged_2, preempted_2) = staged_1
        .stage_candidate(
            "pool-gen-2".to_owned(),
            "registry.example/runtime@sha256:2222".to_owned(),
            20_000,
        )
        .unwrap();
    assert_eq!(preempted_2.as_deref(), Some("pool-gen-1"));
    assert_eq!(staged_2.candidate.as_ref().unwrap().release_seq, 2);

    // Stale sequence, wrong pool, and expired promotion must all fail cleanly.
    assert_eq!(
        staged_2.promote_candidate("pool-gen-1", 1, 25_000),
        Err(CandidatePromotionError::StaleReleaseSeq)
    );
    assert_eq!(
        staged_2.promote_candidate("pool-other", 2, 25_000),
        Err(CandidatePromotionError::CandidatePoolMismatch)
    );
    assert_eq!(
        staged_2.promote_candidate("pool-gen-2", 2, 920_000),
        Err(CandidatePromotionError::CandidateExpired)
    );

    // Valid promotion advances active pointer and clears candidate.
    let (promoted, superseded) = staged_2.promote_candidate("pool-gen-2", 2, 25_000).unwrap();
    assert!(superseded.is_none());
    assert_eq!(promoted.release_seq, 2);
    assert_eq!(
        promoted.active_default_pool_id.as_deref(),
        Some("pool-gen-2")
    );
    assert!(promoted.candidate.is_none());
    assert!(promoted.is_pool_referenced("pool-gen-2"));

    let lease = PoolOpLease::successor(
        None,
        "lane-release".into(),
        PoolOpKind::PrepareCandidate,
        "member-a".into(),
        0,
    )
    .unwrap();
    let lane_with_custody = LaneRelease {
        op_lease: Some(lease.clone()),
        ..lane
    };
    let (staged, _) = lane_with_custody
        .stage_candidate("pool-with-custody".into(), "image".into(), 0)
        .unwrap();
    assert_eq!(staged.op_lease.as_ref(), Some(&lease));
    let (active, _) = staged.promote_candidate("pool-with-custody", 1, 1).unwrap();
    assert_eq!(active.op_lease, Some(lease));

    // Replaying an older sequence after promotion is rejected as stale.
    assert_eq!(
        promoted.promote_candidate("pool-gen-2", 2, 26_000),
        Err(CandidatePromotionError::StaleReleaseSeq)
    );

    // Next candidate promotes and returns the superseded active default pool id.
    let (staged_3, _) = promoted
        .stage_candidate(
            "pool-gen-3".to_owned(),
            "registry.example/runtime@sha256:3333".to_owned(),
            30_000,
        )
        .unwrap();
    assert_eq!(staged_3.candidate.as_ref().unwrap().release_seq, 3);
    let (promoted_3, superseded_3) = staged_3.promote_candidate("pool-gen-3", 3, 40_000).unwrap();
    assert_eq!(superseded_3.as_deref(), Some("pool-gen-2"));
    assert_eq!(promoted_3.release_seq, 3);
    assert!(!promoted_3.is_pool_referenced("pool-gen-2"));
    assert!(promoted_3.is_pool_referenced("pool-gen-3"));
}

#[test]
fn pool_op_lease_preserves_originating_fence_across_takeover_and_reacquire() {
    let first = PoolOpLease::successor(
        None,
        "op-prepare-1".to_owned(),
        PoolOpKind::PrepareCandidate,
        "member-a".to_owned(),
        1_000,
    )
    .unwrap();
    assert_eq!(first.op_fence, 1);
    assert_eq!(first.originating_fence(), 1);
    assert_eq!(first.deadline_at_ms, 901_000);
    assert_eq!(first.phase, OpExecPhase::Executing);

    let renewed = first.renew(3_000).unwrap();
    assert_eq!(renewed.lease_until_ms, 8_000);
    assert_eq!(renewed.op_fence, 1);

    let taken = renewed.take_over("member-b".to_owned(), 9_000).unwrap();
    assert_eq!(taken.op_fence, 2);
    assert_eq!(taken.originating_fence(), 1);
    assert_eq!(taken.deadline_at_ms, 901_000);
    assert_eq!(
        first.effect_keys("pool-a").pool_claim_lease_key(),
        taken.effect_keys("pool-a").pool_claim_lease_key()
    );

    let reacquired = taken.reacquire_expired(14_000).unwrap();
    assert_eq!(reacquired.op_fence, 3);
    assert_eq!(reacquired.originating_fence(), 1);

    let promoted = first
        .advance_for_promotion("member-b".to_owned(), 20_000)
        .unwrap();
    assert_eq!(promoted.op_id, first.op_id);
    assert_eq!(promoted.op_kind, PoolOpKind::PromoteCandidate);
    assert_eq!(promoted.op_fence, 2);
    assert_eq!(promoted.originating_fence(), 1);
    assert_eq!(promoted.owner_member, "member-b");
    assert_eq!(promoted.lease_until_ms, 25_000);
    assert_eq!(promoted.deadline_at_ms, 50_000);
    assert!(first.advance_for_promotion(String::new(), 20_000).is_none());
}

#[test]
fn pool_claim_lease_validates_identity_and_fence() {
    let lease = PoolClaimLease {
        claim_key: VALID_CLAIM_KEY.to_owned(),
        pool_id: "pool-a".to_owned(),
        sandbox_id: "sbx-1".to_owned(),
        owner_id: SYSTEM_WARM_POOL_OWNER_ID.to_owned(),
        claim_name: "0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
        op_id: "op-provision-1".to_owned(),
        op_fence: 1,
        created_at_ms: 1_000,
    };
    assert!(lease.validate().is_ok());

    let mut zero_fence = lease.clone();
    zero_fence.op_fence = 0;
    assert_eq!(zero_fence.validate(), Err(WarmPoolModelError::ZeroFence));

    let mut bad_key = lease;
    bad_key.claim_key = "not-a-sha256".to_owned();
    assert_eq!(
        bad_key.validate(),
        Err(WarmPoolModelError::InvalidSha256("claim_key"))
    );
}

#[test]
fn lane_release_sequence_exhaustion_preserves_the_selected_pool() {
    let (staged, _) = LaneRelease::bootstrap(WarmPoolLane::Agent)
        .stage_candidate("first".into(), "runtime-a".into(), 0)
        .unwrap();
    let (active, previous) = staged.promote_candidate("first", 1, 1).unwrap();
    assert_eq!(previous, None);
    let saturated = LaneRelease {
        release_seq: 9_223_372_036_854_775_807,
        ..active
    };

    assert_eq!(
        saturated.stage_candidate("second".into(), "runtime-b".into(), 2),
        Err(WarmPoolModelError::SignedRangeOverflow("release_seq"))
    );
    assert_eq!(saturated.active_default_pool_id.as_deref(), Some("first"));
    assert_eq!(saturated.active_image.as_deref(), Some("runtime-a"));
    assert_eq!(saturated.candidate, None);
}

#[test]
fn admission_constructor_and_durable_lease_defaults() {
    assert_eq!(
        WarmPoolAdmissionState::new(WarmPoolStatus::Active, WarmPoolMode::OperatorCustom),
        WarmPoolAdmissionState {
            status: WarmPoolStatus::Active,
            mode: WarmPoolMode::OperatorCustom,
            is_sole_bootstrap_default: false,
            allow_cold_fallback_activation: false,
            is_sole_active_lane_default: false,
            candidate_ready_for_promotion: false,
            violates_lane_minimum_replicas: false,
            active_claims: 0,
        }
    );

    let recorded = serde_json::json!({
        "op_id": "resize", "op_kind": "resize_pool", "op_fence": 7,
        "owner_member": "a", "lease_until_ms": 5000, "deadline_at_ms": 60000,
        "phase": "fencing_rollback"
    });
    let lease: PoolOpLease = serde_json::from_value(recorded.clone()).unwrap();
    assert_eq!(lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(lease.originating_fence(), 7);
    assert_eq!(serde_json::to_value(&lease).unwrap(), recorded);
    assert!(lease.renew(5000).is_none());
    assert!(lease.reacquire_expired(4999).is_none());
    let acquired = lease.reacquire_expired(5000).unwrap();
    assert_eq!(
        serde_json::to_value(acquired).unwrap(),
        serde_json::json!({
            "op_id": "resize", "op_kind": "resize_pool", "op_fence": 8, "admitted_fence": 7,
            "owner_member": "a", "lease_until_ms": 10000, "deadline_at_ms": 60000,
            "phase": "fencing_rollback"
        })
    );
    assert!(lease.take_over("a".to_owned(), 5000).is_none());
    assert!(lease.take_over("b".to_owned(), i64::MAX - 4_999).is_none());
}

#[test]
fn candidate_validation_orders_refusals_and_accepts_a_zero_window() {
    assert_eq!(
        LaneCandidateRelease::new("new".into(), "runtime".into(), 1, i64::MAX),
        Err(WarmPoolModelError::SignedRangeOverflow("deadline_at_ms"))
    );
    let mut candidate = LaneCandidateRelease {
        pool_id: String::new(),
        target_image: String::new(),
        release_seq: 1,
        registered_at_ms: 50,
        deadline_at_ms: 49,
    };
    assert_eq!(
        candidate.validate(),
        Err(WarmPoolModelError::EmptyField("candidate.pool_id"))
    );
    candidate.pool_id = "new".into();
    assert_eq!(
        candidate.validate(),
        Err(WarmPoolModelError::EmptyField("candidate.target_image"))
    );
    candidate.target_image = "runtime".into();
    assert_eq!(
        candidate.validate(),
        Err(WarmPoolModelError::InvalidCandidateWindow {
            registered_at_ms: 50,
            deadline_at_ms: 49
        })
    );
    candidate.deadline_at_ms = 50;
    assert_eq!(candidate.validate(), Ok(()));
    let mut lane = LaneRelease::bootstrap(WarmPoolLane::Agent);
    lane.shard_id = 1024;
    let wrong_shard = WarmPoolModelError::ShardMismatch {
        expected: 157,
        actual: 1024,
    };
    assert_eq!(lane.validate(), Err(wrong_shard.clone()));
    assert_eq!(
        lane.stage_candidate("new".into(), "runtime".into(), 0),
        Err(wrong_shard)
    );
}
