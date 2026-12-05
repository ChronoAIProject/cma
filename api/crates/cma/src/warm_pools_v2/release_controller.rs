//! Single-track lane release controller (`PoolOp 1`).
//!
//! The member that owns a lane's shard stages the lane's desired release as a
//! candidate pool, promotes it once its watch-backed ready count reaches its
//! target, and aborts it at the 900-second prewarm deadline or when a newer
//! release supersedes it. The active default is never touched by an abort.
use std::sync::Arc;
use std::time::Duration;

use layer2_core::warm_pool::{
    LaneCandidateRelease, LaneRelease, WarmPoolHolder, WarmPoolLane, WarmPoolPoint, WarmPoolStatus,
    DEFAULT_SUPERSEDED_COOLDOWN_MS,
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

/// Bounded fallback between event-driven passes.
pub(crate) const LANE_SAFETY_TICK: Duration = Duration::from_secs(15);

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
    pub(crate) async fn pass(
        &self,
        shards: &dyn ShardOwnership,
        now_ms: i64,
    ) -> Vec<(WarmPoolLane, Result<LaneStep, WarmPoolV2Error>)> {
        let Some(owned) = shards.owned() else {
            return Vec::new();
        };
        let lanes: Vec<WarmPoolLane> = WarmPoolLane::ALL
            .into_iter()
            .filter(|lane| owned.owns(lane.shard_id()))
            .collect();
        if lanes.is_empty() {
            return Vec::new();
        }
        let buckets: Vec<u16> = lanes.iter().map(|lane| lane.shard_id()).collect();
        let records = match self.store.lane_releases(&buckets).await {
            Ok(records) => records,
            Err(error) => return vec![(lanes[0], Err(error))],
        };
        if records.len() < lanes.len() {
            // A lane record is missing after a failed startup seed; seeding is idempotent.
            if let Err(error) = self.store.seed_lane_releases(now_ms).await {
                return vec![(lanes[0], Err(error))];
            }
        }
        let mut steps = Vec::with_capacity(records.len());
        for record in records.iter().filter(|record| lanes.contains(&record.lane)) {
            let step = self.evaluate(record, &owned.member_id, now_ms).await;
            if let Ok(step) = &step {
                metrics::controller_step("lane_release", step.label());
            }
            steps.push((record.lane, step));
        }
        steps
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
                .advance_candidate(lane, candidate, desired.as_ref(), now_ms)
                .await;
        }
        let Some(desired) = desired else {
            return Ok(LaneStep::Unconfigured);
        };
        if lane.active_default_pool_id.as_deref() == Some(desired.pool_id.as_str()) {
            return self.keep_current(lane, &desired, now_ms).await;
        }
        self.stage(lane, &desired, member, now_ms).await
    }

    async fn advance_candidate(
        &self,
        lane: &LaneRelease,
        candidate: &LaneCandidateRelease,
        desired: Option<&DesiredLaneRelease>,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        if candidate.is_expired(now_ms) {
            return self
                .abort(lane, candidate, AbortReason::Expired, now_ms)
                .await;
        }
        if desired.is_some_and(|desired| desired.pool_id != candidate.pool_id) {
            return self
                .abort(lane, candidate, AbortReason::Superseded, now_ms)
                .await;
        }
        let target = match self.store.pool_target(&candidate.pool_id).await? {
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
        failpoints::reach(
            WarmPoolPoint::LaneBeforePromote,
            &[selector.as_str()],
            WarmPoolHolder {
                op_id: lane.op_lease.as_ref().map(|lease| lease.op_id.as_str()),
                op_fence: Some(fence),
                ..WarmPoolHolder::default()
            },
        )
        .await;
        let promotion = self
            .store
            .promote_lane_candidate(
                lane.lane,
                lane.release_seq,
                &candidate.pool_id,
                fence,
                self.cooldown_ms,
                now_ms,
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
        desired: &DesiredLaneRelease,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        let replicas = desired.effective_replicas(lane);
        let Some(record) = self.store.pool_target(&desired.pool_id).await? else {
            return Ok(LaneStep::Current);
        };
        if record.target.target_replicas == replicas || !record.target.status.accepts_claims() {
            return Ok(LaneStep::Current);
        }
        let retargeted = self
            .store
            .retarget_lane_default(lane.lane, &desired.pool_id, replicas, now_ms)
            .await?;
        if !retargeted {
            return Ok(LaneStep::Lost);
        }
        self.wake.pool_committed(&desired.pool_id);
        Ok(LaneStep::Retargeted {
            pool_id: desired.pool_id.clone(),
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
        let retiring = self
            .store
            .pool_target(&desired.pool_id)
            .await?
            .is_some_and(|record| {
                matches!(
                    record.target.status,
                    WarmPoolStatus::Draining | WarmPoolStatus::Removing
                )
            });
        if retiring {
            return Ok(LaneStep::Retiring {
                pool_id: desired.pool_id.clone(),
            });
        }
        let candidate = LaneCandidateRelease::new(
            desired.pool_id.clone(),
            desired.image.clone(),
            lane.next_release_seq()?,
            now_ms,
        )?;
        let staged = self
            .store
            .stage_lane_candidate(&CandidateStage {
                lane: lane.lane,
                expected_release_seq: lane.release_seq,
                candidate: &candidate,
                configuration: &desired.configuration,
                isolation_profile_sha256: &desired.isolation_profile_sha256,
                target_replicas: desired.effective_replicas(lane),
                owner_member: member,
                now_ms,
            })
            .await?;
        if !staged {
            return Ok(LaneStep::Lost);
        }
        // The owning reconciler creates the candidate's provider resources now.
        self.wake.pool_committed(&desired.pool_id);
        Ok(LaneStep::Staged {
            pool_id: desired.pool_id.clone(),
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
            for (lane, step) in self.pass(shards.as_ref(), now_ms()).await {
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
            tokio::select! {
                changed = stop.changed() => if changed.is_err() { break },
                () = lane_wake.notified() => {}
                () = source.wait() => {}
                () = provider.wait() => {}
                () = tokio::time::sleep(LANE_SAFETY_TICK) => {}
            }
        }
    }
}
