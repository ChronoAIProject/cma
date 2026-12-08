//! Single-track lane release controller (`PoolOp 1`).
//!
//! The member that owns a lane's shard stages the lane's desired release as a
//! candidate pool, promotes it once its watch-backed ready count reaches its
//! target, and aborts it at the 900-second prewarm deadline or when a newer
//! release supersedes it. The active default is never touched by an abort.
use std::sync::Arc;
use std::time::Duration;

use layer2_core::warm_pool::{
    LaneCandidateRelease, LaneRelease, WarmPoolHolder, WarmPoolLane, WarmPoolMode, WarmPoolPoint,
    WarmPoolStatus, CANDIDATE_PREWARM_DEADLINE_MS, DEFAULT_SUPERSEDED_COOLDOWN_MS,
};
use tokio::sync::{watch, Notify};

use super::commit_events;
use super::failpoints;
use super::metrics;
use super::ports::{
    now_ms, CandidateStage, LanePromotion, PoolControl, PoolStore, PoolWake, ShardOwnership,
    WarmPoolV2Error,
};
use super::release_source::{DesiredLaneRelease, ReleaseDesiredSource};
use super::ArmedWake;

/// Bounded fallback between event-driven passes when idle.
pub(crate) const LANE_SAFETY_TICK: Duration = Duration::from_secs(30);
/// Floor for imminent or overdue candidate deadlines to avoid tight spin loops.
const OVERDUE_DEADLINE_FLOOR: Duration = Duration::from_millis(50);

/// Why a staged candidate was withdrawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AbortReason {
    Expired,
    Superseded,
}

/// What one lane evaluation did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaneStep {
    /// The lane serves its desired release.
    Current,
    /// This deployment serves no release on the lane.
    Unconfigured,
    Staged {
        pool_id: String,
    },
    Waiting {
        pool_id: String,
        ready: u32,
        target: u32,
    },
    Promoted {
        pool_id: String,
        superseded_pool_id: Option<String>,
    },
    Aborted {
        pool_id: String,
        reason: AbortReason,
    },
    Retargeted {
        pool_id: String,
        target_replicas: u32,
    },
    /// The desired pool still retires from an earlier attempt; it is staged once retired.
    Retiring {
        pool_id: String,
    },
    /// A fenced write lost to a newer writer; the next pass re-reads.
    Lost,
}

impl LaneStep {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Unconfigured => "unconfigured",
            Self::Staged { .. } => "staged",
            Self::Waiting { .. } => "waiting",
            Self::Promoted { .. } => "promoted",
            Self::Aborted { .. } => "aborted",
            Self::Retargeted { .. } => "retargeted",
            Self::Retiring { .. } => "retiring",
            Self::Lost => "lost",
        }
    }
}

pub(crate) struct LaneReleaseController {
    store: Arc<dyn PoolStore>,
    control: Arc<dyn PoolControl>,
    source: Arc<dyn ReleaseDesiredSource>,
    wake: Arc<dyn PoolWake>,
    cooldown_ms: i64,
}

impl LaneReleaseController {
    pub(crate) fn new(
        store: Arc<dyn PoolStore>,
        control: Arc<dyn PoolControl>,
        source: Arc<dyn ReleaseDesiredSource>,
        wake: Arc<dyn PoolWake>,
    ) -> Self {
        Self {
            store,
            control,
            source,
            wake,
            cooldown_ms: DEFAULT_SUPERSEDED_COOLDOWN_MS,
        }
    }

    /// Evaluate every lane whose shard this member owns.
    #[cfg(test)]
    pub(crate) async fn pass(
        &self,
        shards: &dyn ShardOwnership,
        now_ms: i64,
    ) -> Vec<(WarmPoolLane, Result<LaneStep, WarmPoolV2Error>)> {
        self.pass_with_deadline(shards, now_ms).await.0
    }

