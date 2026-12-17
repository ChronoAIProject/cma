//! `PoolOp 1`: single-track lane releases, symmetric across both lanes.
use layer2_core::warm_pool::{
    pool_shard_id, LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolStatus,
    CANDIDATE_PREWARM_DEADLINE_MS, DEFAULT_SUPERSEDED_COOLDOWN_MS,
};

use super::super::ports::PoolStore;
use super::super::release_controller::{AbortReason, LaneStep};
use super::fakes::{
    binding, configuration, image, spec, target, Harness, StaticShards, Wake, MEMBER,
};
use super::NOW;

/// Make `lane` serve release `version` from an active default with `replicas` Ready members.
async fn serving(harness: &Harness, lane: WarmPoolLane, version: u32, replicas: u32) -> String {
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let record = target(
        lane,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        version,
        replicas,
    );
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, replicas, replicas);
    harness.store.insert(record);
    let mut release = harness.store.lane(lane);
    release.release_seq = 1;
    release.active_image = Some(image(lane, version));
    release.active_default_pool_id = Some(pool_id.clone());
    harness.store.set_lane(release);
    harness.source.release(lane, version, replicas);
    pool_id
}

/// Generation `generation` of `lane` release 1 at the size every fixture here uses.
fn generation_id(lane: WarmPoolLane, generation: u64) -> String {
    configuration(spec(&image(lane, 1), 1000, 1024).with_generation(generation)).config_sha256
}

/// The state an operator create commits when generation 0 of the released shape is a
/// retired tombstone: the lane selects generation 1 at the selection's sequence, 7.
async fn selected_later_generation(
    harness: &Harness,
    lane: WarmPoolLane,
    status: WarmPoolStatus,
) -> (LaneRelease, String) {
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let desired = harness.source.release(lane, 1, 2);
    let tombstone = target(
        lane,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Retired,
        1,
        0,
    );
    assert_eq!(tombstone.target.pool_id, desired.pool_id);
    harness.store.insert(tombstone);
    let selected = configuration(spec(&image(lane, 1), 1000, 1024).with_generation(1));
    let pool_id = selected.config_sha256.clone();
    let mut record = target(lane, WarmPoolMode::LaneDefault, status, 1, 3);
    record.target.pool_id = pool_id.clone();
    record.target.shard_id = pool_shard_id(&pool_id);
    record.target.operator_replicas = Some(3);
    record.target.release_seq = 7;
    record.binding = Some(binding(&selected));
    record.configuration = selected;
    harness.store.insert(record);
    let mut release = harness.store.lane(lane);
    release.release_seq = 7;
    release.active_image = Some(image(lane, 1));
    release.active_default_pool_id = Some(pool_id.clone());
    release.active_operator_replicas = Some(3);
    harness.store.set_lane(release.clone());
    (release, pool_id)
}

#[tokio::test]
async fn a_preparing_selection_at_a_later_generation_is_kept_like_generation_zero() {
    for lane in WarmPoolLane::ALL {
        let harness = Harness::new();
        let (release, selected) =
            selected_later_generation(&harness, lane, WarmPoolStatus::Preparing).await;
        assert_eq!(selected, generation_id(lane, 1));
        let controller = harness.lanes();

        // The target reconciler activates a selected default. The lane controller must not
        // stage the lane's own default as its candidate and later promote it to a new sequence.
        let step = controller.evaluate(&release, MEMBER, NOW).await.unwrap();
        assert_eq!(step, LaneStep::Current);
        assert_eq!(harness.store.lane(lane), release);
        assert_eq!(
            harness.store.target(&selected).target.release_seq,
            release.release_seq
        );
        assert!(harness.wake.take().is_empty());

        // A slow provider never reaches a candidate deadline, so the selection is never drained.
        let late = NOW + CANDIDATE_PREWARM_DEADLINE_MS;
        let step = controller
            .evaluate(&harness.store.lane(lane), MEMBER, late)
            .await
            .unwrap();
        assert_eq!(step, LaneStep::Current);
        let kept = harness.store.target(&selected).target;
        assert_eq!(
            (kept.status, kept.target_replicas),
            (WarmPoolStatus::Preparing, 3)
        );
        assert_eq!(harness.store.lane(lane), release);
    }
}

