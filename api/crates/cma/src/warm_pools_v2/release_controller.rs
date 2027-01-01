//! Single-track lane release controller (`PoolOp 1`).
//!
//! The member that owns a lane's shard stages the lane's desired release as a
//! candidate pool, promotes it once its watch-backed ready count reaches its
//! target, and aborts it at the 900-second prewarm deadline or when a newer
//! release supersedes it. The active default is never touched by an abort.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use layer2_core::warm_pool::{
    LaneCandidateRelease, LaneRelease, WarmPoolHolder, WarmPoolLane, WarmPoolMode, WarmPoolPoint,
    WarmPoolStatus, DEFAULT_SUPERSEDED_COOLDOWN_MS,
};
use tokio::sync::{watch, Notify};

use super::commit_events;
use super::failpoints;
use super::metrics;
use super::ports::{
    now_ms, CandidateStage, LanePromotion, PoolControl, PoolStore, PoolTargetRecord, PoolWake,
    ShardOwnership, WarmPoolV2Error,
};
use super::release_source::{DesiredLaneRelease, ReleaseDesiredSource};
use super::ArmedWake;

#[cfg(test)]
pub(crate) use cma_pools::release_step::LANE_SAFETY_TICK;
use cma_pools::release_step::{active_candidate_deadline_ms, next_sleep_duration};
pub(crate) use cma_pools::release_step::{AbortReason, LaneStep};

pub(crate) struct LaneReleaseController {
    store: Arc<dyn PoolStore>,
    control: Arc<dyn PoolControl>,
    source: Arc<dyn ReleaseDesiredSource>,
    wake: Arc<dyn PoolWake>,
    cooldown_ms: i64,
    /// Suppressed `(release_seq, image)` after `AbortReason::Expired` so a fast-retiring
    /// failed candidate is not immediately restaged while the pointer still names it.
    expired_suppression: Mutex<HashMap<WarmPoolLane, (u64, String)>>,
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
            expired_suppression: Mutex::new(HashMap::new()),
        }
    }

    fn record_expired_suppression(&self, lane: WarmPoolLane, release_seq: u64, image: &str) {
        self.expired_suppression
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(lane, (release_seq, image.to_owned()));
    }

    fn is_expired_suppressed(&self, lane: WarmPoolLane, release_seq: u64, image: &str) -> bool {
        self.expired_suppression
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .get(&lane)
            .is_some_and(|(seq, img)| *seq == release_seq && img == image)
    }

    fn clear_expired_suppression(&self, lane: WarmPoolLane) {
        self.expired_suppression
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(&lane);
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
            let current_deadline = record
                .candidate
                .as_ref()
                .map(|candidate| candidate.deadline_at_ms);
            if let Some(deadline_ms) = active_candidate_deadline_ms(current_deadline, &step, now_ms)
            {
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
            self.clear_expired_suppression(lane.lane);
            return Ok(LaneStep::Unconfigured);
        };
        if !self.is_expired_suppressed(lane.lane, lane.release_seq, &desired.image) {
            self.clear_expired_suppression(lane.lane);
        }
        if let Some(active_id) = lane.active_default_pool_id.as_deref() {
            if active_id == desired.pool_id {
                return self
                    .keep_current(lane, active_id, None, &desired, now_ms)
                    .await;
            }
            // A selection at a later generation is kept exactly like generation 0: the target
            // reconciler activates a selected default that is still preparing.
            if let Some(record) = self.store.pool_target(active_id).await?.filter(|record| {
                matches!(
                    record.target.status,
                    WarmPoolStatus::Preparing | WarmPoolStatus::Active
                ) && desired.matches_target(record)
            }) {
                return self
                    .keep_current(lane, active_id, Some(record), &desired, now_ms)
                    .await;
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
        let Some(target_record) = target_record else {
            return Ok(LaneStep::Waiting {
                pool_id: candidate.pool_id.clone(),
                ready: 0,
                target: 0,
            });
        };
        let target = target_record.target.target_replicas;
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
        self.source.refresh_before_promote().await;
        if self
            .source
            .desired_for_lane(lane.lane)
            .await?
            .is_some_and(|fresh| !fresh.matches_target(&target_record))
        {
            return self
                .abort(lane, candidate, AbortReason::Superseded, now_ms)
                .await;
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
            self.record_expired_suppression(lane.lane, lane.release_seq, &candidate.target_image);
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
        loaded: Option<PoolTargetRecord>,
        desired: &DesiredLaneRelease,
        now_ms: i64,
    ) -> Result<LaneStep, WarmPoolV2Error> {
        let replicas = desired.effective_replicas(lane);
        let record = match loaded {
            Some(record) => Some(record),
            None => self.store.pool_target(active_pool_id).await?,
        };
        let Some(record) = record else {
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
                    .desired_for_lane_generation(
                        lane.lane,
                        generation,
                        super::release_source::ReleaseCapacity::Current,
                    )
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
                    // Only an aborted, never-promoted candidate (`release_seq > lane.release_seq`)
                    // must finish retiring before restaging the same release. Any previously active
                    // pool (`release_seq <= lane.release_seq`) draining or removing after cutover
                    // must never block a fast rollback/bounce back to that image: advance to the
                    // next generation while the superseded pool drains and retires untouched.
                    if record.target.release_seq <= lane.release_seq {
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
        if self.is_expired_suppressed(lane.lane, lane.release_seq, &desired.image) {
            return Ok(LaneStep::Current);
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
            for (lane, step) in &steps {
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
            let watch_provider = steps
                .iter()
                .any(|(_, step)| !matches!(step, Ok(LaneStep::Current | LaneStep::Unconfigured)));
            let sleep = next_sleep_duration(now_ms(), earliest_deadline_ms);
            tokio::select! {
                changed = stop.changed() => if changed.is_err() { break },
                () = lane_wake.notified() => {}
                () = source.wait() => {}
                () = provider.wait(), if watch_provider => {}
                () = tokio::time::sleep(sleep) => {}
            }
        }
    }
}