    async fn pass_with_deadline(
        &self,
        shards: &dyn ShardOwnership,
        now_ms: i64,
    ) -> (
        Vec<(WarmPoolLane, Result<LaneStep, WarmPoolV2Error>)>,
        Option<i64>,
    ) {
        let Some(owned) = shards.owned() else {
            return (Vec::new(), None);
        };
        let lanes: Vec<WarmPoolLane> = WarmPoolLane::ALL
            .into_iter()
            .filter(|lane| owned.owns(lane.shard_id()))
            .collect();
        if lanes.is_empty() {
            return (Vec::new(), None);
        }
        let buckets: Vec<u16> = lanes.iter().map(|lane| lane.shard_id()).collect();
        let records = match self.store.lane_releases(&buckets).await {
            Ok(records) => records,
            Err(error) => return (vec![(lanes[0], Err(error))], None),
        };
        if records.len() < lanes.len() {
            // A lane record is missing after a failed startup seed; seeding is idempotent.
            if let Err(error) = self.store.seed_lane_releases(now_ms).await {
                return (vec![(lanes[0], Err(error))], None);
            }
        }
        let mut steps = Vec::with_capacity(records.len());
        let mut earliest_deadline_ms: Option<i64> = None;
        for record in records.iter().filter(|record| lanes.contains(&record.lane)) {
            let step = self.evaluate(record, &owned.member_id, now_ms).await;
            if let Ok(step) = &step {
                metrics::controller_step("lane_release", step.label());
            }
            if let Some(deadline_ms) = active_candidate_deadline_ms(record, &step, now_ms) {
                earliest_deadline_ms =
                    Some(earliest_deadline_ms.map_or(deadline_ms, |prev| prev.min(deadline_ms)));
            }
            steps.push((record.lane, step));
        }
        (steps, earliest_deadline_ms)
    }

    /// Advance one lane's release by at most one fenced write.
    pub(crate) async fn evaluate(
        &self,
        lane: &LaneRelease,
        member: &str,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        let desired = self.source.desired_for_lane(lane.lane).await?;
        if let Some(candidate) = &lane.candidate {
            return self
                .advance_candidate(lane, candidate, desired.as_ref(), member, now_ms)
                .await;
        }
        let Some(desired) = desired else {
            return Ok(LaneStep::Unconfigured);
        };
        if let Some(active_id) = lane.active_default_pool_id.as_deref() {
            if active_id == desired.pool_id {
                return self.keep_current(lane, active_id, &desired, now_ms).await;
            }
            if self
                .store
                .pool_target(active_id)
                .await?
                .is_some_and(|record| {
                    record.target.status.accepts_claims() && desired.matches_target(&record)
                })
            {
                return self.keep_current(lane, active_id, &desired, now_ms).await;
            }
        }
        self.stage(lane, &desired, member, now_ms).await
    }

    async fn advance_candidate(
        &self,
        lane: &LaneRelease,
        candidate: &LaneCandidateRelease,
        desired: Option<&DesiredLaneRelease>,
        member: &str,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        if candidate.is_expired(now_ms) {
            return self
                .abort(lane, candidate, AbortReason::Expired, now_ms)
                .await;
        }
        let target_record = self.store.pool_target(&candidate.pool_id).await?;
        let superseded = desired.is_some_and(|desired| match target_record.as_ref() {
            Some(record) => !desired.matches_target(record),
            None => desired.pool_id != candidate.pool_id,
        });
        if superseded {
            return self
                .abort(lane, candidate, AbortReason::Superseded, now_ms)
                .await;
        }
        let target = match target_record {
            Some(record) => record.target.target_replicas,
            None => {
                return Ok(LaneStep::Waiting {
                    pool_id: candidate.pool_id.clone(),
                    ready: 0,
                    target: 0,
                })
            }
        };
        let observation = self.control.observe(&candidate.pool_id);
        let ready = observation.map_or(0, |observed| observed.ready_replicas);
        let promotable = observation
            .is_some_and(|observed| observed.observed && !observed.deleting && ready >= target);
        if !promotable {
            return Ok(LaneStep::Waiting {
                pool_id: candidate.pool_id.clone(),
                ready,
                target,
            });
        }
        let fence = lane.op_lease.as_ref().map_or(0, |lease| lease.op_fence);
        // FP6: a qualification build may hold a ready candidate before its promotion.
        let selector = failpoints::lane_selector(lane.lane);
        let wait_started = tokio::time::Instant::now();
        let held = failpoints::reach(
            WarmPoolPoint::LaneBeforePromote,
            &[selector.as_str()],
            WarmPoolHolder {
                op_id: lane.op_lease.as_ref().map(|lease| lease.op_id.as_str()),
                op_fence: Some(fence),
                ..WarmPoolHolder::default()
            },
        )
        .await;
        // Refresh `now_ms` after FP6 so a held promotion never backdates `updated_at_ms`
        // or `op_lease` timestamps to `pass()` entry.
        let promote_now_ms = if held.is_some() {
            let wall = super::ports::now_ms();
            if wall.saturating_sub(now_ms).abs() < 86_400_000 {
                wall.max(now_ms)
            } else {
                let elapsed = i64::try_from(wait_started.elapsed().as_millis()).unwrap_or(i64::MAX);
                now_ms.saturating_add(elapsed)
            }
        } else {
            now_ms
        };
        let promotion = self
            .store
            .promote_lane_candidate(
                lane.lane,
                lane.release_seq,
                &candidate.pool_id,
                fence,
                member,
                self.cooldown_ms,
                promote_now_ms,
            )
            .await?;
        let LanePromotion::Promoted { superseded_pool_id } = promotion else {
            return Ok(LaneStep::Lost);
        };
        if let Some(superseded) = &superseded_pool_id {
            self.wake.pool_committed(superseded);
        }
        self.wake.pool_committed(&candidate.pool_id);
        // Prepared slots drain stale images and refill from the new default.
        self.wake.prepared_cutover(lane.lane);
        Ok(LaneStep::Promoted {
            pool_id: candidate.pool_id.clone(),
            superseded_pool_id,
        })
    }