#[tokio::test]
async fn a_retiring_selection_at_a_later_generation_is_still_replaced() {
    let lane = WarmPoolLane::Agent;
    for status in [
        WarmPoolStatus::Draining,
        WarmPoolStatus::Removing,
        WarmPoolStatus::Retired,
    ] {
        let harness = Harness::new();
        let (release, selected) = selected_later_generation(&harness, lane, status).await;
        let step = harness
            .lanes()
            .evaluate(&release, MEMBER, NOW)
            .await
            .unwrap();
        assert_eq!(
            step,
            LaneStep::Staged {
                pool_id: generation_id(lane, 2)
            },
            "{status:?}"
        );
        let staged = harness.store.lane(lane);
        assert_eq!(
            staged.active_default_pool_id.as_deref(),
            Some(selected.as_str())
        );
        assert_eq!(staged.candidate.unwrap().release_seq, 8);
    }
}

#[tokio::test]
async fn each_lane_stages_waits_for_ready_and_promotes_in_one_cutover() {
    for lane in WarmPoolLane::ALL {
        let harness = Harness::new();
        let old = serving(&harness, lane, 1, 2).await;
        let desired = harness.source.release(lane, 2, 2);
        let controller = harness.lanes();

        let staged = controller
            .evaluate(&harness.store.lane(lane), MEMBER, NOW)
            .await
            .unwrap();
        assert_eq!(
            staged,
            LaneStep::Staged {
                pool_id: desired.pool_id.clone()
            }
        );
        let release = harness.store.lane(lane);
        let candidate = release.candidate.clone().unwrap();
        assert_eq!(candidate.pool_id, desired.pool_id);
        assert_eq!(candidate.release_seq, 2);
        assert_eq!(
            candidate.deadline_at_ms,
            NOW + CANDIDATE_PREWARM_DEADLINE_MS
        );
        assert_eq!(
            release.active_default_pool_id.as_deref(),
            Some(old.as_str())
        );
        let prepared = harness.store.target(&desired.pool_id).target;
        assert_eq!(prepared.status, WarmPoolStatus::Preparing);
        assert_eq!(prepared.target_replicas, 2);
        assert_eq!(harness.wake.take(), [Wake::Pool(desired.pool_id.clone())]);

        harness.control.provide(&desired.pool_id, 2, 1);
        let waiting = controller
            .evaluate(&harness.store.lane(lane), MEMBER, NOW + 1_000)
            .await
            .unwrap();
        assert_eq!(
            waiting,
            LaneStep::Waiting {
                pool_id: desired.pool_id.clone(),
                ready: 1,
                target: 2
            }
        );
        assert_eq!(harness.store.lane(lane).release_seq, 1);
        assert!(harness.wake.take().is_empty());

        harness.control.set_ready(&desired.pool_id, 2);
        let cutover = NOW + 2_000;
        let promoted = controller
            .evaluate(&harness.store.lane(lane), MEMBER, cutover)
            .await
            .unwrap();
        assert_eq!(
            promoted,
            LaneStep::Promoted {
                pool_id: desired.pool_id.clone(),
                superseded_pool_id: Some(old.clone())
            }
        );
        let release = harness.store.lane(lane);
        assert_eq!(release.release_seq, 2);
        assert_eq!(
            release.active_default_pool_id.as_deref(),
            Some(desired.pool_id.as_str())
        );
        assert!(release.candidate.is_none());
        let active = harness.store.target(&desired.pool_id).target;
        assert_eq!(active.status, WarmPoolStatus::Active);
        let superseded = harness.store.target(&old).target;
        assert_eq!(superseded.status, WarmPoolStatus::Draining);
        assert_eq!(superseded.target_replicas, 0);
        assert_eq!(
            superseded.retire_eligible_after_ms,
            Some(cutover + DEFAULT_SUPERSEDED_COOLDOWN_MS)
        );
        assert_eq!(
            harness.wake.take(),
            [
                Wake::Pool(old.clone()),
                Wake::Pool(desired.pool_id.clone()),
                Wake::Prepared(lane)
            ]
        );
        let current = controller
            .evaluate(&harness.store.lane(lane), MEMBER, cutover)
            .await
            .unwrap();
        assert_eq!(current, LaneStep::Current);
    }
}

