use super::heartbeat::{HeartbeatObservation, HeartbeatOutcome};
use super::*;
use crate::agent_ownership::{
    coordination::{MaintenanceStep, Membership, HEARTBEAT_INTERVAL_MS},
    heartbeat_receipt::{legacy_heartbeat_reply, LegacyHeartbeatReply},
    maintenance_rules::{member_is_serving, rejected_heartbeat, stop_is_planned},
};
use crate::ownership::{
    confirmed_local_membership, heartbeat_receipt_is_current, lease_span_is_live, local_member_row,
};

impl OwnershipCoordinator {
    /// One heartbeat call at most. The episode and its final-attempt latch live
    /// in the coordinator, independently of the caller's returned wake hint.
    // formal: core — Run the maintenance step of the chosen policy and stop the process member when it fails. | tokio clock and watch | The clock only names the cause of a failed step. | ownership::lease_span_is_live
    pub async fn maintain_step(&self) -> Result<MaintenanceStep, OwnershipError> {
        if !self.contains_failures() {
            let outcome = self.maintain_legacy_confirmed().await?;
            let next_at = Instant::now() + Duration::from_millis(HEARTBEAT_INTERVAL_MS);
            return Ok(match outcome {
                Some(hints) => MaintenanceStep::Confirmed { hints, next_at },
                None => MaintenanceStep::RetryAt(next_at),
            });
        }
        let result = self.retry_step().await;
        if result.is_err() {
            let until = *self.member_deadline.lock().unwrap();
            let lease_expired =
                !lease_span_is_live(super::super::remaining_ns(until, Instant::now()));
            tracing::warn!(target: "layer2_core::agent_ownership::coordinator::retry", parent: None, stage = "ownership_maintenance",
                outcome = if lease_expired { "confirmed_lease_expired" } else { "fatal" },
                "Contained ownership maintenance requires shutdown");
            self.fail().await;
        }
        result
    }

