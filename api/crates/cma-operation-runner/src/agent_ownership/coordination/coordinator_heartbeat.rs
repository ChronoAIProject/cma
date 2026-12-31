use super::super::remaining_ns;
use super::super::{HeartbeatError, Membership};
use super::*;
use crate::agent_ownership::heartbeat_receipt::{legacy_heartbeat_reply, LegacyHeartbeatReply};
use crate::ownership::{
    lease_span_is_live, legacy_local_membership, local_member_row, membership_watch_plan,
    membership_watch_state, renewal_lifetime_ms, sorted_membership_ids_repeat,
    watch_routing_member, LegacyMemberReceipt, MembershipWatchPlan, MembershipWatchState,
};
use std::sync::OnceLock;

type BoundedHeartbeat =
    Result<Result<(Instant, Membership), HeartbeatError>, tokio::time::error::Elapsed>;

pub(super) enum HeartbeatOutcome {
    Confirmed(Instant),
    Timeout,
    Unavailable,
    Stale,
    Invalid,
    Cancelled,
}

impl HeartbeatOutcome {
    pub(super) fn rejected(error: &OwnershipError) -> Self {
        match error {
            OwnershipError::Stale => Self::Stale,
            OwnershipError::Unavailable(_) => Self::Unavailable,
            OwnershipError::Invalid(_) | OwnershipError::IncompatibleProtocol => Self::Invalid,
        }
    }
}

pub(super) struct HeartbeatObservation {
    started: Instant,
    old_until: Instant,
    policy: MaintenancePolicy,
    start_offset_ms: u64,
    outcome: HeartbeatOutcome,
}

static FIRST_HEARTBEAT_DISPATCH: OnceLock<Instant> = OnceLock::new();

impl HeartbeatObservation {
    pub(super) fn start(old_until: Instant, policy: MaintenancePolicy) -> Self {
        let started = Instant::now();
        let origin = *FIRST_HEARTBEAT_DISPATCH.get_or_init(|| started);
        Self {
            started,
            old_until,
            policy,
            start_offset_ms: milliseconds(started.saturating_duration_since(origin)),
            outcome: HeartbeatOutcome::Cancelled,
        }
    }

    pub(super) fn finish(mut self, outcome: HeartbeatOutcome) {
        self.outcome = outcome;
    }
}