#[tokio::test]
async fn an_expired_candidate_aborts_while_the_active_default_keeps_serving() {
    for lane in WarmPoolLane::ALL {
        let harness = Harness::new();
        let old = serving(&harness, lane, 1, 2).await;
        let desired = harness.source.release(lane, 2, 2);
        let controller = harness.lanes();
        controller
            .evaluate(&harness.store.lane(lane), MEMBER, NOW)
            .await
            .unwrap();
        harness.control.provide(&desired.pool_id, 2, 1);
        harness.wake.take();

        let expired = NOW + CANDIDATE_PREWARM_DEADLINE_MS;
        let step = controller
            .evaluate(&harness.store.lane(lane), MEMBER, expired)
            .await
            .unwrap();
        assert_eq!(
            step,
            LaneStep::Aborted {
                pool_id: desired.pool_id.clone(),
                reason: AbortReason::Expired
            }
        );
        let release = harness.store.lane(lane);
        assert!(release.candidate.is_none());
        assert_eq!(release.release_seq, 1);
        assert_eq!(
            release.active_default_pool_id.as_deref(),
            Some(old.as_str())
        );
        let active = harness.store.target(&old).target;
        assert_eq!(
            (active.status, active.target_replicas),
            (WarmPoolStatus::Active, 2)
        );
        let aborted = harness.store.target(&desired.pool_id).target;
        assert_eq!(aborted.status, WarmPoolStatus::Draining);
        assert_eq!(aborted.target_replicas, 0);
        assert_eq!(aborted.retire_eligible_after_ms, Some(expired));
        assert_eq!(
            harness.wake.take(),
            [Wake::Pool(desired.pool_id.clone()), Wake::Lane(lane)]
        );

        // The same release is not restaged while its aborted pool still retires.
        let retiring = controller
            .evaluate(&harness.store.lane(lane), MEMBER, expired + 1)
            .await
            .unwrap();
        assert_eq!(
            retiring,
            LaneStep::Retiring {
                pool_id: desired.pool_id.clone()
            }
        );
        assert!(harness.store.lane(lane).candidate.is_none());

        // Even once the aborted pool finishes retiring, the same expired image stays suppressed
        // until the pointer changes away, preventing a fast-retire restaging race.
        {
            let mut guard = harness.store.state();
            let rec = guard.targets.get_mut(&desired.pool_id).unwrap();
            rec.target.status = WarmPoolStatus::Retired;
            rec.target.op_lease = None;
        }
        let suppressed = controller
            .evaluate(&harness.store.lane(lane), MEMBER, expired + 2)
            .await
            .unwrap();
        assert_eq!(suppressed, LaneStep::Current);
        assert!(harness.store.lane(lane).candidate.is_none());

        // Flipping the pointer back to the active image clears suppression so a later push stages.
        harness.source.release(lane, 1, 2);
        assert_eq!(
            controller
                .evaluate(&harness.store.lane(lane), MEMBER, expired + 3)
                .await
                .unwrap(),
            LaneStep::Current
        );
        harness.source.release(lane, 2, 2);
        let restaged = controller
            .evaluate(&harness.store.lane(lane), MEMBER, expired + 4)
            .await
            .unwrap();
        assert!(matches!(restaged, LaneStep::Staged { .. }));
    }
}

#[tokio::test]
async fn a_newer_release_supersedes_a_candidate_that_is_still_warming() {
    let harness = Harness::new();
    let lane = WarmPoolLane::Agent;
    serving(&harness, lane, 1, 2).await;
    let first = harness.source.release(lane, 2, 2);
    let controller = harness.lanes();
    controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW)
        .await
        .unwrap();
    let newest = harness.source.release(lane, 3, 2);
    let aborted = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 1_000)
        .await
        .unwrap();
    assert_eq!(
        aborted,
        LaneStep::Aborted {
            pool_id: first.pool_id.clone(),
            reason: AbortReason::Superseded
        }
    );
    let staged = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 2_000)
        .await
        .unwrap();
    assert_eq!(
        staged,
        LaneStep::Staged {
            pool_id: newest.pool_id.clone()
        }
    );
    assert_eq!(
        harness.store.lane(lane).candidate.unwrap().pool_id,
        newest.pool_id
    );
}

#[tokio::test]
async fn an_operator_target_outranks_the_fixed_default_and_retargets_in_place() {
    let harness = Harness::new();
    let lane = WarmPoolLane::Machine;
    let current = serving(&harness, lane, 1, 2).await;
    let controller = harness.lanes();
    let mut release = harness.store.lane(lane);
    release.active_operator_replicas = Some(5);
    harness.store.set_lane(release);

    let retargeted = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW)
        .await
        .unwrap();
    assert_eq!(
        retargeted,
        LaneStep::Retargeted {
            pool_id: current.clone(),
            target_replicas: 5
        }
    );
    assert_eq!(harness.store.target(&current).target.target_replicas, 5);
    assert_eq!(harness.wake.take(), [Wake::Pool(current.clone())]);

    let desired = harness.source.release(lane, 2, 2);
    controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 1_000)
        .await
        .unwrap();
    assert_eq!(
        harness
            .store
            .target(&desired.pool_id)
            .target
            .target_replicas,
        5
    );
}

