use cma_pools::{
    cold_generation::{cold_generation_step, ColdGenerationStep},
    warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget},
};

#[test]
fn cold_generation_keeps_exact_lane_and_attempt_bounds() {
    use ColdGenerationStep::{Advance, Exhausted, UseCurrent};

    let target = WarmPoolTarget {
        pool_id: "cold-pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode: WarmPoolMode::OnDemandCold,
        status: WarmPoolStatus::Draining,
        isolation_profile_sha256: "0".repeat(64),
        target_replicas: 0,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 0,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    };
    assert_eq!(
        cold_generation_step(Some(&target), WarmPoolLane::Agent, 0, 1),
        UseCurrent
    );
    assert_eq!(
        cold_generation_step(None, WarmPoolLane::Agent, u64::MAX, 1_024),
        UseCurrent
    );
    assert_eq!(
        cold_generation_step(Some(&target), WarmPoolLane::Machine, 9, 1),
        Advance(10)
    );

    let mut row = target;
    row.mode = WarmPoolMode::LaneDefault;
    assert_eq!(
        cold_generation_step(Some(&row), WarmPoolLane::Agent, 42, 1),
        Advance(43)
    );
    row.mode = WarmPoolMode::OnDemandCold;
    row.status = WarmPoolStatus::Retired;
    for (generation, count, expected) in [
        (7, 1, Advance(8)),
        (1_029, 1_023, Advance(1_030)),
        (1_030, 1_024, Exhausted),
        (u64::MAX - 1, 1, Advance(u64::MAX)),
        (u64::MAX, 1, Exhausted),
    ] {
        assert_eq!(
            cold_generation_step(Some(&row), WarmPoolLane::Agent, generation, count),
            expected
        );
    }
}
