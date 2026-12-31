use super::super::remaining_ns;
use super::super::{HeartbeatError, Membership};
use super::*;
use crate::agent_ownership::{
    heartbeat_receipt::{legacy_heartbeat_reply, LegacyHeartbeatReply},
    maintenance_rules::{
        self, heartbeat_record, heartbeat_refusal, legacy_heartbeat_outcome, member_is_serving,
        withdrawn_view,
    },
    readiness_rules::{
        earliest_end, legacy_heartbeat_step, local_lease_ended_first, routing_has_changed,
        view_publication, LegacyHeartbeatStep, ViewPublication,
    },
};
use crate::ownership::{
    lease_span_is_live, legacy_local_membership, local_member_row, membership_watch_plan,
    membership_watch_state, renewal_lifetime_ms, sorted_membership_ids_repeat,
    watch_routing_member, LegacyMemberReceipt, MembershipWatchPlan, MembershipWatchState,
};
use std::sync::OnceLock;

type BoundedHeartbeat =
    Result<Result<(Instant, Membership), HeartbeatError>, tokio::time::error::Elapsed>;

pub(super) type HeartbeatOutcome = maintenance_rules::HeartbeatOutcome<Instant>;

pub(super) struct HeartbeatObservation {
    started: Instant,
    old_until: Instant,
    mode: &'static str,
    start_offset_ms: u64,
    outcome: HeartbeatOutcome,
}

static FIRST_HEARTBEAT_DISPATCH: OnceLock<Instant> = OnceLock::new();

impl HeartbeatObservation {
    // formal: no decision — Sample the clock and keep the first dispatch of the process.
    pub(super) fn start(old_until: Instant, mode: &'static str) -> Self {
        let started = Instant::now();
        let origin = *FIRST_HEARTBEAT_DISPATCH.get_or_init(|| started);
        Self {
            started,
            old_until,
            mode,
            start_offset_ms: milliseconds(started.saturating_duration_since(origin)),
            outcome: HeartbeatOutcome::Cancelled,
        }
    }

    // formal: no decision — Keep the outcome for the record that the drop writes.
    pub(super) fn finish(mut self, outcome: HeartbeatOutcome) {
        self.outcome = outcome;
    }
}

impl Drop for HeartbeatObservation {
    // formal: core — Record the heartbeat under its one name. | tokio clock and metrics | The drop samples the clock once for every reported span. | agent_ownership::maintenance_rules::heartbeat_record
    fn drop(&mut self) {
        let decision = Instant::now();
        let elapsed = decision.saturating_duration_since(self.started);
        let remaining = self.old_until.saturating_duration_since(decision);
        let (outcome, new_until) = heartbeat_record(self.outcome);
        let new_remaining_ms =
            new_until.map(|until| milliseconds(until.saturating_duration_since(decision)));
        metrics::histogram!("cma_am_membership_renewal_seconds", "outcome" => outcome)
            .record(elapsed.as_secs_f64());
        metrics::histogram!("cma_am_membership_headroom_seconds", "outcome" => outcome)
            .record(remaining.as_secs_f64());
        tracing::info!(target: "layer2_core::agent_ownership::coordinator::heartbeat",
            parent: None,
            stage = "member_heartbeat",
            mode = self.mode,
            outcome,
            start_offset_ms = self.start_offset_ms,
            elapsed_ms = milliseconds(elapsed),
            old_remaining_at_start_ms =
                milliseconds(self.old_until.saturating_duration_since(self.started)),
            old_remaining_at_decision_ms = milliseconds(remaining),
            new_remaining_ms,
            "Membership heartbeat timing"
        );
    }
}

// formal: no decision — Convert a span to milliseconds within the integer range.
fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(super) struct RenewalHeartbeat {
    pub(super) started: Instant,
    pub(super) member_deadline: Instant,
    pub(super) membership: Membership,
}

impl RenewalHeartbeat {
    // formal: core — Project a stored expiry onto the clock sample of this heartbeat. | tokio clock | The projection refuses a deadline that has already passed. | ownership::renewal_lifetime_ms
    pub(super) fn lease_deadline(&self, lease: &OwnershipLease) -> Result<Instant, OwnershipError> {
        deadline(self.started, self.membership.now_ms, lease.expires_at_ms)
    }
}