    // formal: core — Send one heartbeat within the open retry, then renew every owner under its receipt. | tokio clock and watch | The lifecycle watch ends every wait, and the confirmed lease bounds each call. | agent_ownership::heartbeat_receipt::legacy_heartbeat_reply
    async fn retry_step(&self) -> Result<MaintenanceStep, OwnershipError> {
        let mut lifecycle = self.lifecycle.subscribe();
        let mut retry = tokio::select! {
            biased;
            _ = lifecycle.wait_for(|state| *state != super::Lifecycle::Serving) => return self.stopped_step(),
            retry = self.retry.lock() => retry,
        };
        if self.is_draining() {
            return Ok(MaintenanceStep::Draining);
        }
        if !self.is_ready() {
            return Err(OwnershipError::Stale);
        }
        let now = Instant::now();
        if now < retry.next_at() {
            return Ok(MaintenanceStep::RetryAt(retry.next_at()));
        }
        let old_until = *self.member_deadline.lock().unwrap();
        let episode = retry.begin(old_until)?;
        let Some(write_until) = episode.attempt_until(now) else {
            return Ok(MaintenanceStep::RetryAt(episode.confirmed_until()));
        };
        let read_until = old_until.min(now + Duration::from_millis(STORE_DEADLINE_MS));
        // Keep adoption blocked through reply validation and owner normalization.
        self.skipped_heartbeats.store(1, Ordering::Release);
        {
            let slots = self.owned.lock().unwrap();
            for authority in slots.values().filter_map(|slot| slot.authority.as_ref()) {
                authority.mark_heartbeat(episode.generation());
            }
        }
        let (observation, result) = tokio::select! {
            biased;
            _ = lifecycle.wait_for(|state| *state != super::Lifecycle::Serving) => return self.stopped_step(),
            attempt = async {
                let observation = HeartbeatObservation::start(old_until, "contained");
                let result = tokio::time::timeout_at(
                    read_until,
                    self.store.heartbeat_with_readback(&self.instance_id, write_until, read_until),
                ).await;
                (observation, result)
            } => attempt,
        };
        let sample = match legacy_heartbeat_reply(result.ok()) {
            LegacyHeartbeatReply::Confirmed(sample) => Ok(sample),
            LegacyHeartbeatReply::TimedOut => Err(HeartbeatOutcome::Timeout),
            LegacyHeartbeatReply::Unavailable(_) => Err(HeartbeatOutcome::Unavailable),
            LegacyHeartbeatReply::Refused(error) => {
                observation.finish(rejected_heartbeat(&error));
                return Err(error);
            }
        };
        let (sample_started, membership) = match sample {
            Ok(sample) => sample,
            Err(outcome) => {
                if !self.is_ready() {
                    observation.finish(HeartbeatOutcome::Stale);
                    return Err(OwnershipError::Stale);
                }
                let next_at = episode.unavailable(Instant::now());
                observation.finish(outcome);
                if episode.failures() == 1 {
                    tracing::info!(target: "layer2_core::agent_ownership::coordinator::retry", parent: None, stage = "member_heartbeat", outcome = "retry_started",
                        remaining_ms = old_until.saturating_duration_since(Instant::now()).as_millis() as u64,
                        "Membership heartbeat entered bounded retry");
                }
                tracing::debug!(target: "layer2_core::agent_ownership::coordinator::retry", parent: None,
                    stage = "member_heartbeat",
                    outcome = "retry",
                    failures = episode.failures(),
                    elapsed_ms = episode.started().elapsed().as_millis() as u64,
                    remaining_ms = old_until
                        .saturating_duration_since(Instant::now())
                        .as_millis() as u64,
                    "Membership heartbeat retry remains within its confirmed lease"
                );
                retry.defer_until(next_at);
                return Ok(MaintenanceStep::RetryAt(retry.next_at()));
            }
        };
        let proof = episode.proof();
        let accepted = (|| {
            let until = self.validate_heartbeat(sample_started, &membership)?;
            let mut deadline = self.member_deadline.lock().unwrap();
            let now = Instant::now();
            if !heartbeat_receipt_is_current(
                super::super::remaining_ns(*deadline, now),
                super::super::remaining_ns(old_until, now),
            ) || self.is_draining()
                || *self.failed.borrow()
            {
                return Err(OwnershipError::Stale);
            }
            self.publish_membership(sample_started, &membership, until)?;
            *deadline = until;
            Ok(until)
        })();
        let until = match accepted {
            Ok(until) => {
                observation.finish(HeartbeatOutcome::Confirmed(until));
                until
            }
            Err(error) => {
                observation.finish(rejected_heartbeat(&error));
                return Err(error);
            }
        };
        let owned = self.owned().await;
        let heartbeat = heartbeat::RenewalHeartbeat {
            started: sample_started,
            member_deadline: until,
            membership,
        };
        let renewals = async {
            if self.batch_maintenance {
                self.renew_all(&owned, &heartbeat, proof).await
            } else {
                let now_ms = heartbeat.membership.now_ms;
                stream::iter(owned.clone())
                    .map(|authority| async move {
                        self.renew_owned_with_episode(&authority, sample_started, now_ms, proof)
                            .await
                    })
                    .buffer_unordered(4)
                    .try_collect::<Vec<_>>()
                    .await
                    .map(|_| ())
            }
        };
        tokio::select! {
            biased;
            _ = lifecycle.wait_for(|state| *state != super::Lifecycle::Serving) => return self.stopped_step(),
            result = tokio::time::timeout_at(until, renewals) => {
                result.map_err(|_| OwnershipError::Stale)??;
            }
        }
        let hints = self.handoff_hints(owned, &heartbeat.membership)?;
        {
            let deadline = self.member_deadline.lock().unwrap();
            if !member_is_serving(
                super::super::remaining_ns(*deadline, Instant::now()),
                self.is_draining(),
                *self.failed.borrow(),
            ) {
                return Err(OwnershipError::Stale);
            }
            self.skipped_heartbeats.store(0, Ordering::Release);
        }
        if proof.is_some() {
            tracing::info!(target: "layer2_core::agent_ownership::coordinator::retry", parent: None, stage = "member_heartbeat", outcome = "recovered",
                "Membership heartbeat and exact owners recovered");
        }
        retry.confirmed(now, until);
        Ok(MaintenanceStep::Confirmed {
            hints,
            next_at: retry.next_at(),
        })
    }

    // formal: core — End the step as a drain only if nothing failed. | tokio clock and watch | The flags are read once after the lifecycle change. | agent_ownership::maintenance_rules::stop_is_planned
    fn stopped_step(&self) -> Result<MaintenanceStep, OwnershipError> {
        if stop_is_planned(self.is_draining(), *self.failed.borrow()) {
            Ok(MaintenanceStep::Draining)
        } else {
            Err(OwnershipError::Stale)
        }
    }

    // formal: core — Project this member's confirmed expiry onto the clock sample of the heartbeat. | tokio clock | The projection refuses a deadline that has already passed. | ownership::confirmed_local_membership
    pub(super) fn validate_heartbeat(
        &self,
        started: Instant,
        membership: &Membership,
    ) -> Result<Instant, OwnershipError> {
        deadline(
            started,
            membership.now_ms,
            self.live_member_expiry(membership)?,
        )
    }

    // formal: blocked — Read the existing compatible store view and pass its local evidence into the runner. | duplicate_process_members_are_not_validated_as_membership_recovery
    pub(super) fn live_member_expiry(
        &self,
        membership: &Membership,
    ) -> Result<i64, OwnershipError> {
        membership.require_compatible()?;
        let row = local_member_row(membership, &self.instance_id);
        confirmed_local_membership(row, membership.now_ms)
    }
}
