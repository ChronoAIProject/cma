use std::time::Duration;

use cma_operation_runner::receiver::{
    advance_receiver_server_time, displaced_claim_action, provider_entry,
    provider_startup_window_ms, provider_startup_window_required, receiver_grant_plan,
    receiver_rollback_plan, worker_lease_acquisition, DisplacedClaimAction, ProviderEntry,
    ReceiverGrantPlan, ReceiverGrantRefresh, ReceiverGrantStep, ReceiverGrantWindow,
    ReceiverRollbackPlan, WorkerLeaseAcquisition, WorkerReclaim,
};
use cma_operation_runner::receiver_claim_rules::{
    candidate_admitted, candidate_still_placed, claim_reread, confirmed_value, entry_witness,
    incumbent_claimable, renewed_claim, stopped_source, stopped_source_window,
    unpublished_target_read, HeldClaim, StoppedSource,
};
use layer2_core::agent_ownership::WorkScope;

use super::super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use super::reuse::resolve_server_clock;
use super::*;
use crate::sandbox::worker::execution::SandboxOperationEffects;
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::LostIssuance;

// formal: no decision — Read the monotonic clock. | Tokio clock | Decided by cma_operation_runner::receiver::advance_receiver_server_time.
pub(super) fn advance_server_time_ms(sampled_ms: i64, sampled_at: Instant) -> i64 {
    advance_receiver_server_time(sampled_ms, sampled_at.elapsed().as_millis())
}

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
    // formal: blocked — Sample the placement after the displacement, then release the lease before the worker is woken. | Async Store and routing view | Decided by cma_operation_runner::receiver::displaced_claim_action. | sandbox::worker::scheduling::receiver_authority::tests::running_effect_stops_when_its_shard_moves_to_another_member
    pub(in crate::sandbox::worker::scheduling) async fn handle_displaced_claim(
        &self,
        routing: &DispatchRouting,
        claim: &OperationContext,
        candidate: &ScopedCandidate<SandboxId>,
    ) {
        if placement_accepts(routing, candidate) {
            return;
        }
        let view = routing.snapshot(Instant::now());
        let scope = view.as_ref().and_then(|view| view.work_scope());
        let status = match displaced_claim_action(
            scope.as_ref(),
            &claim.lease.owner_member,
            candidate.shard_id,
            claim.lease.op_kind,
        ) {
            DisplacedClaimAction::Ignore => return,
            DisplacedClaimAction::Wake => {
                self.store.notify_sandbox_admitted(&claim.sandbox_id);
                return;
            }
            DisplacedClaimAction::ReleaseThenWake(status) => status,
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

    // formal: blocked — Read the admitted operation and its clock, then carry out the selected acquisition. | Async Store, routing view and Tokio clock | Decided by cma_operation_runner::receiver_claim_rules::candidate_admitted, cma_operation_runner::receiver_claim_rules::incumbent_claimable, cma_operation_runner::receiver::worker_lease_acquisition, cma_operation_runner::receiver_claim_rules::confirmed_value and cma_operation_runner::receiver_claim_rules::renewed_claim. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
    pub(in crate::sandbox::worker::scheduling) async fn claim_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        if !candidate_admitted(
            scope,
            candidate.id.as_str(),
            candidate.sandbox_id.as_str(),
            candidate.placement_revision,
            candidate.shard_id,
            layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
        ) {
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
        if !incumbent_claimable(
            expected_operation,
            &incumbent.lease.op_id,
            incumbent.lease.op_kind,
            self.effects.supports_operation(incumbent.lease.op_kind),
        ) {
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
                let Some(claim) = confirmed_value(claimed) else {
                    return Ok(None);
                };
                (claim, None)
            }
            WorkerLeaseAcquisition::Renew => {
                let renewal = phases.renew_owned_operation_lease(&incumbent).await?;
                let Some(held) = renewed_claim(renewal, Box::new(incumbent)) else {
                    return Ok(None);
                };
                (*held.claim, None)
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

    // formal: blocked — Sample the clocks, the placement and the store, then carry out the selected reads and writes in order. | Async Store, routing view, custody port and Tokio clock | Decided by cma_operation_runner::receiver::receiver_rollback_plan, cma_operation_runner::receiver::provider_startup_window_required, cma_operation_runner::receiver::provider_startup_window_ms, cma_operation_runner::receiver::provider_entry, cma_operation_runner::receiver::receiver_grant_plan, cma_operation_runner::receiver_claim_rules::confirmed_value, cma_operation_runner::receiver_claim_rules::unpublished_target_read, cma_operation_runner::receiver_claim_rules::stopped_source_window, cma_operation_runner::receiver_claim_rules::stopped_source, cma_operation_runner::receiver_claim_rules::candidate_still_placed, cma_operation_runner::receiver_claim_rules::renewed_claim, cma_operation_runner::receiver_claim_rules::claim_reread and cma_operation_runner::receiver_claim_rules::entry_witness. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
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
                if !placement_accepts(routing, candidate) {
                    return Ok(None);
                }
                let marked = phases
                    .mark_fencing_rollback(claim, Some(RollbackCause::Deadline))
                    .await?;
                if confirmed_value(marked).is_none() {
                    return Ok(None);
                }
                true
            }
            ReceiverRollbackPlan::CheckPredecessorIssuance => {
                // Acceptance wins if it committed first. A live owner keeps its in-flight path.
                if !placement_accepts(routing, candidate) {
                    return Ok(None);
                }
                let marked = phases
                    .mark_lost_create_issuance_rollback(claim, LostIssuance::Predecessor)
                    .await?;
                confirmed_value(marked).is_some()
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
        if confirmed_value(phases.confirm_claim(claim).await?).is_none()
            || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        *claim = self.effects.qualify_observed_receiver(claim).await?;
        if !placement_accepts(routing, candidate) {
            return Ok(None);
        }
        let provider_replay = read_provider_replay(&self.store, claim).await?;
        let unpublished = unpublished_target_read(provider_replay.is_some())
            && self
                .store
                .admits_unpublished_image_update_provider(claim)
                .await?;
        let provider_until =
            if provider_startup_window_required(claim.lease.op_kind, provider_replay.is_some()) {
                let (current_ms, sampled) =
                    resolve_server_clock(&self.store, status, &mut clock).await?;
                let remaining = provider_startup_window_ms(
                    claim.lease.phase,
                    claim.lease.lease_until_ms,
                    claim.lease.deadline_at_ms,
                    current_ms,
                );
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
        let stopped = if let Some(until) = stopped_source_window(provider_until, unpublished) {
            let current = || placement_accepts(routing, candidate) && Instant::now() < until;
            match stopped_source(self.effects.prove_stopped_source(claim, &current).await) {
                StoppedSource::Observed(proof) => proof.map(|proof| (until, proof)),
                StoppedSource::Yield => return Ok(None),
                StoppedSource::RuntimeUnverified => {
                    return Err(SandboxStoreError::RetainedRuntimeUnverified);
                }
                StoppedSource::Unqualified => {
                    return Err(SandboxStoreError::Unavailable(
                        "retained provider evidence could not be qualified".into(),
                    ));
                }
            }
        } else {
            None
        };
        let provider = provider_entry(
            stopped,
            unpublished,
            provider_until,
            provider_replay.is_some(),
        );
        let (enter_before, stopped, entry_witness, initial_receiver) = match provider {
            ProviderEntry::CheckStopped(valid_until, predecessor) => {
                if Instant::now() >= valid_until {
                    return Ok(None);
                }
                (valid_until, Some(predecessor), None, None)
            }
            ProviderEntry::CheckUnpublished(until) => {
                if Instant::now() >= until {
                    return Ok(None);
                }
                (until, None, None, None)
            }
            ProviderEntry::Refuse => return Ok(None),
            ProviderEntry::ReadReplayPlacement => {
                let Some(view) = routing.snapshot(Instant::now()) else {
                    return Ok(None);
                };
                (view.valid_until(), None, None, None)
            }
            ProviderEntry::ChallengeReceiver => {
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
                let still_placed = |current: Option<&WorkScope<'_>>| {
                    candidate_still_placed(
                        current,
                        scope.placement_revision,
                        candidate.placement_revision,
                        candidate.shard_id,
                        layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
                    )
                };
                let Some(view) = routing.snapshot(Instant::now()) else {
                    return Ok(None);
                };
                if !still_placed(view.work_scope().as_ref()) {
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
                let mut lease_renewed = false;
                let mut extension_ns = 0;
                let mut attempted_refresh = false;
                for refresh in refreshes.into_iter().flatten() {
                    attempted_refresh = true;
                    match refresh {
                        ReceiverGrantRefresh::RenewOperation => {
                            let renewal = phases.renew_owned_operation_lease(claim).await?;
                            let Some(HeldClaim {
                                claim: held,
                                renewed,
                            }) = renewed_claim(renewal, Box::new(claim.clone()))
                            else {
                                return Ok(None);
                            };
                            *claim = *held;
                            lease_renewed = renewed;
                        }
                        ReceiverGrantRefresh::RefreshPlacement => {
                            let prev_until = view.valid_until();
                            if routing.refresh_placement_view(min_refresh).await {
                                let Some(next_view) = routing.snapshot(Instant::now()) else {
                                    return Ok(None);
                                };
                                if !still_placed(next_view.work_scope().as_ref()) {
                                    return Ok(None);
                                }
                                extension_ns = next_view
                                    .valid_until()
                                    .saturating_duration_since(prev_until)
                                    .as_nanos();
                            }
                        }
                    }
                }
                if attempted_refresh {
                    clock = None;
                }
                if claim_reread(lease_renewed, extension_ns) {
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
                if !still_placed(committed_view.work_scope().as_ref()) {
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
                let (valid_until, receiver) = match authority {
                    SandboxOperationAuthority::Receiver(receiver) => {
                        (receiver.valid_until, Some(receiver))
                    }
                    SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
                        (valid_until, None)
                    }
                };
                let lease = &claim.lease;
                let witness = entry_witness(lease.op_kind, lease.phase, receiver.is_some());
                (valid_until, None, witness, receiver)
            }
        };
        if confirmed_value(phases.confirm_claim(claim).await?).is_none()
            || !placement_accepts(routing, candidate)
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