impl Drop for HeartbeatObservation {
    fn drop(&mut self) {
        let decision = Instant::now();
        let elapsed = decision.saturating_duration_since(self.started);
        let remaining = self.old_until.saturating_duration_since(decision);
        let (outcome, new_remaining_ms) = match self.outcome {
            HeartbeatOutcome::Confirmed(until) => (
                "confirmed",
                Some(milliseconds(until.saturating_duration_since(decision))),
            ),
            HeartbeatOutcome::Timeout => ("timeout", None),
            HeartbeatOutcome::Unavailable => ("unavailable", None),
            HeartbeatOutcome::Stale => ("stale", None),
            HeartbeatOutcome::Invalid => ("invalid", None),
            HeartbeatOutcome::Cancelled => ("cancelled", None),
        };
        metrics::histogram!("cma_am_membership_renewal_seconds", "outcome" => outcome)
            .record(elapsed.as_secs_f64());
        metrics::histogram!("cma_am_membership_headroom_seconds", "outcome" => outcome)
            .record(remaining.as_secs_f64());
        tracing::info!(target: "layer2_core::agent_ownership::coordinator::heartbeat",
            parent: None,
            stage = "member_heartbeat",
            mode = match self.policy {
                MaintenancePolicy::Legacy => "legacy",
                MaintenancePolicy::ContainFailures => "contained",
            },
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

fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(super) struct RenewalHeartbeat {
    pub(super) started: Instant,
    pub(super) member_deadline: Instant,
    pub(super) membership: Membership,
}

impl RenewalHeartbeat {
    pub(super) fn lease_deadline(&self, lease: &OwnershipLease) -> Result<Instant, OwnershipError> {
        deadline(self.started, self.membership.now_ms, lease.expires_at_ms)
    }
}

impl OwnershipCoordinator {
    /// Run one legacy maintenance tick, distinguishing a confirmed renewal
    /// (`Ok(Some(hints))`) from a skipped heartbeat tick (`Ok(None)`).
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
        let observation =
            HeartbeatObservation::start(established_deadline, MaintenancePolicy::Legacy);
        let heartbeat = tokio::time::timeout_at(
            store_until,
            self.store
                .heartbeat_sample_until(&self.instance_id, store_until.min(established_deadline)),
        );
        let heartbeat = tokio::time::timeout_at(established_deadline, heartbeat).await;
        let store_rejection = match &heartbeat {
            Ok(Err(_) | Ok(Err(HeartbeatError::Deadline))) => Some(HeartbeatOutcome::Timeout),
            Ok(Ok(Err(HeartbeatError::Store(error)))) => Some(HeartbeatOutcome::rejected(error)),
            _ => None,
        };
        let result = self.accept_legacy_heartbeat(
            established_deadline,
            store_until,
            heartbeat,
            on_planned_stop,
        );
        observation.finish(match &result {
            Ok(Some(accepted)) => HeartbeatOutcome::Confirmed(accepted.member_deadline),
            Ok(None) => store_rejection.unwrap_or(HeartbeatOutcome::Cancelled),
            Err(OwnershipError::Unavailable(_)) if Instant::now() >= established_deadline => {
                HeartbeatOutcome::Stale
            }
            Err(error @ OwnershipError::Unavailable(_)) => {
                store_rejection.unwrap_or_else(|| HeartbeatOutcome::rejected(error))
            }
            Err(error) => HeartbeatOutcome::rejected(error),
        });
        result
    }

    // formal: blocked — Preserve heartbeat timer, diagnostics, membership publication, and clock effects. | duplicate_process_members_keep_the_legacy_heartbeat_diagnostic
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
        if lease_span_is_live(remaining_ns(store_until, established_deadline))
            && !lease_span_is_live(remaining_ns(established_deadline, Instant::now()))
            && matches!(heartbeat, Ok(Err(HeartbeatError::Deadline)))
        {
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
            let stopped = self.planned_legacy_stop()
                && lease_span_is_live(remaining_ns(*current, Instant::now()));
            if !stopped
                && (!lease_span_is_live(remaining_ns(*current, Instant::now()))
                    || self.is_draining()
                    || *self.failed.borrow())
            {
                drop(current);
                return Err(self.maintenance_error(
                    "member_local_deadline",
                    None,
                    OwnershipError::Stale,
                ));
            }
            self.publish_membership(sample_started, &membership, member_deadline)?;
            if !stopped {
                *current = member_deadline;
            }
            stopped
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
        let remaining = self
            .member_deadline
            .lock()
            .unwrap()
            .saturating_duration_since(Instant::now());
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

impl MembershipUpdate {
    fn counters(&self) -> (u64, u64) {
        match self {
            Self::Confirmed(view) => (view.sequence, view.routing_generation),
            Self::Unavailable {
                sequence,
                routing_generation,
            } => (*sequence, *routing_generation),
        }
    }
}

impl OwnershipCoordinator {
    pub fn subscribe_membership(&self) -> watch::Receiver<MembershipUpdate> {
        self.membership_updates.subscribe()
    }

    /// Coalesce refresh requests while a store call or renewal is in flight.
    pub fn request_membership_refresh(&self) {
        self.membership_refresh.notify_one();
    }

    /// Wait for the next coalesced refresh request from a membership consumer.
    pub async fn membership_refresh_requested(&self) {
        self.membership_refresh.notified().await;
    }

    /// Withdraw an expired view without extending any local or durable lease.
    // formal: core — Apply the checked state to the retained view and clock sample under the member lock. | ownership::membership_watch_state
    pub fn expire_membership_view(&self) {
        let _deadline = self.member_deadline.lock().unwrap();
        let observed = match &*self.membership_updates.borrow() {
            MembershipUpdate::Confirmed(view) => Some(remaining_ns(view.valid_until, Instant::now())),
            MembershipUpdate::Unavailable { .. } => None,
        };
        if matches!(membership_watch_state(observed), MembershipWatchState::Expired) {
            self.withdraw_membership();
        }
    }

    /// Refresh placement from the store without renewing membership or custody.
    pub async fn refresh_membership_view(&self) -> Result<(), OwnershipError> {
        let started = Instant::now();
        let current = *self.member_deadline.lock().unwrap();
        let until = current.min(started + Duration::from_millis(STORE_DEADLINE_MS));
        if !lease_span_is_live(remaining_ns(until, started))
            || self.is_draining()
            || *self.failed.borrow()
        {
            return Err(OwnershipError::Stale);
        }
        let membership = tokio::time::timeout_at(until, self.store.membership())
            .await
            .map_err(|_| deadline_exceeded())??;
        let current = self.member_deadline.lock().unwrap();
        if !lease_span_is_live(remaining_ns(*current, Instant::now()))
            || self.is_draining()
            || *self.failed.borrow()
        {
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
    // formal: blocked — Keep membership validation, the clock and watch update around the runner plan. | membership_watch_counts_expired_reconfirmation_with_the_same_members
    pub(super) fn publish_membership(
        &self,
        sample_started_at: Instant,
        membership: &Membership,
        member_deadline: Instant,
    ) -> Result<(), OwnershipError> {
        let mut previous_started = self.membership_sample_started.lock().unwrap();
        if lease_span_is_live(remaining_ns(*previous_started, sample_started_at))
            && !self.is_draining()
        {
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
        let mut valid_until = member_deadline;
        for member in eligible_members(membership) {
            let remaining = renewal_lifetime_ms(membership.now_ms, member.expires_at_ms)
                .ok_or(OwnershipError::Stale)?;
            let expires = sample_started_at
                .checked_add(Duration::from_millis(remaining))
                .ok_or(OwnershipError::Stale)?;
            valid_until = valid_until.min(expires);
        }
        // A stopped tick still checks the receipt, but cannot restore the withdrawn view.
        if self.is_draining() {
            return Ok(());
        }
        *previous_started = sample_started_at;
        self.membership_updates.send_modify(|update| {
            let (sequence, routing_generation) = update.counters();
            let now = Instant::now();
            let previous = membership_watch_state(match update {
                MembershipUpdate::Confirmed(view) => Some(remaining_ns(view.valid_until, now)),
                MembershipUpdate::Unavailable { .. } => None,
            });
            let candidate_live = lease_span_is_live(remaining_ns(valid_until, now));
            let eligibility_changed = candidate_live
                && match update {
                    MembershipUpdate::Confirmed(view) => eligible_ids(&view.membership) != eligible,
                    MembershipUpdate::Unavailable { .. } => true,
                };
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

    pub(super) fn withdraw_membership(&self) {
        self.membership_updates.send_if_modified(|update| {
            if let MembershipUpdate::Confirmed(view) = update {
                *update = MembershipUpdate::Unavailable {
                    sequence: view.sequence + 1,
                    routing_generation: view.routing_generation + 1,
                };
                true
            } else {
                false
            }
        });
    }
}

// formal: core — Apply the exact routing predicate to each Member using the same Store sample. | ownership::watch_routing_member
fn eligible_members(membership: &Membership) -> impl Iterator<Item = &Member> {
    membership
        .members
        .iter()
        .filter(|member| watch_routing_member(member, membership.now_ms))
}

// formal: core — Project the exact eligible identities and sort by the existing string order. | ownership::watch_routing_member
fn eligible_ids(membership: &Membership) -> Vec<&str> {
    let mut ids: Vec<_> = eligible_members(membership)
        .map(|member| member.instance_id.as_str())
        .collect();
    ids.sort_unstable();
    ids
}

#[cfg(test)]
#[path = "coordinator_membership_tests.rs"]
mod membership_tests;