    async fn abort(
        &self,
        lane: &LaneRelease,
        candidate: &LaneCandidateRelease,
        reason: AbortReason,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        let aborted = self
            .store
            .abort_lane_candidate(lane.lane, lane.release_seq, &candidate.pool_id, now_ms)
            .await?;
        if !aborted {
            return Ok(LaneStep::Lost);
        }
        if reason == AbortReason::Expired {
            metrics::candidate_timeout(lane.lane);
            commit_events::candidate_expired(lane, candidate);
        }
        // The withdrawn pool drains; a superseding release is staged on the next pass.
        self.wake.pool_committed(&candidate.pool_id);
        self.wake.lane_committed(lane.lane);
        Ok(LaneStep::Aborted {
            pool_id: candidate.pool_id.clone(),
            reason,
        })
    }

    async fn keep_current(
        &self,
        lane: &LaneRelease,
        active_pool_id: &str,
        desired: &DesiredLaneRelease,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        let replicas = desired.effective_replicas(lane);
        let Some(record) = self.store.pool_target(active_pool_id).await? else {
            return Ok(LaneStep::Current);
        };
        if record.target.target_replicas == replicas || !record.target.status.accepts_claims() {
            return Ok(LaneStep::Current);
        }
        let retargeted = self
            .store
            .retarget_lane_default(lane.lane, active_pool_id, replicas, now_ms)
            .await?;
        if !retargeted {
            return Ok(LaneStep::Lost);
        }
        self.wake.pool_committed(active_pool_id);
        Ok(LaneStep::Retargeted {
            pool_id: active_pool_id.to_owned(),
            target_replicas: replicas,
        })
    }

    async fn stage(
        &self,
        lane: &LaneRelease,
        desired: &DesiredLaneRelease,
        member: &str,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        const MAX_RELEASE_GENERATIONS: u64 = 1024;
        let mut selected = desired.clone();
        for generation in 0..MAX_RELEASE_GENERATIONS {
            if generation > 0 {
                let Some(next) = self
                    .source
                    .desired_for_lane_generation(lane.lane, generation)
                    .await?
                else {
                    return Ok(LaneStep::Unconfigured);
                };
                if !next
                    .configuration
                    .spec
                    .same_logical_shape(&desired.configuration.spec)
                {
                    return Ok(LaneStep::Lost);
                }
                selected = next;
            }
            match self.store.pool_target(&selected.pool_id).await? {
                None => break,
                // Apply the stage transaction's mode, lane, and image checks BEFORE retirement
                // status so an OnDemandCold, OperatorCustom, or other-lane target never collides
                // or stalls staging on a shared physical pool ID.
                Some(record)
                    if record.target.status == WarmPoolStatus::Retired
                        || record.target.mode != WarmPoolMode::LaneDefault
                        || record.target.lane_machine != lane.lane.is_machine()
                        || record.configuration.spec.image.uri != selected.image =>
                {
                    if generation + 1 == MAX_RELEASE_GENERATIONS {
                        return Err(WarmPoolV2Error::Source(format!(
                            "exhausted pool generations for lane {}",
                            lane.lane
                        )));
                    }
                    continue;
                }
                Some(record)
                    if matches!(
                        record.target.status,
                        WarmPoolStatus::Draining | WarmPoolStatus::Removing
                    ) =>
                {
                    // An aborted candidate has no superseded cooldown (`retire_eligible_after_ms <= now_ms`)
                    // and must finish retiring before restaging the same broken release. A previously
                    // active pool still in its superseded cooldown (`retire_eligible_after_ms > now_ms`)
                    // must not block a fast rollback/bounce back to that image: advance to the next
                    // generation while the superseded pool drains and retires untouched.
                    if record
                        .target
                        .retire_eligible_after_ms
                        .is_some_and(|eligible| eligible > now_ms)
                    {
                        if generation + 1 == MAX_RELEASE_GENERATIONS {
                            return Err(WarmPoolV2Error::Source(format!(
                                "exhausted pool generations for lane {}",
                                lane.lane
                            )));
                        }
                        continue;
                    }
                    return Ok(LaneStep::Retiring {
                        pool_id: selected.pool_id.clone(),
                    });
                }
                Some(_) => break,
            }
        }
        let candidate = LaneCandidateRelease::new(
            selected.pool_id.clone(),
            selected.image.clone(),
            lane.next_release_seq()?,
            now_ms,
        )?;
        let staged = self
            .store
            .stage_lane_candidate(&CandidateStage {
                lane: lane.lane,
                expected_release_seq: lane.release_seq,
                candidate: &candidate,
                configuration: &selected.configuration,
                isolation_profile_sha256: &selected.isolation_profile_sha256,
                target_replicas: selected.effective_replicas(lane),
                owner_member: member,
                now_ms,
            })
            .await?;
        if !staged {
            return Ok(LaneStep::Lost);
        }
        // The owning reconciler creates the candidate's provider resources now.
        self.wake.pool_committed(&selected.pool_id);
        Ok(LaneStep::Staged {
            pool_id: selected.pool_id.clone(),
        })
    }

