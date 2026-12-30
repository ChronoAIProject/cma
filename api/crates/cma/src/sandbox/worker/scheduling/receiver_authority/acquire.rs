use std::time::Duration;

use cma_operation_runner::receiver::{
    receiver_grant_plan, worker_lease_acquisition, ReceiverGrantPlan, ReceiverGrantRefresh,
    ReceiverGrantStep, ReceiverGrantWindow, WorkerLeaseAcquisition, WorkerReclaim,
};
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::ActiveOpLease;

use super::super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use super::reuse::resolve_server_clock;
use super::*;
use crate::sandbox::worker::execution::SandboxOperationEffects;
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::{LostIssuance, OwnedLeaseRenewal};

#[derive(Debug, PartialEq, Eq)]
enum ReceiverRollbackPlan {
    Continue,
    ReadClock,
    FenceDeadline,
    CheckPredecessorIssuance,
}

fn receiver_rollback_plan(lease: &ActiveOpLease, now_ms: Option<i64>) -> ReceiverRollbackPlan {
    if !matches!(lease.phase, OpExecPhase::Executing) {
        return ReceiverRollbackPlan::Continue;
    }
    let Some(now_ms) = now_ms else {
        return ReceiverRollbackPlan::ReadClock;
    };
    if lease.deadline_at_ms <= now_ms {
        return ReceiverRollbackPlan::FenceDeadline;
    }
    if matches!(lease.op_kind, MajorOpKind::ClaimPreparedSandbox)
        && lease.op_fence > lease.originating_fence()
    {
        ReceiverRollbackPlan::CheckPredecessorIssuance
    } else {
        ReceiverRollbackPlan::Continue
    }
}

