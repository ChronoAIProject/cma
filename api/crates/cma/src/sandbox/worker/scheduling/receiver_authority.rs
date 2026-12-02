use std::future::Future;

use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer3_adapter::hosted::with_acknowledged_sandbox_owner;
use tokio::time::{sleep_until, Instant};

use crate::agent_manager::takeover::SandboxOperationAuthority;
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceTarget};

pub(super) fn authorizes_operation(
    claim: &OperationContext,
    authority: &SandboxOperationAuthority,
) -> bool {
    match authority {
        SandboxOperationAuthority::Receiver(receiver) => {
            let owner = &receiver.acknowledgement.owner;
            claim.owner_epoch > 0
                && owner.epoch == claim.owner_epoch
                && owner.instance_id == claim.lease.owner_member
                && owner.runtime.sandbox_id == claim.sandbox_id.as_str()
                && Instant::now() < receiver.valid_until
        }
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
            claim.lease.op_kind == MajorOpKind::ProvisionSandbox
                && matches!(
                    claim.quiescence_target,
                    QuiescenceTarget::Allocation {
                        claim: None,
                        controller: None,
                        ..
                    }
                )
                && Instant::now() < *valid_until
        }
    }
}

pub(in crate::sandbox::worker) async fn run_with_receiver_authority<F: Future>(
    authority: &SandboxOperationAuthority,
    effect: F,
) -> Option<F::Output> {
    match authority {
        SandboxOperationAuthority::Receiver(receiver) => {
            let effect = with_acknowledged_sandbox_owner(
                &receiver.handle,
                &receiver.acknowledgement,
                effect,
            );
            run_until(receiver.valid_until, effect).await
        }
        SandboxOperationAuthority::UndispatchedCreate { valid_until } => {
            run_until(*valid_until, effect).await
        }
    }
}

async fn run_until<F: Future>(valid_until: Instant, effect: F) -> Option<F::Output> {
    if Instant::now() >= valid_until {
        return None;
    }
    tokio::select! {
        biased;
        () = sleep_until(valid_until) => None,
        output = effect => Some(output),
    }
}

use super::{placement_accepts, RegisteredSandboxOperations, ScopedSandboxClaim};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::worker::execution::{persisted_sandbox_status, SandboxOperationEffects};
use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;

impl<E: SandboxOperationEffects> RegisteredSandboxOperations<E> {
    pub(super) async fn claim_operation(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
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
        if incumbent.owner_epoch == 0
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
        let Some(authority) = self.custody.confirm_operation(scope, &claim).await? else {
            return Ok(None);
        };
        if !placement_accepts(routing, candidate)
            || !matches!(
                phases.confirm_claim(&claim).await?,
                Confirmed::Applied(()) | Confirmed::Replayed(())
            )
            || !authorizes_operation(&claim, &authority)
        {
            return Ok(None);
        }
        Ok(
            placement_accepts(routing, candidate).then_some(ScopedSandboxClaim {
                context: claim,
                authority: Some(authority),
            }),
        )
    }
}
