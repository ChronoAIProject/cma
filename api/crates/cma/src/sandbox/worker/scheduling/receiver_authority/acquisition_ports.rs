use layer2_core::agent_ownership::WorkScope;

use super::super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use cma_sandbox_ops::worker::receiver_acquisition::{
    acquire_observed_worker_lease, acquire_receiver_grant, current_provider_window,
    handle_displaced_receiver, qualify_receiver_claim, read_provider_entry,
    read_receiver_acquisition, reclaim_receiver, ProviderEntryPorts, ReceiverGrantPorts,
    ReceiverProviderEntry, ReceiverQualificationPorts, WorkerLeasePorts,
};
use cma_sandbox_ops::worker::receiver_acquisition_rules::{
    OperationGrantRenewal, ReceiverDispatchSource,
};
use cma_sandbox_ops::worker::receiver_claim::{
    confirm_receiver_entry, drive_receiver_acquisition, AcquiredWorkerLease,
    ReceiverChallengeResult,
};
use cma_sandbox_ops::worker::receiver_placement_observation::observe_receiver_grant_placement;

use super::*;
use crate::sandbox::worker::execution::SandboxOperationEffects;
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::{LostIssuance, OwnedLeaseRenewal};

impl From<OwnedLeaseRenewal> for OperationGrantRenewal<OperationContext> {
    // formal: blocked — Carry each Store renewal and its exact replacement claim. | MongoSandboxPhases renewal receipt | operation_grant_readback | sandbox::worker::scheduling::receiver_authority::tests::raw_receiver_handoffs_keep_claim_deadline_and_witness
    fn from(renewal: OwnedLeaseRenewal) -> Self {
        match renewal {
            OwnedLeaseRenewal::Renewed(updated) => Self::Renewed(*updated),
            OwnedLeaseRenewal::AtDeadline => Self::AtDeadline,
            OwnedLeaseRenewal::Mismatch => Self::Mismatch,
        }
    }
}