impl OwnershipCoordinator {
    /// Run one legacy maintenance tick, distinguishing a confirmed renewal
    /// (`Ok(Some(hints))`) from a skipped heartbeat tick (`Ok(None)`).
    // formal: core — Run one legacy step and stop the process member when it fails. | tokio clock and watch | The maintenance lock admits one step at a time. | agent_ownership::maintenance_rules::legacy_heartbeat_outcome
    pub async fn maintain_legacy_confirmed(
        &self,
    ) -> Result<Option<Vec<Arc<Authority>>>, OwnershipError> {
        let _maintenance = self.maintenance.lock().await;
        let result = self.maintain_inner().await;
        if result.is_err() {
            self.fail().await;
        }
        result
    }

    // formal: core — Send one bounded heartbeat, publish its membership and record how it ended. | tokio clock and watch | Two timers bound the call by the store window and by the confirmed lease. | agent_ownership::maintenance_rules::legacy_heartbeat_outcome
    pub(super) async fn refresh_membership(
        &self,
        on_planned_stop: impl FnOnce(&'static str) -> Result<(), OwnershipError>,
    ) -> Result<Option<RenewalHeartbeat>, OwnershipError> {
        if !self.is_ready() {
            if self.unexpired_planned_stop() {
                on_planned_stop("member_readiness")?;
                return Ok(None);
            }
            return Err(self.maintenance_error("member_readiness", None, OwnershipError::Stale));
        }
        let started = Instant::now();
        let established_deadline = *self.member_deadline.lock().unwrap();
        let store_until = started + Duration::from_millis(STORE_DEADLINE_MS);
        let observation = HeartbeatObservation::start(established_deadline, "legacy");
        let heartbeat = tokio::time::timeout_at(
            store_until,
            self.store
                .heartbeat_sample_until(&self.instance_id, store_until.min(established_deadline)),
        );
        let heartbeat = tokio::time::timeout_at(established_deadline, heartbeat).await;
        let refusal = match &heartbeat {
            Ok(Err(_)) => Some(HeartbeatOutcome::Timeout),
            Ok(Ok(Err(error))) => Some(heartbeat_refusal(error)),
            _ => None,
        };
        let result = self.accept_legacy_heartbeat(
            established_deadline,
            store_until,
            heartbeat,
            on_planned_stop,
        );
        let accepted = result
            .as_ref()
            .map(|beat| beat.as_ref().map(|beat| beat.member_deadline));
        observation.finish(legacy_heartbeat_outcome(
            accepted,
            refusal,
            remaining_ns(established_deadline, Instant::now()),
        ));
        result
    }

    // formal: core — Check the reply, then stop, refuse or extend the local lease under its lock. | tokio clock and watch | A drain starts only under the same lock. | agent_ownership::readiness_rules::legacy_heartbeat_step
    fn accept_legacy_heartbeat(
        &self,
        established_deadline: Instant,
        store_until: Instant,
        heartbeat: Result<BoundedHeartbeat, tokio::time::error::Elapsed>,
        on_planned_stop: impl FnOnce(&'static str) -> Result<(), OwnershipError>,
    ) -> Result<Option<RenewalHeartbeat>, OwnershipError> {
        let heartbeat = heartbeat.map_err(|_| {
            self.maintenance_error("member_local_deadline", None, OwnershipError::Stale)
        })?;
        // Preserve the earlier local-lease boundary when the store's own timer wins.
        let failure = match &heartbeat {
            Ok(Err(error)) => Some(error),
            Ok(Ok(_)) | Err(_) => None,
        };
        let store_after_local = remaining_ns(store_until, established_deadline);
        let local = remaining_ns(established_deadline, Instant::now());
        if local_lease_ended_first(store_after_local, local, failure) {
            return Err(self.maintenance_error(
                "member_local_deadline",
                None,
                OwnershipError::Stale,
            ));
        }
        // Neither membership nor any authority is extended by a skipped tick.
        let Some((sample_started, membership)) = self.heartbeat_membership(heartbeat)? else {
            return Ok(None);
        };
        membership
            .require_compatible()
            .map_err(|error| self.maintenance_error("member_protocol", None, error))?;
        let row = local_member_row(&membership, &self.instance_id);
        let expires_at_ms = match legacy_local_membership(row) {
            LegacyMemberReceipt::Missing => {
                return Err(self.maintenance_error("member_lookup", None, OwnershipError::Stale));
            }
            LegacyMemberReceipt::Duplicate => {
                return Err(self.maintenance_error(
                    "member_lookup",
                    None,
                    OwnershipError::Invalid("duplicate local member incarnation".into()),
                ));
            }
            LegacyMemberReceipt::Draining => {
                return Err(self.maintenance_error("member_drain", None, OwnershipError::Stale));
            }
            LegacyMemberReceipt::Expiry(expires_at_ms) => expires_at_ms,
        };
        let member_deadline = deadline(sample_started, membership.now_ms, expires_at_ms)
            .map_err(|error| self.maintenance_error("member_store_deadline", None, error))?;
        let stopped = {
            let mut current = self.member_deadline.lock().unwrap();
            let draining = self.is_draining();
            let contained = self.contains_failures();
            let member_ns = remaining_ns(*current, Instant::now());
            let failed = *self.failed.borrow();
            let step = legacy_heartbeat_step(draining, contained, failed, member_ns);
            if step == LegacyHeartbeatStep::Refuse {
                drop(current);
                return Err(self.maintenance_error(
                    "member_local_deadline",
                    None,
                    OwnershipError::Stale,
                ));
            }
            self.publish_membership(sample_started, &membership, member_deadline)?;
            if step == LegacyHeartbeatStep::Extend {
                *current = member_deadline;
            }
            step == LegacyHeartbeatStep::Stop
        };
        if stopped {
            on_planned_stop("member_local_deadline")?;
            return Ok(None);
        }
        Ok(Some(RenewalHeartbeat {
            started: sample_started,
            member_deadline,
            membership,
        }))
    }

    /// Returns None to skip one tick after a transient heartbeat failure.
    ///
    /// Skipping extends neither the member deadline nor any Agent authority:
    /// each keeps its existing store-derived deadline and simply runs out if
    /// the store stays unavailable. Takeover still requires durable expiry.
    // formal: core — Apply the exact heartbeat reply plan, then sample readiness before recording a skipped tick. | agent_ownership::heartbeat_receipt::legacy_heartbeat_reply
    pub(super) fn heartbeat_membership(
        &self,
        heartbeat: BoundedHeartbeat,
    ) -> Result<Option<(Instant, Membership)>, OwnershipError> {
        let (reason, error) = match legacy_heartbeat_reply(heartbeat.ok()) {
            LegacyHeartbeatReply::Confirmed(sample) => {
                self.skipped_heartbeats.store(0, Ordering::Release);
                return Ok(Some(sample));
            }
            LegacyHeartbeatReply::TimedOut => ("heartbeat_call_timeout", deadline_exceeded()),
            LegacyHeartbeatReply::Unavailable(error) => ("heartbeat_store_unavailable", error),
            LegacyHeartbeatReply::Refused(error) => {
                return Err(self.maintenance_error("member_heartbeat", None, error));
            }
        };
        // Only established, serving membership may wait for the next tick.
        // Drain, process failure and local expiry keep their fatal result;
        // is_ready() already refuses at or after the member deadline.
        if !self.is_ready() {
            let member_deadline = *self.member_deadline.lock().unwrap();
            let observed_at = Instant::now();
            let draining = self.draining.load(Ordering::Acquire);
            let failed = *self.failed.borrow();
            let prior_skipped_ticks = self.skipped_heartbeats.load(Ordering::Acquire);
            let remaining = member_deadline.saturating_duration_since(observed_at);
            tracing::error!(target: "layer2_core::agent_ownership::coordinator::heartbeat",
                stage = "member_heartbeat",
                scope = "process",
                outcome = "fatal",
                reason,
                draining,
                failed,
                prior_skipped_ticks,
                member_remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
                member_deadline_elapsed = observed_at >= member_deadline,
                "Unavailable member heartbeat cannot skip maintenance"
            );
            return Err(self.maintenance_error("member_heartbeat", None, error));
        }
        let member_deadline = *self.member_deadline.lock().unwrap();
        let remaining = member_deadline.saturating_duration_since(Instant::now());
        let consecutive = self.skipped_heartbeats.fetch_add(1, Ordering::AcqRel) + 1;
        metrics::counter!("cma_agent_ownership_heartbeat_skips_total", "reason" => reason)
            .increment(1);
        use sha2::{Digest, Sha256};
        let instance_sha256 = format!("{:x}", Sha256::digest(self.instance_id.as_bytes()));
        tracing::warn!(target: "layer2_core::agent_ownership::coordinator::heartbeat", stage = "member_heartbeat", scope = "process", reason,
            outcome = "skipped_tick", consecutive,
            member_remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
            %instance_sha256, "Unavailable member heartbeat skipped one maintenance tick");
        Ok(None)
    }
}

/// A store-confirmed membership view and its conservative monotonic expiry.
#[derive(Debug, Clone)]
pub struct ConfirmedMembership {
    pub sequence: u64,
    pub routing_generation: u64,
    pub membership: Membership,
    pub sample_started_at: Instant,
    pub valid_until: Instant,
}

/// Placement is usable only until the latest confirmed view expires.
#[derive(Debug, Clone)]
pub enum MembershipUpdate {
    Confirmed(ConfirmedMembership),
    Unavailable {
        sequence: u64,
        routing_generation: u64,
    },
}

impl OwnershipCoordinator {
    // formal: no decision — Return a new receiver of the membership watch.
    pub fn subscribe_membership(&self) -> watch::Receiver<MembershipUpdate> {
        self.membership_updates.subscribe()
    }

    /// Coalesce refresh requests while a store call or renewal is in flight.
    // formal: no decision — Store one refresh permit.
    pub fn request_membership_refresh(&self) {
        self.membership_refresh.notify_one();
    }

    /// Wait for the next coalesced refresh request from a membership consumer.
    // formal: no decision — Wait for the refresh permit.
    pub async fn membership_refresh_requested(&self) {
        self.membership_refresh.notified().await;
    }

    /// Withdraw an expired view without extending any local or durable lease.
    // formal: core — Apply the checked state to the retained view and clock sample under the member lock. | ownership::membership_watch_state
    pub fn expire_membership_view(&self) {
        let _deadline = self.member_deadline.lock().unwrap();
        let observed = match &*self.membership_updates.borrow() {
            MembershipUpdate::Confirmed(view) => {
                Some(remaining_ns(view.valid_until, Instant::now()))
            }
            MembershipUpdate::Unavailable { .. } => None,
        };
        if matches!(
            membership_watch_state(observed),
            MembershipWatchState::Expired
        ) {
            self.withdraw_membership();
        }
    }

    /// Refresh placement from the store without renewing membership or custody.
    // formal: core — Read the membership and publish it only while this member still serves. | tokio clock and watch | The timer bounds the store read by the confirmed lease. | agent_ownership::maintenance_rules::member_is_serving
    pub async fn refresh_membership_view(&self) -> Result<(), OwnershipError> {
        let started = Instant::now();
        let current = *self.member_deadline.lock().unwrap();
        let until = current.min(started + Duration::from_millis(STORE_DEADLINE_MS));
        if !member_is_serving(
            remaining_ns(until, started),
            self.is_draining(),
            *self.failed.borrow(),
        ) {
            return Err(OwnershipError::Stale);
        }
        let membership = tokio::time::timeout_at(until, self.store.membership())
            .await
            .map_err(|_| deadline_exceeded())??;
        let current = self.member_deadline.lock().unwrap();
        if !member_is_serving(
            remaining_ns(*current, Instant::now()),
            self.is_draining(),
            *self.failed.borrow(),
        ) {
            return Err(OwnershipError::Stale);
        }
        if lease_span_is_live(remaining_ns(
            *self.membership_sample_started.lock().unwrap(),
            started,
        )) {
            return Ok(());
        }
        self.live_member_expiry(&membership)?;
        // A read cannot renew membership. Publication already bounds the view
        // by every live member, withdrawing it if this read arrived too late.
        self.publish_membership(started, &membership, *current)
    }

    // Call with the member deadline locked so a delayed success cannot undo drain.
    // formal: core — Check the sample, bound its view by every eligible lease and replace the published view. | tokio clock and watch | The member lock and the watch keep one writer. | agent_ownership::readiness_rules::view_publication
    pub(super) fn publish_membership(
        &self,
        sample_started_at: Instant,
        membership: &Membership,
        member_deadline: Instant,
    ) -> Result<(), OwnershipError> {
        let mut previous_started = self.membership_sample_started.lock().unwrap();
        let previous_ahead = remaining_ns(*previous_started, sample_started_at);
        let publication = view_publication(previous_ahead, self.is_draining());
        if publication == ViewPublication::Suppress {
            return Ok(());
        }
        membership.require_compatible()?;
        let mut live_ids: Vec<_> = membership
            .members
            .iter()
            .filter(|member| member.is_live(membership.now_ms))
            .map(|member| member.instance_id.as_str())
            .collect();
        live_ids.sort_unstable();
        if sorted_membership_ids_repeat(&live_ids) {
            return Err(OwnershipError::Invalid(
                "duplicate live member incarnation".into(),
            ));
        }
        let eligible = eligible_ids(membership);
        let mut ends = vec![member_deadline];
        for member in eligible_members(membership) {
            let remaining = renewal_lifetime_ms(membership.now_ms, member.expires_at_ms)
                .ok_or(OwnershipError::Stale)?;
            let expires = sample_started_at
                .checked_add(Duration::from_millis(remaining))
                .ok_or(OwnershipError::Stale)?;
            ends.push(expires);
        }
        let spans: Vec<_> = ends
            .iter()
            .map(|end| remaining_ns(*end, sample_started_at))
            .collect();
        let valid_until = earliest_end(&spans).map_or(member_deadline, |first| ends[first]);
        // A stopped tick still checks the receipt, but cannot restore the withdrawn view.
        if publication == ViewPublication::CheckOnly {
            return Ok(());
        }
        *previous_started = sample_started_at;
        self.membership_updates.send_modify(|update| {
            let now = Instant::now();
            let (sequence, routing_generation, remaining) = match update {
                MembershipUpdate::Confirmed(view) => (
                    view.sequence,
                    view.routing_generation,
                    Some(remaining_ns(view.valid_until, now)),
                ),
                MembershipUpdate::Unavailable {
                    sequence,
                    routing_generation,
                } => (*sequence, *routing_generation, None),
            };
            let previous = membership_watch_state(remaining);
            let candidate_live = lease_span_is_live(remaining_ns(valid_until, now));
            let confirmed = match update {
                MembershipUpdate::Confirmed(view) => Some(eligible_ids(&view.membership)),
                MembershipUpdate::Unavailable { .. } => None,
            };
            let eligibility_changed =
                routing_has_changed(candidate_live, confirmed.as_deref(), &eligible);
            *update = match membership_watch_plan(previous, candidate_live, eligibility_changed) {
                MembershipWatchPlan::Withdraw {
                    generation_increment,
                } => MembershipUpdate::Unavailable {
                    sequence: sequence + 1,
                    routing_generation: routing_generation + generation_increment,
                },
                MembershipWatchPlan::Confirm {
                    generation_increment,
                } => MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: sequence + 1,
                    routing_generation: routing_generation + generation_increment,
                    membership: membership.clone(),
                    sample_started_at,
                    valid_until,
                }),
            };
        });
        Ok(())
    }

