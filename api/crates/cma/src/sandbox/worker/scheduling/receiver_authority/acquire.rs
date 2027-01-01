use cma_operation_runner::fenced_timeout::image_recovery::ImageRecoveryFailure;
use cma_operation_runner::receiver::{
    advance_receiver_server_time, provider_entry, provider_startup_window_ms,
    provider_startup_window_required, receiver_rollback_plan, worker_lease_acquisition,
    ReceiverRollbackPlan,
};
use layer2_core::agent_ownership::WorkScope;

use super::super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use cma_sandbox_ops::receiver_incarnation::resolve_receiver_server_clock;
use cma_sandbox_ops::worker::receiver_acquisition::{
    acquire_receiver_grant, acquire_worker_lease, confirm_placed_receiver, current_provider_window,
    enter_receiver_rollback, observe_provider_entry, observe_provider_window,
    observe_receiver_operation_support, reclaim_receiver, reread_receiver_rollback,
    settle_displaced_receiver, ReceiverGrantPorts,
};
use cma_sandbox_ops::worker::receiver_acquisition_rules::{
    bound_receiver_witness, receiver_qualification_displaced, stopped_provider_observation,
    stopped_provider_window, undispatched_create_witness, ObservedProviderEntry,
    OperationGrantRenewal, ReceiverRollbackEntry,
};
use cma_sandbox_ops::worker::receiver_placement_observation::{
    observe_displaced_claim, receiver_candidate_in_scope, receiver_grant_placement_matches,
};

use super::*;
use crate::sandbox::worker::execution::SandboxOperationEffects;
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::{LostIssuance, OwnedLeaseRenewal};

impl From<OwnedLeaseRenewal> for OperationGrantRenewal<OperationContext> {
    // formal: no decision — Carry each Store variant and its original claim to Sandbox Ops.
    fn from(renewal: OwnedLeaseRenewal) -> Self {
        match renewal {
            OwnedLeaseRenewal::Renewed(updated) => Self::Renewed(*updated),
            OwnedLeaseRenewal::AtDeadline => Self::AtDeadline,
            OwnedLeaseRenewal::Mismatch => Self::Mismatch,
        }
    }
}

// formal: blocked — Supply the exact Sandbox phase's server clock lazily. | MongoSandboxStore and Tokio Instant | resolve_receiver_server_clock | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
async fn resolve_server_clock(
    store: &MongoSandboxStore,
    status: &'static str,
    clock: &mut Option<(i64, Instant)>,
) -> Result<(i64, Instant), SandboxStoreError> {
    resolve_receiver_server_clock(clock, async {
        store.sandbox_phases(status).server_time_ms().await
    })
    .await
}