// formal: blocked — Pass the exact Agent Manager authority and its original deadline to dispatch. | Agent Manager receiver authority and Tokio Instant | receiver_dispatch | sandbox::worker::scheduling::receiver_authority::tests::raw_receiver_handoffs_keep_claim_deadline_and_witness
pub(super) fn receiver_dispatch_source<Stopped>(
    authority: SandboxOperationAuthority,
) -> ReceiverDispatchSource<Instant, Stopped, ConfirmedSandboxReceiver> {
    match authority {
        SandboxOperationAuthority::Receiver(receiver) => ReceiverDispatchSource::Bound {
            deadline: receiver.valid_until,
            receiver,
        },
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
            ReceiverDispatchSource::UndispatchedCreate {
                deadline: valid_until,
            }
        }
    }
}

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
    // formal: blocked — Supply the original phase release, logging and discovery wake for the selected displacement route. | DispatchRouting, MongoSandboxStore and tracing | handle_displaced_receiver | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::mixed_version_pause_rollback
    pub(in crate::sandbox::worker::scheduling) async fn handle_displaced_claim(
        &self,
        routing: &DispatchRouting,
        claim: &OperationContext,
        candidate: &ScopedCandidate<SandboxId>,
    ) {
        handle_displaced_receiver(
            claim,
            candidate.shard_id,
            || placement_accepts(routing, candidate),
            |at| routing.snapshot(at),
            |view| view.work_scope(),
            |status, claim| async move {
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

    // formal: blocked — Supply the original admission, phase, qualification and displacement ports. | MongoSandboxStore and DispatchRouting | drive_receiver_acquisition | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::mixed_version_pause_rollback
    pub(in crate::sandbox::worker::scheduling) async fn claim_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        drive_receiver_acquisition(
            read_receiver_acquisition(
                scope,
                candidate,
                expected_operation,
                self.store
                    .admitted_sandbox_operation_with_clock(&candidate.id, candidate.shard_id),
                |kind| self.effects.supports_operation(kind),
            ),
            |incumbent, clock| {
                self.acquire_worker_claim(routing, scope, candidate, incumbent, clock)
            },
            |lease: AcquiredWorkerLease<&'static str>| async move {
                let AcquiredWorkerLease {
                    mut claim,
                    clock,
                    phase,
                } = lease;
                let result = self
                    .qualify_claimed_operation(routing, scope, candidate, phase, &mut claim, clock)
                    .await;
                (claim, result)
            },
            |claim| async move {
                self.handle_displaced_claim(routing, &claim, candidate)
                    .await
            },
        )
        .await
    }

    // formal: blocked — Bind the admitted status to its original numbered lease writes. | MongoSandboxStore and DispatchRouting | sandbox_worker_status, acquire_observed_worker_lease | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::mixed_version_pause_rollback
    async fn acquire_worker_claim(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        incumbent: OperationContext,
        clock: (i64, Instant),
    ) -> Result<Option<AcquiredWorkerLease<&'static str>>, SandboxStoreError> {
        let status = persisted_sandbox_status(incumbent.lease.op_kind)?.as_str();
        let phases = &self.store.sandbox_phases(status);
        let member = scope.member_instance_id;
        let acquired = acquire_observed_worker_lease(
            incumbent,
            clock,
            member,
            || placement_accepts(routing, candidate),
            WorkerLeasePorts {
                release: |incumbent| async move {
                    self.handle_displaced_claim(routing, &incumbent, candidate)
                        .await;
                },
                reclaim: |incumbent: OperationContext, epoch, source| async move {
                    reclaim_receiver(
                        source,
                        phases.claim_expired_operation(&incumbent, member, epoch),
                        phases.claim_unclaimed_operation(&incumbent, member, epoch),
                        phases.is_member_terminated(&incumbent.lease.owner_member),
                        phases.claim_terminated_owner_operation(&incumbent, member, epoch),
                    )
                    .await
                },
                renew: |incumbent| async move {
                    phases
                        .renew_owned_operation_lease(&incumbent)
                        .await
                        .map(Into::into)
                },
            },
            SandboxStoreError::InvalidTransaction("receiver owner epoch is exhausted"),
        )
        .await?;
        Ok(acquired.map(|(claim, clock)| AcquiredWorkerLease {
            claim,
            clock,
            phase: status,
        }))
    }

    // formal: blocked — Supply the original phase, provider, placement and custody calls to the receiver driver. | MongoSandboxStore and DispatchRouting | qualify_receiver_claim, read_provider_entry, acquire_receiver_grant, confirm_receiver_entry | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::mixed_version_pause_rollback
    async fn qualify_claimed_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        status: &'static str,
        claim: &mut OperationContext,
        initial_clock: Option<(i64, Instant)>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        let phases = &self.store.sandbox_phases(status);
        let mut clock = initial_clock;
        if !qualify_receiver_claim(
            claim,
            &mut clock,
            ReceiverQualificationPorts {
                server_time: phases.server_time_ms(),
                placement: || placement_accepts(routing, candidate),
                fence_deadline: |claim| async move {
                    phases
                        .mark_fencing_rollback(&claim, Some(RollbackCause::Deadline))
                        .await
                },
                fence_predecessor: |claim| async move {
                    phases
                        .mark_lost_create_issuance_rollback(&claim, LostIssuance::Predecessor)
                        .await
                },
                reread: |sandbox| async move {
                    self.store
                        .read_admitted_sandbox_operation(&sandbox, candidate.shard_id)
                        .await
                },
                confirm: |claim| async move { phases.confirm_claim(&claim).await },
                qualify: |claim| async move {
                    self.effects.qualify_observed_receiver(&claim).await
                },
            },
        )
        .await?
        {
            return Ok(None);
        }
        let Some(ReceiverProviderEntry {
            replay: provider_replay,
            observed,
        }) = read_provider_entry(
            &claim.lease,
            &mut clock,
            ProviderEntryPorts {
                replay: read_provider_replay(&self.store, claim),
                admit_unpublished: self.store.admits_unpublished_image_update_provider(claim),
                server_time: phases.server_time_ms(),
                placement: || placement_accepts(routing, candidate),
                probe: |until| {
                    let claim = &*claim;
                    async move {
                        let current = || {
                            current_provider_window(until, || placement_accepts(routing, candidate))
                        };
                        self.effects.prove_stopped_source(claim, &current).await
                    }
                },
                replay_deadline: || {
                    routing
                        .snapshot(Instant::now())
                        .map(|view| view.valid_until())
                },
                provider_error: |detail: Option<&'static str>| match detail {
                    Some(detail) => SandboxStoreError::Unavailable(detail.into()),
                    None => SandboxStoreError::RetainedRuntimeUnverified,
                },
            },
        )
        .await?
        else {
            return Ok(None);
        };
        let Some(dispatch) = confirm_receiver_entry(
            claim,
            &mut clock,
            observed,
            |mut claim, mut clock| async move {
                let authority = acquire_receiver_grant(
                    &mut claim,
                    &mut clock,
                    ReceiverGrantPorts {
                        placement: |at| {
                            observe_receiver_grant_placement(
                                at,
                                |at| routing.snapshot(at),
                                |view| view.work_scope(),
                                |view| view.valid_until(),
                                scope,
                                candidate,
                            )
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
                .await;
                let result = authority.map(|authority| authority.map(receiver_dispatch_source));
                ReceiverChallengeResult {
                    claim,
                    clock,
                    result,
                }
            },
            |claim| async move { phases.confirm_claim(&claim).await },
            || placement_accepts(routing, candidate),
        )
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(ScopedSandboxClaim {
            context: claim.clone(),
            authority: Some(SandboxDispatchAuthority {
                enter_before: dispatch.deadline,
                entry_witness: dispatch.witness,
                server_clock: clock,
                scope: ReceiverScope {
                    routing: routing.clone(),
                    candidate: candidate.clone(),
                    claim: claim.clone(),
                    store: self.store.clone(),
                    custody: self.custody.clone(),
                    stopped: dispatch.stopped,
                    provider_replay,
                    initial_receiver: Arc::new(std::sync::Mutex::new(dispatch.receiver)),
                },
            }),
        }))
    }
}