    // Call with the member deadline locked, as every writer of this watch does.
    // formal: core — Replace a confirmed view by its withdrawal and leave a withdrawn one alone. | tokio watch | The member lock keeps the read and the replacement together. | agent_ownership::maintenance_rules::withdrawn_view
    pub(super) fn withdraw_membership(&self) {
        let confirmed = match &*self.membership_updates.borrow() {
            MembershipUpdate::Confirmed(view) => Some((view.sequence, view.routing_generation)),
            MembershipUpdate::Unavailable { .. } => None,
        };
        if let Some((sequence, routing_generation)) = withdrawn_view(confirmed) {
            self.membership_updates
                .send_replace(MembershipUpdate::Unavailable {
                    sequence,
                    routing_generation,
                });
        }
    }
}

// formal: core — Apply the exact routing predicate to each Member using the same Store sample. | ownership::watch_routing_member
fn eligible_members(membership: &Membership) -> Vec<&Member> {
    let mut eligible = Vec::new();
    for member in &membership.members {
        if watch_routing_member(member, membership.now_ms) {
            eligible.push(member);
        }
    }
    eligible
}

// formal: core — Project the exact eligible identities and sort by the existing string order. | ownership::watch_routing_member
fn eligible_ids(membership: &Membership) -> Vec<&str> {
    let mut ids: Vec<_> = eligible_members(membership)
        .into_iter()
        .map(|member| member.instance_id.as_str())
        .collect();
    ids.sort_unstable();
    ids
}

#[cfg(test)]
#[path = "coordinator_membership_tests.rs"]
mod membership_tests;