#[tokio::test]
async fn only_the_lane_shard_owner_acts_and_missing_lane_records_are_reseeded() {
    let harness = Harness::new();
    let controller = harness.lanes();
    let owner = StaticShards::of(
        MEMBER,
        WarmPoolLane::ALL
            .into_iter()
            .map(WarmPoolLane::shard_id)
            .collect(),
    );
    assert!(controller.pass(&owner, NOW).await.is_empty());
    assert_eq!(harness.store.state().seeds, 1);

    serving(&harness, WarmPoolLane::Agent, 1, 2).await;
    let desired = harness.source.release(WarmPoolLane::Agent, 2, 2);
    let elsewhere = StaticShards::of("cma-1", Vec::new());
    assert!(controller.pass(&elsewhere, NOW).await.is_empty());
    assert!(harness.store.lane(WarmPoolLane::Agent).candidate.is_none());

    let steps: Vec<(WarmPoolLane, LaneStep)> = controller
        .pass(&owner, NOW)
        .await
        .into_iter()
        .map(|(lane, step)| (lane, step.unwrap()))
        .collect();
    assert!(steps.contains(&(
        WarmPoolLane::Agent,
        LaneStep::Staged {
            pool_id: desired.pool_id
        }
    )));
    assert!(steps.contains(&(WarmPoolLane::Machine, LaneStep::Unconfigured)));
}

#[tokio::test]
async fn switching_back_after_retirement_stages_new_generation_without_reviving_tombstone() {
    let harness = Harness::new();
    let lane = WarmPoolLane::Agent;
    let pool_a_gen0 = serving(&harness, lane, 1, 2).await;
    let controller = harness.lanes();

    // 1. Cut over A (gen 0) -> B (gen 0).
    let desired_b = harness.source.release(lane, 2, 2);
    let step = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW)
        .await
        .unwrap();
    assert_eq!(
        step,
        LaneStep::Staged {
            pool_id: desired_b.pool_id.clone()
        }
    );
    harness.control.provide(&desired_b.pool_id, 2, 2);
    let promoted_b = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 1_000)
        .await
        .unwrap();
    assert_eq!(
        promoted_b,
        LaneStep::Promoted {
            pool_id: desired_b.pool_id.clone(),
            superseded_pool_id: Some(pool_a_gen0.clone()),
        }
    );
    assert_eq!(harness.store.lane(lane).release_seq, 2);

    // 2. While A (gen 0) is still Draining in superseded cooldown, switching back to A must
    //    NOT stall for the 120s cooldown: it stages A (gen 1) at release_seq 3 immediately
    //    while leaving A (gen 0) untouched in Draining so it completes cooldown and retires cleanly.
    let draining_before = harness.store.target(&pool_a_gen0);
    assert_eq!(draining_before.target.status, WarmPoolStatus::Draining);
    harness.source.release(lane, 1, 2);
    let staged_a1 = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 2_000)
        .await
        .unwrap();
    let pool_a_gen1 = match staged_a1 {
        LaneStep::Staged { pool_id } => pool_id,
        other => panic!("expected Staged for new A generation during cooldown, got {other:?}"),
    };
    assert_ne!(pool_a_gen1, pool_a_gen0);
    assert_eq!(harness.store.target(&pool_a_gen0), draining_before);

    // 3. Once A (gen 0) reaches Retired tombstone, it remains byte-identical and is never revived.
    {
        let mut guard = harness.store.state();
        let rec = guard.targets.get_mut(&pool_a_gen0).unwrap();
        rec.target.status = WarmPoolStatus::Retired;
        rec.target.op_lease = None;
    }
    let tombstone_before = harness.store.target(&pool_a_gen0);
    let cand = harness.store.lane(lane).candidate.unwrap();
    assert_eq!(cand.pool_id, pool_a_gen1);
    assert_eq!(cand.release_seq, 3);
    assert_eq!(
        harness
            .store
            .target(&pool_a_gen1)
            .configuration
            .spec
            .generation,
        1
    );

    // 4. Waiting pass does NOT treat gen 1 as superseded by base desired gen 0!
    harness.control.provide(&pool_a_gen1, 2, 1);
    let waiting = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 4_000)
        .await
        .unwrap();
    assert_eq!(
        waiting,
        LaneStep::Waiting {
            pool_id: pool_a_gen1.clone(),
            ready: 1,
            target: 2,
        }
    );

    // 5. Promote A (gen 1) at release_seq 3 -> subsequent pass is Current, and operator override retargets gen 1!
    harness.control.set_ready(&pool_a_gen1, 2);
    let promoted_a1 = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW + 5_000)
        .await
        .unwrap();
    assert_eq!(
        promoted_a1,
        LaneStep::Promoted {
            pool_id: pool_a_gen1.clone(),
            superseded_pool_id: Some(desired_b.pool_id.clone()),
        }
    );
    assert_eq!(harness.store.lane(lane).release_seq, 3);
    assert_eq!(
        harness.store.lane(lane).active_default_pool_id.as_deref(),
        Some(pool_a_gen1.as_str())
    );
    assert_eq!(harness.store.target(&pool_a_gen0), tombstone_before);
    let lane_snapshot = harness.store.lane(lane);
    let reads_before_current = harness.store.state().reads;
    assert_eq!(
        controller
            .evaluate(&lane_snapshot, MEMBER, NOW + 6_000)
            .await
            .unwrap(),
        LaneStep::Current
    );
    assert_eq!(harness.store.state().reads, reads_before_current + 1);
    let mut lane_doc = harness.store.lane(lane);
    lane_doc.active_operator_replicas = Some(4);
    harness.store.set_lane(lane_doc.clone());
    let reads_before_retarget = harness.store.state().reads;
    assert_eq!(
        controller
            .evaluate(&lane_doc, MEMBER, NOW + 7_000)
            .await
            .unwrap(),
        LaneStep::Retargeted {
            pool_id: pool_a_gen1.clone(),
            target_replicas: 4,
        }
    );
    assert_eq!(harness.store.state().reads, reads_before_retarget + 1);
}