    /// Run passes on wakeups and a bounded safety tick until `stop` turns true.
    pub(crate) async fn run(
        self: Arc<Self>,
        shards: Arc<dyn ShardOwnership>,
        lane_wake: Arc<Notify>,
        mut stop: watch::Receiver<bool>,
    ) {
        let source_changed = self.source.changed();
        let provider_changed = self.control.changed();
        while !*stop.borrow() {
            // Armed before the pass, so a pointer or watch change that lands while it runs
            // still wakes the wait below instead of waiting for the safety tick.
            let source = ArmedWake::arm(Some(&*source_changed));
            let provider = ArmedWake::arm(provider_changed.as_deref());
            let (steps, earliest_deadline_ms) =
                self.pass_with_deadline(shards.as_ref(), now_ms()).await;
            for (lane, step) in steps {
                match step {
                    Ok(LaneStep::Current | LaneStep::Unconfigured) => {}
                    Ok(step) => {
                        tracing::debug!(%lane, ?step, "warm pool lane release pass completed");
                    }
                    Err(error) => {
                        tracing::warn!(%lane, %error, "warm pool lane release pass failed");
                    }
                }
            }
            let sleep = next_sleep_duration(now_ms(), earliest_deadline_ms);
            tokio::select! {
                changed = stop.changed() => if changed.is_err() { break },
                () = lane_wake.notified() => {}
                () = source.wait() => {}
                () = provider.wait() => {}
                () = tokio::time::sleep(sleep) => {}
            }
        }
    }
}

fn active_candidate_deadline_ms(
    record: &LaneRelease,
    step: &Result<LaneStep, WarmPoolV2Error>,
    now_ms: i64,
) -> Option<i64> {
    match step {
        Ok(LaneStep::Promoted { .. } | LaneStep::Aborted { .. }) => None,
        Ok(LaneStep::Staged { .. }) => Some(now_ms.saturating_add(CANDIDATE_PREWARM_DEADLINE_MS)),
        _ => record.candidate.as_ref().map(|cand| cand.deadline_at_ms),
    }
}

pub(crate) fn next_sleep_duration(now_ms: i64, earliest_deadline_ms: Option<i64>) -> Duration {
    let Some(deadline_ms) = earliest_deadline_ms else {
        return LANE_SAFETY_TICK;
    };
    let remaining = match u64::try_from(deadline_ms.saturating_sub(now_ms)) {
        Ok(ms) if ms > 0 => Duration::from_millis(ms).max(OVERDUE_DEADLINE_FLOOR),
        _ => OVERDUE_DEADLINE_FLOOR,
    };
    LANE_SAFETY_TICK.min(remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_duration_clamps_to_earliest_candidate_deadline_with_overdue_floor() {
        assert_eq!(next_sleep_duration(10_000, None), LANE_SAFETY_TICK);
        assert_eq!(next_sleep_duration(10_000, Some(70_000)), LANE_SAFETY_TICK);
        assert_eq!(
            next_sleep_duration(10_000, Some(18_500)),
            Duration::from_millis(8_500)
        );
        assert_eq!(
            next_sleep_duration(10_000, Some(10_010)),
            OVERDUE_DEADLINE_FLOOR
        );
        assert_eq!(
            next_sleep_duration(10_000, Some(9_000)),
            OVERDUE_DEADLINE_FLOOR
        );
    }
}
