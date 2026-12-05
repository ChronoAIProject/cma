use std::time::Duration;

use layer2_core::agent_ownership::WorkScope;

use super::super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use super::*;
use crate::sandbox::worker::execution::SandboxOperationEffects;
use crate::sandbox::worker::fenced_timeout::RollbackCause;

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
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
        let Some(incumbent) = self
            .store
            .read_admitted_sandbox_operation(&candidate.id, candidate.shard_id)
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
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(incumbent.lease.op_kind)?.as_str());
        let available = incumbent.lease.lease_until_ms <= phases.server_time_ms().await?;
        let current_member = incumbent.lease.owner_member == scope.member_instance_id;
        if (!available && !current_member) || !placement_accepts(routing, candidate) {
            return Ok(None);
        }
        let mut claim = if available {
            let epoch = if current_member {
                incumbent.owner_epoch
            } else {
                incumbent.owner_epoch.checked_add(1).ok_or(
                    SandboxStoreError::InvalidTransaction("receiver owner epoch is exhausted"),
                )?
            };
            match phases
                .claim_expired_operation(&incumbent, scope.member_instance_id, epoch)
                .await?
            {
                Confirmed::Applied(claim) | Confirmed::Replayed(claim) => claim,
                Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
            }
        } else {
            incumbent
        };
        // The receiver cannot grant an Executing lease past its deadline.
        if claim.lease.phase == OpExecPhase::Executing
            && claim.lease.deadline_at_ms <= phases.server_time_ms().await?
        {
            if !placement_accepts(routing, candidate)
                || !matches!(
                    phases
                        .mark_fencing_rollback(&claim, Some(RollbackCause::Deadline))
                        .await?,
                    Confirmed::Applied(_) | Confirmed::Replayed(_)
                )
            {
                return Ok(None);
            }
            claim.lease.phase = OpExecPhase::FencingRollback;
            let persisted = self
                .store
                .read_admitted_sandbox_operation(&claim.sandbox_id, candidate.shard_id)
                .await?;
            if persisted.as_ref() != Some(&claim) {
                return Ok(None);
            }
        }
        if !matches!(
            phases.confirm_claim(&claim).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) || !placement_accepts(routing, candidate)
        {
            return Ok(None);
        }
        claim = self.effects.qualify_observed_receiver(&claim).await?;
        if !placement_accepts(routing, candidate) {
            return Ok(None);
        }
        let provider_replay = read_provider_replay(&self.store, &claim).await?;
        let unpublished = provider_replay.is_none()
            && self
                .store
                .admits_unpublished_image_update_provider(&claim)
                .await?;
        let provider_until = if provider_replay.is_none()
            && matches!(
                claim.lease.op_kind,
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
            ) {
            let sampled = Instant::now();
            let current_ms = phases.server_time_ms().await?;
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
            match self.effects.prove_stopped_source(&claim).await {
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
        let (enter_before, stopped, entry_witness) = match stopped {
            Some((valid_until, predecessor)) if Instant::now() < valid_until => {
                (valid_until, Some(predecessor), None)
            }
            Some(_) => return Ok(None),
            None if unpublished => {
                let Some(until) = provider_until.filter(|until| Instant::now() < *until) else {
                    return Ok(None);
                };
                (until, None, None)
            }
            None if provider_replay.is_some() => {
                let Some(view) = routing.snapshot(Instant::now()) else {
                    return Ok(None);
                };
                (view.valid_until(), None, None)
            }
            None => {
                if !placement_accepts(routing, candidate) {
                    return Ok(None);
                }
                let Some(authority) = self.custody.confirm_operation(scope, &claim).await? else {
                    return Ok(None);
                };
                if !authorizes_operation(&claim, &authority) {
                    return Ok(None);
                }
                match authority {
                    SandboxOperationAuthority::Receiver(receiver) => {
                        let witness = (claim.lease.op_kind == MajorOpKind::PauseSandbox
                            && claim.lease.phase == OpExecPhase::Executing)
                            .then_some("custody_confirmed");
                        (receiver.valid_until, None, witness)
                    }
                    SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
                        let witness = (claim.lease.phase == OpExecPhase::Executing)
                            .then_some("undispatched_create_confirmed");
                        (valid_until, None, witness)
                    }
                }
            }
        };
        if !matches!(
            phases.confirm_claim(&claim).await?,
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
                scope: ReceiverScope {
                    routing: routing.clone(),
                    candidate: candidate.clone(),
                    claim,
                    store: self.store.clone(),
                    custody: self.custody.clone(),
                    stopped,
                    provider_replay,
                },
            }),
        }))
    }
}