#[tokio::test]
async fn promotion_takeover_advances_owner_member_and_op_fence_and_fences_stale_holder() {
    let harness = Harness::new();
    let lane = WarmPoolLane::Agent;
    let old = serving(&harness, lane, 1, 2).await;
    let desired = harness.source.release(lane, 2, 2);
    let controller = harness.lanes();

    // Original owner stages the candidate and holds op_lease at fence 1.
    let staged = controller
        .evaluate(&harness.store.lane(lane), MEMBER, NOW)
        .await
        .unwrap();
    assert_eq!(
        staged,
        LaneStep::Staged {
            pool_id: desired.pool_id.clone()
        }
    );
    let stale_lane_snapshot = harness.store.lane(lane);
    let staged_lease = stale_lane_snapshot.op_lease.as_ref().unwrap().clone();
    assert_eq!(staged_lease.owner_member, MEMBER);
    assert_eq!(staged_lease.op_fence, 1);

    // Candidate becomes ready; a surviving replica ("cma-1") takes over and promotes.
    harness.control.provide(&desired.pool_id, 2, 2);
    let cutover = NOW + 12_000;
    let survivor = "cma-1";
    let promoted = controller
        .evaluate(&harness.store.lane(lane), survivor, cutover)
        .await
        .unwrap();
    assert_eq!(
        promoted,
        LaneStep::Promoted {
            pool_id: desired.pool_id.clone(),
            superseded_pool_id: Some(old),
        }
    );
    let updated = harness.store.lane(lane);
    let lease = updated.op_lease.as_ref().unwrap();
    assert_eq!(lease.owner_member, survivor);
    assert_eq!(lease.op_fence, staged_lease.op_fence + 1);
    assert_eq!(lease.op_id, staged_lease.op_id);
    assert_eq!(lease.originating_fence(), staged_lease.op_fence);
    assert_eq!(
        lease.lease_until_ms,
        cutover
            + i64::try_from(layer2_core::warm_pool::PoolOpLease::LEASE_DURATION.as_millis())
                .unwrap()
    );
    assert_eq!(
        lease.deadline_at_ms,
        cutover
            + i64::try_from(
                layer2_core::warm_pool::PoolOpKind::PromoteCandidate
                    .hard_deadline()
                    .as_millis()
            )
            .unwrap()
    );

    // If the original holder later replays promotion with the stale snapshot/fence, it loses.
    let stale_step = controller
        .evaluate(&stale_lane_snapshot, MEMBER, cutover + 1_000)
        .await
        .unwrap();
    assert_eq!(stale_step, LaneStep::Lost);
    assert_eq!(harness.store.lane(lane).op_lease.as_ref().unwrap(), lease);
}