fn advance_server_time_ms(sampled_ms: i64, sampled_at: Instant) -> i64 {
    sampled_ms.saturating_add(i64::try_from(sampled_at.elapsed().as_millis()).unwrap_or(i64::MAX))
}

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
    pub(in crate::sandbox::worker::scheduling) async fn handle_displaced_claim(
        &self,
        routing: &DispatchRouting,
        claim: &OperationContext,
        candidate: &ScopedCandidate<SandboxId>,
    ) {
        if placement_accepts(routing, candidate) {
            return;
        }
        let still_owns_shard = routing
            .snapshot(Instant::now())
            .and_then(|view| {
                view.work_scope().map(|scope| {
                    scope.member_instance_id == claim.lease.owner_member
                        && scope.buckets.binary_search(&candidate.shard_id).is_ok()
                })
            })
            .unwrap_or(false);
        if still_owns_shard {
            self.store.notify_sandbox_admitted(&claim.sandbox_id);
            return;
        }
        let Ok(status) = persisted_sandbox_status(claim.lease.op_kind) else {
            return;
        };
        let phases = self.store.sandbox_phases(status.as_str());
        match phases.release_displaced_operation_lease(claim).await {
            Ok(true) => {
                tracing::info!(
                    sandbox_id = %claim.sandbox_id,
                    op_id = %claim.lease.op_id,
                    op_fence = claim.lease.op_fence,
                    shard_id = candidate.shard_id,
                    "Released displaced Sandbox operation lease after placement shift"
                );
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(
                    sandbox_id = %claim.sandbox_id,
                    op_id = %claim.lease.op_id,
                    op_fence = claim.lease.op_fence,
                    error = %error,
                    "Displaced Sandbox operation lease release failed; successor will reclaim at expiry"
                );
            }
        }
        self.store.notify_sandbox_admitted(&claim.sandbox_id);
    }

    // formal: core — Read durable custody and placement, then execute the selected acquisition. | receiver::worker_lease_acquisition
    pub(in crate::sandbox::worker::scheduling) async fn claim_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        if candidate.id != candidate.sandbox_id || !scope.accepts(candidate) {
            return Ok(None);
        }
        let sampled_at = Instant::now();
        let Some((incumbent, now_ms)) = self
            .store
            .admitted_sandbox_operation_with_clock(&candidate.id, candidate.shard_id)
            .await?
        else {
            return Ok(None);
        };
        if expected_operation.is_some_and(|expected| incumbent.lease.op_id != expected)
            || incumbent.lease.op_kind == MajorOpKind::RetireSandbox
            || !self.effects.supports_operation(incumbent.lease.op_kind)
        {
            return Ok(None);
        }
        let status = persisted_sandbox_status(incumbent.lease.op_kind)?.as_str();
        let phases = self.store.sandbox_phases(status);
        let acquisition = worker_lease_acquisition(
            &incumbent.lease,
            incumbent.owner_epoch,
            scope.member_instance_id,
            now_ms,
            placement_accepts(routing, candidate),
            i64::try_from(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS + 1_000)
                .unwrap_or(2_000),
        );
        let (mut claim, initial_clock) = match acquisition {
            WorkerLeaseAcquisition::Yield => return Ok(None),
            WorkerLeaseAcquisition::ReleaseDisplaced => {
                self.handle_displaced_claim(routing, &incumbent, candidate)
                    .await;
                return Ok(None);
            }
            WorkerLeaseAcquisition::EpochExhausted => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "receiver owner epoch is exhausted",
                ));
            }
            WorkerLeaseAcquisition::Reclaim { epoch, source } => {
                let claimed = match source {
                    WorkerReclaim::Expired => {
                        phases
                            .claim_expired_operation(&incumbent, scope.member_instance_id, epoch)
                            .await?
                    }
                    WorkerReclaim::Unclaimed => {
                        phases
                            .claim_unclaimed_operation(&incumbent, scope.member_instance_id, epoch)
                            .await?
                    }
                    WorkerReclaim::AfterTermination => {
                        if !phases
                            .is_member_terminated(&incumbent.lease.owner_member)
                            .await?
                        {
                            return Ok(None);
                        }
                        phases
                            .claim_terminated_owner_operation(
                                &incumbent,
                                scope.member_instance_id,
                                epoch,
                            )
                            .await?
                    }
                };
                match claimed {
                    Confirmed::Applied(claim) | Confirmed::Replayed(claim) => (claim, None),
                    Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
                }
            }
            WorkerLeaseAcquisition::Renew => {
                match phases.renew_owned_operation_lease(&incumbent).await? {
                    OwnedLeaseRenewal::Renewed(updated) => (*updated, None),
                    OwnedLeaseRenewal::AtDeadline => (incumbent, None),
                    OwnedLeaseRenewal::Mismatch => return Ok(None),
                }
            }
            WorkerLeaseAcquisition::Keep => (incumbent, Some((now_ms, sampled_at))),
        };
        let qualified = self
            .qualify_claimed_operation(routing, scope, candidate, status, &mut claim, initial_clock)
            .await;
        if matches!(&qualified, Ok(None) | Err(_)) {
            self.handle_displaced_claim(routing, &claim, candidate)
                .await;
        }
        qualified
    }

    // formal: core — Sample the operation and placement windows and execute the selected refresh before confirming custody. | receiver::receiver_grant_plan
    async fn qualify_claimed_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        status: &'static str,
        claim: &mut OperationContext,
        initial_clock: Option<(i64, Instant)>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        let phases = self.store.sandbox_phases(status);
        let mut clock = initial_clock;
        let rollback = match receiver_rollback_plan(&claim.lease, None) {
            ReceiverRollbackPlan::ReadClock => {
                let (sampled_ms, sampled_at) =
                    resolve_server_clock(&self.store, status, &mut clock).await?;
                let now_ms = advance_server_time_ms(sampled_ms, sampled_at);
                receiver_rollback_plan(&claim.lease, Some(now_ms))
            }
            plan => plan,
        };
        let entered_rollback = match rollback {
            ReceiverRollbackPlan::FenceDeadline => {
                clock = None;
                if !placement_accepts(routing, candidate)
                    || !matches!(
                        phases
                            .mark_fencing_rollback(claim, Some(RollbackCause::Deadline))
                            .await?,
                        Confirmed::Applied(_) | Confirmed::Replayed(_)
                    )
                {
                    return Ok(None);
                }
                true
            }
            ReceiverRollbackPlan::CheckPredecessorIssuance => {
                // Acceptance wins if it committed first. A live owner keeps its in-flight path.
                if !placement_accepts(routing, candidate) {
                    return Ok(None);
                }
                matches!(
                    phases
                        .mark_lost_create_issuance_rollback(claim, LostIssuance::Predecessor)
                        .await?,
                    Confirmed::Applied(_) | Confirmed::Replayed(_)
                )
            }
            ReceiverRollbackPlan::Continue | ReceiverRollbackPlan::ReadClock => false,
        };
        if entered_rollback {
            claim.lease.phase = OpExecPhase::FencingRollback;
            let Some(persisted) = self
                .store
                .read_admitted_sandbox_operation(&claim.sandbox_id, candidate.shard_id)
                .await?
                .filter(|persisted| persisted.renews_receiver_operation(claim))
            else {
                return Ok(None);
            };
            *claim = persisted;
        }
        if !matches!(
            phases.confirm_claim(claim).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        *claim = self.effects.qualify_observed_receiver(claim).await?;
        if !placement_accepts(routing, candidate) {
            return Ok(None);
        }
        let provider_replay = read_provider_replay(&self.store, claim).await?;
        let unpublished = provider_replay.is_none()
            && self
                .store
                .admits_unpublished_image_update_provider(claim)
                .await?;
        let provider_until = if provider_replay.is_none()
            && matches!(
                claim.lease.op_kind,
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
            ) {
            let (current_ms, sampled) =
                resolve_server_clock(&self.store, status, &mut clock).await?;
            let until_ms = match claim.lease.phase {
                OpExecPhase::Executing => {
                    claim.lease.lease_until_ms.min(claim.lease.deadline_at_ms)
                }
                OpExecPhase::FencingRollback => claim.lease.lease_until_ms,
            };
            let remaining = u64::try_from(until_ms.saturating_sub(current_ms)).unwrap_or_default();
            let Some(until) = sampled.checked_add(Duration::from_millis(remaining)) else {
                return Ok(None);
            };
            if !placement_accepts(routing, candidate) || Instant::now() >= until {
                return Ok(None);
            }
            Some(until)
        } else {
            None
        };
        let stopped = if let Some(until) = provider_until.filter(|_| !unpublished) {
            let current = || placement_accepts(routing, candidate) && Instant::now() < until;
            match self.effects.prove_stopped_source(claim, &current).await {
                Ok(proof) => proof.map(|proof| (until, proof)),
                Err(
                    PhaseBError::CustodyLost
                    | PhaseBError::RetryAfter(_)
                    | PhaseBError::RetryNativeHomeAt { .. },
                ) => return Ok(None),
                Err(PhaseBError::RetainedRuntimeUnverified) => {
                    return Err(SandboxStoreError::RetainedRuntimeUnverified);
                }
                Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => {
                    return Err(SandboxStoreError::Unavailable(
                        "retained provider evidence could not be qualified".into(),
                    ));
                }
            }
        } else {
            None
        };
        let (enter_before, stopped, entry_witness, initial_receiver) = match stopped {
            Some((valid_until, predecessor)) if Instant::now() < valid_until => {
                (valid_until, Some(predecessor), None, None)
            }
            Some(_) => return Ok(None),
            None if unpublished => {
                let Some(until) = provider_until.filter(|until| Instant::now() < *until) else {
                    return Ok(None);
                };
                (until, None, None, None)
            }
            None if provider_replay.is_some() => {
                let Some(view) = routing.snapshot(Instant::now()) else {
                    return Ok(None);
                };
                (view.valid_until(), None, None, None)
            }
            None => {
                // Immediately before receiver challenge, verify the minimum of
                // operation expiry, placement validity, and hard deadline. Refresh
                // whichever renewable authority limits the 1,000 ms receiver check
                // and reread the exact committed operation before challenging.
                let lease_floor_ms =
                    i64::try_from(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS)
                        .unwrap_or(1_000);
                let min_refresh = Duration::from_millis(
                    layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS + 1_000,
                );
                let min_ms = i64::try_from(min_refresh.as_millis()).unwrap_or(2_000);
                let Some(view) = routing.snapshot(Instant::now()) else {
                    return Ok(None);
                };
                if !view.work_scope().is_some_and(|s| {
                    s.placement_revision == scope.placement_revision && s.accepts(candidate)
                }) {
                    return Ok(None);
                }
                let (server_now_ms, server_sampled_at) =
                    resolve_server_clock(&self.store, status, &mut clock).await?;
                let effective_now_ms = advance_server_time_ms(server_now_ms, server_sampled_at);
                let placement_remaining_ms = i64::try_from(
                    view.valid_until()
                        .saturating_duration_since(Instant::now())
                        .as_millis(),
                )
                .unwrap_or(i64::MAX);
                let ReceiverGrantPlan::CheckAgain { refreshes } = receiver_grant_plan(
                    ReceiverGrantWindow {
                        phase: claim.lease.phase,
                        lease_until_ms: claim.lease.lease_until_ms,
                        deadline_at_ms: claim.lease.deadline_at_ms,
                        server_now_ms: effective_now_ms,
                        placement_remaining_ms,
                    },
                    lease_floor_ms,
                    ReceiverGrantStep::Prepare {
                        refresh_below_ms: min_ms,
                    },
                ) else {
                    return Ok(None);
                };
                let mut refreshed = false;
                let mut attempted_refresh = false;
                for refresh in refreshes.into_iter().flatten() {
                    attempted_refresh = true;
                    match refresh {
                        ReceiverGrantRefresh::RenewOperation => {
                            match phases.renew_owned_operation_lease(claim).await? {
                                OwnedLeaseRenewal::Renewed(updated) => {
                                    *claim = *updated;
                                    refreshed = true;
                                }
                                OwnedLeaseRenewal::AtDeadline => {}
                                OwnedLeaseRenewal::Mismatch => return Ok(None),
                            }
                        }
                        ReceiverGrantRefresh::RefreshPlacement => {
                            let prev_until = view.valid_until();
                            if routing.refresh_placement_view(min_refresh).await {
                                let Some(next_view) = routing.snapshot(Instant::now()) else {
                                    return Ok(None);
                                };
                                if !next_view.work_scope().is_some_and(|s| {
                                    s.placement_revision == scope.placement_revision
                                        && s.accepts(candidate)
                                }) {
                                    return Ok(None);
                                }
                                if next_view.valid_until() > prev_until {
                                    refreshed = true;
                                }
                            }
                        }
                    }
                }
                if attempted_refresh {
                    clock = None;
                }
                if refreshed {
                    let sampled_at = Instant::now();
                    let Some((persisted, now, held)) = self
                        .store
                        .receiver_operation_observation(claim)
                        .await?
                        .filter(|(persisted, _, _)| persisted.renews_receiver_operation(claim))
                    else {
                        return Ok(None);
                    };
                    if held.is_none() {
                        phases.confirm_claim(&persisted).await?;
                        return Ok(None);
                    }
                    *claim = persisted;
                    clock = Some((now, sampled_at));
                }
                // Recheck the committed grant across all three bounds immediately
                // before challenging so a <= 1,000 ms grant never reaches takeover.
                let Some(committed_view) = routing.snapshot(Instant::now()) else {
                    return Ok(None);
                };
                if !committed_view.work_scope().is_some_and(|s| {
                    s.placement_revision == scope.placement_revision && s.accepts(candidate)
                }) {
                    return Ok(None);
                }
                let (current_ms, sampled_at) =
                    resolve_server_clock(&self.store, status, &mut clock).await?;
                let check_now_ms = advance_server_time_ms(current_ms, sampled_at);
                let committed_placement_ms = i64::try_from(
                    committed_view
                        .valid_until()
                        .saturating_duration_since(Instant::now())
                        .as_millis(),
                )
                .unwrap_or(i64::MAX);
                if receiver_grant_plan(
                    ReceiverGrantWindow {
                        phase: claim.lease.phase,
                        lease_until_ms: claim.lease.lease_until_ms,
                        deadline_at_ms: claim.lease.deadline_at_ms,
                        server_now_ms: check_now_ms,
                        placement_remaining_ms: committed_placement_ms,
                    },
                    lease_floor_ms,
                    ReceiverGrantStep::BeforeChallenge,
                ) != ReceiverGrantPlan::Challenge
                {
                    return Ok(None);
                }
                let Some(authority) = self.custody.confirm_operation(scope, claim).await? else {
                    return Ok(None);
                };
                if !authorizes_operation(claim, &authority) {
                    return Ok(None);
                }
                match authority {
                    SandboxOperationAuthority::Receiver(receiver) => {
                        let witness = (claim.lease.op_kind == MajorOpKind::PauseSandbox
                            && claim.lease.phase == OpExecPhase::Executing)
                            .then_some("custody_confirmed");
                        (receiver.valid_until, None, witness, Some(receiver))
                    }
                    SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
                        let witness = (claim.lease.phase == OpExecPhase::Executing)
                            .then_some("undispatched_create_confirmed");
                        (valid_until, None, witness, None)
                    }
                }
            }
        };
        if !matches!(
            phases.confirm_claim(claim).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        Ok(Some(ScopedSandboxClaim {
            context: claim.clone(),
            authority: Some(SandboxDispatchAuthority {
                enter_before,
                entry_witness,
                server_clock: clock,
                scope: ReceiverScope {
                    routing: routing.clone(),
                    candidate: candidate.clone(),
                    claim: claim.clone(),
                    store: self.store.clone(),
                    custody: self.custody.clone(),
                    stopped,
                    provider_replay,
                    initial_receiver: Arc::new(std::sync::Mutex::new(initial_receiver)),
                },
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_rollback_precedes_prepared_predecessor_issuance() {
        let lease = ActiveOpLease::successor(
            None,
            "prepared-create".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "first".into(),
            1_000,
        )
        .unwrap();
        let mut taken = lease.take_over("successor".into(), 6_001).unwrap();
        assert_eq!(taken.deadline_at_ms, 31_000);
        assert_eq!(
            receiver_rollback_plan(&taken, None),
            ReceiverRollbackPlan::ReadClock
        );
        assert_eq!(
            receiver_rollback_plan(&taken, Some(31_000)),
            ReceiverRollbackPlan::FenceDeadline,
        );
        assert_eq!(
            receiver_rollback_plan(&taken, Some(30_999)),
            ReceiverRollbackPlan::CheckPredecessorIssuance,
        );
        assert_eq!(
            receiver_rollback_plan(&lease, Some(30_999)),
            ReceiverRollbackPlan::Continue,
        );
        taken.phase = OpExecPhase::FencingRollback;
        assert_eq!(
            receiver_rollback_plan(&taken, None),
            ReceiverRollbackPlan::Continue
        );
        assert_eq!(
            receiver_rollback_plan(&taken, Some(31_000)),
            ReceiverRollbackPlan::Continue,
        );
    }
}