// formal: core — Sample monotonic milliseconds and advance the server clock with the signed bounds. | receiver::advance_receiver_server_time
pub(super) fn advance_server_time_ms(sampled_ms: i64, sampled_at: Instant) -> i64 {
    advance_receiver_server_time(sampled_ms, sampled_at.elapsed().as_millis())
}

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
    // formal: core — Observe displacement, then pass the original lease release and notification to the selected driver. | observe_displaced_claim, settle_displaced_receiver
    pub(in crate::sandbox::worker::scheduling) async fn handle_displaced_claim(
        &self,
        routing: &DispatchRouting,
        claim: &OperationContext,
        candidate: &ScopedCandidate<SandboxId>,
    ) {
        let action = observe_displaced_claim(
            || placement_accepts(routing, candidate),
            |at| routing.snapshot(at),
            |view| view.work_scope(),
            &claim.lease.owner_member,
            candidate.shard_id,
            claim.lease.op_kind,
        );
        settle_displaced_receiver(
            action,
            |status| async move {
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
            },
            || self.store.notify_sandbox_admitted(&claim.sandbox_id),
        )
        .await;
    }

    // formal: blocked — Read and write the admitted claim using the original phase and routing handles. | MongoSandboxStore and DispatchRouting | receiver_candidate_in_scope, receiver_operation_support, worker_lease_acquisition, receiver_qualification_displaced | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::mixed_version_pause_rollback
    pub(in crate::sandbox::worker::scheduling) async fn claim_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        if !receiver_candidate_in_scope(scope, candidate) {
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
        if !observe_receiver_operation_support(
            expected_operation,
            &incumbent.lease.op_id,
            incumbent.lease.op_kind,
            |kind| self.effects.supports_operation(kind),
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
        let phases = &phases;
        let member = scope.member_instance_id;
        let Some((mut claim, initial_clock)) = acquire_worker_lease(
            acquisition,
            incumbent,
            (now_ms, sampled_at),
            |incumbent| async move {
                self.handle_displaced_claim(routing, &incumbent, candidate)
                    .await;
            },
            |incumbent: OperationContext, epoch, source| async move {
                reclaim_receiver(
                    source,
                    phases.claim_expired_operation(&incumbent, member, epoch),
                    phases.claim_unclaimed_operation(&incumbent, member, epoch),
                    phases.is_member_terminated(&incumbent.lease.owner_member),
                    phases.claim_terminated_owner_operation(&incumbent, member, epoch),
                )
                .await
            },
            |incumbent| async move {
                phases
                    .renew_owned_operation_lease(&incumbent)
                    .await
                    .map(Into::into)
            },
            SandboxStoreError::InvalidTransaction("receiver owner epoch is exhausted"),
        )
        .await?
        else {
            return Ok(None);
        };
        let qualified = self
            .qualify_claimed_operation(routing, scope, candidate, status, &mut claim, initial_clock)
            .await;
        if receiver_qualification_displaced(&qualified) {
            self.handle_displaced_claim(routing, &claim, candidate)
                .await;
        }
        qualified
    }

    // formal: blocked — Supply the original phase, provider, placement and custody calls to the receiver driver. | MongoSandboxStore and DispatchRouting | acquire_receiver_grant, receiver_grant_plan | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::mixed_version_pause_rollback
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
        match enter_receiver_rollback(
            rollback,
            || placement_accepts(routing, candidate),
            phases.mark_fencing_rollback(claim, Some(RollbackCause::Deadline)),
            phases.mark_lost_create_issuance_rollback(claim, LostIssuance::Predecessor),
        )
        .await?
        {
            ReceiverRollbackEntry::Refuse => return Ok(None),
            ReceiverRollbackEntry::Continue => {}
            ReceiverRollbackEntry::Reread { discard_clock } => {
                if discard_clock {
                    clock = None;
                }
                let sandbox = claim.sandbox_id.clone();
                if !reread_receiver_rollback(
                    claim,
                    self.store
                        .read_admitted_sandbox_operation(&sandbox, candidate.shard_id),
                )
                .await?
                {
                    return Ok(None);
                }
            }
        }
        if !confirm_placed_receiver(phases.confirm_claim(claim), || {
            placement_accepts(routing, candidate)
        })
        .await?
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
                let Some(until) = observe_provider_window(sampled, remaining, || {
                    placement_accepts(routing, candidate)
                }) else {
                    return Ok(None);
                };
                Some(until)
            } else {
                None
            };
        let stopped = if let Some(until) = stopped_provider_window(provider_until, unpublished) {
            let current =
                || current_provider_window(until, || placement_accepts(routing, candidate));
            match stopped_provider_observation(
                self.effects.prove_stopped_source(claim, &current).await,
            ) {
                Ok(Some(proof)) => proof.map(|proof| (until, proof)),
                Ok(None) => return Ok(None),
                Err(ImageRecoveryFailure::RetainedRuntimeUnverified) => {
                    return Err(SandboxStoreError::RetainedRuntimeUnverified);
                }
                Err(ImageRecoveryFailure::ProviderFinalityMissing) => {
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
        let observed = observe_provider_entry(provider, || {
            routing
                .snapshot(Instant::now())
                .map(|view| view.valid_until())
        });
        let (enter_before, stopped, entry_witness, initial_receiver) = match observed {
            ObservedProviderEntry::Refuse => return Ok(None),
            ObservedProviderEntry::Enter { deadline, stopped } => (deadline, stopped, None, None),
            ObservedProviderEntry::ChallengeReceiver => {
                let phases = &phases;
                let Some(authority) = acquire_receiver_grant(
                    claim,
                    &mut clock,
                    ReceiverGrantPorts {
                        placement: |at| {
                            let view = routing.snapshot(at)?;
                            receiver_grant_placement_matches(view.work_scope(), scope, candidate)
                                .then(|| view.valid_until())
                        },
                        server_time: || phases.server_time_ms(),
                        renew: |claim| async move {
                            phases
                                .renew_owned_operation_lease(&claim)
                                .await
                                .map(Into::into)
                        },
                        refresh: |minimum| routing.refresh_placement_view(minimum),
                        readback: |claim| async move {
                            self.store.receiver_operation_observation(&claim).await
                        },
                        confirm: |claim| async move { phases.confirm_claim(&claim).await },
                        challenge: |claim| async move {
                            self.custody.confirm_operation(scope, &claim).await
                        },
                        authorizes: authorizes_operation,
                    },
                )
                .await?
                else {
                    return Ok(None);
                };
                match authority {
                    SandboxOperationAuthority::Receiver(receiver) => {
                        let witness =
                            bound_receiver_witness(claim.lease.op_kind, claim.lease.phase);
                        (receiver.valid_until, None, witness, Some(receiver))
                    }
                    SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
                        let witness = undispatched_create_witness(claim.lease.phase);
                        (valid_until, None, witness, None)
                    }
                }
            }
        };
        if !confirm_placed_receiver(phases.confirm_claim(claim), || {
            placement_accepts(routing, candidate)
        })
        .await?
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
